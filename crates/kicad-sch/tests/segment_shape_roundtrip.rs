//! Regression tests for the `SHAPE_T::SEGMENT` write path.
//!
//! The C++ writers (`saveSymbolDrawItem`, `saveShape`) hit
//! `UNIMPLEMENTED_FOR( "SEGMENT" )` and write nothing, on the reasoning that
//! the eeschema parser never yields a SEGMENT (a `(polyline …)` token is
//! parsed into `SHAPE_T::POLY`).  That reasoning does not extend to
//! programmatic authors, who can construct a SEGMENT through the ordinary
//! public API — and before this fix such a shape was silently dropped on
//! save, producing a symbol body that renders as nothing at all.
//!
//! A segment is exactly a two-point open polyline, so the writer now emits
//! one; the geometry round-trips back as the two-point `SHAPE_T::POLY` the
//! parser would have produced for an equivalent hand-written file.

use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_math::vector2d::Vector2I;
use kicad_sch::sch_io_kicad_sexpr_lib_cache::{load_symbol_lib, save_symbol_lib_to_string};
use kicad_sch::{
    save_schematic_to_string, LibSymbol, LibSymbolDrawing, SchIoKicadSexprParser, SchItem,
    SchLayerId, SchShape, SchematicFile, SymbolLibFile,
};

const START: Vector2I = Vector2I { x: -2_540_000, y: 1_270_000 };
const END: Vector2I = Vector2I { x: 2_540_000, y: -1_270_000 };

fn segment(layer: SchLayerId) -> SchShape {
    let mut shape = SchShape::new(ShapeT::Segment, layer, 152_400, FillT::NoFill);
    shape.shape.start = START;
    shape.shape.end = END;
    shape
}

/// The points of a two-point POLY, as `(start, end)`.
fn poly_ends(shape: &SchShape) -> (Vector2I, Vector2I) {
    assert_eq!(
        shape.shape.shape,
        ShapeT::Poly,
        "a written segment should come back as a polyline"
    );
    assert_eq!(shape.shape.poly.outline_count(), 1);
    let outline = shape.shape.poly.outline(0);
    let pts: Vec<Vector2I> = outline.cpoints().to_vec();
    assert_eq!(pts.len(), 2, "expected a two-point polyline, got {pts:?}");
    (pts[0], pts[1])
}

/// B1: a `ShapeT::Segment` in a **library symbol** must survive
/// save → load.  Before the fix `save_symbol_lib_to_string` wrote the
/// symbol with an empty body and this assertion failed on the missing
/// drawing.
#[test]
fn lib_symbol_segment_survives_round_trip() {
    let mut symbol = LibSymbol::new("SegmentGlyph");
    symbol
        .drawings
        .push(LibSymbolDrawing::Shape(segment(SchLayerId::Device)));

    let lib = SymbolLibFile {
        symbols: vec![symbol],
        ..SymbolLibFile::default()
    };

    let saved = save_symbol_lib_to_string(&lib);
    assert!(
        saved.contains("polyline"),
        "the segment must be written as a polyline; got:\n{saved}"
    );

    let reloaded = load_symbol_lib(saved.as_bytes(), "segment.kicad_sym").unwrap();
    let symbol = reloaded.file.symbol("SegmentGlyph").expect("symbol lost");

    let shapes: Vec<&SchShape> = symbol
        .drawings
        .iter()
        .filter_map(|d| match d {
            LibSymbolDrawing::Shape(s) => Some(s),
            _ => None,
        })
        .collect();

    assert_eq!(shapes.len(), 1, "the segment body was dropped on save");

    // The library writer inverts Y; the parser inverts it back.
    assert_eq!(poly_ends(shapes[0]), (START, END));
    assert_eq!(shapes[0].shape.stroke.width, 152_400);

    // And the resave is a byte fixpoint (the segment is now a POLY, which
    // the writer already handled).
    assert_eq!(save_symbol_lib_to_string(&reloaded.file), saved);
}

/// B1, schematic side: `save_shape()` had the identical gap, so a
/// `ShapeT::Segment` drawn directly on a sheet was dropped too.
///
/// NOTE(kicad parity): on a *sheet* a two-point `(polyline …)` is a legacy
/// `SCH_LINE`, and both the C++ and this port's parser convert it to one
/// (`sch_io_kicad_sexpr_parser/schematic.rs`, `K::Polyline`).  A two-point
/// `ShapeT::Poly` written by `save_shape()` already round-trips to a
/// `SchItem::Line` for exactly that reason, so a segment doing the same is
/// consistent with the existing writer, not a new quirk.  What matters is
/// that the geometry is no longer discarded.
#[test]
fn schematic_segment_survives_round_trip() {
    let file = SchematicFile {
        items: vec![SchItem::Shape(segment(SchLayerId::Notes))],
        ..SchematicFile::default()
    };

    let saved = save_schematic_to_string(&file);
    assert!(
        saved.contains("polyline"),
        "the segment must be written as a polyline; got:\n{saved}"
    );

    let mut parser = SchIoKicadSexprParser::new(saved.as_bytes(), "segment.kicad_sch");
    let reloaded = parser.parse_schematic().unwrap();

    let lines: Vec<&kicad_sch::SchLine> = reloaded
        .items
        .iter()
        .filter_map(|i| match i {
            SchItem::Line(l) => Some(l),
            _ => None,
        })
        .collect();

    assert_eq!(
        lines.len(),
        1,
        "the segment was dropped on save; items: {:?}",
        reloaded.items.len()
    );
    assert_eq!((lines[0].start, lines[0].end), (START, END));
    assert_eq!(lines[0].stroke.width, 152_400);
    assert_eq!(lines[0].common.layer, SchLayerId::Notes);

    // Pin the equivalence claim: a two-point `ShapeT::Poly` — which the
    // writer already supported — lands in exactly the same place.
    let mut as_poly = SchShape::new(ShapeT::Poly, SchLayerId::Notes, 152_400, FillT::NoFill);
    as_poly.shape.poly.new_outline();
    as_poly.shape.poly.outline_mut(0).append_with_duplication(START, true);
    as_poly.shape.poly.outline_mut(0).append_with_duplication(END, true);
    as_poly.common.uuid = file.items.iter().find_map(|i| match i {
        SchItem::Shape(s) => Some(s.common.uuid),
        _ => None,
    }).unwrap();

    let mut poly_file = SchematicFile {
        uuid: file.uuid,
        ..SchematicFile::default()
    };
    poly_file.items.push(SchItem::Shape(as_poly));

    assert_eq!(
        save_schematic_to_string(&poly_file),
        saved,
        "a SEGMENT must serialize identically to the equivalent two-point POLY"
    );
}
