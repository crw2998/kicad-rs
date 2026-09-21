//! Regression tests — group M2 of the round-6 fix wave: **the help surface**
//! (round-3 finding R3-20, re-reported in round 4), plus the `zones --net`
//! flag that was accepted and ignored.
//!
//! R3-20, as the field agents wrote it up:
//!
//! - smoke555 (r3): "`pcbr route --help | head -3` prints the *global* help
//!   from line 1. Same for `place --help`. To read the ~40 lines about
//!   `route`'s waypoint legs I had to dump it to a file and `sed -n
//!   '200,300p'` it." And an unknown command printed its error followed by the
//!   whole manual, "so a typo buries the error message under 700 lines".
//! - rp2040 (r4): "~1170 lines of flat text… no index and no topic list, so the
//!   practical way to read it is `pcbr --help | sed -n 'A,Bp'` in five chunks
//!   (the first attempt to page it blew the 29 KB tool-output limit)."
//!
//! The content was never the problem — round-4 agents called it accurate and
//! authoritative. ACCESS was. So the manual is now a table of `Section`s keyed
//! by topic, and:
//!
//! - `pcbr <cmd> --help` prints that command's section and nothing else;
//! - `pcbr --help` prints a grouped INDEX (one line per command) ~4 KB;
//! - `pcbr --help --all` still prints the whole manual, verbatim, for grepping;
//! - `pcbr --help --json` gives a scripted consumer the topic list;
//! - an unknown command prints the ERROR FIRST, then the command names only.
//!
//! The load-bearing test here is
//! [`help_index_covers_every_dispatched_command`]: it parses the `match
//! cmd.as_str()` arms out of `src/main.rs` and requires every one of them to be
//! in the index and to answer `--help`. The index and the dispatch table cannot
//! drift apart without the suite going red.
//!
//! Against the pre-fix binary (`PCBR_BIN=…`) every test in the "R3-20" half
//! fails; they pass against the fixed one.

mod common;

use common::*;
use std::collections::BTreeSet;

/// The tool-output ceiling an agent hit trying to page `--help` (r4/rp2040).
/// Every DEFAULT help form must fit well inside it.
const TOOL_OUTPUT_LIMIT: usize = 29 * 1024;

fn help(args: &[&str]) -> Run {
    // `--help` needs no board, but the harness runs everything in a temp dir.
    pcbr(&Board::fixture("power_route"), args)
}

/// The distinct command names appearing on a `  pcbr <cmd> …` synopsis line.
fn synopsis_commands(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("  pcbr "))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

// ===========================================================================
// R3-20 — `<cmd> --help` prints only that command
// ===========================================================================

/// The headline repro: `route --help` used to print the global manual, so the
/// first three lines were the banner and route's own text started ~200 lines
/// down. It must now lead with `route` and must NOT carry `autoroute`'s
/// section (the two are adjacent in the manual and were always read together).
#[test]
fn command_help_prints_only_that_command() {
    let r = help(&["route", "--help"]);
    assert!(r.ok(), "`route --help` must exit 0:\n{}", r.out());

    let head: Vec<&str> = r.stdout.lines().take(3).collect();
    assert!(
        head[0].starts_with("pcbr route"),
        "`route --help | head -3` must open on route, not the global banner: {head:?}"
    );
    assert!(
        head.iter().any(|l| l.starts_with("  pcbr route ")),
        "route's synopsis must be in the first three lines: {head:?}"
    );

    // Its own content is there…
    for needle in ["--waypoint-leg", "--max-detour", "PNS shove"] {
        assert!(r.stdout.contains(needle), "route --help must document {needle}");
    }
    // …and no neighbour's is.
    assert_eq!(
        synopsis_commands(&r.stdout),
        BTreeSet::from(["route".to_string()]),
        "`route --help` must contain no other command's synopsis"
    );
    assert!(
        !r.stdout.contains("PLACEMENT WORKFLOW"),
        "`route --help` must not drag in the guide sections"
    );

    // The same, from the other side: `place --help` (smoke555's second case).
    let p = help(&["place", "--help"]);
    assert!(p.ok(), "{}", p.out());
    assert!(p.stdout.lines().next().unwrap().starts_with("pcbr place"));
    assert!(
        !p.stdout.contains("  pcbr route "),
        "`place --help` must not print route's section"
    );
}

/// Every command answers `--help` with ITS section: exit 0, small, and no
/// unrelated command's synopsis. Aliases answer too, and a couple of sections
/// are legitimately shared (`via --remove` also documents `remove-via`;
/// `tags`/`history` are one listing) — those pairings are named explicitly so
/// a NEW accidental leak still fails.
#[test]
fn every_command_help_is_scoped_and_small() {
    let shared: &[(&str, &[&str])] = &[
        ("via", &["via"]),
        ("remove-via", &["via"]),
        ("tags", &["tags", "history"]),
        ("history", &["tags", "history"]),
    ];
    let index = help(&["--help", "--json"]).json();
    let cmds = index["commands"].as_array().expect("commands[]").clone();
    assert!(cmds.len() > 40, "the index looks truncated: {} commands", cmds.len());

    for c in &cmds {
        let name = c["name"].as_str().unwrap();
        let mut names = vec![name.to_string()];
        for a in c["aliases"].as_array().unwrap() {
            names.push(a.as_str().unwrap().to_string());
        }
        for n in &names {
            let r = help(&[n, "--help"]);
            assert!(r.ok(), "`{n} --help` must exit 0:\n{}", r.out());
            assert!(
                r.stdout.len() < TOOL_OUTPUT_LIMIT,
                "`{n} --help` is {} bytes, over the {TOOL_OUTPUT_LIMIT}-byte tool limit",
                r.stdout.len()
            );
            assert!(
                r.stdout.starts_with(&format!("pcbr {name} — ")),
                "`{n} --help` must open with the command and its one-liner:\n{}",
                r.stdout.lines().next().unwrap_or("")
            );
            let allowed: BTreeSet<String> = shared
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.iter().map(|s| s.to_string()).collect())
                .unwrap_or_else(|| names.iter().cloned().collect());
            let seen = synopsis_commands(&r.stdout);
            assert!(
                seen.is_subset(&allowed),
                "`{n} --help` leaks another command's section: saw {seen:?}, allowed {allowed:?}"
            );
            assert!(
                r.stdout.contains("see also:"),
                "`{n} --help` must point back at the global help"
            );
        }
    }
}

// ===========================================================================
// R3-20 — the global help is an index, and the manual is still reachable
// ===========================================================================

/// `pcbr --help` is a topic list an agent can read in one tool call, and every
/// command in it is one line with a summary.
#[test]
fn global_help_is_an_index_that_fits_one_tool_call() {
    let r = help(&["--help"]);
    assert!(r.ok(), "{}", r.out());
    assert!(
        r.stdout.len() < TOOL_OUTPUT_LIMIT,
        "`pcbr --help` is {} bytes; it must fit the {TOOL_OUTPUT_LIMIT}-byte tool limit",
        r.stdout.len()
    );
    assert!(r.stdout.contains("commands:"), "the index must be labelled:\n{}", r.stdout);
    for needle in ["pcbr <command> --help", "--help --all", "--help --json"] {
        assert!(r.stdout.contains(needle), "the index must say how to get more: {needle}");
    }
    // It is an INDEX, not the manual: no command's body text.
    assert!(
        !r.stdout.contains("PLACEMENT WORKFLOW"),
        "the default `--help` must not print the manual"
    );
    // Every indexed command carries a one-line summary next to its name.
    let index = help(&["--help", "--json"]).json();
    for c in index["commands"].as_array().unwrap() {
        let (name, summary) = (c["name"].as_str().unwrap(), c["summary"].as_str().unwrap());
        assert!(!summary.is_empty(), "{name} has no summary");
        assert!(
            r.stdout.contains(&format!("    {name:<17}{summary}")),
            "the index must list `{name}` with its summary"
        );
    }
}

/// Agents grep the manual, so `--all` must still produce it whole — and the
/// sections must be the same text the per-command form prints.
#[test]
fn help_all_still_prints_the_whole_manual() {
    let all = help(&["--help", "--all"]);
    assert!(all.ok(), "{}", all.out());
    let index = help(&["--help"]).stdout;
    assert!(
        all.stdout.len() > 4 * index.len(),
        "`--help --all` ({} bytes) must be the full manual, not the index",
        all.stdout.len()
    );
    assert!(all.stdout.contains("PLACEMENT WORKFLOW"), "the guides belong to --all");
    // Every per-command section appears verbatim inside --all.
    for cmd in ["route", "autoroute", "place-check", "zones"] {
        let one = help(&[cmd, "--help"]).stdout;
        let body = one
            .split_once("\n\n")
            .expect("a title line then the body")
            .1
            .split("\nsee also:")
            .next()
            .unwrap()
            .to_string();
        assert!(
            all.stdout.contains(body.trim_end()),
            "`{cmd} --help`'s body must be the manual's own text"
        );
    }
    // And `grep -n '^  pcbr '` still builds a table of contents (rp2040 did
    // exactly this by hand).
    assert!(
        synopsis_commands(&all.stdout).len() > 40,
        "the manual must keep its greppable `  pcbr <cmd>` synopsis lines"
    );
}

/// `--help --json`: the topic list for a scripted consumer.
#[test]
fn help_json_is_machine_readable_and_matches_the_text_index() {
    let j = help(&["--help", "--json"]);
    assert!(j.ok(), "{}", j.out());
    let v = j.json();
    let guides = v["guides"].as_array().expect("guides[]");
    assert!(!guides.is_empty(), "the guide topics must be listed too");
    for g in guides {
        let name = g["name"].as_str().unwrap();
        let r = help(&["help", name]);
        assert!(r.ok(), "`pcbr help {name}` must work: {}", r.out());
        assert!(r.stdout.len() > 200, "`pcbr help {name}` printed nothing useful");
    }
    for c in v["commands"].as_array().unwrap() {
        assert_eq!(
            c["help"].as_str().unwrap(),
            format!("pcbr {} --help", c["name"].as_str().unwrap()),
            "each row must say how to read its section"
        );
    }
}

// ===========================================================================
// R3-20 — an unknown command must not bury its own error
// ===========================================================================

/// smoke555: "`pcbr outline` printed its error and then the whole manual, so a
/// typo buries the error message under 700 lines." The error is now the first
/// line, and what follows is the command NAMES, not their documentation.
#[test]
fn an_unknown_command_leads_with_the_error() {
    for args in [&["frobnicate"][..], &["outlin"][..], &["outlin", "--help"][..]] {
        let r = pcbr(&Board::fixture("power_route"), args);
        assert_eq!(r.status, 2, "`pcbr {}` must exit 2:\n{}", args.join(" "), r.out());
        let first = r.stderr.lines().next().unwrap_or("");
        assert!(
            first.starts_with("pcbr: unknown command '"),
            "the ERROR must be the first line of `pcbr {}`, got {first:?}",
            args.join(" ")
        );
        assert!(
            r.stderr.lines().take(4).any(|l| l.contains(args[0])),
            "the offending word must be visible in the first few lines"
        );
        assert!(
            r.stderr.len() < 1200,
            "`pcbr {}` printed {} bytes of error; it must not print the manual",
            args.join(" "),
            r.stderr.len()
        );
        assert!(
            !r.out().contains("PLACEMENT WORKFLOW") && !r.out().contains("WRITE SAFETY:"),
            "an unknown command must not print the manual"
        );
        // The names are still there, so the next command can be the right one.
        assert!(r.stderr.contains("commands:") && r.stderr.contains("outline"));
    }
    // A near miss gets a suggestion.
    let r = pcbr(&Board::fixture("power_route"), &["outlin"]);
    assert!(
        r.stderr.contains("did you mean 'outline'"),
        "a one-character typo should be named:\n{}",
        r.stderr
    );
}

// ===========================================================================
// The anti-drift test: the index IS the dispatch table
// ===========================================================================

/// Parse `main`'s `match cmd.as_str()` arms straight out of the source and
/// require every dispatched name to be indexed, documented and reachable —
/// and every indexed name to be dispatched. A new subcommand that forgets its
/// help row fails here, which is the whole point: a prose check would not.
#[test]
fn help_index_covers_every_dispatched_command() {
    let src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"),
    )
    .expect("read src/main.rs");
    let body = src
        .split_once("    match cmd.as_str() {")
        .expect("main's dispatch match")
        .1
        .split_once("\n    }")
        .expect("end of the dispatch match")
        .0;

    let mut dispatched: BTreeSet<String> = BTreeSet::new();
    for line in body.lines() {
        let Some((pat, _)) = line.split_once("=>") else { continue };
        let pat = pat.trim();
        if !pat.starts_with('"') {
            continue;
        }
        for lit in pat.split('|') {
            let lit = lit.trim().trim_matches('"');
            if !lit.is_empty() && !lit.starts_with('-') && lit != "help" {
                dispatched.insert(lit.to_string());
            }
        }
    }
    assert!(
        dispatched.len() > 40,
        "the dispatch match did not parse ({} arms found)",
        dispatched.len()
    );

    let index = help(&["--help", "--json"]).json();
    let mut indexed: BTreeSet<String> = BTreeSet::new();
    for c in index["commands"].as_array().unwrap() {
        indexed.insert(c["name"].as_str().unwrap().to_string());
        for a in c["aliases"].as_array().unwrap() {
            indexed.insert(a.as_str().unwrap().to_string());
        }
    }

    let missing: Vec<&String> = dispatched.difference(&indexed).collect();
    assert!(
        missing.is_empty(),
        "these subcommands are dispatched by main.rs but missing from `pcbr --help`: {missing:?}"
    );
    let phantom: Vec<&String> = indexed.difference(&dispatched).collect();
    assert!(
        phantom.is_empty(),
        "these names are in `pcbr --help` but dispatched by nothing: {phantom:?}"
    );

    // …and each one actually resolves to a section.
    let text = help(&["--help"]).stdout;
    for name in &dispatched {
        assert!(
            help(&[name, "--help"]).ok(),
            "`pcbr {name} --help` must print a section"
        );
        assert!(text.contains(name), "`pcbr --help` must name `{name}`");
    }
}

// ===========================================================================
// M2b — `zones --net` was accepted and silently ignored
// ===========================================================================

/// `Args::parse(rest, &["board", "net"], …)` registered `--net` for `zones`
/// and nothing read it, so `zones --net GND` answered with EVERY zone on the
/// board. That is the one failure mode this CLI cannot afford: a silent wrong
/// answer. It filters now, keeps the board-wide `index` (the handle `zone
/// --index N` takes), and refuses an unknown net name.
#[test]
fn zones_net_filters_instead_of_being_ignored() {
    let b = Board::fixture("power_route");
    assert!(pcbr_board(&b, "zone", &["--net", "PWR", "--layer", "F.Cu", "--full-board"]).ok());
    assert!(pcbr_board(&b, "zone", &["--net", "SIG", "--layer", "B.Cu", "--full-board"]).ok());

    let all = pcbr_board(&b, "zones", &["--json"]).json();
    assert_eq!(all["count"].as_u64(), Some(2), "fixture sanity: {all}");

    let pwr = pcbr_board(&b, "zones", &["--net", "PWR", "--json"]).json();
    assert_eq!(
        pwr["count"].as_u64(),
        Some(1),
        "`zones --net PWR` must return only PWR's zone, not all {}: {pwr}",
        all["count"]
    );
    let rows = pwr["zones"].as_array().unwrap();
    assert_eq!(rows[0]["net"].as_str(), Some("PWR"));
    assert_eq!(pwr["net_filter"].as_str(), Some("PWR"), "the filter must be echoed: {pwr}");
    assert_eq!(pwr["total_zones"].as_u64(), Some(2), "the unfiltered total must survive");

    // The index is the `zone --index N` handle, so it must NOT be renumbered.
    let sig = pcbr_board(&b, "zones", &["--net", "SIG", "--json"]).json();
    let sig_row = &sig["zones"].as_array().unwrap()[0];
    assert_eq!(sig["count"].as_u64(), Some(1), "{sig}");
    let unfiltered_index = all["zones"]
        .as_array()
        .unwrap()
        .iter()
        .find(|z| z["net"] == "SIG")
        .expect("SIG zone in the unfiltered listing")["index"]
        .clone();
    assert_eq!(
        sig_row["index"], unfiltered_index,
        "a filtered row must keep the board-wide index `zone --index N` takes"
    );

    // Text form says what it filtered to.
    let t = pcbr_board(&b, "zones", &["--net", "PWR"]);
    assert!(t.ok() && t.stdout.contains("on net PWR"), "{}", t.out());
    assert!(!t.stdout.contains("net=SIG"), "the text form must filter too:\n{}", t.stdout);

    // An unknown net is an error, not an empty list.
    let bad = pcbr_board(&b, "zones", &["--net", "NOPE", "--json"]);
    assert_eq!(bad.status, 2, "an unknown net must fail loudly:\n{}", bad.out());
    assert!(bad.out().contains("NOPE"), "{}", bad.out());

    // A real net that simply has no zone is an empty listing, not the board.
    let none = pcbr_board(&b, "zones", &["--net", "0", "--json"]).json();
    assert_eq!(none["count"].as_u64(), Some(0), "no zone is on net 0: {none}");
    assert_eq!(none["total_zones"].as_u64(), Some(2), "{none}");
}
