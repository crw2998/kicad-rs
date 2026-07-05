//! Text-ish items: `parseEDA_TEXT`, `parseRenderCache`, `parsePCB_TEXT` (+
//! effects), `parsePCB_TEXTBOX` / `parsePCB_TABLECELL` / `parsePCB_TABLE`
//! and `parseDIMENSION`.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_eda::eda_shape::ShapeT;
use kicad_eda::eda_text::EdaText;
use kicad_eda::stroke_params::{LineStyle, StrokeParams};
use kicad_font::text_attributes::{GrTextHAlign, GrTextVAlign};
use kicad_math::eda_angle::{EdaAngle, ANGLE_0};
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::Token;

use crate::board::BoardDrawingItem;
use crate::board_design_settings::{
    LAYER_CLASS_COPPER, LAYER_CLASS_COURTYARD, LAYER_CLASS_EDGES, LAYER_CLASS_FAB,
    LAYER_CLASS_OTHERS, LAYER_CLASS_SILK,
};
use crate::footprint::{Footprint, FootprintGraphicItem};
use crate::layer_ids::PcbLayerId;
use crate::pcb_dimension::{
    DimArrowDirection, DimTextBorder, DimTextPosition, DimUnitsFormat,
    OrthogonalDir, PcbDimAligned, PcbDimCenter, PcbDimLeader, PcbDimOrthogonal, PcbDimRadial,
    PcbDimensionBase,
};
use crate::pcb_field::{FieldT, PcbField};
use crate::pcb_table::{PcbTable, PcbTablecell};
use crate::pcb_text::PcbText;
use crate::pcb_textbox::PcbTextbox;

use super::board_sections::dim_precision_from_int;
use super::{kw, rotate_about, K, PcbIoKicadSexprParser};

/// The result of `parsePCB_TEXT` for a footprint parent: a PCB_FIELD
/// (reference/value, or a converted hidden text) or a plain PCB_TEXT.
pub(crate) enum FpTextItem {
    Field(PcbField),
    Text(PcbText),
}

/// The five concrete dimension types, parsed by `parseDIMENSION`.
pub(crate) enum ParsedDimension {
    Aligned(PcbDimAligned),
    Orthogonal(PcbDimOrthogonal),
    Radial(PcbDimRadial),
    Leader(PcbDimLeader),
    Center(PcbDimCenter),
}

impl ParsedDimension {
    pub(crate) fn into_board_drawing(self) -> BoardDrawingItem {
        match self {
            ParsedDimension::Aligned(d) => BoardDrawingItem::DimAligned(d),
            ParsedDimension::Orthogonal(d) => BoardDrawingItem::DimOrthogonal(d),
            ParsedDimension::Radial(d) => BoardDrawingItem::DimRadial(d),
            ParsedDimension::Leader(d) => BoardDrawingItem::DimLeader(d),
            ParsedDimension::Center(d) => BoardDrawingItem::DimCenter(d),
        }
    }

    pub(crate) fn into_fp_drawing(self) -> FootprintGraphicItem {
        match self {
            ParsedDimension::Aligned(d) => FootprintGraphicItem::DimAligned(d),
            ParsedDimension::Orthogonal(d) => FootprintGraphicItem::DimOrthogonal(d),
            ParsedDimension::Radial(d) => FootprintGraphicItem::DimRadial(d),
            ParsedDimension::Leader(d) => FootprintGraphicItem::DimLeader(d),
            ParsedDimension::Center(d) => FootprintGraphicItem::DimCenter(d),
        }
    }

    fn base_mut(&mut self) -> &mut PcbDimensionBase {
        match self {
            ParsedDimension::Aligned(d) => &mut d.dim,
            ParsedDimension::Orthogonal(d) => &mut d.aligned.dim,
            ParsedDimension::Radial(d) => &mut d.dim,
            ParsedDimension::Leader(d) => &mut d.dim,
            ParsedDimension::Center(d) => &mut d.dim,
        }
    }

    fn base(&self) -> &PcbDimensionBase {
        match self {
            ParsedDimension::Aligned(d) => &d.dim,
            ParsedDimension::Orthogonal(d) => &d.aligned.dim,
            ParsedDimension::Radial(d) => &d.dim,
            ParsedDimension::Leader(d) => &d.dim,
            ParsedDimension::Center(d) => &d.dim,
        }
    }
}

impl PcbIoKicadSexprParser<'_> {
    /// `parseEDA_TEXT( EDA_TEXT* )`.
    pub(crate) fn parse_eda_text(&mut self, text: &mut EdaText) -> Result<(), Error> {
        // These are not written out if center/center and/or no mirror, so we
        // have to make sure we start that way.
        text.attrs.halign = GrTextHAlign::Center;
        text.attrs.valign = GrTextVAlign::Center;
        text.attrs.mirrored = false;

        // In version 20210606 the notation for overbars changed.
        if self.required_version < 20210606 {
            text.text = super::convert_to_new_overbar_notation(&text.text);
        }

        // Prior to v5.0 text size was omitted from the file format if equal
        // to 60 mils.
        let mut found_text_size = false;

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
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token == Token::Left {
                        continue;
                    }

                    match token {
                        Token::Keyword(K::Face) => {
                            self.need_symbol()?;
                            // SetUnresolvedFontName
                            text.attrs.font_name = self.from_utf8();
                            self.need_right()?;
                        }
                        Token::Keyword(K::Size) => {
                            let y = self.parse_board_units("text height")?;
                            let x = self.parse_board_units("text width")?;
                            text.attrs.size = Vector2I::new(x, y);
                            self.need_right()?;
                            found_text_size = true;
                        }
                        Token::Keyword(K::LineSpacing) => {
                            text.attrs.line_spacing = self.parse_double("line spacing")?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Thickness) => {
                            text.attrs.stroke_width = self.parse_board_units("text thickness")?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Bold) => {
                            let bold = self.parse_maybe_absent_bool(true)?;
                            text.set_bold_flag(bold);
                        }
                        Token::Keyword(K::Italic) => {
                            // SetItalicFlag
                            text.attrs.italic = self.parse_maybe_absent_bool(true)?;
                        }
                        _ => {
                            return Err(self.expecting(
                                "face, size, line_spacing, thickness, bold, or italic",
                            ))
                        }
                    }
                },

                Token::Keyword(K::Justify) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token == Token::Left {
                        continue;
                    }

                    match token {
                        Token::Keyword(K::Left) => text.attrs.halign = GrTextHAlign::Left,
                        Token::Keyword(K::Right) => text.attrs.halign = GrTextHAlign::Right,
                        Token::Keyword(K::Top) => text.attrs.valign = GrTextVAlign::Top,
                        Token::Keyword(K::Bottom) => text.attrs.valign = GrTextVAlign::Bottom,
                        Token::Keyword(K::Mirror) => text.attrs.mirrored = true,
                        _ => return Err(self.expecting("left, right, top, bottom, or mirror")),
                    }
                },

                Token::Keyword(K::Hide) => {
                    // Bare in older files; explicit bool in newer ones.
                    let hide = self.parse_maybe_absent_bool(true)?;
                    text.visible = !hide;
                }

                _ => return Err(self.expecting("font, justify, or hide")),
            }
        }

        // Text size was not specified in file: force legacy default units
        // (60 mils is 1.524 mm).
        if !found_text_size {
            let default_text_size = (1.524 * PCB_IU_SCALE.iu_per_mm) as i32;
            text.attrs.size = Vector2I::new(default_text_size, default_text_size);
        }

        Ok(())
    }

    /// `parseRenderCache( EDA_TEXT* )` — `SetupRenderCache( cacheText,
    /// font, cacheAngle, {0,0} )` + one `AddRenderCacheGlyph` per
    /// `(polygon ...)` (first `(pts)` = outline, the rest = holes, all
    /// closed). The chains are kept verbatim in the model so the writer
    /// can round-trip the block byte-exactly.
    pub(crate) fn parse_render_cache(
        &mut self,
    ) -> Result<crate::pcb_text::TextRenderCache, Error> {
        self.need_symbol_or_number()?;
        let cache_text = self.from_utf8();
        let cache_angle = self.parse_double("render cache angle")?;

        let mut glyphs: Vec<Vec<Vec<kicad_math::Vector2I>>> = Vec::new();

        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            let token = self.next_tok()?;

            if token != kw(K::Polygon) {
                return Err(self.expecting_tok(kw(K::Polygon)));
            }

            let mut chains: Vec<Vec<kicad_math::Vector2I>> = Vec::new();

            loop {
                let token = self.next_tok()?;
                if token == Token::Right {
                    break;
                }

                if token != Token::Left {
                    return Err(self.expecting_tok(Token::Left));
                }

                let token = self.next_tok()?;

                if token != kw(K::Pts) {
                    return Err(self.expecting_tok(kw(K::Pts)));
                }

                let mut line_chain = ShapeLineChain::new();

                loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }
                    self.parse_outline_points(&mut line_chain)?;
                }

                chains.push(line_chain.cpoints().to_vec());
            }

            glyphs.push(chains);
        }

        Ok(crate::pcb_text::TextRenderCache {
            text: cache_text,
            angle: kicad_math::eda_angle::EdaAngle::from_degrees(cache_angle),
            glyphs,
        })
    }

    /// `parsePCB_TEXT( BOARD_ITEM* aParent = board )` — a `gr_text` outside
    /// of a footprint.
    pub(crate) fn parse_pcb_text_board(&mut self) -> Result<PcbText, Error> {
        let mut text = PcbText::new_board_text();
        let mut token = self.next_tok()?;

        // Legacy bare locked token
        if token == kw(K::Locked) {
            text.item.is_locked = true;
            token = self.next_tok()?;
        }

        if !token.is_symbol() && !token.is_number() {
            return Err(self.expecting("text value"));
        }

        let value = self
            .from_utf8()
            .replace("%V", "${VALUE}")
            .replace("%R", "${REFERENCE}");
        text.text.text = value;

        self.need_left()?;
        self.parse_pcb_text_effects(&mut text, None, false)?;

        // Hidden PCB text is no longer supported.
        text.text.visible = true;

        Ok(text)
    }

    /// `parsePCB_TEXT( FOOTPRINT* aParent )` — an `fp_text`.
    pub(crate) fn parse_pcb_text_fp(&mut self, fp: &Footprint) -> Result<FpTextItem, Error> {
        let mut token = self.next_tok()?;

        let mut field_id: Option<FieldT> = None;

        match token {
            Token::Keyword(K::Reference) => field_id = Some(FieldT::Reference),
            Token::Keyword(K::Value) => field_id = Some(FieldT::Value),
            Token::Keyword(K::User) => {}
            _ => {
                return Err(self.io_error(format!(
                    "Cannot handle footprint text type {}",
                    self.cur_text()
                )))
            }
        }

        let mut text = PcbText::new_footprint_text(fp.is_flipped());

        token = self.next_tok()?;

        // Legacy bare locked token
        if token == kw(K::Locked) {
            text.item.is_locked = true;
            token = self.next_tok()?;
        }

        if !token.is_symbol() && !token.is_number() {
            return Err(self.expecting("text value"));
        }

        let value = self
            .from_utf8()
            .replace("%V", "${VALUE}")
            .replace("%R", "${REFERENCE}");
        text.text.text = value;

        self.need_left()?;
        self.parse_pcb_text_effects(&mut text, Some(fp), false)?;

        if let Some(id) = field_id {
            let mut field = PcbField::new(id, "");
            field.text = text;
            return Ok(FpTextItem::Field(field));
        }

        // Convert hidden footprint text (no longer supported) into a hidden
        // field.
        if !text.text.visible {
            // GetUserFieldName( fields.size(), !DO_TRANSLATE )
            let name = format!("Field{}", fp.fields.len());
            let mut field = PcbField::new(FieldT::User, name);
            field.text = text;
            return Ok(FpTextItem::Field(field));
        }

        Ok(FpTextItem::Text(text))
    }

    /// `parsePCB_TEXT_effects( PCB_TEXT*, PCB_TEXT* aBaseText )`.
    ///
    /// `fp` carries the parent footprint when the text belongs to one;
    /// `base_is_dimension` corresponds to `dynamic_cast<PCB_DIMENSION_BASE*>(
    /// aBaseText )`.
    pub(crate) fn parse_pcb_text_effects(
        &mut self,
        text: &mut PcbText,
        fp: Option<&Footprint>,
        base_is_dimension: bool,
    ) -> Result<(), Error> {
        let mut has_angle = false; // Old files do not have an angle.
        let mut has_pos = false;

        // By default, texts in footprints have a locked rotation.
        if fp.is_some() {
            text.text.attrs.keep_upright = true;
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
                Token::Keyword(K::At) => {
                    has_pos = true;
                    let x = self.parse_board_units("X coordinate")?;
                    let y = self.parse_board_units("Y coordinate")?;
                    text.text.pos = Vector2I::new(x, y);

                    let mut token = self.next_tok()?;

                    if token == Token::Number {
                        text.text.attrs.angle = EdaAngle::from_degrees(self.parse_double_cur()?);
                        has_angle = true;
                        token = self.next_tok()?;
                    }

                    // Legacy location of this token; presence implies true
                    if fp.is_some() && token == kw(K::Unlocked) {
                        text.text.attrs.keep_upright = false;
                        token = self.next_tok()?;
                    }

                    if token != Token::Right {
                        return Err(self.expecting_tok(Token::Right));
                    }
                }

                Token::Keyword(K::Layer) => {
                    text.item.layer = self.parse_board_item_layer()?;

                    let token = self.next_tok()?;

                    if token == kw(K::Knockout) {
                        text.item.is_knockout = true;
                        let token = self.next_tok()?;
                        if token != Token::Right {
                            return Err(self.expecting_tok(Token::Right));
                        }
                    } else if token != Token::Right {
                        return Err(self.expecting_tok(Token::Right));
                    }
                }

                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    text.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::Hide) => {
                    let hide = self.parse_maybe_absent_bool(true)?;

                    if fp.is_some() {
                        text.text.visible = !hide;
                    } else {
                        return Err(self
                            .expecting("layer, effects, locked, render_cache, uuid or tstamp"));
                    }
                }

                Token::Keyword(K::Locked) => {
                    // Newer list-enclosed locked
                    text.item.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }

                // Confusingly, "unlocked" refers to "keep upright".
                Token::Keyword(K::Unlocked) => {
                    if fp.is_some() {
                        text.text.attrs.keep_upright = !self.parse_bool()?;
                    } else {
                        return Err(
                            self.expecting("layer, effects, locked, render_cache or tstamp")
                        );
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Effects) => {
                    let mut eda = std::mem::replace(
                        &mut text.text,
                        EdaText::new(&PCB_IU_SCALE),
                    );
                    let result = self.parse_eda_text(&mut eda);
                    text.text = eda;
                    result?;
                }

                Token::Keyword(K::RenderCache) => {
                    text.render_cache = Some(self.parse_render_cache()?);
                }

                _ => {
                    if fp.is_some() {
                        return Err(
                            self.expecting("layer, hide, effects, locked, render_cache or tstamp")
                        );
                    } else {
                        return Err(
                            self.expecting("layer, effects, locked, render_cache or tstamp")
                        );
                    }
                }
            }
        }

        // If there is no orientation defined, it is 0 degrees.
        if !has_angle {
            text.text.attrs.angle = ANGLE_0;
        }

        if let Some(fp) = fp {
            if !base_is_dimension {
                // Make PCB_TEXT rotation relative to the parent footprint
                // (it was read as absolute rotation from file), then move and
                // rotate the text to its board coordinates.
                text.text.attrs.angle -= fp.orientation;

                // PCB_TEXT::Rotate( {0,0}, fp.orientation )
                let mut pt = text.text.pos;
                rotate_about(&mut pt, Vector2I::new(0, 0), fp.orientation);
                text.text.pos = pt;
                text.text.attrs.angle = (text.text.attrs.angle + fp.orientation).normalize();

                // Only move offset from parent position if a position was
                // read from the file.
                if has_pos {
                    text.text.pos += fp.pos;
                }
            }
        }

        Ok(())
    }

    /// `PCB_TEXT::StyleFromSettings( settings, aCheckSide )` — used for
    /// legacy footprint property fields.
    pub(crate) fn style_text_from_settings(&self, text: &mut PcbText, check_side: bool) {
        let bds = &self.board.design_settings;
        let layer = text.item.layer;

        let class = layer_class(layer);

        text.text.attrs.size = bds.text_size[class];
        text.text.attrs.stroke_width = bds.text_thickness[class];
        text.text.attrs.italic = bds.text_italic[class];

        // GetParentFootprint() is always true on this path
        text.text.attrs.keep_upright = bds.text_upright[class];

        if check_side {
            text.text.attrs.mirrored = layer.is_back();
        }
    }

    /// `parsePCB_TEXTBOX( BOARD_ITEM* )` / `parsePCB_TABLECELL`.
    pub(crate) fn parse_pcb_textbox(&mut self, fp: Option<&Footprint>) -> Result<PcbTextbox, Error> {
        let mut textbox = PcbTextbox::new();
        self.parse_textbox_content(&mut textbox, None, fp)?;
        Ok(textbox)
    }

    /// `parsePCB_TABLECELL( BOARD_ITEM* )`.
    pub(crate) fn parse_pcb_tablecell(&mut self, fp: Option<&Footprint>) -> Result<PcbTablecell, Error> {
        let mut cell = PcbTablecell::default();
        let mut spans = (cell.col_span, cell.row_span);
        let mut textbox = std::mem::take(&mut cell.textbox);
        let result = self.parse_textbox_content(&mut textbox, Some(&mut spans), fp);
        cell.textbox = textbox;
        cell.col_span = spans.0;
        cell.row_span = spans.1;
        result?;
        Ok(cell)
    }

    /// `parseTextBoxContent( PCB_TEXTBOX* )`; `cell_spans` is non-None for
    /// table cells.
    fn parse_textbox_content(
        &mut self,
        textbox: &mut PcbTextbox,
        mut cell_spans: Option<&mut (i32, i32)>,
        fp: Option<&Footprint>,
    ) -> Result<(), Error> {
        let mut stroke = StrokeParams {
            width: -1,
            line_style: LineStyle::Solid,
            ..StrokeParams::default()
        };
        let mut found_margins = false;

        let mut token = self.next_tok()?;

        // Legacy locked
        if token == kw(K::Locked) {
            textbox.shape.item.is_locked = true;
            token = self.next_tok()?;
        }

        if !token.is_symbol() && !token.is_number() {
            return Err(self.expecting("text value"));
        }

        textbox.text.text = self.from_utf8();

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
                Token::Keyword(K::Locked) => {
                    textbox.shape.item.is_locked = self.parse_maybe_absent_bool(true)?;
                }

                Token::Keyword(K::Start) => {
                    let x = self.parse_board_units("X coordinate")?;
                    let y = self.parse_board_units("Y coordinate")?;
                    textbox.shape.shape.start = Vector2I::new(x, y);
                    self.need_right()?;

                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::End) {
                        return Err(self.expecting_tok(kw(K::End)));
                    }

                    let x = self.parse_board_units("X coordinate")?;
                    let y = self.parse_board_units("Y coordinate")?;
                    textbox.shape.shape.end = Vector2I::new(x, y);
                    self.need_right()?;
                }

                Token::Keyword(K::Pts) => {
                    textbox.shape.shape.shape = ShapeT::Poly;
                    textbox.shape.shape.poly = kicad_math::ShapePolySet::new();
                    textbox.shape.shape.poly.new_outline();

                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }
                        let mut outline =
                            std::mem::take(textbox.shape.shape.poly.outline_mut(0));
                        let result = self.parse_outline_points(&mut outline);
                        *textbox.shape.shape.poly.outline_mut(0) = outline;
                        result?;
                    }
                }

                Token::Keyword(K::Angle) => {
                    // Set the angle of the text only; the box polygon is
                    // already at the right position.
                    textbox.text.attrs.angle =
                        EdaAngle::from_degrees(self.parse_double("text box angle")?);
                    self.need_right()?;
                }

                Token::Keyword(K::Stroke) => {
                    crate::stroke_params_parser::parse_stroke(
                        &mut self.lexer,
                        &mut stroke,
                        PCB_IU_SCALE.iu_per_mm,
                    )?;
                }

                Token::Keyword(K::Border) => {
                    textbox.border_enabled = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Margins) => {
                    let (left, top, right, bottom) = self.parse_margins()?;
                    textbox.margin_left = left;
                    textbox.margin_top = top;
                    textbox.margin_right = right;
                    textbox.margin_bottom = bottom;
                    found_margins = true;
                    self.need_right()?;
                }

                Token::Keyword(K::Layer) => {
                    textbox.shape.item.layer = self.parse_board_item_layer()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Knockout) => {
                    textbox.shape.item.is_knockout = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Span) => {
                    if let Some(spans) = cell_spans.as_deref_mut() {
                        spans.0 = self.parse_int("column span")?;
                        spans.1 = self.parse_int("row span")?;
                    } else {
                        return Err(self.expecting(
                            "locked, start, pts, angle, width, stroke, border, margins, \
                             knockout, layer, effects, render_cache, uuid or tstamp",
                        ));
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    textbox.shape.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::Effects) => {
                    let mut eda =
                        std::mem::replace(&mut textbox.text, EdaText::new(&PCB_IU_SCALE));
                    let result = self.parse_eda_text(&mut eda);
                    textbox.text = eda;
                    result?;
                }

                Token::Keyword(K::RenderCache) => {
                    textbox.render_cache = Some(self.parse_render_cache()?);
                }

                _ => {
                    if cell_spans.is_some() {
                        return Err(self.expecting(
                            "locked, start, pts, angle, width, margins, knockout, layer, \
                             effects, span, render_cache, uuid or tstamp",
                        ));
                    } else {
                        return Err(self.expecting(
                            "locked, start, pts, angle, width, stroke, border, margins, \
                             knockout,layer, effects, render_cache, uuid or tstamp",
                        ));
                    }
                }
            }
        }

        textbox.shape.shape.stroke = stroke;

        if self.required_version < 20230825 {
            // compat: we moved to an explicit flag
            textbox.border_enabled = stroke.width >= 0;
        }

        if !found_margins {
            let margin = textbox.legacy_text_margin();
            textbox.margin_left = margin;
            textbox.margin_top = margin;
            textbox.margin_right = margin;
            textbox.margin_bottom = margin;
        }

        if let Some(fp) = fp {
            // PCB_TEXTBOX::Rotate + Move into board coordinates.
            super::shapes::pcb_textbox_rotate(
                textbox,
                Vector2I::new(0, 0),
                fp.orientation,
                self.board.design_settings.max_error,
            );
            super::shapes::eda_shape_move(&mut textbox.shape.shape, fp.pos);
        }

        Ok(())
    }

    /// `parsePCB_TABLE( BOARD_ITEM* )`.
    pub(crate) fn parse_pcb_table(&mut self, fp: Option<&Footprint>) -> Result<PcbTable, Error> {
        let mut table = PcbTable::new(-1);
        let mut border_stroke = StrokeParams {
            width: -1,
            line_style: LineStyle::Solid,
            ..StrokeParams::default()
        };
        let mut separators_stroke = border_stroke;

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
                Token::Keyword(K::ColumnCount) => {
                    table.col_count = self.parse_int("column count")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    table.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::Locked) => {
                    table.item.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Angle) => {
                    // legacy token no longer used
                    self.need_right()?;
                }

                Token::Keyword(K::Layer) => {
                    table.item.layer = self.parse_board_item_layer()?;
                    self.need_right()?;
                }

                Token::Keyword(K::ColumnWidths) => {
                    let mut col = 0;
                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }
                        table.col_widths.insert(col, self.parse_board_units_cur()?);
                        col += 1;
                    }
                }

                Token::Keyword(K::RowHeights) => {
                    let mut row = 0;
                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }
                        table.row_heights.insert(row, self.parse_board_units_cur()?);
                        row += 1;
                    }
                }

                Token::Keyword(K::Cells) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    let token = self.next_tok()?;

                    if token != kw(K::TableCell) {
                        return Err(self.expecting("table_cell"));
                    }

                    let cell = self.parse_pcb_tablecell(fp)?;
                    table.cells.push(cell);
                },

                Token::Keyword(K::Border) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    let token = self.next_tok()?;

                    match token {
                        Token::Keyword(K::External) => {
                            table.stroke_external = self.parse_bool()?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Header) => {
                            table.stroke_header_separator = self.parse_bool()?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Stroke) => {
                            crate::stroke_params_parser::parse_stroke(
                                &mut self.lexer,
                                &mut border_stroke,
                                PCB_IU_SCALE.iu_per_mm,
                            )?;
                            table.border_stroke = border_stroke;
                        }
                        _ => return Err(self.expecting("external, header or stroke")),
                    }
                },

                Token::Keyword(K::Separators) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token != Token::Left {
                        return Err(self.expecting_tok(Token::Left));
                    }

                    let token = self.next_tok()?;

                    match token {
                        Token::Keyword(K::Rows) => {
                            table.stroke_rows = self.parse_bool()?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Cols) => {
                            table.stroke_columns = self.parse_bool()?;
                            self.need_right()?;
                        }
                        Token::Keyword(K::Stroke) => {
                            crate::stroke_params_parser::parse_stroke(
                                &mut self.lexer,
                                &mut separators_stroke,
                                PCB_IU_SCALE.iu_per_mm,
                            )?;
                            table.separators_stroke = separators_stroke;
                        }
                        _ => return Err(self.expecting("rows, cols, or stroke")),
                    }
                },

                _ => {
                    return Err(self.expecting(
                        "columns, layer, col_widths, row_heights, border, separators, header or \
                         cells",
                    ))
                }
            }
        }

        Ok(table)
    }

    /// `parseDIMENSION( BOARD_ITEM* aParent )`.
    pub(crate) fn parse_dimension(
        &mut self,
        fp: Option<&Footprint>,
    ) -> Result<ParsedDimension, Error> {
        let mut locked = false;

        let mut token = self.next_tok()?;

        // Free 'locked' token from 6.0/7.0 formats
        if token == kw(K::Locked) {
            locked = true;
            token = self.next_tok()?;
        }

        if token != Token::Left {
            self.need_left()?;
        }

        token = self.next_tok()?;

        let mut is_legacy_dimension = false;
        let mut is_style_known = false;

        let mut dim;

        // Old format
        if token == kw(K::Width) {
            is_legacy_dimension = true;
            let mut aligned = PcbDimAligned::default();
            aligned.dim.line_thickness = self.parse_board_units("dimension width value")?;
            dim = ParsedDimension::Aligned(aligned);
            self.need_right()?;
        } else {
            if token != kw(K::Type) {
                return Err(self.expecting_tok(kw(K::Type)));
            }

            dim = match self.next_tok()? {
                Token::Keyword(K::Aligned) => ParsedDimension::Aligned(PcbDimAligned::default()),
                Token::Keyword(K::Orthogonal) => {
                    ParsedDimension::Orthogonal(PcbDimOrthogonal::default())
                }
                Token::Keyword(K::Leader) => ParsedDimension::Leader(PcbDimLeader::default()),
                Token::Keyword(K::Center) => ParsedDimension::Center(PcbDimCenter::default()),
                Token::Keyword(K::Radial) => ParsedDimension::Radial(PcbDimRadial::default()),
                _ => {
                    return Err(self.parse_error(format!(
                        "Cannot parse unknown dimension type {}",
                        self.cur_text()
                    )))
                }
            };

            self.need_right()?;

            // Default properties for old KiCad versions that didn't have them:
            dim.base_mut().arrow_direction = DimArrowDirection::Outward;
        }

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
                    let layer = self.parse_board_item_layer()?;
                    dim.base_mut().text.item.layer = layer;
                    self.need_right()?;
                }

                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    dim.base_mut().text.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::GrText) => {
                    // In old pcb files the alignment state is not yet known
                    // when parsing the text; leave the text unaligned to read
                    // the text angle.
                    let is_aligned = dim.base().keep_text_aligned;
                    let t_dim_pos = dim.base().text_position;

                    if !is_style_known {
                        dim.base_mut().text_position = DimTextPosition::Manual;
                        dim.base_mut().keep_text_aligned = false;
                    }

                    // parsePCB_TEXT( m_board, dim ) with aBaseText = dim:
                    // parses the text value + effects into the dimension's
                    // base text.
                    {
                        let base = dim.base_mut();

                        let mut token = self.next_tok()?;

                        if token == kw(K::Locked) {
                            base.text.item.is_locked = true;
                            token = self.next_tok()?;
                        }

                        if !token.is_symbol() && !token.is_number() {
                            return Err(self.expecting("text value"));
                        }

                        let value = self
                            .from_utf8()
                            .replace("%V", "${VALUE}")
                            .replace("%R", "${REFERENCE}");
                        base.text.text.text = value;

                        self.need_left()?;
                        let mut text = std::mem::take(&mut base.text);
                        let result = self.parse_pcb_text_effects(&mut text, fp, true);
                        dim.base_mut().text = text;
                        result?;
                    }

                    if is_legacy_dimension {
                        match super::fetch_units_from_string(&dim.base().text.text.text) {
                            Some(units) => dim.base_mut().units = units,
                            None => {
                                // Not determined => use automatic units
                                dim.base_mut().units = kicad_core::eda_units::EdaUnits::Mm;
                                dim.base_mut().auto_units = true;
                            }
                        }
                    }

                    if !is_style_known {
                        dim.base_mut().keep_text_aligned = is_aligned;
                        dim.base_mut().text_position = t_dim_pos;
                    }
                }

                // New format: feature points
                Token::Keyword(K::Pts) => {
                    let start = self.parse_xy()?;
                    dim.base_mut().start = start;
                    let end = self.parse_xy()?;
                    dim.base_mut().end = end;
                    self.need_right()?;
                }

                Token::Keyword(K::Height) => {
                    let height = self.parse_board_units("dimension height value")?;
                    self.need_right()?;

                    match &mut dim {
                        ParsedDimension::Aligned(d) => d.height = height,
                        ParsedDimension::Orthogonal(d) => d.aligned.height = height,
                        _ => {}
                    }
                }

                Token::Keyword(K::LeaderLength) => {
                    let length = self.parse_board_units("leader length value")?;
                    self.need_right()?;

                    if let ParsedDimension::Radial(d) = &mut dim {
                        d.leader_length = length;
                    }
                }

                Token::Keyword(K::Orientation) => {
                    let orientation = self.parse_int("orthogonal dimension orientation")?;
                    self.need_right()?;

                    if let ParsedDimension::Orthogonal(d) = &mut dim {
                        d.orientation = if orientation.clamp(0, 1) == 0 {
                            OrthogonalDir::Horizontal
                        } else {
                            OrthogonalDir::Vertical
                        };
                    }
                }

                Token::Keyword(K::Format) => loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    match token {
                        Token::Left => continue,

                        Token::Keyword(K::Prefix) => {
                            self.need_symbol_or_number()?;
                            dim.base_mut().prefix = self.from_utf8();
                            self.need_right()?;
                        }

                        Token::Keyword(K::Suffix) => {
                            self.need_symbol_or_number()?;
                            dim.base_mut().suffix = self.from_utf8();
                            self.need_right()?;
                        }

                        Token::Keyword(K::Units) => {
                            // SetUnitsMode( DIM_UNITS_MODE )
                            let mode = self.parse_int("dimension units mode")?.clamp(0, 4);
                            let base = dim.base_mut();
                            match mode {
                                0 => {
                                    base.auto_units = false;
                                    base.units = kicad_core::eda_units::EdaUnits::Inch;
                                }
                                1 => {
                                    base.auto_units = false;
                                    base.units = kicad_core::eda_units::EdaUnits::Mils;
                                }
                                2 => {
                                    base.auto_units = false;
                                    base.units = kicad_core::eda_units::EdaUnits::Mm;
                                }
                                3 => {
                                    // AUTOMATIC: user units, MM without a frame
                                    base.auto_units = true;
                                    base.units = kicad_core::eda_units::EdaUnits::Mm;
                                }
                                _ => {} // out-of-enum value: no-op like the C++
                            }
                            self.need_right()?;
                        }

                        Token::Keyword(K::UnitsFormat) => {
                            let format = self.parse_int("dimension units format")?.clamp(0, 3);
                            dim.base_mut().units_format = match format {
                                0 => DimUnitsFormat::NoSuffix,
                                1 => DimUnitsFormat::BareSuffix,
                                _ => DimUnitsFormat::ParenSuffix,
                            };
                            self.need_right()?;
                        }

                        Token::Keyword(K::Precision) => {
                            let v = self.parse_int("dimension precision")?;
                            dim.base_mut().precision = dim_precision_from_int(v);
                            self.need_right()?;
                        }

                        Token::Keyword(K::OverrideValue) => {
                            self.need_symbol_or_number()?;
                            dim.base_mut().override_text_enabled = true;
                            dim.base_mut().value_string = self.from_utf8();
                            self.need_right()?;
                        }

                        Token::Keyword(K::SuppressZeroes) => {
                            dim.base_mut().suppress_zeroes = self.parse_maybe_absent_bool(true)?;
                        }

                        _ => {
                            return Err(self.expecting(
                                "prefix, suffix, units, units_format, precision, \
                                 override_value, suppress_zeroes",
                            ))
                        }
                    }
                },

                Token::Keyword(K::Style) => {
                    is_style_known = true;

                    // new format: default keep-text-aligned off unless present
                    dim.base_mut().keep_text_aligned = false;

                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        match token {
                            Token::Left => continue,

                            Token::Keyword(K::Thickness) => {
                                dim.base_mut().line_thickness =
                                    self.parse_board_units("extension line thickness value")?;
                                self.need_right()?;
                            }

                            Token::Keyword(K::ArrowDirection) => {
                                let token = self.next_tok()?;

                                match token {
                                    Token::Keyword(K::Inward) => {
                                        dim.base_mut().arrow_direction =
                                            DimArrowDirection::Inward
                                    }
                                    Token::Keyword(K::Outward) => {
                                        dim.base_mut().arrow_direction =
                                            DimArrowDirection::Outward
                                    }
                                    _ => return Err(self.expecting("inward or outward")),
                                }

                                self.need_right()?;
                            }

                            Token::Keyword(K::ArrowLength) => {
                                dim.base_mut().arrow_length =
                                    self.parse_board_units("arrow length value")?;
                                self.need_right()?;
                            }

                            Token::Keyword(K::TextPositionMode) => {
                                let mode = self.parse_int("text position mode")?.clamp(0, 3);
                                dim.base_mut().text_position = match mode {
                                    0 => DimTextPosition::Outside,
                                    1 => DimTextPosition::Inline,
                                    _ => DimTextPosition::Manual,
                                };
                                self.need_right()?;
                            }

                            Token::Keyword(K::ExtensionHeight) => {
                                let v = self.parse_board_units("extension height value")?;

                                match &mut dim {
                                    ParsedDimension::Aligned(d) => d.extension_height = v,
                                    ParsedDimension::Orthogonal(d) => {
                                        d.aligned.extension_height = v
                                    }
                                    _ => {
                                        return Err(
                                            self.parse_error("Invalid extension_height token")
                                        )
                                    }
                                }

                                self.need_right()?;
                            }

                            Token::Keyword(K::ExtensionOffset) => {
                                dim.base_mut().extension_offset =
                                    self.parse_board_units("extension offset value")?;
                                self.need_right()?;
                            }

                            Token::Keyword(K::KeepTextAligned) => {
                                dim.base_mut().keep_text_aligned =
                                    self.parse_maybe_absent_bool(true)?;
                            }

                            Token::Keyword(K::TextFrame) => {
                                let ParsedDimension::Leader(leader) = &mut dim else {
                                    return Err(self.parse_error("Invalid text_frame token"));
                                };

                                let text_frame = self.parse_int("text frame mode")?.clamp(0, 3);
                                leader.text_border = match text_frame {
                                    0 => DimTextBorder::None,
                                    1 => DimTextBorder::Rectangle,
                                    2 => DimTextBorder::Circle,
                                    _ => DimTextBorder::Roundrect,
                                };
                                self.need_right()?;
                            }

                            _ => {
                                return Err(self.expecting(
                                    "thickness, arrow_length, arrow_direction, \
                                     text_position_mode, extension_height, extension_offset",
                                ))
                            }
                        }
                    }
                }

                // Old format: feature1 stores a feature line.
                Token::Keyword(K::Feature1) => {
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Pts) {
                        return Err(self.expecting_tok(kw(K::Pts)));
                    }

                    let point = self.parse_xy()?;
                    dim.base_mut().start = point;

                    self.parse_xy_ignored()?; // Ignore second point
                    self.need_right()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Feature2) => {
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Pts) {
                        return Err(self.expecting_tok(kw(K::Pts)));
                    }

                    let point = self.parse_xy()?;
                    dim.base_mut().end = point;

                    self.parse_xy_ignored()?; // Ignore second point
                    self.need_right()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Crossbar) => {
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token == kw(K::Pts) {
                        // If we have a crossbar, we know we're an old aligned
                        // dim. Calculate height from the crossbar.
                        let point1 = self.parse_xy()?;
                        let point2 = self.parse_xy()?;

                        if let ParsedDimension::Aligned(d) = &mut dim {
                            // UpdateHeight( point2, point1 ) — backwards
                            // intentionally.
                            update_height(d, point2, point1);
                        }

                        self.need_right()?;
                    }

                    self.need_right()?;
                }

                // Arrows: no longer saved; no-op.
                Token::Keyword(K::Arrow1a)
                | Token::Keyword(K::Arrow1b)
                | Token::Keyword(K::Arrow2a)
                | Token::Keyword(K::Arrow2b) => {
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Pts) {
                        return Err(self.expecting_tok(kw(K::Pts)));
                    }

                    self.parse_xy_ignored()?;
                    self.parse_xy_ignored()?;
                    self.need_right()?;
                    self.need_right()?;
                }

                // Handle (locked yes) from modern times
                Token::Keyword(K::Locked) => {
                    let is_locked = self.parse_maybe_absent_bool(true)?;
                    dim.base_mut().text.item.is_locked = is_locked;
                }

                _ => {
                    return Err(self.expecting(
                        "layer, tstamp, uuid, gr_text, feature1, feature2, crossbar, arrow1a, \
                         arrow1b, arrow2a, or arrow2b",
                    ))
                }
            }
        }

        if locked {
            dim.base_mut().text.item.is_locked = true;
        }

        // NOTE(kicad parity): dim->Update() recomputes the measured value and
        // display geometry; those caches are not part of the data model.

        Ok(dim)
    }
}

/// `BOARD_DESIGN_SETTINGS::GetLayerClass`.
pub(crate) fn layer_class(layer: PcbLayerId) -> usize {
    if layer == PcbLayerId::FSilkS || layer == PcbLayerId::BSilkS {
        LAYER_CLASS_SILK
    } else if layer.is_copper() {
        LAYER_CLASS_COPPER
    } else if layer == PcbLayerId::EdgeCuts {
        LAYER_CLASS_EDGES
    } else if layer == PcbLayerId::FCrtYd || layer == PcbLayerId::BCrtYd {
        LAYER_CLASS_COURTYARD
    } else if layer == PcbLayerId::FFab || layer == PcbLayerId::BFab {
        LAYER_CLASS_FAB
    } else {
        LAYER_CLASS_OTHERS
    }
}

/// `PCB_DIM_ALIGNED::UpdateHeight( aCrossbarStart, aCrossbarEnd )`.
fn update_height(dim: &mut PcbDimAligned, crossbar_start: Vector2I, crossbar_end: Vector2I) {
    let height = (
        (crossbar_start.x - dim.dim.start.x) as f64,
        (crossbar_start.y - dim.dim.start.y) as f64,
    );
    let cross_bar = (
        (crossbar_end.x - crossbar_start.x) as f64,
        (crossbar_end.y - crossbar_start.y) as f64,
    );

    let cross = height.0 * cross_bar.1 - height.1 * cross_bar.0;
    let norm = (height.0 * height.0 + height.1 * height.1).sqrt();

    dim.height = if cross > 0.0 { -norm as i32 } else { norm as i32 };
}
