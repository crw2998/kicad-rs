//! Where a violation that names a ZONE says the problem is.
//!
//! `ZONE::GetPosition()` (`pcbnew/zone.cpp:527`, corpus commit
//! `87de73b20bb971b71dcf7f67d54867249acbeb98`) is:
//!
//! ```cpp
//! VECTOR2I ZONE::GetPosition() const
//! {
//!     if( m_Poly->OutlineCount() == 0 || m_Poly->TotalVertices() == 0 )
//!         return VECTOR2I( 0, 0 );
//!
//!     return GetCornerPosition( 0 );
//! }
//! ```
//!
//! — the first corner of the zone OUTLINE. For a board-sized ground pour that
//! is one arbitrary corner of the pour; pcbr's generated pours start at the
//! board origin, so it is literally `(0, 0)`, tens of millimetres from any
//! actual breach. Round 5 saw six `clearance` / `solder_mask_bridge`
//! violations on a real routed board reporting
//! `{"what":"Zone [GND] on F.Cu","x":0.0,"y":0.0}`: correct per the C++, and
//! useless to an agent that has to go and fix the copper.
//!
//! `run_all::to_resolved` therefore anchors a zone affected item at the point
//! of the zone's own geometry nearest the violation marker — the same
//! anchor-fidelity deviation already made for `PCB_TRACK`, whose
//! `GetPosition()` is its start endpoint (pcbr §4.3/§5.4).

use kicad_drc::drc_item::DrcCode;
use kicad_drc::drc_rule::Severity;
use kicad_drc::report::ResolvedViolation;
use kicad_drc::run_all::{run_all_drc, DrcRunOptions, DrcUnits};
use kicad_pcb::board::Board;

/// A 2-layer board with a GND pour whose outline's FIRST CORNER is the board
/// origin `(0, 0)` and whose filled area sits far away in the bottom-right,
/// plus one `SIG` track running 0.1 mm from the fill edge (default clearance
/// 0.2 mm → one `clearance` violation).
///
/// Fill: the rectangle (20, 10) → (39, 29). Track: y = 9.8, width 0.2, so its
/// edge is at y = 9.9 and the gap to the fill edge at y = 10 is 0.1 mm.
const BOARD: &str = r#"(kicad_pcb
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
		(25 "Edge.Cuts" user)
		(31 "F.CrtYd" user "F.Courtyard")
		(29 "B.CrtYd" user "B.Courtyard")
		(35 "F.Fab" user)
		(33 "B.Fab" user)
	)
	(setup (pad_to_mask_clearance 0))
	(net 0 "")
	(net 1 "GND")
	(net 2 "SIG")
	(segment (start 25 9.8) (end 35 9.8) (width 0.2) (layer "F.Cu") (net 2)
		(uuid "aaaaaaaa-1111-4111-8111-111111111111"))
	(zone
		(net 1)
		(net_name "GND")
		(layer "F.Cu")
		(uuid "bbbbbbbb-2222-4222-8222-222222222222")
		(hatch edge 0.5)
		(connect_pads (clearance 0.2))
		(min_thickness 0.2)
		(fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5) (island_removal_mode 0))
		(polygon
			(pts (xy 0 0) (xy 40 0) (xy 40 30) (xy 0 30))
		)
		(filled_polygon
			(layer "F.Cu")
			(pts (xy 20 10) (xy 39 10) (xy 39 29) (xy 20 29))
		)
	)
)
"#;

fn board() -> Board {
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(BOARD.as_bytes(), "zone-anchor")
        .expect("synthetic board parses")
}

fn run(board: &Board) -> Vec<ResolvedViolation> {
    let mask = Severity::Error as u32 | Severity::Warning as u32 | Severity::Exclusion as u32;
    let opts = DrcRunOptions {
        units: DrcUnits::Mm,
        report_all_track_errors: true,
        check_parity: false,
        board_path: None,
        severity_mask: mask,
        quick: false,
        zone_connections: None,
        providers: kicad_drc::run_all::DrcProviderSet::ALL,
    };
    run_all_drc(board, None, None, &opts).expect("drc runs").violations
}

/// The fixture's zone really does have `GetPosition() == (0, 0)`: this is the
/// C++-correct answer, which is exactly why reporting it is useless.
#[test]
fn fixture_zone_get_position_is_the_origin() {
    let b = board();
    let z = &b.zones[0];
    assert_eq!(z.poly.outline_count(), 1);
    assert_eq!(z.poly.outline(0).cpoint(0), kicad_math::vector2d::Vector2I::new(0, 0));
}

/// **Regression (round 6, M5 item 1).** A `clearance` violation involving a
/// zone must name a position an agent can act on — the copper edge at the
/// breach, not the pour's arbitrary corner-0 (here the origin).
///
/// Before the fix this asserted `(0.0, 0.0)` for the zone's affected item.
#[test]
fn clearance_against_a_zone_is_anchored_at_the_breach_not_at_corner_zero() {
    let v = run(&board());
    let clearances: Vec<&ResolvedViolation> =
        v.iter().filter(|x| x.item.code == DrcCode::Clearance).collect();
    assert_eq!(
        clearances.len(),
        1,
        "expected exactly one clearance violation, got {:?}",
        v.iter().map(|x| (x.item.code, x.item.error_message())).collect::<Vec<_>>()
    );

    let zone_item = clearances[0]
        .affected
        .iter()
        .find(|a| a.description.starts_with("Zone "))
        .expect("the clearance violation names the zone");

    assert_eq!(
        zone_item.description, "Zone [GND] on F.Cu",
        "ZONE::GetItemDescription"
    );

    // NOT the origin — that is the failure this test pins.
    assert!(
        zone_item.pos != (0.0, 0.0),
        "zone affected item reported at the origin: {:?}",
        zone_item.pos
    );

    // The breach is the fill's top edge (y = 10 mm) under the track, which
    // spans x = 25..35 mm.
    let (x, y) = zone_item.pos;
    assert!(
        (y - 10.0).abs() < 0.05,
        "zone anchor should sit on the fill edge at y = 10 mm, got {y}"
    );
    assert!(
        (25.0..=35.0).contains(&x),
        "zone anchor should sit under the offending track (x in 25..35 mm), got {x}"
    );
}

/// The zone's own geometry is what we anchor to: the reported point must lie
/// on the filled area's boundary, not be the marker position copied over.
#[test]
fn zone_anchor_lies_on_the_zones_own_fill_boundary() {
    let b = board();
    let v = run(&b);
    let clearance = v.iter().find(|x| x.item.code == DrcCode::Clearance).expect("clearance");
    let zone_item = clearance
        .affected
        .iter()
        .find(|a| a.description.starts_with("Zone "))
        .expect("zone affected item");

    let fill = b.zones[0]
        .filled_polys_list
        .get(&kicad_pcb::layer_ids::PcbLayerId::FCu)
        .expect("fill on F.Cu");

    // Distance from the reported point to the fill outline must be ~0.
    let p = kicad_math::vector2d::Vector2I::new(
        (zone_item.pos.0 * 1_000_000.0).round() as i32,
        (zone_item.pos.1 * 1_000_000.0).round() as i32,
    );
    let chain = fill.outline(0);
    let mut best = i64::MAX;
    for si in 0..chain.segment_count() {
        let seg = chain.segment(si);
        let d = seg.distance(p) as i64;
        best = best.min(d);
    }
    assert!(best <= 1_000, "reported point is {best} nm off the fill boundary");
}
