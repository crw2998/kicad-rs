//! Small cross-command helpers shared by more than one module.

use std::path::Path;

/// Locate the `kicad-cli-rs` binary the fab/init commands shell out to. [review A5]
///
/// `pcbr` and `kicad-cli-rs` build into the same target dir, so the sibling of
/// the running exe is the reliable hit; otherwise fall back to the conventional
/// debug build path, then a bare `PATH` lookup. This was duplicated verbatim in
/// `fab.rs` and `init.rs` (including the hardcoded debug fallback) — one copy now.
pub(crate) fn kicad_cli() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cand = dir.join("kicad-cli-rs");
            if cand.is_file() {
                return cand.to_string_lossy().into_owned();
            }
        }
    }
    // Fall back to the conventional debug build path, then bare PATH lookup.
    let debug = Path::new("/root/workspace/kicad-rs/target/debug/kicad-cli-rs");
    if debug.is_file() {
        return debug.to_string_lossy().into_owned();
    }
    "kicad-cli-rs".to_string()
}
