//! Port of `common/drawing_sheet/ds_data_model_io.cpp`
//! (`DS_DATA_MODEL_IO` / `DS_DATA_MODEL_STRINGIO` /
//! `DS_DATA_MODEL_FILEIO`).
//!
//! The C++ writes the compact form through an `OUTPUTFORMATTER`; the
//! file writer (`DS_DATA_MODEL::Save`) additionally runs
//! `KICAD_FORMAT::Prettify` on the result (`PRETTIFIED_FILE_OUTPUTFORMATTER`)
//! while the string writer (`SaveInString`) does not.

use kicad_eda::{GrTextHAlign, GrTextVAlign};
use kicad_math::util::kiround_i32;
use kicad_sexpr::string_utils::format_double_2_str;
use kicad_sexpr::{quotes, OutputFormatter, StringFormatter};

use crate::ds_data_item::{CornerAnchor, DsDataItem, DsItemKind, PageOption, PointCoord};
use crate::ds_data_model::DsDataModel;
use crate::ds_file_versions::SEXPR_WORKSHEET_FILE_VERSION;
use crate::kicad_io_utils::{format_stream_data, prettify, FormatMode};

/// `GetMajorMinorVersion()` (`common/build_version.cpp`) at the ported
/// commit: `KICAD_MAJOR_MINOR_VERSION` derived from the
/// `KICAD_SEMANTIC_VERSION` "10.99.0-unknown" in `cmake/KiCadVersion.cmake`.
pub const GENERATOR_VERSION: &str = "10.99";

/// `DS_DATA_MODEL::SaveInString( wxString* )`: the compact (non-prettified)
/// serialization of the whole model, including the `(setup ...)` section.
pub fn save_in_string(model: &DsDataModel) -> String {
    let mut out = StringFormatter::new();
    format_sheet(&mut out, model);
    out.into_string()
}

/// `DS_DATA_MODEL::SaveInString( std::vector<DS_DATA_ITEM*>&, wxString* )`:
/// serialize only the given items (no `(setup ...)` section).
pub fn save_items_in_string(model: &DsDataModel, items: &[DsDataItem]) -> String {
    let mut out = StringFormatter::new();

    // DS_DATA_MODEL_IO::Format( DS_DATA_MODEL*, std::vector<DS_DATA_ITEM*>& )
    write_header(&mut out);

    for item in items {
        format_item(&mut out, model, item);
    }

    out.write_str(")");
    out.into_string()
}

/// `DS_DATA_MODEL::Save()`: the exact bytes written to a `.kicad_wks` file
/// (`PRETTIFIED_FILE_OUTPUTFORMATTER`, i.e. `Prettify( ..., NORMAL )`).
pub fn save_file_string(model: &DsDataModel) -> String {
    prettify(&save_in_string(model), FormatMode::Normal)
}

fn write_header(out: &mut dyn OutputFormatter) {
    out.write_str(&format!(
        "(kicad_wks (version {}) (generator \"pl_editor\") (generator_version {})",
        SEXPR_WORKSHEET_FILE_VERSION,
        quotes(GENERATOR_VERSION)
    ));
}

/// `DS_DATA_MODEL_IO::Format( DS_DATA_MODEL* aSheet )`.
fn format_sheet(out: &mut dyn OutputFormatter, sheet: &DsDataModel) {
    write_header(out);

    // Setup

    // Write default values:
    out.write_str("(setup");
    out.write_str(&format!(
        "(textsize {} {})",
        format_double_2_str(sheet.default_text_size.x),
        format_double_2_str(sheet.default_text_size.y)
    ));
    out.write_str(&format!(
        "(linewidth {})",
        format_double_2_str(sheet.default_line_width)
    ));
    out.write_str(&format!(
        "(textlinewidth {})",
        format_double_2_str(sheet.default_text_thickness)
    ));

    // Write margin values
    out.write_str(&format!(
        "(left_margin {})",
        format_double_2_str(sheet.left_margin)
    ));
    out.write_str(&format!(
        "(right_margin {})",
        format_double_2_str(sheet.right_margin)
    ));
    out.write_str(&format!(
        "(top_margin {})",
        format_double_2_str(sheet.top_margin)
    ));
    out.write_str(&format!(
        "(bottom_margin {})",
        format_double_2_str(sheet.bottom_margin)
    ));

    out.write_str(")");

    // Save the graphical items on the drawing sheet
    for item in &sheet.items {
        format_item(out, sheet, item);
    }

    out.write_str(")");
}

/// `DS_DATA_MODEL_IO::Format( DS_DATA_MODEL*, DS_DATA_ITEM* )` dispatch.
fn format_item(out: &mut dyn OutputFormatter, model: &DsDataModel, item: &DsDataItem) {
    match &item.kind {
        DsItemKind::Text(_) => format_text(out, item),
        DsItemKind::Segment | DsItemKind::Rect => format_graphic(out, model, item),
        DsItemKind::Polygons(_) => format_polygon(out, item),
        DsItemKind::Bitmap(_) => format_bitmap(out, item),
    }
}

/// `format( DS_DATA_ITEM_TEXT* )`.
fn format_text(out: &mut dyn OutputFormatter, item: &DsDataItem) {
    let DsItemKind::Text(text) = &item.kind else {
        return;
    };

    out.write_str(&format!("(tbtext {}", quotes(&text.text_base)));
    out.write_str(&format!("(name {})", quotes(&item.name)));

    format_coordinate(out, "pos", &item.pos);
    format_options(out, item);

    if text.orient != 0.0 {
        out.write_str(&format!("(rotate {})", format_double_2_str(text.orient)));
    }

    // Write font info, only if it is not the default setup
    let write_size = text.text_size.x != 0.0 || text.text_size.y != 0.0;
    let write_thickness = item.line_width != 0.0;
    let write_face = text
        .font_face
        .as_ref()
        .is_some_and(|face| !face.is_empty());

    if write_thickness
        || write_size
        || text.bold
        || text.italic
        || write_face
        || text.text_color != kicad_eda::COLOR4D_UNSPECIFIED
    {
        out.write_str("(font");

        if write_face {
            // m_Font->NameAsToken()
            let face = text.font_face.as_deref().unwrap_or("");
            out.write_str(&format!("(face {})", quotes(face)));
        }

        if write_thickness {
            out.write_str(&format!(
                "(linewidth {})",
                format_double_2_str(item.line_width)
            ));
        }

        if write_size {
            out.write_str(&format!(
                "(size {} {})",
                format_double_2_str(text.text_size.x),
                format_double_2_str(text.text_size.y)
            ));
        }

        if text.bold {
            out.write_str(" bold");
        }

        if text.italic {
            out.write_str(" italic");
        }

        if text.text_color != kicad_eda::COLOR4D_UNSPECIFIED {
            out.write_str(&format!(
                "(color {} {} {} {})",
                kiround_i32(text.text_color.r * 255.0),
                kiround_i32(text.text_color.g * 255.0),
                kiround_i32(text.text_color.b * 255.0),
                format_double_2_str(text.text_color.a)
            ));
        }

        out.write_str(")");
    }

    // Write text justification
    if text.hjustify != GrTextHAlign::Left || text.vjustify != GrTextVAlign::Center {
        out.write_str("(justify");

        // Write T_center opt first, because it is also a center for both
        // m_Hjustify and m_Vjustify
        if text.hjustify == GrTextHAlign::Center {
            out.write_str(" center");
        } else if text.hjustify == GrTextHAlign::Right {
            out.write_str(" right");
        }

        if text.vjustify == GrTextVAlign::Top {
            out.write_str(" top");
        } else if text.vjustify == GrTextVAlign::Bottom {
            out.write_str(" bottom");
        }

        out.write_str(")");
    }

    // write constraints
    if text.bounding_box_size.x != 0.0 {
        out.write_str(&format!(
            "(maxlen {})",
            format_double_2_str(text.bounding_box_size.x)
        ));
    }

    if text.bounding_box_size.y != 0.0 {
        out.write_str(&format!(
            "(maxheight {})",
            format_double_2_str(text.bounding_box_size.y)
        ));
    }

    format_repeat_parameters(out, item);

    if !item.info.is_empty() {
        out.write_str(&format!("(comment {})", quotes(&item.info)));
    }

    out.write_str(")");
}

/// `format( DS_DATA_MODEL*, DS_DATA_ITEM* )` (lines and rects).
fn format_graphic(out: &mut dyn OutputFormatter, model: &DsDataModel, item: &DsDataItem) {
    if matches!(item.kind, DsItemKind::Rect) {
        out.write_str("(rect");
    } else {
        out.write_str("(line");
    }

    out.write_str(&format!("(name {})", quotes(&item.name)));

    format_coordinate(out, "start", &item.pos);
    format_coordinate(out, "end", &item.end);
    format_options(out, item);

    if item.line_width != 0.0 && item.line_width != model.default_line_width {
        out.write_str(&format!(
            "(linewidth {})",
            format_double_2_str(item.line_width)
        ));
    }

    format_repeat_parameters(out, item);

    if !item.info.is_empty() {
        out.write_str(&format!("(comment {})", quotes(&item.info)));
    }

    out.write_str(")");
}

/// `format( DS_DATA_ITEM_POLYGONS* )`.
fn format_polygon(out: &mut dyn OutputFormatter, item: &DsDataItem) {
    let DsItemKind::Polygons(poly) = &item.kind else {
        return;
    };

    out.write_str("(polygon");
    out.write_str(&format!("(name {})", quotes(&item.name)));
    format_coordinate(out, "pos", &item.pos);
    format_options(out, item);

    format_repeat_parameters(out, item);

    if !poly.orient.is_zero() {
        out.write_str(&format!(
            "(rotate {})",
            format_double_2_str(poly.orient.as_degrees())
        ));
    }

    if item.line_width != 0.0 {
        out.write_str(&format!(
            "(linewidth {})",
            format_double_2_str(item.line_width)
        ));
    }

    if !item.info.is_empty() {
        out.write_str(&format!("(comment {})", quotes(&item.info)));
    }

    // Write polygon corners list
    for kk in 0..poly.poly_count() {
        out.write_str("(pts");

        // Create current polygon corners list
        let mut ist = poly.poly_index_start(kk);
        let iend = poly.poly_index_end(kk);

        while ist <= iend {
            let Some(pos) = poly.corners.get(ist) else {
                break;
            };

            out.write_str(&format!(
                "(xy {} {})",
                format_double_2_str(pos.x),
                format_double_2_str(pos.y)
            ));

            ist += 1;
        }

        out.write_str(")");
    }

    out.write_str(")");
}

/// `format( DS_DATA_ITEM_BITMAP* )`.
fn format_bitmap(out: &mut dyn OutputFormatter, item: &DsDataItem) {
    let DsItemKind::Bitmap(bitmap) = &item.kind else {
        return;
    };

    // Don't save empty images
    let Some(image_data) = &bitmap.image_data else {
        return;
    };

    out.write_str("(bitmap");
    out.write_str(&format!("(name {})", quotes(&item.name)));
    format_coordinate(out, "pos", &item.pos);
    format_options(out, item);

    out.write_str(&format!("(scale {})", format_double_2_str(bitmap.scale)));

    format_repeat_parameters(out, item);

    if !item.info.is_empty() {
        out.write_str(&format!("(comment {})", quotes(&item.info)));
    }

    // Write image in png readable format
    format_stream_data(out, image_data);

    out.write_str(")"); // Closes bitmap token.
}

/// `formatCoordinate()`.
fn format_coordinate(out: &mut dyn OutputFormatter, token: &str, coord: &PointCoord) {
    out.write_str(&format!(
        "({} {} {}",
        token,
        format_double_2_str(coord.pos.x),
        format_double_2_str(coord.pos.y)
    ));

    match coord.anchor {
        CornerAnchor::RightBottom => {}
        CornerAnchor::LeftTop => out.write_str(" ltcorner"),
        CornerAnchor::LeftBottom => out.write_str(" lbcorner"),
        CornerAnchor::RightTop => out.write_str(" rtcorner"),
    }

    out.write_str(")");
}

/// `formatRepeatParameters()`.
fn format_repeat_parameters(out: &mut dyn OutputFormatter, item: &DsDataItem) {
    if item.repeat_count <= 1 {
        return;
    }

    out.write_str(&format!("(repeat {})", item.repeat_count));

    if item.increment_vector.x != 0.0 {
        out.write_str(&format!(
            "(incrx {})",
            format_double_2_str(item.increment_vector.x)
        ));
    }

    if item.increment_vector.y != 0.0 {
        out.write_str(&format!(
            "(incry {})",
            format_double_2_str(item.increment_vector.y)
        ));
    }

    if item.increment_label != 1 && matches!(item.kind, DsItemKind::Text(_)) {
        out.write_str(&format!("(incrlabel {})", item.increment_label));
    }
}

/// `formatOptions()`.
fn format_options(out: &mut dyn OutputFormatter, item: &DsDataItem) {
    match item.page_option {
        PageOption::FirstPageOnly => out.write_str("(option page1only)"),
        PageOption::SubsequentPages => out.write_str("(option notonpage1)"),
        PageOption::AllPages => {}
    }
}
