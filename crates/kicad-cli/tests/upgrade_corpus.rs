//! Functional tests for `sym upgrade` / `fp upgrade` over the real KiCad
//! corpus (`kicad/qa/data`). Mirrors `qa/tests/cli/test_sym.py` and
//! `test_fp.py`. We assert the CLI's behaviour (exit codes, messages, file
//! production, symbol/footprint counts and round-trip stability), since our
//! writers emit master format (byte parity with the 9.0.2 oracle would fail on
//! the whitelisted format-version fields — see COVERAGE.md).

use std::path::{Path, PathBuf};

use kicad_cli_rs::run;

fn corpus(rel: &str) -> PathBuf {
    PathBuf::from("/root/workspace/kicad/qa/data").join(rel)
}

fn cli(args: &[&str]) -> (String, String, i32) {
    let v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let out = run(&v);
    (out.stdout, out.stderr, out.code)
}

fn tmp(name: &str) -> PathBuf {
    let mut d = std::env::temp_dir();
    d.push(format!("kicadclirs_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn count_symbols(path: &Path) -> usize {
    let data = std::fs::read_to_string(path).unwrap();
    data.lines().filter(|l| l.trim_start().starts_with("(symbol \"")
        && l.starts_with('\t')
        && !l.starts_with("\t\t"))
        .count()
}

#[test]
fn sym_upgrade_packed_to_packed() {
    let input = corpus("cli/sym_lib_test/Amplifier_Video.v9.kicad_sym");
    if !input.exists() {
        eprintln!("corpus missing, skipping");
        return;
    }
    let dir = tmp("sympacked");
    let out = dir.join("out.kicad_sym");

    let (stdout, stderr, code) =
        cli(&["sym", "upgrade", "--force", input.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert_eq!(stdout, "Saving symbol library in updated format\n");
    assert!(out.is_file());
    assert_eq!(count_symbols(&out), 3);
}

#[test]
fn sym_upgrade_unpack_then_repack_roundtrip() {
    // test_sym.py::test_sym_upgrade_lib_pack_roundtrip (master semantics).
    let input = corpus("cli/sym_lib_test/Amplifier_Video.v9.kicad_sym");
    if !input.exists() {
        return;
    }
    let dir = tmp("symroundtrip");

    // Unpack to a directory.
    let unpacked = dir.join("unpacked.kicad_symdir");
    let unpacked_arg = format!("{}/", unpacked.display());
    let (_o, e, code) =
        cli(&["sym", "upgrade", "--force", input.to_str().unwrap(), "-o", &unpacked_arg]);
    assert_eq!(code, 0, "unpack stderr={e}");
    assert!(unpacked.is_dir());
    let files: Vec<_> = std::fs::read_dir(&unpacked)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|x| x == "kicad_sym").unwrap_or(false))
        .collect();
    assert_eq!(files.len(), 3, "expected one file per symbol");

    // Repack the directory to a packed file.
    let repacked = dir.join("repacked.kicad_sym");
    let (_o2, e2, code2) =
        cli(&["sym", "upgrade", "--force", unpacked.to_str().unwrap(), "-o", repacked.to_str().unwrap()]);
    assert_eq!(code2, 0, "repack stderr={e2}");
    assert_eq!(count_symbols(&repacked), 3);

    // Upgrading the original directly to packed must equal the repacked file.
    let direct = dir.join("direct.kicad_sym");
    cli(&["sym", "upgrade", "--force", input.to_str().unwrap(), "-o", direct.to_str().unwrap()]);
    assert_eq!(
        std::fs::read_to_string(&repacked).unwrap(),
        std::fs::read_to_string(&direct).unwrap(),
        "packed-to-packed must equal dir-to-packed"
    );
}

#[test]
fn sym_upgrade_missing_input_exit_3() {
    let (_o, err, code) = cli(&["sym", "upgrade", "/nonexistent.kicad_sym", "-o", "/tmp/x.kicad_sym"]);
    assert_eq!(code, 3);
    assert_eq!(err, "Symbol library does not exist or is not accessible\n");
}

#[test]
fn sym_upgrade_output_conflict_exit_4() {
    let input = corpus("cli/sym_lib_test/Amplifier_Video.v9.kicad_sym");
    if !input.exists() {
        return;
    }
    let dir = tmp("symconflict");
    let out = dir.join("out.kicad_sym");
    std::fs::write(&out, "existing").unwrap();
    let (_o, err, code) =
        cli(&["sym", "upgrade", "--force", input.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 4);
    assert_eq!(err, "Output path must not conflict with existing path\n");
}

#[test]
fn fp_upgrade_force_writes_kicad_mods() {
    // test_fp.py analogue.
    let input = corpus("cli/fp_lib_test/Audio_Module.v9.pretty");
    if !input.exists() {
        return;
    }
    let dir = tmp("fpupgrade");
    let out = dir.join("out");
    let (_o, err, code) =
        cli(&["fp", "upgrade", "--force", input.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert_eq!(code, 0, "stderr={err}");
    let mods: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|x| x == "kicad_mod").unwrap_or(false))
        .collect();
    assert_eq!(mods.len(), 2);
}

#[test]
fn fp_upgrade_missing_dir_unable_to_convert() {
    let (_o, err, code) = cli(&["fp", "upgrade", "/nonexistent.pretty", "-o", "/tmp/zzz_fp"]);
    assert_eq!(code, 2);
    assert_eq!(err, "Unable to convert library\n");
}
