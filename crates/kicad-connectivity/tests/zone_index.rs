//! Equivalence of the connectivity acceleration structures with the original
//! linear-scan engine, and of the ratsnest-free build with the full build.
//!
//! * `CN_RTREE` candidate discovery (`connectivity_rtree.rs`) and the
//!   `CN_ZONE_LAYER::m_rTree` island indexes (`zone_layer_index.rs`) must not
//!   change a single connection: the indexed build and
//!   `ConnectivityAlgo::build_reference` (every index disabled) must produce
//!   the same connection graph and propagated nets, and every zone predicate
//!   must agree pair by pair (`ConnectivityAlgo::verify_zone_index`).
//! * `ConnectivityData::build_without_ratsnest` must answer every
//!   graph/net query like `ConnectivityData::build`, and after
//!   `ensure_ratsnest` produce the identical ratsnest.
//!
//! Corpus: the same master-format QA/demo boards as `tests/corpus.rs`. Extra
//! (large) boards can be checked with
//! `KICAD_CONN_EQUIV_BOARDS=/a.kicad_pcb:/b.kicad_pcb cargo test --release
//! -p kicad-connectivity --test zone_index -- --ignored`.

use std::path::{Path, PathBuf};

use kicad_connectivity::{
    BoardItemRef, ConnectivityAlgo, ConnectivityData, IsolatedIslands, EXCLUDE_ZONES,
};
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

const CORPUS_ROOTS: [&str; 2] = [
    "/root/workspace/kicad/qa/data/pcbnew",
    "/root/workspace/kicad/demos",
];

fn collect_rec(dir: &Path, min: u64, max: u64, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rec(&path, min, max, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("kicad_pcb") {
            if let Ok(md) = entry.metadata() {
                if (min..=max).contains(&md.len()) {
                    out.push(path);
                }
            }
        }
    }
}

/// The parseable corpus boards (`tests/corpus.rs` selection), or `None` if the
/// C++ tree is absent.
fn corpus_boards() -> Option<Vec<(PathBuf, Board)>> {
    if !Path::new(CORPUS_ROOTS[0]).is_dir() {
        eprintln!("C++ tree not available; skipping");
        return None;
    }
    let mut paths = Vec::new();
    for root in CORPUS_ROOTS {
        collect_rec(Path::new(root), 3_000, 1_200_000, &mut paths);
    }
    paths.sort();
    paths.truncate(45);
    Some(paths.into_iter().filter_map(|p| load(&p).map(|b| (p, b))).collect())
}

fn load(path: &Path) -> Option<Board> {
    let bytes = std::fs::read(path).ok()?;
    parse_board_bytes(&bytes, &path.to_string_lossy()).ok()
}

fn extra_boards() -> Vec<(PathBuf, Board)> {
    let Some(list) = std::env::var_os("KICAD_CONN_EQUIV_BOARDS") else {
        eprintln!("KICAD_CONN_EQUIV_BOARDS not set; skipping");
        return Vec::new();
    };
    std::env::split_paths(&list)
        .map(|p| {
            let b = load(&p).unwrap_or_else(|| panic!("cannot load {p:?}"));
            (p, b)
        })
        .collect()
}

/// Indexed vs reference build: identical items, connection lists and
/// propagated nets.
fn check_graph(path: &Path, board: &Board) -> usize {
    let mut fast = ConnectivityAlgo::build(board);
    fast.propagate_nets();
    let mut slow = ConnectivityAlgo::build_reference(board);
    slow.propagate_nets();
    assert_eq!(fast.list.items.len(), slow.list.items.len(), "{path:?}: item count");
    let mut links = 0;
    for (id, (a, b)) in fast.list.items.iter().zip(&slow.list.items).enumerate() {
        assert_eq!(a.parent, b.parent, "{path:?}: item {id} parent");
        assert_eq!(a.connected, b.connected, "{path:?}: item {id} ({:?}) connections", a.parent);
        links += a.connected.len();
    }
    assert_eq!(fast.list.net_of, slow.list.net_of, "{path:?}: propagated nets");
    links
}

fn check_predicates(path: &Path, board: &Board) -> usize {
    let mut algo = ConnectivityAlgo::build(board);
    algo.verify_zone_index()
        .unwrap_or_else(|e| panic!("{path:?}: zone index disagrees with brute force: {e}"))
}

fn item_refs(board: &Board) -> Vec<BoardItemRef> {
    let mut v = Vec::new();
    for (i, t) in board.tracks.iter().enumerate() {
        v.push(match t {
            TrackItem::Track(_) => BoardItemRef::Track(i),
            TrackItem::Arc(_) => BoardItemRef::Arc(i),
            TrackItem::Via(_) => BoardItemRef::Via(i),
        });
    }
    for (f, fp) in board.footprints.iter().enumerate() {
        for p in 0..fp.pads.len() {
            v.push(BoardItemRef::Pad(f, p));
        }
    }
    v
}

type IslandRow = ((usize, i32), Vec<i32>, Vec<i32>);

fn sorted_islands(
    m: std::collections::HashMap<(usize, PcbLayerId), IsolatedIslands>,
) -> Vec<IslandRow> {
    let mut v: Vec<IslandRow> = m
        .into_iter()
        .map(|((z, l), i)| ((z, l.as_i32()), i.isolated_outlines, i.single_connection_outlines))
        .collect();
    v.sort_by_key(|(k, ..)| *k);
    v
}

/// `build_without_ratsnest` answers like `build`; `ensure_ratsnest` then
/// yields the identical ratsnest.
fn check_lazy_ratsnest(path: &Path, board: &Board) {
    let mut full = ConnectivityData::build(board);
    let mut lazy = ConnectivityData::build_without_ratsnest(board);
    assert_eq!(full.net_count(), lazy.net_count(), "{path:?}: net count");
    let refs = item_refs(board);
    for &r in &refs {
        assert_eq!(full.resolved_net(r), lazy.resolved_net(r), "{path:?}: net of {r:?}");
    }
    // `connected_items` re-runs the cluster search per call: sample the pads.
    for &r in refs.iter().filter(|r| matches!(r, BoardItemRef::Pad(..))).take(40) {
        for flags in [0, EXCLUDE_ZONES] {
            assert_eq!(
                full.connected_items(r, flags),
                lazy.connected_items(r, flags),
                "{path:?}: connected_items({r:?}, {flags})"
            );
        }
    }
    for &r in refs.iter().filter(|r| !matches!(r, BoardItemRef::Pad(..))) {
        assert_eq!(
            full.test_track_endpoint_dangling(r, true),
            lazy.test_track_endpoint_dangling(r, true),
            "{path:?}: dangling {r:?}"
        );
    }
    assert_eq!(
        sorted_islands(full.fill_isolated_islands()),
        sorted_islands(lazy.fill_isolated_islands()),
        "{path:?}: isolated islands"
    );

    lazy.ensure_ratsnest();
    assert_eq!(full.unconnected_count(false), lazy.unconnected_count(false), "{path:?}");
    assert_eq!(full.node_count(-1), lazy.node_count(-1), "{path:?}");
    for net in 0..full.net_count() as i32 {
        let (a, b) = (full.ratsnest_for_net(net), lazy.ratsnest_for_net(net));
        assert_eq!(a.is_some(), b.is_some(), "{path:?}: net {net} presence");
        let (Some(a), Some(b)) = (a, b) else { continue };
        assert_eq!(format!("{:?}", a.nodes), format!("{:?}", b.nodes), "{path:?}: net {net} nodes");
        assert_eq!(
            format!("{:?}", a.rn_edges),
            format!("{:?}", b.rn_edges),
            "{path:?}: net {net} edges"
        );
    }
}

#[test]
fn indexed_connection_search_matches_linear_scan() {
    let Some(boards) = corpus_boards() else { return };
    assert!(boards.len() >= 40, "expected >= 40 corpus boards, found {}", boards.len());
    let links: usize = boards.iter().map(|(p, b)| check_graph(p, b)).sum();
    eprintln!("{} boards, {links} connection-list entries identical", boards.len());
    assert!(links > 1000, "corpus exercised too few connections ({links})");
}

#[test]
fn zone_index_predicates_match_brute_force() {
    let Some(boards) = corpus_boards() else { return };
    let compared: usize = boards.iter().map(|(p, b)| check_predicates(p, b)).sum();
    eprintln!("{} boards, {compared} zone predicate evaluations identical", boards.len());
    assert!(compared > 10_000, "corpus exercised too few zone predicates ({compared})");
}

#[test]
fn ratsnest_free_build_matches_full_build() {
    let Some(boards) = corpus_boards() else { return };
    for (p, b) in &boards {
        check_lazy_ratsnest(p, b);
    }
}

#[test]
#[should_panic(expected = "ratsnest queried but not built")]
fn ratsnest_query_before_ensure_panics() {
    let board = Board::default();
    let data = ConnectivityData::build_without_ratsnest(&board);
    let _ = data.unconnected_count(false);
}

/// Large boards named in `KICAD_CONN_EQUIV_BOARDS` (release mode advised).
#[test]
#[ignore]
fn extra_boards_match_reference() {
    for (p, b) in extra_boards() {
        let links = check_graph(&p, &b);
        let compared = check_predicates(&p, &b);
        check_lazy_ratsnest(&p, &b);
        eprintln!("{p:?}: {links} connection-list entries, {compared} zone predicates identical");
    }
}
