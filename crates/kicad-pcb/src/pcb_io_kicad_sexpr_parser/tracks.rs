//! `parseARC`, `parsePCB_TRACK`, `parsePCB_VIA` (+ `parseViastack`),
//! `parseGROUP` and `parseGENERATOR`.

use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::Token;

use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::padstack::{PadstackMode, UnconnectedLayerMode};
use crate::pcb_generator::GeneratorPropValue;
use crate::pcb_track::{PcbArc, PcbTrack, PcbVia, ViaType, ZoneLayerOverride};

use super::{kw, GroupInfo, GroupParent, K, PcbIoKicadSexprParser};

impl PcbIoKicadSexprParser<'_> {
    /// `parseARC()`. Returns `None` when the arc ends up on a non-copper
    /// layer (hand-edited boards) — the C++ silently drops it.
    pub(crate) fn parse_arc(&mut self) -> Result<Option<PcbArc>, Error> {
        let mut arc = PcbArc::default();

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            // Legacy locked
            if token == kw(K::Locked) {
                arc.track.item.is_locked = true;
                token = self.next_tok()?;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::Start) => {
                    let x = self.parse_board_units("start x")?;
                    let y = self.parse_board_units("start y")?;
                    arc.track.start = Vector2I::new(x, y);
                    self.need_right()?;
                }
                Token::Keyword(K::Mid) => {
                    let x = self.parse_board_units("mid x")?;
                    let y = self.parse_board_units("mid y")?;
                    arc.mid = Vector2I::new(x, y);
                    self.need_right()?;
                }
                Token::Keyword(K::End) => {
                    let x = self.parse_board_units("end x")?;
                    let y = self.parse_board_units("end y")?;
                    arc.track.end = Vector2I::new(x, y);
                    self.need_right()?;
                }
                Token::Keyword(K::Width) => {
                    arc.track.width = self.parse_board_units("width")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Layer) => {
                    arc.track.item.layer = self.parse_board_item_layer()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Layers) => {
                    let mask = self.parse_layers_for_cu_item_with_soldermask()?;
                    set_track_layer_set(&mut arc.track, mask);
                }
                Token::Keyword(K::SolderMaskMargin) => {
                    arc.track.solder_mask_margin =
                        Some(self.parse_board_units("local solder mask margin value")?);
                    self.need_right()?;
                }
                Token::Keyword(K::Net) => {
                    let on_copper = arc.track.item.layer.is_copper();
                    let mut net_code = arc.track.connected.net_code;
                    self.parse_net(&mut net_code, on_copper)?;
                    arc.track.connected.net_code = net_code;
                }
                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    arc.track.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }
                // Parsed but no longer written.
                Token::Keyword(K::Status) => {
                    self.parse_hex()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    arc.track.item.is_locked = self.parse_maybe_absent_bool(true)?;
                }
                _ => {
                    return Err(self.expecting(
                        "start, mid, end, width, layer, solder_mask_margin, net, tstamp, uuid or \
                         status",
                    ))
                }
            }
        }

        if !arc.track.item.layer.is_copper() {
            // No point in asserting; these usually come from hand-edited boards.
            return Ok(None);
        }

        Ok(Some(arc))
    }

    /// `parsePCB_TRACK()`.
    pub(crate) fn parse_pcb_track(&mut self) -> Result<Option<PcbTrack>, Error> {
        let mut track = PcbTrack::default();

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            // Legacy locked flag
            if token == kw(K::Locked) {
                track.item.is_locked = true;
                token = self.next_tok()?;
            }

            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                Token::Keyword(K::Start) => {
                    let x = self.parse_board_units("start x")?;
                    let y = self.parse_board_units("start y")?;
                    track.start = Vector2I::new(x, y);
                    self.need_right()?;
                }
                Token::Keyword(K::End) => {
                    let x = self.parse_board_units("end x")?;
                    let y = self.parse_board_units("end y")?;
                    track.end = Vector2I::new(x, y);
                    self.need_right()?;
                }
                Token::Keyword(K::Width) => {
                    track.width = self.parse_board_units("width")?;
                    self.need_right()?;
                }
                Token::Keyword(K::Layer) => {
                    track.item.layer = self.parse_board_item_layer()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Layers) => {
                    let mask = self.parse_layers_for_cu_item_with_soldermask()?;
                    set_track_layer_set(&mut track, mask);
                }
                Token::Keyword(K::SolderMaskMargin) => {
                    track.solder_mask_margin =
                        Some(self.parse_board_units("local solder mask margin value")?);
                    self.need_right()?;
                }
                Token::Keyword(K::Net) => {
                    let on_copper = track.item.layer.is_copper();
                    let mut net_code = track.connected.net_code;
                    self.parse_net(&mut net_code, on_copper)?;
                    track.connected.net_code = net_code;
                }
                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    track.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }
                Token::Keyword(K::Status) => {
                    self.parse_hex()?;
                    self.need_right()?;
                }
                Token::Keyword(K::Locked) => {
                    track.item.is_locked = self.parse_maybe_absent_bool(true)?;
                }
                _ => {
                    return Err(self.expecting(
                        "start, end, width, layer, solder_mask_margin, net, tstamp, uuid or \
                         locked",
                    ))
                }
            }
        }

        if !track.item.layer.is_copper() {
            return Ok(None);
        }

        Ok(Some(track))
    }

    /// `parsePCB_VIA()`.
    pub(crate) fn parse_pcb_via(&mut self) -> Result<PcbVia, Error> {
        let mut via = PcbVia::default();

        // File format default is no-token == no-feature.
        via.padstack.unconnected_layer_mode = UnconnectedLayerMode::KeepAll;

        // Versions before 10.0 had no protection features other than tenting,
        // so they must be interpreted as OFF in legacy boards.
        if self.required_version < 20250228 {
            via.padstack.front_mask_props.has_covering = Some(false);
            via.padstack.back_mask_props.has_covering = Some(false);
            via.padstack.front_mask_props.has_plugging = Some(false);
            via.padstack.back_mask_props.has_plugging = Some(false);
            via.padstack.drill.is_filled = Some(false);
            via.padstack.drill.is_capped = Some(false);
        }

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            // Legacy locked
            if token == kw(K::Locked) {
                via.track.item.is_locked = true;
                token = self.next_tok()?;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Blind) => via.via_type = ViaType::Blind,
                Token::Keyword(K::Buried) => via.via_type = ViaType::Buried,
                Token::Keyword(K::Micro) => via.via_type = ViaType::Microvia,

                Token::Keyword(K::At) => {
                    let x = self.parse_board_units("start x")?;
                    let y = self.parse_board_units("start y")?;
                    via.track.start = Vector2I::new(x, y);
                    via.track.end = Vector2I::new(x, y);
                    self.need_right()?;
                }

                Token::Keyword(K::Size) => {
                    let width = self.parse_board_units("via width")?;
                    via.padstack
                        .copper_layer_mut(crate::padstack::ALL_LAYERS)
                        .shape
                        .size = Vector2I::new(width, width);
                    self.need_right()?;
                }

                Token::Keyword(K::Drill) => {
                    let drill = self.parse_board_units("drill diameter")?;
                    via.padstack.drill.size = Vector2I::new(drill, drill);
                    self.need_right()?;
                }

                Token::Keyword(K::Layers) => {
                    self.next_tok()?;
                    let layer1 = self.look_up_layer();
                    self.next_tok()?;
                    let layer2 = self.look_up_layer();
                    via.padstack.drill.start = Some(layer1);
                    via.padstack.drill.end = Some(layer2);

                    // NOTE(kicad parity): the C++ checks for UNDEFINED_LAYER
                    // here, but lookUpLayer never returns it (unknown names
                    // map to Rescue), so the Expecting branch is dead code.

                    self.need_right()?;
                }

                Token::Keyword(K::Net) => {
                    // vias are always copper
                    let mut net_code = via.track.connected.net_code;
                    self.parse_net(&mut net_code, true)?;
                    via.track.connected.net_code = net_code;
                }

                Token::Keyword(K::RemoveUnusedLayers) => {
                    if self.parse_maybe_absent_bool(true)? {
                        via.padstack.unconnected_layer_mode = UnconnectedLayerMode::RemoveAll;
                    }
                }

                Token::Keyword(K::KeepEndLayers) => {
                    if self.parse_maybe_absent_bool(true)? {
                        via.padstack.unconnected_layer_mode =
                            UnconnectedLayerMode::RemoveExceptStartAndEnd;
                    }
                }

                Token::Keyword(K::StartEndOnly) => {
                    if self.parse_maybe_absent_bool(true)? {
                        via.padstack.unconnected_layer_mode = UnconnectedLayerMode::StartEndOnly;
                    }
                }

                Token::Keyword(K::ZoneLayerConnections) => {
                    // Ensure only copper layers are in the override array.
                    let copper_count = self.board.copper_layer_count();
                    let cu_layers = via_copper_layer_set(&via, copper_count) & Lset::all_cu();

                    for layer in cu_layers.iter() {
                        via.zone_layer_overrides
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

                        via.zone_layer_overrides
                            .insert(layer, ZoneLayerOverride::ForceFlashed);
                    }
                }

                Token::Keyword(K::Padstack) => {
                    self.parse_viastack(&mut via)?;
                }

                Token::Keyword(K::Teardrops) => {
                    let mut params = via.track.connected.teardrop_params.clone();
                    self.parse_teardrop_parameters(&mut params)?;
                    via.track.connected.teardrop_params = params;
                }

                Token::Keyword(K::Tenting) => {
                    let (front, back) = self.parse_front_back_opt_bool(true)?;
                    via.padstack.front_mask_props.has_solder_mask = front;
                    via.padstack.back_mask_props.has_solder_mask = back;
                }

                Token::Keyword(K::Covering) => {
                    let (front, back) = self.parse_front_back_opt_bool(false)?;
                    via.padstack.front_mask_props.has_covering = front;
                    via.padstack.back_mask_props.has_covering = back;
                }

                Token::Keyword(K::Plugging) => {
                    let (front, back) = self.parse_front_back_opt_bool(false)?;
                    via.padstack.front_mask_props.has_plugging = front;
                    via.padstack.back_mask_props.has_plugging = back;
                }

                Token::Keyword(K::Filling) => {
                    via.padstack.drill.is_filled = self.parse_opt_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Capping) => {
                    via.padstack.drill.is_capped = self.parse_opt_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    via.track.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::Status) => {
                    self.parse_hex()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Locked) => {
                    via.track.item.is_locked = self.parse_maybe_absent_bool(true)?;
                }

                Token::Keyword(K::Free) => {
                    via.is_free = self.parse_maybe_absent_bool(true)?;
                }

                Token::Keyword(K::Backdrill) => {
                    self.parse_secondary_drill(false, &mut via.padstack)?;
                }

                Token::Keyword(K::TertiaryDrill) => {
                    self.parse_secondary_drill(true, &mut via.padstack)?;
                }

                Token::Keyword(K::FrontPostMachining) => {
                    let mut props = via.padstack.front_post_machining.clone();
                    self.parse_post_machining(&mut props)?;
                    via.padstack.front_post_machining = props;
                }

                Token::Keyword(K::BackPostMachining) => {
                    let mut props = via.padstack.back_post_machining.clone();
                    self.parse_post_machining(&mut props)?;
                    via.padstack.back_post_machining = props;
                }

                _ => {
                    return Err(self.expecting(
                        "blind, micro, at, size, drill, layers, net, free, tstamp, uuid, status, \
                         teardrops, backdrill, tertiary_drill, front_post_machining, or \
                         back_post_machining",
                    ))
                }
            }
        }

        Ok(via)
    }

    /// The shared `(backdrill ...)` / `(tertiary_drill ...)` block of pads
    /// and vias.
    pub(crate) fn parse_secondary_drill(
        &mut self,
        tertiary: bool,
        padstack: &mut crate::padstack::Padstack,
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
                Token::Keyword(K::Size) => {
                    let expected = if tertiary {
                        "tertiary drill size"
                    } else {
                        "backdrill size"
                    };
                    let size = self.parse_board_units(expected)?;
                    let drill = if tertiary {
                        &mut padstack.tertiary_drill
                    } else {
                        &mut padstack.secondary_drill
                    };
                    drill.size = Vector2I::new(size, size);
                    self.need_right()?;
                }
                Token::Keyword(K::Layers) => {
                    self.next_tok()?;
                    let start = self.look_up_layer();
                    self.next_tok()?;
                    let end = self.look_up_layer();
                    let drill = if tertiary {
                        &mut padstack.tertiary_drill
                    } else {
                        &mut padstack.secondary_drill
                    };
                    drill.start = Some(start);
                    drill.end = Some(end);
                    self.need_right()?;
                }
                _ => return Err(self.expecting("size or layers")),
            }
        }

        Ok(())
    }

    /// `parseViastack( PCB_VIA* )`.
    pub(crate) fn parse_viastack(&mut self, via: &mut PcbVia) -> Result<(), Error> {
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
                            via.padstack.mode = PadstackMode::FrontInnerBack
                        }
                        Token::Keyword(K::Custom) => via.padstack.mode = PadstackMode::Custom,
                        _ => return Err(self.expecting("front_inner_back or custom")),
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Layer) => {
                    self.next_tok()?;

                    let cur_layer = if self.cur_text() == "Inner" {
                        if via.padstack.mode != PadstackMode::FrontInnerBack {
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
                                let diameter = self.parse_board_units("via width")?;
                                via.padstack.copper_layer_mut(cur_layer).shape.size =
                                    Vector2I::new(diameter, diameter);
                                self.need_right()?;
                            }
                            _ => return Err(self.expecting("size")),
                        }
                    }
                }

                _ => return Err(self.expecting("mode or layer")),
            }
        }

        Ok(())
    }

    /// `parseGROUP_members( GROUP_INFO& )`.
    pub(crate) fn parse_group_members(&mut self, info: &mut GroupInfo) -> Result<(), Error> {
        loop {
            let token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            // The Uuid of the item in the group.
            info.member_uuids
                .push(kicad_core::kiid::Kiid::from_string(self.cur_text()));
        }

        Ok(())
    }

    /// `parseGROUP( BOARD_ITEM* aParent )`.
    pub(crate) fn parse_group(&mut self, parent: GroupParent) -> Result<(), Error> {
        let mut info = GroupInfo {
            parent,
            ..GroupInfo::default()
        };

        let mut token;

        loop {
            token = self.next_tok()?;
            if token == Token::Left {
                break;
            }

            if token == Token::String {
                info.name = self.from_utf8();
            } else if token == kw(K::Locked) {
                info.locked = true;
            } else {
                return Err(self.expecting("group name or locked"));
            }
        }

        while token != Token::Right {
            if token != Token::Left {
                return Err(self.expecting_tok(Token::Left));
            }

            token = self.next_tok()?;

            match token {
                // From formats [20200811, 20231215), 'id' was used.
                Token::Keyword(K::Id) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    info.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::LibId) => {
                    let token = self.next_tok()?;

                    if !token.is_symbol() && !token.is_number() {
                        return Err(self.expecting("symbol|number"));
                    }

                    // '/' is no longer an illegal LIB_ID character.
                    let name = self.from_utf8().replace("{slash}", "/");

                    match kicad_eda::lib_id::LibId::parse(&name) {
                        Ok(lib_id) => info.lib_id = lib_id,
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

                Token::Keyword(K::Locked) => {
                    info.locked = self.parse_bool()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Members) => {
                    self.parse_group_members(&mut info)?;
                }

                _ => return Err(self.expecting("uuid, locked, lib_id, or members")),
            }

            token = self.next_tok()?;
        }

        self.group_infos.push(info);
        Ok(())
    }

    /// `parseGENERATOR( BOARD_ITEM* aParent )` — board-level only.
    pub(crate) fn parse_generator(&mut self) -> Result<(), Error> {
        let mut gen_info = super::GeneratorInfo {
            layer: PcbLayerId::FCu,
            ..super::GeneratorInfo::default()
        };
        gen_info.group.parent = GroupParent::Board;

        self.need_left()?;
        let token = self.next_tok()?;

        // For formats [20231007, 20231215), 'id' was used instead of 'uuid'.
        if token != kw(K::Uuid) && token != kw(K::Id) {
            return Err(self.expecting_tok(kw(K::Uuid)));
        }

        self.next_tok()?;
        gen_info.group.uuid = self.cur_str_to_kiid();
        self.need_right()?;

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
                Token::Keyword(K::Type) => {
                    self.need_symbol()?;
                    gen_info.gen_type = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::Name) => {
                    self.need_symbol()?;
                    gen_info.group.name = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::Locked) => {
                    let token = self.next_tok()?;
                    gen_info.group.locked = token == kw(K::Yes);
                    self.need_right()?;
                }

                Token::Keyword(K::Layer) => {
                    gen_info.layer = self.parse_board_item_layer()?;
                    self.need_right()?;
                }

                Token::Keyword(K::Members) => {
                    self.parse_group_members(&mut gen_info.group)?;
                }

                _ => {
                    let p_name = self.from_utf8();
                    let tok1 = self.next_tok()?;

                    match tok1 {
                        Token::Keyword(K::Yes) => {
                            gen_info
                                .properties
                                .push((p_name, GeneratorPropValue::Bool(true)));
                            self.need_right()?;
                        }

                        Token::Keyword(K::No) => {
                            gen_info
                                .properties
                                .push((p_name, GeneratorPropValue::Bool(false)));
                            self.need_right()?;
                        }

                        Token::Number => {
                            let p_value = self.parse_double_cur()?;
                            gen_info
                                .properties
                                .push((p_name, GeneratorPropValue::Number(p_value)));
                            self.need_right()?;
                        }

                        Token::String => {
                            let p_value = self.from_utf8();
                            gen_info
                                .properties
                                .push((p_name, GeneratorPropValue::String(p_value)));
                            self.need_right()?;
                        }

                        Token::Left => {
                            self.need_symbol()?;

                            match self.lexer.cur_tok() {
                                Token::Keyword(K::Xy) => {
                                    let x = self.parse_board_units("X coordinate")?;
                                    let y = self.parse_board_units("Y coordinate")?;
                                    gen_info.properties.push((
                                        p_name,
                                        GeneratorPropValue::Point(Vector2I::new(x, y)),
                                    ));
                                    self.need_right()?;
                                    self.need_right()?;
                                }

                                Token::Keyword(K::Pts) => {
                                    let mut chain = ShapeLineChain::new();

                                    loop {
                                        let token = self.next_tok()?;
                                        if token == Token::Right {
                                            break;
                                        }
                                        self.parse_outline_points(&mut chain)?;
                                    }

                                    self.need_right()?;
                                    gen_info
                                        .properties
                                        .push((p_name, GeneratorPropValue::Chain(chain)));
                                }

                                _ => return Err(self.expecting("xy or pts")),
                            }
                        }

                        _ => return Err(self.expecting("a number, symbol, string or (")),
                    }
                }
            }
        }

        // Previous versions had bugs which could save ghost tuning patterns.
        if gen_info.gen_type == "tuning_pattern" && gen_info.group.member_uuids.is_empty() {
            return Ok(());
        }

        self.generator_infos.push(gen_info);
        Ok(())
    }
}

/// `PCB_TRACK::SetLayerSet` (`pcb_track.cpp:1539`).
pub(crate) fn set_track_layer_set(track: &mut PcbTrack, mask: Lset) {
    for layer in mask.iter() {
        if layer.is_copper() {
            track.item.layer = layer;
        } else if layer == PcbLayerId::FMask || layer == PcbLayerId::BMask {
            track.has_solder_mask = true;
        }
    }
}

/// `PCB_VIA::GetLayerSet()` (`pcb_track.cpp:1568`) restricted to copper —
/// needed for the zone_layer_connections default. `copper_count` is the
/// board copper layer count.
pub(crate) fn via_copper_layer_set(via: &PcbVia, copper_count: i32) -> Lset {
    let mut layermask = Lset::new();

    let (Some(start), Some(end)) = via.layer_pair() else {
        return layermask;
    };

    if via.via_type == ViaType::Through {
        return Lset::all_cu_mask(copper_count);
    }

    // LAYER_RANGE( start, end, count ): copper stack order F_Cu..B_Cu.
    let stack = crate::layer_ids::copper_layer_range(copper_count);
    let pos = |l: PcbLayerId| stack.iter().position(|&x| x == l);

    let (Some(mut a), Some(mut b)) = (pos(start), pos(end)) else {
        return layermask;
    };

    if a > b {
        std::mem::swap(&mut a, &mut b);
    }

    let mut cnt = copper_count;
    for &layer in &stack[a..=b] {
        layermask.set(layer);
        cnt -= 1;
        if cnt <= 0 {
            break;
        }
    }

    layermask
}
