//! The jobset subsystem: a Rust port of `common/jobs/*` (the `.kicad_jobset`
//! file model + job registry + output handlers) and `kicad/jobs_runner.cpp` +
//! `kicad/cli/command_jobset_run.cpp` (the `jobset run` command).
//!
//! Module map (Rust ← C++ source of truth):
//! - [`jobset`] ← `common/jobs/jobset.{h,cpp}` (file model, round-trip).
//! - [`registry`] ← `common/jobs/job_registry.{h,cpp}` + the `REGISTER_JOB`
//!   table in `common/jobs/job_*.cpp`.
//! - [`output`] ← `common/jobs/jobs_output_{folder,archive}.cpp` + the
//!   `gestfich.cpp` copy primitives.
//! - [`textvars`] ← the `${...}` path-token expansion from `common/common.cpp`.
//! - [`runner`] ← `kicad/jobs_runner.{h,cpp}` (`JOBS_RUNNER`).
//! - [`run_command`] ← `kicad/cli/command_jobset_run.cpp`.

pub mod executor_impl;
pub mod jobset;
pub mod output;
pub mod registry;
pub mod run_command;
pub mod runner;
pub mod textvars;
