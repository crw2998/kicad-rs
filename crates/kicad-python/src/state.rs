//! Shared, lockable board ownership for the Python wrappers.
//!
//! A Python `BOARD` owns one [`BoardState`] behind `Arc<Mutex<_>>`. Every
//! child wrapper (footprint, pad, field, zone, design settings, title block)
//! keeps a clone of that `Arc` plus a *stable identity* — never a raw
//! reference or a bare vector index — so a wrapper keeps pointing at the same
//! item after other items are added or removed, and a removed item fails
//! loudly instead of silently aliasing its neighbour.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use kicad_pcb::board::Board;
use kicad_pcb::footprint::Footprint;
use pyo3::exceptions::{PyReferenceError, PyRuntimeError};
use pyo3::PyResult;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Allocate a process-unique item identity.
pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Cached result of `BOARD::BuildConnectivity`.
#[derive(Debug, Clone, Copy)]
pub struct ConnectivitySummary {
    pub unconnected_all: usize,
    pub unconnected_visible: usize,
}

/// The Rust model owned by one Python `BOARD`.
pub struct BoardState {
    pub board: Board,
    /// Identity of `board.footprints[i]` (parallel vector).
    fp_ids: Vec<u64>,
    /// Identity of `board.zones[i]` (parallel vector).
    zone_ids: Vec<u64>,
    /// Parsed `<board>.kicad_pro` loaded next to the board (`LoadBoard`
    /// loads the project too); feeds net classes / rules into zone filling
    /// and project text variables into `ExpandTextVars`.
    pub project_json: Option<serde_json::Value>,
    /// `<board>.kicad_dru` custom rules, when present.
    pub dru_text: Option<String>,
    /// Absolute `.kicad_pro` path (`PROJECT::GetProjectFullName`).
    pub project_file: Option<String>,
    /// Valid only until the next board mutation.
    pub connectivity: Option<ConnectivitySummary>,
}

pub type SharedBoard = Arc<Mutex<BoardState>>;

impl BoardState {
    pub fn new(
        board: Board,
        project_json: Option<serde_json::Value>,
        dru_text: Option<String>,
        project_file: Option<String>,
    ) -> Self {
        let fp_ids = board.footprints.iter().map(|_| next_id()).collect();
        let zone_ids = board.zones.iter().map(|_| next_id()).collect();
        BoardState {
            board,
            fp_ids,
            zone_ids,
            project_json,
            dru_text,
            project_file,
            connectivity: None,
        }
    }

    pub fn shared(self) -> SharedBoard {
        Arc::new(Mutex::new(self))
    }

    pub fn footprint_ids(&self) -> &[u64] {
        &self.fp_ids
    }

    pub fn zone_ids(&self) -> &[u64] {
        &self.zone_ids
    }

    pub fn footprint_index(&self, id: u64) -> Option<usize> {
        self.fp_ids.iter().position(|&x| x == id)
    }

    pub fn zone_index(&self, id: u64) -> Option<usize> {
        self.zone_ids.iter().position(|&x| x == id)
    }

    /// `BOARD::Remove( footprint )`. Returns false if it is not on the board.
    pub fn remove_footprint(&mut self, id: u64) -> bool {
        match self.footprint_index(id) {
            Some(i) => {
                self.board.footprints.remove(i);
                self.fp_ids.remove(i);
                self.mark_modified();
                true
            }
            None => false,
        }
    }

    /// `BOARD::Add( footprint )` — takes a copy of a detached footprint and
    /// returns the identity of the board-owned item.
    pub fn add_footprint(&mut self, fp: Footprint) -> u64 {
        let id = next_id();
        self.board.footprints.push(fp);
        self.fp_ids.push(id);
        self.mark_modified();
        id
    }

    /// Drop derived data that a board mutation makes stale.
    pub fn mark_modified(&mut self) {
        self.connectivity = None;
    }
}

/// Lock a shared board, turning a poisoned mutex (a panic while another
/// thread held the lock) into a Python exception.
pub fn lock(board: &SharedBoard) -> PyResult<MutexGuard<'_, BoardState>> {
    board
        .lock()
        .map_err(|_| PyRuntimeError::new_err("kicad-rs board state is poisoned by an earlier panic"))
}

pub fn lock_plain<T>(m: &Mutex<T>) -> PyResult<MutexGuard<'_, T>> {
    m.lock()
        .map_err(|_| PyRuntimeError::new_err("kicad-rs object state is poisoned by an earlier panic"))
}

/// Error for a wrapper whose board item has been removed.
pub fn deleted(kind: &str) -> pyo3::PyErr {
    PyReferenceError::new_err(format!(
        "this {kind} has been removed from its BOARD; the Python wrapper is no longer valid"
    ))
}
