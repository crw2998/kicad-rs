//! `PADSTACK` (`pcbnew/padstack.h`, `pcbnew/padstack.cpp`) — the
//! per-layer geometry model shared by pads and vias (KiCad 9+).
//!
//! Ported: enums, the per-layer property structs, constructor defaults, and
//! the layer-resolution helpers file IO depends on (`CopperLayer`,
//! `ForEachUniqueLayer`/`UniqueLayers`, `EffectiveLayerFor`, tenting /
//! covering / plugging / capping / filling accessors, backdrill mode).
//! Deferred: protobuf (de)serialization, `Similarity`, IPC-7351 naming,
//! `FlipLayers` (needs BOARD context for inner-layer counts).

use std::collections::BTreeMap;

use kicad_math::eda_angle::{EdaAngle, ANGLE_0, ANGLE_45, ANGLE_90};
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::pcb_shape::PcbShape;
use crate::zones::ZoneConnection;

/// `PAD_SHAPE` (`padstack.h:51`). Do not reorder: the legacy plugin depends
/// on the integer values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum PadShape {
    Circle = 0,
    Rectangle = 1,
    Oval = 2,
    Trapezoid = 3,
    Roundrect = 4,
    /// Rectangle with a chamfered corner (and rounded other corners).
    ChamferedRect = 5,
    /// A shape defined by the user from basic shapes.
    Custom = 6,
}

/// `PAD_DRILL_SHAPE` (`padstack.h:68`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PadDrillShape {
    #[default]
    Undefined,
    Circle,
    Oblong,
}

/// `PAD_DRILL_POST_MACHINING_MODE` (`padstack.h:75`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PadDrillPostMachiningMode {
    #[default]
    Unknown,
    NotPostMachined,
    Counterbore,
    Countersink,
}

/// `BACKDRILL_MODE` (`padstack.h:83`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BackdrillMode {
    #[default]
    NoBackdrill,
    BackdrillBottom,
    BackdrillTop,
    BackdrillBoth,
}

/// `PAD_ATTRIB` (`padstack.h:96`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PadAttrib {
    /// Plated through hole pad.
    #[default]
    Pth,
    /// SMD pad, appears on the solder paste layer.
    Smd,
    /// Like SMD, does not appear on the solder paste layer.
    Conn,
    /// Like PTH but not plated; mechanical use only.
    Npth,
}

/// `PAD_PROP` (`padstack.h:113`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PadProp {
    #[default]
    None,
    Bga,
    FiducialGlbl,
    FiducialLocal,
    Testpoint,
    Heatsink,
    Castellated,
    Mechanical,
    Pressfit,
}

/// `UNCONNECTED_LAYER_MODE` (`padstack.h:127`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum UnconnectedLayerMode {
    #[default]
    KeepAll,
    StartEndOnly,
    RemoveAll,
    RemoveExceptStartAndEnd,
}

/// `CUSTOM_SHAPE_ZONE_MODE` (`padstack.h:136`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CustomShapeZoneMode {
    #[default]
    Outline,
    ConvexHull,
}

/// `PADSTACK::TYPE` (`padstack.h:161`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PadstackType {
    /// Padstack for a footprint pad.
    #[default]
    Normal,
    /// Padstack for a via.
    Via,
    /// A mounting hole.
    Mounting,
}

/// `PADSTACK::MODE` (`padstack.h:169`) — copper geometry variation mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PadstackMode {
    /// Shape is the same on all layers.
    #[default]
    Normal,
    /// Up to three shapes (F_Cu, inner layers, B_Cu).
    FrontInnerBack,
    /// Shapes can be defined on arbitrary layers.
    Custom,
}

/// `PADSTACK::ALL_LAYERS` (`padstack.h:177`) — the layer key used to store
/// properties that do not vary between layers.
pub const ALL_LAYERS: PcbLayerId = PcbLayerId::FCu;

/// `PADSTACK::INNER_LAYERS` (`padstack.h:180`).
pub const INNER_LAYERS: PcbLayerId = PcbLayerId::In1Cu;

/// `PADSTACK::SHAPE_PROPS` (`padstack.h:184`).
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeProps {
    /// `shape`.
    pub shape: PadShape,
    /// `anchor_shape` — shape of the anchor when `shape == Custom`.
    pub anchor_shape: PadShape,
    /// `size` — size of the shape (or of the anchor pad for custom pads).
    pub size: Vector2I,
    /// `offset` — offset of the shape center from the pad center.
    pub offset: Vector2I,
    /// `round_rect_radius_ratio`.
    pub round_rect_radius_ratio: f64,
    /// `chamfered_rect_ratio` — ratio of smallest of X,Y size.
    pub chamfered_rect_ratio: f64,
    /// `chamfered_rect_positions` (`RECT_CHAMFER_POSITIONS` bitfield).
    pub chamfered_rect_positions: i32,
    /// `trapezoid_delta_size`.
    pub trapezoid_delta_size: Vector2I,
}

impl Default for ShapeProps {
    /// `PADSTACK::SHAPE_PROPS::SHAPE_PROPS` (`padstack.cpp`): CIRCLE shape,
    /// RECTANGLE anchor, zero everything else.
    fn default() -> Self {
        ShapeProps {
            shape: PadShape::Circle,
            anchor_shape: PadShape::Rectangle,
            size: Vector2I::new(0, 0),
            offset: Vector2I::new(0, 0),
            round_rect_radius_ratio: 0.0,
            chamfered_rect_ratio: 0.0,
            chamfered_rect_positions: 0,
            trapezoid_delta_size: Vector2I::new(0, 0),
        }
    }
}

/// `PADSTACK::COPPER_LAYER_PROPS` (`padstack.h:226`) — LEVEL-1 overrides.
#[derive(Debug, Clone, Default)]
pub struct CopperLayerProps {
    pub shape: ShapeProps,
    pub zone_connection: Option<ZoneConnection>,
    pub thermal_spoke_width: Option<i32>,
    pub thermal_spoke_angle: Option<EdaAngle>,
    pub thermal_gap: Option<i32>,
    pub clearance: Option<i32>,
    /// `custom_shapes` — primitives for custom pad shapes, in local
    /// coordinates relative to the pad position at orientation 0.
    pub custom_shapes: Vec<PcbShape>,
}

/// `PADSTACK::MASK_LAYER_PROPS` (`padstack.h:249`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MaskLayerProps {
    pub solder_mask_margin: Option<i32>,
    pub solder_paste_margin: Option<i32>,
    pub solder_paste_margin_ratio: Option<f64>,
    /// True if this outer layer has mask (is not tented).
    pub has_solder_mask: Option<bool>,
    /// True if this outer layer has solder paste.
    pub has_solder_paste: Option<bool>,
    /// True if the pad on this side should have covering.
    pub has_covering: Option<bool>,
    /// True if the drill hole should be plugged on this side.
    pub has_plugging: Option<bool>,
}

/// `PADSTACK::DRILL_PROPS` (`padstack.h:265`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillProps {
    /// Drill diameter (x == y) or slot dimensions (x != y).
    pub size: Vector2I,
    pub shape: PadDrillShape,
    pub start: Option<PcbLayerId>,
    pub end: Option<PcbLayerId>,
    /// True if the drill hole should be filled completely.
    pub is_filled: Option<bool>,
    /// True if the drill hole should be capped.
    pub is_capped: Option<bool>,
}

impl Default for DrillProps {
    /// In-class initializers (`padstack.h:267-273`): UNDEFINED shape and
    /// UNDEFINED_LAYER start/end (modelled as `None`).
    fn default() -> Self {
        DrillProps {
            size: Vector2I::new(0, 0),
            shape: PadDrillShape::Undefined,
            start: None,
            end: None,
            is_filled: None,
            is_capped: None,
        }
    }
}

/// `PADSTACK::POST_MACHINING_PROPS` (`padstack.h:279`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PostMachiningProps {
    pub mode: Option<PadDrillPostMachiningMode>,
    pub size: i32,
    pub depth: i32,
    pub angle: i32,
}

/// `PADSTACK` (`padstack.h:156`).
#[derive(Debug, Clone)]
pub struct Padstack {
    /// `m_mode`.
    pub mode: PadstackMode,
    /// `m_layerSet` — the board layers this padstack is active on.
    pub layer_set: Lset,
    /// `m_customName` — override for the IPC-7351 name.
    pub custom_name: Option<String>,
    /// `m_orientation`.
    pub orientation: EdaAngle,
    /// `m_copperProps` keyed by layer (`ALL_LAYERS` for invariant stacks).
    pub copper_props: BTreeMap<PcbLayerId, CopperLayerProps>,
    /// `m_frontMaskProps`.
    pub front_mask_props: MaskLayerProps,
    /// `m_backMaskProps`.
    pub back_mask_props: MaskLayerProps,
    /// `m_unconnectedLayerMode`.
    pub unconnected_layer_mode: UnconnectedLayerMode,
    /// `m_customShapeInZoneMode`.
    pub custom_shape_in_zone_mode: CustomShapeZoneMode,
    /// `m_drill` — primary drill (defines start/end layers).
    pub drill: DrillProps,
    /// `m_secondaryDrill` — back-drilling from the bottom side.
    pub secondary_drill: DrillProps,
    /// `m_tertiaryDrill` — back-drilling from the top side.
    pub tertiary_drill: DrillProps,
    /// `m_frontPostMachining`.
    pub front_post_machining: PostMachiningProps,
    /// `m_backPostMachining`.
    pub back_post_machining: PostMachiningProps,
}

impl Default for Padstack {
    fn default() -> Self {
        Padstack::new()
    }
}

impl Padstack {
    /// `PADSTACK::PADSTACK( BOARD_ITEM* )` (`padstack.cpp:37`): NORMAL mode,
    /// orientation 0, KEEP_ALL, OUTLINE; ALL_LAYERS copper props with
    /// INHERITED zone connection and 45° thermal spoke angle; primary drill
    /// CIRCLE F_Cu→B_Cu; secondary/tertiary drills undefined.
    pub fn new() -> Self {
        let mut copper_props = BTreeMap::new();
        copper_props.insert(
            ALL_LAYERS,
            CopperLayerProps {
                shape: ShapeProps::default(),
                zone_connection: Some(ZoneConnection::Inherited),
                thermal_spoke_width: None,
                thermal_spoke_angle: Some(ANGLE_45),
                thermal_gap: None,
                clearance: None,
                custom_shapes: Vec::new(),
            },
        );

        Padstack {
            mode: PadstackMode::Normal,
            layer_set: Lset::new(),
            custom_name: None,
            orientation: ANGLE_0,
            copper_props,
            front_mask_props: MaskLayerProps::default(),
            back_mask_props: MaskLayerProps::default(),
            unconnected_layer_mode: UnconnectedLayerMode::KeepAll,
            custom_shape_in_zone_mode: CustomShapeZoneMode::Outline,
            drill: DrillProps {
                shape: PadDrillShape::Circle,
                start: Some(PcbLayerId::FCu),
                end: Some(PcbLayerId::BCu),
                ..DrillProps::default()
            },
            secondary_drill: DrillProps::default(),
            tertiary_drill: DrillProps::default(),
            front_post_machining: PostMachiningProps::default(),
            back_post_machining: PostMachiningProps::default(),
        }
    }

    /// `StartLayer` (`padstack.cpp:1532`).
    pub fn start_layer(&self) -> Option<PcbLayerId> {
        self.drill.start
    }

    /// `EndLayer` (`padstack.cpp:1538`).
    pub fn end_layer(&self) -> Option<PcbLayerId> {
        self.drill.end
    }

    /// `SetOrientation` (`padstack.h:345`) — normalizes the angle.
    pub fn set_orientation(&mut self, angle: EdaAngle) {
        self.orientation = angle.normalize();
    }

    /// `CopperLayer( aLayer )` non-const (`padstack.cpp:1187`) — resolves the
    /// storage layer and creates the entry on demand (C++ `operator[]`).
    pub fn copper_layer_mut(&mut self, layer: PcbLayerId) -> &mut CopperLayerProps {
        let key = match self.mode {
            PadstackMode::Normal => ALL_LAYERS,
            PadstackMode::FrontInnerBack => {
                if layer.is_front() {
                    PcbLayerId::FCu
                } else if layer.is_back() {
                    PcbLayerId::BCu
                } else {
                    INNER_LAYERS
                }
            }
            PadstackMode::Custom => layer,
        };
        self.copper_props.entry(key).or_default()
    }

    /// `CopperLayer( aLayer ) const` (`padstack.cpp:1206`).
    ///
    /// NOTE(kicad parity): the const C++ overload `at()`s a missing
    /// ALL_LAYERS entry (throws); this returns the first entry instead, like
    /// the CUSTOM-mode fallback path, since a Padstack always has at least
    /// one entry by construction.
    pub fn copper_layer(&self, layer: PcbLayerId) -> &CopperLayerProps {
        let effective = self.effective_layer_for(layer);
        self.copper_props
            .get(&effective)
            .or_else(|| self.copper_props.get(&ALL_LAYERS))
            .or_else(|| self.copper_props.values().next())
            .expect("Padstack always has at least one copper props entry")
    }

    /// `ForEachUniqueLayer` / `UniqueLayers` (`padstack.cpp:1241/1261`).
    pub fn unique_layers(&self) -> Vec<PcbLayerId> {
        match self.mode {
            PadstackMode::Normal => vec![ALL_LAYERS],
            PadstackMode::FrontInnerBack => {
                vec![PcbLayerId::FCu, INNER_LAYERS, PcbLayerId::BCu]
            }
            PadstackMode::Custom => self.copper_props.keys().copied().collect(),
        }
    }

    /// `EffectiveLayerFor( aLayer )` (`padstack.cpp:1275`).
    pub fn effective_layer_for(&self, layer: PcbLayerId) -> PcbLayerId {
        if self.mode == PadstackMode::Normal {
            return ALL_LAYERS;
        }

        if self.mode == PadstackMode::FrontInnerBack || !layer.is_copper() {
            let candidate = if layer.is_front() {
                PcbLayerId::FCu
            } else if layer.is_back() {
                PcbLayerId::BCu
            } else {
                INNER_LAYERS
            };

            // FRONT_INNER_BACK always has all three sides. In CUSTOM mode
            // only return the side if the pad actually defines it.
            if self.mode == PadstackMode::FrontInnerBack
                || self.copper_props.contains_key(&candidate)
            {
                return candidate;
            }
        }

        if self.copper_props.contains_key(&layer) {
            return layer;
        }

        if self.copper_props.contains_key(&ALL_LAYERS) {
            return ALL_LAYERS;
        }

        self.copper_props.keys().next().copied().unwrap_or(ALL_LAYERS)
    }

    /// `IsTented( aSide )` (`padstack.cpp:1336`).
    pub fn is_tented(&self, side: PcbLayerId) -> Option<bool> {
        if side.is_front() {
            self.front_mask_props.has_solder_mask
        } else if side.is_back() {
            self.back_mask_props.has_solder_mask
        } else {
            None
        }
    }

    /// `IsCovered( aSide )` (`padstack.cpp:1347`).
    pub fn is_covered(&self, side: PcbLayerId) -> Option<bool> {
        if side.is_front() {
            self.front_mask_props.has_covering
        } else if side.is_back() {
            self.back_mask_props.has_covering
        } else {
            None
        }
    }

    /// `IsPlugged( aSide )` (`padstack.cpp:1358`).
    pub fn is_plugged(&self, side: PcbLayerId) -> Option<bool> {
        if side.is_front() {
            self.front_mask_props.has_plugging
        } else if side.is_back() {
            self.back_mask_props.has_plugging
        } else {
            None
        }
    }

    /// `IsCapped` (`padstack.cpp:1369`).
    pub fn is_capped(&self) -> Option<bool> {
        self.drill.is_capped
    }

    /// `IsFilled` (`padstack.cpp:1375`).
    pub fn is_filled(&self) -> Option<bool> {
        self.drill.is_filled
    }

    /// `Shape( aLayer )`.
    pub fn shape(&self, layer: PcbLayerId) -> PadShape {
        self.copper_layer(layer).shape.shape
    }

    /// `Size( aLayer )`.
    pub fn size(&self, layer: PcbLayerId) -> Vector2I {
        self.copper_layer(layer).shape.size
    }

    /// `DefaultThermalSpokeAngleForShape` (`padstack.cpp:1114`).
    pub fn default_thermal_spoke_angle_for_shape(&self, layer: PcbLayerId) -> EdaAngle {
        match self.shape(layer) {
            PadShape::Oval | PadShape::Rectangle | PadShape::Roundrect | PadShape::ChamferedRect => {
                ANGLE_90
            }
            _ => ANGLE_45,
        }
    }

    /// `ThermalSpokeAngle` (`padstack.cpp:1124`).
    pub fn thermal_spoke_angle(&self, layer: PcbLayerId) -> EdaAngle {
        match self.copper_layer(layer).thermal_spoke_angle {
            Some(a) => a,
            None => self.default_thermal_spoke_angle_for_shape(layer),
        }
    }

    /// `GetBackdrillMode` (`padstack.cpp:465`).
    pub fn backdrill_mode(&self) -> BackdrillMode {
        let has_secondary = self.secondary_drill.size.x > 0;
        let has_tertiary = self.tertiary_drill.size.x > 0;

        if !has_secondary && !has_tertiary {
            return BackdrillMode::NoBackdrill;
        }

        if has_secondary && has_tertiary {
            return BackdrillMode::BackdrillBoth;
        }

        if has_secondary {
            if self.secondary_drill.start == Some(PcbLayerId::FCu) {
                return BackdrillMode::BackdrillTop;
            }
            return BackdrillMode::BackdrillBottom;
        }

        // has_tertiary
        if self.tertiary_drill.start == Some(PcbLayerId::BCu) {
            return BackdrillMode::BackdrillBottom;
        }
        BackdrillMode::BackdrillTop
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `PADSTACK::PADSTACK` defaults (`padstack.cpp:37-62`).
    #[test]
    fn defaults_match_cpp() {
        let p = Padstack::new();
        assert_eq!(p.mode, PadstackMode::Normal);
        assert_eq!(p.orientation, ANGLE_0);
        assert_eq!(p.unconnected_layer_mode, UnconnectedLayerMode::KeepAll);
        assert_eq!(p.custom_shape_in_zone_mode, CustomShapeZoneMode::Outline);

        let props = p.copper_layer(ALL_LAYERS);
        assert_eq!(props.shape.shape, PadShape::Circle);
        assert_eq!(props.shape.anchor_shape, PadShape::Rectangle);
        assert_eq!(props.zone_connection, Some(ZoneConnection::Inherited));
        assert_eq!(props.thermal_spoke_width, None);
        assert_eq!(props.thermal_spoke_angle, Some(ANGLE_45));
        assert_eq!(props.thermal_gap, None);

        assert_eq!(p.drill.shape, PadDrillShape::Circle);
        assert_eq!(p.drill.start, Some(PcbLayerId::FCu));
        assert_eq!(p.drill.end, Some(PcbLayerId::BCu));
        assert_eq!(p.secondary_drill.shape, PadDrillShape::Undefined);
        assert_eq!(p.secondary_drill.start, None);
        assert_eq!(p.backdrill_mode(), BackdrillMode::NoBackdrill);
    }

    /// Layer resolution per `padstack.cpp:1187/1275`.
    #[test]
    fn layer_resolution() {
        let mut p = Padstack::new();

        // NORMAL: everything resolves to ALL_LAYERS
        assert_eq!(p.effective_layer_for(PcbLayerId::In5Cu), ALL_LAYERS);
        assert_eq!(p.unique_layers(), vec![ALL_LAYERS]);

        // FRONT_INNER_BACK: three buckets
        p.mode = PadstackMode::FrontInnerBack;
        assert_eq!(p.effective_layer_for(PcbLayerId::FCu), PcbLayerId::FCu);
        assert_eq!(p.effective_layer_for(PcbLayerId::FMask), PcbLayerId::FCu);
        assert_eq!(p.effective_layer_for(PcbLayerId::In5Cu), INNER_LAYERS);
        assert_eq!(p.effective_layer_for(PcbLayerId::BCu), PcbLayerId::BCu);
        assert_eq!(
            p.unique_layers(),
            vec![PcbLayerId::FCu, INNER_LAYERS, PcbLayerId::BCu]
        );

        // writes hit the resolved bucket
        p.copper_layer_mut(PcbLayerId::In3Cu).shape.shape = PadShape::Oval;
        assert_eq!(p.shape(PcbLayerId::In7Cu), PadShape::Oval);
        assert_eq!(p.shape(PcbLayerId::FCu), PadShape::Circle);

        // CUSTOM: per-layer, with ALL_LAYERS fallback
        let mut p = Padstack::new();
        p.mode = PadstackMode::Custom;
        p.copper_layer_mut(PcbLayerId::In2Cu).shape.shape = PadShape::Rectangle;
        assert_eq!(p.shape(PcbLayerId::In2Cu), PadShape::Rectangle);
        // not explicitly defined: falls back to ALL_LAYERS (F_Cu) entry
        assert_eq!(p.shape(PcbLayerId::In4Cu), PadShape::Circle);
    }

    /// `GetBackdrillMode` decision table (`padstack.cpp:465`).
    #[test]
    fn backdrill_mode() {
        let mut p = Padstack::new();
        p.secondary_drill.size = Vector2I::new(1000, 1000);
        p.secondary_drill.start = Some(PcbLayerId::BCu);
        assert_eq!(p.backdrill_mode(), BackdrillMode::BackdrillBottom);

        p.tertiary_drill.size = Vector2I::new(1000, 1000);
        p.tertiary_drill.start = Some(PcbLayerId::FCu);
        assert_eq!(p.backdrill_mode(), BackdrillMode::BackdrillBoth);

        p.secondary_drill.size = Vector2I::new(0, 0);
        assert_eq!(p.backdrill_mode(), BackdrillMode::BackdrillTop);
    }

    /// Thermal spoke angle default depends on the shape
    /// (`padstack.cpp:1114`).
    #[test]
    fn thermal_spoke_angle_default() {
        let mut p = Padstack::new();
        // explicit 45 from the ctor
        assert_eq!(p.thermal_spoke_angle(ALL_LAYERS), ANGLE_45);
        p.copper_layer_mut(ALL_LAYERS).thermal_spoke_angle = None;
        assert_eq!(p.thermal_spoke_angle(ALL_LAYERS), ANGLE_45);
        p.copper_layer_mut(ALL_LAYERS).shape.shape = PadShape::Rectangle;
        assert_eq!(p.thermal_spoke_angle(ALL_LAYERS), ANGLE_90);
    }
}
