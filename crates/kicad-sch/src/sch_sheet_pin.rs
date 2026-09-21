//! `SCH_SHEET_PIN` + `SHEET_SIDE` (`eeschema/sch_sheet_pin.h`,
//! `eeschema/sch_sheet_pin.cpp`).

use kicad_math::shape_line_chain::ShapeLineChain;
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::sch_label::{LabelFlagShape, SchLabelBase};

/// `SHEET_SIDE` (`sch_sheet_pin.h:46`) — which edge of the sheet the pin
/// sits on.  Values are part of the legacy file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum SheetSide {
    Left = 0,
    Right = 1,
    Top = 2,
    Bottom = 3,
    Undefined = 4,
}

impl SheetSide {
    /// `SCH_SHEET_PIN::GetOppositeSide( SHEET_SIDE )`
    /// (`sch_sheet_pin.h:97`).
    pub fn opposite(self) -> SheetSide {
        match self {
            SheetSide::Top => SheetSide::Bottom,
            SheetSide::Bottom => SheetSide::Top,
            SheetSide::Left => SheetSide::Right,
            SheetSide::Right => SheetSide::Left,
            SheetSide::Undefined => SheetSide::Undefined,
        }
    }

    /// `getSheetPinAngle( SHEET_SIDE )`
    /// (`sch_io_kicad_sexpr_common.cpp:187`) — the angle the file format
    /// stores for each side.
    pub fn angle_degrees(self) -> f64 {
        match self {
            SheetSide::Undefined | SheetSide::Left => 180.0,
            SheetSide::Right => 0.0,
            SheetSide::Top => 90.0,
            SheetSide::Bottom => 270.0,
        }
    }
}

/// `SCH_SHEET_PIN` — a hierarchical label attached to a sheet edge
/// (subclass of `SCH_HIERLABEL`).
#[derive(Debug, Clone, PartialEq)]
pub struct SchSheetPin {
    /// The `SCH_HIERLABEL` base (text + shape; layer `LAYER_SHEETLABEL`).
    pub label: SchLabelBase,
    /// `m_edge` — sheet side.
    pub side: SheetSide,
    /// `m_number` — legacy label number; numbering begins at 2 (ctor
    /// default 2; not stored in the s-expression format).
    pub number: i32,
}

impl Default for SchSheetPin {
    fn default() -> Self {
        // The bare C++ ctor against a default-sized `SCH_SHEET` at the
        // origin (`sch_sheet.h:51` — 500 x 150 mils, landscape, so side
        // LEFT).
        let sheet_size = Vector2I::new(
            kicad_core::base_units::SCH_IU_SCALE.mils_to_iu(crate::sch_sheet::MIN_SHEET_WIDTH),
            kicad_core::base_units::SCH_IU_SCALE.mils_to_iu(crate::sch_sheet::MIN_SHEET_HEIGHT),
        );

        SchSheetPin::with_default_side(Vector2I::new(0, 0), sheet_size, Vector2I::new(0, 0), "")
    }
}

impl SchSheetPin {
    /// Construct a sheet pin at `pos` on the sheet whose rectangle is
    /// `sheet_pos` / `sheet_size`, with the **side derived from `pos`**.
    ///
    /// This is `SCH_SHEET_PIN::SCH_SHEET_PIN( SCH_SHEET*, pos, text )`
    /// (`sch_sheet_pin.cpp:46`) followed by `SCH_SHEET_PIN::SetPosition( pos )`
    /// — which the C++ overrides to `ConstrainOnEdge( aPos, true )`
    /// (`sch_sheet_pin.h:199`), so every code path that gives a sheet pin a
    /// position also re-derives its edge.  It is the normal way KiCad ends up
    /// with a pin at a caller-chosen point.
    ///
    /// NOTE(kicad parity): the bare C++ ctor takes the parent sheet and sets
    /// side LEFT (or TOP for a vertical sheet) *unconditionally*, moving the
    /// pin onto that edge.  The data model has no parent pointer, so the
    /// sheet rectangle is passed in.  A `new(pos, text)` that ignored the
    /// sheet and defaulted the side to LEFT would write `(at <right-edge x>
    /// <y> 180)` for a right-edge pin, and the parser — like KiCad's
    /// (`sch_io_kicad_sexpr_parser.cpp:2555`) — would re-read it at the left
    /// edge, silently dropping the net.  Use [`SchSheetPin::with_default_side`]
    /// for the bare ctor semantics.
    pub fn new(sheet_pos: Vector2I, sheet_size: Vector2I, pos: Vector2I, text: &str) -> Self {
        let mut pin = SchSheetPin::with_default_side(sheet_pos, sheet_size, pos, text);
        pin.set_position(pos, sheet_pos, sheet_size);
        pin
    }

    /// `SCH_SHEET_PIN::SCH_SHEET_PIN( SCH_SHEET*, const VECTOR2I&, const
    /// wxString& )` (`sch_sheet_pin.cpp:46`) exactly: layer
    /// `LAYER_SHEETLABEL`, shape `L_INPUT`, number 2, and side TOP when the
    /// parent sheet is taller than wide, else LEFT — which snaps the pin onto
    /// that edge.  The caller is expected to follow with
    /// [`SchSheetPin::set_position`] (as the C++ callers do); prefer
    /// [`SchSheetPin::new`], which does both.
    pub fn with_default_side(
        sheet_pos: Vector2I,
        sheet_size: Vector2I,
        pos: Vector2I,
        text: &str,
    ) -> Self {
        let mut label = SchLabelBase::new(pos, text);
        label.text.common.layer = SchLayerId::SheetLabel;
        label.shape = LabelFlagShape::Input;

        let mut pin = SchSheetPin {
            label,
            // `m_edge( SHEET_SIDE::UNDEFINED )` before the ctor body runs.
            side: SheetSide::Undefined,
            number: 2,
        };

        // `sch_sheet.cpp` / `SCH_SHEET::IsVerticalOrientation()`.
        if sheet_size.y > sheet_size.x {
            pin.set_side(SheetSide::Top, sheet_pos, sheet_size);
        } else {
            pin.set_side(SheetSide::Left, sheet_pos, sheet_size);
        }

        pin
    }

    /// `SCH_SHEET_PIN::SetPosition( const VECTOR2I& )` (`sch_sheet_pin.h:199`)
    /// — `ConstrainOnEdge( aPosition, true )`.  Unlike every other
    /// `SCH_ITEM`, moving a sheet pin re-derives its edge.
    pub fn set_position(&mut self, pos: Vector2I, sheet_pos: Vector2I, sheet_size: Vector2I) {
        self.constrain_on_edge(pos, sheet_pos, sheet_size, true);
    }

    /// `SCH_SHEET_PIN::ConstrainOnEdge( const VECTOR2I&, bool )`
    /// (`sch_sheet_pin.cpp:205`): snap `pos` to the parent sheet's outline.
    ///
    /// With `allow_edge_switch` the edge is taken from the nearest segment of
    /// the sheet rectangle (segments in the C++ append order: 0 top, 1 right,
    /// 2 bottom, 3 left); otherwise the current edge is re-applied.  The
    /// coordinate along the edge is then taken from `pos` and clamped to the
    /// rectangle.
    pub fn constrain_on_edge(
        &mut self,
        pos: Vector2I,
        sheet_pos: Vector2I,
        sheet_size: Vector2I,
        allow_edge_switch: bool,
    ) {
        let left_side = sheet_pos.x;
        let right_side = sheet_pos.x + sheet_size.x;
        let top_side = sheet_pos.y;
        let bot_side = sheet_pos.y + sheet_size.y;

        if allow_edge_switch {
            let mut sheet_edge = ShapeLineChain::new();
            sheet_edge.append(Vector2I::new(left_side, top_side));
            sheet_edge.append(Vector2I::new(right_side, top_side));
            sheet_edge.append(Vector2I::new(right_side, bot_side));
            sheet_edge.append(Vector2I::new(left_side, bot_side));
            sheet_edge.append(Vector2I::new(left_side, top_side));

            let side = match sheet_edge.nearest_segment(pos) {
                0 => SheetSide::Top,
                1 => SheetSide::Right,
                2 => SheetSide::Bottom,
                // `default: wxASSERT( "Invalid segment number" )` — a
                // 4-segment chain cannot produce anything else.
                _ => SheetSide::Left,
            };

            self.set_side(side, sheet_pos, sheet_size);
        } else {
            self.set_side(self.side, sheet_pos, sheet_size);
        }

        match self.side {
            SheetSide::Right | SheetSide::Left => {
                self.label.text.text.pos.y = pos.y.clamp(top_side, bot_side);
            }
            SheetSide::Bottom | SheetSide::Top => {
                self.label.text.text.pos.x = pos.x.clamp(left_side, right_side);
            }
            // `wxASSERT( "Undefined sheet side" )` — unreachable once a side
            // has been set.
            SheetSide::Undefined => {}
        }
    }

    /// `SCH_SHEET_PIN::SetSide( SHEET_SIDE )` (`sch_sheet_pin.cpp:161`):
    /// snaps the pin's text position to the parent sheet's edge and applies
    /// the side's spin style (via `SCH_HIERLABEL::SetSpinStyle`, which also
    /// re-centers vertically).  The parent sheet's position/size are passed
    /// in because the data model has no parent pointer.
    pub fn set_side(&mut self, side: SheetSide, sheet_pos: Vector2I, sheet_size: Vector2I) {
        use crate::sch_label::SpinStyle;

        match side {
            SheetSide::Left => {
                self.side = side;
                self.label.text.text.pos.x = sheet_pos.x;
                self.label.set_spin_style_centered(SpinStyle::Right);
            }
            SheetSide::Right => {
                self.side = side;
                self.label.text.text.pos.x = sheet_pos.x + sheet_size.x;
                self.label.set_spin_style_centered(SpinStyle::Left);
            }
            SheetSide::Top => {
                self.side = side;
                self.label.text.text.pos.y = sheet_pos.y;
                self.label.set_spin_style_centered(SpinStyle::Bottom);
            }
            SheetSide::Bottom => {
                self.side = side;
                self.label.text.text.pos.y = sheet_pos.y + sheet_size.y;
                self.label.set_spin_style_centered(SpinStyle::Up);
            }
            // "use SHEET_UNDEFINED_SIDE to adjust text orientation without
            // changing edge" — the default branch does nothing.
            SheetSide::Undefined => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_pin_defaults() {
        // sch_sheet_pin.cpp:46-64
        let p = SchSheetPin::default();
        assert_eq!(p.label.text.common.layer, SchLayerId::SheetLabel);
        assert_eq!(p.label.shape, LabelFlagShape::Input);
        assert_eq!(p.side, SheetSide::Left);
        assert_eq!(p.number, 2);
    }

    #[test]
    fn opposite_sides() {
        // sch_sheet_pin.h:97
        assert_eq!(SheetSide::Top.opposite(), SheetSide::Bottom);
        assert_eq!(SheetSide::Bottom.opposite(), SheetSide::Top);
        assert_eq!(SheetSide::Left.opposite(), SheetSide::Right);
        assert_eq!(SheetSide::Right.opposite(), SheetSide::Left);
        assert_eq!(SheetSide::Undefined.opposite(), SheetSide::Undefined);
    }

    /// `ConstrainOnEdge` (`sch_sheet_pin.cpp:205`) picks the nearest segment
    /// of the sheet rectangle, so `new` derives the side from the position.
    #[test]
    fn new_derives_side_from_position() {
        let sheet_pos = Vector2I::new(500_000, 500_000);
        let sheet_size = Vector2I::new(400_000, 300_000);

        for (pos, side) in [
            (Vector2I::new(500_000, 600_000), SheetSide::Left),
            (Vector2I::new(900_000, 600_000), SheetSide::Right),
            (Vector2I::new(700_000, 500_000), SheetSide::Top),
            (Vector2I::new(700_000, 800_000), SheetSide::Bottom),
        ] {
            let pin = SchSheetPin::new(sheet_pos, sheet_size, pos, "P");
            assert_eq!(pin.side, side, "pos {pos:?}");
            assert_eq!(pin.label.text.text.pos, pos, "pos {pos:?}");
        }
    }

    /// The bare ctor (`sch_sheet_pin.cpp:46`) still forces LEFT / TOP by the
    /// sheet orientation and snaps the pin to that edge.
    #[test]
    fn bare_ctor_uses_sheet_orientation() {
        let landscape = SchSheetPin::with_default_side(
            Vector2I::new(500_000, 500_000),
            Vector2I::new(400_000, 300_000),
            Vector2I::new(900_000, 600_000),
            "P",
        );
        assert_eq!(landscape.side, SheetSide::Left);
        assert_eq!(landscape.label.text.text.pos, Vector2I::new(500_000, 600_000));

        let portrait = SchSheetPin::with_default_side(
            Vector2I::new(500_000, 500_000),
            Vector2I::new(300_000, 400_000),
            Vector2I::new(600_000, 900_000),
            "P",
        );
        assert_eq!(portrait.side, SheetSide::Top);
        assert_eq!(portrait.label.text.text.pos, Vector2I::new(600_000, 500_000));
    }

    /// `ConstrainOnEdge` clamps the along-edge coordinate to the rectangle.
    #[test]
    fn constrain_on_edge_clamps_along_the_edge() {
        let sheet_pos = Vector2I::new(500_000, 500_000);
        let sheet_size = Vector2I::new(400_000, 300_000);

        // Far below the bottom-left corner: nearest segment is the bottom
        // edge, and x is clamped to the left side.
        let mut pin = SchSheetPin::new(sheet_pos, sheet_size, Vector2I::new(0, 900_000), "P");
        assert_eq!(pin.side, SheetSide::Bottom);
        assert_eq!(pin.label.text.text.pos, Vector2I::new(500_000, 800_000));

        // Re-applying the current edge without switching only clamps.
        pin.constrain_on_edge(Vector2I::new(2_000_000, 600_000), sheet_pos, sheet_size, false);
        assert_eq!(pin.side, SheetSide::Bottom);
        assert_eq!(pin.label.text.text.pos, Vector2I::new(900_000, 800_000));
    }

    #[test]
    fn side_angles() {
        // sch_io_kicad_sexpr_common.cpp:187
        assert_eq!(SheetSide::Left.angle_degrees(), 180.0);
        assert_eq!(SheetSide::Undefined.angle_degrees(), 180.0);
        assert_eq!(SheetSide::Right.angle_degrees(), 0.0);
        assert_eq!(SheetSide::Top.angle_degrees(), 90.0);
        assert_eq!(SheetSide::Bottom.angle_degrees(), 270.0);
    }
}
