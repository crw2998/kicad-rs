//! Determinism gate for the optional `parallel` feature (Phase 5 agent 6).
//!
//! The contract: enabling `--features parallel` must not change ANY fill
//! result — the refilled board must serialize byte-for-byte identically to the
//! sequential build.
//!
//! This file proves it two ways:
//!
//! 1. **Within-process** (`fill_is_deterministic_within_run`): for each board,
//!    refill twice in the same process and assert the two serializations are
//!    byte-identical. This catches any nondeterminism introduced by the rayon
//!    scheduling (it runs under whatever feature state the crate was compiled
//!    with, so it guards both the on and off builds).
//!
//! 2. **Cross-feature byte-compare** (`emit_fill_digests`): write each board's
//!    refilled-board serialization to a per-feature artifact directory under
//!    `target/parallel-determinism/<off|on>/`. An external driver
//!    (`scripts/check-parallel-determinism.sh`, also runnable by hand) runs the
//!    test once with the feature off and once on, then `diff`s the two
//!    directories. Identical files == byte-identical fills across feature
//!    states. The test also prints a stable digest per board to stdout
//!    (`--nocapture`) so the proof is visible in the test log itself.
//!
//! Memory note: boards are processed strictly one at a time. Run with
//! `--test-threads=1` and `CARGO_PROFILE_DEV_OPT_LEVEL=1` (O0 fills are ~30x
//! slower), per the container ops notes.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use kicad_pcb::board::Board;
use kicad_pcb::pcb_io_kicad_sexpr::format_board_to_string;
use kicad_zone_filler::zone_filler::FillOptions;
use kicad_zone_filler::ZoneFiller;

const KICAD: &str = "/root/workspace/kicad";

/// At least 5 corpus boards exercised by the gate. Chosen to span the
/// parallelized paths: many zones (DAG build), conditional via/pad flashing,
/// thermal relief, teardrops, and iterative refill / island removal.
const BOARDS: &[&str] = &[
    "qa/data/pcbnew/zone_filler.kicad_pcb",
    "qa/data/pcbnew/issue7325.kicad_pcb",
    "qa/data/pcbnew/connect/connect.kicad_pcb",
    "qa/data/pcbnew/zone_refill_cascading_islands.kicad_pcb",
    "qa/data/pcbnew/issue14008.kicad_pcb",
    "demos/pic_programmer/pic_programmer.kicad_pcb",
    "qa/data/pcbnew/hatch_thermal_connectivity/hatch_thermal_connectivity.kicad_pcb",
];

fn load_board(rel: &str) -> Board {
    let path = format!("{KICAD}/{rel}");
    let pcb = std::fs::read(&path).unwrap_or_else(|e| panic!("read {rel}: {e}"));
    kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes(&pcb, rel)
        .unwrap_or_else(|e| panic!("parse {rel}: {e:?}"))
}

fn project_for(rel: &str) -> Option<serde_json::Value> {
    let pro = format!("{KICAD}/{}", rel.replace(".kicad_pcb", ".kicad_pro"));
    std::fs::read_to_string(pro).ok().and_then(|t| serde_json::from_str(&t).ok())
}

fn dru_for(rel: &str) -> Option<String> {
    let dru = format!("{KICAD}/{}", rel.replace(".kicad_pcb", ".kicad_dru"));
    std::fs::read_to_string(dru).ok()
}

/// Refill every zone with the board's own settings; return the serialized
/// (refilled) board.
fn refill_and_serialize(rel: &str) -> String {
    let mut board = load_board(rel);
    let prepared = kicad_drc::board_adapter::prepare_drc(
        &board,
        project_for(rel).as_ref(),
        dru_for(rel).as_deref(),
        true,
    )
    .unwrap_or_else(|e| panic!("prepare {rel}: {e:?}"));

    let zone_idx: Vec<usize> = (0..board.zones.len()).collect();
    let mut filler = ZoneFiller::new(
        &mut board,
        &prepared.engine,
        prepared.snapshot.clone(),
        FillOptions::default(),
    );
    filler.fill(&zone_idx, false);
    drop(filler);

    format_board_to_string(&board)
}

fn digest(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn feature_tag() -> &'static str {
    if cfg!(feature = "parallel") {
        "on"
    } else {
        "off"
    }
}

/// Skip gracefully if a board file is absent in this checkout (keeps the gate
/// green on partial corpora; the present boards still prove the contract).
fn present(rel: &str) -> bool {
    std::path::Path::new(&format!("{KICAD}/{rel}")).exists()
}

/// Heavy-board timing harness (run with `--ignored --nocapture`). Reports
/// wall-clock for the *whole* refill, twice each board (warm). The `parallel`
/// feature only speeds the engine-free loops (DAG build + flashing), which are
/// a fraction of the total, so the win is expected to be modest; this prints
/// the honest number for whatever feature state the binary was built with.
const BENCH_BOARDS: &[&str] = &[
    "qa/data/pcbnew/issue7325.kicad_pcb",
    "qa/data/cli/artwork_generation_regressions/ZoneFill-4.0.7.kicad_pcb",
    "demos/pic_programmer/pic_programmer.kicad_pcb",
    "qa/data/pcbnew/connect/connect.kicad_pcb",
];

#[test]
#[ignore = "timing harness; run explicitly with --ignored --nocapture"]
fn bench_heavy_fills() {
    use std::time::Instant;
    println!("=== heavy-fill wall-clock (feature parallel={}) ===", feature_tag());
    for &rel in BENCH_BOARDS {
        if !present(rel) {
            println!("{rel}: SKIP (absent)");
            continue;
        }
        // Two passes; report the faster (warm) run.
        let mut best = f64::INFINITY;
        for _ in 0..2 {
            let t0 = Instant::now();
            let s = refill_and_serialize(rel);
            let dt = t0.elapsed().as_secs_f64();
            std::hint::black_box(&s);
            best = best.min(dt);
        }
        println!("{rel}: {best:.3}s");
    }
}

#[test]
fn fill_is_deterministic_within_run() {
    let mut checked = 0;
    for &rel in BOARDS {
        if !present(rel) {
            eprintln!("SKIP (absent): {rel}");
            continue;
        }
        let a = refill_and_serialize(rel);
        let b = refill_and_serialize(rel);
        assert_eq!(
            a, b,
            "[parallel={}] refilling {rel} twice produced different bytes \
             (nondeterminism!)",
            feature_tag()
        );
        checked += 1;
    }
    assert!(checked >= 5, "expected >= 5 boards present, got {checked}");
    eprintln!(
        "within-run determinism: {checked} boards, feature parallel={}",
        feature_tag()
    );
}

/// Emit per-board serialized fills into target/parallel-determinism/<off|on>/
/// and print stable digests. The external script diffs the two dirs.
#[test]
fn emit_fill_digests() {
    let tag = feature_tag();
    let out_dir: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/parallel-determinism")
        .join(tag);
    std::fs::create_dir_all(&out_dir).expect("create artifact dir");

    println!("=== parallel-determinism digests (feature parallel={tag}) ===");
    let mut checked = 0;
    for &rel in BOARDS {
        if !present(rel) {
            println!("{rel}: SKIP (absent)");
            continue;
        }
        let s = refill_and_serialize(rel);
        let d = digest(&s);
        let fname = rel.replace('/', "__");
        std::fs::write(out_dir.join(&fname), s.as_bytes()).expect("write artifact");
        println!("{rel}: digest={d:016x} bytes={}", s.len());
        checked += 1;
    }
    assert!(checked >= 5, "expected >= 5 boards present, got {checked}");
    println!("wrote {checked} artifacts to {}", out_dir.display());
}
