//! Oracle comparison test (ignored: requires kicad-cli 9.0.2 + writes temp
//! files). Compares this engine's unconnected ratsnest-edge count against
//! `kicad-cli pcb drc --format json` `unconnected_items` for a set of
//! KiCad-9.0-format boards.
//!
//! Run with:
//!   cargo test -p kicad-connectivity --test oracle -- --ignored --nocapture
//!
//! Whitelisted boards have a documented 9.0.2-vs-master semantic gap in the
//! recursive `remove_unused_layers` via-flashing resolution
//! (`PAD::FlashLayer` / `CONNECTIVITY_DATA::IsConnectedOnLayer`); see
//! COVERAGE.md.

use std::path::Path;
use std::process::Command;

use kicad_connectivity::ConnectivityData;
use kicad_pcb::pcb_io_kicad_sexpr_parser::parse_board_bytes;

/// Boards with a known, documented 9.0.2-vs-master connectivity semantic gap
/// (conditionally-flashed `remove_unused_layers` vias / topology corner cases).
const WHITELIST: &[&str] = &[
    "issue22010.kicad_pcb",
    "issue23719.kicad_pcb",
    "topology_mismatch.kicad_pcb",
];

fn oracle_unconnected(path: &Path) -> Option<usize> {
    let out = std::env::temp_dir().join(format!(
        "conn_oracle_{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&out);
    let status = Command::new("kicad-cli")
        .args(["pcb", "drc", "--format", "json", "-o"])
        .arg(&out)
        .arg(path)
        .output();
    let status = status.ok()?;
    if !status.status.success() && !out.exists() {
        return None;
    }
    let text = std::fs::read_to_string(&out).ok()?;
    let _ = std::fs::remove_file(&out);
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let arr = json.get("unconnected_items")?.as_array()?;
    Some(arr.len())
}

#[test]
#[ignore]
fn oracle_unconnected_matches() {
    // KiCad-9.0-format boards (version 20241229) that kicad-cli 9.0.2 can load.
    let candidates = [
        "/root/workspace/kicad/demos/kit-dev-coldfire-xilinx_5213/kit-dev-coldfire-xilinx_5213.kicad_pcb",
        "/root/workspace/kicad/demos/ecc83/ecc83-pp.kicad_pcb",
        "/root/workspace/kicad/demos/complex_hierarchy/complex_hierarchy.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue22794.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue22798.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue20480/issue20480.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue21184/issue21184.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue21564/issue21564.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue23515/issue23515.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue24264/issue24264.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue23123_minimal.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue22536.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/soldermask_bridge_all_tracks.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue21746/issue21746.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/creepage/creepage_malformed_edge.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue21739/topology_mismatch.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue22010/issue22010.kicad_pcb",
        "/root/workspace/kicad/qa/data/pcbnew/issue23719.kicad_pcb",
    ];

    let mut compared = 0;
    let mut exact = 0;
    let mut unexplained = 0;

    for c in candidates {
        let path = Path::new(c);
        if !path.exists() {
            continue;
        }
        let oracle = match oracle_unconnected(path) {
            Some(o) => o,
            None => continue, // oracle couldn't load the board; skip
        };
        let bytes = std::fs::read(path).unwrap();
        let board = parse_board_bytes(&bytes, c).unwrap();
        let conn = ConnectivityData::build(&board);
        let mine = conn.unconnected_count(true);

        compared += 1;
        let name = path.file_name().unwrap().to_string_lossy();
        if mine == oracle {
            exact += 1;
        } else if WHITELIST.contains(&name.as_ref()) {
            eprintln!("WHITELISTED gap: {name}: oracle={oracle} mine={mine}");
        } else {
            unexplained += 1;
            eprintln!("UNEXPLAINED: {name}: oracle={oracle} mine={mine}");
        }
    }

    eprintln!("oracle: {compared} compared, {exact} exact, {unexplained} unexplained");
    assert!(compared >= 10, "need >=10 oracle comparisons, got {compared}");
    assert_eq!(unexplained, 0, "unexplained oracle mismatches must be zero");
}
