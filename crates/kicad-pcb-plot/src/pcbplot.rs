//! Port of `pcbnew/pcbplot.cpp`: Gerber Protel extensions, the X2 header
//! attributes (`TF.GenerationSoftware`, `TF.CreationDate`, `TF.ProjectId`,
//! `TF.SameCoordinates`, `TF.FileFunction`, `TF.FilePolarity`).

use kicad_pcb::board::Board;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_plot::gbr_metadata::gbr_make_project_guid_from_string;

use crate::any_plotter::AnyPlotter;
use crate::text_resolver::{expand_project_text_vars, expand_text_vars};

/// `GetGerberProtelExtension` (`pcbplot.cpp:43`).
pub fn gerber_protel_extension(layer: PcbLayerId) -> String {
    if layer.is_copper() {
        if layer == PcbLayerId::FCu {
            "gtl".to_owned()
        } else if layer == PcbLayerId::BCu {
            "gbl".to_owned()
        } else {
            format!("g{}", copper_layer_to_ordinal(layer))
        }
    } else {
        match layer {
            PcbLayerId::BAdhes => "gba".to_owned(),
            PcbLayerId::FAdhes => "gta".to_owned(),
            PcbLayerId::BPaste => "gbp".to_owned(),
            PcbLayerId::FPaste => "gtp".to_owned(),
            PcbLayerId::BSilkS => "gbo".to_owned(),
            PcbLayerId::FSilkS => "gto".to_owned(),
            PcbLayerId::BMask => "gbs".to_owned(),
            PcbLayerId::FMask => "gts".to_owned(),
            PcbLayerId::EdgeCuts => "gm1".to_owned(),
            _ => "gbr".to_owned(),
        }
    }
}

/// `CopperLayerToOrdinal` (`layer_ids.h`): F_Cu → 0, In1 → 1, …, B_Cu →
/// copper count - 1; for the Protel extension only inner layers reach here.
fn copper_layer_to_ordinal(layer: PcbLayerId) -> i32 {
    match layer {
        PcbLayerId::FCu => 0,
        PcbLayerId::BCu => 31,
        other => {
            let v = other as i32;
            // inner layers are 4, 6, 8, ... → ordinal 1, 2, 3, ...
            (v - 2) / 2
        }
    }
}

/// `GetGerberFileFunctionAttribute` (`pcbplot.cpp:82`).
pub fn gerber_file_function_attribute(board: &Board, layer: PcbLayerId) -> String {
    let attrib: String = match layer {
        PcbLayerId::FAdhes => "Glue,Top".to_owned(),
        PcbLayerId::BAdhes => "Glue,Bot".to_owned(),
        PcbLayerId::FSilkS => "Legend,Top".to_owned(),
        PcbLayerId::BSilkS => "Legend,Bot".to_owned(),
        PcbLayerId::FMask => "Soldermask,Top".to_owned(),
        PcbLayerId::BMask => "Soldermask,Bot".to_owned(),
        PcbLayerId::FPaste => "Paste,Top".to_owned(),
        PcbLayerId::BPaste => "Paste,Bot".to_owned(),
        PcbLayerId::EdgeCuts => "Profile,NP".to_owned(),
        PcbLayerId::DwgsUser => "OtherDrawing,Comment".to_owned(),
        PcbLayerId::CmtsUser => "Other,Comment".to_owned(),
        PcbLayerId::Eco1User => "Other,ECO1".to_owned(),
        PcbLayerId::Eco2User => "Other,ECO2".to_owned(),
        PcbLayerId::BFab => "AssemblyDrawing,Bot".to_owned(),
        PcbLayerId::FFab => "AssemblyDrawing,Top".to_owned(),
        PcbLayerId::BCu => format!("Copper,L{},Bot", board.copper_layer_count()),
        PcbLayerId::FCu => "Copper,L1,Top".to_owned(),
        other => {
            if other.is_copper() {
                let ly_id = ((other as i32 - PcbLayerId::BCu as i32) / 2) + 1;
                format!("Copper,L{ly_id},Inr")
            } else {
                "Other,User".to_owned()
            }
        }
    };

    format!("%TF.FileFunction,{attrib}*%")
}

/// `GetGerberFilePolarityAttribute` (`pcbplot.cpp:210`).
pub fn gerber_file_polarity_attribute(layer: PcbLayerId) -> String {
    let polarity = match layer {
        PcbLayerId::FAdhes
        | PcbLayerId::BAdhes
        | PcbLayerId::FSilkS
        | PcbLayerId::BSilkS
        | PcbLayerId::FPaste
        | PcbLayerId::BPaste => 1,
        PcbLayerId::FMask | PcbLayerId::BMask => -1,
        other => {
            if other.is_copper() {
                1
            } else {
                0
            }
        }
    };

    match polarity {
        1 => "%TF.FilePolarity,Positive*%".to_owned(),
        -1 => "%TF.FilePolarity,Negative*%".to_owned(),
        _ => String::new(),
    }
}

/// `makeStringCompatX1` (`pcbplot.cpp:271`).
fn make_string_compat_x1(text: &str, use_x1_compatibility_mode: bool) -> String {
    if use_x1_compatibility_mode {
        format!("G04 #@! {}", text.replace('%', ""))
    } else {
        text.to_owned()
    }
}

/// `replaceReservedCharsField` (`pcbplot.cpp:287`).
fn replace_reserved_chars_field(msg: &str) -> String {
    msg.replace(',', "_").replace('*', "\\u002A").replace('%', "\\u0025")
}

/// `GbrMakeCreationDateAttributeString( GBR_NC_STRING_FORMAT_X2 / X1 )`
/// (`common/gbr_metadata.cpp`): "%TF.CreationDate,<ISO8601 date>*%".
///
/// The date is volatile and normalized away by the parity tests; UTC with a
/// `+00:00` offset is used (the C++ uses local time with its UTC offset).
fn gbr_creation_date_attribute(use_x1: bool) -> String {
    let date = format!("{}+00:00", kicad_plot::format::iso8601_datetime('T'));
    let text = format!("%TF.CreationDate,{date}*%");
    make_string_compat_x1(&text, use_x1)
}

/// `AddGerberX2Header` (`pcbplot.cpp:294`).
///
/// `version` is the `GetBuildVersion()` string (e.g. "9.0.2").
pub fn add_gerber_x2_header(
    plotter: &mut AnyPlotter,
    board: &Board,
    use_x1_compatibility_mode: bool,
    version: &str,
) {
    // %TF.GenerationSoftware,<vendor>,<application name>[,<version>]*%
    let text = format!("%TF.GenerationSoftware,KiCad,Pcbnew,{version}*%");
    plotter.add_line_to_header(make_string_compat_x1(&text, use_x1_compatibility_mode));

    // TF.CreationDate
    plotter.add_line_to_header(gbr_creation_date_attribute(use_x1_compatibility_mode));

    // %TF.ProjectId,<project id>,<project GUID>,<revision id>*%
    let full_name = board.file_name.rsplit(['/', '\\']).next().unwrap_or("");
    let guid = gbr_make_project_guid_from_string(full_name);

    let name_no_ext = match full_name.rfind('.') {
        Some(idx) => &full_name[..idx],
        None => full_name,
    };
    let msg = replace_reserved_chars_field(name_no_ext);

    // ExpandTextVars( GetTitleBlock().GetRevision(), GetProject() )
    let mut rev = match board.project.as_ref() {
        Some(project) => expand_project_text_vars(&board.title_block.revision, project),
        None => expand_text_vars(&board.title_block.revision, &|_t: &str, _d: i32| None, 0),
    };
    rev = replace_reserved_chars_field(&rev);

    if rev.is_empty() {
        rev = "rev?".to_owned();
    }

    let text = format!("%TF.ProjectId,{},{},{}*%", to_ascii(&msg), guid, to_ascii(&rev));
    plotter.add_line_to_header(make_string_compat_x1(&text, use_x1_compatibility_mode));

    // TF.SameCoordinates
    let mut registration_id = "Original".to_owned();
    let aux_origin = board.design_settings.aux_origin;

    if board.design_settings.plot_options.use_aux_origin && aux_origin.x != 0 && aux_origin.y != 0 {
        registration_id = format!("PX{:x}PY{:x}", aux_origin.x, aux_origin.y);
    }

    let text = format!("%TF.SameCoordinates,{registration_id}*%");
    plotter.add_line_to_header(make_string_compat_x1(&text, use_x1_compatibility_mode));
}

/// `wxString::ToAscii()`: non-ASCII chars become '_'.
fn to_ascii(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii() { c } else { '_' }).collect()
}

/// `AddGerberX2Attribute` (`pcbplot.cpp:360`).
pub fn add_gerber_x2_attribute(
    plotter: &mut AnyPlotter,
    board: &Board,
    layer: PcbLayerId,
    use_x1_compatibility_mode: bool,
    version: &str,
) {
    add_gerber_x2_header(plotter, board, use_x1_compatibility_mode, version);

    // TF.FileFunction
    let text = gerber_file_function_attribute(board, layer);
    plotter.add_line_to_header(make_string_compat_x1(&text, use_x1_compatibility_mode));

    // TF.FilePolarity
    let text = gerber_file_polarity_attribute(layer);

    if !text.is_empty() {
        plotter.add_line_to_header(make_string_compat_x1(&text, use_x1_compatibility_mode));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cited from `pcbplot.cpp:43` (GetGerberProtelExtension).
    #[test]
    fn protel_extensions() {
        assert_eq!(gerber_protel_extension(PcbLayerId::FCu), "gtl");
        assert_eq!(gerber_protel_extension(PcbLayerId::BCu), "gbl");
        assert_eq!(gerber_protel_extension(PcbLayerId::In1Cu), "g1");
        assert_eq!(gerber_protel_extension(PcbLayerId::In2Cu), "g2");
        assert_eq!(gerber_protel_extension(PcbLayerId::FMask), "gts");
        assert_eq!(gerber_protel_extension(PcbLayerId::EdgeCuts), "gm1");
        assert_eq!(gerber_protel_extension(PcbLayerId::DwgsUser), "gbr");
    }

    /// Cited from `pcbplot.cpp:82` (GetGerberFileFunctionAttribute).
    #[test]
    fn file_function() {
        let board = Board::default();
        assert_eq!(
            gerber_file_function_attribute(&board, PcbLayerId::FCu),
            "%TF.FileFunction,Copper,L1,Top*%"
        );
        assert_eq!(
            gerber_file_function_attribute(&board, PcbLayerId::BCu),
            "%TF.FileFunction,Copper,L2,Bot*%"
        );
        assert_eq!(
            gerber_file_function_attribute(&board, PcbLayerId::In1Cu),
            "%TF.FileFunction,Copper,L2,Inr*%"
        );
        assert_eq!(
            gerber_file_function_attribute(&board, PcbLayerId::FMask),
            "%TF.FileFunction,Soldermask,Top*%"
        );
        assert_eq!(
            gerber_file_polarity_attribute(PcbLayerId::FMask),
            "%TF.FilePolarity,Negative*%"
        );
        assert_eq!(
            gerber_file_polarity_attribute(PcbLayerId::FCu),
            "%TF.FilePolarity,Positive*%"
        );
        assert_eq!(gerber_file_polarity_attribute(PcbLayerId::DwgsUser), "");
    }
}
