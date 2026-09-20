//! Port of the *writer* half of
//! `eeschema/sch_io/kicad_sexpr/sch_io_kicad_sexpr.cpp`
//! (`SCH_IO_KICAD_SEXPR::Format( SCH_SHEET* )` and the `save*` methods).
//!
//! The C++ saves through a `PRETTIFIED_FILE_OUTPUTFORMATTER`: the save
//! methods emit a compact token stream and `KICAD_FORMAT::Prettify` (NORMAL
//! mode — `kicad_eda::kicad_io_utils::prettify`) lays it out on `Finish()`.
//! [`save_schematic_to_string`] reproduces the exact bytes the C++ writes to
//! disk (minus the file plumbing).
//!
//! Deliberately not ported (see COVERAGE.md): the load/cache plumbing, the
//! selection/clipboard `Format( SCH_SELECTION* )` overload, the
//! `GroupsSanityCheck` GUI prompt and font embedding (`EmbedFonts`).

use std::collections::BTreeMap;

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_core::kiid::Kiid;
use kicad_eda::eda_shape::ShapeT;
use kicad_eda::kicad_io_utils::{
    format_bool, format_stream_data, format_uuid, prettify, FormatMode,
};
use kicad_eda::units_fmt::{format_angle, format_g};
use kicad_eda::{LineStyle, StrokeParams, COLOR4D_UNSPECIFIED};
use kicad_math::eda_angle::ANGLE_180;
use kicad_sexpr::richio::OutputFormatter;
use kicad_sexpr::{escaped_utf8, StringFormatter};

use crate::layer_ids::SchLayerId;
use crate::sch_bitmap::SchBitmap;
use crate::sch_bus_entry::{BusEntryKind, SchBusEntry};
use crate::sch_field::SchField;
use crate::sch_file_versions::SEXPR_SCHEMATIC_FILE_VERSION;
use crate::sch_group::SchGroup;
use crate::sch_io_kicad_sexpr_common::{
    format_arc, format_bezier, format_circle, format_ellipse, format_ellipse_arc, format_fill,
    format_iu, format_rgba,
};
use crate::sch_io_kicad_sexpr_common::{format_poly, format_rect, format_segment_as_poly};
use crate::sch_io_kicad_sexpr_lib_cache::{
    embedded_files_for_save, ordered_fields, save_symbol as save_lib_symbol_impl,
    GENERATOR_VERSION,
};
use crate::sch_item::AutoplaceAlgo;
use crate::sch_junction::SchJunction;
use crate::sch_label::{SchLabelBase, SpinStyle, TextTypeToken};
use crate::sch_line::SchLine;
use crate::sch_no_connect::SchNoConnect;
use crate::sch_rule_area::SchRuleArea;
use crate::sch_screen::{SchItem, SchNetChain, SchematicFile};
use crate::sch_shape::SchShape;
use crate::sch_sheet::{SchSheet, SchSheetInstance};
use crate::sch_symbol::{PassthroughMode, SchSymbol, SchSymbolInstance, SchVariant};
use crate::sch_table::SchTable;
use crate::sch_text::SchText;
use crate::sch_textbox::SchTextBox;
use crate::symbol::symbol_orientation::{
    SYM_MIRROR_X, SYM_MIRROR_Y, SYM_ORIENT_180, SYM_ORIENT_270, SYM_ORIENT_90,
};
use crate::template_fieldnames::FieldT;
use crate::SchSheetPin;

/// `DEFAULT_SIZE_TEXT` (50 mils) in IU — the field-effects omission gate
/// (`sch_io_kicad_sexpr.cpp:1133`).
fn default_text_size_iu() -> i32 {
    SCH_IU_SCALE.mils_to_iu(kicad_eda::DEFAULT_SIZE_TEXT)
}

// ---------------------------------------------------------------------------
// Save order (`sch_io_kicad_sexpr.cpp:474`)
// ---------------------------------------------------------------------------

/// The `KICAD_T` rank of a schematic item (`include/core/typeinfo.h` —
/// `SCH_SHAPE_T` … `SCH_SHEET_T` declaration order).
pub fn item_type_rank(item: &SchItem) -> i32 {
    match item {
        SchItem::Shape(_) => 0,
        SchItem::Text(_) => 1,
        SchItem::TextBox(_) => 2,
        // SCH_MARKER_T would be 3 but markers are never saved.
        SchItem::Junction(_) => 4,
        SchItem::NoConnect(_) => 5,
        SchItem::BusEntry(e) if e.kind == BusEntryKind::WireToBus => 6,
        SchItem::BusEntry(_) => 7,
        SchItem::Line(_) => 8,
        SchItem::Bitmap(_) => 9,
        SchItem::Table(_) => 10,
        SchItem::Label(_) => 11,
        SchItem::GlobalLabel(_) => 12,
        SchItem::HierLabel(_) => 13,
        SchItem::RuleArea(_) => 14,
        SchItem::DirectiveLabel(_) => 15,
        SchItem::Symbol(_) => 16,
        SchItem::Group(_) => 17,
        SchItem::Sheet(_) => 18,
    }
}

/// The item's `EDA_ITEM::m_Uuid`.
pub fn item_uuid(item: &SchItem) -> Kiid {
    match item {
        SchItem::Symbol(s) => s.common.uuid,
        SchItem::Bitmap(b) => b.common.uuid,
        SchItem::Sheet(s) => s.common.uuid,
        SchItem::Junction(j) => j.common.uuid,
        SchItem::NoConnect(n) => n.common.uuid,
        SchItem::BusEntry(b) => b.common.uuid,
        SchItem::Line(l) => l.common.uuid,
        SchItem::Shape(s) => s.common.uuid,
        SchItem::RuleArea(r) => r.shape.common.uuid,
        SchItem::Text(t) => t.common.uuid,
        SchItem::Label(l) => l.label.text.common.uuid,
        SchItem::GlobalLabel(l) => l.label.text.common.uuid,
        SchItem::HierLabel(l) => l.label.text.common.uuid,
        SchItem::DirectiveLabel(l) => l.label.text.common.uuid,
        SchItem::TextBox(t) => t.shape.common.uuid,
        SchItem::Table(t) => t.common.uuid,
        SchItem::Group(g) => g.common.uuid,
    }
}

/// The `std::multiset` save-order key (`sch_io_kicad_sexpr.cpp:474`):
/// `(Type(), m_Uuid)`.  Sorting stably by this key reproduces the multiset
/// (equal keys keep insertion order).
pub fn save_order_key(item: &SchItem) -> (i32, Kiid) {
    (item_type_rank(item), item_uuid(item))
}

// ---------------------------------------------------------------------------
// Top level
// ---------------------------------------------------------------------------

/// `SCH_IO_KICAD_SEXPR::Format( SCH_SHEET* )` (`sch_io_kicad_sexpr.cpp:438`)
/// for the root sheet of a standalone schematic: the compact (unprettified)
/// token stream.
pub fn format_schematic_to_string(file: &SchematicFile) -> String {
    let mut out = StringFormatter::new();
    let writer = Writer { file };
    writer.format(&mut out);
    out.into_string()
}

/// `SCH_IO_KICAD_SEXPR::SaveSchematicFile` minus the filesystem: the exact
/// bytes the `PRETTIFIED_FILE_OUTPUTFORMATTER` puts on disk.
pub fn save_schematic_to_string(file: &SchematicFile) -> String {
    prettify(&format_schematic_to_string(file), FormatMode::Normal)
}

struct Writer<'a> {
    file: &'a SchematicFile,
}

impl Writer<'_> {
    fn format(&self, out: &mut dyn OutputFormatter) {
        let file = self.file;

        // NOTE(kicad parity): `m_schematic->EmbedFonts()` (when fonts are
        // flagged embedded) needs font outlines and is not ported; files
        // loaded with their fonts already embedded round-trip unchanged.

        out.write_str(&format!(
            "(kicad_sch (version {}) (generator \"eeschema\") (generator_version {})",
            SEXPR_SCHEMATIC_FILE_VERSION,
            out.quotes(GENERATOR_VERSION)
        ));

        format_uuid(out, &file.uuid);

        file.paper.format(out);
        file.title_block.format(out);

        // Save cache library.  `SCH_SCREEN::m_libSymbols` is a
        // `std::map<wxString, LIB_SYMBOL*>` — iterate in key order.
        out.write_str("(lib_symbols");

        let mut lib_symbols: Vec<&(String, crate::LibSymbol)> = file.lib_symbols.iter().collect();
        lib_symbols.sort_by(|a, b| a.0.cmp(&b.0));

        for (lib_item_name, lib_symbol) in lib_symbols {
            save_lib_symbol_impl(lib_symbol, out, Some(lib_item_name), true);
        }

        out.write_str(")");

        // Enforce item ordering: stable sort by (type, uuid) reproduces the
        // C++ multiset.
        let mut items: Vec<&SchItem> = file.items.iter().collect();
        items.sort_by_key(|item| save_order_key(item));

        for item in items {
            match item {
                SchItem::Symbol(symbol) => self.save_symbol(symbol, out),
                SchItem::Bitmap(bitmap) => save_bitmap(bitmap, out),
                SchItem::Sheet(sheet) => save_sheet(sheet, out),
                SchItem::Junction(junction) => save_junction(junction, out),
                SchItem::NoConnect(no_connect) => save_no_connect(no_connect, out),
                SchItem::BusEntry(bus_entry) => save_bus_entry(bus_entry, out),
                SchItem::Line(line) => save_line(line, out),
                SchItem::Shape(shape) => save_shape(shape, out, true),
                SchItem::RuleArea(rule_area) => save_rule_area(rule_area, out),
                SchItem::Text(text) => save_text_or_label(TextOrLabel::Text(text), out),
                SchItem::Label(l) => {
                    save_text_or_label(TextOrLabel::Label(&l.label, TextTypeToken::Label), out)
                }
                SchItem::GlobalLabel(l) => save_text_or_label(
                    TextOrLabel::Label(&l.label, TextTypeToken::GlobalLabel),
                    out,
                ),
                SchItem::HierLabel(l) => save_text_or_label(
                    TextOrLabel::Label(&l.label, TextTypeToken::HierarchicalLabel),
                    out,
                ),
                SchItem::DirectiveLabel(l) => {
                    save_text_or_label(TextOrLabel::Directive(l), out)
                }
                SchItem::TextBox(text_box) => save_text_box(text_box, false, out),
                SchItem::Table(table) => save_table(table, out),
                SchItem::Group(group) => save_group(group, out),
            }
        }

        // Net chains (`sch_io_kicad_sexpr.cpp:558`).  The data model is a
        // single (root) file, which is the sheet the C++ anchors them to.
        for chain in &file.net_chains {
            save_net_chain(chain, out);
        }

        // The C++ writes the sheet's root instance via `saveInstances`; the
        // file model keeps the parsed `(sheet_instances …)` entries.
        save_instances(&file.sheet_instances, out);

        // NOTE(kicad parity): the legacy `(symbol_instances …)` table is
        // load-only — master never writes it back.

        format_bool(out, "embedded_fonts", file.embedded_files.embed_fonts);

        let files = embedded_files_for_save(&file.embedded_files);

        if !files.is_empty() {
            files.write_embedded_files(out, true);
        }

        out.write_str(")");
    }

    /// `saveSymbol( SCH_SYMBOL*, …, false, nullptr )`
    /// (`sch_io_kicad_sexpr.cpp:772`); the clipboard branches are not
    /// ported.
    fn save_symbol(&self, symbol: &SchSymbol, out: &mut dyn OutputFormatter) {
        let orientation = symbol.get_orientation();
        let base_orientation = orientation & !(SYM_MIRROR_X | SYM_MIRROR_Y);

        let angle_degrees = match base_orientation {
            SYM_ORIENT_90 => 90.0,
            SYM_ORIENT_180 => 180.0,
            SYM_ORIENT_270 => 270.0,
            _ => 0.0,
        };

        out.write_str("(symbol");

        // `UseLibIdLookup()` is `m_schLibSymbolName.IsEmpty()`.
        if !symbol.sch_lib_symbol_name.is_empty() {
            out.write_str(&format!(
                "(lib_name {})",
                out.quotes(&symbol.sch_lib_symbol_name)
            ));
        }

        out.write_str(&format!(
            "(lib_id {}) (at {} {} {})",
            out.quotes(&symbol.lib_id.format()),
            format_iu(symbol.pos.x),
            format_iu(symbol.pos.y),
            format_angle(kicad_math::eda_angle::EdaAngle::from_degrees(angle_degrees)),
        ));

        let mirror_x = orientation & SYM_MIRROR_X != 0;
        let mirror_y = orientation & SYM_MIRROR_Y != 0;

        if mirror_x || mirror_y {
            // C++: Print( "(mirror %s %s)", x ? "x" : "", y ? "y" : "" ) —
            // the prettify pass collapses the empty slot.
            let mut mirror = String::from("(mirror");

            if mirror_x {
                mirror.push_str(" x");
            }

            if mirror_y {
                mirror.push_str(" y");
            }

            mirror.push(')');
            out.write_str(&mirror);
        }

        // The symbol unit is always set to the ordinal instance regardless
        // of the current sheet instance to prevent file churn.  The C++
        // resolves the ordinal sheet path through the live hierarchy; for
        // a standalone file the ordinal path of the root screen is the
        // file's own uuid, and the no-ordinal-path fallback is the first
        // instance (`sch_io_kicad_sexpr.cpp:831-862`).
        let ordinal_instance: Option<&SchSymbolInstance> = symbol
            .instances
            .iter()
            .find(|inst| inst.path.0.len() == 1 && inst.path.0[0] == self.file.uuid)
            .or_else(|| symbol.instances.first());

        // NOTE(kicad parity): with no instance data at all the C++ writes
        // the SCH_SYMBOL_INSTANCE defaults (unit 1); the port keeps the
        // symbol's own unit so instance-less legacy files stay lossless.
        let unit = ordinal_instance.map_or(symbol.common.unit, |inst| inst.unit);

        out.write_str(&format!("(unit {unit})"));
        out.write_str(&format!("(body_style {})", symbol.common.body_style));

        format_bool(out, "exclude_from_sim", symbol.symbol.excluded_from_sim);
        format_bool(out, "in_bom", !symbol.symbol.excluded_from_bom);
        format_bool(out, "on_board", !symbol.symbol.excluded_from_board);
        format_bool(out, "in_pos_files", !symbol.symbol.excluded_from_pos_files);
        format_bool(out, "dnp", symbol.symbol.dnp);

        // Persist passthrough mode as enum string for tri-state support,
        // but omit when DEFAULT to avoid file churn.
        match symbol.passthrough_mode {
            PassthroughMode::Default => {}
            PassthroughMode::Block => out.write_str("(passthrough block)"),
            PassthroughMode::Force => out.write_str("(passthrough force)"),
        }

        if symbol.common.is_locked {
            format_bool(out, "locked", true);
        }

        if matches!(
            symbol.common.fields_autoplaced,
            AutoplaceAlgo::Auto | AutoplaceAlgo::Manual
        ) {
            format_bool(out, "fields_autoplaced", true);
        }

        format_uuid(out, &symbol.common.uuid);

        // The instance fields are always set to the default (ordinal)
        // instance regardless of the sheet instance to prevent file churn.
        let ordinal_reference: Option<&str> = if symbol.instances.is_empty() {
            None
        } else {
            // `ordinalInstance.m_Reference` starts out as the prefix.
            Some(ordinal_instance.map_or(symbol.prefix.as_str(), |inst| inst.reference.as_str()))
        };

        for field in ordered_fields(&symbol.fields) {
            if field.id == FieldT::Reference {
                if let Some(reference) = ordinal_reference {
                    let mut replaced = field.clone();
                    replaced.text.text = reference.to_owned();
                    save_field(&replaced, out);
                    continue;
                }
            }

            save_field(field, out);
        }

        for pin in &symbol.pins {
            // There was a bug introduced somewhere in the original
            // alternated pin code that would set the alternate pin to the
            // default pin name.  Clearing the alternate pin resolves this.
            let base_name = symbol
                .lib_symbol
                .as_deref()
                .and_then(|lib| {
                    lib.drawings.iter().find_map(|d| match d {
                        crate::LibSymbolDrawing::Pin(lp) if lp.number == pin.number => {
                            Some(lp.name.as_str())
                        }
                        _ => None,
                    })
                })
                .unwrap_or("");

            out.write_str(&format!("(pin {}", out.quotes(&pin.number)));
            format_uuid(out, &pin.common.uuid);

            if pin.alt.is_empty() || pin.alt == base_name {
                out.write_str(")");
            } else {
                out.write_str(&format!("(alternate {}))", out.quotes(&pin.alt)));
            }
        }

        if !symbol.instances.is_empty() {
            // Group by project: the first (real) sheet KIID; the C++
            // orphan-instance pruning needs the live sheet list and is not
            // portable to a standalone file.
            let mut project_instances: BTreeMap<Kiid, Vec<&SchSymbolInstance>> = BTreeMap::new();

            for instance in &symbol.instances {
                // During a check-point save, the symbol might not yet have
                // instance data.  Just skip it.
                if instance.path.0.is_empty() {
                    continue;
                }

                project_instances
                    .entry(instance.path.0[0])
                    .or_default()
                    .push(instance);
            }

            out.write_str("(instances");

            for instances in project_instances.values_mut() {
                // Sort project instances by KIID_PATH.
                instances.sort_by(|a, b| a.path.cmp(&b.path));

                // NOTE(kicad parity): the C++ writes the *live* project
                // name for current-project groups; the standalone model
                // keeps the name stored in the instance.
                let project_name = &instances[0].project_name;

                out.write_str(&format!("(project {}", out.quotes(project_name)));

                for instance in instances.iter() {
                    out.write_str(&format!(
                        "(path {} (reference {}) (unit {})",
                        out.quotes(&instance.path.as_string()),
                        out.quotes(&instance.reference),
                        instance.unit,
                    ));

                    for variant in instance.variants.values() {
                        save_symbol_variant(variant, symbol, out);
                    }

                    out.write_str(")"); // Closes `path` token.
                }

                out.write_str(")"); // Closes `project`.
            }

            out.write_str(")"); // Closes `instances`.
        }

        out.write_str(")"); // Closes `symbol`.
    }
}

/// One `(variant …)` clause of a symbol instance
/// (`sch_io_kicad_sexpr.cpp:1061`).
fn save_symbol_variant(variant: &SchVariant, symbol: &SchSymbol, out: &mut dyn OutputFormatter) {
    out.write_str(&format!("(variant (name {})", out.quotes(&variant.name)));

    if variant.dnp != symbol.symbol.dnp {
        format_bool(out, "dnp", variant.dnp);
    }

    if variant.excluded_from_sim != symbol.symbol.excluded_from_sim {
        format_bool(out, "exclude_from_sim", variant.excluded_from_sim);
    }

    if variant.excluded_from_bom != symbol.symbol.excluded_from_bom {
        format_bool(out, "in_bom", !variant.excluded_from_bom);
    }

    if variant.excluded_from_board != symbol.symbol.excluded_from_board {
        format_bool(out, "on_board", !variant.excluded_from_board);
    }

    if variant.excluded_from_pos_files != symbol.symbol.excluded_from_pos_files {
        format_bool(out, "in_pos_files", !variant.excluded_from_pos_files);
    }

    for (name, value) in &variant.fields {
        out.write_str(&format!(
            "(field (name {}) (value {}))",
            out.quotes(name),
            out.quotes(value)
        ));
    }

    out.write_str(")"); // Closes `variant` token.
}

/// `saveField( SCH_FIELD* )` (`sch_io_kicad_sexpr.cpp:1105`).
fn save_field(field: &SchField, out: &mut dyn OutputFormatter) {
    // Always write the canonical, language-neutral name (issue #24403).
    let field_name = field.get_canonical_name();

    let private = if field.common.private { "private " } else { "" };

    out.write_str(&format!(
        "(property {private}{} {} (at {} {} {})",
        out.quotes(&field_name),
        out.quotes(&field.text.text),
        format_iu(field.text.pos.x),
        format_iu(field.text.pos.y),
        format_angle(field.text.attrs.angle),
    ));

    if !field.text.visible {
        format_bool(out, "hide", true);
    }

    format_bool(out, "show_name", field.show_name);
    format_bool(out, "do_not_autoplace", !field.allow_autoplace);

    if !field.text.is_default_formatting() || field.text.attrs.size.y != default_text_size_iu() {
        field.text.format(out, &SCH_IU_SCALE, 0);
    }

    out.write_str(")"); // Closes `property` token.
}

/// `saveBitmap( const SCH_BITMAP& )` (`sch_io_kicad_sexpr.cpp:1142`).
fn save_bitmap(bitmap: &SchBitmap, out: &mut dyn OutputFormatter) {
    let image = &bitmap.reference_image;

    out.write_str(&format!(
        "(image (at {} {})",
        format_iu(image.pos.x),
        format_iu(image.pos.y)
    ));

    if image.image_scale != 1.0 {
        out.write_str(&format!("(scale {})", format_g(image.image_scale, 6)));
    }

    format_uuid(out, &bitmap.common.uuid);

    if bitmap.common.is_locked {
        format_bool(out, "locked", true);
    }

    format_stream_data(out, &image.data);

    out.write_str(")"); // Closes image token.
}

/// `saveSheet( SCH_SHEET*, const SCH_SHEET_LIST& )`
/// (`sch_io_kicad_sexpr.cpp:1183`).
fn save_sheet(sheet: &SchSheet, out: &mut dyn OutputFormatter) {
    out.write_str(&format!(
        "(sheet (at {} {}) (size {} {})",
        format_iu(sheet.pos.x),
        format_iu(sheet.pos.y),
        format_iu(sheet.size.x),
        format_iu(sheet.size.y),
    ));

    format_bool(out, "exclude_from_sim", sheet.excluded_from_sim);
    format_bool(out, "in_bom", !sheet.excluded_from_bom);
    format_bool(out, "on_board", !sheet.excluded_from_board);
    format_bool(out, "dnp", sheet.dnp);

    if sheet.common.is_locked {
        format_bool(out, "locked", true);
    }

    if matches!(
        sheet.common.fields_autoplaced,
        AutoplaceAlgo::Auto | AutoplaceAlgo::Manual
    ) {
        format_bool(out, "fields_autoplaced", true);
    }

    let stroke = StrokeParams::new(sheet.border_width, LineStyle::Solid, sheet.border_color);
    stroke.format(out, &SCH_IU_SCALE);

    out.write_str(&format!(
        "(fill (color {}))",
        format_rgba(&sheet.background_color)
    ));

    format_uuid(out, &sheet.common.uuid);

    // Raw field order (no ordinal sort here, unlike symbols).
    for field in &sheet.fields {
        save_field(field, out);
    }

    for pin in &sheet.pins {
        save_sheet_pin(pin, out);
    }

    // Save all sheet instances here except the root sheet instance.
    let sheet_instances: Vec<&SchSheetInstance> = sheet
        .instances
        .iter()
        .filter(|inst| !inst.path.0.is_empty())
        .collect();

    if !sheet_instances.is_empty() {
        out.write_str("(instances");

        let mut last_project_uuid: Option<Kiid> = None;
        let mut in_project_clause = false;

        for (i, instance) in sheet_instances.iter().enumerate() {
            // NOTE(kicad parity): the orphaned-instance pruning
            // (`GetSheetPathByKIIDPath`) needs the live sheet list and is
            // not portable to a standalone file; all instances are kept.

            if last_project_uuid != Some(instance.path.0[0]) {
                // NOTE(kicad parity): stored project name instead of the
                // live `Project().GetProjectName()`.
                last_project_uuid = Some(instance.path.0[0]);
                out.write_str(&format!(
                    "(project {}",
                    out.quotes(&instance.project_name)
                ));
                in_project_clause = true;
            }

            out.write_str(&format!(
                "(path {} (page {})",
                out.quotes(&instance.path.as_string()),
                out.quotes(&instance.page_number),
            ));

            for variant in instance.variants.values() {
                save_sheet_variant(variant, sheet, out);
            }

            out.write_str(")"); // Closes `path` token.

            if in_project_clause
                && (i + 1 == sheet_instances.len()
                    || last_project_uuid != Some(sheet_instances[i + 1].path.0[0]))
            {
                out.write_str(")"); // Closes `project` token.
                in_project_clause = false;
            }
        }

        out.write_str(")"); // Closes `instances` token.
    }

    out.write_str(")"); // Closes sheet token.
}

/// One `(variant …)` clause of a sheet instance
/// (`sch_io_kicad_sexpr.cpp:1319`) — note sheets only persist
/// dnp / exclude_from_sim / in_bom overrides.
fn save_sheet_variant(variant: &SchVariant, sheet: &SchSheet, out: &mut dyn OutputFormatter) {
    out.write_str(&format!("(variant (name {})", out.quotes(&variant.name)));

    if variant.dnp != sheet.dnp {
        format_bool(out, "dnp", variant.dnp);
    }

    if variant.excluded_from_sim != sheet.excluded_from_sim {
        format_bool(out, "exclude_from_sim", variant.excluded_from_sim);
    }

    if variant.excluded_from_bom != sheet.excluded_from_bom {
        format_bool(out, "in_bom", !variant.excluded_from_bom);
    }

    for (name, value) in &variant.fields {
        out.write_str(&format!(
            "(field (name {}) (value {}))",
            out.quotes(name),
            out.quotes(value)
        ));
    }

    out.write_str(")"); // Closes `variant` token.
}

/// The sheet-pin block of `saveSheet` (`sch_io_kicad_sexpr.cpp:1226`).
fn save_sheet_pin(pin: &SchSheetPin, out: &mut dyn OutputFormatter) {
    out.write_str(&format!(
        "(pin {} {} (at {} {} {})",
        escaped_utf8(&pin.label.text.text.text),
        pin.label.shape.token(),
        format_iu(pin.label.text.text.pos.x),
        format_iu(pin.label.text.text.pos.y),
        format_angle(kicad_math::eda_angle::EdaAngle::from_degrees(
            pin.side.angle_degrees()
        )),
    ));

    format_uuid(out, &pin.label.text.common.uuid);

    // `pin->Format( m_out, 0 )` — the EDA_TEXT effects block.
    pin.label.text.text.format(out, &SCH_IU_SCALE, 0);

    out.write_str(")"); // Closes pin token.
}

/// `saveJunction( SCH_JUNCTION* )` (`sch_io_kicad_sexpr.cpp:1361`).
fn save_junction(junction: &SchJunction, out: &mut dyn OutputFormatter) {
    out.write_str(&format!(
        "(junction (at {} {}) (diameter {}) (color {})",
        format_iu(junction.pos.x),
        format_iu(junction.pos.y),
        format_iu(junction.diameter),
        format_rgba(&junction.color),
    ));

    format_uuid(out, &junction.common.uuid);

    if junction.common.is_locked {
        format_bool(out, "locked", true);
    }

    out.write_str(")");
}

/// `saveNoConnect( SCH_NO_CONNECT* )` (`sch_io_kicad_sexpr.cpp:1386`).
fn save_no_connect(no_connect: &SchNoConnect, out: &mut dyn OutputFormatter) {
    out.write_str(&format!(
        "(no_connect (at {} {})",
        format_iu(no_connect.pos.x),
        format_iu(no_connect.pos.y)
    ));

    format_uuid(out, &no_connect.common.uuid);

    if no_connect.common.is_locked {
        format_bool(out, "locked", true);
    }

    out.write_str(")");
}

/// `saveBusEntry( SCH_BUS_ENTRY_BASE* )` (`sch_io_kicad_sexpr.cpp:1405`).
fn save_bus_entry(bus_entry: &SchBusEntry, out: &mut dyn OutputFormatter) {
    // Bus to bus entries are converted to bus line segments.
    if bus_entry.kind == BusEntryKind::BusToBus {
        let mut bus_entry_line =
            SchLine::new(bus_entry.pos, SchLayerId::Bus);
        bus_entry_line.end = bus_entry.end();
        save_line(&bus_entry_line, out);
        return;
    }

    out.write_str(&format!(
        "(bus_entry (at {} {}) (size {} {})",
        format_iu(bus_entry.pos.x),
        format_iu(bus_entry.pos.y),
        format_iu(bus_entry.size.x),
        format_iu(bus_entry.size.y),
    ));

    bus_entry.stroke.format(out, &SCH_IU_SCALE);
    format_uuid(out, &bus_entry.common.uuid);

    if bus_entry.common.is_locked {
        format_bool(out, "locked", true);
    }

    out.write_str(")");
}

/// `saveShape( SCH_SHAPE* )` (`sch_io_kicad_sexpr.cpp:1439`).
/// `write_locked` is false when called from `saveRuleArea` (rule areas
/// handle `locked` at their own level).
fn save_shape(shape: &SchShape, out: &mut dyn OutputFormatter, write_locked: bool) {
    let s = &shape.shape;
    let locked = write_locked && shape.common.is_locked;
    let uuid = Some(&shape.common.uuid);

    match s.shape {
        ShapeT::Arc => format_arc(
            out, s, false, &s.stroke, s.fill, &s.fill_color, false, uuid, locked,
        ),
        ShapeT::Circle => format_circle(
            out, s, false, &s.stroke, s.fill, &s.fill_color, false, uuid, locked,
        ),
        ShapeT::Rectangle => format_rect(
            out, s, false, &s.stroke, s.fill, &s.fill_color, false, uuid, locked,
        ),
        ShapeT::Bezier => format_bezier(
            out, s, false, &s.stroke, s.fill, &s.fill_color, false, uuid, locked,
        ),
        ShapeT::Poly => format_poly(
            out, s, false, &s.stroke, s.fill, &s.fill_color, false, uuid, locked,
        ),
        ShapeT::Ellipse => format_ellipse(
            out, s, false, &s.stroke, s.fill, &s.fill_color, false, uuid, locked,
        ),
        ShapeT::EllipseArc => format_ellipse_arc(
            out, s, false, &s.stroke, s.fill, &s.fill_color, false, uuid, locked,
        ),
        // NOTE(kicad parity / deviation): see `format_segment_as_poly` —
        // `saveShape`'s `default:` arm (`sch_io_kicad_sexpr.cpp:1484-1486`)
        // is `UNIMPLEMENTED_FOR( … )` = `wxFAIL_MSG` (`include/macros.h:96`)
        // and nothing else, so the C++ asserts and writes nothing, silently
        // dropping geometry a programmatic author can legitimately build.
        ShapeT::Segment => format_segment_as_poly(
            out, s, false, &s.stroke, s.fill, &s.fill_color, false, uuid, locked,
        ),
        // Nothing representable; assert in debug, no-op in release (C++).
        ShapeT::Undefined => {
            debug_assert!(
                false,
                "SCH_SHAPE with SHAPE_T::UNDEFINED cannot be serialized \
                 (set a concrete ShapeT before saving)"
            );
        }
    }
}

/// `saveRuleArea( SCH_RULE_AREA* )` (`sch_io_kicad_sexpr.cpp:1490`).
fn save_rule_area(rule_area: &SchRuleArea, out: &mut dyn OutputFormatter) {
    out.write_str("(rule_area ");

    if rule_area.shape.common.is_locked {
        format_bool(out, "locked", true);
    }

    format_bool(out, "exclude_from_sim", rule_area.excluded_from_sim);
    format_bool(out, "in_bom", !rule_area.excluded_from_bom);
    format_bool(out, "on_board", !rule_area.excluded_from_board);
    format_bool(out, "dnp", rule_area.dnp);

    save_shape(&rule_area.shape, out, false);

    out.write_str(")");
}

/// `saveLine( SCH_LINE* )` (`sch_io_kicad_sexpr.cpp:1510`).
fn save_line(line: &SchLine, out: &mut dyn OutputFormatter) {
    let line_type = match line.common.layer {
        SchLayerId::Bus => "bus",
        SchLayerId::Wire => "wire",
        // LAYER_NOTES; other layers hit UNIMPLEMENTED_FOR in the C++ and
        // cannot be produced by the parser.
        _ => "polyline",
    };

    out.write_str(&format!(
        "({} (pts (xy {} {}) (xy {} {}))",
        line_type,
        format_iu(line.start.x),
        format_iu(line.start.y),
        format_iu(line.end.x),
        format_iu(line.end.y),
    ));

    line.stroke.format(out, &SCH_IU_SCALE);
    format_uuid(out, &line.common.uuid);

    if line.common.is_locked {
        format_bool(out, "locked", true);
    }

    out.write_str(")");
}

enum TextOrLabel<'a> {
    Text(&'a SchText),
    Label(&'a SchLabelBase, TextTypeToken),
    Directive(&'a crate::SchDirectiveLabel),
}

/// `saveText( SCH_TEXT* )` (`sch_io_kicad_sexpr.cpp:1548`) — the SCH_TEXT /
/// label family.
fn save_text_or_label(item: TextOrLabel<'_>, out: &mut dyn OutputFormatter) {
    let (sch_text, label, token): (&SchText, Option<&SchLabelBase>, TextTypeToken) = match &item {
        TextOrLabel::Text(t) => (t, None, TextTypeToken::Text),
        TextOrLabel::Label(l, token) => (&l.text, Some(l), *token),
        TextOrLabel::Directive(d) => (&d.label.text, Some(&d.label), TextTypeToken::NetclassFlag),
    };

    out.write_str(&format!(
        "({} {}",
        token.token(),
        out.quotes(&sch_text.text.text)
    ));

    if token == TextTypeToken::Text {
        format_bool(out, "exclude_from_sim", sch_text.excluded_from_sim);
    }

    if let TextOrLabel::Directive(directive) = &item {
        out.write_str(&format!("(length {})", format_iu(directive.pin_length)));
    }

    let mut angle = sch_text.text.attrs.angle;

    if let Some(label) = label {
        if matches!(
            token,
            TextTypeToken::GlobalLabel | TextTypeToken::HierarchicalLabel
                | TextTypeToken::NetclassFlag
        ) {
            out.write_str(&format!("(shape {})", label.shape.token()));
        }

        // The angle of the text is always 0 or 90 degrees for readability
        // reasons, but the item itself can have more rotation (-90 and 180
        // deg).
        match label.get_spin_style() {
            SpinStyle::Left | SpinStyle::Bottom => angle += ANGLE_180,
            SpinStyle::Up | SpinStyle::Right => {}
        }
    }

    out.write_str(&format!(
        "(at {} {} {})",
        format_iu(sch_text.text.pos.x),
        format_iu(sch_text.text.pos.y),
        format_angle(angle),
    ));

    if let Some(label) = label {
        if !label.fields.is_empty()
            && matches!(
                sch_text.common.fields_autoplaced,
                AutoplaceAlgo::Auto | AutoplaceAlgo::Manual
            )
        {
            format_bool(out, "fields_autoplaced", true);
        }
    }

    sch_text.text.format(out, &SCH_IU_SCALE, 0);
    format_uuid(out, &sch_text.common.uuid);

    if sch_text.common.is_locked {
        format_bool(out, "locked", true);
    }

    if let Some(label) = label {
        for field in &label.fields {
            save_field(field, out);
        }
    }

    out.write_str(")"); // Closes text token.
}

/// `saveTextBox( SCH_TEXTBOX* )` (`sch_io_kicad_sexpr.cpp:1625`).
fn save_text_box(text_box: &SchTextBox, is_cell: bool, out: &mut dyn OutputFormatter) {
    out.write_str(&format!(
        "({} {}",
        if is_cell { "table_cell" } else { "text_box" },
        out.quotes(&text_box.text.text)
    ));

    format_bool(out, "exclude_from_sim", text_box.excluded_from_sim);

    let pos = text_box.shape.shape.start;
    let size = text_box.shape.shape.end - pos;

    out.write_str(&format!(
        "(at {} {} {}) (size {} {}) (margins {} {} {} {})",
        format_iu(pos.x),
        format_iu(pos.y),
        format_angle(text_box.text.attrs.angle),
        format_iu(size.x),
        format_iu(size.y),
        format_iu(text_box.margin_left),
        format_iu(text_box.margin_top),
        format_iu(text_box.margin_right),
        format_iu(text_box.margin_bottom),
    ));

    if !is_cell {
        text_box.shape.shape.stroke.format(out, &SCH_IU_SCALE);
    }

    format_fill(
        out,
        text_box.shape.shape.fill,
        &text_box.shape.shape.fill_color,
    );
    text_box.text.format(out, &SCH_IU_SCALE, 0);
    format_uuid(out, &text_box.shape.common.uuid);

    if text_box.shape.common.is_locked {
        format_bool(out, "locked", true);
    }

    out.write_str(")");
}

/// The table-cell variant of `saveTextBox` (the C++ uses the dynamic type;
/// span comes from the SCH_TABLECELL subclass).
fn save_table_cell(cell: &crate::SchTableCell, out: &mut dyn OutputFormatter) {
    let text_box = &cell.textbox;

    out.write_str(&format!("(table_cell {}", out.quotes(&text_box.text.text)));

    format_bool(out, "exclude_from_sim", text_box.excluded_from_sim);

    let pos = text_box.shape.shape.start;
    let size = text_box.shape.shape.end - pos;

    out.write_str(&format!(
        "(at {} {} {}) (size {} {}) (margins {} {} {} {})",
        format_iu(pos.x),
        format_iu(pos.y),
        format_angle(text_box.text.attrs.angle),
        format_iu(size.x),
        format_iu(size.y),
        format_iu(text_box.margin_left),
        format_iu(text_box.margin_top),
        format_iu(text_box.margin_right),
        format_iu(text_box.margin_bottom),
    ));

    out.write_str(&format!("(span {} {})", cell.col_span, cell.row_span));

    format_fill(
        out,
        text_box.shape.shape.fill,
        &text_box.shape.shape.fill_color,
    );
    text_box.text.format(out, &SCH_IU_SCALE, 0);
    format_uuid(out, &text_box.shape.common.uuid);

    if text_box.shape.common.is_locked {
        format_bool(out, "locked", true);
    }

    out.write_str(")");
}

/// `saveTable( SCH_TABLE* )` (`sch_io_kicad_sexpr.cpp:1666`); the
/// SKIP_STRUCT clipboard-promotion branch is selection-only and not ported.
fn save_table(table: &SchTable, out: &mut dyn OutputFormatter) {
    out.write_str(&format!("(table (column_count {})", table.col_count));

    out.write_str("(border");
    format_bool(out, "external", table.stroke_external);
    format_bool(out, "header", table.stroke_header_separator);

    if table.stroke_external || table.stroke_header_separator {
        table.border_stroke.format(out, &SCH_IU_SCALE);
    }

    out.write_str(")"); // Close `border` token.

    out.write_str("(separators");
    format_bool(out, "rows", table.stroke_rows);
    format_bool(out, "cols", table.stroke_columns);

    if table.stroke_rows || table.stroke_columns {
        table.separators_stroke.format(out, &SCH_IU_SCALE);
    }

    out.write_str(")"); // Close `separators` token.

    out.write_str("(column_widths");

    for col in 0..table.col_count {
        let width = table.col_widths.get(col as usize).copied().unwrap_or(0);
        out.write_str(&format!(" {}", format_iu(width)));
    }

    out.write_str(")");

    out.write_str("(row_heights");

    for row in 0..table.row_count() {
        let height = table.row_heights.get(row as usize).copied().unwrap_or(0);
        out.write_str(&format!(" {}", format_iu(height)));
    }

    out.write_str(")");

    format_uuid(out, &table.common.uuid);

    if table.common.is_locked {
        format_bool(out, "locked", true);
    }

    out.write_str("(cells");

    for cell in &table.cells {
        save_table_cell(cell, out);
    }

    out.write_str(")"); // Close `cells` token.
    out.write_str(")"); // Close `table` token.
}

/// `saveGroup( SCH_GROUP* )` (`sch_io_kicad_sexpr.cpp:1773`).
fn save_group(group: &SchGroup, out: &mut dyn OutputFormatter) {
    // Don't write empty groups.
    if group.members.is_empty() {
        return;
    }

    out.write_str(&format!("(group {}", out.quotes(&group.name)));

    format_uuid(out, &group.common.uuid);

    if group.common.is_locked {
        format_bool(out, "locked", true);
    }

    if group.has_design_block_link() {
        // NOTE(kicad parity): the C++ prints the lib id into a raw "%s"
        // between literal quotes (no escaping).
        out.write_str(&format!("(lib_id \"{}\")", group.design_block_lib_id.format()));
    }

    let mut member_ids: Vec<String> = group.members.iter().map(|m| m.as_string()).collect();
    member_ids.sort();

    out.write_str("(members");

    for member_id in &member_ids {
        out.write_str(&format!(" {}", out.quotes(member_id)));
    }

    out.write_str(")"); // Close `members` token.
    out.write_str(")"); // Close `group` token.
}

/// The `(net_chain …)` writer (`sch_io_kicad_sexpr.cpp:561-615`).
fn save_net_chain(chain: &SchNetChain, out: &mut dyn OutputFormatter) {
    if !chain.has_terminals() {
        return;
    }

    out.write_str(&format!("(net_chain {}", out.quotes(&chain.name)));

    out.write_str(&format!(
        " (from {} {})",
        out.quotes(&chain.from_ref),
        out.quotes(&chain.from_pin)
    ));
    out.write_str(&format!(
        " (to {} {})",
        out.quotes(&chain.to_ref),
        out.quotes(&chain.to_pin)
    ));

    if !chain.net_class.is_empty() {
        out.write_str(&format!(" (net_class {})", out.quotes(&chain.net_class)));
    }

    if chain.color != COLOR4D_UNSPECIFIED {
        out.write_str(&format!(" (color {})", format_rgba(&chain.color)));
    }

    // Synthetic subgraph names are skipped when persisting the member-net
    // list; the C++ member container is a std::set (sorted, unique).
    let mut persistable_nets: Vec<&String> = chain
        .nets
        .iter()
        .filter(|n| !n.is_empty() && !n.starts_with(SchNetChain::SYNTHETIC_NET_PREFIX))
        .collect();
    persistable_nets.sort();
    persistable_nets.dedup();

    if !persistable_nets.is_empty() {
        out.write_str(" (nets");

        for net in persistable_nets {
            out.write_str(&format!(" {}", out.quotes(net)));
        }

        out.write_str(")");
    }

    out.write_str(")");
}

/// `saveInstances( const std::vector<SCH_SHEET_INSTANCE>& )`
/// (`sch_io_kicad_sexpr.cpp:1806`).
fn save_instances(instances: &[SchSheetInstance], out: &mut dyn OutputFormatter) {
    if instances.is_empty() {
        return;
    }

    out.write_str("(sheet_instances");

    for instance in instances {
        let mut path = instance.path.as_string();

        if path.is_empty() {
            path = "/".to_owned(); // Root path.
        }

        out.write_str(&format!(
            "(path {} (page {}))",
            out.quotes(&path),
            out.quotes(&instance.page_number)
        ));
    }

    out.write_str(")"); // Close sheet instances token.
}
