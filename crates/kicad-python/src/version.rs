//! Version reporting. The package advertises KiCad 9.0 API semantics
//! (`GetBuildVersion()` starts with `9.0.`, which selects the v9 branches in
//! version-sniffing plugins) and reports the Rust build separately.

use pyo3::prelude::*;

/// The KiCad release whose pcbnew Python semantics this package follows.
pub const KICAD_COMPAT_VERSION: &str = "9.0.2";

/// Crate version of the Rust backend.
pub const KICAD_RS_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Git revision of the kicad-rs sources (from `build.rs`).
pub const KICAD_RS_REVISION: &str = env!("KICAD_RS_GIT_REVISION");

/// `GetBuildVersion()`: the compatibility version plus a build-metadata
/// suffix naming the backend (also written into Gerber/Excellon headers as
/// the generating software version).
pub fn generator_version() -> String {
    format!("{KICAD_COMPAT_VERSION}+kicad-rs.{KICAD_RS_VERSION}")
}

#[pyfunction]
pub fn build_version() -> String {
    generator_version()
}

#[pyfunction]
pub fn rust_version() -> &'static str {
    KICAD_RS_VERSION
}

#[pyfunction]
pub fn rust_revision() -> &'static str {
    KICAD_RS_REVISION
}

#[pyfunction]
pub fn compat_version() -> &'static str {
    KICAD_COMPAT_VERSION
}
