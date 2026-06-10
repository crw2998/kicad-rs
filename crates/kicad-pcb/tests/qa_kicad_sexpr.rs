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

// ---------------------------------------------------------------------------
// Save-path halves of `test_kicad_sexpr.cpp` (writer crate side).
// ---------------------------------------------------------------------------

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::lset::Lset;
use kicad_pcb::pcb_io_kicad_sexpr::{save_board_to_string, save_footprint_to_string};
use kicad_pcb::zone::Zone;
use kicad_pcb::zone_settings::{ThievingPattern, ThievingSettings};

fn save_and_reload(board: &Board) -> Board {
    let text = save_board_to_string(board);
    parse_board_str(&text).expect("resave parses")
}

fn square_zone_on_f_cu(side_mm: f64) -> Zone {
    let mut zone = Zone::default();
    zone.item.layer = PcbLayerId::FCu;
    zone.layer_set = Lset::from_layers(&[PcbLayerId::FCu]);

    let side = PCB_IU_SCALE.mm_to_iu(side_mm);
    let mut outline = ShapeLineChain::new();
    outline.append(Vector2I::new(0, 0));
    outline.append(Vector2I::new(side, 0));
    outline.append(Vector2I::new(side, side));
    outline.append(Vector2I::new(0, side));
    outline.set_closed(true);
    zone.poly.add_outline(&outline);

    zone
}

/// `Issue19775_ZoneLayerWildcards` ("Round trip layers" half): load the
/// enumerated-layers board, save it, reload, and verify the zone keeps both
/// outer copper layers, both fills, and its F.Cu layer properties.
#[test]
fn issue19775_zone_layers_round_trip() {
    let board = load_board(&format!("{DATA}/Issue19775_ZoneLayers/LayerEnumerate.kicad_pcb"));
    let board = save_and_reload(&board);

    assert_eq!(board.zones.len(), 1);
    let z = &board.zones[0];

    assert!(z.layer_set.test(PcbLayerId::FCu) && z.layer_set.test(PcbLayerId::BCu));
    assert!(
        z.filled_polys_list
            .get(&PcbLayerId::FCu)
            .is_some_and(|p| p.full_point_count() > 0),
        "F.Cu fill must survive the round trip"
    );
    assert!(
        z.filled_polys_list
            .get(&PcbLayerId::BCu)
            .is_some_and(|p| p.full_point_count() > 0),
        "B.Cu fill must survive the round trip"
    );
    assert!(z.layer_properties.contains_key(&PcbLayerId::FCu));
}

/// `FootprintSave_OmitsNetsOnAllBoardConnectedItems` (file-content half):
/// the library save path (CTL_FOR_LIBRARY = CTL_OMIT_PAD_NETS | ...) must
/// not emit a single `(net ...)` token even when the footprint's pad,
/// copper shape and copper zone all carry a real net.
#[test]
#[allow(clippy::field_reassign_with_default)]
fn footprint_save_omits_nets_on_all_board_connected_items() {
    use kicad_eda::eda_shape::ShapeT;
    use kicad_pcb::footprint::{Footprint, FootprintGraphicItem};
    use kicad_pcb::pad::Pad;
    use kicad_pcb::padstack::{PadShape, ALL_LAYERS};
    use kicad_pcb::pcb_shape::PcbShape;

    let mut fp = Footprint {
        fpid: kicad_eda::lib_id::LibId::parse("scratch:test_fp_save_netinfo").unwrap(),
        ..Default::default()
    };

    let mut pad = Pad::default();
    pad.padstack.copper_layer_mut(ALL_LAYERS).shape.shape = PadShape::Circle;
    pad.padstack.copper_layer_mut(ALL_LAYERS).shape.size =
        Vector2I::new(PCB_IU_SCALE.mm_to_iu(1.0), PCB_IU_SCALE.mm_to_iu(1.0));
    pad.connected.net_code = 1;
    fp.pads.push(pad);

    let mut shape = PcbShape::new(ShapeT::Segment);
    shape.item.layer = PcbLayerId::FCu;
    shape.shape.start = Vector2I::new(0, 0);
    shape.shape.end = Vector2I::new(PCB_IU_SCALE.mm_to_iu(5.0), 0);
    shape.connected.net_code = 1;
    fp.drawings.push(FootprintGraphicItem::Shape(shape));

    let mut zone = square_zone_on_f_cu(5.0);
    zone.connected.net_code = 1;
    fp.zones.push(zone);

    let contents = save_footprint_to_string(&fp);
    assert!(!contents.is_empty());
    assert!(
        !contents.contains("(net "),
        "library file must not contain (net ...) tokens:\n{contents}"
    );
}

/// `CopperThievingZone_RoundTrip`: every THIEVING_SETTINGS field plus the
/// netless invariant survives a save/load cycle.
#[test]
fn copper_thieving_zone_round_trip() {
    let mut board = Board::default();

    let mut zone = square_zone_on_f_cu(10.0);
    zone.fill_mode = ZoneFillMode::CopperThieving;
    zone.thieving_settings = ThievingSettings {
        pattern: ThievingPattern::Hatch,
        element_size: PCB_IU_SCALE.mm_to_iu(0.42),
        gap: PCB_IU_SCALE.mm_to_iu(1.27),
        line_width: PCB_IU_SCALE.mm_to_iu(0.35),
        stagger: true,
        orientation: EdaAngle::from_degrees(30.0),
    };
    board.zones.push(zone);

    let read_board = save_and_reload(&board);
    assert_eq!(read_board.zones.len(), 1);

    let loaded = &read_board.zones[0];
    assert_eq!(loaded.fill_mode, ZoneFillMode::CopperThieving);
    assert_eq!(loaded.connected.net_code, 0);

    let s = &loaded.thieving_settings;
    assert_eq!(s.pattern, ThievingPattern::Hatch);
    assert_eq!(s.element_size, PCB_IU_SCALE.mm_to_iu(0.42));
    assert_eq!(s.gap, PCB_IU_SCALE.mm_to_iu(1.27));
    assert_eq!(s.line_width, PCB_IU_SCALE.mm_to_iu(0.35));
    assert!(s.stagger);
    assert_eq!(s.orientation, EdaAngle::from_degrees(30.0));
}

/// `CopperThievingZone_AllPatternsRoundTrip`: each THIEVING_PATTERN value
/// survives the file format (catches keyword-table mistakes affecting one
/// specific pattern).
#[test]
fn copper_thieving_zone_all_patterns_round_trip() {
    for pattern in [ThievingPattern::Dots, ThievingPattern::Squares, ThievingPattern::Hatch] {
        let mut board = Board::default();

        let mut zone = square_zone_on_f_cu(5.0);
        zone.fill_mode = ZoneFillMode::CopperThieving;
        zone.thieving_settings.pattern = pattern;
        board.zones.push(zone);

        let read_board = save_and_reload(&board);
        assert_eq!(read_board.zones.len(), 1, "pattern {pattern:?}");
        assert_eq!(
            read_board.zones[0].thieving_settings.pattern, pattern,
            "pattern {pattern:?}"
        );
    }
}
