//! Port of `PCB_IO_KICAD_SEXPR_PARSER`
//! (`pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp/.h`) — the
//! `.kicad_pcb` / `.kicad_mod` s-expression parser.
//!
//! Split across submodules to keep the files reviewable; all submodules add
//! `impl` blocks to [`PcbIoKicadSexprParser`].
//!
//! Deliberate deviations from the C++ (see COVERAGE.md):
//! - no append-to-existing-board mode (`m_appendToExisting` is always false,
//!   so `CurStrToKIID` never resets UUIDs and `m_preserveDestinationStackup`
//!   is always false);
//! - no progress reporter / GUI query callback: the undefined-layers rescue
//!   takes the C++ non-GUI path (a hard `IO_ERROR`);
//! - computed caches that have no model storage are skipped (bezier
//!   flattening, text render caches, dimension geometry `Update()`).

mod board_sections;
mod footprint;
mod pad;
pub(crate) mod shapes;
mod texts;
// `pub` (not just crate-visible) so the writer round-trip tests can reuse
// `via_copper_layer_set` when emulating the zone_layer_connections default.
pub mod tracks;
mod zone;

use std::collections::{HashMap, HashSet};

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_core::eda_units::{get_scale_for_internal_unit_type, EdaDataType};
use kicad_core::kiid::Kiid;
use kicad_core::kiround;
use kicad_eda::lib_id::LibId;
use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_arc::ShapeArc;
use kicad_math::vector2d::Vector2I;
use kicad_sexpr::ki_exception::{Error, ParseError};
use kicad_sexpr::{DsnLexer, Token};

use crate::board::{Board, SEXPR_BOARD_FILE_VERSION};
use crate::footprint::Footprint;
use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::pcb_generator::GeneratorPropValue;
use crate::pcb_keywords::PcbKeyword;

/// `BOARD_FILE_HOST_VERSION` (`pcb_io_kicad_sexpr.h:212`): earlier files
/// than this include the host tag.
pub const BOARD_FILE_HOST_VERSION: i32 = 20200825;
/// `LEGACY_ARC_FORMATTING` (`pcb_io_kicad_sexpr.h:213`).
pub const LEGACY_ARC_FORMATTING: i32 = 20210925;
/// `LEGACY_NET_TIES` (`pcb_io_kicad_sexpr.h:214`).
pub const LEGACY_NET_TIES: i32 = 20220815;

/// `INT_LIMIT` (`pcb_io_kicad_sexpr_parser.cpp:95`).
const INT_LIMIT: f64 = i32::MAX as f64 - 10.0;

pub(crate) type Tok = Token<PcbKeyword>;
pub(crate) type K = PcbKeyword;

#[inline]
pub(crate) fn kw(k: PcbKeyword) -> Tok {
    Token::Keyword(k)
}

/// The result of `PCB_IO_KICAD_SEXPR_PARSER::Parse()` — either a whole board
/// or a standalone footprint (`.kicad_mod` / legacy `module`).
#[derive(Debug)]
pub enum ParsedItem {
    Board(Box<Board>),
    Footprint(Box<Footprint>),
}

/// `GROUP_INFO::parent` — which container owns the group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupParent {
    Board,
    /// Index into `board.footprints` (or 0 for a standalone footprint).
    Footprint(usize),
}

/// `PCB_IO_KICAD_SEXPR_PARSER::GROUP_INFO`.
#[derive(Debug)]
pub(crate) struct GroupInfo {
    pub parent: GroupParent,
    pub name: String,
    pub locked: bool,
    pub uuid: Kiid,
    pub lib_id: LibId,
    pub member_uuids: Vec<Kiid>,
}

impl Default for GroupInfo {
    fn default() -> Self {
        GroupInfo {
            parent: GroupParent::Board,
            name: String::new(),
            locked: false,
            uuid: Kiid::nil(),
            lib_id: LibId::default(),
            member_uuids: Vec::new(),
        }
    }
}

/// `PCB_IO_KICAD_SEXPR_PARSER::GENERATOR_INFO`.
#[derive(Debug)]
pub(crate) struct GeneratorInfo {
    pub group: GroupInfo,
    pub layer: PcbLayerId,
    pub gen_type: String,
    pub properties: Vec<(String, GeneratorPropValue)>,
}

impl Default for GeneratorInfo {
    fn default() -> Self {
        GeneratorInfo {
            group: GroupInfo::default(),
            layer: PcbLayerId::FCu,
            gen_type: String::new(),
            properties: Vec::new(),
        }
    }
}

/// Port of `PCB_IO_KICAD_SEXPR_PARSER`.
pub struct PcbIoKicadSexprParser<'a> {
    pub(crate) lexer: DsnLexer<'a, PcbKeyword>,
    /// `m_board` — the board being built (always owned here; the C++
    /// append-to-existing path is not ported).
    pub(crate) board: Board,
    /// True while parsing a top-level board document (`m_board != nullptr`
    /// in the C++; standalone footprints have no board).
    pub(crate) has_board: bool,
    /// `m_layerIndices`.
    pub(crate) layer_indices: HashMap<String, PcbLayerId>,
    /// `m_layerMasks`.
    pub(crate) layer_masks: HashMap<String, Lset>,
    /// `m_undefinedLayers`.
    pub(crate) undefined_layers: std::collections::BTreeSet<String>,
    /// `m_netCodes`.
    pub(crate) net_codes: Vec<i32>,
    /// `m_tooRecent`.
    pub(crate) too_recent: bool,
    /// `m_requiredVersion`.
    pub(crate) required_version: i32,
    /// `m_generatorVersion`.
    pub(crate) generator_version: String,
    /// `m_showLegacySegmentZoneWarning` / `m_showLegacy5ZoneWarning`.
    pub(crate) show_legacy_segment_zone_warning: bool,
    pub(crate) show_legacy5_zone_warning: bool,
    /// `m_groupInfos` / `m_generatorInfos`.
    pub(crate) group_infos: Vec<GroupInfo>,
    pub(crate) generator_infos: Vec<GeneratorInfo>,
    /// `m_parseWarnings`.
    pub(crate) parse_warnings: Vec<String>,
}

impl<'a> PcbIoKicadSexprParser<'a> {
    /// Constructor + `init()` (`pcb_io_kicad_sexpr_parser.cpp:100`).
    pub fn new(input: &'a [u8], source: impl Into<String>) -> Self {
        let mut parser = PcbIoKicadSexprParser {
            lexer: DsnLexer::with_keywords(input, source),
            board: Board::default(),
            has_board: false,
            layer_indices: HashMap::new(),
            layer_masks: HashMap::new(),
            undefined_layers: std::collections::BTreeSet::new(),
            net_codes: Vec::new(),
            too_recent: false,
            required_version: 0,
            generator_version: String::new(),
            show_legacy_segment_zone_warning: true,
            show_legacy5_zone_warning: true,
            group_infos: Vec::new(),
            generator_infos: Vec::new(),
            parse_warnings: Vec::new(),
        };
        parser.init();
        parser
    }

    /// `init()`: install the canonical (English) layer-name maps.
    fn init(&mut self) {
        self.show_legacy_segment_zone_warning = true;
        self.show_legacy5_zone_warning = true;
        self.too_recent = false;
        self.required_version = 0;
        self.layer_indices.clear();
        self.layer_masks.clear();

        for layer in PcbLayerId::board_layers() {
            let untranslated = Lset::name(layer);
            self.layer_indices.insert(untranslated.clone(), layer);
            self.layer_masks
                .insert(untranslated, Lset::from_layers(&[layer]));
        }

        self.layer_masks.insert("*.Cu".into(), Lset::all_cu());
        self.layer_masks
            .insert("*In.Cu".into(), Lset::internal_cu_mask());
        self.layer_masks.insert(
            "F&B.Cu".into(),
            Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::BCu]),
        );
        self.layer_masks.insert(
            "*.Adhes".into(),
            Lset::from_layers(&[PcbLayerId::BAdhes, PcbLayerId::FAdhes]),
        );
        self.layer_masks.insert(
            "*.Paste".into(),
            Lset::from_layers(&[PcbLayerId::BPaste, PcbLayerId::FPaste]),
        );
        self.layer_masks.insert(
            "*.Mask".into(),
            Lset::from_layers(&[PcbLayerId::BMask, PcbLayerId::FMask]),
        );
        self.layer_masks.insert(
            "*.SilkS".into(),
            Lset::from_layers(&[PcbLayerId::BSilkS, PcbLayerId::FSilkS]),
        );
        self.layer_masks.insert(
            "*.Fab".into(),
            Lset::from_layers(&[PcbLayerId::BFab, PcbLayerId::FFab]),
        );
        self.layer_masks.insert(
            "*.CrtYd".into(),
            Lset::from_layers(&[PcbLayerId::BCrtYd, PcbLayerId::FCrtYd]),
        );

        // First pretty & *.kicad_pcb formats: Inner1.Cu..Inner14.Cu with the
        // numbering sequence reversed relative to In1_Cu..In30_Cu.
        for i in 1..=14 {
            let key = format!("Inner{i}.Cu");
            let raw = PcbLayerId::In15Cu as i32 - 2 * i;
            let layer = PcbLayerId::from_i32(raw).unwrap_or(PcbLayerId::Rescue);
            self.layer_masks.insert(key, Lset::from_layers(&[layer]));
        }
    }

    /// `GetParseWarnings()`.
    pub fn parse_warnings(&self) -> &[String] {
        &self.parse_warnings
    }

    /// `IsTooRecent()`.
    pub fn is_too_recent(&self) -> bool {
        self.too_recent
    }

    // ----- token plumbing -------------------------------------------------

    #[inline]
    pub(crate) fn next_tok(&mut self) -> Result<Tok, Error> {
        self.lexer.next_tok()
    }

    #[inline]
    pub(crate) fn cur_text(&self) -> &str {
        self.lexer.curr_text()
    }

    /// `FromUTF8()`.
    #[inline]
    #[allow(clippy::wrong_self_convention)] // mirrors the C++ method name
    pub(crate) fn from_utf8(&self) -> String {
        self.lexer.curr_text().to_owned()
    }

    pub(crate) fn need_left(&mut self) -> Result<(), Error> {
        self.lexer.need_left()
    }

    pub(crate) fn need_right(&mut self) -> Result<(), Error> {
        self.lexer.need_right()
    }

    pub(crate) fn need_symbol(&mut self) -> Result<Tok, Error> {
        self.lexer.need_symbol()
    }

    pub(crate) fn need_symbol_or_number(&mut self) -> Result<Tok, Error> {
        self.lexer.need_symbol_or_number()
    }

    /// The `THROW_PARSE_ERROR( ..., CurSource(), CurLine(), CurLineNumber(),
    /// CurOffset() )` macro analogue.
    pub(crate) fn parse_error(&self, problem: impl Into<String>) -> Error {
        self.lexer.parse_error(problem)
    }

    /// `IO_ERROR` analogue.
    pub(crate) fn io_error(&self, problem: impl Into<String>) -> Error {
        Error::Io(problem.into())
    }

    pub(crate) fn expecting(&self, what: &str) -> Error {
        self.lexer.expecting(what)
    }

    pub(crate) fn expecting_tok(&self, tok: Tok) -> Error {
        self.lexer.expecting_tok(tok)
    }

    pub(crate) fn unexpected(&self, what: &str) -> Error {
        self.lexer.unexpected(what)
    }

    /// `skipCurrent()`: skip to the RIGHT paren closing the current
    /// description.
    pub(crate) fn skip_current(&mut self) -> Result<(), Error> {
        let mut curr_level = 0;
        loop {
            let token = self.next_tok()?;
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

    // ----- number / bool / unit helpers -----------------------------------

    /// `parseDouble()` over the current token.
    pub(crate) fn parse_double_cur(&self) -> Result<f64, Error> {
        self.lexer.parse_double()
    }

    /// `parseDouble( const char* aExpected )`: `NeedNUMBER` then convert.
    pub(crate) fn parse_double(&mut self, expected: &str) -> Result<f64, Error> {
        self.lexer.need_number(expected)?;
        self.lexer.parse_double()
    }

    /// `parseBoardUnits()` over the current token (mm → IU with clamping).
    pub(crate) fn parse_board_units_cur(&self) -> Result<i32, Error> {
        let retval = self.parse_double_cur()? * PCB_IU_SCALE.iu_per_mm;
        Ok(kiround(retval.clamp(-INT_LIMIT, INT_LIMIT)))
    }

    /// `parseBoardUnits( const char* aExpected, DISTANCE )`.
    pub(crate) fn parse_board_units(&mut self, expected: &str) -> Result<i32, Error> {
        self.parse_board_units_typed(expected, EdaDataType::Distance)
    }

    /// `parseBoardUnits( const char*, EDA_DATA_TYPE )`.
    pub(crate) fn parse_board_units_typed(
        &mut self,
        expected: &str,
        data_type: EdaDataType,
    ) -> Result<i32, Error> {
        let scale = get_scale_for_internal_unit_type(&PCB_IU_SCALE, data_type);
        let retval = self.parse_double(expected)? * scale;
        Ok(kiround(retval.clamp(-INT_LIMIT, INT_LIMIT)))
    }

    /// `parseInt()`: `strtol( CurText(), nullptr, 10 )` — parses the longest
    /// integer prefix, 0 if none.
    pub(crate) fn parse_int_cur(&self) -> i32 {
        strtol10(self.cur_text())
    }

    /// `parseInt( const char* aExpected )`.
    pub(crate) fn parse_int(&mut self, expected: &str) -> Result<i32, Error> {
        self.lexer.need_number(expected)?;
        Ok(self.parse_int_cur())
    }

    /// `parseHex()`: `NextTok(); strtol( CurText(), nullptr, 16 )`.
    pub(crate) fn parse_hex(&mut self) -> Result<i64, Error> {
        self.next_tok()?;
        Ok(strtol16(self.cur_text()))
    }

    /// `parseBool()`.
    pub(crate) fn parse_bool(&mut self) -> Result<bool, Error> {
        match self.next_tok()? {
            Token::Keyword(K::Yes) => Ok(true),
            Token::Keyword(K::No) => Ok(false),
            _ => Err(self.expecting("yes or no")),
        }
    }

    /// `parseOptBool()`.
    pub(crate) fn parse_opt_bool(&mut self) -> Result<Option<bool>, Error> {
        match self.next_tok()? {
            Token::Keyword(K::Yes) => Ok(Some(true)),
            Token::Keyword(K::No) => Ok(Some(false)),
            Token::Keyword(K::None) => Ok(None),
            _ => Err(self.expecting("yes, no or none")),
        }
    }

    /// `parseMaybeAbsentBool( bool aDefaultValue )` — handles `hide`,
    /// `(hide)` and `(hide yes)` forms.
    pub(crate) fn parse_maybe_absent_bool(&mut self, default_value: bool) -> Result<bool, Error> {
        let mut ret = default_value;

        if self.lexer.prev_tok() == Token::Left {
            let token = self.next_tok()?;

            // "hide)"
            if token == Token::Right {
                return Ok(default_value);
            }

            match token {
                Token::Keyword(K::Yes) | Token::Keyword(K::True) => ret = true,
                Token::Keyword(K::No) | Token::Keyword(K::False) => ret = false,
                _ => return Err(self.expecting("yes or no")),
            }

            self.need_right()?;
        }

        Ok(ret)
    }

    /// `parseFrontBackOptBool( bool aAllowLegacyFormat )`.
    pub(crate) fn parse_front_back_opt_bool(
        &mut self,
        allow_legacy_format: bool,
    ) -> Result<(Option<bool>, Option<bool>), Error> {
        let mut token = self.next_tok()?;

        let mut front: Option<bool> = None;
        let mut back: Option<bool> = None;

        if token != Token::Left && allow_legacy_format {
            // legacy format for tenting.
            while token != Token::Right {
                match token {
                    Token::Keyword(K::Front) => front = Some(true),
                    Token::Keyword(K::Back) => back = Some(true),
                    Token::Keyword(K::None) => {
                        front = None;
                        back = None;
                    }
                    _ => return Err(self.expecting("front, back or none")),
                }
                token = self.next_tok()?;
            }

            return Ok((front, back));
        }

        while token != Token::Right {
            if token != Token::Left {
                return Err(self.expecting("("));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::Front) => front = self.parse_opt_bool()?,
                Token::Keyword(K::Back) => back = self.parse_opt_bool()?,
                _ => return Err(self.expecting("front or back")),
            }

            self.need_right()?;
            token = self.next_tok()?;
        }

        Ok((front, back))
    }

    // ----- coordinates -----------------------------------------------------

    /// `parseXY()`.
    pub(crate) fn parse_xy(&mut self) -> Result<Vector2I, Error> {
        if self.lexer.cur_tok() != Token::Left {
            self.need_left()?;
        }

        let token = self.next_tok()?;

        if token != kw(K::Xy) {
            return Err(self.expecting_tok(kw(K::Xy)));
        }

        let x = self.parse_board_units("X coordinate")?;
        let y = self.parse_board_units("Y coordinate")?;

        self.need_right()?;

        Ok(Vector2I::new(x, y))
    }

    /// `parseXY( int*, int* )` with both outputs discarded.
    pub(crate) fn parse_xy_ignored(&mut self) -> Result<(), Error> {
        self.parse_xy().map(|_| ())
    }

    /// `parseMargins()`.
    pub(crate) fn parse_margins(&mut self) -> Result<(i32, i32, i32, i32), Error> {
        let left = self.parse_board_units("left margin")?;
        let top = self.parse_board_units("top margin")?;
        let right = self.parse_board_units("right margin")?;
        let bottom = self.parse_board_units("bottom margin")?;
        Ok((left, top, right, bottom))
    }

    /// `parseOutlinePoints( SHAPE_LINE_CHAIN& )`.
    pub(crate) fn parse_outline_points(&mut self, poly: &mut ShapeLineChain) -> Result<(), Error> {
        if self.lexer.cur_tok() != Token::Left {
            self.need_left()?;
        }

        let token = self.next_tok()?;

        match token {
            Token::Keyword(K::Xy) => {
                let x = self.parse_board_units("X coordinate")?;
                let y = self.parse_board_units("Y coordinate")?;
                self.need_right()?;
                poly.append_xy(x, y);
            }
            Token::Keyword(K::Arc) => {
                let mut has_start = false;
                let mut has_mid = false;
                let mut has_end = false;

                let mut arc_start = Vector2I::new(0, 0);
                let mut arc_mid = Vector2I::new(0, 0);
                let mut arc_end = Vector2I::new(0, 0);

                loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    let token = self.next_tok()?;

                    match token {
                        Token::Keyword(K::Start) => {
                            arc_start.x = self.parse_board_units("start x")?;
                            arc_start.y = self.parse_board_units("start y")?;
                            has_start = true;
                        }
                        Token::Keyword(K::Mid) => {
                            arc_mid.x = self.parse_board_units("mid x")?;
                            arc_mid.y = self.parse_board_units("mid y")?;
                            has_mid = true;
                        }
                        Token::Keyword(K::End) => {
                            arc_end.x = self.parse_board_units("end x")?;
                            arc_end.y = self.parse_board_units("end y")?;
                            has_end = true;
                        }
                        _ => return Err(self.expecting("start, mid or end")),
                    }

                    self.need_right()?;
                }

                if !has_start {
                    return Err(self.expecting("start"));
                }
                if !has_mid {
                    return Err(self.expecting("mid"));
                }
                if !has_end {
                    return Err(self.expecting("end"));
                }

                let arc = ShapeArc::from_three_points(arc_start, arc_mid, arc_end, 0);
                poly.append_arc(&arc);
            }
            _ => return Err(self.expecting("xy or arc")),
        }

        Ok(())
    }

    // ----- misc shared helpers --------------------------------------------

    /// `CurStrToKIID()` (append mode is not ported, so this is always the
    /// direct conversion path).
    pub(crate) fn cur_str_to_kiid(&self) -> Kiid {
        let mut id_str = self.cur_text().to_string();

        // NOTE(kicad parity): older files did not quote UUIDs; the C++ strips
        // a *leading* quote only (`substr( 1, length - 1 )`). Quoted strings
        // never reach here with quotes (the lexer strips them), so this
        // branch is dead in both implementations.
        if id_str.len() >= 2 && id_str.starts_with('"') && id_str.ends_with('"') {
            id_str.remove(0);
        }

        Kiid::from_string(&id_str)
    }

    /// `GetRequiredVersion()`: human-readable date of `m_requiredVersion`.
    pub(crate) fn get_required_version(&self) -> Result<String, Error> {
        let year = self.required_version / 10000;
        let month = (self.required_version / 100) - (year * 100);
        let day = self.required_version - (year * 10000) - (month * 100);

        let days_in_month = |month: i32, year: i32| -> i32 {
            match month {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                2 => {
                    if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                        29
                    } else {
                        28
                    }
                }
                _ => 0,
            }
        };

        if day <= 0 || month <= 0 || month > 12 || day > days_in_month(month, year) {
            return Err(self.parse_error(format!(
                "Cannot interpret date code {}",
                self.required_version
            )));
        }

        Ok(format!("{year:04}-{month:02}-{day:02}"))
    }

    /// `FUTURE_FORMAT_ERROR` (`include/ki_exception.h`).
    pub(crate) fn future_format_error(&self, version: &str) -> Error {
        let mut msg = format!(
            "KiCad was unable to open this file because it was created with a more recent \
             version than the one you are running.\n\
             To open it you will need to upgrade KiCad to a version dated {version} or later."
        );

        if !self.generator_version.is_empty() {
            msg.push_str(&format!(
                "\n\nFull error text:\nKiCad {} or later required",
                self.generator_version
            ));
        }

        Error::Io(msg)
    }

    /// The `checkVersion` lambda used by `parseBOARD_unchecked` and
    /// `parseFOOTPRINT_unchecked`.
    pub(crate) fn check_version(&self) -> Result<(), Error> {
        if self.required_version > SEXPR_BOARD_FILE_VERSION {
            return Err(self.future_format_error(&format!("{}", self.required_version)));
        }
        Ok(())
    }

    /// Wrap a `PARSE_ERROR` into `FUTURE_FORMAT_ERROR` when the file is too
    /// recent (the catch blocks in `parseBOARD` / `parseFOOTPRINT`).
    pub(crate) fn wrap_too_recent(&self, err: Error) -> Error {
        if self.too_recent && matches!(err, Error::Parse(_)) {
            match self.get_required_version() {
                Ok(date) => self.future_format_error(&date),
                Err(e) => e,
            }
        } else {
            err
        }
    }

    /// `getNetCode( int )`.
    pub(crate) fn get_net_code(&self, net_code: i32) -> i32 {
        if net_code >= 0 && (net_code as usize) < self.net_codes.len() {
            self.net_codes[net_code as usize]
        } else {
            net_code
        }
    }

    /// `pushValueIntoMap( int aIndex, int aValue )`.
    pub(crate) fn push_value_into_map(&mut self, index: i32, value: i32) {
        let index = index.max(0) as usize;
        if self.net_codes.len() <= index {
            self.net_codes.resize(index + 1, 0);
        }
        self.net_codes[index] = value;
    }

    /// `BOARD_CONNECTED_ITEM::SetNetCode( aNetCode, aNoAssert = true )` for a
    /// parsed item: items not on a copper layer are forced to net 0; net
    /// codes that don't resolve to a board net become ORPHANED. Returns
    /// whether the net resolved (the C++ return value).
    pub(crate) fn set_net_code(
        &self,
        net_code_field: &mut i32,
        net_code: i32,
        on_copper: bool,
    ) -> bool {
        let net_code = if !on_copper { 0 } else { net_code };

        // NOTE(kicad parity): the shared OrphanedItem NETINFO_ITEM carries
        // net code 0 (NETINFO_LIST::UNCONNECTED), so an unresolvable code
        // leaves the item with effective net code 0.
        if net_code >= 0 && self.has_board {
            if self.board.net_info.net_by_code(net_code).is_some() {
                *net_code_field = net_code;
                true
            } else {
                *net_code_field = crate::netinfo::UNCONNECTED;
                false
            }
        } else {
            // no board (footprint library) or negative code → orphaned item
            *net_code_field = crate::netinfo::UNCONNECTED;
            !self.has_board && net_code >= 0
        }
    }

    /// `parseNet( BOARD_CONNECTED_ITEM* )` — the netcode (legacy) or netname
    /// form. `layer_for_copper_check` is the item's current layer (for the
    /// `SetNetCode` copper-layer test).
    pub(crate) fn parse_net(
        &mut self,
        net_code_field: &mut i32,
        on_copper: bool,
    ) -> Result<(), Error> {
        let token = self.next_tok()?;

        // Legacy files (pre-10.0) have a netcode instead of a netname.
        if token.is_number() {
            let code = std::cmp::max(0, self.get_net_code(self.parse_int_cur()));
            // failures are only logged in the C++ (wxLogTrace)
            let _ = self.set_net_code(net_code_field, code, on_copper);
            self.need_right()?;
            return Ok(());
        }

        if !token.is_symbol() {
            return Err(self.expecting("net name"));
        }

        if self.has_board {
            let mut net_name = self.from_utf8();

            if self.required_version < 20210606 {
                net_name = convert_to_new_overbar_notation(&net_name);
            }

            let code = match self.board.net_info.net_by_name(&net_name) {
                Some(net) => net.net_code,
                None => self
                    .board
                    .net_info
                    .append_net(crate::netinfo::NetinfoItem::new(net_name, -1)),
            };

            // SetNet() bypasses the copper-layer check of SetNetCode()
            *net_code_field = code;
        }

        self.need_right()?;
        Ok(())
    }

    /// `lookUpLayer( const LAYER_ID_MAP& )`.
    pub(crate) fn look_up_layer(&mut self) -> PcbLayerId {
        match self.layer_indices.get(self.lexer.curr_text()) {
            None => {
                self.undefined_layers.insert(self.cur_text().to_string());
                PcbLayerId::Rescue
            }
            Some(&layer) => {
                // Some files saved items to the Rescue layer due to a v5 bug.
                if layer == PcbLayerId::Rescue {
                    self.undefined_layers.insert(self.cur_text().to_string());
                }
                layer
            }
        }
    }

    /// `lookUpLayerSet( const LSET_MAP& )`.
    pub(crate) fn look_up_layer_set(&self) -> Lset {
        match self.layer_masks.get(self.lexer.curr_text()) {
            None => Lset::from_layers(&[PcbLayerId::Rescue]),
            Some(mask) => *mask,
        }
    }

    /// `parseBoardItemLayer()`: the `(layer ...)` value (caller handles the
    /// closing paren).
    pub(crate) fn parse_board_item_layer(&mut self) -> Result<PcbLayerId, Error> {
        self.next_tok()?;
        Ok(self.look_up_layer())
    }

    /// `parseBoardItemLayersAsMask()`.
    pub(crate) fn parse_board_item_layers_as_mask(&mut self) -> Result<Lset, Error> {
        let mut layer_mask = Lset::new();

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }
            layer_mask |= self.look_up_layer_set();
        }

        Ok(layer_mask)
    }

    /// `parseLayersForCuItemWithSoldermask()`.
    pub(crate) fn parse_layers_for_cu_item_with_soldermask(&mut self) -> Result<Lset, Error> {
        let layer_mask = self.parse_board_item_layers_as_mask()?;
        let masks = Lset::from_layers(&[PcbLayerId::FMask, PcbLayerId::BMask]);

        if (layer_mask & Lset::all_cu()).count() != 1 {
            return Err(self.expecting("single copper layer"));
        }

        if (layer_mask & masks).count() > 1 {
            return Err(self.expecting("max one soldermask layer"));
        }

        if !(layer_mask & Lset::internal_cu_mask()).is_empty()
            && !(layer_mask & masks).is_empty()
        {
            return Err(self.expecting("no mask layer when track is on internal layer"));
        }

        if (layer_mask & Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::BMask])).count() > 1 {
            return Err(self.expecting("copper and mask on the same side"));
        }

        if (layer_mask & Lset::from_layers(&[PcbLayerId::BCu, PcbLayerId::FMask])).count() > 1 {
            return Err(self.expecting("copper and mask on the same side"));
        }

        Ok(layer_mask)
    }

    // ----- entry points ----------------------------------------------------

    /// `ReadCommentLines()` — returns the initial `#` comment block, if any.
    fn read_comment_lines(&mut self) -> Result<Option<Vec<String>>, Error> {
        let cmt_setting = self.lexer.set_comments_are_tokens(true);
        let mut tok = self.next_tok()?;
        let mut ret = None;

        if tok == Token::Comment {
            let mut comments = Vec::new();
            while tok == Token::Comment {
                comments.push(self.from_utf8());
                tok = self.next_tok()?;
            }
            ret = Some(comments);
        }

        self.lexer.set_comments_are_tokens(cmt_setting);
        Ok(ret)
    }

    /// `IsValidBoardHeader()`.
    pub fn is_valid_board_header(&mut self) -> Result<bool, Error> {
        self.group_infos.clear();
        self.read_comment_lines()?;

        if self.lexer.cur_tok() != Token::Left {
            return Ok(false);
        }

        Ok(self.next_tok()? == kw(K::KicadPcb))
    }

    /// `Parse()` — parse a whole document (board or standalone footprint).
    pub fn parse(&mut self) -> Result<ParsedItem, Error> {
        self.group_infos.clear();

        // FOOTPRINTs may be prefixed with an initial block of single-line
        // comments (kept in the C++ for round-tripping; we have no storage —
        // m_initialComments is deliberately omitted from the model).
        let _initial_comments = self.read_comment_lines()?;

        let token = self.lexer.cur_tok();

        if token == Token::Eof {
            return Err(self.unexpected(&Token::<PcbKeyword>::Eof.quoted_text()));
        }

        if token != Token::Left {
            return Err(self.expecting_tok(Token::Left));
        }

        match self.next_tok()? {
            Token::Keyword(K::KicadPcb) => {
                self.has_board = true;
                let board = self.parse_board()?;
                Ok(ParsedItem::Board(Box::new(board)))
            }
            Token::Keyword(K::Module) | Token::Keyword(K::Footprint) => {
                let mut fp = self.parse_footprint_checked()?;
                // Locking a footprint has no meaning outside of a board.
                fp.set_locked(false);
                self.resolve_groups_footprint(&mut fp);
                Ok(ParsedItem::Footprint(Box::new(fp)))
            }
            _ => Err(self.parse_error(format!("Unknown token '{}'", self.cur_text()))),
        }
    }

    /// `parseBOARD()` (wraps `parseBOARD_unchecked` with the
    /// FUTURE_FORMAT_ERROR promotion).
    pub fn parse_board(&mut self) -> Result<Board, Error> {
        match self.parse_board_unchecked() {
            Ok(board) => Ok(board),
            Err(err) => Err(self.wrap_too_recent(err)),
        }
    }

    // ----- group resolution -------------------------------------------------

    /// `resolveGroups()` for a board document.
    pub(crate) fn resolve_groups_board(&mut self) {
        // Build a uuid → parent map of all parsed items (the board case uses
        // the item-by-id cache; we reconstruct it here).
        let mut parents: HashMap<Kiid, GroupParent> = HashMap::new();
        {
            let board = &self.board;
            for (idx, fp) in board.footprints.iter().enumerate() {
                parents.insert(fp.item.uuid, GroupParent::Board);
                collect_footprint_children(fp, GroupParent::Footprint(idx), &mut parents);
            }
            for track in &board.tracks {
                let uuid = match track {
                    crate::board::TrackItem::Track(t) => t.item.uuid,
                    crate::board::TrackItem::Arc(a) => a.track.item.uuid,
                    crate::board::TrackItem::Via(v) => v.track.item.uuid,
                };
                parents.insert(uuid, GroupParent::Board);
            }
            for zone in &board.zones {
                parents.insert(zone.item.uuid, GroupParent::Board);
            }
            for drawing in &board.drawings {
                parents.insert(board_drawing_uuid(drawing), GroupParent::Board);
            }
        }

        // First add all group objects so nested groups resolve.
        let group_infos = std::mem::take(&mut self.group_infos);
        let generator_infos = std::mem::take(&mut self.generator_infos);

        for info in &group_infos {
            parents.insert(info.uuid, info.parent);
        }
        for info in &generator_infos {
            parents.insert(info.group.uuid, info.group.parent);
        }

        let filter_members = |info: &GroupInfo| -> Vec<Kiid> {
            info.member_uuids
                .iter()
                .filter(|uuid| parents.get(uuid) == Some(&info.parent))
                .copied()
                .collect()
        };

        for info in &group_infos {
            let mut group = crate::pcb_group::PcbGroup {
                name: info.name.clone(),
                ..Default::default()
            };
            group.item.uuid = info.uuid;
            group.design_block_lib_id = info.lib_id.clone();
            if info.locked {
                group.item.is_locked = true;
            }
            group.members = filter_members(info);

            match info.parent {
                GroupParent::Board => self.board.groups.push(group),
                GroupParent::Footprint(idx) => {
                    if let Some(fp) = self.board.footprints.get_mut(idx) {
                        fp.groups.push(group);
                    }
                }
            }
        }

        for info in &generator_infos {
            // NOTE(kicad parity): the C++ asks GENERATORS_MGR to instantiate
            // the type and throws IO_ERROR for unknown types; the data model
            // is type-agnostic, so any generator type round-trips.
            let mut generator = crate::pcb_generator::PcbGenerator {
                generator_type: info.gen_type.clone(),
                ..Default::default()
            };
            generator.group.item.uuid = info.group.uuid;
            generator.group.name = info.group.name.clone();
            generator.group.item.layer = info.layer;
            if info.group.locked {
                generator.group.item.is_locked = true;
            }
            generator.group.members = filter_members(&info.group);
            for (name, value) in &info.properties {
                generator.properties.insert(name.clone(), value.clone());
            }

            // For generators, set the layer to match the layer of the
            // contained tracks.
            for member in &generator.group.members {
                let mut found = None;
                for track in &self.board.tracks {
                    let (uuid, layer) = match track {
                        crate::board::TrackItem::Track(t) => (t.item.uuid, t.item.layer),
                        crate::board::TrackItem::Arc(a) => (a.track.item.uuid, a.track.item.layer),
                        crate::board::TrackItem::Via(v) => (v.track.item.uuid, v.track.item.layer),
                    };
                    if uuid == *member {
                        found = Some(layer);
                        break;
                    }
                }
                if let Some(layer) = found {
                    generator.group.item.layer = layer;
                    break;
                }
            }

            // Generators always live at board level.
            self.board.generators.push(generator);
        }
    }

    /// `resolveGroups()` for a standalone footprint.
    pub(crate) fn resolve_groups_footprint(&mut self, fp: &mut Footprint) {
        let mut child_uuids: HashSet<Kiid> = HashSet::new();
        {
            let mut parents = HashMap::new();
            collect_footprint_children(fp, GroupParent::Footprint(0), &mut parents);
            child_uuids.extend(parents.keys().copied());
        }

        let group_infos = std::mem::take(&mut self.group_infos);

        for info in &group_infos {
            child_uuids.insert(info.uuid);
        }

        for info in &group_infos {
            let mut group = crate::pcb_group::PcbGroup {
                name: info.name.clone(),
                ..Default::default()
            };
            group.item.uuid = info.uuid;
            group.design_block_lib_id = info.lib_id.clone();
            if info.locked {
                group.item.is_locked = true;
            }
            group.members = info
                .member_uuids
                .iter()
                .filter(|uuid| child_uuids.contains(uuid))
                .copied()
                .collect();
            fp.groups.push(group);
        }
    }
}

/// `strtol( s, nullptr, 10 )`: longest valid integer prefix; 0 on failure.
pub fn strtol10(s: &str) -> i32 {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return 0;
    }
    // strtol saturates at LONG_MIN/LONG_MAX; the C++ casts to int. Saturate
    // at i64 then truncate like the cast does on LP64.
    s[..i].parse::<i64>().unwrap_or_else(|_| {
        if s.starts_with('-') {
            i64::MIN
        } else {
            i64::MAX
        }
    }) as i32
}

/// `strtol( s, nullptr, 16 )`.
pub fn strtol16(s: &str) -> i64 {
    let s = s.trim_start();
    let mut bytes = s.as_bytes();
    let mut negative = false;
    if !bytes.is_empty() && (bytes[0] == b'-' || bytes[0] == b'+') {
        negative = bytes[0] == b'-';
        bytes = &bytes[1..];
    }
    if bytes.len() >= 2 && bytes[0] == b'0' && (bytes[1] == b'x' || bytes[1] == b'X') {
        bytes = &bytes[2..];
    }
    let mut end = 0;
    while end < bytes.len() && bytes[end].is_ascii_hexdigit() {
        end += 1;
    }
    let mut value: i64 = 0;
    for &b in &bytes[..end] {
        let digit = (b as char).to_digit(16).unwrap_or(0) as i64;
        value = value.saturating_mul(16).saturating_add(digit);
    }
    if negative {
        -value
    } else {
        value
    }
}

/// `ConvertToNewOverbarNotation` (`common/string_utils.cpp:88`): `~...~` →
/// `~{...}`.
pub fn convert_to_new_overbar_notation(old: &str) -> String {
    // Don't get tripped up by the legacy empty-string token.
    if old == "~" {
        return old.to_string();
    }

    let chars: Vec<char> = old.chars().collect();
    let mut new_str = String::with_capacity(old.len());
    let mut in_overbar = false;
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];

        if ch == '~' {
            let lookahead = chars.get(i + 1);

            if lookahead == Some(&'~') {
                if chars.get(i + 2) == Some(&'{') {
                    // Subsequent opening curly brace must not start an overbar.
                    new_str.push_str("~~{}");
                    i += 1;
                    continue;
                }

                // Two subsequent tildes mean a tilde.
                new_str.push('~');
                i += 2;
                continue;
            } else if lookahead == Some(&'{') {
                // Likely already-converted notation: bail out.
                return old.to_string();
            } else {
                if in_overbar {
                    new_str.push('}');
                    in_overbar = false;
                } else {
                    new_str.push_str("~{");
                    in_overbar = true;
                }

                i += 1;
                continue;
            }
        } else if (ch == ' ' || ch == '}' || ch == ')') && in_overbar {
            // Spaces were used to terminate overbar as well.
            new_str.push('}');
            in_overbar = false;
        }

        new_str.push(ch);
        i += 1;
    }

    if in_overbar {
        new_str.push('}');
    }

    new_str
}

/// `EDA_UNIT_UTILS::FetchUnitsFromString` (`common/eda_units.cpp:88`).
pub(crate) fn fetch_units_from_string(text: &str) -> Option<kicad_core::eda_units::EdaUnits> {
    use kicad_core::eda_units::EdaUnits;

    let buf = text.trim();
    let chars: Vec<char> = buf.chars().collect();
    let mut brk_point = 0;

    while brk_point < chars.len() {
        let c = chars[brk_point];
        if !(c.is_ascii_digit() || c == '.' || c == ',' || c == '-' || c == '+') {
            break;
        }
        brk_point += 1;
    }

    let tail: String = chars[brk_point..].iter().collect();
    let tail = tail.trim_start();
    let unit: String = tail.chars().take(2).collect::<String>().to_lowercase();

    if unit == "um" || unit == "\u{00B5}m" || unit == "\u{03BC}m" {
        Some(EdaUnits::Um)
    } else if unit == "mm" {
        Some(EdaUnits::Mm)
    } else if unit == "cm" {
        Some(EdaUnits::Cm)
    } else if unit == "mi" || unit == "th" {
        Some(EdaUnits::Mils)
    } else if unit == "in" || unit == "\"" {
        Some(EdaUnits::Inch)
    } else if unit == "de" || unit == "ra" {
        Some(EdaUnits::Degrees)
    } else if unit == "fs" {
        Some(EdaUnits::Fs)
    } else if unit == "ps" {
        let time_unit: String = tail.chars().take(5).collect::<String>().to_lowercase();
        if time_unit == "ps" {
            Some(EdaUnits::Ps)
        } else if time_unit == "ps/in" {
            Some(EdaUnits::PsPerInch)
        } else if time_unit == "ps/cm" {
            Some(EdaUnits::PsPerCm)
        } else if time_unit == "ps/mm" {
            Some(EdaUnits::PsPerMm)
        } else {
            None
        }
    } else {
        None
    }
}

/// `RotatePoint` + translate, shared by the footprint-relative transforms.
pub(crate) fn rotate_about(pt: &mut Vector2I, center: Vector2I, angle: EdaAngle) {
    kicad_math::trigo::rotate_point_about(pt, center, angle);
}

fn board_drawing_uuid(item: &crate::board::BoardDrawingItem) -> Kiid {
    use crate::board::BoardDrawingItem as D;
    match item {
        D::Shape(s) => s.item.uuid,
        D::Text(t) => t.item.uuid,
        D::Textbox(t) => t.shape.item.uuid,
        D::Table(t) => t.item.uuid,
        D::DimAligned(d) => d.dim.text.item.uuid,
        D::DimOrthogonal(d) => d.aligned.dim.text.item.uuid,
        D::DimRadial(d) => d.dim.text.item.uuid,
        D::DimLeader(d) => d.dim.text.item.uuid,
        D::DimCenter(d) => d.dim.text.item.uuid,
        D::Target(t) => t.item.uuid,
        D::ReferenceImage(i) => i.item.uuid,
        D::Barcode(b) => b.item.uuid,
        D::Point(p) => p.item.uuid,
    }
}

fn footprint_drawing_uuid(item: &crate::footprint::FootprintGraphicItem) -> Kiid {
    use crate::footprint::FootprintGraphicItem as D;
    match item {
        D::Shape(s) => s.item.uuid,
        D::Text(t) => t.item.uuid,
        D::Textbox(t) => t.shape.item.uuid,
        D::Table(t) => t.item.uuid,
        D::DimAligned(d) => d.dim.text.item.uuid,
        D::DimOrthogonal(d) => d.aligned.dim.text.item.uuid,
        D::DimRadial(d) => d.dim.text.item.uuid,
        D::DimLeader(d) => d.dim.text.item.uuid,
        D::DimCenter(d) => d.dim.text.item.uuid,
        D::ReferenceImage(i) => i.item.uuid,
        D::Barcode(b) => b.item.uuid,
        D::Point(p) => p.item.uuid,
    }
}

fn collect_footprint_children(
    fp: &Footprint,
    parent: GroupParent,
    parents: &mut HashMap<Kiid, GroupParent>,
) {
    for field in &fp.fields {
        parents.insert(field.text.item.uuid, parent);
    }
    for pad in &fp.pads {
        parents.insert(pad.item.uuid, parent);
    }
    for zone in &fp.zones {
        parents.insert(zone.item.uuid, parent);
    }
    for drawing in &fp.drawings {
        parents.insert(footprint_drawing_uuid(drawing), parent);
    }
    for group in &fp.groups {
        parents.insert(group.item.uuid, parent);
    }
}

/// Convenience entry point: parse a `.kicad_pcb` byte buffer into a board.
pub fn parse_board_bytes(input: &[u8], source: &str) -> Result<Board, Error> {
    let mut parser = PcbIoKicadSexprParser::new(input, source);
    match parser.parse()? {
        ParsedItem::Board(board) => Ok(*board),
        ParsedItem::Footprint(_) => Err(Error::Parse(ParseError {
            problem: "Expecting 'kicad_pcb'".into(),
            source: source.into(),
            input_line: String::new(),
            line_number: 1,
            byte_index: 1,
        })),
    }
}

/// Convenience entry point: parse a `.kicad_mod` byte buffer into a
/// footprint.
pub fn parse_footprint_bytes(input: &[u8], source: &str) -> Result<Footprint, Error> {
    let mut parser = PcbIoKicadSexprParser::new(input, source);
    match parser.parse()? {
        ParsedItem::Footprint(fp) => Ok(*fp),
        ParsedItem::Board(_) => Err(Error::Parse(ParseError {
            problem: "Expecting 'footprint'".into(),
            source: source.into(),
            input_line: String::new(),
            line_number: 1,
            byte_index: 1,
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overbar_conversion() {
        // common/string_utils.cpp ConvertToNewOverbarNotation semantics
        assert_eq!(convert_to_new_overbar_notation("~"), "~");
        assert_eq!(convert_to_new_overbar_notation("~A~"), "~{A}");
        assert_eq!(convert_to_new_overbar_notation("~A"), "~{A}");
        assert_eq!(convert_to_new_overbar_notation("~A B"), "~{A} B");
        assert_eq!(convert_to_new_overbar_notation("~~"), "~");
        assert_eq!(convert_to_new_overbar_notation("~{A}"), "~{A}");
        // NOTE(kicad parity): the `~~{` sequence appends "~~{}" and then
        // re-examines the second '~', which now sees '{' and bails out
        // returning the *original* string.
        assert_eq!(convert_to_new_overbar_notation("a~~{b"), "a~~{b");
    }

    #[test]
    fn strtol_prefix_semantics() {
        assert_eq!(strtol10("123abc"), 123);
        assert_eq!(strtol10("-5"), -5);
        assert_eq!(strtol10("abc"), 0);
        assert_eq!(strtol10("1.5"), 1);
        assert_eq!(strtol16("5F"), 0x5F);
        assert_eq!(strtol16("0x1f"), 0x1f);
        assert_eq!(strtol16("FFFFFFF7"), 0xFFFFFFF7);
        assert_eq!(strtol16("zz"), 0);
    }

    #[test]
    fn fetch_units() {
        use kicad_core::eda_units::EdaUnits;
        assert_eq!(fetch_units_from_string("1.5 mm"), Some(EdaUnits::Mm));
        assert_eq!(fetch_units_from_string("100 mils"), Some(EdaUnits::Mils));
        assert_eq!(fetch_units_from_string("2 in"), Some(EdaUnits::Inch));
        assert_eq!(fetch_units_from_string("2\""), Some(EdaUnits::Inch));
        assert_eq!(fetch_units_from_string("12.3"), None);
        assert_eq!(fetch_units_from_string("5 ps/mm"), Some(EdaUnits::PsPerMm));
    }
}
