//! Native reference runner for the Phase-5 wasm differential harness
//! (`scripts/run-wasm-diff.sh`).
//!
//! Given the shared operation manifest (`harness/wasm-diff/manifest.json`) and
//! a case id, this binary stages the case's input files into a private
//! directory, opens them through the SAME bindings-layer code the wasm build
//! runs (`kicad_wasm::{board_api, sch_api, engines}` over a `NativeFs`-rooted
//! `SessionVfs`), executes the case's operation list, and writes every result
//! as bytes under `<out>/<case>/<op>/...`.
//!
//! The Node harness (`harness/wasm-diff/run.mjs`) runs the identical operation
//! list against the real wasm module (MemFs mounted through the worker seam)
//! and `harness/wasm-diff/compare.mjs` byte-compares the two output trees.
//!
//! Determinism notes:
//! - JSON outputs are `serde_json::to_string_pretty` + trailing newline, which
//!   is byte-identical to `JSON.stringify(v, null, 2)` for our DTO shapes
//!   (declaration-order fields, ints, strings, no maps). Items are JSONL
//!   (one compact object per line) so uuid-order nondeterminism on legacy
//!   inputs can be compared as a sorted-line multiset.
//! - `_meta.json` records `load_stable`: whether two independent native loads
//!   of the primary document serialize identically. Legacy-format files mint
//!   fresh v4 uuids per load (parser nondeterminism, documented by the Phase-5
//!   agent-4 differential tests); the comparator only admits uuid
//!   normalization for cases that are *provably* load-unstable.

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    std::process::exit(native::run());
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::fs;
    use std::path::{Path, PathBuf};

    use serde::Deserialize;

    use kicad_wasm::registry::Registry;
    use kicad_wasm::types::{FabOutput, NetlistFormat, PlotFormat, SchPlotFormat};
    use kicad_wasm::vfs::make_handle;
    use kicad_wasm::{board_api, engines, sch_api, ApiError, SessionVfs};

    #[derive(Deserialize)]
    struct Manifest {
        cases: Vec<Case>,
    }

    #[derive(Deserialize, Clone)]
    struct Case {
        id: String,
        kind: String, // "board" | "sch"
        root: String, // absolute source directory
        stem: String,
        files: Vec<String>, // relative paths staged/mounted for this case
        ops: Vec<String>,
        #[serde(default)]
        pro: Option<String>, // relative .kicad_pro path (DRC companion)
        #[serde(default)]
        dru: Option<String>, // relative .kicad_dru path (DRC companion)
        /// Skip the double-load stability probe (big inputs); the case is then
        /// treated as load-stable, i.e. NO uuid normalization is admitted.
        #[serde(default = "yes")]
        stability_check: bool,
    }

    fn yes() -> bool {
        true
    }

    type Err = String;

    fn api(e: ApiError) -> Err {
        format!("{:?}: {} ({})", e.kind, e.message, e.detail.unwrap_or_default())
    }

    pub fn run() -> i32 {
        let args: Vec<String> = std::env::args().collect();
        if args.len() != 4 {
            eprintln!("usage: native-ref <manifest.json> <case-id|--all> <out-root>");
            return 2;
        }
        let manifest: Manifest = match fs::read_to_string(&args[1])
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
        {
            Ok(m) => m,
            Err(e) => {
                eprintln!("native-ref: cannot read manifest {}: {e}", args[1]);
                return 2;
            }
        };
        let out_root = PathBuf::from(&args[3]);
        let selected: Vec<&Case> = if args[2] == "--all" {
            manifest.cases.iter().collect()
        } else {
            manifest.cases.iter().filter(|c| c.id == args[2]).collect()
        };
        if selected.is_empty() {
            eprintln!("native-ref: no case named {:?} in manifest", args[2]);
            return 2;
        }
        let mut failed = 0;
        for case in selected {
            // ONE case at a time, everything dropped before the next (RAM).
            if let Err(e) = run_case(case, &out_root) {
                eprintln!("native-ref: case {} FAILED: {e}", case.id);
                failed += 1;
            } else {
                eprintln!("native-ref: case {} ok", case.id);
            }
        }
        if failed > 0 {
            1
        } else {
            0
        }
    }

    /// Stage the case inputs into a private dir (so writes from the `save` op
    /// never touch the source corpus) and run every op.
    fn run_case(case: &Case, out_root: &Path) -> Result<(), Err> {
        let case_out = out_root.join(&case.id);
        let stage = out_root.join(format!(".stage-{}", case.id));
        if stage.exists() {
            fs::remove_dir_all(&stage).map_err(|e| format!("clear stage: {e}"))?;
        }
        for rel in &case.files {
            let src = Path::new(&case.root).join(rel);
            let dst = stage.join(rel);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
            }
            fs::copy(&src, &dst).map_err(|e| format!("stage {}: {e}", src.display()))?;
        }

        let result = run_ops(case, &stage, &case_out);
        let _ = fs::remove_dir_all(&stage);
        result
    }

    fn vfs_for(stage: &Path) -> Result<SessionVfs, Err> {
        let native = kicad_vfs::NativeFs::new(stage.to_path_buf())
            .map_err(|e| format!("NativeFs::new({}): {e}", stage.display()))?;
        Ok(SessionVfs::new(make_handle(native)))
    }

    fn write_out(case_out: &Path, op: &str, name: &str, bytes: &[u8]) -> Result<(), Err> {
        // `op == "."` writes at the case root (the `_meta.json` probe record);
        // `create_dir_all` rejects a literal trailing `.` component.
        let dir = if op == "." { case_out.to_path_buf() } else { case_out.join(op) };
        fs::create_dir_all(&dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
        fs::write(dir.join(name), bytes).map_err(|e| format!("write {}/{name}: {e}", dir.display()))
    }

    fn json_pretty<T: serde::Serialize>(v: &T) -> Result<Vec<u8>, Err> {
        let mut s = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
        s.push('\n');
        Ok(s.into_bytes())
    }

    fn run_ops(case: &Case, stage: &Path, case_out: &Path) -> Result<(), Err> {
        let vfs = vfs_for(stage)?;
        let is_board = case.kind == "board";
        let open_name = if is_board {
            format!("{}.kicad_pcb", case.stem)
        } else {
            format!("{}.kicad_sch", case.stem)
        };

        // ---- double-load stability probe (uuid-envelope gate) -------------
        let load_stable = if case.stability_check {
            probe_stability(&vfs, is_board, &open_name)?
        } else {
            true
        };
        write_out(
            case_out,
            ".",
            "_meta.json",
            format!("{{\n  \"load_stable\": {load_stable}\n}}\n").as_bytes(),
        )?;

        // ---- the real run --------------------------------------------------
        let reg = Registry::new();
        let h = if is_board {
            board_api::open_board(&reg, &vfs, &open_name).map_err(api)?
        } else {
            sch_api::open_schematic(&reg, &vfs, &open_name).map_err(api)?
        };

        for op in &case.ops {
            match op.as_str() {
                // -- board ops ------------------------------------------------
                "save" => {
                    let out_name = format!("{}.out.kicad_pcb", case.stem);
                    board_api::save_board(&reg, &vfs, h, Some(out_name.as_str())).map_err(api)?;
                    let bytes = vfs.read(&out_name).map_err(api)?;
                    write_out(case_out, op, &out_name, &bytes)?;
                }
                "nets" => {
                    let nets = board_api::board_get_nets(&reg, h).map_err(api)?;
                    write_out(case_out, op, "nets.json", &json_pretty(&nets)?)?;
                }
                "items" => {
                    let items = board_api::board_get_items(&reg, h, &[]).map_err(api)?;
                    let mut text = String::new();
                    for it in &items {
                        text.push_str(&serde_json::to_string(it).map_err(|e| e.to_string())?);
                        text.push('\n');
                    }
                    write_out(case_out, op, "items.jsonl", text.as_bytes())?;
                }
                "drc" => {
                    let report = engines::run_drc(&reg, &vfs, h, case.pro.as_deref(), case.dru.as_deref())
                        .map_err(api)?;
                    write_out(case_out, op, "drc.json", &json_pretty(&report)?)?;
                }
                "plot_svg" => {
                    // Single-document SVG mode yields one output PER plotted
                    // layer, all sharing the single-mode file name; index-prefix
                    // so every layer's bytes are kept and compared (the wasm
                    // runner does the same).
                    for (i, f) in engines::plot_board(&reg, h, PlotFormat::Svg, None).map_err(api)?.into_iter().enumerate() {
                        write_out(case_out, op, &format!("{i:02}-{}", f.file_name), &f.bytes)?;
                    }
                }
                "plot_gerber" => {
                    for (i, f) in engines::plot_board(&reg, h, PlotFormat::Gerber, None).map_err(api)?.into_iter().enumerate() {
                        write_out(case_out, op, &format!("{i:02}-{}", f.file_name), &f.bytes)?;
                    }
                }
                "plot_dxf" => {
                    // Per-layer DXF (multi mode): timestamp-free, double-heavy
                    // text — a sharp float-formatting/codegen divergence probe.
                    for (i, f) in engines::plot_board(&reg, h, PlotFormat::Dxf, None).map_err(api)?.into_iter().enumerate() {
                        write_out(case_out, op, &format!("{i:02}-{}", f.file_name), &f.bytes)?;
                    }
                }
                "fab_excellon" => fab(&reg, h, FabOutput::DrillExcellon, case_out, op)?,
                "fab_drillgbr" => fab(&reg, h, FabOutput::DrillGerber, case_out, op)?,
                "fab_pos" => fab(&reg, h, FabOutput::Position, case_out, op)?,
                "fab_ipc356" => fab(&reg, h, FabOutput::IpcD356, case_out, op)?,
                "fab_gencad" => fab(&reg, h, FabOutput::Gencad, case_out, op)?,
                "zonefill_save" => {
                    engines::refill_zones(&reg, h).map_err(api)?;
                    let text = board_api::board_to_string(&reg, h).map_err(api)?;
                    write_out(case_out, op, &format!("{}.refilled.kicad_pcb", case.stem), text.as_bytes())?;
                }
                // -- schematic ops ---------------------------------------------
                "hierarchy" => {
                    let hier = sch_api::sch_hierarchy(&reg, h).map_err(api)?;
                    write_out(case_out, op, "hierarchy.json", &json_pretty(&hier)?)?;
                }
                "erc" => {
                    let report = engines::run_erc(&reg, &vfs, h, None).map_err(api)?;
                    write_out(case_out, op, "erc.json", &json_pretty(&report)?)?;
                }
                "sch_save" => {
                    let text = sch_api::schematic_to_string(&reg, h).map_err(api)?;
                    write_out(case_out, op, &format!("{}.out.kicad_sch", case.stem), text.as_bytes())?;
                }
                "sch_plot_svg" => {
                    for (i, f) in engines::plot_schematic(&reg, &vfs, h, SchPlotFormat::Svg).map_err(api)?.into_iter().enumerate() {
                        write_out(case_out, op, &format!("{i:02}-{}", f.file_name), &f.bytes)?;
                    }
                }
                _ if op.starts_with("netlist_") => {
                    let fmt = netlist_format(op)?;
                    let text = sch_api::sch_netlist(&reg, h, fmt).map_err(api)?;
                    write_out(case_out, op, "netlist.txt", text.as_bytes())?;
                }
                other => return Err(format!("unknown op {other:?}")),
            }
        }
        Ok(())
    }

    fn fab(reg: &Registry, h: u32, output: FabOutput, case_out: &Path, op: &str) -> Result<(), Err> {
        for f in engines::export_fab(reg, h, output).map_err(api)? {
            write_out(case_out, op, &f.file_name, &f.bytes)?;
        }
        Ok(())
    }

    fn netlist_format(op: &str) -> Result<NetlistFormat, Err> {
        Ok(match op {
            "netlist_kicadsexpr" => NetlistFormat::KicadSexpr,
            "netlist_kicadxml" => NetlistFormat::KicadXml,
            "netlist_orcadpcb2" => NetlistFormat::OrcadPcb2,
            "netlist_cadstar" => NetlistFormat::Cadstar,
            "netlist_pads" => NetlistFormat::Pads,
            "netlist_allegro" => NetlistFormat::Allegro,
            other => return Err(format!("unknown netlist op {other:?}")),
        })
    }

    /// Load the primary document twice (sequentially — one model in RAM at a
    /// time) and report whether the two serializations are byte-identical.
    /// For schematics the kicadsexpr netlist is compared too, because sub-sheet
    /// minted uuids surface in netlists even when the root file is stable.
    fn probe_stability(vfs: &SessionVfs, is_board: bool, open_name: &str) -> Result<bool, Err> {
        let one = probe_once(vfs, is_board, open_name)?;
        let two = probe_once(vfs, is_board, open_name)?;
        Ok(one == two)
    }

    fn probe_once(vfs: &SessionVfs, is_board: bool, open_name: &str) -> Result<(String, String), Err> {
        let reg = Registry::new();
        if is_board {
            let h = board_api::open_board(&reg, vfs, open_name).map_err(api)?;
            let text = board_api::board_to_string(&reg, h).map_err(api)?;
            Ok((text, String::new()))
        } else {
            let h = sch_api::open_schematic(&reg, vfs, open_name).map_err(api)?;
            let text = sch_api::schematic_to_string(&reg, h).map_err(api)?;
            let netlist = sch_api::sch_netlist(&reg, h, NetlistFormat::KicadSexpr).map_err(api)?;
            Ok((text, netlist))
        }
    }
}
