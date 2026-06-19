//! `NetIndex` — the one net-lookup + pad-count vocabulary the binary shares.
//! [review A4]
//!
//! Before this, `net_name(board, code)` and the name↔code scans were
//! re-implemented in connect/metrics/route/zone/main/freeze/partition/merge, and
//! "pads per net" existed FOUR times (`connect::pads_by_net`,
//! `metrics::pad_counts`, `partition::pad_counts_by_name`,
//! `score::connections_needed`) — each re-walking `board.footprints` with the
//! same `net_code > 0` filter. `resolve_net` was duplicated VERBATIM in
//! `main.rs` and `zone.rs`.
//!
//! `NetIndex` is built once per board (`NetIndex::build`) and caches:
//!
//!   * `name_to_code` / `code_to_name` — the two scan directions, as maps.
//!   * `pads_by_net` — every real-net pad `(footprint, pad)` grouped by net code.
//!
//! and derives the rest from `pads_by_net`:
//!
//!   * `code_name(code)` — the old `net_name(board, code)` (empty string if the
//!     code is unknown).
//!   * `resolve(spec)` — `--net NAME|CODE` → code (numeric is the code, else a
//!     name lookup; `die`s on an unknown name). The shared `resolve_net`.
//!   * `pad_counts(board, region)` — pad counts per real net, sorted by code,
//!     optionally region-scoped (the exact `metrics::pad_counts` semantics).
//!   * `pad_counts_by_name()` — `(name, pads)` sorted by count desc then name,
//!     empty names dropped (the `partition::pad_counts_by_name` semantics).
//!   * `connections_needed()` — Σ max(0, pads-1) over real nets (`score`).
//!
//! Semantics are kept IDENTICAL to the originals: the `net_code > 0` real-net
//! filter, the region-scoping of `pad_counts`, and the sort orders all match the
//! code they replace.

use std::collections::{BTreeMap, HashMap};

use kicad_pcb::board::Board;

use crate::geom::Rect;
use crate::load::{die, iu_mm, pad_pos};

/// A pad on the board, identified by `(footprint_index, pad_index)`.
type PadIx = (usize, usize);

/// The cached net vocabulary for one board. Cheap to build (two passes over
/// `net_info` + one over the pads); build it once and thread it where the old
/// per-call scans lived.
pub struct NetIndex {
    /// net name → net code (only real, named nets).
    name_to_code: HashMap<String, i32>,
    /// net code → net name (the full `net_info`, including the empty-named net 0).
    code_to_name: HashMap<i32, String>,
    /// Every real-net (`net_code > 0`) pad grouped by net code.
    pads_by_net: HashMap<i32, Vec<PadIx>>,
}

impl NetIndex {
    /// Build the index from a board: name↔code from `net_info`, pads-per-net from
    /// the footprints (the `net_code > 0` real-net filter, matching every former
    /// `pads_by_net`/`pad_counts`/`connections_needed`).
    pub fn build(board: &Board) -> NetIndex {
        let mut name_to_code = HashMap::new();
        let mut code_to_name = HashMap::new();
        for n in board.net_info.iter() {
            code_to_name.insert(n.net_code, n.net_name.clone());
            // Only index named nets by name (the empty-named net 0 has no name to
            // resolve, and `resolve` is for `--net NAME`).
            if !n.net_name.is_empty() {
                name_to_code.insert(n.net_name.clone(), n.net_code);
            }
        }
        let mut pads_by_net: HashMap<i32, Vec<PadIx>> = HashMap::new();
        for (f, fp) in board.footprints.iter().enumerate() {
            for (p, pad) in fp.pads.iter().enumerate() {
                if pad.connected.net_code > 0 {
                    pads_by_net.entry(pad.connected.net_code).or_default().push((f, p));
                }
            }
        }
        NetIndex {
            name_to_code,
            code_to_name,
            pads_by_net,
        }
    }

    /// A net code's name, or `""` if the code is unknown. The old
    /// `net_name(board, code)` (connect/metrics and the inline copies).
    pub fn code_name(&self, code: i32) -> String {
        self.code_to_name.get(&code).cloned().unwrap_or_default()
    }

    /// A net code's name, or `fallback` if the code is unknown / unnamed. Used by
    /// `rip --net CODE`, where a numeric code with no board name still wants a
    /// human label (the spec the user typed).
    pub fn code_to_name_or(&self, code: i32, fallback: &str) -> String {
        match self.code_to_name.get(&code) {
            Some(n) if !n.is_empty() => n.clone(),
            _ => fallback.to_string(),
        }
    }

    /// Resolve `--net NAME|CODE` to a net code: a numeric spec is taken as the
    /// code verbatim (NOT validated — matching the old `resolve_net`, which
    /// likewise returned a parsed code without checking it exists); a name is
    /// looked up, `die`ing on an unknown name. The one shared `resolve_net`
    /// (was duplicated verbatim in main/zone). [review A4]
    pub fn resolve(&self, spec: &str) -> i32 {
        if let Ok(code) = spec.parse::<i32>() {
            return code;
        }
        self.name_to_code
            .get(spec)
            .copied()
            .unwrap_or_else(|| die(&format!("no net named '{spec}'")))
    }

    /// Resolve a net name to its code WITHOUT `die`ing — `None` for an unknown
    /// name. For batch callers that frame their own error (e.g. `freeze`).
    pub fn code_of_name(&self, name: &str) -> Option<i32> {
        self.name_to_code.get(name).copied()
    }

    /// Every real-net pad grouped by net code (the cached map). Was
    /// `connect::pads_by_net`.
    pub fn pads_by_net(&self) -> &HashMap<i32, Vec<PadIx>> {
        &self.pads_by_net
    }

    /// The full code→name map (EVERY net in `net_info`, including the empty-named
    /// net 0). A prebuilt table for hot loops that map many track codes to names
    /// without a per-lookup clone — `merge`'s `code_to_name`. [review A4]
    pub fn code_to_name_map(&self) -> &HashMap<i32, String> {
        &self.code_to_name
    }

    /// Pad counts per real net, sorted by net code. With `region` set, only pads
    /// whose mm position falls inside the (corner-normalized) rect are counted —
    /// the exact `metrics::pad_counts` semantics (so `status --region`'s
    /// connection denominator stays tile-local). Needs `board` for `pad_pos`.
    pub fn pad_counts(&self, board: &Board, region: Option<Rect>) -> Vec<(i32, usize)> {
        let mut counts: BTreeMap<i32, usize> = BTreeMap::new();
        for (&code, pads) in &self.pads_by_net {
            for &(f, p) in pads {
                let in_region = region
                    .map(|r| {
                        let pos = pad_pos(board, f, p);
                        r.contains(iu_mm(pos.x), iu_mm(pos.y))
                    })
                    .unwrap_or(true);
                if in_region {
                    *counts.entry(code).or_default() += 1;
                }
            }
        }
        counts.into_iter().collect()
    }

    /// Pad counts per real net as `(name, pads)`, sorted by pad count descending
    /// then name (deterministic ties), with empty-named nets dropped. The
    /// `partition::pad_counts_by_name` semantics.
    pub fn pad_counts_by_name(&self) -> Vec<(String, usize)> {
        let mut out: Vec<(String, usize)> = self
            .pads_by_net
            .iter()
            .map(|(&code, pads)| (self.code_name(code), pads.len()))
            .filter(|(name, _)| !name.is_empty())
            .collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// Connections needed = Σ max(0, pads_on_net − 1) over real nets. The
    /// `score::connections_needed` measure.
    pub fn connections_needed(&self) -> usize {
        self.pads_by_net
            .values()
            .map(|pads| pads.len().saturating_sub(1))
            .sum()
    }
}
