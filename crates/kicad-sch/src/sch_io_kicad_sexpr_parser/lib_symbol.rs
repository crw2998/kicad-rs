//! `parseLibSymbol` and the library-symbol draw-item parsers
//! (`sch_io_kicad_sexpr_parser.cpp:179-2187`).

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_core::kiround;
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::EdaText;
use kicad_math::eda_angle::{EdaAngle, ANGLE_180, ANGLE_360};
use kicad_math::trigo::calc_arc_center_from_angle;
use kicad_math::vector2d::{Vector2D, Vector2I};
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::Token;

use crate::lib_symbol::{LibSymbol, LibSymbolDrawing, LibSymbolOptions};
use crate::pin_type::{ElectricalPinType, GraphicPinShape, PinOrientation};
use crate::sch_field::{FieldParentKind, SchField};
use crate::sch_io_kicad_sexpr_parser::string_utils::{
    convert_to_new_overbar_notation, unescape_string,
};
use crate::sch_pin::{PinAlt, SchPin};
use crate::sch_screen::SymbolLibFile;
use crate::sch_shape::SchShape;
use crate::sch_text::SchText;
use crate::sch_textbox::SchTextBox;
use crate::layer_ids::SchLayerId;
use crate::template_fieldnames::{get_canonical_field_name, FieldT, MANDATORY_FIELDS};
use crate::sch_file_versions::SEXPR_SYMBOL_LIB_FILE_VERSION;

use super::{default_stroke, degrees, kw, SchIoKicadSexprParser, Tok, K};

/// What `ParseSymbolDrawItem` may produce: a drawing, or a `SCH_FIELD` (the
/// hidden-symbol-text conversion, `sch_io_kicad_sexpr_parser.cpp:2061`).
// Transient parser return value — the size imbalance has no storage cost.
#[allow(clippy::large_enum_variant)]
pub(crate) enum DrawItemOrField {
    Drawing(LibSymbolDrawing),
    Field(SchField),
}

impl SchIoKicadSexprParser<'_> {
    /// `ParseLib( LIB_SYMBOL_MAP& )` (`sch_io_kicad_sexpr_parser.cpp:179`).
    ///
    /// Returns the parsed library; symbols that fail to parse are skipped
    /// and recorded in [`parse_warnings`](Self::parse_warnings) exactly as
    /// the C++ does.
    pub fn parse_lib(&mut self) -> Result<SymbolLibFile, Error> {
        let mut lib = SymbolLibFile {
            generator: String::new(),
            generator_version: String::new(),
            ..SymbolLibFile::default()
        };

        self.need_left()?;
        self.next_tok()?;
        self.parse_header(K::KicadSymbolLib, SEXPR_SYMBOL_LIB_FILE_VERSION)?;
        lib.version = self.required_version;

        // Prior to this, bar was a valid string char for unquoted strings.
        self.lexer.set_knows_bar(self.required_version >= 20240529);

        let mut version_checked = false;

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Generator) => {
                    // (generator "genname"); the C++ doesn't care about it,
                    // the file model keeps it.
                    self.need_symbol()?;
                    lib.generator = self.from_utf8();
                    self.need_right()?;
                }
                Token::Keyword(K::Host) => {
                    // (host eeschema ["5.99"]); old version of generator
                    // token.
                    self.need_symbol()?;
                    lib.generator = self.from_utf8();

                    // Really old versions also included a host version.
                    if self.required_version < 20200827 {
                        self.need_symbol()?;
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::GeneratorVersion) => {
                    self.next_tok()?;
                    self.generator_version = self.from_utf8();
                    lib.generator_version = self.generator_version.clone();
                    self.need_right()?;

                    // If the format includes a generator version, by this
                    // point we have enough info to do the version check.
                    if !version_checked {
                        self.check_version(SEXPR_SYMBOL_LIB_FILE_VERSION)?;
                        version_checked = true;
                    }
                }
                Token::Keyword(K::Symbol) => {
                    // By the time we get to the first symbol, we can check
                    // the version.
                    if !version_checked {
                        self.check_version(SEXPR_SYMBOL_LIB_FILE_VERSION)?;
                        version_checked = true;
                    }

                    self.unit = 1;
                    self.body_style = 1;

                    let line_number = self.lexer.cur_line_number();

                    match self.parse_lib_symbol() {
                        Ok(symbol) => {
                            // aSymbolLibMap[symbol->GetName()] = symbol —
                            // later duplicates replace earlier ones.
                            if let Some(existing) =
                                lib.symbols.iter_mut().find(|s| s.name == symbol.name)
                            {
                                *existing = symbol;
                            } else {
                                lib.symbols.push(symbol);
                            }
                        }
                        Err(e) => {
                            // Record the error and skip to the end of this
                            // symbol block.
                            self.parse_warnings.push(format!(
                                "Error parsing symbol at line {}: {}\nSkipping symbol and \
                                 continuing.",
                                line_number, e
                            ));

                            self.skip_to_block_end(1)?;
                        }
                    }
                }
                _ => return Err(self.expecting("symbol, generator, or generator_version")),
            }
        }

        Ok(lib)
    }

    /// `ParseSymbol( LIB_SYMBOL_MAP&, int aFileVersion )`
    /// (`sch_io_kicad_sexpr_parser.cpp:280`) — parse a single
    /// `(symbol …)` expression (clipboard / lib-cache single-symbol load).
    ///
    /// Returns `Ok(None)` when there is nothing to parse (C++ returns
    /// nullptr without throwing).
    pub fn parse_symbol(&mut self, file_version: i32) -> Result<Option<LibSymbol>, Error> {
        self.next_tok()?;

        // If there actually isn't anything here, don't throw — just return
        // None.
        if self.cur_tok() != Token::Left {
            return Ok(None);
        }

        self.next_tok()?;

        if self.cur_tok() != kw(K::Symbol) {
            return Err(self.parse_error(format!(
                "Cannot parse {} as a symbol",
                self.cur_tok().text()
            )));
        }

        self.required_version = file_version;
        let symbol = self.parse_lib_symbol()?;

        // NOTE(kicad parity): the C++ resolves embedded fonts on the parsed
        // symbol's text children here (`ResolveFont`); font resolution is a
        // rendering concern and is not ported.

        Ok(Some(symbol))
    }

    /// `parseLibSymbol( LIB_SYMBOL_MAP& )`
    /// (`sch_io_kicad_sexpr_parser.cpp:320`).
    pub(crate) fn parse_lib_symbol(&mut self) -> Result<LibSymbol, Error> {
        if self.cur_tok() != kw(K::Symbol) {
            return Err(self.parse_error(format!(
                "Cannot parse {} as a symbol.",
                self.cur_tok().text()
            )));
        }

        let mut symbol = LibSymbol::new("");
        symbol.unit_count = 1; // SetUnitCount( 1, true )

        let token = self.next_tok()?;

        if !token.is_symbol() {
            return Err(self.parse_error("Invalid symbol name"));
        }

        // Some symbol LIB_IDs have the '/' character escaped which can break
        // derived symbol links.  The '/' character is no longer an illegal
        // LIB_ID character so it doesn't need to be escaped.
        let name = self.from_utf8().replace("{slash}", "/");

        let id = match kicad_eda::LibId::parse(&name) {
            Ok(id) => id,
            Err(bad_pos) => {
                if name.chars().count() > bad_pos {
                    let bad_char = name.chars().nth(bad_pos).unwrap_or('?');
                    return Err(self.parse_error(format!(
                        "Symbol {name} contains invalid character '{bad_char}'"
                    )));
                }

                return Err(self.parse_error("Invalid library identifier"));
            }
        };

        self.symbol_name = id.item_name.clone();
        symbol.set_name(&self.symbol_name.clone());
        symbol.lib_id = id;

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
                Token::Keyword(K::Power) => {
                    symbol.options = LibSymbolOptions::GlobalPower;
                    let token = self.next_tok()?;

                    if token == Token::Right {
                        continue;
                    }

                    if token == kw(K::Local) {
                        symbol.options = LibSymbolOptions::LocalPower;
                    } else if token != kw(K::Global) {
                        return Err(self.expecting("global or local"));
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::BodyStyles) => self.parse_body_styles(&mut symbol)?,
                Token::Keyword(K::PinNames) => self.parse_pin_names(&mut symbol)?,
                Token::Keyword(K::PinNumbers) => self.parse_pin_numbers(&mut symbol)?,
                Token::Keyword(K::ExcludeFromSim) => {
                    symbol.symbol.excluded_from_sim = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::InBom) => {
                    symbol.symbol.excluded_from_bom = !self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::OnBoard) => {
                    symbol.symbol.excluded_from_board = !self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::InPosFiles) => {
                    symbol.symbol.excluded_from_pos_files = !self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::DuplicatePinNumbersAreJumpers) => {
                    symbol.duplicate_pin_numbers_are_jumpers = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::JumperPinGroups) => {
                    // (jumper_pin_groups ("1" "2") ("3" "4"))
                    let mut current_group: Option<std::collections::BTreeSet<String>> = None;

                    loop {
                        let token = self.next_tok()?;

                        if current_group.is_none() && token == Token::Right {
                            break;
                        }

                        match token {
                            Token::Left => current_group = Some(Default::default()),
                            Token::String => {
                                if let Some(group) = current_group.as_mut() {
                                    group.insert(self.from_utf8());
                                } else {
                                    return Err(self.expecting("list of pin names"));
                                }
                            }
                            Token::Right => {
                                if let Some(group) = current_group.take() {
                                    symbol.jumper_pin_groups.push(group);
                                }
                            }
                            _ => return Err(self.expecting("list of pin names")),
                        }
                    }
                }
                Token::Keyword(K::Property) => {
                    self.parse_property(&mut symbol)?;
                }
                Token::Keyword(K::Extends) => {
                    let token = self.next_tok()?;

                    if !token.is_symbol() {
                        return Err(self.parse_error("Invalid parent symbol name"));
                    }

                    let name = self.from_utf8().replace("{slash}", "/");
                    symbol.parent_name = name;
                    self.need_right()?;
                }
                Token::Keyword(K::Symbol) => {
                    // A sub-symbol: `(symbol "NAME_<unit>_<bodyStyle>" …)`.
                    let token = self.next_tok()?;

                    if !token.is_symbol() {
                        return Err(self.parse_error("Invalid symbol unit name"));
                    }

                    let name = self.from_utf8().replace("{slash}", "/");

                    if !name.starts_with(&self.symbol_name) {
                        return Err(
                            self.parse_error(format!("Invalid symbol unit name prefix {name}"))
                        );
                    }

                    // name.Right( name.Length() - m_symbolName.Length() - 1 )
                    let name_chars: Vec<char> = name.chars().collect();
                    let sym_len = self.symbol_name.chars().count();
                    let suffix: String = if name_chars.len() > sym_len {
                        name_chars[sym_len + 1..].iter().collect()
                    } else {
                        // NOTE(kicad parity): wxString::Right with an
                        // underflowed count returns the whole string.
                        name.clone()
                    };

                    // wxStringTokenizer( name, "_" ) — wxTOKEN_DEFAULT skips
                    // empty tokens.
                    let tokens: Vec<&str> = suffix.split('_').filter(|t| !t.is_empty()).collect();

                    if tokens.len() != 2 {
                        return Err(
                            self.parse_error(format!("Invalid symbol unit name suffix {suffix}"))
                        );
                    }

                    let Ok(unit) = tokens[0].parse::<i64>() else {
                        return Err(
                            self.parse_error(format!("Invalid symbol unit number {suffix}"))
                        );
                    };

                    self.unit = unit as i32;

                    let Ok(body_style) = tokens[1].parse::<i64>() else {
                        return Err(
                            self.parse_error(format!("Invalid symbol body style number {suffix}"))
                        );
                    };

                    self.body_style = body_style as i32;

                    // NOTE(kicad parity): `SetBodyStyleCount( m_bodyStyle,
                    // false, false )` stores no count when growing (the
                    // count is derived from demorgan/body-style names), so
                    // there is nothing to do here.

                    if self.unit > symbol.unit_count {
                        // SetUnitCount( m_unit, false ) — grow without
                        // duplicating items.
                        symbol.unit_count = self.unit;
                    }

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
                            Token::Keyword(K::UnitName) => {
                                let token = self.next_tok()?;

                                if token.is_symbol() {
                                    symbol
                                        .unit_display_names
                                        .insert(self.unit, self.from_utf8());
                                }

                                self.need_right()?;
                            }
                            Token::Keyword(
                                K::Arc
                                | K::Bezier
                                | K::Circle
                                | K::Ellipse
                                | K::EllipseArc
                                | K::Pin
                                | K::Polyline
                                | K::Rectangle
                                | K::Text
                                | K::TextBox,
                            ) => match self.parse_symbol_draw_item()? {
                                DrawItemOrField::Drawing(item) => symbol.drawings.push(item),
                                DrawItemOrField::Field(field) => symbol.fields.push(field),
                            },
                            _ => {
                                return Err(self.expecting(
                                    "arc, bezier, circle, ellipse, ellipse_arc, pin, polyline, \
                                     rectangle, or text",
                                ))
                            }
                        }
                    }

                    self.unit = 1;
                    self.body_style = 1;
                }
                Token::Keyword(
                    K::Arc
                    | K::Bezier
                    | K::Circle
                    | K::Ellipse
                    | K::EllipseArc
                    | K::Pin
                    | K::Polyline
                    | K::Rectangle
                    | K::Text
                    | K::TextBox,
                ) => match self.parse_symbol_draw_item()? {
                    DrawItemOrField::Drawing(item) => symbol.drawings.push(item),
                    DrawItemOrField::Field(field) => symbol.fields.push(field),
                },
                Token::Keyword(K::EmbeddedFonts) => {
                    symbol.embedded_files.embed_fonts = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::EmbeddedFiles) => {
                    // The C++ runs a sub-parser and skips the block on error,
                    // recording the error as a warning.
                    match crate::embedded_files_parser::parse_embedded(
                        &mut self.lexer,
                        &mut symbol.embedded_files,
                    ) {
                        Ok(()) => {}
                        Err(e) => {
                            self.parse_warnings.push(e.to_string());

                            let mut depth: i32 = 0;

                            loop {
                                let tok = self.next_tok()?;

                                match tok {
                                    Token::Eof => break,
                                    Token::Left => depth += 1,
                                    Token::Right => {
                                        depth -= 1;
                                        if depth < 0 {
                                            break;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                _ => {
                    return Err(self.expecting(
                        "pin_names, pin_numbers, arc, bezier, circle, ellipse, ellipse_arc, pin, \
                         polyline, rectangle, or text",
                    ))
                }
            }
        }

        // NOTE(kicad parity): `m_drawings.sort()` re-orders the items for
        // saving; the file model keeps file order.
        self.symbol_name.clear();

        // NOTE(kicad parity): font resolution (`ResolveFont`) is a rendering
        // concern and is not ported.

        // Before V10 we didn't store the number of body styles in a symbol,
        // we just looked at all its drawings each time we wanted to know.
        if self.required_version < 20250827 {
            // HasLegacyAlternateBodyStyle() (`lib_symbol.cpp:1723`); the
            // derived-symbol branch can't apply because the parent link is
            // resolved later.
            symbol.demorgan = symbol
                .drawings
                .iter()
                .any(|d| d.common().body_style > crate::sch_item::BodyStyle::Base as i32);
        }

        Ok(symbol)
    }

    /// `ParseSymbolDrawItem()` (`sch_io_kicad_sexpr_parser.cpp:672`).
    pub(crate) fn parse_symbol_draw_item(&mut self) -> Result<DrawItemOrField, Error> {
        Ok(match self.cur_tok() {
            Token::Keyword(K::Arc) => {
                DrawItemOrField::Drawing(LibSymbolDrawing::Shape(self.parse_symbol_arc()?))
            }
            Token::Keyword(K::Bezier) => {
                DrawItemOrField::Drawing(LibSymbolDrawing::Shape(self.parse_symbol_bezier()?))
            }
            Token::Keyword(K::Circle) => {
                DrawItemOrField::Drawing(LibSymbolDrawing::Shape(self.parse_symbol_circle()?))
            }
            Token::Keyword(K::Ellipse) => {
                DrawItemOrField::Drawing(LibSymbolDrawing::Shape(self.parse_symbol_ellipse()?))
            }
            Token::Keyword(K::EllipseArc) => {
                DrawItemOrField::Drawing(LibSymbolDrawing::Shape(self.parse_symbol_ellipse_arc()?))
            }
            Token::Keyword(K::Pin) => {
                DrawItemOrField::Drawing(LibSymbolDrawing::Pin(self.parse_symbol_pin()?))
            }
            Token::Keyword(K::Polyline) => {
                DrawItemOrField::Drawing(LibSymbolDrawing::Shape(self.parse_symbol_poly_line()?))
            }
            Token::Keyword(K::Rectangle) => {
                DrawItemOrField::Drawing(LibSymbolDrawing::Shape(self.parse_symbol_rectangle()?))
            }
            Token::Keyword(K::Text) => match self.parse_symbol_text()? {
                DrawItemOrField::Drawing(d) => DrawItemOrField::Drawing(d),
                DrawItemOrField::Field(f) => DrawItemOrField::Field(f),
            },
            Token::Keyword(K::TextBox) => {
                DrawItemOrField::Drawing(LibSymbolDrawing::TextBox(self.parse_symbol_text_box()?))
            }
            _ => {
                return Err(self.expecting(
                    "arc, bezier, circle, ellipse, ellipse_arc, pin, polyline, rectangle, or text",
                ))
            }
        })
    }

    /// `parseBodyStyles( std::unique_ptr<LIB_SYMBOL>& )`
    /// (`sch_io_kicad_sexpr_parser.cpp:950`).
    fn parse_body_styles(&mut self, symbol: &mut LibSymbol) -> Result<(), Error> {
        let mut names: Vec<String> = Vec::new();

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token == kw(K::Demorgan) {
                symbol.demorgan = true;
                continue;
            } else if !token.is_symbol() {
                return Err(self.parse_error("Invalid property value"));
            }

            names.push(self.from_utf8());
        }

        if !names.is_empty() {
            symbol.body_style_names = names;
        }

        Ok(())
    }

    /// `parsePinNames( std::unique_ptr<LIB_SYMBOL>& )`
    /// (`sch_io_kicad_sexpr_parser.cpp:978`).
    fn parse_pin_names(&mut self, symbol: &mut LibSymbol) -> Result<(), Error> {
        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            // Pre-20241004 format — bare 'hide' keyword.
            if token == kw(K::Hide) {
                symbol.symbol.show_pin_names = false;
                continue;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Offset) => {
                    symbol.symbol.pin_name_offset = self.parse_internal_units("pin name offset")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Hide) => {
                    symbol.symbol.show_pin_names = !self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("offset or hide")),
            }
        }

        Ok(())
    }

    /// `parsePinNumbers( std::unique_ptr<LIB_SYMBOL>& )`
    /// (`sch_io_kicad_sexpr_parser.cpp:1026`).
    fn parse_pin_numbers(&mut self, symbol: &mut LibSymbol) -> Result<(), Error> {
        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            // Pre-20241004 format — bare 'hide' keyword.
            if token == kw(K::Hide) {
                symbol.symbol.show_pin_numbers = false;
                continue;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Hide) => {
                    symbol.symbol.show_pin_numbers = !self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("hide")),
            }
        }

        Ok(())
    }

    /// `parseProperty( std::unique_ptr<LIB_SYMBOL>& )`
    /// (`sch_io_kicad_sexpr_parser.cpp:1069`).
    fn parse_property(&mut self, symbol: &mut LibSymbol) -> Result<(), Error> {
        let mut field_id = FieldT::User;
        let mut is_private = false;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            is_private = true;
            token = self.next_tok()?;
        }

        if !token.is_symbol() {
            return Err(self.parse_error("Invalid property name"));
        }

        let name = self.from_utf8();

        if name.is_empty() {
            return Err(self.parse_error("Empty property name"));
        }

        // Correctly set the ID based on canonical (untranslated) field name.
        for id in MANDATORY_FIELDS {
            if name.eq_ignore_ascii_case(&get_canonical_field_name(id)) {
                field_id = id;
                break;
            }
        }

        let mut field = SchField::new(FieldParentKind::Symbol, field_id, &name);
        field.common.private = is_private;
        field.text.visible = true;

        // SCH_FIELD ctor with a LIB_SYMBOL parent: USER fields get the next
        // ordinal (`sch_field.cpp:155`).
        if field_id == FieldT::User {
            field.ordinal = symbol.next_field_ordinal();
        }

        let token = self.next_tok()?;

        if !token.is_symbol() {
            return Err(self.parse_error("Invalid property value"));
        }

        // Empty property values are valid.
        let value = if self.required_version < 20250318 && self.cur_text() == "~" {
            String::new()
        } else {
            self.from_utf8()
        };

        field.set_text(&value);

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Id) => {
                    // Legacy token; ignore.
                    self.parse_int("field ID")?;
                    self.need_right()?;
                }
                Token::Keyword(K::At) => {
                    field.text.pos = self.parse_xy(true)?;
                    field.text.attrs.angle = degrees(self.parse_double("text angle")?);
                    self.need_right()?;
                }
                Token::Keyword(K::Hide) => {
                    field.text.visible = !self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Effects) => {
                    let is_value = field.id == FieldT::Value;
                    let mut text = std::mem::replace(&mut field.text, EdaText::new(&SCH_IU_SCALE));
                    self.parse_eda_text(&mut text, is_value, true)?;
                    field.text = text;
                }
                Token::Keyword(K::ShowName) => {
                    field.show_name = self.parse_maybe_absent_bool(true)?;
                }
                Token::Keyword(K::DoNotAutoplace) => {
                    field.allow_autoplace = !self.parse_maybe_absent_bool(true)?;
                }
                _ => {
                    return Err(
                        self.expecting("id, at, hide, show_name, do_not_autoplace, or effects")
                    )
                }
            }
        }

        if field.is_mandatory() {
            // *existingField = *field
            if let Some(existing) = symbol.field_mut(field.id) {
                *existing = field;
            }
            return Ok(());
        }

        match name.as_str() {
            "ki_keywords" => {
                // Not a SCH_FIELD object yet.
                symbol.key_words = value;
                Ok(())
            }
            // In v7 and earlier the description field didn't exist and was a
            // key/value.
            "ki_description" => {
                // LIB_SYMBOL::SetDescription sets the DESCRIPTION field text
                // (`lib_symbol.cpp:122`).
                if let Some(desc) = symbol.field_mut(FieldT::Description) {
                    desc.set_text(&value);
                }
                Ok(())
            }
            "ki_fp_filters" => {
                // Not a SCH_FIELD object yet.
                let mut filters = Vec::new();

                for token in value.split([' ', '\t', '\r', '\n']) {
                    if !token.is_empty() {
                        filters.push(unescape_string(token));
                    }
                }

                symbol.fp_filters = filters;
                Ok(())
            }
            "ki_locked" => {
                // This is a temporary SCH_FIELD object until interchangeable
                // units are determined on the fly.
                symbol.units_locked = true;
                Ok(())
            }
            _ => {
                // At this point, a user field is read.
                let canonical = field.get_canonical_name();
                let mut existing = symbol
                    .fields
                    .iter()
                    .any(|f| f.get_name(true) == canonical);

                if existing {
                    // We cannot handle 2 fields with the same name, so
                    // because the field name is already in use, try to build
                    // a new name (oldname_x).  Arbitrary limit of 10
                    // attempts.
                    let base_name = canonical;

                    for ii in 1..10 {
                        if !existing {
                            break;
                        }

                        let newname = format!("{base_name}_{ii}");
                        existing = symbol.fields.iter().any(|f| f.get_name(true) == newname);

                        if !existing {
                            // The modified name is not found, use it.
                            field.set_name(&newname);
                        }
                    }
                }

                if !existing {
                    symbol.fields.push(field);
                }
                // else: we cannot handle 2 fields with the same name, so
                // skip this one.

                Ok(())
            }
        }
    }

    /// `parseSymbolArc()` (`sch_io_kicad_sexpr_parser.cpp:1266`).
    fn parse_symbol_arc(&mut self) -> Result<SchShape, Error> {
        // Initialize to a non-degenerate arc just for safety.
        let mut start_point = Vector2I::new(1, 0);
        let mut mid_point = Vector2I::new(1, 1);
        let mut end_point = Vector2I::new(0, 1);
        let mut has_mid_point = false;
        let mut stroke = default_stroke();

        // Parameters for legacy format.
        let mut center = Vector2I::new(0, 0);
        let mut start_angle = degrees(0.0);
        let mut end_angle = degrees(90.0);
        let mut has_angles = false;

        let mut arc = SchShape::new(ShapeT::Arc, SchLayerId::Device, 0, FillT::NoFill);
        arc.common.unit = self.unit;
        arc.common.body_style = self.body_style;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            arc.common.private = true;
            token = self.next_tok()?;
        }

        while token != Token::Right {
            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Start) => {
                    start_point = self.parse_xy(true)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Mid) => {
                    mid_point = self.parse_xy(true)?;
                    self.need_right()?;
                    has_mid_point = true;
                }
                Token::Keyword(K::End) => {
                    end_point = self.parse_xy(true)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Radius) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    match self.next_tok()? {
                        Token::Keyword(K::At) => {
                            center = self.parse_xy(true)?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Length) => {
                            self.parse_internal_units("radius length")?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Angles) => {
                            start_angle =
                                degrees(self.parse_double("start radius angle")?).normalize();
                            end_angle = degrees(self.parse_double("end radius angle")?).normalize();
                            self.need_right()?;
                            has_angles = true;
                        }
                        _ => return Err(self.expecting("at, length, or angles")),
                    }
                },
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    arc.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    arc.shape.fill = fill.fill_type;
                    arc.shape.fill_color = fill.color;
                }
                _ => return Err(self.expecting("start, mid, end, radius, stroke, or fill")),
            }

            token = self.next_tok()?;
        }

        let _ = (start_angle, end_angle);

        if has_mid_point {
            arc.shape.set_arc_geometry(start_point, mid_point, end_point);

            if self.required_version <= 20230121 {
                // Versions before 7.0: see the long comment in the C++ —
                // some bugs created incorrect data after conversion of old
                // libraries to the new arc format, so arcs > 180° get their
                // ends swapped and arcs == 180° get a nudged center.
                let (arc_start, arc_end) = arc.shape.calc_arc_angles();
                let arc_angle = arc_end - arc_start;

                if arc_angle > ANGLE_180 {
                    // Change arc to its complement (360deg - arc_angle).
                    arc.shape.start = end_point;
                    arc.shape.end = start_point;
                    let new_center = calc_arc_center_i(
                        arc.shape.start,
                        arc.shape.end,
                        ANGLE_360 - arc_angle,
                    );
                    arc.shape.arc_center = new_center;
                } else if arc_angle == ANGLE_180 {
                    let new_center =
                        calc_arc_center_i(arc.shape.start, arc.shape.end, degrees(179.5));
                    arc.shape.arc_center = new_center;
                }
            }
        } else if has_angles {
            arc.shape.arc_center = center;
            // Older versions stored start-end with an implied winding, but
            // the winding was different between LibEdit and PCBNew.  Since
            // we now use a common class (EDA_SHAPE) for both we need to flip
            // one of them.  LibEdit drew the short straw.
            arc.shape.start = end_point;
            arc.shape.end = start_point;

            let (arc_start, arc_end) = arc.shape.calc_arc_angles();
            let arc_angle = arc_end - arc_start;

            // The arc angle should be <= 180 deg in old libraries.
            // If > 180 we need to swap arc ends (the first choice was not
            // good).
            if arc_angle > ANGLE_180 {
                arc.shape.start = start_point;
                arc.shape.end = end_point;
            }
            // else if arc_angle == ANGLE_180: disabled in the C++ (kept for
            // info only).
        }
        // else: "Setting arc without either midpoint or angles not
        // implemented." (wxFAIL in the C++; the defaults stand).

        Ok(arc)
    }

    /// `parseSymbolBezier()` (`sch_io_kicad_sexpr_parser.cpp:1459`).
    fn parse_symbol_bezier(&mut self) -> Result<SchShape, Error> {
        let mut stroke = default_stroke();
        let mut bezier = SchShape::new(ShapeT::Bezier, SchLayerId::Device, 0, FillT::NoFill);
        bezier.common.unit = self.unit;
        bezier.common.body_style = self.body_style;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            bezier.common.private = true;
            token = self.next_tok()?;
        }

        while token != Token::Right {
            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Pts) => {
                    let mut ii = 0;

                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token != Token::Left {
                            return Err(self.expecting_tok(Token::Left));
                        }

                        if self.next_tok()? != kw(K::Xy) {
                            return Err(self.expecting("xy"));
                        }

                        match ii {
                            0 => bezier.shape.start = self.parse_xy(true)?,
                            1 => bezier.shape.bezier_c1 = self.parse_xy(true)?,
                            2 => bezier.shape.bezier_c2 = self.parse_xy(true)?,
                            3 => bezier.shape.end = self.parse_xy(true)?,
                            _ => return Err(self.unexpected("control point")),
                        }

                        self.need_right()?;
                        ii += 1;
                    }
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    bezier.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    bezier.shape.fill = fill.fill_type;
                    bezier.shape.fill_color = fill.color;
                }
                _ => return Err(self.expecting("pts, stroke, or fill")),
            }

            token = self.next_tok()?;
        }

        // NOTE(kicad parity): `RebuildBezierToSegmentsPointsList( m_maxError )`
        // computes a render cache; not ported.

        Ok(bezier)
    }

    /// `parseSymbolCircle()` (`sch_io_kicad_sexpr_parser.cpp:1540`).
    fn parse_symbol_circle(&mut self) -> Result<SchShape, Error> {
        let mut center = Vector2I::new(0, 0);
        let mut radius = 1; // defaulting to 0 could result in troublesome math…
        let mut stroke = default_stroke();

        let mut circle = SchShape::new(ShapeT::Circle, SchLayerId::Device, 0, FillT::NoFill);
        circle.common.unit = self.unit;
        circle.common.body_style = self.body_style;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            circle.common.private = true;
            token = self.next_tok()?;
        }

        while token != Token::Right {
            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Center) => {
                    center = self.parse_xy(true)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Radius) => {
                    radius = self.parse_internal_units("radius length")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    circle.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    circle.shape.fill = fill.fill_type;
                    circle.shape.fill_color = fill.color;
                }
                _ => return Err(self.expecting("center, radius, stroke, or fill")),
            }

            token = self.next_tok()?;
        }

        circle.shape.start = center;
        circle.shape.end = Vector2I::new(center.x + radius, center.y);

        Ok(circle)
    }

    /// `parseSymbolEllipse()` (`sch_io_kicad_sexpr_parser.cpp:1606`).
    fn parse_symbol_ellipse(&mut self) -> Result<SchShape, Error> {
        let mut ellipse = SchShape::new(ShapeT::Ellipse, SchLayerId::Device, 0, FillT::NoFill);
        ellipse.common.unit = self.unit;
        ellipse.common.body_style = self.body_style;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            ellipse.common.private = true;
            token = self.next_tok()?;
        }

        self.parse_ellipse_body(&mut ellipse, false, false, token)?;
        Ok(ellipse)
    }

    /// `parseSymbolEllipseArc()` (`sch_io_kicad_sexpr_parser.cpp:1628`).
    fn parse_symbol_ellipse_arc(&mut self) -> Result<SchShape, Error> {
        let mut arc = SchShape::new(ShapeT::EllipseArc, SchLayerId::Device, 0, FillT::NoFill);
        arc.common.unit = self.unit;
        arc.common.body_style = self.body_style;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            arc.common.private = true;
            token = self.next_tok()?;
        }

        self.parse_ellipse_body(&mut arc, true, false, token)?;
        Ok(arc)
    }

    /// `parseEllipseBody( SCH_SHAPE*, bool aIsArc, bool aIsSchematic, T )`
    /// (`sch_io_kicad_sexpr_parser.cpp:4795`).
    ///
    /// NOTE(kicad parity): `EDA_SHAPE`'s ellipse payload is not part of the
    /// ported model (ellipses are converted to beziers on save and never
    /// appear in released files); the geometry values are consumed and
    /// dropped, matching the kicad-pcb port.
    pub(crate) fn parse_ellipse_body(
        &mut self,
        shape: &mut SchShape,
        is_arc: bool,
        is_schematic: bool,
        first_tok: Tok,
    ) -> Result<(), Error> {
        let mut stroke = default_stroke();
        let mut token = first_tok;

        while token != Token::Right {
            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Center) => {
                    // Symbol parsers called parseXY( true ); sch parsers used
                    // the default.
                    self.parse_xy(!is_schematic)?;
                    self.need_right()?;
                }
                Token::Keyword(K::MajorRadius) => {
                    self.parse_internal_units("major radius")?;
                    self.need_right()?;
                }
                Token::Keyword(K::MinorRadius) => {
                    self.parse_internal_units("minor radius")?;
                    self.need_right()?;
                }
                Token::Keyword(K::RotationAngle) => {
                    self.parse_double("rotation angle")?;
                    self.need_right()?;
                }
                Token::Keyword(K::StartAngle) => {
                    if !is_arc {
                        return Err(self.expecting("start_angle only valid inside ellipse_arc"));
                    }
                    self.parse_double("start angle")?;
                    self.need_right()?;
                }
                Token::Keyword(K::EndAngle) => {
                    if !is_arc {
                        return Err(self.expecting("end_angle only valid inside ellipse_arc"));
                    }
                    self.parse_double("end angle")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    shape.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    shape.shape.fill = fill.fill_type;
                    shape.shape.fill_color = fill.color;
                    if is_schematic {
                        crate::sch_io_kicad_sexpr_parser::schematic_items::fixup_sch_fill_mode(
                            shape,
                        );
                    }
                }
                Token::Keyword(K::Uuid) => {
                    if !is_schematic {
                        return Err(self.expecting("uuid only valid in schematic context"));
                    }
                    self.need_symbol()?;
                    // NOTE(kicad parity): plain KIID( FromUTF8() ) here, not
                    // parseKIID() — no dedup.
                    shape.common.uuid = kicad_core::kiid::Kiid::from_string(self.cur_text());
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    if !is_schematic {
                        return Err(self.expecting("locked only valid in schematic context"));
                    }
                    shape.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => {
                    return Err(self.expecting(
                        "center, major_radius, minor_radius, rotation_angle, start_angle, \
                         end_angle, stroke, fill, uuid, or locked",
                    ))
                }
            }

            token = self.next_tok()?;
        }

        Ok(())
    }

    /// `parseSymbolPin()` (`sch_io_kicad_sexpr_parser.cpp:1650`).
    fn parse_symbol_pin(&mut self) -> Result<SchPin, Error> {
        let mut pin = SchPin::new_lib_pin();
        pin.common.unit = self.unit;
        pin.common.body_style = self.body_style;

        // Pin electrical type.
        let token = self.next_tok()?;
        pin.pin_type = self.parse_pin_type(token)?;

        // Pin shape.
        let token = self.next_tok()?;
        pin.shape = self.parse_pin_shape(token)?;

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            // Pre-20241004 format (bare 'hide' keyword).
            if token == kw(K::Hide) {
                pin.hidden = Some(true);
                continue;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::At) => {
                    pin.position = self.parse_xy(true)?;

                    match self.parse_int("pin orientation")? {
                        0 => pin.orientation = PinOrientation::Right,
                        90 => pin.orientation = PinOrientation::Up,
                        180 => pin.orientation = PinOrientation::Left,
                        270 => pin.orientation = PinOrientation::Down,
                        _ => return Err(self.expecting("0, 90, 180, or 270")),
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::Length) => {
                    pin.length = Some(self.parse_internal_units("pin length")?);
                    self.need_right()?;
                }
                Token::Keyword(K::Hide) => {
                    pin.hidden = Some(self.parse_bool()?);
                    self.need_right()?;
                }
                Token::Keyword(K::Name) => {
                    let token = self.next_tok()?;

                    if !token.is_symbol() {
                        return Err(self.parse_error("Invalid pin name"));
                    }

                    if self.required_version < 20250318 && self.cur_text() == "~" {
                        pin.set_name("");
                    } else if self.required_version < 20210606 {
                        pin.set_name(&convert_to_new_overbar_notation(&self.from_utf8()));
                    } else {
                        pin.set_name(&self.from_utf8());
                    }

                    let token = self.next_tok()?;

                    if token != Token::Right {
                        let token = self.next_tok()?;

                        if token == kw(K::Effects) {
                            // The EDA_TEXT font effects formatting is used so
                            // use an EDA_TEXT object so duplicate parsing is
                            // not required.
                            let mut text = EdaText::new(&SCH_IU_SCALE);
                            self.parse_eda_text(&mut text, true, false)?;
                            pin.name_text_size = Some(text.attrs.size.y);
                            self.need_right()?;
                        } else {
                            return Err(self.expecting("effects"));
                        }
                    }
                }
                Token::Keyword(K::Number) => {
                    let token = self.next_tok()?;

                    if !token.is_symbol() {
                        return Err(self.parse_error("Invalid pin number"));
                    }

                    if self.required_version < 20250318 && self.cur_text() == "~" {
                        pin.set_number("");
                    } else if self.required_version < 20210606 {
                        pin.set_number(&convert_to_new_overbar_notation(&self.from_utf8()));
                    } else {
                        pin.set_number(&self.from_utf8());
                    }

                    let token = self.next_tok()?;

                    if token != Token::Right {
                        let token = self.next_tok()?;

                        if token == kw(K::Effects) {
                            let mut text = EdaText::new(&SCH_IU_SCALE);
                            self.parse_eda_text(&mut text, false, false)?;
                            pin.num_text_size = Some(text.attrs.size.y);
                            self.need_right()?;
                        } else {
                            return Err(self.expecting("effects"));
                        }
                    }
                }
                Token::Keyword(K::Alternate) => {
                    let token = self.next_tok()?;

                    if !token.is_symbol() {
                        return Err(self.parse_error("Invalid alternate pin name"));
                    }

                    let name = self.from_utf8();

                    let token = self.next_tok()?;
                    let pin_type = self.parse_pin_type(token)?;

                    let token = self.next_tok()?;
                    let shape = self.parse_pin_shape(token)?;

                    pin.alternates.insert(
                        name.clone(),
                        PinAlt {
                            name,
                            shape,
                            pin_type,
                        },
                    );

                    self.need_right()?;
                }
                _ => return Err(self.expecting("at, name, number, hide, length, or alternate")),
            }
        }

        Ok(pin)
    }

    /// The `parseType` lambda in `parseSymbolPin`.
    fn parse_pin_type(&self, token: Tok) -> Result<ElectricalPinType, Error> {
        Ok(match token {
            Token::Keyword(K::Input) => ElectricalPinType::Input,
            Token::Keyword(K::Output) => ElectricalPinType::Output,
            Token::Keyword(K::Bidirectional) => ElectricalPinType::Bidi,
            Token::Keyword(K::TriState) => ElectricalPinType::Tristate,
            Token::Keyword(K::Passive) => ElectricalPinType::Passive,
            Token::Keyword(K::Unspecified) => ElectricalPinType::Unspecified,
            Token::Keyword(K::PowerIn) => ElectricalPinType::PowerIn,
            Token::Keyword(K::PowerOut) => ElectricalPinType::PowerOut,
            Token::Keyword(K::OpenCollector) => ElectricalPinType::OpenCollector,
            Token::Keyword(K::OpenEmitter) => ElectricalPinType::OpenEmitter,
            Token::Keyword(K::Unconnected) | Token::Keyword(K::NoConnect) => {
                ElectricalPinType::Nc
            }
            Token::Keyword(K::Free) => ElectricalPinType::Nic,
            _ => {
                return Err(self.expecting(
                    "input, output, bidirectional, tri_state, passive, unspecified, power_in, \
                     power_out, open_collector, open_emitter, free or no_connect",
                ))
            }
        })
    }

    /// The `parseShape` lambda in `parseSymbolPin`.
    fn parse_pin_shape(&self, token: Tok) -> Result<GraphicPinShape, Error> {
        Ok(match token {
            Token::Keyword(K::Line) => GraphicPinShape::Line,
            Token::Keyword(K::Inverted) => GraphicPinShape::Inverted,
            Token::Keyword(K::Clock) => GraphicPinShape::Clock,
            Token::Keyword(K::InvertedClock) => GraphicPinShape::InvertedClock,
            Token::Keyword(K::InputLow) => GraphicPinShape::InputLow,
            Token::Keyword(K::ClockLow) => GraphicPinShape::ClockLow,
            Token::Keyword(K::OutputLow) => GraphicPinShape::OutputLow,
            Token::Keyword(K::EdgeClockHigh) => GraphicPinShape::FallingEdgeClock,
            Token::Keyword(K::NonLogic) => GraphicPinShape::Nonlogic,
            _ => {
                return Err(self.expecting(
                    "line, inverted, clock, inverted_clock, input_low, clock_low, output_low, \
                     edge_clock_high, non_logic",
                ))
            }
        })
    }

    /// `parseSymbolPolyLine()` (`sch_io_kicad_sexpr_parser.cpp:1874`).
    fn parse_symbol_poly_line(&mut self) -> Result<SchShape, Error> {
        let mut stroke = default_stroke();
        let mut poly = SchShape::new(ShapeT::Poly, SchLayerId::Device, 0, FillT::NoFill);
        poly.common.unit = self.unit;
        poly.common.body_style = self.body_style;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            poly.common.private = true;
            token = self.next_tok()?;
        }

        while token != Token::Right {
            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Pts) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    if self.next_tok()? != kw(K::Xy) {
                        return Err(self.expecting("xy"));
                    }

                    let pt = self.parse_xy(true)?;
                    add_poly_point(&mut poly, pt);

                    self.need_right()?;
                },
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    poly.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    poly.shape.fill = fill.fill_type;
                    poly.shape.fill_color = fill.color;
                }
                _ => return Err(self.expecting("pts, stroke, or fill")),
            }

            token = self.next_tok()?;
        }

        Ok(poly)
    }

    /// `parseSymbolRectangle()` (`sch_io_kicad_sexpr_parser.cpp:1942`).
    fn parse_symbol_rectangle(&mut self) -> Result<SchShape, Error> {
        let mut stroke = default_stroke();
        let mut rectangle = SchShape::new(ShapeT::Rectangle, SchLayerId::Device, 0, FillT::NoFill);
        rectangle.common.unit = self.unit;
        rectangle.common.body_style = self.body_style;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            rectangle.common.private = true;
            token = self.next_tok()?;
        }

        while token != Token::Right {
            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Start) => {
                    let pos = self.parse_xy(true)?;
                    set_shape_position(&mut rectangle, pos);
                    self.need_right()?;
                }
                Token::Keyword(K::End) => {
                    rectangle.shape.end = self.parse_xy(true)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Radius) => {
                    let radius = self.parse_double("corner radius")? * SCH_IU_SCALE.iu_per_mm;
                    set_corner_radius(&mut rectangle, radius as i32);
                    self.need_right()?;
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    rectangle.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    rectangle.shape.fill = fill.fill_type;
                    rectangle.shape.fill_color = fill.color;
                }
                _ => return Err(self.expecting("start, end, stroke, or fill")),
            }

            token = self.next_tok()?;
        }

        Ok(rectangle)
    }

    /// `parseSymbolText()` (`sch_io_kicad_sexpr_parser.cpp:2007`).
    fn parse_symbol_text(&mut self) -> Result<DrawItemOrField, Error> {
        let mut text = SchText::new(Vector2I::new(0, 0), "", SchLayerId::Device);
        text.common.unit = self.unit;
        text.common.body_style = self.body_style;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            text.common.private = true;
            token = self.next_tok()?;
        }

        if !token.is_symbol() {
            return Err(self.parse_error("Invalid text string"));
        }

        text.text.text = self.from_utf8();

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::At) => {
                    text.text.pos = self.parse_xy(true)?;
                    // Yes, LIB_TEXT is really decidegrees even though all
                    // the others are degrees. :(
                    text.text.attrs.angle =
                        EdaAngle::from_tenths_of_a_degree(self.parse_double("text angle")?);
                    self.need_right()?;
                }
                Token::Keyword(K::Effects) => {
                    let mut eda_text =
                        std::mem::replace(&mut text.text, EdaText::new(&SCH_IU_SCALE));
                    self.parse_eda_text(&mut eda_text, true, true)?;
                    text.text = eda_text;
                }
                _ => return Err(self.expecting("at or effects")),
            }
        }

        // Convert hidden symbol text (which is no longer supported) into a
        // hidden field (`new SCH_FIELD( text.get(), FIELD_T::USER )`).
        if !text.text.visible {
            let mut field = SchField::new(FieldParentKind::Symbol, FieldT::User, "");
            // SCH_ITEM::operator=: layer/unit/bodyStyle/private/locked +
            // fields autoplacement; uuid is NOT copied.
            field.common.layer = text.common.layer;
            field.common.unit = text.common.unit;
            field.common.body_style = text.common.body_style;
            field.common.private = text.common.private;
            field.common.fields_autoplaced = text.common.fields_autoplaced;
            field.common.is_locked = text.common.is_locked;
            // EDA_TEXT::operator=.
            field.text = text.text;

            return Ok(DrawItemOrField::Field(field));
        }

        Ok(DrawItemOrField::Drawing(LibSymbolDrawing::Text(text)))
    }

    /// `parseSymbolTextBox()` (`sch_io_kicad_sexpr_parser.cpp:2067`).
    fn parse_symbol_text_box(&mut self) -> Result<SchTextBox, Error> {
        let mut pos = Vector2I::new(0, 0);
        let mut end = Vector2I::new(0, 0);
        let mut size = Vector2I::new(0, 0);
        let mut stroke = default_stroke();
        let mut found_end = false;
        let mut found_size = false;
        let mut found_margins = false;

        let mut text_box = SchTextBox::new(SchLayerId::Device, 0, FillT::NoFill, "");
        text_box.shape.common.unit = self.unit;
        text_box.shape.common.body_style = self.body_style;

        let mut token = self.next_tok()?;

        if token == kw(K::Private) {
            text_box.shape.common.private = true;
            token = self.next_tok()?;
        }

        if !token.is_symbol() {
            return Err(self.parse_error("Invalid text string"));
        }

        text_box.text.text = self.from_utf8();

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                // Legacy token during 6.99 development; fails to handle
                // angle.
                Token::Keyword(K::Start) => {
                    pos = self.parse_xy(true)?;
                    self.need_right()?;
                }
                // Legacy token during 6.99 development; fails to handle
                // angle.
                Token::Keyword(K::End) => {
                    end = self.parse_xy(true)?;
                    found_end = true;
                    self.need_right()?;
                }
                Token::Keyword(K::At) => {
                    pos = self.parse_xy(true)?;
                    text_box.text.attrs.angle = degrees(self.parse_double("textbox angle")?);
                    self.need_right()?;
                }
                Token::Keyword(K::Size) => {
                    size = self.parse_xy(true)?;
                    found_size = true;
                    self.need_right()?;
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    text_box.shape.shape.stroke = stroke;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    text_box.shape.shape.fill = fill.fill_type;
                    text_box.shape.shape.fill_color = fill.color;
                }
                Token::Keyword(K::Margins) => {
                    let (left, top, right, bottom) = self.parse_margins()?;
                    text_box.margin_left = left;
                    text_box.margin_top = top;
                    text_box.margin_right = right;
                    text_box.margin_bottom = bottom;
                    found_margins = true;
                    self.need_right()?;
                }
                Token::Keyword(K::Effects) => {
                    let mut eda_text =
                        std::mem::replace(&mut text_box.text, EdaText::new(&SCH_IU_SCALE));
                    self.parse_eda_text(&mut eda_text, false, true)?;
                    text_box.text = eda_text;
                }
                _ => return Err(self.expecting("at, size, stroke, fill or effects")),
            }
        }

        text_box.shape.shape.start = pos;

        if found_end {
            text_box.shape.shape.end = end;
        } else if found_size {
            text_box.shape.shape.end = Vector2I::new(pos.x + size.x, pos.y + size.y);
        } else {
            return Err(self.expecting("size"));
        }

        if !found_margins {
            let margin = text_box.legacy_text_margin();
            text_box.margin_left = margin;
            text_box.margin_top = margin;
            text_box.margin_right = margin;
            text_box.margin_bottom = margin;
        }

        Ok(text_box)
    }
}

/// `SCH_SHAPE::AddPoint` (`sch_shape.cpp`) — append a point to the first
/// outline of the poly shape.
pub(crate) fn add_poly_point(poly: &mut SchShape, pt: Vector2I) {
    if poly.shape.poly.outline_count() == 0 {
        poly.shape.poly.new_outline();
    }

    // NOTE(kicad parity): C++ passes aAllowDuplication = true here, so a
    // degenerate polyline whose two points are identical still counts as
    // having 2 points (and is later converted to a zero-length SCH_LINE
    // rather than rejected as "too few points").
    poly.shape.poly.outline_mut(0).append_with_duplication(pt, true);
}

/// `EDA_SHAPE::setPosition` for non-arc shapes: move so position == aPos.
/// For freshly-constructed shapes (start == end == origin) this just sets
/// both points relative to the delta.
pub(crate) fn set_shape_position(shape: &mut SchShape, pos: Vector2I) {
    let delta = Vector2I::new(pos.x - shape.shape.start.x, pos.y - shape.shape.start.y);
    shape.shape.start = pos;
    shape.shape.end = Vector2I::new(shape.shape.end.x + delta.x, shape.shape.end.y + delta.y);
}

/// `EDA_SHAPE::SetCornerRadius( int )` (`eda_shape.cpp:585`): clamped to
/// half the smaller rectangle dimension.
pub(crate) fn set_corner_radius(shape: &mut SchShape, radius: i32) {
    if shape.shape.shape == ShapeT::Rectangle {
        let width = (shape.shape.end.x - shape.shape.start.x).abs();
        let height = (shape.shape.end.y - shape.shape.start.y).abs();
        let max_radius = std::cmp::min(width, height) / 2;

        shape.shape.corner_radius = radius.clamp(0, max_radius);
    } else {
        shape.shape.corner_radius = radius;
    }
}

/// The implicit `VECTOR2I CalcArcCenter( VECTOR2I, VECTOR2I, EDA_ANGLE )`
/// conversion chain used by the legacy arc fixups.
pub(crate) fn calc_arc_center_i(start: Vector2I, end: Vector2I, angle: EdaAngle) -> Vector2I {
    let c = calc_arc_center_from_angle(Vector2D::from(start), Vector2D::from(end), angle);
    Vector2I::new(kiround(c.x), kiround(c.y))
}
