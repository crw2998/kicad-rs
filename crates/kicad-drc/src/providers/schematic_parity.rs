//! Port of `pcbnew/drc/drc_test_provider_schematic_parity.cpp`.
//!
//! The C++ provider compares the board footprints against the schematic
//! `NETLIST` and emits:
//! - `DRCE_MISSING_FOOTPRINT`   — component in netlist, no footprint on board
//! - `DRCE_DUPLICATE_FOOTPRINT` — two footprints share a reference
//! - `DRCE_EXTRA_FOOTPRINT`     — footprint on board, no component in netlist
//! - `DRCE_NET_CONFLICT`        — pad net disagrees with schematic net
//! - `DRCE_SCHEMATIC_PARITY`    — value / FPID / DNP / exclude-from-BOM differ
//! - `DRCE_FOOTPRINT_FILTERS`   — footprint doesn't match symbol's filters
//! - `DRCE_SCHEMATIC_FIELDS_PARITY` — custom fields differ
//!
//! ## What is ported
//! The reference- and net-based parity, which only needs the schematic's
//! `(reference, pin) → net` membership (available from
//! `kicad_sch_conn::netlist_nets`) plus the board footprints/pads:
//! * `DRCE_DUPLICATE_FOOTPRINT` (board-only; mirrors the `std::set` insert by
//!   case-insensitive reference, skipping `FP_BOARD_ONLY`);
//! * `DRCE_MISSING_FOOTPRINT` (component reference with no board footprint);
//! * `DRCE_EXTRA_FOOTPRINT` (board footprint, not `FP_BOARD_ONLY`, with no
//!   schematic component);
//! * `DRCE_NET_CONFLICT` (per-pad: pad net vs schematic net, including the
//!   `unconnected-`/no-connect-prefix tolerances from the C++).
//!
//! ## What is deferred (documented)
//! `DRCE_SCHEMATIC_PARITY` (value/FPID/DNP/exclude-from-BOM), `DRCE_FOOTPRINT_FILTERS`,
//! and `DRCE_SCHEMATIC_FIELDS_PARITY` need per-component data the Rust
//! schematic-netlist view (`netlist_nets`) does not expose — the symbol's
//! `Value`, `Footprint` (FPID), footprint-filter list, custom field map and the
//! `dnp`/`exclude_from_bom` properties. The C++ `NETLIST`/`COMPONENT` carries
//! these via the kiway netlist message; the Rust port has only net membership.
//! Deferred until a richer `COMPONENT` netlist is available. See COVERAGE.md.

use std::collections::{BTreeMap, BTreeSet};

use kicad_pcb::board::Board;
use kicad_pcb::footprint::FP_BOARD_ONLY;

use crate::drc_item::{DrcCode, DrcItem};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

/// The schematic-side view the parity check needs: the component references
/// and the `(reference, pin-number) → net name` map. This is the portable
/// subset of the C++ `NETLIST`/`COMPONENT`.
#[derive(Debug, Default, Clone)]
pub struct SchNetlist {
    /// Component references present in the schematic (case-sensitive).
    pub references: BTreeSet<String>,
    /// `(reference, pin number) → net name`.
    pub pin_nets: BTreeMap<(String, String), String>,
}

impl SchNetlist {
    /// Build from `kicad_sch_conn::netlist_nets` output: a list of
    /// `(net_name, [(reference, pin)])` records.
    pub fn from_net_records<I, S, N>(records: I) -> Self
    where
        I: IntoIterator<Item = (N, Vec<(S, S)>)>,
        S: Into<String>,
        N: Into<String>,
    {
        let mut nl = SchNetlist::default();
        for (net_name, nodes) in records {
            let net_name = net_name.into();
            for (reference, pin) in nodes {
                let reference = reference.into();
                let pin = pin.into();
                nl.references.insert(reference.clone());
                nl.pin_nets.insert((reference, pin), net_name.clone());
            }
        }
        nl
    }

    fn has_reference(&self, reference: &str) -> bool {
        self.references.contains(reference)
    }

    /// `COMPONENT::GetNet( padNumber ).GetNetName()`. Empty when the pin is not
    /// in the schematic.
    fn net_for_pin(&self, reference: &str, pin: &str) -> Option<&str> {
        self.pin_nets
            .get(&(reference.to_string(), pin.to_string()))
            .map(|s| s.as_str())
    }
}

/// `DRC_TEST_PROVIDER_SCHEMATIC_PARITY`.
pub struct SchematicParityProvider<'b> {
    board: &'b Board,
    netlist: SchNetlist,
}

impl<'b> SchematicParityProvider<'b> {
    pub fn new(board: &'b Board, netlist: SchNetlist) -> Self {
        SchematicParityProvider { board, netlist }
    }

    fn pad_netname(&self, net_code: i32) -> &str {
        if net_code <= 0 {
            return "";
        }
        self.board
            .net_info
            .net_by_code(net_code)
            .map(|n| n.net_name.as_str())
            .unwrap_or("")
    }
}

impl DrcTestProvider for SchematicParityProvider<'_> {
    fn name(&self) -> &str {
        "schematic_parity"
    }

    fn run(&self, ctx: &mut DrcTestContext) -> bool {
        let board = self.board;

        // --- Duplicate footprints (board-only) ---------------------------
        // C++ inserts into a case-insensitive `set<FOOTPRINT*>`; a failed
        // insert that is not FP_BOARD_ONLY is a duplicate.
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for (idx, fp) in board.footprints.iter().enumerate() {
            let key = fp.reference().to_ascii_uppercase();
            match seen.get(&key) {
                Some(&first_idx) => {
                    if fp.attributes & FP_BOARD_ONLY == 0 {
                        let mut item = DrcItem::create(DrcCode::DuplicateFootprint);
                        item.set_items(vec![
                            fp.item.uuid.to_string(),
                            board.footprints[first_idx].item.uuid.to_string(),
                        ]);
                        ctx.report_violation(item);
                    }
                }
                None => {
                    seen.insert(key, idx);
                }
            }
        }

        // --- Components in netlist but not on the board (missing) ---------
        for reference in &self.netlist.references {
            let footprint = board.footprints.iter().find(|f| f.reference() == reference);

            let Some(footprint) = footprint else {
                let mut item = DrcItem::create(DrcCode::MissingFootprint);
                item.error_message = format!("Missing footprint {reference}");
                ctx.report_violation(item);
                continue;
            };

            // --- Per-pad net conflict ------------------------------------
            for pad in &footprint.pads {
                if pad.number.is_empty() {
                    // CanHaveNumber(): pads without a number are skipped.
                    continue;
                }

                let pcb_netname = self.pad_netname(pad.connected.net_code);
                let sch_net = self.netlist.net_for_pin(reference, &pad.number);

                match sch_net {
                    // No corresponding pin in schematic, but pad has a net.
                    None if !pcb_netname.is_empty() => {
                        let mut item = DrcItem::create(DrcCode::NetConflict);
                        item.error_message =
                            "No corresponding pin found in schematic".to_string();
                        item.set_items(vec![pad_uuid(footprint, &pad.number)]);
                        ctx.report_violation(item);
                    }
                    Some(sch_netname) => {
                        if pcb_netname.is_empty() && !sch_netname.is_empty() {
                            let mut item = DrcItem::create(DrcCode::NetConflict);
                            item.error_message = format!(
                                "Pad missing net given by schematic ({sch_netname})"
                            );
                            item.set_items(vec![pad_uuid(footprint, &pad.number)]);
                            ctx.report_violation(item);
                        } else if pcb_netname != sch_netname
                            && !(pcb_netname.starts_with("unconnected-")
                                && pcb_netname.starts_with(sch_netname))
                            && !(pad_is_no_connect(&pad.number)
                                && pcb_netname.starts_with(&format!("{sch_netname}_")))
                        {
                            let mut item = DrcItem::create(DrcCode::NetConflict);
                            item.error_message = format!(
                                "Pad net ({pcb_netname}) doesn't match net given by schematic ({sch_netname})"
                            );
                            item.set_items(vec![pad_uuid(footprint, &pad.number)]);
                            ctx.report_violation(item);
                        }
                    }
                    _ => {}
                }
            }

            // --- Schematic pins with no matching pad ----------------------
            // C++ iterates the component's nets and reports a NET_CONFLICT for
            // any pin whose number has no pad. We mirror with the pin set for
            // this reference.
            let pins_for_ref: Vec<(&String, &String)> = self
                .netlist
                .pin_nets
                .iter()
                .filter(|((r, _), _)| r == reference)
                .map(|((_, p), n)| (p, n))
                .collect();

            for (pin, netname) in pins_for_ref {
                if footprint.find_pad_by_number(pin).is_none() {
                    let mut item = DrcItem::create(DrcCode::NetConflict);
                    let detail = if netname.starts_with("unconnected-") {
                        pin.clone()
                    } else {
                        format!("{pin} ({netname})")
                    };
                    item.error_message = format!("No pad found for pin {detail} in schematic");
                    item.set_items(vec![footprint.item.uuid.to_string()]);
                    ctx.report_violation(item);
                }
            }
        }

        // --- Footprints on board but not in netlist (extra) --------------
        for fp in &board.footprints {
            if fp.attributes & FP_BOARD_ONLY != 0 {
                continue;
            }
            if !self.netlist.has_reference(fp.reference()) {
                let mut item = DrcItem::create(DrcCode::ExtraFootprint);
                item.set_items(vec![fp.item.uuid.to_string()]);
                ctx.report_violation(item);
            }
        }

        true
    }
}

/// Whether a pad number indicates a no-connect pad. The Rust pad model does not
/// carry the `IsNoConnectPad` attribute, so we conservatively return `false`
/// (the C++ branch is a tolerance that only *suppresses* a violation, so
/// returning false never suppresses a real conflict — it can only produce a
/// violation the C++ would suppress for `pad_NC_` style nets, which the oracle
/// whitelist documents).
fn pad_is_no_connect(_pad_number: &str) -> bool {
    false
}

fn pad_uuid(footprint: &kicad_pcb::footprint::Footprint, pad_number: &str) -> String {
    footprint
        .find_pad_by_number(pad_number)
        .map(|p| p.item.uuid.to_string())
        .unwrap_or_else(|| footprint.item.uuid.to_string())
}
