//! Differential tests of the float formatter against a C oracle.
//!
//! `tests/oracle/fmt_oracle.c` replicates the exact `snprintf` calls and
//! trimming logic of KiCad's `FormatDouble2Str()` / `UIDouble2Str()`
//! (`common/string_utils.cpp`).  It is compiled with gcc at test run time and
//! fed f64 bit patterns; byte equality of the output is required.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use kicad_sexpr::{format_double_2_str, ui_double_2_str};
use proptest::prelude::*;

fn oracle_path() -> &'static PathBuf {
    static ORACLE: OnceLock<PathBuf> = OnceLock::new();
    ORACLE.get_or_init(|| {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("oracle")
            .join("fmt_oracle.c");
        let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("fmt_oracle");

        let status = Command::new("gcc")
            .arg("-O2")
            .arg("-o")
            .arg(&out)
            .arg(&src)
            .arg("-lm")
            .status()
            .expect("failed to spawn gcc; a C compiler is required for the oracle tests");
        assert!(status.success(), "gcc failed to compile the fmt oracle");
        out
    })
}

/// Runs the oracle over the given bit patterns; returns
/// `(FormatDouble2Str, UIDouble2Str)` per input.
fn run_oracle(bits: &[u64]) -> Vec<(String, String)> {
    let mut child = Command::new(oracle_path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("failed to run fmt oracle");

    let mut input = String::with_capacity(bits.len() * 17);
    for b in bits {
        input.push_str(&format!("{b:016x}\n"));
    }

    // Feed stdin from a separate thread: the oracle emits output as it
    // consumes input, so writing everything before reading would deadlock
    // once the stdout pipe buffer fills.
    let mut stdin = child.stdin.take().expect("stdin");
    let writer = std::thread::spawn(move || {
        stdin.write_all(input.as_bytes()).expect("write to oracle");
    });

    let out = child.wait_with_output().expect("oracle did not run");
    writer.join().expect("oracle stdin writer panicked");
    assert!(out.status.success(), "oracle exited with failure");

    let text = String::from_utf8(out.stdout).expect("oracle output not UTF-8");
    let results: Vec<(String, String)> = text
        .lines()
        .map(|l| {
            let (a, b) = l.split_once('\t').expect("malformed oracle line");
            (a.to_string(), b.to_string())
        })
        .collect();
    assert_eq!(results.len(), bits.len(), "oracle line count mismatch");
    results
}

fn check_against_oracle(bits: &[u64]) {
    let expected = run_oracle(bits);
    for (&b, (exp_fmt, exp_ui)) in bits.iter().zip(&expected) {
        let v = f64::from_bits(b);
        let got_fmt = format_double_2_str(v);
        let got_ui = ui_double_2_str(v);
        assert_eq!(
            &got_fmt, exp_fmt,
            "FormatDouble2Str mismatch for bits {b:016x} (value {v:e})"
        );
        assert_eq!(
            &got_ui, exp_ui,
            "UIDouble2Str mismatch for bits {b:016x} (value {v:e})"
        );
    }
}

/// Curated edge cases: zeros, signed zeros, threshold values around 0.0001,
/// classic float traps, ties at the rounding positions, subnormals, huge and
/// tiny magnitudes, infinities and NaNs.
#[test]
fn oracle_curated_edge_cases() {
    let mut values: Vec<f64> = vec![
        0.0,
        -0.0,
        1.0,
        -1.0,
        1e-10,
        -1e-10,
        0.1 + 0.2,
        1.0 / 3.0,
        2.0 / 3.0,
        25.4,
        -25.4,
        25.4e6,
        0.0001,
        -0.0001,
        0.00012,
        0.0001000000000000001,
        0.00001523,
        0.00000000000000001523,
        1.050,
        623523.0,
        1.222222222222,
        // ties at the 10-significant-digit cut of %.10g
        12345678905.0,
        12345678915.0,
        12345678925.0,
        // ties at fractional digit 16 of %.16f (odd multiples of 2^-17)
        7.62939453125e-6,
        3.0 * 7.62939453125e-6,
        5.0 * 7.62939453125e-6,
        // values with trailing zeros in their decimal representations
        123.45,
        1.05,
        2.50,
        1000.0,
        1e10,
        1e15,
        1e16,
        1e100,
        1e-100,
        12345678901.0,
        // subnormals and extremes
        5e-324,
        f64::MIN_POSITIVE,           // smallest normal
        f64::MIN_POSITIVE / 2.0,     // subnormal
        4.9e-300,
        f64::MAX,
        -f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        -f64::NAN,
        // KiCad-typical magnitudes (nm-scale internal units in mm)
        0.05,
        0.0254,
        1.27,
        1.5875,
        20.32,
        -3.81,
        0.19999999999999998,
        // boundary neighbours of the 0.0001 threshold
        f64::from_bits(0.0001f64.to_bits() + 1),
        f64::from_bits(0.0001f64.to_bits() - 1),
    ];

    // powers of ten and their bit-pattern neighbours
    for p in -320..=308 {
        let v = format!("1e{p}").parse::<f64>().unwrap();
        values.push(v);
        values.push(f64::from_bits(v.to_bits() + 1));
        values.push(f64::from_bits(v.to_bits() - 1));
        values.push(-v);
    }

    let bits: Vec<u64> = values.iter().map(|v| v.to_bits()).collect();
    check_against_oracle(&bits);
}

/// Deterministic pseudo-random sweep over the full f64 bit space
/// (uniform u64 bit patterns cover the whole exponent range, including
/// subnormals, infs and NaNs).
#[test]
fn oracle_random_bit_patterns() {
    // xorshift64* with a fixed seed for reproducibility.
    let mut state: u64 = 0x9e3779b97f4a7c15;
    let mut next = move || {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        state.wrapping_mul(0x2545f4914f6cdd1d)
    };

    let mut bits: Vec<u64> = Vec::with_capacity(125_000);
    for _ in 0..100_000 {
        bits.push(next());
    }
    // Stratified: random mantissas pinned into the FormatDouble2Str-sensitive
    // exponent band around the 1e-4 threshold and the %g fixed/exp switchover.
    for _ in 0..25_000 {
        let mant = next() & ((1u64 << 52) - 1);
        let exp = 0x380 + (next() % 0x80); // 2^-127 .. 2^0 region
        bits.push((exp << 52) | mant);
    }

    check_against_oracle(&bits);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// Property: byte equality with the C oracle for arbitrary bit patterns,
    /// in batches to amortize process spawning.
    #[test]
    fn oracle_proptest_random_batches(bits in proptest::collection::vec(any::<u64>(), 512)) {
        check_against_oracle(&bits);
    }
}
