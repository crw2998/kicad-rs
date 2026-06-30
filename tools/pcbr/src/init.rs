//! `init` — turn a `kicadsexpr` netlist into a routable `.kicad_pcb`.
//!
//! Pipeline (spec §init):
//!   1. Parse the `.net` (or shell `kicad-cli-rs sch export netlist` for a
//!      `--sch`) → components {ref,value,footprint} + nets {code,name,nodes}.
//!   2. For each component, load `<fp-dir>/<LIB>.pretty/<NAME>.kicad_mod` via
//!      `parse_footprint_bytes`, stamp its reference + value, drop it on a grid,
//!      and add it to the board. UNRESOLVED footprint ids are collected, not
//!      skipped silently.
//!   3. Append each net to `board.net_info` and write every node's net code
//!      onto the matching pad (`footprint.ref == node.ref`,
//!      `pad.number == node.pin`). Nodes that don't resolve to a pad are
//!      collected (the quiet-failure class — surfaced loudly).
//!   4. Draw a default Edge.Cuts rectangle so the board has bounds.
//!   5. Write the board and report the tallies.
//!
//! Net codes: `NetinfoList::append_net` renumbers to keep codes consecutive, so
//! we use the code it RETURNS (not the netlist's) when stamping pads — the
//! formatter resolves a pad's net *name* through `net_info` by that code.

use std::path::PathBuf;
use std::process::Command;

use kicad_eda::eda_shape::ShapeT;
use kicad_eda::lib_id::LibId;
use kicad_math::vector2d::Vector2I;
use kicad_pcb::board::{Board, BoardDrawingItem};
use kicad_pcb::footprint::Footprint;
use kicad_pcb::netinfo::NetinfoItem;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_footprint_bytes;
use kicad_pcb::pcb_shape::PcbShape;
use kicad_pcb::PcbLayerId;

use serde_json::json;

use crate::load::{die, iu_mm};
use crate::netlist::{load_netlist, Netlist};
use crate::route::{mm_to_iu, write_board};
use crate::state_tag;
use crate::util::kicad_cli;

const DEFAULT_FP_DIR: &str = "/usr/share/kicad/footprints";

/// Export a `.net` from a schematic via `kicad-cli-rs`, returning the netlist
/// path written next to the requested board output.
fn netlist_from_sch(sch: &str, out_board: &str) -> String {
    let net_path = format!("{}.net", out_board.trim_end_matches(".kicad_pcb"));
    export_netlist(sch, &net_path);
    net_path
}

/// `netcheck --sch` helper: export a `.net` from `sch`, written to `out` if
/// given, else a sibling `<sch>.net`. Returns the netlist path.
pub fn netlist_from_sch_path(sch: &str, out: Option<&str>) -> String {
    let net_path = out
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{}.net", sch.trim_end_matches(".kicad_sch")));
    export_netlist(sch, &net_path);
    net_path
}

/// Run `kicad-cli-rs sch export netlist --format kicadsexpr` from `sch` to
/// `net_path`, dying on failure.
fn export_netlist(sch: &str, net_path: &str) {
    let cli = kicad_cli();
    let output = Command::new(&cli)
        .args([
            "sch",
            "export",
            "netlist",
            "--format",
            "kicadsexpr",
            "--output",
            net_path,
            sch,
        ])
        .output()
        .unwrap_or_else(|e| die(&format!("run {cli}: {e} (is kicad-cli-rs built?)")));
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let out = String::from_utf8_lossy(&output.stdout);
        die(&format!(
            "kicad-cli-rs sch export netlist failed ({}):\n{out}{err}",
            output.status
        ));
    }
}

/// Resolve a footprint id to its on-disk `.kicad_mod` path under `fp_dir`.
///
/// Prefers the standard `<LIB>.pretty/<NAME>.kicad_mod` convention when the id
/// carries a `LIB:` prefix and that file exists. Falls back to scanning every
/// `*.pretty` library under `fp_dir` for `<NAME>.kicad_mod` — hand-authored
/// netlists routinely carry a bare footprint name (no library) or a stale
/// library nickname, and the name alone is unique enough in practice. Returns
/// only a path that exists (the library scan is deterministic: libraries are
/// sorted, so a name appearing in more than one library resolves stably).
fn fp_path(fp_dir: &str, lib_id: &str) -> Option<PathBuf> {
    // The bare footprint name is the part after ':' (if any).
    let name = lib_id.rsplit(':').next().filter(|s| !s.is_empty())?;

    // 1. Exact LIB:NAME match, when a (non-empty) library nickname is given.
    if let Some((lib, n)) = lib_id.split_once(':') {
        if !lib.is_empty() && !n.is_empty() {
            let p = PathBuf::from(fp_dir)
                .join(format!("{lib}.pretty"))
                .join(format!("{n}.kicad_mod"));
            if p.exists() {
                return Some(p);
            }
        }
    }

    // 2. Fallback: the first `*.pretty` library under `fp_dir` carrying `<NAME>`.
    let file = format!("{name}.kicad_mod");
    let mut libs: Vec<PathBuf> = std::fs::read_dir(fp_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "pretty").unwrap_or(false))
        .collect();
    libs.sort();
    libs.into_iter()
        .map(|lib| lib.join(&file))
        .find(|cand| cand.exists())
}

/// Set a footprint's Reference / Value field text (the four mandatory fields are
/// always present after a parse, so these `find`s succeed for real libs).
fn set_reference(fp: &mut Footprint, refdes: &str) {
    if let Some(field) = fp.fields.iter_mut().find(|f| f.is_reference()) {
        field.text.text.text = refdes.to_string();
    }
}

fn set_value(fp: &mut Footprint, value: &str) {
    if let Some(field) = fp.fields.iter_mut().find(|f| f.is_value()) {
        field.text.text.text = value.to_string();
    }
}

/// Stamp the footprint id on the instance so the saved board carries
/// `(footprint "LIB:NAME" …)` (it would otherwise inherit the library's own,
/// which is just `NAME` with no nickname).
fn set_fpid(fp: &mut Footprint, lib_id: &str) {
    if let Some((lib, name)) = lib_id.split_once(':') {
        fp.fpid = LibId::new(lib, name);
    }
}

/// Place the whole footprint (origin + every pad + silk + field) so its origin
/// lands at `(x,y)` IU. The parsed footprint sits at origin, so this is an
/// absolute placement by a single delta — reusing `place::translate_footprint`,
/// the rigorously-tested rigid mover, keeps pads/silk coincident.
fn move_footprint_to(fp: &mut Footprint, x: i32, y: i32) {
    let delta = Vector2I::new(x - fp.pos.x, y - fp.pos.y);
    crate::place::translate_footprint(fp, delta);
}

/// A four-segment Edge.Cuts rectangle from `(0,0)` to `(w,h)` mm. (A `Rectangle`
/// shape would render too, but four segments are the most portable — every tool
/// and every reader treats an Edge.Cuts loop of segments as a board outline.)
fn add_outline(board: &mut Board, w_mm: f64, h_mm: f64) {
    let (x0, y0) = (0, 0);
    let (x1, y1) = (mm_to_iu(w_mm), mm_to_iu(h_mm));
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    for i in 0..4 {
        let (sx, sy) = corners[i];
        let (ex, ey) = corners[(i + 1) % 4];
        let mut shape = PcbShape::new(ShapeT::Segment);
        shape.item.layer = PcbLayerId::EdgeCuts;
        shape.shape.start = Vector2I::new(sx, sy);
        shape.shape.end = Vector2I::new(ex, ey);
        board.drawings.push(BoardDrawingItem::Shape(shape));
    }
}

/// Parse `--layers N` (default 2). KiCad copper stacks are even and at least 2.
fn parse_layers(spec: Option<&str>) -> i32 {
    let Some(s) = spec else { return 2 };
    let n = s
        .trim()
        .parse::<i32>()
        .unwrap_or_else(|_| die("--layers wants an integer (2, 4, 6, …)"));
    if n < 2 {
        die("--layers must be at least 2");
    }
    if n % 2 != 0 {
        die("--layers must be even (KiCad copper stacks are even: 2, 4, 6, …)");
    }
    n
}

/// Parse `WxH` (mm), e.g. `"100x80"`.
fn parse_outline(spec: &str) -> (f64, f64) {
    let (w, h) = spec
        .split_once(['x', 'X'])
        .unwrap_or_else(|| die("--outline wants WxH, e.g. 100x80"));
    let w = w
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die("bad --outline width"));
    let h = h
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die("bad --outline height"));
    if w <= 0.0 || h <= 0.0 {
        die("--outline W and H must be positive");
    }
    (w, h)
}

/// Build the board from `netlist`, placing footprints from `fp_dir` on a grid
/// inside a `w_mm × h_mm` outline. Returns the board plus the report tallies.
struct InitReport {
    components: usize,
    resolved: usize,
    unresolved: Vec<String>,    // "REF (LIB:NAME)" — id not found / missing
    no_footprint: Vec<String>,  // refs whose comp had no footprint field
    nets: usize,
    pads_assigned: usize,
    nodes_unmatched: Vec<String>, // "REF.PIN (net NAME)" — no pad matched
}

/// Seed the board's default routing dimension from a fab profile so a fresh
/// board routes fab-legal by default. Sets `custom_track_width` to the profile's
/// minimum track width and `custom_via_size` to the profile's operational via
/// (`via_size`/`via_drill`, e.g. JLCPCB 0.6/0.3) — the board's "current via
/// size", which `resolve_via_size` reads as the fallback when a net has no class
/// via. Both are also pushed onto the width/via lists.
///
/// NOTE: these `BoardDesignSettings` fields are NOT serialized into the
/// `.kicad_pcb` (KiCad keeps via sizing in the project, not the board), so this
/// seed only governs the in-memory board built here. The DURABLE seed that
/// survives save/reload is the sibling `.kicad_pro` Default net class written by
/// `netclass::seed_default_class_via` (see `init`).
fn seed_fab_dimensions(board: &mut Board, profile: &crate::fab_profiles::FabProfile) {
    use kicad_pcb::board_design_settings::ViaDimension;

    let track = profile.track_min_width;
    let via = ViaDimension {
        diameter: profile.via_size,
        drill: profile.via_drill,
    };

    let bds = &mut board.design_settings;
    bds.custom_track_width = track;
    bds.custom_via_size = via;
    if !bds.track_width_list.contains(&track) {
        bds.track_width_list.push(track);
    }
    if !bds.vias_dimensions_list.contains(&via) {
        bds.vias_dimensions_list.push(via);
    }
}

fn build_board(
    netlist: &Netlist,
    fp_dir: &str,
    w_mm: f64,
    h_mm: f64,
    fab: Option<&str>,
    layers: i32,
) -> (Board, InitReport) {
    let mut board = Board {
        generator: "pcbr".to_string(),
        ..Default::default()
    };

    // `--layers N` (default 2): a fresh `Board` is already a 2-copper-layer
    // board (no `(stackup)` section). Only when N != 2 do we set the copper
    // layer count (enabling the inner copper layers In1.Cu/… on the way up) and
    // emit the matching default stackup — leaving the 2-layer path byte-for-byte
    // unchanged.
    if layers != 2 {
        crate::relayer::apply_layer_count(&mut board, layers);
    }

    // `--fab PROFILE`: stamp the fab minimums onto the new board's design
    // settings AND seed a fab-legal default routing dimension, so a board comes
    // out of `init` already passing `drc --fab PROFILE`. The profile only writes
    // the ported `BoardDesignSettings` (it is not a parallel constraint system).
    if let Some(name) = fab {
        let profile = crate::fab_profiles::FabProfile::from_name(name);
        profile.apply_to(&mut board.design_settings);
        seed_fab_dimensions(&mut board, &profile);
    }

    let mut unresolved = Vec::new();
    let mut no_footprint = Vec::new();
    let mut resolved = 0usize;

    // --- footprints, laid out on a simple grid (sorted by ref for stability) ---
    // Spacing is generous (12.7 mm) so even un-refined seed placement doesn't
    // overlap; `autoplace` re-flows afterwards anyway.
    let cols = ((netlist.components.len() as f64).sqrt().ceil() as usize).max(1);
    let spacing = mm_to_iu(12.7);
    let margin = mm_to_iu(10.0);

    let mut comps: Vec<&crate::netlist::Comp> = netlist.components.iter().collect();
    comps.sort_by(|a, b| a.reference.cmp(&b.reference));

    let mut grid_i = 0usize;
    for comp in comps {
        let Some(lib_id) = comp.footprint.as_deref().filter(|s| !s.is_empty()) else {
            no_footprint.push(comp.reference.clone());
            continue;
        };
        let Some(path) = fp_path(fp_dir, lib_id) else {
            unresolved.push(format!("{} ({lib_id}) [malformed id]", comp.reference));
            continue;
        };
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => {
                unresolved.push(format!(
                    "{} ({lib_id}) [not found: {}]",
                    comp.reference,
                    path.display()
                ));
                continue;
            }
        };
        let mut fp = match parse_footprint_bytes(&bytes, &path.to_string_lossy()) {
            Ok(fp) => fp,
            Err(e) => {
                unresolved.push(format!("{} ({lib_id}) [parse error: {e:?}]", comp.reference));
                continue;
            }
        };

        set_reference(&mut fp, &comp.reference);
        set_value(&mut fp, &comp.value);
        set_fpid(&mut fp, lib_id);

        let col = (grid_i % cols) as i32;
        let row = (grid_i / cols) as i32;
        move_footprint_to(&mut fp, margin + col * spacing, margin + row * spacing);
        grid_i += 1;

        board.footprints.push(fp);
        resolved += 1;
    }

    // --- nets: append to net_info (capture the assigned code), stamp pads ---
    let mut pads_assigned = 0usize;
    let mut nodes_unmatched = Vec::new();
    let mut nets_added = 0usize;

    for net in &netlist.nets {
        // Skip the empty "no-net" pseudo-net if the exporter emits one with no
        // nodes; otherwise append (even single-node nets, so net_info is full).
        if net.name.is_empty() && net.nodes.is_empty() {
            continue;
        }
        let code = board
            .net_info
            .append_net(NetinfoItem::new(net.name.clone(), -1));
        nets_added += 1;

        for node in &net.nodes {
            // Stamp EVERY pad sharing this (ref,pin): KiCad nets all duplicate-
            // number pads (thermal/exposed pads, split pads, shield/mount pins),
            // so init must too — the old first-match left the rest on net 0 and
            // reading unconnected. 0 stamped ⇒ the node has no matching pad. [C3]
            let stamped = stamp_net(&mut board, &node.reference, &node.pin, code);
            if stamped == 0 {
                nodes_unmatched.push(format!(
                    "{}.{} (net {})",
                    node.reference,
                    node.pin,
                    if net.name.is_empty() { "<unnamed>" } else { &net.name }
                ));
            } else {
                pads_assigned += stamped;
            }
        }
    }

    add_outline(&mut board, w_mm, h_mm);

    let report = InitReport {
        components: netlist.components.len(),
        resolved,
        unresolved,
        no_footprint,
        nets: nets_added,
        pads_assigned,
        nodes_unmatched,
    };
    (board, report)
}

/// Stamp `code` onto EVERY pad of footprint `refdes` whose number is `pin`,
/// returning how many were stamped (0 ⇒ no such ref/pad). KiCad nets all pads
/// sharing a number (thermal/exposed/shield/split), so init nets them all rather
/// than only the first `(ref,pin)` match. [review C3]
fn stamp_net(board: &mut Board, refdes: &str, pin: &str, code: i32) -> usize {
    let Some(fi) = board.footprints.iter().position(|fp| fp.reference() == refdes) else {
        return 0;
    };
    let mut stamped = 0;
    for pad in board.footprints[fi].pads.iter_mut() {
        if pad.number == pin {
            pad.connected.net_code = code;
            stamped += 1;
        }
    }
    stamped
}

/// `init --net FILE.net [--fp-dir DIR] [--outline WxH] [--layers N]
/// --out B.kicad_pcb` (or `--sch FILE.kicad_sch`).
#[allow(clippy::too_many_arguments)]
pub fn init(
    net: Option<&str>,
    sch: Option<&str>,
    fp_dir: Option<&str>,
    outline: Option<&str>,
    fab: Option<&str>,
    layers: Option<&str>,
    out: &str,
    as_json: bool,
) {
    if !out.ends_with(".kicad_pcb") {
        die("--out must end in .kicad_pcb");
    }
    let fp_dir = fp_dir.unwrap_or(DEFAULT_FP_DIR);
    let (w_mm, h_mm) = outline.map(parse_outline).unwrap_or((100.0, 80.0));
    let layers = parse_layers(layers);

    // Resolve the netlist source: --net directly, or --sch via kicad-cli-rs.
    let net_path: String = match (net, sch) {
        (Some(n), None) => n.to_string(),
        (None, Some(s)) => netlist_from_sch(s, out),
        (Some(_), Some(_)) => die("init: give exactly one of --net or --sch"),
        (None, None) => die("init needs --net FILE.net or --sch FILE.kicad_sch"),
    };

    let netlist = load_netlist(&net_path);
    let (board, report) = build_board(&netlist, fp_dir, w_mm, h_mm, fab, layers);
    let copper_layers = board.copper_layer_count();

    // `init` creates the board fresh; seed_baseline no-ops when `out` doesn't yet
    // exist (or seeds the prior board when re-initializing over one). The minted
    // tag names the freshly-built board — the start of its tag history.
    state_tag::seed_baseline(out);
    write_board(&board, out);

    // Durable fab via seed (§3.1). KiCad keeps via sizing in the project's
    // NET_SETTINGS, not the `.kicad_pcb` — so the in-memory `custom_via_size`
    // seeded by `seed_fab_dimensions` would be lost on the next load. Persist the
    // operational via as the sibling `.kicad_pro` Default net class so every later
    // `route`/`via`/stitch resolves a fab-legal via by construction, with no
    // manual edit and across checkpoint restores.
    if let Some(name) = fab {
        let profile = crate::fab_profiles::FabProfile::from_name(name);
        crate::netclass::seed_default_class_via(
            out,
            iu_mm(profile.via_size),
            iu_mm(profile.via_drill),
        );
    }

    let minted = state_tag::mint(out, "init", &format!("{} component(s)", report.components));

    if as_json {
        let mut doc = json!({
            "out": out,
            "netlist": net_path,
            "fab": fab,
            "layers": copper_layers,
            "components": report.components,
            "resolved": report.resolved,
            "unresolved": report.unresolved,
            "no_footprint": report.no_footprint,
            "nets": report.nets,
            "pads": report.pads_assigned,
            "nodes_unmatched": report.nodes_unmatched,
        });
        state_tag::put(&mut doc, &minted);
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        let fab_note = fab.map(|f| format!(" [fab: {f}]")).unwrap_or_default();
        println!(
            "init{fab_note}: {} component(s), {} resolved, {} net(s), {} pad(s) assigned, {copper_layers} copper layer(s) -> {out}",
            report.components, report.resolved, report.nets, report.pads_assigned
        );
        println!("{}", state_tag::line(&minted));
        if !report.unresolved.is_empty() {
            println!("  UNRESOLVED footprints ({}):", report.unresolved.len());
            for u in &report.unresolved {
                println!("    {u}");
            }
        }
        if !report.no_footprint.is_empty() {
            println!(
                "  components with no footprint field ({}): {}",
                report.no_footprint.len(),
                report.no_footprint.join(", ")
            );
        }
        if !report.nodes_unmatched.is_empty() {
            println!("  UNMATCHED nodes ({}):", report.nodes_unmatched.len());
            for n in &report.nodes_unmatched {
                println!("    {n}");
            }
        }
    }

    // Loud non-zero exit on any silent-error class so callers/CI notice.
    if !report.unresolved.is_empty() || !report.nodes_unmatched.is_empty() {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fab_profiles::FabProfile;

    /// `--fab jlcpcb` stamps the profile minimums onto the board and seeds a
    /// fab-legal default track width + via (the via diameter widened so the
    /// annular ring is not starved by the drill).
    #[test]
    fn fab_seeds_design_settings_and_dimensions() {
        let mut board = Board::default();
        let profile = FabProfile::jlcpcb();
        profile.apply_to(&mut board.design_settings);
        seed_fab_dimensions(&mut board, &profile);

        let bds = &board.design_settings;
        // Mins stamped.
        assert_eq!(bds.min_clearance, 127_000);
        assert_eq!(bds.track_min_width, 127_000);
        assert_eq!(bds.vias_min_size, 450_000);
        assert_eq!(bds.min_through_drill, 200_000);
        assert_eq!(bds.vias_min_annular_width, 130_000);

        // Default track width is fab-legal (>= track_min_width).
        assert_eq!(bds.custom_track_width, 127_000);
        assert!(bds.custom_track_width >= bds.track_min_width);
        assert!(bds.track_width_list.contains(&127_000));

        // Default via is the profile's operational via (0.6/0.3) and fab-legal on
        // all three floors simultaneously.
        let via = bds.custom_via_size;
        assert_eq!(via.diameter, profile.via_size, "via == profile operational");
        assert_eq!(via.drill, profile.via_drill);
        assert!(via.diameter >= bds.vias_min_size, "via diameter >= min");
        assert!(via.drill >= bds.min_through_drill, "drill >= hole_min");
        let annular = (via.diameter - via.drill) / 2;
        assert!(
            annular >= bds.vias_min_annular_width,
            "annular {annular} must be >= {}",
            bds.vias_min_annular_width
        );
        assert!(bds.vias_dimensions_list.contains(&via));
    }
}
