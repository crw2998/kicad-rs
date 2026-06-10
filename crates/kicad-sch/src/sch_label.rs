//! `SCH_LABEL_BASE` hierarchy (`eeschema/sch_label.h`,
//! `eeschema/sch_label.cpp`): `SPIN_STYLE`, `LABEL_FLAG_SHAPE`, `SCH_LABEL`,
//! `SCH_GLOBALLABEL`, `SCH_HIERLABEL` and `SCH_DIRECTIVE_LABEL`.

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_eda::{GrTextHAlign, GrTextVAlign};
use kicad_math::eda_angle::EdaAngle;
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::sch_field::{next_field_ordinal, FieldParentKind, SchField};
use crate::sch_text::SchText;
use crate::template_fieldnames::{get_canonical_field_name, FieldT};

/// `SPIN_STYLE::SPIN` (`sch_label.h:44`) — higher-level abstraction of label
/// rotation/justification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum SpinStyle {
    Left = 0,
    Up = 1,
    Right = 2,
    Bottom = 3,
}

impl SpinStyle {
    /// `SPIN_STYLE::RotateCCW()` (`sch_label.cpp`).
    pub fn rotate_ccw(self) -> SpinStyle {
        match self {
            SpinStyle::Left => SpinStyle::Bottom,
            SpinStyle::Bottom => SpinStyle::Right,
            SpinStyle::Right => SpinStyle::Up,
            SpinStyle::Up => SpinStyle::Left,
        }
    }

    /// `SPIN_STYLE::MirrorX()` — swaps up and bottom.
    pub fn mirror_x(self) -> SpinStyle {
        match self {
            SpinStyle::Up => SpinStyle::Bottom,
            SpinStyle::Bottom => SpinStyle::Up,
            other => other,
        }
    }

    /// `SPIN_STYLE::MirrorY()` — swaps left and right.
    pub fn mirror_y(self) -> SpinStyle {
        match self {
            SpinStyle::Left => SpinStyle::Right,
            SpinStyle::Right => SpinStyle::Left,
            other => other,
        }
    }

    /// `SPIN_STYLE::CCWRotationsTo( const SPIN_STYLE& )`
    /// (`sch_label.cpp:161`): `(( self - other ) % 4 + 4) % 4`.
    pub fn ccw_rotations_to(self, other: SpinStyle) -> u32 {
        (((self as i32 - other as i32) % 4 + 4) % 4) as u32
    }
}

/// `LABEL_FLAG_SHAPE` (`sch_label.h:100`) — label and flag shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u32)]
pub enum LabelFlagShape {
    Input = 0,
    Output,
    Bidi,
    Tristate,
    Unspecified,
    /// `F_FIRST` == `F_DOT`.
    FDot,
    FRound,
    FDiamond,
    FRectangle,
}

/// `F_FIRST` (`sch_label.h:108`).
pub const LABEL_FLAG_SHAPE_F_FIRST: LabelFlagShape = LabelFlagShape::FDot;

impl LabelFlagShape {
    /// True when this is a directive-flag shape (`aShape >= F_FIRST`,
    /// `sch_label.h:186`).
    pub fn is_flag(self) -> bool {
        self >= LABEL_FLAG_SHAPE_F_FIRST
    }

    /// `getSheetPinShapeToken( LABEL_FLAG_SHAPE )`
    /// (`sch_io_kicad_sexpr_common.cpp:169`).
    pub fn token(self) -> &'static str {
        match self {
            LabelFlagShape::Input => "input",
            LabelFlagShape::Output => "output",
            LabelFlagShape::Bidi => "bidirectional",
            LabelFlagShape::Tristate => "tri_state",
            LabelFlagShape::Unspecified => "passive",
            LabelFlagShape::FDot => "dot",
            LabelFlagShape::FRound => "round",
            LabelFlagShape::FDiamond => "diamond",
            LabelFlagShape::FRectangle => "rectangle",
        }
    }

    /// Inverse of [`token`](Self::token).
    pub fn from_token(token: &str) -> Option<LabelFlagShape> {
        Some(match token {
            "input" => LabelFlagShape::Input,
            "output" => LabelFlagShape::Output,
            "bidirectional" => LabelFlagShape::Bidi,
            "tri_state" => LabelFlagShape::Tristate,
            "passive" => LabelFlagShape::Unspecified,
            "dot" => LabelFlagShape::FDot,
            "round" => LabelFlagShape::FRound,
            "diamond" => LabelFlagShape::FDiamond,
            "rectangle" => LabelFlagShape::FRectangle,
            _ => return None,
        })
    }

    /// All shapes, in enum order.
    pub const ALL: [LabelFlagShape; 9] = [
        LabelFlagShape::Input,
        LabelFlagShape::Output,
        LabelFlagShape::Bidi,
        LabelFlagShape::Tristate,
        LabelFlagShape::Unspecified,
        LabelFlagShape::FDot,
        LabelFlagShape::FRound,
        LabelFlagShape::FDiamond,
        LabelFlagShape::FRectangle,
    ];
}

/// Flattened `SCH_LABEL_BASE` state (`sch_label.h:136`,
/// `SCH_LABEL_BASE::SCH_LABEL_BASE`, `sch_label.cpp:167`).
///
/// `m_connectionType`, `m_isDangling`, `m_lastResolvedColor` and
/// `m_cached_driver_name` are runtime connectivity state and are not
/// ported.
#[derive(Debug, Clone, PartialEq)]
pub struct SchLabelBase {
    /// The underlying `SCH_TEXT` (which itself wraps `SCH_ITEM` +
    /// `EDA_TEXT`).  The base ctor disallows multiline text.
    pub text: SchText,
    /// `m_fields` — labels own user fields (and `INTERSHEET_REFS` for
    /// global labels).
    pub fields: Vec<SchField>,
    /// `m_shape` (base ctor default `L_UNSPECIFIED`).
    pub shape: LabelFlagShape,
    /// `m_autoRotateOnPlacement` (ctor default false).
    pub auto_rotate_on_placement: bool,
}

impl SchLabelBase {
    /// `SCH_LABEL_BASE( const VECTOR2I&, const wxString&, KICAD_T )`
    /// (`sch_label.cpp:167`): multiline not allowed, shape `L_UNSPECIFIED`.
    pub fn new(pos: Vector2I, text: &str) -> Self {
        let mut sch_text = SchText::new(pos, text, SchLayerId::Notes);
        sch_text.text.attrs.multiline = false;

        SchLabelBase {
            text: sch_text,
            fields: Vec::new(),
            shape: LabelFlagShape::Unspecified,
            auto_rotate_on_placement: false,
        }
    }

    /// `SCH_LABEL_BASE::GetNextFieldOrdinal()` (`sch_label.cpp:233`).
    pub fn next_field_ordinal(&self) -> i32 {
        next_field_ordinal(&self.fields)
    }

    /// `SCH_LABEL_BASE::SetSpinStyle( SPIN_STYLE )` (`sch_label.cpp:396`):
    /// sets the text angle and horizontal justification for the spin and
    /// always forces bottom vertical justification.  `SCH_GLOBALLABEL` /
    /// `SCH_HIERLABEL` (and therefore `SCH_SHEET_PIN`) override this to
    /// re-center vertically afterwards — see
    /// [`set_spin_style_centered`](Self::set_spin_style_centered).
    pub fn set_spin_style(&mut self, spin: SpinStyle) {
        match spin {
            // NOTE(kicad parity): the C++ default branch wxFAILs and falls
            // through to RIGHT; SpinStyle is a closed enum here.
            SpinStyle::Right => {
                self.text.text.attrs.angle = EdaAngle::from_degrees(0.0);
                self.text.text.attrs.halign = GrTextHAlign::Left;
            }
            SpinStyle::Up => {
                self.text.text.attrs.angle = EdaAngle::from_degrees(90.0);
                self.text.text.attrs.halign = GrTextHAlign::Left;
            }
            SpinStyle::Left => {
                self.text.text.attrs.angle = EdaAngle::from_degrees(0.0);
                self.text.text.attrs.halign = GrTextHAlign::Right;
            }
            SpinStyle::Bottom => {
                self.text.text.attrs.angle = EdaAngle::from_degrees(90.0);
                self.text.text.attrs.halign = GrTextHAlign::Right;
            }
        }

        self.text.text.attrs.valign = GrTextVAlign::Bottom;
    }

    /// `SCH_GLOBALLABEL::SetSpinStyle` (`sch_label.cpp:2234`) /
    /// `SCH_HIERLABEL::SetSpinStyle` (`sch_label.cpp:2418`): the base
    /// behaviour plus vertical centering.
    pub fn set_spin_style_centered(&mut self, spin: SpinStyle) {
        self.set_spin_style(spin);
        self.text.text.attrs.valign = GrTextVAlign::Center;
    }

    /// `SCH_LABEL_BASE::GetSpinStyle()` (`sch_label.cpp:429`).
    pub fn get_spin_style(&self) -> SpinStyle {
        let vertical = self.text.text.attrs.angle == EdaAngle::from_degrees(90.0);
        let right_justified = self.text.text.attrs.halign == GrTextHAlign::Right;

        match (vertical, right_justified) {
            (true, true) => SpinStyle::Bottom,
            (true, false) => SpinStyle::Up,
            (false, true) => SpinStyle::Left,
            (false, false) => SpinStyle::Right,
        }
    }
}

/// `SCH_LABEL` — local net label.
#[derive(Debug, Clone, PartialEq)]
pub struct SchLabel {
    pub label: SchLabelBase,
}

impl Default for SchLabel {
    fn default() -> Self {
        SchLabel::new(Vector2I::new(0, 0), "")
    }
}

impl SchLabel {
    /// `SCH_LABEL::SCH_LABEL( const VECTOR2I&, const wxString& )`
    /// (`sch_label.cpp:1606`): layer `LAYER_LOCLABEL`, shape `L_INPUT`.
    pub fn new(pos: Vector2I, text: &str) -> Self {
        let mut label = SchLabelBase::new(pos, text);
        label.text.common.layer = SchLayerId::LocLabel;
        label.shape = LabelFlagShape::Input;
        SchLabel { label }
    }
}

/// `SCH_GLOBALLABEL` — global net label.
#[derive(Debug, Clone, PartialEq)]
pub struct SchGlobalLabel {
    pub label: SchLabelBase,
}

impl Default for SchGlobalLabel {
    fn default() -> Self {
        SchGlobalLabel::new(Vector2I::new(0, 0), "")
    }
}

impl SchGlobalLabel {
    /// `SCH_GLOBALLABEL::SCH_GLOBALLABEL( const VECTOR2I&, const wxString& )`
    /// (`sch_label.cpp:2101`): layer `LAYER_GLOBLABEL`, shape `L_BIDI`,
    /// vertical justification centered, plus the hidden mandatory
    /// `INTERSHEET_REFS` field with text `${INTERSHEET_REFS}`.
    pub fn new(pos: Vector2I, text: &str) -> Self {
        let mut label = SchLabelBase::new(pos, text);
        label.text.common.layer = SchLayerId::GlobLabel;
        label.shape = LabelFlagShape::Bidi;
        label.text.text.attrs.valign = GrTextVAlign::Center;

        let mut refs = SchField::new(
            FieldParentKind::Label,
            FieldT::IntersheetRefs,
            &get_canonical_field_name(FieldT::IntersheetRefs),
        );
        refs.set_text("${INTERSHEET_REFS}");
        refs.text.visible = false;
        refs.text.attrs.valign = GrTextVAlign::Center;
        refs.text.pos = pos;
        label.fields.push(refs);

        SchGlobalLabel { label }
    }
}

/// `SCH_HIERLABEL` — hierarchical label.
#[derive(Debug, Clone, PartialEq)]
pub struct SchHierLabel {
    pub label: SchLabelBase,
}

impl Default for SchHierLabel {
    fn default() -> Self {
        SchHierLabel::new(Vector2I::new(0, 0), "")
    }
}

impl SchHierLabel {
    /// `SCH_HIERLABEL::SCH_HIERLABEL( const VECTOR2I&, const wxString&,
    /// KICAD_T )` (`sch_label.cpp:2382`): layer `LAYER_HIERLABEL`, shape
    /// `L_INPUT`.
    pub fn new(pos: Vector2I, text: &str) -> Self {
        let mut label = SchLabelBase::new(pos, text);
        label.text.common.layer = SchLayerId::HierLabel;
        label.shape = LabelFlagShape::Input;
        SchHierLabel { label }
    }
}

/// `SCH_DIRECTIVE_LABEL` — netclass directive flag.
#[derive(Debug, Clone, PartialEq)]
pub struct SchDirectiveLabel {
    pub label: SchLabelBase,
    /// `m_pinLength` (ctor default 100 mils, `sch_label.cpp:1737`).
    pub pin_length: i32,
    /// `m_symbolSize` (ctor default 20 mils, `sch_label.cpp:1738`; not
    /// serialized).
    pub symbol_size: i32,
}

impl Default for SchDirectiveLabel {
    fn default() -> Self {
        SchDirectiveLabel::new(Vector2I::new(0, 0))
    }
}

impl SchDirectiveLabel {
    /// `SCH_DIRECTIVE_LABEL::SCH_DIRECTIVE_LABEL( const VECTOR2I& )`
    /// (`sch_label.cpp:1732`): layer `LAYER_NETCLASS_REFS`, shape
    /// `F_ROUND`, pin length 100 mils, symbol size 20 mils, empty text.
    pub fn new(pos: Vector2I) -> Self {
        let mut label = SchLabelBase::new(pos, "");
        label.text.common.layer = SchLayerId::NetclassRefs;
        label.shape = LabelFlagShape::FRound;

        SchDirectiveLabel {
            label,
            pin_length: SCH_IU_SCALE.mils_to_iu(100),
            symbol_size: SCH_IU_SCALE.mils_to_iu(20),
        }
    }
}

/// `getTextTypeToken( KICAD_T )` (`sch_io_kicad_sexpr_common.cpp:204`) — the
/// top-level s-expression token for the SCH_TEXT/label family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTypeToken {
    Text,
    Label,
    GlobalLabel,
    HierarchicalLabel,
    NetclassFlag,
}

impl TextTypeToken {
    pub fn token(self) -> &'static str {
        match self {
            TextTypeToken::Text => "text",
            TextTypeToken::Label => "label",
            TextTypeToken::GlobalLabel => "global_label",
            TextTypeToken::HierarchicalLabel => "hierarchical_label",
            // NOTE(kicad parity): SCH_DIRECTIVE_LABEL_T serializes as
            // "netclass_flag".
            TextTypeToken::NetclassFlag => "netclass_flag",
        }
    }

    pub fn from_token(token: &str) -> Option<TextTypeToken> {
        Some(match token {
            "text" => TextTypeToken::Text,
            "label" => TextTypeToken::Label,
            "global_label" => TextTypeToken::GlobalLabel,
            "hierarchical_label" => TextTypeToken::HierarchicalLabel,
            "netclass_flag" => TextTypeToken::NetclassFlag,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_defaults() {
        // sch_label.cpp:1606
        let l = SchLabel::default();
        assert_eq!(l.label.text.common.layer, SchLayerId::LocLabel);
        assert_eq!(l.label.shape, LabelFlagShape::Input);
        assert!(!l.label.text.text.attrs.multiline);
        assert!(!l.label.auto_rotate_on_placement);
        assert!(l.label.fields.is_empty());
    }

    #[test]
    fn global_label_defaults() {
        // sch_label.cpp:2101-2116
        let l = SchGlobalLabel::default();
        assert_eq!(l.label.text.common.layer, SchLayerId::GlobLabel);
        assert_eq!(l.label.shape, LabelFlagShape::Bidi);
        assert_eq!(l.label.text.text.attrs.valign, GrTextVAlign::Center);

        assert_eq!(l.label.fields.len(), 1);
        let refs = &l.label.fields[0];
        assert_eq!(refs.id, FieldT::IntersheetRefs);
        assert_eq!(refs.name, "Intersheetrefs");
        assert_eq!(refs.text.text, "${INTERSHEET_REFS}");
        assert!(!refs.is_generated_field);
        assert!(!refs.text.visible);
        assert_eq!(refs.text.attrs.valign, GrTextVAlign::Center);
        assert_eq!(refs.common.layer, SchLayerId::IntersheetRefs);
    }

    #[test]
    fn hier_label_defaults() {
        // sch_label.cpp:2382
        let l = SchHierLabel::default();
        assert_eq!(l.label.text.common.layer, SchLayerId::HierLabel);
        assert_eq!(l.label.shape, LabelFlagShape::Input);
    }

    #[test]
    fn directive_label_defaults() {
        // sch_label.cpp:1732-1739
        let l = SchDirectiveLabel::default();
        assert_eq!(l.label.text.common.layer, SchLayerId::NetclassRefs);
        assert_eq!(l.label.shape, LabelFlagShape::FRound);
        assert_eq!(l.pin_length, SCH_IU_SCALE.mils_to_iu(100));
        assert_eq!(l.symbol_size, SCH_IU_SCALE.mils_to_iu(20));
        assert!(l.label.shape.is_flag());
    }

    #[test]
    fn shape_token_round_trip() {
        // sch_io_kicad_sexpr_common.cpp:169
        for s in LabelFlagShape::ALL {
            assert_eq!(LabelFlagShape::from_token(s.token()), Some(s));
        }
        assert_eq!(LabelFlagShape::Unspecified.token(), "passive");
        assert_eq!(LabelFlagShape::from_token("bogus"), None);
    }

    #[test]
    fn text_type_token_round_trip() {
        // sch_io_kicad_sexpr_common.cpp:204
        for t in [
            TextTypeToken::Text,
            TextTypeToken::Label,
            TextTypeToken::GlobalLabel,
            TextTypeToken::HierarchicalLabel,
            TextTypeToken::NetclassFlag,
        ] {
            assert_eq!(TextTypeToken::from_token(t.token()), Some(t));
        }
    }

    #[test]
    fn spin_style_rotations() {
        // SPIN_STYLE::RotateCCW cycle: LEFT → BOTTOM → RIGHT → UP → LEFT
        assert_eq!(SpinStyle::Left.rotate_ccw(), SpinStyle::Bottom);
        assert_eq!(SpinStyle::Bottom.rotate_ccw(), SpinStyle::Right);
        assert_eq!(SpinStyle::Right.rotate_ccw(), SpinStyle::Up);
        assert_eq!(SpinStyle::Up.rotate_ccw(), SpinStyle::Left);

        assert_eq!(SpinStyle::Up.mirror_x(), SpinStyle::Bottom);
        assert_eq!(SpinStyle::Left.mirror_x(), SpinStyle::Left);
        assert_eq!(SpinStyle::Left.mirror_y(), SpinStyle::Right);
        assert_eq!(SpinStyle::Up.mirror_y(), SpinStyle::Up);

        assert_eq!(SpinStyle::Left.ccw_rotations_to(SpinStyle::Right), 2);
        assert_eq!(SpinStyle::Left.ccw_rotations_to(SpinStyle::Left), 0);
    }
}
