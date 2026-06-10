//! Load-path tests ported from
//! `qa/tests/pcbnew/pcb_io/kicad_sexpr/test_kicad_sexpr.cpp` (the write-path
//! round-trip halves of those tests belong to the writer crate).

use kicad_pcb::board::Board;
use kicad_pcb::board_stackup::BoardStackupItemType;
use kicad_pcb::pcb_io_kicad_sexpr_parser::{ParsedItem, PcbIoKicadSexprParser};
use kicad_pcb::zone_settings::ZoneFillMode;
use kicad_pcb::PcbLayerId;

const DATA: &str = "/root/workspace/kicad/qa/data/pcbnew/plugins/kicad_sexpr";

fn load_board(path: &str) -> Board {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut parser = PcbIoKicadSexprParser::new(&data, path.to_string());
    match parser.parse() {
        Ok(ParsedItem::Board(board)) => *board,
        other => panic!("{path}: {other:?}"),
    }
}

fn parse_board_str(text: &str) -> Result<Board, kicad_sexpr::Error> {
    let mut parser = PcbIoKicadSexprParser::new(text.as_bytes(), "test".to_string());
    parser.parse().map(|item| match item {
        ParsedItem::Board(board) => *board,
        ParsedItem::Footprint(_) => panic!("expected board"),
    })
}

/// `Issue19775_ZoneLayerWildcards` (load half): a zone declared with layer
/// wildcards lands on both outer copper layers, with fills on both.
#[test]
fn issue19775_zone_layer_wildcards() {
    let board = load_board(&format!("{DATA}/Issue19775_ZoneLayers/LayerWildcard.kicad_pcb"));

    assert_eq!(board.zones.len(), 1);

    let z = &board.zones[0];
    assert!(z.layer_set.test(PcbLayerId::FCu) && z.layer_set.test(PcbLayerId::BCu));
    assert!(z.filled_polys_list.get(&PcbLayerId::FCu).unwrap().total_vertices() > 0);
    assert!(z.filled_polys_list.get(&PcbLayerId::BCu).unwrap().total_vertices() > 0);

    // (and the enumerated form)
    let board = load_board(&format!(
        "{DATA}/Issue19775_ZoneLayers/LayerEnumerate.kicad_pcb"
    ));
    assert_eq!(board.zones.len(), 1);
    let z = &board.zones[0];
    assert!(z.layer_set.test(PcbLayerId::FCu) && z.layer_set.test(PcbLayerId::BCu));
}

/// `Issue23125_EmptyZoneDiscarded`: zones with no outline are silently
/// discarded on load.
#[test]
fn issue23125_empty_zone_discarded() {
    let board = load_board(&format!("{DATA}/Issue23125_EmptyZone/EmptyZone.kicad_pcb"));

    // 3 zones in the file: 1 valid, 2 empty (discarded).
    assert_eq!(board.zones.len(), 1);
    assert!(board.zones[0].poly.full_point_count() > 0);
}

/// `ScientificNotationLoading`: coordinates in scientific notation parse.
#[test]
fn scientific_notation_loading() {
    let board = load_board(&format!("{DATA}/ScientificNotation.kicad_pcb"));

    assert_eq!(board.drawings.len(), 1);

    let arc = match &board.drawings[0] {
        kicad_pcb::board::BoardDrawingItem::Shape(s) => s,
        other => panic!("expected a shape, got {other:?}"),
    };

    // The arc's midpoint is at (4.17, -4.5e-05) in file units.
    let mid = arc.shape.get_arc_mid();
    assert_eq!(mid.x, 4_170_000);
    assert_eq!(mid.y, -45);
}

/// `Issue23625_CorruptedStackupCapped`: a corrupted file with thousands of
/// stackup items must not blow up; the parser caps the item count.
#[test]
fn issue23625_corrupted_stackup_capped() {
    let board = load_board(&format!(
        "{DATA}/Issue23625_CorruptedStackup/corrupted_stackup.kicad_pcb"
    ));

    let count = board.design_settings.stackup.list.len();
    assert!(count <= 128, "stackup count {count} > 128");
    assert!(count > 0);
}

/// `Issue24133_DuplicatedStackupNotInflated`: a stackup whose layer sequence
/// is repeated keeps only the first copy.
#[test]
fn issue24133_duplicated_stackup_not_inflated() {
    let board = load_board(&format!(
        "{DATA}/Issue24133_DuplicatedStackup/duplicated_stackup.kicad_pcb"
    ));

    let stackup = &board.design_settings.stackup;
    assert_eq!(stackup.list.len(), 9);

    // A single copy is a standard 1.6 mm two-layer board.
    assert_eq!(stackup.build_board_thickness_from_stackup(), 1_600_000);

    let copper = stackup
        .list
        .iter()
        .filter(|i| i.item_type == BoardStackupItemType::Copper)
        .count();
    assert_eq!(copper, 2);
}

fn thieving_board(version: i32, thieving_block: &str) -> String {
    format!(
        "(kicad_pcb (version {version}) (generator \"test\") (generator_version \"test\")\
         (general (thickness 1.6)) (paper \"A4\")\
         (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal))\
         (zone (net 0) (net_name \"\") (layer \"F.Cu\") \
               (uuid \"00000000-0000-0000-0000-000000000001\")\
               (hatch edge 0.5)\
               (connect_pads (clearance 0))\
               (min_thickness 0.25) (filled_areas_thickness no)\
               (fill yes (mode thieving) (thermal_gap 0.5) (thermal_bridge_width 0.5)\
                     (island_removal_mode 0){thieving_block})\
               (polygon (pts (xy 0 0) (xy 5 0) (xy 5 5) (xy 0 5))))\
         )"
    )
}

/// `CopperThievingZone_RejectedInOldFileVersion`: `(mode thieving)` must be
/// rejected for file versions < 20260513.
#[test]
fn copper_thieving_rejected_in_old_file_version() {
    // 20260512 is the Net Chains release; thieving needs >= 20260513.
    let text = thieving_board(20260512, "");
    assert!(parse_board_str(&text).is_err());
}

/// `CopperThievingZone_RejectsMalformedGeometry`: non-positive size / gap /
/// width keep the constructor defaults.
#[test]
fn copper_thieving_rejects_malformed_geometry() {
    let text = thieving_board(
        20260513,
        "(thieving (type dots) (size -1) (gap 0) (width -5) (stagger no) (orientation 0))",
    );

    let board = parse_board_str(&text).expect("board parses");
    assert_eq!(board.zones.len(), 1);

    let zone = &board.zones[0];
    assert_eq!(zone.fill_mode, ZoneFillMode::CopperThieving);
    assert_eq!(zone.connected.net_code, 0);

    let loaded = &zone.thieving_settings;
    assert!(loaded.element_size > 0);
    assert!(loaded.gap > 0);
    assert!(loaded.line_width > 0);
}
