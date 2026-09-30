//! `_pcbnew_rs` — the native half of the `pcbnew` Python compatibility
//! package. It exposes the kicad-rs board model, plotter, drill/map writers,
//! IPC-D-356 writer and zone filler through small handle classes; the
//! pure-Python `pcbnew` package on top provides the KiCad 9 SWIG names,
//! overloads, value types and containers.
//!
//! Nothing here loads, links or calls KiCad's own `_pcbnew` extension.

// PyO3's macro expansions contain `unsafe` blocks guarded by their own
// `#[allow]`s; `deny` (not `forbid`, which cannot be overridden) keeps
// hand-written unsafe code out of this crate.
#![deny(unsafe_code)]

pub mod board;
pub mod fab;
pub mod footprint;
pub mod plot;
pub mod state;
pub mod version;

use pyo3::prelude::*;

/// `ExpandTextVars( text, project )` (`common.cpp:59`, 9.0.2) against the
/// board's project: `PROJECTNAME`, `CURRENT_DATE` and `text_variables`.
#[pyfunction]
fn expand_project_text_vars(board: &board::PyBoard, text: String) -> PyResult<String> {
    let st = state::lock(&board.inner)?;
    match st.board.project.as_ref() {
        Some(project) => Ok(kicad_pcb_plot::text_resolver::expand_project_text_vars(&text, project)),
        None => Err(pyo3::exceptions::PyValueError::new_err(
            "ExpandTextVars: this BOARD has no PROJECT (use LoadBoard)",
        )),
    }
}

#[pymodule]
fn _pcbnew_rs(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<board::PyBoard>()?;
    m.add_class::<board::PyZone>()?;
    m.add_class::<footprint::PyFootprint>()?;
    m.add_class::<footprint::PyPad>()?;
    m.add_class::<footprint::PyField>()?;
    m.add_class::<plot::PyPlotParams>()?;
    m.add_class::<plot::PyPlotController>()?;
    m.add_class::<fab::PyExcellonWriter>()?;
    m.add_function(wrap_pyfunction!(fab::write_ipc356d, m)?)?;
    m.add_function(wrap_pyfunction!(expand_project_text_vars, m)?)?;
    m.add_function(wrap_pyfunction!(version::build_version, m)?)?;
    m.add_function(wrap_pyfunction!(version::rust_version, m)?)?;
    m.add_function(wrap_pyfunction!(version::rust_revision, m)?)?;
    m.add_function(wrap_pyfunction!(version::compat_version, m)?)?;
    m.add("BACKEND", "kicad-rs")?;
    Ok(())
}
