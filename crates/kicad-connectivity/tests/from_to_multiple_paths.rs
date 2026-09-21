//! **Behaviour pin (not a bug fix).** What `uniquePathBetweenNodes` keeps when
//! it reports `PS_MULTIPLE_PATHS`.
//!
//! Round 5's route agent flagged that `unique_path_between_nodes` "records the
//! **last** path found and caches its items even when it reports
//! MULTIPLE_PATHS", and asked for a parity check. It was checked against
//! `pcbnew/connectivity/from_to_cache.cpp` at corpus commit
//! `87de73b20bb971b71dcf7f67d54867249acbeb98`: **the port matches the C++**.
//!
//! ```cpp
//! static PATH_STATUS uniquePathBetweenNodes( CN_ITEM* u, CN_ITEM* v, std::vector<CN_ITEM*>& outPath )
//! {
//!     ...
//!     if( last == v )
//!     {
//!         outPath = path;            // <-- assigned BEFORE the multiple-paths return
//!
//!         if( pathFound )
//!             return PS_MULTIPLE_PATHS;
//!
//!         pathFound = true;
//!     }
//!     ...
//! }
//! ```
//!
//! and its only caller keeps those items regardless:
//!
//! ```cpp
//! auto result = uniquePathBetweenNodes( cnFrom, cnTo, upath );
//!
//! if( result == PS_OK )
//!     path.isUnique = true;
//! else
//!     path.isUnique = false;
//!
//! if( result == PS_NO_PATH )
//!     continue;                       // <-- only NO_PATH is dropped
//!
//! for( const CN_ITEM* item : upath )
//!     path.pathItems.insert( item->Parent() );
//!
//! m_ftPaths.push_back( path );
//! ```
//!
//! So on ambiguity the C++ keeps the *second* path that reached the target (the
//! BFS returns as soon as a second one does — it does not run to exhaustion),
//! marks `isUnique = false`, and caches that path's items so
//! `IsOnFromToPath` still answers true for them. The Rust is a line-for-line
//! port of both, so nothing was changed; these tests pin the behaviour so a
//! future "cleanup" cannot silently diverge.
//!
//! Consumers: the only live one is pcbr's `rip --connection` **fallback**
//! (`tools/pcbr/src/route.rs`), which already guards against the over-reach
//! this ambiguity causes. `kicad-drc`'s `fromTo` expression function
//! (`pcbexpr.rs`) is still a stub returning `false`, so the length-matching
//! provider does not consume this yet.

use kicad_connectivity::{BoardItemRef, ConnectivityData, FromToCache};
use kicad_pcb::board::Board;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

const SHELL: &str = r#"(kicad_pcb
	(version 20260603)
	(generator "pcbnew")
	(generator_version "10.99")
	(general (thickness 1.6) (legacy_teardrops no))
	(paper "A4")
	(layers
		(0 "F.Cu" signal)
		(2 "B.Cu" signal)
		(5 "F.SilkS" user "F.Silkscreen")
		(7 "B.SilkS" user "B.Silkscreen")
		(1 "F.Mask" user)
		(3 "B.Mask" user)
		(9 "F.Paste" user)
		(25 "Edge.Cuts" user)
		(31 "F.CrtYd" user "F.Courtyard")
		(29 "B.CrtYd" user "B.Courtyard")
	)
	(setup (pad_to_mask_clearance 0))
	(net 0 "")
	(net 1 "SIG")
	(footprint "Test:Pad"
		(layer "F.Cu")
		(uuid "aaaaaaaa-0000-4000-8000-000000000001")
		(at 10 10)
		(property "Reference" "U1" (at 0 0 0) (layer "F.SilkS")
			(uuid "aaaaaaaa-0000-4000-8000-00000000000r")
			(effects (font (size 1 1) (thickness 0.15))))
		(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
			(net 1 "SIG") (uuid "aaaaaaaa-0000-4000-8000-0000000000p1"))
	)
	(footprint "Test:Pad"
		(layer "F.Cu")
		(uuid "bbbbbbbb-0000-4000-8000-000000000002")
		(at 30 10)
		(property "Reference" "U2" (at 0 0 0) (layer "F.SilkS")
			(uuid "bbbbbbbb-0000-4000-8000-00000000000r")
			(effects (font (size 1 1) (thickness 0.15))))
		(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
			(net 1 "SIG") (uuid "bbbbbbbb-0000-4000-8000-0000000000p1"))
	)
{TRACKS}
)
"#;

fn seg(tag: &str, a: (f64, f64), b: (f64, f64)) -> String {
    format!(
        r#"	(segment (start {} {}) (end {} {}) (width 0.25) (layer "F.Cu") (net 1)
		(uuid "cccccccc-0000-4000-8000-0000000{tag}"))"#,
        a.0, a.1, b.0, b.1
    )
}

fn board_with(tracks: &[String]) -> Board {
    let text = SHELL.replace("{TRACKS}", &tracks.join("\n"));
    parse_board_bytes(text.as_bytes(), "from-to-fixture").expect("fixture parses")
}

/// A single chain U1-1 → U2-1: exactly one path.
fn single_route() -> Board {
    board_with(&[
        seg("00001", (10.0, 10.0), (20.0, 10.0)),
        seg("00002", (20.0, 10.0), (30.0, 10.0)),
    ])
}

/// Two routes between the same two pads, of DIFFERENT segment counts and
/// meeting each pad at points far enough apart not to touch each other.
///
/// Both properties are needed to reach `PS_MULTIPLE_PATHS`, and working that
/// out is most of what this test documents. The BFS prunes a candidate node
/// that appears in ANY currently-queued path, so:
///
/// * if the two routes' end segments touch inside a pad (the ordinary case —
///   two tracks landing on the same pad are connected to each other as well as
///   to the pad), one route's tail gets absorbed into the other's path and the
///   second route never reaches the target: `PS_OK`;
/// * if the routes have equal segment counts, the second route's final hop to
///   the target is pruned because the first route's target-terminated path is
///   still sitting in the queue: `PS_OK` again.
///
/// Only when the first route's target-terminated path has already been POPPED
/// — i.e. the alternative is strictly longer AND disjoint — does a second
/// target-terminated path get enqueued and the status come back
/// `PS_MULTIPLE_PATHS`. Both pads are 1 x 1 mm, so a landing point 0.3 mm off
/// centre is inside the pad but 0.42 mm from the other route's landing point,
/// beyond the two 0.25 mm-wide tracks' touching distance.
///
/// Track indices: 0,1 are the SHORT route; 2,3,4 are the LONG one.
fn looped_route() -> Board {
    board_with(&[
        // short route: 2 segments, landing on the pads' left/right edges
        seg("00001", (10.3, 10.0), (20.0, 5.0)),
        seg("00002", (20.0, 5.0), (29.7, 10.0)),
        // long route: 3 segments, landing on the pads' bottom edges
        seg("00003", (10.0, 10.3), (12.0, 20.0)),
        seg("00004", (12.0, 20.0), (28.0, 20.0)),
        seg("00005", (28.0, 20.0), (30.0, 10.3)),
    ])
}

fn cache_paths(board: &Board) -> (FromToCache, Vec<(bool, usize)>) {
    let mut conn = ConnectivityData::build(board);
    let mut cache = FromToCache::new();
    cache.rebuild(board);
    // `IsOnFromToPath` populates the cache on its first call.
    let _ = cache.is_on_from_to_path(BoardItemRef::Track(0), "U1-1", "U2-1", &mut conn);
    let summary =
        cache.paths().iter().map(|p| (p.is_unique, p.path_items.len())).collect::<Vec<_>>();
    (cache, summary)
}

/// Control: an unambiguous route is `isUnique = true`.
#[test]
fn single_route_is_unique() {
    let board = single_route();
    let (_cache, summary) = cache_paths(&board);
    assert_eq!(summary.len(), 1, "one from/to path cached");
    assert!(summary[0].0, "a single route between the pads must be unique");
    assert!(summary[0].1 >= 4, "path items: both pads + both segments, got {}", summary[0].1);
}

/// **The pin.** With a loop the status is `PS_MULTIPLE_PATHS`, and the C++
/// still caches the (second) path it found: `isUnique = false` but
/// `pathItems` is NOT empty and `IsOnFromToPath` answers true for its members.
#[test]
fn multiple_paths_keeps_the_found_path_and_marks_it_not_unique() {
    let board = looped_route();
    let (cache, summary) = cache_paths(&board);

    assert_eq!(summary.len(), 1, "one from/to path cached");
    assert!(
        !summary[0].0,
        "a loop makes the path ambiguous: FT_PATH::isUnique must be false"
    );
    assert!(
        summary[0].1 > 0,
        "C++ inserts upath's items for every status except PS_NO_PATH, so the \
         ambiguous path's items are cached — this is the behaviour being pinned"
    );

    // Both endpoints are on the kept path (every path from u to v contains them).
    let p = &cache.paths()[0];
    assert!(p.path_items.contains(&p.from), "the 'from' pad is on the kept path");
    assert!(
        p.path_items.contains(&p.to.expect("'to' resolved")),
        "the 'to' pad is on the kept path"
    );

    // The kept path is ONE of the two routes, not their union — and it is the
    // SECOND one the BFS reached the target by (`outPath = path;` runs again
    // just before `return PS_MULTIPLE_PATHS`). Here that is the long route
    // (tracks 2,3,4), not the short one (tracks 0,1).
    assert!(
        p.path_items.contains(&BoardItemRef::Track(2))
            && p.path_items.contains(&BoardItemRef::Track(3))
            && p.path_items.contains(&BoardItemRef::Track(4)),
        "the LAST path found is kept (the long route); got {:?}",
        p.path_items
    );
    assert!(
        !p.path_items.contains(&BoardItemRef::Track(0))
            && !p.path_items.contains(&BoardItemRef::Track(1)),
        "the earlier (short) route is overwritten, not merged; got {:?}",
        p.path_items
    );
    assert_eq!(p.path_items.len(), 5, "two pads + the long route's three segments");
}

/// Two pads with no copper between them: `PS_NO_PATH`, and the C++ `continue`s
/// before `m_ftPaths.push_back( path )`, so nothing is cached at all.
#[test]
fn no_path_caches_nothing() {
    let board = board_with(&[]);
    let (_cache, summary) = cache_paths(&board);
    assert!(summary.is_empty(), "PS_NO_PATH must not cache a path, got {summary:?}");
}

