//! Ports of the C++ plot regression tests:
//!
//! * `qa/tests/pcbnew/test_plot_pad_mask.cpp` — issue #24327: the solder
//!   mask of a ROUNDRECT pad must be the Minkowski sum of the pad with the
//!   clearance disk (sides grow by 2·clearance, corner radius by clearance).
//! * `qa/tests/pcbnew/test_plot_edge_cuts_drill_marks.cpp` — issue #24416:
//!   drill marks must not be flashed on layers the pad is not on.

#![allow(clippy::field_reassign_with_default)]

use kicad_core::kiround;
use kicad_math::shape_poly_set::ShapePolySet;
use kicad_math::Vector2I;
use kicad_pcb::board::Board;
use kicad_pcb::footprint::Footprint;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::pad::Pad;
use kicad_pcb::padstack::{PadAttrib, PadShape, ALL_LAYERS};
use kicad_pcb::pcb_plot_params::{DrillMarks, PcbPlotParams, PlotFormat};
use kicad_pcb_plot::item_helpers::pad_set_round_rect_corner_radius;
use kicad_pcb_plot::plot_board_layers::{plot_board_layers, start_plot_board, PlotSheetInfo};
use kicad_pcb_plot::ColorSettings;
use kicad_plot::Plotter;
use kicad_zone_filler::convert_shapes::ErrorLoc;
use kicad_zone_filler::item_transforms::pad_transform_shape_to_polygon;

fn mm(v: f64) -> i32 {
    kicad_core::base_units::PCB_IU_SCALE.mm_to_iu(v)
}

fn roundrect_pad(pad_w: i32, pad_h: i32, radius_ratio: f64) -> Pad {
    let mut pad = Pad::default();
    pad.attribute = PadAttrib::Smd;
    {
        let props = pad.padstack.copper_layer_mut(ALL_LAYERS);
        props.shape.shape = PadShape::Roundrect;
        props.shape.size = Vector2I::new(pad_w, pad_h);
        props.shape.round_rect_radius_ratio = radius_ratio;
    }
    pad.padstack.drill.size = Vector2I::new(0, 0);
    pad.padstack.layer_set = Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::FMask]);
    pad
}

/// `RoundRectMaskMatchesInflatedOutline` (`test_plot_pad_mask.cpp:62`).
#[test]
fn round_rect_mask_matches_inflated_outline() {
    let pad_w = mm(2.0);
    let pad_h = mm(2.0);
    let mask_clearance = mm(1.0);
    let radius_ratio = 0.125;
    let original_radius = kiround(pad_w.min(pad_h) as f64 * radius_ratio);
    let max_error = mm(0.005);

    let mut pad = roundrect_pad(pad_w, pad_h, radius_ratio);

    // Reference outline: TransformShapeToPolygon with the clearance.
    let mut expected = ShapePolySet::new();
    pad_transform_shape_to_polygon(
        &pad,
        PcbLayerId::FMask,
        &mut expected,
        mask_clearance,
        max_error,
        ErrorLoc::Inside,
    );

    // Replicate the fixed plot-path mutation.
    pad.padstack.copper_layer_mut(ALL_LAYERS).shape.size =
        Vector2I::new(pad_w + 2 * mask_clearance, pad_h + 2 * mask_clearance);
    pad_set_round_rect_corner_radius(&mut pad, ALL_LAYERS, original_radius + mask_clearance);

    let mut produced = ShapePolySet::new();
    pad_transform_shape_to_polygon(&pad, PcbLayerId::FMask, &mut produced, 0, max_error, ErrorLoc::Inside);

    let expected_bb = expected.bbox(0);
    let produced_bb = produced.bbox(0);
    assert_eq!(expected_bb.get_width(), produced_bb.get_width());
    assert_eq!(expected_bb.get_height(), produced_bb.get_height());

    let mut diff = expected.clone();
    diff.boolean_subtract(&produced);
    let mut reverse_diff = produced.clone();
    reverse_diff.boolean_subtract(&expected);

    // Tolerance is 1 IU²-equivalent (chord/arc approximation slack)
    let tolerance = (mm(0.001) as f64).powi(2);
    assert!(diff.area().abs() <= tolerance, "diff area {}", diff.area());
    assert!(
        reverse_diff.area().abs() <= tolerance,
        "reverse diff area {}",
        reverse_diff.area()
    );
}

/// `RoundRectGerberMaskApertureHasCorrectRadius`
/// (`test_plot_pad_mask.cpp:118`), adapted: the plotted F.Mask gerber's
/// bounding box and corner-arc radius are read back from the emitted file.
#[test]
fn round_rect_gerber_mask_aperture_has_correct_radius() {
    let pad_w = mm(2.0);
    let pad_h = mm(2.0);
    let mask_clearance = mm(1.0);
    let radius_ratio = 0.125;
    let original_radius = kiround(pad_w.min(pad_h) as f64 * radius_ratio);

    let mut board = Board::default();
    board.design_settings.solder_mask_expansion = 0;

    let mut footprint = Footprint::default();
    footprint.pos = Vector2I::new(mm(50.0), mm(50.0));

    let mut pad = roundrect_pad(pad_w, pad_h, radius_ratio);
    pad.pos = footprint.pos;
    pad.attribute = PadAttrib::Smd;
    pad.padstack.front_mask_props.solder_mask_margin = Some(mask_clearance);
    footprint.pads.push(pad);
    board.footprints.push(footprint);

    let mut opts = PcbPlotParams::default();
    opts.format = PlotFormat::Gerber;
    opts.use_gerber_x2_format = true;
    opts.gerber_disable_apert_macros = true;
    opts.drill_marks = DrillMarks::NoDrillShape;
    opts.plot_drawing_sheet = false;

    let colors = ColorSettings::default_theme();
    let info = PlotSheetInfo { page_name: "1".to_owned(), ..Default::default() };

    let mut plotter = start_plot_board(
        &board,
        &opts,
        PcbLayerId::FMask,
        "test.gts",
        &info,
        &colors,
        "test",
    )
    .expect("plotter");

    plot_board_layers(&board, &mut plotter, &[PcbLayerId::FMask], &opts, &colors);
    assert!(plotter.end_plot());

    let buffer = String::from_utf8_lossy(plotter.output()).to_string();

    // Sample every D02/D01 coordinate to get the plotted region's bbox.
    let mut min_x = i64::MAX;
    let mut max_x = i64::MIN;
    let mut min_y = i64::MAX;
    let mut max_y = i64::MIN;
    let mut coord_count = 0;

    for line in buffer.lines() {
        let Some(rest) = line.strip_prefix('X') else { continue };
        let Some(ypos) = rest.find('Y') else { continue };
        let Ok(x) = rest[..ypos].parse::<i64>() else { continue };
        let rest = &rest[ypos + 1..];
        let Some(dpos) = rest.find('D') else { continue };
        let Ok(y) = rest[..dpos].parse::<i64>() else { continue };

        if !rest.ends_with("D01*") && !rest.ends_with("D02*") {
            continue;
        }

        coord_count += 1;
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }

    assert!(coord_count > 4, "expected region coordinates in:\n{buffer}");

    // The bounding box must be the pad size + 2 * clearance.
    let expected_size = (pad_w + 2 * mask_clearance) as i64;
    let plotted_w = max_x - min_x;
    let plotted_h = max_y - min_y;
    let tol = mm(0.01) as i64;

    assert!((plotted_w - expected_size).abs() <= tol, "width {plotted_w} vs {expected_size}");
    assert!((plotted_h - expected_size).abs() <= tol, "height {plotted_h} vs {expected_size}");

    // KiCad 9.0.2 (plot_board_layers.cpp:545) keeps the radius *ratio* when
    // the mask margin resizes the pad, so the corner radius is
    // ratio * inflated size. (The upstream QA test this was ported from
    // asserts master's issue-24327 behaviour, original_radius + clearance;
    // kicad-rs follows the 9.0.2 oracle.)
    let _ = original_radius;
    let expected_radius = kiround((pad_w + 2 * mask_clearance).min(pad_h + 2 * mask_clearance) as f64 * radius_ratio) as i64;
    let mut top_edge_xs: Vec<i64> = Vec::new();

    for line in buffer.lines() {
        let Some(rest) = line.strip_prefix('X') else { continue };
        let Some(ypos) = rest.find('Y') else { continue };
        let Ok(x) = rest[..ypos].parse::<i64>() else { continue };
        let rest = &rest[ypos + 1..];
        let Some(dpos) = rest.find('D') else { continue };
        let Ok(y) = rest[..dpos].parse::<i64>() else { continue };

        if y == max_y || y == min_y {
            top_edge_xs.push(x);
        }
    }

    let edge_min = top_edge_xs.iter().min().copied().unwrap_or(0);
    let edge_max = top_edge_xs.iter().max().copied().unwrap_or(0);
    let straight = edge_max - edge_min;
    let expected_straight = expected_size - 2 * expected_radius;

    assert!(
        (straight - expected_straight).abs() <= tol,
        "straight edge {straight} vs {expected_straight} (9.0.2 radius-ratio check)"
    );
}

/// `NoDrillFlashesOnEdgeCuts` (`test_plot_edge_cuts_drill_marks.cpp:45`).
#[test]
fn no_drill_flashes_on_edge_cuts() {
    let mut board = Board::default();

    let mut footprint = Footprint::default();
    footprint.pos = Vector2I::new(mm(100.0), mm(100.0));

    let mut pad = Pad::default(); // THT pad, PTH mask: NOT on Edge_Cuts
    pad.pos = footprint.pos;
    {
        let props = pad.padstack.copper_layer_mut(ALL_LAYERS);
        props.shape.shape = PadShape::Circle;
        props.shape.size = Vector2I::new(mm(2.0), mm(2.0));
    }
    pad.padstack.drill.size = Vector2I::new(mm(1.0), mm(1.0));
    pad.padstack.layer_set =
        Lset::all_cu() | Lset::from_layers(&[PcbLayerId::FMask, PcbLayerId::BMask]);
    footprint.pads.push(pad);
    board.footprints.push(footprint);

    let mut opts = PcbPlotParams::default();
    opts.format = PlotFormat::Gerber;
    opts.drill_marks = DrillMarks::FullDrillShape;
    opts.plot_drawing_sheet = false;

    let colors = ColorSettings::default_theme();
    let info = PlotSheetInfo { page_name: "1".to_owned(), ..Default::default() };

    let mut plotter = start_plot_board(
        &board,
        &opts,
        PcbLayerId::EdgeCuts,
        "test.gm1",
        &info,
        &colors,
        "test",
    )
    .expect("plotter");

    plot_board_layers(&board, &mut plotter, &[PcbLayerId::EdgeCuts], &opts, &colors);
    assert!(plotter.end_plot());

    let contents = String::from_utf8_lossy(plotter.output()).to_string();

    let flashes = contents.matches("D03*").count();
    assert_eq!(
        flashes, 0,
        "Edge_Cuts gerber unexpectedly contains {flashes} drill-mark flash(es) (#24416)"
    );
}
