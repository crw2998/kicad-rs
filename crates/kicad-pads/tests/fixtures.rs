//! Integration tests that import the real PADS fixtures from the KiCad QA data
//! set and verify the importer produces a valid, serializable board.
//!
//! These mirror the active `qa/tests/cli/test_pcb_import.py::TestPcbImportPads`
//! contract (import the fixture, produce a `(kicad_pcb` file, and a report with
//! footprint/track/via/zone statistics). The CLI 9.0.2 oracle does not expose
//! `pcb import`, so the oracle here is: the import succeeds, the board
//! round-trips through the writer to a `(kicad_pcb ...)` document, and the
//! statistics are non-trivial (see COVERAGE.md for the per-fixture oracle).

use std::path::{Path, PathBuf};

use kicad_pads::import_pads;

fn qa_pads_dir() -> Option<PathBuf> {
    let p = Path::new("/root/workspace/kicad/qa/data/pcbnew/plugins/pads");
    p.is_dir().then(|| p.to_path_buf())
}

#[test]
fn import_claysight_mk1() {
    let Some(dir) = qa_pads_dir() else {
        eprintln!("QA PADS data not present; skipping");
        return;
    };

    let path = dir.join("ClaySight_MK1").join("ClaySight_MK1.asc");
    if !path.is_file() {
        eprintln!("ClaySight_MK1.asc not present; skipping");
        return;
    }

    let imported = import_pads(&path).expect("ClaySight_MK1 should import");

    // The active pytest only requires footprints/tracks/vias/zones keys exist;
    // for this real board the importer finds parts, nets and routed tracks.
    assert!(imported.statistics.footprints > 0, "expected footprints");
    assert!(imported.statistics.nets > 0, "expected nets");
    assert!(imported.statistics.tracks > 0, "expected tracks");

    // Board must round-trip through the kicad-pcb writer to a valid document.
    let doc = kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string(&imported.board);
    assert!(doc.starts_with("(kicad_pcb"), "writer must emit a kicad_pcb doc");

    eprintln!(
        "ClaySight_MK1: footprints={} tracks={} vias={} zones={} nets={}",
        imported.statistics.footprints,
        imported.statistics.tracks,
        imported.statistics.vias,
        imported.statistics.zones,
        imported.statistics.nets
    );
}

/// Every `*.asc` PADS PowerPCB fixture (and the per-design `.asc` files in
/// sub-directories) must import without panicking and produce a serializable
/// board. This is the broadest available oracle: parser robustness over the
/// real corpus.
#[test]
fn import_all_pads_fixtures_robustly() {
    let Some(dir) = qa_pads_dir() else {
        eprintln!("QA PADS data not present; skipping");
        return;
    };

    let mut checked = 0;
    let mut ok = 0;

    let mut candidates: Vec<PathBuf> = Vec::new();
    collect_asc_files(&dir, &mut candidates);

    for path in candidates {
        // Only consider files whose header marks them PADS PowerPCB.
        let Ok(first) = first_line(&path) else { continue };
        if kicad_pads::pads_common::detect_pads_file_type_from_header(&first)
            != kicad_pads::PadsFileType::PcbAscii
        {
            continue;
        }

        checked += 1;
        match import_pads(&path) {
            Ok(imported) => {
                let doc = kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string(&imported.board);
                assert!(
                    doc.starts_with("(kicad_pcb"),
                    "{} did not serialize",
                    path.display()
                );
                ok += 1;
            }
            Err(e) => panic!("import of {} failed: {e}", path.display()),
        }
    }

    eprintln!("PADS PowerPCB fixtures imported+serialized: {ok}/{checked}");
    assert!(checked > 0, "expected at least one PADS PowerPCB fixture");
    assert_eq!(ok, checked, "all PADS PowerPCB fixtures must import");
}

fn collect_asc_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_asc_files(&p, out);
        } else if p.extension().map(|e| e.eq_ignore_ascii_case("asc")).unwrap_or(false) {
            out.push(p);
        }
    }
}

fn first_line(path: &Path) -> std::io::Result<String> {
    let content = std::fs::read_to_string(path)?;
    Ok(content.lines().next().unwrap_or("").to_string())
}
