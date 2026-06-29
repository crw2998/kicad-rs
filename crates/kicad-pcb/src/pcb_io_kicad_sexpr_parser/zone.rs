//! `parseZONE( BOARD_ITEM_CONTAINER* )` and the legacy fill conversions.

use std::collections::BTreeMap;

use kicad_core::base_units::{ARC_HIGH_DEF, PCB_IU_SCALE};
use kicad_math::eda_angle::EdaAngle;
use kicad_math::seg::Seg;
use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::shape_poly_set::CornerStrategy;
use kicad_math::vector2d::Vector2I;
use kicad_math::ShapePolySet;
use kicad_sexpr::ki_exception::Error;
use kicad_sexpr::Token;

use crate::footprint::Footprint;
use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::netinfo::NetinfoItem;
use crate::zone::Zone;
use crate::zone_settings::{
    IslandRemovalMode, PlacementSourceT, TeardropType, ThievingPattern, ZoneBorderDisplayStyle,
    ZoneFillMode, SMOOTHING_CHAMFER, SMOOTHING_FILLET, SMOOTHING_NONE,
};
use crate::zones::ZoneConnection;

use super::{kw, K, PcbIoKicadSexprParser};

impl PcbIoKicadSexprParser<'_> {
    /// `parseZONE( BOARD_ITEM_CONTAINER* aParent )`.
    pub(crate) fn parse_zone(&mut self, _parent_fp: Option<&Footprint>) -> Result<Zone, Error> {
        let mut hatch_style = ZoneBorderDisplayStyle::NoHatch;
        let mut hatch_pitch = Zone::default_hatch_pitch();
        let mut legacy_netname_from_file: Option<String> = None;

        // each filled_polygon is concatenated in here
        let mut pts: BTreeMap<PcbLayerId, ShapePolySet> = BTreeMap::new();
        let mut legacy_segs: BTreeMap<PcbLayerId, Vec<Seg>> = BTreeMap::new();
        let mut added_filled_polygons = false;

        // This hasn't been supported since V6 or so, but we only stopped
        // writing out the token in V10.
        let mut is_stroked_fill =
            self.required_version < crate::board::FILLED_AREAS_THICKNESS_DROPPED_VERSION;

        let mut zone = Zone {
            priority: 0,
            // This is the default for board files:
            island_removal_mode: IslandRemovalMode::Always,
            ..Zone::default()
        };

        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            // legacy locked
            if token == kw(K::Locked) {
                zone.item.is_locked = true;
                token = self.next_tok()?;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Net) => {
                    // ZONE::IsOnCopperLayer at this point
                    let on_copper = zone.is_on_copper_layer();
                    let mut net_code = zone.connected.net_code;
                    self.parse_net(&mut net_code, on_copper)?;
                    zone.connected.net_code = net_code;
                }

                Token::Keyword(K::NetName) => {
                    self.need_symbol_or_number()?;
                    legacy_netname_from_file = Some(self.from_utf8());
                    self.need_right()?;
                }

                // zones that are on only one layer
                Token::Keyword(K::Layer) => {
                    let layer = self.parse_board_item_layer()?;
                    zone_set_layer_set(&mut zone, Lset::from_layers(&[layer]));
                    self.need_right()?;
                }

                // zones that can live on a set of layers
                Token::Keyword(K::Layers) => {
                    let mask = self.parse_board_item_layers_as_mask()?;
                    zone_set_layer_set(&mut zone, mask);
                }

                Token::Keyword(K::Property) => {
                    let mut props = std::mem::take(&mut zone.layer_properties);
                    let result = self.parse_zone_layer_property(&mut props);
                    zone.layer_properties = props;
                    result?;
                }

                Token::Keyword(K::Tstamp) | Token::Keyword(K::Uuid) => {
                    self.next_tok()?;
                    zone.item.uuid = self.cur_str_to_kiid();
                    self.need_right()?;
                }

                Token::Keyword(K::Hatch) => {
                    let token = self.next_tok()?;

                    hatch_style = match token {
                        Token::Keyword(K::None) => ZoneBorderDisplayStyle::NoHatch,
                        Token::Keyword(K::Edge) => ZoneBorderDisplayStyle::DiagonalEdge,
                        Token::Keyword(K::Full) => ZoneBorderDisplayStyle::DiagonalFull,
                        _ => return Err(self.expecting("none, edge, or full")),
                    };

                    hatch_pitch = self.parse_board_units("hatch pitch")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Priority) => {
                    zone.priority = self.parse_int("zone priority")?.max(0) as u32;
                    self.need_right()?;
                }

                Token::Keyword(K::ConnectPads) => loop {
                    let mut token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token == Token::Left {
                        token = self.next_tok()?;
                    }

                    match token {
                        Token::Keyword(K::Yes) => zone.pad_connection = ZoneConnection::Full,
                        Token::Keyword(K::No) => zone.pad_connection = ZoneConnection::None,
                        Token::Keyword(K::ThruHoleOnly) => {
                            zone.pad_connection = ZoneConnection::ThtThermal
                        }
                        Token::Keyword(K::Clearance) => {
                            zone.zone_clearance = self.parse_board_units("zone clearance")?;
                            self.need_right()?;
                        }
                        _ => return Err(self.expecting("yes, no, or clearance")),
                    }
                },

                Token::Keyword(K::MinThickness) => {
                    zone.zone_min_thickness = self.parse_board_units("min_thickness")?;
                    self.need_right()?;
                }

                Token::Keyword(K::FilledAreasThickness) => {
                    // Presence of this token (not just its value) identifies
                    // pre-v6 fills.
                    if !self.parse_bool()? {
                        is_stroked_fill = false;
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Fill) => {
                    self.parse_zone_fill_block(&mut zone)?;
                }

                Token::Keyword(K::Placement) => {
                    zone.is_rule_area = true;

                    loop {
                        let mut token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token == Token::Left {
                            token = self.next_tok()?;
                        }

                        match token {
                            Token::Keyword(K::Sheetname) => {
                                zone.placement_area_source_type = PlacementSourceT::Sheetname;
                                self.need_symbol()?;
                                zone.placement_area_source = self.from_utf8();
                            }
                            Token::Keyword(K::ComponentClass) => {
                                zone.placement_area_source_type = PlacementSourceT::ComponentClass;
                                self.need_symbol()?;
                                zone.placement_area_source = self.from_utf8();
                            }
                            Token::Keyword(K::Group) => {
                                zone.placement_area_source_type = PlacementSourceT::GroupPlacement;
                                self.need_symbol()?;
                                zone.placement_area_source = self.from_utf8();
                            }
                            Token::Keyword(K::Enabled) => {
                                let token = self.next_tok()?;

                                if token == kw(K::Yes) {
                                    zone.placement_area_enabled = true;
                                } else if token == kw(K::No) {
                                    zone.placement_area_enabled = false;
                                } else {
                                    return Err(self.expecting("yes or no"));
                                }
                            }
                            _ => {
                                return Err(self.expecting(
                                    "enabled, sheetname, component_class, or group",
                                ))
                            }
                        }

                        self.need_right()?;
                    }
                }

                Token::Keyword(K::Keepout) => {
                    // "keepout" now means rule area.
                    zone.is_rule_area = true;

                    // These tokens won't appear in older files:
                    zone.do_not_allow_pads = false;
                    zone.do_not_allow_footprints = false;

                    loop {
                        let mut token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token == Token::Left {
                            token = self.next_tok()?;
                        }

                        let parse_allowed = |parser: &mut Self| -> Result<bool, Error> {
                            let token = parser.next_tok()?;
                            match token {
                                Token::Keyword(K::Allowed) => Ok(false),
                                Token::Keyword(K::NotAllowed) => Ok(true),
                                _ => Err(parser.expecting("allowed or not_allowed")),
                            }
                        };

                        match token {
                            Token::Keyword(K::Tracks) => {
                                zone.do_not_allow_tracks = parse_allowed(self)?;
                            }
                            Token::Keyword(K::Vias) => {
                                zone.do_not_allow_vias = parse_allowed(self)?;
                            }
                            Token::Keyword(K::Copperpour) => {
                                zone.do_not_allow_zone_fills = parse_allowed(self)?;
                            }
                            Token::Keyword(K::Pads) => {
                                zone.do_not_allow_pads = parse_allowed(self)?;
                            }
                            Token::Keyword(K::Footprints) => {
                                zone.do_not_allow_footprints = parse_allowed(self)?;
                            }
                            _ => return Err(self.expecting("tracks, vias or copperpour")),
                        }

                        self.need_right()?;
                    }
                }

                Token::Keyword(K::Polygon) => {
                    let mut outline = ShapeLineChain::new();

                    self.need_left()?;
                    let token = self.next_tok()?;

                    if token != kw(K::Pts) {
                        return Err(self.expecting_tok(kw(K::Pts)));
                    }

                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }
                        self.parse_outline_points(&mut outline)?;
                    }

                    self.need_right()?;

                    outline.set_closed(true);

                    if outline.point_count() == 0 {
                        continue;
                    }

                    // The first polygon is the main outline; others are holes.
                    zone_add_polygon(&mut zone, &outline);
                }

                Token::Keyword(K::FilledPolygon) => {
                    // "(filled_polygon (pts" or with (layer ...) / (island)
                    self.need_left()?;
                    let mut token = self.next_tok()?;

                    let filled_layer;

                    if token == kw(K::Layer) {
                        filled_layer = self.parse_board_item_layer()?;
                        self.need_right()?;
                        token = self.next_tok()?;

                        if token != Token::Left {
                            return Err(self.expecting_tok(Token::Left));
                        }

                        token = self.next_tok()?;
                    } else {
                        // for legacy, single-layer zones
                        filled_layer = zone_first_layer(&zone);
                    }

                    let mut island = false;

                    if token == kw(K::Island) {
                        island = self.parse_maybe_absent_bool(true)?;
                        self.need_left()?;
                        token = self.next_tok()?;
                    }

                    if token != kw(K::Pts) {
                        return Err(self.expecting_tok(kw(K::Pts)));
                    }

                    let poly = pts.entry(filled_layer).or_default();

                    let idx = poly.new_outline();
                    let mut chain = std::mem::take(poly.outline_mut(idx));

                    if island {
                        zone.insulated_islands
                            .entry(filled_layer)
                            .or_default()
                            .insert(idx);
                    }

                    loop {
                        let token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }
                        if let Err(e) = self.parse_outline_points(&mut chain) {
                            *pts.get_mut(&filled_layer).unwrap().outline_mut(idx) = chain;
                            return Err(e);
                        }
                    }

                    let poly = pts.get_mut(&filled_layer).unwrap();
                    *poly.outline_mut(idx) = chain;

                    self.need_right()?;

                    added_filled_polygons |= !poly.is_empty();
                }

                Token::Keyword(K::FillSegments) => {
                    // Legacy segment fill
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

                        // Legacy zones only had one layer
                        let filled_layer = zone_first_layer(&zone);

                        let a = self.parse_xy()?;
                        let b = self.parse_xy()?;

                        legacy_segs
                            .entry(filled_layer)
                            .or_default()
                            .push(Seg::new(a, b));

                        self.need_right()?;
                    }
                }

                Token::Keyword(K::Name) => {
                    self.next_tok()?;
                    zone.zone_name = self.from_utf8();
                    self.need_right()?;
                }

                Token::Keyword(K::Attr) => loop {
                    let mut token = self.next_tok()?;
                    if token == Token::Right {
                        break;
                    }

                    if token == Token::Left {
                        token = self.next_tok()?;
                    }

                    match token {
                        Token::Keyword(K::Teardrop) => loop {
                            let mut token = self.next_tok()?;
                            if token == Token::Right {
                                break;
                            }

                            if token == Token::Left {
                                token = self.next_tok()?;
                            }

                            match token {
                                Token::Keyword(K::Type) => {
                                    let token = self.next_tok()?;

                                    if token == kw(K::Padvia) {
                                        zone.teardrop_type = TeardropType::TdViapad;
                                    } else if token == kw(K::TrackEnd) {
                                        zone.teardrop_type = TeardropType::TdTrackend;
                                    } else {
                                        return Err(self.expecting("padvia or track_end"));
                                    }

                                    self.need_right()?;
                                }
                                _ => return Err(self.expecting("type")),
                            }
                        },
                        _ => return Err(self.expecting("teardrop")),
                    }
                },

                Token::Keyword(K::Locked) => {
                    zone.item.is_locked = self.parse_bool()?;
                    self.need_right()?;
                }

                _ => {
                    return Err(self.expecting(
                        "net, layer/layers, tstamp, hatch, priority, connect_pads, \
                         min_thickness, fill, polygon, filled_polygon, fill_segments, attr, \
                         locked, uuid, or name",
                    ))
                }
            }
        }

        if zone.poly.full_point_count() > 2 {
            if !zone.is_on_copper_layer() {
                zone.connected.net_code = crate::netinfo::UNCONNECTED;
            }

            // Set hatch here, after outline corners are read.
            // NOTE(kicad parity): SetBorderDisplayStyle's hatch-line rebuild
            // is display-only and not modeled.
            zone.border_style = hatch_style;
            zone.border_hatch_pitch = hatch_pitch;
        }

        if added_filled_polygons {
            if is_stroked_fill && !zone.is_rule_area {
                if self.show_legacy5_zone_warning {
                    self.parse_warnings.push(
                        "Legacy zone fill strategy is not supported anymore.\n\
                         Zone fills will be converted on best-effort basis."
                            .to_string(),
                    );
                    self.show_legacy5_zone_warning = false;
                }

                if zone.zone_min_thickness > 0 {
                    for polyset in pts.values_mut() {
                        polyset.inflate_with_linked_holes(
                            zone.zone_min_thickness / 2,
                            CornerStrategy::RoundAllCorners,
                            ARC_HIGH_DEF / 2,
                        );
                    }
                }
            }

            for (layer, polyset) in pts {
                zone.filled_polys_list.insert(layer, polyset);
            }

            // NOTE(kicad parity): CalculateFilledArea computes m_area, a
            // display statistic that is not part of the model.
        } else if !legacy_segs.is_empty() {
            // No polygons, just segment fill?
            if self.show_legacy_segment_zone_warning {
                self.parse_warnings.push(
                    "The legacy segment zone fill mode is no longer supported.\n\
                     Zone fills will be converted on a best-effort basis."
                        .to_string(),
                );
                self.show_legacy_segment_zone_warning = false;
            }

            for (layer, segments) in legacy_segs {
                let mut layer_fill = zone
                    .filled_polys_list
                    .get(&layer)
                    .cloned()
                    .unwrap_or_default();

                for seg in segments {
                    let mut seg_polygon = ShapePolySet::new();

                    transform_oval_to_polygon(
                        &mut seg_polygon,
                        seg.a,
                        seg.b,
                        zone.zone_min_thickness,
                        ARC_HIGH_DEF,
                    );

                    layer_fill.boolean_add(&seg_polygon);
                }

                zone.filled_polys_list.insert(layer, layer_fill);
            }
        }

        // Ensure keepout and non-copper zones do not have a net.
        let zone_has_net = zone.is_on_copper_layer() && !zone.is_rule_area;

        if !zone_has_net {
            zone.connected.net_code = crate::netinfo::UNCONNECTED;
        }

        // In legacy files, ensure the zone net name is valid and matches the
        // net code.
        if let Some(legacy_netname) = legacy_netname_from_file {
            if !legacy_netname.is_empty() {
                let current_name = self
                    .board
                    .net_info
                    .net_by_code(zone.connected.net_code)
                    .map(|n| n.net_name.clone())
                    .unwrap_or_default();

                if current_name != legacy_netname {
                    match self.board.net_info.net_by_name(&legacy_netname) {
                        Some(net) => {
                            // An existing net has the same name; use it.
                            zone.connected.net_code = net.net_code;
                        }
                        None => {
                            // Add a new net to keep track of the zone netname.
                            let newnetcode = self.board.net_info.net_count() as i32;
                            let assigned = self
                                .board
                                .net_info
                                .append_net(NetinfoItem::new(legacy_netname, newnetcode));

                            // Store the new code mapping
                            self.push_value_into_map(newnetcode, assigned);

                            // and update the zone netcode
                            zone.connected.net_code = assigned;
                        }
                    }
                }
            }
        }

        if zone.is_teardrop_area() && self.required_version < 20230517 {
            self.board.legacy_teardrops = true;
        }

        // Clear flags used in zone edition:
        zone.need_refill = false;

        Ok(zone)
    }

    /// The `(fill ...)` block of `parseZONE`.
    fn parse_zone_fill_block(&mut self, zone: &mut Zone) -> Result<(), Error> {
        loop {
            let mut token = self.next_tok()?;
            if token == Token::Right {
                break;
            }

            if token == Token::Left {
                token = self.next_tok()?;
            }

            match token {
                Token::Keyword(K::Yes) => zone.is_filled = true,

                Token::Keyword(K::Mode) => {
                    let token = self.next_tok()?;

                    match token {
                        Token::Keyword(K::Hatch) => zone.fill_mode = ZoneFillMode::HatchPattern,
                        Token::Keyword(K::Thieving) => {
                            if self.required_version < 20260513 {
                                return Err(self.expecting(
                                    "segment, hatch or polygon \
                                     (thieving requires file version >= 20260513)",
                                ));
                            }

                            zone.fill_mode = ZoneFillMode::CopperThieving;
                        }
                        // segment is deprecated; both become polygons
                        Token::Keyword(K::Segment) | Token::Keyword(K::Polygon) => {
                            zone.fill_mode = ZoneFillMode::Polygons;
                        }
                        _ => return Err(self.expecting("segment, hatch, polygon or thieving")),
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::HatchThickness) => {
                    zone.hatch_thickness = self.parse_board_units("hatch_thickness")?;
                    self.need_right()?;
                }

                Token::Keyword(K::HatchGap) => {
                    zone.hatch_gap = self.parse_board_units("hatch_gap")?;
                    self.need_right()?;
                }

                Token::Keyword(K::HatchOrientation) => {
                    zone.hatch_orientation =
                        EdaAngle::from_degrees(self.parse_double("hatch_orientation")?);
                    self.need_right()?;
                }

                Token::Keyword(K::HatchSmoothingLevel) => {
                    zone.hatch_smoothing_level =
                        self.parse_double("hatch_smoothing_level")? as i32;
                    self.need_right()?;
                }

                Token::Keyword(K::HatchSmoothingValue) => {
                    zone.hatch_smoothing_value = self.parse_double("hatch_smoothing_value")?;
                    self.need_right()?;
                }

                Token::Keyword(K::HatchBorderAlgorithm) => {
                    let token = self.next_tok()?;

                    match token {
                        Token::Keyword(K::HatchThickness) => zone.hatch_border_algorithm = 1,
                        Token::Keyword(K::MinThickness) => zone.hatch_border_algorithm = 0,
                        _ => return Err(self.expecting("hatch_thickness or min_thickness")),
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::HatchMinHoleArea) => {
                    zone.hatch_hole_min_area = self.parse_double("hatch_min_hole_area")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Thieving) => {
                    if self.required_version < 20260513 {
                        return Err(self.expecting("thieving requires file version >= 20260513"));
                    }

                    let mut thieving = zone.thieving_settings.clone();

                    loop {
                        let mut token = self.next_tok()?;
                        if token == Token::Right {
                            break;
                        }

                        if token == Token::Left {
                            token = self.next_tok()?;
                        }

                        match token {
                            Token::Keyword(K::Type) => {
                                let token = self.next_tok()?;

                                thieving.pattern = match token {
                                    Token::Keyword(K::Dots) => ThievingPattern::Dots,
                                    Token::Keyword(K::Squares) => ThievingPattern::Squares,
                                    Token::Keyword(K::Hatch) => ThievingPattern::Hatch,
                                    _ => return Err(self.expecting("dots, squares or hatch")),
                                };

                                self.need_right()?;
                            }

                            // Reject non-positive geometry inline.
                            Token::Keyword(K::Size) => {
                                let val = self.parse_board_units("size")?;
                                if val > 0 {
                                    thieving.element_size = val;
                                }
                                self.need_right()?;
                            }

                            Token::Keyword(K::Gap) => {
                                let val = self.parse_board_units("gap")?;
                                if val > 0 {
                                    thieving.gap = val;
                                }
                                self.need_right()?;
                            }

                            Token::Keyword(K::Width) => {
                                let val = self.parse_board_units("width")?;
                                if val > 0 {
                                    thieving.line_width = val;
                                }
                                self.need_right()?;
                            }

                            Token::Keyword(K::Stagger) => {
                                thieving.stagger = self.parse_bool()?;
                                self.need_right()?;
                            }

                            Token::Keyword(K::Orientation) => {
                                thieving.orientation =
                                    EdaAngle::from_degrees(self.parse_double("orientation")?);
                                self.need_right()?;
                            }

                            _ => {
                                return Err(self
                                    .expecting("type, size, gap, width, stagger or orientation"))
                            }
                        }
                    }

                    zone.thieving_settings = thieving;
                }

                Token::Keyword(K::ArcSegments) => {
                    self.parse_int("arc segment count")?;
                    self.need_right()?;
                }

                Token::Keyword(K::ThermalGap) => {
                    zone.thermal_relief_gap = self.parse_board_units("thermal_gap")?;
                    self.need_right()?;
                }

                Token::Keyword(K::ThermalBridgeWidth) => {
                    zone.thermal_relief_spoke_width =
                        self.parse_board_units("thermal_bridge_width")?;
                    self.need_right()?;
                }

                Token::Keyword(K::Smoothing) => {
                    match self.next_tok()? {
                        Token::Keyword(K::None) => {
                            zone.corner_smoothing_type = SMOOTHING_NONE;
                        }
                        Token::Keyword(K::Chamfer) => {
                            // smoothing has meaning only for filled zones
                            if !zone.is_rule_area {
                                zone.corner_smoothing_type = SMOOTHING_CHAMFER;
                            }
                        }
                        Token::Keyword(K::Fillet) => {
                            if !zone.is_rule_area {
                                zone.corner_smoothing_type = SMOOTHING_FILLET;
                            }
                        }
                        _ => return Err(self.expecting("none, chamfer, or fillet")),
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::Radius) => {
                    let tmp = self.parse_board_units("corner radius")?;

                    if !zone.is_rule_area {
                        // smoothing has meaning only for filled zones
                        zone.corner_radius = tmp.max(0) as u32;
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::IslandRemovalMode) => {
                    let tmp = self.parse_int("island_removal_mode")?;

                    match tmp {
                        0 => zone.island_removal_mode = IslandRemovalMode::Always,
                        1 => zone.island_removal_mode = IslandRemovalMode::Never,
                        2 => zone.island_removal_mode = IslandRemovalMode::Area,
                        _ => {}
                    }

                    self.need_right()?;
                }

                Token::Keyword(K::IslandAreaMin) => {
                    let area = self.parse_board_units("island_area_min")?;
                    zone.min_island_area = area as i64 * PCB_IU_SCALE.iu_per_mm as i64;
                    self.need_right()?;
                }

                _ => {
                    return Err(self.expecting(
                        "mode, arc_segments, thermal_gap, thermal_bridge_width, \
                         hatch_thickness, hatch_gap, hatch_orientation, \
                         hatch_smoothing_level, hatch_smoothing_value, \
                         hatch_border_algorithm, hatch_min_hole_area, thieving, \
                         smoothing, radius, island_removal_mode, or island_area_min",
                    ))
                }
            }
        }

        Ok(())
    }
}

/// `ZONE::SetLayerSet` minus the fill-cache invalidation (the zone is being
/// freshly parsed). Thieving zones are clamped to a single layer.
pub(crate) fn zone_set_layer_set(zone: &mut Zone, layer_set: Lset) {
    if layer_set.count() == 0 {
        return;
    }

    let effective = if zone.fill_mode == ZoneFillMode::CopperThieving && layer_set.count() > 1 {
        let ui = layer_set.ui_order();
        match ui.first() {
            Some(first) => Lset::from_layers(&[*first]),
            None => layer_set,
        }
    } else {
        layer_set
    };

    if zone.layer_set != effective {
        zone.filled_polys_list.clear();
        zone.insulated_islands.clear();

        let keep: Vec<PcbLayerId> = effective.iter().collect();
        zone.layer_properties.retain(|l, _| keep.contains(l));
    }

    zone.layer_set = effective;
}

/// `ZONE::GetFirstLayer()`.
pub(crate) fn zone_first_layer(zone: &Zone) -> PcbLayerId {
    if zone.layer_set.count() == 0 {
        // UNDEFINED_LAYER; the parser only uses this on legacy single-layer
        // zones, but mirror the C++'s graceful handling.
        return PcbLayerId::Rescue;
    }

    let ui_layers = zone.layer_set.ui_order();

    if let Some(first) = ui_layers.first() {
        return *first;
    }

    zone.layer_set.seq(&[]).first().copied().unwrap_or(PcbLayerId::Rescue)
}

/// `ZONE::AddPolygon( const SHAPE_LINE_CHAIN& )`: first polygon is the main
/// outline, later ones are holes.
fn zone_add_polygon(zone: &mut Zone, outline: &ShapeLineChain) {
    if zone.poly.outline_count() == 0 {
        zone.poly.add_outline(outline);
    } else {
        zone.poly.add_hole(outline, -1);
    }
}

/// `TransformOvalToPolygon( ..., ERROR_OUTSIDE )`
/// (`libs/kimath/src/convert_basic_shapes_to_polygon.cpp:122`).
fn transform_oval_to_polygon(
    buffer: &mut ShapePolySet,
    a: Vector2I,
    b: Vector2I,
    width: i32,
    error: i32,
) {
    use kicad_math::geometry_utils::{
        circle_to_end_segment_delta_radius, get_arc_to_segment_count,
        get_circle_to_poly_correction,
    };

    let mut radius = width / 2;
    let mut num_segs = get_arc_to_segment_count(radius, error, kicad_math::eda_angle::ANGLE_360);
    num_segs = num_segs.max(0);

    // Round up to 8 to make segment approximations align at 45 degrees.
    num_segs = (num_segs + 7) / 8 * 8;

    let delta = kicad_math::eda_angle::ANGLE_360 / num_segs as f64;

    // ERROR_OUTSIDE
    let actual_delta_radius = circle_to_end_segment_delta_radius(radius, num_segs);
    radius += get_circle_to_poly_correction(actual_delta_radius);

    let (startp, endp) = if (b - a).x < 0 {
        (b, a - b)
    } else {
        (a, b - a)
    };

    let delta_angle = EdaAngle::from_vector(endp);
    let seg_len = ((endp.x as f64).hypot(endp.y as f64)) as i32;

    let mut polyshape = ShapePolySet::new();
    polyshape.new_outline();

    // right rounded end
    polyshape.append(Vector2I::new(seg_len, radius));

    let mut angle = delta / 2.0;
    while angle < kicad_math::eda_angle::ANGLE_180 {
        let mut corner = Vector2I::new(0, radius);
        kicad_math::trigo::rotate_point(&mut corner, angle);
        corner.x += seg_len;
        polyshape.append(corner);
        angle += delta;
    }

    polyshape.append(Vector2I::new(seg_len, -radius));

    // left rounded end
    polyshape.append(Vector2I::new(0, -radius));

    let mut angle = delta / 2.0;
    while angle < kicad_math::eda_angle::ANGLE_180 {
        let mut corner = Vector2I::new(0, -radius);
        kicad_math::trigo::rotate_point(&mut corner, angle);
        polyshape.append(corner);
        angle += delta;
    }

    polyshape.append(Vector2I::new(0, radius));

    // Trim with the bbox (slightly wider than the segment).
    let mut bbox = ShapePolySet::new();
    bbox.new_outline();
    let halfwidth = width / 2;
    bbox.append(Vector2I::new(-radius - 2, halfwidth));
    bbox.append(Vector2I::new(-radius - 2, -halfwidth));
    bbox.append(Vector2I::new(radius + seg_len + 2, -halfwidth));
    bbox.append(Vector2I::new(radius + seg_len + 2, halfwidth));

    polyshape.boolean_intersection(&bbox);

    // Rotate and move the polygon to its final location.
    polyshape.rotate(-delta_angle, Vector2I::new(0, 0));
    polyshape.move_by(startp);

    buffer.append_set(&polyshape);
}
