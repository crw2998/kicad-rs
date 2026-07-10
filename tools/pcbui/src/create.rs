//! `pcbui create` — the headless item-creation surface (docs/gui-plan.md §4,
//! the CLI form of the DRAWING_TOOL dialog-bound `PlaceText`/`drawShape`/
//! dimension flows + footprint placement). Every kind loads the board into a
//! `kicad_pcb_tools::EditorSession`, runs the matching undo-capable
//! `kicad_pcb_tools::create` op against the shared `BoardCommit`, saves, and
//! optionally records an undo round-trip (`--undo-out`) or a `.history` tag
//! (`--tag`).
//!
//! Points/lengths on the command line are millimetres (KiCad's user unit);
//! angles are degrees. Layers use the canonical KiCad names (`F.SilkS`,
//! `Edge.Cuts`, `Dwgs.User`, `F.Cu`, …).

use kicad_core::eda_units::EdaUnits;
use kicad_core::kiid::Kiid;
use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::lset::Lset;
use kicad_pcb::pcb_dimension::DimUnitsFormat;
use kicad_pcb::PcbLayerId;
use kicad_pcb_tools::create as cr;
use kicad_pcb_tools::EditorSession;

fn die(msg: &str) -> ! {
    eprintln!("pcbui create: {msg}");
    std::process::exit(2);
}

fn load_session(path: &str) -> EditorSession {
    let data = std::fs::read(path).unwrap_or_else(|e| die(&format!("read {path}: {e}")));
    let board = kicad_pcb::load_board_bytes(&data, path).unwrap_or_else(|e| die(&format!("parse {path}: {e}")));
    EditorSession::new(board)
}

fn save_board(session: &EditorSession, path: &str) {
    // Version-preserving save: the output stays at the format version the
    // input was parsed at (raised to 20241229 when older), so the installed
    // KiCad 9.0.2 can re-open every board a create writes.
    let text = session
        .with_board(kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string_preserving_version);
    std::fs::write(path, text).unwrap_or_else(|e| die(&format!("write {path}: {e}")));
}

fn mm_to_iu(mm: f64) -> i32 {
    (mm * 1_000_000.0).round() as i32
}

/// `x,y` (mm) → point (IU).
fn parse_pt(s: &str) -> Vector2I {
    let (a, b) = s.split_once(',').unwrap_or_else(|| die(&format!("bad point '{s}' (want x,y in mm)")));
    let x: f64 = a.trim().parse().unwrap_or_else(|_| die(&format!("bad x in '{s}'")));
    let y: f64 = b.trim().parse().unwrap_or_else(|_| die(&format!("bad y in '{s}'")));
    Vector2I::new(mm_to_iu(x), mm_to_iu(y))
}

fn parse_layer(name: &str) -> PcbLayerId {
    Lset::name_to_layer(name).unwrap_or_else(|| die(&format!("unknown layer '{name}' (use canonical names like F.SilkS, Edge.Cuts, Dwgs.User, F.Cu)")))
}

/// A tiny `--key value` / `--flag` bag (create's own, kept independent of act).
struct Flags {
    map: std::collections::HashMap<String, String>,
    set: std::collections::HashSet<String>,
}

impl Flags {
    fn parse(args: &[String]) -> Flags {
        let bool_flags = ["--fill", "--knockout", "--tag", "--quiet", "--json"];
        let mut map = std::collections::HashMap::new();
        let mut set = std::collections::HashSet::new();
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            if let Some(key) = a.strip_prefix("--") {
                if bool_flags.contains(&a.as_str()) {
                    set.insert(key.to_string());
                    i += 1;
                } else {
                    let v = args.get(i + 1).unwrap_or_else(|| die(&format!("--{key} needs a value")));
                    map.insert(key.to_string(), v.clone());
                    i += 2;
                }
            } else {
                die(&format!("unexpected argument '{a}'"));
            }
        }
        Flags { map, set }
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.map.get(k).map(|s| s.as_str())
    }
    fn req(&self, k: &str) -> &str {
        self.get(k).unwrap_or_else(|| die(&format!("missing required --{k}")))
    }
    fn mm(&self, k: &str) -> Option<i32> {
        self.get(k).map(|v| mm_to_iu(v.parse::<f64>().unwrap_or_else(|_| die(&format!("bad --{k} (mm number)")))))
    }
    fn deg(&self, k: &str) -> Option<EdaAngle> {
        self.get(k)
            .map(|v| EdaAngle::new(v.parse::<f64>().unwrap_or_else(|_| die(&format!("bad --{k} (degrees)"))), EdaAngleUnit::Degrees))
    }
    fn has(&self, k: &str) -> bool {
        self.set.contains(k)
    }
    fn layer_or(&self, default: PcbLayerId) -> PcbLayerId {
        self.get("layer").map(parse_layer).unwrap_or(default)
    }
}

pub fn cmd_create(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: pcbui create <board> <kind> [flags]  (kinds: text line rect circle arc poly dimension footprint set-text group ungroup)".into());
    }
    let board_path = &args[0];
    let kind = &args[1];
    let f = Flags::parse(&args[2..]);

    let mut session = load_session(board_path);
    let state = session.state().clone();

    // Run the op, collecting the new/affected KIID(s).
    let (kiids, note): (Vec<Kiid>, String) = match kind.as_str() {
        "text" => {
            let k = cr::add_text(
                &state,
                cr::TextSpec {
                    layer: f.layer_or(PcbLayerId::FSilkS),
                    at: parse_pt(f.req("at")),
                    content: f.req("content").to_string(),
                    size: f.mm("size"),
                    thickness: f.mm("thickness"),
                    angle: f.deg("angle").unwrap_or_default(),
                    knockout: f.has("knockout"),
                },
            );
            (vec![k], "text".into())
        }
        "line" | "rect" | "circle" | "arc" | "poly" => (create_shape(&state, kind, &f), kind.clone()),
        "dimension" => {
            let units = match f.get("units").unwrap_or("mm") {
                "mm" => EdaUnits::Mm,
                "in" | "inch" => EdaUnits::Inch,
                "mils" => EdaUnits::Mils,
                other => die(&format!("unknown --units '{other}' (mm|in|mils)")),
            };
            let k = cr::add_dim_aligned(
                &state,
                cr::DimSpec {
                    layer: f.layer_or(PcbLayerId::DwgsUser),
                    start: parse_pt(f.req("start")),
                    end: parse_pt(f.req("end")),
                    units,
                    units_format: DimUnitsFormat::BareSuffix,
                },
            );
            (vec![k], "dimension".into())
        }
        "footprint" => (vec![create_footprint(&state, &f)], "footprint".into()),
        "set-text" => {
            let uuid = Kiid::from_string(f.req("item"));
            let n = cr::set_text_content(&state, uuid, f.req("content"));
            if n == 0 {
                die("set-text: --item is not a board text/textbox on this board");
            }
            (vec![uuid], "set-text".into())
        }
        "group" => {
            let members: Vec<Kiid> = f
                .req("items")
                .split(',')
                .filter(|s| !s.is_empty())
                .map(Kiid::from_string)
                .collect();
            let gid = cr::group(&state, &members, f.get("name").unwrap_or("")).unwrap_or_else(|| die("group: no --items resolved to board items"));
            (vec![gid], "group".into())
        }
        "ungroup" => {
            let gid = Kiid::from_string(f.req("item"));
            let n = cr::ungroup(&state, gid);
            if n == 0 {
                die("ungroup: --item is not a group on this board");
            }
            (vec![gid], format!("ungroup ({n} released)"))
        }
        other => die(&format!("unknown create kind '{other}'")),
    };

    // Save the post-create board: --out redirects, otherwise in place
    // (same convention as `pcbui act` and pcbr — a mutating command that
    // exits 0 must have persisted its mutation).
    let saved = f.get("out").map(|s| s.to_string()).unwrap_or_else(|| board_path.clone());
    save_board(&session, &saved);
    if f.has("tag") {
        crate::history::mint(&saved, &format!("create {note}"), &format!("{} item(s)", kiids.len()));
    }

    if let Some(undo_out) = f.get("undo-out") {
        session.undo();
        save_board(&session, undo_out);
    }

    if !f.has("quiet") {
        let ids: Vec<String> = kiids.iter().map(|k| k.to_string()).collect();
        println!("{}", serde_json::json!({"created": note, "kiids": ids}));
    }
    Ok(())
}

fn create_shape(state: &kicad_pcb_tools::create::State, kind: &str, f: &Flags) -> Vec<Kiid> {
    let layer = f.layer_or(PcbLayerId::FSilkS);
    let width = f.mm("width");
    let fill = f.has("fill");
    let geom = match kind {
        "line" => cr::ShapeGeom::Line { start: parse_pt(f.req("start")), end: parse_pt(f.req("end")) },
        "rect" => cr::ShapeGeom::Rect { start: parse_pt(f.req("start")), end: parse_pt(f.req("end")) },
        "circle" => {
            let center = parse_pt(f.req("center"));
            let end = match (f.get("end"), f.mm("radius")) {
                (Some(e), _) => parse_pt(e),
                (None, Some(r)) => Vector2I::new(center.x + r, center.y),
                (None, None) => die("circle needs --end x,y or --radius MM"),
            };
            cr::ShapeGeom::Circle { center, end }
        }
        "arc" => cr::ShapeGeom::Arc {
            start: parse_pt(f.req("start")),
            mid: parse_pt(f.req("mid")),
            end: parse_pt(f.req("end")),
        },
        "poly" => {
            let pts: Vec<Vector2I> = f
                .req("pts")
                .split(';')
                .filter(|s| !s.trim().is_empty())
                .map(parse_pt)
                .collect();
            if pts.len() < 3 {
                die("poly needs at least 3 --pts (\"x,y;x,y;x,y\")");
            }
            cr::ShapeGeom::Poly { pts }
        }
        _ => unreachable!(),
    };
    vec![cr::add_shape(state, cr::ShapeSpec { layer, geom, width, fill })]
}

fn create_footprint(state: &kicad_pcb_tools::create::State, f: &Flags) -> Kiid {
    let lib = f.req("lib");
    let bytes = std::fs::read(lib).unwrap_or_else(|e| die(&format!("read {lib}: {e}")));
    let mut fp = kicad_pcb::pcb_io_kicad_sexpr_parser::parse_footprint_bytes(&bytes, lib)
        .unwrap_or_else(|e| die(&format!("parse footprint {lib}: {e:?}")));

    // Stamp LIB:NAME from the .pretty/<NAME>.kicad_mod path so the board carries
    // a resolvable fpid (matching `pcbr init`'s `set_fpid`).
    if let Some((libnick, name)) = fpid_from_path(lib) {
        fp.fpid = kicad_eda::lib_id::LibId::new(&libnick, &name);
    }
    if let Some(r) = f.get("ref") {
        if let Some(field) = fp.fields.iter_mut().find(|x| x.is_reference()) {
            field.text.text.text = r.to_string();
        }
    }
    if let Some(v) = f.get("value") {
        if let Some(field) = fp.fields.iter_mut().find(|x| x.is_value()) {
            field.text.text.text = v.to_string();
        }
    }

    let at = parse_pt(f.req("at"));
    let back = match f.get("side") {
        None | Some("top") => false,
        Some("bottom") => true,
        Some(other) => die(&format!("--side must be top or bottom (got '{other}')")),
    };
    cr::add_footprint(state, fp, at, f.deg("rot"), back)
}

/// `.../<LIB>.pretty/<NAME>.kicad_mod` → `(LIB, NAME)`.
fn fpid_from_path(path: &str) -> Option<(String, String)> {
    let p = std::path::Path::new(path);
    let name = p.file_stem()?.to_string_lossy().to_string();
    let lib = p
        .parent()?
        .file_name()?
        .to_string_lossy()
        .strip_suffix(".pretty")?
        .to_string();
    Some((lib, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal KiCad-9 (20241229) board with one track.
    const V9_BOARD: &str = r#"(kicad_pcb
	(version 20241229)
	(generator "pcbnew")
	(generator_version "9.0")
	(general (thickness 1.6))
	(paper "A4")
	(layers
		(0 "F.Cu" signal)
		(2 "B.Cu" signal)
	)
	(net 0 "")
	(segment (start 0 0) (end 10 0) (width 0.2) (layer "F.Cu") (net 0)
		(uuid "aaaaaaaa-0000-0000-0000-000000000001"))
)
"#;

    fn temp_board(tag: &str) -> String {
        let path = std::env::temp_dir().join(format!("pcbui-create-test-{tag}-{}.kicad_pcb", std::process::id()));
        std::fs::write(&path, V9_BOARD).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// A mutating `create` with no `--out` must persist IN PLACE (exit-0 +
    /// nothing written was the original silent-discard bug), and the save
    /// must preserve the input's format version so KiCad 9.0.2 re-opens it.
    #[test]
    fn create_saves_in_place_by_default_preserving_version() {
        let board = temp_board("inplace");
        let before = std::fs::read_to_string(&board).unwrap();
        cmd_create(&args(&[&board, "text", "--at", "1,1", "--content", "INPLACE", "--quiet"]))
            .expect("create ok");
        let after = std::fs::read_to_string(&board).unwrap();
        assert_ne!(before, after, "board file must be rewritten in place");
        assert!(after.contains("INPLACE"), "created text persisted");
        assert!(
            after.contains("(version 20241229)"),
            "input version preserved (KiCad 9.0.2-loadable): {}",
            &after[..80]
        );
        assert!(!after.contains("(version 20260603)"), "must not emit master version");
        let _ = std::fs::remove_file(&board);
    }

    /// `--out` redirects: the source board stays untouched.
    #[test]
    fn create_with_out_leaves_source_untouched() {
        let board = temp_board("redirect");
        let out = format!("{board}.out.kicad_pcb");
        let before = std::fs::read_to_string(&board).unwrap();
        cmd_create(&args(&[
            &board, "text", "--at", "1,1", "--content", "REDIR", "--quiet", "--out", &out,
        ]))
        .expect("create ok");
        assert_eq!(before, std::fs::read_to_string(&board).unwrap(), "source untouched");
        let redirected = std::fs::read_to_string(&out).unwrap();
        assert!(redirected.contains("REDIR"));
        assert!(redirected.contains("(version 20241229)"));
        let _ = std::fs::remove_file(&board);
        let _ = std::fs::remove_file(&out);
    }

    /// The `act` path shares the same policy: a mutating action with no
    /// `--out` persists in place at the preserved version.
    #[test]
    fn act_saves_in_place_by_default_preserving_version() {
        let board = temp_board("act-inplace");
        let before = std::fs::read_to_string(&board).unwrap();
        crate::act::cmd_act(&args(&[
            &board,
            "common.Interactive.delete",
            "--items",
            "aaaaaaaa-0000-0000-0000-000000000001",
            "--quiet",
        ]))
        .expect("act ok");
        let after = std::fs::read_to_string(&board).unwrap();
        assert_ne!(before, after, "act must persist in place");
        assert!(!after.contains("(segment"), "track deleted");
        assert!(after.contains("(version 20241229)"), "version preserved");
        let _ = std::fs::remove_file(&board);
    }
}
