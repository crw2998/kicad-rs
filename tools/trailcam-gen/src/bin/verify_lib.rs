//! Verify the kicad-sch symbol-library READER against the real KiCad symbol
//! libraries installed on this machine (`/usr/share/kicad/symbols`, the set
//! shipped with kicad-cli 9.0.2). Parses every `.kicad_sym`, reports
//! pass/fail + symbol counts, and dumps a couple of real pinouts through our
//! model to prove the parse is faithful.

use kicad_sch::{load_symbol_lib, LibSymbolDrawing};
use std::fs;

const DIR: &str = "/usr/share/kicad/symbols";

fn pins_of(lib_bytes: &[u8], src: &str, sym: &str) -> Vec<(String, String)> {
    let lib = load_symbol_lib(lib_bytes, src.to_string()).unwrap();
    let s = lib
        .file
        .symbol(sym)
        .unwrap_or_else(|| panic!("{sym} not found in {src}"));
    let mut pins: Vec<(String, String)> = s
        .drawings
        .iter()
        .filter_map(|d| match d {
            LibSymbolDrawing::Pin(p) => Some((p.number.clone(), p.name.clone())),
            _ => None,
        })
        .collect();
    pins.sort_by_key(|(n, _)| n.parse::<u32>().unwrap_or(0));
    pins
}

fn main() {
    let mut paths: Vec<_> = fs::read_dir(DIR)
        .expect("kicad symbols dir")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "kicad_sym").unwrap_or(false))
        .collect();
    paths.sort();

    let (mut ok, mut failed, mut syms, mut warns) = (0u32, 0u32, 0usize, 0usize);
    for p in &paths {
        let bytes = fs::read(p).unwrap();
        match load_symbol_lib(&bytes, p.to_string_lossy().to_string()) {
            Ok(l) => {
                ok += 1;
                syms += l.file.symbols.len();
                warns += l.warnings.len();
            }
            Err(e) => {
                failed += 1;
                eprintln!("FAIL {}: {e}", p.display());
            }
        }
    }
    println!(
        "READER vs installed KiCad libs: {ok} libraries OK, {failed} failed; \
         {syms} symbols parsed; {warns} per-symbol parse warnings"
    );

    // Prove a faithful read of two real, non-trivial symbols.
    let rf = fs::read(format!("{DIR}/RF_Module.kicad_sym")).unwrap();
    let esp = pins_of(&rf, "RF_Module", "ESP32-WROOM-32");
    println!("\nreal RF_Module:ESP32-WROOM-32 — {} pins:", esp.len());
    for (n, name) in &esp {
        println!("  {n:>3}  {name}");
    }

    let reg = fs::read(format!("{DIR}/Regulator_Linear.kicad_sym")).unwrap();
    let ldo = pins_of(&reg, "Regulator_Linear", "AMS1117-3.3");
    println!("\nreal Regulator_Linear:AMS1117-3.3 — {} pins:", ldo.len());
    for (n, name) in &ldo {
        println!("  {n:>3}  {name}");
    }
}
