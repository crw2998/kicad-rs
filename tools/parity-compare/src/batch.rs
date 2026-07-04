//! `batch` subcommand: run a pairs.json manifest, emit one JSON report and a
//! markdown summary table; exit 1 if anything fails.
//!
//! pairs.json is either a bare array of pair specs, or an object:
//!
//! ```json
//! {
//!   "thresholds": "thresholds.json",        // or an inline {class: {...}} map
//!   "pairs": [
//!     { "label": "interf_u-fit-t1", "tier": "t1",
//!       "ref": "refs/interf_u.png", "test": "out/interf_u.png",
//!       "max_mismatch_pct": 0.05, "edge_dilate": 1, "channel_tol": 0 },
//!     { "label": "interf_u-fit-t2", "tier": "t2", "class": "fit-view",
//!       "ref": "refs/interf_u-aa.png", "test": "out/interf_u-aa.png" }
//!   ]
//! }
//! ```
//!
//! Relative `ref`/`test`/`thresholds` paths resolve against the directory
//! containing pairs.json. Per-pair statuses:
//! - `pass` / `fail` — tiers with a pass bar (t1 always; t2 with a class)
//! - `info` — t2 without class/thresholds (metrics only, never fails a run)
//! - `error` — image unreadable, unknown class, … (fails the run)
//!
//! Heatmap triptychs are written to `--heatmap-dir` for failing pairs only
//! (gui-plan §1: failure artifacts are for agent inspection).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::report::{run_t1, run_t2, HeatmapWhen};
use crate::t1::T1Options;
use crate::t2::{load_thresholds, T2Options, ThresholdsFile};
use crate::ToolError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tier {
    #[serde(rename = "t1")]
    T1,
    #[serde(rename = "t2")]
    T2,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairSpec {
    pub label: String,
    pub tier: Tier,
    #[serde(rename = "ref")]
    pub ref_path: String,
    pub test: String,
    /// Scenario class (t2): key into the thresholds map.
    #[serde(default)]
    pub class: Option<String>,
    // t1 overrides (defaults per T1Options)
    #[serde(default)]
    pub max_mismatch_pct: Option<f64>,
    #[serde(default)]
    pub edge_dilate: Option<u32>,
    #[serde(default)]
    pub channel_tol: Option<u8>,
    // t2 override
    #[serde(default)]
    pub pm_threshold: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ThresholdsSource {
    Path(String),
    Inline(ThresholdsFile),
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum PairsFile {
    Bare(Vec<PairSpec>),
    WithMeta {
        #[serde(default)]
        thresholds: Option<ThresholdsSource>,
        pairs: Vec<PairSpec>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Fail,
    Info,
    Error,
}

#[derive(Debug, Serialize)]
pub struct BatchEntry {
    pub label: String,
    pub tier: Tier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(rename = "ref")]
    pub ref_path: String,
    pub test: String,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Compact metrics line (also used in the markdown table).
    pub summary: String,
    /// Full t1/t2 report for the pair, if the comparison ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<serde_json::Value>,
    /// Heatmap triptych path, when one was written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heatmap: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct BatchCounts {
    pub pass: usize,
    pub fail: usize,
    pub info: usize,
    pub error: usize,
}

#[derive(Debug, Serialize)]
pub struct BatchReport {
    pub results: Vec<BatchEntry>,
    pub counts: BatchCounts,
    pub all_pass: bool,
}

pub struct BatchOptions {
    /// CLI `--thresholds`, overrides the manifest's `thresholds`.
    pub thresholds_override: Option<PathBuf>,
    /// Directory for failure heatmap triptychs (`<label>.png`).
    pub heatmap_dir: Option<PathBuf>,
}

/// Resolve `p` against `base` unless already absolute.
fn resolve(base: &Path, p: &str) -> PathBuf {
    let pb = PathBuf::from(p);
    if pb.is_absolute() {
        pb
    } else {
        base.join(pb)
    }
}

fn sanitize_label(label: &str) -> String {
    label
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect()
}

/// Run every pair in the manifest. Only manifest-level problems (unreadable
/// pairs.json / thresholds file) are `ToolError`s; per-pair problems become
/// `error` entries so one broken capture never hides the rest of the run.
pub fn run_batch(pairs_path: &Path, opts: &BatchOptions) -> Result<BatchReport, ToolError> {
    let text = std::fs::read_to_string(pairs_path).map_err(|source| ToolError::FileRead {
        path: pairs_path.display().to_string(),
        source,
    })?;
    let parsed: PairsFile = serde_json::from_str(&text).map_err(|source| ToolError::Json {
        path: pairs_path.display().to_string(),
        source,
    })?;
    let base = pairs_path.parent().unwrap_or(Path::new(".")).to_path_buf();

    let (manifest_thresholds, pairs) = match parsed {
        PairsFile::Bare(pairs) => (None, pairs),
        PairsFile::WithMeta { thresholds, pairs } => (thresholds, pairs),
    };

    // Thresholds: CLI override > manifest path > manifest inline > none.
    let thresholds: Option<(String, ThresholdsFile)> =
        if let Some(path) = &opts.thresholds_override {
            Some((path.display().to_string(), load_thresholds(path)?))
        } else {
            match manifest_thresholds {
                Some(ThresholdsSource::Path(p)) => {
                    let path = resolve(&base, &p);
                    Some((path.display().to_string(), load_thresholds(&path)?))
                }
                Some(ThresholdsSource::Inline(map)) => {
                    Some((format!("{} (inline)", pairs_path.display()), map))
                }
                None => None,
            }
        };

    if let Some(dir) = &opts.heatmap_dir {
        std::fs::create_dir_all(dir).map_err(|source| ToolError::FileWrite {
            path: dir.display().to_string(),
            source,
        })?;
    }

    let mut results = Vec::with_capacity(pairs.len());
    for pair in &pairs {
        results.push(run_pair(pair, &base, thresholds.as_ref(), opts));
    }

    let counts = BatchCounts {
        pass: results.iter().filter(|e| e.status == Status::Pass).count(),
        fail: results.iter().filter(|e| e.status == Status::Fail).count(),
        info: results.iter().filter(|e| e.status == Status::Info).count(),
        error: results.iter().filter(|e| e.status == Status::Error).count(),
    };
    let all_pass = counts.fail == 0 && counts.error == 0;
    Ok(BatchReport {
        results,
        counts,
        all_pass,
    })
}

fn run_pair(
    pair: &PairSpec,
    base: &Path,
    thresholds: Option<&(String, ThresholdsFile)>,
    opts: &BatchOptions,
) -> BatchEntry {
    let ref_path = resolve(base, &pair.ref_path);
    let test_path = resolve(base, &pair.test);
    let heatmap_path = opts
        .heatmap_dir
        .as_ref()
        .map(|d| d.join(format!("{}.png", sanitize_label(&pair.label))));

    let mut entry = BatchEntry {
        label: pair.label.clone(),
        tier: pair.tier,
        class: pair.class.clone(),
        ref_path: ref_path.display().to_string(),
        test: test_path.display().to_string(),
        status: Status::Error,
        error: None,
        summary: String::new(),
        report: None,
        heatmap: None,
    };

    let heatmap = match &heatmap_path {
        Some(p) => HeatmapWhen::OnFail(p),
        None => HeatmapWhen::Never,
    };

    let outcome: Result<(Option<bool>, String, serde_json::Value), ToolError> = match pair.tier {
        Tier::T1 => {
            let defaults = T1Options::default();
            let t1_opts = T1Options {
                channel_tol: pair.channel_tol.unwrap_or(defaults.channel_tol),
                max_mismatch_pct: pair.max_mismatch_pct.unwrap_or(defaults.max_mismatch_pct),
                edge_dilate: pair.edge_dilate.unwrap_or(defaults.edge_dilate),
            };
            run_t1(&ref_path, &test_path, &t1_opts, heatmap).and_then(|r| {
                Ok((
                    Some(r.pass),
                    r.metrics_summary(),
                    serde_json::to_value(&r).map_err(|source| ToolError::Json {
                        path: pair.label.clone(),
                        source,
                    })?,
                ))
            })
        }
        Tier::T2 => {
            let defaults = T2Options::default();
            let t2_opts = T2Options {
                pm_threshold: pair.pm_threshold.unwrap_or(defaults.pm_threshold),
            };
            // Resolve the class pass bar, if any.
            let class_eval = match (&pair.class, thresholds) {
                (Some(class), Some((src, map))) => match map.get(class) {
                    Some(t) => Ok(Some((class.as_str(), t))),
                    None => Err(ToolError::UnknownClass {
                        class: class.clone(),
                        path: src.clone(),
                    }),
                },
                _ => Ok(None), // no class or no thresholds -> report-only
            };
            class_eval.and_then(|ce| {
                run_t2(&ref_path, &test_path, &t2_opts, ce, heatmap).and_then(|r| {
                    Ok((
                        r.pass,
                        r.metrics_summary(),
                        serde_json::to_value(&r).map_err(|source| ToolError::Json {
                            path: pair.label.clone(),
                            source,
                        })?,
                    ))
                })
            })
        }
    };

    match outcome {
        Ok((pass, summary, report)) => {
            entry.status = match pass {
                Some(true) => Status::Pass,
                Some(false) => Status::Fail,
                None => Status::Info,
            };
            entry.summary = summary;
            entry.report = Some(report);
            if entry.status == Status::Fail {
                if let Some(p) = &heatmap_path {
                    if p.exists() {
                        entry.heatmap = Some(p.display().to_string());
                    }
                }
            }
        }
        Err(e) => {
            entry.status = Status::Error;
            entry.error = Some(e.to_string());
            entry.summary = e.to_string();
        }
    }
    entry
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Fail => "FAIL",
            Status::Info => "info",
            Status::Error => "ERROR",
        }
    }
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::T1 => "t1",
            Tier::T2 => "t2",
        }
    }
}

impl BatchReport {
    /// Markdown summary table (`--md`).
    pub fn to_markdown(&self) -> String {
        let mut md = String::from("# parity-compare batch report\n\n");
        md.push_str("| label | tier | class | metrics | heatmap | result |\n");
        md.push_str("|---|---|---|---|---|---|\n");
        for e in &self.results {
            md.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} |\n",
                e.label,
                e.tier.as_str(),
                e.class.as_deref().unwrap_or("—"),
                e.summary.replace('|', "\\|"),
                e.heatmap.as_deref().unwrap_or("—"),
                e.status.as_str(),
            ));
        }
        md.push_str(&format!(
            "\n{} pairs: {} pass, {} fail, {} info, {} error — {}\n",
            self.results.len(),
            self.counts.pass,
            self.counts.fail,
            self.counts.info,
            self.counts.error,
            if self.all_pass { "ALL PASS" } else { "FAILING" },
        ));
        md
    }
}
