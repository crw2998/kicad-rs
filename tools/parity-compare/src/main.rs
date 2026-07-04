//! `parity-compare` — M0 image-comparison tool for the GUI-parity rig
//! (docs/gui-plan.md §1 "Parity metric tiers").
//!
//! Exit codes: 0 = pass (or report-only), 1 = comparison failed,
//! 2 = usage / IO / bad-input error.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;

use parity_compare::batch::{run_batch, BatchOptions};
use parity_compare::report::{run_t1, run_t2, write_json, HeatmapWhen};
use parity_compare::t1::T1Options;
use parity_compare::t2::{load_thresholds, T2Options};
use parity_compare::ToolError;

const USAGE: &str = "\
parity-compare — tiered image comparison for KiCad GUI parity (gui-plan.md §1)

USAGE:
  parity-compare t1 <ref.png> <test.png> [--out report.json] [--heatmap diff.png]
                 [--max-mismatch-pct 0.05] [--edge-dilate 1] [--channel-tol 0]
      Strict tier: same dimensions required; a pixel mismatches if any RGB
      channel differs by more than --channel-tol. PASS iff mismatch ratio <=
      --max-mismatch-pct (percent) AND every mismatch lies inside the
      reference edge mask dilated by --edge-dilate px.

  parity-compare t2 <ref.png> <test.png> [--out report.json] [--heatmap diff.png]
                 [--pm-threshold 0.1] [--thresholds thresholds.json --class <class>]
      Perceptual tier: reports image-compare hybrid RGB similarity
      (MSSIM-based), the AA-aware pixelmatch mismatch ratio, and mean/max
      perceived-luma delta. Pass/fail only when --thresholds + --class give a
      {min_similarity, max_aa_mismatch_pct} bar.

  parity-compare batch <pairs.json> [--out report.json] [--md report.md]
                 [--thresholds thresholds.json] [--heatmap-dir <dir>]
      Run all pairs ({ref, test, tier, class, label}); one JSON + markdown
      summary; heatmap triptychs for failing pairs; exit 1 if any fail.

Heatmaps are `ref | test | overlay` triptychs: fatal mismatches red, excused
mismatches (edge-mask t1 / anti-aliasing t2) orange, on dim grayscale ref.

EXIT CODES: 0 pass/report-only, 1 comparison failed, 2 usage or IO error.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("parity-compare: {e}");
            eprintln!("Run `parity-compare --help` for usage.");
            ExitCode::from(2)
        }
    }
}

fn run(args: &[String]) -> Result<bool, ToolError> {
    let Some(cmd) = args.first() else {
        return Err(ToolError::Usage("missing subcommand (t1|t2|batch)".into()));
    };
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        return Ok(true);
    }
    match cmd.as_str() {
        "t1" => cmd_t1(&args[1..]),
        "t2" => cmd_t2(&args[1..]),
        "batch" => cmd_batch(&args[1..]),
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            Ok(true)
        }
        other => Err(ToolError::Usage(format!(
            "unknown subcommand '{other}' (expected t1|t2|batch)"
        ))),
    }
}

/// Minimal flag parser: every flag takes exactly one value.
struct Parsed {
    pos: Vec<String>,
    flags: BTreeMap<String, String>,
}

fn parse_args(args: &[String], allowed: &[&str], n_pos: usize) -> Result<Parsed, ToolError> {
    let mut pos = Vec::new();
    let mut flags = BTreeMap::new();
    let mut i = 0;
    while i < args.len() {
        if let Some(name) = args[i].strip_prefix("--") {
            if !allowed.contains(&name) {
                return Err(ToolError::Usage(format!(
                    "unknown flag --{name} (allowed: {})",
                    allowed
                        .iter()
                        .map(|f| format!("--{f}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                )));
            }
            i += 1;
            let Some(value) = args.get(i) else {
                return Err(ToolError::Usage(format!("--{name} requires a value")));
            };
            flags.insert(name.to_string(), value.clone());
        } else {
            pos.push(args[i].clone());
        }
        i += 1;
    }
    if pos.len() != n_pos {
        return Err(ToolError::Usage(format!(
            "expected {n_pos} positional argument(s), got {}",
            pos.len()
        )));
    }
    Ok(Parsed { pos, flags })
}

fn flag_parse<T: FromStr>(parsed: &Parsed, name: &str, default: T) -> Result<T, ToolError>
where
    T::Err: std::fmt::Display,
{
    match parsed.flags.get(name) {
        None => Ok(default),
        Some(v) => v.parse().map_err(|e| {
            ToolError::Usage(format!("invalid value '{v}' for --{name}: {e}"))
        }),
    }
}

fn flag_path(parsed: &Parsed, name: &str) -> Option<PathBuf> {
    parsed.flags.get(name).map(PathBuf::from)
}

fn cmd_t1(args: &[String]) -> Result<bool, ToolError> {
    let parsed = parse_args(
        args,
        &["out", "heatmap", "max-mismatch-pct", "edge-dilate", "channel-tol"],
        2,
    )?;
    let defaults = T1Options::default();
    let opts = T1Options {
        channel_tol: flag_parse(&parsed, "channel-tol", defaults.channel_tol)?,
        max_mismatch_pct: flag_parse(&parsed, "max-mismatch-pct", defaults.max_mismatch_pct)?,
        edge_dilate: flag_parse(&parsed, "edge-dilate", defaults.edge_dilate)?,
    };
    let heatmap_path = flag_path(&parsed, "heatmap");
    let heatmap = match &heatmap_path {
        Some(p) => HeatmapWhen::Always(p),
        None => HeatmapWhen::Never,
    };

    let report = run_t1(Path::new(&parsed.pos[0]), Path::new(&parsed.pos[1]), &opts, heatmap)?;
    println!("{}", report.human_line());
    if let Some(out) = flag_path(&parsed, "out") {
        write_json(&out, &report)?;
    }
    Ok(report.pass)
}

fn cmd_t2(args: &[String]) -> Result<bool, ToolError> {
    let parsed = parse_args(
        args,
        &["out", "heatmap", "pm-threshold", "thresholds", "class"],
        2,
    )?;
    let opts = T2Options {
        pm_threshold: flag_parse(&parsed, "pm-threshold", T2Options::default().pm_threshold)?,
    };
    let thresholds_path = flag_path(&parsed, "thresholds");
    let class = parsed.flags.get("class").cloned();

    // --thresholds and --class travel together.
    let bar = match (&thresholds_path, &class) {
        (Some(path), Some(class)) => {
            let map = load_thresholds(path)?;
            let t = map.get(class).ok_or_else(|| ToolError::UnknownClass {
                class: class.clone(),
                path: path.display().to_string(),
            })?;
            Some((class.clone(), t.clone()))
        }
        (None, None) => None,
        _ => {
            return Err(ToolError::Usage(
                "--thresholds and --class must be given together".into(),
            ))
        }
    };

    let heatmap_path = flag_path(&parsed, "heatmap");
    let heatmap = match &heatmap_path {
        Some(p) => HeatmapWhen::Always(p),
        None => HeatmapWhen::Never,
    };

    let report = run_t2(
        Path::new(&parsed.pos[0]),
        Path::new(&parsed.pos[1]),
        &opts,
        bar.as_ref().map(|(c, t)| (c.as_str(), t)),
        heatmap,
    )?;
    println!("{}", report.human_line());
    if let Some(out) = flag_path(&parsed, "out") {
        write_json(&out, &report)?;
    }
    // Report-only runs (no pass bar) exit 0.
    Ok(report.pass.unwrap_or(true))
}

fn cmd_batch(args: &[String]) -> Result<bool, ToolError> {
    let parsed = parse_args(args, &["out", "md", "thresholds", "heatmap-dir"], 1)?;
    let opts = BatchOptions {
        thresholds_override: flag_path(&parsed, "thresholds"),
        heatmap_dir: flag_path(&parsed, "heatmap-dir"),
    };
    let report = run_batch(Path::new(&parsed.pos[0]), &opts)?;

    for e in &report.results {
        println!(
            "[{}] {} ({}): {}",
            e.status.as_str(),
            e.label,
            e.tier.as_str(),
            e.summary
        );
    }
    println!(
        "{} pairs: {} pass, {} fail, {} info, {} error -> {}",
        report.results.len(),
        report.counts.pass,
        report.counts.fail,
        report.counts.info,
        report.counts.error,
        if report.all_pass { "ALL PASS" } else { "FAILING" }
    );

    if let Some(out) = flag_path(&parsed, "out") {
        write_json(&out, &report)?;
    }
    if let Some(md) = flag_path(&parsed, "md") {
        std::fs::write(&md, report.to_markdown()).map_err(|source| ToolError::FileWrite {
            path: md.display().to_string(),
            source,
        })?;
    }
    Ok(report.all_pass)
}
