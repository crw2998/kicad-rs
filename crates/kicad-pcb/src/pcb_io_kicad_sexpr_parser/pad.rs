//! `parsePAD`, `parsePAD_option`, `parsePadstack`, `parsePostMachining`.

use kicad_core::base_units::PCB_IU_SCALE;
use kicad_core::kiround;
use kicad_math::eda_angle::{EdaAngle, ANGLE_45, ANGLE_90};
use kicad_math::vector2d::Vector2I;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::Token;

use crate::footprint::Footprint;
use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::pad::{
    Pad, PadSimElectricalType, RECT_CHAMFER_BOTTOM_LEFT, RECT_CHAMFER_BOTTOM_RIGHT,
    RECT_CHAMFER_TOP_LEFT, RECT_CHAMFER_TOP_RIGHT, RECT_NO_CHAMFER,
};
use crate::padstack::{
    CustomShapeZoneMode, PadAttrib, PadDrillPostMachiningMode, PadDrillShape, PadProp, PadShape,
    PadstackMode, PostMachiningProps, UnconnectedLayerMode, ALL_LAYERS,
};
use crate::pcb_track::ZoneLayerOverride;

use super::footprint::zone_connection_from_int;
use super::{kw, rotate_about, K, PcbIoKicadSexprParser};

impl PcbIoKicadSexprParser<'_> {
    /// `parsePAD( FOOTPRINT* aParent )`.
    pub(crate) fn parse_pad(&mut self, parent: Option<&Footprint>) -> Result<Pad, Error> {
        let mut pad = Pad::default();
        let mut found_net = false;
        let mut found_netcode = false;

        self.need_symbol_or_number()?;
        pad.number = self.from_utf8();

        let token = self.next_tok()?;

        match token {
            Token::Keyword(K::ThruHole) => {
                pad.attribute = PadAttrib::Pth;

                // The drill token is usually missing if 0 drill size is
                // specified; emulate it with 1 nm.
                pad.padstack.drill.size = Vector2I::new(1, 1);
            }
            Token::Keyword(K::Smd) => {
                pad.attribute = PadAttrib::Smd;
                // SMD pads have no hole
                pad.padstack.drill.size = Vector2I::new(0, 0);
            }
            Token::Keyword(K::Connect) => {
                pad.attribute = PadAttrib::Conn;
                // CONN pads have no hole
                pad.padstack.drill.size = Vector2I::new(0, 0);
            }
            Token::Keyword(K::NpThruHole) => {
                pad.attribute = PadAttrib::Npth;
            }
            _ => return Err(self.expecting("thru_hole, smd, connect, or np_thru_hole")),
        }

        let token = self.next_tok()?;

        let shape = match token {
            Token::Keyword(K::Circle) => PadShape::Circle,
            Token::Keyword(K::Rect) => PadShape::Rectangle,
            Token::Keyword(K::Oval) => PadShape::Oval,
            Token::Keyword(K::Trapezoid) => PadShape::Trapezoid,
            // Can become CHAMFERED_RECT if chamfer parameters follow.
            Token::Keyword(K::Roundrect) => PadShape::Roundrect,
            Token::Keyword(K::Custom) => PadShape::Custom,
            _ => return Err(self.expecting("circle, rectangle, roundrect, oval, trapezoid or custom")),
        };
        pad.padstack.copper_layer_mut(ALL_LAYERS).shape.shape = shape;

        let mut thermal_br_angle_override: Option<EdaAngle> = None;

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token == kw(K::Locked) {
                // Pad locking is now a session preference
                token = self.next_tok()?;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::Size) => {
                    let x = self.parse_board_units("width value")?;
                    let y = self.parse_board_units("height value")?;
                    pad.padstack.copper_layer_mut(ALL_LAYERS).shape.size = Vector2I::new(x, y);
                    self.need_right()?;
                }

                Token::Keyword(K::At) => {
                    let x = self.parse_board_units("X coordinate")?;
                    let y = self.parse_board_units("Y coordinate")?;

                    // SetFPRelativePosition: rotate by the footprint
                    // orientation and offset by its position.
                    let mut pos = Vector2I::new(x, y);
                    if let Some(fp) = parent {
                        rotate_about(&mut pos, Vector2I::new(0, 0), fp.orientation);
                        pos += fp.pos;
                    }
                    pad.pos = pos;

                    let token = self.next_tok()?;

                    if token == Token::Number {
                        pad.padstack
                            .set_orientation(EdaAngle::from_degrees(self.parse_double_cur()?));
                        self.need_right()?;
                    } else if token != Token::Right {
                        return Err(self.expecting(") or angle value"));
                    }
                }

                Token::Keyword(K::RectDelta) => {
                    let x = self.parse_board_units("rectangle delta width")?;
                    let y = self.parse_board_units("rectangle delta height")?;
                    pad.padstack
                        .copper_layer_mut(ALL_LAYERS)
                        .shape
                        .trapezoid_delta_size = Vector2I::new(x, y);
                    self.need_right()?;
                }

                Token::Keyword(K::Drill) => {
                    let mut have_width = false;
                    let mut drill_size = pad.padstack.drill.size;

                    loop {
                        let mut token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token == Token::Left {
                            token = self.next_tok()?;
                        }

                        match token {
                            Token::Keyword(K::Oval) => {
                                pad.padstack.drill.shape = PadDrillShape::Oblong;
                            }
                            Token::Number => {
                                if !have_width {
                                    drill_size.x = self.parse_board_units_cur()?;
                                    // If height is not defined, w == h.
                                    drill_size.y = drill_size.x;
                                    have_width = true;
                                } else {
                                    drill_size.y = self.parse_board_units_cur()?;
                                }
                            }
                            Token::Keyword(K::Offset) => {
                                let x = self.parse_board_units("drill offset x")?;
                                let y = self.parse_board_units("drill offset y")?;
                                pad.padstack.copper_layer_mut(ALL_LAYERS).shape.offset =
                                    Vector2I::new(x, y);
                                self.need_right()?;
                            }
                            _ => return Err(self.expecting("oval, size, or offset")),
                        }
                    }

                    // A through-hole pad with no drill should be a SMD/CONN pad.
                    if pad.attribute != PadAttrib::Smd && pad.attribute != PadAttrib::Conn {
                        pad.padstack.drill.size = drill_size;
                    } else {
                        pad.padstack.drill.size = Vector2I::new(0, 0);
                    }
                }

                Token::Keyword(K::Backdrill) => {
                    self.parse_secondary_drill(false, &mut pad.padstack)?;
                }

                Token::Keyword(K::TertiaryDrill) => {
                    self.parse_secondary_drill(true, &mut pad.padstack)?;
                }

                Token::Keyword(K::Layers) => {
                    let layer_mask = self.parse_board_item_layers_as_mask()?;
                    pad.padstack.layer_set = layer_mask;
                }

                Token::Keyword(K::Net) => {
                    found_net = true;

                    let mut token = self.next_tok()?;

                    // Legacy files (pre-10.0) have a netcode before the
                    // netname; the netcode is authoritative.
                    if token.is_number() {
                        let code = self.get_net_code(self.parse_int_cur());
                        let mut net_code_field = pad.connected.net_code;
                        // pads are always on copper
                        if self.set_net_code(&mut net_code_field, code, true) {
                            found_netcode = true;
                        }
                        pad.connected.net_code = net_code_field;

                        token = self.next_tok()?;
                    }

                    if !token.is_symbol() {
                        return Err(self.expecting("net name"));
                    }

                    if self.has_board {
                        let mut net_name = self.from_utf8();

                        if self.required_version < 20210606 {
                            net_name = super::convert_to_new_overbar_notation(&net_name);
                        }

                        if found_netcode {
                            let stored = self
                                .board
                                .net_info
                                .net_by_code(pad.connected.net_code)
                                .map(|n| n.net_name.clone())
                                .unwrap_or_default();

                            if net_name != stored {
                                // Net name doesn't match ID: SetNetCode(
                                // NETINFO_LIST::ORPHANED ) → the orphaned
                                // item, whose effective net code is 0.
                                pad.connected.net_code = crate::netinfo::UNCONNECTED;
                            }
                        } else {
                            let code = match self.board.net_info.net_by_name(&net_name) {
                                Some(net) => net.net_code,
                                None => self
                                    .board
                                    .net_info
                                    .append_net(crate::netinfo::NetinfoItem::new(net_name, -1)),
                            };
                            pad.connected.net_code = code;
                        }
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Pinfunction) => {
                    self.need_symbol_or_number()?;
                    pad.pin_function = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::Pintype) => {
                    self.need_symbol_or_number()?;
                    pad.pin_type = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::SimElectricalType) => {
                    let token = self.next_tok()?;

                    match token {
                        Token::Keyword(K::Source) => {
                            pad.sim_electrical_type = PadSimElectricalType::Source
                        }
                        Token::Keyword(K::Sink) => {
                            pad.sim_electrical_type = PadSimElectricalType::Sink
                        }
                        _ => return Err(self.expecting("sink or source")),
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::DieLength) => {
                    pad.length_pad_to_die = self.parse_board_units("die_length")?;
                    self.need_right()?;
                }

                Token::Keyword(K::DieDelay) => {
                    if self.required_version <= 20250926 {
                        pad.delay_pad_to_die = self.parse_board_units("die_delay")?;
                    } else {
                        pad.delay_pad_to_die = self.parse_board_units_typed(
                            "die_delay",
                            kicad_core::eda_units::EdaDataType::Time,
                        )?;
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::SolderMaskMargin) => {
                    let v = self.parse_board_units("local solder mask margin value")?;
                    let front = &mut pad.padstack.front_mask_props;
                    front.solder_mask_margin = Some(v);
                    pad.padstack.back_mask_props.solder_mask_margin = Some(v);
                    self.need_right()?;

                    // In pre-9.0 files "0" meant inherit.
                    if self.required_version <= 20240201 && v == 0 {
                        pad.padstack.front_mask_props.solder_mask_margin = None;
                        pad.padstack.back_mask_props.solder_mask_margin = None;
                    }
                }

                Token::Keyword(K::SolderPasteMargin) => {
                    let v = self.parse_board_units("local solder paste margin value")?;
                    pad.padstack.front_mask_props.solder_paste_margin = Some(v);
                    pad.padstack.back_mask_props.solder_paste_margin = Some(v);
                    self.need_right()?;

                    if self.required_version <= 20240201 && v == 0 {
                        pad.padstack.front_mask_props.solder_paste_margin = None;
                        pad.padstack.back_mask_props.solder_paste_margin = None;
                    }
                }

                Token::Keyword(K::SolderPasteMarginRatio) => {
                    let v = self.parse_double("local solder paste margin ratio value")?;
                    pad.padstack.front_mask_props.solder_paste_margin_ratio = Some(v);
                    pad.padstack.back_mask_props.solder_paste_margin_ratio = Some(v);
                    self.need_right()?;

                    if self.required_version <= 20240201 && v == 0.0 {
                        pad.padstack.front_mask_props.solder_paste_margin_ratio = None;
                        pad.padstack.back_mask_props.solder_paste_margin_ratio = None;
                    }
                }

                Token::Keyword(K::Clearance) => {
                    let v = self.parse_board_units("local clearance value")?;
                    pad.padstack.copper_layer_mut(ALL_LAYERS).clearance = Some(v);
                    self.need_right()?;

                    if self.required_version <= 20240201 && v == 0 {
                        pad.padstack.copper_layer_mut(ALL_LAYERS).clearance = None;
                    }
                }

                Token::Keyword(K::Teardrops) => {
                    let mut params = pad.connected.teardrop_params.clone();
                    self.parse_teardrop_parameters(&mut params)?;
                    pad.connected.teardrop_params = params;
                }

                Token::Keyword(K::ZoneConnect) => {
                    pad.padstack.copper_layer_mut(ALL_LAYERS).zone_connection =
                        Some(zone_connection_from_int(
                            self.parse_int("zone connection value")?,
                        ));
                    self.need_right()?;
                }

                // thermal_width is the legacy token
                Token::Keyword(K::ThermalWidth) | Token::Keyword(K::ThermalBridgeWidth) => {
                    let v = self.parse_board_units("thermal width")?;
                    pad.padstack.copper_layer_mut(ALL_LAYERS).thermal_spoke_width = Some(v);
                    self.need_right()?;
                }

                Token::Keyword(K::ThermalBridgeAngle) => {
                    thermal_br_angle_override =
                        Some(EdaAngle::from_degrees(self.parse_double("thermal spoke angle")?));
                    self.need_right()?;
                }

                Token::Keyword(K::ThermalGap) => {
                    let v = self.parse_board_units("thermal relief gap value")?;
                    pad.padstack.copper_layer_mut(ALL_LAYERS).thermal_gap = Some(v);
                    self.need_right()?;
                }

                Token::Keyword(K::RoundrectRratio) => {
                    pad.padstack
                        .copper_layer_mut(ALL_LAYERS)
                        .shape
                        .round_rect_radius_ratio = self.parse_double("roundrect radius ratio")?;
                    self.need_right()?;
                }

                Token::Keyword(K::ChamferRatio) => {
                    let ratio = self.parse_double("chamfer ratio")?;
                    let props = pad.padstack.copper_layer_mut(ALL_LAYERS);
                    props.shape.chamfered_rect_ratio = ratio;

                    if ratio > 0.0 {
                        props.shape.shape = PadShape::ChamferedRect;
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Chamfer) => {
                    let mut chamfers = 0;

                    loop {
                        let token = self.next_tok()?;

                        match token {
                            Token::Keyword(K::TopLeft) => chamfers |= RECT_CHAMFER_TOP_LEFT,
                            Token::Keyword(K::TopRight) => chamfers |= RECT_CHAMFER_TOP_RIGHT,
                            Token::Keyword(K::BottomLeft) => chamfers |= RECT_CHAMFER_BOTTOM_LEFT,
                            Token::Keyword(K::BottomRight) => {
                                chamfers |= RECT_CHAMFER_BOTTOM_RIGHT
                            }
                            Token::Right => {
                                pad.padstack
                                    .copper_layer_mut(ALL_LAYERS)
                                    .shape
                                    .chamfered_rect_positions = chamfers;
                                break;
                            }
                            _ => {
                                return Err(self.expecting(
                                    "chamfer_top_left chamfer_top_right chamfer_bottom_left or \
                                     chamfer_bottom_right",
                                ))
                            }
                        }
                    }

                    if chamfers != RECT_NO_CHAMFER {
                        pad.padstack.copper_layer_mut(ALL_LAYERS).shape.shape =
                            PadShape::ChamferedRect;
                    }
                }

                Token::Keyword(K::Property) => loop {
                    let token = self.next_tok()?;

                    match token {
                        Token::Keyword(K::PadPropBga) => pad.property = PadProp::Bga,
                        Token::Keyword(K::PadPropFiducialGlob) => {
                            pad.property = PadProp::FiducialGlbl
                        }
                        Token::Keyword(K::PadPropFiducialLoc) => {
                            pad.property = PadProp::FiducialLocal
                        }
                        Token::Keyword(K::PadPropTestpoint) => pad.property = PadProp::Testpoint,
                        Token::Keyword(K::PadPropCastellated) => {
                            pad.property = PadProp::Castellated
                        }
                        Token::Keyword(K::PadPropHeatsink) => pad.property = PadProp::Heatsink,
                        Token::Keyword(K::PadPropMechanical) => pad.property = PadProp::Mechanical,
                        Token::Keyword(K::PadPropPressfit) => pad.property = PadProp::Pressfit,
                        Token::Keyword(K::None) => pad.property = PadProp::None,
                        Token::Right => break,
                        // Currently: skip unknown property
                        _ => {}
                    }
                },

                Token::Keyword(K::Options) => {
                    self.parse_pad_option(&mut pad)?;
                }

                Token::Keyword(K::Padstack) => {
                    self.parse_padstack(&mut pad)?;
                }

                Token::Keyword(K::Primitives) => loop {
                    let mut token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token == Token::Left {
                        token = self.next_tok()?;
                    }

                    match token {
                        Token::Keyword(K::GrArc)
                        | Token::Keyword(K::GrLine)
                        | Token::Keyword(K::GrCircle)
                        | Token::Keyword(K::GrRect)
                        | Token::Keyword(K::GrPoly)
                        | Token::Keyword(K::GrCurve) => {
                            let start = match token {
                                Token::Keyword(k) => k,
                                _ => unreachable!(),
                            };
                            let primitive = self.parse_pcb_shape(start, None)?;
                            pad.padstack
                                .copper_layer_mut(ALL_LAYERS)
                                .custom_shapes
                                .push(primitive);
                        }

                        Token::Keyword(K::GrBbox) | Token::Keyword(K::GrVector) => {
                            let start = match token {
                                Token::Keyword(k) => k,
                                _ => unreachable!(),
                            };
                            let mut primitive = self.parse_pcb_shape(start, None)?;
                            primitive.shape.proxy_item = true;
                            pad.padstack
                                .copper_layer_mut(ALL_LAYERS)
                                .custom_shapes
                                .push(primitive);
                        }

                        _ => {
                            return Err(self.expecting(
                                "gr_line, gr_arc, gr_circle, gr_curve, gr_rect, gr_bbox or \
                                 gr_poly",
                            ))
                        }
                    }
                },

                Token::Keyword(K::RemoveUnusedLayers) => {
                    let remove = self.parse_maybe_absent_bool(true)?;
                    // PAD::SetRemoveUnconnected
                    pad.padstack.unconnected_layer_mode = if remove {
                        UnconnectedLayerMode::RemoveAll
                    } else {
                        UnconnectedLayerMode::KeepAll
                    };
                }

                Token::Keyword(K::KeepEndLayers) => {
                    let keep = self.parse_maybe_absent_bool(true)?;
                    // PAD::SetKeepTopBottom
                    pad.padstack.unconnected_layer_mode = if keep {
                        UnconnectedLayerMode::RemoveExceptStartAndEnd
                    } else {
                        UnconnectedLayerMode::RemoveAll
                    };
                }

                Token::Keyword(K::Tenting) => {
                    let (front, back) = self.parse_front_back_opt_bool(true)?;
                    pad.padstack.front_mask_props.has_solder_mask = front;
                    pad.padstack.back_mask_props.has_solder_mask = back;
                }

                Token::Keyword(K::ZoneLayerConnections) => {
                    let cu_layers = pad.padstack.layer_set & Lset::all_cu();

                    for layer in cu_layers.iter() {
                        pad.zone_layer_overrides
                            .insert(layer, ZoneLayerOverride::ForceNoZoneConnection);
                    }

                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        let layer = self.look_up_layer();

                        if !layer.is_copper() {
                            return Err(self.expecting("copper layer name"));
                        }

                        pad.zone_layer_overrides
                            .insert(layer, ZoneLayerOverride::ForceFlashed);
                    }
                }

                // "(locked)" from 5.99 development.
                Token::Keyword(K::Locked) => {
                    // Pad locking is now a session preference
                    self.parse_maybe_absent_bool(true)?;
                }

                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    pad.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::FrontPostMachining) => {
                    let mut props = pad.padstack.front_post_machining.clone();
                    self.parse_post_machining(&mut props)?;
                    pad.padstack.front_post_machining = props;
                }

                Token::Keyword(K::BackPostMachining) => {
                    let mut props = pad.padstack.back_post_machining.clone();
                    self.parse_post_machining(&mut props)?;
                    pad.padstack.back_post_machining = props;
                }

                _ => {
                    return Err(self.expecting(
                        "at, locked, drill, layers, net, die_length, roundrect_rratio, \
                         solder_mask_margin, solder_paste_margin, solder_paste_margin_ratio, \
                         uuid, clearance, tstamp, primitives, remove_unused_layers, \
                         keep_end_layers, pinfunction, pintype, zone_connect, thermal_width, \
                         thermal_gap, padstack, teardrops, front_post_machining, or \
                         back_post_machining",
                    ))
                }
            }
        }

        if !found_net {
            // Make sure the default netclass is assigned to pads without a
            // net: SetNetCode( 0, aNoAssert=true ).
            let mut code = pad.connected.net_code;
            self.set_net_code(&mut code, 0, true);
            pad.connected.net_code = code;
        }

        if let Some(angle) = thermal_br_angle_override {
            pad.padstack.copper_layer_mut(ALL_LAYERS).thermal_spoke_angle = Some(angle);
        } else {
            // Custom pad anchor shape isn't known before reading (options.
            let shape = pad.padstack.shape(ALL_LAYERS);
            let anchor = pad.padstack.copper_layer(ALL_LAYERS).shape.anchor_shape;

            let angle = if shape == PadShape::Circle {
                ANGLE_45
            } else if shape == PadShape::Custom && anchor == PadShape::Circle {
                if self.required_version <= 20211014 {
                    ANGLE_90 // 6.0
                } else {
                    ANGLE_45
                }
            } else {
                ANGLE_90
            };

            pad.padstack.copper_layer_mut(ALL_LAYERS).thermal_spoke_angle = Some(angle);
        }

        // Aperture pads can't have a number.
        if pad.is_aperture_pad() || pad.attribute == PadAttrib::Npth {
            pad.number = String::new();
        }

        // Zero-sized pads are likely algorithmically unsafe.
        let size = pad.padstack.size(ALL_LAYERS);
        if size.x <= 0 || size.y <= 0 {
            pad.padstack.copper_layer_mut(ALL_LAYERS).shape.size = Vector2I::new(
                PCB_IU_SCALE.mm_to_iu(0.001),
                PCB_IU_SCALE.mm_to_iu(0.001),
            );
            self.parse_warnings.push(format!(
                "Invalid zero-sized pad pinned to 1µm in\nfile: {}\nline: {}\noffset: {}",
                self.lexer.cur_source(),
                self.lexer.cur_line_number(),
                self.lexer.cur_offset()
            ));
        }

        Ok(pad)
    }

    /// `parsePAD_option( PAD* )`.
    pub(crate) fn parse_pad_option(&mut self, pad: &mut Pad) -> Result<(), Error> {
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
                Token::Keyword(K::Anchor) => {
                    let token = self.next_tok()?;

                    // Only the two basic anchor shapes are managed.
                    match token {
                        Token::Keyword(K::Circle) => {
                            pad.padstack.copper_layer_mut(ALL_LAYERS).shape.anchor_shape =
                                PadShape::Circle;
                        }
                        Token::Keyword(K::Rect) => {
                            pad.padstack.copper_layer_mut(ALL_LAYERS).shape.anchor_shape =
                                PadShape::Rectangle;
                        }
                        _ => return Err(self.expecting("circle or rect")),
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Clearance) => {
                    let token = self.next_tok()?;

                    match token {
                        Token::Keyword(K::Outline) => {
                            pad.padstack.custom_shape_in_zone_mode = CustomShapeZoneMode::Outline;
                        }
                        Token::Keyword(K::Convexhull) => {
                            pad.padstack.custom_shape_in_zone_mode =
                                CustomShapeZoneMode::ConvexHull;
                        }
                        _ => return Err(self.expecting("outline or convexhull")),
                    }

                    self.need_right()?;
                }

                _ => return Err(self.expecting("anchor or clearance")),
            }
        }

        Ok(())
    }

    /// `parsePostMachining( PADSTACK::POST_MACHINING_PROPS& )`.
    pub(crate) fn parse_post_machining(
        &mut self,
        props: &mut PostMachiningProps,
    ) -> Result<(), Error> {
        // The mode token comes first.
        let token = self.next_tok()?;

        match token {
            Token::Keyword(K::Counterbore) => {
                props.mode = Some(PadDrillPostMachiningMode::Counterbore);
            }
            Token::Keyword(K::Countersink) => {
                props.mode = Some(PadDrillPostMachiningMode::Countersink);
            }
            _ => return Err(self.expecting("counterbore or countersink")),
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
                Token::Keyword(K::Size) => {
                    props.size = self.parse_board_units("post machining size")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Depth) => {
                    props.depth = self.parse_board_units("post machining depth")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Angle) => {
                    props.angle = kiround(self.parse_double("post machining angle")? * 10.0);
                    self.need_right()?;
                }
                _ => return Err(self.expecting("size, depth, or angle")),
            }
        }

        Ok(())
    }

    /// `parsePadstack( PAD* )`.
    pub(crate) fn parse_padstack(&mut self, pad: &mut Pad) -> Result<(), Error> {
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
                Token::Keyword(K::Mode) => {
                    let token = self.next_tok()?;

                    match token {
                        Token::Keyword(K::FrontInnerBack) => {
                            pad.padstack.mode = PadstackMode::FrontInnerBack;
                        }
                        Token::Keyword(K::Custom) => {
                            pad.padstack.mode = PadstackMode::Custom;
                        }
                        _ => return Err(self.expecting("front_inner_back or custom")),
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Layer) => {
                    self.next_tok()?;

                    let cur_layer = if self.cur_text() == "Inner" {
                        if pad.padstack.mode != PadstackMode::FrontInnerBack {
                            return Err(self.io_error(format!(
                                "Invalid padstack layer in\nfile: {}\nline: {}\noffset: {}.",
                                self.lexer.cur_source(),
                                self.lexer.cur_line_number(),
                                self.lexer.cur_offset()
                            )));
                        }

                        crate::padstack::INNER_LAYERS
                    } else {
                        self.look_up_layer()
                    };

                    if !cur_layer.is_copper() {
                        return Err(self.io_error(format!(
                            "Invalid padstack layer '{}' in file '{}' at line {}, offset {}.",
                            self.cur_text(),
                            self.lexer.cur_source(),
                            self.lexer.cur_line_number(),
                            self.lexer.cur_offset()
                        )));
                    }

                    // Reset layer properties that are omitted when default.
                    {
                        let props = pad.padstack.copper_layer_mut(cur_layer);
                        props.shape.offset = Vector2I::new(0, 0);
                        props.shape.trapezoid_delta_size = Vector2I::new(0, 0);
                    }

                    self.parse_padstack_layer(pad, cur_layer)?;
                }

                _ => return Err(self.expecting("mode or layer")),
            }
        }

        Ok(())
    }

    /// One `(layer ...)` block of `parsePadstack`.
    fn parse_padstack_layer(&mut self, pad: &mut Pad, cur_layer: PcbLayerId) -> Result<(), Error> {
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
                Token::Keyword(K::Shape) => {
                    let token = self.next_tok()?;

                    let shape = match token {
                        Token::Keyword(K::Circle) => PadShape::Circle,
                        Token::Keyword(K::Rect) => PadShape::Rectangle,
                        Token::Keyword(K::Oval) => PadShape::Oval,
                        Token::Keyword(K::Trapezoid) => PadShape::Trapezoid,
                        Token::Keyword(K::Roundrect) => PadShape::Roundrect,
                        Token::Keyword(K::Custom) => PadShape::Custom,
                        _ => {
                            return Err(self
                                .expecting("circle, rectangle, roundrect, oval, trapezoid or custom"))
                        }
                    };

                    pad.padstack.copper_layer_mut(cur_layer).shape.shape = shape;
                    self.need_right()?;
                }

                Token::Keyword(K::Size) => {
                    let x = self.parse_board_units("width value")?;
                    let y = self.parse_board_units("height value")?;
                    pad.padstack.copper_layer_mut(cur_layer).shape.size = Vector2I::new(x, y);
                    self.need_right()?;
                }

                Token::Keyword(K::Offset) => {
                    let x = self.parse_board_units("drill offset x")?;
                    let y = self.parse_board_units("drill offset y")?;
                    pad.padstack.copper_layer_mut(cur_layer).shape.offset = Vector2I::new(x, y);
                    self.need_right()?;
                }

                Token::Keyword(K::RectDelta) => {
                    let x = self.parse_board_units("rectangle delta width")?;
                    let y = self.parse_board_units("rectangle delta height")?;
                    pad.padstack
                        .copper_layer_mut(cur_layer)
                        .shape
                        .trapezoid_delta_size = Vector2I::new(x, y);
                    self.need_right()?;
                }

                Token::Keyword(K::RoundrectRratio) => {
                    pad.padstack
                        .copper_layer_mut(cur_layer)
                        .shape
                        .round_rect_radius_ratio = self.parse_double("roundrect radius ratio")?;
                    self.need_right()?;
                }

                Token::Keyword(K::ChamferRatio) => {
                    let ratio = self.parse_double("chamfer ratio")?;
                    let props = pad.padstack.copper_layer_mut(cur_layer);
                    props.shape.chamfered_rect_ratio = ratio;

                    if ratio > 0.0 {
                        props.shape.shape = PadShape::ChamferedRect;
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Chamfer) => {
                    let mut chamfers = 0;
                    let mut end_list = false;

                    while !end_list {
                        let token = self.next_tok()?;

                        match token {
                            Token::Keyword(K::TopLeft) => chamfers |= RECT_CHAMFER_TOP_LEFT,
                            Token::Keyword(K::TopRight) => chamfers |= RECT_CHAMFER_TOP_RIGHT,
                            Token::Keyword(K::BottomLeft) => chamfers |= RECT_CHAMFER_BOTTOM_LEFT,
                            Token::Keyword(K::BottomRight) => {
                                chamfers |= RECT_CHAMFER_BOTTOM_RIGHT
                            }
                            Token::Right => {
                                pad.padstack
                                    .copper_layer_mut(cur_layer)
                                    .shape
                                    .chamfered_rect_positions = chamfers;
                                end_list = true;
                            }
                            _ => {
                                return Err(self.expecting(
                                    "chamfer_top_left chamfer_top_right chamfer_bottom_left or \
                                     chamfer_bottom_right",
                                ))
                            }
                        }
                    }

                    if chamfers != RECT_NO_CHAMFER {
                        pad.padstack.copper_layer_mut(cur_layer).shape.shape =
                            PadShape::ChamferedRect;
                    }
                }

                Token::Keyword(K::ThermalBridgeWidth) => {
                    let v = self.parse_board_units("thermal relief spoke width")?;
                    pad.padstack.copper_layer_mut(cur_layer).thermal_spoke_width = Some(v);
                    self.need_right()?;
                }

                Token::Keyword(K::ThermalGap) => {
                    let v = self.parse_board_units("thermal relief gap value")?;
                    pad.padstack.copper_layer_mut(cur_layer).thermal_gap = Some(v);
                    self.need_right()?;
                }

                Token::Keyword(K::ThermalBridgeAngle) => {
                    // PADSTACK::SetThermalSpokeAngle uses ALL_LAYERS.
                    let v = EdaAngle::from_degrees(self.parse_double("thermal spoke angle")?);
                    pad.padstack.copper_layer_mut(ALL_LAYERS).thermal_spoke_angle = Some(v);
                    self.need_right()?;
                }

                Token::Keyword(K::ZoneConnect) => {
                    // magic_enum::enum_cast → None for out-of-range values.
                    let v = self.parse_int("zone connection value")?;
                    pad.padstack.copper_layer_mut(cur_layer).zone_connection = match v {
                        -1 => Some(crate::zones::ZoneConnection::Inherited),
                        0 => Some(crate::zones::ZoneConnection::None),
                        1 => Some(crate::zones::ZoneConnection::Thermal),
                        2 => Some(crate::zones::ZoneConnection::Full),
                        3 => Some(crate::zones::ZoneConnection::ThtThermal),
                        _ => None,
                    };
                    self.need_right()?;
                }

                Token::Keyword(K::Clearance) => {
                    let v = self.parse_board_units("local clearance value")?;
                    pad.padstack.copper_layer_mut(cur_layer).clearance = Some(v);
                    self.need_right()?;
                }

                Token::Keyword(K::Tenting) => {
                    let (front, back) = self.parse_front_back_opt_bool(true)?;
                    pad.padstack.front_mask_props.has_solder_mask = front;
                    pad.padstack.back_mask_props.has_solder_mask = back;
                }

                Token::Keyword(K::Options) => {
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
                            Token::Keyword(K::Anchor) => {
                                let token = self.next_tok()?;

                                match token {
                                    Token::Keyword(K::Circle) => {
                                        pad.padstack
                                            .copper_layer_mut(cur_layer)
                                            .shape
                                            .anchor_shape = PadShape::Circle;
                                    }
                                    Token::Keyword(K::Rect) => {
                                        pad.padstack
                                            .copper_layer_mut(cur_layer)
                                            .shape
                                            .anchor_shape = PadShape::Rectangle;
                                    }
                                    // Pad options are a moving target: skip
                                    // unknown keywords.
                                    _ => {}
                                }

                                self.need_right()?;
                            }

                            Token::Keyword(K::Clearance) => {
                                // m_customShapeInZoneMode is not per-layer yet
                                self.next_tok()?;
                                self.need_right()?;
                            }

                            _ => {
                                // skip unknown keywords
                                loop {
                                    let token = self.next_tok()?;
                                    if token == Token::Right {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }

                Token::Keyword(K::Primitives) => loop {
                    let mut token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token == Token::Left {
                        token = self.next_tok()?;
                    }

                    match token {
                        Token::Keyword(K::GrArc)
                        | Token::Keyword(K::GrLine)
                        | Token::Keyword(K::GrCircle)
                        | Token::Keyword(K::GrRect)
                        | Token::Keyword(K::GrPoly)
                        | Token::Keyword(K::GrCurve) => {
                            let start = match token {
                                Token::Keyword(k) => k,
                                _ => unreachable!(),
                            };
                            let primitive = self.parse_pcb_shape(start, None)?;
                            pad.padstack
                                .copper_layer_mut(cur_layer)
                                .custom_shapes
                                .push(primitive);
                        }

                        Token::Keyword(K::GrBbox) | Token::Keyword(K::GrVector) => {
                            let start = match token {
                                Token::Keyword(k) => k,
                                _ => unreachable!(),
                            };
                            let mut primitive = self.parse_pcb_shape(start, None)?;
                            primitive.shape.proxy_item = true;
                            pad.padstack
                                .copper_layer_mut(cur_layer)
                                .custom_shapes
                                .push(primitive);
                        }

                        _ => {
                            return Err(self.expecting(
                                "gr_line, gr_arc, gr_circle, gr_curve, gr_rect, gr_bbox or \
                                 gr_poly",
                            ))
                        }
                    }
                },

                // Not strict-parsing padstack layers yet.
                _ => continue,
            }
        }

        Ok(())
    }
}
