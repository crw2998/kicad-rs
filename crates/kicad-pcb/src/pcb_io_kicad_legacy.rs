//! Port of `PCB_IO_KICAD_LEGACY`
//! (`pcbnew/pcb_io/kicad_legacy/pcb_io_kicad_legacy.cpp/.h`) — the read side
//! of the legacy plain-text `.brd` board reader. The legacy *writer* was
//! removed from KiCad long ago, so only `LoadBoard` is ported.
//!
//! The file is a flat line-oriented format (not s-expressions). Each section
//! is bracketed by `$SECTION ... $EndSECTION` tags. Coordinates are decimils
//! by default (`PCB_LEGACY_INTERNAL_UNIT 10000` ↔ the old internal unit) and
//! become millimetres after a `Units mm` line in `$GENERAL`; both are scaled
//! into nanometre BIUs by [`LegacyReader::biu_parse`].
//!
//! Deliberate deviations from the C++ (see COVERAGE.md):
//! - no append-to-existing-board mode, no progress reporter, no netclass
//!   storage beyond the legacy default-netclass fields the model already
//!   keeps (project netclasses are not in this crate);
//! - `$NCLASS` blocks are parsed and discarded (netclass *patterns* are
//!   project data); the default-netclass `TrackWidth`/`ViaSize`/… from
//!   `$SETUP` flow into `legacy_default_netclass` exactly like the C++.

#![allow(clippy::too_many_lines)]

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_core::kiid::{Kiid, KiidPath};
use kicad_core::math_util::kiround;
use kicad_eda::lib_id::LibId;
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign};
use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_poly_set::{CornerStrategy, ShapePolySet};
use kicad_math::vector2d::Vector2I;
use kicad_math::vector3::Vector3D;

use crate::board::{Board, BoardDrawingItem, TrackItem};
use crate::board_design_settings::{
    LAYER_CLASS_COPPER, LAYER_CLASS_EDGES, LAYER_CLASS_OTHERS, LAYER_CLASS_SILK,
};
use crate::footprint::{Footprint, FootprintGraphicItem, Fp3dModel};
use crate::layer_ids::{board_layer_from_legacy_id, LayerType, PcbLayerId};
use crate::lset::Lset;
use crate::netinfo::{NetinfoItem, UNCONNECTED};
use crate::pad::Pad;
use crate::padstack::{PadAttrib, PadDrillShape, PadShape, ALL_LAYERS};
use crate::pcb_dimension::{DimUnitsFormat, PcbDimAligned};
use crate::pcb_field::{FieldT, PcbField};
use crate::pcb_shape::PcbShape;
use crate::pcb_target::PcbTarget;
use crate::pcb_text::PcbText;
use crate::pcb_track::{PcbTrack, PcbVia, ViaType};
use crate::pcb_io_kicad_sexpr_parser::convert_to_new_overbar_notation;
use crate::zone::Zone;
use crate::zone_settings::{ZoneBorderDisplayStyle, ZoneFillMode};
use crate::zones::ZoneConnection;
use kicad_eda::eda_shape::ShapeT;
use kicad_eda::stroke_params::LineStyle;

// ---------------------------------------------------------------------------
// Legacy layer numbering (`pcb_io_kicad_legacy.cpp:103-190`).
// ---------------------------------------------------------------------------

const LAYER_N_BACK: i32 = 0;
const LAYER_N_FRONT: i32 = 15;

const FIRST_LAYER: i32 = 0;
const FIRST_COPPER_LAYER: i32 = 0;
const FIRST_NON_COPPER_LAYER: i32 = 16;
const ADHESIVE_N_BACK: i32 = 16;
const ADHESIVE_N_FRONT: i32 = 17;
const SOLDERPASTE_N_BACK: i32 = 18;
const SOLDERPASTE_N_FRONT: i32 = 19;
const SILKSCREEN_N_BACK: i32 = 20;
const SILKSCREEN_N_FRONT: i32 = 21;
const SOLDERMASK_N_BACK: i32 = 22;
const SOLDERMASK_N_FRONT: i32 = 23;
const DRAW_N: i32 = 24;
const COMMENT_N: i32 = 25;
const ECO1_N: i32 = 26;
const ECO2_N: i32 = 27;
const EDGE_N: i32 = 28;
const LAST_NON_COPPER_LAYER: i32 = 28;

const ALL_CU_LAYERS: u32 = 0x0000_FFFF;

/// `LEGACY_BOARD_FILE_VERSION` (`pcb_io_kicad_legacy.h` via pcb_io_mgr).
const LEGACY_BOARD_FILE_VERSION: i32 = 3;

/// `PCB_LEGACY_TEXT_is_*` (`pcb_io_kicad_legacy.cpp:188`).
const PCB_LEGACY_TEXT_IS_REFERENCE: i32 = 0;
const PCB_LEGACY_TEXT_IS_VALUE: i32 = 1;

/// `FP_*` footprint-attribute bits (`footprint.h`).
const FP_THROUGH_HOLE: i32 = 0x0001;
const FP_SMD: i32 = 0x0002;
const FP_EXCLUDE_FROM_POS_FILES: i32 = 0x0004;
const FP_EXCLUDE_FROM_BOM: i32 = 0x0008;

/// Errors raised by the legacy reader.
#[derive(Debug, thiserror::Error)]
pub enum LegacyError {
    #[error("legacy board read error: {0}")]
    Io(String),
}

type Result<T> = std::result::Result<T, LegacyError>;

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(LegacyError::Io(msg.into()))
}

/// `is_leg_copperlayer_valid` (`pcb_io_kicad_legacy.cpp:306`).
fn is_leg_copperlayer_valid(cu_count: i32, legacy_layer_num: i32) -> bool {
    legacy_layer_num == LAYER_N_FRONT || legacy_layer_num < cu_count
}

/// `layerMaskCountSet` (`pcb_io_kicad_legacy.cpp:288`).
fn layer_mask_count_set(mut mask: u32) -> i32 {
    let mut count = 0;
    while mask != 0 {
        if mask & 1 != 0 {
            count += 1;
        }
        mask >>= 1;
    }
    count
}

/// `horizJustify` (`pcb_io_kicad_legacy.cpp:264`).
fn horiz_justify(h: &str) -> GrTextHAlign {
    match h {
        "L" => GrTextHAlign::Left,
        "R" => GrTextHAlign::Right,
        _ => GrTextHAlign::Center,
    }
}

/// `vertJustify` (`pcb_io_kicad_legacy.cpp:275`).
fn vert_justify(v: &str) -> GrTextVAlign {
    match v {
        "T" => GrTextVAlign::Top,
        "B" => GrTextVAlign::Bottom,
        _ => GrTextVAlign::Center,
    }
}

/// `PCB_IO_KICAD_LEGACY::leg_layer2new` (`pcb_io_kicad_legacy.cpp:312`).
fn leg_layer2new(cu_count: i32, layer_num: i32) -> PcbLayerId {
    if (layer_num as u32) <= (LAYER_N_FRONT as u32) {
        // In .brd files copper layers are numbered back-to-front (opposite of
        // .kicad_pcb).
        if layer_num == LAYER_N_FRONT {
            PcbLayerId::FCu
        } else if layer_num == LAYER_N_BACK {
            PcbLayerId::BCu
        } else {
            board_layer_from_legacy_id(cu_count - 1 - layer_num).unwrap_or(PcbLayerId::FCu)
        }
    } else {
        match layer_num {
            ADHESIVE_N_BACK => PcbLayerId::BAdhes,
            ADHESIVE_N_FRONT => PcbLayerId::FAdhes,
            SOLDERPASTE_N_BACK => PcbLayerId::BPaste,
            SOLDERPASTE_N_FRONT => PcbLayerId::FPaste,
            SILKSCREEN_N_BACK => PcbLayerId::BSilkS,
            SILKSCREEN_N_FRONT => PcbLayerId::FSilkS,
            SOLDERMASK_N_BACK => PcbLayerId::BMask,
            SOLDERMASK_N_FRONT => PcbLayerId::FMask,
            DRAW_N => PcbLayerId::DwgsUser,
            COMMENT_N => PcbLayerId::CmtsUser,
            ECO1_N => PcbLayerId::Eco1User,
            ECO2_N => PcbLayerId::Eco2User,
            EDGE_N => PcbLayerId::EdgeCuts,
            // Remap all illegal non copper layers to comment layer.
            _ => PcbLayerId::CmtsUser,
        }
    }
}

/// `PCB_IO_KICAD_LEGACY::leg_mask2new` (`pcb_io_kicad_legacy.cpp:368`).
fn leg_mask2new(cu_count: i32, mut mask: u32) -> Lset {
    let mut ret = Lset::new();

    if (mask & ALL_CU_LAYERS) == ALL_CU_LAYERS {
        ret = Lset::all_cu();
        mask &= !ALL_CU_LAYERS;
    }

    let mut i = 0;
    while mask != 0 {
        if mask & 1 != 0 {
            ret.set(leg_layer2new(cu_count, i));
        }
        i += 1;
        mask >>= 1;
    }

    ret
}

/// `LAYER::ParseType` (`pcbnew/board.cpp`): map a legacy layer-type string.
fn parse_layer_type(s: &str) -> LayerType {
    match s {
        "signal" => LayerType::Signal,
        "power" => LayerType::Power,
        "mixed" => LayerType::Mixed,
        "jumper" => LayerType::Jumper,
        _ => LayerType::Undefined,
    }
}

// ---------------------------------------------------------------------------
// String helpers (`common/string_utils.cpp`).
// ---------------------------------------------------------------------------

/// `StrPurge` (`string_utils.cpp`): trim leading/trailing whitespace.
fn str_purge(s: &str) -> &str {
    s.trim_matches(|c| c == ' ' || c == '\t' || c == '\n' || c == '\r' || c == '\x0c' || c == '\x0b')
}

/// `ReadDelimitedText( wxString*, const char* )` (`string_utils.cpp`): copies
/// the contents of the first `"..."` quoted, backslash-escaped run. Returns
/// the unescaped text plus the byte offset just past the consumed input.
fn read_delimited_text(src: &str) -> (String, usize) {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut inside = false;
    let mut i = 0;

    while i < bytes.len() {
        let cc = bytes[i];
        i += 1;

        if cc == b'"' {
            if inside {
                break; // closing quote
            }
            inside = true;
        } else if inside {
            if cc == b'\\' {
                if i >= bytes.len() {
                    break;
                }
                let nc = bytes[i];
                i += 1;
                // Do not copy the escape byte if followed by \ or ".
                if nc != b'"' && nc != b'\\' {
                    out.push(b'\\');
                }
                out.push(nc);
            } else {
                out.push(cc);
            }
        }
    }

    (String::from_utf8_lossy(&out).into_owned(), i)
}

/// Split a line on whitespace (`delims = " \t\r\n"`), like repeated
/// `strtok_r`. Returns the tokens.
fn tokens(s: &str) -> Vec<&str> {
    s.split([' ', '\t', '\r', '\n'])
        .filter(|t| !t.is_empty())
        .collect()
}

/// `intParse` over a token; defaults to 0 like `strtol`.
fn int_parse(s: &str) -> i32 {
    // strtol reads an optional sign + leading digits, stopping at the first
    // non-digit; mirror that lenient behaviour.
    let s = s.trim_start();
    let mut end = 0;
    let b = s.as_bytes();
    if end < b.len() && (b[end] == b'+' || b[end] == b'-') {
        end += 1;
    }
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
    }
    s[..end].parse::<i32>().unwrap_or(0)
}

/// `hexParse` over a token; defaults to 0 like `strtoul(.., 16)`.
fn hex_parse(s: &str) -> u32 {
    let s = s.trim_start();
    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    let mut end = 0;
    let b = s.as_bytes();
    while end < b.len() && b[end].is_ascii_hexdigit() {
        end += 1;
    }
    u32::from_str_radix(&s[..end], 16).unwrap_or(0)
}

/// Parse a leading C-locale floating point value, returning the value and the
/// remaining slice (`fast_float::from_chars` with leading whitespace skipped).
fn parse_f64(s: &str) -> Option<(f64, &str)> {
    let trimmed = s.trim_start();
    let skipped = s.len() - trimmed.len();
    let b = trimmed.as_bytes();
    let mut end = 0;

    if end < b.len() && (b[end] == b'+' || b[end] == b'-') {
        end += 1;
    }
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
    }
    if end < b.len() && b[end] == b'.' {
        end += 1;
        while end < b.len() && b[end].is_ascii_digit() {
            end += 1;
        }
    }
    if end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut e = end + 1;
        if e < b.len() && (b[e] == b'+' || b[e] == b'-') {
            e += 1;
        }
        let mut saw_digit = false;
        while e < b.len() && b[e].is_ascii_digit() {
            e += 1;
            saw_digit = true;
        }
        if saw_digit {
            end = e;
        }
    }

    if end == 0 {
        return None;
    }

    let value: f64 = trimmed[..end].parse().ok()?;
    Some((value, &s[skipped + end..]))
}

/// A cursor over the remaining tokens of a line that mirrors the C++ style of
/// consuming successive whitespace-separated numeric fields with a moving
/// `data` pointer.
struct Cursor<'a> {
    rest: &'a str,
}

impl<'a> Cursor<'a> {
    fn new(rest: &'a str) -> Self {
        Cursor { rest }
    }

    /// `biuParse(data, &data)` — consume one float, advance, return BIU.
    fn biu(&mut self, disk_to_biu: f64) -> Result<i32> {
        match parse_f64(self.rest) {
            Some((v, rest)) => {
                self.rest = rest;
                Ok(kiround(v * disk_to_biu))
            }
            None => err("missing floating point number"),
        }
    }

    /// `degParse(data, &data)` — consume one float as tenths of a degree.
    fn deg(&mut self) -> Result<EdaAngle> {
        match parse_f64(self.rest) {
            Some((v, rest)) => {
                self.rest = rest;
                Ok(EdaAngle::from_tenths_of_a_degree(v))
            }
            None => err("missing angle"),
        }
    }

    /// `intParse(data, &data)` — consume one integer.
    fn int(&mut self) -> i32 {
        match parse_f64_int(self.rest) {
            Some((v, rest)) => {
                self.rest = rest;
                v
            }
            None => 0,
        }
    }

    /// `strtok_r(data, delims, ...)` — next whitespace token, advancing rest.
    fn token(&mut self) -> Option<&'a str> {
        let s = self.rest.trim_start();
        if s.is_empty() {
            self.rest = s;
            return None;
        }
        let end = s.find([' ', '\t', '\r', '\n']).unwrap_or(s.len());
        let tok = &s[..end];
        self.rest = &s[end..];
        Some(tok)
    }

    fn rest(&self) -> &'a str {
        self.rest
    }
}

/// `intParse` consuming the leading integer and returning the remainder.
fn parse_f64_int(s: &str) -> Option<(i32, &str)> {
    let trimmed = s.trim_start();
    let skipped = s.len() - trimmed.len();
    let b = trimmed.as_bytes();
    let mut end = 0;
    if end < b.len() && (b[end] == b'+' || b[end] == b'-') {
        end += 1;
    }
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
    }
    if end == 0 {
        // strtol returns 0 and does not advance; mirror by consuming nothing.
        return Some((0, s));
    }
    let v = trimmed[..end].parse::<i32>().unwrap_or(0);
    Some((v, &s[skipped + end..]))
}

// ---------------------------------------------------------------------------
// The reader.
// ---------------------------------------------------------------------------

/// Detect a legacy KiCad board: the first non-empty line must start with
/// `PCBNEW-BOARD`.
pub fn is_legacy_board(data: &[u8]) -> bool {
    let text = String::from_utf8_lossy(data);
    text.lines()
        .next()
        .map(|l| l.trim_start().starts_with("PCBNEW-BOARD"))
        .unwrap_or(false)
}

struct LegacyReader {
    lines: Vec<String>,
    idx: usize,
    cu_count: i32,
    disk_to_biu: f64,
    loading_format_version: i32,
    net_codes: Vec<i32>,
    board: Board,
    pending_pad: Option<Pad>,
    pending_fp_shape: Option<PcbShape>,
}

impl LegacyReader {
    fn new(data: &[u8]) -> Self {
        let text = String::from_utf8_lossy(data);
        let lines: Vec<String> = text.split('\n').map(|l| l.to_string()).collect();

        LegacyReader {
            lines,
            idx: 0,
            cu_count: 16,
            // Start assuming decimils: diskToBiu = IU_PER_MILS / 10.
            disk_to_biu: PCB_IU_SCALE.iu_per_mils / 10.0,
            loading_format_version: 0,
            net_codes: Vec::new(),
            board: Board::default(),
            pending_pad: None,
            pending_fp_shape: None,
        }
    }

    /// `READLINE` — return the next line (without trailing CR) or None.
    fn read_line(&mut self) -> Option<&str> {
        if self.idx >= self.lines.len() {
            return None;
        }
        let line = &self.lines[self.idx];
        self.idx += 1;
        Some(line.as_str())
    }

    fn biu_parse(&self, s: &str) -> Result<i32> {
        match parse_f64(s) {
            Some((v, _)) => Ok(kiround(v * self.disk_to_biu)),
            None => err("missing floating point number"),
        }
    }

    /// `getNetCode` (`pcb_io_kicad_legacy.h:118`).
    fn get_net_code(&self, net_code: i32) -> i32 {
        if net_code >= 0 && (net_code as usize) < self.net_codes.len() {
            self.net_codes[net_code as usize]
        } else {
            net_code
        }
    }

    /// `getVersion` (`pcb_io_kicad_legacy.cpp:627`).
    fn get_version(&mut self) -> Result<i32> {
        let line = match self.read_line() {
            Some(l) => l.to_string(),
            None => return err("Unknown file type"),
        };

        if !test_line(&line, "PCBNEW-BOARD") {
            return err("Unknown file type");
        }

        let mut ver = 1;
        // sscanf( line, "PCBNEW-BOARD Version %d", &ver )
        let toks = tokens(&line);
        if toks.len() >= 3 && toks[1] == "Version" {
            ver = int_parse(toks[2]);
        }

        // Some legacy files have version 7, similar to version 2.
        if ver == 7 {
            ver = 2;
        }

        if ver > LEGACY_BOARD_FILE_VERSION {
            return err(format!("File has an unrecognized version: {ver}."));
        }

        Ok(ver)
    }

    fn load(mut self) -> Result<Board> {
        self.loading_format_version = self.get_version()?;
        self.board.file_format_version_at_load = self.loading_format_version;

        self.load_all_sections()?;
        // NOTE(kicad parity): the C++ legacy reader does NOT call
        // `FOOTPRINT::FixUpPadsForBoard` (only the s-expression parser does,
        // per-footprint). A legacy PTH pad therefore keeps exactly the copper
        // layers from its `At` layer mask — which may be a single side — and
        // pcbnew 9.0.2 plots it that way. We mirror that so gerber/plot output
        // matches the 9.0.2 golden. (A subsequent writer round-trip re-reads
        // through the s-expression parser, which then applies the fix-up; the
        // round-trip tests account for that load-only expansion.)
        Ok(self.board)
    }

    /// `loadAllSections` (`pcb_io_kicad_legacy.cpp:520`).
    fn load_all_sections(&mut self) -> Result<()> {
        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "$MODULE") {
                let mut footprint = Footprint::default();
                let fp_name = str_purge(&line[SZ("$MODULE")..]).to_string();
                // Footprint names may contain '/' and ':'; replace illegal
                // file-name chars before FPID parsing.
                let fp_name = replace_illegal_filename_chars(&fp_name);
                if !fp_name.is_empty() {
                    if let Ok(fpid) = LibId::parse(&fp_name) {
                        footprint.fpid = fpid;
                    }
                }
                self.load_footprint(&mut footprint)?;
                self.board.footprints.push(footprint);
            } else if test_line(&line, "$DRAWSEGMENT") {
                self.load_pcb_line()?;
            } else if test_line(&line, "$EQUIPOT") {
                self.load_netinfo_item()?;
            } else if test_line(&line, "$TEXTPCB") {
                self.load_pcb_text()?;
            } else if test_line(&line, "$TRACK") {
                self.load_track_list(true)?;
            } else if test_line(&line, "$NCLASS") {
                self.load_netclass()?;
            } else if test_line(&line, "$CZONE_OUTLINE") {
                self.load_zone_container()?;
            } else if test_line(&line, "$COTATION") {
                self.load_dimension()?;
            } else if test_line(&line, "$PCB_TARGET") || test_line(&line, "$MIREPCB") {
                self.load_pcb_target()?;
            } else if test_line(&line, "$ZONE") {
                // No longer supported; discard segment fills.
                self.load_track_list(false)?;
            } else if test_line(&line, "$GENERAL") {
                self.load_general()?;
            } else if test_line(&line, "$SHEETDESCR") {
                self.load_sheet()?;
            } else if test_line(&line, "$SETUP") {
                self.load_setup()?;
            } else if test_line(&line, "$EndBOARD") {
                return Ok(());
            }
        }

        err("Missing '$EndBOARD'")
    }

    /// `loadGENERAL` (`pcb_io_kicad_legacy.cpp:661`).
    fn load_general(&mut self) -> Result<()> {
        let mut saw_layer_count = false;

        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "Units") {
                let toks = tokens(&line[SZ("Units")..]);
                if toks.first() == Some(&"mm") {
                    self.disk_to_biu = PCB_IU_SCALE.iu_per_mm;
                }
            } else if test_line(&line, "LayerCount") {
                let tmp = int_parse(&line[SZ("LayerCount")..]);
                self.board.design_settings.set_copper_layer_count(tmp);
                self.cu_count = tmp;
                saw_layer_count = true;
            } else if test_line(&line, "EnabledLayers") {
                if !saw_layer_count {
                    return err("Missing '$GENERAL's LayerCount");
                }
                let enabled = hex_parse(&line[SZ("EnabledLayers")..]);
                let new_mask = leg_mask2new(self.cu_count, enabled);
                self.board.design_settings.set_enabled_layers(new_mask);
                // Ensure copper layer count is not modified.
                self.board.design_settings.set_copper_layer_count(self.cu_count);
            } else if test_line(&line, "VisibleLayers") {
                // Keep all enabled layers visible (the legacy control is gone).
            } else if test_line(&line, "Ly") {
                // Old format for layer count.
                if !saw_layer_count {
                    let layer_mask = hex_parse(&line[SZ("Ly")..]);
                    self.cu_count = layer_mask_count_set(layer_mask & ALL_CU_LAYERS);
                    self.board.design_settings.set_copper_layer_count(self.cu_count);
                    saw_layer_count = true;
                }
            } else if test_line(&line, "BoardThickness") {
                let thickn = self.biu_parse(&line[SZ("BoardThickness")..])?;
                self.board.design_settings.board_thickness = thickn;
            } else if test_line(&line, "Nnets") {
                self.net_codes.resize(int_parse(&line[SZ("Nnets")..]).max(0) as usize, 0);
            } else if test_line(&line, "Nn") {
                self.net_codes.resize(int_parse(&line[SZ("Nn")..]).max(0) as usize, 0);
            } else if test_line(&line, "$EndGENERAL") {
                return Ok(());
            }
            // NoConn / Di / Links / Ndraw / ... are ignored.
        }

        err("Missing '$EndGENERAL'")
    }

    /// `loadSHEET` (`pcb_io_kicad_legacy.cpp:773`).
    fn load_sheet(&mut self) -> Result<()> {
        use kicad_eda::title_block::TitleBlock;
        let mut tb = TitleBlock::default();

        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "Sheet") {
                let mut page = kicad_eda::page_info::PageInfo::new(
                    kicad_eda::page_info::PageSizeType::A4,
                    false,
                );
                let toks = tokens(&line[SZ("Sheet")..]);
                if let Some(sname) = toks.first() {
                    if !page.set_type_by_name(sname, false) {
                        return err(format!("Unknown sheet type '{sname}'."));
                    }

                    if page.get_type() == kicad_eda::page_info::PageSizeType::User {
                        if let (Some(w), Some(h)) = (toks.get(1), toks.get(2)) {
                            page.set_width_mils(int_parse(w) as f64);
                            page.set_height_mils(int_parse(h) as f64);
                        }
                    }

                    if toks.get(3) == Some(&"portrait") {
                        page.set_portrait(true);
                    }

                    self.board.page_settings = page;
                }
            } else if test_line(&line, "Title") {
                tb.title = read_delimited_text(&line).0;
            } else if test_line(&line, "Date") {
                tb.date = read_delimited_text(&line).0;
            } else if test_line(&line, "Rev") {
                tb.revision = read_delimited_text(&line).0;
            } else if test_line(&line, "Comp") {
                tb.company = read_delimited_text(&line).0;
            } else if let Some(n) = comment_index(&line) {
                tb.set_comment(n, read_delimited_text(&line).0);
            } else if test_line(&line, "$EndSHEETDESCR") {
                self.board.title_block = tb;
                return Ok(());
            }
        }

        err("Missing '$EndSHEETDESCR'")
    }

    /// `loadSETUP` (`pcb_io_kicad_legacy.cpp:904`).
    fn load_setup(&mut self) -> Result<()> {
        self.board.legacy_design_settings_loaded = true;
        self.board.legacy_netclasses_loaded = true;

        let mut zone_clearance: Option<i32> = None;

        while let Some(line) = self.read_line() {
            let line = line.to_string();
            let bds = &mut self.board.design_settings;

            if test_line(&line, "PcbPlotParams") {
                // The (pcbplotparams ...) sub-grammar is not parsed by the
                // legacy reader port (the model carries plot defaults). Skip
                // to allow loading; values are not load-bearing for the export
                // golden tests.
            } else if test_line(&line, "AuxiliaryAxisOrg") {
                let mut cur = Cursor::new(&line[SZ("AuxiliaryAxisOrg")..]);
                let x = cur.biu(self.disk_to_biu)?;
                let y = cur.biu(self.disk_to_biu)?;
                bds.aux_origin = Vector2I::new(x, y);
            } else if test_substr(&line, "Layer[") {
                let mut cur = Cursor::new(&line[SZ("Layer[")..]);
                let layer_num = cur.int();
                let layer_id = leg_layer2new(self.cu_count, layer_num);
                // Skip the ']' then read the name + optional type.
                let rest = cur.rest();
                let rest = rest.strip_prefix(']').unwrap_or(rest);
                let toks = tokens(rest);
                if let Some(name) = toks.first() {
                    self.board.set_layer_name(layer_id, *name);
                    if let Some(t) = toks.get(1) {
                        if let Some(l) = self.board.layers.get_mut(&layer_id) {
                            l.layer_type = parse_layer_type(t);
                        }
                    }
                }
            } else if test_line(&line, "TrackWidth") {
                let tmp = self.biu_parse(&line[SZ("TrackWidth")..])?;
                self.board.design_settings.legacy_default_netclass.track_width = Some(tmp);
            } else if test_line(&line, "TrackWidthList") {
                let tmp = self.biu_parse(&line[SZ("TrackWidthList")..])?;
                self.board.design_settings.track_width_list.push(tmp);
            } else if test_line(&line, "TrackClearence") {
                let tmp = self.biu_parse(&line[SZ("TrackClearence")..])?;
                self.board.design_settings.legacy_default_netclass.clearance = Some(tmp);
            } else if test_line(&line, "TrackMinWidth") {
                let tmp = self.biu_parse(&line[SZ("TrackMinWidth")..])?;
                self.board.design_settings.track_min_width = tmp;
            } else if test_line(&line, "ZoneClearence") {
                zone_clearance = Some(self.biu_parse(&line[SZ("ZoneClearence")..])?);
            } else if test_line(&line, "DrawSegmWidth") {
                let tmp = self.biu_parse(&line[SZ("DrawSegmWidth")..])?;
                self.board.design_settings.line_thickness[LAYER_CLASS_COPPER] = tmp;
            } else if test_line(&line, "EdgeSegmWidth") {
                let tmp = self.biu_parse(&line[SZ("EdgeSegmWidth")..])?;
                self.board.design_settings.line_thickness[LAYER_CLASS_EDGES] = tmp;
            } else if test_line(&line, "ViaMinSize") {
                let tmp = self.biu_parse(&line[SZ("ViaMinSize")..])?;
                self.board.design_settings.vias_min_size = tmp;
            } else if test_line(&line, "MicroViaMinSize") {
                let tmp = self.biu_parse(&line[SZ("MicroViaMinSize")..])?;
                self.board.design_settings.micro_vias_min_size = tmp;
            } else if test_line(&line, "ViaSizeList") {
                let mut cur = Cursor::new(&line[SZ("ViaSizeList")..]);
                let diameter = cur.biu(self.disk_to_biu)?;
                let drill = match cur.token() {
                    Some(t) => self.biu_parse(t)?,
                    None => 0,
                };
                self.board
                    .design_settings
                    .vias_dimensions_list
                    .push(crate::board_design_settings::ViaDimension {
                        diameter,
                        drill,
                    });
            } else if test_line(&line, "ViaSize") {
                let tmp = self.biu_parse(&line[SZ("ViaSize")..])?;
                self.board.design_settings.legacy_default_netclass.via_diameter = Some(tmp);
            } else if test_line(&line, "ViaDrill") {
                let tmp = self.biu_parse(&line[SZ("ViaDrill")..])?;
                self.board.design_settings.legacy_default_netclass.via_drill = Some(tmp);
            } else if test_line(&line, "ViaMinDrill") {
                let tmp = self.biu_parse(&line[SZ("ViaMinDrill")..])?;
                self.board.design_settings.min_through_drill = tmp;
            } else if test_line(&line, "MicroViaSize") {
                let tmp = self.biu_parse(&line[SZ("MicroViaSize")..])?;
                self.board.design_settings.legacy_default_netclass.uvia_diameter = Some(tmp);
            } else if test_line(&line, "MicroViaDrill") {
                let tmp = self.biu_parse(&line[SZ("MicroViaDrill")..])?;
                self.board.design_settings.legacy_default_netclass.uvia_drill = Some(tmp);
            } else if test_line(&line, "MicroViaMinDrill") {
                let tmp = self.biu_parse(&line[SZ("MicroViaMinDrill")..])?;
                self.board.design_settings.micro_vias_min_drill = tmp;
            } else if test_line(&line, "TextPcbWidth") {
                let tmp = self.biu_parse(&line[SZ("TextPcbWidth")..])?;
                self.board.design_settings.text_thickness[LAYER_CLASS_COPPER] = tmp;
            } else if test_line(&line, "TextPcbSize") {
                let mut cur = Cursor::new(&line[SZ("TextPcbSize")..]);
                let x = cur.biu(self.disk_to_biu)?;
                let y = cur.biu(self.disk_to_biu)?;
                self.board.design_settings.text_size[LAYER_CLASS_COPPER] = Vector2I::new(x, y);
            } else if test_line(&line, "EdgeModWidth") {
                let tmp = self.biu_parse(&line[SZ("EdgeModWidth")..])?;
                self.board.design_settings.line_thickness[LAYER_CLASS_SILK] = tmp;
                self.board.design_settings.line_thickness[LAYER_CLASS_OTHERS] = tmp;
            } else if test_line(&line, "TextModWidth") {
                let tmp = self.biu_parse(&line[SZ("TextModWidth")..])?;
                self.board.design_settings.text_thickness[LAYER_CLASS_SILK] = tmp;
                self.board.design_settings.text_thickness[LAYER_CLASS_OTHERS] = tmp;
            } else if test_line(&line, "TextModSize") {
                let mut cur = Cursor::new(&line[SZ("TextModSize")..]);
                let x = cur.biu(self.disk_to_biu)?;
                let y = cur.biu(self.disk_to_biu)?;
                self.board.design_settings.text_size[LAYER_CLASS_SILK] = Vector2I::new(x, y);
                self.board.design_settings.text_size[LAYER_CLASS_OTHERS] = Vector2I::new(x, y);
            } else if test_line(&line, "Pad2MaskClearance") {
                let tmp = self.biu_parse(&line[SZ("Pad2MaskClearance")..])?;
                self.board.design_settings.solder_mask_expansion = tmp;
            } else if test_line(&line, "SolderMaskMinWidth") {
                let tmp = self.biu_parse(&line[SZ("SolderMaskMinWidth")..])?;
                self.board.design_settings.solder_mask_min_width = tmp;
            } else if test_line(&line, "Pad2PasteClearance") {
                let tmp = self.biu_parse(&line[SZ("Pad2PasteClearance")..])?;
                self.board.design_settings.solder_paste_margin = tmp;
            } else if test_line(&line, "Pad2PasteClearanceRatio") {
                let ratio = parse_f64(&line[SZ("Pad2PasteClearanceRatio")..])
                    .map(|(v, _)| v)
                    .unwrap_or(0.0);
                self.board.design_settings.solder_paste_margin_ratio = ratio;
            } else if test_line(&line, "GridOrigin") {
                let mut cur = Cursor::new(&line[SZ("GridOrigin")..]);
                let x = cur.biu(self.disk_to_biu)?;
                let y = cur.biu(self.disk_to_biu)?;
                self.board.design_settings.grid_origin = Vector2I::new(x, y);
            } else if test_line(&line, "$EndSETUP") {
                if let Some(zc) = zone_clearance {
                    self.board.design_settings.default_zone_settings.zone_clearance = zc;
                }
                self.finalize_setup_lists();
                return Ok(());
            }
            // PadSize/PadDrill (master pad), VisibleElements, Zone_45_Only,
            // MicroViasAllowed are ignored: the master pad / visibility have no
            // model storage relevant to file IO.
        }

        self.finalize_setup_lists();
        Ok(())
    }

    /// Sort/de-dup the track-width and via-dimension lists (skip element 0,
    /// the netclass value), as the tail of `loadSETUP` does.
    fn finalize_setup_lists(&mut self) {
        let ds = &mut self.board.design_settings;
        if ds.vias_dimensions_list.len() > 1 {
            ds.vias_dimensions_list[1..].sort();
            ds.vias_dimensions_list.dedup();
        }
        if ds.track_width_list.len() > 1 {
            ds.track_width_list[1..].sort_unstable();
            ds.track_width_list.dedup();
        }
    }

    /// `loadFOOTPRINT` (`pcb_io_kicad_legacy.cpp:1198`).
    fn load_footprint(&mut self, fp: &mut Footprint) -> Result<()> {
        while let Some(line) = self.read_line() {
            let line = line.to_string();
            let b = line.as_bytes();

            if !b.is_empty() && b[0] == b'D' && b.len() > 1 && matches!(b[1], b'S' | b'C' | b'A' | b'P') {
                self.load_fp_shape(fp, &line)?;
                if let Some(shape) = self.pending_fp_shape.take() {
                    fp.drawings.push(FootprintGraphicItem::Shape(shape));
                }
            } else if test_line(&line, "$PAD") {
                self.load_pad(fp)?;
                if let Some(pad) = self.pending_pad.take() {
                    fp.pads.push(pad);
                }
            } else if !b.is_empty() && b[0] == b'T' {
                // Footprint text (ref/value/other).
                let tnum = int_parse(&line[SZ("T")..]);
                let mut text = PcbText::new_footprint_text(fp.item.layer == PcbLayerId::BCu);
                self.load_module_text(&mut text, &line, fp)?;

                match tnum {
                    PCB_LEGACY_TEXT_IS_REFERENCE => {
                        copy_text_into_field(fp, FieldT::Reference, &text);
                    }
                    PCB_LEGACY_TEXT_IS_VALUE => {
                        copy_text_into_field(fp, FieldT::Value, &text);
                    }
                    _ => {
                        // Hidden footprint text → hidden USER field.
                        if !text.text.visible {
                            let mut f = PcbField::new(FieldT::User, "");
                            f.text = text;
                            fp.fields.push(f);
                        } else {
                            fp.drawings.push(FootprintGraphicItem::Text(text));
                        }
                    }
                }
            } else if test_line(&line, "Po") {
                let mut cur = Cursor::new(&line[SZ("Po")..]);
                let pos_x = cur.biu(self.disk_to_biu)?;
                let pos_y = cur.biu(self.disk_to_biu)?;
                let orient = cur.int();
                let layer_num = cur.int();
                let layer_id = leg_layer2new(self.cu_count, layer_num);
                let _edittime = cur.token(); // hex edit time (skipped)
                let uuid = cur.token().unwrap_or("");
                let flags = cur.token().unwrap_or("");

                let fb = flags.as_bytes();
                if !fb.is_empty() && fb[0] == b'F' {
                    fp.set_locked(true);
                }
                if fb.len() > 1 && fb[1] == b'P' {
                    fp.fp_status |= FP_IS_PLACED;
                }

                fp.pos = Vector2I::new(pos_x, pos_y);
                fp.item.layer = layer_id;
                // SetOrientation normalizes; the writer/parser round-trip
                // settles on the [0, 360) convention, so store it that way.
                fp.orientation =
                    EdaAngle::from_tenths_of_a_degree(orient as f64).normalize();
                fp.item.uuid = Kiid::from_string(uuid);
            } else if test_line(&line, "Sc") {
                let toks = tokens(&line[SZ("Sc")..]);
                if let Some(uuid) = toks.first() {
                    fp.item.uuid = Kiid::from_string(uuid);
                }
            } else if test_line(&line, "At") {
                let data = &line[SZ("At")..];
                let mut attrs = 0;
                if data.contains("SMD") {
                    attrs |= FP_SMD;
                } else if data.contains("VIRTUAL") {
                    attrs |= FP_EXCLUDE_FROM_POS_FILES | FP_EXCLUDE_FROM_BOM;
                } else {
                    attrs |= FP_THROUGH_HOLE | FP_EXCLUDE_FROM_POS_FILES;
                }
                fp.attributes = attrs;
            } else if test_line(&line, "AR") {
                let toks = tokens(&line[SZ("AR")..]);
                if let Some(p) = toks.first() {
                    fp.path = KiidPath::from_string(p);
                }
            } else if test_line(&line, "$SHAPE3D") {
                self.load_3d(fp)?;
            } else if test_line(&line, "Cd") {
                fp.lib_description = str_purge(&line[SZ("Cd")..]).to_string();
            } else if test_line(&line, "Kw") {
                fp.keywords = str_purge(&line[SZ("Kw")..]).to_string();
            } else if test_line(&line, ".SolderPasteRatio") {
                let tmp = parse_f64(&line[SZ(".SolderPasteRatio")..])
                    .map(|(v, _)| v)
                    .unwrap_or(0.0)
                    // C++ clamps to [-0.50, 0.0] (broken-file guard).
                    .clamp(-0.50, 0.0);
                fp.solder_paste_margin_ratio = Some(tmp);
            } else if test_line(&line, ".SolderPaste") {
                fp.solder_paste_margin = Some(self.biu_parse(&line[SZ(".SolderPaste")..])?);
            } else if test_line(&line, ".SolderMask") {
                fp.solder_mask_margin = Some(self.biu_parse(&line[SZ(".SolderMask")..])?);
            } else if test_line(&line, ".LocalClearance") {
                fp.clearance = Some(self.biu_parse(&line[SZ(".LocalClearance")..])?);
            } else if test_line(&line, ".ZoneConnection") {
                let tmp = int_parse(&line[SZ(".ZoneConnection")..]);
                fp.zone_connection = zone_connection_from_int(tmp);
            } else if test_line(&line, "$EndMODULE") {
                return Ok(());
            }
            // Li/Op/.ThermalWidth/.ThermalGap ignored.
        }

        err("Missing '$EndMODULE'")
    }

    /// `loadPAD` (`pcb_io_kicad_legacy.cpp:1381`).
    fn load_pad(&mut self, fp: &Footprint) -> Result<()> {
        let mut pad = Pad::default();

        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "Sh") {
                // Sh "name" SHAPE size_x size_y delta_x delta_y orient
                let data = &line[SZ("Sh") + 1..];
                let (padnumber, consumed) = read_delimited_text(data);
                let mut cur = Cursor::new(&data[consumed..]);
                let shape_tok = cur.token().unwrap_or("");
                let padchar = shape_tok.bytes().next().unwrap_or(0);
                // The remainder of shape_tok plus the rest holds the numbers;
                // re-cursor from just after the shape char.
                let after_char = if shape_tok.len() > 1 {
                    // numbers were glued to the shape token
                    format!("{} {}", &shape_tok[1..], cur.rest())
                } else {
                    cur.rest().to_string()
                };
                let mut nc = Cursor::new(&after_char);
                let size_x = nc.biu(self.disk_to_biu)?;
                let size_y = nc.biu(self.disk_to_biu)?;
                let delta_x = nc.biu(self.disk_to_biu)?;
                let delta_y = nc.biu(self.disk_to_biu)?;
                let orient = nc.deg()?;

                let padshape = match padchar {
                    b'C' => PadShape::Circle,
                    b'R' => PadShape::Rectangle,
                    b'O' => PadShape::Oval,
                    b'T' => PadShape::Trapezoid,
                    _ => return err(format!("Unknown padshape '{}'", padchar as char)),
                };

                pad.number = padnumber;
                {
                    let props = pad.padstack.copper_layer_mut(ALL_LAYERS);
                    props.shape.shape = padshape;
                    props.shape.size = Vector2I::new(size_x, size_y);
                    props.shape.trapezoid_delta_size = Vector2I::new(delta_x, delta_y);
                }
                // PAD::SetOrientation normalizes to [0, 360) (padstack.rs).
                pad.padstack.orientation = orient.normalize();
            } else if test_line(&line, "Dr") {
                let mut cur = Cursor::new(&line[SZ("Dr")..]);
                let mut drill_x = cur.biu(self.disk_to_biu)?;
                let mut drill_y = drill_x;
                let offs_x = cur.biu(self.disk_to_biu)?;
                let offs_y = cur.biu(self.disk_to_biu)?;
                let mut dr_shape = PadDrillShape::Circle;

                if let Some(t) = cur.token() {
                    if t.starts_with('O') {
                        dr_shape = PadDrillShape::Oblong;
                        if let Some(t) = cur.token() {
                            drill_x = self.biu_parse(t)?;
                        }
                        if let Some(t) = cur.token() {
                            drill_y = self.biu_parse(t)?;
                        }
                    }
                }

                pad.padstack.drill.shape = dr_shape;
                pad.padstack.copper_layer_mut(ALL_LAYERS).shape.offset =
                    Vector2I::new(offs_x, offs_y);
                pad.padstack.drill.size = Vector2I::new(drill_x, drill_y);
            } else if test_line(&line, "At") {
                let toks = tokens(&line[SZ("At")..]);
                let attribute = match toks.first().copied() {
                    Some("SMD") => PadAttrib::Smd,
                    Some("CONN") => PadAttrib::Conn,
                    Some("HOLE") => PadAttrib::Npth,
                    _ => PadAttrib::Pth,
                };
                // toks[1] is an unused param; toks[2] is the layer mask hex.
                if let Some(mask_tok) = toks.get(2) {
                    let layer_mask = hex_parse(mask_tok);
                    pad.padstack.layer_set = leg_mask2new(self.cu_count, layer_mask);
                }
                pad.attribute = attribute;
            } else if test_line(&line, "Ne") {
                let mut cur = Cursor::new(&line[SZ("Ne")..]);
                let netcode = cur.int();
                pad.connected.net_code = self.get_net_code(netcode);
                // Netname follows (validated against the board net in C++);
                // ignored here.
            } else if test_line(&line, "Po") {
                let mut cur = Cursor::new(&line[SZ("Po")..]);
                let rel_x = cur.biu(self.disk_to_biu)?;
                let rel_y = cur.biu(self.disk_to_biu)?;
                // SetFPRelativePosition: rotate by fp orientation + offset.
                let mut pos = Vector2I::new(rel_x, rel_y);
                rotate_about(&mut pos, Vector2I::new(0, 0), fp.orientation);
                pos += fp.pos;
                pad.pos = pos;
            } else if test_line(&line, "Le") {
                pad.length_pad_to_die = self.biu_parse(&line[SZ("Le")..])?;
            } else if test_line(&line, ".SolderMask") {
                pad.padstack.front_mask_props.solder_mask_margin =
                    Some(self.biu_parse(&line[SZ(".SolderMask")..])?);
            } else if test_line(&line, ".SolderPasteRatio") {
                let v = parse_f64(&line[SZ(".SolderPasteRatio")..])
                    .map(|(v, _)| v)
                    .unwrap_or(0.0);
                pad.padstack.front_mask_props.solder_paste_margin_ratio = Some(v);
            } else if test_line(&line, ".SolderPaste") {
                pad.padstack.front_mask_props.solder_paste_margin =
                    Some(self.biu_parse(&line[SZ(".SolderPaste")..])?);
            } else if test_line(&line, ".LocalClearance") {
                pad.padstack.copper_layer_mut(ALL_LAYERS).clearance =
                    Some(self.biu_parse(&line[SZ(".LocalClearance")..])?);
            } else if test_line(&line, ".ZoneConnection") {
                let tmp = int_parse(&line[SZ(".ZoneConnection")..]);
                pad.padstack.copper_layer_mut(ALL_LAYERS).zone_connection =
                    Some(zone_connection_from_int(tmp));
            } else if test_line(&line, ".ThermalWidth") {
                pad.padstack.copper_layer_mut(ALL_LAYERS).thermal_spoke_width =
                    Some(self.biu_parse(&line[SZ(".ThermalWidth")..])?);
            } else if test_line(&line, ".ThermalGap") {
                pad.padstack.copper_layer_mut(ALL_LAYERS).thermal_gap =
                    Some(self.biu_parse(&line[SZ(".ThermalGap")..])?);
            } else if test_line(&line, "$EndPAD") {
                let size = pad.padstack.size(ALL_LAYERS);
                if size.x > 0 && size.y > 0 {
                    // Threaded back to the footprint loop via `pending_pad`.
                    self.pending_pad = Some(pad);
                }
                return Ok(());
            }
        }

        err("Missing '$EndPAD'")
    }

    /// `loadFP_SHAPE` (`pcb_io_kicad_legacy.cpp:1604`).
    fn load_fp_shape(&mut self, fp: &Footprint, line: &str) -> Result<()> {
        let b = line.as_bytes();
        let shape = match b.get(1) {
            Some(b'S') => ShapeT::Segment,
            Some(b'C') => ShapeT::Circle,
            Some(b'A') => ShapeT::Arc,
            Some(b'P') => ShapeT::Poly,
            _ => return err("Unknown PCB_SHAPE type"),
        };

        let mut dwg = PcbShape::new(shape);
        let mut width = 1;
        let mut layer = FIRST_NON_COPPER_LAYER;

        match shape {
            ShapeT::Arc => {
                let mut cur = Cursor::new(&line[SZ("DA")..]);
                let cx = cur.biu(self.disk_to_biu)?;
                let cy = cur.biu(self.disk_to_biu)?;
                let sx = cur.biu(self.disk_to_biu)?;
                let sy = cur.biu(self.disk_to_biu)?;
                let angle = cur.deg()?;
                width = cur.biu(self.disk_to_biu)?;
                layer = cur.int();
                dwg.shape.arc_center = Vector2I::new(cx, cy);
                dwg.shape.start = Vector2I::new(sx, sy);
                dwg.shape.set_arc_angle_and_end(angle, true);
            }
            ShapeT::Segment | ShapeT::Circle => {
                let mut cur = Cursor::new(&line[SZ("DS")..]);
                let sx = cur.biu(self.disk_to_biu)?;
                let sy = cur.biu(self.disk_to_biu)?;
                let ex = cur.biu(self.disk_to_biu)?;
                let ey = cur.biu(self.disk_to_biu)?;
                width = cur.biu(self.disk_to_biu)?;
                layer = cur.int();
                dwg.shape.start = Vector2I::new(sx, sy);
                dwg.shape.end = Vector2I::new(ex, ey);
            }
            ShapeT::Poly => {
                let mut cur = Cursor::new(&line[SZ("DP")..]);
                let sx = cur.biu(self.disk_to_biu)?;
                let sy = cur.biu(self.disk_to_biu)?;
                let ex = cur.biu(self.disk_to_biu)?;
                let ey = cur.biu(self.disk_to_biu)?;
                let pt_count = cur.int();
                width = cur.biu(self.disk_to_biu)?;
                layer = cur.int();
                dwg.shape.start = Vector2I::new(sx, sy);
                dwg.shape.end = Vector2I::new(ex, ey);

                dwg.shape.poly = ShapePolySet::new();
                dwg.shape.poly.new_outline();
                for _ in 0..pt_count {
                    let pline = match self.read_line() {
                        Some(l) => l.to_string(),
                        None => return err("S_POLGON point count mismatch."),
                    };
                    if !test_line(&pline, "Dl") {
                        return err("Missing Dl point def");
                    }
                    let mut pc = Cursor::new(&pline[SZ("Dl")..]);
                    let x = pc.biu(self.disk_to_biu)?;
                    let y = pc.biu(self.disk_to_biu)?;
                    dwg.shape.poly.append(Vector2I::new(x, y));
                }
            }
            _ => {}
        }

        // Reasonable-layer clamp.
        if !(FIRST_LAYER..=LAST_NON_COPPER_LAYER).contains(&layer) {
            layer = SILKSCREEN_N_FRONT;
        }

        dwg.shape.stroke.width = width;
        dwg.shape.stroke.line_style = LineStyle::Solid;
        dwg.item.layer = leg_layer2new(self.cu_count, layer);

        // Rotate( {0,0}, fp.orient ) then Move( fp.pos ).
        let max_error = PCB_IU_SCALE.mm_to_iu(0.005);
        crate::pcb_io_kicad_sexpr_parser::shapes::eda_shape_rotate(
            &mut dwg.shape,
            Vector2I::new(0, 0),
            fp.orientation,
            max_error,
        );
        crate::pcb_io_kicad_sexpr_parser::shapes::eda_shape_move(&mut dwg.shape, fp.pos);

        self.pending_fp_shape = Some(dwg);
        Ok(())
    }

    /// `loadMODULE_TEXT` (`pcb_io_kicad_legacy.cpp:1730`).
    // NOTE(kicad parity): the layer clamp's last two `else if` arms assign the
    // same value but mirror the distinct C++ cases (`LAYER_N_FRONT` and an
    // internal-layer fall-through); keep them separate for readability.
    #[allow(clippy::if_same_then_else)]
    fn load_module_text(&mut self, text: &mut PcbText, line: &str, fp: &Footprint) -> Result<()> {
        // T<type> pos_x pos_y size_y size_x orient thickn ... "text" ...
        let mut cur = Cursor::new(&line[1..]);
        let _type = cur.int();
        let pos0_x = cur.biu(self.disk_to_biu)?;
        let pos0_y = cur.biu(self.disk_to_biu)?;
        let size0_y = cur.biu(self.disk_to_biu)?;
        let size0_x = cur.biu(self.disk_to_biu)?;
        let orient = cur.deg()?;
        let thickn = cur.biu(self.disk_to_biu)?;

        // Read the quoted text from the current position.
        let after_thickn = cur.rest();
        let (raw, consumed) = read_delimited_text(after_thickn);
        let mut field = raw.replace("%V", "${VALUE}").replace("%R", "${REFERENCE}");
        field = convert_to_new_overbar_notation(&field);
        text.text.text = field;

        // Tokens before the text: mirror, hide, layer, italic.
        let mut pre = Cursor::new(after_thickn);
        let mirror = pre.token().unwrap_or("");
        let hide = pre.token().unwrap_or("");
        let layer_tok = pre.token();
        let layer_num = layer_tok.map(int_parse).unwrap_or(SILKSCREEN_N_FRONT);
        let italic = pre.token().unwrap_or("");

        // Tokens after the text: hjust, vjust.
        let mut post = Cursor::new(&after_thickn[consumed..]);
        let hjust = post.token();
        let vjust = post.token();

        // SetFPRelativePosition.
        let mut pos = Vector2I::new(pos0_x, pos0_y);
        rotate_about(&mut pos, Vector2I::new(0, 0), fp.orientation);
        pos += fp.pos;
        text.text.pos = pos;
        // The text angle was stored relative to the footprint; add orient.
        text.text.attrs.size = Vector2I::new(size0_x, size0_y);
        text.text.attrs.angle = (orient + fp.orientation).normalize();
        text.text.attrs.italic = italic.starts_with('I');

        let stroke = if thickn < 1 { 0 } else { thickn };
        set_text_thickness(text, stroke);
        text.text.attrs.mirrored = mirror.starts_with('M');
        text.text.visible = !hide.starts_with('I');

        if let Some(h) = hjust {
            text.text.attrs.halign = horiz_justify(h);
        }
        if let Some(v) = vjust {
            text.text.attrs.valign = vert_justify(v);
        }

        // Layer clamp.
        let mut ln = layer_num;
        if ln < FIRST_LAYER {
            ln = FIRST_LAYER;
        } else if ln > LAST_NON_COPPER_LAYER {
            ln = LAST_NON_COPPER_LAYER;
        } else if ln == LAYER_N_BACK {
            ln = SILKSCREEN_N_BACK;
        } else if ln == LAYER_N_FRONT {
            ln = SILKSCREEN_N_FRONT;
        } else if ln < LAYER_N_FRONT {
            ln = SILKSCREEN_N_FRONT;
        }
        text.item.layer = leg_layer2new(self.cu_count, ln);

        Ok(())
    }

    /// `load3D` (`pcb_io_kicad_legacy.cpp:1813`).
    fn load_3d(&mut self, fp: &mut Footprint) -> Result<()> {
        let mut model = Fp3dModel::default();

        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "Na") {
                model.filename = read_delimited_text(&line[SZ("Na")..]).0;
            } else if test_line(&line, "Sc") {
                let v = parse_three_doubles(&line[SZ("Sc")..])
                    .ok_or_else(|| LegacyError::Io("Invalid scale values in 3D model".into()))?;
                model.scale = v;
            } else if test_line(&line, "Of") {
                let v = parse_three_doubles(&line[SZ("Of")..])
                    .ok_or_else(|| LegacyError::Io("Invalid offset values in 3D model".into()))?;
                model.offset = v;
            } else if test_line(&line, "Ro") {
                let v = parse_three_doubles(&line[SZ("Ro")..])
                    .ok_or_else(|| LegacyError::Io("Invalid rotation values in 3D model".into()))?;
                model.rotation = v;
            } else if test_line(&line, "$EndSHAPE3D") {
                fp.models_3d.push(model);
                return Ok(());
            }
        }

        err("Missing '$EndSHAPE3D'")
    }

    /// `loadPCB_LINE` (`pcb_io_kicad_legacy.cpp:1889`).
    fn load_pcb_line(&mut self) -> Result<()> {
        let mut dseg = PcbShape::new(ShapeT::Segment);

        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "Po") {
                let mut cur = Cursor::new(&line[SZ("Po")..]);
                let shape = cur.int();
                let sx = cur.biu(self.disk_to_biu)?;
                let sy = cur.biu(self.disk_to_biu)?;
                let ex = cur.biu(self.disk_to_biu)?;
                let ey = cur.biu(self.disk_to_biu)?;
                let mut width = cur.biu(self.disk_to_biu)?;
                if width < 0 {
                    width = 0;
                }
                dseg.shape.shape = shape_t_from_int(shape);
                dseg.shape.fill = kicad_eda::eda_shape::FillT::NoFill;
                dseg.shape.stroke.width = width;
                dseg.shape.stroke.line_style = LineStyle::Solid;

                if dseg.shape.shape == ShapeT::Arc {
                    dseg.shape.arc_center = Vector2I::new(sx, sy);
                    dseg.shape.start = Vector2I::new(ex, ey);
                } else {
                    dseg.shape.start = Vector2I::new(sx, sy);
                    dseg.shape.end = Vector2I::new(ex, ey);
                }
            } else if test_line(&line, "De") {
                let toks = tokens(&line[SZ("De")..]);
                for (i, data) in toks.iter().enumerate() {
                    match i {
                        0 => {
                            let layer = int_parse(data)
                                .clamp(FIRST_NON_COPPER_LAYER, LAST_NON_COPPER_LAYER);
                            dseg.item.layer = leg_layer2new(self.cu_count, layer);
                        }
                        2 => {
                            if dseg.shape.shape == ShapeT::Arc {
                                let angle = EdaAngle::from_tenths_of_a_degree(int_parse(data) as f64);
                                dseg.shape.set_arc_angle_and_end(angle, false);
                            }
                        }
                        3 => {
                            dseg.item.uuid = Kiid::from_string(data);
                        }
                        5 => {
                            // bezier C1.x
                        }
                        _ => {}
                    }
                }
            } else if test_line(&line, "$EndDRAWSEGMENT") {
                self.board.drawings.push(BoardDrawingItem::Shape(dseg));
                return Ok(());
            }
        }

        err("Missing '$EndDRAWSEGMENT'")
    }

    /// `loadNETINFO_ITEM` (`pcb_io_kicad_legacy.cpp:2012`).
    fn load_netinfo_item(&mut self) -> Result<()> {
        let mut pending: Option<(i32, String)> = None;

        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "Na") {
                let mut cur = Cursor::new(&line[SZ("Na")..]);
                let net_code = cur.int();
                let name = read_delimited_text(cur.rest()).0;
                let name = convert_to_new_overbar_notation(&name);
                if pending.is_some() {
                    return err("Two net definitions in '$EQUIPOT' block");
                }
                pending = Some((net_code, name));
            } else if test_line(&line, "$EndEQUIPOT") {
                if let Some((net_code, name)) = pending.take() {
                    // Store the net unless it's net 0 and net 0 already exists.
                    let net0_exists = self.board.net_info.net_by_code(0).is_some();
                    if net_code > 0 || !net0_exists {
                        let assigned =
                            self.board.net_info.append_net(NetinfoItem::new(name, net_code));
                        if self.net_codes.len() <= net_code as usize {
                            self.net_codes.resize(net_code as usize + 1, 0);
                        }
                        self.net_codes[net_code as usize] = assigned;
                    }
                }
                return Ok(());
            }
        }

        err("Missing '$EndEQUIPOT'")
    }

    /// `loadPCB_TEXT` (`pcb_io_kicad_legacy.cpp:2080`).
    fn load_pcb_text(&mut self) -> Result<()> {
        let mut text = PcbText::new_board_text();
        let mut have_text = false;

        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "Te") {
                let raw = read_delimited_text(&line[SZ("Te")..]).0;
                text.text.text = convert_to_new_overbar_notation(&raw);
                have_text = true;
            } else if test_line(&line, "nl") {
                let raw = read_delimited_text(&line[SZ("nl")..]).0;
                let extra = convert_to_new_overbar_notation(&raw);
                text.text.text.push('\n');
                text.text.text.push_str(&extra);
            } else if test_line(&line, "Po") {
                let mut cur = Cursor::new(&line[SZ("Po")..]);
                let pos_x = cur.biu(self.disk_to_biu)?;
                let pos_y = cur.biu(self.disk_to_biu)?;
                let sx = cur.biu(self.disk_to_biu)?;
                let sy = cur.biu(self.disk_to_biu)?;
                let thickn = cur.biu(self.disk_to_biu)?;
                let angle = cur.deg()?;
                text.text.attrs.size = Vector2I::new(sx, sy);
                set_text_thickness(&mut text, thickn);
                text.text.attrs.angle = angle;
                text.text.pos = Vector2I::new(pos_x, pos_y);
            } else if test_line(&line, "De") {
                let mut cur = Cursor::new(&line[SZ("De")..]);
                let mut layer_num = cur.int();
                let not_mirrored = cur.int();
                let uuid = cur.token().unwrap_or("");
                let style = cur.token().unwrap_or("");
                let hjustify = cur.token();
                let vjustify = cur.token();

                text.text.attrs.mirrored = not_mirrored == 0;
                text.item.uuid = Kiid::from_string(uuid);
                text.text.attrs.italic = style == "Italic";

                if let Some(h) = hjustify {
                    text.text.attrs.halign = horiz_justify(h);
                }
                if let Some(v) = vjustify {
                    text.text.attrs.valign = vert_justify(v);
                }

                layer_num = layer_num.clamp(FIRST_COPPER_LAYER, LAST_NON_COPPER_LAYER);

                if layer_num >= FIRST_NON_COPPER_LAYER
                    || is_leg_copperlayer_valid(self.cu_count, layer_num)
                {
                    text.item.layer = leg_layer2new(self.cu_count, layer_num);
                } else {
                    text.item.layer = PcbLayerId::FCu;
                }
            } else if test_line(&line, "$EndTEXTPCB") {
                let _ = have_text;
                self.board.drawings.push(BoardDrawingItem::Text(text));
                return Ok(());
            }
        }

        err("Missing '$EndTEXTPCB'")
    }

    /// `loadTrackList` (`pcb_io_kicad_legacy.cpp:2190`).
    /// `is_track_list` == true → tracks/vias (`PCB_TRACE_T`); false → old
    /// segment zones (`NOT_USED`, discarded).
    fn load_track_list(&mut self, is_track_list: bool) -> Result<()> {
        loop {
            let line1 = match self.read_line() {
                Some(l) => l.to_string(),
                None => return err("Missing '$EndTRACK'"),
            };

            if line1.starts_with('$') {
                return Ok(());
            }

            // Po line.
            let mut cur = Cursor::new(&line1[SZ("Po")..]);
            let legacy_viatype = cur.int();
            let start_x = cur.biu(self.disk_to_biu)?;
            let start_y = cur.biu(self.disk_to_biu)?;
            let end_x = cur.biu(self.disk_to_biu)?;
            let end_y = cur.biu(self.disk_to_biu)?;
            let width = cur.biu(self.disk_to_biu)?;
            let drill = match cur.token() {
                Some(t) => self.biu_parse(t)?,
                None => -1,
            };

            // De line.
            let line2 = match self.read_line() {
                Some(l) => l.to_string(),
                None => return err("Missing 2nd line of a TRACK def"),
            };
            let mut cur = Cursor::new(&line2[SZ("De")..]);
            let layer_num = cur.int();
            let type_field = cur.int();
            let net_code = cur.int();
            let uuid = cur.token().unwrap_or("");

            if !is_track_list {
                continue; // discard old segment-zone fills
            }

            let make_via = type_field == 1;

            if make_via {
                let mut via = PcbVia::default();
                let viatype = match legacy_viatype {
                    1 => ViaType::Microvia,
                    2 => ViaType::Blind,
                    _ => ViaType::Through,
                };
                via.via_type = viatype;
                via.padstack.copper_layer_mut(ALL_LAYERS).shape.size = Vector2I::new(width, width);
                via.track.item.uuid = Kiid::from_string(uuid);
                via.track.start = Vector2I::new(start_x, start_y);
                via.track.end = Vector2I::new(end_x, end_y);

                if drill < 0 {
                    // SetDrillDefault: leave undefined.
                    via.padstack.drill.size = Vector2I::new(
                        crate::pcb_track::UNDEFINED_DRILL_DIAMETER,
                        crate::pcb_track::UNDEFINED_DRILL_DIAMETER,
                    );
                } else {
                    via.padstack.drill.size = Vector2I::new(drill, drill);
                }

                let keep = if via.via_type == ViaType::Through {
                    via.padstack.drill.start = Some(PcbLayerId::FCu);
                    via.padstack.drill.end = Some(PcbLayerId::BCu);
                    true
                } else {
                    let back = leg_layer2new(self.cu_count, (layer_num >> 4) & 0xf);
                    let front = leg_layer2new(self.cu_count, layer_num & 0xf);
                    // C++ validates the *new* ids via is_leg_copperlayer_valid
                    // applied to the PCB_LAYER_ID (a quirk preserved here).
                    if is_leg_copperlayer_valid(self.cu_count, back as i32)
                        && is_leg_copperlayer_valid(self.cu_count, front as i32)
                    {
                        via.padstack.drill.start = Some(front);
                        via.padstack.drill.end = Some(back);
                        true
                    } else {
                        false
                    }
                };

                if keep {
                    via.track.connected.net_code = self.get_net_code(net_code);
                    self.board.tracks.push(TrackItem::Via(Box::new(via)));
                }
            } else {
                let mut track = PcbTrack {
                    width,
                    start: Vector2I::new(start_x, start_y),
                    end: Vector2I::new(end_x, end_y),
                    ..PcbTrack::default()
                };
                track.item.uuid = Kiid::from_string(uuid);

                if is_leg_copperlayer_valid(self.cu_count, layer_num) {
                    track.item.layer = leg_layer2new(self.cu_count, layer_num);
                    track.connected.net_code = self.get_net_code(net_code);
                    self.board.tracks.push(TrackItem::Track(track));
                }
            }
        }
    }

    /// `loadNETCLASS` (`pcb_io_kicad_legacy.cpp:2362`): parsed and discarded
    /// (netclass definitions live in the project, not the board crate).
    fn load_netclass(&mut self) -> Result<()> {
        while let Some(line) = self.read_line() {
            if test_line(line, "$EndNCLASS") {
                return Ok(());
            }
        }
        err("Missing '$EndNCLASS'")
    }

    /// `loadZONE_CONTAINER` (`pcb_io_kicad_legacy.cpp:2450`).
    fn load_zone_container(&mut self) -> Result<()> {
        let mut zc = Zone::default();
        let mut outline_hatch = ZoneBorderDisplayStyle::NoHatch;
        let mut end_contour = false;
        let mut hole_index: i32 = -1;

        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "ZCorner") {
                let mut cur = Cursor::new(&line[SZ("ZCorner")..]);
                let x = cur.biu(self.disk_to_biu)?;
                let y = cur.biu(self.disk_to_biu)?;
                if end_contour {
                    // NOTE(kicad parity): the C++ sets `endContour = false`
                    // here, but it is unconditionally overwritten below by the
                    // corner's end-of-contour flag, so we skip the dead store.
                    zone_new_hole(&mut zc);
                    hole_index += 1;
                }
                zone_append_corner(&mut zc, Vector2I::new(x, y), hole_index);
                end_contour = cur.int() != 0;
            } else if test_line(&line, "ZInfo") {
                let mut cur = Cursor::new(&line[SZ("ZInfo")..]);
                let uuid = cur.token().unwrap_or("");
                let netcode = cur.int();
                let _netname = read_delimited_text(cur.rest()).0;
                zc.item.uuid = Kiid::from_string(uuid);
                zc.connected.net_code = self.get_net_code(netcode);
            } else if test_line(&line, "ZLayer") {
                let layer_num = int_parse(&line[SZ("ZLayer")..]);
                let layer = leg_layer2new(self.cu_count, layer_num);
                zone_set_single_layer(&mut zc, layer);
            } else if test_line(&line, "ZAux") {
                let toks = tokens(&line[SZ("ZAux")..]);
                let hopt = toks.get(1).copied().unwrap_or("");
                outline_hatch = match hopt.bytes().next() {
                    Some(b'N') => ZoneBorderDisplayStyle::NoHatch,
                    Some(b'E') => ZoneBorderDisplayStyle::DiagonalEdge,
                    Some(b'F') => ZoneBorderDisplayStyle::DiagonalFull,
                    _ => return err("Bad ZAux for CZONE_CONTAINER"),
                };
            } else if test_line(&line, "ZSmoothing") {
                let mut cur = Cursor::new(&line[SZ("ZSmoothing")..]);
                let smoothing = cur.int();
                let corner_radius = cur.biu(self.disk_to_biu)?;
                if !(0..4).contains(&smoothing) {
                    return err("Bad ZSmoothing for CZONE_CONTAINER");
                }
                zc.corner_smoothing_type = smoothing;
                zc.corner_radius = corner_radius.max(0) as u32;
            } else if test_line(&line, "ZKeepout") {
                zc.is_rule_area = true;
                zc.do_not_allow_pads = false;
                zc.do_not_allow_footprints = false;
                let mut cur = Cursor::new(&line[SZ("ZKeepout")..]);
                while let Some(token) = cur.token() {
                    match token {
                        "tracks" => {
                            zc.do_not_allow_tracks = cur.token() == Some("N");
                        }
                        "vias" => {
                            zc.do_not_allow_vias = cur.token() == Some("N");
                        }
                        "copperpour" => {
                            zc.do_not_allow_zone_fills = cur.token() == Some("N");
                        }
                        _ => {}
                    }
                }
            } else if test_line(&line, "ZOptions") {
                // ZOptions fillmode arch_count F gap bridge
                let mut cur = Cursor::new(&line[SZ("ZOptions")..]);
                let _fillmode = cur.int();
                let _arch = cur.int();
                // fillstate char is the second char of " F"/" S"
                let rest = cur.rest();
                let fillstate = rest.as_bytes().get(1).copied().unwrap_or(b' ');
                let mut after = Cursor::new(&rest[rest.len().min(2)..]);
                let gap = after.biu(self.disk_to_biu)?;
                let bridge = after.biu(self.disk_to_biu)?;
                zc.fill_mode = ZoneFillMode::Polygons;
                zc.is_filled = fillstate == b'S';
                zc.thermal_relief_gap = gap;
                zc.thermal_relief_spoke_width = bridge;
            } else if test_line(&line, "ZClearance") {
                let mut cur = Cursor::new(&line[SZ("ZClearance")..]);
                let clearance = cur.biu(self.disk_to_biu)?;
                let padoption = cur.token().unwrap_or("");
                let popt = match padoption.bytes().next() {
                    Some(b'I') => ZoneConnection::Full,
                    Some(b'T') => ZoneConnection::Thermal,
                    Some(b'H') => ZoneConnection::ThtThermal,
                    Some(b'X') => ZoneConnection::None,
                    _ => return err("Bad ZClearance padoption for CZONE_CONTAINER"),
                };
                zc.zone_clearance = clearance;
                zc.pad_connection = popt;
            } else if test_line(&line, "ZMinThickness") {
                zc.zone_min_thickness = self.biu_parse(&line[SZ("ZMinThickness")..])?;
            } else if test_line(&line, "ZPriority") {
                zc.priority = int_parse(&line[SZ("ZPriority")..]).max(0) as u32;
            } else if test_line(&line, "$POLYSCORNERS") {
                let mut polys = ShapePolySet::new();
                let mut make_new_outline = true;

                while let Some(pline) = self.read_line() {
                    let pline = pline.to_string();
                    if test_line(&pline, "$endPOLYSCORNERS") {
                        break;
                    }
                    let mut cur = Cursor::new(&pline);
                    let x = cur.biu(self.disk_to_biu)?;
                    let y = cur.biu(self.disk_to_biu)?;
                    if make_new_outline {
                        polys.new_outline();
                    }
                    polys.append(Vector2I::new(x, y));
                    let end_contour = cur.int() != 0;
                    let _ = cur.int(); // corner utility flag
                    make_new_outline = end_contour;
                }

                let layer = zone_first_layer(&zc);
                zc.filled_polys_list.insert(layer, polys);
            } else if test_line(&line, "$FILLSEGMENTS") {
                // Segment fills are no longer supported; skip.
                while let Some(fline) = self.read_line() {
                    if test_line(fline, "$endFILLSEGMENTS") {
                        break;
                    }
                }
            } else if test_line(&line, "$endCZONE_OUTLINE") {
                if zc.is_rule_area {
                    zc.connected.net_code = UNCONNECTED;
                }

                if zc.zone_min_thickness > 0 {
                    let layer = zone_first_layer(&zc);
                    if let Some(fill) = zc.filled_polys_list.get(&layer).cloned() {
                        let mut inflated = fill;
                        inflated.inflate_with_linked_holes(
                            zc.zone_min_thickness / 2,
                            CornerStrategy::RoundAllCorners,
                            ARC_HIGH_DEF / 2,
                        );
                        zc.filled_polys_list.insert(layer, inflated);
                    }
                }

                if zc.poly.full_point_count() > 2 {
                    if !zc.is_on_copper_layer() {
                        zc.fill_mode = ZoneFillMode::Polygons;
                        zc.connected.net_code = UNCONNECTED;
                    }
                    zc.border_style = outline_hatch;
                    zc.border_hatch_pitch = Zone::default_hatch_pitch();
                    self.board.zones.push(zc);
                }

                return Ok(());
            }
        }

        err("Missing '$endCZONE_OUTLINE'")
    }

    /// `loadDIMENSION` (`pcb_io_kicad_legacy.cpp:2727`).
    fn load_dimension(&mut self) -> Result<()> {
        let mut dim = PcbDimAligned::default();
        let mut crossbar_o = Vector2I::new(0, 0);
        let mut crossbar_f = Vector2I::new(0, 0);

        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "$endCOTATION") {
                // NOTE(kicad parity): the C++ calls `UpdateHeight(crossBarF,
                // crossBarO)` then `Update()` to recompute the crossbar and
                // height geometry. That geometry is *not* serialized — the
                // s-expression writer emits only start/end, and the parser
                // recomputes via the (unported) `updateGeometry`. We leave the
                // computed crossbar/height at their ctor defaults so a legacy
                // dimension model-matches the same dimension after a writer
                // round-trip. `crossBarO`/`crossBarF` are consumed but unused.
                let _ = (crossbar_o, crossbar_f);
                self.board.drawings.push(BoardDrawingItem::DimAligned(dim));
                return Ok(());
            } else if test_line(&line, "Va") {
                let _ = self.biu_parse(&line[SZ("Va")..]);
            } else if test_line(&line, "Ge") {
                let mut cur = Cursor::new(&line[SZ("De")..]);
                let _shape = cur.int();
                let layer_num = cur.int();
                let uuid = cur.token().unwrap_or("");
                dim.dim.text.item.layer = leg_layer2new(self.cu_count, layer_num);
                dim.dim.text.item.uuid = Kiid::from_string(uuid);
            } else if test_line(&line, "Te") {
                let raw = read_delimited_text(&line[SZ("Te")..]).0;
                dim.dim.value_string = raw;
                dim.dim.override_text_enabled = true;
                dim.dim.units_format = DimUnitsFormat::NoSuffix;
                // SetAutoUnits(): the AUTOMATIC units sentinel; the writer
                // serializes mode 3 and the parser restores units = Mm
                // (texts.rs:1066). Resolve to Mm here so a legacy dimension
                // model-matches the same dimension after a writer round-trip.
                dim.dim.auto_units = true;
                dim.dim.units = kicad_core::eda_units::EdaUnits::Mm;
            } else if test_line(&line, "Po") {
                let mut cur = Cursor::new(&line[SZ("Po")..]);
                let pos_x = cur.biu(self.disk_to_biu)?;
                let pos_y = cur.biu(self.disk_to_biu)?;
                let width = cur.biu(self.disk_to_biu)?;
                let height = cur.biu(self.disk_to_biu)?;
                let thickn = cur.biu(self.disk_to_biu)?;
                let orient = cur.deg()?;
                let mirror = cur.token().unwrap_or("");
                dim.dim.text.text.pos = Vector2I::new(pos_x, pos_y);
                dim.dim.text.text.attrs.size = Vector2I::new(width, height);
                dim.dim.text.text.attrs.mirrored = mirror.starts_with('0');
                set_text_thickness(&mut dim.dim.text, thickn);
                dim.dim.text.text.attrs.angle = orient;
            } else if test_line(&line, "Sb") {
                let mut cur = Cursor::new(&line[SZ("Sb")..]);
                let _ = cur.biu(self.disk_to_biu)?;
                let ox = cur.biu(self.disk_to_biu)?;
                let oy = cur.biu(self.disk_to_biu)?;
                let fx = cur.biu(self.disk_to_biu)?;
                let fy = cur.biu(self.disk_to_biu)?;
                let width = cur.biu(self.disk_to_biu)?;
                dim.dim.line_thickness = width;
                crossbar_o = Vector2I::new(ox, oy);
                crossbar_f = Vector2I::new(fx, fy);
            } else if test_line(&line, "Sd") {
                let mut cur = Cursor::new(&line[SZ("Sd")..]);
                let _ = cur.int();
                let x = cur.biu(self.disk_to_biu)?;
                let y = cur.biu(self.disk_to_biu)?;
                dim.dim.start = Vector2I::new(x, y);
            } else if test_line(&line, "Sg") {
                let mut cur = Cursor::new(&line[SZ("Sg")..]);
                let _ = cur.int();
                let x = cur.biu(self.disk_to_biu)?;
                let y = cur.biu(self.disk_to_biu)?;
                dim.dim.end = Vector2I::new(x, y);
            }
            // S1..S4 arrow lines are no longer imported.
        }

        err("Missing '$endCOTATION'")
    }

    /// `loadPCB_TARGET` (`pcb_io_kicad_legacy.cpp:2866`).
    fn load_pcb_target(&mut self) -> Result<()> {
        while let Some(line) = self.read_line() {
            let line = line.to_string();

            if test_line(&line, "$EndPCB_TARGET") || test_line(&line, "$EndMIREPCB") {
                return Ok(());
            } else if test_line(&line, "Po") {
                let mut cur = Cursor::new(&line[SZ("Po")..]);
                let shape = cur.int();
                let layer_num =
                    cur.int().clamp(FIRST_NON_COPPER_LAYER, LAST_NON_COPPER_LAYER);
                let pos_x = cur.biu(self.disk_to_biu)?;
                let pos_y = cur.biu(self.disk_to_biu)?;
                let size = cur.biu(self.disk_to_biu)?;
                let width = cur.biu(self.disk_to_biu)?;
                let uuid = cur.token().unwrap_or("");

                let mut target = PcbTarget {
                    item: crate::board_item::BoardItemCommon::new(leg_layer2new(
                        self.cu_count,
                        layer_num,
                    )),
                    shape,
                    size,
                    line_width: width,
                    pos: Vector2I::new(pos_x, pos_y),
                };
                target.item.uuid = Kiid::from_string(uuid);
                self.board.drawings.push(BoardDrawingItem::Target(target));
            }
        }

        err("Missing '$EndPCB_TARGET'")
    }
}

// ---------------------------------------------------------------------------
// Free helpers.
// ---------------------------------------------------------------------------

/// `SZ(x)` — compile-time string length.
#[allow(non_snake_case)]
const fn SZ(s: &str) -> usize {
    s.len()
}

/// `TESTLINE(x)` — case-insensitive prefix match followed by whitespace/EOL.
fn test_line(line: &str, prefix: &str) -> bool {
    let lb = line.as_bytes();
    let pb = prefix.as_bytes();
    if lb.len() < pb.len() {
        return false;
    }
    for i in 0..pb.len() {
        if !lb[i].eq_ignore_ascii_case(&pb[i]) {
            return false;
        }
    }
    // isSpace(line[SZ(x)]): end-of-string or whitespace.
    match lb.get(pb.len()) {
        None => true,
        Some(&c) => c == b' ' || c == b'\t' || c == b'\r' || c == b'\n',
    }
}

/// `TESTSUBSTR(x)` — case-insensitive prefix match (no trailing whitespace
/// requirement).
fn test_substr(line: &str, prefix: &str) -> bool {
    let lb = line.as_bytes();
    let pb = prefix.as_bytes();
    if lb.len() < pb.len() {
        return false;
    }
    (0..pb.len()).all(|i| lb[i].eq_ignore_ascii_case(&pb[i]))
}

/// Recognize `Comment1`..`Comment9`, returning the 0-based comment slot.
fn comment_index(line: &str) -> Option<usize> {
    for n in 1..=9 {
        if test_line(line, &format!("Comment{n}")) {
            return Some(n - 1);
        }
    }
    None
}

/// `ReplaceIllegalFileNameChars`: legacy FP names may contain `/` and `:`,
/// which break the FPID parser. Replace them with `_`.
fn replace_illegal_filename_chars(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '/' | ':' | '\\' | '<' | '>' | '"' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect()
}

/// `RotatePoint( pos, angle )` about a centre.
fn rotate_about(p: &mut Vector2I, centre: Vector2I, angle: EdaAngle) {
    let mut rel = *p - centre;
    kicad_math::trigo::rotate_point(&mut rel, angle);
    *p = rel + centre;
}

/// `EDA_TEXT::SetTextThickness`.
fn set_text_thickness(text: &mut PcbText, thickness: i32) {
    text.text.attrs.stroke_width = thickness;
}

/// `ZONE_CONNECTION` from a legacy integer.
fn zone_connection_from_int(v: i32) -> ZoneConnection {
    match v {
        0 => ZoneConnection::None,
        1 => ZoneConnection::Thermal,
        2 => ZoneConnection::Full,
        3 => ZoneConnection::ThtThermal,
        _ => ZoneConnection::Inherited,
    }
}

/// Map a legacy `SHAPE_T` integer to the enum.
fn shape_t_from_int(v: i32) -> ShapeT {
    match v {
        0 => ShapeT::Segment,
        1 => ShapeT::Rectangle,
        2 => ShapeT::Arc,
        3 => ShapeT::Circle,
        4 => ShapeT::Poly,
        5 => ShapeT::Bezier,
        _ => ShapeT::Segment,
    }
}

/// Parse three whitespace-separated C-locale doubles into a `Vector3D`.
fn parse_three_doubles(s: &str) -> Option<Vector3D> {
    let toks = tokens(s);
    if toks.len() < 3 {
        return None;
    }
    let x = toks[0].parse::<f64>().ok()?;
    let y = toks[1].parse::<f64>().ok()?;
    let z = toks[2].parse::<f64>().ok()?;
    Some(Vector3D::new(x, y, z))
}

/// `copy_text_into_field` — overwrite a footprint mandatory field's text from
/// a parsed legacy text record (the C++ uses `aFootprint->Reference()`/
/// `Value()` directly as the `PCB_TEXT*` target).
fn copy_text_into_field(fp: &mut Footprint, id: FieldT, text: &PcbText) {
    if let Some(f) = fp.fields.iter_mut().find(|f| f.id == id) {
        f.text = text.clone();
    }
}

/// `ZONE::NewHole`.
fn zone_new_hole(zone: &mut Zone) {
    zone.poly.new_hole(-1);
}

/// `ZONE::AppendCorner` (`zone.cpp`).
fn zone_append_corner(zone: &mut Zone, pos: Vector2I, hole_idx: i32) {
    if zone.poly.outline_count() == 0 {
        zone.poly.new_outline();
    }
    if hole_idx >= zone.poly.hole_count(0) {
        return;
    }
    zone.poly.append_xy(pos.x, pos.y, -1, hole_idx, false);
}

/// Set a single layer on a zone (legacy zones are single-layer).
///
/// NOTE(kicad parity): the C++ `ZONE::SetLayer` sets both `m_layer` and
/// `m_layerSet`, but a zone's `m_layer` (BOARD_ITEM base) is never serialized
/// — the layer set is the source of truth — and the s-expression parser
/// leaves `m_layer` at its F_Cu default. We only set the layer set so a
/// legacy board's zones model-match the same board after a writer round-trip.
fn zone_set_single_layer(zone: &mut Zone, layer: PcbLayerId) {
    zone.layer_set = Lset::from_layers(&[layer]);
}

/// `ZONE::GetFirstLayer`.
fn zone_first_layer(zone: &Zone) -> PcbLayerId {
    zone.layer_set.ui_order().first().copied().unwrap_or(zone.item.layer)
}

/// `ARC_HIGH_DEF` (`pcbnew/board_design_settings.h`): 0.005 mm.
const ARC_HIGH_DEF: i32 = 5_000;

/// `FP_IS_LOCKED` / `FP_IS_PLACED` status bits (`footprint.h`).
const FP_IS_PLACED: i32 = 0x02;

// ---------------------------------------------------------------------------
// Public entry point.
// ---------------------------------------------------------------------------

/// Parse a legacy plain-text `.brd` board into a [`Board`].
pub fn parse_legacy_board_bytes(data: &[u8], _source: &str) -> Result<Board> {
    LegacyReader::new(data).load()
}
