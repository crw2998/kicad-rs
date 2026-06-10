//! Corpus tests: tokenize and round-trip every s-expression file under
//! `qa/data` and `demos` of the KiCad source tree.

use std::path::{Path, PathBuf};

use kicad_sexpr::{DsnLexer, Sexpr, Token};

const ROOTS: &[&str] = &["/root/workspace/kicad/qa/data", "/root/workspace/kicad/demos"];

const EXTENSIONS: &[&str] = &[
    "kicad_pcb",
    "kicad_sch",
    "kicad_sym",
    "kicad_mod",
    "kicad_wks",
    "kicad_dru",
];

/// Files larger than this are excluded from the in-memory tree round-trip in
/// the default run (two demo boards are 70–85 MB; three simultaneous tree /
/// text copies exceed this machine's 1 GB RAM).  They are still tokenized in
/// `corpus_tokenizes` and covered by the `#[ignore]`d
/// `corpus_round_trips_huge` test.
const HUGE_FILE_BYTES: u64 = 16_000_000;

/// Corpus files with unbalanced parentheses: both contain the damaged
/// fragment `(curved_edges no)filter_ratio 0.9)` (a `(teardrops …)` block
/// missing a `(`), leaving a stray top-level `)`.  KiCad's tolerant
/// per-document parser absorbs the damage (verified with kicad-cli 9.0.2),
/// but no *generic* s-expression tree — including KiCad's own
/// `libs/sexpr` parser — can represent an unbalanced file.
/// `corpus_round_trips` asserts that these (and only these) fail to parse.
const KNOWN_UNBALANCED: &[&str] = &[
    "/root/workspace/kicad/demos/royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb",
    "/root/workspace/kicad/demos/royalblue54L_feather/lib/footprints/\
     RoyalBlue54L-Feather-Connector_FFC-FPC.pretty/\
     CONN-SMD_5P-P0.50_HCTL_HC-FPC-05-09-5RLTAG.kicad_mod",
];

fn is_known_unbalanced(path: &Path) -> bool {
    let p = path.display().to_string();
    KNOWN_UNBALANCED.contains(&p.as_str())
}

fn collect_corpus() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if EXTENSIONS.contains(&ext) {
                    out.push(path);
                }
            }
        }
    }

    let mut files = Vec::new();
    for root in ROOTS {
        walk(Path::new(root), &mut files);
    }
    files.sort();
    assert!(
        files.len() > 700,
        "expected 700+ corpus files, found {} — is the KiCad tree present?",
        files.len()
    );
    files
}

fn tokenize(bytes: &[u8], source: &str) -> Result<usize, kicad_sexpr::Error> {
    let mut lexer = DsnLexer::new(bytes, source);
    let mut count = 0usize;
    loop {
        if lexer.next_tok()? == Token::Eof {
            return Ok(count);
        }
        count += 1;
    }
}

/// Every corpus file must tokenize without error.
#[test]
fn corpus_tokenizes() {
    let files = collect_corpus();
    let mut failures = Vec::new();
    let mut tokens = 0usize;

    for path in &files {
        let bytes = std::fs::read(path).expect("read corpus file");
        match tokenize(&bytes, &path.display().to_string()) {
            Ok(n) => tokens += n,
            Err(e) => failures.push(format!("{}: {e}", path.display())),
        }
    }

    println!(
        "corpus_tokenizes: {} files, {} tokens, {} failures",
        files.len(),
        tokens,
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "{} of {} files failed to tokenize:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}

fn round_trip(path: &Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let source = path.display().to_string();

    let trees = Sexpr::parse_all_bytes(&bytes, &source)
        .map_err(|e| format!("{}: parse: {e}", path.display()))?;
    drop(bytes);

    let mut written = String::new();
    for tree in &trees {
        written.push_str(&tree.to_sexpr_string());
        written.push('\n');
    }

    let reparsed = Sexpr::parse_all_bytes(written.as_bytes(), &source)
        .map_err(|e| format!("{}: reparse: {e}", path.display()))?;
    drop(written);

    if trees != reparsed {
        return Err(format!("{}: tree mismatch after round-trip", path.display()));
    }
    Ok(())
}

/// Parse → serialize → reparse must reproduce an identical tree for every
/// corpus file (byte identity is the per-document writers' job, not this
/// layer's).
#[test]
fn corpus_round_trips() {
    let files = collect_corpus();
    let mut failures = Vec::new();
    let mut checked = 0usize;
    let mut skipped_huge = 0usize;
    let mut unbalanced_seen = 0usize;

    for path in &files {
        if is_known_unbalanced(path) {
            // These must fail: a stray top-level ')' has no tree representation.
            assert!(
                round_trip(path).is_err(),
                "{}: expected the known-unbalanced file to fail parsing",
                path.display()
            );
            unbalanced_seen += 1;
            continue;
        }
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if len > HUGE_FILE_BYTES {
            skipped_huge += 1;
            continue;
        }
        match round_trip(path) {
            Ok(()) => checked += 1,
            Err(e) => failures.push(e),
        }
    }

    assert_eq!(
        unbalanced_seen,
        KNOWN_UNBALANCED.len(),
        "stale KNOWN_UNBALANCED list"
    );
    println!(
        "corpus_round_trips: {} files round-tripped, {} huge files deferred, \
         {} known-unbalanced rejected, {} failures",
        checked,
        skipped_huge,
        unbalanced_seen,
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "{} of {} files failed to round-trip:\n{}",
        failures.len(),
        checked + failures.len(),
        failures.join("\n")
    );
}

/// Round-trips the giant demo boards too.  Ignored by default: needs more
/// RAM than this machine offers headroom for (run with
/// `cargo test -p kicad-sexpr -- --ignored` on a bigger box).
#[test]
#[ignore = "needs ~2 GB RAM for the 70-85 MB demo boards"]
fn corpus_round_trips_huge() {
    let files = collect_corpus();
    let mut failures = Vec::new();
    let mut checked = 0usize;

    for path in &files {
        let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        if len <= HUGE_FILE_BYTES {
            continue;
        }
        match round_trip(path) {
            Ok(()) => checked += 1,
            Err(e) => failures.push(e),
        }
    }

    println!("corpus_round_trips_huge: {checked} files round-tripped");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
