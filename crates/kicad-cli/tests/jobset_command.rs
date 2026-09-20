//! Command-level tests for `jobset run` (`command_jobset_run.cpp::doPerform`)
//! exercised through `run_command::run_with_executor` with a mock executor.
//!
//! This covers the argparse→project-load→runner→exit-code path and the
//! `--output` destination selection, against a real corpus project copy.

use std::path::Path;

use kicad_cli_rs::argparse::ParsedArgs;
use kicad_cli_rs::exit_codes;
use kicad_cli_rs::jobs::registry::Kiface;
use kicad_cli_rs::jobs::run_command::run_with_executor;
use kicad_cli_rs::jobs::runner::{JobExecutor, JobResult, ProjectContext};
use kicad_cli_rs::jobs::jobset::JobsetJob;

/// Mock executor: writes one artifact per kiface-backed job.
struct Mock;
impl JobExecutor for Mock {
    fn run_job(
        &mut self,
        _kiface: Kiface,
        job: &JobsetJob,
        _project: &ProjectContext,
        temp_dir: &Path,
        _reporter: &mut dyn FnMut(&str),
    ) -> JobResult {
        std::fs::write(temp_dir.join(format!("{}.txt", job.id)), b"x").unwrap();
        JobResult::SUCCESS
    }
}

/// Build a `ParsedArgs` by hand (the argparse layer is tested elsewhere).
fn args(input: &str, file: &str, output: &str, stop_on_error: bool) -> ParsedArgs {
    let mut a = ParsedArgs::default();
    a.values.insert("input".to_string(), input.to_string());
    a.values.insert("--file".to_string(), file.to_string());
    a.values.insert("--output".to_string(), output.to_string());
    a.flags
        .insert("--stop-on-error".to_string(), stop_on_error);
    a
}

/// Copy the corpus project into a temp dir, or `None` when the upstream KiCad
/// tree (CONVENTIONS.md: `/root/workspace/kicad`) is not checked out — it lives
/// outside this workspace, so these parity tests skip rather than fail.
fn corpus_copy() -> Option<tempfile::TempDir> {
    let tmp = tempfile::tempdir().unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../kicad/qa/data/pcbnew/issue24474");
    let entries = std::fs::read_dir(&src).ok()?;
    for entry in entries {
        let entry = entry.unwrap();
        if entry.path().is_file() {
            std::fs::copy(entry.path(), tmp.path().join(entry.file_name())).unwrap();
        }
    }
    Some(tmp)
}

#[test]
fn run_archive_output_resolves_projectname_and_succeeds() {
    let Some(tmp) = corpus_copy() else {
        eprintln!("C++ tree not available; skipping");
        return;
    };
    let pro = tmp.path().join("issue24474.kicad_pro");
    let jobset = tmp.path().join("common.kicad_jobset");

    let a = args(
        pro.to_str().unwrap(),
        jobset.to_str().unwrap(),
        "d289a4c3-15ec-4e02-92f4-a3700d8878f8",
        false,
    );
    let out = run_with_executor(&a, Mock);
    assert_eq!(out.code, exit_codes::SUCCESS, "stdout:\n{}", out.stdout);

    // ${PROJECTNAME} → issue24474.
    let zip = tmp.path().join("output").join("issue24474-gerber.zip");
    assert!(zip.is_file(), "archive missing at {zip:?}");
}

#[test]
fn run_unknown_output_returns_jobs_run_failed() {
    let Some(tmp) = corpus_copy() else {
        eprintln!("C++ tree not available; skipping");
        return;
    };
    let pro = tmp.path().join("issue24474.kicad_pro");
    let jobset = tmp.path().join("common.kicad_jobset");

    let a = args(
        pro.to_str().unwrap(),
        jobset.to_str().unwrap(),
        "does-not-exist",
        false,
    );
    let out = run_with_executor(&a, Mock);
    assert_eq!(out.code, exit_codes::ERR_JOBS_RUN_FAILED);
}

#[test]
fn run_missing_project_returns_invalid_input_file() {
    let a = args(
        "/nonexistent/issue24474.kicad_pro",
        "/nonexistent/common.kicad_jobset",
        "",
        false,
    );
    let out = run_with_executor(&a, Mock);
    assert_eq!(out.code, exit_codes::ERR_INVALID_INPUT_FILE);
}

#[test]
fn run_all_destinations_succeeds() {
    let Some(tmp) = corpus_copy() else {
        eprintln!("C++ tree not available; skipping");
        return;
    };
    let pro = tmp.path().join("issue24474.kicad_pro");
    let jobset = tmp.path().join("common.kicad_jobset");

    // No --output → all destinations (archive + folder).
    let a = args(pro.to_str().unwrap(), jobset.to_str().unwrap(), "", false);
    let out = run_with_executor(&a, Mock);
    assert_eq!(out.code, exit_codes::SUCCESS, "stdout:\n{}", out.stdout);

    assert!(tmp
        .path()
        .join("output")
        .join("issue24474-gerber.zip")
        .is_file());
    // Folder destination wrote its 5 selected job artifacts into output/.
    let out_dir = tmp.path().join("output");
    // archive zip + 5 folder artifacts coexist in output/.
    let files = std::fs::read_dir(&out_dir).unwrap().count();
    assert!(files >= 6, "expected zip + 5 folder files, got {files}");
}
