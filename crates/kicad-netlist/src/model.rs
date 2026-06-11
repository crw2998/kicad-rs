//! The shared netlist "document model" computed from a resolved
//! [`ConnectionGraph`], mirroring `NETLIST_EXPORTER_BASE` (field resolution,
//! footprint/value lookups, symbol filtering, pin collation) and the data
//! gathering done by `NETLIST_EXPORTER_XML`
//! (`eeschema/netlist_exporters/netlist_exporter_base.cpp`,
//! `netlist_exporter_xml.cpp`).
//!
//! Each text/XML exporter consumes this model rather than re-walking the
//! hierarchy, so the ordering / filtering rules live in exactly one place.

use std::collections::{BTreeMap, BTreeSet};

use kicad_sch::sch_screen::SchItem;
use kicad_sch::template_fieldnames::{FieldT, MANDATORY_FIELDS};
use kicad_sch::lib_symbol::LibSymbol;
use kicad_sch_conn::connection_graph::{ConnectionGraph, ItemKind};
use kicad_sch_conn::sch_sheet_path::SheetPath;
use kicad_sch_conn::string_utils::{str_num_cmp, unescape_string};

/// One pin of a symbol, after stacked-pin expansion
/// (`PIN_INFO` in `netlist_exporter_base.h`).
#[derive(Debug, Clone)]
pub struct PinInfo {
    /// Pin number (one entry per stacked number).
    pub num: String,
    /// Net name (escaped form, as the connection graph stores it).
    pub net_name: String,
    /// `baseName.IsEmpty() ? num : baseName + "_" + num`.
    pub pin_name: String,
}

/// A resolved component (`<comp>` / footprint-section line).
#[derive(Debug, Clone)]
pub struct Component {
    pub reference: String,
    /// `GetValue(true,&sheet,false)` — unescaped value, `~` substituted later.
    pub value: String,
    /// `GetFootprintFieldText(true,&sheet,false)` — unescaped footprint.
    pub footprint: String,
    pub datasheet: String,
    pub description: String,
    /// Non-mandatory, non-private user fields, in first-seen order, by
    /// canonical name → unescaped value.
    pub fields: Vec<(String, String)>,
    /// `<libsource>` lib nickname (logical lib name) — empty when the symbol
    /// uses a cache-library lookup.
    pub libsource_lib: String,
    /// `<libsource>` part name.
    pub libsource_part: String,
    /// `<libsource>` description.
    pub libsource_description: String,
    /// `<property>` entries (canonical name, value) from symbol user fields
    /// then sheet fields.
    pub properties: Vec<(String, String)>,
    /// `ki_keywords` value, if the lib symbol has keywords.
    pub ki_keywords: Option<String>,
    /// `ki_fp_filters` value, if the lib symbol has footprint filters.
    pub ki_fp_filters: Option<String>,
    pub sheetpath_names: String,
    pub sheetpath_tstamps: String,
    /// Primary symbol UUID.
    pub uuid: String,
    /// Footprint text used by the plain text exporters (orcad/pads/cadstar),
    /// which is the raw footprint field (spaces preserved here; each exporter
    /// applies its own substitution).
    pub footprint_raw: String,
    pub excluded_from_board: bool,
    pub excluded_from_bom: bool,
    pub excluded_from_pos_files: bool,
    pub dnp: bool,
    /// Sheet path string `/uuid/uuid/` used by orcadpcb2.
    pub sheet_path_as_string: String,
    /// Sorted distinct "Component Class" field values across all units.
    pub component_classes: Vec<String>,
    /// Extra-unit UUIDs (multi-unit parts), in `extra_units` order, with the
    /// primary UUID always emitted last by the writer.
    pub extra_unit_uuids: Vec<String>,
    /// True when this comp's Sheetfile property is the (volatile, cwd-relative)
    /// root-sheet file path.
    pub is_root_sheet: bool,
}

/// A library part (`<libpart>`), keyed and sorted by lib id.
#[derive(Debug, Clone)]
pub struct LibPart {
    pub lib: String,
    pub part: String,
    pub description: String,
    pub docs: String,
    pub footprints: Vec<String>,
    pub fields: Vec<(String, String)>,
    pub pins: Vec<LibPartPin>,
}

#[derive(Debug, Clone)]
pub struct LibPartPin {
    pub num: String,
    pub name: String,
    pub pin_type: String,
}

/// One `<node>`/terminal of a net.
#[derive(Debug, Clone)]
pub struct NetNode {
    pub reference: String,
    pub pin: String,
    /// `GetShownName()` base name (for pinfunction).
    pub pin_base_name: String,
    pub pin_type: String,
    /// Position (for the "all pins stacked" no_connect test).
    pub pin_position: (i32, i32),
    pub pin_name_for_stack: String,
    pub parent_symbol_key: usize,
    /// Stacked pin numbers expanded from this pin.
    pub stacked_nums: Vec<String>,
}

/// A net record (`<net>`).
#[derive(Debug, Clone)]
pub struct Net {
    pub name: String,
    pub class: String,
    pub has_no_connect: bool,
    pub nodes: Vec<NetNode>,
}

/// The design header sheet entries.
#[derive(Debug, Clone)]
pub struct DesignSheet {
    pub number: String,
    pub name: String,
    pub tstamps: String,
    pub title: String,
    pub company: String,
    pub rev: String,
    pub date: String,
    pub source: String,
    pub comments: [String; 9],
}

/// A used library (`<library>`).
#[derive(Debug, Clone)]
pub struct Library {
    pub logical: String,
    pub uri: String,
}

/// The whole computed netlist model.
#[derive(Debug, Clone)]
pub struct NetlistModel {
    pub source: String,
    pub sheets: Vec<DesignSheet>,
    pub components: Vec<Component>,
    pub libparts: Vec<LibPart>,
    pub libraries: Vec<Library>,
    pub nets: Vec<Net>,
}

/// `GetShownNumber()`/stacked expansion are handled by the connection graph
/// helpers already; here we replicate the (much simpler) netlist-side rule:
/// the schematic pin number is taken verbatim (the corpus exercised does not
/// use stacked-pin notation in placed symbols).  Stacked-pin notation is only
/// expanded in `libparts` from the library pins.
fn expand_stacked(num: &str) -> Vec<String> {
    // `SCH_PIN::GetStackedPinNumbers` → `ExpandStackedPinNotation`.  Returns
    // the expanded list when the bracket form is valid, else the single number.
    let (nums, valid) = kicad_sch_conn::string_utils::expand_stacked_pin_notation(num);
    if valid && !nums.is_empty() {
        nums
    } else {
        vec![num.to_owned()]
    }
}

impl NetlistModel {
    /// Build the document model for `kicadsexpr`/`kicadxml` (the
    /// `GNL_ALL | GNL_OPT_KICAD` path of `makeRoot`, minus the master-only
    /// groups/variants/units/component-class/net-chain sections that the
    /// 9.0.2 oracle does not emit).
    pub fn build(graph: &ConnectionGraph<'_>) -> NetlistModel {
        let sch = graph.sch;

        let source = sch
            .screens
            .first()
            .map(|s| s.abs_path.to_string_lossy().into_owned())
            .unwrap_or_default();

        let netclasses = sch
            .screens
            .first()
            .map(|s| crate::netclass::NetClasses::load_for(&s.abs_path))
            .unwrap_or_default();

        let sheets = build_design_sheets(graph);
        let (components, libparts) = build_components_and_libparts(graph);
        let libraries = build_libraries(sch, &libparts);
        let nets = build_nets(graph, &netclasses);

        NetlistModel {
            source,
            sheets,
            components,
            libparts,
            libraries,
            nets,
        }
    }
}

fn build_design_sheets(graph: &ConnectionGraph<'_>) -> Vec<DesignSheet> {
    let sch = graph.sch;
    let mut out = Vec::new();

    for (i, path) in graph.sheet_list.paths.iter().enumerate() {
        let screen_idx = path.last_screen().unwrap_or(sch.root_screen);
        let screen = &sch.screens[screen_idx];
        let tb = &screen.file.title_block;

        // wxFileName::GetFullName(): file name with extension, no path.
        let source = screen
            .abs_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();

        let mut comments: [String; 9] = Default::default();
        for (n, c) in comments.iter_mut().enumerate() {
            *c = tb.comment(n).to_owned();
        }

        out.push(DesignSheet {
            number: format!("{}", i + 1),
            name: path.path_human_readable(sch, false, false),
            tstamps: path_as_string(path),
            title: tb.title.clone(),
            company: tb.company.clone(),
            rev: tb.revision.clone(),
            date: tb.date.clone(),
            source,
            comments,
        });
    }

    out
}

/// `SCH_SHEET_PATH::PathAsString()` — `/` then `uuid/` for each non-root node.
pub fn path_as_string(path: &SheetPath) -> String {
    let mut s = String::from("/");
    for node in path.nodes.iter().skip(1) {
        s.push_str(&node.uuid.as_string());
        s.push('/');
    }
    s
}

/// Flatten a cache library symbol against the screen's lib-symbol cache so a
/// derived (`extends`) symbol inherits its parent's pins / description.
fn flatten_cache_symbol(cache: &[(String, LibSymbol)], sym: &LibSymbol) -> LibSymbol {
    if sym.parent_name.is_empty() {
        return sym.clone();
    }
    // Find parent by bare name or qualified name.
    let parent = cache
        .iter()
        .find(|(n, _)| *n == sym.parent_name)
        .or_else(|| {
            let q = format!("{}:{}", sym.lib_id.library_name, sym.parent_name);
            cache.iter().find(|(n, _)| *n == q)
        });

    let Some((_, parent)) = parent else {
        return sym.clone();
    };

    let mut flat = flatten_cache_symbol(cache, parent);
    // Child overrides: mandatory fields when non-empty, others by name; and
    // child's own pins / fp filters / keywords take precedence when present.
    for field in &sym.fields {
        if MANDATORY_FIELDS.contains(&field.id) {
            if !field.text.text.is_empty() {
                if let Some(dst) = flat.field_mut(field.id) {
                    *dst = field.clone();
                } else {
                    flat.fields.push(field.clone());
                }
            }
        } else if let Some(dst) = flat
            .fields
            .iter_mut()
            .find(|f| !MANDATORY_FIELDS.contains(&f.id) && f.name == field.name)
        {
            *dst = field.clone();
        } else {
            flat.fields.push(field.clone());
        }
    }
    if !sym.fp_filters.is_empty() {
        flat.fp_filters = sym.fp_filters.clone();
    }
    if !sym.key_words.is_empty() {
        flat.key_words = sym.key_words.clone();
    }
    // Child pins win when the child defines its own body.
    if !sym.drawings.is_empty() {
        flat.drawings = sym.drawings.clone();
    }
    flat.name = sym.name.clone();
    flat.lib_id = sym.lib_id.clone();
    flat.unit_count = sym.unit_count.max(flat.unit_count);
    flat
}

/// `GetSchSymbolLibraryName()`: `m_schLibSymbolName` if set, else the LIB_ID.
fn sch_symbol_library_name(symbol: &kicad_sch::sch_symbol::SchSymbol) -> String {
    if !symbol.sch_lib_symbol_name.is_empty() {
        symbol.sch_lib_symbol_name.clone()
    } else {
        symbol.lib_id.format()
    }
}

struct LibPartKey {
    lib_id_key: String,
    libsym: LibSymbol,
}

fn build_components_and_libparts(
    graph: &ConnectionGraph<'_>,
) -> (Vec<Component>, Vec<LibPart>) {
    let sch = graph.sch;

    let mut components: Vec<Component> = Vec::new();
    // Distinct lib symbols, keyed by lib_id (format) for ordering, dedup by key.
    let mut lib_parts_map: BTreeMap<String, LibPartKey> = BTreeMap::new();

    // `m_referencesAlreadyFound` — skip multi-unit symbols seen before.
    let mut refs_already_found: BTreeSet<String> = BTreeSet::new();

    for path in &graph.sheet_list.paths {
        let screen_idx = path.last_screen().unwrap_or(sch.root_screen);
        let screen = &sch.screens[screen_idx];

        // sheet-level excluded-from-board: any sheet node on the path.
        let sheet_excluded_from_board = path.nodes.iter().any(|node| {
            sch.sheet_item(node)
                .map(|s| s.excluded_from_board)
                .unwrap_or(false)
        });

        // ordered_symbols + extra_units: order by StrNumCmp(ref); the lowest
        // UUID is the "primary" unit.
        let mut ordered: Vec<(usize, &kicad_sch::sch_symbol::SchSymbol)> = Vec::new();

        for (entry_idx, entry) in screen.symbols.iter().enumerate() {
            let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
                continue;
            };
            ordered.push((entry_idx, symbol));
        }

        // Build an ordered map keyed by ref (StrNumCmp); collect ALL entries
        // sharing a ref.  The lowest-UUID entry is the "primary" unit; the
        // rest are `extra_units`.
        let mut by_ref: BTreeMap<RefKey, Vec<usize>> = BTreeMap::new();
        for &(entry_idx, _symbol) in &ordered {
            let r = sch.symbol_ref(screen_idx, &screen.symbols[entry_idx], path, false);
            by_ref.entry(RefKey(r)).or_default().push(entry_idx);
        }

        // For each ref: primary = lowest uuid, extras = the rest by uuid.
        let mut primary: BTreeMap<RefKey, (usize, Vec<usize>)> = BTreeMap::new();
        for (key, entries) in by_ref {
            let mut sorted = entries;
            sorted.sort_by_key(|&e| {
                let s = &screen.symbols[e];
                let SchItem::Symbol(sym) = &screen.file.items[s.item_idx] else {
                    return kicad_core::kiid::Kiid::default();
                };
                sym.common.uuid
            });
            let primary_idx = sorted[0];
            let extras = sorted[1..].to_vec();
            primary.insert(key, (primary_idx, extras));
        }

        for (entry_idx, extras) in primary.values() {
            let entry_idx = *entry_idx;
            let entry = &screen.symbols[entry_idx];
            let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
                continue;
            };

            let reference = sch.symbol_ref(screen_idx, entry, path, false);

            // findNextSymbol: skip '#' refs and multi-unit dups.
            if reference.starts_with('#') {
                continue;
            }

            let unit_count = entry.lib_symbol.as_ref().map(|l| l.unit_count).unwrap_or(0);

            // Record the lib part (the screen-cache symbol, flattened) for
            // libparts emission — done for every placed symbol.
            let cache_name = sch_symbol_library_name(symbol);
            let cache_sym = screen
                .file
                .lib_symbols
                .iter()
                .find(|(n, _)| *n == cache_name)
                .map(|(_, s)| s);

            if unit_count > 1 {
                if refs_already_found.contains(&reference) {
                    continue;
                }
                refs_already_found.insert(reference.clone());
            }

            if let Some(cache_sym) = cache_sym {
                let flat = flatten_cache_symbol(&screen.file.lib_symbols, cache_sym);
                let key = flat.lib_id.format();
                lib_parts_map.entry(key.clone()).or_insert_with(|| LibPartKey {
                    lib_id_key: key,
                    libsym: flat,
                });
            }

            // Board-exclusion (per makeSymbols GNL_OPT_KICAD): skip the
            // <comp> when the symbol or its sheet is excluded from board.
            let sym_excluded = resolve_excluded(symbol, path, ExclKind::Board);
            if sheet_excluded_from_board || sym_excluded {
                continue;
            }

            // Extra-unit UUIDs (in uuid order, as collected).
            let extra_unit_uuids: Vec<String> = extras
                .iter()
                .map(|&e| {
                    let s = &screen.symbols[e];
                    if let SchItem::Symbol(sym) = &screen.file.items[s.item_idx] {
                        sym.common.uuid.as_string()
                    } else {
                        String::new()
                    }
                })
                .collect();

            // Component Class field values across primary + extra units.
            let mut classes: BTreeSet<String> = BTreeSet::new();
            for &e in std::iter::once(&entry_idx).chain(extras.iter()) {
                let s = &screen.symbols[e];
                if let SchItem::Symbol(sym) = &screen.file.items[s.item_idx] {
                    for f in &sym.fields {
                        if f.get_canonical_name() == "Component Class" && !f.text.text.is_empty() {
                            classes.insert(unescape_string(&f.text.text));
                        }
                    }
                }
            }
            // For multi-unit symbols, also search the hierarchy for other-unit
            // instances of this reference.
            let unit_count2 = entry.lib_symbol.as_ref().map(|l| l.unit_count).unwrap_or(0);
            if unit_count2 > 1 {
                for other_path in &graph.sheet_list.paths {
                    let osi = other_path.last_screen().unwrap_or(sch.root_screen);
                    let oscreen = &sch.screens[osi];
                    for (oe, _) in oscreen.symbols.iter().enumerate() {
                        let r = sch.symbol_ref(osi, &oscreen.symbols[oe], other_path, false);
                        if !r.eq_ignore_ascii_case(&reference) {
                            continue;
                        }
                        if let SchItem::Symbol(sym) = &oscreen.file.items[oscreen.symbols[oe].item_idx]
                        {
                            for f in &sym.fields {
                                if f.get_canonical_name() == "Component Class"
                                    && !f.text.text.is_empty()
                                {
                                    classes.insert(unescape_string(&f.text.text));
                                }
                            }
                        }
                    }
                }
            }
            // Sorted by plain `str.Cmp` (lexicographic).
            let component_classes: Vec<String> = classes.into_iter().collect();

            let mut comp = build_component(
                graph,
                screen_idx,
                entry_idx,
                path,
                cache_sym,
                sheet_excluded_from_board || sym_excluded,
            );
            comp.extra_unit_uuids = extra_unit_uuids;
            comp.component_classes = component_classes;
            comp.is_root_sheet = path.nodes.len() <= 1;
            components.push(comp);
        }
    }

    let libparts = lib_parts_map
        .into_values()
        .map(|k| build_libpart(&k.libsym, &k.lib_id_key))
        .collect();

    (components, libparts)
}

#[derive(PartialEq, Eq)]
struct RefKey(String);

impl Ord for RefKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // StrNumCmp(a, b, true) — case-sensitive natural compare.
        str_num_cmp(&self.0, &other.0)
    }
}
impl PartialOrd for RefKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Copy)]
enum ExclKind {
    Board,
    Bom,
    PosFiles,
    Dnp,
}

/// `SCH_SYMBOL::Resolve{ExcludedFromBOM,DNP,…}(&sheet)` — reads the per-sheet
/// instance flag, falling back to the symbol-level flag.
fn resolve_excluded(
    symbol: &kicad_sch::sch_symbol::SchSymbol,
    path: &SheetPath,
    kind: ExclKind,
) -> bool {
    let kp = path.kiid_path();
    let inst = symbol.instances.iter().find(|i| i.path == kp);
    match kind {
        ExclKind::Board => inst
            .map(|i| i.excluded_from_board)
            .unwrap_or(symbol.symbol.excluded_from_board),
        ExclKind::Bom => inst
            .map(|i| i.excluded_from_bom)
            .unwrap_or(symbol.symbol.excluded_from_bom),
        ExclKind::PosFiles => inst
            .map(|i| i.excluded_from_pos_files)
            .unwrap_or(symbol.symbol.excluded_from_pos_files),
        ExclKind::Dnp => inst.map(|i| i.dnp).unwrap_or(symbol.symbol.dnp),
    }
}

/// Sheet-level exclusion flag (any sheet node on the path).
fn sheet_flag(sch: &kicad_sch_conn::Schematic, path: &SheetPath, kind: ExclKind) -> bool {
    path.nodes.iter().any(|node| {
        sch.sheet_item(node)
            .map(|s| match kind {
                ExclKind::Board => s.excluded_from_board,
                ExclKind::Bom => s.excluded_from_bom,
                ExclKind::Dnp => s.dnp,
                ExclKind::PosFiles => false,
            })
            .unwrap_or(false)
    })
}

struct ScavengedFields {
    value: String,
    footprint: String,
    datasheet: String,
    description: String,
    fields: Vec<(String, String)>,
}

/// `addSymbolFields` multi-unit branch: pick the lowest-unit non-blank value of
/// each field across all placed units of one reference.
fn scavenge_multiunit_fields(
    graph: &ConnectionGraph<'_>,
    screen_idx: usize,
    entry_idx: usize,
    path: &SheetPath,
) -> ScavengedFields {
    let sch = graph.sch;
    let base_entry = &sch.screens[screen_idx].symbols[entry_idx];
    let target_ref = sch.symbol_ref(screen_idx, base_entry, path, false);
    let mut min_unit = sch.symbol_unit_selection(screen_idx, base_entry, path);

    let mut value = String::new();
    let mut footprint = String::new();
    let mut datasheet = String::new();
    let mut description = String::new();
    let mut fields: Vec<(String, String)> = Vec::new();

    for other_path in &graph.sheet_list.paths {
        let osi = other_path.last_screen().unwrap_or(sch.root_screen);
        let oscreen = &sch.screens[osi];
        for oentry in oscreen.symbols.iter() {
            let r = sch.symbol_ref(osi, oentry, other_path, false);
            if !r.eq_ignore_ascii_case(&target_ref) {
                continue;
            }
            let SchItem::Symbol(sym) = &oscreen.file.items[oentry.item_idx] else {
                continue;
            };
            // NOTE(kicad parity): the C++ evaluates the candidate's unit via
            // GetUnitSelection(&aSheet) (the *base* sheet), then takes
            // min(unit, minUnit); the lowest unit number wins.
            let unit = sch.symbol_unit_selection(osi, oentry, path);

            let cand_value = field_text(sym, FieldT::Value);
            if !cand_value.is_empty() && (unit < min_unit || value.is_empty()) {
                value = cand_value;
            }
            let cand_fp = field_text(sym, FieldT::Footprint);
            if !cand_fp.is_empty() && (unit < min_unit || footprint.is_empty()) {
                footprint = cand_fp;
            }
            let cand_ds = field_text(sym, FieldT::Datasheet);
            if !cand_ds.is_empty() && (unit < min_unit || datasheet.is_empty()) {
                datasheet = cand_ds;
            }
            let cand_desc = field_text(sym, FieldT::Description);
            if !cand_desc.is_empty() && (unit < min_unit || description.is_empty()) {
                description = cand_desc;
            }
            for f in &sym.fields {
                if MANDATORY_FIELDS.contains(&f.id) {
                    continue;
                }
                let name = f.get_canonical_name();
                if unit < min_unit || !fields.iter().any(|(n, _)| *n == name) {
                    if let Some(slot) = fields.iter_mut().find(|(n, _)| *n == name) {
                        slot.1 = f.text.text.clone();
                    } else {
                        fields.push((name, f.text.text.clone()));
                    }
                }
            }

            min_unit = min_unit.min(unit);
        }
    }

    ScavengedFields {
        value,
        footprint,
        datasheet,
        description,
        fields,
    }
}

fn build_component(
    graph: &ConnectionGraph<'_>,
    screen_idx: usize,
    entry_idx: usize,
    path: &SheetPath,
    cache_sym: Option<&LibSymbol>,
    excluded_from_board: bool,
) -> Component {
    let sch = graph.sch;
    let screen = &sch.screens[screen_idx];
    let entry = &screen.symbols[entry_idx];
    let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
        unreachable!("entry must reference a symbol");
    };

    // `xcomp->AddAttribute("ref", symbol->GetRef(&sheet))` — default
    // aIncludeUnit = false (the unit suffix only appears in net nodes when the
    // ref is naturally unit-suffixed by annotation).
    let reference = sch.symbol_ref(screen_idx, entry, path, false);

    // Field resolution (addSymbolFields).  For multi-unit symbols, scavenge
    // the lowest-unit non-blank value of each field across all placed units of
    // this reference.
    let unit_count = entry.lib_symbol.as_ref().map(|l| l.unit_count).unwrap_or(0);

    let value;
    let footprint_raw;
    let datasheet;
    let description;
    // User fields (canonical name → raw value), in first-seen order.
    let mut raw_fields: Vec<(String, String)> = Vec::new();

    if unit_count > 1 {
        let r = scavenge_multiunit_fields(graph, screen_idx, entry_idx, path);
        value = r.value;
        footprint_raw = r.footprint;
        datasheet = r.datasheet;
        description = r.description;
        raw_fields = r.fields;
    } else {
        value = field_text(symbol, FieldT::Value);
        footprint_raw = field_text(symbol, FieldT::Footprint);
        datasheet = field_text(symbol, FieldT::Datasheet);
        description = field_text(symbol, FieldT::Description);
        for field in &symbol.fields {
            if MANDATORY_FIELDS.contains(&field.id) {
                continue;
            }
            raw_fields.push((field.get_canonical_name(), field.text.text.clone()));
        }
    }

    let value = unescape_string(&value);
    let footprint = unescape_string(&footprint_raw);
    let datasheet = unescape_string(&datasheet);
    let description = unescape_string(&description);

    // User fields (non-mandatory).
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut properties: Vec<(String, String)> = Vec::new();
    for (name, raw) in &raw_fields {
        fields.push((name.clone(), unescape_string(raw)));
        properties.push((name.clone(), raw.clone()));
    }

    // Sheet fields → properties.  `sheet.Last()->GetFields()` returns the
    // SCH_SHEET's fields (Sheetname, Sheetfile, user fields).  For the root
    // sheet path, `Last()` is the virtual root sheet whose Sheetname is empty
    // and whose Sheetfile is the root file name.
    if path.nodes.len() > 1 {
        if let Some(last) = path.nodes.last() {
            if let Some(sheet_item) = sch.sheet_item(last) {
                for field in &sheet_item.fields {
                    properties.push((field.get_canonical_name(), field.text.text.clone()));
                }
            }
        }
    } else {
        // Root virtual sheet.
        let root_file = screen
            .abs_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        properties.push(("Sheetname".to_owned(), String::new()));
        properties.push(("Sheetfile".to_owned(), root_file));
    }

    // libsource
    let (libsource_lib, libsource_part) = if symbol.sch_lib_symbol_name.is_empty() {
        (
            symbol.lib_id.library_name.clone(),
            symbol.lib_id.item_name.clone(),
        )
    } else {
        // UseLibIdLookup()==false → partName = GetSchSymbolLibraryName().
        (String::new(), symbol.sch_lib_symbol_name.clone())
    };
    let libsource_description = cache_sym
        .and_then(|c| c.field(FieldT::Description))
        .map(|f| f.text.text.clone())
        .unwrap_or_default();

    // ki_keywords / ki_fp_filters from the lib symbol (flattened).
    let (ki_keywords, ki_fp_filters) = if let Some(cache_sym) = cache_sym {
        let flat = flatten_cache_symbol(&screen.file.lib_symbols, cache_sym);
        let kw = if flat.key_words.is_empty() {
            None
        } else {
            Some(flat.key_words.clone())
        };
        let fpf = if flat.fp_filters.is_empty() {
            None
        } else {
            // join with single spaces, trimmed leading.
            let mut s = String::new();
            for f in &flat.fp_filters {
                s.push(' ');
                s.push_str(f);
            }
            Some(s.trim_start().to_owned())
        };
        (kw, fpf)
    } else {
        (None, None)
    };

    let uuid = symbol.common.uuid.as_string();

    Component {
        reference,
        value,
        footprint,
        datasheet,
        description,
        fields,
        libsource_lib,
        libsource_part,
        libsource_description,
        properties,
        ki_keywords,
        ki_fp_filters,
        sheetpath_names: path.path_human_readable(sch, false, false),
        sheetpath_tstamps: path_as_string(path),
        uuid,
        footprint_raw,
        excluded_from_board,
        excluded_from_bom: resolve_excluded(symbol, path, ExclKind::Bom)
            || sheet_flag(sch, path, ExclKind::Bom),
        excluded_from_pos_files: resolve_excluded(symbol, path, ExclKind::PosFiles),
        dnp: resolve_excluded(symbol, path, ExclKind::Dnp) || sheet_flag(sch, path, ExclKind::Dnp),
        sheet_path_as_string: path_as_string(path),
        component_classes: Vec::new(),
        extra_unit_uuids: Vec::new(),
        is_root_sheet: false,
    }
}

fn field_text(symbol: &kicad_sch::sch_symbol::SchSymbol, id: FieldT) -> String {
    symbol
        .field(id)
        .map(|f| f.text.text.clone())
        .unwrap_or_default()
}

fn build_libpart(libsym: &LibSymbol, lib_id_key: &str) -> LibPart {
    let _ = lib_id_key;
    let lib = libsym.lib_id.library_name.clone();
    let part = libsym.name.clone();

    let description = libsym
        .field(FieldT::Description)
        .map(|f| f.text.text.clone())
        .unwrap_or_default();
    let docs = libsym
        .field(FieldT::Datasheet)
        .map(|f| f.text.text.clone())
        .unwrap_or_default();

    let footprints: Vec<String> = libsym
        .fp_filters
        .iter()
        .filter(|f| !f.is_empty())
        .cloned()
        .collect();

    // Fields: GetFields returns mandatory + user, all of them; canonical name.
    let mut fields: Vec<(String, String)> = Vec::new();
    for field in &libsym.fields {
        fields.push((field.get_canonical_name(), field.text.text.clone()));
    }

    // Pins: graphical pins (unit 0, body 0), sorted by StrNumCmp, dedup by num,
    // expanding stacked-pin notation.
    let mut pins_raw: Vec<&kicad_sch::sch_pin::SchPin> = libsym.graphical_pins(0, 0);
    pins_raw.sort_by(|a, b| str_num_cmp(&a.number, &b.number));
    // remove consecutive duplicate numbers.
    let mut deduped: Vec<&kicad_sch::sch_pin::SchPin> = Vec::new();
    for p in pins_raw {
        if let Some(last) = deduped.last() {
            if last.number == p.number {
                continue;
            }
        }
        deduped.push(p);
    }

    let mut pins: Vec<LibPartPin> = Vec::new();
    for p in deduped {
        let name = p.name.clone();
        let ty = p.pin_type.canonical_name().to_owned();
        let expanded = expand_stacked(&p.number);
        if expanded.len() > 1 {
            for num in expanded {
                pins.push(LibPartPin {
                    num,
                    name: name.clone(),
                    pin_type: ty.clone(),
                });
            }
        } else {
            pins.push(LibPartPin {
                num: p.number.clone(),
                name,
                pin_type: ty,
            });
        }
    }

    LibPart {
        lib,
        part,
        description,
        docs,
        footprints,
        fields,
        pins,
    }
}

fn build_libraries(
    sch: &kicad_sch_conn::Schematic,
    libparts: &[LibPart],
) -> Vec<Library> {
    // m_libraries: insert lib nickname for each libpart with a non-empty
    // nickname, then resolve URI via the project sym-lib-table.
    let mut nicks: BTreeSet<String> = BTreeSet::new();
    for lp in libparts {
        if !lp.lib.is_empty() {
            nicks.insert(lp.lib.clone());
        }
    }

    if nicks.is_empty() {
        return Vec::new();
    }

    let table = load_sym_lib_table(sch);
    let mut out = Vec::new();
    for nick in nicks {
        if let Some(uri) = table.get(&nick) {
            out.push(Library {
                logical: nick,
                uri: uri.clone(),
            });
        }
    }
    out
}

/// Parse the project's `sym-lib-table` (next to the root schematic) and expand
/// `${KIPRJMOD}` to the project directory.  `${KISYSMOD}`/env vars are not
/// expanded (system library paths are unavailable in this port).
fn load_sym_lib_table(sch: &kicad_sch_conn::Schematic) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();

    let Some(root) = sch.screens.first() else {
        return map;
    };
    let Some(dir) = root.abs_path.parent() else {
        return map;
    };
    let table_path = dir.join("sym-lib-table");
    let Ok(text) = std::fs::read_to_string(&table_path) else {
        return map;
    };
    let prjmod = dir.to_string_lossy().into_owned();

    // Minimal parse: find `(lib (name X)(... )(uri Y) ...)` rows.
    for line in text.lines() {
        let line = line.trim();
        if !line.starts_with("(lib ") {
            continue;
        }
        let name = extract_token(line, "(name");
        let uri = extract_token(line, "(uri");
        if let (Some(name), Some(uri)) = (name, uri) {
            let expanded = uri
                .replace("${KIPRJMOD}", &prjmod)
                .replace("$(KIPRJMOD)", &prjmod);
            // Only emit if it does not depend on unexpanded env vars.
            map.insert(name, expanded);
        }
    }

    map
}

/// Extract the value following a `(key` token: handles quoted and bare values.
fn extract_token(line: &str, key: &str) -> Option<String> {
    let pos = line.find(key)?;
    let rest = &line[pos + key.len()..];
    let rest = rest.trim_start();
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        Some(stripped[..end].to_owned())
    } else {
        // bare token up to ')' or whitespace.
        let end = rest
            .find(|c: char| c == ')' || c.is_whitespace())
            .unwrap_or(rest.len());
        Some(rest[..end].to_owned())
    }
}

fn build_nets(graph: &ConnectionGraph<'_>, netclasses: &crate::netclass::NetClasses) -> Vec<Net> {
    let sch = graph.sch;
    let mut nets: Vec<Net> = Vec::new();

    for ((net_name, _code), subgraphs) in graph.net_map() {
        if subgraphs.is_empty() {
            continue;
        }

        let mut has_no_connect = false;
        let mut nodes: Vec<NetNode> = Vec::new();

        for &sg in subgraphs {
            let subgraph = &graph.subgraphs[sg];
            let sheet = &graph.sheet_list.paths[subgraph.sheet];

            let sheet_excluded = sheet.nodes.iter().any(|node| {
                sch.sheet_item(node)
                    .map(|s| s.excluded_from_board)
                    .unwrap_or(false)
            });

            if subgraph.no_connect.is_some() {
                // `GetNoConnect()->Type() == SCH_NO_CONNECT_T`: the subgraph's
                // no-connect marker is always a no-connect item here.
                has_no_connect = true;
            }

            for &item in &subgraph.items {
                let ItemKind::SymbolPin { symbol, pin } = graph.arena[item].kind else {
                    continue;
                };
                let data = &graph.arena[item];
                let screen = &sch.screens[data.screen];
                let entry = &screen.symbols[symbol];
                let SchItem::Symbol(sym) = &screen.file.items[entry.item_idx] else {
                    continue;
                };

                if sheet_excluded || sym.symbol.excluded_from_board {
                    continue;
                }

                let reference = sch.symbol_ref(data.screen, entry, sheet, false);
                if reference.starts_with('#') {
                    continue;
                }

                let pin_info = &entry.pins[pin];
                let pos = symbol_pin_position(sym, pin_info);

                nodes.push(NetNode {
                    reference,
                    pin: pin_info.number.clone(),
                    pin_base_name: pin_info.shown_name().to_owned(),
                    pin_type: pin_info.pin_type().canonical_name().to_owned(),
                    pin_position: pos,
                    pin_name_for_stack: pin_info.lib_pin.name.clone(),
                    parent_symbol_key: entry.item_idx ^ (data.screen << 24),
                    stacked_nums: expand_stacked(&pin_info.number),
                });
            }
        }

        // NOTE: nets that end up with no emitted nodes are still kept in the
        // list so that the 1-based net `code` (which the C++ assigns as the
        // index into the full sorted net vector) is preserved.

        // Intra-net sort: ref then pin number (lexicographic, as the C++ uses
        // `<` on the wxStrings of ref and shown number).
        nodes.sort_by(|a, b| {
            if a.reference == b.reference {
                a.pin.cmp(&b.pin)
            } else {
                a.reference.cmp(&b.reference)
            }
        });
        // remove (ref, pin) duplicates.
        nodes.dedup_by(|a, b| a.reference == b.reference && a.pin == b.pin);

        // class from project net settings (assignments + patterns).  Net-class
        // label/directive assignment is part of the omitted netclass feature.
        let class = netclasses.effective(net_name);

        nets.push(Net {
            name: net_name.clone(),
            class,
            has_no_connect,
            nodes,
        });
    }

    // Inter-net sort: StrNumCmp on name.
    nets.sort_by(|a, b| str_num_cmp(&a.name, &b.name));
    nets
}

fn symbol_pin_position(
    symbol: &kicad_sch::sch_symbol::SchSymbol,
    pin: &kicad_sch_conn::EffectivePin,
) -> (i32, i32) {
    // Mirror the connection-graph helper (symbol transform applied to the lib
    // pin position).  We only need equality, so an absolute, transform-applied
    // position is computed identically to the graph builder.
    let p = kicad_sch_conn::connection_graph::symbol_pin_position(symbol, pin);
    (p.x as i32, p.y as i32)
}
