//! wasm-bindgen bindings crate: kiapi-shaped, handle-based API (Phase 5).
//!
//! Design: `docs/wasm-api-design.md`. Operations matrix: `COVERAGE.md`.
//!
//! The surface is shaped like KiCad's IPC API ("kiapi") — documents, items,
//! commits, queries, jobs — but built directly on our crate set and exposed via
//! `wasm-bindgen`/`tsify`, not a protobuf transport. The single entry object is
//! [`Session`] (`src/session.rs`): construct one per Web Worker, then open
//! documents (boards/schematics), query them, and run engines (DRC, ERC,
//! zone-fill, plot, fab, netlist).
//!
//! This is the COMPILING SKELETON: every v1 method has a real signature and
//! returns a structured [`ApiError`] (`unimplemented` where bodies are pending);
//! there are no `todo!()`/panics. The bindings-implementation agent fills the
//! bodies against the entry points documented per module.

pub mod board_api;
pub mod engines;
pub mod error;
pub mod registry;
pub mod sch_api;
pub mod session;
pub mod types;
pub mod vfs;
/// M3 canvas viewer: board → View → PCB_PAINTER → RasterGal, with pan/zoom/fit
/// viewport math and a scenario one-shot that is byte-identical to native
/// `pcbui render` (see module docs).
pub mod view;

/// The wasm32-only worker seam (VFS mount + write-behind free functions, global
/// `Session`). On native this module is absent (the seam needs `web-sys`).
#[cfg(target_arch = "wasm32")]
pub mod wasm_seam;

pub use error::{ApiError, ApiErrorKind, ApiResult};
pub use registry::{CommitId, DocHandle, Registry};
pub use session::Session;
pub use vfs::SessionVfs;

/// Install the panic hook so any *unexpected* internal panic surfaces in
/// `console.error` with a backtrace instead of an opaque wasm trap. This is a
/// diagnostic aid only — panics are never part of the API contract (errors are
/// structured [`ApiError`] objects). Idempotent; safe to call once at worker
/// startup.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn init() {
    console_error_panic_hook::set_once();
}
