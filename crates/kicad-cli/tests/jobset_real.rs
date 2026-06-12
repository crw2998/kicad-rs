//! End-to-end `jobset run` test with the REAL executor
//! ([`CliJobExecutor`]): run the `issue24474` jobset's gerber-archive
//! destination (gerbers + drill jobs) against the real project, then compare
//! the produced artifacts byte-for-byte (modulo volatile stamps) against direct
//! `pcb export gerbers` / `pcb export drill` invocations.
//!
//! SKIPS cleanly when the corpus project is unavailable.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use kicad_cli_rs::jobs::executor_impl::CliJobExecutor;
use kicad_cli_rs::jobs::jobset::Jobset;
use kicad_cli_rs::jobs::runner::{JobsRunner, ProjectContext};
use kicad_cli_rs::run;

const PROJECT_DIR: &str = "/root/workspace/kicad/qa/data/pcbnew/issue24474";

fn project_ctx() -> ProjectContext {
    ProjectContext {
        project_name: "issue24474".into(),
        project_path: PathBuf::from(PROJECT_DIR),
        text_vars: Default::default(),
    }
}

fn strip_volatile(name: &str, bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let is_drill = name.ends_with(".drl") || name.contains("NPTH");
    text.lines()
        .map(|l| {
            if l.contains("CreationDate")
                || l.contains("GenerationSoftware")
                || l.contains("G04 Created by KiCad")
                || (is_drill && (l.contains("DRILL file") || l.contains("date")))
            {
                "VOLATILE".to_owned()
            } else {
                l.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn jobset_gerber_archive_matches_direct_commands() {
    let board = format!("{PROJECT_DIR}/issue24474.kicad_pcb");
    if !Path::new(&board).is_file() {
        return;
    }
    let jobset_path = format!("{PROJECT_DIR}/common.kicad_jobset");
    let Ok(js_text) = std::fs::read_to_string(&jobset_path) else {
        return;
    };
    let js = Jobset::parse(&js_text).expect("parse jobset");

    let archive = js
        .find_destination("Gerber archive")
        .or_else(|| js.destinations.iter().find(|d| !d.id.is_empty()))
        .expect("a destination")
        .clone();

    // Run the destination into a temp project copy so we don't pollute the
    // corpus: copy the project files into a tmp dir.
    let tmp = tempfile::tempdir().unwrap();
    for f in ["issue24474.kicad_pcb", "issue24474.kicad_pro", "common.kicad_jobset"] {
        let src = format!("{PROJECT_DIR}/{f}");
        if Path::new(&src).is_file() {
            std::fs::copy(&src, tmp.path().join(f)).unwrap();
        }
    }
    let mut ctx = project_ctx();
    ctx.project_path = tmp.path().to_path_buf();

    let mut runner = JobsRunner::new(&js, ctx, CliJobExecutor);
    let ok = runner.run_destination(&archive, false);
    assert!(ok, "jobset run failed; log:\n{}", runner.log);

    // The archive output: output/issue24474-gerber.zip
    let zip_path = tmp.path().join("output").join("issue24474-gerber.zip");
    assert!(zip_path.is_file(), "archive not produced (log:\n{})", runner.log);

    // Collect the zip's entries.
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
    let mut jobset_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for i in 0..zip.len() {
        let mut e = zip.by_index(i).unwrap();
        if e.is_dir() {
            continue;
        }
        let name = Path::new(e.name())
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let mut buf = Vec::new();
        e.read_to_end(&mut buf).unwrap();
        jobset_files.insert(name, buf);
    }
    assert!(!jobset_files.is_empty(), "archive is empty");

    // Direct gerbers (precision 5 to match the jobset's gerbers job) + drill.
    let gdir = tempfile::tempdir().unwrap();
    let out = run(&[
        "pcb".into(),
        "export".into(),
        "gerbers".into(),
        "--precision".into(),
        "5".into(),
        "-o".into(),
        format!("{}/", gdir.path().display()),
        board.clone(),
    ]);
    assert_eq!(out.code, 0, "direct gerbers exit; {}", out.stderr);

    let out = run(&[
        "pcb".into(),
        "export".into(),
        "drill".into(),
        "--excellon-units".into(),
        "in".into(),
        "-o".into(),
        format!("{}/", gdir.path().display()),
        board.clone(),
    ]);
    assert_eq!(out.code, 0, "direct drill exit; {}", out.stderr);

    // Compare every jobset artifact against the direct one.
    let mut compared = 0usize;
    for (name, jbytes) in &jobset_files {
        let direct = gdir.path().join(name);
        if !direct.is_file() {
            // The jobset gerbers job emits a fixed layer list which may include
            // layers the default direct run also produces; any name we cannot
            // match directly is skipped (not failed).
            continue;
        }
        let dbytes = std::fs::read(&direct).unwrap();
        assert_eq!(
            strip_volatile(name, jbytes),
            strip_volatile(name, &dbytes),
            "jobset artifact {name} differs from direct command output"
        );
        compared += 1;
    }
    assert!(compared >= 2, "expected to compare >=2 artifacts, got {compared}");
}
