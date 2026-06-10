//! Corpus test: every `.kicad_sch` and `.kicad_sym` under the KiCad C++
//! tree's `qa/data` and `demos` directories (and, when present, the
//! system symbol libraries under `/usr/share/kicad/symbols`) must parse.

use std::path::{Path, PathBuf};

use kicad_sch::sch_io_kicad_sexpr_lib_cache::load_symbol_lib;
use kicad_sch::SchIoKicadSexprParser;

fn collect(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, ext, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(path);
        }
    }
}

fn corpus_roots() -> Vec<PathBuf> {
    ["/root/workspace/kicad/qa/data", "/root/workspace/kicad/demos"]
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .collect()
}

#[test]
fn parse_all_kicad_sch() {
    let mut files = Vec::new();
    for root in corpus_roots() {
        collect(&root, "kicad_sch", &mut files);
    }

    if files.is_empty() {
        eprintln!("C++ tree not available; skipping");
        return;
    }

    files.sort();

    let mut failures = Vec::new();

    for path in &files {
        let bytes = std::fs::read(path).unwrap();
        let mut parser = SchIoKicadSexprParser::new(&bytes, path.display().to_string());

        match parser.parse_schematic() {
            Ok(_) => {}
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }

    eprintln!(
        ".kicad_sch corpus: {} parsed, {} failed",
        files.len() - failures.len(),
        failures.len()
    );

    assert!(
        failures.is_empty(),
        "{} of {} .kicad_sch files failed to parse:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}

#[test]
fn parse_all_kicad_sym() {
    let mut files = Vec::new();
    for root in corpus_roots() {
        collect(&root, "kicad_sym", &mut files);
    }

    if files.is_empty() {
        eprintln!("C++ tree not available; skipping");
        return;
    }

    files.sort();

    let mut failures = Vec::new();

    for path in &files {
        let bytes = std::fs::read(path).unwrap();

        match load_symbol_lib(&bytes, path.display().to_string()) {
            Ok(lib) => {
                // The corpus contains no intentionally-broken libraries, so
                // recovered-from warnings count as failures here.
                for warning in &lib.warnings {
                    failures.push(format!("{}: warning: {warning}", path.display()));
                }
            }
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }

    eprintln!(
        ".kicad_sym corpus: {} parsed, {} failed",
        files.len() - failures.len(),
        failures.len()
    );

    assert!(
        failures.is_empty(),
        "{} of {} .kicad_sym files failed to parse:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}

#[test]
fn parse_system_symbol_libraries() {
    let root = Path::new("/usr/share/kicad/symbols");

    if !root.exists() {
        eprintln!("system symbol libraries not installed; skipping");
        return;
    }

    let mut files = Vec::new();
    collect(root, "kicad_sym", &mut files);
    files.sort();

    let mut failures = Vec::new();
    let mut symbol_count = 0usize;

    for path in &files {
        let bytes = std::fs::read(path).unwrap();

        match load_symbol_lib(&bytes, path.display().to_string()) {
            Ok(lib) => {
                symbol_count += lib.file.symbols.len();
                for warning in &lib.warnings {
                    failures.push(format!("{}: warning: {warning}", path.display()));
                }
            }
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }

    eprintln!(
        "system symbol libraries: {} libs parsed ({} symbols), {} failures",
        files.len(),
        symbol_count,
        failures.len()
    );

    assert!(
        failures.is_empty(),
        "{} of {} system .kicad_sym libraries failed to parse:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}
