//! Opaque-handle document registry (the handle model, `docs/wasm-api-design.md`
//! §1-2).
//!
//! Documents (boards, schematics) live in per-session registry slots and are
//! addressed by an opaque `u32` handle minted by a monotonic counter. Ids are
//! never reused within a session, so a stale handle from JS cannot alias a
//! fresh document — it just misses with a structured [`ApiError::BadHandle`].
//!
//! A slot owns the EDA model AND its lazily-built, lifetime-bound derivatives
//! (connectivity, prepared-DRC snapshot for boards; the connection graph for
//! schematics) so those borrows never cross the FFI boundary.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use kicad_pcb::board::Board;
use kicad_sch_conn::Schematic;

use crate::error::{ApiError, ApiResult};

/// Opaque document handle as seen by JS (a plain number). A newtype on the Rust
/// side for type-safety; serializes transparently as `u32`.
pub type DocHandle = u32;

/// Opaque commit handle (second namespace; commit bodies deferred for v1).
pub type CommitId = u32;

/// A board document and its lazily-built derivatives.
///
/// Derivatives borrow the board, so they are co-located here and rebuilt on
/// demand. The skeleton stores only the board; agent 4 adds the lazy
/// connectivity / DRC-prep caches (e.g. `Option<ConnectivityData>`), kept in
/// sync with mutations.
pub struct BoardDoc {
    pub board: Board,
    /// VFS-relative path this board was opened from (for save-in-place and
    /// `DocInfo`). Empty for parse-from-string documents.
    pub path: String,
}

/// A schematic document (hierarchical) and its derivatives.
///
/// The `kicad-sch-conn` `Schematic` owns all screens; the `ConnectionGraph<'a>`
/// borrows it and is therefore built on demand inside method bodies (it cannot
/// be stored beside its owner without a self-referential struct). Agent 4 may
/// introduce an `ouroboros`/`yoke` wrapper if caching the graph proves hot.
pub struct SchDoc {
    pub schematic: Schematic,
    /// VFS-relative root path (the top sheet).
    pub root_path: String,
}

/// One registry slot, discriminated by document type.
///
/// `BoardDoc` (which owns a whole `Board`) dwarfs `SchDoc`, so it is boxed to
/// keep the enum small and the `HashMap` entries cheap to move.
pub enum DocSlot {
    Board(Box<BoardDoc>),
    Schematic(Box<SchDoc>),
}

impl DocSlot {
    fn type_name(&self) -> &'static str {
        match self {
            DocSlot::Board(_) => "board",
            DocSlot::Schematic(_) => "schematic",
        }
    }
}

/// Per-session handle registry. Single-threaded (one worker = one session, see
/// design A3); interior mutability lets the `Session` expose `&self` methods.
#[derive(Default)]
pub struct Registry {
    /// Monotonic id source; 0 is reserved as the "null" handle and never minted.
    next: Cell<u32>,
    slots: RefCell<HashMap<DocHandle, DocSlot>>,
}

impl Registry {
    pub fn new() -> Self {
        Self { next: Cell::new(1), slots: RefCell::new(HashMap::new()) }
    }

    /// Insert a slot and return its freshly-minted handle.
    pub fn insert(&self, slot: DocSlot) -> DocHandle {
        let mut id = self.next.get();
        if id == 0 {
            id = 1; // never hand out the reserved null handle
        }
        self.next.set(id.wrapping_add(1).max(1));
        self.slots.borrow_mut().insert(id, slot);
        id
    }

    /// Number of open documents.
    pub fn len(&self) -> usize {
        self.slots.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.borrow().is_empty()
    }

    /// True if the handle refers to a live slot.
    pub fn contains(&self, handle: DocHandle) -> bool {
        self.slots.borrow().contains_key(&handle)
    }

    /// Close a document, returning whether it existed.
    pub fn remove(&self, handle: DocHandle) -> bool {
        self.slots.borrow_mut().remove(&handle).is_some()
    }

    /// Enumerate `(handle, type_name, path)` for every open document.
    pub fn list(&self) -> Vec<(DocHandle, &'static str, String)> {
        self.slots
            .borrow()
            .iter()
            .map(|(&h, slot)| {
                let path = match slot {
                    DocSlot::Board(b) => b.path.clone(),
                    DocSlot::Schematic(s) => s.root_path.clone(),
                };
                (h, slot.type_name(), path)
            })
            .collect()
    }

    /// Borrow a board slot and run `f`. Returns a structured error if the
    /// handle is missing or refers to a non-board document.
    pub fn with_board<R>(&self, handle: DocHandle, f: impl FnOnce(&BoardDoc) -> ApiResult<R>) -> ApiResult<R> {
        let slots = self.slots.borrow();
        match slots.get(&handle) {
            Some(DocSlot::Board(b)) => f(b),
            Some(_) => Err(ApiError::wrong_doc_type("board")),
            None => Err(ApiError::bad_handle(handle)),
        }
    }

    /// Mutably borrow a board slot and run `f`.
    pub fn with_board_mut<R>(
        &self,
        handle: DocHandle,
        f: impl FnOnce(&mut BoardDoc) -> ApiResult<R>,
    ) -> ApiResult<R> {
        let mut slots = self.slots.borrow_mut();
        match slots.get_mut(&handle) {
            Some(DocSlot::Board(b)) => f(b),
            Some(_) => Err(ApiError::wrong_doc_type("board")),
            None => Err(ApiError::bad_handle(handle)),
        }
    }

    /// Borrow a schematic slot and run `f`.
    pub fn with_sch<R>(&self, handle: DocHandle, f: impl FnOnce(&SchDoc) -> ApiResult<R>) -> ApiResult<R> {
        let slots = self.slots.borrow();
        match slots.get(&handle) {
            Some(DocSlot::Schematic(s)) => f(s),
            Some(_) => Err(ApiError::wrong_doc_type("schematic")),
            None => Err(ApiError::bad_handle(handle)),
        }
    }

    /// Mutably borrow a schematic slot and run `f`.
    pub fn with_sch_mut<R>(
        &self,
        handle: DocHandle,
        f: impl FnOnce(&mut SchDoc) -> ApiResult<R>,
    ) -> ApiResult<R> {
        let mut slots = self.slots.borrow_mut();
        match slots.get_mut(&handle) {
            Some(DocSlot::Schematic(s)) => f(s),
            Some(_) => Err(ApiError::wrong_doc_type("schematic")),
            None => Err(ApiError::bad_handle(handle)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ApiErrorKind;

    fn empty_board_slot(path: &str) -> DocSlot {
        DocSlot::Board(Box::new(BoardDoc { board: Board::default(), path: path.to_string() }))
    }

    #[test]
    fn mints_monotonic_nonzero_handles() {
        let reg = Registry::new();
        let h1 = reg.insert(empty_board_slot("a.kicad_pcb"));
        let h2 = reg.insert(empty_board_slot("b.kicad_pcb"));
        assert_ne!(h1, 0, "null handle 0 must never be minted");
        assert_ne!(h2, 0);
        assert_ne!(h1, h2, "handles are unique");
        assert!(h2 > h1, "handles are monotonic");
        assert_eq!(reg.len(), 2);
    }

    #[test]
    fn ids_are_not_reused_after_close() {
        let reg = Registry::new();
        let h1 = reg.insert(empty_board_slot("a.kicad_pcb"));
        assert!(reg.remove(h1));
        let h2 = reg.insert(empty_board_slot("b.kicad_pcb"));
        assert_ne!(h1, h2, "a closed handle's id is never reused");
        assert!(!reg.contains(h1), "stale handle no longer resolves");
        assert!(reg.contains(h2));
    }

    #[test]
    fn remove_reports_existence() {
        let reg = Registry::new();
        let h = reg.insert(empty_board_slot("a.kicad_pcb"));
        assert!(reg.remove(h));
        assert!(!reg.remove(h), "double-close returns false");
    }

    #[test]
    fn with_board_resolves_and_typechecks() {
        let reg = Registry::new();
        let h = reg.insert(empty_board_slot("board.kicad_pcb"));
        let path = reg.with_board(h, |b| Ok(b.path.clone())).unwrap();
        assert_eq!(path, "board.kicad_pcb");
    }

    #[test]
    fn bad_handle_is_structured_error() {
        let reg = Registry::new();
        let err = reg.with_board(999, |_| Ok(())).unwrap_err();
        assert_eq!(err.kind, ApiErrorKind::BadHandle);
    }

    #[test]
    fn wrong_doc_type_is_structured_error() {
        let reg = Registry::new();
        let h = reg.insert(empty_board_slot("board.kicad_pcb"));
        // Asking for a schematic on a board handle is a typed error, not a panic.
        let err = reg.with_sch(h, |_| Ok(())).unwrap_err();
        assert_eq!(err.kind, ApiErrorKind::WrongDocType);
    }

    #[test]
    fn list_enumerates_open_docs() {
        let reg = Registry::new();
        let h1 = reg.insert(empty_board_slot("a.kicad_pcb"));
        let _h2 = reg.insert(empty_board_slot("b.kicad_pcb"));
        let listed = reg.list();
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().any(|(h, ty, p)| *h == h1 && *ty == "board" && p == "a.kicad_pcb"));
    }

    #[test]
    fn with_board_mut_allows_mutation() {
        let reg = Registry::new();
        let h = reg.insert(empty_board_slot("x.kicad_pcb"));
        reg.with_board_mut(h, |b| {
            b.path = "renamed.kicad_pcb".to_string();
            Ok(())
        })
        .unwrap();
        let path = reg.with_board(h, |b| Ok(b.path.clone())).unwrap();
        assert_eq!(path, "renamed.kicad_pcb");
    }
}
