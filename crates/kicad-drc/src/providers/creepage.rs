//! Stub of `drc_test_provider_creepage.cpp` (`DRCE_CREEPAGE`).
//!
//! The C++ creepage checker builds a *creepage graph* over the board outline
//! (`drc_creepage_utils.cpp/.h`, ~2700 lines): board-edge segments and item
//! shapes become graph nodes, connected by candidate creepage paths around
//! outline features (arcs, corners, slots), and a shortest-path search yields
//! the creepage distance between conductors, which is then compared against
//! `CREEPAGE_CONSTRAINT` rules.
//!
//! Porting it requires the full outline-chaining + visibility-graph machinery
//! (`BOARD::GetBoardPolygonOutlines`, `CU_SHAPE_*` wrappers, bezier handling),
//! none of which exists in the Rust model yet — a faithful port is roughly the
//! size of the rest of this provider group combined (sizing note: ~465 lines
//! provider + ~2700 lines utils + outline assembly). Since no production
//! corpus board ships creepage rules and `kicad-cli` 9.0.2 only runs the check
//! when a `creepage` constraint exists, this provider is a documented no-op:
//! it reports nothing and never fails.
//!
//! See COVERAGE.md ("Providers: clearance group") for the deferral entry.

use std::cell::RefCell;
use std::rc::Rc;

use crate::board_adapter::{BoardSnapshot, RunState};
use crate::test_provider::{DrcTestContext, DrcTestProvider};

/// Stub `DRC_TEST_PROVIDER_CREEPAGE`: reports nothing.
pub struct CreepageProvider {
    #[allow(dead_code)]
    snap: Rc<BoardSnapshot>,
    #[allow(dead_code)]
    state: Rc<RefCell<RunState>>,
}

impl CreepageProvider {
    pub fn new(snap: Rc<BoardSnapshot>, state: Rc<RefCell<RunState>>) -> Self {
        CreepageProvider { snap, state }
    }
}

impl DrcTestProvider for CreepageProvider {
    fn name(&self) -> &str {
        "creepage"
    }

    fn run(&self, _ctx: &mut DrcTestContext) -> bool {
        // Deferred: see module docs. Returning true continues with other
        // tests, matching a C++ provider with no applicable constraints.
        true
    }
}
