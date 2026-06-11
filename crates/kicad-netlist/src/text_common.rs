//! Shared helpers for the plain-text exporters (orcadpcb2 / cadstar / pads /
//! allegro): the symbol walk (`findNextSymbol`, per-sheet UUID order) and the
//! per-pin net-name resolution from the connection graph.

use std::collections::{BTreeSet, HashMap};

use kicad_sch::sch_screen::SchItem;
use kicad_sch_conn::connection_graph::{ConnectionGraph, ItemKind};
use kicad_sch_conn::sch_connection::ItemId;
use kicad_sch_conn::sch_sheet_path::SheetPath;
use kicad_sch_conn::string_utils::str_num_cmp;

/// A placed, netlistable symbol found by the per-sheet walk.
pub struct WalkedSymbol<'g> {
    pub screen: usize,
    pub entry_idx: usize,
    pub sheet: &'g SheetPath,
    /// Index of `sheet` in `graph.sheet_list.paths`.
    pub sheet_idx: usize,
    pub reference: String,
}

/// `findNextSymbol` + the per-sheet UUID sort used by the text exporters.
///
/// Yields the netlistable symbols (skipping `#` references, multi-unit dups,
/// and — when `skip_excluded_from_board` — symbols flagged
/// `GetExcludedFromBoard()`), in `m_schematic->Hierarchy()` × UUID order.
pub fn walk_symbols_by_uuid<'g>(
    graph: &'g ConnectionGraph<'g>,
    skip_excluded_from_board: bool,
) -> Vec<WalkedSymbol<'g>> {
    let sch = graph.sch;
    let mut refs_already_found: BTreeSet<String> = BTreeSet::new();
    let mut out: Vec<WalkedSymbol<'g>> = Vec::new();

    for (sheet_idx, path) in graph.sheet_list.paths.iter().enumerate() {
        let screen_idx = path.last_screen().unwrap_or(sch.root_screen);
        let screen = &sch.screens[screen_idx];

        // Collect symbol entries on this sheet, sorted by symbol UUID.
        let mut entries: Vec<(usize, kicad_core::kiid::Kiid)> = Vec::new();
        for (entry_idx, entry) in screen.symbols.iter().enumerate() {
            let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
                continue;
            };
            entries.push((entry_idx, symbol.common.uuid));
        }
        entries.sort_by_key(|e| e.1);

        for (entry_idx, _uuid) in entries {
            let entry = &screen.symbols[entry_idx];
            let SchItem::Symbol(symbol) = &screen.file.items[entry.item_idx] else {
                continue;
            };

            // The text exporters use `GetRef(&sheet)` with the default
            // aIncludeUnit = false (no unit suffix).
            let reference = sch.symbol_ref(screen_idx, entry, path, false);
            let bare_ref = reference.clone();

            // findNextSymbol: skip '#' refs.
            if bare_ref.starts_with('#') {
                continue;
            }

            let unit_count = entry.lib_symbol.as_ref().map(|l| l.unit_count).unwrap_or(0);
            if unit_count > 1 {
                if refs_already_found.contains(&bare_ref) {
                    continue;
                }
                refs_already_found.insert(bare_ref.clone());
            }

            if skip_excluded_from_board && symbol.symbol.excluded_from_board {
                continue;
            }

            out.push(WalkedSymbol {
                screen: screen_idx,
                entry_idx,
                sheet: path,
                sheet_idx,
                reference,
            });
        }
    }

    out
}

/// Map every (sheet, symbol-pin) to its resolved net name, by walking the final
/// net map.  This mirrors `pin->Connection(&sheet)->Name()`: for screens shared
/// by several sheet instances the same pin can carry a different (sheet-local)
/// net name, so the key includes the sheet index.
pub struct PinNetNames {
    by_sheet: HashMap<(usize, ItemId), String>,
    any: HashMap<ItemId, String>,
}

impl PinNetNames {
    /// `pin->Connection(&sheet)->Name()`: prefer the name from the subgraph on
    /// the requested sheet (matters for screens shared by several sheet
    /// instances); fall back to any subgraph the pin belongs to.
    pub fn get(&self, sheet_idx: usize, item: ItemId) -> Option<&String> {
        self.by_sheet
            .get(&(sheet_idx, item))
            .or_else(|| self.any.get(&item))
    }
}

/// Build a `(sheet, pin-item) → net name` map from the final net map.
pub fn pin_net_names(graph: &ConnectionGraph<'_>) -> PinNetNames {
    let mut by_sheet: HashMap<(usize, ItemId), String> = HashMap::new();
    let mut any: HashMap<ItemId, String> = HashMap::new();
    for ((net_name, _code), subgraphs) in graph.net_map() {
        for &sg in subgraphs {
            let subgraph = &graph.subgraphs[sg];
            let sheet = subgraph.sheet;
            for &item in &subgraph.items {
                if matches!(graph.arena[item].kind, ItemKind::SymbolPin { .. }) {
                    by_sheet.entry((sheet, item)).or_insert_with(|| net_name.clone());
                    any.entry(item).or_insert_with(|| net_name.clone());
                }
            }
        }
    }
    PinNetNames { by_sheet, any }
}

/// The arena item ids for the pins of one placed symbol entry, in pin order.
pub fn symbol_pin_items(
    graph: &ConnectionGraph<'_>,
    screen: usize,
    entry_idx: usize,
) -> Vec<(usize, ItemId)> {
    let mut out = Vec::new();
    for (item_id, data) in graph.arena.iter().enumerate() {
        if data.screen != screen {
            continue;
        }
        if let ItemKind::SymbolPin { symbol, pin } = data.kind {
            if symbol == entry_idx {
                out.push((pin, item_id));
            }
        }
    }
    out.sort_by_key(|&(pin, _)| pin);
    out
}

/// A `(num, net_name, pin_name)` triple after sorting + dedup, mirroring
/// `CreatePinList` for the single-unit case (the text exporters always pass
/// `aKeepUnconnectedPins = true`).
pub struct PinInfo {
    pub num: String,
    pub net_name: String,
    pub pin_name: String,
}

/// Build the sorted, deduped pin list for one symbol entry across all units of
/// the reference (mirrors `CreatePinList` incl. `findAllUnitsOfSymbol` for
/// multi-unit packages).
pub fn create_pin_list(
    graph: &ConnectionGraph<'_>,
    net_names: &PinNetNames,
    sym: &WalkedSymbol<'_>,
) -> Vec<PinInfo> {
    let sch = graph.sch;
    let screen = &sch.screens[sym.screen];
    let entry = &screen.symbols[sym.entry_idx];
    let unit_count = entry.lib_symbol.as_ref().map(|l| l.unit_count).unwrap_or(0);

    let mut pins: Vec<PinInfo> = Vec::new();

    let mut push_entry = |sheet_idx: usize, screen_idx: usize, entry_idx: usize| {
        let path = &graph.sheet_list.paths[sheet_idx];
        let screen = &sch.screens[screen_idx];
        let entry = &screen.symbols[entry_idx];
        let sheet_prefix = path.path_human_readable(sch, false, false);
        // `comp2->GetPins(&sheet)` returns only the pins of the placed unit, so
        // a multi-unit symbol placed per-unit only contributes its own unit's
        // pins (units 0 / "common" pins always included).
        let selected_unit = sch.symbol_unit_selection(screen_idx, entry, path);
        for (pin_local, item_id) in symbol_pin_items(graph, screen_idx, entry_idx) {
            let pin = &entry.pins[pin_local];
            let pin_unit = pin.lib_pin.common.unit;
            if pin_unit != 0 && pin_unit != selected_unit {
                continue;
            }
            // `pin->Connection(&sheet)->Name()`: a pin that is not part of any
            // subgraph still has a default connection whose name is the sheet
            // path + the `<NO_NET>` placeholder.  orcad/cadstar keep these
            // (aKeepUnconnectedPins = true).
            let net_name = net_names
                .get(sheet_idx, item_id)
                .cloned()
                .unwrap_or_else(|| format!("{}<NO_NET>", sheet_prefix));
            let base = pin.shown_name();
            let (nums, valid) =
                kicad_sch_conn::string_utils::expand_stacked_pin_notation(&pin.number);
            let nums = if valid && !nums.is_empty() {
                nums
            } else {
                vec![pin.number.clone()]
            };
            for num in nums {
                let pin_name = if base.is_empty() {
                    num.clone()
                } else {
                    format!("{}_{}", base, num)
                };
                pins.push(PinInfo {
                    num,
                    net_name: net_name.clone(),
                    pin_name,
                });
            }
        }
    };

    if unit_count > 1 {
        // findAllUnitsOfSymbol: search the whole hierarchy for matching refs.
        let target_ref = sch.symbol_ref(sym.screen, entry, sym.sheet, false);
        for (sheet_idx, path) in graph.sheet_list.paths.iter().enumerate() {
            let screen_idx = path.last_screen().unwrap_or(sch.root_screen);
            let screen = &sch.screens[screen_idx];
            for (e_idx, e) in screen.symbols.iter().enumerate() {
                let r = sch.symbol_ref(screen_idx, e, path, false);
                if !r.eq_ignore_ascii_case(&target_ref) {
                    continue;
                }
                push_entry(sheet_idx, screen_idx, e_idx);
            }
        }
    } else {
        push_entry(sym.sheet_idx, sym.screen, sym.entry_idx);
    }

    // Sort by pin number (StrNumCmp, case-sensitive).
    pins.sort_by(|a, b| str_num_cmp(&a.num, &b.num));

    erase_duplicate_pins(&mut pins);
    pins
}

/// A net's terminals as used by cadstar / pads: `(ref, shown_pin_number)`,
/// sorted intra-net by ref then pin number, with `#` references removed.
pub struct NetTerminals {
    pub name: String,
    pub terminals: Vec<(String, String)>,
}

/// Build the per-net terminal lists (cadstar/pads/allegro share this view),
/// sorted between nets by plain lexicographic net-name `<` (the comparator the
/// C++ uses for cadstar/pads).  Intra-net: ref then shown pin number.
pub fn net_terminals(graph: &ConnectionGraph<'_>) -> Vec<NetTerminals> {
    let sch = graph.sch;
    let mut all: Vec<NetTerminals> = Vec::new();

    for ((net_name, _code), subgraphs) in graph.net_map() {
        let mut terminals: Vec<(String, String)> = Vec::new();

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
                let reference = sch.symbol_ref(data.screen, entry, sheet, false);
                let pin_num = entry.pins[pin].number.clone();
                terminals.push((reference, pin_num));
            }
        }

        // Intra-net sort: ref then pin number (plain `<`).
        terminals.sort_by(|a, b| {
            if a.0 == b.0 {
                a.1.cmp(&b.1)
            } else {
                a.0.cmp(&b.0)
            }
        });
        terminals.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);

        all.push(NetTerminals {
            name: net_name.clone(),
            terminals,
        });
    }

    // Inter-net sort: plain `<` on the net name.
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

/// `eraseDuplicatePins` — clear the num of duplicate (same number) pins,
/// preferring user-assigned nets over auto-generated ones.
fn erase_duplicate_pins(pins: &mut [PinInfo]) {
    let is_auto = |n: &str| {
        n.starts_with("unconnected-(") || n.starts_with("Net-(") || n.ends_with("<NO_NET>")
    };

    let mut ii = 0;
    while ii < pins.len() {
        if pins[ii].num.is_empty() {
            ii += 1;
            continue;
        }
        let mut idx_best = ii;
        let mut jj = ii + 1;
        while jj < pins.len() {
            if pins[jj].num.is_empty() {
                jj += 1;
                continue;
            }
            if pins[idx_best].num != pins[jj].num {
                break;
            }
            let best_auto = is_auto(&pins[idx_best].net_name);
            let jj_auto = is_auto(&pins[jj].net_name);
            if best_auto && !jj_auto {
                pins[idx_best].num.clear();
                idx_best = jj;
            } else {
                pins[jj].num.clear();
            }
            jj += 1;
        }
        ii += 1;
    }
}
