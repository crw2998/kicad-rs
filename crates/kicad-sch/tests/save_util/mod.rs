//! Shared helpers for the writer (`SCH_IO_KICAD_SEXPR` save path)
//! verification suite: corpus collection, parse/save wrappers, the
//! model-equality normalization rules and a field-localizing deep-diff
//! (same methodology as `kicad-pcb/tests/save_util`).
//!
//! Not a test target itself; included with `mod save_util;` from the
//! integration tests (each binary uses a subset of the helpers).
#![allow(dead_code)]

use std::fmt::Debug;
use std::path::{Path, PathBuf};

use kicad_core::kiid::Kiid;
use kicad_eda::EmbeddedFiles;
use kicad_sch::sch_io_kicad_sexpr::save_order_key;
use kicad_sch::sch_io_kicad_sexpr_lib_cache::{
    embedded_files_for_save, unit_draw_groups, GENERATOR_VERSION,
};
use kicad_sch::template_fieldnames::get_canonical_field_name;
use kicad_sch::{
    LibSymbol, LibSymbolDrawing, SchField, SchIoKicadSexprParser, SchItem, SchLabelBase,
    SchSymbol, SchematicFile, SymbolLibFile, SEXPR_SCHEMATIC_FILE_VERSION,
    SEXPR_SYMBOL_LIB_FILE_VERSION,
};

pub const ROOTS: [&str; 2] = ["/root/workspace/kicad/qa/data", "/root/workspace/kicad/demos"];

/// `true` when the upstream KiCad tree the corpus lives in (CONVENTIONS.md:
/// `/root/workspace/kicad`) is checked out. It is outside this workspace, so
/// the corpus-backed parity tests skip with a message instead of failing when
/// it is absent.
pub fn corpus_available() -> bool {
    ROOTS.iter().any(|r| Path::new(r).is_dir())
}

pub const SYSTEM_SYMBOL_DIR: &str = "/usr/share/kicad/symbols";

pub fn collect(root: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, ext, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(path);
        }
    }
}

pub fn collect_corpus(ext: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for root in ROOTS {
        collect(Path::new(root), ext, &mut files);
    }
    files.sort();
    files
}

pub fn parse_schematic_bytes(data: &[u8], name: &str) -> Result<SchematicFile, String> {
    let mut parser = SchIoKicadSexprParser::new(data, name.to_string());
    parser.parse_schematic().map_err(|e| e.to_string())
}

pub fn parse_lib_bytes(data: &[u8], name: &str) -> Result<SymbolLibFile, String> {
    let mut parser = SchIoKicadSexprParser::new(data, name.to_string());
    parser.parse_lib().map_err(|e| e.to_string())
}

/// Extract the `(version N)` stamp from the file header without parsing
/// the whole document.
pub fn file_version(data: &[u8]) -> Option<i32> {
    let head = &data[..data.len().min(400)];
    let head = String::from_utf8_lossy(head);
    let idx = head.find("(version")?;
    let rest = &head[idx + "(version".len()..];
    let digits: String = rest
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

// -------------------------------------------------------------------------
// Model-equality normalization
// -------------------------------------------------------------------------

/// Mandatory-field names are written canonically; the parser matched them
/// case-insensitively and kept the file spelling.  The layer is reset to
/// the id-derived default: it is never serialized, and the only way to
/// carry a non-default one is the hidden-text → field conversion (which a
/// reload then loses — C++ identical).
fn canonicalize_field_name(field: &mut SchField) {
    if field.is_mandatory() {
        field.name = get_canonical_field_name(field.id);
    }

    field.common.layer = field.default_layer();

    // Field uuids are never serialized (`saveField` writes no uuid token);
    // each parse mints fresh random ones.
    field.common.uuid = Kiid::nil();

    // Unit / body style / autoplace / lock state are never serialized for
    // fields; only the hidden-text → field conversion can set them (and a
    // reload then reverts to the SCH_FIELD ctor defaults — C++ identical).
    field.common.unit = 0;
    field.common.body_style = 0;
    field.common.fields_autoplaced = kicad_sch::AutoplaceAlgo::None;
    field.common.is_locked = false;
}

/// Canonical field order for symbol-like parents: mandatory fields in their
/// constructor slots (the parser keeps them there), user fields in ordinal
/// order with the ordinals renumbered from 42.  This absorbs the
/// C++-inherited ordinal-0 quirk of hidden-text-converted library fields
/// (which reorder once on the first resave — C++ identical).
fn normalize_symbol_fields(fields: &mut Vec<SchField>) {
    let mut mandatory: Vec<SchField> = Vec::new();
    let mut users: Vec<SchField> = Vec::new();

    for field in fields.drain(..) {
        if field.is_mandatory() {
            mandatory.push(field);
        } else {
            users.push(field);
        }
    }

    mandatory.sort_by_key(|f| f.id as i32);
    users.sort_by_key(|f| f.get_ordinal());

    // Re-apply the loader's duplicate-name resolution: a second field with
    // an existing name is renamed "name_1" … "name_9" (then dropped) on
    // reload.  Only the hidden-text → field conversion can create
    // duplicates in a parsed model (it bypasses the check) — C++ identical.
    let mut seen: Vec<String> = mandatory.iter().map(|f| f.get_name(true)).collect();
    let mut kept: Vec<SchField> = Vec::new();

    for mut user in users {
        let name = user.get_name(true);

        if seen.contains(&name) {
            let mut renamed = false;

            for i in 1..10 {
                let candidate = format!("{name}_{i}");
                if !seen.contains(&candidate) {
                    user.set_name(&candidate);
                    renamed = true;
                    break;
                }
            }

            if !renamed {
                continue; // the loader skips it
            }
        }

        seen.push(user.get_name(true));
        kept.push(user);
    }

    // Renumber the surviving user fields the way a reload would.
    for (ordinal, user) in (42..).zip(kept.iter_mut()) {
        user.ordinal = ordinal;
    }

    fields.extend(mandatory);
    fields.extend(kept);

    for field in fields.iter_mut() {
        canonicalize_field_name(field);
    }
}

/// Load-only `EDA_SHAPE` state, canonicalized to its post-resave form
/// (C++ identical in every respect):
///
/// - `m_endsSwapped`: `SetArcGeometry` normalizes the arc winding while
///   parsing and records whether it had to swap the endpoints; the save
///   writes the already-normalized points, so a reload never swaps again.
/// - the `ArcMid` cache / `m_arcCenter`: the cache holds the *file's* mid
///   point; for swapped arcs it misses and the mid (and on reload the
///   center) are recomputed from the rounded values — converge both sides
///   to the canonical (start, recomputed-mid, end, center-from-mid) tuple.
fn clear_shape_load_state(shape: &mut kicad_eda::eda_shape::EdaShape) {
    shape.ends_swapped = false;

    if shape.shape == kicad_eda::eda_shape::ShapeT::Arc {
        let mid = shape.get_arc_mid();
        let center = kicad_math::trigo::calc_arc_center(shape.start, mid, shape.end);
        shape.arc_center = center;
        shape.set_cached_arc_data(shape.start, mid, shape.end, center);
    }
}

/// Nil every uuid carried by a library symbol: none of them are serialized
/// (`// TODO: add uuid token here` in `SaveSymbol`), so each parse mints
/// fresh random ones.
fn nil_lib_symbol_uuids(symbol: &mut LibSymbol) {
    symbol.common.uuid = Kiid::nil();

    for field in &mut symbol.fields {
        field.common.uuid = Kiid::nil();
    }

    for drawing in &mut symbol.drawings {
        let common = match drawing {
            LibSymbolDrawing::Pin(p) => &mut p.common,
            LibSymbolDrawing::Shape(s) => {
                clear_shape_load_state(&mut s.shape);
                &mut s.common
            }
            LibSymbolDrawing::Text(t) => &mut t.common,
            LibSymbolDrawing::TextBox(t) => {
                clear_shape_load_state(&mut t.shape.shape);
                &mut t.shape.common
            }
        };
        common.uuid = Kiid::nil();
    }
}

/// Writer-visible canonicalization of embedded files: fonts dropped when
/// fonts are not flagged embedded (`ClearEmbeddedFonts`), empty-data
/// entries skipped, name order (the C++ container is a name-keyed map).
fn normalize_embedded_files(files: &mut EmbeddedFiles) {
    *files = embedded_files_for_save(files);
    files.files.retain(|f| !f.compressed_encoded_data.is_empty());
    files.files.sort_by(|a, b| a.name.cmp(&b.name));
}

/// Canonicalize a library symbol into resave form.
pub fn normalize_lib_symbol(symbol: &mut LibSymbol) {
    nil_lib_symbol_uuids(symbol);
    normalize_symbol_fields(&mut symbol.fields);

    // Draw items are written grouped by (unit, body style) and sorted with
    // the SCH_ITEM::operator< multiset.
    let reordered: Vec<LibSymbolDrawing> = unit_draw_groups(symbol)
        .into_iter()
        .flat_map(|(_, _, items)| items.into_iter().cloned().collect::<Vec<_>>())
        .collect();
    symbol.drawings = reordered;

    // The unit count is re-derived from the written `_N_M` sub-symbol
    // suffixes on reload, so units with no draw items don't survive a save
    // (C++ identical: GetUnitDrawItems only returns non-empty groups).
    let max_unit = symbol
        .drawings
        .iter()
        .map(|d| d.common().unit)
        .max()
        .unwrap_or(1);
    symbol.unit_count = max_unit.max(1);

    // Unit display names are written per existing draw group only.
    let live_units: std::collections::BTreeSet<i32> =
        symbol.drawings.iter().map(|d| d.common().unit).collect();
    symbol.unit_display_names.retain(|unit, _| live_units.contains(unit));

    normalize_embedded_files(&mut symbol.embedded_files);
}

/// Canonicalize a placed symbol into resave form.
fn normalize_sch_symbol(symbol: &mut SchSymbol, _file_uuid: Kiid) {
    normalize_symbol_fields(&mut symbol.fields);

    // Instances: empty paths are skipped, grouped by the first path
    // element (KIID order) and path-sorted within each group.
    symbol.instances.retain(|inst| !inst.path.0.is_empty());

    let mut groups: std::collections::BTreeMap<Kiid, Vec<kicad_sch::SchSymbolInstance>> =
        std::collections::BTreeMap::new();

    for instance in symbol.instances.drain(..) {
        groups.entry(instance.path.0[0]).or_default().push(instance);
    }

    for group in groups.values_mut() {
        group.sort_by(|a, b| a.path.cmp(&b.path));
    }

    symbol.instances = groups.into_values().flatten().collect();

    // On reload `AddHierarchicalReference` copies the *first* instance's
    // reference/unit onto the symbol (the parser did the same for the
    // original file order; the save reorders the instances).
    if let Some(first) = symbol.instances.first() {
        let reference = first.reference.clone();
        let unit = first.unit;

        if let Some(field) = symbol
            .fields
            .iter_mut()
            .find(|f| f.id == kicad_sch::FieldT::Reference)
        {
            field.set_text(&reference);
        }

        symbol.common.unit = unit;
    }

    // The writer clears a pin alternate equal to the library pin's base
    // name (`sch_io_kicad_sexpr.cpp:939`).
    let base_names: Vec<(String, String)> = symbol
        .lib_symbol
        .as_deref()
        .map(|lib| {
            lib.drawings
                .iter()
                .filter_map(|d| match d {
                    LibSymbolDrawing::Pin(p) => Some((p.number.clone(), p.name.clone())),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();

    for pin in &mut symbol.pins {
        if let Some((_, base)) = base_names.iter().find(|(num, _)| *num == pin.number) {
            if pin.alt == *base {
                pin.alt.clear();
            }
        }
    }

    if let Some(lib_symbol) = symbol.lib_symbol.as_deref_mut() {
        normalize_lib_symbol(lib_symbol);
    }
}

fn normalize_label_fields(label: &mut SchLabelBase) {
    for field in &mut label.fields {
        canonicalize_field_name(field);
    }
}

/// Reset the load-only metadata a resave legitimately changes and apply the
/// writer's canonical ordering, so that `parse(save(parse(F)))` can be
/// compared with `parse(F)` for deep equality.  Excluded fields (reasons):
///
/// - `version` / `generator` / `generator_version`: a resave is always
///   stamped with the current format version and generator.
/// - `bus_aliases`: load-only — master persists bus aliases in the project
///   file and never writes `(bus_alias …)` back.
/// - `symbol_instances`: the legacy (pre-20200828) global table is
///   load-only; master writes per-symbol `(instances …)` only.
pub fn normalize_schematic(file: &mut SchematicFile) {
    file.version = SEXPR_SCHEMATIC_FILE_VERSION;
    file.generator = "eeschema".to_owned();
    file.generator_version = GENERATOR_VERSION.to_owned();
    file.bus_aliases.clear();
    file.symbol_instances.clear();

    // lib_symbols cache: written in key (map) order.
    file.lib_symbols.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, symbol) in &mut file.lib_symbols {
        normalize_lib_symbol(symbol);
    }

    // Empty groups are not written.
    file.items.retain(|item| match item {
        SchItem::Group(g) => !g.members.is_empty(),
        _ => true,
    });

    // Items are written in (type, uuid) multiset order.
    file.items.sort_by_key(save_order_key);

    let file_uuid = file.uuid;

    for item in &mut file.items {
        match item {
            SchItem::Symbol(symbol) => normalize_sch_symbol(symbol, file_uuid),
            SchItem::Sheet(sheet) => {
                // Instances with empty paths are skipped by the writer.
                sheet.instances.retain(|inst| !inst.path.0.is_empty());
                for field in &mut sheet.fields {
                    canonicalize_field_name(field);
                }
            }
            SchItem::Label(l) => normalize_label_fields(&mut l.label),
            SchItem::GlobalLabel(l) => normalize_label_fields(&mut l.label),
            SchItem::HierLabel(l) => normalize_label_fields(&mut l.label),
            SchItem::DirectiveLabel(l) => normalize_label_fields(&mut l.label),
            SchItem::Group(g) => {
                // Members are written sorted by uuid string.
                g.members.sort_by_key(|m| m.as_string());
            }
            SchItem::Shape(s) => clear_shape_load_state(&mut s.shape),
            SchItem::RuleArea(r) => clear_shape_load_state(&mut r.shape.shape),
            SchItem::TextBox(t) => clear_shape_load_state(&mut t.shape.shape),
            SchItem::Table(t) => {
                for cell in &mut t.cells {
                    clear_shape_load_state(&mut cell.textbox.shape.shape);
                }
            }
            SchItem::Bitmap(b) => {
                // The scale is written with "{:g}" (6 significant digits) —
                // C++-identical precision loss.
                let rounded = kicad_eda::units_fmt::format_g(b.reference_image.image_scale, 6);
                b.reference_image.image_scale = rounded.parse().unwrap_or(1.0);
            }
            _ => {}
        }
    }

    // Net chains: terminal-less chains are skipped; the member set is
    // written sorted/unique with empty + synthetic names dropped.
    file.net_chains.retain(|c| c.has_terminals());
    for chain in &mut file.net_chains {
        chain.nets.retain(|n| {
            !n.is_empty() && !n.starts_with(kicad_sch::SchNetChain::SYNTHETIC_NET_PREFIX)
        });
        chain.nets.sort();
        chain.nets.dedup();
    }

    normalize_embedded_files(&mut file.embedded_files);
}

/// Same for a symbol library file.
pub fn normalize_symbol_lib(file: &mut SymbolLibFile) {
    file.version = SEXPR_SYMBOL_LIB_FILE_VERSION;
    file.generator = "kicad_symbol_editor".to_owned();
    file.generator_version = GENERATOR_VERSION.to_owned();

    // Symbols are written ordered by inheritance depth then name.
    let depths: std::collections::BTreeMap<String, u32> = file
        .symbols
        .iter()
        .map(|s| {
            (
                s.name.clone(),
                kicad_sch::sch_io_kicad_sexpr_lib_cache::inheritance_depth(file, s),
            )
        })
        .collect();

    file.symbols.sort_by(|a, b| {
        let da = depths.get(&a.name).copied().unwrap_or(0);
        let db = depths.get(&b.name).copied().unwrap_or(0);
        if da == db {
            a.name.cmp(&b.name)
        } else {
            da.cmp(&db)
        }
    });

    for symbol in &mut file.symbols {
        // A standalone library save writes `GetLibItemName()` only, so a
        // (legacy/rescue) "nickname:item" symbol name loses its nickname on
        // resave — C++ identical.
        symbol.lib_id.library_name.clear();

        normalize_lib_symbol(symbol);
    }
}

// -------------------------------------------------------------------------
// Debug-based deep diff (no PartialEq needed; localizes the first
// difference)
// -------------------------------------------------------------------------

pub fn diff_named<T: Debug>(name: &str, a: &T, b: &T) -> Option<String> {
    let da = format!("{a:?}");
    let db = format!("{b:?}");
    if da == db {
        return None;
    }

    let pa = format!("{a:#?}");
    let pb = format!("{b:#?}");
    let la: Vec<&str> = pa.lines().collect();
    let lb: Vec<&str> = pb.lines().collect();
    let mut k = 0usize;
    while k < la.len() && k < lb.len() && la[k] == lb[k] {
        k += 1;
    }
    let ctx = &la[k.saturating_sub(6)..k];
    let tail = |lines: &[&str]| {
        lines[k.min(lines.len())..(k + 12).min(lines.len())]
            .iter()
            .map(|l| format!("    {l}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    Some(format!(
        "{name}: first differing line:\n  context:\n{}\n  original:\n{}\n  resaved:\n{}",
        ctx.iter().map(|l| format!("    {l}")).collect::<Vec<_>>().join("\n"),
        tail(&la),
        tail(&lb),
    ))
}

pub fn first_line_diff(a: &str, b: &str) -> String {
    let mut la = a.lines();
    let mut lb = b.lines();
    let mut n = 0usize;
    loop {
        n += 1;
        match (la.next(), lb.next()) {
            (Some(x), Some(y)) if x == y => continue,
            (x, y) => {
                return format!(
                    "line {n}:\n  first:  {}\n  second: {}",
                    x.unwrap_or("<end>"),
                    y.unwrap_or("<end>")
                );
            }
        }
    }
}
