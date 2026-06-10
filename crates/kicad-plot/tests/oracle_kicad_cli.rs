//! ORACLE test: run the C++ `kicad-cli pcb export gerbers` on a small corpus
//! board and compare our primitive-level emission conventions (FS/MO header
//! lines, aperture definitions/macro syntax, flash/attribute records)
//! against the oracle's output with targeted string asserts.
//!
//! We cannot plot a whole board yet, so this does NOT diff whole files; it
//! checks that the conventions our plotter produces byte-match the lines the
//! oracle produces for equivalent primitives.

use std::process::Command;

use kicad_math::{Vector2I, ANGLE_0};
use kicad_plot::gbr_metadata::{gbr_make_project_guid_from_string, GbrApertureAttrib};
use kicad_plot::types::PlotData;
use kicad_plot::{GbrMetadata, GerberPlotter, Plotter, GBR_NETINFO_NET, GBR_NETINFO_PAD};

const MM: i32 = 1_000_000;

const BOARD: &str = "/root/workspace/kicad/qa/data/pcbnew/footprints_load_save.kicad_pcb";

fn run_oracle() -> Option<String> {
    let dir = std::env::temp_dir().join("kicad_plot_oracle");
    let _ = std::fs::create_dir_all(&dir);

    let status = Command::new("kicad-cli")
        .args(["pcb", "export", "gerbers", "--layers", "F.Cu", "-o"])
        .arg(&dir)
        .arg(BOARD)
        .status()
        .ok()?;

    if !status.success() {
        return None;
    }

    let gbr = dir.join("footprints_load_save-F_Cu.gtl");
    std::fs::read_to_string(gbr).ok()
}

#[test]
fn gerber_conventions_match_kicad_cli() {
    let Some(oracle) = run_oracle() else {
        // kicad-cli not available in this environment; the remaining gerber
        // tests still validate our output, so just skip.
        eprintln!("kicad-cli unavailable - skipping oracle test");
        return;
    };

    // ---- our synthetic plot reproducing the board's primitives ----
    // footprints_load_save.kicad_pcb has a 2x2mm rect pad "1" and a 2x2mm
    // oval pad "2" on a footprint with reference "REF**", net-less.
    let mut p = GerberPlotter::new();
    p.state_mut().creator = "kicad-rs".to_owned();
    p.set_viewport(Vector2I::new(0, 0), 2540.0, 1.0, false);
    p.set_gerber_coordinates_format(6, false);
    p.start_plot("1");

    let mut meta = GbrMetadata::new();
    meta.set_aperture_attrib(GbrApertureAttrib::ComponentPad);
    meta.set_net_attrib_type(GBR_NETINFO_PAD | GBR_NETINFO_NET);
    meta.set_cmp_reference("REF**");
    meta.set_pad_name("1", false, false);
    let data = PlotData::Gerber(&meta);

    p.flash_pad_rect(
        Vector2I::new(100 * MM, 100 * MM),
        Vector2I::new(2 * MM, 2 * MM),
        ANGLE_0,
        Some(&data),
    );

    let mut meta2 = meta.clone();
    meta2.set_pad_name("2", false, false);
    let data2 = PlotData::Gerber(&meta2);
    p.flash_pad_oval(
        Vector2I::new(115 * MM, 100 * MM),
        Vector2I::new(2 * MM, 2 * MM),
        ANGLE_0,
        Some(&data2),
    );

    p.end_plot();
    let ours = String::from_utf8(p.into_output()).expect("ascii");

    // ---- header conventions ----
    for line in [
        "%FSLAX46Y46*%",
        "G04 Gerber Fmt 4.6, Leading zero omitted, Abs format (unit mm)*",
        "%MOMM*%",
        "%LPD*%",
        "G01*",
        "G04 APERTURE LIST*",
        "G04 APERTURE END LIST*",
        "M02*",
    ] {
        assert!(oracle.contains(&format!("{line}\n")), "oracle lost convention {line}");
        assert!(ours.contains(&format!("{line}\n")), "we lost convention {line}\n{ours}");
    }

    // ---- aperture definition + attribute conventions, byte for byte ----
    // The oracle defines: %TA.AperFunction,ComponentPad*% / %ADD10R,2.000000X2.000000*% / %TD*%
    let oracle_add_r = "%TA.AperFunction,ComponentPad*%\n%ADD10R,2.000000X2.000000*%\n%TD*%\n";
    assert!(oracle.contains(oracle_add_r), "oracle aperture block changed");
    assert!(ours.contains(oracle_add_r), "our aperture block differs:\n{ours}");

    let oracle_add_o = "%ADD11O,2.000000X2.000000*%";
    assert!(oracle.contains(oracle_add_o));
    assert!(ours.contains(oracle_add_o), "{}", ours);

    // ---- flash + object attribute conventions ----
    // Pad 1 at (100, 100) mm: D10 select, TO.P with escaped "REF**", N/C net,
    // then the flash itself.
    let flash_block = "D10*\n%TO.P,REF\\u002A\\u002A,1*%\n%TO.N,N/C*%\nX100000000Y-100000000D03*\n";
    assert!(oracle.contains(flash_block), "oracle flash block changed");
    assert!(ours.contains(flash_block), "our flash block differs:\n{ours}");

    // Pad 2 flash position
    assert!(oracle.contains("X115000000Y-100000000D03*\n"));
    assert!(ours.contains("X115000000Y-100000000D03*\n"), "{}", ours);
}

#[test]
fn project_guid_matches_kicad_cli() {
    let Some(oracle) = run_oracle() else {
        eprintln!("kicad-cli unavailable - skipping oracle test");
        return;
    };

    // The oracle %TF.ProjectId line embeds GbrMakeProjectGUIDfromString of
    // the project name.
    let guid = gbr_make_project_guid_from_string("footprints_load_save");
    let expected = format!("%TF.ProjectId,footprints_load_save,{},rev?*%", guid);
    assert!(
        oracle.contains(&expected),
        "GUID mismatch: expected {expected} in oracle header"
    );
}
