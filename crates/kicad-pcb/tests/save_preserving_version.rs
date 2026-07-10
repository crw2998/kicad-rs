//! Version-preserving save (`save_board_to_string_preserving_version`) — the
//! mutating-CLI save policy: a board parsed from a KiCad 9 file must be
//! written back in a form the installed KiCad 9.0.2 can re-open (version
//! header <= 20241229, numbered net table + contextual numbered net
//! references, KiCad-9 tenting form, no post-9 tokens).

use kicad_pcb::pcb_io_kicad_sexpr::{
    save_board_to_string, save_board_to_string_preserving_version,
};

/// A minimal KiCad-9 (20241229) board: one net, a segment + via on it, a
/// footprint pad on it, and a copper zone on it.
const V9_BOARD: &str = r#"(kicad_pcb
	(version 20241229)
	(generator "pcbnew")
	(generator_version "9.0")
	(general (thickness 1.6))
	(paper "A4")
	(layers
		(0 "F.Cu" signal)
		(2 "B.Cu" signal)
		(31 "Edge.Cuts" user)
	)
	(setup
		(pad_to_mask_clearance 0)
		(allow_soldermask_bridges_in_footprints no)
		(tenting front back)
	)
	(net 0 "")
	(net 1 "GND")
	(footprint "Lib:FP1"
		(layer "F.Cu")
		(uuid "cccccccc-0000-0000-0000-000000000001")
		(at 30 30)
		(pad "1" smd rect
			(at 0 0)
			(size 1 1)
			(layers "F.Cu")
			(net 1 "GND")
			(uuid "cccccccc-0000-0000-0000-000000000002")
		)
	)
	(segment (start 0 0) (end 10 0) (width 0.2) (layer "F.Cu") (net 1)
		(uuid "aaaaaaaa-0000-0000-0000-000000000001"))
	(via (at 10 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1)
		(uuid "aaaaaaaa-0000-0000-0000-000000000002"))
	(zone
		(net 1)
		(net_name "GND")
		(layer "B.Cu")
		(uuid "dddddddd-0000-0000-0000-000000000001")
		(hatch edge 0.5)
		(connect_pads (clearance 0.5))
		(min_thickness 0.25)
		(filled_areas_thickness no)
		(fill (thermal_gap 0.5) (thermal_bridge_width 0.5))
		(polygon (pts (xy 0 0) (xy 20 0) (xy 20 20) (xy 0 20)))
	)
)
"#;

fn parse(text: &str) -> kicad_pcb::board::Board {
    kicad_pcb::load_board_bytes(text.as_bytes(), "test").expect("parse")
}

#[test]
fn v9_input_saves_back_at_v9_with_numbered_nets() {
    let board = parse(V9_BOARD);
    assert_eq!(board.file_format_version_at_load, 20241229);
    let out = save_board_to_string_preserving_version(&board);

    // Header pinned to the parsed version.
    assert!(out.contains("(version 20241229)"), "header:\n{}", &out[..120]);

    // Numbered net table + contextual numbered references.
    assert!(out.contains("(net 0 \"\")"), "net table net 0");
    assert!(out.contains("(net 1 \"GND\")"), "net table / pad net 1");
    assert!(out.contains("(net 1)"), "track/via/zone numbered net ref");
    assert!(out.contains("(net_name \"GND\")"), "zone net_name");
    // The modern name-only form must NOT appear.
    assert!(!out.contains("(net \"GND\")"), "no name-only net refs:\n{out}");

    // KiCad-9 tenting form; no IPC-4761 / jumper / net-chain tokens.
    assert!(out.contains("(tenting front back)"), "v9 tenting form");
    for tok in [
        "(covering",
        "(plugging",
        "(capping",
        "(filling",
        "duplicate_pad_numbers_are_jumpers",
        "jumper_pad_groups",
        "net_chains",
        "spec_frequency",
        "dielectric_model",
    ] {
        assert!(!out.contains(tok), "master-only token {tok} leaked:\n{out}");
    }

    // Our own parser re-opens the downgraded output with the model intact.
    let re = parse(&out);
    assert_eq!(re.file_format_version_at_load, 20241229);
    assert_eq!(re.net_info.net_count(), 2);
    assert_eq!(re.tracks.len(), 2);
    assert_eq!(re.zones.len(), 1);
    assert_eq!(re.zones[0].connected.net_code, 1);
    assert_eq!(re.footprints[0].pads[0].connected.net_code, 1);
}

#[test]
fn pre_v9_input_is_upgraded_to_v9() {
    // KiCad 9.0.2 always writes ITS OWN version on save; an older file is
    // upgraded to 20241229 the same way.
    let older = V9_BOARD.replace("(version 20241229)", "(version 20240108)");
    let board = parse(&older);
    assert_eq!(board.file_format_version_at_load, 20240108);
    let out = save_board_to_string_preserving_version(&board);
    assert!(out.contains("(version 20241229)"));
    assert!(out.contains("(net 1 \"GND\")"));
}

#[test]
fn master_input_keeps_master_format() {
    let board = parse(V9_BOARD);
    // The plain (master) save is unchanged by the downgrade machinery:
    // current version header and name-only net references.
    let out = save_board_to_string(&board);
    assert!(out.contains(&format!(
        "(version {})",
        kicad_pcb::board::SEXPR_BOARD_FILE_VERSION
    )));
    assert!(out.contains("(net \"GND\")"), "master name-only nets");
    assert!(!out.contains("(net 1 \"GND\")"), "no net table at master");
    // Master tenting is the block form (prettified across lines): the bare
    // v9 token list must be gone and the per-side bools present.
    assert!(!out.contains("(tenting front back)"), "no v9 tenting at master");
    assert!(out.contains("(front yes)"), "master tenting block form");
}
