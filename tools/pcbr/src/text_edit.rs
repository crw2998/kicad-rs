//! `text` — move / rotate / hide a footprint's reference or value text. [H1.5]
//!
//! Every one of the six delivered boards finished with silk warnings (3, 11, 12,
//! 15, 39 and 44 of them), all reference designators overlapping other silk or
//! copper, and NONE of them fixable: `pcbr` could move a part but not its
//! reference text, so the only remedies were to move the part (wrecking a good
//! placement) or hand-edit the `.kicad_pcb`.
//!
//! The three edits KiCad's Text Properties dialog offers for a field are all
//! here, and `--ref` globs so a whole board can be fixed in one call:
//!
//! ```text
//! pcbr text --board B --ref R1 --offset 0,-1.6      # 1.6 mm above the origin
//! pcbr text --board B --ref R1 --rot 90             # absolute text angle
//! pcbr text --board B --ref '*' --hide              # drop every refdes silk
//! ```
//!
//! Hiding is a real DRC fix, not cosmetics: the DRC board adapter's `push_text`
//! early-outs on an invisible text (`board_adapter.rs:1911`), so a hidden
//! reference stops producing `silk_over_copper` / `silk_overlap` items.
//!
//! Positions are stored ABSOLUTE on the board (the parser bakes the footprint
//! transform into every child, exactly as for pads and silk), and the writer
//! converts back to the footprint-relative `(at …)` the file format wants. So
//! `--at` is a board coordinate and `--offset` is a board-space delta from the
//! footprint ORIGIN — what you read off a `render --refs`.

use kicad_math::eda_angle::{EdaAngle, EdaAngleUnit};
use kicad_math::vector2d::Vector2I;
use kicad_pcb::pcb_field::PcbField;
use serde_json::{json, Value};

use crate::load::{die, iu_mm, load};
use crate::pad_edit::glob_match;
use crate::route::{mm_to_iu, write_board};
use crate::state_tag;

/// Which field of the footprint the edit addresses.
#[derive(Clone, Copy, PartialEq)]
enum Which {
    Reference,
    Value,
    Both,
}

fn parse_field(spec: Option<&str>) -> Which {
    match spec.unwrap_or("reference") {
        "reference" | "ref" | "R" => Which::Reference,
        "value" | "val" => Which::Value,
        "both" | "all" => Which::Both,
        other => die(&format!(
            "--field must be reference|value|both (got {other})"
        )),
    }
}

fn selects(which: Which, f: &PcbField) -> bool {
    match which {
        Which::Reference => f.is_reference(),
        Which::Value => f.is_value(),
        Which::Both => f.is_reference() || f.is_value(),
    }
}

fn field_name(f: &PcbField) -> &'static str {
    if f.is_reference() {
        "reference"
    } else if f.is_value() {
        "value"
    } else {
        "field"
    }
}

/// `X,Y` (mm).
fn parse_xy(flag: &str, s: &str) -> (f64, f64) {
    let (x, y) = s
        .split_once(',')
        .unwrap_or_else(|| die(&format!("bad {flag} '{s}' (want X,Y in mm)")));
    let x = x
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die(&format!("bad {flag} x in '{s}'")));
    let y = y
        .trim()
        .parse::<f64>()
        .unwrap_or_else(|_| die(&format!("bad {flag} y in '{s}'")));
    (x, y)
}

/// One `text` invocation.
pub struct TextCmd<'a> {
    pub board_path: &'a str,
    /// Footprint selector: a refdes, a comma list, or a `*` glob (`R*`, `*`).
    pub refs: &'a str,
    pub field: Option<&'a str>,
    /// Absolute board position (mm) for the text.
    pub at: Option<&'a str>,
    /// Board-space delta (mm) from the footprint ORIGIN.
    pub offset: Option<&'a str>,
    /// Absolute text angle (degrees).
    pub rot: Option<f64>,
    pub hide: bool,
    pub show: bool,
    pub out: Option<&'a str>,
    pub as_json: bool,
}

pub fn text(cmd: TextCmd) {
    let mut board = load(cmd.board_path);
    let which = parse_field(cmd.field);

    if cmd.hide && cmd.show {
        die("text: --hide and --show contradict each other; pick one");
    }
    let nothing = cmd.at.is_none() && cmd.offset.is_none() && cmd.rot.is_none() && !cmd.hide && !cmd.show;
    if nothing {
        die("text: nothing to do — pass --at X,Y, --offset dx,dy, --rot DEG, --hide or --show");
    }
    if cmd.at.is_some() && cmd.offset.is_some() {
        die("text: --at (absolute) and --offset (from the footprint origin) contradict each other");
    }

    let patterns: Vec<&str> = cmd.refs.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if patterns.is_empty() {
        die("text: --ref wants a refdes, a comma list, or a glob (R*, *)");
    }
    let targets: Vec<usize> = (0..board.footprints.len())
        .filter(|&i| {
            let r = board.footprints[i].reference();
            patterns.iter().any(|p| glob_match(p, r))
        })
        .collect();
    if targets.is_empty() {
        die(&format!("text: no footprint matches --ref {}", cmd.refs));
    }
    // An ABSOLUTE position for many texts would stack them all in one place —
    // almost never what was meant, and impossible to undo by eye.
    if cmd.at.is_some() && targets.len() > 1 {
        die(&format!(
            "text --at is a single absolute position but --ref {} matches {} footprints; \
             use --offset dx,dy for a batch",
            cmd.refs,
            targets.len()
        ));
    }

    let at = cmd.at.map(|s| parse_xy("--at", s));
    let offset = cmd.offset.map(|s| parse_xy("--offset", s));

    let mut changed: Vec<Value> = Vec::new();
    for fi in targets {
        let origin = board.footprints[fi].pos;
        let refdes = board.footprints[fi].reference().to_string();
        for f in board.footprints[fi].fields.iter_mut() {
            if !selects(which, f) {
                continue;
            }
            let before = json!({
                "x": iu_mm(f.text.text.pos.x),
                "y": iu_mm(f.text.text.pos.y),
                "rot": f.text.text.attrs.angle.as_degrees(),
                "visible": f.text.text.visible,
            });
            if let Some((x, y)) = at {
                f.text.text.pos = Vector2I::new(mm_to_iu(x), mm_to_iu(y));
            }
            if let Some((dx, dy)) = offset {
                f.text.text.pos = Vector2I::new(origin.x + mm_to_iu(dx), origin.y + mm_to_iu(dy));
            }
            if let Some(deg) = cmd.rot {
                f.text.text.attrs.angle = EdaAngle::new(deg, EdaAngleUnit::Degrees).normalize();
            }
            if cmd.hide {
                f.text.text.visible = false;
            }
            if cmd.show {
                f.text.text.visible = true;
            }
            changed.push(json!({
                "ref": refdes,
                "field": field_name(f),
                "from": before,
                "to": {
                    "x": iu_mm(f.text.text.pos.x),
                    "y": iu_mm(f.text.text.pos.y),
                    "rot": f.text.text.attrs.angle.as_degrees(),
                    "visible": f.text.text.visible,
                },
            }));
        }
    }

    if changed.is_empty() {
        die("text: the selected footprints carry no such field");
    }

    let dest = cmd.out.unwrap_or(cmd.board_path);
    let in_place = cmd.out.is_none();
    if in_place {
        state_tag::seed_baseline(cmd.board_path);
    }
    write_board(&board, dest);
    let minted = in_place.then(|| {
        state_tag::mint(
            cmd.board_path,
            "text",
            &format!("{} field(s)", changed.len()),
        )
    });

    if cmd.as_json {
        let mut doc = json!({ "changed": changed.len(), "fields": changed, "out": dest });
        if let Some(m) = &minted {
            state_tag::put(&mut doc, m);
        }
        println!("{}", serde_json::to_string_pretty(&doc).unwrap());
    } else {
        for c in &changed {
            println!(
                "text: {} {} -> ({:.3}, {:.3}) rot {:.1} {}",
                c["ref"].as_str().unwrap_or("?"),
                c["field"].as_str().unwrap_or("?"),
                c["to"]["x"].as_f64().unwrap_or(0.0),
                c["to"]["y"].as_f64().unwrap_or(0.0),
                c["to"]["rot"].as_f64().unwrap_or(0.0),
                if c["to"]["visible"].as_bool().unwrap_or(true) { "visible" } else { "hidden" },
            );
        }
        println!("text: changed {} field(s) -> {dest}", changed.len());
        if let Some(m) = &minted {
            println!("{}", state_tag::line(m));
        }
    }
}
