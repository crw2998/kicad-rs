//! Writer keystone suite over the full corpus (every `.kicad_sch` /
//! `.kicad_sym` under the KiCad tree's `qa/data` and `demos`, plus the
//! system symbol libraries):
//!
//! 1. Model round-trip: `parse(save(parse(F)))` deep-equals `parse(F)`
//!    (modulo the load-only metadata documented in `save_util`).
//! 2. Byte fixpoint: `save(parse(save(parse(F))))` is byte-identical to
//!    `save(parse(F))` (a bounded number of settle rounds is allowed for
//!    the C++-inherited first-save reorderings — see below).
//!
//! Files are streamed one at a time.

use std::path::Path;

use kicad_sch::{save_schematic_to_string, save_symbol_lib_to_string};

mod save_util;
use save_util::*;

#[derive(PartialEq)]
enum Fixpoint {
    /// `save(parse(s1)) == s1`.
    Strict,
    /// `s1` is not a fixpoint but a later save is.  Two C++-inherited
    /// causes, both of which only manifest on the *first* resave of a file
    /// not written by current master:
    /// - symbol instances are written grouped/sorted, and the loader
    ///   re-derives the symbol's `(unit)` token and Reference field from
    ///   the *first* instance, so a file whose instance order disagrees
    ///   with the sorted order rewrites those tokens once;
    /// - hidden-text-converted library fields carry ordinal 0 on first
    ///   load (C++ identical) and jump behind the mandatory fields once.
    AfterReorder,
}

fn settle_fixpoint(
    mut s1: String,
    reparse: impl Fn(&str) -> Result<String, String>,
) -> Result<(Fixpoint, String), String> {
    let s2 = reparse(&s1)?;

    if s1 == s2 {
        return Ok((Fixpoint::Strict, s1));
    }

    let mut cur = s2;

    for _ in 0..4 {
        let next = reparse(&cur)?;

        if next == cur {
            return Ok((Fixpoint::AfterReorder, cur));
        }

        s1 = cur;
        cur = next;
    }

    Err(format!(
        "no byte fixpoint after 5 rounds; last diff: {}",
        first_line_diff(&s1, &cur)
    ))
}

fn roundtrip_schematic_file(path: &Path) -> Result<Fixpoint, String> {
    let name = path.display().to_string();
    let data = std::fs::read(path).map_err(|e| format!("read error: {e}"))?;
    let mut a = parse_schematic_bytes(&data, &name)?;
    drop(data);

    let s1 = save_schematic_to_string(&a);
    let mut b = parse_schematic_bytes(s1.as_bytes(), &name)
        .map_err(|e| format!("resave unparsable: {e}"))?;

    let (outcome, _) = settle_fixpoint(s1, |s| {
        let f = parse_schematic_bytes(s.as_bytes(), &name)
            .map_err(|e| format!("re-resave unparsable: {e}"))?;
        Ok(save_schematic_to_string(&f))
    })?;

    normalize_schematic(&mut a);
    normalize_schematic(&mut b);

    if let Some(d) = diff_named("schematic", &a, &b) {
        return Err(format!("model round-trip: {d}"));
    }

    Ok(outcome)
}

fn roundtrip_symbol_lib_file(path: &Path) -> Result<Fixpoint, String> {
    let name = path.display().to_string();
    let data = std::fs::read(path).map_err(|e| format!("read error: {e}"))?;
    let mut a = parse_lib_bytes(&data, &name)?;
    drop(data);

    let s1 = save_symbol_lib_to_string(&a);
    let mut b =
        parse_lib_bytes(s1.as_bytes(), &name).map_err(|e| format!("resave unparsable: {e}"))?;

    let (outcome, _) = settle_fixpoint(s1, |s| {
        let f = parse_lib_bytes(s.as_bytes(), &name)
            .map_err(|e| format!("re-resave unparsable: {e}"))?;
        Ok(save_symbol_lib_to_string(&f))
    })?;

    normalize_symbol_lib(&mut a);
    normalize_symbol_lib(&mut b);

    if let Some(d) = diff_named("symbol_lib", &a, &b) {
        return Err(format!("model round-trip: {d}"));
    }

    Ok(outcome)
}

#[test]
fn schematic_roundtrip_and_fixpoint_corpus() {
    if !save_util::corpus_available() {
        eprintln!("C++ tree not available; skipping");
        return;
    }
    let files = collect_corpus("kicad_sch");
    assert!(
        files.len() >= 390,
        "expected the full corpus, found {} schematics",
        files.len()
    );

    let mut failures = Vec::new();
    let mut strict = 0usize;
    let mut reordered = 0usize;

    for path in &files {
        match roundtrip_schematic_file(path) {
            Ok(Fixpoint::Strict) => strict += 1,
            Ok(Fixpoint::AfterReorder) => reordered += 1,
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} schematics failed:\n{}",
        failures.len(),
        files.len(),
        failures[..failures.len().min(10)].join("\n---\n")
    );

    println!(
        "round-tripped {} schematics (model + byte fixpoint; {strict} strict, \
         {reordered} after first-save reorder)",
        strict + reordered
    );
}

#[test]
fn symbol_lib_roundtrip_and_fixpoint_corpus() {
    if !save_util::corpus_available() {
        eprintln!("C++ tree not available; skipping");
        return;
    }
    let files = collect_corpus("kicad_sym");
    assert!(
        files.len() >= 40,
        "expected the full corpus, found {} libraries",
        files.len()
    );

    let mut failures = Vec::new();
    let mut strict = 0usize;
    let mut reordered = 0usize;

    for path in &files {
        match roundtrip_symbol_lib_file(path) {
            Ok(Fixpoint::Strict) => strict += 1,
            Ok(Fixpoint::AfterReorder) => reordered += 1,
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} libraries failed:\n{}",
        failures.len(),
        files.len(),
        failures[..failures.len().min(10)].join("\n---\n")
    );

    println!(
        "round-tripped {} symbol libraries (model + byte fixpoint; {strict} strict, \
         {reordered} after first-save reorder)",
        strict + reordered
    );
}

/// Check 4: the system symbol libraries (KiCad 9.0-era files) must satisfy
/// the model round-trip and byte fixpoint too.
#[test]
fn system_symbol_libs_roundtrip_and_fixpoint() {
    let root = Path::new(SYSTEM_SYMBOL_DIR);

    if !root.exists() {
        eprintln!("system symbol libraries not installed; skipping");
        return;
    }

    let mut files = Vec::new();
    collect(root, "kicad_sym", &mut files);
    files.sort();

    assert!(
        files.len() >= 220,
        "expected the full system library set, found {}",
        files.len()
    );

    let mut failures = Vec::new();
    let mut strict = 0usize;
    let mut reordered = 0usize;

    for path in &files {
        match roundtrip_symbol_lib_file(path) {
            Ok(Fixpoint::Strict) => strict += 1,
            Ok(Fixpoint::AfterReorder) => reordered += 1,
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} system libraries failed:\n{}",
        failures.len(),
        files.len(),
        failures[..failures.len().min(10)].join("\n---\n")
    );

    println!(
        "round-tripped {} system symbol libraries ({strict} strict, {reordered} after \
         first-save reorder)",
        strict + reordered
    );
}
