//! Shared plumbing for the `pcb export *` handlers — board loading, the
//! `convertLayerArg` layer-string → `LSEQ` resolver, output-path/dir helpers,
//! and the build-version string.
//!
//! Mirrors the bits of `PCBNEW_JOBS_HANDLER` (`pcbnew/pcbnew_jobs_handler.cpp`)
//! that the export jobs share: `convertLayerArg` (`:523`), `getBoard`,
//! `resolveJobOutputPath` and `PATHS::EnsurePathExists`.

use std::path::{Path, PathBuf};

use kicad_pcb::board::{standard_layer_name, Board};
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

/// Build-version string used in fab/plot headers (`GetBuildVersion()`), kept in
/// sync with the oracle: kicad-fab uses `KICAD_FAB_VERSION` (default `9.0.2`).
pub const GENERATOR_VERSION: &str = "9.0.2";

/// `getBoard(filename)` — load and parse a `.kicad_pcb`. Returns `None` on any
/// read/parse failure (→ `ERR_INVALID_INPUT_FILE`).
pub fn load_board(input: &str) -> Option<Board> {
    let data = std::fs::read(input).ok()?;
    // Sniff format (legacy `.brd` vs s-expression `.kicad_pcb`) like IO_MGR.
    let mut board = kicad_pcb::load_board_bytes(&data, input).ok()?;
    board.file_name = input.to_owned();
    Some(board)
}

/// `PCBNEW_JOBS_HANDLER::convertLayerArg` (`pcbnew_jobs_handler.cpp:523`).
///
/// Resolves a comma-separated layer-name list into an ordered layer sequence.
/// Tries, per token: the board's user layer name, the canonical pcb-file name
/// (`LSET::Name`), the GUI canonical name (`LayerName`), then the grouped
/// tokens (`*`, `*.Cu`, `F&B.Cu`, `*.Mask`, …). Unknown tokens are reported on
/// stderr (`Invalid layer name '<tok>'`).
pub fn convert_layer_arg(layer_string: &str, board: &Board) -> (Vec<PcbLayerId>, String) {
    let mut diagnostics = String::new();
    let mut out: Vec<PcbLayerId> = Vec::new();

    let push = |set: Lset, out: &mut Vec<PcbLayerId>| {
        // LSET::Seq() (no sequence) → set layers in ascending ID order.
        for l in set.iter() {
            out.push(l);
        }
    };

    for raw in layer_string.split(',') {
        let token = raw.trim();
        if token.is_empty() {
            continue;
        }

        // 1) grouped pcb-file masks (highest-priority special tokens).
        if let Some(set) = grouped_mask(token) {
            push(set, &mut out);
            continue;
        }

        // 2) board user-name → layer (iterate enabled+all layers).
        if let Some(layer) = board_user_layer(board, token) {
            out.push(layer);
            continue;
        }

        // 3) canonical pcb-file name (LSET::Name). `name_to_layer` returns
        // `UndefinedLayer` (-1) for an unknown name, so reject the sentinels.
        if let Some(layer) = Lset::name_to_layer(token) {
            if !matches!(
                layer,
                PcbLayerId::UndefinedLayer | PcbLayerId::UnselectedLayer
            ) {
                out.push(layer);
                continue;
            }
        }

        // 4) GUI canonical name (LayerName / standard_layer_name).
        if let Some(layer) = gui_name_to_layer(token) {
            out.push(layer);
            continue;
        }

        diagnostics.push_str(&format!("Invalid layer name '{token}'\n"));
    }

    (out, diagnostics)
}

fn grouped_mask(token: &str) -> Option<Lset> {
    use PcbLayerId::*;
    let s = match token {
        "*" => Lset::all_layers_mask(),
        "*.Cu" => Lset::all_cu(),
        "*In.Cu" => Lset::internal_cu_mask(),
        "F&B.Cu" => Lset::from_layers(&[FCu, BCu]),
        "*.Adhes" => Lset::from_layers(&[BAdhes, FAdhes]),
        "*.Paste" => Lset::from_layers(&[BPaste, FPaste]),
        "*.Mask" => Lset::from_layers(&[BMask, FMask]),
        "*.SilkS" => Lset::from_layers(&[BSilkS, FSilkS]),
        "*.Fab" => Lset::from_layers(&[BFab, FFab]),
        "*.CrtYd" => Lset::from_layers(&[BCrtYd, FCrtYd]),
        // GUI grouped names
        "*.Adhesive" => Lset::from_layers(&[BAdhes, FAdhes]),
        "*.Silkscreen" => Lset::from_layers(&[BSilkS, FSilkS]),
        "*.Courtyard" => Lset::from_layers(&[BCrtYd, FCrtYd]),
        _ => return None,
    };
    Some(s)
}

/// Match a token against every layer's board user name.
fn board_user_layer(board: &Board, token: &str) -> Option<PcbLayerId> {
    Lset::all_layers_mask()
        .iter()
        .find(|&layer| board.layer_name(layer) == token)
}

/// Match a token against the GUI canonical (`LayerName`) name.
fn gui_name_to_layer(token: &str) -> Option<PcbLayerId> {
    Lset::all_layers_mask()
        .iter()
        .find(|&layer| standard_layer_name(layer) == token)
}

/// `resolveJobOutputPath` for a *directory* output (gerbers/drill): the
/// configured `--output` directory or, when empty, the board's directory.
/// Mirrors `PATHS::EnsurePathExists` by creating it.
pub fn ensure_output_dir(input: &str, configured: &str) -> std::io::Result<PathBuf> {
    let dir = if configured.is_empty() {
        Path::new(input)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    } else {
        PathBuf::from(configured)
    };
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Board file base name (no directory, no extension) — `wxFileName(brd).GetName()`.
pub fn board_base_name(board: &Board) -> String {
    let full = board.file_name.rsplit(['/', '\\']).next().unwrap_or("");
    match full.rfind('.') {
        Some(idx) => full[..idx].to_owned(),
        None => full.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_and_canonical() {
        let board = Board::default();
        let (seq, diag) = convert_layer_arg("F.Cu,B.Cu", &board);
        assert_eq!(seq, vec![PcbLayerId::FCu, PcbLayerId::BCu]);
        assert!(diag.is_empty());

        let (seq, diag) = convert_layer_arg("F&B.Cu", &board);
        assert_eq!(seq, vec![PcbLayerId::FCu, PcbLayerId::BCu]);
        assert!(diag.is_empty());

        let (_, diag) = convert_layer_arg("Bogus.Layer", &board);
        assert_eq!(diag, "Invalid layer name 'Bogus.Layer'\n");
    }

    #[test]
    fn gui_name() {
        let board = Board::default();
        let (seq, _) = convert_layer_arg("F.Silkscreen", &board);
        assert_eq!(seq, vec![PcbLayerId::FSilkS]);
    }
}
