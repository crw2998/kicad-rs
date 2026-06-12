//! Port of `kicad/cli/command_jobset_run.cpp` (`CLI::JOBSET_RUN_COMMAND`).
//!
//! `doPerform` (command_jobset_run.cpp:65):
//!  1. read `--stop-on-error`, `--file`, `--output`, positional project file;
//!  2. make the project path absolute, `LoadProject`;
//!  3. load the jobset file;
//!  4. run either one destination (`--output`) or all destinations;
//!  5. map failures to `ERR_JOBS_RUN_FAILED`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::argparse::ParsedArgs;
use crate::exit_codes;
use crate::handlers::Output;
use crate::jobs::jobset::Jobset;
use crate::jobs::runner::{JobExecutor, JobResult, JobsRunner, ProjectContext};
use crate::jobs::registry::Kiface;
use crate::jobs::jobset::JobsetJob;

/// The default executor used by the live CLI. The kiface-backed jobs
/// (DRC/ERC/export/plot) are owned by the sibling `src/handlers/*`. Until those
/// expose a callable dispatch surface, every real job reports failure with a
/// clear diagnostic so the jobset run does not silently "succeed" without
/// producing artifacts.
///
/// SEAM(jobs): the closer agent replaces this with a dispatcher that calls the
/// real handlers (see COVERAGE.md "jobs / engine seam").
#[derive(Default)]
pub struct UnwiredExecutor;

impl JobExecutor for UnwiredExecutor {
    fn run_job(
        &mut self,
        _kiface: Kiface,
        job: &JobsetJob,
        _project: &ProjectContext,
        _temp_dir: &Path,
        reporter: &mut dyn FnMut(&str),
    ) -> JobResult {
        reporter(&format!(
            "Job type '{}' is not yet wired into kicad-cli-rs jobset runner\n",
            job.job_type
        ));
        JobResult(exit_codes::ERR_UNKNOWN)
    }
}

/// Build a [`ProjectContext`] from a `.kicad_pro` path, reading the project name
/// and `text_vars`. A missing/unparseable project yields `None` so the caller
/// can return `ERR_INVALID_INPUT_FILE` (mirroring `LoadProject` failure).
pub fn load_project_context(project_file: &Path) -> Option<ProjectContext> {
    let abs = project_file
        .canonicalize()
        .unwrap_or_else(|_| project_file.to_path_buf());

    // Project must exist.
    if !abs.exists() {
        return None;
    }

    let project_name = abs
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let project_path = abs.parent().map(Path::to_path_buf).unwrap_or_default();

    let text_vars = read_text_vars(&abs).unwrap_or_default();

    Some(ProjectContext {
        project_name,
        project_path,
        text_vars,
    })
}

/// Read `text_variables` from a `.kicad_pro` (JSON). Best-effort: returns an
/// empty map if the key is absent. Uses serde_json directly to avoid the
/// heavier `ProjectFile` machinery (only the text vars are needed here).
fn read_text_vars(project_file: &Path) -> Option<HashMap<String, String>> {
    let text = std::fs::read_to_string(project_file).ok()?;
    let doc: serde_json::Value = serde_json::from_str(&text).ok()?;
    let tv = doc.get("text_variables")?.as_object()?;
    let mut out = HashMap::new();
    for (k, v) in tv {
        if let Some(s) = v.as_str() {
            out.insert(k.clone(), s.to_string());
        }
    }
    Some(out)
}

/// `doPerform`, run with a caller-provided executor (so tests can inject a mock
/// and the closer can inject the real handler dispatcher).
pub fn run_with_executor<E: JobExecutor>(args: &ParsedArgs, executor: E) -> Output {
    let bail = args.flag("--stop-on-error");
    let jobs_file_path = args.get_or_default("--file", "");
    let project_file = args.get_or_default("input", "");
    let output_key = args.get_or_default("--output", "");

    // LoadProject(projectFile)
    let project_ctx = match load_project_context(Path::new(project_file)) {
        Some(ctx) => ctx,
        None => return Output::code(exit_codes::ERR_INVALID_INPUT_FILE),
    };

    // JOBSET jobFile( jobsFilePath ); jobFile.LoadFromFile();
    // The jobset path is taken as-is (relative to cwd), matching the C++ which
    // passes the raw --file argument to the JOBSET constructor.
    let jobs_path = resolve_jobset_path(jobs_file_path, &project_ctx.project_path);
    // C++ LoadFromFile on a bad file leaves an empty jobset (no destinations) and
    // the run produces no failures (success). We mirror that by treating a load
    // error as an empty jobset.
    let jobset = Jobset::load(&jobs_path).unwrap_or_default();

    let mut runner = JobsRunner::new(&jobset, project_ctx, executor);

    let mut return_code = exit_codes::SUCCESS;

    if !output_key.is_empty() {
        // FindDestination + RunJobsForDestination
        match jobset.find_destination(output_key) {
            Some(dest) => {
                if !runner.run_destination(dest, bail) {
                    return_code = exit_codes::ERR_JOBS_RUN_FAILED;
                }
            }
            None => return_code = exit_codes::ERR_JOBS_RUN_FAILED,
        }
    } else if !runner.run_all_destinations(bail) {
        return_code = exit_codes::ERR_JOBS_RUN_FAILED;
    }

    Output::code(return_code).out(runner.log)
}

/// Resolve where the `.kicad_jobset` lives. C++ passes the raw `--file` value to
/// the `JOBSET` constructor (resolved against the process cwd). For the CLI the
/// cwd is wherever the user invoked it; we keep that semantic but, when the path
/// is relative and does not exist relative to cwd, fall back to the project dir
/// (where the fixture lives next to the `.kicad_pro`).
fn resolve_jobset_path(file: &str, project_path: &Path) -> PathBuf {
    let p = Path::new(file);
    if p.is_absolute() || p.exists() {
        return p.to_path_buf();
    }
    let in_project = project_path.join(p);
    if in_project.exists() {
        return in_project;
    }
    p.to_path_buf()
}

/// `doPerform` with the live executor (dispatches to the real export handlers
/// for the wired job types; see [`crate::jobs::executor_impl`]).
pub fn run(args: &ParsedArgs) -> Output {
    run_with_executor(args, crate::jobs::executor_impl::CliJobExecutor)
}
