//! Error types for the connectivity engine.

use thiserror::Error;

/// Errors that can arise while building or loading connectivity.
#[derive(Debug, Error)]
pub enum ConnectivityError {
    /// Wraps a board-parse error from `kicad_pcb`.
    #[error("failed to parse board: {0}")]
    Parse(String),
}
