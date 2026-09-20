//! End-to-end tests for the jobset runner (`kicad/jobs_runner.cpp`) and the
//! `jobset run` command (`kicad/cli/command_jobset_run.cpp`).
//!
//! The kiface-backed jobs (DRC/ERC/export) are owned by sibling handlers and are
//! not yet callable, so the runner is exercised here with a mock [`JobExecutor`]
//! that writes deterministic artifacts into the per-destination temp dir. This
//! validates the orchestration the runner owns: job selection (`only`), temp
//! dirs, the folder + archive output handlers, `${PROJECTNAME}` token
//! resolution, `--stop-on-error`, the console reporter text and exit codes.

use std::collections::HashMap;
use std::path::Path;

use kicad_cli_rs::exit_codes;
use kicad_cli_rs::jobs::jobset::Jobset;
use kicad_cli_rs::jobs::registry::Kiface;
use kicad_cli_rs::jobs::runner::{JobExecutor, JobResult, JobsRunner, ProjectContext};
use kicad_cli_rs::jobs::jobset::JobsetJob;

/// A mock executor that, for every kiface-backed job, writes a file named after
/// the job id into the temp dir. Optionally a set of job types is configured to
/// "fail" (returning ERR_UNKNOWN) to drive the stop-on-error / exit-code paths.
struct MockExecutor {
    fail_types: Vec<String>,
}

impl JobExecutor for MockExecutor {
    fn run_job(
        &mut self,
        _kiface: Kiface,
        job: &JobsetJob,
        _project: &ProjectContext,
        temp_dir: &Path,
        reporter: &mut dyn FnMut(&str),
    ) -> JobResult {
        reporter(&format!("mock running {}\n", job.job_type));
        if self.fail_types.contains(&job.job_type) {
            return JobResult(exit_codes::ERR_UNKNOWN);
        }
        // Write a deterministic artifact (the export output) into temp.
        let fname = format!("{}.txt", job.id);
        std::fs::write(temp_dir.join(&fname), format!("output of {}\n", job.job_type)).unwrap();
        JobResult::SUCCESS
    }
}

/// Vendored byte-for-byte copy of KiCad's own
/// `qa/data/pcbnew/issue24474/common.kicad_jobset`. It is checked in here so the
/// crate still *compiles* on machines without the upstream C++ tree checked out
/// at `/root/workspace/kicad` (an `include_str!` of a path outside the workspace
/// is a hard build error, not a skippable test).
const CORPUS: &str = include_str!("data/jobset/common.kicad_jobset");

fn project_ctx(dir: &Path) -> ProjectContext {
    ProjectContext {
        project_name: "issue24474".to_string(),
        project_path: dir.to_path_buf(),
        text_vars: HashMap::new(),
    }
}

#[test]
fn folder_destination_writes_selected_jobs() {
    let tmp = tempfile::tempdir().unwrap();
    let js = Jobset::parse(CORPUS).unwrap();
    let folder = js
        .find_destination("Position data, schematic, DRC")
        .unwrap()
        .clone();

    let mut runner = JobsRunner::new(
        &js,
        project_ctx(tmp.path()),
        MockExecutor { fail_types: vec![] },
    );
    let ok = runner.run_destination(&folder, false);
    assert!(ok, "log:\n{}", runner.log);

    // The folder output_path is "output/" relative to the project dir.
    let out_dir = tmp.path().join("output");
    assert!(out_dir.is_dir());

    // The 'only' list selects 5 jobs (2 drc, pos, sch pdf, bom). The two pcb_drc
    // and the gerbers/drill jobs from the *archive* only-list are not selected.
    let count = std::fs::read_dir(&out_dir).unwrap().count();
    assert_eq!(count, 5, "expected 5 artifact files");

    // Console banner parity.
    assert!(runner.log.contains("Running jobs for destination"));
    assert!(runner.log.contains("jobs succeeded"));
}

#[test]
fn archive_destination_produces_zip_with_projectname_token() {
    let tmp = tempfile::tempdir().unwrap();
    let js = Jobset::parse(CORPUS).unwrap();
    let archive = js.find_destination("Gerber archive").unwrap().clone();

    let mut runner = JobsRunner::new(
        &js,
        project_ctx(tmp.path()),
        MockExecutor { fail_types: vec![] },
    );
    let ok = runner.run_destination(&archive, false);
    assert!(ok, "log:\n{}", runner.log);

    // output_path is "output/${PROJECTNAME}-gerber.zip" → issue24474-gerber.zip
    let zip_path = tmp.path().join("output").join("issue24474-gerber.zip");
    assert!(zip_path.is_file(), "archive not produced at {zip_path:?}");

    // The zip must contain the two selected jobs' artifacts.
    let file = std::fs::File::open(&zip_path).unwrap();
    let mut archive_zip = zip::ZipArchive::new(file).unwrap();
    assert_eq!(archive_zip.len(), 2, "expected 2 entries in the archive");
    // Names are the job ids (gerbers + drill).
    let mut names: Vec<String> = (0..archive_zip.len())
        .map(|i| archive_zip.by_index(i).unwrap().name().to_string())
        .collect();
    names.sort();
    assert!(names.iter().all(|n| n.ends_with(".txt")));
}

#[test]
fn banner_text_matches_master_format() {
    let tmp = tempfile::tempdir().unwrap();
    let js = Jobset::parse(CORPUS).unwrap();
    let archive = js.find_destination("Gerber archive").unwrap().clone();

    let mut runner = JobsRunner::new(
        &js,
        project_ctx(tmp.path()),
        MockExecutor { fail_types: vec![] },
    );
    runner.run_destination(&archive, false);

    let log = &runner.log;
    // master jobs_runner.cpp text (not 9.0.2's "Performing jobs for output").
    assert!(log.contains(&format!(
        "Running jobs for destination {}",
        archive.id
    )));
    // Job default descriptions resolve from the registry (empty stored desc).
    assert!(log.contains("Export Gerbers"), "log:\n{log}");
    assert!(log.contains("Export drill data"), "log:\n{log}");
    // master uses "Running job N: Desc" (colon), not 9.0.2's "Running job N, Desc".
    assert!(log.contains("Running job 1: Export Gerbers"), "log:\n{log}");
    assert!(log.contains("2 jobs succeeded, 0 job failed"), "log:\n{log}");
}

#[test]
fn stop_on_error_halts_remaining_jobs() {
    let tmp = tempfile::tempdir().unwrap();
    let js = Jobset::parse(CORPUS).unwrap();
    let folder = js
        .find_destination("Position data, schematic, DRC")
        .unwrap()
        .clone();

    // Fail the first job type in the folder's only-list (pcb_drc).
    let mut runner = JobsRunner::new(
        &js,
        project_ctx(tmp.path()),
        MockExecutor {
            fail_types: vec!["pcb_drc".to_string()],
        },
    );
    let ok = runner.run_destination(&folder, true);
    assert!(!ok, "run should fail when a job fails");
    // gen_outputs is suppressed on hard failure, so no output dir.
    assert!(!tmp.path().join("output").exists());
    assert!(runner.log.contains("Job failed"));
}

#[test]
fn no_stop_on_error_continues_but_suppresses_outputs() {
    let tmp = tempfile::tempdir().unwrap();
    let js = Jobset::parse(CORPUS).unwrap();
    let folder = js
        .find_destination("Position data, schematic, DRC")
        .unwrap()
        .clone();

    let mut runner = JobsRunner::new(
        &js,
        project_ctx(tmp.path()),
        MockExecutor {
            // fail only the bom job (last in the only-list).
            fail_types: vec!["sch_export_bom".to_string()],
        },
    );
    let ok = runner.run_destination(&folder, false);
    assert!(!ok);
    // A hard failure of any job suppresses outputs (genOutputs=false).
    assert!(!tmp.path().join("output").exists());
    // But all jobs ran (no bail): 4 successes + 1 failure reported.
    assert!(runner.log.contains("4 jobs succeeded, 1 job failed"));
}
