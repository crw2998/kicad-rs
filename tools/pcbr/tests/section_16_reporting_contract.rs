//! Regression target — G4: DETERMINISM and the MACHINE-READABLE REPORTING
//! CONTRACT (notes.md D1c, E10, D2, F4, D3b, D3d, D4). For a CLI driven by LLM
//! agents the `--json` payloads and `--help` ARE the API, so each test pins one
//! contract. Like §14/§15 these run by default (no `#[ignore]`) and each fails on
//! the pre-fix binary.
//!
//! Run: `cargo test -p pcbr --test section_16_reporting_contract`.

mod common;
use common::*;

/// Run `ratsnest --json` `n` times and return the raw stdout of each call.
fn ratsnest_runs(b: &Board, n: usize) -> Vec<String> {
    (0..n)
        .map(|_| {
            let r = pcbr_board(b, "ratsnest", &["--json"]);
            assert!(r.ok(), "ratsnest failed: {}", r.out());
            r.stdout.clone()
        })
        .collect()
}

/// Assert every run is byte-identical to the first, and every edge is oriented
/// canonically (`a` < `b` by `(ref, pad)`, `route`'s canonical direction).
fn assert_stable(label: &str, runs: &[String]) {
    let first = &runs[0];
    let edges: Vec<serde_json::Value> = serde_json::from_str(first).expect("ratsnest --json is a list");
    assert!(edges.len() >= 5, "{label}: fixture sanity — expected open connections, got {}", edges.len());
    for (i, r) in runs.iter().enumerate().skip(1) {
        assert_eq!(
            r, first,
            "{label}: ratsnest call {i} differed from call 0 on an unmodified board (same edges must \
             come back in the same order and orientation every time)"
        );
    }
    for e in &edges {
        let a = (e["a"]["ref"].as_str().unwrap(), e["a"]["pad"].as_str().unwrap());
        let b = (e["b"]["ref"].as_str().unwrap(), e["b"]["pad"].as_str().unwrap());
        assert!(a < b, "{label}: edge not canonically oriented: {e}");
    }
}

/// D1c — `ratsnest` was nondeterministic: identical read-only calls on the same
/// board returned the edges in a different order with 5–10 of 25 edges' a/b
/// swapped (cluster seeds came from `HashSet` iteration order), so the same agent
/// script built a different board each run. CORRECT: the full JSON is identical
/// across repeated calls, on the `partial` fixture (25 open) and on the `routed`
/// fixture with two multi-pad nets ripped (the unmodified `routed` board has no
/// open connections, which would make the check vacuous).
#[test]
fn ratsnest_is_deterministic_across_repeated_calls() {
    let partial = Board::fixture("partial");
    assert_stable("partial", &ratsnest_runs(&partial, 6));

    let routed = Board::fixture("routed");
    for net in ["+3V3", "+5V"] {
        let r = pcbr_board(&routed, "rip", &["--net", net, "--include-vias"]);
        assert!(r.ok(), "rip {net}: {}", r.out());
    }
    assert_stable("routed (+3V3/+5V ripped)", &ratsnest_runs(&routed, 6));
}

/// E10 — `drc --json` capped `violations` at 50 in DRC-engine order with no
/// truncation signal: on `partial` (30 errors, 63 warnings) the list held 5
/// errors and 45 warnings, silently dropping all 25 `unconnected_items` errors.
/// CORRECT: rows are ordered errors-first BEFORE the cap, and the payload says
/// `shown`/`truncated`/`limit`; `--limit` is documented in `--help`; `conflicts`
/// follows the same contract; the text form prints a "more not shown" notice.
#[test]
fn drc_and_conflicts_listings_are_severity_ordered_and_flag_truncation() {
    let b = Board::fixture("partial");
    let v = pcbr_board(&b, "drc", &["--json"]).json();
    let viols = v["violations"].as_array().expect("violations");
    let (count, errors) = (v["count"].as_u64().unwrap(), v["errors"].as_u64().unwrap());
    assert!(count > 50 && errors > 0, "fixture sanity: expected a capped listing with errors: {v}");
    assert_eq!(v["truncated"], serde_json::json!(true), "a capped listing must say truncated: {v}");
    assert_eq!(v["shown"].as_u64(), Some(viols.len() as u64), "shown must equal the rows listed");
    assert_eq!(v["limit"].as_u64(), Some(50));
    let listed_errors = viols.iter().filter(|x| x["severity"] == "Error").count() as u64;
    assert_eq!(
        listed_errors,
        errors.min(viols.len() as u64),
        "every error must be listed before any warning is ({errors} errors, {listed_errors} listed)"
    );
    let first_warning = viols.iter().position(|x| x["severity"] != "Error").unwrap_or(viols.len());
    assert!(
        viols[first_warning..].iter().all(|x| x["severity"] != "Error"),
        "no error may follow a warning in the listing"
    );

    // Help documents --limit for drc and conflicts. [R3-20] `<cmd> --help` now
    // prints ONLY that command's section, so each block is fetched from its own
    // command instead of sliced out of one global dump.
    let block = |cmd: &str| -> String {
        let help = pcbr(&b, &[cmd, "--help"]).stdout;
        assert!(
            help.contains(&format!("\n  pcbr {cmd} ")),
            "`{cmd} --help` must print {cmd}'s own synopsis:\n{help}"
        );
        help
    };
    assert!(block("drc").contains("--limit"), "drc --help must document --limit:\n{}", block("drc"));
    assert!(block("conflicts").contains("--limit"), "conflicts --help must document --limit");

    // conflicts: same fields; a cap reports truncation, no cap reports none.
    let s = Board::fixture("close_nets");
    let _ = pcbr_board(&s, "netclass", &["--class", "Default", "--clearance", "0.2", "--nets", "N1,N2"]);
    let _ = pcbr_board(&s, "via", &["--at", "101.1,100", "--net", "N1", "--allow-conflicts"]);
    let all = pcbr_board(&s, "conflicts", &["--json"]).json();
    let n = all["count"].as_u64().unwrap();
    assert!(n >= 2, "fixture sanity: shorted board has conflicts: {all}");
    assert_eq!(all["truncated"], serde_json::json!(false), "{all}");
    assert_eq!(all["shown"].as_u64(), Some(n), "{all}");
    let one = pcbr_board(&s, "conflicts", &["--json", "--limit", "1"]).json();
    assert_eq!(one["items"].as_array().map(|a| a.len()), Some(1), "{one}");
    assert_eq!((one["shown"].as_u64(), one["truncated"].as_bool()), (Some(1), Some(true)), "{one}");
    assert_eq!(one["count"].as_u64(), Some(n), "count stays the total under --limit: {one}");
    let text = pcbr_board(&s, "drc", &["--limit", "2"]);
    assert!(text.contains("more not shown"), "a truncated drc text listing must say so: {}", text.out());
}

/// D2 — `autoroute --help` promised `{attempted,completed,failed,…}`; the JSON
/// has no `completed`/`failed` (it has `connected`, `no_path`, …), so an agent
/// scripting the documented contract read `None`. CORRECT: every key the help's
/// `Reports {…}` schema names — top-level and inside `results:[{…}]` — is present
/// in a real `autoroute --json`. Parsed from the help text, so it cannot drift.
#[test]
fn autoroute_help_schema_matches_its_json() {
    let b = Board::fixture("power_route");
    let help = pcbr(&b, &["autoroute", "--help"]).stdout;
    let start = help.find("\n  pcbr autoroute ").expect("autoroute help block");
    let block = &help[start..];
    let block = &block[..block[1..].find("\n  pcbr ").map(|i| i + 1).unwrap_or(block.len())];
    let schema_at = block.find("Reports {").expect("autoroute help must document `Reports {…}`") + "Reports ".len();
    // Walk the balanced `{…}`: identifiers at depth 1 are top-level keys, inside
    // `[{…}]` (depth 3) they are `results` row keys.
    let (mut depth, mut word, mut top, mut row) = (0i32, String::new(), Vec::new(), Vec::new());
    for ch in block[schema_at..].chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            word.push(ch);
            continue;
        }
        if !word.is_empty() {
            match depth {
                1 => top.push(std::mem::take(&mut word)),
                3 => row.push(std::mem::take(&mut word)),
                _ => word.clear(),
            }
        }
        match ch {
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            break;
        }
    }
    assert!(top.contains(&"results".to_string()), "parsed schema: top={top:?} row={row:?}");

    let r = pcbr_board(&b, "autoroute", &["--json"]);
    assert!(r.ok(), "autoroute failed: {}", r.out());
    let v = r.json();
    for k in &top {
        assert!(v.get(k).is_some(), "autoroute --help names `{k}` but the JSON lacks it: {v}");
    }
    // The help must also spell out the per-connection row schema.
    assert!(row.len() >= 5, "autoroute --help must document results:[{{…}}] row keys; parsed {row:?}");
    let first = &v["results"][0];
    assert!(first.is_object(), "fixture sanity: expected result rows: {v}");
    for k in &row {
        assert!(first.get(k).is_some(), "autoroute --help names results[].`{k}` but the row lacks it: {first}");
    }
}

/// F4 — plain-text `dump` printed only `dump net X [n]: 4 segment(s), …` even
/// though its help says it dumps every segment/arc/via with mm endpoints, width
/// and layer. CORRECT: one text line per laid item, carrying layer, width and the
/// endpoints (the JSON `items` are unchanged).
#[test]
fn dump_text_lists_the_laid_geometry() {
    let b = Board::fixture("power_route");
    let r = pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1"]);
    assert!(r.ok(), "fixture sanity: route: {}", r.out());
    let json = pcbr_board(&b, "dump", &["--net", "PWR", "--json"]).json();
    let items = json["items"].as_array().expect("items").clone();
    assert!(!items.is_empty(), "fixture sanity: PWR has copper: {json}");

    let text = pcbr_board(&b, "dump", &["--net", "PWR"]);
    let lines: Vec<&str> = text.stdout.lines().collect();
    assert_eq!(
        lines.len(),
        1 + items.len(),
        "dump text must list one line per laid item after the count line; got:\n{}",
        text.stdout
    );
    for it in &items {
        let s = &it["start"];
        let want = format!("({:.3}, {:.3})", s[0].as_f64().unwrap(), s[1].as_f64().unwrap());
        assert!(
            lines.iter().any(|l| l.contains("segment") && l.contains("F.Cu") && l.contains("w=0.250") && l.contains(&want)),
            "no text line for segment starting at {want}:\n{}",
            text.stdout
        );
    }
}

/// D3b — `route --dry-run --json` zeroed `length_mm`/`segments` while `reason`
/// said "routed 20.000 mm", so a dry run looked like a free route. CORRECT: a
/// completing dry run reports the computed route's real numbers (equal to what the
/// same route commits for real), with `copper_added:false` and the board untouched.
#[test]
fn route_dry_run_reports_the_computed_route() {
    let b = Board::fixture("power_route");
    let before = b.text();
    let dry = pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1", "--dry-run", "--json"]);
    assert!(dry.ok(), "dry run should succeed: {}", dry.out());
    let d = dry.json();
    assert_eq!(b.text(), before, "a dry run must not write the board");
    assert_eq!(d["copper_added"], serde_json::json!(false), "{d}");

    let real = pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1", "--json"]).json();
    assert_eq!(real["status"], "connected", "fixture sanity: {real}");
    let len = real["length_mm"].as_f64().unwrap();
    assert!(len > 0.0, "fixture sanity: {real}");
    assert_eq!(d["length_mm"].as_f64(), Some(len), "dry-run length_mm must be the computed route's: {d}");
    assert_eq!(d["segments"], real["segments"], "dry-run segments must be the computed route's: {d}");
    assert_eq!(d["vias"], real["vias"], "{d}");
    assert!(d["reason"].as_str().unwrap_or("").contains(&format!("{len:.3}")), "{d}");
}

/// D3d — a waypoint the router cannot honour was dropped silently: on
/// `keepout_probe` a waypoint inside the ESP32 antenna keepout connected R1.1→R2.1
/// around the keepout (5.2 mm from the waypoint) and reported a plain `connected`.
/// CORRECT: per waypoint, JSON says whether the committed copper visited it
/// (`visited`, `distance_mm`, `tolerance_mm`) plus `waypoints_dropped`, and the
/// text says NOT VISITED; an honoured waypoint (clear board) reports visited.
#[test]
fn route_reports_whether_each_waypoint_was_visited() {
    let k = Board::fixture("keepout_probe");
    let r = pcbr_board(&k, "route", &["--from", "R1.1", "--to", "R2.1", "--waypoints", "40,22", "--json"]);
    let v = r.json();
    assert_eq!(v["status"], "connected", "fixture sanity: the route still connects: {v}");
    let w = &v["waypoints"][0];
    assert_eq!(w["visited"], serde_json::json!(false), "a waypoint inside the keepout cannot be visited: {v}");
    assert!(
        w["distance_mm"].as_f64().unwrap_or(0.0) > w["tolerance_mm"].as_f64().unwrap_or(f64::INFINITY),
        "{v}"
    );
    assert_eq!(v["waypoints_dropped"].as_u64(), Some(1), "{v}");

    let k2 = Board::fixture("keepout_probe");
    let t = pcbr_board(&k2, "route", &["--from", "R1.1", "--to", "R2.1", "--waypoints", "40,22"]);
    assert!(t.contains("NOT VISITED"), "text must flag the dropped waypoint: {}", t.out());

    let p = Board::fixture("power_route");
    let ok = pcbr_board(&p, "route", &["--from", "P1.1", "--to", "P2.1", "--waypoints", "110,106", "--json"]).json();
    assert_eq!(ok["waypoints"][0]["visited"], serde_json::json!(true), "an honoured waypoint is visited: {ok}");
    assert!(ok["waypoints"][0]["distance_mm"].as_f64().unwrap() <= ok["waypoints"][0]["tolerance_mm"].as_f64().unwrap());
    assert_eq!(ok["waypoints_dropped"].as_u64(), Some(0), "{ok}");
}

/// D4 (reporting) — routing order can wrap a connection around the board (57 mm
/// for pads 13.66 mm apart) with nothing in the report to show it. CORRECT: `route`
/// and every `autoroute` row carry `straight_mm`, `detour_ratio` (= length_mm /
/// straight_mm) and `detour_excessive`, and the text flags an egregious detour.
/// A deliberately wrapped route (a U-shape forced by two waypoints) is flagged; a
/// direct route and the direct autoroute rows are not.
#[test]
fn route_and_autoroute_report_the_detour_ratio() {
    let b = Board::fixture("power_route");
    let wrapped = pcbr_board(&b, "route", &["--from", "P1.1", "--to", "P2.1", "--waypoints", "105,115;115,115", "--json"]).json();
    assert_eq!(wrapped["status"], "connected", "fixture sanity: {wrapped}");
    let (len, straight) = (wrapped["length_mm"].as_f64().unwrap(), wrapped["straight_mm"].as_f64().unwrap_or(0.0));
    assert!((straight - 20.0).abs() < 1e-9, "P1.1-P2.1 are 20 mm apart: {wrapped}");
    let ratio = wrapped["detour_ratio"].as_f64().expect("detour_ratio");
    assert!((ratio - len / straight).abs() < 1e-9, "{wrapped}");
    assert!(ratio >= 2.0, "fixture sanity: the U-shape is a >= 2x detour: {wrapped}");
    assert_eq!(wrapped["detour_excessive"], serde_json::json!(true), "{wrapped}");

    let t = Board::fixture("power_route");
    let text = pcbr_board(&t, "route", &["--from", "P1.1", "--to", "P2.1", "--waypoints", "105,115;115,115"]);
    assert!(text.contains("EGREGIOUS DETOUR"), "text must flag the wrap: {}", text.out());

    let d = Board::fixture("power_route");
    let direct = pcbr_board(&d, "route", &["--from", "P1.1", "--to", "P2.1", "--json"]).json();
    assert_eq!(direct["detour_excessive"], serde_json::json!(false), "{direct}");
    assert!(direct["detour_ratio"].as_f64().unwrap() < 1.1, "{direct}");

    let a = Board::fixture("power_route");
    let ar = pcbr_board(&a, "autoroute", &["--json"]).json();
    assert_eq!(ar["excessive_detours"].as_u64(), Some(0), "{ar}");
    let rows = ar["results"].as_array().expect("results");
    assert!(!rows.is_empty(), "fixture sanity: {ar}");
    for row in rows {
        let r = row["detour_ratio"].as_f64().unwrap_or_else(|| panic!("row lacks detour_ratio: {row}"));
        let expect = row["length_mm"].as_f64().unwrap() / row["straight_mm"].as_f64().unwrap();
        assert!((r - expect).abs() < 1e-9, "{row}");
        assert_eq!(row["detour_excessive"], serde_json::json!(false), "{row}");
    }
}
