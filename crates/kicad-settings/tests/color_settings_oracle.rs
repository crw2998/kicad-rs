//! Oracle tests for the COLOR_SETTINGS port.
//!
//! 1. Builtin-theme oracle: scrape `common/settings/builtin_color_themes.h` (and the
//!    `colorRefs()` named-color table in `common/gal/color4d.cpp`) from the KiCad
//!    C++ checkout at test time and require zero mismatches against the Rust data
//!    tables, so the port cannot drift.
//! 2. Stock-theme oracle: every color theme JSON discoverable on this machine
//!    (KiCad 9.0.2 as installed ships NO stock theme files — the two builtin themes
//!    are compiled in — so the corpus is the gui-parity rig's theme files plus any
//!    user themes) must round-trip byte-equal through our serializer, and GetColor
//!    for every registered layer must equal the file's value or the default.
//! 3. M0-capture theme check: the gui-parity config template pins
//!    `appearance.color_theme` = `_builtin_default` and ships an empty `colors/`
//!    directory, so the reference captures used the builtin "KiCad Default" theme.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use kicad_settings::builtin_color_themes::{
    classic_theme, css, default_theme, named_color, with_alpha, S_COPPER_COLORS, S_USER_COLORS,
};
use kicad_settings::color4d::Color4d;
use kicad_settings::color_settings::{
    color_map_param_entries, create_builtin_color_settings, ColorSettings, COLORS_SCHEMA_VERSION,
    COLOR_BUILTIN_DEFAULT,
};
use kicad_settings::layer_ids::layer_id_by_cpp_name;

fn kicad_src() -> PathBuf {
    PathBuf::from(std::env::var("KICAD_SRC").unwrap_or_else(|_| "/root/workspace/kicad".to_owned()))
}

// ---------------------------------------------------------------------------
// C++ scraping helpers
// ---------------------------------------------------------------------------

/// Drop `#ifdef __WXMAC__` branches (keeping the `#else` branch) and all other
/// preprocessor lines, mirroring how the non-mac build sees the header.
fn preprocess_non_mac(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut skipping_mac = false;

    for line in text.lines() {
        let trimmed = line.trim_start();

        if trimmed.starts_with("#ifdef __WXMAC__") {
            skipping_mac = true;
            continue;
        }

        if trimmed.starts_with("#else") {
            skipping_mac = false;
            continue;
        }

        if trimmed.starts_with('#') {
            // #ifndef/#define/#endif/#include — never inside a mac block's else.
            if trimmed.starts_with("#endif") {
                skipping_mac = false;
            }
            continue;
        }

        if !skipping_mac {
            out.push(line.to_owned());
        }
    }

    out
}

/// Split "KEY_EXPR, COLOR_EXPR" at the first top-level comma.
fn split_top_level_comma(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;

    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return Some((&s[..i], &s[i + 1..])),
            _ => {}
        }
    }

    None
}

/// Evaluate a layer-id expression: `IDENT` or `IDENT + N`.
fn eval_key(expr: &str) -> i32 {
    let mut total = 0;

    for part in expr.split('+') {
        let part = part.trim();

        if let Ok(n) = part.parse::<i32>() {
            total += n;
        } else {
            total += layer_id_by_cpp_name(part)
                .unwrap_or_else(|| panic!("unknown C++ layer identifier: {part}"));
        }
    }

    total
}

/// Evaluate a color expression:
/// `CSS_COLOR( r, g, b, a )`, `COLOR4D( NAME )`, `COLOR4D( r, g, b, a )`,
/// optionally followed by `.WithAlpha( x )`.
fn eval_color(expr: &str) -> Color4d {
    let expr = expr.trim().trim_end_matches(',').trim();

    let (base_expr, alpha_override) = match expr.find(".WithAlpha") {
        Some(pos) => {
            let rest = &expr[pos + ".WithAlpha".len()..];
            let inner = rest
                .trim()
                .strip_prefix('(')
                .and_then(|r| r.trim_end().strip_suffix(')'))
                .unwrap_or_else(|| panic!("bad WithAlpha in: {expr}"));
            let alpha: f64 = inner.trim().parse().expect("WithAlpha argument");
            (&expr[..pos], Some(alpha))
        }
        None => (expr, None),
    };

    let base_expr = base_expr.trim();

    let color = if let Some(args) = base_expr
        .strip_prefix("CSS_COLOR")
        .map(|r| r.trim().trim_start_matches('(').trim_end_matches(')'))
    {
        let parts: Vec<&str> = args.split(',').map(str::trim).collect();
        assert_eq!(parts.len(), 4, "CSS_COLOR arity in: {base_expr}");
        css(
            parts[0].parse().expect("r"),
            parts[1].parse().expect("g"),
            parts[2].parse().expect("b"),
            parts[3].parse().expect("a"),
        )
    } else if let Some(args) = base_expr
        .strip_prefix("COLOR4D")
        .map(|r| r.trim().trim_start_matches('(').trim_end_matches(')'))
    {
        let parts: Vec<&str> = args.split(',').map(str::trim).collect();

        if parts.len() == 1 {
            named_color(parts[0]).unwrap_or_else(|| panic!("unknown named color: {}", parts[0]))
        } else {
            assert_eq!(parts.len(), 4, "COLOR4D arity in: {base_expr}");
            Color4d::new(
                parts[0].parse().expect("r"),
                parts[1].parse().expect("g"),
                parts[2].parse().expect("b"),
                parts[3].parse().expect("a"),
            )
        }
    } else {
        panic!("unrecognized color expression: {base_expr}");
    };

    match alpha_override {
        Some(a) => with_alpha(color, a),
        None => color,
    }
}

struct ScrapedThemes {
    default_theme: BTreeMap<i32, Color4d>,
    classic_theme: BTreeMap<i32, Color4d>,
    copper_colors: Vec<Color4d>,
    user_colors: Vec<Color4d>,
}

fn scrape_builtin_themes() -> ScrapedThemes {
    let path = kicad_src().join("common/settings/builtin_color_themes.h");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let lines = preprocess_non_mac(&text);

    let mut default_theme = BTreeMap::new();
    let mut classic_theme = BTreeMap::new();
    let mut copper_colors = Vec::new();
    let mut user_colors = Vec::new();

    #[derive(Clone, Copy, PartialEq)]
    enum Section {
        None,
        Default,
        Copper,
        User,
        Classic,
    }

    let mut section = Section::None;

    for line in &lines {
        let trimmed = line.trim();

        if trimmed.contains("s_defaultTheme") {
            section = Section::Default;
            continue;
        } else if trimmed.contains("s_copperColors") {
            section = Section::Copper;
            continue;
        } else if trimmed.contains("s_userColors") {
            section = Section::User;
            continue;
        } else if trimmed.contains("s_classicTheme") {
            section = Section::Classic;
            continue;
        }

        if section == Section::None || !trimmed.starts_with('{') {
            continue;
        }

        // Strip the outer braces of "{ ... }," entries.
        let inner = trimmed
            .trim_start_matches('{')
            .trim_end_matches(',')
            .trim()
            .trim_end_matches('}')
            .trim();

        if inner.is_empty() {
            continue;
        }

        match section {
            Section::Default | Section::Classic => {
                let Some((key_expr, color_expr)) = split_top_level_comma(inner) else {
                    panic!("cannot split map entry: {trimmed}");
                };

                let key = eval_key(key_expr.trim());
                let color = eval_color(color_expr);

                let map = if section == Section::Default {
                    &mut default_theme
                } else {
                    &mut classic_theme
                };

                let prev = map.insert(key, color);
                assert!(prev.is_none(), "duplicate theme key: {}", key_expr.trim());
            }
            Section::Copper => copper_colors.push(eval_color(inner)),
            Section::User => user_colors.push(eval_color(inner)),
            Section::None => unreachable!(),
        }
    }

    ScrapedThemes {
        default_theme,
        classic_theme,
        copper_colors,
        user_colors,
    }
}

fn diff_maps(
    ours: &BTreeMap<i32, Color4d>,
    scraped: &BTreeMap<i32, Color4d>,
    label: &str,
) -> usize {
    let mut mismatches = 0;

    for (key, scraped_color) in scraped {
        match ours.get(key) {
            Some(our_color) if our_color == scraped_color => {}
            Some(our_color) => {
                eprintln!(
                    "{label}: layer {key}: ours={} scraped={}",
                    our_color.to_css_string(),
                    scraped_color.to_css_string()
                );
                mismatches += 1;
            }
            None => {
                eprintln!("{label}: layer {key} missing from Rust table");
                mismatches += 1;
            }
        }
    }

    for key in ours.keys() {
        if !scraped.contains_key(key) {
            eprintln!("{label}: layer {key} present in Rust table but not in header");
            mismatches += 1;
        }
    }

    mismatches
}

// ---------------------------------------------------------------------------
// 1. Builtin oracle
// ---------------------------------------------------------------------------

#[test]
fn builtin_themes_match_cpp_header() {
    let scraped = scrape_builtin_themes();

    assert!(
        scraped.default_theme.len() > 200,
        "scrape looks broken: only {} default entries",
        scraped.default_theme.len()
    );

    let mut mismatches = 0;
    mismatches += diff_maps(default_theme(), &scraped.default_theme, "s_defaultTheme");
    mismatches += diff_maps(classic_theme(), &scraped.classic_theme, "s_classicTheme");

    assert_eq!(scraped.copper_colors, S_COPPER_COLORS.to_vec());
    assert_eq!(scraped.user_colors, S_USER_COLORS.to_vec());

    assert_eq!(mismatches, 0, "{mismatches} builtin theme mismatches");

    println!(
        "builtin oracle: default {}/{} classic {}/{} copper {} user {} — 0 mismatches",
        default_theme().len(),
        scraped.default_theme.len(),
        classic_theme().len(),
        scraped.classic_theme.len(),
        scraped.copper_colors.len(),
        scraped.user_colors.len(),
    );
}

/// Every registered COLOR_MAP_PARAM default must equal the scraped
/// `s_defaultTheme` value for its layer (via `Map3DLayerToPCBLayer` for the
/// generated `3d_viewer.user_N` params, exactly as the C++ constructor does).
#[test]
fn param_defaults_match_cpp_header() {
    let scraped = scrape_builtin_themes();
    let theme = create_builtin_color_settings();
    let default_theme_settings = &theme[0];
    let user_3d_base = layer_id_by_cpp_name("LAYER_3D_USER_1").unwrap();

    let mut mismatches = 0;

    for (path, key) in color_map_param_entries() {
        let lookup_key = if (user_3d_base..user_3d_base + 45).contains(&key) {
            // Map3DLayerToPCBLayer( LAYER_3D_USER_N ) == User_N.
            layer_id_by_cpp_name(&format!("User_{}", key - user_3d_base + 1)).unwrap()
        } else {
            key
        };

        let Some(expected) = scraped.default_theme.get(&lookup_key) else {
            eprintln!("{path}: layer {lookup_key} has no scraped default");
            mismatches += 1;
            continue;
        };

        // The builtin default theme's loaded colors ARE the param defaults.
        let ours = default_theme_settings.get_color(key);

        if ours != *expected {
            eprintln!(
                "{path}: default ours={} header={}",
                ours.to_css_string(),
                expected.to_css_string()
            );
            mismatches += 1;
        }
    }

    assert_eq!(mismatches, 0, "{mismatches} param-default mismatches");
}

/// The `colorRefs()` named-color table in common/gal/color4d.cpp (BGR-ordered
/// initializers) must match our named-color constants, so the classic-theme
/// comparison above is anchored to the C++ ground truth on both sides.
#[test]
fn named_colors_match_color_refs_table() {
    let path = kicad_src().join("common/gal/color4d.cpp");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));

    let start = text.find("s_ColorRefs[NBCOLORS]").expect("colorRefs table");
    let mut checked = 0;

    for line in text[start..].lines() {
        let trimmed = line.trim();

        if trimmed.starts_with("return") {
            break;
        }

        if !trimmed.starts_with('{') || trimmed.starts_with("{ TS(") {
            continue;
        }

        // { blue, green, red, NAME, TS( ... ), LIGHT },
        let inner = trimmed.trim_start_matches('{');
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();

        if parts.len() < 4 {
            continue;
        }

        let (Ok(b), Ok(g), Ok(r)) = (
            parts[0].parse::<i32>(),
            parts[1].parse::<i32>(),
            parts[2].parse::<i32>(),
        ) else {
            continue;
        };

        let name = parts[3];
        let expected = css(r, g, b, 1.0);
        let ours = named_color(name)
            .unwrap_or_else(|| panic!("named color {name} missing from Rust table"));

        assert_eq!(
            ours,
            expected,
            "named color {name}: ours={} cpp={}",
            ours.to_css_string(),
            expected.to_css_string()
        );
        checked += 1;
    }

    // NBCOLORS == 35 (BLACK .. PUREORANGE).
    assert_eq!(checked, 35, "expected all NBCOLORS entries, checked {checked}");
}

// ---------------------------------------------------------------------------
// 2. Stock-theme oracle
// ---------------------------------------------------------------------------

/// Directories where theme JSONs can live on this machine.  The Debian KiCad
/// 9.0.2 package ships no /usr/share/kicad/colors themes (builtins are compiled
/// in; extra themes come from the PCM), so the effective corpus is the gui-parity
/// rig's theme files plus any user themes.
fn theme_dirs() -> Vec<PathBuf> {
    [
        "/usr/share/kicad/colors",
        "/root/.config/kicad/9.0/colors",
        "/root/workspace/kicad-rs/harness/gui-parity/themes",
        "/root/workspace/kicad-rs/harness/gui-parity/config-template/9.0/colors",
    ]
    .iter()
    .map(PathBuf::from)
    .filter(|p| p.is_dir())
    .collect()
}

fn theme_files() -> Vec<PathBuf> {
    let mut files = Vec::new();

    for dir in theme_dirs() {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();

                if path.extension().and_then(|e| e.to_str()) == Some("json") {
                    files.push(path);
                }
            }
        }
    }

    files.sort();
    files
}

#[test]
fn stock_themes_round_trip_and_get_color() {
    let files = theme_files();

    assert!(
        !files.is_empty(),
        "no theme JSONs found — expected at least the gui-parity sentinel theme"
    );

    let entries = color_map_param_entries();
    let mut parsed = 0;

    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        let original: Value = serde_json::from_str(&text).unwrap();

        // Stock themes must not need the (unported, manager-dependent) 0->1
        // fpedit split: assert meta.version >= 1.
        let version = original
            .pointer("/meta/version")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| panic!("{}: no meta.version", file.display()));
        assert!(
            (1..=COLORS_SCHEMA_VERSION as i64).contains(&version),
            "{}: unexpected meta.version {version}",
            file.display()
        );

        let stem = file.file_stem().unwrap().to_string_lossy();
        let mut theme = ColorSettings::new(&stem);
        let result = theme.load_from_file(file).unwrap();
        assert!(result.success, "{}: load failed", file.display());

        // Display name comes from meta.name.
        if let Some(name) = original.pointer("/meta/name").and_then(Value::as_str) {
            assert_eq!(theme.name(), name, "{}: display name", file.display());
        }

        for (path, key) in &entries {
            let pointer = format!("/{}", path.replace('.', "/"));

            // (a) Round trip: every color string present in the file must
            // serialize back byte-equal through Color4d.
            if let Some(text_value) = original.pointer(&pointer).and_then(Value::as_str) {
                let round_tripped = Color4d::from_wx_string_or_default(text_value).to_css_string();
                assert_eq!(
                    round_tripped,
                    text_value,
                    "{}: {} does not round-trip",
                    file.display(),
                    path
                );
            }

            // (b) GetColor == post-migration document value when present, else the
            // registered default (which the builtin oracle pins to the C++ header).
            let expected = match theme.settings.get::<Color4d>(path) {
                Some(color) => color,
                None => theme.get_default_color(*key),
            };

            assert_eq!(
                theme.get_color(*key),
                expected,
                "{}: GetColor({}) mismatch for {}",
                file.display(),
                key,
                path
            );
        }

        parsed += 1;
    }

    println!("stock-theme oracle: parsed {parsed}/{} theme files", files.len());
}

// ---------------------------------------------------------------------------
// 3. Which theme did the M0 captures use?
// ---------------------------------------------------------------------------

/// The gui-parity capture rig builds its pcbnew config from
/// `config-template/9.0/pcbnew.json`, which pins `appearance.color_theme` to
/// `_builtin_default`, and its `colors/` template directory is empty; scenarios
/// without a "theme" key therefore render with the builtin "KiCad Default" theme
/// (the `*-cls` scenarios override to `_builtin_classic`; the internal `sentinel`
/// scenario installs `themes/sentinel.json`).
#[test]
fn m0_captures_used_builtin_default_theme() {
    let template = Path::new("/root/workspace/kicad-rs/harness/gui-parity/config-template/9.0");

    if !template.is_dir() {
        eprintln!("gui-parity harness not present; skipping");
        return;
    }

    let pcbnew: Value =
        serde_json::from_str(&std::fs::read_to_string(template.join("pcbnew.json")).unwrap())
            .unwrap();

    assert_eq!(
        pcbnew.pointer("/appearance/color_theme").and_then(Value::as_str),
        Some(COLOR_BUILTIN_DEFAULT)
    );

    // No user theme files shipped with the template: the name resolves to the
    // builtin default, whose display name is "KiCad Default".
    let template_themes: Vec<_> = std::fs::read_dir(template.join("colors"))
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"))
                .collect()
        })
        .unwrap_or_default();
    assert!(template_themes.is_empty());

    let builtins = create_builtin_color_settings();
    assert_eq!(builtins[0].settings.filename(), COLOR_BUILTIN_DEFAULT);
    assert_eq!(builtins[0].name(), "KiCad Default");
}
