#![forbid(unsafe_code)]
//! Teardrop generation (`pcbnew/teardrop/`).
//!
//! Ports `TEARDROP_MANAGER`, the curved/straight outline construction and the
//! parameter/target semantics. Generation produces `ZONE` outlines only; the
//! zone filler (a sibling crate) is responsible for filling them.

pub mod bezier;
pub mod geom;
pub mod teardrop_manager;

pub use kicad_pcb::teardrop_parameters::{TargetTd, TeardropParameters, TeardropParametersList};
pub use teardrop_manager::{GeneratedTeardrop, TeardropManager, TeardropVariant};
