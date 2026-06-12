//! End-to-end binary tests for the wired `pcb export *` commands, comparing
//! `kicad-cli-rs` output against the system `kicad-cli` 9.0.2 oracle.
//!
//! These tests prove the *arg translation + file naming + stdout/exit codes*.
//! Content parity for the underlying Gerber/drill/pos bytes is already proven
//! byte-exact (modulo documented normalizations) by the `kicad-pcb-plot` and
//! `kicad-fab` oracle suites; here we assert byte-exact on the *format-stable*
//! files (e.g. Edge.Cuts Gerber, the Excellon drill) and the exact produced
//! file set on the rest.
//!
//! Each test SKIPS cleanly (passes) when the corpus board or `kicad-cli` are
//! unavailable.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use kicad_cli_rs::run;

const KICAD: &str = "/root/workspace/kicad";

fn board(rel: &str) -> Option<String> {
    let p = format!("{KICAD}/{rel}");
    Path::new(&p).is_file().then_some(p)
}

fn have_oracle() -> bool {
    Command::new("kicad-cli")
        .arg("version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("kcli_rs_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run_oracle(args: &[&str]) -> bool {
    Command::new("kicad-cli")
        .args(args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn file_set(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// Normalize a Gerber file's volatile lines (date / version stamps).
fn norm_gerber(s: &str) -> String {
    s.lines()
        .map(|l| {
            if l.contains("%TF.CreationDate") {
                "CD".to_owned()
            } else if l.contains("TF.GenerationSoftware") {
                "GS".to_owned()
            } else if l.contains("G04 Created by KiCad") {
                "CREATED".to_owned()
            } else {
                l.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn norm_drill(s: &str) -> String {
    s.lines()
        .map(|l| {
            if l.contains("DRILL file")
                || l.contains("TF.CreationDate")
                || l.contains("date")
                || l.contains("TF.GenerationSoftware")
            {
                // Volatile date / build-version stamps (kicad-fab whitelist #1,
                // e.g. `9.0.2` vs `9.0.2+dfsg-1`).
                "VOLATILE".to_owned()
            } else {
                l.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const BOARDS: &[&str] = &[
    "qa/data/pcbnew/issue12609.kicad_pcb",
    "qa/data/pcbnew/issue5093.kicad_pcb",
];

#[test]
fn gerbers_file_set_and_stable_layer_bytes() {
    if !have_oracle() {
        return;
    }
    for rel in BOARDS {
        let Some(b) = board(rel) else { continue };
        let rdir = tmp("rg");
        let odir = tmp("og");

        // Rust (in-process).
        let out = run(&[
            "pcb".into(),
            "export".into(),
            "gerbers".into(),
            "-o".into(),
            format!("{}/", rdir.display()),
            b.clone(),
        ]);
        assert_eq!(out.code, 0, "{rel}: rust gerbers exit");
        assert!(out.stderr.is_empty(), "{rel}: stderr `{}`", out.stderr);

        // Oracle.
        assert!(run_oracle(&[
            "pcb",
            "export",
            "gerbers",
            "-o",
            &format!("{}/", odir.display()),
            &b,
        ]));

        // File set: oracle additionally writes `-job.gbrjob` (documented gap).
        let rs = file_set(&rdir);
        let mut os = file_set(&odir);
        os.retain(|f| !f.ends_with(".gbrjob"));
        assert_eq!(rs, os, "{rel}: gerber file-set mismatch");

        // Byte-exact (normalized) on the format-stable Edge.Cuts gerber.
        let edge: Vec<_> = rs.iter().filter(|f| f.contains("Edge_Cuts")).collect();
        for f in edge {
            let r = std::fs::read_to_string(rdir.join(f)).unwrap();
            let o = std::fs::read_to_string(odir.join(f)).unwrap();
            assert_eq!(
                norm_gerber(&r),
                norm_gerber(&o),
                "{rel}: {f} gerber bytes differ"
            );
        }

        let _ = std::fs::remove_dir_all(&rdir);
        let _ = std::fs::remove_dir_all(&odir);
    }
}

#[test]
fn gerber_single_file_produced() {
    for rel in BOARDS {
        let Some(b) = board(rel) else { continue };
        let dir = tmp("gs");
        let out_file = dir.join("single.gbr");
        let out = run(&[
            "pcb".into(),
            "export".into(),
            "gerber".into(),
            "-l".into(),
            "F.Cu,Edge.Cuts".into(),
            "-o".into(),
            out_file.to_string_lossy().into_owned(),
            b.clone(),
        ]);
        assert_eq!(out.code, 0, "{rel}: gerber single exit; {}", out.stderr);
        assert!(out.stdout.contains("Plotted to '"), "{rel}: gerber stdout");
        assert!(out_file.is_file() && std::fs::metadata(&out_file).unwrap().len() > 0);
        // Gerber format marker.
        assert!(std::fs::read_to_string(&out_file).unwrap().contains("%FS"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn drill_excellon_byte_exact() {
    if !have_oracle() {
        return;
    }
    for rel in BOARDS {
        let Some(b) = board(rel) else { continue };
        let rdir = tmp("rd");
        let odir = tmp("od");

        let out = run(&[
            "pcb".into(),
            "export".into(),
            "drill".into(),
            "-o".into(),
            format!("{}/", rdir.display()),
            b.clone(),
        ]);
        assert_eq!(out.code, 0, "{rel}: rust drill exit");
        // stdout: `Created file '...'` + `Done.`
        assert!(out.stdout.contains("Created file '"), "{rel}: drill stdout");
        assert!(out.stdout.trim_end().ends_with("Done."), "{rel}: drill Done.");

        assert!(run_oracle(&[
            "pcb",
            "export",
            "drill",
            "-o",
            &format!("{}/", odir.display()),
            &b,
        ]));

        let rs = file_set(&rdir);
        // Oracle may write an extra empty NPTH file; the merged .drl is the key.
        for f in &rs {
            if !f.ends_with(".drl") {
                continue;
            }
            let r = std::fs::read_to_string(rdir.join(f)).unwrap();
            let o_path = odir.join(f);
            if !o_path.is_file() {
                continue;
            }
            let o = std::fs::read_to_string(o_path).unwrap();
            assert_eq!(norm_drill(&r), norm_drill(&o), "{rel}: {f} drill bytes");
        }

        let _ = std::fs::remove_dir_all(&rdir);
        let _ = std::fs::remove_dir_all(&odir);
    }
}

#[test]
fn pos_ascii_byte_exact() {
    if !have_oracle() {
        return;
    }
    for rel in BOARDS {
        let Some(b) = board(rel) else { continue };
        let rfile = tmp("rp").join("out.pos");
        let ofile = tmp("op").join("out.pos");

        let out = run(&[
            "pcb".into(),
            "export".into(),
            "pos".into(),
            "-o".into(),
            rfile.to_string_lossy().into_owned(),
            b.clone(),
        ]);
        assert_eq!(out.code, 0, "{rel}: rust pos exit");
        assert!(
            out.stdout.contains("Wrote position data to '"),
            "{rel}: pos stdout `{}`",
            out.stdout
        );

        assert!(run_oracle(&[
            "pcb",
            "export",
            "pos",
            "-o",
            ofile.to_str().unwrap(),
            &b,
        ]));

        let posn = |s: &str| {
            s.lines()
                .filter(|l| !l.contains("created on") && !l.contains("Printed by"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let r = std::fs::read_to_string(&rfile).unwrap();
        let o = std::fs::read_to_string(&ofile).unwrap();
        assert_eq!(posn(&r), posn(&o), "{rel}: pos bytes differ");

        let _ = std::fs::remove_dir_all(rfile.parent().unwrap());
        let _ = std::fs::remove_dir_all(ofile.parent().unwrap());
    }
}

#[test]
fn pcb_svg_single_and_pdf_produced() {
    for rel in BOARDS {
        let Some(b) = board(rel) else { continue };
        // SVG single-mode to an explicit file.
        let dir = tmp("psvg");
        let svg = dir.join("out.svg");
        let out = run(&[
            "pcb".into(),
            "export".into(),
            "svg".into(),
            "--exclude-drawing-sheet".into(),
            "--mode-single".into(),
            "-l".into(),
            "F.Cu".into(),
            "-o".into(),
            svg.to_string_lossy().into_owned(),
            b.clone(),
        ]);
        assert_eq!(out.code, 0, "{rel}: svg exit; {}", out.stderr);
        assert!(svg.is_file() && std::fs::metadata(&svg).unwrap().len() > 0);
        assert!(std::fs::read_to_string(&svg).unwrap().contains("<svg"));

        // PDF single-mode.
        let pdf = dir.join("out.pdf");
        let out = run(&[
            "pcb".into(),
            "export".into(),
            "pdf".into(),
            "-l".into(),
            "F.Cu".into(),
            "-o".into(),
            pdf.to_string_lossy().into_owned(),
            b.clone(),
        ]);
        assert_eq!(out.code, 0, "{rel}: pdf exit; {}", out.stderr);
        assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn arg_validation_and_missing_file() {
    // Missing board file.
    let out = run(&[
        "pcb".into(),
        "export".into(),
        "gerbers".into(),
        "/no/such/board.kicad_pcb".into(),
    ]);
    assert_eq!(out.code, 3);
    assert_eq!(out.stderr, "Board file does not exist or is not accessible\n");

    // Invalid drill format.
    let out = run(&[
        "pcb".into(),
        "export".into(),
        "drill".into(),
        "--format".into(),
        "bogus".into(),
        "/tmp/x.kicad_pcb".into(),
    ]);
    assert_eq!(out.code, 1);
    assert_eq!(out.stderr, "Invalid drill format\n");

    // Invalid pos format (pos checks file existence first, then format).
    if let Some(b) = board(BOARDS[0]) {
        let out = run(&[
            "pcb".into(),
            "export".into(),
            "pos".into(),
            "--format".into(),
            "bogus".into(),
            b,
        ]);
        assert_eq!(out.code, 1);
        assert_eq!(out.stderr, "Invalid format\n");
    }

    // Invalid gerber precision (needs an existing board: the C++ `populateJob`
    // checks file existence first, then precision).
    if let Some(b) = board(BOARDS[0]) {
        let out = run(&[
            "pcb".into(),
            "export".into(),
            "gerbers".into(),
            "--precision".into(),
            "7".into(),
            b,
        ]);
        assert_eq!(out.code, 1);
        assert_eq!(
            out.stderr,
            "Gerber coordinate precision should be either 5 or 6\n"
        );
    }
}
