//! Port of `kicad/jobs_runner.{h,cpp}` (`JOBS_RUNNER`) — execute a jobset's
//! destinations against a project, packing each destination's outputs.
//!
//! ## Engine seam
//!
//! The C++ runner dispatches "real" jobs to a kiface via `KIWAY::ProcessJob`,
//! and handles the two "special" jobs (`special_execute`, `special_copyfiles`)
//! inline. In this crate the kiface-backed jobs (DRC/ERC/export/plot) live in
//! the sibling-owned `src/handlers/*`. The runner therefore dispatches through a
//! [`JobExecutor`] trait: the closer agent plugs the real handler dispatcher in
//! once those handlers expose a callable surface (see COVERAGE.md "jobs"). The
//! runner itself owns the orchestration faithful to `JOBS_RUNNER`: temp dirs,
//! the console reporter text, exit-code mapping, `--stop-on-error`, and the
//! folder/archive output handlers.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::exit_codes;
use crate::jobs::jobset::{DestinationType, Jobset, JobsetDestination, JobsetJob};
use crate::jobs::output;
use crate::jobs::registry::{self, Kiface};
use crate::jobs::textvars;

/// Project context needed to resolve `${...}` path tokens (mirrors the parts of
/// `PROJECT` the runner touches: name + text vars + project dir).
#[derive(Debug, Clone, Default)]
pub struct ProjectContext {
    /// `PROJECT::GetProjectName()` — file stem of the `.kicad_pro`.
    pub project_name: String,
    /// `PROJECT::GetProjectPath()` — directory containing the project.
    pub project_path: PathBuf,
    /// `meta.text_vars` from the project file.
    pub text_vars: HashMap<String, String>,
}

impl ProjectContext {
    /// `PROJECT::TextVarResolver` (the subset used for jobset output paths).
    pub fn resolve_token(&self, token: &str) -> Option<String> {
        match token {
            "PROJECTNAME" => Some(self.project_name.clone()),
            _ => self.text_vars.get(token).cloned(),
        }
    }
}

/// Outcome of executing a single job (maps onto `CLI::EXIT_CODES`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobResult(pub i32);

impl JobResult {
    pub const SUCCESS: JobResult = JobResult(exit_codes::SUCCESS);

    pub fn is_success(self) -> bool {
        self.0 == exit_codes::SUCCESS
    }

    /// `result == ERR_RC_VIOLATIONS`: the destination's *outputs are still
    /// generated*, but the run is marked failed (jobs_runner.cpp:314).
    pub fn is_rc_violation(self) -> bool {
        self.0 == exit_codes::ERR_RC_VIOLATIONS
    }
}

/// The engine seam: runs one kiface-backed job (DRC/ERC/export/plot) and
/// returns its exit code. `temp_dir` is the per-destination temporary working
/// directory the job must write into (set via `SSetTempOutputDirectory`).
pub trait JobExecutor {
    /// Run `job` (of `kiface` family) writing into `temp_dir`. Implementations
    /// resolve the job's `settings.output_filename` / `output_dir` against
    /// `temp_dir` exactly as `JOB::GetFullOutputPath` does.
    fn run_job(
        &mut self,
        kiface: Kiface,
        job: &JobsetJob,
        project: &ProjectContext,
        temp_dir: &Path,
        reporter: &mut dyn FnMut(&str),
    ) -> JobResult;
}

/// `JOBS_RUNNER`.
pub struct JobsRunner<'a, E: JobExecutor> {
    jobs_file: &'a Jobset,
    project: ProjectContext,
    executor: E,
    /// Captured console output (the C++ `CLI_REPORTER` writes to stdout).
    pub log: String,
}

impl<'a, E: JobExecutor> JobsRunner<'a, E> {
    pub fn new(jobs_file: &'a Jobset, project: ProjectContext, executor: E) -> Self {
        JobsRunner {
            jobs_file,
            project,
            executor,
            log: String::new(),
        }
    }

    fn report(&mut self, msg: &str) {
        self.log.push_str(msg);
    }

    /// `RunJobsAllDestinations` (jobs_runner.cpp:49).
    pub fn run_all_destinations(&mut self, bail: bool) -> bool {
        let mut success = true;
        // Iterate by index to avoid borrowing self immutably and mutably.
        for i in 0..self.jobs_file.destinations.len() {
            let dest = self.jobs_file.destinations[i].clone();
            success &= self.run_destination(&dest, bail);
        }
        success
    }

    /// `RunJobsForDestination` (jobs_runner.cpp:160).
    pub fn run_destination(&mut self, dest: &JobsetDestination, bail: bool) -> bool {
        let mut gen_outputs = true;
        let mut success = true;

        // Gather the jobs for this destination (respecting `only`).
        let jobs: Vec<JobsetJob> = self
            .jobs_file
            .jobs_for_destination(dest)
            .into_iter()
            .cloned()
            .collect();

        // tmp = <tempdir>/<KIID>
        let temp_dir = std::env::temp_dir().join(crate::jobs::jobset::new_kiid());

        if std::fs::create_dir_all(&temp_dir).is_err() {
            self.report(&format!(
                "Failed to create temporary directory {}",
                temp_dir.display()
            ));
            return false;
        }

        // OutputPrecheck (archive/folder both require a non-empty output_path).
        if !output::output_precheck(dest) {
            self.report(&format!(
                "Destination precheck failed for destination {}",
                dest.id
            ));
            let _ = std::fs::remove_dir_all(&temp_dir);
            return false;
        }

        // ---- Job table banner (jobs_runner.cpp:199) ----
        let mut msg = String::new();
        msg.push_str("|--------------------------------\n");
        msg.push_str("| ");
        msg.push_str(&format!("Running jobs for destination {}", dest.id));
        msg.push('\n');
        msg.push_str("|--------------------------------\n");
        msg.push_str(&format!("|{:<5} | {:<50}\n", "No.", "Description"));

        for (i, job) in jobs.iter().enumerate() {
            msg.push_str(&format!("|{:<5} | {:<50}\n", i + 1, job_description(job)));
        }
        msg.push_str("|--------------------------------\n\n\n");
        self.report(&msg);

        let mut paths_with_overwrite_disallowed: Vec<PathBuf> = Vec::new();
        let mut fail_count = 0;
        let mut success_count = 0;

        // wxSetEnv( OUTPUT_TMP_PATH_VAR_NAME, tempDirPath ) — exposed to
        // special_execute commands via the env. We set it for the duration.
        std::env::set_var(textvars::OUTPUT_TMP_PATH_VAR_NAME, &temp_dir);

        for (idx, job) in jobs.iter().enumerate() {
            let job_num = idx + 1;

            let mut banner = String::from("|--------------------------------\n");
            banner.push_str(&format!(
                "| Running job {}: {}",
                job_num,
                job_description(job)
            ));
            banner.push_str("\n|--------------------------------\n");
            self.report(&banner);

            let result = self.run_one_job(job, &temp_dir, &mut paths_with_overwrite_disallowed);

            if result.is_success() {
                // \033[32;1m%s\033[0m\n
                self.report(&format!("\u{1b}[32;1m{}\u{1b}[0m\n", "Job successful"));
                success_count += 1;
            } else {
                self.report(&format!("\u{1b}[31;1m{}\u{1b}[0m\n", "Job failed"));
                fail_count += 1;
            }
            self.report("\n\n");

            if result.is_rc_violation() {
                success = false;
                if bail {
                    break;
                }
            } else if !result.is_success() {
                gen_outputs = false;
                success = false;
                if bail {
                    break;
                }
            }
        }

        std::env::remove_var(textvars::OUTPUT_TMP_PATH_VAR_NAME);

        // ---- Output handling (jobs_runner.cpp:333) ----
        if gen_outputs {
            match output::handle_outputs(
                dest,
                &temp_dir,
                &self.project,
                &paths_with_overwrite_disallowed,
            ) {
                Ok(_resolved) => {}
                Err(e) => {
                    self.report(&format!("Output handling failed: {e}\n"));
                    success = false;
                }
            }
        }

        // Summary: \033[33;1m%d jobs succeeded, %d job failed\033[0m
        self.report(&format!(
            "\n\n\u{1b}[33;1m{} {}, {} {}\u{1b}[0m\n",
            success_count, "jobs succeeded", fail_count, "job failed"
        ));

        let _ = std::fs::remove_dir_all(&temp_dir);

        success
    }

    /// Execute a single job (the body of the per-job loop, jobs_runner.cpp:230).
    fn run_one_job(
        &mut self,
        job: &JobsetJob,
        temp_dir: &Path,
        paths_with_overwrite_disallowed: &mut Vec<PathBuf>,
    ) -> JobResult {
        let kiface = match registry::kiface_type(&job.job_type) {
            Some(k) => k,
            // Unknown type: C++ CreateInstance returns nullptr and the job is
            // simply not run; m_job is null so dispatch is skipped, leaving the
            // result at SUCCESS. We mirror that (no-op success).
            None => return JobResult::SUCCESS,
        };

        match kiface {
            Kiface::Special => {
                self.run_special_job(job, temp_dir, paths_with_overwrite_disallowed)
            }
            Kiface::Pcb | Kiface::Sch | Kiface::Gerbview => {
                // Capture into the log via a closure reporter.
                let mut sink = String::new();
                let result = {
                    let mut reporter = |s: &str| sink.push_str(s);
                    self.executor.run_job(
                        kiface,
                        job,
                        &self.project,
                        temp_dir,
                        &mut reporter,
                    )
                };
                self.report(&sink);
                result
            }
        }
    }

    /// `runSpecialExecute` / `runSpecialCopyFiles` (jobs_runner.cpp:60/129).
    fn run_special_job(
        &mut self,
        job: &JobsetJob,
        temp_dir: &Path,
        paths_with_overwrite_disallowed: &mut Vec<PathBuf>,
    ) -> JobResult {
        match job.job_type.as_str() {
            "special_execute" => self.run_special_execute(job),
            "special_copyfiles" => {
                self.run_special_copyfiles(job, temp_dir, paths_with_overwrite_disallowed)
            }
            _ => JobResult::SUCCESS,
        }
    }

    /// `runSpecialExecute` (jobs_runner.cpp:60). Runs the configured command via
    /// `/bin/sh -c`, streaming output to the log. Honors `ignore_exit_code`.
    fn run_special_execute(&mut self, job: &JobsetJob) -> JobResult {
        let command = job
            .settings
            .get("command")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let ignore_exit = job
            .settings
            .get("ignore_exit_code")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        // ExpandEnvVarSubstitutions( command ) — env vars only here.
        let cmd = textvars::expand_env_vars(command);

        self.report(&cmd);
        self.report("\n");

        if cmd.trim().is_empty() {
            return if ignore_exit {
                JobResult::SUCCESS
            } else {
                JobResult(exit_codes::ERR_UNKNOWN)
            };
        }

        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(&cmd)
            .output();

        match output {
            Ok(out) => {
                self.report(&String::from_utf8_lossy(&out.stdout));
                self.report(&String::from_utf8_lossy(&out.stderr));
                if ignore_exit {
                    JobResult::SUCCESS
                } else {
                    JobResult(out.status.code().unwrap_or(exit_codes::ERR_UNKNOWN))
                }
            }
            Err(_) => {
                if ignore_exit {
                    JobResult::SUCCESS
                } else {
                    JobResult(exit_codes::ERR_UNKNOWN)
                }
            }
        }
    }

    /// `runSpecialCopyFiles` (jobs_runner.cpp:129). Copies `source` (relative to
    /// the project dir) into the temp output dir, optionally under `dest`.
    fn run_special_copyfiles(
        &mut self,
        job: &JobsetJob,
        temp_dir: &Path,
        paths_with_overwrite_disallowed: &mut Vec<PathBuf>,
    ) -> JobResult {
        let s = &job.settings;
        let source = textvars::expand_env_vars(s.get("source").and_then(|v| v.as_str()).unwrap_or(""));
        if source.is_empty() {
            return JobResult(exit_codes::ERR_ARGS);
        }
        let dest_sub = s.get("dest").and_then(|v| v.as_str()).unwrap_or("");
        let overwrite = s.get("overwrite").and_then(|v| v.as_bool()).unwrap_or(true);
        let zero_copies_error = s
            .get("zero_copies_error")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        // source relative to project path.
        let source_path = {
            let p = Path::new(&source);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                self.project.project_path.join(p)
            }
        };

        // GetFullOutputPath(): output_filename resolved under temp_dir, then
        // AppendDir(dest). The copyfiles job is output_dir == false, so the
        // configured output_filename (usually empty) is the base.
        let configured = s.get("output_filename").and_then(|v| v.as_str()).unwrap_or("");
        let mut dest_path = if configured.is_empty() {
            temp_dir.to_path_buf()
        } else {
            temp_dir.join(configured)
        };
        if !dest_sub.is_empty() {
            dest_path.push(dest_sub);
        }

        let mut written = Vec::new();
        match output::copy_files_or_dir(&source_path, &dest_path, overwrite, &mut written) {
            Ok(()) => {}
            Err(_) => return JobResult(exit_codes::ERR_UNKNOWN),
        }

        if zero_copies_error && written.is_empty() {
            return JobResult(exit_codes::ERR_UNKNOWN);
        }

        if !overwrite {
            paths_with_overwrite_disallowed.extend(written);
        }

        JobResult::SUCCESS
    }
}

/// `JOBSET_JOB::GetDescription()` (jobset.cpp:178): the stored description, or
/// the job's `GetDefaultDescription()` when empty.
fn job_description(job: &JobsetJob) -> String {
    if !job.description.is_empty() {
        return job.description.clone();
    }
    registry::default_description(&job.job_type, &job.settings)
}

/// Convenience used by the command handler: resolve the destination type label
/// for diagnostics.
pub fn destination_type_label(t: DestinationType) -> &'static str {
    t.default_description()
}
