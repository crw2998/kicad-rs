//! `parsePCB_SHAPE`, `parsePCB_REFERENCE_IMAGE`, `parse3DModel`,
//! `parsePCB_BARCODE`, `parsePCB_TARGET`, `parsePCB_POINT` and the
//! `EDA_SHAPE` move/rotate transforms applied to footprint children.

use kicad_core::base_units::{ARC_HIGH_DEF, PCB_IU_SCALE};
use kicad_eda::eda_shape::{EdaShape, FillT, ShapeT};
use kicad_eda::stroke_params::{LineStyle, StrokeParams};
use kicad_math::eda_angle::EdaAngle;
use kicad_math::shape_arc::ShapeArc;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::Token;

use crate::footprint::{Footprint, Fp3dModel};
use crate::layer_ids::PcbLayerId;
use crate::pcb_barcode::{BarcodeEccT, BarcodeT, PcbBarcode};
use crate::pcb_point::PcbPoint;
use crate::pcb_reference_image::PcbReferenceImage;
use crate::pcb_shape::PcbShape;
use crate::pcb_target::PcbTarget;
use crate::pcb_textbox::PcbTextbox;

use super::{kw, rotate_about, K, PcbIoKicadSexprParser};

impl PcbIoKicadSexprParser<'_> {
    /// `parsePCB_SHAPE( BOARD_ITEM* aParent )`; `start` is the token that
    /// introduced the shape (`gr_line`, `fp_arc`, ...); `parent_fp` is set
    /// when the shape belongs to a footprint (`fp_*` tokens) and triggers
    /// the rotate/move into board coordinates.
    pub(crate) fn parse_pcb_shape(
        &mut self,
        start: K,
        parent_fp: Option<&Footprint>,
    ) -> Result<PcbShape, Error> {
        let mut shape = PcbShape::new(ShapeT::Segment);
        let mut stroke = StrokeParams {
            width: 0,
            line_style: LineStyle::Solid,
            ..StrokeParams::default()
        };

        match start {
            K::GrArc | K::FpArc => {
                shape.shape.shape = ShapeT::Arc;
                let mut token = self.next_tok()?;

                if token == kw(K::Locked) {
                    shape.item.is_locked = true;
                    token = self.next_tok()?;
                }

                if token != Token::Left {
                    return Err(self.expecting_tok(Token::Left));
                }

                let token = self.next_tok()?;

                if self.required_version <= super::LEGACY_ARC_FORMATTING {
                    // In legacy files the start keyword gives the arc center...
                    if token != kw(K::Start) {
                        return Err(self.expecting_tok(kw(K::Start)));
                    }

                    let x = self.parse_board_units("X coordinate")?;
                    let y = self.parse_board_units("Y coordinate")?;
                    shape.shape.arc_center = Vector2I::new(x, y);
                    self.need_right()?;
                    self.need_left()?;
                    let token = self.next_tok()?;

                    // ... and the end keyword gives the start point of the arc.
                    if token != kw(K::End) {
                        return Err(self.expecting_tok(kw(K::End)));
                    }

                    let x = self.parse_board_units("X coordinate")?;
                    let y = self.parse_board_units("Y coordinate")?;
                    shape.shape.start = Vector2I::new(x, y);
                    self.need_right()?;
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Angle) {
                        return Err(self.expecting_tok(kw(K::Angle)));
                    }

                    let angle = self.parse_double("arc angle")?;
                    shape
                        .shape
                        .set_arc_angle_and_end(EdaAngle::from_degrees(angle), true);
                    self.need_right()?;
                } else {
                    if token != kw(K::Start) {
                        return Err(self.expecting_tok(kw(K::Start)));
                    }

                    let mut arc_start = Vector2I::new(0, 0);
                    let mut arc_mid = Vector2I::new(0, 0);
                    let mut arc_end = Vector2I::new(0, 0);

                    arc_start.x = self.parse_board_units("X coordinate")?;
                    arc_start.y = self.parse_board_units("Y coordinate")?;
                    self.need_right()?;
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Mid) {
                        return Err(self.expecting_tok(kw(K::Mid)));
                    }

                    arc_mid.x = self.parse_board_units("X coordinate")?;
                    arc_mid.y = self.parse_board_units("Y coordinate")?;
                    self.need_right()?;
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::End) {
                        return Err(self.expecting_tok(kw(K::End)));
                    }

                    arc_end.x = self.parse_board_units("X coordinate")?;
                    arc_end.y = self.parse_board_units("Y coordinate")?;
                    self.need_right()?;

                    shape.shape.set_arc_geometry(arc_start, arc_mid, arc_end);
                }
            }

            K::GrCircle | K::FpCircle => {
                shape.shape.shape = ShapeT::Circle;
                let mut token = self.next_tok()?;

                if token == kw(K::Locked) {
                    shape.item.is_locked = true;
                    token = self.next_tok()?;
                }

                if token != Token::Left {
                    return Err(self.expecting_tok(Token::Left));
                }

                let token = self.next_tok()?;

                if token != kw(K::Center) {
                    return Err(self.expecting_tok(kw(K::Center)));
                }

                let x = self.parse_board_units("X coordinate")?;
                let y = self.parse_board_units("Y coordinate")?;
                shape.shape.start = Vector2I::new(x, y);
                self.need_right()?;
                self.need_left()?;

                let token = self.next_tok()?;

                if token != kw(K::End) {
                    return Err(self.expecting_tok(kw(K::End)));
                }

                let x = self.parse_board_units("X coordinate")?;
                let y = self.parse_board_units("Y coordinate")?;
                shape.shape.end = Vector2I::new(x, y);
                self.need_right()?;
            }

            K::GrCurve | K::FpCurve => {
                shape.shape.shape = ShapeT::Bezier;
                let mut token = self.next_tok()?;

                if token == kw(K::Locked) {
                    shape.item.is_locked = true;
                    token = self.next_tok()?;
                }

                if token != Token::Left {
                    return Err(self.expecting_tok(Token::Left));
                }

                let token = self.next_tok()?;

                if token != kw(K::Pts) {
                    return Err(self.expecting_tok(kw(K::Pts)));
                }

                shape.shape.start = self.parse_xy()?;
                shape.shape.bezier_c1 = self.parse_xy()?;
                shape.shape.bezier_c2 = self.parse_xy()?;
                shape.shape.end = self.parse_xy()?;

                // NOTE(kicad parity): RebuildBezierToSegmentsPointsList only
                // fills the m_bezierPoints display cache; not modeled.

                self.need_right()?;
            }

            K::GrBbox | K::GrRect | K::FpRect => {
                shape.shape.shape = ShapeT::Rectangle;
                let mut token = self.next_tok()?;

                if token == kw(K::Locked) {
                    shape.item.is_locked = true;
                    token = self.next_tok()?;
                }

                if token != Token::Left {
                    return Err(self.expecting_tok(Token::Left));
                }

                let token = self.next_tok()?;

                if token != kw(K::Start) {
                    return Err(self.expecting_tok(kw(K::Start)));
                }

                let x = self.parse_board_units("X coordinate")?;
                let y = self.parse_board_units("Y coordinate")?;
                shape.shape.start = Vector2I::new(x, y);
                self.need_right()?;
                self.need_left()?;
                let token = self.next_tok()?;

                if token != kw(K::End) {
                    return Err(self.expecting_tok(kw(K::End)));
                }

                let x = self.parse_board_units("X coordinate")?;
                let y = self.parse_board_units("Y coordinate")?;
                shape.shape.end = Vector2I::new(x, y);

                // Footprint shapes keep footprint-relative normalization.
                if parent_fp.is_none() {
                    normalize_rect(&mut shape.shape);
                }

                self.need_right()?;
            }

            K::GrVector | K::GrLine | K::FpLine => {
                shape.shape.shape = ShapeT::Segment;
                let mut token = self.next_tok()?;

                if token == kw(K::Locked) {
                    shape.item.is_locked = true;
                    token = self.next_tok()?;
                }

                if token != Token::Left {
                    return Err(self.expecting_tok(Token::Left));
                }

                let token = self.next_tok()?;

                if token != kw(K::Start) {
                    return Err(self.expecting_tok(kw(K::Start)));
                }

                let x = self.parse_board_units("X coordinate")?;
                let y = self.parse_board_units("Y coordinate")?;
                shape.shape.start = Vector2I::new(x, y);
                self.need_right()?;
                self.need_left()?;
                let token = self.next_tok()?;

                if token != kw(K::End) {
                    return Err(self.expecting_tok(kw(K::End)));
                }

                let x = self.parse_board_units("X coordinate")?;
                let y = self.parse_board_units("Y coordinate")?;
                shape.shape.end = Vector2I::new(x, y);
                self.need_right()?;
            }

            K::GrPoly | K::FpPoly => {
                shape.shape.shape = ShapeT::Poly;
                shape.shape.poly = kicad_math::ShapePolySet::new();
                shape.shape.poly.new_outline();

                let mut token = self.next_tok()?;

                if token == kw(K::Locked) {
                    shape.item.is_locked = true;
                    token = self.next_tok()?;
                }

                if token != Token::Left {
                    return Err(self.expecting_tok(Token::Left));
                }

                let token = self.next_tok()?;

                if token != kw(K::Pts) {
                    return Err(self.expecting_tok(kw(K::Pts)));
                }

                let mut outline = std::mem::take(shape.shape.poly.outline_mut(0));

                loop {
                    let token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }
                    if let Err(e) = self.parse_outline_points(&mut outline) {
                        *shape.shape.poly.outline_mut(0) = outline;
                        return Err(e);
                    }
                }

                *shape.shape.poly.outline_mut(0) = outline;
            }

            K::GrEllipse | K::FpEllipse => shape.shape.shape = ShapeT::Ellipse,
            K::GrEllipseArc | K::FpEllipseArc => shape.shape.shape = ShapeT::EllipseArc,

            _ => {
                if parent_fp.is_some() {
                    return Err(self.expecting(
                        "fp_arc, fp_circle, fp_curve, fp_ellipse, fp_ellipse_arc, \
                         fp_line, fp_poly or fp_rect",
                    ));
                } else {
                    return Err(self.expecting(
                        "gr_arc, gr_circle, gr_curve, gr_ellipse, gr_ellipse_arc, \
                         gr_vector, gr_line, gr_poly, gr_rect or gr_bbox",
                    ));
                }
            }
        }

        if start == K::GrBbox || start == K::GrVector {
            // gr_bbox and gr_vector are proxy items inside pad primitives;
            // SetIsProxyItem is called by the *caller* in the C++, but the
            // shape itself records it.
            // (set by the pad parser; nothing to do here)
        }

        let mut found_fill = false;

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
                Token::Keyword(K::Angle) => {
                    // legacy token; ignore value
                    self.parse_double("arc angle")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Layer) => {
                    shape.item.layer = self.parse_board_item_layer()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Layers) => {
                    // PCB_SHAPE::SetLayerSet: shapes are single-layer plus
                    // optional solder-mask flag.
                    let mask = self.parse_board_item_layers_as_mask()?;
                    set_shape_layer_set(&mut shape, mask);
                }

                Token::Keyword(K::SolderMaskMargin) => {
                    shape.solder_mask_margin =
                        Some(self.parse_board_units("local solder mask margin value")?);
                    self.need_right()?;
                }

                Token::Keyword(K::Width) => {
                    // legacy token
                    stroke.width = self.parse_board_units("width")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Radius) => {
                    shape.shape.corner_radius = self.parse_board_units("corner radius")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Stroke) => {
                    crate::stroke_params_parser::parse_stroke(
                        &mut self.lexer,
                        &mut stroke,
                        PCB_IU_SCALE.iu_per_mm,
                    )?;
                }

                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    shape.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::Fill) => {
                    found_fill = true;

                    loop {
                        let mut token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token == Token::Left {
                            token = self.next_tok()?;
                        }

                        match token {
                            // T_yes indicated filling when first introduced.
                            Token::Keyword(K::Yes) | Token::Keyword(K::Solid) => {
                                shape.shape.fill = FillT::FilledShape
                            }
                            Token::Keyword(K::None) | Token::Keyword(K::No) => {
                                shape.shape.fill = FillT::NoFill
                            }
                            Token::Keyword(K::Hatch) => shape.shape.fill = FillT::Hatch,
                            Token::Keyword(K::ReverseHatch) => {
                                shape.shape.fill = FillT::ReverseHatch
                            }
                            Token::Keyword(K::CrossHatch) => shape.shape.fill = FillT::CrossHatch,
                            _ => {
                                return Err(self.expecting(
                                    "yes, no, solid, none, hatch, reverse_hatch or cross_hatch",
                                ))
                            }
                        }
                    }
                }

                Token::Keyword(K::Status) => {
                    // legacy token; ignore value
                    self.parse_hex()?;
                    self.need_right()?;
                }

                // "(locked)" from 5.99 development and "(locked yes)"
                Token::Keyword(K::Locked) => {
                    shape.item.is_locked = self.parse_maybe_absent_bool(true)?;
                }

                Token::Keyword(K::Net) => {
                    let on_copper = shape.item.layer.is_copper();
                    let mut net_code = shape.connected.net_code;
                    self.parse_net(&mut net_code, on_copper)?;
                    shape.connected.net_code = net_code;
                }

                // Ellipse parameters.
                // NOTE(kicad parity): EDA_SHAPE's ellipse state is not part
                // of the ported model (ellipses are converted to beziers on
                // save and never appear in released files); the values are
                // consumed and dropped.
                Token::Keyword(K::Center) => {
                    self.parse_board_units("X coordinate")?;
                    self.parse_board_units("Y coordinate")?;
                    self.need_right()?;
                }
                Token::Keyword(K::MajorRadius) => {
                    self.parse_board_units("major radius")?;
                    self.need_right()?;
                }
                Token::Keyword(K::MinorRadius) => {
                    self.parse_board_units("minor radius")?;
                    self.need_right()?;
                }
                Token::Keyword(K::RotationAngle) => {
                    self.parse_double("rotation angle")?;
                    self.need_right()?;
                }
                Token::Keyword(K::StartAngle) => {
                    self.parse_double("start angle")?;
                    self.need_right()?;
                }
                Token::Keyword(K::EndAngle) => {
                    self.parse_double("end angle")?;
                    self.need_right()?;
                }

                _ => {
                    return Err(self.expecting(
                        "layer, width, fill, tstamp, uuid, locked, net, status, \
                         solder_mask_margin, center, major_radius, minor_radius, \
                         rotation_angle, start_angle, or end_angle",
                    ))
                }
            }
        }

        if !found_fill {
            // Legacy versions used a 0 stroke-width to indicate filled shapes.
            if stroke.width == 0
                && (shape.shape.shape == ShapeT::Rectangle || shape.shape.shape == ShapeT::Circle)
            {
                shape.shape.fill = FillT::FilledShape;
            } else if shape.shape.shape == ShapeT::Poly && shape.item.layer != PcbLayerId::EdgeCuts
            {
                // Polygons on non-Edge_Cuts layers were always filled.
                shape.shape.fill = FillT::FilledShape;
            }
        }

        // Only filled shapes may have a zero line-width.
        if stroke.width <= 0 && !shape.shape.is_filled() {
            stroke.width = PCB_IU_SCALE.mm_to_iu(crate::pcb_shape::DEFAULT_LINE_WIDTH_MM);
        }

        shape.shape.stroke = stroke;

        if let Some(fp) = parent_fp {
            eda_shape_rotate(
                &mut shape.shape,
                Vector2I::new(0, 0),
                fp.orientation,
                self.board.design_settings.max_error,
            );
            eda_shape_move(&mut shape.shape, fp.pos);
        }

        Ok(shape)
    }

    /// `parsePCB_REFERENCE_IMAGE( BOARD_ITEM* )`.
    pub(crate) fn parse_pcb_reference_image(&mut self) -> Result<PcbReferenceImage, Error> {
        let mut bitmap = PcbReferenceImage::default();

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
                Token::Keyword(K::At) => {
                    let x = self.parse_board_units("X coordinate")?;
                    let y = self.parse_board_units("Y coordinate")?;
                    bitmap.reference_image.pos = Vector2I::new(x, y);
                    self.need_right()?;
                }

                Token::Keyword(K::Layer) => {
                    bitmap.item.layer = self.parse_board_item_layer()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Scale) => {
                    let scale = self.parse_double("image scale factor")?;
                    bitmap.reference_image.bitmap.scale = scale;

                    if !bitmap.reference_image.bitmap.scale.is_normal() {
                        bitmap.reference_image.bitmap.scale = 1.0;
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Data) => {
                    let mut token = self.next_tok()?;
                    let mut data = String::new();
                    data.reserve(1 << 19);

                    while token != Token::Right {
                        if !token.is_symbol() {
                            return Err(self.expecting("base64 image data"));
                        }

                        data.push_str(self.cur_text());
                        token = self.next_tok()?;
                    }

                    match base64_decode(&data) {
                        Some(bytes) if !bytes.is_empty() => {
                            bitmap.reference_image.bitmap.image_data = bytes;
                        }
                        _ => return Err(self.io_error("Failed to read image data.")),
                    }
                }

                Token::Keyword(K::Locked) => {
                    // This has only ever been (locked yes) format
                    bitmap.item.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    bitmap.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                _ => return Err(self.expecting("at, layer, scale, data, locked or uuid")),
            }
        }

        Ok(bitmap)
    }

    /// `parse3DModel( bool aFileNameAlreadyParsed )`.
    pub(crate) fn parse_3d_model(&mut self, filename_already_parsed: bool) -> Result<Fp3dModel, Error> {
        if !filename_already_parsed {
            self.need_symbol_or_number()?;
        }

        let mut n3d = Fp3dModel {
            filename: self.from_utf8(),
            ..Fp3dModel::default()
        };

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
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Xyz) {
                        return Err(self.expecting_tok(kw(K::Xyz)));
                    }

                    // Prior to v5 the offset was "at", in inches.
                    // NOTE(kicad parity): the C++ multiplies by 25.4f (a
                    // float literal), so the math runs in f32.
                    n3d.offset.x = (self.parse_double("x value")? as f32 * 25.4f32) as f64;
                    n3d.offset.y = (self.parse_double("y value")? as f32 * 25.4f32) as f64;
                    n3d.offset.z = (self.parse_double("z value")? as f32 * 25.4f32) as f64;

                    self.need_right()?; // xyz
                    self.need_right()?; // at
                }

                Token::Keyword(K::Hide) => {
                    let hide = self.parse_maybe_absent_bool(true)?;
                    n3d.show = !hide;
                }

                Token::Keyword(K::Opacity) => {
                    n3d.opacity = self.parse_double("opacity value")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Offset) => {
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Xyz) {
                        return Err(self.expecting_tok(kw(K::Xyz)));
                    }

                    // 3D model offset is in mm
                    n3d.offset.x = self.parse_double("x value")?;
                    n3d.offset.y = self.parse_double("y value")?;
                    n3d.offset.z = self.parse_double("z value")?;

                    self.need_right()?; // xyz
                    self.need_right()?; // offset
                }

                Token::Keyword(K::Scale) => {
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Xyz) {
                        return Err(self.expecting_tok(kw(K::Xyz)));
                    }

                    n3d.scale.x = self.parse_double("x value")?;
                    n3d.scale.y = self.parse_double("y value")?;
                    n3d.scale.z = self.parse_double("z value")?;

                    self.need_right()?; // xyz
                    self.need_right()?; // scale
                }

                Token::Keyword(K::Rotate) => {
                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Xyz) {
                        return Err(self.expecting_tok(kw(K::Xyz)));
                    }

                    n3d.rotation.x = self.parse_double("x value")?;
                    n3d.rotation.y = self.parse_double("y value")?;
                    n3d.rotation.z = self.parse_double("z value")?;

                    self.need_right()?; // xyz
                    self.need_right()?; // rotate
                }

                _ => return Err(self.expecting("at, hide, opacity, offset, scale, or rotate")),
            }
        }

        Ok(n3d)
    }

    /// `parsePCB_BARCODE( BOARD_ITEM* )`.
    pub(crate) fn parse_pcb_barcode(&mut self) -> Result<PcbBarcode, Error> {
        let mut barcode = PcbBarcode::default();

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
                Token::Keyword(K::At) => {
                    let x = self.parse_board_units("X coordinate")?;
                    let y = self.parse_board_units("Y coordinate")?;
                    barcode.pos = Vector2I::new(x, y);
                    let token = self.next_tok()?;

                    if token == Token::Number {
                        barcode.angle = EdaAngle::from_degrees(self.parse_double_cur()?);
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Layer) => {
                    barcode.item.layer = self.parse_board_item_layer()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Size) => {
                    barcode.width = self.parse_board_units("barcode width")?;
                    barcode.height = self.parse_board_units("barcode height")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Text) => {
                    if self.next_tok()? != Token::String {
                        return Err(self.expecting_tok(Token::String));
                    }

                    barcode.text.text.text = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::TextHeight) => {
                    let h = self.parse_board_units("barcode text height")?;
                    barcode.set_text_size(h);
                    self.need_right()?;
                }

                Token::Keyword(K::Type) => {
                    self.need_symbol()?;
                    barcode.kind = match self.cur_text() {
                        "code39" => BarcodeT::Code39,
                        "code128" => BarcodeT::Code128,
                        "datamatrix" | "data_matrix" => BarcodeT::DataMatrix,
                        "qr" | "qrcode" => BarcodeT::QrCode,
                        "microqr" | "micro_qr" => BarcodeT::MicroQrCode,
                        _ => return Err(self.expecting("barcode type")),
                    };
                    self.need_right()?;
                }

                Token::Keyword(K::EccLevel) => {
                    self.need_symbol()?;
                    barcode.error_correction = match self.cur_text() {
                        "L" | "l" => BarcodeEccT::L,
                        "M" | "m" => BarcodeEccT::M,
                        "Q" | "q" => BarcodeEccT::Q,
                        "H" | "h" => BarcodeEccT::H,
                        _ => return Err(self.expecting("ecc level")),
                    };
                    self.need_right()?;
                }

                Token::Keyword(K::Locked) => {
                    barcode.item.is_locked = self.parse_maybe_absent_bool(true)?;
                }

                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    barcode.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::Hide) => {
                    barcode.text.text.visible = !self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Knockout) => {
                    barcode.item.is_knockout = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Margins) => {
                    let x = self.parse_board_units("margin X")?;
                    let y = self.parse_board_units("margin Y")?;
                    barcode.margin = Vector2I::new(x, y);
                    self.need_right()?;
                }

                _ => {
                    return Err(self.expecting(
                        "at, layer, size, text, text_height, type, ecc_level, locked, hide, \
                         knockout, margins or uuid",
                    ))
                }
            }
        }

        // NOTE(kicad parity): AssembleBarcode() (zint render) not ported.

        Ok(barcode)
    }

    /// `parsePCB_TARGET()`.
    pub(crate) fn parse_pcb_target(&mut self) -> Result<PcbTarget, Error> {
        let mut target = PcbTarget::default();

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::X) => target.shape = 1,
                Token::Keyword(K::Plus) => target.shape = 0,

                Token::Keyword(K::At) => {
                    let x = self.parse_board_units("target x position")?;
                    let y = self.parse_board_units("target y position")?;
                    target.pos = Vector2I::new(x, y);
                    self.need_right()?;
                }

                Token::Keyword(K::Size) => {
                    target.size = self.parse_board_units("target size")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Width) => {
                    target.line_width = self.parse_board_units("target thickness")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Layer) => {
                    target.item.layer = self.parse_board_item_layer()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    target.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                _ => return Err(self.expecting("x, plus, at, size, width, layer, uuid, or tstamp")),
            }
        }

        Ok(target)
    }

    /// `parsePCB_POINT()`.
    pub(crate) fn parse_pcb_point(&mut self) -> Result<PcbPoint, Error> {
        let mut point = PcbPoint::default();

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
                    let x = self.parse_board_units("point x position")?;
                    let y = self.parse_board_units("point y position")?;
                    point.pos = Vector2I::new(x, y);
                    self.need_right()?;
                }
                Token::Keyword(K::Size) => {
                    point.size = self.parse_board_units("point size")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Layer) => {
                    point.item.layer = self.parse_board_item_layer()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    point.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }
                _ => return Err(self.expecting("at, size, layer or uuid")),
            }
        }

        Ok(point)
    }
}

/// `PCB_SHAPE::SetLayerSet` (`pcb_shape.cpp:260`): copper layers become the
/// item layer (last one wins), solder-mask layers set `m_hasSolderMask`;
/// other layers are ignored.
pub(crate) fn set_shape_layer_set(shape: &mut PcbShape, mask: crate::lset::Lset) {
    for layer in mask.iter() {
        if layer.is_copper() {
            shape.item.layer = layer;
        } else if layer == PcbLayerId::FMask || layer == PcbLayerId::BMask {
            shape.has_solder_mask = true;
        }
    }
}

/// `EDA_SHAPE::move( const VECTOR2I& )`.
pub(crate) fn eda_shape_move(shape: &mut EdaShape, vec: Vector2I) {
    match shape.shape {
        ShapeT::Arc => {
            shape.arc_center += vec;
            shape.arc_mid_data.center += vec;
            shape.arc_mid_data.start += vec;
            shape.arc_mid_data.end += vec;
            shape.arc_mid_data.mid += vec;
            shape.start += vec;
            shape.end += vec;
        }
        ShapeT::Segment | ShapeT::Rectangle | ShapeT::Circle => {
            shape.start += vec;
            shape.end += vec;
        }
        ShapeT::Poly => {
            shape.poly.move_by(vec);
        }
        ShapeT::Bezier => {
            shape.start += vec;
            shape.end += vec;
            shape.bezier_c1 += vec;
            shape.bezier_c2 += vec;
            for pt in &mut shape.bezier_points {
                *pt += vec;
            }
        }
        ShapeT::Ellipse | ShapeT::EllipseArc => {
            shape.start += vec;
            shape.end += vec;
        }
        ShapeT::Undefined => {}
    }
}

/// `EDA_SHAPE::rotate( const VECTOR2I&, const EDA_ANGLE& )`.
pub(crate) fn eda_shape_rotate(
    shape: &mut EdaShape,
    rot_centre: Vector2I,
    angle: EdaAngle,
    max_error: i32,
) {
    match shape.shape {
        ShapeT::Segment | ShapeT::Circle => {
            rotate_about(&mut shape.start, rot_centre, angle);
            rotate_about(&mut shape.end, rot_centre, angle);
        }

        ShapeT::Arc => {
            rotate_about(&mut shape.start, rot_centre, angle);
            rotate_about(&mut shape.end, rot_centre, angle);
            rotate_about(&mut shape.arc_center, rot_centre, angle);
            rotate_about(&mut shape.arc_mid_data.start, rot_centre, angle);
            rotate_about(&mut shape.arc_mid_data.end, rot_centre, angle);
            rotate_about(&mut shape.arc_mid_data.mid, rot_centre, angle);
            rotate_about(&mut shape.arc_mid_data.center, rot_centre, angle);
        }

        ShapeT::Rectangle => {
            if angle.is_cardinal() {
                rotate_about(&mut shape.start, rot_centre, angle);
                rotate_about(&mut shape.end, rot_centre, angle);
            } else {
                // Convert a non-cardinally-rotated rect to a polygon
                // (ROUNDRECT::TransformToPolygon + Rotate).
                let poly = round_rect_to_polygon(shape, max_error);
                shape.shape = ShapeT::Poly;
                shape.poly = poly;
                shape.poly.rotate(angle, rot_centre);
            }
        }

        ShapeT::Poly => {
            shape.poly.rotate(angle, rot_centre);
        }

        ShapeT::Bezier => {
            rotate_about(&mut shape.start, rot_centre, angle);
            rotate_about(&mut shape.end, rot_centre, angle);
            rotate_about(&mut shape.bezier_c1, rot_centre, angle);
            rotate_about(&mut shape.bezier_c2, rot_centre, angle);

            for pt in &mut shape.bezier_points {
                rotate_about(pt, rot_centre, angle);
            }
        }

        ShapeT::Ellipse | ShapeT::EllipseArc | ShapeT::Undefined => {
            // NOTE(kicad parity): ellipse rotation needs the (unported)
            // ellipse parameters; never reached from board files.
        }
    }
}

/// `ROUNDRECT( SHAPE_RECT(...), m_cornerRadius ).TransformToPolygon(...)` —
/// only used when rotating a rectangle by a non-cardinal angle.
fn round_rect_to_polygon(shape: &EdaShape, max_error: i32) -> kicad_math::ShapePolySet {
    let mut poly = kicad_math::ShapePolySet::new();
    let radius = shape.corner_radius;

    let (x0, x1) = (shape.start.x.min(shape.end.x), shape.start.x.max(shape.end.x));
    let (y0, y1) = (shape.start.y.min(shape.end.y), shape.start.y.max(shape.end.y));

    if radius <= 0 {
        let mut chain = ShapeLineChain::new();
        chain.append_xy(shape.start.x, shape.start.y);
        chain.append_xy(shape.end.x, shape.start.y);
        chain.append_xy(shape.end.x, shape.end.y);
        chain.append_xy(shape.start.x, shape.end.y);
        chain.set_closed(true);
        poly.add_outline(&chain);
        return poly;
    }

    // NOTE(kicad parity): ROUNDRECT::TransformToPolygon's exact corner
    // discretization differs slightly; the corner arcs here use
    // SHAPE_ARC polygonization at the same max error.
    let r = radius.min((x1 - x0) / 2).min((y1 - y0) / 2);
    let max_error = if max_error > 0 { max_error } else { ARC_HIGH_DEF };

    let mut chain = ShapeLineChain::new();
    let corners = [
        // (corner, center, start, end) per corner, clockwise from top-left
        (
            Vector2I::new(x0 + r, y0 + r),
            Vector2I::new(x0, y0 + r),
            Vector2I::new(x0 + r, y0),
        ),
        (
            Vector2I::new(x1 - r, y0 + r),
            Vector2I::new(x1 - r, y0),
            Vector2I::new(x1, y0 + r),
        ),
        (
            Vector2I::new(x1 - r, y1 - r),
            Vector2I::new(x1, y1 - r),
            Vector2I::new(x1 - r, y1),
        ),
        (
            Vector2I::new(x0 + r, y1 - r),
            Vector2I::new(x0 + r, y1),
            Vector2I::new(x0, y1 - r),
        ),
    ];

    for (center, start, end) in corners {
        let mid = {
            // point on the arc halfway between start and end
            let dirx = (start.x - center.x) as f64 + (end.x - center.x) as f64;
            let diry = (start.y - center.y) as f64 + (end.y - center.y) as f64;
            let len = (dirx * dirx + diry * diry).sqrt();
            if len == 0.0 {
                start
            } else {
                Vector2I::new(
                    center.x + (dirx / len * r as f64).round() as i32,
                    center.y + (diry / len * r as f64).round() as i32,
                )
            }
        };
        let arc = ShapeArc::from_three_points(start, mid, end, 0);
        chain.append_arc_with_accuracy(&arc, max_error);
    }

    chain.set_closed(true);
    chain.clear_arcs();
    poly.add_outline(&chain);
    poly
}

/// `PCB_SHAPE::Normalize()` for rectangles (start = top-left, end =
/// bottom-right).
pub(crate) fn normalize_rect(shape: &mut EdaShape) {
    let (x0, x1) = (shape.start.x.min(shape.end.x), shape.start.x.max(shape.end.x));
    let (y0, y1) = (shape.start.y.min(shape.end.y), shape.start.y.max(shape.end.y));
    shape.start = Vector2I::new(x0, y0);
    shape.end = Vector2I::new(x1, y1);
}

/// `PCB_TEXTBOX::Rotate( aRotCentre, aAngle )`.
pub(crate) fn pcb_textbox_rotate(
    textbox: &mut PcbTextbox,
    rot_centre: Vector2I,
    angle: EdaAngle,
    max_error: i32,
) {
    eda_shape_rotate(&mut textbox.shape.shape, rot_centre, angle, max_error);
    textbox.text.attrs.angle = (textbox.text.attrs.angle + angle).normalize();

    if textbox.text.attrs.angle.is_cardinal() && textbox.shape.shape.shape != ShapeT::Rectangle {
        // To convert the polygon to its equivalent rectangle the C++ takes
        // the polygon corners in draw order (GetCornersInSequence) and
        // rebuilds the rectangle from the diagonal.
        // NOTE(kicad parity): GetCornersInSequence uses the rotated bounding
        // box; this reproduces it via the polygon bbox in the text frame.
        let corners = corners_in_sequence(&textbox.shape.shape.poly, textbox.text.attrs.angle);

        if corners.len() >= 3 {
            let diag = corners[2] - corners[0];
            let text_angle = textbox.text.attrs.angle;

            textbox.shape.shape.shape = ShapeT::Rectangle;
            textbox.shape.shape.start = corners[0];

            let (dx, dy) = (diag.x.abs(), diag.y.abs());
            let c0 = corners[0];

            textbox.shape.shape.end = if text_angle == kicad_math::eda_angle::ANGLE_90 {
                Vector2I::new(c0.x + dx, c0.y - dy)
            } else if text_angle == kicad_math::eda_angle::ANGLE_180 {
                Vector2I::new(c0.x - dx, c0.y - dy)
            } else if text_angle == kicad_math::eda_angle::ANGLE_270 {
                Vector2I::new(c0.x - dx, c0.y + dy)
            } else {
                Vector2I::new(c0.x + dx, c0.y + dy)
            };
        }
    }
}

/// Approximation of `PCB_TEXTBOX::GetCornersInSequence( angle )`: the
/// polygon's corners rotated into the text frame, ordered top-left first.
fn corners_in_sequence(poly: &kicad_math::ShapePolySet, angle: EdaAngle) -> Vec<Vector2I> {
    if poly.outline_count() == 0 {
        return Vec::new();
    }

    let outline = poly.outline(0);
    let mut pts: Vec<Vector2I> = outline.cpoints().to_vec();

    // rotate into the text frame
    for pt in &mut pts {
        rotate_about(pt, Vector2I::new(0, 0), -angle);
    }

    if pts.is_empty() {
        return Vec::new();
    }

    let min_x = pts.iter().map(|p| p.x).min().unwrap_or(0);
    let max_x = pts.iter().map(|p| p.x).max().unwrap_or(0);
    let min_y = pts.iter().map(|p| p.y).min().unwrap_or(0);
    let max_y = pts.iter().map(|p| p.y).max().unwrap_or(0);

    let mut corners = vec![
        Vector2I::new(min_x, min_y),
        Vector2I::new(max_x, min_y),
        Vector2I::new(max_x, max_y),
        Vector2I::new(min_x, max_y),
    ];

    // rotate back to board coordinates
    for pt in &mut corners {
        rotate_about(pt, Vector2I::new(0, 0), angle);
    }

    corners
}

/// `wxBase64Decode`-alike: standard alphabet, whitespace tolerated, `None`
/// on any other invalid character.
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
