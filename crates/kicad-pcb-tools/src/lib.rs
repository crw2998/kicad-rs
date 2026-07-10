//! `kicad-pcb-tools`: a Rust port of pcbnew's editing tool layer
//! (`pcbnew/tools/*`) plus `BOARD_COMMIT` (`pcbnew/board_commit.cpp`), built on
//! the `kicad-tool` framework core and the `kicad-pcb` data model.
//!
//! C++ sources of truth (paths relative to `/root/workspace/kicad`):
//! - `pcbnew/board_commit.{h,cpp}` + `common/picked_items_list` -> [`commit`]
//!   ([`BoardCommit`] implements [`kicad_tool::CommitHost`]) and [`undo`].
//! - `pcbnew/tools/edit_tool.cpp` (Rotate/Flip/Mirror/Swap/Duplicate/Remove),
//!   `pcbnew/tools/align_distribute_tool.cpp`,
//!   `pcbnew/tools/zone_filler_tool.cpp`,
//!   `pcbnew/tools/board_editor_control.cpp` (lock/unlock) -> [`ops`].
//! - Geometry (`FOOTPRINT::Rotate/Flip`, `PCB_TRACK::Mirror`, …) -> [`geom`].
//! - `pcbnew/tools/pcb_actions.cpp` action names/hotkeys -> [`actions`].
//!
//! The single-model, headless-first design (no view, no GUI): a mutation runs
//! against an [`EditorState`] shared as `Rc<RefCell<_>>`; tools registered on a
//! `kicad_tool::ToolManager` dispatch `RunAction(name)` to the ported operation.
//! See COVERAGE.md for the class map + deliberate deviations.

#![forbid(unsafe_code)]

pub mod actions;
pub mod bbox;
pub mod commit;
pub mod create;
pub mod geom;
pub mod item;
pub mod ops;
pub mod registry;
pub mod selection;
pub mod session;
pub mod undo;

pub use commit::{BoardCommit, PushFlags};
pub use item::{item_kind_of_kiid, BoardItemValue, ItemHandle, ItemKind};
pub use session::EditorSession;
pub use undo::{EditorState, UndoStep};
