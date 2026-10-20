//! Item identity — every placed instance owns its UUIDs.
//!
//! ## The bug this exists to kill [H1.1]
//!
//! `init` parses a library `.kicad_mod` and pushes the parsed `Footprint`
//! straight onto the board. Some KiCad library footprints carry EMBEDDED
//! `(uuid …)` values (e.g.
//! `Button_Switch_SMD.pretty/Panasonic_EVQPUJ_EVQPUA.kicad_mod` has 25), so two
//! instances of the same part came out of `init` sharing every one of them.
//!
//! UUIDs are the board's item identity. `route` resolves a `ref.pin` to a PNS
//! arena item through the pad UUID (`route::pad_item`, PNS only exposes
//! UUID→ItemId), `conflicts` keys changed-item detection on it, and
//! connectivity/ratsnest treat same-uuid items as the same item. With SW1 and
//! SW2 sharing pad UUIDs, `route --to SW2.1` silently routed to SW1.1: "laid
//! 22.5 mm … still electrically separate", a length that never changed wherever
//! SW2 was placed, and in the worst case a long dangling tail reported as
//! `connected`.
//!
//! ## The fix
//!
//! Every footprint instance `init` places gets a FRESH uuid for itself and for
//! every item it owns (fields, pads, graphics, rule-area zones, groups) — which
//! is what KiCad does when it places a library footprint (UNVERIFIED against the
//! C++, which is not on this box; the port's `Kiid::new()` per parsed item is
//! the same idea).
//!
//! ## Why DERIVED, not random
//!
//! `Kiid::new()` is a random v4 UUID, so a random re-stamp would make `init`
//! non-reproducible — and the `.kicad_pcb` writer SORTS footprints/drawings by
//! their KiCad compare (uuid is part of it), so random ids reorder the whole
//! file run to run. (That is today's behaviour: two `init` runs on the same
//! netlist differ in 2007 lines.) Instead each id is DERIVED by hashing a stable
//! key — `"pcbr/v1\0<seed>\0<kind>\0<index>"`, where `seed` is the reference
//! designator (unique per netlist) — into a v4-SHAPED uuid (version nibble 4,
//! RFC-4122 variant bits), so:
//!   * two instances of the same library part never collide (different refdes),
//!   * `init` on the same netlist is byte-for-byte reproducible,
//!   * nothing downstream can tell a derived uuid from a random one.
//!
//! Uniqueness does not RELY on the hash: [`Assigner`] carries the set of ids
//! already handed out and `Kiid::increment`s (the C++ duplicate-id remedy) until
//! the candidate is free, so the result is unique by construction.

use std::collections::{HashMap, HashSet};

use kicad_core::kiid::Kiid;
use kicad_pcb::board_item::BoardItemCommon;
use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};

// ---------------------------------------------------------------------------
// derivation
// ---------------------------------------------------------------------------

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x100_0000_01b3;

/// FNV-1a over `bytes` from an explicit basis (two bases give two independent
/// 64-bit halves).
fn fnv1a(basis: u64, bytes: &[u8]) -> u64 {
    let mut h = basis;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// splitmix64 finalizer — avalanches the FNV output so adjacent keys
/// (`…:pad:1` / `…:pad:2`) land far apart.
fn splitmix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A deterministic, v4-SHAPED `Kiid` for `key`.
///
/// The 16 bytes are two independent hashes of the key; the version (4) and
/// variant (RFC 4122) bits are then forced exactly where
/// `uuid::Builder::from_random_bytes` puts them, so the value is
/// indistinguishable from a random v4 id to every reader (KiCad included).
pub fn derive(key: &str) -> Kiid {
    let lo = splitmix64(fnv1a(FNV_OFFSET, key.as_bytes()));
    let hi = splitmix64(fnv1a(FNV_OFFSET ^ 0x9e37_79b9_7f4a_7c15, key.as_bytes()));
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&lo.to_be_bytes());
    b[8..].copy_from_slice(&hi.to_be_bytes());
    b[6] = (b[6] & 0x0f) | 0x40; // version 4
    b[8] = (b[8] & 0x3f) | 0x80; // RFC-4122 variant
    let s = format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13],
        b[14], b[15]
    );
    Kiid::from_string(&s)
}

/// Hands out derived ids, remembering every id already issued (or already
/// present on the board) so a collision is impossible.
#[derive(Default)]
pub struct Assigner {
    seen: HashSet<Kiid>,
}

impl Assigner {
    pub fn new() -> Self {
        Assigner::default()
    }

    /// A fresh id for `key`: the derived value, `increment`ed (the C++
    /// duplicate-id remedy, deterministic) until it is one nobody holds.
    pub fn issue(&mut self, key: &str) -> Kiid {
        let mut id = derive(key);
        while !self.seen.insert(id) {
            id.increment();
        }
        id
    }
}

// ---------------------------------------------------------------------------
// walking a footprint's items
// ---------------------------------------------------------------------------

/// The `BoardItemCommon` of one footprint graphic child. The match is
/// EXHAUSTIVE on purpose: a new `FootprintGraphicItem` variant must be taught
/// here rather than silently keeping its library uuid.
fn graphic_item_mut(g: &mut FootprintGraphicItem) -> &mut BoardItemCommon {
    match g {
        FootprintGraphicItem::Shape(s) => &mut s.item,
        FootprintGraphicItem::Text(t) => &mut t.item,
        FootprintGraphicItem::Textbox(t) => &mut t.shape.item,
        FootprintGraphicItem::Table(t) => &mut t.item,
        FootprintGraphicItem::DimAligned(d) => &mut d.dim.text.item,
        FootprintGraphicItem::DimOrthogonal(d) => &mut d.aligned.dim.text.item,
        FootprintGraphicItem::DimRadial(d) => &mut d.dim.text.item,
        FootprintGraphicItem::DimLeader(d) => &mut d.dim.text.item,
        FootprintGraphicItem::DimCenter(d) => &mut d.dim.text.item,
        FootprintGraphicItem::ReferenceImage(i) => &mut i.item,
        FootprintGraphicItem::Barcode(b) => &mut b.item,
        FootprintGraphicItem::Point(p) => &mut p.item,
    }
}

/// Visit every uuid-bearing item a footprint owns, in a FIXED order (the
/// footprint itself, fields, pads, graphics, rule-area zones, groups), calling
/// `f(kind, index, item)`. The order is what makes the derived keys — and so the
/// whole board file — reproducible.
fn for_each_item_mut(fp: &mut Footprint, f: &mut impl FnMut(&str, usize, &mut BoardItemCommon)) {
    f("fp", 0, &mut fp.item);
    for (i, field) in fp.fields.iter_mut().enumerate() {
        f("field", i, &mut field.text.item);
    }
    for (i, pad) in fp.pads.iter_mut().enumerate() {
        f("pad", i, &mut pad.item);
    }
    for (i, g) in fp.drawings.iter_mut().enumerate() {
        f("gfx", i, graphic_item_mut(g));
    }
    for (i, z) in fp.zones.iter_mut().enumerate() {
        f("zone", i, &mut z.item);
    }
    for (i, g) in fp.groups.iter_mut().enumerate() {
        f("group", i, &mut g.item);
    }
}

/// Give `fp` and every item it owns a fresh, instance-unique uuid derived from
/// `seed` (the reference designator).
///
/// Group membership is remapped through the same old→new table, so a footprint
/// whose library groups its silk keeps that grouping intact.
pub fn reassign_footprint_uuids(fp: &mut Footprint, seed: &str, assign: &mut Assigner) {
    let mut map: HashMap<Kiid, Kiid> = HashMap::new();
    for_each_item_mut(fp, &mut |kind, i, item| {
        let new = assign.issue(&format!("pcbr/v1\u{0}{seed}\u{0}{kind}\u{0}{i}"));
        map.insert(item.uuid, new);
        item.uuid = new;
    });

    // Re-point every stored reference to an old id: each item's `group`
    // back-pointer, and each group's member list.
    for_each_item_mut(fp, &mut |_, _, item| {
        if let Some(g) = item.group {
            if let Some(&new) = map.get(&g) {
                item.group = Some(new);
            }
        }
    });
    for g in fp.groups.iter_mut() {
        for m in g.members.iter_mut() {
            if let Some(&new) = map.get(m) {
                *m = new;
            }
        }
    }
}

/// Every uuid a footprint owns (duplicate audits; test-only today).
#[cfg(test)]
pub fn footprint_uuids(fp: &Footprint) -> Vec<Kiid> {
    let mut out = Vec::new();
    let mut fp = fp.clone();
    for_each_item_mut(&mut fp, &mut |_, _, item| out.push(item.uuid));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_pcb::pad::Pad;
    use kicad_pcb::pcb_field::{FieldT, PcbField};

    fn switch_like() -> Footprint {
        // A footprint whose children all carry the SAME library uuid — the
        // pathological shape of the EVQPUJ library part.
        let shared = Kiid::from_string("11111111-2222-4333-8444-555555555555");
        let mut fp = Footprint::default();
        fp.item.uuid = shared;
        fp.fields = vec![
            PcbField::new(FieldT::Reference, "Reference"),
            PcbField::new(FieldT::Value, "Value"),
        ];
        for f in fp.fields.iter_mut() {
            f.text.item.uuid = shared;
        }
        fp.pads = vec![Pad::default(), Pad::default()];
        for p in fp.pads.iter_mut() {
            p.item.uuid = shared;
        }
        fp
    }

    /// Two instances of the same library part share NO uuid after a re-stamp,
    /// and no item keeps its library id.
    #[test]
    fn two_instances_share_no_uuid() {
        let mut assign = Assigner::new();
        let mut a = switch_like();
        let mut b = switch_like();
        let library: HashSet<Kiid> = footprint_uuids(&a).into_iter().collect();
        reassign_footprint_uuids(&mut a, "SW1", &mut assign);
        reassign_footprint_uuids(&mut b, "SW2", &mut assign);

        let ua = footprint_uuids(&a);
        let ub = footprint_uuids(&b);
        let sa: HashSet<Kiid> = ua.iter().copied().collect();
        let sb: HashSet<Kiid> = ub.iter().copied().collect();
        assert_eq!(sa.len(), ua.len(), "SW1's own items are all distinct");
        assert_eq!(sb.len(), ub.len(), "SW2's own items are all distinct");
        assert!(sa.is_disjoint(&sb), "SW1 and SW2 share no uuid");
        assert!(sa.is_disjoint(&library), "no library uuid survives the placement");
    }

    /// The derivation is a pure function of the key, so two `init` runs on the
    /// same netlist produce the same ids.
    #[test]
    fn derivation_is_reproducible_and_v4_shaped() {
        assert_eq!(derive("pcbr/v1\0SW1\0pad\x001"), derive("pcbr/v1\0SW1\0pad\x001"));
        assert_ne!(derive("pcbr/v1\0SW1\0pad\x001"), derive("pcbr/v1\0SW2\0pad\x001"));
        let s = derive("pcbr/v1\0SW1\0pad\x001").as_string();
        assert_eq!(s.len(), 36, "hyphenated uuid: {s}");
        assert_eq!(&s[14..15], "4", "version nibble is 4: {s}");
        assert!(
            matches!(&s[19..20], "8" | "9" | "a" | "b"),
            "RFC-4122 variant: {s}"
        );
    }

    /// A collision with an id already in use is resolved deterministically
    /// instead of being handed out twice.
    #[test]
    fn assigner_never_issues_a_held_id() {
        let mut assign = Assigner::new();
        let first = assign.issue("k");
        let second = assign.issue("k"); // same key, already taken
        assert_ne!(first, second);
        let mut bumped = first;
        bumped.increment();
        assert_eq!(second, bumped, "deterministic bump, not a random re-roll");
    }
}
