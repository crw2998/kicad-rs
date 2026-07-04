//! Report structs (serialized to `--out` JSON) and the load→compare→report
//! runners shared by the CLI subcommands and `batch`.

use std::path::Path;

use serde::Serialize;

use crate::heatmap::write_triptych;
use crate::t1::{t1_compare, Cluster, T1Options};
use crate::t2::{t2_compare, ClassThresholds, T2Options};
use crate::{load_rgba, ToolError};

/// When to write the heatmap triptych for a run.
#[derive(Debug, Clone, Copy)]
pub enum HeatmapWhen<'a> {
    Never,
    /// Always write (single-run `--heatmap`).
    Always(&'a Path),
    /// Only when the comparison fails (batch failure artifacts).
    OnFail(&'a Path),
}

#[derive(Debug, Serialize)]
pub struct T1OptionsReport {
    pub channel_tol: u8,
    pub max_mismatch_pct: f64,
    pub edge_dilate: u32,
}

/// T1 strict-tier report (`--out` JSON shape).
#[derive(Debug, Serialize)]
pub struct T1Report {
    pub tier: &'static str,
    #[serde(rename = "ref")]
    pub ref_path: String,
    pub test: String,
    pub pass: bool,
    /// Present when the comparison could not run normally
    /// (e.g. dimension mismatch — itself a parity failure).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub width: u32,
    pub height: u32,
    pub options: T1OptionsReport,
    pub total_pixels: u64,
    pub mismatch_count: u64,
    pub mismatch_ratio: f64,
    pub mismatch_pct: f64,
    pub interior_mismatch_count: u64,
    pub edge_allowed_mismatch_count: u64,
    pub worst_clusters: Vec<Cluster>,
}

impl T1Report {
    /// Compact metrics string (markdown table cell / stdout).
    pub fn metrics_summary(&self) -> String {
        if let Some(note) = &self.note {
            return note.clone();
        }
        format!(
            "mismatch {}/{} ({:.4}%), interior {}, edge-allowed {}",
            self.mismatch_count,
            self.total_pixels,
            self.mismatch_pct,
            self.interior_mismatch_count,
            self.edge_allowed_mismatch_count
        )
    }

    pub fn human_line(&self) -> String {
        format!(
            "t1 {}x{} ref={} test={}: {} -> {}",
            self.width,
            self.height,
            self.ref_path,
            self.test,
            self.metrics_summary(),
            if self.pass { "PASS" } else { "FAIL" }
        )
    }
}

/// T2 perceptual-tier report (`--out` JSON shape).
#[derive(Debug, Serialize)]
pub struct T2Report {
    pub tier: &'static str,
    #[serde(rename = "ref")]
    pub ref_path: String,
    pub test: String,
    /// `null` when no thresholds/class was supplied (report-only run).
    pub pass: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub width: u32,
    pub height: u32,
    pub total_pixels: u64,
    pub pm_threshold: f64,
    /// image-compare hybrid RGB similarity (MSSIM-based), 1.0 = identical.
    pub similarity: f64,
    pub aa_mismatch_count: u64,
    pub aa_mismatch_ratio: f64,
    pub aa_mismatch_pct: f64,
    /// Differing pixels excused as anti-aliasing.
    pub aa_flagged_count: u64,
    pub luma_diff_mean: f64,
    pub luma_diff_max: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thresholds: Option<ClassThresholds>,
}

impl T2Report {
    pub fn metrics_summary(&self) -> String {
        if let Some(note) = &self.note {
            return note.clone();
        }
        format!(
            "similarity {:.5}, aa-mismatch {:.4}% ({} px, {} AA-excused), luma mean {:.3} max {:.1}",
            self.similarity,
            self.aa_mismatch_pct,
            self.aa_mismatch_count,
            self.aa_flagged_count,
            self.luma_diff_mean,
            self.luma_diff_max
        )
    }

    pub fn human_line(&self) -> String {
        let verdict = match self.pass {
            Some(true) => " -> PASS",
            Some(false) => " -> FAIL",
            None => " (no thresholds: report only)",
        };
        let bar = match (&self.class, &self.thresholds) {
            (Some(c), Some(t)) => format!(
                " [class {}: min_sim {}, max_aa {}%]",
                c, t.min_similarity, t.max_aa_mismatch_pct
            ),
            _ => String::new(),
        };
        format!(
            "t2 {}x{} ref={} test={}: {}{}{}",
            self.width,
            self.height,
            self.ref_path,
            self.test,
            self.metrics_summary(),
            bar,
            verdict
        )
    }
}

fn dims_note(rw: u32, rh: u32, tw: u32, th: u32) -> String {
    format!("dimension mismatch: ref {rw}x{rh} vs test {tw}x{th}")
}

/// Load, compare strictly, optionally write the heatmap, build the report.
/// A dimension mismatch yields a FAILING report (not a tool error).
pub fn run_t1(
    ref_path: &Path,
    test_path: &Path,
    opts: &T1Options,
    heatmap: HeatmapWhen<'_>,
) -> Result<T1Report, ToolError> {
    let ref_img = load_rgba(ref_path)?;
    let test_img = load_rgba(test_path)?;
    let options = T1OptionsReport {
        channel_tol: opts.channel_tol,
        max_mismatch_pct: opts.max_mismatch_pct,
        edge_dilate: opts.edge_dilate,
    };

    let (rw, rh) = ref_img.dimensions();
    let (tw, th) = test_img.dimensions();
    if (rw, rh) != (tw, th) {
        return Ok(T1Report {
            tier: "t1",
            ref_path: ref_path.display().to_string(),
            test: test_path.display().to_string(),
            pass: false,
            note: Some(dims_note(rw, rh, tw, th)),
            width: rw,
            height: rh,
            options,
            total_pixels: u64::from(rw) * u64::from(rh),
            mismatch_count: 0,
            mismatch_ratio: 0.0,
            mismatch_pct: 0.0,
            interior_mismatch_count: 0,
            edge_allowed_mismatch_count: 0,
            worst_clusters: Vec::new(),
        });
    }

    let outcome = t1_compare(&ref_img, &test_img, opts);
    maybe_heatmap(heatmap, outcome.pass, &ref_img, &test_img, &outcome.classes)?;

    Ok(T1Report {
        tier: "t1",
        ref_path: ref_path.display().to_string(),
        test: test_path.display().to_string(),
        pass: outcome.pass,
        note: None,
        width: outcome.width,
        height: outcome.height,
        options,
        total_pixels: outcome.total_pixels,
        mismatch_count: outcome.mismatch_count,
        mismatch_ratio: outcome.mismatch_ratio,
        mismatch_pct: outcome.mismatch_ratio * 100.0,
        interior_mismatch_count: outcome.interior_mismatch_count,
        edge_allowed_mismatch_count: outcome.edge_allowed_mismatch_count,
        worst_clusters: outcome.worst_clusters,
    })
}

/// Load, compare perceptually, optionally evaluate a class pass bar and
/// write the heatmap. A dimension mismatch yields a FAILING report.
pub fn run_t2(
    ref_path: &Path,
    test_path: &Path,
    opts: &T2Options,
    class_eval: Option<(&str, &ClassThresholds)>,
    heatmap: HeatmapWhen<'_>,
) -> Result<T2Report, ToolError> {
    let ref_img = load_rgba(ref_path)?;
    let test_img = load_rgba(test_path)?;

    let (rw, rh) = ref_img.dimensions();
    let (tw, th) = test_img.dimensions();
    if (rw, rh) != (tw, th) {
        return Ok(T2Report {
            tier: "t2",
            ref_path: ref_path.display().to_string(),
            test: test_path.display().to_string(),
            pass: Some(false),
            note: Some(dims_note(rw, rh, tw, th)),
            width: rw,
            height: rh,
            total_pixels: u64::from(rw) * u64::from(rh),
            pm_threshold: opts.pm_threshold,
            similarity: 0.0,
            aa_mismatch_count: 0,
            aa_mismatch_ratio: 0.0,
            aa_mismatch_pct: 0.0,
            aa_flagged_count: 0,
            luma_diff_mean: 0.0,
            luma_diff_max: 0.0,
            class: class_eval.map(|(c, _)| c.to_string()),
            thresholds: class_eval.map(|(_, t)| t.clone()),
        });
    }

    let outcome = t2_compare(&ref_img, &test_img, opts)?;
    let pass = class_eval.map(|(_, t)| outcome.evaluate(t));
    maybe_heatmap(
        heatmap,
        pass.unwrap_or(true),
        &ref_img,
        &test_img,
        &outcome.classes,
    )?;

    Ok(T2Report {
        tier: "t2",
        ref_path: ref_path.display().to_string(),
        test: test_path.display().to_string(),
        pass,
        note: None,
        width: outcome.width,
        height: outcome.height,
        total_pixels: outcome.total_pixels,
        pm_threshold: opts.pm_threshold,
        similarity: outcome.similarity,
        aa_mismatch_count: outcome.aa_mismatch_count,
        aa_mismatch_ratio: outcome.aa_mismatch_ratio,
        aa_mismatch_pct: outcome.aa_mismatch_ratio * 100.0,
        aa_flagged_count: outcome.aa_flagged_count,
        luma_diff_mean: outcome.luma_diff_mean,
        luma_diff_max: outcome.luma_diff_max,
        class: class_eval.map(|(c, _)| c.to_string()),
        thresholds: class_eval.map(|(_, t)| t.clone()),
    })
}

fn maybe_heatmap(
    when: HeatmapWhen<'_>,
    pass: bool,
    ref_img: &image::RgbaImage,
    test_img: &image::RgbaImage,
    classes: &[crate::DiffClass],
) -> Result<(), ToolError> {
    match when {
        HeatmapWhen::Never => Ok(()),
        HeatmapWhen::Always(p) => write_triptych(p, ref_img, test_img, classes),
        HeatmapWhen::OnFail(p) if !pass => write_triptych(p, ref_img, test_img, classes),
        HeatmapWhen::OnFail(_) => Ok(()),
    }
}

/// Pretty-print any report to a JSON file.
pub fn write_json<T: Serialize>(path: &Path, report: &T) -> Result<(), ToolError> {
    let mut text = serde_json::to_string_pretty(report).map_err(|source| ToolError::Json {
        path: path.display().to_string(),
        source,
    })?;
    text.push('\n');
    std::fs::write(path, text).map_err(|source| ToolError::FileWrite {
        path: path.display().to_string(),
        source,
    })
}
