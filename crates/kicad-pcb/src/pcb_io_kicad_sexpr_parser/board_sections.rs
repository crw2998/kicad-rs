//! Board-level sections of `pcb_io_kicad_sexpr_parser.cpp`:
//! `parseBOARD_unchecked`, header, general, paper, title block, layers,
//! stackup, setup (incl. defaults / zone defaults), nets, netclasses,
//! net chains, board properties, variants and teardrop parameter blocks.

use kicad_eda::page_info::{PageInfo, PageSizeType};
use kicad_eda::title_block::TitleBlock;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::Token;

use kicad_core::base_units::PCB_IU_SCALE;

use crate::board::{Board, BoardDrawingItem, BoardLayer, TrackItem, SEXPR_BOARD_FILE_VERSION};
use crate::board_design_settings::{
    BoardDesignSettings, DiffPairDimension, LegacyNetclass, ViaDimension, LAYER_CLASS_COPPER,
    LAYER_CLASS_COURTYARD, LAYER_CLASS_EDGES, LAYER_CLASS_FAB, LAYER_CLASS_OTHERS,
    LAYER_CLASS_SILK,
};
use crate::board_stackup::{
    BoardStackupItem, BoardStackupItemType, BsEdgeConnectorConstraints, DielectricModel,
};
use crate::layer_ids::{LayerType, PcbLayerId};
use crate::lset::Lset;
use crate::netinfo::NetinfoItem;
use crate::pcb_dimension::{DimPrecision, DimUnitsMode};
use crate::teardrop_parameters::TeardropParameters;
use crate::zone_settings::{ZoneLayerProperties, ZoneSettings};

use super::{kw, K, PcbIoKicadSexprParser, Tok};

/// `MIN_PAGE_SIZE_MM` / `MAX_PAGE_SIZE_PCBNEW_MM` (`include/page_info.h`).
const MIN_PAGE_SIZE_MM: f64 = 25.4;
const MAX_PAGE_SIZE_PCBNEW_MM: f64 = 48000.0 * 0.0254;

impl PcbIoKicadSexprParser<'_> {
    /// `parseHeader()`.
    pub(crate) fn parse_header(&mut self) -> Result<(), Error> {
        self.need_left()?;

        let tok = self.next_tok()?;

        if tok == kw(K::Version) {
            let text = self.from_utf8();
            self.required_version = self.parse_int(&text)?;
            self.need_right()?;
        } else {
            // Last version before we started writing version #s in footprint
            // files as well as board files.
            self.required_version = 20201115;
        }

        self.too_recent = self.required_version > SEXPR_BOARD_FILE_VERSION;

        // Prior to this, bar was a valid string char for unquoted strings.
        self.lexer.set_knows_bar(self.required_version >= 20240706);

        self.board.file_format_version_at_load = self.required_version;
        Ok(())
    }

    /// `parseBOARD_unchecked()`.
    pub(crate) fn parse_board_unchecked(&mut self) -> Result<Board, Error> {
        self.parse_header()?;

        let mut properties: Vec<(String, String)> = Vec::new();

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            if token == kw(K::Page) && self.required_version <= 20200119 {
                token = kw(K::Paper);
            }

            match token {
                // legacy token
                Token::Keyword(K::Host) => {
                    self.need_symbol()?;
                    self.board.generator = self.from_utf8();

                    // Older formats included build data
                    if self.required_version < super::BOARD_FILE_HOST_VERSION {
                        self.need_symbol()?;
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Generator) => {
                    self.need_symbol()?;
                    self.board.generator = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::GeneratorVersion) => {
                    self.need_symbol()?;
                    self.generator_version = self.from_utf8();
                    self.need_right()?;
                    self.check_version()?;
                }

                Token::Keyword(K::General) => {
                    // Another version check for older files without
                    // generator_version.
                    self.check_version()?;
                    self.parse_general_section()?;
                }

                Token::Keyword(K::Paper) => self.parse_page_info()?,
                Token::Keyword(K::TitleBlock) => self.parse_title_block()?,
                Token::Keyword(K::Layers) => self.parse_layers()?,
                Token::Keyword(K::Setup) => self.parse_setup()?,

                Token::Keyword(K::Property) => {
                    properties.push(self.parse_board_property()?);
                }

                Token::Keyword(K::Variants) => self.parse_variants()?,
                Token::Keyword(K::Net) => self.parse_netinfo_item()?,
                Token::Keyword(K::NetChains) => self.parse_net_chains_section()?,

                Token::Keyword(K::NetClass) => {
                    self.parse_netclass()?;
                    self.board.legacy_netclasses_loaded = true;
                }

                Token::Keyword(K::GrArc)
                | Token::Keyword(K::GrCurve)
                | Token::Keyword(K::GrLine)
                | Token::Keyword(K::GrPoly)
                | Token::Keyword(K::GrCircle)
                | Token::Keyword(K::GrRect)
                | Token::Keyword(K::GrEllipse)
                | Token::Keyword(K::GrEllipseArc) => {
                    let kw_tok = match token {
                        Token::Keyword(k) => k,
                        _ => unreachable!(),
                    };
                    let shape = self.parse_pcb_shape(kw_tok, None)?;
                    self.board.drawings.push(BoardDrawingItem::Shape(shape));
                }

                Token::Keyword(K::Image) => {
                    let image = self.parse_pcb_reference_image()?;
                    self.board
                        .drawings
                        .push(BoardDrawingItem::ReferenceImage(image));
                }

                Token::Keyword(K::Barcode) => {
                    let barcode = self.parse_pcb_barcode()?;
                    self.board.drawings.push(BoardDrawingItem::Barcode(barcode));
                }

                Token::Keyword(K::GrText) => {
                    let text = self.parse_pcb_text_board()?;
                    self.board.drawings.push(BoardDrawingItem::Text(text));
                }

                Token::Keyword(K::GrTextBox) => {
                    let textbox = self.parse_pcb_textbox(None)?;
                    self.board.drawings.push(BoardDrawingItem::Textbox(textbox));
                }

                Token::Keyword(K::Table) => {
                    let table = self.parse_pcb_table(None)?;
                    self.board.drawings.push(BoardDrawingItem::Table(table));
                }

                Token::Keyword(K::Dimension) => {
                    let dim = self.parse_dimension(None)?;
                    self.board.drawings.push(dim.into_board_drawing());
                }

                // legacy `module` + current `footprint`
                Token::Keyword(K::Module) | Token::Keyword(K::Footprint) => {
                    let fp = self.parse_footprint_checked()?;
                    self.board.footprints.push(fp);
                }

                Token::Keyword(K::Segment) => {
                    if let Some(track) = self.parse_pcb_track()? {
                        self.board.tracks.push(TrackItem::Track(track));
                    }
                }

                Token::Keyword(K::Arc) => {
                    if let Some(arc) = self.parse_arc()? {
                        self.board.tracks.push(TrackItem::Arc(arc));
                    }
                }

                Token::Keyword(K::Group) => self.parse_group(super::GroupParent::Board)?,
                Token::Keyword(K::Generated) => self.parse_generator()?,

                Token::Keyword(K::Via) => {
                    let via = self.parse_pcb_via()?;
                    self.board.tracks.push(TrackItem::Via(Box::new(via)));
                }

                Token::Keyword(K::Zone) => {
                    let zone = self.parse_zone(None)?;

                    // Zones with no outline vertices are degenerate and can
                    // cause crashes elsewhere. Silently discard them.
                    if zone.poly.full_point_count() == 0 {
                        continue;
                    }

                    self.board.zones.push(zone);
                }

                Token::Keyword(K::Target) => {
                    let target = self.parse_pcb_target()?;
                    self.board.drawings.push(BoardDrawingItem::Target(target));
                }

                Token::Keyword(K::Point) => {
                    let point = self.parse_pcb_point()?;
                    self.board.drawings.push(BoardDrawingItem::Point(point));
                }

                Token::Keyword(K::EmbeddedFonts) => {
                    self.board.embedded_files.embed_fonts = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::EmbeddedFiles) => {
                    // The C++ hands the reader to EMBEDDED_FILES_PARSER and
                    // recovers from parse errors by recording a warning and
                    // skipping the remaining tokens of the section.
                    let mut files = std::mem::take(&mut self.board.embedded_files);
                    match crate::embedded_files_parser::parse_embedded(&mut self.lexer, &mut files)
                    {
                        Ok(()) => {}
                        Err(Error::Parse(e)) => {
                            self.parse_warnings.push(e.to_string());

                            let mut depth: i32 = 0;
                            loop {
                                match self.next_tok()? {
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
                        Err(e) => return Err(e),
                    }
                    self.board.embedded_files = files;
                }

                _ => {
                    return Err(
                        self.parse_error(format!("Unknown token '{}'", self.cur_text()))
                    );
                }
            }
        }

        for (name, value) in properties {
            self.board.properties.insert(name, value);
        }

        // NOTE(kicad parity): the C++ re-assembles barcodes here
        // (AssembleBarcode) so text variables in the human-readable text are
        // expanded; barcode rendering is not ported.

        if !self.undefined_layers.is_empty() {
            // Without the GUI query callback the C++ throws IO_ERROR.
            return Err(self.io_error(
                "One or more undefined undefinedLayerNames was found; \
                 open the board in the PCB Editor to resolve.",
            ));
        }

        // Clear unused zone data: restrict zone layers to enabled layers and
        // drop fills on the removed layers.
        {
            let layers = self.board.enabled_layers();

            for zone in &mut self.board.zones {
                let new_set = zone.layer_set & layers;

                // ZONE::SetLayerSetAndRemoveUnusedFills: no-op for an empty set
                if new_set.count() == 0 {
                    continue;
                }

                if zone.layer_set != new_set {
                    let keep: Vec<PcbLayerId> = new_set.iter().collect();
                    zone.filled_polys_list.retain(|l, _| keep.contains(l));
                    zone.insulated_islands.retain(|l, _| keep.contains(l));
                }

                zone.layer_set = new_set;
            }
        }

        // NOTE(kicad parity): FixupEmbeddedData (re-sync footprint embedded
        // data with the board cache) is an editor-side cache refresh; the
        // data model keeps each footprint's embedded files as parsed.

        // Resolve groups & generators, then net-chain terminal pads.
        self.resolve_groups_board();

        Ok(std::mem::take(&mut self.board))
    }

    /// `parseGeneralSection()`.
    pub(crate) fn parse_general_section(&mut self) -> Result<(), Error> {
        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::Thickness) => {
                    self.board.design_settings.board_thickness =
                        self.parse_board_units("thickness")?;
                    self.need_right()?;
                }
                Token::Keyword(K::LegacyTeardrops) => {
                    self.board.legacy_teardrops = self.parse_maybe_absent_bool(true)?;
                }
                _ => {
                    // Skip everything else.
                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }
                        if !token.is_symbol() && !token.is_number() {
                            return Err(self.expecting("symbol or number"));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// `parsePAGE_INFO()`.
    pub(crate) fn parse_page_info(&mut self) -> Result<(), Error> {
        let mut page_info = PageInfo::new(PageSizeType::A3, false);

        self.need_symbol()?;

        let page_type = self.from_utf8();

        if !page_info.set_type_by_name(&page_type, false) {
            return Err(self.parse_error(format!("Page type '{page_type}' is not valid.")));
        }

        if page_info.get_type() == PageSizeType::User {
            let width = self
                .parse_double("width")? // width in mm
                .clamp(MIN_PAGE_SIZE_MM, MAX_PAGE_SIZE_PCBNEW_MM);
            let height = self
                .parse_double("height")? // height in mm
                .clamp(MIN_PAGE_SIZE_MM, MAX_PAGE_SIZE_PCBNEW_MM);

            page_info.set_width_mils(width * 1000.0 / 25.4);
            page_info.set_height_mils(height * 1000.0 / 25.4);
        }

        let token = self.next_tok()?;

        if token == kw(K::Portrait) {
            page_info.set_portrait(true);
            self.need_right()?;
        } else if token != Token::Right {
            return Err(self.expecting("portrait|)"));
        }

        self.board.page_settings = page_info;
        Ok(())
    }

    /// `parseTITLE_BLOCK()`.
    pub(crate) fn parse_title_block(&mut self) -> Result<(), Error> {
        let mut title_block = TitleBlock::default();

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::Title) => {
                    self.next_tok()?;
                    title_block.title = self.from_utf8();
                }
                Token::Keyword(K::Date) => {
                    self.next_tok()?;
                    title_block.date = self.from_utf8();
                }
                Token::Keyword(K::Rev) => {
                    self.next_tok()?;
                    title_block.revision = self.from_utf8();
                }
                Token::Keyword(K::Company) => {
                    self.next_tok()?;
                    title_block.company = self.from_utf8();
                }
                Token::Keyword(K::Comment) => {
                    let comment_number = self.parse_int("comment")?;

                    if (1..=9).contains(&comment_number) {
                        self.next_tok()?;
                        title_block.set_comment((comment_number - 1) as usize, self.from_utf8());
                    } else {
                        return Err(self.parse_error(format!(
                            "{comment_number} is not a valid title block comment number"
                        )));
                    }
                }
                _ => return Err(self.expecting("title, date, rev, company, or comment")),
            }

            self.need_right()?;
        }

        self.board.title_block = title_block;
        Ok(())
    }

    /// `parseLayer( LAYER* )` — one `(N "name" type ["user name"|hide])` row.
    fn parse_layer_row(&mut self) -> Result<(i32, BoardLayer), Error> {
        if self.lexer.cur_tok() != Token::Left {
            return Err(self.expecting_tok(Token::Left));
        }

        // this layer_num is not used; we DO depend on LAYER_T however.
        let layer_num = self.parse_int("layer index")?;

        self.need_symbol_or_number()?;
        let name = self.from_utf8();

        self.need_symbol()?;
        let type_str = self.from_utf8();

        let mut is_visible = true;
        let mut user_name = String::new();

        let token = self.next_tok()?;

        if token == kw(K::Hide) {
            is_visible = false;
            self.need_right()?;
        } else if token == Token::String {
            user_name = self.from_utf8();
            self.need_right()?;
        } else if token != Token::Right {
            return Err(self.expecting("hide, user defined name, or )"));
        }

        let mut layer = BoardLayer {
            layer_type: LayerType::parse_type(&type_str),
            visible: is_visible,
            ..BoardLayer::default()
        };

        if self.required_version >= 20200922 {
            layer.user_name = user_name;
            layer.name = name;
        } else {
            // Older versions didn't have a dedicated user name field.
            layer.user_name = name.clone();
            layer.name = name;
        }

        Ok((layer_num, layer))
    }

    /// `createOldLayerMapping()`.
    fn create_old_layer_mapping() -> std::collections::HashMap<&'static str, &'static str> {
        let mut map = std::collections::HashMap::new();

        // Italian
        map.insert("Adesivo.Retro", "B.Adhes");
        map.insert("Adesivo.Fronte", "F.Adhes");
        map.insert("Pasta.Retro", "B.Paste");
        map.insert("Pasta.Fronte", "F.Paste");
        map.insert("Serigrafia.Retro", "B.SilkS");
        map.insert("Serigrafia.Fronte", "F.SilkS");
        map.insert("Maschera.Retro", "B.Mask");
        map.insert("Maschera.Fronte", "F.Mask");
        map.insert("Grafica", "Dwgs.User");
        map.insert("Commenti", "Cmts.User");
        map.insert("Eco1", "Eco1.User");
        map.insert("Eco2", "Eco2.User");
        map.insert("Contorno.scheda", "Edge.Cuts");

        // Polish
        map.insert("Kleju_Dolna", "B.Adhes");
        map.insert("Kleju_Gorna", "F.Adhes");
        map.insert("Pasty_Dolna", "B.Paste");
        map.insert("Pasty_Gorna", "F.Paste");
        map.insert("Opisowa_Dolna", "B.SilkS");
        map.insert("Opisowa_Gorna", "F.SilkS");
        map.insert("Maski_Dolna", "B.Mask");
        map.insert("Maski_Gorna", "F.Mask");
        map.insert("Rysunkowa", "Dwgs.User");
        map.insert("Komentarzy", "Cmts.User");
        map.insert("ECO1", "Eco1.User");
        map.insert("ECO2", "Eco2.User");
        map.insert("Krawedziowa", "Edge.Cuts");

        // French
        map.insert("Dessous.Adhes", "B.Adhes");
        map.insert("Dessus.Adhes", "F.Adhes");
        map.insert("Dessous.Pate", "B.Paste");
        map.insert("Dessus.Pate", "F.Paste");
        map.insert("Dessous.SilkS", "B.SilkS");
        map.insert("Dessus.SilkS", "F.SilkS");
        map.insert("Dessous.Masque", "B.Mask");
        map.insert("Dessus.Masque", "F.Mask");
        map.insert("Dessin.User", "Dwgs.User");
        map.insert("Contours.Ci", "Edge.Cuts");

        map
    }

    /// `parseLayers()`.
    pub(crate) fn parse_layers(&mut self) -> Result<(), Error> {
        let mut visible_layers = Lset::new();
        let mut enabled_layers = Lset::new();
        let mut any_hidden = false;
        let mut cu: Vec<(i32, BoardLayer)> = Vec::new();

        let v3_layer_names = Self::create_old_layer_mapping();

        let mut last: Option<(i32, BoardLayer)> = None;
        let mut token;

        loop {
            token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            let row = self.parse_layer_row()?;

            if row.1.layer_type == LayerType::Undefined {
                // it's a non-copper layer
                last = Some(row);
                break;
            }

            cu.push(row); // it's copper
        }

        // All Cu layers are parsed, but not the non-cu layers here.
        if !cu.is_empty() {
            // Rework the layer numbers, which changed when the Cu stack was
            // flipped. Use position in the list instead.
            let n = cu.len();
            for (i, item) in cu.iter_mut().enumerate().take(n.saturating_sub(1)).skip(1) {
                let tmp_layer = Lset::name_to_layer_raw(&item.1.name);
                item.0 = if tmp_layer < 0 {
                    ((i + 1) * 2) as i32
                } else {
                    tmp_layer
                };
            }

            cu[0].0 = PcbLayerId::FCu as i32;
            let last_idx = cu.len() - 1;
            cu[last_idx].0 = PcbLayerId::BCu as i32;

            for (num, layer) in &cu {
                let id = PcbLayerId::from_i32(*num).unwrap_or(PcbLayerId::Rescue);

                enabled_layers.set(id);

                if layer.visible {
                    visible_layers.set(id);
                } else {
                    any_hidden = true;
                }

                self.board.layers.insert(id, layer.clone());

                self.layer_indices.insert(layer.name.clone(), id);
                self.layer_masks
                    .insert(layer.name.clone(), Lset::from_layers(&[id]));
            }
        }

        let copper_layer_count = cu.len() as i32;

        // process non-copper layers
        while token != Token::Right {
            let (_, mut layer) = match last.take() {
                Some(row) => row,
                None => break,
            };

            let id = match self.layer_indices.get(layer.name.as_str()) {
                Some(&id) => id,
                None => {
                    // Maybe a translated layer name from the v3 bug.
                    let mapped = v3_layer_names
                        .get(layer.name.as_str())
                        .and_then(|new_name| self.layer_indices.get(*new_name))
                        .copied();

                    match mapped {
                        Some(id) => {
                            // Put the translated name in the maps so items on
                            // this layer get the appropriate layer ID.
                            self.layer_indices.insert(layer.name.clone(), id);
                            self.layer_masks
                                .insert(layer.name.clone(), Lset::from_layers(&[id]));
                            layer.name = Lset::name(id);
                            id
                        }
                        None => {
                            return Err(self.io_error(format!(
                                "Layer '{}' in file '{}' at line {} is not in fixed layer hash.",
                                layer.name,
                                self.lexer.cur_source(),
                                self.lexer.cur_line_number(),
                            )));
                        }
                    }
                }
            };

            enabled_layers.set(id);

            if layer.visible {
                visible_layers.set(id);
            } else {
                any_hidden = true;
            }

            self.board.layers.insert(id, layer);

            token = self.next_tok()?;

            if token != Token::Left {
                break;
            }

            last = Some(self.parse_layer_row()?);
        }

        // We need at least 2 copper layers and there must be an even number.
        if copper_layer_count < 2 || (copper_layer_count % 2) != 0 {
            return Err(
                self.parse_error(format!("{copper_layer_count} is not a valid layer count"))
            );
        }

        self.board
            .design_settings
            .set_copper_layer_count(copper_layer_count);
        self.board.design_settings.set_enabled_layers(enabled_layers);

        // Only set this if any layers were explicitly marked as hidden.
        if any_hidden {
            self.board.legacy_visible_layers = visible_layers;
        }

        Ok(())
    }

    /// `BOARD::GetLayerID( const wxString& )` — board layer name (canonical
    /// or user) → id; falls back to the standard names.
    fn board_layer_id(&self, name: &str) -> Option<PcbLayerId> {
        for (id, layer) in &self.board.layers {
            if layer.name == name || layer.user_name == name {
                return Some(*id);
            }
        }

        PcbLayerId::board_layers().find(|&id| crate::board::standard_layer_name(id) == name)
    }

    /// `parseBoardStackup()`.
    pub(crate) fn parse_board_stackup(&mut self) -> Result<(), Error> {
        let mut dielectric_idx = 1;

        // Remove existing stack or we end up just appending.
        self.board.design_settings.stackup.list.clear();

        // Board appends in older versions could duplicate the whole stackup.
        let mut seen_brd_layers: std::collections::BTreeSet<PcbLayerId> = Default::default();
        let mut duplicated_stackup = false;

        /// `MAX_STACKUP_ITEMS` (`pcb_io_kicad_sexpr_parser.cpp:2089`).
        const MAX_STACKUP_ITEMS: usize = 128;

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            if token != kw(K::Layer) {
                match token {
                    Token::Keyword(K::CopperFinish) => {
                        self.need_symbol()?;
                        self.board.design_settings.stackup.finish_type = self.from_utf8();
                        self.need_right()?;
                    }
                    Token::Keyword(K::EdgePlating) => {
                        let token = self.next_tok()?;
                        self.board.design_settings.stackup.edge_plating = token == kw(K::Yes);
                        self.need_right()?;
                    }
                    Token::Keyword(K::DielectricConstraints) => {
                        let token = self.next_tok()?;
                        self.board.design_settings.stackup.has_dielectric_constraints =
                            token == kw(K::Yes);
                        self.need_right()?;
                    }
                    Token::Keyword(K::EdgeConnector) => {
                        let token = self.next_tok()?;
                        self.board.design_settings.stackup.edge_connector_constraints =
                            if token == kw(K::Yes) {
                                BsEdgeConnectorConstraints::InUse
                            } else if token == kw(K::Bevelled) {
                                BsEdgeConnectorConstraints::Bevelled
                            } else {
                                BsEdgeConnectorConstraints::None
                            };
                        self.need_right()?;
                    }
                    Token::Keyword(K::CastellatedPads) => {
                        // Legacy compatibility. Just skip it.
                        self.next_tok()?;
                        self.need_right()?;
                    }
                    _ => {
                        // The stackup def is a moving target: skip unknowns.
                        self.skip_current()?;
                    }
                }

                continue;
            }

            self.need_symbol()?;
            let name = self.from_utf8();

            // For dielectric, layer id = UNDEFINED_LAYER (None).
            let layer_id = self.board_layer_id(&name);

            let item_type = match layer_id {
                Some(PcbLayerId::FSilkS) | Some(PcbLayerId::BSilkS) => {
                    BoardStackupItemType::Silkscreen
                }
                Some(PcbLayerId::FMask) | Some(PcbLayerId::BMask) => {
                    BoardStackupItemType::Soldermask
                }
                Some(PcbLayerId::FPaste) | Some(PcbLayerId::BPaste) => {
                    BoardStackupItemType::Solderpaste
                }
                None => BoardStackupItemType::Dielectric,
                Some(id) if (id as i32 & 1) == 0 => BoardStackupItemType::Copper,
                Some(_) => BoardStackupItemType::Undefined,
            };

            if let Some(id) = layer_id {
                if !seen_brd_layers.insert(id) {
                    duplicated_stackup = true;
                }
            }

            if item_type == BoardStackupItemType::Undefined {
                return Err(self.expecting("layer_name"));
            }

            let mut item = BoardStackupItem::new(item_type);
            item.layer_id = layer_id;
            item.layer_name = name;

            if item_type == BoardStackupItemType::Dielectric {
                item.dielectric_layer_id = dielectric_idx;
                dielectric_idx += 1;
            }

            let keep = !duplicated_stackup
                && self.board.design_settings.stackup.list.len() < MAX_STACKUP_ITEMS;

            let mut has_next_sublayer = true;
            let mut sublayer_idx: usize = 0; // sublayer 0 always exists

            while has_next_sublayer {
                has_next_sublayer = false;

                loop {
                    token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token == kw(K::Addsublayer) {
                        has_next_sublayer = true;
                        break;
                    }

                    if token == Token::Left {
                        token = self.next_tok()?;

                        match token {
                            Token::Keyword(K::Type) => {
                                self.need_symbol()?;
                                item.type_name = self.from_utf8();
                                self.need_right()?;
                            }
                            Token::Keyword(K::Thickness) => {
                                let thickness = self.parse_board_units("thickness")?;
                                if let Some(p) = item.dielectric_prms_list.get_mut(sublayer_idx) {
                                    p.thickness = thickness;
                                }

                                token = self.next_tok()?;

                                if token == kw(K::Locked) {
                                    // Dielectric thickness can be locked
                                    // (for impedance controlled layers).
                                    if item_type == BoardStackupItemType::Dielectric {
                                        if let Some(p) =
                                            item.dielectric_prms_list.get_mut(sublayer_idx)
                                        {
                                            p.thickness_locked = true;
                                        }
                                    }
                                    self.need_right()?;
                                }
                                // NOTE(kicad parity): any other token (the
                                // closing `)` of `(thickness v)`, or a stray
                                // `(`) is consumed and dropped exactly like
                                // the C++ switch-case does.
                            }
                            Token::Keyword(K::Material) => {
                                self.need_symbol()?;
                                let material = self.from_utf8();
                                if let Some(p) = item.dielectric_prms_list.get_mut(sublayer_idx) {
                                    p.material = material;
                                }
                                self.need_right()?;
                            }
                            Token::Keyword(K::EpsilonR) => {
                                self.next_tok()?;
                                let v = self.parse_double_cur()?;
                                if let Some(p) = item.dielectric_prms_list.get_mut(sublayer_idx) {
                                    p.epsilon_r = v;
                                }
                                self.need_right()?;
                            }
                            Token::Keyword(K::LossTangent) => {
                                self.next_tok()?;
                                let v = self.parse_double_cur()?;
                                if let Some(p) = item.dielectric_prms_list.get_mut(sublayer_idx) {
                                    p.loss_tangent = v;
                                }
                                self.need_right()?;
                            }
                            Token::Keyword(K::SpecFrequency) => {
                                self.next_tok()?;
                                let v = self.parse_double_cur()?;
                                if let Some(p) = item.dielectric_prms_list.get_mut(sublayer_idx) {
                                    p.spec_freq = v;
                                }
                                self.need_right()?;
                            }
                            Token::Keyword(K::DielectricModel) => {
                                let token = self.next_tok()?;
                                let model = match token {
                                    Token::Keyword(K::Constant) => DielectricModel::Constant,
                                    Token::Keyword(K::DjordjevicSarkar) => {
                                        DielectricModel::DjordjevicSarkar
                                    }
                                    _ => {
                                        return Err(
                                            self.expecting("constant or djordjevic_sarkar")
                                        )
                                    }
                                };
                                if let Some(p) = item.dielectric_prms_list.get_mut(sublayer_idx) {
                                    p.dielectric_model = model;
                                }
                                self.need_right()?;
                            }
                            Token::Keyword(K::Color) => {
                                self.need_symbol()?;
                                let mut name = self.from_utf8();

                                // Older versions didn't store opacity with
                                // custom colors.
                                if name.starts_with('#') && self.required_version < 20210824 {
                                    name = upgrade_legacy_color(&name, item_type);
                                }

                                if let Some(p) = item.dielectric_prms_list.get_mut(sublayer_idx) {
                                    p.color = name;
                                }
                                self.need_right()?;
                            }
                            _ => {
                                // moving target: skip unknown items
                                self.skip_current()?;
                            }
                        }
                    }
                }

                if has_next_sublayer {
                    sublayer_idx += 1;
                    // `AddDielectricPrms( sublayer_idx )`
                    while item.dielectric_prms_list.len() <= sublayer_idx {
                        item.dielectric_prms_list
                            .push(crate::board_stackup::DielectricPrms::default());
                    }
                }
            }

            if keep {
                self.board.design_settings.stackup.list.push(item);
            }
        }

        // Success:
        self.board.design_settings.has_stackup = true;
        Ok(())
    }

    /// `parseSetup()`.
    pub(crate) fn parse_setup(&mut self) -> Result<(), Error> {
        // Missing soldermask min width value means the user has set the value
        // to 0 and not the default value (0.25mm).
        self.board.design_settings.solder_mask_min_width = 0;

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::Stackup) => self.parse_board_stackup()?,

                Token::Keyword(K::LastTraceWidth) => {
                    // not used now
                    self.parse_board_units("last_trace_width")?;
                    self.need_right()?;
                }

                Token::Keyword(K::UserTraceWidth) => {
                    // Make room for the netclass value
                    if self.board.design_settings.track_width_list.is_empty() {
                        self.board.design_settings.track_width_list.push(0);
                    }

                    let track_width = self.parse_board_units("user_trace_width")?;
                    self.board.design_settings.track_width_list.push(track_width);
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::TraceClearance) => {
                    let v = self.parse_board_units("trace_clearance")?;
                    self.board.design_settings.legacy_default_netclass.clearance = Some(v);
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::ZoneClearance) => {
                    self.board
                        .design_settings
                        .default_zone_settings
                        .zone_clearance = self.parse_board_units("zone_clearance")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::Zone45Only) => {
                    // legacy setting
                    self.parse_bool()?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::ClearanceMin) => {
                    self.board.design_settings.min_clearance =
                        self.parse_board_units("clearance_min")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::TraceMin) => {
                    self.board.design_settings.track_min_width =
                        self.parse_board_units("trace_min")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::ViaSize) => {
                    let v = self.parse_board_units("via_size")?;
                    self.board
                        .design_settings
                        .legacy_default_netclass
                        .via_diameter = Some(v);
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::ViaDrill) => {
                    let v = self.parse_board_units("via_drill")?;
                    self.board.design_settings.legacy_default_netclass.via_drill = Some(v);
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::ViaMinAnnulus) => {
                    self.board.design_settings.vias_min_annular_width =
                        self.parse_board_units("via_min_annulus")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::ViaMinSize) => {
                    self.board.design_settings.vias_min_size =
                        self.parse_board_units("via_min_size")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::ThroughHoleMin) => {
                    self.board.design_settings.min_through_drill =
                        self.parse_board_units("through_hole_min")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                // Legacy token for T_through_hole_min
                Token::Keyword(K::ViaMinDrill) => {
                    self.board.design_settings.min_through_drill =
                        self.parse_board_units("via_min_drill")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::HoleToHoleMin) => {
                    self.board.design_settings.hole_to_hole_min =
                        self.parse_board_units("hole_to_hole_min")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::UserVia) => {
                    let via_size = self.parse_board_units("user via size")?;
                    let via_drill = self.parse_board_units("user via drill")?;

                    // Make room for the netclass value
                    if self.board.design_settings.vias_dimensions_list.is_empty() {
                        self.board
                            .design_settings
                            .vias_dimensions_list
                            .push(ViaDimension {
                                diameter: 0,
                                drill: 0,
                            });
                    }

                    self.board
                        .design_settings
                        .vias_dimensions_list
                        .push(ViaDimension {
                            diameter: via_size,
                            drill: via_drill,
                        });
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::UviaSize) => {
                    let v = self.parse_board_units("uvia_size")?;
                    self.board
                        .design_settings
                        .legacy_default_netclass
                        .uvia_diameter = Some(v);
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::UviaDrill) => {
                    let v = self.parse_board_units("uvia_drill")?;
                    self.board.design_settings.legacy_default_netclass.uvia_drill = Some(v);
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::UviasAllowed) => {
                    self.parse_bool()?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::BlindBuriedViasAllowed) => {
                    self.parse_bool()?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::UviaMinSize) => {
                    self.board.design_settings.micro_vias_min_size =
                        self.parse_board_units("uvia_min_size")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::UviaMinDrill) => {
                    self.board.design_settings.micro_vias_min_drill =
                        self.parse_board_units("uvia_min_drill")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::UserDiffPair) => {
                    let width = self.parse_board_units("user diff-pair width")?;
                    let gap = self.parse_board_units("user diff-pair gap")?;
                    let via_gap = self.parse_board_units("user diff-pair via gap")?;

                    self.board
                        .design_settings
                        .diff_pair_dimensions_list
                        .push(DiffPairDimension {
                            width,
                            gap,
                            via_gap,
                        });
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                // note: legacy (pre-6.0) tokens
                Token::Keyword(K::SegmentWidth) => {
                    self.board.design_settings.line_thickness[LAYER_CLASS_COPPER] =
                        self.parse_board_units("segment_width")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::EdgeWidth) => {
                    self.board.design_settings.line_thickness[LAYER_CLASS_EDGES] =
                        self.parse_board_units("edge_width")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::ModEdgeWidth) => {
                    self.board.design_settings.line_thickness[LAYER_CLASS_SILK] =
                        self.parse_board_units("mod_edge_width")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::PcbTextWidth) => {
                    self.board.design_settings.text_thickness[LAYER_CLASS_COPPER] =
                        self.parse_board_units("pcb_text_width")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::ModTextWidth) => {
                    self.board.design_settings.text_thickness[LAYER_CLASS_SILK] =
                        self.parse_board_units("mod_text_width")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::PcbTextSize) => {
                    self.board.design_settings.text_size[LAYER_CLASS_COPPER].x =
                        self.parse_board_units("pcb text width")?;
                    self.board.design_settings.text_size[LAYER_CLASS_COPPER].y =
                        self.parse_board_units("pcb text height")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::ModTextSize) => {
                    self.board.design_settings.text_size[LAYER_CLASS_SILK].x =
                        self.parse_board_units("footprint text width")?;
                    self.board.design_settings.text_size[LAYER_CLASS_SILK].y =
                        self.parse_board_units("footprint text height")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::Defaults) => {
                    self.parse_defaults()?;
                    self.board.legacy_design_settings_loaded = true;
                }

                Token::Keyword(K::PadSize) => {
                    // NOTE(kicad parity): stored in the master pad
                    // (m_Pad_Master), which is not part of the data model.
                    self.parse_board_units("master pad width")?;
                    self.parse_board_units("master pad height")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::PadDrill) => {
                    // NOTE(kicad parity): master pad drill, see above.
                    self.parse_board_units("pad_drill")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::PadToMaskClearance) => {
                    self.board.design_settings.solder_mask_expansion =
                        self.parse_board_units("pad_to_mask_clearance")?;
                    self.need_right()?;
                }

                Token::Keyword(K::SolderMaskMinWidth) => {
                    self.board.design_settings.solder_mask_min_width =
                        self.parse_board_units("solder_mask_min_width")?;
                    self.need_right()?;
                }

                Token::Keyword(K::PadToPasteClearance) => {
                    self.board.design_settings.solder_paste_margin =
                        self.parse_board_units("pad_to_paste_clearance")?;
                    self.need_right()?;
                }

                Token::Keyword(K::PadToPasteClearanceRatio) => {
                    self.board.design_settings.solder_paste_margin_ratio =
                        self.parse_double("pad_to_paste_clearance_ratio")?;
                    self.need_right()?;
                }

                Token::Keyword(K::AllowSoldermaskBridgesInFootprints) => {
                    self.board.design_settings.allow_soldermask_bridges_in_fps =
                        self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Tenting) => {
                    let (front, back) = self.parse_front_back_opt_bool(true)?;
                    self.board.design_settings.tent_vias_front = front.unwrap_or(false);
                    self.board.design_settings.tent_vias_back = back.unwrap_or(false);
                }

                Token::Keyword(K::Covering) => {
                    let (front, back) = self.parse_front_back_opt_bool(false)?;
                    self.board.design_settings.cover_vias_front = front.unwrap_or(false);
                    self.board.design_settings.cover_vias_back = back.unwrap_or(false);
                }

                Token::Keyword(K::Plugging) => {
                    let (front, back) = self.parse_front_back_opt_bool(false)?;
                    self.board.design_settings.plug_vias_front = front.unwrap_or(false);
                    self.board.design_settings.plug_vias_back = back.unwrap_or(false);
                }

                Token::Keyword(K::Capping) => {
                    self.board.design_settings.cap_vias = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Filling) => {
                    self.board.design_settings.fill_vias = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::AuxAxisOrigin) => {
                    let x = self.parse_board_units("auxiliary origin X")?;
                    let y = self.parse_board_units("auxiliary origin Y")?;
                    self.board.design_settings.aux_origin = kicad_math::vector2d::Vector2I::new(x, y);
                    self.need_right()?;
                }

                Token::Keyword(K::GridOrigin) => {
                    let x = self.parse_board_units("grid origin X")?;
                    let y = self.parse_board_units("grid origin Y")?;
                    self.board.design_settings.grid_origin =
                        kicad_math::vector2d::Vector2I::new(x, y);
                    self.need_right()?;
                }

                // Stored in board prior to 6.0
                Token::Keyword(K::VisibleElements) => {
                    // NOTE(kicad parity): the C++ stores the bits in the GAL
                    // visibility set (m_LegacyVisibleItems); the data model
                    // has no GAL state, so the value is consumed and dropped.
                    self.parse_hex()?;
                    self.need_right()?;
                }

                Token::Keyword(K::MaxError) => {
                    self.board.design_settings.max_error = self.parse_board_units("max_error")?;
                    self.board.legacy_design_settings_loaded = true;
                    self.need_right()?;
                }

                Token::Keyword(K::FilledAreasThickness) => {
                    // Ignore this value, it is not used anymore.
                    self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Pcbplotparams) => {
                    let mut plot_params = crate::pcb_plot_params::PcbPlotParams::default();
                    crate::pcb_plot_params_parser::parse_pcb_plot_params(
                        &mut self.lexer,
                        &mut plot_params,
                        self.required_version,
                    )?;

                    if let Some(via_on_mask) = plot_params.legacy_plot_via_on_mask_layer {
                        let tent = !via_on_mask;
                        self.board.design_settings.tent_vias_front = tent;
                        self.board.design_settings.tent_vias_back = tent;
                    }

                    self.board.design_settings.plot_options = plot_params;
                }

                Token::Keyword(K::ZoneDefaults) => {
                    let mut settings =
                        std::mem::take(&mut self.board.design_settings.default_zone_settings);
                    self.parse_zone_defaults(&mut settings)?;
                    self.board.design_settings.default_zone_settings = settings;
                }

                _ => return Err(self.unexpected(self.lexer.curr_text())),
            }
        }

        // Set up a default stackup in case the file doesn't define one, now
        // that we know the enabled layers.
        if !self.board.design_settings.has_stackup {
            let copper_count = self.board.copper_layer_count();
            let enabled = self.board.enabled_layers();
            let bds = &mut self.board.design_settings;
            let thickness = bds.board_thickness;
            bds.stackup.list.clear();
            bds.stackup
                .build_default_stackup_list(Some((enabled, copper_count, thickness)), copper_count);
        }

        Ok(())
    }

    /// `parseZoneDefaults( ZONE_SETTINGS& )`.
    pub(crate) fn parse_zone_defaults(
        &mut self,
        zone_settings: &mut ZoneSettings,
    ) -> Result<(), Error> {
        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::Property) => {
                    self.parse_zone_layer_property(&mut zone_settings.layer_properties)?;
                }
                _ => return Err(self.unexpected(self.lexer.curr_text())),
            }
        }

        Ok(())
    }

    /// `parseZoneLayerProperty()`.
    pub(crate) fn parse_zone_layer_property(
        &mut self,
        properties: &mut std::collections::BTreeMap<PcbLayerId, ZoneLayerProperties>,
    ) -> Result<(), Error> {
        let mut layer: Option<PcbLayerId> = None;
        let mut props = ZoneLayerProperties::default();

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::Layer) => {
                    layer = Some(self.parse_board_item_layer()?);
                    self.need_right()?;
                }
                Token::Keyword(K::HatchPosition) => {
                    props.hatching_offset = Some(self.parse_xy()?);
                    self.need_right()?;
                }
                _ => return Err(self.unexpected(self.lexer.curr_text())),
            }
        }

        // NOTE(kicad parity): the C++ inserts with UNDEFINED_LAYER when no
        // layer token was present; the map key type forces us to skip the
        // (meaningless) entry instead.
        if let Some(layer) = layer {
            properties.entry(layer).or_insert(props);
        }

        Ok(())
    }

    /// `parseDefaults( BOARD_DESIGN_SETTINGS& )`.
    pub(crate) fn parse_defaults(&mut self) -> Result<(), Error> {
        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::EdgeClearance) => {
                    self.board.design_settings.copper_edge_clearance =
                        self.parse_board_units("edge_clearance")?;
                    self.board.legacy_copper_edge_clearance_loaded = true;
                    self.need_right()?;
                }
                Token::Keyword(K::CopperLineWidth) => {
                    self.board.design_settings.line_thickness[LAYER_CLASS_COPPER] =
                        self.parse_board_units("copper_line_width")?;
                    self.need_right()?;
                }
                Token::Keyword(K::CopperTextDims) => {
                    self.parse_default_text_dims(LAYER_CLASS_COPPER)?;
                }
                Token::Keyword(K::CourtyardLineWidth) => {
                    self.board.design_settings.line_thickness[LAYER_CLASS_COURTYARD] =
                        self.parse_board_units("courtyard_line_width")?;
                    self.need_right()?;
                }
                Token::Keyword(K::EdgeCutsLineWidth) => {
                    self.board.design_settings.line_thickness[LAYER_CLASS_EDGES] =
                        self.parse_board_units("edge_cuts_line_width")?;
                    self.need_right()?;
                }
                Token::Keyword(K::SilkLineWidth) => {
                    self.board.design_settings.line_thickness[LAYER_CLASS_SILK] =
                        self.parse_board_units("silk_line_width")?;
                    self.need_right()?;
                }
                Token::Keyword(K::SilkTextDims) => {
                    self.parse_default_text_dims(LAYER_CLASS_SILK)?;
                }
                Token::Keyword(K::FabLayersLineWidth) => {
                    self.board.design_settings.line_thickness[LAYER_CLASS_FAB] =
                        self.parse_board_units("fab_layers_line_width")?;
                    self.need_right()?;
                }
                Token::Keyword(K::FabLayersTextDims) => {
                    self.parse_default_text_dims(LAYER_CLASS_FAB)?;
                }
                Token::Keyword(K::OtherLayersLineWidth) => {
                    self.board.design_settings.line_thickness[LAYER_CLASS_OTHERS] =
                        self.parse_board_units("other_layers_line_width")?;
                    self.need_right()?;
                }
                Token::Keyword(K::OtherLayersTextDims) => {
                    self.parse_default_text_dims(LAYER_CLASS_OTHERS)?;
                }
                Token::Keyword(K::DimensionUnits) => {
                    let v = self.parse_int("dimension units")?;
                    // static_cast<DIM_UNITS_MODE>
                    self.board.design_settings.dimension_units_mode = match v {
                        0 => DimUnitsMode::Inch,
                        1 => DimUnitsMode::Mils,
                        2 => DimUnitsMode::Mm,
                        _ => DimUnitsMode::Automatic,
                    };
                    self.need_right()?;
                }
                Token::Keyword(K::DimensionPrecision) => {
                    let v = self.parse_int("dimension precision")?;
                    self.board.design_settings.dimension_precision =
                        dim_precision_from_int(v);
                    self.need_right()?;
                }
                _ => return Err(self.unexpected(self.lexer.curr_text())),
            }
        }

        Ok(())
    }

    /// `parseDefaultTextDims()`.
    pub(crate) fn parse_default_text_dims(&mut self, layer_class: usize) -> Result<(), Error> {
        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Size) => {
                    self.board.design_settings.text_size[layer_class].x =
                        self.parse_board_units("default text size X")?;
                    self.board.design_settings.text_size[layer_class].y =
                        self.parse_board_units("default text size Y")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Thickness) => {
                    self.board.design_settings.text_thickness[layer_class] =
                        self.parse_board_units("default text width")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Italic) => {
                    self.board.design_settings.text_italic[layer_class] = true;
                }
                Token::Keyword(K::KeepUpright) => {
                    self.board.design_settings.text_upright[layer_class] = true;
                }
                _ => return Err(self.expecting("size, thickness, italic or keep_upright")),
            }
        }

        Ok(())
    }

    /// `parseNETINFO_ITEM()`.
    pub(crate) fn parse_netinfo_item(&mut self) -> Result<(), Error> {
        let net_code = self.parse_int("net number")?;

        self.need_symbol_or_number()?;
        let mut name = self.from_utf8();

        if self.required_version < 20210606 {
            name = super::convert_to_new_overbar_notation(&name);
        }

        self.need_right()?;

        // net 0 should already be in the list, so store this net if it is
        // not net 0, or if net 0 does not exist.
        if net_code > crate::netinfo::UNCONNECTED
            || self
                .board
                .net_info
                .net_by_code(crate::netinfo::UNCONNECTED)
                .is_none()
        {
            let assigned = self
                .board
                .net_info
                .append_net(NetinfoItem::new(name, net_code));

            // Store the new code mapping
            self.push_value_into_map(net_code, assigned);
        }

        Ok(())
    }

    /// `parseNET_CHAINS_SECTION()`.
    pub(crate) fn parse_net_chains_section(&mut self) -> Result<(), Error> {
        loop {
            let mut token = self.next_tok()?;

            if token == Token::Right || token == Token::Eof {
                break;
            } else if token == Token::Left {
                token = self.next_tok()?;
            }

            if token != kw(K::NetChain) {
                self.skip_current()?;
                continue;
            }

            let mut name = String::new();
            let mut net_codes: Vec<i32> = Vec::new();
            let mut net_names: Vec<String> = Vec::new();
            let mut pad_uuids: [Option<kicad_core::kiid::Kiid>; 2] = [None, None];
            let mut pad_count = 0usize;

            loop {
                let mut t = self.next_tok()?;

                if t == Token::Right || t == Token::Eof {
                    break;
                } else if t == Token::Left {
                    t = self.next_tok()?;
                }

                match t {
                    Token::Keyword(K::Name) => {
                        self.need_symbol_or_number()?;
                        name = self.from_utf8();
                        self.need_right()?;
                    }
                    Token::Keyword(K::Members) => loop {
                        let mut mt = self.next_tok()?;
                        if mt == Token::Right {
                            break;
                        }
                        if mt == Token::Left {
                            mt = self.next_tok()?;
                        }

                        if mt == kw(K::Net) {
                            // net code (legacy) or net name (current)
                            let tok = self.next_tok()?;
                            if tok == Token::Number {
                                net_codes.push(super::strtol10(self.cur_text()));
                            } else {
                                net_names.push(self.from_utf8());
                            }
                            self.need_right()?;
                        } else if mt == kw(K::Member) {
                            // legacy style (member (net <code>)) wrapper
                            let mut inner = self.next_tok()?;
                            if inner == Token::Left {
                                inner = self.next_tok()?;
                            }
                            if inner == kw(K::Net) {
                                let tok2 = self.next_tok()?;
                                if tok2 == Token::Number {
                                    net_codes.push(super::strtol10(self.cur_text()));
                                } else {
                                    net_names.push(self.from_utf8());
                                }
                                self.need_right()?;
                            }
                            self.need_right()?;
                        } else {
                            self.skip_current()?;
                        }
                    },
                    Token::Keyword(K::TerminalPad) if pad_count < 2 => {
                        self.need_symbol_or_number()?;
                        pad_uuids[pad_count] =
                            Some(kicad_core::kiid::Kiid::from_string(&self.from_utf8()));
                        pad_count += 1;
                        self.need_right()?;
                    }
                    _ => {
                        self.skip_current()?;
                    }
                }
            }

            let mut resolved_codes: Vec<i32> = Vec::new();

            for code in net_codes {
                let mut internal_code = code;

                if code >= 0
                    && (code as usize) < self.net_codes.len()
                    && self.net_codes[code as usize] != 0
                {
                    internal_code = self.net_codes[code as usize];
                }

                if self.board.net_info.net_by_code(internal_code).is_some() {
                    resolved_codes.push(internal_code);
                }
            }

            for net_name in net_names {
                if let Some(net) = self.board.net_info.net_by_name(&net_name) {
                    resolved_codes.push(net.net_code);
                }
            }

            for code in resolved_codes {
                if let Some(net) = self.board.net_info.net_by_code_mut(code) {
                    net.net_chain = name.clone();

                    let n = pad_count.min(2);
                    net.terminal_pad_uuids[..n].copy_from_slice(&pad_uuids[..n]);
                }
            }
        }

        Ok(())
    }

    /// `parseNETCLASS()`.
    pub(crate) fn parse_netclass(&mut self) -> Result<(), Error> {
        let mut nc = LegacyNetclass::default();

        // Read netclass name (can be a name or just a number like track width)
        self.need_symbol_or_number()?;
        nc.name = self.from_utf8();
        self.need_symbol()?;
        nc.description = self.from_utf8();

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::Clearance) => {
                    nc.clearance = Some(self.parse_board_units("clearance")?);
                }
                Token::Keyword(K::TraceWidth) => {
                    nc.track_width = Some(self.parse_board_units("trace_width")?);
                }
                Token::Keyword(K::ViaDia) => {
                    nc.via_diameter = Some(self.parse_board_units("via_dia")?);
                }
                Token::Keyword(K::ViaDrill) => {
                    nc.via_drill = Some(self.parse_board_units("via_drill")?);
                }
                Token::Keyword(K::UviaDia) => {
                    nc.uvia_diameter = Some(self.parse_board_units("uvia_dia")?);
                }
                Token::Keyword(K::UviaDrill) => {
                    nc.uvia_drill = Some(self.parse_board_units("uvia_drill")?);
                }
                Token::Keyword(K::DiffPairWidth) => {
                    nc.diff_pair_width = Some(self.parse_board_units("diff_pair_width")?);
                }
                Token::Keyword(K::DiffPairGap) => {
                    nc.diff_pair_gap = Some(self.parse_board_units("diff_pair_gap")?);
                }
                Token::Keyword(K::AddNet) => {
                    self.need_symbol_or_number()?;

                    let mut net_name = self.from_utf8();

                    if self.required_version < 20210606 {
                        net_name = super::convert_to_new_overbar_notation(&net_name);
                    }

                    self.board
                        .design_settings
                        .legacy_netclass_patterns
                        .push((net_name, nc.name.clone()));
                }
                _ => {
                    return Err(self.expecting(
                        "clearance, trace_width, via_dia, via_drill, uvia_dia, uvia_drill, \
                         diff_pair_width, diff_pair_gap or add_net",
                    ))
                }
            }

            self.need_right()?;
        }

        let bds = &mut self.board.design_settings;

        let has_netclass = bds.legacy_netclasses.iter().any(|c| c.name == nc.name);

        if has_netclass {
            // Must have been a name conflict; this is a bad board file.
            return Err(self.io_error(format!(
                "Duplicate NETCLASS name '{}' in file '{}' at line {}, offset {}.",
                nc.name,
                self.lexer.cur_source(),
                self.lexer.cur_line_number(),
                self.lexer.cur_offset(),
            )));
        } else if nc.name == bds.legacy_default_netclass.name {
            bds.legacy_default_netclass = nc;
        } else {
            bds.legacy_netclasses.push(nc);
        }

        Ok(())
    }

    /// `parseBoardProperty()`.
    pub(crate) fn parse_board_property(&mut self) -> Result<(String, String), Error> {
        self.need_symbol()?;
        let name = self.from_utf8();
        self.need_symbol()?;
        let value = self.from_utf8();
        self.need_right()?;
        Ok((name, value))
    }

    /// `parseVariants()`.
    pub(crate) fn parse_variants(&mut self) -> Result<(), Error> {
        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            if token == kw(K::Variant) {
                let mut variant_name = String::new();
                let mut description = String::new();

                loop {
                    let mut token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token == Token::Left {
                        token = self.next_tok()?;
                    }

                    match token {
                        Token::Keyword(K::Name) => {
                            self.need_symbol()?;
                            variant_name = self.from_utf8();
                            self.need_right()?;
                        }
                        Token::Keyword(K::Description) => {
                            self.need_symbol()?;
                            description = self.from_utf8();
                            self.need_right()?;
                        }
                        _ => return Err(self.expecting("name or description")),
                    }
                }

                if !variant_name.is_empty() {
                    self.board.variants.insert(variant_name, description);
                }
            } else {
                return Err(self.expecting_tok(kw(K::Variant)));
            }
        }

        Ok(())
    }

    /// `parseTEARDROP_PARAMETERS()`.
    pub(crate) fn parse_teardrop_parameters(
        &mut self,
        td_params: &mut TeardropParameters,
    ) -> Result<(), Error> {
        td_params.enabled = false;
        td_params.allow_use_two_tracks = false;
        td_params.td_on_pads_in_zones = true;

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Enabled) => {
                    td_params.enabled = self.parse_maybe_absent_bool(true)?;
                }
                Token::Keyword(K::AllowTwoSegments) => {
                    td_params.allow_use_two_tracks = self.parse_maybe_absent_bool(true)?;
                }
                Token::Keyword(K::PreferZoneConnections) => {
                    td_params.td_on_pads_in_zones = !self.parse_maybe_absent_bool(false)?;
                }
                Token::Keyword(K::BestLengthRatio) => {
                    td_params.best_length_ratio = self.parse_double("teardrop best length ratio")?;
                    self.need_right()?;
                }
                Token::Keyword(K::MaxLength) => {
                    td_params.td_max_len = self.parse_board_units("teardrop max length")?;
                    self.need_right()?;
                }
                Token::Keyword(K::BestWidthRatio) => {
                    td_params.best_width_ratio = self.parse_double("teardrop best width ratio")?;
                    self.need_right()?;
                }
                Token::Keyword(K::MaxWidth) => {
                    td_params.td_max_width = self.parse_board_units("teardrop max width")?;
                    self.need_right()?;
                }
                // Legacy token
                Token::Keyword(K::CurvePoints) => {
                    td_params.curved_edges = self.parse_int("teardrop curve points count")? > 0;
                    self.need_right()?;
                }
                Token::Keyword(K::CurvedEdges) => {
                    td_params.curved_edges = self.parse_maybe_absent_bool(true)?;
                }
                Token::Keyword(K::FilterRatio) => {
                    td_params.width_to_size_filter_ratio =
                        self.parse_double("teardrop filter ratio")?;
                    self.need_right()?;
                }
                _ => {
                    return Err(self.expecting(
                        "enabled, allow_two_segments, prefer_zone_connections, \
                         best_length_ratio, max_length, best_width_ratio, max_width, \
                         curve_points or filter_ratio",
                    ))
                }
            }
        }

        Ok(())
    }
}

/// `static_cast<DIM_PRECISION>( parseInt(...) )` — out-of-range values are
/// preserved by the C++ as raw ints; clamp into the closest valid variant.
pub(crate) fn dim_precision_from_int(v: i32) -> DimPrecision {
    match v {
        0 => DimPrecision::X,
        1 => DimPrecision::XX,
        2 => DimPrecision::XXx,
        3 => DimPrecision::XXxx,
        4 => DimPrecision::XXxxx,
        5 => DimPrecision::XXxxxx,
        6 => DimPrecision::VVv,
        7 => DimPrecision::VVvv,
        8 => DimPrecision::VVvvv,
        9 => DimPrecision::VVvvvv,
        v if v < 0 => DimPrecision::X,
        _ => DimPrecision::VVvvvv,
    }
}

/// Color upgrade for stackup colors saved before 20210824 (no alpha):
/// `#RRGGBB` → `#RRGGBBAA` with the soldermask opacity for mask layers.
fn upgrade_legacy_color(name: &str, item_type: BoardStackupItemType) -> String {
    /// `DEFAULT_SOLDERMASK_OPACITY` (`stackup_predefined_prms.h:63`).
    const DEFAULT_SOLDERMASK_OPACITY: f64 = 0.83;

    let hex = &name[1..];

    let parse2 = |i: usize| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);

    if hex.len() < 6 {
        return name.to_string();
    }

    let (r, g, b) = (parse2(0), parse2(2), parse2(4));
    let alpha = if item_type == BoardStackupItemType::Soldermask {
        DEFAULT_SOLDERMASK_OPACITY
    } else {
        1.0
    };

    // COLOR4D::ToColour(): channel = (CHAN_T)( a * 255 + 0.5 )
    let a = (alpha * 255.0 + 0.5) as u8;

    format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
}

// silence unused-import warnings until all submodules land
#[allow(unused_imports)]
use Tok as _Tok;
#[allow(unused_imports)]
use PCB_IU_SCALE as _PCB_IU_SCALE;
#[allow(unused_imports)]
use BoardDesignSettings as _Bds;
