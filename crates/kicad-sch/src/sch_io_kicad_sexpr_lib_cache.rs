//! Load and save sides of `SCH_IO_KICAD_SEXPR_LIB_CACHE`
//! (`eeschema/sch_io/kicad_sexpr/sch_io_kicad_sexpr_lib_cache.cpp`):
//! parse a `.kicad_sym` file, validate the derived-symbol parent links, and
//! write `.kicad_sym` libraries / single `(symbol …)` expressions byte-for-
//! byte like the C++ `Save()` / `SaveSymbol()` paths.
//!
//! Filesystem plumbing (directory libraries, modification-time tracking,
//! the modify hash) is out of scope; the caller hands in / takes away the
//! file bytes.

use std::cmp::Ordering;

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_eda::kicad_io_utils::{format_bool, prettify, FormatMode};
use kicad_eda::units_fmt::{format_angle, format_g};
use kicad_eda::EmbeddedFiles;
use kicad_math::eda_angle::EdaAngle;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::richio::OutputFormatter;
use kicad_sexpr::StringFormatter;

use crate::lib_symbol::LibSymbolDrawing;
use crate::sch_field::{FieldParentKind, SchField};
use crate::sch_io_kicad_sexpr_common::{
    format_arc, format_bezier, format_circle, format_ellipse, format_ellipse_arc, format_fill,
    format_iu, format_iu_pt, format_poly, format_rect, format_segment_as_poly,
};
use crate::sch_io_kicad_sexpr_parser::SchIoKicadSexprParser;
use crate::sch_pin::{SchPin, DEFAULT_PIN_NAME_OFFSET};
use crate::sch_screen::SymbolLibFile;
use crate::sch_text::SchText;
use crate::sch_textbox::SchTextBox;
use crate::template_fieldnames::FieldT;
use crate::LibSymbol;

/// `GetMajorMinorVersion()` (`common/build_version.cpp`) of the pinned
/// master tree (same stamp as the kicad-pcb writer).
pub const GENERATOR_VERSION: &str = "10.99";

/// The result of [`load_symbol_lib`]: the parsed library plus the load
/// metadata the C++ cache tracks.
#[derive(Debug)]
pub struct LoadedSymbolLib {
    /// The parsed library.
    pub file: SymbolLibFile,
    /// `SetFileFormatVersionAtLoad( parser.GetParsedRequiredVersion() )`.
    pub file_format_version_at_load: i32,
    /// `parser.GetParseWarnings()` — symbols that failed to parse were
    /// skipped; a non-empty list sets the C++ cache's parse-error flag
    /// (which blocks saving) and is reported to the user.
    pub warnings: Vec<String>,
}

impl LoadedSymbolLib {
    /// `SCH_IO_KICAD_SEXPR_LIB_CACHE::HasParseError()` analogue.
    pub fn has_parse_error(&self) -> bool {
        !self.warnings.is_empty()
    }
}

/// `SCH_IO_KICAD_SEXPR_LIB_CACHE::Load()` (single-file branch,
/// `sch_io_kicad_sexpr_lib_cache.cpp:74`): `ParseLib` +
/// `updateParentSymbolLinks`.
pub fn load_symbol_lib(input: &[u8], source: impl Into<String>) -> Result<LoadedSymbolLib, Error> {
    let source = source.into();
    let mut parser = SchIoKicadSexprParser::new(input, source.clone());

    let file = parser.parse_lib()?;

    update_parent_symbol_links(&file, &source)?;

    Ok(LoadedSymbolLib {
        file_format_version_at_load: parser.parsed_required_version(),
        warnings: parser.parse_warnings().to_vec(),
        file,
    })
}

/// `SCH_IO_KICAD_SEXPR_LIB_CACHE::LoadSymbol` /
/// `SCH_IO_KICAD_SEXPR::ParseSymbol` — parse a single `(symbol …)`
/// expression (`sch_io_kicad_sexpr.cpp:2134`).
pub fn load_symbol(
    input: &[u8],
    source: impl Into<String>,
    file_version: i32,
) -> Result<Option<LibSymbol>, Error> {
    let mut parser = SchIoKicadSexprParser::new(input, source);
    parser.parse_symbol(file_version)
}

/// `SCH_IO_KICAD_SEXPR_LIB_CACHE::updateParentSymbolLinks()`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:873`).  The Rust model stores the
/// parent by name, so "linking" is a validation pass.
pub fn update_parent_symbol_links(file: &SymbolLibFile, lib_name: &str) -> Result<(), Error> {
    for symbol in &file.symbols {
        if symbol.parent_name.is_empty() {
            continue;
        }

        if file.symbol(&symbol.parent_name).is_none() {
            return Err(Error::Io(format!(
                "No parent for extended symbol {} found in library '{}'",
                symbol.name, lib_name
            )));
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Save side (`sch_io_kicad_sexpr_lib_cache.cpp:209-808`)
// ---------------------------------------------------------------------------

/// `formatLibraryHeader( OUTPUTFORMATTER& )`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:896`).  Like the C++, the *current*
/// format version and generator are always stamped.
pub fn format_library_header(out: &mut dyn OutputFormatter) {
    out.write_str(&format!(
        "(kicad_symbol_lib (version {}) (generator \"kicad_symbol_editor\") \
         (generator_version \"{}\")",
        crate::sch_file_versions::SEXPR_SYMBOL_LIB_FILE_VERSION,
        GENERATOR_VERSION
    ));
}

/// `LIB_SYMBOL::GetInheritanceDepth()` resolved through the owning library
/// (the Rust model stores the parent by name).
pub fn inheritance_depth(file: &SymbolLibFile, symbol: &LibSymbol) -> u32 {
    let mut depth = 0u32;
    let mut current = symbol;

    while !current.parent_name.is_empty() {
        match file.symbol(&current.parent_name) {
            Some(parent) => {
                depth += 1;
                current = parent;

                // Guard against parent cycles (invalid libraries).
                if depth as usize > file.symbols.len() {
                    break;
                }
            }
            None => break,
        }
    }

    depth
}

/// `SCH_IO_KICAD_SEXPR_LIB_CACHE::Save()` (single-file branch,
/// `sch_io_kicad_sexpr_lib_cache.cpp:209`): header, symbols ordered by
/// inheritance depth then name, closing paren — followed by the
/// `PRETTIFIED_FILE_OUTPUTFORMATTER` prettify pass (NORMAL mode).
pub fn save_symbol_lib_to_string(file: &SymbolLibFile) -> String {
    let mut out = StringFormatter::new();

    format_library_header(&mut out);

    let mut ordered: Vec<&LibSymbol> = file.symbols.iter().collect();

    // Library must be ordered by inheritance depth
    // (`sch_io_kicad_sexpr_lib_cache.cpp:249`).
    ordered.sort_by(|a, b| {
        let da = inheritance_depth(file, a);
        let db = inheritance_depth(file, b);

        if da == db {
            a.name.cmp(&b.name)
        } else {
            da.cmp(&db)
        }
    });

    for symbol in ordered {
        save_symbol(symbol, &mut out, None, true);
    }

    out.write_str(")");

    prettify(out.get_string(), FormatMode::Normal)
}

/// The parse-error gate of `SCH_IO_KICAD_SEXPR_LIB_CACHE::Save()`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:217`, issue #22241): a library that
/// loaded with parse errors only carries the symbols *before* the error, so
/// saving it would permanently lose the rest.
pub fn save_loaded_symbol_lib(lib: &LoadedSymbolLib, lib_name: &str) -> Result<String, Error> {
    if lib.has_parse_error() {
        return Err(Error::Io(format!(
            "Cannot save library '{lib_name}' because it had a parse error during loading.\n\n\
             Saving would permanently lose symbols that could not be loaded.\n\
             Please fix the library file manually before saving."
        )));
    }

    Ok(save_symbol_lib_to_string(&lib.file))
}

/// `SCH_IO_KICAD_SEXPR::FormatLibSymbol( LIB_SYMBOL*, OUTPUTFORMATTER& )`
/// (`sch_io_kicad_sexpr.cpp:2147`).
pub fn format_lib_symbol(symbol: &LibSymbol, out: &mut dyn OutputFormatter) {
    save_symbol(symbol, out, None, true);
}

/// [`format_lib_symbol`] through the prettify pass — the bytes a single
/// symbol occupies in a saved library.
pub fn save_lib_symbol_to_string(symbol: &LibSymbol) -> String {
    let mut out = StringFormatter::new();
    format_lib_symbol(symbol, &mut out);
    prettify(out.get_string(), FormatMode::Normal)
}

/// `GetFields( orderedFields )` — fields sorted by ordinal
/// (`lib_symbol.cpp:1510`, `sch_symbol.cpp:1581`; both sort the same way).
/// `sort_by_key` is stable, which fixes the C++ `std::sort` tie order
/// deterministically (ordinals are unique in practice).
pub(crate) fn ordered_fields(fields: &[SchField]) -> Vec<&SchField> {
    let mut ordered: Vec<&SchField> = fields.iter().collect();
    ordered.sort_by_key(|f| f.get_ordinal());
    ordered
}

/// `LIB_SYMBOL::GetUnitDrawItems()` (`lib_symbol.cpp:1986`) plus the
/// `SaveSymbol` ordering: the (unit, body style) groups sorted by key, each
/// group's items collected bucket-major (`LIB_ITEMS_CONTAINER` iteration:
/// shapes, texts, text boxes, pins) and stable-sorted with the virtual
/// `SCH_ITEM::operator<` multiset comparator.  Public so the verification
/// suite can canonicalize a parsed symbol into save order.
pub fn unit_draw_groups(symbol: &LibSymbol) -> Vec<(i32, i32, Vec<&LibSymbolDrawing>)> {
    let mut units: Vec<(i32, i32)> = Vec::new();

    for drawing in &symbol.drawings {
        let key = (drawing.common().unit, drawing.common().body_style);

        if !units.contains(&key) {
            units.push(key);
        }
    }

    units.sort_unstable();

    units
        .into_iter()
        .map(|(unit, body_style)| {
            let mut items: Vec<&LibSymbolDrawing> = Vec::new();

            for bucket in 0..4 {
                for drawing in &symbol.drawings {
                    if drawing.common().unit == unit
                        && drawing.common().body_style == body_style
                        && drawing_bucket(drawing) == bucket
                    {
                        items.push(drawing);
                    }
                }
            }

            items.sort_by(|a, b| cmp_lib_drawings(a, b));

            (unit, body_style, items)
        })
        .collect()
}

/// `EMBEDDED_FILES` as the save path sees it: when fonts are not flagged as
/// embedded the C++ runs `ClearEmbeddedFonts()` before writing
/// (`sch_io_kicad_sexpr_lib_cache.cpp:377`); `EmbedFonts()` itself (the
/// font-outline collection) is a rendering concern and is not ported.
pub fn embedded_files_for_save(files: &EmbeddedFiles) -> EmbeddedFiles {
    let mut out = files.clone();

    if !out.embed_fonts {
        out.files
            .retain(|f| f.file_type != kicad_eda::embedded_files::EmbeddedFileType::Font);
    }

    out
}

/// `SCH_IO_KICAD_SEXPR_LIB_CACHE::SaveSymbol( LIB_SYMBOL*, OUTPUTFORMATTER&,
/// const wxString& aLibName, bool aIncludeData )`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:369`).
pub fn save_symbol(
    symbol: &LibSymbol,
    out: &mut dyn OutputFormatter,
    lib_name: Option<&str>,
    include_data: bool,
) {
    let mut name = out.quotes(&symbol.lib_id.item_name);
    let mut unit_name = symbol.lib_id.item_name.clone();

    if let Some(lib_name) = lib_name {
        if !lib_name.is_empty() {
            name = out.quotes(lib_name);

            // `unitId.Parse( aLibName )`; the wxCHECK2 on failure does
            // nothing, the (partial) item name is used regardless.
            unit_name = match kicad_eda::LibId::parse(lib_name) {
                Ok(id) => id.item_name,
                Err(_) => lib_name.to_owned(),
            };
        }
    }

    if symbol.is_root() {
        out.write_str(&format!("(symbol {name}"));

        if symbol.is_global_power() {
            out.write_str("(power global)");
        } else if symbol.is_local_power() {
            out.write_str("(power local)");
        }

        if symbol.is_multi_body_style() {
            out.write_str("(body_styles ");

            if symbol.demorgan {
                out.write_str("demorgan");
            } else {
                for body_style in &symbol.body_style_names {
                    out.write_str(&format!("{} ", out.quotes(body_style)));
                }
            }

            out.write_str(")");
        }

        if !symbol.symbol.show_pin_numbers {
            out.write_str("(pin_numbers (hide yes))");
        }

        let default_offset = SCH_IU_SCALE.mils_to_iu(DEFAULT_PIN_NAME_OFFSET);

        if symbol.symbol.pin_name_offset != default_offset || !symbol.symbol.show_pin_names {
            out.write_str("(pin_names");

            if symbol.symbol.pin_name_offset != default_offset {
                out.write_str(&format!(
                    "(offset {})",
                    format_iu(symbol.symbol.pin_name_offset)
                ));
            }

            if !symbol.symbol.show_pin_names {
                format_bool(out, "hide", true);
            }

            out.write_str(")");
        }

        format_bool(out, "exclude_from_sim", symbol.symbol.excluded_from_sim);
        format_bool(out, "in_bom", !symbol.symbol.excluded_from_bom);
        format_bool(out, "on_board", !symbol.symbol.excluded_from_board);
        format_bool(out, "in_pos_files", !symbol.symbol.excluded_from_pos_files);

        format_bool(
            out,
            "duplicate_pin_numbers_are_jumpers",
            symbol.duplicate_pin_numbers_are_jumpers,
        );

        if !symbol.jumper_pin_groups.is_empty() {
            out.write_str("(jumper_pin_groups");

            for group in &symbol.jumper_pin_groups {
                out.write_str("(");

                for pad_name in group {
                    out.write_str(&format!("{} ", out.quotes(pad_name)));
                }

                out.write_str(")");
            }

            out.write_str(")");
        }

        for field in ordered_fields(&symbol.fields) {
            save_field(field, out);
        }

        // @todo (C++): the lock status is preserved through a custom
        // "ki_locked" property for now.
        if symbol.units_locked {
            let locked = SchField::new(FieldParentKind::Symbol, FieldT::User, "ki_locked");
            save_field(&locked, out);
        }

        save_dcm_info_as_fields(symbol, out);

        // Save the draw items grouped by units, groups sorted by
        // (unit, bodyStyle); items within each group ordered by the
        // `SCH_ITEM::operator<` multiset (see `unit_draw_groups`).
        for (unit, body_style, items) in unit_draw_groups(symbol) {
            // Add quotes and escape chars like ") to the UTF8 unitName
            // string, then re-open the closing quote for the _N_M suffix.
            let mut quoted = out.quotes(&unit_name);
            quoted.pop(); // Remove last char: the quote ending the string.

            out.write_str(&format!("(symbol {quoted}_{unit}_{body_style}\""));

            // If the unit has a display name, write that.
            if let Some(display_name) = symbol.unit_display_names.get(&unit) {
                out.write_str(&format!("(unit_name {})", out.quotes(display_name)));
            }

            for item in items {
                save_symbol_draw_item(item, out);
            }

            out.write_str(")");
        }

        format_bool(out, "embedded_fonts", symbol.embedded_files.embed_fonts);

        let files = embedded_files_for_save(&symbol.embedded_files);

        if !files.is_empty() {
            files.write_embedded_files(out, include_data);
        }
    } else {
        out.write_str(&format!(
            "(symbol {name} (extends {})",
            out.quotes(&symbol.parent_name)
        ));

        for field in ordered_fields(&symbol.fields) {
            save_field(field, out);
        }

        save_dcm_info_as_fields(symbol, out);

        format_bool(out, "embedded_fonts", symbol.embedded_files.embed_fonts);

        let files = embedded_files_for_save(&symbol.embedded_files);

        if !files.is_empty() {
            files.write_embedded_files(out, include_data);
        }
    }

    out.write_str(")");
}

/// `saveDcmInfoAsFields( LIB_SYMBOL*, OUTPUTFORMATTER& )`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:574`).
fn save_dcm_info_as_fields(symbol: &LibSymbol, out: &mut dyn OutputFormatter) {
    if !symbol.key_words.is_empty() {
        let mut keywords = SchField::new(FieldParentKind::Symbol, FieldT::User, "ki_keywords");
        keywords.text.visible = false;
        keywords.set_text(&symbol.key_words);
        save_field(&keywords, out);
    }

    if !symbol.fp_filters.is_empty() {
        let mut tmp = String::new();

        for filter in &symbol.fp_filters {
            // Spaces are not handled in fp filter names so escape spaces if
            // any (`EscapeString( …, CTX_NO_SPACE )`).
            let curr_filter = filter.replace(' ', "{space}");

            if tmp.is_empty() {
                tmp = curr_filter;
            } else {
                tmp += " ";
                tmp += &curr_filter;
            }
        }

        let mut description =
            SchField::new(FieldParentKind::Symbol, FieldT::User, "ki_fp_filters");
        description.text.visible = false;
        description.set_text(&tmp);
        save_field(&description, out);
    }
}

/// `saveSymbolDrawItem( SCH_ITEM*, OUTPUTFORMATTER& )`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:612`).
fn save_symbol_draw_item(item: &LibSymbolDrawing, out: &mut dyn OutputFormatter) {
    match item {
        LibSymbolDrawing::Shape(shape) => {
            let s = &shape.shape;
            let is_private = shape.common.private;

            use kicad_eda::eda_shape::ShapeT;

            match s.shape {
                ShapeT::Arc => format_arc(
                    out, s, is_private, &s.stroke, s.fill, &s.fill_color, true, None, false,
                ),
                ShapeT::Circle => format_circle(
                    out, s, is_private, &s.stroke, s.fill, &s.fill_color, true, None, false,
                ),
                ShapeT::Rectangle => format_rect(
                    out, s, is_private, &s.stroke, s.fill, &s.fill_color, true, None, false,
                ),
                ShapeT::Bezier => format_bezier(
                    out, s, is_private, &s.stroke, s.fill, &s.fill_color, true, None, false,
                ),
                ShapeT::Poly => format_poly(
                    out, s, is_private, &s.stroke, s.fill, &s.fill_color, true, None, false,
                ),
                ShapeT::Ellipse => format_ellipse(
                    out, s, is_private, &s.stroke, s.fill, &s.fill_color, true, None, false,
                ),
                ShapeT::EllipseArc => format_ellipse_arc(
                    out, s, is_private, &s.stroke, s.fill, &s.fill_color, true, None, false,
                ),
                // NOTE(kicad parity / deviation): the C++ falls into
                // `saveSymbolDrawItem`'s `default:` arm
                // (`sch_io_kicad_sexpr_lib_cache.cpp:654-655`), whose whole
                // body is `UNIMPLEMENTED_FOR( … )` = `wxFAIL_MSG`
                // (`include/macros.h:96`), so nothing is written.  That is
                // only safe for symbols that came from a file (the parser
                // turns `(polyline …)` into POLY at
                // `sch_io_kicad_sexpr_parser.cpp:1882` and never yields
                // SEGMENT); a programmatic author can build one, so we write
                // the equivalent two-point polyline instead of silently
                // dropping the geometry.  See `format_segment_as_poly` for
                // the full citation set.
                ShapeT::Segment => format_segment_as_poly(
                    out, s, is_private, &s.stroke, s.fill, &s.fill_color, true, None, false,
                ),
                // An UNDEFINED shape carries no geometry at all — there is
                // nothing representable to write.  Mirror the C++
                // UNIMPLEMENTED_FOR assertion in debug builds so a bad
                // programmatic construction fails loudly rather than
                // vanishing, and keep the release behaviour (write nothing).
                ShapeT::Undefined => {
                    debug_assert!(
                        false,
                        "SCH_SHAPE with SHAPE_T::UNDEFINED cannot be serialized \
                         (set a concrete ShapeT before saving)"
                    );
                }
            }
        }
        LibSymbolDrawing::Pin(pin) => save_pin(pin, out),
        LibSymbolDrawing::Text(text) => save_text(text, out),
        LibSymbolDrawing::TextBox(text_box) => save_text_box(text_box, out),
    }
}

/// `saveField( SCH_FIELD*, OUTPUTFORMATTER& )`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:679`).  Note the differences from the
/// schematic-side field writer: the Y axis is inverted, the angle is
/// printed with `{:g}` (6 significant digits) and `hide` comes *after*
/// `show_name` / `do_not_autoplace`.
fn save_field(field: &SchField, out: &mut dyn OutputFormatter) {
    let field_name = if field.is_mandatory() {
        crate::template_fieldnames::get_canonical_field_name(field.id)
    } else {
        field.get_name(true)
    };

    let private = if field.common.private { "private " } else { "" };

    out.write_str(&format!(
        "(property {private}{} {} (at {} {} {})",
        out.quotes(&field_name),
        out.quotes(&field.text.text),
        format_iu(field.text.pos.x),
        format_iu(-field.text.pos.y),
        format_g(field.text.attrs.angle.as_degrees(), 6),
    ));

    format_bool(out, "show_name", field.show_name);
    format_bool(out, "do_not_autoplace", !field.allow_autoplace);

    if !field.text.visible {
        format_bool(out, "hide", true);
    }

    field.text.format(out, &SCH_IU_SCALE, 0);
    out.write_str(")");
}

/// `savePin( SCH_PIN*, OUTPUTFORMATTER& )`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:710`).
fn save_pin(pin: &SchPin, out: &mut dyn OutputFormatter) {
    out.write_str(&format!(
        "(pin {} {} (at {} {} {}) (length {})",
        pin.resolved_type(None).canonical_name(),
        pin.resolved_shape(None).token(),
        format_iu(pin.position.x),
        format_iu(-pin.position.y),
        format_angle(EdaAngle::from_degrees(
            pin.resolved_orientation(None).angle_degrees()
        )),
        format_iu(pin.resolved_length(None)),
    ));

    if !pin.resolved_visible(None) {
        format_bool(out, "hide", true);
    }

    // This follows the EDA_TEXT effects formatting for future expansion.
    let name_size = format_iu(pin.name_text_size.unwrap_or(0));
    out.write_str(&format!(
        "(name {} (effects (font (size {name_size} {name_size}))))",
        out.quotes(&pin.name),
    ));

    let num_size = format_iu(pin.num_text_size.unwrap_or(0));
    out.write_str(&format!(
        "(number {} (effects (font (size {num_size} {num_size}))))",
        out.quotes(&pin.number),
    ));

    for alt in pin.alternates.values() {
        // There was a bug somewhere in the alternate pin code that allowed
        // pin alternates with no name to be saved in library symbols.  This
        // strips any invalid alternates just in case that code resurfaces.
        if alt.name.is_empty() {
            continue;
        }

        out.write_str(&format!(
            "(alternate {} {} {})",
            out.quotes(&alt.name),
            alt.pin_type.canonical_name(),
            alt.shape.token(),
        ));
    }

    out.write_str(")");
}

/// `saveText( SCH_TEXT*, OUTPUTFORMATTER& )`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:764`).  Yes, LIB text really is
/// decidegrees even though all the others are degrees.
fn save_text(text: &SchText, out: &mut dyn OutputFormatter) {
    let private = if text.common.private { "private " } else { "" };

    out.write_str(&format!(
        "(text {private}{} (at {} {} {})",
        out.quotes(&text.text.text),
        format_iu(text.text.pos.x),
        format_iu(-text.text.pos.y),
        text.text.attrs.angle.as_tenths_of_a_degree(),
    ));

    text.text.format(out, &SCH_IU_SCALE, 0);
    out.write_str(")");
}

/// `saveTextBox( SCH_TEXTBOX*, OUTPUTFORMATTER& )`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:782`).
fn save_text_box(text_box: &SchTextBox, out: &mut dyn OutputFormatter) {
    let private = if text_box.shape.common.private { "private " } else { "" };

    let pos = text_box.shape.shape.start;
    let size = text_box.shape.shape.end - pos;

    out.write_str(&format!(
        "(text_box {private}{} (at {} {} {}) (size {}) (margins {} {} {} {})",
        out.quotes(&text_box.text.text),
        format_iu(pos.x),
        format_iu(-pos.y),
        format_angle(text_box.text.attrs.angle),
        format_iu_pt(size, true),
        format_iu(text_box.margin_left),
        format_iu(text_box.margin_top),
        format_iu(text_box.margin_right),
        format_iu(text_box.margin_bottom),
    ));

    text_box.shape.shape.stroke.format(out, &SCH_IU_SCALE);
    format_fill(out, text_box.shape.shape.fill, &text_box.shape.shape.fill_color);
    text_box.text.format(out, &SCH_IU_SCALE, 0);
    out.write_str(")");
}

// ---------------------------------------------------------------------------
// Library draw-item save order (`SCH_ITEM::operator<` and friends)
// ---------------------------------------------------------------------------

/// `LIB_ITEMS_CONTAINER` bucket order: the MULTIVECTOR iterates types from
/// `SCH_SHAPE_T` to `SCH_PIN_T` in KICAD_T declaration order
/// (`typeinfo.h`): shape, [field], text, text box, pin.
fn drawing_bucket(drawing: &LibSymbolDrawing) -> i32 {
    match drawing {
        LibSymbolDrawing::Shape(_) => 0,
        LibSymbolDrawing::Text(_) => 1,
        LibSymbolDrawing::TextBox(_) => 2,
        LibSymbolDrawing::Pin(_) => 3,
    }
}

fn sign(value: i64) -> Ordering {
    value.cmp(&0)
}

/// `SCH_ITEM::compare` (`sch_item.cpp:724`) with
/// `EQUALITY` semantics (no uuid tie-break): unit, body style, private,
/// then position unless `skip_pos`.
fn sch_item_compare_base(
    a: &crate::sch_item::SchItemCommon,
    b: &crate::sch_item::SchItemCommon,
    a_pos: kicad_math::vector2d::Vector2I,
    b_pos: kicad_math::vector2d::Vector2I,
    skip_pos: bool,
) -> i64 {
    if a.unit != b.unit {
        return (a.unit - b.unit) as i64;
    }

    if a.body_style != b.body_style {
        return (a.body_style - b.body_style) as i64;
    }

    if a.private != b.private {
        return if a.private { 1 } else { -1 };
    }

    if !skip_pos {
        if a_pos.x != b_pos.x {
            return a_pos.x as i64 - b_pos.x as i64;
        }

        if a_pos.y != b_pos.y {
            return a_pos.y as i64 - b_pos.y as i64;
        }
    }

    0
}

/// `EDA_SHAPE::getPosition()` (`eda_shape.cpp:506`).
fn shape_position(shape: &kicad_eda::eda_shape::EdaShape) -> kicad_math::vector2d::Vector2I {
    use kicad_eda::eda_shape::ShapeT;
    use kicad_math::vector2d::Vector2I;

    match shape.shape {
        // NOTE(kicad parity): ELLIPSE / ELLIPSE_ARC return the ellipse
        // center in C++; the model drops the ellipse payload (parser
        // deviation), so they fall back to (0,0) like `get_center` does.
        ShapeT::Arc | ShapeT::Ellipse | ShapeT::EllipseArc => shape.get_center(),
        ShapeT::Poly => {
            if shape.poly.outline_count() > 0 && shape.poly.outline(0).point_count() > 0 {
                shape.poly.outline(0).cpoint(0)
            } else {
                Vector2I::new(0, 0)
            }
        }
        _ => shape.start,
    }
}

/// `EDA_SHAPE::Compare( const EDA_SHAPE* )` (`common/eda_shape.cpp:2878`).
fn eda_shape_compare(
    a: &kicad_eda::eda_shape::EdaShape,
    b: &kicad_eda::eda_shape::EdaShape,
) -> i64 {
    use kicad_eda::eda_shape::ShapeT;

    const EPSILON: i64 = 2; // Should be enough for rounding errors on calculated items

    macro_rules! test {
        ($a:expr, $b:expr) => {
            if $a != $b {
                return $a as i64 - $b as i64;
            }
        };
    }

    macro_rules! test_e {
        ($a:expr, $b:expr) => {
            if (($a as i64) - ($b as i64)).abs() > EPSILON {
                return $a as i64 - $b as i64;
            }
        };
    }

    macro_rules! test_pt {
        ($a:expr, $b:expr) => {
            test_e!($a.x, $b.x);
            test_e!($a.y, $b.y);
        };
    }

    test_pt!(a.start, b.start);
    test_pt!(a.end, b.end);

    test!(a.shape as i32, b.shape as i32);

    if a.shape == ShapeT::Rectangle {
        test!(a.corner_radius, b.corner_radius);
    } else if a.shape == ShapeT::Arc {
        test_pt!(a.get_arc_mid(), b.get_arc_mid());
    } else if a.shape == ShapeT::Bezier {
        test_pt!(a.bezier_c1, b.bezier_c1);
        test_pt!(a.bezier_c2, b.bezier_c2);
    } else if a.shape == ShapeT::Poly {
        // NOTE(kicad parity): the ELLIPSE branch compares the ellipse
        // payload, which the model does not keep (always equal here).
        test!(a.poly.total_vertices(), b.poly.total_vertices());
    }

    // NOTE(kicad parity): the m_bezierPoints loop compares the flattened
    // bezier cache, which the model does not build (deviation 13) — equal
    // on both sides by construction.

    for outline_idx in 0..a.poly.outline_count().min(b.poly.outline_count()) {
        let oa = a.poly.outline(outline_idx);
        let ob = b.poly.outline(outline_idx);

        for i in 0..oa.point_count().min(ob.point_count()) {
            test_pt!(oa.cpoint(i), ob.cpoint(i));
        }
    }

    test_e!(a.stroke.width, b.stroke.width);
    test!(a.stroke.line_style as i32, b.stroke.line_style as i32);
    test!(a.fill as i32, b.fill as i32);

    0
}

/// `SCH_PIN::compare( const SCH_ITEM&, int aCompareFlags = 0 )`
/// (`sch_pin.cpp:1819`), library-pin branch.
fn pin_compare(a: &SchPin, b: &SchPin) -> i64 {
    // Base compare with EQUALITY | SKIP_TST_POS.
    let base = sch_item_compare_base(
        &a.common,
        &b.common,
        a.position,
        b.position,
        /* skip_pos */ true,
    );

    if base != 0 {
        return base;
    }

    if a.number != b.number {
        // StrNumCmp: sort the same as the pads in the footprint file.
        return kicad_core::string_utils::str_num_cmp(&a.number, &b.number, false) as i64;
    }

    if a.position.x != b.position.x {
        return a.position.x as i64 - b.position.x as i64;
    }

    if a.position.y != b.position.y {
        return a.position.y as i64 - b.position.y as i64;
    }

    // The LIB_SYMBOL-parent branch.
    if a.length != b.length {
        return a.length.unwrap_or(0) as i64 - b.length.unwrap_or(0) as i64;
    }

    if a.orientation != b.orientation {
        return a.orientation as i64 - b.orientation as i64;
    }

    if a.shape != b.shape {
        return a.shape as i64 - b.shape as i64;
    }

    if a.pin_type != b.pin_type {
        return a.pin_type as i64 - b.pin_type as i64;
    }

    if a.hidden != b.hidden {
        return a.hidden.unwrap_or(false) as i64 - b.hidden.unwrap_or(false) as i64;
    }

    if a.num_text_size != b.num_text_size {
        return a.num_text_size.unwrap_or(0) as i64 - b.num_text_size.unwrap_or(0) as i64;
    }

    if a.name_text_size != b.name_text_size {
        return a.name_text_size.unwrap_or(0) as i64 - b.name_text_size.unwrap_or(0) as i64;
    }

    if a.alternates.len() != b.alternates.len() {
        return a.alternates.len() as i64 - b.alternates.len() as i64;
    }

    for (lhs, rhs) in a.alternates.values().zip(b.alternates.values()) {
        match lhs.name.cmp(&rhs.name) {
            Ordering::Less => return -1,
            Ordering::Greater => return 1,
            Ordering::Equal => {}
        }

        if lhs.pin_type != rhs.pin_type {
            return lhs.pin_type as i64 - rhs.pin_type as i64;
        }

        if lhs.shape != rhs.shape {
            return lhs.shape as i64 - rhs.shape as i64;
        }
    }

    0
}

/// `SCH_TEXT::operator<( const SCH_ITEM& )` (`sch_text.cpp:290`) as an
/// `Ordering`.  NOTE(kicad parity): the C++ `GetExcludedFromSim() - other`
/// branch returns a non-zero int converted to `bool`, i.e. "less" in *both*
/// directions whenever the flags differ; the port keeps that (deterministic
/// under a stable merge sort, and unreachable for library texts which never
/// carry the flag).
fn text_cmp(a: &SchText, b: &SchText) -> Ordering {
    if a.common.layer != b.common.layer {
        return (a.common.layer as i32).cmp(&(b.common.layer as i32));
    }

    if a.text.pos.x != b.text.pos.x {
        return a.text.pos.x.cmp(&b.text.pos.x);
    }

    if a.text.pos.y != b.text.pos.y {
        return a.text.pos.y.cmp(&b.text.pos.y);
    }

    if a.excluded_from_sim != b.excluded_from_sim {
        return Ordering::Less;
    }

    a.text.text.cmp(&b.text.text)
}

/// `SCH_TEXTBOX::operator<( const SCH_ITEM& )` (`sch_textbox.cpp:363`) as an
/// `Ordering` (same `excluded_from_sim` caveat as [`text_cmp`]).
fn text_box_cmp(a: &SchTextBox, b: &SchTextBox) -> Ordering {
    if a.shape.common.layer != b.shape.common.layer {
        return (a.shape.common.layer as i32).cmp(&(b.shape.common.layer as i32));
    }

    let pa = shape_position(&a.shape.shape);
    let pb = shape_position(&b.shape.shape);

    if pa.x != pb.x {
        return pa.x.cmp(&pb.x);
    }

    if pa.y != pb.y {
        return pa.y.cmp(&pb.y);
    }

    if a.margin_left != b.margin_left {
        return a.margin_left.cmp(&b.margin_left);
    }

    if a.margin_top != b.margin_top {
        return a.margin_top.cmp(&b.margin_top);
    }

    if a.margin_right != b.margin_right {
        return a.margin_right.cmp(&b.margin_right);
    }

    if a.margin_bottom != b.margin_bottom {
        return a.margin_bottom.cmp(&b.margin_bottom);
    }

    if a.excluded_from_sim != b.excluded_from_sim {
        return Ordering::Less;
    }

    a.text.text.cmp(&b.text.text)
}

/// The `std::multiset<SCH_ITEM*>` comparator from `SaveSymbol`
/// (`sch_io_kicad_sexpr_lib_cache.cpp:525`): the virtual
/// `SCH_ITEM::operator<`.
///
/// NOTE(kicad parity): for shapes the C++ falls through to a uuid
/// tie-break, but library-shape uuids are never serialized (fresh random
/// per load), so the C++ order between *identical* shapes is random per
/// run.  The port drops the uuid tie-break and relies on the stable sort
/// instead — one of the valid C++ outcomes, and deterministic.
pub(crate) fn cmp_lib_drawings(a: &LibSymbolDrawing, b: &LibSymbolDrawing) -> Ordering {
    let bucket_a = drawing_bucket(a);
    let bucket_b = drawing_bucket(b);

    if bucket_a != bucket_b {
        return bucket_a.cmp(&bucket_b);
    }

    match (a, b) {
        (LibSymbolDrawing::Shape(sa), LibSymbolDrawing::Shape(sb)) => {
            // SCH_SHAPE::compare (sch_shape.cpp:576) with the EQUALITY flag
            // forced for the base call.
            let base = sch_item_compare_base(
                &sa.common,
                &sb.common,
                shape_position(&sa.shape),
                shape_position(&sb.shape),
                false,
            );

            if base != 0 {
                return sign(base);
            }

            sign(eda_shape_compare(&sa.shape, &sb.shape))
        }
        (LibSymbolDrawing::Pin(pa), LibSymbolDrawing::Pin(pb)) => sign(pin_compare(pa, pb)),
        (LibSymbolDrawing::Text(ta), LibSymbolDrawing::Text(tb)) => text_cmp(ta, tb),
        (LibSymbolDrawing::TextBox(ta), LibSymbolDrawing::TextBox(tb)) => text_box_cmp(ta, tb),
        _ => Ordering::Equal, // unreachable: buckets matched above
    }
}
