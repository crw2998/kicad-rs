//! §38 — the board's sibling `.kicad_dru` (KiCad custom design rules) binds in
//! pcbr exactly where the `.kicad_pro` does: `drc` reports violations governed
//! by its rules and names the file, and `route` shoves to the rule clearance,
//! not just the netclass clearance. A broken rule file stops the command with
//! the engine's message instead of being silently ignored.
//!
//! Fixture `custom_rules`: PWR pads P1 (100,100) and P2 (120,100); a SIG pad
//! S1 sits at (110,100.6), right across the straight P1→P2 path, so the route
//! must detour around it. Net classes: HV = {PWR}, LV = {SIG}, both 0.2 mm.
//! The rule file asks 4 mm between HV and LV — deliberately more than the PNS
//! node's 0.8 mm default query radius, which the router used to keep (it never
//! set the world's max clearance), letting the optimizer pull the line in to
//! ~1 mm from S1.

mod common;
use common::*;

const RULES: &str = "(version 1)\n\
(rule \"HV to LV\" (condition \"A.NetClass == 'HV' && B.NetClass == 'LV'\") (constraint clearance (min 4mm)))\n";

const RULE_FILE: &str = "board.kicad_dru";

/// S1's pad: 1 x 1 mm centred at (110, 100.6).
const S1: (f64, f64, f64, f64) = (109.5, 100.1, 110.5, 101.1);

fn setup() -> Board {
    let b = Board::fixture("custom_rules");
    for (class, net) in [("HV", "PWR"), ("LV", "SIG")] {
        let r = pcbr_board(&b, "netclass", &["--class", class, "--nets", net, "--clearance", "0.2"]);
        assert!(r.ok(), "netclass {class}: {}", r.out());
    }
    b
}

fn write_rules(b: &Board, text: &str) {
    std::fs::write(b.dir().join(RULE_FILE), text).expect("write rule file");
}

fn route_pwr(b: &Board) -> Run {
    pcbr_board(b, "route", &["--from", "P1.1", "--to", "P2.1", "--layer", "F.Cu", "--width", "0.25", "--json"])
}

/// Edge-to-edge gap (mm) between the board's F.Cu tracks and S1's pad.
fn min_track_gap_to_s1(b: &Board) -> f64 {
    let text = b.text();
    let mut best = f64::INFINITY;
    for seg in text.split("(segment").skip(1) {
        let nums = |key: &str, n: usize| -> Vec<f64> {
            let i = seg.find(key).unwrap_or_else(|| panic!("segment without {key}: {seg}"));
            seg[i + key.len()..]
                .split(|c: char| c == ')' || c.is_whitespace())
                .filter(|t| !t.is_empty())
                .take(n)
                .map(|t| t.parse::<f64>().expect("number"))
                .collect()
        };
        let (a, e) = (nums("(start ", 2), nums("(end ", 2));
        let w = nums("(width ", 1)[0];
        best = best.min(seg_rect_distance((a[0], a[1]), (e[0], e[1]), S1) - w / 2.0);
    }
    best
}

/// Distance from segment `p`-`q` to an axis-aligned rect (0 if they touch).
fn seg_rect_distance(p: (f64, f64), q: (f64, f64), r: (f64, f64, f64, f64)) -> f64 {
    let point_rect = |x: f64, y: f64| {
        let dx = (r.0 - x).max(0.0).max(x - r.2);
        let dy = (r.1 - y).max(0.0).max(y - r.3);
        (dx * dx + dy * dy).sqrt()
    };
    // Dense sampling is exact enough for a 0.01 mm assertion margin.
    let n = 4000;
    (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            point_rect(p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t)
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn route_keeps_the_rule_clearance_and_drc_names_the_rule_file() {
    let b = setup();
    write_rules(&b, RULES);
    let r = route_pwr(&b);
    assert!(r.ok(), "route with rules: {}", r.out());
    let gap = min_track_gap_to_s1(&b);
    assert!(gap >= 4.0 - 0.01, "route must keep the 4 mm rule clearance from S1, got {gap:.3} mm");

    let d = pcbr_board(&b, "drc", &["--quick", "--json"]).json();
    assert_eq!(d["rules"]["rule_file"].as_str(), Some(RULE_FILE), "{d:#}");
    assert_eq!(d["by_type"]["clearance"].as_i64().unwrap_or(0), 0, "{d:#}");
}

#[test]
fn without_rules_the_route_hugs_the_netclass_clearance_and_drc_then_flags_it() {
    let b = setup();
    let r = route_pwr(&b);
    assert!(r.ok(), "route without rules: {}", r.out());
    let gap = min_track_gap_to_s1(&b);
    assert!(gap < 1.0, "with only the 0.2 mm netclasses the detour should hug S1, got {gap:.3} mm");

    let d = pcbr_board(&b, "drc", &["--quick", "--json"]).json();
    assert!(d["rules"]["rule_file"].is_null(), "{d:#}");

    // Adding the rule file afterwards turns the same copper into violations
    // governed by the named rule.
    write_rules(&b, RULES);
    let d = pcbr_board(&b, "drc", &["--quick", "--json"]).json();
    assert_eq!(d["rules"]["rule_file"].as_str(), Some(RULE_FILE), "{d:#}");
    let n = d["by_rule"]["clearance: HV to LV"].as_i64().unwrap_or(0);
    assert!(n >= 1, "drc must report clearance rows governed by 'HV to LV': {d:#}");
    let rows = d["violations"].as_array().expect("violations");
    assert!(
        rows.iter().any(|v| v["type"] == "clearance" && v["rule"] == "HV to LV"),
        "{d:#}"
    );
    let text = pcbr_board(&b, "drc", &["--quick"]);
    assert!(text.contains(RULE_FILE), "text drc must name the rule file: {}", text.out());
}

#[test]
fn a_broken_rule_file_fails_loudly() {
    let b = setup();
    write_rules(&b, "(version 1)\n(rule \"x\" (condition \"A.NoSuchFunc('y')\") (constraint clearance (min 1mm)))\n");
    for args in [&["--quick", "--json"][..], &[][..]] {
        let r = pcbr_board(&b, "drc", args);
        assert!(!r.ok(), "a bad rule file must fail drc: {}", r.out());
        assert!(r.out().contains("NoSuchFunc"), "the engine's message must be shown: {}", r.out());
        assert!(r.out().contains(RULE_FILE), "the rule file must be named: {}", r.out());
    }
    let r = route_pwr(&b);
    assert!(!r.ok() && r.out().contains("NoSuchFunc"), "route must refuse too: {}", r.out());
}
