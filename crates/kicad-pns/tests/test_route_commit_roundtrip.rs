//! Phase 0 of the routing harness — the keystone integration test.
//!
//! It crosses the one seam no other PNS test crosses (see the harness spec
//! review): PNS-world ↔ board model ↔ connectivity, persisted through disk.
//! The whole "LLM drives PNS to route a board" thesis rests on this loop
//! actually forming a connection that survives commit + reload and is seen as
//! connected by an *independent* connectivity rebuild.
//!
//! 1. `route_two_pads_commits_and_connects` — route pad A → pad B, commit the
//!    tracks, write + reload from disk, and assert connectivity now puts both
//!    pads in one cluster (they weren't before). Proves the route lands on the
//!    target pad and the connection persists.
//! 2. `shove_commit_roundtrip_is_clean` — a route that shoves an existing track.
//!    The reloaded board must stay DRC-clean and not gain a duplicate of the
//!    shoved track — which it would if `commit_routing` dropped the shoved-track
//!    removal (the append-only bug this test drove out and fixed).

use std::path::PathBuf;
use std::rc::Rc;

use kicad_connectivity::{BoardItemRef, ConnectivityData};
use kicad_core::base_units::PCB_IU_SCALE;
use kicad_drc::board_adapter::prepare_drc;
use kicad_drc::drc_item::DrcCode;
use kicad_drc::drc_rule::Severity;
use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::parse_board_bytes;
use kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string;
use kicad_pcb::pcb_track::PcbTrack;
use kicad_pns::pns_board_iface::{build_from_board, commit_routing, BoardIface, BoardWorld};
use kicad_pns::pns_line_placer::LinePlacer;
use kicad_pns::pns_node::RuleResolver;
use kicad_pns::pns_routing_settings::PnsMode;
use kicad_pns::{BoardRouterIface, ItemId, NetHandle, Router, RouterMode};

fn data(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

fn load(name: &str) -> Board {
    let bytes = std::fs::read(data(name)).expect("read fixture");
    parse_board_bytes(&bytes, name).expect("parse fixture")
}

/// A pad reference (footprint index, pad index) located by refdes + pin number.
fn pad_ref(board: &Board, refdes: &str, pin: &str) -> BoardItemRef {
    let f = board
        .footprints
        .iter()
        .position(|fp| fp.reference() == refdes)
        .unwrap_or_else(|| panic!("no footprint {refdes}"));
    let p = board.footprints[f]
        .pads
        .iter()
        .position(|pd| pd.number == pin)
        .unwrap_or_else(|| panic!("no pad {refdes}.{pin}"));
    BoardItemRef::Pad(f, p)
}

/// Are two pads in the same connectivity cluster (physically connected)?
/// Uses `connected_items` (cluster search), so it does not depend on the
/// ratsnest's dirty-net bookkeeping.
fn pads_connected(board: &Board, a: BoardItemRef, b: BoardItemRef) -> bool {
    let mut c = ConnectivityData::build(board);
    c.connected_items(a, 0).contains(&b)
}

fn drc_violations(board: &Board) -> Vec<String> {
    let mask = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
    let options = DrcRunOptions {
        units: DrcUnits::Mm,
        report_all_track_errors: true,
        check_parity: false,
        board_path: None,
        severity_mask: mask,
        quick: false,
        zone_connections: None,
        providers: kicad_drc::run_all::DrcProviderSet::ALL,
    };
    let result = run_all_drc(board, None, None, &options).expect("run_all_drc");
    // `comment` is the (usually empty) user EXCLUSION comment; the actual DRC
    // message lives on `item.error_message()` (this mirrors pcbr's
    // `tools/pcbr/src/metrics.rs` fall-through). Surfacing `comment` made every
    // violation print as `""`, hiding the real failure.
    result
        .violations
        .iter()
        .map(|v| {
            if v.comment.is_empty() {
                v.item.error_message()
            } else {
                v.comment.clone()
            }
        })
        .collect()
}

/// `ref.pin` → (ItemId, anchor) via the pad UUID → `uuid_to_item` map — the
/// real resolution path the harness needs (PNS only offers UUID→ItemId).
fn pad(board: &Board, bw: &BoardWorld, refdes: &str, pin: &str) -> (ItemId, Vector2I) {
    let fp = board
        .footprints
        .iter()
        .find(|f| f.reference() == refdes)
        .unwrap_or_else(|| panic!("no footprint {refdes}"));
    let p = fp
        .pads
        .iter()
        .find(|p| p.number == pin)
        .unwrap_or_else(|| panic!("no pad {refdes}.{pin}"));
    let uuid = p.item.uuid.as_string();
    let id = *bw
        .uuid_to_item
        .get(&uuid)
        .unwrap_or_else(|| panic!("pad {refdes}.{pin} not synced into the world"));
    let anchor = bw.world.arena().view(id).anchor(0);
    (id, anchor)
}

struct PlacerIface {
    resolver: Rc<dyn RuleResolver>,
}
impl BoardRouterIface for PlacerIface {
    fn pns_layer_from_board_layer(&self, l: i32) -> i32 {
        l
    }
    fn board_layer_from_pns_layer(&self, l: i32) -> i32 {
        l
    }
    fn net_code(&self, net: NetHandle) -> i32 {
        net.0 as i32
    }
    fn rule_resolver(&self) -> Rc<dyn RuleResolver> {
        self.resolver.clone()
    }
}

fn make_router(bw: BoardWorld, iface: BoardIface) -> Router {
    let resolver = bw.world.rule_resolver().unwrap().clone();
    let mut world = bw.world;
    world.settings.routing_mode = PnsMode::Shove;
    world.settings.follow_mouse = true;
    let mut router = Router::new(world, Box::new(iface));
    router.set_mode(RouterMode::RouteSingle);
    router.settings().routing_mode = PnsMode::Shove;
    router.settings().follow_mouse = true;
    router.sizes().track_width = 250_000; // 0.25 mm
    let placer = LinePlacer::new(
        Rc::new(PlacerIface {
            resolver: resolver.clone(),
        }),
        router.world().rule_resolver().unwrap().clone(),
        router.settings_ref().clone(),
    );
    router.set_placer(Box::new(placer));
    router
}

fn mm(v: f64) -> i32 {
    PCB_IU_SCALE.mm_to_iu(v)
}

/// The set of world items present at the root *before* routing — the baseline
/// the post-route root is diffed against to recover additions/removals.
fn root_items(router: &Router) -> Vec<ItemId> {
    let w = router.world();
    w.index_items(w.root())
}

#[test]
fn route_two_pads_commits_and_connects() {
    let mut board = load("phase0_two_pads.kicad_pcb");

    let j1 = pad_ref(&board, "J1", "1");
    let j2 = pad_ref(&board, "J2", "1");
    assert!(
        !pads_connected(&board, j1, j2),
        "the two pads must start unconnected"
    );

    let prepared = prepare_drc(&board, None, None, false).expect("prepare drc");
    let (bw, iface) = build_from_board(&board, prepared);
    let ccount = bw.copper_layer_count;
    let (a_id, a_pos) = pad(&board, &bw, "J1", "1");
    let (b_id, b_pos) = pad(&board, &bw, "J2", "1");
    let uuid_map = bw.uuid_to_item.clone();

    let mut router = make_router(bw, iface);
    let baseline = root_items(&router);

    assert!(router.start_routing(a_pos, Some(a_id), 0), "start_routing on pad J1.1");
    router.r#move(b_pos, Some(b_id));
    let fixed = router.fix_route(b_pos, Some(b_id), true, true);
    assert!(fixed, "fix_route must complete the route onto pad J2.1");

    let added = commit_routing(&mut board, router.world(), &baseline, &uuid_map, ccount);
    assert!(added >= 1, "expected committed track geometry (got {added})");

    let text = save_board_to_string(&board);
    let reloaded = parse_board_bytes(text.as_bytes(), "reloaded").expect("reload written board");

    // The routed copper, read back from disk, connects the two pads.
    let j1 = pad_ref(&reloaded, "J1", "1");
    let j2 = pad_ref(&reloaded, "J2", "1");
    assert!(
        pads_connected(&reloaded, j1, j2),
        "after routing + commit + reload the two pads must be connected"
    );

    let drc = drc_violations(&reloaded);
    assert!(drc.is_empty(), "reloaded board must be DRC-clean, got: {drc:?}");
}

#[test]
fn shove_commit_roundtrip_is_clean() {
    let mut board = load("phase0_two_pads.kicad_pcb");

    // An existing free track on net N2 sitting directly across the straight
    // path between the two N1 pads (at y=100, x=100..140). Routing N1 in shove
    // mode must push this obstacle aside; the commit must then reflect the
    // moved (not the original) position, or the reloaded board has a stale
    // overlapping track and DRC fails.
    let mut obstacle = PcbTrack {
        start: Vector2I::new(mm(120.0), mm(97.0)),
        end: Vector2I::new(mm(120.0), mm(103.0)),
        width: mm(0.25),
        ..Default::default()
    };
    obstacle.item.layer = kicad_pcb::PcbLayerId::FCu;
    let obstacle_uuid = "22222222-0000-0000-0000-000000000001";
    obstacle.item.uuid = kicad_core::kiid::Kiid::from_string(obstacle_uuid);
    obstacle.connected.net_code = 2;
    board.tracks.push(TrackItem::Track(obstacle));

    let prepared = prepare_drc(&board, None, None, false).expect("prepare drc");
    let (bw, iface) = build_from_board(&board, prepared);
    let ccount = bw.copper_layer_count;
    let (a_id, a_pos) = pad(&board, &bw, "J1", "1");
    let (b_id, b_pos) = pad(&board, &bw, "J2", "1");
    let uuid_map = bw.uuid_to_item.clone();

    let mut router = make_router(bw, iface);
    let baseline = root_items(&router);

    assert!(router.start_routing(a_pos, Some(a_id), 0), "start_routing on pad J1.1");
    router.r#move(b_pos, Some(b_id));
    let fixed = router.fix_route(b_pos, Some(b_id), true, true);
    assert!(fixed, "fix_route must complete past the obstacle");

    let added = commit_routing(&mut board, router.world(), &baseline, &uuid_map, ccount);
    assert!(added >= 1, "expected committed track geometry");

    let text = save_board_to_string(&board);
    let reloaded = parse_board_bytes(text.as_bytes(), "reloaded").expect("reload");

    // The original straight obstacle was shoved into a detour; its *original*
    // copy must be GONE, not left stale beside the moved one. (With the
    // append-only commit it survives at x=120, overlapping the N1 route.)
    let stale = reloaded.tracks.iter().any(|t| {
        matches!(t, TrackItem::Track(x) if x.item.uuid.as_string() == obstacle_uuid)
    });
    assert!(!stale, "the shoved obstacle's original copy must be removed, not left stale");

    // PNS validated a clean world; the persisted board must match (a stale
    // overlapping obstacle would be a clearance violation here).
    //
    // The planted N2 obstacle is a *free-floating* track (connected to no pad),
    // so once it is shoved into a detour its extreme ends are genuinely
    // dangling — KiCad's connectivity DRC reports the same `track_dangling`.
    // That is orthogonal to what this test guards (clearance / stale overlap),
    // so exclude the dangling-end violations before asserting cleanliness.
    let drc: Vec<String> = drc_violations(&reloaded)
        .into_iter()
        .filter(|m| m != DrcCode::DanglingTrack.title())
        .collect();
    assert!(
        drc.is_empty(),
        "reloaded board must be free of clearance/stale violations after a shove, got: {drc:?}"
    );

    // And the route still connected the two pads.
    let j1 = pad_ref(&reloaded, "J1", "1");
    let j2 = pad_ref(&reloaded, "J2", "1");
    assert!(pads_connected(&reloaded, j1, j2), "pads connected after shove route");
}

/// DETERMINISM (Issue 2) — the SAME route over the SAME world must commit
/// byte-identical geometry every run. The root node's `releaseGarbage` used to
/// free its garbage items in `HashSet`-drain order, so the arena's LIFO
/// slot-reuse (and therefore the `BTreeSet<Obstacle>` iteration order that every
/// nearest-obstacle / collision-first / walkaround-hull tie-break keys on)
/// differed run to run — the same board routed to different copper each time. We
/// route N1 across a FIELD of N2 obstacles (forcing shove + walkaround, which are
/// what generate garbage) five times on FRESH worlds and assert the committed
/// copper is identical across all runs. Sorting the drained garbage ids
/// (`NODE::release_garbage`) restores stable ItemIds and makes this pass.
#[test]
fn route_is_deterministic_across_runs() {
    /// A stable, order-independent signature of the committed copper.
    fn signature(board: &Board) -> Vec<String> {
        let mut sig: Vec<String> = board
            .tracks
            .iter()
            .map(|t| match t {
                TrackItem::Track(x) => format!(
                    "T {},{} {},{} w{} l{} n{}",
                    x.start.x, x.start.y, x.end.x, x.end.y,
                    x.width, x.item.layer as i32, x.connected.net_code
                ),
                TrackItem::Arc(x) => format!(
                    "A {},{} {},{} w{} n{}",
                    x.track.start.x, x.track.start.y, x.track.end.x, x.track.end.y,
                    x.track.width, x.track.connected.net_code
                ),
                TrackItem::Via(x) => format!(
                    "V {},{} w{} n{}",
                    x.track.start.x, x.track.start.y, x.track.width, x.track.connected.net_code
                ),
            })
            .collect();
        sig.sort();
        sig
    }

    fn route_once() -> Vec<String> {
        let mut board = load("phase0_two_pads.kicad_pcb");

        // A field of straight N2 obstacles straddling the y=100 N1 path between
        // J1.1 (100,100) and J2.1 (140,100). Routing N1 must shove/walk each,
        // which drives the garbage-free path this test guards.
        for (i, x) in [112.0_f64, 120.0, 128.0].iter().enumerate() {
            let mut o = PcbTrack {
                start: Vector2I::new(mm(*x), mm(97.0)),
                end: Vector2I::new(mm(*x), mm(103.0)),
                width: mm(0.25),
                ..Default::default()
            };
            o.item.layer = kicad_pcb::PcbLayerId::FCu;
            o.item.uuid =
                kicad_core::kiid::Kiid::from_string(&format!("33333333-0000-0000-0000-0000000000{i:02}"));
            o.connected.net_code = 2;
            board.tracks.push(TrackItem::Track(o));
        }

        let prepared = prepare_drc(&board, None, None, false).expect("prepare drc");
        let (bw, iface) = build_from_board(&board, prepared);
        let ccount = bw.copper_layer_count;
        let (a_id, a_pos) = pad(&board, &bw, "J1", "1");
        let (b_id, b_pos) = pad(&board, &bw, "J2", "1");
        let uuid_map = bw.uuid_to_item.clone();

        let mut router = make_router(bw, iface);
        let baseline = root_items(&router);

        assert!(router.start_routing(a_pos, Some(a_id), 0), "start_routing on J1.1");
        router.r#move(b_pos, Some(b_id));
        assert!(
            router.fix_route(b_pos, Some(b_id), true, true),
            "the route across the obstacle field must complete"
        );
        commit_routing(&mut board, router.world(), &baseline, &uuid_map, ccount);
        signature(&board)
    }

    let first = route_once();
    assert!(!first.is_empty(), "the route must commit copper to compare");
    for run in 1..5 {
        assert_eq!(
            first,
            route_once(),
            "run {run}: the same route committed DIFFERENT geometry — the PNS router is \
             non-deterministic (garbage-free order leaked into the obstacle ordering)"
        );
    }
}

/// The fixed UUID of the obstacle the freeze A/B test plants and tracks.
const FREEZE_OBSTACLE_UUID: &str = "22222222-0000-0000-0000-000000000099";

/// Route N1 across an N2 obstacle, with the obstacle optionally LOCKED, and
/// return the obstacle track's geometry as it survives in the committed board
/// (its `(start, end)` IU endpoints), or `None` if `commit_routing` removed it
/// (i.e. it was shoved — its baseline world item vanished from the root).
///
/// This is the engine half of the `freeze` feature: a locked board track is
/// marked `MK_LOCKED` by `sync_track`, and the shove core
/// (`on_colliding_segment`) returns `SH_TRY_WALK` for a locked obstacle line —
/// so the router walks around it and the obstacle is never replaced/removed.
fn route_with_obstacle(locked: bool) -> Option<(Vector2I, Vector2I)> {
    let mut board = load("phase0_two_pads.kicad_pcb");

    // Same straight N2 obstacle across the N1 path as the shove test above.
    let start = Vector2I::new(mm(120.0), mm(97.0));
    let end = Vector2I::new(mm(120.0), mm(103.0));
    let mut obstacle = PcbTrack { start, end, width: mm(0.25), ..Default::default() };
    obstacle.item.layer = kicad_pcb::PcbLayerId::FCu;
    obstacle.item.uuid = kicad_core::kiid::Kiid::from_string(FREEZE_OBSTACLE_UUID);
    obstacle.item.is_locked = locked; // the freeze flag under test
    obstacle.connected.net_code = 2;
    board.tracks.push(TrackItem::Track(obstacle));

    let prepared = prepare_drc(&board, None, None, false).expect("prepare drc");
    let (bw, iface) = build_from_board(&board, prepared);
    let ccount = bw.copper_layer_count;
    let (a_id, a_pos) = pad(&board, &bw, "J1", "1");
    let (b_id, b_pos) = pad(&board, &bw, "J2", "1");
    let uuid_map = bw.uuid_to_item.clone();

    let mut router = make_router(bw, iface);
    let baseline = root_items(&router);

    assert!(router.start_routing(a_pos, Some(a_id), 0), "start_routing on pad J1.1");
    router.r#move(b_pos, Some(b_id));
    // The route must complete in BOTH arms (frozen: PNS walks around the
    // obstacle; unfrozen: it shoves it). A failure would make the test vacuous.
    let fixed = router.fix_route(b_pos, Some(b_id), true, true);
    assert!(fixed, "fix_route must complete (locked={locked})");

    commit_routing(&mut board, router.world(), &baseline, &uuid_map, ccount);

    board.tracks.iter().find_map(|t| match t {
        TrackItem::Track(x) if x.item.uuid.as_string() == FREEZE_OBSTACLE_UUID => {
            Some((x.start, x.end))
        }
        _ => None,
    })
}

/// FREEZE — the A/B that the whole feature rests on: with the obstacle NOT
/// frozen, routing N1 SHOVES it (its original copy is removed/replaced); with
/// the SAME obstacle FROZEN (locked) first, routing N1 leaves it UNCHANGED.
///
/// This is exactly what `pcbr freeze` does at the board level — set the track's
/// `is_locked` flag — and it proves the flag actually prevents the shove that
/// would corrupt a fan-out merge.
#[test]
fn freeze_prevents_shove() {
    let start = Vector2I::new(mm(120.0), mm(97.0));
    let end = Vector2I::new(mm(120.0), mm(103.0));

    // A) Unfrozen: the obstacle is shoved — its original geometry is gone
    //    (commit_routing dropped the baseline item the router replaced).
    let unfrozen = route_with_obstacle(false);
    assert!(
        unfrozen.is_none() || unfrozen != Some((start, end)),
        "unfrozen obstacle must be SHOVED (removed or moved), got {unfrozen:?}"
    );

    // B) Frozen: the obstacle is locked, so PNS walks around it and its copy
    //    survives at the exact original endpoints — not moved.
    let frozen = route_with_obstacle(true);
    assert_eq!(
        frozen,
        Some((start, end)),
        "frozen (locked) obstacle must be UNCHANGED (PNS walks around it)"
    );
}

/// notes.md E1 — `commit_routing` must land a via addition with the PNS via's
/// OWN geometry. PNS shove relocates an existing via by cloning it at the pushed
/// position, so a shoved via reaches the commit as an "addition"; it used to be
/// materialized as a bare `PcbVia::default()` and saved as `(size 0)` with an
/// undefined drill. Here a 0.5/0.24 through via is added to the root after the
/// baseline (exactly the shape of a shove clone) and must round-trip through
/// commit + save + reload at 0.5/0.24 spanning F.Cu..B.Cu.
#[test]
fn committed_via_keeps_pns_diameter_and_drill() {
    use kicad_pns::pns_layerset::LayerRange;
    use kicad_pns::pns_via::{Via, ViaType};

    let mut board = load("phase0_two_pads.kicad_pcb");
    let prepared = prepare_drc(&board, None, None, false).expect("prepare drc");
    let (bw, iface) = build_from_board(&board, prepared);
    let ccount = bw.copper_layer_count;
    let uuid_map = bw.uuid_to_item.clone();
    let mut router = make_router(bw, iface);
    let baseline = root_items(&router);

    let pos = Vector2I::new(mm(120.0), mm(105.0));
    let via = Via::new(
        pos,
        LayerRange::new(0, ccount - 1),
        mm(0.5),
        mm(0.24),
        Some(NetHandle(3)), // board net 2 (handles encode code + 1)
        ViaType::Through,
    );
    let root = router.world().root();
    router.world_mut().add_via(root, via);

    let added = commit_routing(&mut board, router.world(), &baseline, &uuid_map, ccount);
    assert_eq!(added, 1);

    let text = save_board_to_string(&board);
    let reloaded = parse_board_bytes(text.as_bytes(), "reloaded").expect("reload");
    let vias: Vec<_> = reloaded
        .tracks
        .iter()
        .filter_map(|t| match t {
            TrackItem::Via(v) => Some(v),
            _ => None,
        })
        .collect();
    assert_eq!(vias.len(), 1);
    let v = vias[0];
    assert_eq!(v.track.start, pos);
    assert_eq!(v.width(kicad_pcb::PcbLayerId::FCu), mm(0.5), "via diameter lost:\n{text}");
    assert_eq!(v.drill_value(), Some(mm(0.24)), "via drill lost:\n{text}");
    assert_eq!(v.layer_pair(), (Some(kicad_pcb::PcbLayerId::FCu), Some(kicad_pcb::PcbLayerId::BCu)));
    assert_eq!(v.track.connected.net_code, 2);
}
