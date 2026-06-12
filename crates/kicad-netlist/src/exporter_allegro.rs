//! `allegro` netlist (`netlist_exporter_allegro.cpp`), matching current
//! **master** output: leading `(NETLIST)` line, section order
//! `$PACKAGES` → `$A_PROPERTIES` → `$NETS` → `$END`, quoted package lines
//! `! 'device' ! 'value' ; R1,` and quoted `'ROOM' '/' ; …` properties.
//! (The installed 9.0.2 binary emits an older flavour — unquoted
//! `!device!value;,` lines, `$NETS` before `$PACKAGES`, no `$END` — so the
//! oracle test compares it set-wise; see `tests/oracle.rs`.)
//!
//! The per-device `devices/*.txt` files written as a side effect by the C++
//! exporter are NOT produced here — only the netlist text, which is what is
//! byte-compared.

use std::collections::BTreeMap;

use kicad_sch::sch_screen::SchItem;
use kicad_sch::template_fieldnames::FieldT;
use kicad_sch_conn::connection_graph::{ConnectionGraph, ItemKind};
use kicad_sch_conn::sch_sheet_path::SheetPath;



struct Comp {
    reference: String,
    value: String,
    footprint: String,
    sheet_human: String,
    /// All field (name, shown-text) pairs for `getGroupField` lookups.
    fields: Vec<(String, String)>,
}

/// Serialize the allegro netlist (9.0.2 flavour).
pub fn write(graph: &ConnectionGraph<'_>, date: &str) -> String {
    let sch = graph.sch;
    let source = sch
        .screens
        .first()
        .map(|s| s.abs_path.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut out = String::new();
    out.push_str("(NETLIST)\n");
    out.push_str(&format!("(Source: {})\n", source));
    out.push_str(&format!("(Date: {})\n", date));

    // Gather components (extractComponentsInfo): ordered by sheet then ref
    // (StrNumCmp), skipping excluded-from-board and pinless symbols.
    let mut comps: Vec<Comp> = Vec::new();
    for (sheet_idx, path) in graph.sheet_list.paths.iter().enumerate() {
        let screen_idx = path.last_screen().unwrap_or(sch.root_screen);
        let screen = &sch.screens[screen_idx];
        let _ = sheet_idx;

        // Order this sheet's symbols by ref (StrNumCmp).
        let mut entries: Vec<usize> = (0..screen.symbols.len()).collect();
        entries.sort_by(|&a, &b| {
            kicad_sch_conn::string_utils::str_num_cmp(
                &sch.symbol_ref(screen_idx, &screen.symbols[a], path, false),
                &sch.symbol_ref(screen_idx, &screen.symbols[b], path, false),
            )
        });

        let mut seen_refs: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for entry_idx in entries {
            let entry = &screen.symbols[entry_idx];
            let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
                continue;
            };
            let reference = sch.symbol_ref(screen_idx, entry, path, false);
            if reference.starts_with('#') || symbol.symbol.excluded_from_board {
                continue;
            }
            // multi-unit dedup.
            let unit_count = entry.lib_symbol.as_ref().map(|l| l.unit_count).unwrap_or(0);
            if unit_count > 1 {
                if seen_refs.contains(&reference) {
                    continue;
                }
                seen_refs.insert(reference.clone());
            }
            // Skip symbols with no library pins.
            let pin_count = entry.lib_symbol.as_ref().map(|l| l.graphical_pins(0, 0).len()).unwrap_or(0);
            if pin_count == 0 {
                continue;
            }
            comps.push(Comp {
                reference,
                value: symbol_value_raw(symbol),
                footprint: footprint_raw(symbol),
                sheet_human: path.path_human_readable(sch, false, false),
                fields: symbol_fields(symbol),
            });
        }
    }

    // toAllegroPackages: group by (removeTailDigits(ref), value, footprint) in
    // order, producing device types; then emit sorted by deviceType.
    write_packages(&comps, &mut out);

    // $A_PROPERTIES
    write_properties(&comps, &mut out);

    // $NETS
    write_nets(graph, &mut out);

    out.push_str("$END\n");

    out
}

/// All fields (canonical mandatory names + user names) with their text, for
/// `getGroupField` case-insensitive lookups.
fn symbol_fields(symbol: &kicad_sch::sch_symbol::SchSymbol) -> Vec<(String, String)> {
    symbol
        .fields
        .iter()
        .map(|f| {
            let name = if f.id == FieldT::User {
                f.name.clone()
            } else {
                kicad_sch::template_fieldnames::get_canonical_field_name(f.id)
            };
            (name, f.text.text.clone())
        })
        .collect()
}

/// `getGroupField` — first non-empty case-insensitive match across the
/// group's symbols, sanitized through `formatText`.
fn get_group_field(group: &[&Comp], field_names: &[&str]) -> String {
    for comp in group {
        for want in field_names {
            if let Some((_, v)) = comp
                .fields
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(want))
            {
                if !v.is_empty() {
                    return format_text(v);
                }
            }
        }
    }
    String::new()
}

fn symbol_value_raw(symbol: &kicad_sch::sch_symbol::SchSymbol) -> String {
    symbol
        .field(FieldT::Value)
        .map(|f| f.text.text.clone())
        .unwrap_or_default()
}

fn footprint_raw(symbol: &kicad_sch::sch_symbol::SchSymbol) -> String {
    symbol
        .field(FieldT::Footprint)
        .map(|f| f.text.text.clone())
        .unwrap_or_default()
}

fn write_packages(comps: &[Comp], out: &mut String) {
    // Build groups greedily, reproducing master `toAllegroPackages`
    // (`netlist_exporter_allegro.cpp:300`): a component joins the open group
    // when its value, footprint and tail-digit-stripped reference all match
    // the group's first element. (Master's `it = erase(it); it--;` walk
    // re-examines every element — the 9.0.2 skip-after-erase quirk is gone.)
    let mut remaining: Vec<&Comp> = comps.iter().collect();
    let mut groups: Vec<Vec<&Comp>> = Vec::new();

    while !remaining.is_empty() {
        let first = remaining.remove(0);
        let mut group = vec![first];

        let matches = |c: &Comp| {
            c.value == first.value
                && c.footprint == first.footprint
                && remove_tail_digits(&c.reference) == remove_tail_digits(&first.reference)
        };

        let mut i = 0usize;
        while i < remaining.len() {
            if matches(remaining[i]) {
                group.push(remaining.remove(i));
            } else {
                i += 1;
            }
        }
        groups.push(group);
    }

    // Map deviceType -> (value, tolerance, sorted refs); std::map ordering by
    // deviceType (first-wins on duplicate keys).
    type PackageEntry = (String, String, Vec<String>);
    let mut by_device: BTreeMap<String, PackageEntry> = BTreeMap::new();

    for group in &groups {
        let first = group[0];
        let mut device_type = format!("{}_{}", first.value, first.footprint);
        while device_type.ends_with('_') {
            device_type.pop();
        }
        let device_type = format_device(&device_type);

        // getGroupField( { "Spice_Model", "VALUE" } ) / ( { "TOLERANCE", "TOL" } ).
        let value = get_group_field(group, &["Spice_Model", "VALUE"]);
        let tol = get_group_field(group, &["TOLERANCE", "TOL"]);

        let mut refs: Vec<String> = group.iter().map(|c| c.reference.clone()).collect();
        refs.sort_by(compare_symbol_ref);

        by_device
            .entry(device_type)
            .or_insert_with(|| (value, tol, refs));
    }

    out.push_str("$PACKAGES\n");

    for (device_type, (value, tolerance, refs)) in &by_device {
        // Strip quotes formatText may have added (the print supplies them).
        let mut value = value.clone();
        if value.starts_with('\'') && value.ends_with('\'') && value.len() >= 2 {
            value = value[1..value.len() - 1].to_owned();
        }

        if value.is_empty() && tolerance.is_empty() {
            out.push_str(&format!("! '{device_type}' ; "));
        } else if tolerance.is_empty() {
            out.push_str(&format!("! '{device_type}' ! '{value}' ; "));
        } else {
            out.push_str(&format!("! '{device_type}' ! '{value}' ! {tolerance} ; "));
        }

        push_joined_refs(out, refs);
    }
}

fn write_nets(graph: &ConnectionGraph<'_>, out: &mut String) {
    out.push_str("$NETS\n");

    let sch = graph.sch;

    // `m_netNameNodes` is a `std::multimap` keyed by the *raw* net name, so the
    // emission order is by raw net name; each entry is formatted + uppercased
    // only on output.
    let mut nets: BTreeMap<String, Vec<NodeKey>> = BTreeMap::new();

    for ((net_name, _code), subgraphs) in graph.net_map() {
        let mut nodes: Vec<NodeKey> = Vec::new();
        for &sg in subgraphs {
            let subgraph = &graph.subgraphs[sg];
            let sheet = &graph.sheet_list.paths[subgraph.sheet];
            for &item in &subgraph.items {
                let ItemKind::SymbolPin { symbol, pin } = graph.arena[item].kind else {
                    continue;
                };
                let data = &graph.arena[item];
                let screen = &sch.screens[data.screen];
                let entry = &screen.symbols[symbol];
                if let SchItem::Symbol(s) = &screen.file.items[entry.item_idx] {
                    if s.symbol.excluded_from_board {
                        continue;
                    }
                }
                let reference = sch.symbol_ref(data.screen, entry, sheet, false);
                if reference.starts_with('#') {
                    continue;
                }
                let pin_num = entry.pins[pin].number.clone();
                nodes.push(NodeKey {
                    reference,
                    pin: pin_num,
                });
            }
        }
        if nodes.is_empty() {
            continue;
        }
        // Keyed by the raw net name (multimap order).
        nets.entry(net_name.clone()).or_default().extend(nodes);
    }

    for (raw_name, mut nodes) in nets {
        // stable_sort by NodeKey ordering (ref tail-number then sheet).
        nodes.sort_by(node_cmp);
        nodes.dedup_by(|a, b| a.reference == b.reference && a.pin == b.pin);

        let name = format_text(&raw_name).to_uppercase();
        out.push_str(&format!("{name}; "));
        let conns: Vec<String> = nodes
            .iter()
            .map(|n| format!("{}.{}", n.reference, n.pin))
            .collect();
        push_joined_refs(out, &conns);
    }
}

#[derive(Clone)]
struct NodeKey {
    reference: String,
    pin: String,
}

fn node_cmp(a: &NodeKey, b: &NodeKey) -> std::cmp::Ordering {
    // `NET_NODE::operator<`: same ref → compare pin numbers numerically when
    // both parse as unsigned, else lexicographically; different ref →
    // `CompareSymbolRef` (tail-number aware).
    if a.reference == b.reference {
        match (a.pin.parse::<u64>(), b.pin.parse::<u64>()) {
            (Ok(va), Ok(vb)) => va.cmp(&vb),
            _ => a.pin.cmp(&b.pin),
        }
    } else {
        compare_symbol_ref(&a.reference, &b.reference)
    }
}

fn write_properties(comps: &[Comp], out: &mut String) {
    out.push_str("$A_PROPERTIES\n");

    // multimap<sheetPath, ref> in sorted order.
    let mut by_room: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in comps {
        by_room
            .entry(c.sheet_human.clone())
            .or_default()
            .push(c.reference.clone());
    }

    for (room, mut refs) in by_room {
        refs.sort_by(compare_symbol_ref);
        // Master: `'ROOM' '{room}' ; ` then the joined refs.
        let mut room_text = format_text(&room);
        if room_text.starts_with('\'') && room_text.ends_with('\'') && room_text.len() >= 2 {
            room_text = room_text[1..room_text.len() - 1].to_owned();
        }
        out.push_str(&format!("'ROOM' '{room_text}' ; "));
        push_joined_refs(out, &refs);
    }
}

/// `fmt::join( refs, ",\n\t" )`: the first entry continues the current line,
/// later entries are comma-separated on tab-indented lines; terminated by a
/// newline.
fn push_joined_refs(out: &mut String, refs: &[String]) {
    for (i, r) in refs.iter().enumerate() {
        if i > 0 {
            out.push_str(",\n\t");
        }
        out.push_str(r);
    }
    out.push('\n');
}

/// `removeTailDigits`.
fn remove_tail_digits(s: &str) -> String {
    let mut v: Vec<char> = s.chars().collect();
    while matches!(v.last(), Some(c) if c.is_ascii_digit()) {
        v.pop();
    }
    v.into_iter().collect()
}

/// `extractTailNumber`.
fn extract_tail_number(s: &str) -> u32 {
    let digits: String = s
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().unwrap_or(0)
}

/// `CompareSymbolRef`.
fn compare_symbol_ref(a: &String, b: &String) -> std::cmp::Ordering {
    if remove_tail_digits(a) == remove_tail_digits(b) {
        extract_tail_number(a).cmp(&extract_tail_number(b))
    } else {
        a.cmp(b)
    }
}

/// `formatDevice` — lowercase, replace `[^a-z0-9_-]` with `_`.
fn format_device(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// `formatText` — replace `µ` with `u`, `[!']|[^ -~]` with `?`, and wrap in
/// single quotes if any `[^a-zA-Z0-9_/]` remains.
fn format_text(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let replaced: String = s
        .replace(['\u{00b5}', '\u{03bc}'], "u")
        .chars()
        .map(|c| {
            if c == '!' || c == '\'' || !(' '..='~').contains(&c) {
                '?'
            } else {
                c
            }
        })
        .collect();

    let needs_quote = replaced
        .chars()
        .any(|c| !(c.is_ascii_alphanumeric() || c == '_' || c == '/'));

    if needs_quote {
        format!("'{}'", replaced)
    } else {
        replaced
    }
}

// keep SheetPath import used.
#[allow(dead_code)]
fn _touch(_: &SheetPath) {}
