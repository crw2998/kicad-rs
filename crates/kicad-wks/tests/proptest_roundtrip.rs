//! Property tests: writer/parser fixpoint over randomly generated models.
//!
//! Because the C++ writer canonicalizes (it drops default values, clamps,
//! converts legacy escapes...), an arbitrary in-memory model is not
//! necessarily writable verbatim; the algebraic invariant is that after one
//! write+parse cycle the representation is stable:
//!
//! `parse(write(m))` == `parse(write(parse(write(m))))` (deep equality) and
//! `write(parse(write(m)))` == `write(parse(write(parse(write(m))))) ` (bytes).

use kicad_math::{EdaAngle, Vector2D};
use kicad_wks::ds_data_item::{
    CornerAnchor, DsBitmapProps, DsDataItem, DsItemKind, DsPolyProps, DsTextProps, PageOption,
    PointCoord,
};
use kicad_wks::{prettify, DsDataModel, FormatMode};
use proptest::prelude::*;

fn arb_mm() -> impl Strategy<Value = f64> {
    // Exact dyadic rationals; round-trip exactly through FormatDouble2Str's
    // %.10g (at most 9 significant decimal digits).
    any::<i16>().prop_map(|v| v as f64 / 128.0)
}

fn arb_anchor() -> impl Strategy<Value = CornerAnchor> {
    prop_oneof![
        Just(CornerAnchor::RightBottom),
        Just(CornerAnchor::RightTop),
        Just(CornerAnchor::LeftBottom),
        Just(CornerAnchor::LeftTop),
    ]
}

fn arb_page_option() -> impl Strategy<Value = PageOption> {
    prop_oneof![
        Just(PageOption::AllPages),
        Just(PageOption::FirstPageOnly),
        Just(PageOption::SubsequentPages),
    ]
}

fn arb_coord() -> impl Strategy<Value = PointCoord> {
    (arb_mm(), arb_mm(), arb_anchor())
        .prop_map(|(x, y, anchor)| PointCoord::new(Vector2D::new(x, y), anchor))
}

// '%' is excluded: the parser unconditionally applies the (lossy, C++
// parity) legacy `%X` variable conversion to tbtext strings.
fn arb_string() -> impl Strategy<Value = String> {
    proptest::string::string_regex("[a-zA-Z0-9 _(){}\"\\\\~.${}-]{0,16}").unwrap()
}

fn arb_common(kind: DsItemKind) -> impl Strategy<Value = DsDataItem> {
    (
        arb_string(),
        arb_string(),
        arb_coord(),
        arb_coord(),
        arb_mm(),
        0..150i32,
        arb_mm(),
        arb_mm(),
        any::<i16>(),
        arb_page_option(),
    )
        .prop_map(
            move |(name, info, pos, end, line_width, repeat, incrx, incry, incrlabel, opt)| {
                let mut item = DsDataItem::new(kind.clone());
                item.name = name;
                item.info = info;
                item.pos = pos;
                item.end = end;
                item.line_width = line_width;
                item.repeat_count = repeat;
                item.increment_vector = Vector2D::new(incrx, incry);
                item.increment_label = incrlabel as i32;
                item.page_option = opt;
                item
            },
        )
}

fn arb_text_item() -> impl Strategy<Value = DsDataItem> {
    (
        arb_common(DsItemKind::Segment),
        arb_string(),
        arb_mm(),
        0..3i32,
        0..3i32,
        any::<bool>(),
        any::<bool>(),
        proptest::option::of("[A-Za-z][A-Za-z0-9 ]{0,8}"),
        (arb_mm(), arb_mm()),
        proptest::option::of((0u8..=255, 0u8..=255, 0u8..=255, 0u8..=100)),
        (arb_mm(), arb_mm()),
    )
        .prop_map(
            |(mut item, base, orient, hj, vj, italic, bold, face, size, color, bbox)| {
                use kicad_eda::{GrTextHAlign, GrTextVAlign};

                let mut text = DsTextProps {
                    text_base: base,
                    orient,
                    hjustify: match hj {
                        0 => GrTextHAlign::Left,
                        1 => GrTextHAlign::Center,
                        _ => GrTextHAlign::Right,
                    },
                    vjustify: match vj {
                        0 => GrTextVAlign::Top,
                        1 => GrTextVAlign::Center,
                        _ => GrTextVAlign::Bottom,
                    },
                    italic,
                    bold,
                    font_face: face,
                    text_size: Vector2D::new(size.0, size.1),
                    bounding_box_size: Vector2D::new(bbox.0, bbox.1),
                    ..DsTextProps::default()
                };

                if let Some((r, g, b, a)) = color {
                    text.text_color.r = r as f64 / 255.0;
                    text.text_color.g = g as f64 / 255.0;
                    text.text_color.b = b as f64 / 255.0;
                    text.text_color.a = a as f64 / 100.0;
                }

                item.kind = DsItemKind::Text(Box::new(text));
                item
            },
        )
}

fn arb_poly_item() -> impl Strategy<Value = DsDataItem> {
    (
        arb_common(DsItemKind::Segment),
        arb_mm(),
        proptest::collection::vec(proptest::collection::vec((arb_mm(), arb_mm()), 1..5), 1..4),
    )
        .prop_map(|(mut item, rot, contours)| {
            let mut poly = DsPolyProps {
                orient: EdaAngle::from_degrees(rot),
                ..DsPolyProps::default()
            };

            for contour in contours {
                for (x, y) in contour {
                    poly.append_corner(Vector2D::new(x, y));
                }
                poly.close_contour();
            }

            poly.set_bounding_box();
            item.kind = DsItemKind::Polygons(poly);
            item
        })
}

fn arb_bitmap_item() -> impl Strategy<Value = DsDataItem> {
    (
        arb_common(DsItemKind::Segment),
        1u32..400,
        proptest::collection::vec(any::<u8>(), 1..80),
    )
        .prop_map(|(mut item, scale, data)| {
            item.kind = DsItemKind::Bitmap(DsBitmapProps {
                scale: scale as f64 / 100.0,
                image_data: Some(data),
            });
            item
        })
}

fn arb_item() -> impl Strategy<Value = DsDataItem> {
    prop_oneof![
        arb_common(DsItemKind::Segment),
        arb_common(DsItemKind::Rect),
        arb_text_item(),
        arb_poly_item(),
        arb_bitmap_item(),
    ]
}

fn arb_model() -> impl Strategy<Value = DsDataModel> {
    (
        proptest::collection::vec(arb_item(), 0..8),
        arb_mm(),
        (arb_mm(), arb_mm()),
        arb_mm(),
        (arb_mm(), arb_mm(), arb_mm(), arb_mm()),
    )
        .prop_map(|(items, lw, ts, tlw, margins)| {
            let mut model = DsDataModel::new();
            model.items = items;
            model.default_line_width = lw;
            model.default_text_size = Vector2D::new(ts.0, ts.1);
            model.default_text_thickness = tlw;
            model.left_margin = margins.0;
            model.right_margin = margins.1;
            model.top_margin = margins.2;
            model.bottom_margin = margins.3;
            model
        })
}

fn parse(input: &str) -> DsDataModel {
    let mut model = DsDataModel::new();
    model
        .parse_layout_bytes(input.as_bytes(), "proptest", false)
        .expect("writer output must parse");
    model
}

proptest! {
    #[test]
    fn write_parse_reaches_fixpoint(model in arb_model()) {
        let w1 = model.save_in_string();
        let m1 = parse(&w1);
        let w2 = m1.save_in_string();
        let m2 = parse(&w2);
        let w3 = m2.save_in_string();

        prop_assert_eq!(&m1, &m2, "models diverge between write cycles");
        prop_assert_eq!(&w2, &w3, "compact serialization is not a fixpoint");

        // The prettified (file) form must describe the same model and also
        // reach a byte fixpoint.
        let f2 = prettify(&w2, FormatMode::Normal);
        let m3 = parse(&f2);
        prop_assert_eq!(&m1, &m3, "prettified form parses differently");
        prop_assert_eq!(&f2, &m3.save_file_string(), "file serialization is not a fixpoint");
    }
}
