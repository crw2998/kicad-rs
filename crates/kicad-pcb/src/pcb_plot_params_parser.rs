//! Port of `PCB_PLOT_PARAMS_PARSER` (`pcbnew/pcb_plot_params.cpp:563`) —
//! parser for the `(pcbplotparams ...)` block inside `(setup ...)`.
//!
//! The C++ runs a dedicated lexer (pcb_plot_params.keywords) synchronized
//! with the caller's reader; here the caller's lexer is borrowed directly
//! and tokens are matched by text. `tests/pcb_keywords_match_cpp.rs` checks
//! the dispatch table against `common/pcb_plot_params.keywords`.

use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::{DsnLexer, Keyword, Token};

use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::pcb_plot_params::{
    DrillMarks, DxfUnits, PcbPlotParams, PlotFormat, PlotTextMode, GBR_DEFAULT_PRECISION,
    MAX_PNG_DPI, MIN_PNG_DPI, SVG_PRECISION_MAX, SVG_PRECISION_MIN,
};

/// Every keyword in `common/pcb_plot_params.keywords`, in file order (for
/// the keyword-table parity test).
pub const PLOT_PARAMS_KEYWORDS: &[&str] = &[
    "creategerberjobfile",
    "crossoutdnponfab",
    "dashed_line_dash_ratio",
    "dashed_line_gap_ratio",
    "disableapertmacros",
    "drillshape",
    "dxfimperialunits",
    "dxfpolygonmode",
    "dxfusepcbnewfont",
    "excludeedgelayer",
    "false",
    "gerberprecision",
    "hidednponfab",
    "hpglpendiameter",
    "hpglpennumber",
    "hpglpenoverlay",
    "hpglpenspeed",
    "layerselection",
    "plot_on_all_layers_selection",
    "linewidth",
    "mirror",
    "mode",
    "no",
    "outputdirectory",
    "outputformat",
    "pcbplotparams",
    "pdf_back_fp_property_popups",
    "pdf_front_fp_property_popups",
    "pdf_metadata",
    "pdf_single_document",
    "plotframeref",
    "plotfptext",
    "plot_black_and_white",
    "plotinvisibletext",
    "plotpadnumbers",
    "plotreference",
    "plotvalue",
    "pngantialias",
    "pngdpi",
    "psa4output",
    "pscolor",
    "psnegative",
    "scaleselection",
    "sketchpadsonfab",
    "sketchdnponfab",
    "subtractmaskfromsilk",
    "svgprecision",
    "svguseinch",
    "true",
    "useauxorigin",
    "usegerberextensions",
    "viasonmask",
    "usegerberattributes",
    "usegerberadvancedattributes",
    "yes",
];

/// `PCB_PLOT_PARAMS_PARSER::parseBool()`.
fn parse_bool<K: Keyword>(lexer: &mut DsnLexer<'_, K>) -> Result<bool, Error> {
    let tok = lexer.next_tok()?;
    if !tok.is_symbol() {
        return Err(lexer.expecting_tok(Token::Symbol));
    }

    match lexer.curr_text() {
        "false" | "no" => Ok(false),
        "true" | "yes" => Ok(true),
        _ => Err(lexer.expecting("true, false, yes, or no")),
    }
}

/// `PCB_PLOT_PARAMS_PARSER::parseInt( aMin, aMax )` — clamps.
fn parse_int<K: Keyword>(lexer: &mut DsnLexer<'_, K>, min: i32, max: i32) -> Result<i32, Error> {
    let tok = lexer.next_tok()?;
    if !tok.is_number() {
        return Err(lexer.expecting_tok(Token::Number));
    }
    Ok(crate::pcb_io_kicad_sexpr_parser::strtol10(lexer.curr_text()).clamp(min, max))
}

/// `PCB_PLOT_PARAMS_PARSER::parseDouble()`.
fn parse_double<K: Keyword>(lexer: &mut DsnLexer<'_, K>) -> Result<f64, Error> {
    let tok = lexer.next_tok()?;
    if !tok.is_number() {
        return Err(lexer.expecting_tok(Token::Number));
    }
    lexer.parse_double()
}

/// `PCB_PLOT_PARAMS_PARSER::skipCurrent()`.
fn skip_current<K: Keyword>(lexer: &mut DsnLexer<'_, K>) -> Result<(), Error> {
    let mut curr_level = 0;
    loop {
        let token = lexer.next_tok()?;
        match token {
            Token::Eof => return Ok(()),
            Token::Left => curr_level -= 1,
            Token::Right => {
                curr_level += 1;
                if curr_level > 0 {
                    return Ok(());
                }
            }
            _ => {}
        }
    }
}

/// These are the layer IDs from before commit 5e0abadb (legacy numbering);
/// `s_legacyLayerIdMap` flattened into (legacy bit, new layer) pairs.
const LEGACY_LAYER_MAP: &[(u32, PcbLayerId)] = &[
    (0, PcbLayerId::FCu),
    (1, PcbLayerId::In1Cu),
    (2, PcbLayerId::In2Cu),
    (3, PcbLayerId::In3Cu),
    (4, PcbLayerId::In4Cu),
    (5, PcbLayerId::In5Cu),
    (6, PcbLayerId::In6Cu),
    (7, PcbLayerId::In7Cu),
    (8, PcbLayerId::In8Cu),
    (9, PcbLayerId::In9Cu),
    (10, PcbLayerId::In10Cu),
    (11, PcbLayerId::In11Cu),
    (12, PcbLayerId::In12Cu),
    (13, PcbLayerId::In13Cu),
    (14, PcbLayerId::In14Cu),
    (15, PcbLayerId::In15Cu),
    (16, PcbLayerId::In16Cu),
    (17, PcbLayerId::In17Cu),
    (18, PcbLayerId::In18Cu),
    (19, PcbLayerId::In19Cu),
    (20, PcbLayerId::In20Cu),
    (21, PcbLayerId::In21Cu),
    (22, PcbLayerId::In22Cu),
    (23, PcbLayerId::In23Cu),
    (24, PcbLayerId::In24Cu),
    (25, PcbLayerId::In25Cu),
    (26, PcbLayerId::In26Cu),
    (27, PcbLayerId::In27Cu),
    (28, PcbLayerId::In28Cu),
    (29, PcbLayerId::In29Cu),
    (30, PcbLayerId::In30Cu),
    (31, PcbLayerId::BCu),
    (32, PcbLayerId::BAdhes),
    (33, PcbLayerId::FAdhes),
    (34, PcbLayerId::BPaste),
    (35, PcbLayerId::FPaste),
    (36, PcbLayerId::BSilkS),
    (37, PcbLayerId::FSilkS),
    (38, PcbLayerId::BMask),
    (39, PcbLayerId::FMask),
    (40, PcbLayerId::DwgsUser),
    (41, PcbLayerId::CmtsUser),
    (42, PcbLayerId::Eco1User),
    (43, PcbLayerId::Eco2User),
    (44, PcbLayerId::EdgeCuts),
    (45, PcbLayerId::Margin),
    (46, PcbLayerId::BCrtYd),
    (47, PcbLayerId::FCrtYd),
    (48, PcbLayerId::BFab),
    (49, PcbLayerId::FFab),
    (50, PcbLayerId::User1),
    (51, PcbLayerId::User2),
    (52, PcbLayerId::User3),
    (53, PcbLayerId::User4),
    (54, PcbLayerId::User5),
    (55, PcbLayerId::User6),
    (56, PcbLayerId::User7),
    (57, PcbLayerId::User8),
    (58, PcbLayerId::User9),
    (59, PcbLayerId::Rescue),
];

/// `remapLegacyLayerLSET` — the hex text is a `BASE_SET` over the legacy
/// 60-layer numbering.
fn remap_legacy_layer_lset(hex: &str) -> Lset {
    // BASE_SET::ParseHex: hex chars from the right hold bits 0..3, 4..7, ...
    // with `_` separators skipped and parsing stopping at the first non-hex
    // character.
    let mut bits: u128 = 0;
    let mut nibble = 0usize;
    for c in hex.chars().rev() {
        if c == '_' {
            continue;
        }
        let Some(v) = c.to_digit(16) else { break };
        if nibble >= 32 {
            break;
        }
        bits |= (v as u128) << (nibble * 4);
        nibble += 1;
    }

    let mut new_layers = Lset::new();
    for (legacy_bit, new_layer) in LEGACY_LAYER_MAP {
        if bits & (1u128 << legacy_bit) != 0 {
            new_layers.set(*new_layer);
        }
    }
    new_layers
}

/// `PCB_PLOT_PARAMS_PARSER::Parse( PCB_PLOT_PARAMS* )`. The caller has
/// already consumed the `pcbplotparams` token; `board_file_version` is the
/// `m_boardFileVersion` of the enclosing board (0 for standalone strings).
pub fn parse_pcb_plot_params<K: Keyword>(
    lexer: &mut DsnLexer<'_, K>,
    params: &mut PcbPlotParams,
    board_file_version: i32,
) -> Result<(), Error> {
    loop {
        let mut token = lexer.next_tok()?;

        if token == Token::Right {
            break;
        }

        if token == Token::Eof {
            // C++ `Unexpected( T_EOF )`
            return Err(lexer.unexpected_tok(Token::Eof));
        }

        if token == Token::Left {
            token = lexer.next_tok()?;
        }

        let _ = token;
        let key = lexer.curr_text().to_string();

        if key == "pcbplotparams" {
            continue;
        }

        let mut skip_right = false;

        match key.as_str() {
            "layerselection" => {
                let tok = lexer.need_symbol_or_number()?;
                let cur = lexer.curr_text().to_string();

                if tok.is_number() {
                    // pretty 3 format had a legacy Cu stack; can't be mapped
                    // without the Cu layer count, so set all layers ON.
                    params.layer_selection =
                        Lset::from_layers(&[PcbLayerId::FSilkS, PcbLayerId::BSilkS])
                            | Lset::all_cu();
                } else if let Some(hex) = cur.strip_prefix("0x") {
                    if board_file_version < 20240819 {
                        params.layer_selection = remap_legacy_layer_lset(hex);
                    } else {
                        let mut set = Lset::new();
                        set.parse_hex(hex);
                        params.layer_selection = set;
                    }
                } else {
                    return Err(lexer.expecting("integer or hex layerSelection"));
                }
            }

            "plot_on_all_layers_selection" => {
                lexer.need_symbol_or_number()?;
                let cur = lexer.curr_text().to_string();

                if let Some(hex) = cur.strip_prefix("0x") {
                    let layers = if board_file_version < 20240819 {
                        remap_legacy_layer_lset(hex)
                    } else {
                        let mut set = Lset::new();
                        set.parse_hex(hex);
                        set
                    };

                    params.plot_on_all_layers_sequence = layers.seq_stackup_for_plotting();
                } else {
                    return Err(lexer.expecting("hex plot_on_all_layers_selection"));
                }
            }

            "disableapertmacros" => params.gerber_disable_apert_macros = parse_bool(lexer)?,
            "usegerberextensions" => params.use_gerber_protel_extensions = parse_bool(lexer)?,
            "usegerberattributes" => params.use_gerber_x2_format = parse_bool(lexer)?,
            "usegerberadvancedattributes" => {
                params.include_gerber_netlist_info = parse_bool(lexer)?
            }
            "creategerberjobfile" => params.create_gerber_job_file = parse_bool(lexer)?,
            "gerberprecision" => {
                params.gerber_precision =
                    parse_int(lexer, GBR_DEFAULT_PRECISION - 1, GBR_DEFAULT_PRECISION)?
            }
            "dashed_line_dash_ratio" => params.dashed_line_dash_ratio = parse_double(lexer)?,
            "dashed_line_gap_ratio" => params.dashed_line_gap_ratio = parse_double(lexer)?,
            "svgprecision" => {
                params.svg_precision =
                    parse_int(lexer, SVG_PRECISION_MIN as i32, SVG_PRECISION_MAX as i32)? as u32
            }
            "pngdpi" => params.png_dpi = parse_int(lexer, MIN_PNG_DPI, MAX_PNG_DPI)?,
            "pngantialias" => params.png_antialias = parse_bool(lexer)?,
            "svguseinch" => {
                parse_bool(lexer)?; // unused, for compatibility
            }
            "psa4output" => params.a4_output = parse_bool(lexer)?,
            "excludeedgelayer" => {
                if !parse_bool(lexer)? {
                    params
                        .plot_on_all_layers_sequence
                        .push(PcbLayerId::EdgeCuts);
                }
            }
            "plotframeref" => params.plot_drawing_sheet = parse_bool(lexer)?,
            "viasonmask" => params.legacy_plot_via_on_mask_layer = Some(parse_bool(lexer)?),
            "useauxorigin" => params.use_aux_origin = parse_bool(lexer)?,

            // HPGL is no longer supported
            "mode" | "hpglpennumber" | "hpglpenspeed" | "hpglpenoverlay" => {
                parse_int(lexer, i32::MIN, i32::MAX)?;
            }

            "pdf_front_fp_property_popups" => {
                params.pdf_front_fp_property_popups = parse_bool(lexer)?
            }
            "pdf_back_fp_property_popups" => {
                params.pdf_back_fp_property_popups = parse_bool(lexer)?
            }
            "pdf_metadata" => params.pdf_metadata = parse_bool(lexer)?,
            "pdf_single_document" => params.pdf_single = parse_bool(lexer)?,
            "dxfpolygonmode" => params.dxf_polygon_mode = parse_bool(lexer)?,
            "dxfimperialunits" => {
                params.dxf_units = if parse_bool(lexer)? {
                    DxfUnits::Inch
                } else {
                    DxfUnits::Mm
                }
            }
            "dxfusepcbnewfont" => {
                params.text_mode = if parse_bool(lexer)? {
                    PlotTextMode::Default
                } else {
                    PlotTextMode::Native
                }
            }
            "pscolor" => {
                lexer.need_symbol()?; // never actually used
            }
            "psnegative" => params.negative = parse_bool(lexer)?,
            "plot_black_and_white" => params.black_and_white = parse_bool(lexer)?,
            "plotinvisibletext" => {
                parse_bool(lexer)?; // legacy token, no longer supported
            }
            "sketchpadsonfab" => params.sketch_pads_on_fab_layers = parse_bool(lexer)?,
            "plotpadnumbers" => params.plot_pad_numbers = parse_bool(lexer)?,
            "hidednponfab" => params.hide_dnp_fps_on_fab_layers = parse_bool(lexer)?,
            "sketchdnponfab" => params.sketch_dnp_fps_on_fab_layers = parse_bool(lexer)?,
            "crossoutdnponfab" => params.crossout_dnp_fps_on_fab_layers = parse_bool(lexer)?,
            "subtractmaskfromsilk" => params.subtract_mask_from_silk = parse_bool(lexer)?,
            "outputformat" => {
                let v = parse_int(lexer, PlotFormat::FIRST_FORMAT, PlotFormat::LAST_FORMAT)?;
                params.format = PlotFormat::from_i32(v).unwrap_or(PlotFormat::Gerber);
            }
            "mirror" => params.mirror = parse_bool(lexer)?,
            "drillshape" => {
                let v = parse_int(lexer, 0, 2)?;
                params.drill_marks = DrillMarks::from_i32(v).unwrap_or_default();
            }
            "scaleselection" => params.scale_selection = parse_int(lexer, 0, 4)?,
            "outputdirectory" => {
                lexer.need_symbol_or_number()?; // a dir name can look like a number
                params.output_directory = lexer.curr_text().to_string();
            }
            _ => {
                // skip unknown or outdated plot parameter
                skip_current(lexer)?;
                skip_right = true; // closing right token already read
            }
        }

        if !skip_right {
            lexer.need_right()?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kicad_sexpr::NoKeyword;

    #[test]
    fn parse_modern_block() {
        // A representative pcbplotparams block (the leading token has been
        // consumed by the setup parser, like the C++).
        let text = r#"
            (layerselection 0x00000000_00000000_55555555_5755f5ff)
            (plot_on_all_layers_selection 0x00000000_00000000_00000000_00000000)
            (disableapertmacros no)
            (usegerberextensions no)
            (usegerberattributes yes)
            (usegerberadvancedattributes yes)
            (creategerberjobfile yes)
            (dashed_line_dash_ratio 12.000000)
            (dashed_line_gap_ratio 3.000000)
            (svgprecision 4)
            (plotframeref no)
            (mode 1)
            (useauxorigin no)
            (hpglpennumber 1)
            (hpglpenspeed 20)
            (hpglpendiameter 15.000000)
            (pdf_front_fp_property_popups yes)
            (pdf_back_fp_property_popups yes)
            (pdf_metadata yes)
            (dxfpolygonmode yes)
            (dxfimperialunits yes)
            (dxfusepcbnewfont yes)
            (psnegative no)
            (psa4output no)
            (plotreference yes)
            (plotvalue yes)
            (plotfptext yes)
            (plotinvisibletext no)
            (sketchpadsonfab no)
            (subtractmaskfromsilk no)
            (outputformat 1)
            (mirror no)
            (drillshape 1)
            (scaleselection 1)
            (outputdirectory ""))"#;

        let mut lexer: DsnLexer<'_, NoKeyword> = DsnLexer::new(text.as_bytes(), "test");
        let mut params = PcbPlotParams::default();
        parse_pcb_plot_params(&mut lexer, &mut params, 20241229).unwrap();

        assert!(!params.gerber_disable_apert_macros);
        assert!(params.use_gerber_x2_format);
        assert_eq!(params.svg_precision, 4);
        assert_eq!(params.format, PlotFormat::Gerber);
        assert_eq!(params.drill_marks, DrillMarks::SmallDrillShape);
        assert_eq!(params.scale_selection, 1);
        assert!(params.output_directory.is_empty());
        // unknown tokens (plotreference / plotvalue / plotfptext /
        // hpglpendiameter) are skipped without error
    }

    #[test]
    fn legacy_layer_selection_remap() {
        // legacy bit 44 (Edge_Cuts) + bit 0 (F.Cu) + bit 31 (B.Cu)
        let hex = format!("{:x}", (1u64 << 44) | (1u64 << 31) | 1u64);
        let set = remap_legacy_layer_lset(&hex);
        assert!(set.test(PcbLayerId::EdgeCuts));
        assert!(set.test(PcbLayerId::FCu));
        assert!(set.test(PcbLayerId::BCu));
        assert_eq!(set.count(), 3);
    }
}
