//! R4 — AUTOROUTE: DETOUR BUDGET, LAYER DIPS, LOCKING AND RIP-UP SCOPE.
//!
//! Round-4 field findings R4-01, R4-02, R4-08 and R4-10, each reproduced on the
//! synthetic `detour_wall` fixture so one test is a handful of router passes
//! rather than a whole board:
//!
//! ```text
//!   x=40, y=10..50   a LOCKED wall of net WALL1
//!   J1.1 (25,30) --- J2.1 (55,30)   net LONGWAY, 30 mm apart
//!        the only F.Cu path is round the bottom of the wall: 53.5 mm = 1.78x
//!        -- detoured, but UNDER the 2.0x reporting threshold (R4-02)
//!
//!   x=40, y=100..130 a LOCKED wall of net WALL2
//!   J3.1 (37,110) -- J4.1 (43,110)  net WRAP, 6 mm apart
//!        the only F.Cu path is round the top of the wall: 23.5 mm = 3.92x
//!        -- an egregious wrap-around, OVER any sane budget (R4-01)
//!
//!   a LOCKED 2x2 mm CAGE of net CAGE sealed around J5.1 (60,70)
//!   J5.1 (60,70) --- J6.1 (50,70)   net BOXED
//!        unroutable, and the copper in the way belongs to a net no
//!        `--nets BOXED` pass ever committed (R4-10)
//! ```
//!
//! Every test here FAILS against a `pcbr` built before the R4 fix wave. To see
//! that, build the old binary and run the section against it:
//!
//! ```text
//! PCBR_BIN=/path/to/old/pcbr cargo test -p pcbr --test section_30_autoroute_detour
//! ```
//!
//! Run: `cargo test -p pcbr --test section_30_autoroute_detour`.

mod common;
use common::*;

/// No dips, no alternative pairs, no rip-up: exactly one router pass per
/// connection, so a test about the DETOUR BUDGET is not also a test of the
/// escape hatches.
const ONE_PASS: [&str; 6] = ["--dip-layers", "0", "--alt-pairs", "0", "--rip-up", "0"];

/// The single result row of a one-connection pass.
fn only_row(v: &serde_json::Value) -> serde_json::Value {
    let rows = v["results"].as_array().unwrap_or_else(|| panic!("no `results` array in {v}"));
    assert_eq!(rows.len(), 1, "expected exactly one connection row: {v}");
    rows[0].clone()
}

fn f(v: &serde_json::Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or_else(|| panic!("`{k}` is not a number in {v}"))
}

// ---------------------------------------------------------------------------
// R4-01 — the detour budget is ON by default, and it matches `route`'s.
// ---------------------------------------------------------------------------

/// R4-01. Three independent field agents lost a whole autoroute pass to this:
/// `autoroute` MEASURED an egregious wrap-around, printed a WARNING, counted it
/// in `excessive_detours` — and committed it anyway, while `route` refused the
/// identical geometry at its 3.0 default. The corridor each wrap-around ate then
/// walled off later connections (pdtrigger: VBUS ~40 mm for a 9.9 mm straight
/// line, then CC1 and DM the same; rp2040: RUN 32 mm for 11.2 mm, after which
/// SWCLK, XOUT and +1V1 all failed).
///
/// `WRAP` here is that shape in miniature: 23.5 mm of copper for pads 6 mm
/// apart, 3.92x. With no flags at all the pass must now REFUSE it, commit
/// nothing, and report it as `skipped_detour`.
#[test]
fn an_over_budget_wrap_is_refused_by_default() {
    let b = Board::fixture("detour_wall");
    let mut args = vec!["--nets", "WRAP", "--json"];
    args.extend_from_slice(&ONE_PASS);
    let v = pcbr_board(&b, "autoroute", &args).json();

    let row = only_row(&v);
    assert_eq!(
        row["status"], "skipped_detour",
        "a 3.92x wrap-around must be REFUSED by the default budget, not committed: {v}"
    );
    assert_eq!(v["connected"], 0, "nothing may be counted as connected: {v}");
    assert_eq!(v["skipped_detour"], 1, "the row must land in the skipped_detour bucket: {v}");
    // Nothing was written: no copper, no vias, and the row does not quote any.
    assert_eq!(f(&row, "length_mm"), 0.0, "a refused route commits no copper: {row}");
    assert_eq!(row["vias"], 0, "a refused route commits no vias: {row}");
    assert_eq!(f(&v, "length_mm_total"), 0.0, "the pass must have laid nothing: {v}");
    // The reason is actionable on its own: the measurement, the budget, and a
    // named way out.
    let reason = row["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("--max-detour") && reason.contains("pcbr route"),
        "the skipped_detour reason must name the budget AND a way out; got {reason:?}"
    );
    // And the report states the budget that was actually in force.
    assert_eq!(f(&v["detour"], "max"), 3.0, "the default budget must be reported: {v}");
    assert_eq!(f(&v["detour"], "default"), 3.0, "…and named as the default: {v}");
}

/// R4-01, the other half: the asymmetry itself. `route` and `autoroute` must now
/// reach the SAME verdict on the SAME pad pair with no flags. Before the fix
/// `route` refused this geometry (3.0 default, round 3) and `autoroute`
/// committed it — the exact trap the round-3 autoroute agent predicted.
#[test]
fn route_and_autoroute_agree_on_the_same_geometry() {
    let b = Board::fixture("detour_wall");
    let solo = pcbr_board(&b, "route", &["--from", "J3.1", "--to", "J4.1", "--json"]).json();
    assert_eq!(
        solo["status"], "skipped_detour",
        "setup: `route` is expected to refuse this pair at its 3.0 default: {solo}"
    );

    let b2 = Board::fixture("detour_wall");
    let mut args = vec!["--nets", "WRAP", "--json"];
    args.extend_from_slice(&ONE_PASS);
    let batch = only_row(&pcbr_board(&b2, "autoroute", &args).json());
    assert_eq!(
        batch["status"], solo["status"],
        "`autoroute` must reach the same verdict as `route` on the same geometry \
         (route said {}, autoroute said {})",
        solo["status"], batch["status"]
    );
}

/// R4-01 — the escape hatch. `--max-detour off` (the spelling `route` already
/// accepts) restores the pre-R4 keep-everything behaviour exactly, so an agent
/// that WANTS the wrap-around can still have it. Before the fix `autoroute`
/// rejected `off` as a bad number.
#[test]
fn max_detour_off_restores_the_old_keep_everything_behaviour() {
    let b = Board::fixture("detour_wall");
    let mut args = vec!["--nets", "WRAP", "--max-detour", "off", "--json"];
    args.extend_from_slice(&ONE_PASS);
    let r = pcbr_board(&b, "autoroute", &args);
    assert!(r.ok(), "`--max-detour off` must be accepted: {}", r.out());
    let v = r.json();
    assert_eq!(v["connected"], 1, "with the budget off the wrap is kept again: {v}");
    assert_eq!(v["excessive_detours"], 1, "…and still reported as egregious: {v}");
    assert!(v["detour"]["max"].is_null(), "the report must say the budget is off: {v}");
}

// ---------------------------------------------------------------------------
// R4-02 — the dip retry fires on DETOUR, not only on failure.
// ---------------------------------------------------------------------------

/// R4-02. On the round-4 trailcam board In1.Cu and In2.Cu came out **completely
/// empty**: the dip retry only fired when the home layer would not take the
/// connection at all, or when the kept route was already over the 2.0x REPORTING
/// threshold — and all 20 camera connections were laid on F.Cu at 1.00x–1.996x,
/// every one just under it.
///
/// `LONGWAY` is that shape: the home layer takes it, at 53.5 mm for pads 30 mm
/// apart (1.78x) — detoured, but not "excessive". With another copper layer
/// available the pass must now try it there BEFORE accepting the wrap, and keep
/// whichever is better.
#[test]
fn a_detoured_home_layer_route_is_dipped_onto_another_layer() {
    let b = Board::fixture("detour_wall");
    let v = pcbr_board(
        &b,
        "autoroute",
        &["--nets", "LONGWAY", "--dip-layers", "2", "--alt-pairs", "0", "--rip-up", "0", "--json"],
    )
    .json();
    let row = only_row(&v);
    assert_eq!(row["status"], "connected", "LONGWAY must still route: {v}");
    // The home-layer answer was 53.48 mm on F.Cu with no vias. The dip has to be
    // a genuine improvement, not merely different.
    assert!(
        f(&row, "length_mm") < 45.0,
        "the dip must beat the 53.5 mm home-layer wrap; got {} mm on {}",
        f(&row, "length_mm"),
        row["layer"]
    );
    assert!(
        row["vias"].as_u64().unwrap_or(0) >= 1,
        "a dip onto another layer needs at least one via; row was {row}"
    );
    assert_ne!(row["layer"], "F.Cu", "the kept route must not be the home-layer wrap: {row}");
    // And the copper really is on the other layer, not just labelled that way.
    let text = b.text();
    assert!(
        text.contains("(layer \"B.Cu\")"),
        "the board must actually carry copper on B.Cu after the dip"
    );
    // The report says which thresholds were in force.
    assert!(
        f(&v["detour"], "dip_try_ratio") < 2.0,
        "the dip threshold must be below the 2.0x reporting threshold: {v}"
    );
}

/// R4-02, the 4-layer case the finding was actually about: after escalating the
/// same board to four copper layers, the detoured connection must land on INNER
/// copper — the layers a 4-layer board is paid for and which the pre-R4 pass
/// never touched.
#[test]
fn a_four_layer_board_uses_its_inner_copper() {
    let b = Board::fixture("detour_wall");
    let up = pcbr_board(&b, "relayer", &["--layers", "4", "--json"]);
    assert!(up.ok(), "setup: relayer to 4 layers must succeed: {}", up.out());

    let v = pcbr_board(
        &b,
        "autoroute",
        &["--nets", "LONGWAY", "--alt-pairs", "0", "--rip-up", "0", "--json"],
    )
    .json();
    let row = only_row(&v);
    assert_eq!(row["status"], "connected", "LONGWAY must still route on 4 layers: {v}");
    let text = b.text();
    assert!(
        text.contains("(layer \"In1.Cu\")") || text.contains("(layer \"In2.Cu\")"),
        "a 4-layer autoroute must put the detoured connection on inner copper; \
         the kept row was {row} and the board has no In1.Cu/In2.Cu track"
    );
}

// ---------------------------------------------------------------------------
// R4-08 — autoroute's locking is documented, counted, and optional.
// ---------------------------------------------------------------------------

/// R4-08. `autoroute` locks every piece of copper it commits. That is
/// deliberate (it is why a dense pass ends at 0 inter-net conflicts) but it was
/// undocumented, and a field agent spent 8 minutes discovering it from history
/// snapshots after `clean --dangling` told it to thaw copper it had never
/// frozen. The behaviour stays; the silence does not.
#[test]
fn autoroute_reports_the_copper_it_locks_and_no_lock_turns_it_off() {
    // Locked by default, and the count is in the report.
    let b = Board::fixture("detour_wall");
    let mut args = vec!["--nets", "LONGWAY", "--max-detour", "off", "--json"];
    args.extend_from_slice(&ONE_PASS);
    let v = pcbr_board(&b, "autoroute", &args).json();
    assert_eq!(v["connected"], 1, "setup: LONGWAY must route: {v}");
    let locked = v["locked"].as_u64().unwrap_or_else(|| panic!("no `locked` count in {v}"));
    assert!(locked > 0, "autoroute locks what it commits, and must say so: {v}");

    // --no-lock commits the same connection unlocked.
    let b2 = Board::fixture("detour_wall");
    let before_locks = b2.text().matches("(locked yes)").count();
    let mut args2 = vec!["--nets", "LONGWAY", "--max-detour", "off", "--no-lock", "--json"];
    args2.extend_from_slice(&ONE_PASS);
    let r2 = pcbr_board(&b2, "autoroute", &args2);
    assert!(r2.ok(), "`--no-lock` must be accepted: {}", r2.out());
    let v2 = r2.json();
    assert_eq!(v2["connected"], 1, "--no-lock must not change WHAT is routed: {v2}");
    assert_eq!(v2["locked"], 0, "--no-lock locks nothing: {v2}");
    assert_eq!(
        b2.text().matches("(locked yes)").count(),
        before_locks,
        "--no-lock must add no `(locked yes)` to the board"
    );
}

/// R4-08 — and it is in the help, so an agent does not have to find it the way
/// the field agent did.
#[test]
fn autoroute_help_documents_the_locking() {
    let b = Board::fixture("detour_wall");
    let help = pcbr(&b, &["autoroute", "--help"]).stdout;
    let start = help.find("\n  pcbr autoroute ").expect("autoroute help block");
    let rest = &help[start + 1..];
    let end = rest.find("\n  pcbr route-net").unwrap_or(rest.len());
    let block = &rest[..end];
    assert!(block.contains("--no-lock"), "autoroute --help must document --no-lock");
    assert!(
        block.contains("LOCK") || block.contains("lock"),
        "autoroute --help must say that it locks the copper it commits"
    );
    assert!(
        block.contains("freeze --thaw"),
        "autoroute --help must say how to release the locks it leaves behind"
    );
}

/// R4-08 — `clean`'s refusal named only `freeze`, so an agent that had never
/// frozen anything was told to thaw its own copper with no idea where the lock
/// came from. The message must name BOTH possible owners (the board file records
/// none: `(locked yes)` is a bare bool on `BOARD_ITEM`).
#[test]
fn cleans_locked_refusal_names_autoroute_as_a_possible_owner() {
    let b = Board::fixture("detour_wall");
    // The fixture's walls are locked copper that joins nothing, so `clean
    // --dangling` hits the locked keep-reason without routing anything first.
    let out = pcbr_board(&b, "clean", &["--dangling", "--dry-run"]).out();
    assert!(out.contains("locked"), "setup: clean must report a locked dangling item: {out}");
    assert!(
        out.contains("autoroute"),
        "the locked refusal must name `autoroute` as a possible owner of the lock: {out}"
    );
}

// ---------------------------------------------------------------------------
// R4-10 — `--rip-up` scoped with `--nets` says WHY it could do nothing.
// ---------------------------------------------------------------------------

/// R4-10. `autoroute --nets "+5V,D11_MOSI" --rip-up 3` reported
/// `rip_up {stuck:4, no_victims:4, recovered:0}` and four "nothing committed in
/// its way to rip" lines — while the same run's failure rows named blockers
/// (`blocked by F.Cu track [D2]`) that a plain `pcbr rip --net D3` could have
/// freed. VERIFIED cause: the victim pool is only the connections THIS
/// invocation committed, so a scoped pass can rip almost nothing.
///
/// The pool limit is not changed here (ripping copper the pass cannot re-route
/// could not be rolled back safely) — but "no victims exist" and "no victims in
/// scope" must stop being the same sentence, and the report must name the nets
/// and the command.
#[test]
fn rip_up_distinguishes_no_victims_from_no_victims_in_scope() {
    let b = Board::fixture("detour_wall");
    let v = pcbr_board(
        &b,
        "autoroute",
        &["--nets", "BOXED", "--dip-layers", "0", "--alt-pairs", "0", "--rip-up", "3", "--json"],
    )
    .json();
    let rip = &v["rip_up"];
    assert_eq!(rip["stuck"], 1, "setup: J5.1-J6.1 must be stuck: {v}");
    assert_eq!(rip["no_victims"], 1, "setup: the in-scope victim pool is empty: {v}");
    assert_eq!(
        rip["no_victims_in_scope"], 1,
        "the report must say the pool was empty only because the blocking copper is \
         OUT OF SCOPE, not because nothing is in the way: {v}"
    );
    let rows = rip["out_of_scope"].as_array().unwrap_or_else(|| panic!("no out_of_scope in {v}"));
    assert_eq!(rows.len(), 1, "one row per connection the scope limit blocked: {v}");
    let row = &rows[0];
    assert_eq!(row["connection"], "J5.1-J6.1", "the row must name the connection: {row}");
    let nets: Vec<&str> =
        row["blocking_nets"].as_array().map_or(vec![], |a| a.iter().filter_map(|n| n.as_str()).collect());
    assert!(nets.contains(&"CAGE"), "the row must name the blocking net CAGE; got {nets:?}");
    let cmds: Vec<&str> =
        row["commands"].as_array().map_or(vec![], |a| a.iter().filter_map(|c| c.as_str()).collect());
    assert!(
        cmds.iter().any(|c| c.contains("rip --net CAGE")),
        "the row must carry a runnable way out; got {cmds:?}"
    );
}

/// R4-10 — and the human form says it too, so an agent not using `--json`
/// is not left with "nothing committed in its way to rip".
#[test]
fn rip_up_out_of_scope_is_visible_without_json() {
    let b = Board::fixture("detour_wall");
    let out = pcbr_board(
        &b,
        "autoroute",
        &["--nets", "BOXED", "--dip-layers", "0", "--alt-pairs", "0", "--rip-up", "3"],
    )
    .out();
    assert!(
        out.contains("OUT OF SCOPE") && out.contains("rip --net CAGE"),
        "the text report must name the out-of-scope blocker and the command: {out}"
    );
}
