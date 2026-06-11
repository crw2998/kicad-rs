//! Port (documented stub) of
//! `pcbnew/drc/drc_test_provider_library_parity.cpp`.
//!
//! Emits `DRCE_LIB_FOOTPRINT_ISSUES` and `DRCE_LIB_FOOTPRINT_MISMATCH`.
//!
//! ## Why this is a stub
//! Every sub-check of the C++ provider requires the **footprint library table**
//! infrastructure (`FP_LIB_TABLE` / `FOOTPRINT_LIBRARY_ADAPTER`), which the Rust
//! port does not have:
//!
//! * It loads the project library table
//!   (`PROJECT_PCB::FootprintLibAdapter(project)`), and for each board footprint
//!   resolves its `LIB_ID` against that table:
//!     - `adapter->GetRow(libName)` missing → `DRCE_LIB_FOOTPRINT_ISSUES`;
//!     - `!adapter->HasLibrary(libName, true)` (disabled) → issue;
//!     - `!adapter->IsLibraryLoaded(libName)` (file not found) → issue;
//!     - `adapter->LoadFootprint(libName, fpName, true)` to get the library
//!       footprint, then
//!       `footprint->FootprintNeedsUpdate(libFootprint, COMPARE_FLAGS::DRC)`
//!       → `DRCE_LIB_FOOTPRINT_MISMATCH`.
//! * There is **no sub-check** that runs without the library table: even the
//!   board-footprint comparisons are *against the library copy*, so there is no
//!   self-consistency-only path to port.
//!
//! Missing Rust infrastructure: `FP_LIB_TABLE` parsing (`fp-lib-table` files),
//! a library footprint loader, a `PROJECT` library-adapter, and the deep
//! `FootprintNeedsUpdate` footprint comparator (pads/zones/shapes/barcodes/
//! stackup). None exist in the wave-1/2 crates. The provider is a no-op stub;
//! see COVERAGE.md for the full deferral note.

use crate::test_provider::{DrcTestContext, DrcTestProvider};

/// `DRC_TEST_PROVIDER_LIBRARY_PARITY` (documented stub).
#[derive(Default)]
pub struct LibraryParityProvider;

impl LibraryParityProvider {
    pub fn new() -> Self {
        LibraryParityProvider
    }
}

impl DrcTestProvider for LibraryParityProvider {
    fn name(&self) -> &str {
        "library_parity"
    }

    fn run(&self, _ctx: &mut DrcTestContext) -> bool {
        // No-op: requires the footprint library table (see module docs /
        // COVERAGE.md). The C++ also early-returns true when no project is
        // loaded ("No project loaded, skipping library parity tests.").
        true
    }
}
