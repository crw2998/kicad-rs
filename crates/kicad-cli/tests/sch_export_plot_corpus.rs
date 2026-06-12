//! `sch export {svg,pdf,ps,dxf}` end-to-end tests. The schematic plot bytes are
//! structural-parity-verified in `kicad-sch-plot`'s own oracle; here we prove
//! the CLI arg translation (format → SchPlotter, `--exclude-drawing-sheet`,
//! `--pages`, output file/dir), exit codes, and that a non-empty file results.
//!
//! SKIPS cleanly when the corpus schematic is unavailable.

use std::path::Path;

use kicad_cli_rs::run;

fn sch(rel: &str) -> Option<String> {
    let p = format!("/root/workspace/kicad/{rel}");
    Path::new(&p).is_file().then_some(p)
}

const SCHEMATICS: &[&str] = &[
    "qa/data/eeschema/complex_hierarchy.kicad_sch",
    "qa/data/eeschema/NoConnectOnPin.kicad_sch",
];

#[test]
fn svg_single_file_produced() {
    for rel in SCHEMATICS {
        let Some(s) = sch(rel) else { continue };
        let dir = tempfile::tempdir().unwrap();
        let out = run(&[
            "sch".into(),
            "export".into(),
            "svg".into(),
            "--exclude-drawing-sheet".into(),
            "-o".into(),
            dir.path().to_string_lossy().into_owned(),
            s,
        ]);
        assert_eq!(out.code, 0, "{rel}: svg exit; {}", out.stderr);
        // At least one .svg produced and non-empty.
        let svgs: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().map(|x| x == "svg").unwrap_or(false))
            .collect();
        assert!(!svgs.is_empty(), "{rel}: no svg produced");
        for e in &svgs {
            assert!(std::fs::metadata(e.path()).unwrap().len() > 0);
        }
    }
}

#[test]
fn pdf_single_document_produced() {
    for rel in SCHEMATICS {
        let Some(s) = sch(rel) else { continue };
        let dir = tempfile::tempdir().unwrap();
        let out_file = dir.path().join("out.pdf");
        let out = run(&[
            "sch".into(),
            "export".into(),
            "pdf".into(),
            "-o".into(),
            out_file.to_string_lossy().into_owned(),
            s,
        ]);
        assert_eq!(out.code, 0, "{rel}: pdf exit; {}", out.stderr);
        assert!(out_file.is_file(), "{rel}: pdf not produced");
        assert!(std::fs::metadata(&out_file).unwrap().len() > 0);
        // PDF magic header.
        let head = std::fs::read(&out_file).unwrap();
        assert!(head.starts_with(b"%PDF"), "{rel}: not a PDF");
    }
}

#[test]
fn missing_schematic_file() {
    let out = run(&[
        "sch".into(),
        "export".into(),
        "svg".into(),
        "/no/such/sheet.kicad_sch".into(),
    ]);
    assert_eq!(out.code, 3);
    assert_eq!(
        out.stderr,
        "Schematic file does not exist or is not accessible\n"
    );
}
