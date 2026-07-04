//! End-to-end tests of the `parity-compare` binary: subcommand plumbing,
//! report files, and the exit-code contract (0 pass / 1 fail / 2 error).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use image::{Rgba, RgbaImage};

const BIN: &str = env!("CARGO_BIN_EXE_parity-compare");
const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);
const BLACK: Rgba<u8> = Rgba([0, 0, 0, 255]);

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("binary must run")
}

fn exit_code(out: &Output) -> i32 {
    out.status.code().expect("no exit code")
}

/// Fixture set: ref = white with black frame + diagonal; pass = identical;
/// fail = interior recolored block. Returns (ref, pass, fail) paths.
fn write_fixtures(dir: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let mut ref_img = RgbaImage::from_pixel(96, 96, WHITE);
    for i in 0..96 {
        ref_img.put_pixel(i, 0, BLACK);
        ref_img.put_pixel(i, 95, BLACK);
        ref_img.put_pixel(0, i, BLACK);
        ref_img.put_pixel(95, i, BLACK);
        ref_img.put_pixel(i, i, BLACK);
    }
    let pass_img = ref_img.clone();
    let mut fail_img = ref_img.clone();
    for y in 60..80 {
        for x in 10..30 {
            fail_img.put_pixel(x, y, Rgba([200, 200, 200, 255]));
        }
    }
    let (r, p, f) = (
        dir.join("ref.png"),
        dir.join("pass.png"),
        dir.join("fail.png"),
    );
    ref_img.save(&r).unwrap();
    pass_img.save(&p).unwrap();
    fail_img.save(&f).unwrap();
    (r, p, f)
}

#[test]
fn t1_pass_fail_and_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let (r, p, f) = write_fixtures(dir.path());
    let out_json = dir.path().join("report.json");
    let heatmap = dir.path().join("diff.png");

    // Identical -> exit 0.
    let out = run(&[
        "t1",
        r.to_str().unwrap(),
        p.to_str().unwrap(),
        "--out",
        out_json.to_str().unwrap(),
        "--heatmap",
        heatmap.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&out), 0, "stdout: {:?}", out);
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out_json).unwrap()).unwrap();
    assert_eq!(report["tier"], "t1");
    assert_eq!(report["pass"], true);
    assert_eq!(report["mismatch_count"], 0);
    assert!(heatmap.exists(), "--heatmap writes even on pass");

    // Interior block -> exit 1, interior mismatches reported.
    let out = run(&[
        "t1",
        r.to_str().unwrap(),
        f.to_str().unwrap(),
        "--out",
        out_json.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&out), 1);
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out_json).unwrap()).unwrap();
    assert_eq!(report["pass"], false);
    assert_eq!(report["interior_mismatch_count"], 400);
    assert_eq!(report["worst_clusters"][0]["pixels"], 400);
}

#[test]
fn t2_report_only_and_thresholded() {
    let dir = tempfile::tempdir().unwrap();
    let (r, p, f) = write_fixtures(dir.path());

    // Report-only (no thresholds): always exit 0, pass is null.
    let out_json = dir.path().join("t2.json");
    let out = run(&[
        "t2",
        r.to_str().unwrap(),
        f.to_str().unwrap(),
        "--out",
        out_json.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&out), 0);
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out_json).unwrap()).unwrap();
    assert_eq!(report["tier"], "t2");
    assert!(report["pass"].is_null());
    assert!(report["similarity"].as_f64().unwrap() < 1.0);

    // Thresholded: identical passes, block fails.
    let thresholds = dir.path().join("thresholds.json");
    std::fs::write(
        &thresholds,
        r#"{ "fit-view": { "min_similarity": 0.999, "max_aa_mismatch_pct": 0.01 } }"#,
    )
    .unwrap();
    let out = run(&[
        "t2",
        r.to_str().unwrap(),
        p.to_str().unwrap(),
        "--thresholds",
        thresholds.to_str().unwrap(),
        "--class",
        "fit-view",
    ]);
    assert_eq!(exit_code(&out), 0);
    let out = run(&[
        "t2",
        r.to_str().unwrap(),
        f.to_str().unwrap(),
        "--thresholds",
        thresholds.to_str().unwrap(),
        "--class",
        "fit-view",
    ]);
    assert_eq!(exit_code(&out), 1);

    // Unknown class -> usage/config error, exit 2.
    let out = run(&[
        "t2",
        r.to_str().unwrap(),
        p.to_str().unwrap(),
        "--thresholds",
        thresholds.to_str().unwrap(),
        "--class",
        "nope",
    ]);
    assert_eq!(exit_code(&out), 2);
}

#[test]
fn batch_exit_codes_and_reports() {
    let dir = tempfile::tempdir().unwrap();
    let (r, p, f) = write_fixtures(dir.path());
    let (r, p, f) = (
        r.file_name().unwrap().to_str().unwrap(),
        p.file_name().unwrap().to_str().unwrap(),
        f.file_name().unwrap().to_str().unwrap(),
    );
    std::fs::write(
        dir.path().join("thresholds.json"),
        r#"{ "fit-view": { "min_similarity": 0.999, "max_aa_mismatch_pct": 0.01 } }"#,
    )
    .unwrap();

    // All-pass manifest (paths relative to the manifest) -> exit 0.
    let good = dir.path().join("good.json");
    std::fs::write(
        &good,
        format!(
            r#"{{ "thresholds": "thresholds.json",
                  "pairs": [
                    {{ "label": "a-t1", "tier": "t1", "ref": "{r}", "test": "{p}" }},
                    {{ "label": "a-t2", "tier": "t2", "class": "fit-view", "ref": "{r}", "test": "{p}" }},
                    {{ "label": "a-info", "tier": "t2", "ref": "{r}", "test": "{f}" }}
                  ] }}"#
        ),
    )
    .unwrap();
    let out_json = dir.path().join("batch.json");
    let out_md = dir.path().join("batch.md");
    let out = run(&[
        "batch",
        good.to_str().unwrap(),
        "--out",
        out_json.to_str().unwrap(),
        "--md",
        out_md.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&out), 0, "stdout: {:?}", out);
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out_json).unwrap()).unwrap();
    assert_eq!(report["all_pass"], true);
    assert_eq!(report["counts"]["pass"], 2);
    assert_eq!(report["counts"]["info"], 1); // no class => report-only
    let md = std::fs::read_to_string(&out_md).unwrap();
    assert!(md.contains("| a-t1 | t1 |"));
    assert!(md.contains("ALL PASS"));

    // One failing pair + one missing file -> exit 1, statuses recorded,
    // failure heatmap written.
    let heat_dir = dir.path().join("heat");
    let bad = dir.path().join("bad.json");
    std::fs::write(
        &bad,
        format!(
            r#"{{ "pairs": [
                    {{ "label": "b-pass", "tier": "t1", "ref": "{r}", "test": "{p}" }},
                    {{ "label": "b-fail", "tier": "t1", "ref": "{r}", "test": "{f}" }},
                    {{ "label": "b-err", "tier": "t1", "ref": "{r}", "test": "missing.png" }}
                  ] }}"#
        ),
    )
    .unwrap();
    let out = run(&[
        "batch",
        bad.to_str().unwrap(),
        "--out",
        out_json.to_str().unwrap(),
        "--heatmap-dir",
        heat_dir.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&out), 1);
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out_json).unwrap()).unwrap();
    assert_eq!(report["all_pass"], false);
    assert_eq!(report["counts"]["pass"], 1);
    assert_eq!(report["counts"]["fail"], 1);
    assert_eq!(report["counts"]["error"], 1);
    assert!(heat_dir.join("b-fail.png").exists(), "failure heatmap");
    assert!(!heat_dir.join("b-pass.png").exists(), "no heatmap on pass");
}

#[test]
fn usage_errors_exit_2() {
    // No args.
    let out = run(&[]);
    assert_eq!(exit_code(&out), 2);
    // Unknown subcommand.
    let out = run(&["t3", "a.png", "b.png"]);
    assert_eq!(exit_code(&out), 2);
    // Unknown flag.
    let out = run(&["t1", "a.png", "b.png", "--bogus", "1"]);
    assert_eq!(exit_code(&out), 2);
    // Missing image file.
    let out = run(&["t1", "/nonexistent/a.png", "/nonexistent/b.png"]);
    assert_eq!(exit_code(&out), 2);
    // --thresholds without --class.
    let out = run(&["t2", "a.png", "b.png", "--thresholds", "t.json"]);
    assert_eq!(exit_code(&out), 2);
    // Help exits 0.
    let out = run(&["--help"]);
    assert_eq!(exit_code(&out), 0);
    assert!(String::from_utf8_lossy(&out.stdout).contains("USAGE"));
}

#[test]
fn t1_dimension_mismatch_is_a_comparison_failure() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.png");
    let b = dir.path().join("b.png");
    RgbaImage::from_pixel(64, 64, WHITE).save(&a).unwrap();
    RgbaImage::from_pixel(64, 63, WHITE).save(&b).unwrap();
    let out_json = dir.path().join("dims.json");
    let out = run(&[
        "t1",
        a.to_str().unwrap(),
        b.to_str().unwrap(),
        "--out",
        out_json.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&out), 1, "wrong-size render = parity failure");
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out_json).unwrap()).unwrap();
    assert_eq!(report["pass"], false);
    assert!(report["note"]
        .as_str()
        .unwrap()
        .contains("dimension mismatch"));
}
