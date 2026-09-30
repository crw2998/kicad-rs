//! `parseFOOTPRINT` / `parseFOOTPRINT_unchecked`, `parseFootprintStackup`
//! and `parseFootprintVariant`.

use kicad_math::eda_angle::EdaAngle;
use kicad_math::vector2d::Vector2I;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::Token;

use crate::board::SEXPR_BOARD_FILE_VERSION;
use crate::footprint::{
    Footprint, FootprintGraphicItem, FootprintStackup, FootprintVariant, FpUnitInfo,
    FP_ALLOW_MISSING_COURTYARD, FP_ALLOW_SOLDERMASK_BRIDGES, FP_BOARD_ONLY, FP_DNP, FP_EXCLUDE_FROM_BOM, FP_EXCLUDE_FROM_POS_FILES, FP_SMD,
    FP_THROUGH_HOLE,
};
use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::pcb_field::{FieldT, PcbField};
use crate::zones::ZoneConnection;

use super::texts::FpTextItem;
use super::{kw, GroupParent, K, PcbIoKicadSexprParser, LEGACY_NET_TIES};

impl PcbIoKicadSexprParser<'_> {
    /// `parseFOOTPRINT()` (wraps `parseFOOTPRINT_unchecked` with the
    /// FUTURE_FORMAT_ERROR promotion).
    pub(crate) fn parse_footprint_checked(&mut self) -> Result<Footprint, Error> {
        match self.parse_footprint_unchecked() {
            Ok(fp) => Ok(fp),
            Err(err) => Err(self.wrap_too_recent(err)),
        }
    }

    /// `parseFOOTPRINT_unchecked()`.
    pub(crate) fn parse_footprint_unchecked(&mut self) -> Result<Footprint, Error> {
        let mut footprint = Footprint::default();
        let mut attributes: i32 = 0;
        let mut fpid = kicad_eda::lib_id::LibId::default();

        let token = self.next_tok()?;

        if !token.is_symbol() && !token.is_number() {
            return Err(self.expecting("symbol|number"));
        }

        let name = self.from_utf8();

        if !name.is_empty() {
            match kicad_eda::lib_id::LibId::parse(&name) {
                Ok(id) => fpid = id,
                Err(_) => {
                    return Err(self.io_error(format!(
                        "Invalid footprint ID in\nfile: {}\nline: {}\noffset: {}.",
                        self.lexer.cur_source(),
                        self.lexer.cur_line_number(),
                        self.lexer.cur_offset()
                    )));
                }
            }
        }

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Version) => {
                    // A footprint nested in a PCB could declare its own
                    // version; take the greater one.
                    let text = self.from_utf8();
                    let this_version = self.parse_int(&text)?;
                    self.need_right()?;
                    self.required_version = self.required_version.max(this_version);
                    self.too_recent = self.required_version > SEXPR_BOARD_FILE_VERSION;
                    self.lexer.set_knows_bar(self.required_version >= 20240706);
                    footprint.file_format_version_at_load = this_version;
                }

                Token::Keyword(K::Generator) => {
                    // Ignored when parsing (manual indication of provenance).
                    self.need_symbol()?;
                    self.need_right()?;
                }

                Token::Keyword(K::GeneratorVersion) => {
                    self.need_symbol()?;
                    self.generator_version = self.from_utf8();
                    self.need_right()?;
                    self.check_version()?;
                }

                Token::Keyword(K::Locked) => {
                    let locked = self.parse_maybe_absent_bool(true)?;
                    footprint.set_locked(locked);
                }

                Token::Keyword(K::Placed) => {
                    let placed = self.parse_maybe_absent_bool(true)?;
                    if placed {
                        footprint.fp_status |= crate::footprint::FP_IS_PLACED;
                    } else {
                        footprint.fp_status &= !crate::footprint::FP_IS_PLACED;
                    }
                }

                Token::Keyword(K::Layer) => {
                    // Footprints can only be on the front or back side.
                    let layer = self.parse_board_item_layer()?;
                    footprint.item.layer = if layer == PcbLayerId::BCu {
                        PcbLayerId::BCu
                    } else {
                        PcbLayerId::FCu
                    };
                    self.need_right()?;
                }

                Token::Keyword(K::Stackup) => {
                    self.parse_footprint_stackup(&mut footprint)?;
                }

                Token::Keyword(K::Tedit) => {
                    let tedit = self.parse_hex()?;
                    footprint.last_edit_time = tedit;
                    self.need_right()?;
                }

                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    footprint.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::At) => {
                    let x = self.parse_board_units("X coordinate")?;
                    let y = self.parse_board_units("Y coordinate")?;
                    footprint.pos = Vector2I::new(x, y);
                    let token = self.next_tok()?;

                    if token == Token::Number {
                        footprint.orientation = EdaAngle::from_degrees(self.parse_double_cur()?);
                        self.need_right()?;
                    } else if token != Token::Right {
                        return Err(self.expecting_tok(Token::Right));
                    }
                }

                Token::Keyword(K::Descr) => {
                    // some symbols can be 0508, so a number is also a symbol
                    self.need_symbol_or_number()?;
                    footprint.lib_description = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::Tags) => {
                    self.need_symbol_or_number()?;
                    footprint.keywords = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::Property) => {
                    self.parse_footprint_property(&mut footprint)?;
                }

                Token::Keyword(K::Path) => {
                    // Paths can be numerical so a number is also a symbol here
                    self.need_symbol_or_number()?;
                    footprint.path = kicad_core::kiid::KiidPath::from_string(&self.from_utf8());
                    self.need_right()?;
                }

                Token::Keyword(K::Sheetname) => {
                    self.need_symbol()?;
                    footprint.sheetname = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::Sheetfile) => {
                    self.need_symbol()?;
                    footprint.sheetfile = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::Units) => {
                    // (units (unit (name "A") (pins "1" "2" ...)) ...)
                    let mut unit_infos: Vec<FpUnitInfo> = Vec::new();

                    loop {
                        let mut token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token == Token::Left {
                            token = self.next_tok()?;
                        }

                        if token == kw(K::Unit) {
                            let mut info = FpUnitInfo::default();

                            loop {
                                let mut token = self.next_tok()?;
                                if token == Token::Right {
                                    break;
                                }

                                if token == Token::Left {
                                    token = self.next_tok()?;
                                }

                                if token == kw(K::Name) {
                                    self.need_symbol_or_number()?;
                                    info.unit_name = self.from_utf8();
                                    self.need_right()?;
                                } else if token == kw(K::Pins) {
                                    loop {
                                        let token = self.next_tok()?;
                                        if token == Token::Right {
                                            break;
                                        }

                                        if token == Token::String || token == Token::Number {
                                            info.pins.push(self.from_utf8());
                                        } else {
                                            return Err(self.expecting("pin number"));
                                        }
                                    }
                                } else {
                                    // Unknown sub-token inside unit; skip.
                                    self.skip_current()?;
                                }
                            }

                            unit_infos.push(info);
                        } else {
                            // Unknown entry under units; skip
                            self.skip_current()?;
                        }
                    }

                    if !unit_infos.is_empty() {
                        footprint.unit_infos = unit_infos;
                    }
                }

                Token::Keyword(K::AutoplaceCost90) | Token::Keyword(K::AutoplaceCost180) => {
                    self.parse_int("legacy auto-place cost")?;
                    self.need_right()?;
                }

                Token::Keyword(K::PrivateLayers) => {
                    let mut private_layers = Lset::new();

                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        match self.layer_indices.get(self.lexer.curr_text()) {
                            Some(&layer) => {
                                private_layers.set(layer);
                            }
                            None => return Err(self.expecting("layer name")),
                        }
                    }

                    if self.required_version < 20220427 {
                        private_layers.reset(PcbLayerId::EdgeCuts);
                        private_layers.reset(PcbLayerId::Margin);
                    }

                    footprint.private_layers = private_layers;
                }

                Token::Keyword(K::NetTiePadGroups) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    footprint.net_tie_pad_groups.push(self.from_utf8());
                },

                Token::Keyword(K::DuplicatePadNumbersAreJumpers) => {
                    footprint.duplicate_pad_numbers_are_jumpers = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::JumperPadGroups) => {
                    // Formatted only when at least one group exists.
                    let mut current_group: Option<Vec<String>> = None;

                    loop {
                        let token = self.next_tok()?;

                        match token {
                            Token::Left => {
                                current_group = Some(Vec::new());
                            }
                            Token::String => {
                                if let Some(group) = current_group.as_mut() {
                                    let name = self.from_utf8();
                                    if !group.contains(&name) {
                                        group.push(name);
                                    }
                                }
                            }
                            Token::Right => {
                                match current_group.take() {
                                    Some(group) => footprint.jumper_pad_groups.push(group),
                                    None => break,
                                }
                            }
                            _ => return Err(self.expecting("list of pad names")),
                        }
                    }
                }

                Token::Keyword(K::SolderMaskMargin) => {
                    footprint.solder_mask_margin =
                        Some(self.parse_board_units("local solder mask margin value")?);
                    self.need_right()?;

                    // In pre-9.0 files "0" meant inherit.
                    if self.required_version <= 20240201
                        && footprint.solder_mask_margin == Some(0)
                    {
                        footprint.solder_mask_margin = None;
                    }
                }

                Token::Keyword(K::SolderPasteMargin) => {
                    footprint.solder_paste_margin =
                        Some(self.parse_board_units("local solder paste margin value")?);
                    self.need_right()?;

                    if self.required_version <= 20240201
                        && footprint.solder_paste_margin == Some(0)
                    {
                        footprint.solder_paste_margin = None;
                    }
                }

                // solder_paste_ratio is the legacy token
                Token::Keyword(K::SolderPasteRatio) | Token::Keyword(K::SolderPasteMarginRatio) => {
                    footprint.solder_paste_margin_ratio =
                        Some(self.parse_double("local solder paste margin ratio value")?);
                    self.need_right()?;

                    if self.required_version <= 20240201
                        && footprint.solder_paste_margin_ratio == Some(0.0)
                    {
                        footprint.solder_paste_margin_ratio = None;
                    }
                }

                Token::Keyword(K::Clearance) => {
                    footprint.clearance = Some(self.parse_board_units("local clearance value")?);
                    self.need_right()?;

                    if self.required_version <= 20240201 && footprint.clearance == Some(0) {
                        footprint.clearance = None;
                    }
                }

                Token::Keyword(K::ZoneConnect) => {
                    footprint.zone_connection =
                        zone_connection_from_int(self.parse_int("zone connection value")?);
                    self.need_right()?;
                }

                Token::Keyword(K::ThermalWidth) | Token::Keyword(K::ThermalGap) => {
                    // Never exposed in the GUI.
                    self.parse_board_units("thermal")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Attr) => {
                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        match token {
                            // legacy token prior to version 20200826
                            Token::Keyword(K::Virtual) => {
                                attributes |= FP_EXCLUDE_FROM_POS_FILES | FP_EXCLUDE_FROM_BOM;
                            }
                            Token::Keyword(K::ThroughHole) => attributes |= FP_THROUGH_HOLE,
                            Token::Keyword(K::Smd) => attributes |= FP_SMD,
                            Token::Keyword(K::BoardOnly) => attributes |= FP_BOARD_ONLY,
                            Token::Keyword(K::ExcludeFromPosFiles) => {
                                attributes |= FP_EXCLUDE_FROM_POS_FILES;
                            }
                            Token::Keyword(K::ExcludeFromBom) => {
                                attributes |= FP_EXCLUDE_FROM_BOM;
                            }
                            Token::Keyword(K::AllowMissingCourtyard) => {
                                attributes |= FP_ALLOW_MISSING_COURTYARD;
                            }
                            Token::Keyword(K::Dnp) => attributes |= FP_DNP,
                            Token::Keyword(K::AllowSoldermaskBridges) => {
                                attributes |= FP_ALLOW_SOLDERMASK_BRIDGES;
                            }
                            _ => {
                                return Err(self.expecting(
                                    "through_hole, smd, virtual, board_only, \
                                     exclude_from_pos_files, exclude_from_bom or \
                                     allow_solder_mask_bridges",
                                ))
                            }
                        }
                    }

                    footprint.attributes = attributes;
                }

                Token::Keyword(K::FpText) => {
                    let item = self.parse_pcb_text_fp(&footprint)?;

                    match item {
                        FpTextItem::Field(field) => match field.id {
                            FieldT::Reference | FieldT::Value => {
                                // Replace the corresponding mandatory field,
                                // keeping the parsed UUID.
                                let id = field.id;
                                if let Some(existing) =
                                    footprint.fields.iter_mut().find(|f| f.id == id)
                                {
                                    *existing = field;
                                } else {
                                    footprint.fields.push(field);
                                }
                            }
                            _ => {
                                footprint.fields.push(field);
                            }
                        },
                        FpTextItem::Text(text) => {
                            footprint.drawings.push(FootprintGraphicItem::Text(text));
                        }
                    }
                }

                Token::Keyword(K::FpTextBox) => {
                    let textbox = self.parse_pcb_textbox(Some(&footprint))?;
                    footprint
                        .drawings
                        .push(FootprintGraphicItem::Textbox(textbox));
                }

                Token::Keyword(K::Table) => {
                    let table = self.parse_pcb_table(Some(&footprint))?;
                    footprint.drawings.push(FootprintGraphicItem::Table(table));
                }

                Token::Keyword(K::FpArc)
                | Token::Keyword(K::FpCircle)
                | Token::Keyword(K::FpCurve)
                | Token::Keyword(K::FpRect)
                | Token::Keyword(K::FpLine)
                | Token::Keyword(K::FpPoly)
                | Token::Keyword(K::FpEllipse)
                | Token::Keyword(K::FpEllipseArc) => {
                    let start = match token {
                        Token::Keyword(k) => k,
                        _ => unreachable!(),
                    };
                    let shape = self.parse_pcb_shape(start, Some(&footprint))?;
                    footprint.drawings.push(FootprintGraphicItem::Shape(shape));
                }

                Token::Keyword(K::Image) => {
                    let image = self.parse_pcb_reference_image()?;
                    footprint
                        .drawings
                        .push(FootprintGraphicItem::ReferenceImage(image));
                }

                Token::Keyword(K::Barcode) => {
                    let barcode = self.parse_pcb_barcode()?;
                    footprint
                        .drawings
                        .push(FootprintGraphicItem::Barcode(barcode));
                }

                Token::Keyword(K::Dimension) => {
                    let dim = self.parse_dimension(Some(&footprint))?;
                    footprint.drawings.push(dim.into_fp_drawing());
                }

                Token::Keyword(K::Pad) => {
                    let pad = self.parse_pad(Some(&footprint))?;
                    footprint.pads.push(pad);
                }

                Token::Keyword(K::Model) => {
                    let token = self.next_tok()?;

                    if token == Token::Left {
                        // Typed model: (model (type extruded) ...)
                        let token = self.next_tok()?;

                        if token != kw(K::Type) {
                            return Err(self.expecting_tok(kw(K::Type)));
                        }

                        self.need_symbol()?;

                        if self.lexer.cur_tok() == kw(K::Extruded) {
                            self.need_right()?; // close (type extruded)
                            self.parse_extruded_body()?;
                        } else {
                            return Err(self.expecting("extruded"));
                        }
                    } else {
                        // Reference model: (model "filename" ...)
                        let model = self.parse_3d_model(true)?;
                        footprint.models_3d.push(model);
                    }
                }

                Token::Keyword(K::Zone) => {
                    let zone = self.parse_zone(Some(&footprint))?;

                    if zone.poly.full_point_count() == 0 {
                        continue;
                    }

                    footprint.zones.push(zone);
                }

                Token::Keyword(K::Group) => {
                    // The footprint index this footprint will get once pushed
                    // (or 0 for a standalone document).
                    let idx = if self.has_board {
                        self.board.footprints.len()
                    } else {
                        0
                    };
                    self.parse_group(GroupParent::Footprint(idx))?;
                }

                Token::Keyword(K::Point) => {
                    let point = self.parse_pcb_point()?;
                    footprint.drawings.push(FootprintGraphicItem::Point(point));
                }

                Token::Keyword(K::EmbeddedFonts) => {
                    footprint.embedded_files.embed_fonts = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::EmbeddedFiles) => {
                    let mut files = std::mem::take(&mut footprint.embedded_files);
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
                    footprint.embedded_files = files;
                }

                Token::Keyword(K::ComponentClasses) => {
                    // NOTE(kicad parity): transient component-class names are
                    // resolved through the (unported) component-class
                    // manager; the names are parsed and dropped.
                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token != Token::Left {
                            return Err(self.expecting_tok(Token::Left));
                        }

                        let token = self.next_tok()?;
                        if token != kw(K::Class) {
                            return Err(self.expecting_tok(kw(K::Class)));
                        }

                        self.need_symbol_or_number()?;
                        self.need_right()?;
                    }
                }

                Token::Keyword(K::Variant) => {
                    self.parse_footprint_variant(&mut footprint)?;
                }

                _ => {
                    return Err(self.expecting(
                        "at, descr, locked, placed, tedit, tstamp, uuid, variant, \
                         autoplace_cost90, autoplace_cost180, attr, clearance, \
                         embedded_files, fp_arc, fp_circle, fp_curve, fp_line, fp_poly, \
                         fp_rect, fp_text, pad, group, generator, model, path, \
                         solder_mask_margin, solder_paste_margin, solder_paste_margin_ratio, \
                         tags, thermal_gap, version, zone, zone_connect, or component_classes",
                    ))
                }
            }
        }

        // FixUpPadsForBoard: PTH pads expand to all board copper layers.
        if self.has_board && footprint.stackup_mode == FootprintStackup::ExpandInnerLayers {
            let board_copper = Lset::all_cu_mask(self.board.copper_layer_count());

            for pad in &mut footprint.pads {
                if pad.attribute == crate::padstack::PadAttrib::Pth {
                    pad.padstack.layer_set |= board_copper;
                }
            }
        }

        // In legacy files the lack of attributes indicated a through-hole
        // component.
        if self.required_version < 20200826 && attributes == 0 {
            attributes |= FP_THROUGH_HOLE;
        }

        if self.required_version <= LEGACY_NET_TIES && footprint.keywords.starts_with("net tie") {
            let pad_group = footprint
                .pads
                .iter()
                .map(|p| p.number.as_str())
                .collect::<Vec<_>>()
                .join(", ");

            if !pad_group.is_empty() {
                footprint.net_tie_pad_groups.push(pad_group);
            }
        }

        footprint.attributes = attributes;
        footprint.fpid = fpid;

        Ok(footprint)
    }

    /// The `(property ...)` token of a footprint.
    fn parse_footprint_property(&mut self, footprint: &mut Footprint) -> Result<(), Error> {
        self.need_symbol()?;
        let p_name = self.from_utf8();
        self.need_symbol()?;
        let p_value = self.from_utf8();

        // Prior to PCB fields we used properties for special values.
        if self.required_version < 20230620 {
            // Skip legacy non-field properties from symbols.
            if p_name == "ki_keywords" || p_name == "ki_locked" {
                self.need_right()?;
                return Ok(());
            }

            if p_name == "ki_description" {
                if let Some(field) = footprint
                    .fields
                    .iter_mut()
                    .find(|f| f.id == FieldT::Description)
                {
                    field.text.text.text = p_value;
                }
                self.need_right()?;
                return Ok(());
            }

            if p_name == "Sheetfile" || p_name == "Sheet file" {
                footprint.sheetfile = p_value;
                self.need_right()?;
                return Ok(());
            }

            if p_name == "Sheetname" || p_name == "Sheet name" {
                footprint.sheetname = p_value;
                self.need_right()?;
                return Ok(());
            }
        }

        // Build the field the effects parse into; some are dropped after.
        enum FieldSlot {
            Unused(PcbField),
            Existing(usize),
            New(PcbField),
        }

        let mut slot;

        if p_name == "ki_fp_filters" {
            // 8.0.0rc3 mistakenly wrote these as fields; keep the filters but
            // drop the field.
            footprint.filters = p_value;
            slot = FieldSlot::Unused(PcbField::new(FieldT::User, ""));
        } else if p_name == "Footprint" {
            // Until V9 footprints had a Footprint field; parse and drop.
            slot = FieldSlot::Unused(PcbField::new(FieldT::Footprint, ""));
        } else if let Some(idx) = footprint.fields.iter().position(|f| {
            f.canonical_name() == p_name
        }) {
            footprint.fields[idx].text.text.text = p_value;
            slot = FieldSlot::Existing(idx);
        } else {
            let mut field = PcbField::new(FieldT::User, p_name);
            field.text.text.text = p_value;
            field.text.item.layer = if footprint.item.layer == PcbLayerId::FCu {
                PcbLayerId::FFab
            } else {
                PcbLayerId::BFab
            };

            if self.has_board {
                // field->StyleFromSettings( bds, true )
                self.style_text_from_settings(&mut field.text, true);
            }

            slot = FieldSlot::New(field);
        }

        // Hide legacy fields without explicit text effects by default.
        let default_visible = self.required_version >= 20230620;

        let fp_ref: &Footprint = footprint;
        let take_text = |slot: &mut FieldSlot, fp: &Footprint| -> crate::pcb_text::PcbText {
            match slot {
                FieldSlot::Unused(f) | FieldSlot::New(f) => std::mem::take(&mut f.text),
                FieldSlot::Existing(idx) => fp.fields[*idx].text.clone(),
            }
        };

        let mut text = take_text(&mut slot, fp_ref);
        text.text.visible = default_visible;

        let result = self.parse_pcb_text_effects(&mut text, Some(footprint), false);

        match slot {
            FieldSlot::Unused(_) => {
                // parsed for effects only; dropped
                result?;
            }
            FieldSlot::Existing(idx) => {
                footprint.fields[idx].text = text;
                result?;
            }
            FieldSlot::New(mut field) => {
                field.text = text;
                footprint.fields.push(field);
                result?;
            }
        }

        Ok(())
    }

    /// `parseFootprintStackup( FOOTPRINT& )`.
    pub(crate) fn parse_footprint_stackup(&mut self, footprint: &mut Footprint) -> Result<(), Error> {
        // If we have a stackup list at all, we are in custom layer mode.
        let stackup_mode = FootprintStackup::CustomLayers;
        let mut layers = Lset::new();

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
                Token::Keyword(K::Layer) => {
                    self.need_symbol_or_number()?;

                    match self.layer_indices.get(self.lexer.curr_text()) {
                        Some(&layer) => {
                            layers.set(layer);
                        }
                        None => return Err(self.expecting("layer name")),
                    }

                    self.need_right()?;
                }
                _ => return Err(self.expecting("layer")),
            }
        }

        // Check that the copper layers are sensible and contiguous.
        let got_cu_layers = layers & Lset::all_cu();

        if !got_cu_layers.count().is_multiple_of(2) {
            return Err(self.io_error(format!(
                "Invalid stackup in footprint: odd number of copper layers ({}).",
                got_cu_layers.count()
            )));
        }

        let expected_cu_layers = Lset::all_cu_mask(got_cu_layers.count() as i32);
        if got_cu_layers != expected_cu_layers {
            return Err(self.io_error(
                "Invalid stackup in footprint: copper layers are not contiguous.",
            ));
        }

        if (layers & Lset::all_tech_mask()).count() > 0 {
            return Err(self.io_error(
                "Invalid stackup in footprint: technology layers are implicit in footprints and \
                 should not be specified in the stackup.",
            ));
        }

        footprint.stackup_mode = stackup_mode;
        footprint.stackup_layers = layers;
        Ok(())
    }

    /// `parseFootprintVariant( FOOTPRINT* )`.
    pub(crate) fn parse_footprint_variant(&mut self, footprint: &mut Footprint) -> Result<(), Error> {
        let mut variant_name = String::new();
        let mut has_dnp = false;
        let mut dnp = false;
        let mut has_exclude_from_bom = false;
        let mut exclude_from_bom = false;
        let mut has_exclude_from_pos_files = false;
        let mut exclude_from_pos_files = false;
        let mut fields: Vec<(String, String)> = Vec::new();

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

                Token::Keyword(K::Dnp) => {
                    dnp = self.parse_maybe_absent_bool(true)?;
                    has_dnp = true;
                }

                Token::Keyword(K::ExcludeFromBom) => {
                    exclude_from_bom = self.parse_maybe_absent_bool(true)?;
                    has_exclude_from_bom = true;
                }

                Token::Keyword(K::ExcludeFromPosFiles) => {
                    exclude_from_pos_files = self.parse_maybe_absent_bool(true)?;
                    has_exclude_from_pos_files = true;
                }

                Token::Keyword(K::Field) => {
                    let mut field_name = String::new();
                    let mut field_value = String::new();

                    loop {
                        let mut token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token == Token::Left {
                            token = self.next_tok()?;
                        }

                        if token == kw(K::Name) {
                            self.need_symbol()?;
                            field_name = self.from_utf8();
                            self.need_right()?;
                        } else if token == kw(K::Value) {
                            self.need_symbol()?;
                            field_value = self.from_utf8();
                            self.need_right()?;
                        } else {
                            return Err(self.expecting("name or value"));
                        }
                    }

                    if !field_name.is_empty() {
                        fields.push((field_name, field_value));
                    }
                }

                _ => {
                    return Err(self.expecting(
                        "name, dnp, exclude_from_bom, exclude_from_pos_files, or field",
                    ))
                }
            }
        }

        if variant_name.is_empty() {
            return Ok(());
        }

        let variant = footprint
            .variants
            .entry(variant_name.clone())
            .or_insert_with(|| FootprintVariant {
                name: variant_name,
                ..FootprintVariant::default()
            });

        if has_dnp {
            variant.dnp = dnp;
        }

        if has_exclude_from_bom {
            variant.excluded_from_bom = exclude_from_bom;
        }

        if has_exclude_from_pos_files {
            variant.excluded_from_pos_files = exclude_from_pos_files;
        }

        for (field_name, field_value) in fields {
            variant.fields.insert(field_name, field_value);
        }

        Ok(())
    }

    /// The `(model (type extruded) ...)` block.
    ///
    /// NOTE(kicad parity): `EXTRUDED_3D_BODY` is not part of the ported data
    /// model (it is not written into board files by released versions); the
    /// block is parsed for token-stream correctness and dropped.
    fn parse_extruded_body(&mut self) -> Result<(), Error> {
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
                Token::Keyword(K::Hide) => {
                    self.parse_maybe_absent_bool(true)?;
                }
                Token::Keyword(K::OverallHeight) => {
                    self.parse_board_units("overall height")?;
                    self.need_right()?;
                }
                Token::Keyword(K::BodyPcbGap) => {
                    self.parse_board_units("body pcb gap")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Layer) => {
                    self.need_symbol()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Material) => {
                    self.need_symbol()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Color) => {
                    self.need_symbol_or_number()?;
                    if self.cur_text() != "unspecified" {
                        self.parse_double_cur()?;
                        self.parse_double("green")?;
                        self.parse_double("blue")?;
                        self.parse_double("alpha")?;
                    }
                    self.need_right()?;
                }
                Token::Keyword(K::Offset)
                | Token::Keyword(K::Scale)
                | Token::Keyword(K::Rotate) => {
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Xyz) {
                        return Err(self.expecting_tok(kw(K::Xyz)));
                    }

                    self.parse_double("x value")?;
                    self.parse_double("y value")?;
                    self.parse_double("z value")?;
                    self.need_right()?;
                    self.need_right()?;
                }
                _ => {
                    return Err(self.expecting(
                        "hide, overall_height, body_pcb_gap, layer, material, color, offset, \
                         scale, or rotate",
                    ))
                }
            }
        }

        Ok(())
    }
}

/// `(ZONE_CONNECTION) parseInt(...)` — raw int cast.
pub(crate) fn zone_connection_from_int(v: i32) -> ZoneConnection {
    match v {
        -1 => ZoneConnection::Inherited,
        0 => ZoneConnection::None,
        1 => ZoneConnection::Thermal,
        2 => ZoneConnection::Full,
        3 => ZoneConnection::ThtThermal,
        // out-of-range values are UB in the C++ cast; keep INHERITED
        _ => ZoneConnection::Inherited,
    }
}
