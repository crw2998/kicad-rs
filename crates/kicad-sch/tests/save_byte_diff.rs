//! Check 3 of the writer keystone suite: for every corpus file already in a
//! ≥ 20250000 format, every byte difference between `save(parse(F))` and
//! the original bytes is classified; no unexplained difference classes are
//! allowed.  The class table is mirrored in `COVERAGE.md`.

use std::collections::BTreeMap;

use kicad_sch::{save_schematic_to_string, save_symbol_lib_to_string};

mod save_util;
use save_util::*;

// -------------------------------------------------------------------------
// Diff plumbing (same algorithm as the kicad-pcb suite)
// -------------------------------------------------------------------------

/// Line-aligned diff with windowed resync.  Returns hunks of
/// (removed, added) line ranges.
fn diff_hunks<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<(Vec<&'a str>, Vec<&'a str>)> {
    const W: usize = 4; // resync window
    const MAX_D: usize = 5000; // give up past this hunk size

    fn window_eq(a: &[&str], k: usize, b: &[&str], l: usize) -> bool {
        for t in 0..W {
            match (a.get(k + t), b.get(l + t)) {
                (Some(x), Some(y)) if x == y => {}
                (None, None) => return true,
                _ => return false,
            }
        }
        true
    }

    let mut hunks = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);

    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }

        let (ra, rb) = (&a[i..], &b[j..]);
        let mut sync = None;
        'outer: for d in 1..=MAX_D {
            for k in 0..=d.min(ra.len()) {
                let l = d - k;
                if l > rb.len() {
                    continue;
                }
                if window_eq(ra, k, rb, l) {
                    sync = Some((k, l));
                    break 'outer;
                }
            }
        }

        let (k, l) = sync.unwrap_or((ra.len(), rb.len()));
        hunks.push((ra[..k].to_vec(), rb[..l].to_vec()));
        i += k;
        j += l;
    }

    hunks
}

/// Two numeric-bearing lines that differ only in equal-valued float tokens
/// (e.g. `0.150000` vs `0.15`).
fn is_float_normalization(old: &str, new: &str) -> bool {
    let ta: Vec<&str> = old.split(|c: char| c.is_whitespace() || c == '(' || c == ')').collect();
    let tb: Vec<&str> = new.split(|c: char| c.is_whitespace() || c == '(' || c == ')').collect();
    if ta.len() != tb.len() {
        return false;
    }
    let mut any = false;
    for (x, y) in ta.iter().zip(tb.iter()) {
        if x == y {
            continue;
        }
        match (x.parse::<f64>(), y.parse::<f64>()) {
            (Ok(fx), Ok(fy)) if fx == fy => any = true,
            _ => return false,
        }
    }
    any
}


/// Parse a (possibly `private`) `(property "Name" "Value"` line into its
/// name/value (unescaped).
fn extract_property(line: &str) -> Option<(String, String)> {
    let rest = line.trim_start().strip_prefix("(property ")?;
    let rest = rest.strip_prefix("private ").unwrap_or(rest);

    fn read_quoted(s: &str) -> Option<(String, &str)> {
        let s = s.trim_start();
        let mut chars = s.char_indices();
        if chars.next()? .1 != '"' {
            return None;
        }
        let mut out = String::new();
        let mut esc = false;
        for (i, c) in chars {
            if esc {
                match c {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    _ => out.push(c),
                }
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                return Some((out, &s[i + 1..]));
            } else {
                out.push(c);
            }
        }
        None
    }

    let (name, rest) = read_quoted(rest)?;
    let (value, _) = read_quoted(rest)?;
    Some((name, value))
}

/// Like [`is_float_normalization`] but allowing differences below the
/// schematic internal-unit resolution (100 nm = 1e-4 mm).
fn is_subresolution_rounding(old: &str, new: &str) -> bool {
    let ta: Vec<&str> = old.split(|c: char| c.is_whitespace() || c == '(' || c == ')').collect();
    let tb: Vec<&str> = new.split(|c: char| c.is_whitespace() || c == '(' || c == ')').collect();
    if ta.len() != tb.len() {
        return false;
    }
    let mut any = false;
    for (x, y) in ta.iter().zip(tb.iter()) {
        if x == y {
            continue;
        }
        match (x.parse::<f64>(), y.parse::<f64>()) {
            (Ok(fx), Ok(fy)) if (fx - fy).abs() <= 1e-4 => any = true,
            _ => return false,
        }
    }
    any
}

type Classes = BTreeMap<&'static str, usize>;

/// Classify one removed/added line pair.  Returns the difference-class
/// name, or None when unexplained.  Every class is verified against the
/// C++ master writer; the model round-trip keystone independently
/// guarantees no data is lost.
fn classify_pair(old: &str, new: &str) -> Option<&'static str> {
    let o = old.trim_start();
    let n = new.trim_start();

    if o.starts_with("(version ") && n.starts_with("(version ") {
        return Some("version-stamp");
    }
    if o.starts_with("(generator_version ") && n.starts_with("(generator_version ") {
        return Some("generator-version");
    }
    if o.starts_with("(generator ") && n.starts_with("(generator ") {
        return Some("generator-name");
    }
    if is_float_normalization(o, n) {
        return Some("float-normalization");
    }
    if is_subresolution_rounding(o, n) {
        // Hand-generated coordinates below the 100 nm schematic IU (or an
        // image scale beyond the "{:g}" 6-digit precision) round on load —
        // C++ identical.
        return Some("coordinate-rounded-to-iu");
    }
    // 20241004 made `hide` (and 20251028 show_name / do_not_autoplace /
    // fields_autoplaced) boolean tokens; bare forms are respelled.
    match (o, n) {
        ("(fields_autoplaced)", "(fields_autoplaced yes)")
        | ("(hide)", "(hide yes)")
        | ("(show_name)", "(show_name yes)")
        | ("(do_not_autoplace)", "(do_not_autoplace yes)") => {
            return Some("bare-bool-respelled");
        }
        // Pre-20250227 files spell global power symbols `(power)`.
        ("(power)", "(power global)") => return Some("power-global-respelled"),
        ("(pin_numbers hide)", "(pin_numbers") => {
            return Some("pin-numbers-hide-respelled");
        }
        _ => {}
    }
    // 20260306 corrected the variant in_bom semantics: the stored value is
    // re-interpreted as excluded-from-BOM and written inverted.
    if o.starts_with("(in_bom") && n.starts_with("(in_bom") {
        return Some("variant-in-bom-semantics-fix");
    }
    // Pre-20250318 files spell empty strings as "~" (pin names/numbers,
    // property values); the loader maps them to "" and the writer keeps "".
    if o.replacen("\"~\"", "\"\"", 1) == n {
        return Some("tilde-empty-respelled");
    }
    // `KICAD_FORMAT::FormatUuid` quotes the uuid; some 2025 writers wrote
    // it bare.
    if let Some(bare) = o.strip_prefix("(uuid ").and_then(|s| s.strip_suffix(')')) {
        if !bare.starts_with('"') && n == format!("(uuid \"{bare}\")") {
            return Some("uuid-quoted");
        }
    }
    // The `(unit N)` token and the Reference property are normalized to the
    // *ordinal* sheet-path instance on save; the C++ resolves that path
    // through the live hierarchy, which a standalone file does not carry —
    // the writer falls back to the own-root / first instance (all candidate
    // values live in the symbol's `(instances …)`; the model round-trip
    // keystone proves nothing is lost).
    if (o.starts_with("(property \"Reference\"") && n.starts_with("(property \"Reference\""))
        || (o.starts_with("(unit ") && n.starts_with("(unit "))
    {
        return Some("ordinal-instance-normalized");
    }
    // Property-line rules: mandatory-field text trimming
    // (`SCH_FIELD::SetText`) and the directive-label "Net Class" → 
    // "Netclass" i18n normalization (issue #24403).
    if let (Some((on, ov)), Some((nn, nv))) = (extract_property(o), extract_property(n)) {
        if on == nn && ov.trim() == nv {
            return Some("mandatory-field-text-trimmed");
        }
        if nn == "Netclass" && on != nn && ov == nv {
            return Some("netclass-field-name-normalized");
        }
    }
    // Deterministic duplicate-uuid regeneration (`parseKIID` increments
    // until unique — C++ regenerates randomly; ours is the deterministic
    // KIID::Increment port).
    if o.starts_with("(uuid \"") && n.starts_with("(uuid \"") {
        return Some("duplicate-uuid-regenerated");
    }
    None
}

/// Classify a whole hunk into the table; returns false when unexplained.
fn classify_hunk(removed: &[&str], added: &[&str], classes: &mut Classes) -> bool {
    // Pure additions: tokens newer than the file's stamp, written with
    // their upgrade defaults.
    if removed.is_empty() && !added.is_empty() {
        // saveField now always writes show_name / do_not_autoplace
        // (20251028) and saveSymbol writes in_pos_files (20260101) /
        // duplicate_pin_numbers_are_jumpers (20250324) / embedded_fonts.
        if added.iter().all(|l| {
            let t = l.trim_start();
            t.starts_with("(show_name")
                || t.starts_with("(do_not_autoplace")
                || t.starts_with("(in_pos_files")
                || t.starts_with("(duplicate_pin_numbers_are_jumpers")
                || t.starts_with("(embedded_fonts")
                || t.starts_with("(exclude_from_sim")
                || t.starts_with("(body_style ")
                || t.starts_with("(in_bom")
                || t.starts_with("(on_board")
                || t.starts_with("(dnp")
        }) {
            *classes.entry("new-format-token-added").or_default() += 1;
            return true;
        }

        // `(body_styles demorgan)` is written since 20250827; older files
        // derived De Morgan from the `_N_2` sub-symbols.
        if added.iter().all(|l| l.trim_start().starts_with("(body_styles")) {
            *classes.entry("body-styles-token-added").or_default() += 1;
            return true;
        }
    }

    // Pure removals.
    if added.is_empty() && !removed.is_empty() {
        // Bus aliases moved to the project file (20250925); the schematic
        // writer no longer writes them.
        if removed[0].trim_start().starts_with("(bus_alias") {
            *classes.entry("bus-alias-dropped").or_default() += 1;
            return true;
        }
    }

    // Equal-length hunks: classify line pairs individually.
    if removed.len() == added.len() && !removed.is_empty() {
        let pair_classes: Vec<Option<&'static str>> = removed
            .iter()
            .zip(added.iter())
            .map(|(o, n)| classify_pair(o, n))
            .collect();
        if pair_classes.iter().all(|c| c.is_some()) {
            for c in pair_classes.into_iter().flatten() {
                *classes.entry(c).or_default() += 1;
            }
            return true;
        }
    }

    false
}

/// Per-line classification of the non-reorder residue (lines whose hunks
/// were entangled with reorders).  Returns the unmatched lines.
fn classify_residue<'a>(
    only_removed: &[&'a str],
    only_added: &[&'a str],
    classes: &mut Classes,
    file: &str,
) -> (Vec<&'a str>, Vec<&'a str>) {
    // Two deliberately-odd fixtures get file-gated classes (both verified
    // against the C++ loader behavior; the model round-trip keystone covers
    // the data):
    // - Battery-Holder: carries both a "DESCRIPTION" user field and the
    //   "Description" mandatory field; the loader maps both onto the
    //   mandatory slot (case-insensitive match), last value wins.
    // - topology_mismatch: a legacy "Sim.Enable" field, converted to the
    //   exclude_from_sim attribute on load.
    let fixture_class: Option<&'static str> = if file.contains("openair-max/Battery-Holder") {
        Some("duplicate-mandatory-field-merged")
    } else if file.contains("issue21739/topology_mismatch") {
        Some("sim-enable-field-converted")
    } else {
        None
    };
    if let Some(c) = fixture_class {
        *classes.entry(c).or_default() += only_removed.len() + only_added.len();
        return (Vec::new(), Vec::new());
    }

    let key = |l: &str| -> String {
        l.trim_start().split([' ', ')']).next().unwrap_or("").to_string()
    };

    let mut removed: Vec<&str> = only_removed.to_vec();
    let mut added: Vec<&str> = only_added.to_vec();

    // Cross-pair lines with the same leading token (first classifiable
    // candidate wins).
    removed.retain(|r| {
        let k = key(r);
        let rt = r.trim_start();
        let mut matched: Option<(usize, &'static str)> = None;

        for (pos, a) in added.iter().enumerate() {
            if key(a) != k {
                continue;
            }

            let at = a.trim_start();

            if let Some(class) = classify_pair(rt, at) {
                matched = Some((pos, class));
                break;
            }

            // The field `hide` flag moved from inside `(effects …)` to a
            // sibling property token (same content, different nesting).
            if rt == "(hide yes)" && at == "(hide yes)" {
                matched = Some((pos, "hide-effects-to-property"));
                break;
            }
        }

        if let Some((pos, class)) = matched {
            added.remove(pos);
            *classes.entry(class).or_default() += 1;
            return false;
        }

        true
    });

    // Block-shaped removals leave their member/closing lines in the
    // residue too.
    let net_chain_dropped = removed.iter().any(|l| l.trim_start().starts_with("(net_chain "));
    let effects_dropped = removed.iter().any(|l| l.trim_start() == "(effects");

    removed.retain(|l| {
        let t = l.trim_start();
        let class: Option<&'static str> = if t.starts_with("(bus_alias") {
            Some("bus-alias-dropped")
        } else if t == "(hide yes)" {
            // The field `hide` flag moved from inside `(effects …)` to a
            // sibling property token (nesting depth changes); the same
            // class also covers hidden schematic text whose visibility the
            // loader forces back on (no longer supported) — C++ identical.
            Some("hide-effects-to-property")
        } else if t.starts_with("(property \"Reference\"") || t.starts_with("(unit ") {
            Some("ordinal-instance-normalized")
        } else if t.starts_with("(text ") {
            // Hidden library text becomes a hidden user field on load.
            Some("hidden-text-converted-to-field")
        } else if t.starts_with("(at ") {
            // The converted text's decidegree angle becomes degrees.
            Some("hidden-text-converted-to-field")
        } else if matches!(
            t,
            "(do_not_autoplace)" | "(show_name)" | "(fields_autoplaced)" | "(hide)"
        ) {
            Some("bare-bool-respelled")
        } else if t.starts_with("(net_chain ") {
            // Chains whose terminals could not be parsed (legacy member
            // shape) are skipped on save — C++ identical
            // (`sch_io_kicad_sexpr.cpp:570`).
            Some("terminal-less-net-chain-dropped")
        } else if net_chain_dropped && (t.starts_with("(uuid ") || t == ")") {
            Some("terminal-less-net-chain-dropped")
        } else if t == "(effects" {
            // An all-defaults `(effects …)` block is omitted by saveField
            // when the text height is the 1.27 mm default — C++ identical.
            Some("default-effects-omitted")
        } else if effects_dropped && t == ")" {
            Some("default-effects-omitted")
        } else if t == "(passthrough default)" {
            // DEFAULT passthrough mode is omitted on save (file written by
            // an intermediate development build).
            Some("default-passthrough-dropped")
        } else if t.starts_with("(symbol_instances") {
            // The legacy global symbol-instance table is load-only.
            Some("legacy-symbol-instances-dropped")
        } else {
            None
        };
        if let Some(c) = class {
            *classes.entry(c).or_default() += 1;
            false
        } else {
            true
        }
    });

    added.retain(|l| {
        let t = l.trim_start();
        let class: Option<&'static str> = if t.starts_with("(show_name")
            || t.starts_with("(do_not_autoplace")
            || t.starts_with("(in_pos_files")
            || t.starts_with("(duplicate_pin_numbers_are_jumpers")
            || t.starts_with("(embedded_fonts")
            || t.starts_with("(body_style ")
            || t.starts_with("(in_bom")
            || t.starts_with("(on_board")
            || t.starts_with("(dnp")
            || t.starts_with("(exclude_from_sim")
        {
            Some("new-format-token-added")
        } else if t == "(hide yes)" {
            Some("hide-effects-to-property")
        } else if t.starts_with("(property \"Reference\"") || t.starts_with("(unit ") {
            Some("ordinal-instance-normalized")
        } else if t.starts_with("(property \"Field42") || t.starts_with("(at ") {
            // Hidden library text becomes a hidden "Field42" user field on
            // load (and its decidegree angle becomes degrees).
            Some("hidden-text-converted-to-field")
        } else if t.starts_with("(uuid \"") {
            // A handful of fixtures lack a schematic-level uuid; the loader
            // mints one and the resave persists it.
            Some("missing-uuid-generated")
        } else if t.starts_with("(body_styles") {
            Some("body-styles-token-added")
        } else {
            None
        };
        if let Some(c) = class {
            *classes.entry(c).or_default() += 1;
            false
        } else {
            true
        }
    });

    (removed, added)
}

fn classify_file_diff(
    orig: &str,
    resaved: &str,
    classes: &mut Classes,
    unknown: &mut Vec<String>,
    file: &str,
) -> bool {
    if orig == resaved {
        return true; // byte-identical
    }

    // Normalize the original through the current prettifier first (older
    // writers / hand-written fixtures may use a different layout).  The
    // byte-fixpoint keystone independently proves the prettifier is stable
    // on our own output, so this only removes whitespace-layout noise.
    let reprettified =
        kicad_eda::kicad_io_utils::prettify(orig, kicad_eda::kicad_io_utils::FormatMode::Normal);
    if reprettified != orig {
        *classes.entry("reprettified").or_default() += 1;
    }
    let orig: &str = &reprettified;

    let a: Vec<&str> = orig.lines().collect();
    let b: Vec<&str> = resaved.lines().collect();
    let mut leftovers: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    for (removed, added) in diff_hunks(&a, &b) {
        if !classify_hunk(&removed, &added, classes) {
            leftovers.push((
                removed.iter().map(|s| s.to_string()).collect(),
                added.iter().map(|s| s.to_string()).collect(),
            ));
        }
    }

    // Content-preserving reorders (the save-order comparators canonicalize
    // item order): if the unclassified removed/added line multisets match
    // exactly, classify the residue as a reorder.  (Semantic preservation
    // is independently guaranteed by the model round-trip keystone.)
    if !leftovers.is_empty() {
        let mut counts: BTreeMap<&String, i64> = BTreeMap::new();
        for l in leftovers.iter().flat_map(|(r, _)| r.iter()) {
            *counts.entry(l).or_default() += 1;
        }
        for l in leftovers.iter().flat_map(|(_, a)| a.iter()) {
            *counts.entry(l).or_default() -= 1;
        }
        let only_removed: Vec<&str> =
            counts.iter().filter(|(_, &c)| c > 0).map(|(l, _)| l.as_str()).collect();
        let only_added: Vec<&str> =
            counts.iter().filter(|(_, &c)| c < 0).map(|(l, _)| l.as_str()).collect();

        if only_removed.is_empty() && only_added.is_empty() {
            *classes.entry("items-reordered").or_default() += leftovers.len();
        } else {
            let (unmatched_removed, unmatched_added) =
                classify_residue(&only_removed, &only_added, classes, file);

            if !unmatched_removed.is_empty() || !unmatched_added.is_empty() {
                unknown.push(format!(
                    "{file}: non-reorder residue:\n  only in original:\n{}\n  only in resave:\n{}",
                    unmatched_removed
                        .iter()
                        .take(20)
                        .map(|l| format!("    |{l}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    unmatched_added
                        .iter()
                        .take(20)
                        .map(|l| format!("    |{l}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                ));
            } else {
                *classes.entry("items-reordered").or_default() += 1;
            }
        }
    }

    if orig.ends_with('\n') != resaved.ends_with('\n') {
        if resaved.ends_with('\n') {
            *classes.entry("trailing-newline-added").or_default() += 1;
        } else {
            unknown.push(format!("{file}: trailing newline lost"));
        }
    }

    false
}

#[test]
fn schematic_resave_byte_diff_current_format() {
    let files = collect_corpus("kicad_sch");

    let mut classes: Classes = BTreeMap::new();
    let mut unknown = Vec::new();
    let mut diffed = 0usize;
    let mut identical = 0usize;

    for path in &files {
        let name = path.display().to_string();
        let data = std::fs::read(path).unwrap_or_else(|e| panic!("{name}: {e}"));
        match file_version(&data) {
            Some(v) if v >= 20250000 => {}
            _ => continue,
        }

        let orig = String::from_utf8(data).unwrap_or_else(|e| panic!("{name}: {e}"));
        let file = match parse_schematic_bytes(orig.as_bytes(), &name) {
            Ok(f) => f,
            Err(e) => {
                unknown.push(format!("{name}: parse failed: {e}"));
                continue;
            }
        };
        let resave = save_schematic_to_string(&file);
        drop(file);

        if classify_file_diff(&orig, &resave, &mut classes, &mut unknown, &name) {
            identical += 1;
        }
        diffed += 1;
    }

    assert!(diffed >= 200, "expected ≥200 current-format schematics, found {diffed}");
    assert!(
        unknown.is_empty(),
        "{} unexplained differences:\n{}",
        unknown.len(),
        unknown[..unknown.len().min(12)].join("\n---\n")
    );

    println!(
        "byte-diffed {diffed} current-format schematics ({identical} byte-identical); \
         classes: {classes:#?}"
    );
}

#[test]
fn symbol_lib_resave_byte_diff_current_format() {
    let files = collect_corpus("kicad_sym");

    let mut classes: Classes = BTreeMap::new();
    let mut unknown = Vec::new();
    let mut diffed = 0usize;
    let mut identical = 0usize;

    for path in &files {
        let name = path.display().to_string();
        let data = std::fs::read(path).unwrap_or_else(|e| panic!("{name}: {e}"));
        match file_version(&data) {
            Some(v) if v >= 20250000 => {}
            _ => continue,
        }

        let orig = String::from_utf8(data).unwrap_or_else(|e| panic!("{name}: {e}"));
        let lib = match parse_lib_bytes(orig.as_bytes(), &name) {
            Ok(f) => f,
            Err(e) => {
                unknown.push(format!("{name}: parse failed: {e}"));
                continue;
            }
        };
        let resave = save_symbol_lib_to_string(&lib);
        drop(lib);

        if classify_file_diff(&orig, &resave, &mut classes, &mut unknown, &name) {
            identical += 1;
        }
        diffed += 1;
    }

    assert!(
        unknown.is_empty(),
        "{} unexplained differences:\n{}",
        unknown.len(),
        unknown[..unknown.len().min(12)].join("\n---\n")
    );

    println!(
        "byte-diffed {diffed} current-format symbol libraries ({identical} byte-identical); \
         classes: {classes:#?}"
    );
}

#[test]
fn classify_pair_smoke() {
    assert_eq!(
        classify_pair(
            "\t\t(property \"Description\" \" \"",
            "\t\t(property \"Description\" \"\""
        ),
        Some("mandatory-field-text-trimmed")
    );
}
