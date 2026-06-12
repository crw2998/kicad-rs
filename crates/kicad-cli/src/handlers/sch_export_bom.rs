//! `sch export bom` — port of `command_sch_export_bom.cpp` +
//! `EESCHEMA_JOBS_HANDLER::JobExportBom` (`eeschema_jobs_handler.cpp:560`)
//! and the `FIELDS_EDITOR_GRID_DATA_MODEL` subset it drives
//! (`eeschema/fields_data_model.cpp`): column construction, BOM preset
//! application, row building (unit merge + group-by), sorting, reference
//! shorthand and CSV export — including the master `--variant` /
//! `${VARIANT}` multi-output plumbing.
//!
//! Documented deviations (all NOTE(kicad parity)):
//! * `${...}` text variables embedded in *field values* are not expanded
//!   (`ExpandTextVars` with the symbol resolver) — only the generated-field
//!   *columns* (`${QUANTITY}`, `${ITEM_NUMBER}`, attribute flags) are
//!   resolved. None of the QA fixtures embed text vars in exported fields.
//! * `ConvertKIIDsToRefs` is not applied (no `${KIID}` references in the
//!   corpus).
//! * BOM presets stored in the schematic settings (`--preset` /
//!   `--format-preset`) are looked up among the built-in presets only.
//! * Private fields are not modeled by kicad-sch (treated as public).

use std::collections::BTreeSet;
use std::path::Path;

use kicad_sch::sch_screen::SchItem;
use kicad_sch::template_fieldnames::{get_canonical_field_name, FieldT};
use kicad_sch_conn::sch_sheet_path::{SheetList, SheetPath};
use kicad_sch_conn::Schematic;

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::Output;

const QUANTITY_VARIABLE: &str = "${QUANTITY}";
const ITEM_NUMBER_VARIABLE: &str = "${ITEM_NUMBER}";

/// `IsGeneratedField` (`common/common.cpp:460`): `^\$\{\w*\}$`.
fn is_generated_field(name: &str) -> bool {
    name.starts_with("${")
        && name.ends_with('}')
        && name[2..name.len() - 1]
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_')
}

/// `GetGeneratedFieldDisplayName`: the token name itself.
fn generated_field_display_name(name: &str) -> String {
    if is_generated_field(name) {
        name[2..name.len() - 1].to_owned()
    } else {
        name.to_owned()
    }
}

/// `FIELDS_EDITOR_GRID_DATA_MODEL::isAttribute`.
fn is_attribute(field_name: &str) -> bool {
    matches!(
        field_name,
        "${DNP}" | "${EXCLUDE_FROM_BOARD}" | "${EXCLUDE_FROM_BOM}" | "${EXCLUDE_FROM_SIM}"
    )
}

/// One symbol reference (`SCH_REFERENCE`): a placed symbol unit on a sheet.
struct RefEntry {
    /// Full reference, e.g. `R12` (or `R?` when unannotated).
    full_ref: String,
    /// Letter prefix (`GetRef()`), e.g. `R`.
    ref_base: String,
    /// Numeric part (`m_numRef`), -1 when unannotated.
    ref_num: i64,
    screen: usize,
    item_idx: usize,
    path_idx: usize,
}

struct Column {
    field_name: String,
    label: String,
    show: bool,
    group: bool,
}

/// `BOM_FIELD` of a preset.
struct PresetField {
    name: String,
    label: String,
    show: bool,
    group_by: bool,
}

struct DataModel<'a> {
    sch: &'a Schematic,
    paths: Vec<SheetPath>,
    refs: Vec<RefEntry>,
    cols: Vec<Column>,
    rows: Vec<Vec<usize>>, // groups of indices into refs
    sort_col: usize,
    sort_asc: bool,
    grouping_enabled: bool,
    exclude_dnp: bool,
    filter: String,
    current_variant: String,
}

impl<'a> DataModel<'a> {
    fn field_name_col(&self, name: &str) -> Option<usize> {
        self.cols
            .iter()
            .position(|c| c.field_name.eq_ignore_ascii_case(name))
    }

    fn symbol(&self, r: &RefEntry) -> &kicad_sch::sch_symbol::SchSymbol {
        let SchItem::Symbol(symbol) = &self.sch.screens[r.screen].file.items[r.item_idx] else {
            unreachable!("RefEntry always points at a symbol item");
        };
        symbol
    }

    /// `SCH_SYMBOL::GetDNP( path, variant )` + variant override.
    fn symbol_dnp(&self, r: &RefEntry, variant: &str) -> bool {
        let symbol = self.symbol(r);
        let kiid_path = self.paths[r.path_idx].kiid_path();

        if !variant.is_empty() {
            if let Some(inst) = symbol.instances.iter().find(|i| i.path == kiid_path) {
                if let Some(v) = inst.variants.get(variant) {
                    return v.dnp;
                }
            }
        }

        symbol.symbol.dnp
    }

    fn symbol_excluded_from_bom(&self, r: &RefEntry, variant: &str) -> bool {
        let symbol = self.symbol(r);
        let kiid_path = self.paths[r.path_idx].kiid_path();

        if !variant.is_empty() {
            if let Some(inst) = symbol.instances.iter().find(|i| i.path == kiid_path) {
                if let Some(v) = inst.variants.get(variant) {
                    return v.excluded_from_bom;
                }
            }
        }

        symbol.symbol.excluded_from_bom
    }

    fn symbol_excluded_from_board(&self, r: &RefEntry) -> bool {
        self.symbol(r).symbol.excluded_from_board
    }

    fn symbol_excluded_from_sim(&self, r: &RefEntry) -> bool {
        self.symbol(r).symbol.excluded_from_sim
    }

    /// `getAttributeValue`.
    fn attribute_value(&self, r: &RefEntry, attr: &str, variant: &str) -> String {
        let v = match attr {
            "${DNP}" => self.symbol_dnp(r, variant),
            "${EXCLUDE_FROM_BOARD}" => self.symbol_excluded_from_board(r),
            "${EXCLUDE_FROM_BOM}" => self.symbol_excluded_from_bom(r, variant),
            "${EXCLUDE_FROM_SIM}" => self.symbol_excluded_from_sim(r),
            _ => false,
        };
        if v { "1".to_owned() } else { "0".to_owned() }
    }

    /// `SCH_FIELD::GetText( path, variant )`: variant field override else the
    /// stored text. Case-insensitive field lookup
    /// (`FindFieldCaseInsensitive`); mandatory fields match their canonical
    /// names.
    fn field_text(&self, r: &RefEntry, field_name: &str, variant: &str) -> Option<String> {
        let symbol = self.symbol(r);

        let field = symbol.fields.iter().find(|f| {
            let name = if f.id == FieldT::User {
                f.name.clone()
            } else {
                get_canonical_field_name(f.id)
            };
            name.eq_ignore_ascii_case(field_name)
        })?;

        let canonical = if field.id == FieldT::User {
            field.name.clone()
        } else {
            get_canonical_field_name(field.id)
        };

        if !variant.is_empty() {
            let kiid_path = self.paths[r.path_idx].kiid_path();
            if let Some(inst) = symbol.instances.iter().find(|i| i.path == kiid_path) {
                if let Some(v) = inst.variants.get(variant) {
                    if let Some(over) = v.fields.get(&canonical) {
                        return Some(over.clone());
                    }
                }
            }
        }

        Some(field.text.text.clone())
    }

    /// `getFieldShownText` for generated-field column names: resolves
    /// `${DNP}`-style tokens through the symbol (`ResolveTextVar` subset).
    fn generated_shown_text(&self, r: &RefEntry, field_name: &str, variant: &str) -> String {
        match field_name {
            "${DNP}" => {
                if self.symbol_dnp(r, variant) {
                    "DNP".to_owned()
                } else {
                    String::new()
                }
            }
            "${EXCLUDE_FROM_BOM}" => {
                if self.symbol_excluded_from_bom(r, variant) {
                    "Excluded from BOM".to_owned()
                } else {
                    String::new()
                }
            }
            "${EXCLUDE_FROM_BOARD}" => {
                if self.symbol_excluded_from_board(r) {
                    "Excluded from board".to_owned()
                } else {
                    String::new()
                }
            }
            "${EXCLUDE_FROM_SIM}" => {
                if self.symbol_excluded_from_sim(r) {
                    "Excluded from simulation".to_owned()
                } else {
                    String::new()
                }
            }
            _ => String::new(),
        }
    }

    /// The raw per-reference value of a column (the data-store value).
    fn store_value(&self, r: &RefEntry, field_name: &str, variant: &str) -> String {
        if is_attribute(field_name) {
            return self.attribute_value(r, field_name, variant);
        }

        if let Some(text) = self.field_text(r, field_name, variant) {
            return text;
        }

        if is_generated_field(field_name) {
            return field_name.to_owned();
        }

        String::new()
    }

    fn col_is_reference(&self, col: usize) -> bool {
        self.cols[col].field_name.eq_ignore_ascii_case("Reference")
    }

    fn col_is_quantity(&self, col: usize) -> bool {
        self.cols[col].field_name == QUANTITY_VARIABLE
    }

    fn col_is_item_number(&self, col: usize) -> bool {
        self.cols[col].field_name == ITEM_NUMBER_VARIABLE
    }

    /// `GetValue( const DATA_MODEL_ROW&, ... )` with resolveVars semantics.
    fn group_value(
        &self,
        group: &[usize],
        item_number: usize,
        col: usize,
        ref_delim: &str,
        ref_range_delim: &str,
        list_mixed: bool,
    ) -> String {
        let field_name = &self.cols[col].field_name;

        if self.col_is_reference(col) || self.col_is_quantity(col) || self.col_is_item_number(col) {
            // Dedup other units of multi-unit parts (sorted by natural ref).
            let mut refs: Vec<&RefEntry> = group.iter().map(|&i| &self.refs[i]).collect();
            refs.sort_by(|a, b| natural_cmp(&a.full_ref, &b.full_ref));
            refs.dedup_by(|a, b| a.ref_num >= 0 && a.full_ref == b.full_ref);

            if self.col_is_reference(col) {
                return shorthand(&refs, ref_delim, ref_range_delim);
            } else if self.col_is_quantity(col) {
                return format!("{}", refs.len());
            } else {
                return format!("{item_number}");
            }
        }

        let mut mixed: BTreeSet<String> = BTreeSet::new();
        let mut field_value = String::new();

        for (n, &i) in group.iter().enumerate() {
            let r = &self.refs[i];
            let mut v = self.store_value(r, field_name, &self.current_variant);

            // resolveVars: generated columns resolve through the symbol.
            if is_generated_field(field_name) {
                v = self.generated_shown_text(r, field_name, &self.current_variant);
            }

            if list_mixed {
                mixed.insert(v);
            } else if n == 0 {
                field_value = v;
            } else if field_value != v {
                return String::new(); // INDETERMINATE_STATE
            }
        }

        if list_mixed {
            field_value = mixed
                .iter()
                .filter(|v| !v.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(",");
        }

        field_value
    }

    /// `groupMatch`.
    fn group_match(&self, lh: usize, rh: usize) -> bool {
        let Some(ref_col) = self.field_name_col("Reference") else {
            return false;
        };

        let lh_ref = &self.refs[lh];
        let rh_ref = &self.refs[rh];
        let mut match_found = false;

        if self.cols[ref_col].group {
            if lh_ref.ref_base != rh_ref.ref_base {
                return false;
            }
            match_found = true;
        }

        for (i, col) in self.cols.iter().enumerate() {
            if i == ref_col || !col.group {
                continue;
            }

            let resolve = |r: &RefEntry| -> String {
                if is_generated_field(&col.field_name) {
                    self.generated_shown_text(r, &col.field_name, &self.current_variant)
                } else {
                    self.store_value(r, &col.field_name, &self.current_variant)
                }
            };

            if resolve(lh_ref) != resolve(rh_ref) {
                return false;
            }

            match_found = true;
        }

        match_found
    }

    /// `RebuildRows` + `Sort`.
    fn rebuild_rows(&mut self) {
        self.rows.clear();

        for i in 0..self.refs.len() {
            let r = &self.refs[i];

            if !self.filter.is_empty()
                && !wildcard_match(&self.filter.to_lowercase(), &r.full_ref.to_lowercase())
            {
                continue;
            }

            if self.exclude_dnp && self.symbol_dnp(r, &self.current_variant) {
                continue;
            }

            // !m_includeExcluded (the CLI never includes excluded-from-BOM).
            if self.symbol_excluded_from_bom(r, &self.current_variant) {
                continue;
            }

            let mut match_row: Option<usize> = None;

            for (row_idx, row) in self.rows.iter().enumerate() {
                let row_ref = row[0];

                // unitMatch: same full annotated reference.
                let unit_match = self.refs[i].ref_num >= 0
                    && self.refs[i].full_ref == self.refs[row_ref].full_ref;

                if unit_match || (self.grouping_enabled && self.group_match(i, row_ref)) {
                    match_row = Some(row_idx);
                    break;
                }
            }

            match match_row {
                Some(row_idx) => self.rows[row_idx].push(i),
                None => self.rows.push(vec![i]),
            }
        }

        // Sort each group so the first reference is the lowest.
        for row in self.rows.iter_mut() {
            row.sort_by(|&a, &b| natural_cmp(&self.refs[a].full_ref, &self.refs[b].full_ref));
        }

        // Sort rows: primary key sortCol, secondary natural reference.
        let sort_col = self.sort_col;
        let asc = self.sort_asc;
        let mut order: Vec<usize> = (0..self.rows.len()).collect();
        order.sort_by(|&a, &b| {
            let lhs = self
                .group_value(&self.rows[a], 0, sort_col, ", ", "-", false)
                .trim()
                .to_owned();
            let rhs = self
                .group_value(&self.rows[b], 0, sort_col, ", ", "-", false)
                .trim()
                .to_owned();

            let cmp = if lhs == rhs || self.col_is_reference(sort_col) {
                natural_cmp(
                    &self.refs[self.rows[a][0]].full_ref,
                    &self.refs[self.rows[b][0]].full_ref,
                )
            } else {
                natural_cmp(&lhs, &rhs)
            };

            if asc { cmp } else { cmp.reverse() }
        });

        self.rows = order.into_iter().map(|i| std::mem::take(&mut self.rows[i])).collect();
    }

    /// `Export( const BOM_FMT_PRESET& )`.
    fn export(&self, fmt: &FmtPreset) -> String {
        let mut out = String::new();

        let Some(last_col) = self.cols.iter().rposition(|c| c.show) else {
            return out;
        };

        let format_field = |field: &str, last: bool| -> String {
            let mut field = field.to_owned();

            if !fmt.keep_line_breaks {
                field = field.replace(['\r', '\n'], "");
            }

            if !fmt.keep_tabs {
                field = field.replace('\t', "");
            }

            if !fmt.string_delimiter.is_empty() {
                field = field.replace(
                    &fmt.string_delimiter,
                    &format!("{}{}", fmt.string_delimiter, fmt.string_delimiter),
                );
            }

            format!(
                "{}{}{}{}",
                fmt.string_delimiter,
                field,
                fmt.string_delimiter,
                if last { "\n" } else { &fmt.field_delimiter }
            )
        };

        for (col, c) in self.cols.iter().enumerate() {
            if !c.show {
                continue;
            }
            out.push_str(&format_field(&c.label, col == last_col));
        }

        for (n, row) in self.rows.iter().enumerate() {
            for (col, c) in self.cols.iter().enumerate() {
                if !c.show {
                    continue;
                }
                let v = self.group_value(
                    row,
                    n + 1,
                    col,
                    &fmt.ref_delimiter,
                    &fmt.ref_range_delimiter,
                    true,
                );
                out.push_str(&format_field(&v, col == last_col));
            }
        }

        out
    }
}

/// `SCH_REFERENCE_LIST::Shorthand` (`sch_reference_list.cpp:899`).
fn shorthand(refs: &[&RefEntry], ref_delim: &str, ref_range_delim: &str) -> String {
    let mut ret = String::new();
    let mut i = 0;

    while i < refs.len() {
        let base = &refs[i].ref_base;
        let num = refs[i].ref_num;

        let mut range = 1usize;

        while i + range < refs.len()
            && refs[i + range].ref_base == *base
            && num >= 0
            && refs[i + range].ref_num == num + range as i64
        {
            range += 1;

            if range == 2 && ref_range_delim.is_empty() {
                break;
            }
        }

        if !ret.is_empty() {
            ret.push_str(ref_delim);
        }

        if range == 1 {
            ret.push_str(&refs[i].full_ref);
        } else if range == 2 || ref_range_delim.is_empty() {
            ret.push_str(&refs[i].full_ref);
            ret.push_str(ref_delim);
            ret.push_str(&refs[i + 1].full_ref);
        } else {
            ret.push_str(&refs[i].full_ref);
            ret.push_str(ref_range_delim);
            ret.push_str(&refs[i + range - 1].full_ref);
        }

        i += range;
    }

    ret
}

/// `StrNumCmp(…, ignoreCase=true)` — natural string compare.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    natord::compare_ignore_case(a, b)
}

/// Minimal wildcard matcher for the `--filter` string (`EDA_COMBINED_MATCHER`
/// wildcard context: `*` and `?`).
fn wildcard_match(pattern: &str, text: &str) -> bool {
    fn inner(p: &[char], t: &[char]) -> bool {
        if p.is_empty() {
            return t.is_empty();
        }
        match p[0] {
            '*' => inner(&p[1..], t) || (!t.is_empty() && inner(p, &t[1..])),
            '?' => !t.is_empty() && inner(&p[1..], &t[1..]),
            c => !t.is_empty() && t[0] == c && inner(&p[1..], &t[1..]),
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    // The C++ matcher finds the pattern anywhere in the ref.
    if p.iter().any(|&c| c == '*' || c == '?') {
        inner(&p, &t)
    } else {
        text.contains(pattern)
    }
}

struct FmtPreset {
    field_delimiter: String,
    string_delimiter: String,
    ref_delimiter: String,
    ref_range_delimiter: String,
    keep_tabs: bool,
    keep_line_breaks: bool,
}

/// `convertStringList`: comma-split.
fn convert_string_list(s: &str) -> Vec<String> {
    if s.is_empty() {
        Vec::new()
    } else {
        s.split(',').map(|x| x.to_owned()).collect()
    }
}

/// Split a full reference like `R12` into (`R`, 12); unannotated → (`R?`→`R`, -1).
fn split_ref(full: &str) -> (String, i64) {
    let trimmed = full.trim_end_matches(|c: char| c.is_ascii_digit());

    if trimmed.len() == full.len() {
        // No trailing number (e.g. "R?").
        (full.trim_end_matches('?').to_owned(), -1)
    } else {
        let num = full[trimmed.len()..].parse::<i64>().unwrap_or(-1);
        (trimmed.to_owned(), num)
    }
}

pub fn run(args: &ParsedArgs) -> Output {
    let input = args.get_or_default("input", "").to_owned();

    // COMMAND::Perform (command.cpp:100): multi-variant outputs must carry a
    // ${VARIANT} placeholder.
    let variant_names: Vec<String> = args.appended("--variant").to_vec();
    let configured_output = args.get_or_default("--output", "").to_owned();

    if variant_names.len() > 1
        && !configured_output.is_empty()
        && !configured_output.contains("${VARIANT}")
    {
        return Output::code(exit_codes::ERR_ARGS).err(
            "When specifying multiple variants, the output path must contain ${VARIANT} to \
             generate separate output files for each variant.\n",
        );
    }

    if !Path::new(&input).is_file() {
        return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
            .err("Schematic file does not exist or is not accessible\n");
    }

    let sch = match Schematic::load(Path::new(&input)) {
        Ok(s) => s,
        Err(_) => return Output::code(exit_codes::ERR_INVALID_INPUT_FILE),
    };

    let mut current_variant = String::new();

    if let Some(first) = variant_names.first() {
        if first != "all" {
            current_variant = first.clone();
        }
    }

    // SCH_SHEET_LIST::GetSymbols( …, SYMBOL_FILTER_NON_POWER, false ).
    let mut list = SheetList::build(&sch);
    list.sort_by_page_numbers(&sch, true);
    let paths = list.paths.clone();

    let mut refs: Vec<RefEntry> = Vec::new();
    let mut user_field_names: BTreeSet<String> = BTreeSet::new();

    for (path_idx, path) in paths.iter().enumerate() {
        let screen_idx = path.last_screen().unwrap_or(sch.root_screen);
        let screen = &sch.screens[screen_idx];

        for entry in &screen.symbols {
            let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
                continue;
            };

            let reference = sch.symbol_ref(screen_idx, entry, path, false);

            // Pseudo-symbols (power) have '#'-prefixed refs; orphans (no lib
            // symbol) are skipped (aForceIncludeOrphanSymbols = false).
            if reference.starts_with('#') || entry.lib_symbol.is_none() {
                continue;
            }

            let (ref_base, ref_num) = split_ref(&reference);

            refs.push(RefEntry {
                full_ref: reference,
                ref_base,
                ref_num,
                screen: screen_idx,
                item_idx: entry.item_idx,
                path_idx,
            });

            for f in &symbol.fields {
                if f.id == FieldT::User {
                    user_field_names.insert(f.name.clone());
                }
            }
        }
    }

    // Column construction (JobExportBom): mandatory, generated, attribute,
    // then user fields.
    let mut cols: Vec<Column> = Vec::new();
    let add_column = |cols: &mut Vec<Column>, name: &str, label: String| {
        if !cols.iter().any(|c| c.field_name.eq_ignore_ascii_case(name)) {
            cols.push(Column {
                field_name: name.to_owned(),
                label,
                show: false,
                group: false,
            });
        }
    };

    for id in [
        FieldT::Reference,
        FieldT::Value,
        FieldT::Footprint,
        FieldT::Datasheet,
        FieldT::Description,
    ] {
        let name = get_canonical_field_name(id);
        add_column(&mut cols, &name, name.clone());
    }

    for name in [
        QUANTITY_VARIABLE,
        ITEM_NUMBER_VARIABLE,
        "${DNP}",
        "${EXCLUDE_FROM_BOM}",
        "${EXCLUDE_FROM_BOARD}",
        "${EXCLUDE_FROM_SIM}",
    ] {
        add_column(&mut cols, name, generated_field_display_name(name));
    }

    for name in &user_field_names {
        add_column(&mut cols, name, generated_field_display_name(name));
    }

    let mut model = DataModel {
        sch: &sch,
        paths,
        refs,
        cols,
        rows: Vec::new(),
        sort_col: 0,
        sort_asc: true,
        grouping_enabled: true, // JOB_EXPORT_SCH_BOM ctor: m_groupSymbols = true
        exclude_dnp: false,
        filter: String::new(),
        current_variant: current_variant.clone(),
    };

    // normalizeFieldName (eeschema_jobs_handler.cpp:711).
    let normalize = |model: &DataModel, name: &str| -> String {
        if name.is_empty() || is_generated_field(name) {
            return name.to_owned();
        }
        let wrapped = format!("${{{name}}}");
        if is_generated_field(&wrapped) && model.field_name_col(&wrapped).is_some() {
            return wrapped;
        }
        name.to_owned()
    };

    // Build the preset from the CLI args.
    let mut fields_ordered = convert_string_list(args.get_or_default(
        "--fields",
        "Reference,Value,Footprint,QUANTITY,DNP",
    ));
    let mut fields_labels =
        convert_string_list(args.get_or_default("--labels", "Refs,Value,Footprint,Qty,DNP"));

    // We only apply the default labels if the default fields are used.
    if args.is_used("--fields") && !args.is_used("--labels") {
        fields_labels.clear();
    }

    if fields_ordered.is_empty() {
        fields_ordered = convert_string_list("Reference,Value,Footprint,QUANTITY,DNP");
    }

    let group_by = convert_string_list(args.get_or_default("--group-by", ""));
    let sort_field_raw = args.get_or_default("--sort-field", "Reference").to_owned();
    let sort_asc = args.get_or_default("--sort-asc", "true") != "false";
    let filter_string = args.get_or_default("--filter", "").to_owned();
    let exclude_dnp = args.flag("--exclude-dnp");

    if args.flag("--include-excluded-from-bom") {
        // Deprecated; warning only (stdout in the C++).
    }

    let mut preset_fields: Vec<PresetField> = Vec::new();

    for (i, raw_field_name) in fields_ordered.iter().enumerate() {
        let field_name = normalize(&model, raw_field_name);

        if field_name.is_empty() {
            continue;
        }

        if field_name == "*" {
            // Wildcard: every model field not otherwise listed.
            for c in &model.cols {
                let already = preset_fields.iter().any(|f| f.name == c.field_name);
                let later = fields_ordered
                    .iter()
                    .any(|f| normalize(&model, f) == c.field_name);

                if !already && !later {
                    preset_fields.push(PresetField {
                        name: c.field_name.clone(),
                        label: c.field_name.clone(),
                        show: true,
                        group_by: false,
                    });
                }
            }
            continue;
        }

        // "__" prefix hides the column.
        let (show, name) = if let Some(stripped) = field_name.strip_prefix("__") {
            (false, stripped.to_owned())
        } else {
            (true, field_name.clone())
        };

        let group_this = group_by.contains(&name) || group_by.contains(raw_field_name);

        let label = if fields_labels.len() > i && !fields_labels[i].is_empty() {
            fields_labels[i].clone()
        } else if is_generated_field(&name) {
            generated_field_display_name(&name)
        } else {
            name.clone()
        };

        preset_fields.push(PresetField {
            name,
            label,
            show,
            group_by: group_this,
        });
    }

    // ApplyBomPreset: set show/group/label per column (adding missing ones)
    // and the field order.
    let mut order: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    for f in &preset_fields {
        if seen.contains(&f.name) {
            continue;
        }
        seen.insert(f.name.clone());
        order.push(f.name.clone());

        let col = match model.field_name_col(&f.name) {
            Some(c) => {
                model.cols[c].label = f.label.clone();
                c
            }
            None => {
                model.cols.push(Column {
                    field_name: f.name.clone(),
                    label: f.label.clone(),
                    show: false,
                    group: false,
                });
                model.cols.len() - 1
            }
        };

        model.cols[col].group = f.group_by;
        model.cols[col].show = f.show;
    }

    // SetFieldsOrder.
    let mut found_count = 0usize;
    for new_field in &order {
        if found_count >= model.cols.len() {
            break;
        }
        if let Some(pos) = model.cols[found_count..]
            .iter()
            .position(|c| &c.field_name == new_field)
        {
            model.cols.swap(found_count, found_count + pos);
            found_count += 1;
        } else if model.cols[..found_count].iter().any(|c| &c.field_name == new_field) {
            // already placed
        }
    }

    let sort_field = normalize(&model, &sort_field_raw);
    model.sort_col = model
        .field_name_col(&sort_field)
        .or_else(|| model.field_name_col("Reference"))
        .unwrap_or(0);
    model.sort_asc = sort_asc;
    model.filter = filter_string;
    model.exclude_dnp = exclude_dnp;

    let fmt = FmtPreset {
        field_delimiter: args.get_or_default("--field-delimiter", ",").to_owned(),
        string_delimiter: args.get_or_default("--string-delimiter", "\"").to_owned(),
        ref_delimiter: args.get_or_default("--ref-delimiter", ",").to_owned(),
        ref_range_delimiter: args.get_or_default("--ref-range-delimiter", "-").to_owned(),
        keep_tabs: args.flag("--keep-tabs"),
        keep_line_breaks: args.flag("--keep-line-breaks"),
    };

    // Default output: <schematic>.csv (file name only, resolved in the cwd).
    let configured = if configured_output.is_empty() {
        Path::new(&input)
            .file_stem()
            .map(|s| format!("{}.csv", s.to_string_lossy()))
            .unwrap_or_else(|| "bom.csv".to_owned())
    } else {
        configured_output
    };

    let has_variant_placeholder = configured.contains("${VARIANT}");

    let variants_to_process: Vec<String> = if variant_names.len() > 1 && has_variant_placeholder {
        variant_names.clone()
    } else {
        vec![current_variant.clone()]
    };

    for variant_name in &variants_to_process {
        model.current_variant = variant_name.clone();
        model.rebuild_rows();

        let out_path = if has_variant_placeholder {
            configured.replace("${VARIANT}", variant_name)
        } else {
            configured.clone()
        };

        if let Some(parent) = Path::new(&out_path).parent() {
            if !parent.as_os_str().is_empty() && std::fs::create_dir_all(parent).is_err() {
                return Output::code(exit_codes::ERR_INVALID_OUTPUT_CONFLICT)
                    .err("Failed to create output directory\n");
            }
        }

        let csv = model.export(&fmt);

        if std::fs::write(&out_path, csv).is_err() {
            return Output::code(exit_codes::ERR_INVALID_INPUT_FILE)
                .err(format!("Unable to open destination '{out_path}'"));
        }
    }

    Output::code(exit_codes::SUCCESS)
}
