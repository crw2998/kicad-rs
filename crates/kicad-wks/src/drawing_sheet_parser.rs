//! Port of `common/drawing_sheet/drawing_sheet_parser.cpp`
//! (`DRAWING_SHEET_PARSER`, built on the `DRAWING_SHEET_LEXER` /
//! [`kicad_sexpr::DsnLexer`]).

use base64::Engine as _;
use kicad_eda::{GrTextHAlign, GrTextVAlign};
use kicad_math::{EdaAngle, Vector2D};
use kicad_settings::string_utils::convert_to_new_overbar_notation;
use kicad_sexpr::{DsnLexer, Token};

use crate::ds_data_item::{
    CornerAnchor, DsBitmapProps, DsDataItem, DsItemKind, DsPolyProps, PageOption, PointCoord,
};
use crate::ds_data_model::DsDataModel;
use crate::ds_file_versions::SEXPR_WORKSHEET_FILE_VERSION;
use crate::keywords::DsKeyword as K;
use crate::WksError;

type Tok = Token<K>;

/// `convertLegacyVariableRefs()`: rewrite the legacy `%X` format symbols
/// (`%K`, `%Z`, `%Y`, `%D`, `%R`, `%S`, `%N`, `%L`, `%Cx`, `%F`, `%P`,
/// `%T`, `%%`) into `${...}` text variables.
pub fn convert_legacy_variable_refs(text_base: &str) -> String {
    let chars: Vec<char> = text_base.chars().collect();
    let mut msg = String::with_capacity(text_base.len());
    let mut ii = 0;

    while ii < chars.len() {
        if chars[ii] != '%' {
            msg.push(chars[ii]);
            ii += 1;
            continue;
        }

        ii += 1;

        if ii >= chars.len() {
            break;
        }

        let format = chars[ii];

        match format {
            '%' => msg.push('%'),
            'D' => msg.push_str("${ISSUE_DATE}"),
            'R' => msg.push_str("${REVISION}"),
            'K' => msg.push_str("${KICAD_VERSION}"),
            'Z' => msg.push_str("${PAPER}"),
            'S' => msg.push_str("${#}"),
            'N' => msg.push_str("${##}"),
            'F' => msg.push_str("${FILENAME}"),
            'L' => msg.push_str("${LAYER}"),
            'P' => msg.push_str("${SHEETPATH}"),
            'Y' => msg.push_str("${COMPANY}"),
            'T' => msg.push_str("${TITLE}"),
            'C' => {
                // NOTE(kicad parity): the C++ reads aTextbase[++ii] without
                // a bounds check; a trailing "%C" reads one past the end.
                // We treat the missing digit as "no match".
                ii += 1;
                let format = chars.get(ii).copied().unwrap_or('\0');

                match format {
                    '0' => msg.push_str("${COMMENT1}"),
                    '1' => msg.push_str("${COMMENT2}"),
                    '2' => msg.push_str("${COMMENT3}"),
                    '3' => msg.push_str("${COMMENT4}"),
                    '4' => msg.push_str("${COMMENT5}"),
                    '5' => msg.push_str("${COMMENT6}"),
                    '6' => msg.push_str("${COMMENT7}"),
                    '7' => msg.push_str("${COMMENT8}"),
                    '8' => msg.push_str("${COMMENT9}"),
                    _ => {}
                }
            }
            _ => {}
        }

        ii += 1;
    }

    msg
}

/// `atoi()` semantics used by `DRAWING_SHEET_PARSER::parseInt`: leading
/// whitespace, optional sign, digits until the first non-digit; saturates
/// instead of the C UB on overflow.
fn atoi(s: &str) -> i32 {
    let b = s.as_bytes();
    let mut i = 0;

    while i < b.len() && (b[i] as char).is_ascii_whitespace() {
        i += 1;
    }

    let mut neg = false;

    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }

    let mut val: i64 = 0;

    while i < b.len() && b[i].is_ascii_digit() {
        val = val.saturating_mul(10).saturating_add((b[i] - b'0') as i64);
        i += 1;
    }

    if neg {
        val = -val;
    }

    val.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// `DRAWING_SHEET_PARSER`: holds data and functions pertinent to parsing a
/// S-expression file for a [`DsDataModel`].
pub struct DrawingSheetParser<'a> {
    lexer: DsnLexer<'a, K>,
    required_version: i32,
    generator_version: String,
}

impl<'a> DrawingSheetParser<'a> {
    pub fn new(input: &'a [u8], source: impl Into<String>) -> Self {
        Self {
            lexer: DsnLexer::with_keywords(input, source),
            required_version: 0,
            generator_version: String::new(),
        }
    }

    fn next_tok(&mut self) -> Result<Tok, WksError> {
        Ok(self.lexer.next_tok()?)
    }

    /// `Unexpected( CurText() )`.
    fn unexpected(&self) -> WksError {
        WksError::Sexpr(self.lexer.unexpected(self.lexer.curr_text()))
    }

    /// `FromUTF8()`.
    #[allow(clippy::wrong_self_convention)] // mirrors the C++ method name
    fn from_utf8(&self) -> String {
        self.lexer.curr_text().to_string()
    }

    /// `parseInt()`.
    fn parse_int(&mut self) -> Result<i32, WksError> {
        let token = self.next_tok()?;

        if token != Token::Number {
            return Err(WksError::Sexpr(self.lexer.expecting_tok(Tok::Number)));
        }

        Ok(atoi(self.lexer.curr_text()))
    }

    /// `parseInt( int aMin, int aMax )`.
    fn parse_int_clamped(&mut self, min: i32, max: i32) -> Result<i32, WksError> {
        Ok(self.parse_int()?.clamp(min, max))
    }

    /// `parseDouble()`.
    fn parse_double(&mut self) -> Result<f64, WksError> {
        let token = self.next_tok()?;

        if token != Token::Number {
            return Err(WksError::Sexpr(self.lexer.expecting_tok(Tok::Number)));
        }

        Ok(self.lexer.parse_double()?)
    }

    /// `Parse( DS_DATA_MODEL* )`.
    pub fn parse(&mut self, layout: &mut DsDataModel) -> Result<(), WksError> {
        self.lexer.need_left()?;
        let token = self.next_tok()?;

        self.parse_header(token)?;
        layout.file_format_version_at_load = self.required_version;

        loop {
            let mut token = self.next_tok()?;

            if matches!(token, Token::Right | Token::Eof) {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Generator) => {
                    // (generator "genname"); we don't care about it at the moment.
                    self.lexer.need_symbol()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::GeneratorVersion) => {
                    self.next_tok()?;
                    self.generator_version = self.from_utf8();
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Setup) => {
                    // Defines default values for graphic items.  Check the
                    // version here, because the generator and
                    // generator_version (if available) will have been parsed
                    // by now given the order the formatter writes them in.
                    self.check_version()?;
                    self.parse_setup(layout)?;
                }

                Token::Keyword(K::Line) => {
                    let mut item = DsDataItem::new(DsItemKind::Segment);
                    self.parse_graphic(&mut item)?;
                    layout.append(item);
                }

                Token::Keyword(K::Rect) => {
                    let mut item = DsDataItem::new(DsItemKind::Rect);
                    self.parse_graphic(&mut item)?;
                    layout.append(item);
                }

                Token::Keyword(K::Polygon) => {
                    let mut item = DsDataItem::new_polygons();
                    self.parse_polygon(&mut item)?;
                    layout.append(item);
                }

                Token::Keyword(K::Bitmap) => {
                    let mut item = DsDataItem::new_bitmap();
                    self.parse_bitmap(&mut item)?;

                    // Drop invalid bitmaps (no image data read).
                    let has_image = matches!(
                        &item.kind,
                        DsItemKind::Bitmap(DsBitmapProps {
                            image_data: Some(_),
                            ..
                        })
                    );

                    if has_image {
                        layout.append(item);
                    }
                }

                Token::Keyword(K::Tbtext) => {
                    self.lexer.need_symbol_or_number()?;
                    let mut item =
                        DsDataItem::new_text(convert_legacy_variable_refs(self.lexer.curr_text()));
                    self.parse_text(&mut item)?;
                    layout.append(item);
                }

                _ => return Err(self.unexpected()),
            }
        }

        Ok(())
    }

    /// `checkVersion` lambda in `Parse()`: throws `FUTURE_FORMAT_ERROR` if
    /// the file version is newer than this code supports.
    fn check_version(&self) -> Result<(), WksError> {
        if self.required_version > SEXPR_WORKSHEET_FILE_VERSION {
            return Err(WksError::FutureFormat {
                required_version: self.required_version.to_string(),
                generator_version: self.generator_version.clone(),
            });
        }

        Ok(())
    }

    /// `parseHeader()`: parse the data at the very beginning of the file,
    /// like version and the application used to create this file.
    ///
    /// The older files had no versioning and their first token after the
    /// initial left parenthesis was a `page_layout` or `drawing_sheet`
    /// token.  The newer files have versions and have a `kicad_wks` token
    /// instead.
    fn parse_header(&mut self, header_type: Tok) -> Result<(), WksError> {
        if matches!(
            header_type,
            Token::Keyword(K::KicadWks) | Token::Keyword(K::DrawingSheet)
        ) {
            self.lexer.need_left()?;

            let tok = self.next_tok()?;

            if tok == Token::Keyword(K::Version) {
                self.required_version = self.parse_int()?;
                self.lexer.need_right()?;
            } else {
                return Err(WksError::Sexpr(
                    self.lexer.expecting_tok(Token::Keyword(K::Version)),
                ));
            }
        } else {
            // We assign version 0 to files that were created before there
            // was any versioning of worksheets.
            self.required_version = 0;
        }

        Ok(())
    }

    /// `parseSetup()`.
    fn parse_setup(&mut self, layout: &mut DsDataModel) -> Result<(), WksError> {
        loop {
            let token = self.next_tok()?;

            if matches!(token, Token::Right | Token::Eof) {
                break;
            }

            match token {
                Token::Left => {}

                Token::Keyword(K::Linewidth) => {
                    layout.default_line_width = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Textsize) => {
                    layout.default_text_size.x = self.parse_double()?;
                    layout.default_text_size.y = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Textlinewidth) => {
                    layout.default_text_thickness = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::LeftMargin) => {
                    layout.left_margin = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::RightMargin) => {
                    layout.right_margin = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::TopMargin) => {
                    layout.top_margin = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::BottomMargin) => {
                    layout.bottom_margin = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                _ => return Err(self.unexpected()),
            }
        }

        // The file is well-formed.  If it has no further items, then that's
        // the way the user wants it.
        layout.allow_void_list = true;

        Ok(())
    }

    /// `parsePolygon()`.
    fn parse_polygon(&mut self, item: &mut DsDataItem) -> Result<(), WksError> {
        let mut poly = DsPolyProps::default();

        loop {
            let mut token = self.next_tok()?;

            if matches!(token, Token::Right | Token::Eof) {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Comment) => {
                    self.lexer.need_symbol_or_number()?;
                    item.info = self.from_utf8();
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Pos) => {
                    item.pos = self.parse_coordinate()?;
                }

                Token::Keyword(K::Name) => {
                    self.lexer.need_symbol_or_number()?;
                    item.name = self.from_utf8();
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Option) => {
                    self.read_option(item)?;
                }

                Token::Keyword(K::Pts) => {
                    self.parse_poly_outline(&mut poly)?;
                    poly.close_contour();
                }

                Token::Keyword(K::Rotate) => {
                    poly.orient = EdaAngle::from_degrees(self.parse_double()?);
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Repeat) => {
                    item.repeat_count = self.parse_int_clamped(1, 100)?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Incrx) => {
                    item.increment_vector.x = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Incry) => {
                    item.increment_vector.y = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Linewidth) => {
                    item.line_width = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                _ => return Err(self.unexpected()),
            }
        }

        poly.set_bounding_box();
        item.kind = DsItemKind::Polygons(poly);

        Ok(())
    }

    /// `parsePolyOutline()`.
    fn parse_poly_outline(&mut self, poly: &mut DsPolyProps) -> Result<(), WksError> {
        loop {
            let mut token = self.next_tok()?;

            if matches!(token, Token::Right | Token::Eof) {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Xy) => {
                    let x = self.parse_double()?;
                    let y = self.parse_double()?;
                    poly.append_corner(Vector2D::new(x, y));
                    self.lexer.need_right()?;
                }

                _ => return Err(self.unexpected()),
            }
        }

        Ok(())
    }

    /// `parseBitmap()`.
    fn parse_bitmap(&mut self, item: &mut DsDataItem) -> Result<(), WksError> {
        let mut bitmap = DsBitmapProps::default();

        loop {
            let mut token = self.next_tok()?;

            if matches!(token, Token::Right | Token::Eof) {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Name) => {
                    self.lexer.need_symbol_or_number()?;
                    item.name = self.from_utf8();
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Pos) => {
                    item.pos = self.parse_coordinate()?;
                }

                Token::Keyword(K::Repeat) => {
                    item.repeat_count = self.parse_int_clamped(1, 100)?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Incrx) => {
                    item.increment_vector.x = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Incry) => {
                    item.increment_vector.y = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Linewidth) => {
                    item.line_width = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Scale) => {
                    bitmap.scale = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Comment) => {
                    self.lexer.need_symbol_or_number()?;
                    item.info = self.from_utf8();
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Data) => {
                    let mut token = self.next_tok()?;
                    let mut data = String::new();

                    while token != Token::Right {
                        if !token.is_symbol() {
                            return Err(WksError::Sexpr(
                                self.lexer.expecting("base64 image data"),
                            ));
                        }

                        data += self.lexer.curr_text();
                        token = self.next_tok()?;
                    }

                    // wxBase64Decode + BITMAP_BASE::ReadImageFile: a decode
                    // failure or empty image data raises
                    // "Failed to read image data."  (We cannot run the
                    // wxImage decoders; any non-empty payload is accepted.)
                    let decoded = base64::engine::general_purpose::STANDARD
                        .decode(data.as_bytes())
                        .unwrap_or_default();

                    if decoded.is_empty() {
                        return Err(WksError::Io("Failed to read image data.".to_string()));
                    }

                    bitmap.image_data = Some(decoded);
                }

                Token::Keyword(K::Pngdata) => {
                    self.read_pngdata(&mut bitmap)?;
                }

                Token::Keyword(K::Option) => {
                    self.read_option(item)?;
                }

                _ => return Err(self.unexpected()),
            }
        }

        item.kind = DsItemKind::Bitmap(bitmap);

        Ok(())
    }

    /// `readPngdata()` + `BITMAP_BASE::LoadLegacyData()`: the legacy
    /// `(pngdata (data "xx xx ..." ) ...)` storage, hexadecimal bytes.
    ///
    /// NOTE(kicad parity): the C++ re-decodes the PNG with wxImage and
    /// ignores `LoadLegacyData` failures; we store the hex-decoded bytes
    /// as the original image data (see COVERAGE.md).
    fn read_pngdata(&mut self, bitmap: &mut DsBitmapProps) -> Result<(), WksError> {
        let mut tmp = String::new();

        loop {
            let mut token = self.next_tok()?;

            if matches!(token, Token::Right | Token::Eof) {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Data) => {
                    self.lexer.need_symbol_or_number()?;
                    tmp += self.lexer.curr_text();
                    tmp.push('\n');
                    self.lexer.need_right()?;
                }

                _ => return Err(self.unexpected()),
            }
        }

        tmp += "EndData";

        // BITMAP_BASE::LoadLegacyData(): read PNG data stored in
        // hexadecimal, each byte = 2 hexadecimal digits and a space
        // between 2 bytes.
        let mut stream: Vec<u8> = Vec::new();

        for line in tmp.split('\n') {
            // strncasecmp( line, "EndData", 4 )
            if line.len() >= 4 && line[..4].eq_ignore_ascii_case("endd") {
                break;
            }

            let bytes = line.as_bytes();
            let mut len = bytes.len() as isize;
            let mut pos = 0usize;

            while len > 0 {
                // sscanf( line, "%X", &value ): skip whitespace, then hex
                // digits; stop the line on a parse failure.
                let mut p = pos;

                while p < bytes.len() && (bytes[p] as char).is_ascii_whitespace() {
                    p += 1;
                }

                let mut value: u32 = 0;
                let mut digits = 0;

                while p < bytes.len() && bytes[p].is_ascii_hexdigit() {
                    value = value
                        .wrapping_mul(16)
                        .wrapping_add((bytes[p] as char).to_digit(16).unwrap_or(0));
                    p += 1;
                    digits += 1;
                }

                if digits == 0 {
                    break;
                }

                stream.push(value as u8);

                len -= 3;
                pos += 3;

                if pos > bytes.len() {
                    break;
                }
            }
        }

        // The C++ keeps the bitmap (with a non-null original image) even if
        // the decoded bytes are not a loadable image.
        bitmap.image_data = Some(stream);

        Ok(())
    }

    /// `readOption()`.
    fn read_option(&mut self, item: &mut DsDataItem) -> Result<(), WksError> {
        loop {
            let token = self.next_tok()?;

            if matches!(token, Token::Right | Token::Eof) {
                break;
            }

            match token {
                Token::Keyword(K::Page1only) => item.page_option = PageOption::FirstPageOnly,
                Token::Keyword(K::Notonpage1) => item.page_option = PageOption::SubsequentPages,
                _ => return Err(self.unexpected()),
            }
        }

        Ok(())
    }

    /// `parseGraphic()`: parse a graphic item starting by `(line` or
    /// `(rect` and read parameters.
    fn parse_graphic(&mut self, item: &mut DsDataItem) -> Result<(), WksError> {
        loop {
            let mut token = self.next_tok()?;

            if matches!(token, Token::Right | Token::Eof) {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            } else {
                // If another token than T_LEFT is read here, this is an
                // error; however, due to an old bug in kicad, the token
                // T_end can be found without T_LEFT in a very few .wks
                // files.  So this ugly hack disables the error detection.
                if token != Token::Keyword(K::End) {
                    return Err(self.unexpected());
                }
            }

            match token {
                Token::Keyword(K::Comment) => {
                    self.lexer.need_symbol_or_number()?;
                    item.info = self.from_utf8();
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Option) => {
                    self.read_option(item)?;
                }

                Token::Keyword(K::Name) => {
                    self.lexer.need_symbol_or_number()?;
                    item.name = self.from_utf8();
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Start) => {
                    item.pos = self.parse_coordinate()?;
                }

                Token::Keyword(K::End) => {
                    item.end = self.parse_coordinate()?;
                }

                Token::Keyword(K::Repeat) => {
                    item.repeat_count = self.parse_int_clamped(1, 100)?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Incrx) => {
                    item.increment_vector.x = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Incry) => {
                    item.increment_vector.y = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Linewidth) => {
                    item.line_width = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                _ => return Err(self.unexpected()),
            }
        }

        Ok(())
    }

    /// `parseText()`.
    fn parse_text(&mut self, item: &mut DsDataItem) -> Result<(), WksError> {
        let DsItemKind::Text(text) = &mut item.kind else {
            return Err(self.unexpected());
        };
        let mut text = std::mem::take(text);

        if self.required_version < 20210606 {
            text.text_base = convert_to_new_overbar_notation(&text.text_base);
        }

        loop {
            let mut token = self.next_tok()?;

            if matches!(token, Token::Right | Token::Eof) {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Comment) => {
                    self.lexer.need_symbol_or_number()?;
                    item.info = self.from_utf8();
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Option) => {
                    self.read_option(item)?;
                }

                Token::Keyword(K::Name) => {
                    self.lexer.need_symbol_or_number()?;
                    item.name = self.from_utf8();
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Pos) => {
                    item.pos = self.parse_coordinate()?;
                }

                Token::Keyword(K::Repeat) => {
                    item.repeat_count = self.parse_int_clamped(1, 100)?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Incrx) => {
                    item.increment_vector.x = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Incry) => {
                    item.increment_vector.y = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Incrlabel) => {
                    item.increment_label = self.parse_int_clamped(i32::MIN, i32::MAX)?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Maxlen) => {
                    text.bounding_box_size.x = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Maxheight) => {
                    text.bounding_box_size.y = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                Token::Keyword(K::Font) => {
                    let mut face_name = String::new();

                    text.text_color = kicad_eda::COLOR4D_UNSPECIFIED;

                    loop {
                        let token = self.next_tok()?;

                        if matches!(token, Token::Right | Token::Eof) {
                            break;
                        }

                        match token {
                            Token::Left => {}

                            Token::Keyword(K::Face) => {
                                self.lexer.need_symbol()?;
                                face_name = self.from_utf8();
                                self.lexer.need_right()?;
                            }

                            Token::Keyword(K::Bold) => {
                                text.bold = true;
                            }

                            Token::Keyword(K::Italic) => {
                                text.italic = true;
                            }

                            Token::Keyword(K::Size) => {
                                text.text_size.x = self.parse_double()?;
                                text.text_size.y = self.parse_double()?;
                                self.lexer.need_right()?;
                            }

                            Token::Keyword(K::Color) => {
                                text.text_color.r = self.parse_int_clamped(0, 255)? as f64 / 255.0;
                                text.text_color.g = self.parse_int_clamped(0, 255)? as f64 / 255.0;
                                text.text_color.b = self.parse_int_clamped(0, 255)? as f64 / 255.0;
                                text.text_color.a = self.parse_double()?.clamp(0.0, 1.0);
                                self.lexer.need_right()?;
                            }

                            Token::Keyword(K::Linewidth) => {
                                item.line_width = self.parse_double()?;
                                self.lexer.need_right()?;
                            }

                            _ => return Err(self.unexpected()),
                        }
                    }

                    if !face_name.is_empty() {
                        // KIFONT::FONT::GetFont( faceName, bold, italic );
                        // only the face name matters for the data model.
                        text.font_face = Some(face_name);
                    }
                }

                Token::Keyword(K::Justify) => loop {
                    let token = self.next_tok()?;

                    if matches!(token, Token::Right | Token::Eof) {
                        break;
                    }

                    match token {
                        Token::Keyword(K::Center) => {
                            text.hjustify = GrTextHAlign::Center;
                            text.vjustify = GrTextVAlign::Center;
                        }

                        Token::Keyword(K::Left) => text.hjustify = GrTextHAlign::Left,
                        Token::Keyword(K::Right) => text.hjustify = GrTextHAlign::Right,
                        Token::Keyword(K::Top) => text.vjustify = GrTextVAlign::Top,
                        Token::Keyword(K::Bottom) => text.vjustify = GrTextVAlign::Bottom,

                        _ => return Err(self.unexpected()),
                    }
                },

                Token::Keyword(K::Rotate) => {
                    text.orient = self.parse_double()?;
                    self.lexer.need_right()?;
                }

                _ => return Err(self.unexpected()),
            }
        }

        item.kind = DsItemKind::Text(text);

        Ok(())
    }

    /// `parseCoordinate()`.
    fn parse_coordinate(&mut self) -> Result<PointCoord, WksError> {
        let mut coord = PointCoord::default();

        coord.pos.x = self.parse_double()?;
        coord.pos.y = self.parse_double()?;

        loop {
            let token = self.next_tok()?;

            if matches!(token, Token::Right | Token::Eof) {
                break;
            }

            match token {
                Token::Keyword(K::Ltcorner) => coord.anchor = CornerAnchor::LeftTop,
                Token::Keyword(K::Lbcorner) => coord.anchor = CornerAnchor::LeftBottom,
                Token::Keyword(K::Rbcorner) => coord.anchor = CornerAnchor::RightBottom,
                Token::Keyword(K::Rtcorner) => coord.anchor = CornerAnchor::RightTop,
                _ => return Err(self.unexpected()),
            }
        }

        Ok(coord)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ds_data_model::DsDataModel;

    fn parse(input: &str) -> Result<DsDataModel, WksError> {
        let mut model = DsDataModel::new();
        let mut parser = DrawingSheetParser::new(input.as_bytes(), "test");
        parser.parse(&mut model)?;
        Ok(model)
    }

    #[test]
    fn legacy_variable_refs() {
        assert_eq!(convert_legacy_variable_refs("a%%b"), "a%b");
        assert_eq!(convert_legacy_variable_refs("%D"), "${ISSUE_DATE}");
        assert_eq!(convert_legacy_variable_refs("%R"), "${REVISION}");
        assert_eq!(convert_legacy_variable_refs("%K"), "${KICAD_VERSION}");
        assert_eq!(convert_legacy_variable_refs("%Z"), "${PAPER}");
        assert_eq!(convert_legacy_variable_refs("%S/%N"), "${#}/${##}");
        assert_eq!(convert_legacy_variable_refs("%F"), "${FILENAME}");
        assert_eq!(convert_legacy_variable_refs("%L"), "${LAYER}");
        assert_eq!(convert_legacy_variable_refs("%P"), "${SHEETPATH}");
        assert_eq!(convert_legacy_variable_refs("%Y"), "${COMPANY}");
        assert_eq!(convert_legacy_variable_refs("%T"), "${TITLE}");
        assert_eq!(convert_legacy_variable_refs("%C0"), "${COMMENT1}");
        assert_eq!(convert_legacy_variable_refs("%C8"), "${COMMENT9}");
        // Unknown formats are dropped; a trailing '%' is dropped.
        assert_eq!(convert_legacy_variable_refs("a%Qb"), "ab");
        assert_eq!(convert_legacy_variable_refs("100%"), "100");
        assert_eq!(convert_legacy_variable_refs("a%C"), "a");
        assert_eq!(convert_legacy_variable_refs("plain"), "plain");
    }

    #[test]
    fn atoi_semantics() {
        assert_eq!(atoi("42"), 42);
        assert_eq!(atoi("  42xyz"), 42);
        assert_eq!(atoi("-7"), -7);
        assert_eq!(atoi("+8"), 8);
        assert_eq!(atoi("1.5"), 1);
        assert_eq!(atoi(""), 0);
        assert_eq!(atoi("abc"), 0);
        assert_eq!(atoi("99999999999999999999"), i32::MAX);
    }

    #[test]
    fn header_variants() {
        // Old, versionless header tokens.
        let m = parse("(page_layout (setup (linewidth 0.3)))").unwrap();
        assert_eq!(m.file_format_version_at_load, 0);
        assert_eq!(m.default_line_width, 0.3);
        assert!(m.allow_void_list);

        // drawing_sheet / kicad_wks headers require a version.
        let m = parse("(drawing_sheet (version 20210606))").unwrap();
        assert_eq!(m.file_format_version_at_load, 20210606);

        let m = parse("(kicad_wks (version 20231118))").unwrap();
        assert_eq!(m.file_format_version_at_load, 20231118);

        assert!(parse("(kicad_wks (linewidth 1))").is_err());
    }

    #[test]
    fn repeat_count_is_clamped_to_1_100() {
        let m = parse(
            "(kicad_wks (version 20231118) \
             (line (name \"\") (start 0 0) (end 1 1) (repeat 1000)) \
             (line (name \"\") (start 0 0) (end 1 1) (repeat 0)))",
        )
        .unwrap();

        assert_eq!(m.items[0].repeat_count, 100);
        assert_eq!(m.items[1].repeat_count, 1);
    }

    /// The "ugly hack" in `parseGraphic`: a bare `end` token without a `(`
    /// is accepted (an old KiCad writer bug left such files behind).
    #[test]
    fn graphic_end_token_without_left_paren_is_accepted() {
        let m = parse("(page_layout (line (name \"x\") (start 1 2) end 3 4))").unwrap();

        assert_eq!(m.count(), 1);
        assert_eq!(m.items[0].end.pos, Vector2D::new(3.0, 4.0));

        // ...but any other bare token is an error.
        assert!(parse("(page_layout (line (name \"x\") start 1 2)))").is_err());
    }

    #[test]
    fn coordinate_anchors() {
        let m = parse(
            "(kicad_wks (version 20231118) \
             (line (name \"\") (start 1 2 ltcorner) (end 3 4 rtcorner)) \
             (line (name \"\") (start 5 6 lbcorner) (end 7 8 rbcorner)) \
             (line (name \"\") (start 9 10) (end 11 12)))",
        )
        .unwrap();

        assert_eq!(m.items[0].pos.anchor, CornerAnchor::LeftTop);
        assert_eq!(m.items[0].end.anchor, CornerAnchor::RightTop);
        assert_eq!(m.items[1].pos.anchor, CornerAnchor::LeftBottom);
        assert_eq!(m.items[1].end.anchor, CornerAnchor::RightBottom);
        // Default anchor is the right bottom corner.
        assert_eq!(m.items[2].pos.anchor, CornerAnchor::RightBottom);
    }

    #[test]
    fn page_options() {
        let m = parse(
            "(kicad_wks (version 20231118) \
             (line (name \"\") (start 0 0) (end 1 1) (option page1only)) \
             (rect (name \"\") (start 0 0) (end 1 1) (option notonpage1)) \
             (rect (name \"\") (start 0 0) (end 1 1)))",
        )
        .unwrap();

        assert_eq!(m.items[0].page_option, PageOption::FirstPageOnly);
        assert_eq!(m.items[1].page_option, PageOption::SubsequentPages);
        assert_eq!(m.items[2].page_option, PageOption::AllPages);
    }

    #[test]
    fn text_font_justify_and_constraints() {
        let m = parse(
            "(kicad_wks (version 20231118) (tbtext \"T\" (name \"n\") (pos 1 2) \
             (rotate 45) \
             (font (face \"Iosevka\") (linewidth 0.25) (size 1.3 1.4) bold italic \
              (color 255 64 0 0.5)) \
             (justify center top) (maxlen 25) (maxheight 3) \
             (repeat 4) (incrx 50) (incry 2) (incrlabel -3) (comment \"c\")))",
        )
        .unwrap();

        let item = &m.items[0];
        let DsItemKind::Text(text) = &item.kind else {
            panic!("expected text item");
        };

        assert_eq!(text.text_base, "T");
        assert_eq!(item.name, "n");
        assert_eq!(item.info, "c");
        assert_eq!(text.orient, 45.0);
        assert_eq!(text.font_face.as_deref(), Some("Iosevka"));
        assert_eq!(item.line_width, 0.25);
        assert_eq!(text.text_size, Vector2D::new(1.3, 1.4));
        assert!(text.bold);
        assert!(text.italic);
        assert_eq!(text.text_color.r, 1.0);
        assert_eq!(text.text_color.g, 64.0 / 255.0);
        assert_eq!(text.text_color.b, 0.0);
        assert_eq!(text.text_color.a, 0.5);
        assert_eq!(text.hjustify, GrTextHAlign::Center);
        assert_eq!(text.vjustify, GrTextVAlign::Top);
        assert_eq!(text.bounding_box_size, Vector2D::new(25.0, 3.0));
        assert_eq!(item.repeat_count, 4);
        assert_eq!(item.increment_vector, Vector2D::new(50.0, 2.0));
        assert_eq!(item.increment_label, -3);
    }

    #[test]
    fn justify_center_sets_both_axes() {
        let m = parse("(kicad_wks (version 20231118) (tbtext \"A\" (pos 0 0) (justify center)))")
            .unwrap();

        let DsItemKind::Text(text) = &m.items[0].kind else {
            panic!()
        };
        assert_eq!(text.hjustify, GrTextHAlign::Center);
        assert_eq!(text.vjustify, GrTextVAlign::Center);
    }

    /// Files older than 20210606 get their text run through
    /// `ConvertToNewOverbarNotation`.
    #[test]
    fn legacy_overbar_notation_is_converted_for_old_versions() {
        let m = parse("(page_layout (tbtext \"~AB~\" (pos 0 0)))").unwrap();
        let DsItemKind::Text(text) = &m.items[0].kind else {
            panic!()
        };
        assert_eq!(text.text_base, "~{AB}");

        let m = parse("(kicad_wks (version 20210606) (tbtext \"~AB~\" (pos 0 0)))").unwrap();
        let DsItemKind::Text(text) = &m.items[0].kind else {
            panic!()
        };
        assert_eq!(text.text_base, "~AB~");
    }

    #[test]
    fn polygon_with_multiple_contours() {
        let m = parse(
            "(kicad_wks (version 20231118) (polygon (name \"p\") (pos 10 20 ltcorner) \
             (rotate 20) (linewidth 0.0254) \
             (pts (xy 0 0) (xy 1 0) (xy 1 1)) \
             (pts (xy 2 2) (xy 3 2))))",
        )
        .unwrap();

        let item = &m.items[0];
        let DsItemKind::Polygons(poly) = &item.kind else {
            panic!("expected polygon item");
        };

        assert_eq!(poly.orient, EdaAngle::from_degrees(20.0));
        assert_eq!(item.line_width, 0.0254);
        assert_eq!(poly.corners.len(), 5);
        assert_eq!(poly.poly_count(), 2);
        assert_eq!(poly.poly_index_start(0), 0);
        assert_eq!(poly.poly_index_end(0), 2);
        assert_eq!(poly.poly_index_start(1), 3);
        assert_eq!(poly.poly_index_end(1), 4);
        assert_eq!(poly.corners[3], Vector2D::new(2.0, 2.0));
    }

    #[test]
    fn bitmap_base64_data() {
        use base64::Engine as _;
        let payload: Vec<u8> = (0u8..=80).collect();
        let encoded = base64::engine::general_purpose::STANDARD.encode(&payload);

        let input = format!(
            "(kicad_wks (version 20231118) (bitmap (name \"img\") (pos 5 6) (scale 2) \
             (data \"{}\" \"{}\")))",
            &encoded[..40],
            &encoded[40..]
        );

        let m = parse(&input).unwrap();
        let DsItemKind::Bitmap(bitmap) = &m.items[0].kind else {
            panic!("expected bitmap item");
        };

        assert_eq!(bitmap.scale, 2.0);
        assert_eq!(bitmap.image_data.as_deref(), Some(payload.as_slice()));
    }

    #[test]
    fn bitmap_without_data_is_dropped() {
        let m = parse("(kicad_wks (version 20231118) (bitmap (name \"img\") (pos 5 6) (scale 1)))")
            .unwrap();
        assert_eq!(m.count(), 0);
    }

    #[test]
    fn bitmap_with_bad_base64_is_an_error() {
        let err = parse(
            "(kicad_wks (version 20231118) (bitmap (name \"i\") (pos 0 0) (data \"!!!!\")))",
        )
        .unwrap_err();
        assert_eq!(err, WksError::Io("Failed to read image data.".to_string()));
    }

    #[test]
    fn bitmap_legacy_pngdata() {
        // (pngdata (data "xx xx ..." )...): hexadecimal bytes, 3 chars each.
        let m = parse(
            "(page_layout (bitmap (name \"logo\") (pos 1 1) (scale 0.8) \
             (pngdata (data \"89 50 4E 47\") (data \"0D 0A 1A 0A\"))))",
        )
        .unwrap();

        let DsItemKind::Bitmap(bitmap) = &m.items[0].kind else {
            panic!("expected bitmap item");
        };

        assert_eq!(
            bitmap.image_data.as_deref(),
            Some(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A][..])
        );
        assert_eq!(bitmap.scale, 0.8);
    }

    /// NOTE(kicad parity): the parser's top-level loop also terminates at
    /// EOF, so a truncated file parses without error (items read so far
    /// are kept).
    #[test]
    fn truncated_input_is_accepted() {
        let m = parse("(kicad_wks (version 20231118) (line (name \"\") (start 0 0) (end 1 1))")
            .unwrap();
        assert_eq!(m.count(), 1);
    }

    #[test]
    fn unknown_top_level_token_is_an_error() {
        assert!(parse("(kicad_wks (version 20231118) (frobnicate 1))").is_err());
    }

    #[test]
    fn setup_parses_all_fields() {
        let m = parse(
            "(kicad_wks (version 20231118) (setup (textsize 1.1 1.2) (linewidth 0.2) \
             (textlinewidth 0.3) (left_margin 1) (right_margin 2) (top_margin 3) \
             (bottom_margin 4)))",
        )
        .unwrap();

        assert_eq!(m.default_text_size, Vector2D::new(1.1, 1.2));
        assert_eq!(m.default_line_width, 0.2);
        assert_eq!(m.default_text_thickness, 0.3);
        assert_eq!(m.left_margin, 1.0);
        assert_eq!(m.right_margin, 2.0);
        assert_eq!(m.top_margin, 3.0);
        assert_eq!(m.bottom_margin, 4.0);
        assert!(m.allow_void_list);
    }
}
