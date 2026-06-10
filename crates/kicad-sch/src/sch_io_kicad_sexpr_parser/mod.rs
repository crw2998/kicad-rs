//! Port of `SCH_IO_KICAD_SEXPR_PARSER`
//! (`eeschema/sch_io/kicad_sexpr/sch_io_kicad_sexpr_parser.cpp/.h`) — the
//! `.kicad_sch` / `.kicad_sym` s-expression parser.
//!
//! Split across submodules to keep the files reviewable; all submodules add
//! `impl` blocks to [`SchIoKicadSexprParser`].
//!
//! Deliberate deviations from the C++ (see COVERAGE.md):
//! - no append-to-existing-schematic mode (`m_appending` is always false)
//!   and no copyable-only (clipboard-paste) mode;
//! - no progress reporter (`checkpoint()` is a no-op);
//! - computed caches that have no model storage are skipped (bezier
//!   flattening via `RebuildBezierToSegmentsPointsList`, font resolution via
//!   `ResolveFont`, image decoding — the model stores the decoded image
//!   bytes verbatim).

mod lib_symbol;
mod schematic;
mod schematic_items;
pub mod string_utils;

use std::collections::HashSet;

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_core::kiid::Kiid;
use kicad_core::kiround;
use kicad_eda::eda_shape::FillT;
use kicad_eda::stroke_params::{LineStyle, StrokeParams};
use kicad_eda::{
    Color4d, EdaText, GrTextHAlign, GrTextVAlign, LibId, PageInfo, TitleBlock,
    COLOR4D_UNSPECIFIED,
};
use kicad_math::eda_angle::EdaAngle;
use kicad_math::vector2d::Vector2I;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::{DsnLexer, Token};

use crate::sch_line::DEFAULT_LINE_WIDTH_MILS;
use crate::schematic_keywords::SchematicKeyword;

use string_utils::{convert_to_new_overbar_notation, validate_hyperlink};

pub(crate) type Tok = Token<SchematicKeyword>;
pub(crate) type K = SchematicKeyword;

#[inline]
pub(crate) fn kw(k: SchematicKeyword) -> Tok {
    Token::Keyword(k)
}

/// `FILL_PARAMS` (`sch_io_kicad_sexpr_parser.h:69`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct FillParams {
    pub fill_type: FillT,
    pub color: Color4d,
}

/// `SCH_IO_KICAD_SEXPR_PARSER::GROUP_INFO` (`sch_io_kicad_sexpr_parser.h:158`).
#[derive(Debug, Default)]
pub(crate) struct GroupInfo {
    pub name: String,
    pub uuid: Kiid,
    pub lib_id: LibId,
    pub member_uuids: Vec<Kiid>,
    pub locked: bool,
}

/// `strtol( s, nullptr, 10 )` semantics: longest integer prefix, 0 if none.
pub(crate) fn strtol10(s: &str) -> i32 {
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
    // strtol saturates; the C++ casts to int (truncating on LP64).
    s[..i].parse::<i64>().unwrap_or_else(|_| {
        if s.starts_with('-') {
            i64::MIN
        } else {
            i64::MAX
        }
    }) as i32
}

/// `wxBase64Decode`-alike: standard alphabet, whitespace tolerated, `None`
/// on any other invalid character (mirrors
/// `kicad-pcb::pcb_io_kicad_sexpr_parser::base64_decode`).
pub(crate) fn base64_decode(data: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits = 0;
    let mut pad = 0;

    for &b in data.as_bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            pad += 1;
            continue;
        }
        if pad > 0 {
            return None; // data after padding
        }
        let v = val(b)?;
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }

    Some(out)
}

/// The default stroke every shape parser starts from:
/// `STROKE_PARAMS( schIUScale.MilsToIU( DEFAULT_LINE_WIDTH_MILS ), LINE_STYLE::DEFAULT )`.
pub(crate) fn default_stroke() -> StrokeParams {
    StrokeParams::new(
        SCH_IU_SCALE.mils_to_iu(DEFAULT_LINE_WIDTH_MILS),
        LineStyle::Default,
        COLOR4D_UNSPECIFIED,
    )
}

/// Port of `SCH_IO_KICAD_SEXPR_PARSER`.
pub struct SchIoKicadSexprParser<'a> {
    pub(crate) lexer: DsnLexer<'a, SchematicKeyword>,
    /// `m_requiredVersion`.
    pub(crate) required_version: i32,
    /// `m_generatorVersion`.
    pub(crate) generator_version: String,
    /// `m_unit` — the current unit being parsed.
    pub(crate) unit: i32,
    /// `m_bodyStyle` — the current body style being parsed.
    pub(crate) body_style: i32,
    /// `m_symbolName` — the current symbol name.
    pub(crate) symbol_name: String,
    /// `m_appending` — always false (append mode is not ported).
    pub(crate) appending: bool,
    /// `m_uuids`.
    pub(crate) uuids: HashSet<Kiid>,
    /// `m_rootUuid` — the UUID of the root schematic.
    pub(crate) root_uuid: Kiid,
    /// `m_parseWarnings`.
    pub(crate) parse_warnings: Vec<String>,
    /// `m_groupInfos`.
    pub(crate) group_infos: Vec<GroupInfo>,
}

impl<'a> SchIoKicadSexprParser<'a> {
    /// Constructor (`sch_io_kicad_sexpr_parser.cpp:77`).
    pub fn new(input: &'a [u8], source: impl Into<String>) -> Self {
        SchIoKicadSexprParser {
            lexer: DsnLexer::with_keywords(input, source),
            required_version: 0,
            generator_version: String::new(),
            unit: 1,
            body_style: 1,
            symbol_name: String::new(),
            appending: false,
            uuids: HashSet::new(),
            root_uuid: Kiid::nil(),
            parse_warnings: Vec::new(),
            group_infos: Vec::new(),
        }
    }

    /// `GetParsedRequiredVersion()`.
    pub fn parsed_required_version(&self) -> i32 {
        self.required_version
    }

    /// `GetParseWarnings()`.
    pub fn parse_warnings(&self) -> &[String] {
        &self.parse_warnings
    }

    // ----- token plumbing --------------------------------------------------

    #[inline]
    pub(crate) fn next_tok(&mut self) -> Result<Tok, Error> {
        self.lexer.next_tok()
    }

    #[inline]
    pub(crate) fn cur_tok(&self) -> Tok {
        self.lexer.cur_tok()
    }

    /// `CurText()` / `CurStr()`.
    #[inline]
    pub(crate) fn cur_text(&self) -> &str {
        self.lexer.curr_text()
    }

    /// `FromUTF8()` — named after the C++ `DSNLEXER::FromUTF8()` accessor,
    /// which also takes only `this`.
    #[inline]
    #[allow(clippy::wrong_self_convention)]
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

    /// The `THROW_PARSE_ERROR( …, CurSource(), CurLine(), CurLineNumber(),
    /// CurOffset() )` macro analogue.
    pub(crate) fn parse_error(&self, problem: impl Into<String>) -> Error {
        self.lexer.parse_error(problem)
    }

    /// `THROW_IO_ERROR` analogue.
    pub(crate) fn io_error(&self, problem: impl Into<String>) -> Error {
        Error::Io(problem.into())
    }

    pub(crate) fn expecting(&self, what: &str) -> Error {
        self.lexer.expecting(what)
    }

    pub(crate) fn expecting_tok(&self, tok: Tok) -> Error {
        self.lexer.expecting_tok(tok)
    }

    pub(crate) fn unexpected_tok(&self, tok: Tok) -> Error {
        self.lexer.unexpected_tok(tok)
    }

    pub(crate) fn unexpected(&self, what: &str) -> Error {
        self.lexer.unexpected(what)
    }

    // ----- scalar parsers --------------------------------------------------

    /// `parseKIID()` (`sch_io_kicad_sexpr_parser.cpp:117`): duplicate UUIDs
    /// are incremented until unique.
    pub(crate) fn parse_kiid(&mut self) -> Kiid {
        let mut id = Kiid::from_string(self.cur_text());

        while self.uuids.contains(&id) {
            id.increment();
        }

        self.uuids.insert(id);
        id
    }

    /// `parseBool()` (`sch_io_kicad_sexpr_parser.cpp:130`).
    pub(crate) fn parse_bool(&mut self) -> Result<bool, Error> {
        match self.next_tok()? {
            Token::Keyword(K::Yes) => Ok(true),
            Token::Keyword(K::No) => Ok(false),
            _ => Err(self.expecting("yes or no")),
        }
    }

    /// `parseMaybeAbsentBool( bool )` (`sch_io_kicad_sexpr_parser.cpp:148`):
    /// handles `hide`, `(hide)` and `(hide yes)` forms.
    pub(crate) fn parse_maybe_absent_bool(&mut self, default_value: bool) -> Result<bool, Error> {
        let mut ret = default_value;

        if self.lexer.prev_tok() == Token::Left {
            let token = self.next_tok()?;

            // "hide)"
            if token == Token::Right {
                return Ok(default_value);
            }

            match token {
                Token::Keyword(K::Yes) => ret = true,
                Token::Keyword(K::No) => ret = false,
                _ => return Err(self.expecting("yes or no")),
            }

            self.need_right()?;
        }

        Ok(ret)
    }

    /// `parseInt()` over the current token.
    pub(crate) fn parse_int_cur(&self) -> i32 {
        strtol10(self.cur_text())
    }

    /// `parseInt( const char* aExpected )`.
    pub(crate) fn parse_int(&mut self, expected: &str) -> Result<i32, Error> {
        self.lexer.need_number(expected)?;
        Ok(self.parse_int_cur())
    }

    /// `parseDouble()` over the current token.
    pub(crate) fn parse_double_cur(&self) -> Result<f64, Error> {
        self.lexer.parse_double()
    }

    /// `parseDouble( const char* aExpected )`.
    pub(crate) fn parse_double(&mut self, expected: &str) -> Result<f64, Error> {
        self.lexer.need_number(expected)?;
        self.lexer.parse_double()
    }

    /// `parseInternalUnits()` (`sch_io_kicad_sexpr_parser.cpp:695`): mm →
    /// IU clamped to ±`INT_MAX * 0.7071`.
    pub(crate) fn parse_internal_units_cur(&self) -> Result<i32, Error> {
        let retval = self.parse_double_cur()? * SCH_IU_SCALE.iu_per_mm;
        // NOTE(kicad parity): the C++ uses the literal 0.7071 (not
        // 1/sqrt(2)); keep the exact same constant.
        #[allow(clippy::approx_constant)]
        let int_limit = i32::MAX as f64 * 0.7071;
        Ok(kiround(retval.clamp(-int_limit, int_limit)))
    }

    /// `parseInternalUnits( const char* aExpected )`.
    pub(crate) fn parse_internal_units(&mut self, expected: &str) -> Result<i32, Error> {
        let retval = self.parse_double(expected)? * SCH_IU_SCALE.iu_per_mm;
        // NOTE(kicad parity): literal 0.7071, as in the C++.
        #[allow(clippy::approx_constant)]
        let int_limit = i32::MAX as f64 * 0.7071;
        Ok(kiround(retval.clamp(-int_limit, int_limit)))
    }

    /// `parseXY( bool aInvertY )` (`sch_io_kicad_sexpr_parser.h:201`).
    pub(crate) fn parse_xy(&mut self, invert_y: bool) -> Result<Vector2I, Error> {
        let x = self.parse_internal_units("X coordinate")?;
        let y = if invert_y {
            -self.parse_internal_units("Y coordinate")?
        } else {
            self.parse_internal_units("Y coordinate")?
        };

        Ok(Vector2I::new(x, y))
    }

    /// `parseMargins(...)` (`sch_io_kicad_sexpr_parser.h:237`):
    /// left/top/right/bottom.
    pub(crate) fn parse_margins(&mut self) -> Result<(i32, i32, i32, i32), Error> {
        let left = self.parse_internal_units("left margin")?;
        let top = self.parse_internal_units("top margin")?;
        let right = self.parse_internal_units("right margin")?;
        let bottom = self.parse_internal_units("bottom margin")?;
        Ok((left, top, right, bottom))
    }

    /// An RGBA color list: `R G B A` (used by fill, junction, net chain…).
    pub(crate) fn parse_rgba(&mut self) -> Result<Color4d, Error> {
        let r = self.parse_int("red")? as f64 / 255.0;
        let g = self.parse_int("green")? as f64 / 255.0;
        let b = self.parse_int("blue")? as f64 / 255.0;
        let a = self.parse_double("alpha")?.clamp(0.0, 1.0);
        Ok(Color4d::new(r, g, b, a))
    }

    // ----- compound parsers ------------------------------------------------

    /// `parseHeader( TSCHEMATIC_T::T, int )`
    /// (`sch_io_kicad_sexpr_parser.cpp:925`).
    pub(crate) fn parse_header(&mut self, header: K, file_version: i32) -> Result<(), Error> {
        if self.cur_tok() != kw(header) {
            return Err(self.parse_error(format!(
                "Cannot parse '{}' as a header.",
                self.cur_tok().text()
            )));
        }

        self.need_left()?;

        let tok = self.next_tok()?;

        if tok == kw(K::Version) {
            self.required_version = self.parse_int("version")?;
            self.need_right()?;
        } else {
            self.required_version = file_version;
        }

        Ok(())
    }

    /// `parseStroke( STROKE_PARAMS& )` (`sch_io_kicad_sexpr_parser.cpp:718`).
    pub(crate) fn parse_stroke(&mut self, stroke: &mut StrokeParams) -> Result<(), Error> {
        crate::stroke_params_parser::parse_stroke(&mut self.lexer, stroke, SCH_IU_SCALE.iu_per_mm)
    }

    /// `parseFill( FILL_PARAMS& )` (`sch_io_kicad_sexpr_parser.cpp:728`).
    pub(crate) fn parse_fill(&mut self) -> Result<FillParams, Error> {
        if self.cur_tok() != kw(K::Fill) {
            return Err(self.parse_error(format!(
                "Cannot parse {} as a fill.",
                self.cur_tok().text()
            )));
        }

        let mut fill = FillParams {
            fill_type: FillT::NoFill,
            color: COLOR4D_UNSPECIFIED,
        };

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Type) => {
                    match self.next_tok()? {
                        Token::Keyword(K::None) => fill.fill_type = FillT::NoFill,
                        Token::Keyword(K::Outline) => fill.fill_type = FillT::FilledShape,
                        Token::Keyword(K::Background) => {
                            fill.fill_type = FillT::FilledWithBgBodycolor
                        }
                        Token::Keyword(K::Color) => fill.fill_type = FillT::FilledWithColor,
                        Token::Keyword(K::Hatch) => fill.fill_type = FillT::Hatch,
                        Token::Keyword(K::ReverseHatch) => fill.fill_type = FillT::ReverseHatch,
                        Token::Keyword(K::CrossHatch) => fill.fill_type = FillT::CrossHatch,
                        _ => {
                            return Err(self.expecting(
                                "none, outline, hatch, reverse_hatch, cross_hatch, color or \
                                 background",
                            ))
                        }
                    }
                    self.need_right()?;
                }
                Token::Keyword(K::Color) => {
                    fill.color = self.parse_rgba()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("type or color")),
            }
        }

        Ok(fill)
    }

    /// `parseEDA_TEXT( EDA_TEXT*, bool aConvertOverbarSyntax, bool
    /// aEnforceMinTextSize )` (`sch_io_kicad_sexpr_parser.cpp:787`).
    pub(crate) fn parse_eda_text(
        &mut self,
        text: &mut EdaText,
        convert_overbar_syntax: bool,
        enforce_min_text_size: bool,
    ) -> Result<(), Error> {
        if self.cur_tok() != kw(K::Effects) && self.cur_tok() != kw(K::Href) {
            return Err(self.parse_error(format!(
                "Cannot parse {} as an EDA_TEXT.",
                self.cur_tok().text()
            )));
        }

        // In version 20210606 the notation for overbars was changed from
        // `~...~` to `~{...}`; convert the old syntax to the new one.
        if convert_overbar_syntax && self.required_version < 20210606 {
            text.text = convert_to_new_overbar_notation(&text.text);
        }

        // Various text objects all have their own defaults, but the file
        // format default is {center,center} so set that before parsing.
        text.attrs.halign = GrTextHAlign::Center;
        text.attrs.valign = GrTextVAlign::Center;

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Font) => loop {
                    let mut token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token == Token::Left {
                        token = self.next_tok()?;
                    }

                    match token {
                        Token::Keyword(K::Face) => {
                            self.need_symbol()?;
                            // SetUnresolvedFontName; ResolveFont is a
                            // rendering concern (kicad-font has no loader
                            // here), so the name is kept as-is.
                            text.attrs.font_name = self.from_utf8();
                            self.need_right()?;
                        }
                        Token::Keyword(K::Size) => {
                            let height = self.parse_internal_units("text height")?;
                            let width = self.parse_internal_units("text width")?;
                            set_text_size(
                                text,
                                Vector2I::new(width, height),
                                enforce_min_text_size,
                            );
                            self.need_right()?;
                        }
                        Token::Keyword(K::Thickness) => {
                            text.attrs.stroke_width =
                                self.parse_internal_units("text thickness")?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Bold) => {
                            let bold = self.parse_maybe_absent_bool(true)?;
                            text.set_bold_flag(bold);
                        }
                        Token::Keyword(K::Italic) => {
                            let italic = self.parse_maybe_absent_bool(true)?;
                            text.attrs.italic = italic;
                        }
                        Token::Keyword(K::Color) => {
                            text.color = self.parse_rgba()?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::LineSpacing) => {
                            text.attrs.line_spacing = self.parse_double("line spacing")?;
                            self.need_right()?;
                        }
                        _ => {
                            return Err(self.expecting(
                                "face, size, thickness, line_spacing, bold, or italic",
                            ))
                        }
                    }
                },
                Token::Keyword(K::Justify) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    match token {
                        Token::Keyword(K::Left) => text.attrs.halign = GrTextHAlign::Left,
                        Token::Keyword(K::Right) => text.attrs.halign = GrTextHAlign::Right,
                        Token::Keyword(K::Top) => text.attrs.valign = GrTextVAlign::Top,
                        Token::Keyword(K::Bottom) => text.attrs.valign = GrTextVAlign::Bottom,
                        // Do not set mirror property for schematic text
                        // elements.
                        Token::Keyword(K::Mirror) => {}
                        _ => return Err(self.expecting("left, right, top, bottom, or mirror")),
                    }
                },
                Token::Keyword(K::Href) => {
                    self.need_symbol()?;
                    let hyperlink = self.from_utf8();

                    if !validate_hyperlink(&hyperlink) {
                        return Err(
                            self.parse_error(format!("Invalid hyperlink url '{hyperlink}'"))
                        );
                    } else {
                        text.hyperlink = hyperlink;
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::Hide) => {
                    let hide = self.parse_maybe_absent_bool(true)?;
                    text.visible = !hide;
                }
                _ => return Err(self.expecting("font, justify, hide or href")),
            }
        }

        Ok(())
    }

    /// `parsePAGE_INFO( PAGE_INFO& )` (`sch_io_kicad_sexpr_parser.cpp:2190`).
    pub(crate) fn parse_page_info(&mut self, page_info: &mut PageInfo) -> Result<(), Error> {
        if !((self.cur_tok() == kw(K::Page) && self.required_version <= 20200506)
            || self.cur_tok() == kw(K::Paper))
        {
            return Err(self.parse_error(format!(
                "Cannot parse {} as a PAGE_INFO.",
                self.cur_tok().text()
            )));
        }

        self.need_symbol()?;

        let page_type = self.from_utf8();

        if !page_info.set_type_by_name(&page_type, false) {
            return Err(self.parse_error("Invalid page type"));
        }

        if page_info.get_type() == kicad_eda::PageSizeType::User {
            // MIN_PAGE_SIZE_MM / MAX_PAGE_SIZE_EESCHEMA_MM (page_info.h:39).
            const MIN_PAGE_SIZE_MM: f64 = 25.4;
            const MAX_PAGE_SIZE_EESCHEMA_MM: f64 = 120000.0 * 0.0254;

            let width = self
                .parse_double("width")?
                .clamp(MIN_PAGE_SIZE_MM, MAX_PAGE_SIZE_EESCHEMA_MM);
            let height = self
                .parse_double("height")?
                .clamp(MIN_PAGE_SIZE_MM, MAX_PAGE_SIZE_EESCHEMA_MM);

            // SetWidthMM / SetHeightMM.
            page_info.set_width_mils(width * 1000.0 / 25.4);
            page_info.set_height_mils(height * 1000.0 / 25.4);
        }

        let token = self.next_tok()?;

        if token == kw(K::Portrait) {
            page_info.set_portrait(true);
            self.need_right()?;
        } else if token != Token::Right {
            return Err(self.expecting("portrait"));
        }

        Ok(())
    }

    /// `parseTITLE_BLOCK( TITLE_BLOCK& )`
    /// (`sch_io_kicad_sexpr_parser.cpp:2242`).
    pub(crate) fn parse_title_block(&mut self, tb: &mut TitleBlock) -> Result<(), Error> {
        if self.cur_tok() != kw(K::TitleBlock) {
            return Err(self.parse_error(format!(
                "Cannot parse {} as a TITLE_BLOCK.",
                self.cur_tok().text()
            )));
        }

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Title) => {
                    self.next_tok()?;
                    tb.title = self.from_utf8();
                }
                Token::Keyword(K::Date) => {
                    self.next_tok()?;
                    tb.date = self.from_utf8();
                }
                Token::Keyword(K::Rev) => {
                    self.next_tok()?;
                    tb.revision = self.from_utf8();
                }
                Token::Keyword(K::Company) => {
                    self.next_tok()?;
                    tb.company = self.from_utf8();
                }
                Token::Keyword(K::Comment) => {
                    let comment_number = self.parse_int("comment")?;

                    if !(1..=9).contains(&comment_number) {
                        return Err(self.parse_error("Invalid title block comment number"));
                    }

                    self.next_tok()?;
                    tb.set_comment((comment_number - 1) as usize, self.from_utf8());
                }
                _ => return Err(self.expecting("title, date, rev, company, or comment")),
            }

            self.need_right()?;
        }

        Ok(())
    }

    /// `skipToBlockEnd( int aDepth )` (`sch_io_kicad_sexpr_parser.cpp:5712`).
    pub(crate) fn skip_to_block_end(&mut self, mut depth: i32) -> Result<(), Error> {
        while depth > 0 {
            let token = self.next_tok()?;

            match token {
                Token::Eof => break,
                Token::Left => depth += 1,
                Token::Right => depth -= 1,
                _ => {}
            }
        }

        Ok(())
    }

    /// The `FUTURE_FORMAT_ERROR` check shared by `ParseLib` /
    /// `ParseSchematic` (`checkVersion` lambdas).
    pub(crate) fn check_version(&self, max_version: i32) -> Result<(), Error> {
        if self.required_version > max_version {
            return Err(self.io_error(format!(
                "KiCad was unable to open this file because it was created with a more recent \
                 version than the one you are running.\n\n\
                 Date of KiCad version required (or newer): {}\n\n\
                 Full version string: {}",
                self.required_version, self.generator_version
            )));
        }

        Ok(())
    }
}

/// `EDA_TEXT::SetTextSize( VECTOR2I, bool aEnforceMinTextSize )`
/// (`common/eda_text.cpp:536`): clamps to `TEXT_MIN_SIZE_MM` /
/// `TEXT_MAX_SIZE_MM` when enforcing (the schematic IU scale is not
/// unityScale, so enforcement applies as passed).
pub(crate) fn set_text_size(text: &mut EdaText, mut new_size: Vector2I, enforce_min: bool) {
    if enforce_min {
        // TEXT_MIN_SIZE_MM = 0.001, TEXT_MAX_SIZE_MM = 250.0 (eda_text.h:60).
        let min = SCH_IU_SCALE.mm_to_iu(0.001);
        let max = SCH_IU_SCALE.mm_to_iu(250.0);

        new_size = Vector2I::new(new_size.x.clamp(min, max), new_size.y.clamp(min, max));
    }

    text.attrs.size = new_size;
}

/// `EDA_ANGLE` helper: angle in degrees.
pub(crate) fn degrees(value: f64) -> EdaAngle {
    EdaAngle::from_degrees(value)
}
