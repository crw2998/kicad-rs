//! `ParseSchematic` and the schematic-level parsers
//! (`sch_io_kicad_sexpr_parser.cpp:2592-3187` and `3190-4119`,
//! `5409-5709`): the top-level loop, symbols, sheets, images, instance
//! tables, bus aliases, net chains and groups.

use kicad_core::kiid::{Kiid, KiidPath};
use kicad_eda::{LibId, PageInfo, TitleBlock};
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::Token;

use crate::bus_alias::BusAlias;
use crate::sch_bitmap::SchBitmap;
use crate::sch_field::find_field_by_id;
use crate::sch_group::SchGroup;
use crate::sch_item::AutoplaceAlgo;
use crate::sch_line::SchLine;
use crate::sch_screen::{SchItem, SchNetChain, SchematicFile};
use crate::sch_sheet::{SchSheet, SchSheetInstance};
use crate::sch_symbol::{PassthroughMode, SchSymbol, SchSymbolInstance, SchVariant};
use crate::symbol::symbol_orientation::{SYM_MIRROR_X, SYM_MIRROR_Y};
use crate::sch_file_versions::SEXPR_SCHEMATIC_FILE_VERSION;
use crate::sch_pin::SchPin;
use crate::template_fieldnames::FieldT;
use crate::transform::Transform;
use crate::layer_ids::SchLayerId;

use super::schematic_items::SchFieldParent;
use super::string_utils::convert_to_new_overbar_notation;
use super::{base64_decode, kw, GroupInfo, SchIoKicadSexprParser, K};

/// `SIM_LEGACY_ENABLE_FIELD_V7` (`sim/sim_model.h:60`).
const SIM_LEGACY_ENABLE_FIELD_V7: &str = "Sim.Enable";
/// `SIM_LEGACY_ENABLE_FIELD` (`sim/sim_model.h:64`).
const SIM_LEGACY_ENABLE_FIELD: &str = "Spice_Netlist_Enabled";

impl SchIoKicadSexprParser<'_> {
    /// `ParseSchematic( SCH_SHEET*, bool, int )`
    /// (`sch_io_kicad_sexpr_parser.cpp:2776`) — full-file mode only (the
    /// copyable-only clipboard mode is not ported).
    pub fn parse_schematic(&mut self) -> Result<SchematicFile, Error> {
        let mut file = SchematicFile {
            generator: String::new(),
            ..SchematicFile::default()
        };

        let mut file_has_uuid = false;

        self.need_left()?;
        self.next_tok()?;

        if self.cur_tok() != kw(K::KicadSch) {
            return Err(self.expecting("kicad_sch"));
        }

        self.parse_header(K::KicadSch, SEXPR_SCHEMATIC_FILE_VERSION)?;
        file.version = self.required_version;

        // Prior to this, bar was a valid string char for unquoted strings.
        self.lexer.set_knows_bar(self.required_version >= 20240620);

        // Prior to schematic file version 20210406, schematics did not have
        // UUIDs so we need to generate one for the root schematic for
        // instance paths.
        if self.required_version < 20210406 {
            self.root_uuid = file.uuid;
        }

        // Prior to version 20231120, generator_version was not present, so
        // check the date here.
        if self.required_version < 20231120 {
            self.check_version(SEXPR_SCHEMATIC_FILE_VERSION)?;
        }

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            let mut token = self.next_tok()?;

            if token == kw(K::Page) && self.required_version <= 20200506 {
                token = kw(K::Paper);
            }

            match token {
                Token::Keyword(K::Group) => self.parse_group()?,
                Token::Keyword(K::Generator) => {
                    // (generator "genname"); the C++ doesn't care about it,
                    // the file model keeps it.
                    self.need_symbol()?;
                    file.generator = self.from_utf8();
                    self.need_right()?;
                }
                Token::Keyword(K::Host) => {
                    // (host eeschema ["5.99"]); old version of generator
                    // token.
                    self.need_symbol()?;
                    file.generator = self.from_utf8();

                    // Really old versions also included a host version.
                    if self.required_version < 20200827 {
                        self.need_symbol()?;
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::GeneratorVersion) => {
                    self.next_tok()?;
                    self.generator_version = self.from_utf8();
                    file.generator_version = self.generator_version.clone();
                    self.need_right()?;
                    self.check_version(SEXPR_SCHEMATIC_FILE_VERSION)?;
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    file.uuid = self.parse_kiid();

                    // Set the root sheet UUID with the schematic file UUID
                    // (this parser always loads the file as the root sheet).
                    self.root_uuid = file.uuid;
                    file_has_uuid = true;

                    self.need_right()?;
                }
                Token::Keyword(K::Paper) => {
                    let mut page_info = PageInfo::default();
                    self.parse_page_info(&mut page_info)?;
                    file.paper = page_info;
                }
                Token::Keyword(K::Page) => {
                    // Only saved for top-level sniffing in KiCad Manager
                    // frame and other external tool usage with flat
                    // hierarchies.
                    self.need_symbol_or_number()?;
                    self.need_symbol_or_number()?;
                    self.need_right()?;
                }
                Token::Keyword(K::TitleBlock) => {
                    let mut tb = TitleBlock::default();
                    self.parse_title_block(&mut tb)?;
                    file.title_block = tb;
                }
                Token::Keyword(K::LibSymbols) => {
                    // Dummy map.  No derived symbols are allowed in the
                    // library cache.
                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token != Token::Left {
                            return Err(self.expecting_tok(Token::Left));
                        }

                        match self.next_tok()? {
                            Token::Keyword(K::Symbol) => {
                                self.unit = 1;
                                self.body_style = 1;
                                let symbol = self.parse_lib_symbol()?;
                                // SCH_SCREEN::AddLibSymbol — keyed by
                                // `GetLibId().Format()` (the full
                                // "Library:Item" string, `sch_screen.cpp:
                                // 1452`); later duplicates replace earlier
                                // ones.
                                let name = symbol.lib_id.format();
                                if let Some(existing) =
                                    file.lib_symbols.iter_mut().find(|(n, _)| *n == name)
                                {
                                    existing.1 = symbol;
                                } else {
                                    file.lib_symbols.push((name, symbol));
                                }
                            }
                            _ => return Err(self.expecting("symbol")),
                        }
                    }
                }
                Token::Keyword(K::Symbol) => {
                    let symbol = self.parse_schematic_symbol()?;
                    file.items.push(SchItem::Symbol(Box::new(symbol)));
                }
                Token::Keyword(K::Image) => {
                    let image = self.parse_image()?;
                    file.items.push(SchItem::Bitmap(image));
                }
                Token::Keyword(K::Sheet) => {
                    let sheet = self.parse_sheet()?;
                    file.items.push(SchItem::Sheet(sheet));
                }
                Token::Keyword(K::Junction) => {
                    file.items.push(SchItem::Junction(self.parse_junction()?));
                }
                Token::Keyword(K::NoConnect) => {
                    file.items
                        .push(SchItem::NoConnect(self.parse_no_connect()?));
                }
                Token::Keyword(K::BusEntry) => {
                    file.items.push(SchItem::BusEntry(self.parse_bus_entry()?));
                }
                Token::Keyword(K::Polyline) => {
                    // The polyline keyword is used in eeschema both for
                    // SCH_SHAPE and SCH_LINE items: keep SCH_SHAPE for a
                    // polygon and convert to SCH_LINE when the item has only
                    // 2 corners.
                    let poly = self.parse_sch_poly_line()?;

                    let point_count = if poly.shape.poly.outline_count() > 0 {
                        poly.shape.poly.outline(0).point_count()
                    } else {
                        0
                    };

                    if point_count < 2 {
                        return Err(self.parse_error("Schematic polyline has too few points"));
                    } else if point_count > 2 {
                        file.items.push(SchItem::Shape(poly));
                    } else {
                        // For SCH_SHAPE having only 2 points, this is an
                        // "old" SCH_LINE entity, so convert it.
                        let outline = poly.shape.poly.outline(0);
                        let mut line =
                            SchLine::new(kicad_math::vector2d::Vector2I::new(0, 0), SchLayerId::Notes);
                        line.start = outline.cpoint(0);
                        line.end = outline.cpoint(1);
                        line.stroke = poly.shape.stroke;
                        line.common.is_locked = poly.common.is_locked;
                        line.common.uuid = poly.common.uuid;

                        file.items.push(SchItem::Line(line));
                    }
                }
                Token::Keyword(K::Bus) | Token::Keyword(K::Wire) => {
                    file.items.push(SchItem::Line(self.parse_line()?));
                }
                Token::Keyword(K::Arc) => {
                    file.items.push(SchItem::Shape(self.parse_sch_arc()?));
                }
                Token::Keyword(K::Circle) => {
                    file.items.push(SchItem::Shape(self.parse_sch_circle()?));
                }
                Token::Keyword(K::Rectangle) => {
                    file.items
                        .push(SchItem::Shape(self.parse_sch_rectangle()?));
                }
                Token::Keyword(K::Bezier) => {
                    file.items.push(SchItem::Shape(self.parse_sch_bezier()?));
                }
                Token::Keyword(K::Ellipse) => {
                    file.items.push(SchItem::Shape(self.parse_sch_ellipse()?));
                }
                Token::Keyword(K::EllipseArc) => {
                    file.items
                        .push(SchItem::Shape(self.parse_sch_ellipse_arc()?));
                }
                Token::Keyword(K::RuleArea) => {
                    file.items
                        .push(SchItem::RuleArea(self.parse_sch_rule_area()?));
                }
                // netclass_flag was present only during early development of
                // 7.0.
                Token::Keyword(
                    K::NetclassFlag
                    | K::Text
                    | K::Label
                    | K::GlobalLabel
                    | K::HierarchicalLabel
                    | K::DirectiveLabel,
                ) => {
                    let item = self.parse_sch_text()?;
                    file.items.push(item);
                }
                Token::Keyword(K::NetChain) => {
                    let chain = self.parse_sch_net_chain()?;
                    file.net_chains.push(chain);
                }
                Token::Keyword(K::TextBox) => {
                    file.items.push(SchItem::TextBox(self.parse_sch_text_box()?));
                }
                Token::Keyword(K::Table) => {
                    file.items.push(SchItem::Table(self.parse_sch_table()?));
                }
                Token::Keyword(K::SheetInstances) => {
                    self.parse_sch_sheet_instances(&mut file)?;
                }
                Token::Keyword(K::SymbolInstances) => {
                    self.parse_sch_symbol_instances(&mut file)?;
                }
                Token::Keyword(K::BusAlias) => {
                    self.parse_bus_alias(&mut file)?;
                }
                Token::Keyword(K::EmbeddedFonts) => {
                    file.embedded_files.embed_fonts = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::EmbeddedFiles) => {
                    match crate::embedded_files_parser::parse_embedded(
                        &mut self.lexer,
                        &mut file.embedded_files,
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
                        "arc, bezier, bitmap, bus, bus_alias, bus_entry, circle, class_label, \
                         directive_label, ellipse, ellipse_arc, embedded_fonts, embedded_files, \
                         global_label, hierarchical_label, image, junction, lib_symbols, \
                         netclass_flag, no_connect, polyline, rectangle, rule_area, sheet, \
                         sheet_instances, signal, symbol, symbol_instances, table, text, \
                         text_box, title_block, uuid, wire",
                    ))
                }
            }
        }

        // Older s-expression schematics may not have a UUID so use the one
        // automatically generated as the virtual root sheet UUID.
        if !file_has_uuid {
            self.root_uuid = file.uuid;
        }

        // SCH_SCREEN::UpdateLocalLibSymbolLinks() (`sch_screen.cpp:873`):
        // resolve each placed symbol's library symbol from the lib_symbols
        // cache by its schematic library symbol name.
        for item in &mut file.items {
            if let SchItem::Symbol(symbol) = item {
                // GetSchSymbolLibraryName(): m_schLibSymbolName when set,
                // else the LIB_ID.
                let lookup_name = if !symbol.sch_lib_symbol_name.is_empty() {
                    symbol.sch_lib_symbol_name.clone()
                } else {
                    symbol.lib_id.format()
                };

                symbol.lib_symbol = file
                    .lib_symbols
                    .iter()
                    .find(|(n, _)| *n == lookup_name)
                    .map(|(_, s)| Box::new(s.clone()));
            }
        }

        // SCH_SCREEN::FixupEmbeddedData() (`sch_screen.cpp:1466`): refresh
        // the lib symbols' embedded files from the schematic-level store.
        for (_, lib_symbol) in &mut file.lib_symbols {
            for embedded in &mut lib_symbol.embedded_files.files {
                if let Some(schematic_file) = file
                    .embedded_files
                    .files
                    .iter()
                    .find(|f| f.name == embedded.name)
                {
                    embedded.compressed_encoded_data =
                        schematic_file.compressed_encoded_data.clone();
                    embedded.data_hash = schematic_file.data_hash.clone();
                }
            }
        }

        self.resolve_groups(&mut file);

        // NOTE(kicad parity): the C++ then resolves embedded fonts via
        // fontconfig (rendering concern; not ported).

        if self.required_version < 20200828 {
            set_legacy_symbol_instance_data(&mut file);
        }

        Ok(file)
    }

    /// `parseSchematicSymbol()` (`sch_io_kicad_sexpr_parser.cpp:3190`).
    pub(crate) fn parse_schematic_symbol(&mut self) -> Result<SchSymbol, Error> {
        let mut symbol = SchSymbol::new();
        let mut lib_name = String::new();

        // We'll reset this if we find a fields_autoplaced token.
        symbol.common.fields_autoplaced = AutoplaceAlgo::None;

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::LibName) => {
                    let token = self.next_tok()?;

                    if !token.is_symbol() {
                        return Err(self.parse_error("Invalid symbol library name"));
                    }

                    // Some symbol LIB_IDs or lib_name have the '/' character
                    // escaped which can break symbol links.
                    lib_name = self.from_utf8().replace("{slash}", "/");

                    self.need_right()?;
                }
                Token::Keyword(K::LibId) => {
                    let token = self.next_tok()?;

                    if !token.is_symbol() && !token.is_number() {
                        return Err(self.expecting("symbol|number"));
                    }

                    let name = self.from_utf8().replace("{slash}", "/");

                    let lib_id = match LibId::parse(&name) {
                        Ok(id) => id,
                        Err(bad_pos) => {
                            if name.chars().count() > bad_pos {
                                let bad_char = name.chars().nth(bad_pos).unwrap_or('?');
                                return Err(self.parse_error(format!(
                                    "Symbol {name} contains invalid character '{bad_char}'"
                                )));
                            }

                            return Err(self.parse_error("Invalid symbol library ID"));
                        }
                    };

                    symbol.lib_id = lib_id;
                    self.need_right()?;
                }
                Token::Keyword(K::At) => {
                    symbol.pos = self.parse_xy(false)?;

                    let transform = match self.parse_double("symbol orientation")? as i32 {
                        0 => Transform::default(),
                        90 => Transform::new(0, 1, -1, 0),
                        180 => Transform::new(-1, 0, 0, -1),
                        270 => Transform::new(0, -1, 1, 0),
                        _ => return Err(self.expecting("0, 90, 180, or 270")),
                    };

                    symbol.symbol.transform = transform;
                    self.need_right()?;
                }
                Token::Keyword(K::Mirror) => {
                    match self.next_tok()? {
                        Token::Keyword(K::X) => symbol.set_orientation(SYM_MIRROR_X),
                        Token::Keyword(K::Y) => symbol.set_orientation(SYM_MIRROR_Y),
                        _ => return Err(self.expecting("x or y")),
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::Unit) => {
                    symbol.common.unit = self.parse_int("symbol unit")?;
                    self.need_right()?;
                }
                // `convert` is the legacy token.
                Token::Keyword(K::Convert) | Token::Keyword(K::BodyStyle) => {
                    symbol.common.body_style = self.parse_int("symbol body style")?;
                    self.need_right()?;
                }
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
                Token::Keyword(K::Dnp) => {
                    symbol.symbol.dnp = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    symbol.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Passthrough) => {
                    // (passthrough default|block|force)
                    let t = self.next_tok()?;

                    if !t.is_symbol() {
                        return Err(self.expecting("default, block or force"));
                    }

                    let mode = self.from_utf8();

                    if mode.eq_ignore_ascii_case("default") {
                        symbol.passthrough_mode = PassthroughMode::Default;
                    } else if mode.eq_ignore_ascii_case("block") {
                        symbol.passthrough_mode = PassthroughMode::Block;
                    } else if mode.eq_ignore_ascii_case("force") {
                        symbol.passthrough_mode = PassthroughMode::Force;
                    } else {
                        return Err(self.expecting("default, block or force"));
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::FieldsAutoplaced) => {
                    if self.parse_maybe_absent_bool(true)? {
                        symbol.common.fields_autoplaced = AutoplaceAlgo::Auto;
                    }
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    symbol.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::DefaultInstance) => {
                    // The parsed reference and unit are discarded; only the
                    // value and footprint fields are applied (the C++ parses
                    // them into a local `defaultInstance` that is never
                    // used).
                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token != Token::Left {
                            return Err(self.expecting_tok(Token::Left));
                        }

                        match self.next_tok()? {
                            Token::Keyword(K::Reference) => {
                                self.need_symbol()?;
                                self.need_right()?;
                            }
                            Token::Keyword(K::Unit) => {
                                self.parse_int("symbol unit")?;
                                self.need_right()?;
                            }
                            Token::Keyword(K::Value) => {
                                self.need_symbol()?;
                                let value = self.legacy_tilde_value();
                                if let Some(field) = symbol.field_mut(FieldT::Value) {
                                    field.set_text(&value);
                                }
                                self.need_right()?;
                            }
                            Token::Keyword(K::Footprint) => {
                                self.need_symbol()?;
                                let value = self.legacy_tilde_value();
                                if let Some(field) = symbol.field_mut(FieldT::Footprint) {
                                    field.set_text(&value);
                                }
                                self.need_right()?;
                            }
                            _ => return Err(self.expecting("reference, unit, value or footprint")),
                        }
                    }
                }
                Token::Keyword(K::Instances) => {
                    self.parse_symbol_instances_section(&mut symbol)?;
                }
                Token::Keyword(K::Property) => {
                    // The field parent symbol must be set and its
                    // orientation must be set before the field positions are
                    // set.
                    let next_ordinal = symbol.next_field_ordinal();
                    let field = self.parse_sch_field(SchFieldParent::Symbol, next_ordinal)?;

                    // Exclude from simulation used to be managed by a
                    // Sim.Enable field set to "0" when simulation was
                    // disabled.
                    if field.get_canonical_name() == SIM_LEGACY_ENABLE_FIELD_V7 {
                        symbol.symbol.excluded_from_sim = field.text.text == "0";
                        continue;
                    }

                    // Even longer ago, we had a "Spice_Netlist_Enabled"
                    // field.
                    if field.get_canonical_name() == SIM_LEGACY_ENABLE_FIELD {
                        symbol.symbol.excluded_from_sim = field.text.text == "N";
                        continue;
                    }

                    let is_reference = field.id == FieldT::Reference;

                    let existing = if field.is_mandatory() {
                        symbol.fields.iter_mut().find(|f| f.id == field.id)
                    } else {
                        let name = field.get_name(true);
                        symbol.fields.iter_mut().find(|f| f.get_name(true) == name)
                    };

                    if let Some(existing) = existing {
                        *existing = field;
                    } else {
                        symbol.fields.push(field);
                    }

                    if is_reference {
                        symbol.update_prefix();
                    }
                }
                Token::Keyword(K::Pin) => {
                    // Read an alternate pin designation.
                    let mut uuid = Kiid::nil();
                    let mut alt = String::new();

                    self.need_symbol()?;
                    let number = self.from_utf8();

                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token != Token::Left {
                            return Err(self.expecting_tok(Token::Left));
                        }

                        match self.next_tok()? {
                            Token::Keyword(K::Alternate) => {
                                self.need_symbol()?;
                                alt = self.from_utf8();
                                self.need_right()?;
                            }
                            Token::Keyword(K::Uuid) => {
                                self.need_symbol()?;

                                // First version to write out pin uuids
                                // accidentally wrote out the symbol's uuid
                                // for each pin, so ignore uuids coming from
                                // that version.
                                if self.required_version >= 20210126 {
                                    uuid = self.parse_kiid();
                                }

                                self.need_right()?;
                            }
                            _ => return Err(self.expecting("alternate or uuid")),
                        }
                    }

                    symbol.pins.push(SchPin::new_symbol_pin(&number, &alt, uuid));
                }
                _ => {
                    return Err(self.expecting(
                        "lib_id, lib_name, at, mirror, uuid, exclude_from_sim, on_board, in_bom, \
                         dnp, passthrough, default_instance, property, pin, or instances",
                    ))
                }
            }
        }

        if !lib_name.is_empty() && symbol.lib_id.format() != lib_name {
            symbol.sch_lib_symbol_name = lib_name;
        }

        Ok(symbol)
    }

    /// The pre-20250318 `"~"` empty-value convention shared by several value
    /// readers.
    fn legacy_tilde_value(&self) -> String {
        if self.required_version < 20250318 && self.cur_text() == "~" {
            String::new()
        } else {
            self.from_utf8()
        }
    }

    /// The `(instances (project … (path …)))` section of a symbol
    /// (`sch_io_kicad_sexpr_parser.cpp:3432`).
    fn parse_symbol_instances_section(&mut self, symbol: &mut SchSymbol) -> Result<(), Error> {
        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            if self.next_tok()? != kw(K::Project) {
                return Err(self.expecting("project"));
            }

            self.need_symbol()?;
            let project_name = self.from_utf8();

            loop {
                let token = self.next_tok()?;
                if token == Token::Right {
                    break;
                }

                if token != Token::Left {
                    return Err(self.expecting_tok(Token::Left));
                }

                if self.next_tok()? != kw(K::Path) {
                    return Err(self.expecting("path"));
                }

                let mut instance = SchSymbolInstance {
                    project_name: project_name.clone(),
                    unit: 1,
                    ..Default::default()
                };

                self.need_symbol()?;
                instance.path = KiidPath::from_string(self.cur_text());

                loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    match self.next_tok()? {
                        Token::Keyword(K::Reference) => {
                            self.need_symbol()?;
                            instance.reference = self.from_utf8();
                            self.need_right()?;
                        }
                        Token::Keyword(K::Unit) => {
                            instance.unit = self.parse_int("symbol unit")?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Value) => {
                            // NOTE(kicad parity): sets the *symbol's* value
                            // field, not the instance.
                            self.need_symbol()?;
                            let value = self.legacy_tilde_value();
                            if let Some(field) = symbol.field_mut(FieldT::Value) {
                                field.set_text(&value);
                            }
                            self.need_right()?;
                        }
                        Token::Keyword(K::Footprint) => {
                            self.need_symbol()?;
                            let value = self.legacy_tilde_value();
                            if let Some(field) = symbol.field_mut(FieldT::Footprint) {
                                field.set_text(&value);
                            }
                            self.need_right()?;
                        }
                        Token::Keyword(K::Variant) => {
                            let mut variant = SchVariant::default();
                            variant.initialize_from_symbol(symbol);

                            loop {
                                let token = self.next_tok()?;
                                if token == Token::Right {
                                    break;
                                }

                                if token != Token::Left {
                                    return Err(self.expecting_tok(Token::Left));
                                }

                                self.parse_variant_body_token(&mut variant)?;

                                // NOTE(kicad parity): the C++ inserts
                                // `instance.m_Variants[variant.m_Name] =
                                // variant` after *every* token, which can
                                // leave a partially-parsed entry under an
                                // earlier name.
                                instance
                                    .variants
                                    .insert(variant.name.clone(), variant.clone());
                            }
                        }
                        _ => {
                            return Err(
                                self.expecting("reference, unit, value, footprint, or variant")
                            )
                        }
                    }
                }

                symbol.add_hierarchical_reference(instance);
            }
        }

        Ok(())
    }

    /// One token of a `(variant …)` body — shared between symbol and sheet
    /// instances (`sch_io_kicad_sexpr_parser.cpp:3508` / `3989`).
    fn parse_variant_body_token(&mut self, variant: &mut SchVariant) -> Result<(), Error> {
        match self.next_tok()? {
            Token::Keyword(K::Name) => {
                self.need_symbol()?;
                variant.name = self.from_utf8();
                self.need_right()?;
            }
            Token::Keyword(K::Dnp) => {
                variant.dnp = self.parse_bool()?;
                self.need_right()?;
            }
            Token::Keyword(K::ExcludeFromSim) => {
                variant.excluded_from_sim = self.parse_bool()?;
                self.need_right()?;
            }
            Token::Keyword(K::InBom) => {
                variant.excluded_from_bom = self.parse_bool()?;

                // This fixes the incorrect logic from prior file versions.
                // The "in_bom" token used in the file format is the positive
                // logic.  However, in the UI the term excluded from BOM is
                // used which is the inverted logic.
                if self.required_version >= 20260306 {
                    variant.excluded_from_bom = !variant.excluded_from_bom;
                }

                self.need_right()?;
            }
            Token::Keyword(K::OnBoard) => {
                variant.excluded_from_board = !self.parse_bool()?;
                self.need_right()?;
            }
            Token::Keyword(K::InPosFiles) => {
                variant.excluded_from_pos_files = !self.parse_bool()?;
                self.need_right()?;
            }
            Token::Keyword(K::Field) => {
                let mut field_name = String::new();
                let mut field_value = String::new();

                loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    match self.next_tok()? {
                        Token::Keyword(K::Name) => {
                            self.need_symbol()?;
                            field_name = self.from_utf8();
                            self.need_right()?;
                        }
                        Token::Keyword(K::Value) => {
                            self.need_symbol()?;
                            field_value = self.from_utf8();
                            self.need_right()?;
                        }
                        _ => return Err(self.expecting("name or value")),
                    }
                }

                variant.fields.insert(field_name, field_value);
            }
            _ => {
                return Err(self.expecting(
                    "dnp, exclude_from_sim, field, in_bom, in_pos_files, name, or on_board",
                ))
            }
        }

        Ok(())
    }

    /// `parseImage()` (`sch_io_kicad_sexpr_parser.cpp:3719`).
    pub(crate) fn parse_image(&mut self) -> Result<SchBitmap, Error> {
        let mut bitmap = SchBitmap::default();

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
                    bitmap.reference_image.pos = self.parse_xy(false)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Scale) => {
                    let scale = self.parse_double("image scale factor")?;
                    bitmap.reference_image.image_scale =
                        if scale.is_normal() { scale } else { 1.0 };
                    self.need_right()?;
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    bitmap.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Data) => {
                    let mut token = self.next_tok()?;

                    let mut data = String::with_capacity(1 << 17);

                    while token != Token::Right {
                        if !token.is_symbol() {
                            return Err(self.expecting("base64 image data"));
                        }

                        data.push_str(self.cur_text());
                        token = self.next_tok()?;
                    }

                    match base64_decode(&data) {
                        Some(bytes) => bitmap.reference_image.data = bytes,
                        None => return Err(self.io_error("Failed to read image data.")),
                    }
                }
                Token::Keyword(K::Locked) => {
                    bitmap.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("at, scale, uuid, data or locked")),
            }
        }

        // NOTE(kicad parity): 20230121 and older formats assumed 300 image
        // PPI at load/save and the C++ rescales by `image PPI / 300`.  The
        // data model stores the raw image bytes without decoding them, so
        // the PPI is unknown and the stored scale keeps the file value.

        Ok(bitmap)
    }

    /// `parseSheet()` (`sch_io_kicad_sexpr_parser.cpp:3806`).
    pub(crate) fn parse_sheet(&mut self) -> Result<SchSheet, Error> {
        let mut stroke = default_stroke_local();
        let mut sheet = SchSheet::default();
        let mut fields: Vec<crate::sch_field::SchField> = Vec::new();

        // We'll reset this if we find a fields_autoplaced token.
        sheet.common.fields_autoplaced = AutoplaceAlgo::None;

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
                    sheet.pos = self.parse_xy(false)?;
                    self.need_right()?;
                }
                Token::Keyword(K::Size) => {
                    let x = self.parse_internal_units("sheet width")?;
                    let y = self.parse_internal_units("sheet height")?;
                    sheet.size = kicad_math::vector2d::Vector2I::new(x, y);
                    self.need_right()?;
                }
                Token::Keyword(K::ExcludeFromSim) => {
                    sheet.excluded_from_sim = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::InBom) => {
                    sheet.excluded_from_bom = !self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::OnBoard) => {
                    sheet.excluded_from_board = !self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Dnp) => {
                    sheet.dnp = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    sheet.common.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }
                Token::Keyword(K::FieldsAutoplaced) => {
                    if self.parse_maybe_absent_bool(true)? {
                        sheet.common.fields_autoplaced = AutoplaceAlgo::Auto;
                    }
                }
                Token::Keyword(K::Stroke) => {
                    self.parse_stroke(&mut stroke)?;
                    sheet.border_width = stroke.width;
                    sheet.border_color = stroke.color;
                }
                Token::Keyword(K::Fill) => {
                    let fill = self.parse_fill()?;
                    sheet.background_color = fill.color;
                }
                Token::Keyword(K::Uuid) => {
                    self.need_symbol()?;
                    sheet.common.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Property) => {
                    let next_ordinal = sheet.next_field_ordinal();
                    let mut field = self.parse_sch_field(SchFieldParent::Sheet, next_ordinal)?;

                    if self.required_version <= 20200310 {
                        // Earlier versions had the wrong ids (and names)
                        // saved for sheet fields.  Fortunately they only
                        // saved the sheetname and sheetfilepath (and always
                        // in that order), so we can hack in a recovery.
                        if fields.is_empty() {
                            field.set_id(FieldT::SheetName);
                        } else {
                            field.set_id(FieldT::SheetFilename);
                        }
                    }

                    fields.push(field);
                }
                Token::Keyword(K::Pin) => {
                    let pin = self.parse_sch_sheet_pin(&sheet)?;
                    sheet.pins.push(pin);
                }
                Token::Keyword(K::Instances) => {
                    let mut instances: Vec<SchSheetInstance> = Vec::new();

                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token != Token::Left {
                            return Err(self.expecting_tok(Token::Left));
                        }

                        if self.next_tok()? != kw(K::Project) {
                            return Err(self.expecting("project"));
                        }

                        self.need_symbol()?;
                        let project_name = self.from_utf8();

                        loop {
                            let token = self.next_tok()?;
                            if token == Token::Right {
                                break;
                            }

                            if token != Token::Left {
                                return Err(self.expecting_tok(Token::Left));
                            }

                            if self.next_tok()? != kw(K::Path) {
                                return Err(self.expecting("path"));
                            }

                            let mut instance = SchSheetInstance {
                                project_name: project_name.clone(),
                                ..Default::default()
                            };

                            self.need_symbol()?;
                            instance.path = KiidPath::from_string(self.cur_text());

                            loop {
                                let token = self.next_tok()?;
                                if token == Token::Right {
                                    break;
                                }

                                if token != Token::Left {
                                    return Err(self.expecting_tok(Token::Left));
                                }

                                match self.next_tok()? {
                                    Token::Keyword(K::Page) => {
                                        self.need_symbol()?;
                                        instance.page_number = self.from_utf8();

                                        // Empty page numbers are not
                                        // permitted; whitespace is removed.
                                        normalize_page_number(&mut instance.page_number);

                                        self.need_right()?;
                                    }
                                    Token::Keyword(K::Variant) => {
                                        let mut variant = SchVariant {
                                            // SCH_SHEET_VARIANT::
                                            // InitializeAttributes
                                            // (`sch_sheet_path.cpp:109`).
                                            dnp: sheet.dnp,
                                            excluded_from_bom: sheet.excluded_from_bom,
                                            excluded_from_sim: sheet.excluded_from_sim,
                                            excluded_from_board: sheet.excluded_from_board,
                                            // Sheets don't have position
                                            // files exclusion.
                                            excluded_from_pos_files: false,
                                            ..Default::default()
                                        };

                                        loop {
                                            let token = self.next_tok()?;
                                            if token == Token::Right {
                                                break;
                                            }

                                            if token != Token::Left {
                                                return Err(self.expecting_tok(Token::Left));
                                            }

                                            self.parse_variant_body_token(&mut variant)?;

                                            // NOTE(kicad parity): inserted
                                            // after every token, like the
                                            // symbol variant loop.
                                            instance
                                                .variants
                                                .insert(variant.name.clone(), variant.clone());
                                        }
                                    }
                                    _ => return Err(self.expecting("page or variant")),
                                }
                            }

                            instances.push(instance);
                        }
                    }

                    sheet.instances = instances;
                }
                _ => {
                    return Err(self.expecting(
                        "at, size, stroke, background, instances, uuid, property, or pin",
                    ))
                }
            }
        }

        // SCH_SHEET::SetFields + the mandatory-field checks.
        sheet.set_fields(fields);

        if find_field_by_id(&sheet.fields, FieldT::SheetName).is_none() {
            return Err(self.parse_error("Missing sheet name property"));
        }

        // NOTE(kicad parity): unreachable — `SetFields` lazily creates a
        // missing Sheetfile field (see `SchSheet::set_fields`); ported for
        // completeness.
        if find_field_by_id(&sheet.fields, FieldT::SheetFilename).is_none() {
            return Err(self.parse_error("Missing sheet file property"));
        }

        Ok(sheet)
    }

    /// `parseSchSheetInstances( SCH_SHEET*, SCH_SCREEN* )`
    /// (`sch_io_kicad_sexpr_parser.cpp:2592`).
    fn parse_sch_sheet_instances(&mut self, file: &mut SchematicFile) -> Result<(), Error> {
        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Path) => {
                    self.need_symbol()?;

                    let mut instance = SchSheetInstance {
                        path: KiidPath::from_string(self.cur_text()),
                        ..Default::default()
                    };

                    // This parser always loads the file as the root sheet
                    // (`aRootSheet->GetScreen() == aScreen`), so pre-20221002
                    // paths get the root UUID prepended.
                    if !self.appending && self.required_version < 20221002 {
                        instance.path.0.insert(0, self.root_uuid);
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
                            Token::Keyword(K::Page) => {
                                self.need_symbol()?;
                                instance.page_number = self.from_utf8();

                                // Empty page numbers are not permitted;
                                // whitespace is removed.  (The C++ also
                                // flags the screen as modified when it had
                                // to fix anything — runtime state, not
                                // ported.)
                                normalize_page_number(&mut instance.page_number);

                                self.need_right()?;
                            }
                            _ => return Err(self.expecting("path or page")),
                        }
                    }

                    // NOTE(kicad parity): for 20221110+ files an
                    // empty-path instance is applied to the root
                    // SCH_SHEET_PATH instead of being stored in
                    // m_sheetInstances; the file model keeps it in
                    // `sheet_instances` so the page number isn't lost.
                    file.sheet_instances.push(instance);
                }
                _ => return Err(self.expecting("path")),
            }
        }

        Ok(())
    }

    /// `parseSchSymbolInstances( SCH_SCREEN* )`
    /// (`sch_io_kicad_sexpr_parser.cpp:2689`).
    fn parse_sch_symbol_instances(&mut self, file: &mut SchematicFile) -> Result<(), Error> {
        // wxCHECK( m_rootUuid != NilUuid() ) — the root UUID is always set
        // by this point in full-file mode.

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Path) => {
                    self.need_symbol()?;

                    let mut instance = SchSymbolInstance {
                        path: KiidPath::from_string(self.cur_text()),
                        unit: 1,
                        ..Default::default()
                    };

                    if !self.appending {
                        instance.path.0.insert(0, self.root_uuid);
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
                            Token::Keyword(K::Reference) => {
                                self.need_symbol()?;
                                instance.reference = self.from_utf8();
                                self.need_right()?;
                            }
                            Token::Keyword(K::Unit) => {
                                instance.unit = self.parse_int("symbol unit")?;
                                self.need_right()?;
                            }
                            Token::Keyword(K::Value) => {
                                // NOTE(kicad parity): the C++ stores the
                                // value into the instance's "do not use"
                                // m_Value member, which the model omits;
                                // parse and drop.
                                self.need_symbol()?;
                                let _ = self.legacy_tilde_value();
                                self.need_right()?;
                            }
                            Token::Keyword(K::Footprint) => {
                                self.need_symbol()?;
                                let _ = self.legacy_tilde_value();
                                self.need_right()?;
                            }
                            _ => return Err(self.expecting("path, unit, value or footprint")),
                        }
                    }

                    file.symbol_instances.push(instance);
                }
                _ => return Err(self.expecting("path")),
            }
        }

        Ok(())
    }

    /// `parseBusAlias( SCH_SCREEN* )` (`sch_io_kicad_sexpr_parser.cpp:5409`).
    pub(crate) fn parse_bus_alias(&mut self, file: &mut SchematicFile) -> Result<(), Error> {
        let mut bus_alias = BusAlias::default();

        self.need_symbol()?;

        let mut alias = self.from_utf8();

        if self.required_version < 20210621 {
            alias = convert_to_new_overbar_notation(&alias);
        }

        bus_alias.set_name(&alias);

        self.need_left()?;

        if self.next_tok()? != kw(K::Members) {
            return Err(self.expecting("members"));
        }

        let mut token = self.next_tok()?;

        while token != Token::Right {
            if !token.is_symbol() {
                return Err(self.expecting("quoted string"));
            }

            let mut member = self.from_utf8();

            if self.required_version < 20210621 {
                member = convert_to_new_overbar_notation(&member);
            }

            bus_alias.add_member(&member);

            token = self.next_tok()?;
        }

        self.need_right()?;

        file.bus_aliases.push(bus_alias);
        Ok(())
    }

    /// `parseSchNetChain()` (`sch_io_kicad_sexpr_parser.cpp:5458`).
    pub(crate) fn parse_sch_net_chain(&mut self) -> Result<SchNetChain, Error> {
        // (net_chain "name" [(from "ref" "pin")] [(to "ref" "pin")]
        //   [(net_class "...")] [(color R G B A)] [(nets "n1" "n2" ...)])
        self.need_symbol()?;
        let mut chain = SchNetChain::new(&self.from_utf8());

        loop {
            let mut tok = self.next_tok()?;
            if tok == Token::Right {
                break;
            }

            if tok == Token::Left {
                tok = self.next_tok()?;
            }

            match tok {
                Token::Keyword(K::From) => {
                    self.need_symbol_or_number()?;
                    chain.from_ref = self.from_utf8();
                    self.need_symbol_or_number()?;
                    chain.from_pin = self.from_utf8();
                    self.need_right()?;
                }
                Token::Keyword(K::To) => {
                    self.need_symbol_or_number()?;
                    chain.to_ref = self.from_utf8();
                    self.need_symbol_or_number()?;
                    chain.to_pin = self.from_utf8();
                    self.need_right()?;
                }
                Token::Keyword(K::NetClass) => {
                    self.need_symbol_or_number()?;
                    chain.net_class = self.from_utf8();
                    self.need_right()?;
                }
                Token::Keyword(K::Color) => {
                    chain.color = self.parse_rgba()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Nets) => loop {
                    let inner = self.next_tok()?;
                    if inner == Token::Right {
                        break;
                    }

                    if !inner.is_symbol() && !inner.is_number() {
                        return Err(self.expecting("net name"));
                    }

                    // The C++ stores a std::set; keep unique, sorted-ish by
                    // insertion (the file model preserves file order for
                    // unique names).
                    let net = self.from_utf8();
                    if !chain.nets.contains(&net) {
                        chain.nets.push(net);
                    }
                },
                _ => {
                    // Skip unknown subsections.
                    let mut depth = 1;

                    while depth > 0 {
                        let inner = self.next_tok()?;

                        match inner {
                            Token::Eof => break,
                            Token::Left => depth += 1,
                            Token::Right => depth -= 1,
                            _ => {}
                        }
                    }
                }
            }
        }

        Ok(chain)
    }

    /// `parseGroupMembers( GROUP_INFO& )`
    /// (`sch_io_kicad_sexpr_parser.cpp:5552`).
    fn parse_group_members(&mut self, group_info: &mut GroupInfo) -> Result<(), Error> {
        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            // This token is the Uuid of the item in the group; it should
            // already have been seen and exist in the schematic.
            group_info
                .member_uuids
                .push(Kiid::from_string(self.cur_text()));
        }

        Ok(())
    }

    /// `parseGroup()` (`sch_io_kicad_sexpr_parser.cpp:5567`).
    pub(crate) fn parse_group(&mut self) -> Result<(), Error> {
        let mut group_info = GroupInfo::default();

        let mut token = self.next_tok()?;

        while token != Token::Left {
            if token == Token::String {
                group_info.name = self.from_utf8();
            } else {
                return Err(self.expecting("group name or locked"));
            }

            token = self.next_tok()?;
        }

        while token != Token::Right {
            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            match self.next_tok()? {
                Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    group_info.uuid = self.parse_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::LibId) => {
                    let token = self.next_tok()?;

                    if !token.is_symbol() && !token.is_number() {
                        return Err(self.expecting("symbol|number"));
                    }

                    let name = self.from_utf8().replace("{slash}", "/");

                    match LibId::parse(&name) {
                        Ok(id) => group_info.lib_id = id,
                        Err(bad_pos) => {
                            if name.chars().count() > bad_pos {
                                let bad_char = name.chars().nth(bad_pos).unwrap_or('?');
                                return Err(self.parse_error(format!(
                                    "Group library link {name} contains invalid character \
                                     '{bad_char}'"
                                )));
                            }

                            return Err(self.parse_error("Invalid library ID"));
                        }
                    }

                    self.need_right()?;
                }
                Token::Keyword(K::Members) => {
                    self.parse_group_members(&mut group_info)?;
                }
                Token::Keyword(K::Locked) => {
                    group_info.locked = self.parse_bool()?;
                    self.need_right()?;
                }
                _ => return Err(self.expecting("uuid, lib_id, members, locked")),
            }

            token = self.next_tok()?;
        }

        self.group_infos.push(group_info);
        Ok(())
    }

    /// `resolveGroups( SCH_SCREEN* )` (`sch_io_kicad_sexpr_parser.cpp:5651`):
    /// append the group items and resolve member UUIDs against the items
    /// that actually exist in the file.
    pub(crate) fn resolve_groups(&mut self, file: &mut SchematicFile) {
        // First add all group objects so member resolution for nested groups
        // works.
        for group_info in &self.group_infos {
            let mut group = SchGroup {
                name: group_info.name.clone(),
                ..SchGroup::default()
            };

            group.common.uuid = group_info.uuid;

            if group_info.lib_id.is_valid() {
                group.design_block_lib_id = group_info.lib_id.clone();
            }

            group.common.is_locked = group_info.locked;

            file.items.push(SchItem::Group(group));
        }

        // Collect the UUIDs of every item now in the file.
        let known: std::collections::HashSet<Kiid> =
            file.items.iter().map(item_uuid).collect();

        for group_info in &self.group_infos {
            if let Some(SchItem::Group(group)) = file
                .items
                .iter_mut()
                .find(|item| item_uuid(item) == group_info.uuid)
            {
                for member in &group_info.member_uuids {
                    if known.contains(member) {
                        group.members.push(*member);
                    }
                }
            }
        }

        // NOTE(kicad parity): `GroupsSanityCheck` is a runtime assertion and
        // is not ported.
    }
}

/// The page-number normalization shared by the sheet-instance parsers:
/// whitespace is removed and an empty page number becomes "#".
fn normalize_page_number(page_number: &mut String) {
    if page_number.is_empty() {
        // Use hash character instead.
        *page_number = "#".to_owned();
    } else {
        // Whitespace is not permitted.
        page_number.retain(|c| !matches!(c, '\r' | '\n' | '\t' | ' '));

        // NOTE(kicad parity): the C++ replaces the whitespace characters but
        // never re-checks for emptiness, so an all-whitespace page number
        // becomes empty (not "#").
    }
}

/// `SCH_SCREEN::SetLegacySymbolInstanceData()` (`sch_screen.cpp:1529`):
/// re-add each symbol's instances keeping only path/reference/unit.
fn set_legacy_symbol_instance_data(file: &mut SchematicFile) {
    for item in &mut file.items {
        if let SchItem::Symbol(symbol) = item {
            let instances = std::mem::take(&mut symbol.instances);

            for instance in instances {
                symbol.add_hierarchical_reference(SchSymbolInstance {
                    path: instance.path,
                    reference: instance.reference,
                    unit: instance.unit,
                    ..Default::default()
                });
            }
        }
    }
}

/// The item-uuid accessor used by group resolution.
fn item_uuid(item: &SchItem) -> Kiid {
    match item {
        SchItem::Symbol(s) => s.common.uuid,
        SchItem::Bitmap(b) => b.common.uuid,
        SchItem::Sheet(s) => s.common.uuid,
        SchItem::Junction(j) => j.common.uuid,
        SchItem::NoConnect(n) => n.common.uuid,
        SchItem::BusEntry(b) => b.common.uuid,
        SchItem::Line(l) => l.common.uuid,
        SchItem::Shape(s) => s.common.uuid,
        SchItem::RuleArea(r) => r.shape.common.uuid,
        SchItem::Text(t) => t.common.uuid,
        SchItem::Label(l) => l.label.text.common.uuid,
        SchItem::GlobalLabel(l) => l.label.text.common.uuid,
        SchItem::HierLabel(l) => l.label.text.common.uuid,
        SchItem::DirectiveLabel(l) => l.label.text.common.uuid,
        SchItem::TextBox(t) => t.shape.common.uuid,
        SchItem::Table(t) => t.common.uuid,
        SchItem::Group(g) => g.common.uuid,
    }
}

/// Local alias to avoid importing the whole helper namespace.
fn default_stroke_local() -> kicad_eda::StrokeParams {
    super::default_stroke()
}
