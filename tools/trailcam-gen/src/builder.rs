//! A thin authoring layer over the `kicad-sch` data model + writer.
//!
//! It hides the parts that are fiddly to get right by hand:
//!   * IU scaling (1 mm = 10000 IU on the schematic),
//!   * the placed-symbol contract (a flattened `lib_symbol` for connectivity,
//!     instance `pins` for the writer, and an `instances` block carrying the
//!     reference on every sheet path that reaches the symbol's screen —
//!     derived by `save()`/`finish()`, see `Builder::materialise`),
//!   * computing a pin's absolute connection point from the symbol transform,
//!   * power symbols (global-power lib symbol + `#PWRxx` placement),
//!   * hierarchical sheets: `sheet()` / `sheet_again()` / `sheet_pin()` /
//!     `hier_label()`, with `save()` emitting the whole file SET and deriving
//!     every instance path, page number and `sheet_instances` block.
//!
//! Two connection styles, both first-class:
//!   * **wires** — [`Builder::wire`] emits a real `SchLine` on
//!     `SchLayerId::Wire` and [`Builder::junction`] a real `SchJunction`; both
//!     are consumed by `kicad-sch-conn`'s port of `CONNECTION_GRAPH` exactly
//!     as KiCad consumes them. This is the normal KiCad idiom. Use
//!     [`Builder::tee`] at every branch point: a wire END landing mid-segment
//!     on another wire does not connect on its own, and the junction-only form
//!     connects here and in modern KiCad but not in 9.0.x, so `tee` splits the
//!     trunk and makes the geometry version-independent
//!     (`BLOCK-AUTHOR-GUIDE.md` §"Routing with wires", pinned by
//!     `tests/wires.rs`, worked example in `src/bin/wire_demo.rs`).
//!   * **coincidence** — a net is also formed by placing global labels (same
//!     name) or a power symbol exactly at a pin's connection point, with no
//!     wire between them. That matches how `kicad-sch-conn` resolves pin
//!     positions (`symbol_pin_position` = `pos + transform·lib_pin.position`),
//!     and it is what lets independently-authored blocks meet by net name
//!     alone. It is a style, not a limitation of the writer.

use std::collections::{BTreeMap, HashMap, HashSet};

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_core::kiid::{Kiid, KiidPath};
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::{GrTextHAlign, GrTextVAlign, LibId};
use kicad_math::eda_angle::{EdaAngle, ANGLE_0, ANGLE_90};
use kicad_sch::sch_sheet::SchSheetInstance;
use kicad_sch::symbol::symbol_orientation::{
    SYM_MIRROR_X, SYM_MIRROR_Y, SYM_ORIENT_0, SYM_ORIENT_180, SYM_ORIENT_270, SYM_ORIENT_90,
};
use kicad_sch::{
    save_schematic_to_string, save_symbol_lib_to_string, ElectricalPinType, FieldParentKind, FieldT,
    LibSymbol, LibSymbolDrawing, LibSymbolOptions, PinOrientation, SchField, SchGlobalLabel,
    SchHierLabel, SchItem, SchJunction, SchLayerId, SchLine, SchNoConnect, SchPin, SchShape,
    SchSheet, SchSheetPin, SchSymbol, SchSymbolInstance, SchText, SchematicFile, SpinStyle,
    SymbolLibFile, Transform,
};

/// The shape drawn on a hierarchical label or sheet pin (`L_INPUT`,
/// `L_OUTPUT`, `L_BIDI`, `L_TRISTATE`, `L_UNSPECIFIED`). Re-exported so a
/// generator need not depend on `kicad-sch` directly.
pub use kicad_sch::LabelFlagShape;
/// Which edge of a sheet body a sheet pin sits on. Re-exported for
/// [`Builder::sheet_pin`].
pub use kicad_sch::SheetSide;

/// Every point in this API is a `Vector2I` in schematic internal units;
/// re-exported so callers need not depend on `kicad-math` directly.
pub use kicad_math::vector2d::Vector2I;

/// mm → schematic internal units.
pub fn mm(v: f64) -> i32 {
    SCH_IU_SCALE.mm_to_iu(v)
}

/// mm point → IU point, snapped to KiCad's 1.27 mm (50 mil) schematic grid so
/// every connection endpoint lands on-grid (keeps ERC's off-grid check quiet;
/// connectivity is unaffected because all pin/label points are recomputed from
/// the same snapped values).
pub fn at(x: f64, y: f64) -> Vector2I {
    Vector2I::new(snap_iu(mm(x)), snap_iu(mm(y)))
}

fn snap_iu(v: i32) -> i32 {
    const GRID: i32 = 12700; // 1.27 mm
    ((v as f64 / GRID as f64).round() as i32) * GRID
}

/// The schematic default text height (`DEFAULT_SIZE_TEXT` = 50 mil), in mm.
/// Every mandatory field a `Builder` places uses it.
pub const DEFAULT_TEXT_MM: f64 = 1.27;

/// The embedded newstroke font — the ONLY font the headless plotters use, so
/// measuring with it measures exactly what `sch export svg` draws.
fn stroke_font() -> &'static kicad_font::StrokeFont {
    use std::sync::OnceLock;
    static F: OnceLock<kicad_font::StrokeFont> = OnceLock::new();
    F.get_or_init(|| {
        kicad_font::StrokeFont::load_font("").expect("the embedded stroke font always loads")
    })
}

/// The rendered extents of a **single line** of text, in IU.
///
/// This is `KIFONT::FONT::StringBoundaryLimits` (`common/font/font.cpp:451`)
/// over the newstroke stroke font with the normal (non-bold) pen width
/// (`GetPenSizeForNormal`, `gr_text.cpp`), i.e. the same measurement
/// `EDA_TEXT::GetTextBox` makes when the schematic plotter lays a field out.
/// The stroke branch inflates the box by 1.5 × the pen width on every side, so
/// the result is the *inked* extent, not the bare glyph advance.
///
/// Multi-line text is not handled here (the mandatory fields are single-line);
/// measure each line and take the widest.
///
/// One deliberate deviation: an EMPTY string measures `(0, 0)`. The C++ still
/// inflates the (empty) box by the pen width and hands back ~0.48 mm, which is
/// correct for a plotter and a trap for an authoring helper — it would shift an
/// `Anchor::Left` field that has no text.
pub fn text_extents_iu(s: &str, size: i32) -> Vector2I {
    use kicad_font::Font;
    if s.is_empty() {
        return Vector2I::new(0, 0);
    }
    let thickness = kicad_font::gr_text::get_pen_size_for_normal(size);
    stroke_font().string_boundary_limits(
        s,
        Vector2I::new(size, size),
        thickness,
        false,
        false,
        kicad_font::FontMetrics::default_metrics(),
    )
}

/// Rendered WIDTH of `s` in mm at text height `size_mm` — the number a
/// generator needs to left-align a field without rendering it.
///
/// Replaces the `2.2 + 0.55 × chars` estimate two generators wrote by hand.
pub fn text_width_mm(s: &str, size_mm: f64) -> f64 {
    text_extents_iu(s, mm(size_mm)).x as f64 / 10000.0
}

/// Rendered HEIGHT of `s` in mm at text height `size_mm` (taller than
/// `size_mm` itself: the pen inflation and any descender count).
pub fn text_height_mm(s: &str, size_mm: f64) -> f64 {
    text_extents_iu(s, mm(size_mm)).y as f64 / 10000.0
}

/// Which side of the symbol **body** a pin sits on.
///
/// This is the authoring-friendly way to say where a pin is, and it is the
/// opposite of KiCad's [`PinOrientation`], which names the direction the pin
/// line is *drawn* from its connection point towards the body:
///
/// | you want                                   | `Side`        | KiCad `PinOrientation` |
/// |--------------------------------------------|---------------|------------------------|
/// | pin on the LEFT face, stub pointing left    | `Side::Left`  | `Right`                |
/// | pin on the RIGHT face, stub pointing right  | `Side::Right` | `Left`                 |
/// | pin on the TOP face, stub pointing up       | `Side::Top`   | `Down`                 |
/// | pin on the BOTTOM face, stub pointing down  | `Side::Bottom`| `Up`                   |
///
/// Getting this backwards is render-only — connectivity is resolved at the
/// pin's *connection point*, which the side does not move — which is exactly
/// why it is easy to ship: the pin line and its name are drawn on the *far*
/// side of the connection point, i.e. across the body. See
/// `BLOCK-AUTHOR-GUIDE.md` §"Pin sides".
///
/// Local symbol coordinates are **screen coordinates: +Y is DOWN**, so
/// `Side::Top` pins have a negative local `y`. (`.kicad_sym` *files* are Y-up;
/// the reader flips them at load, so everything in this API is Y-down.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    /// The KiCad pin orientation that puts the pin on this side of the body.
    pub fn orient(self) -> PinOrientation {
        match self {
            // `PinOrientation::Right` = "the pin extends rightwards from the
            // connection point", so the body is to the right and the pin sits
            // on the body's LEFT face (`pin_type.rs`, `SCH_PIN::PlotPinType`).
            Side::Left => PinOrientation::Right,
            Side::Right => PinOrientation::Left,
            // Local Y is screen-down: `PinOrientation::Up` draws towards
            // -Y (up the screen), so the body is above ⇒ bottom face.
            Side::Top => PinOrientation::Down,
            Side::Bottom => PinOrientation::Up,
        }
    }

    /// Unit vector pointing away from the body (the way the stub points), in
    /// local/screen coordinates.
    pub fn outward(self) -> Vector2I {
        match self {
            Side::Left => Vector2I::new(-1, 0),
            Side::Right => Vector2I::new(1, 0),
            Side::Top => Vector2I::new(0, -1),
            Side::Bottom => Vector2I::new(0, 1),
        }
    }
}

/// Raw KiCad pin orientation under its historical (misleading) name.
///
/// `Dir::L` is `PinOrientation::Left`, which means the pin line is drawn
/// *leftwards from its connection point* — the body is on the LEFT and the pin
/// therefore sits on the body's RIGHT face. `BLOCK-AUTHOR-GUIDE.md` used to
/// document the opposite, which is how two independent generators shipped pins
/// rendered on the wrong side of their bodies.
#[deprecated(
    since = "0.1.0",
    note = "`Dir` names the KiCad draw direction, not the body side, and reads backwards. \
            Use `Side::{Left,Right,Top,Bottom}` (body side) with `Pin::new`, or \
            `Pin::new_oriented` for a raw `PinOrientation`."
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    L,
    R,
    U,
    D,
}

#[allow(deprecated)]
impl Dir {
    /// The raw `PinOrientation` this maps to (unchanged from before the
    /// `Side` rename, so existing callers keep their current geometry).
    pub fn orient(self) -> PinOrientation {
        match self {
            Dir::L => PinOrientation::Left,
            Dir::R => PinOrientation::Right,
            Dir::U => PinOrientation::Up,
            Dir::D => PinOrientation::Down,
        }
    }
}

/// One library pin, in the symbol's local coordinates (mm, **+Y down**).
#[derive(Clone)]
pub struct Pin {
    pub num: String,
    pub name: String,
    /// The pin's *connection point* (the free end of the stub).
    pub pos: Vector2I,
    /// Resolved KiCad orientation (see [`Side::orient`]).
    pub orient: PinOrientation,
    pub typ: ElectricalPinType,
    pub len: i32,
}

impl Pin {
    /// `side` is the face of the body the pin sits on — see [`Side`].
    pub fn new(num: &str, name: &str, x: f64, y: f64, side: Side, typ: ElectricalPinType) -> Self {
        Pin::new_oriented(num, name, x, y, side.orient(), typ)
    }

    /// Escape hatch: give the raw KiCad [`PinOrientation`] instead of a body
    /// side (e.g. when porting a symbol straight out of a `.kicad_sym`).
    pub fn new_oriented(
        num: &str,
        name: &str,
        x: f64,
        y: f64,
        orient: PinOrientation,
        typ: ElectricalPinType,
    ) -> Self {
        Pin {
            num: num.to_string(),
            name: name.to_string(),
            pos: at(x, y),
            orient,
            typ,
            len: mm(2.54),
        }
    }

    /// Override the default 2.54 mm pin length (mm).
    pub fn with_len(mut self, len_mm: f64) -> Self {
        self.len = mm(len_mm);
        self
    }
}

/// A rectangle body outline for a library symbol (local mm coords).
pub fn rect(x1: f64, y1: f64, x2: f64, y2: f64) -> LibSymbolDrawing {
    let mut sh = SchShape::new(ShapeT::Rectangle, SchLayerId::Device, mm(0.1524), FillT::NoFill);
    sh.shape.start = lib_pt(x1, y1);
    sh.shape.end = lib_pt(x2, y2);
    LibSymbolDrawing::Shape(sh)
}

/// A point in **library-local** coordinates: scaled to IU but deliberately NOT
/// snapped to the 1.27 mm schematic grid.
///
/// Snapping belongs to *sheet* points, because a connection point off the grid
/// is an ERC finding. Body artwork is not a connection point, and snapping it
/// destroys the drawing: this used to go through [`at`], which rounded a
/// capacitor's two plates at ±0.508 mm to ±0 mm — **both plates on top of each
/// other** — the tapered bars of the synthetic `GND` glyph from 1.905/2.286 mm
/// to 2.54/2.54 mm, and `Device:R`'s 2.032 mm-tall body to 2.54 mm. Pin
/// positions still go through [`at`], which is where the grid matters.
fn lib_pt(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm(x), mm(y))
}

/// [`rect`] with KiCad's **background fill** — the way every stock library part
/// draws its body, so a custom symbol stops rendering hollow beside them.
///
/// NOTE(kicad parity): the fill is `FillT::FilledWithBgBodycolor`, written as
/// `(fill (type background))`. That is what `Device:R_Small` and friends carry,
/// and it is theme-coloured at plot time; `FillT::FilledShape`
/// (`(type outline)`) would paint the body in the *outline* colour and swallow
/// the pin names drawn over it. Use [`rect`] for a deliberately hollow body.
pub fn rect_filled(x1: f64, y1: f64, x2: f64, y2: f64) -> LibSymbolDrawing {
    let mut sh = SchShape::new(
        ShapeT::Rectangle,
        SchLayerId::Device,
        mm(0.1524),
        FillT::FilledWithBgBodycolor,
    );
    sh.shape.start = lib_pt(x1, y1);
    sh.shape.end = lib_pt(x2, y2);
    LibSymbolDrawing::Shape(sh)
}

/// A line segment for a library symbol (local mm coords).
///
/// NOTE(kicad parity): built as a **2-point `ShapeT::Poly`**, because that is
/// exactly what re-reading the written file gives you — the `.kicad_sym`
/// parser turns `(polyline (pts (xy …) (xy …)))` into a `Poly`, and there is
/// no `(segment …)` token in the symbol grammar. Keeping the in-memory model
/// equal to the round-tripped model means a `seg()` body compares equal
/// before and after a save.
///
/// History: this used to build a bare `ShapeT::Segment`, which BOTH writers
/// silently dropped ("unreachable from the parser"), so every custom power
/// glyph and `seg()`-drawn body came back as a text-only symbol. The writers
/// now emit a `Segment` as a 2-point polyline (fixed separately); this
/// function builds the `Poly` directly regardless.
pub fn seg(x1: f64, y1: f64, x2: f64, y2: f64) -> LibSymbolDrawing {
    poly(&[(x1, y1), (x2, y2)])
}

/// An open polyline for a library symbol (local mm coords).
pub fn poly(pts: &[(f64, f64)]) -> LibSymbolDrawing {
    let mut sh = SchShape::new(ShapeT::Poly, SchLayerId::Device, mm(0.1524), FillT::NoFill);
    sh.shape.poly.new_outline();
    for &(x, y) in pts {
        sh.shape
            .poly
            .outline_mut(0)
            .append_with_duplication(lib_pt(x, y), true);
    }
    LibSymbolDrawing::Shape(sh)
}

/// A placed-symbol handle: resolves any pin number to its absolute connection
/// point on the sheet, **honouring the placement rotation/mirroring**.
///
/// The fields are private on purpose: `pins` must stay in step with the
/// `SchSymbol` that was pushed onto the sheet, and `transform` must stay the
/// one that was actually used to register `pin_dirs`.  Everything a caller
/// needs is exposed read-only ([`Sym::pos`], [`Sym::transform`],
/// [`Sym::local_pins`], [`Sym::reference`]).
pub struct Sym {
    pos: Vector2I,
    transform: Transform,
    /// (number, name, local position) per pin.
    pins: Vec<(String, String, Vector2I)>,
    /// The FINAL reference designator, after collision renumbering.
    reference: String,
    /// Body-graphics-only bbox, transformed, **relative to `pos`**.
    body_box: Option<(i32, i32, i32, i32)>,
    /// Body-AND-pins bbox, transformed, **relative to `pos`**.
    outline_box: Option<(i32, i32, i32, i32)>,
}

impl Sym {
    /// The symbol's placement origin on the sheet (IU).
    pub fn pos(&self) -> Vector2I {
        self.pos
    }

    /// The placement transform (rotation/mirror) actually used.
    pub fn transform(&self) -> Transform {
        self.transform
    }

    /// The final reference designator (`unique_ref` may have renumbered the
    /// one you asked for).
    pub fn reference(&self) -> &str {
        &self.reference
    }

    /// Every pin as (number, name, **local** position) — local meaning the
    /// library frame, before the placement transform.
    pub fn local_pins(&self) -> &[(String, String, Vector2I)] {
        &self.pins
    }

    /// Map any point in the symbol's local frame to the sheet.
    pub fn map(&self, local: Vector2I) -> Vector2I {
        self.place_local(local)
    }

    fn place_local(&self, local: Vector2I) -> Vector2I {
        let t = self.transform.transform_coordinate(local);
        Vector2I::new(t.x + self.pos.x, t.y + self.pos.y)
    }

    /// Absolute connection point of pin `num` (panics if undefined — a bug in
    /// the block, surfaced loudly during generation).
    pub fn pin(&self, num: &str) -> Vector2I {
        let local = self
            .pins
            .iter()
            .find(|(n, _, _)| n == num)
            .map(|(_, _, p)| *p)
            .unwrap_or_else(|| panic!("symbol has no pin number {num}"));
        self.place_local(local)
    }

    /// Absolute connection point of the (first) pin whose NAME is `name` — the
    /// robust way to address real library symbols, whose pin numbers are
    /// package-specific but whose names carry the function.
    pub fn pin_by_name(&self, name: &str) -> Vector2I {
        let local = self
            .pins
            .iter()
            .find(|(_, nm, _)| nm == name)
            .map(|(_, _, p)| *p)
            .unwrap_or_else(|| panic!("symbol has no pin named {name}"));
        self.place_local(local)
    }

    /// All connection points whose pin name is `name` (real parts often have
    /// several GND pins).
    pub fn pins_by_name(&self, name: &str) -> Vec<Vector2I> {
        self.pins
            .iter()
            .filter(|(_, nm, _)| nm == name)
            .map(|(_, _, p)| self.place_local(*p))
            .collect()
    }

    /// Every pin as (number, name) — for introspecting a loaded real symbol.
    pub fn pin_list(&self) -> Vec<(String, String)> {
        self.pins.iter().map(|(n, nm, _)| (n.clone(), nm.clone())).collect()
    }

    /// The symbol's bounding box on the sheet as `(top_left, bottom_right)` in
    /// IU, **body graphics and pins**, with the placement rotation/mirror
    /// applied. `None` for a symbol with neither graphics nor pins.
    ///
    /// This is the box to keep wires and text out of; `Builder::lint` uses the
    /// same one. Fields are NOT included — they move independently.
    pub fn bbox(&self) -> Option<(Vector2I, Vector2I)> {
        self.outline_box.map(|b| self.abs_box(b))
    }

    /// [`Sym::bbox`] with pins excluded — just the drawn body.
    pub fn body_bbox(&self) -> Option<(Vector2I, Vector2I)> {
        self.body_box.map(|b| self.abs_box(b))
    }

    fn abs_box(&self, (x0, y0, x1, y1): (i32, i32, i32, i32)) -> (Vector2I, Vector2I) {
        (
            Vector2I::new(self.pos.x + x0, self.pos.y + y0),
            Vector2I::new(self.pos.x + x1, self.pos.y + y1),
        )
    }
}

/// Symbol rotation, **counter-clockwise on the sheet**.
///
/// The sheet's +Y points DOWN, so `R90` maps a local +X offset to sheet -Y
/// (i.e. a pin that was to the right of the origin ends up above it) and a
/// local +Y offset to sheet +X. The matrices are KiCad's
/// (`SCH_SYMBOL::SetOrientation`, `SYM_ORIENT_*`):
///
/// | rot  | transform (x1,y1,x2,y2) | local (1,0) →  | local (0,1) →  |
/// |------|-------------------------|----------------|----------------|
/// | R0   | ( 1, 0, 0, 1)           | ( 1, 0) right  | ( 0, 1) down   |
/// | R90  | ( 0, 1,-1, 0)           | ( 0,-1) up     | ( 1, 0) right  |
/// | R180 | (-1, 0, 0,-1)           | (-1, 0) left   | ( 0,-1) up     |
/// | R270 | ( 0,-1, 1, 0)           | ( 0, 1) down   | (-1, 0) left   |
///
/// Worked example (the question one agent could only answer by rendering):
/// `Device:D` is drawn horizontally with the anode (pin 1) at local x =
/// -3.81 mm and the cathode (pin 2) at local x = +3.81 mm, so at `R0` the
/// cathode is on the RIGHT. Reading the table: `R90` maps local +X to sheet
/// -Y, so **`R90` puts the cathode on top**; `R270` puts it at the bottom.
/// (Verified by `rot_r90_puts_device_d_cathode_on_top` in
/// `tests/placement.rs`.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Rot {
    #[default]
    R0,
    R90,
    R180,
    R270,
}

/// Mirroring, applied **after** the rotation (KiCad composition order).
/// `Mirror::Y` flips left↔right (mirrors *about* the Y axis), `Mirror::X`
/// flips top↕bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mirror {
    #[default]
    None,
    X,
    Y,
}

impl Rot {
    fn orient_const(self) -> i32 {
        match self {
            Rot::R0 => SYM_ORIENT_0,
            Rot::R90 => SYM_ORIENT_90,
            Rot::R180 => SYM_ORIENT_180,
            Rot::R270 => SYM_ORIENT_270,
        }
    }
}

/// The `Transform` a (rot, mirror) pair produces — exposed so a generator can
/// pre-compute geometry without placing anything.
pub fn orientation_transform(rot: Rot, mirror: Mirror) -> Transform {
    let mut t = Transform::default();
    kicad_sch::sch_symbol::set_orientation(&mut t, orientation_code(rot, mirror));
    t
}

fn orientation_code(rot: Rot, mirror: Mirror) -> i32 {
    rot.orient_const()
        | match mirror {
            Mirror::None => 0,
            Mirror::X => SYM_MIRROR_X,
            Mirror::Y => SYM_MIRROR_Y,
        }
}

#[derive(Clone)]
enum PartRef {
    Synthetic(String),
    Real(String),
}

/// A placement request: which part, where, at what orientation, and
/// (optionally) where its Reference/Value text goes.
///
/// ```ignore
/// let d1 = b.place_with(
///     Place::real("Device:D", "D1", "1N4148W", "SOD-123", 100.0, 60.0)
///         .rot(Rot::R180)              // cathode up
///         .value_at(4.0, 0.0),         // value to the RIGHT of the part, on the sheet
/// );
/// ```
/// Where a field's anchor point sits relative to the text it carries.
///
/// KiCad stores a justification on the field, but only `Center`/`Center` is
/// orientation independent: `SCH_FIELD::Plot` builds the text box in the
/// symbol's *unrotated* frame and then transforms it, so a `Right`-justified
/// field renders left-justified under `Mirror::Y` or `Rot::R180`. So a
/// non-centre anchor here is *emulated*: the stored justification stays
/// `Center`/`Center` and the stored position is shifted by half the measured
/// text width ([`text_width_mm`]). The rendered result is identical and it
/// cannot flip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Anchor {
    /// The point is the text's centre (KiCad's own default for a field).
    #[default]
    Center,
    /// The point is the LEFT edge of the text — what "stack Ref and Value
    /// beside a vertical part" wants, because the two lines then share a left
    /// margin whatever their lengths.
    Left,
    /// The point is the RIGHT edge of the text.
    Right,
}

#[derive(Clone)]
pub struct Place {
    part: PartRef,
    refdes: String,
    value: String,
    footprint: String,
    pos: Vector2I,
    rot: Rot,
    mirror: Mirror,
    ref_at: Option<Vector2I>,
    value_at: Option<Vector2I>,
    ref_anchor: Anchor,
    value_anchor: Anchor,
    /// [`Place::fields_beside`]: stack Reference over Value clear of the
    /// body-and-pins bbox on this side, overriding both the library offsets and
    /// the bbox fallback.
    beside: Option<Side>,
    /// [`Place::dnp`] — `(dnp yes)` on the symbol, drawn with the DNP cross and
    /// skipped by the board/BOM unless plotted with `--plot-dnp`.
    dnp: bool,
    /// [`Place::no_bom`] — `(exclude_from_sim no) (in_bom no)`.
    exclude_from_bom: bool,
    /// [`Place::no_board`] — `(on_board no)`.
    exclude_from_board: bool,
    /// [`Place::datasheet`] — the mandatory `Datasheet` field's text.
    datasheet: Option<String>,
    /// [`Place::field`] — extra user fields, in call order.
    user_fields: Vec<(String, String, bool)>,
}

impl Place {
    /// A synthetic part defined with [`Builder::define`].
    pub fn part(name: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Place {
        Place::new(PartRef::Synthetic(name.to_string()), refdes, value, footprint, x, y)
    }

    /// A real library symbol loaded with [`Builder::load_lib`]
    /// (`"nickname:name"`).
    pub fn real(lib_id: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Place {
        Place::new(PartRef::Real(lib_id.to_string()), refdes, value, footprint, x, y)
    }

    fn new(part: PartRef, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Place {
        Place {
            part,
            refdes: refdes.to_string(),
            value: value.to_string(),
            footprint: footprint.to_string(),
            pos: at(x, y),
            rot: Rot::R0,
            mirror: Mirror::None,
            ref_at: None,
            value_at: None,
            ref_anchor: Anchor::Center,
            value_anchor: Anchor::Center,
            beside: None,
            dnp: false,
            exclude_from_bom: false,
            exclude_from_board: false,
            datasheet: None,
            user_fields: Vec::new(),
        }
    }

    /// Mark the part **Do Not Populate**.
    ///
    /// Writes `(dnp yes)` on the symbol — the thing `sch export svg --plot-dnp`
    /// draws the cross for and the thing a netlist/BOM consumer filters on.
    ///
    /// Replaces the `b.file.items.last_mut()` poke: agents were reaching into
    /// the item list right after `place_with` and relying on the undocumented
    /// "the symbol is pushed last".
    pub fn dnp(mut self, dnp: bool) -> Self {
        self.dnp = dnp;
        self
    }

    /// Exclude from the BOM (`(in_bom no)`) — a mounting hole, a test point, a
    /// fiducial.
    pub fn no_bom(mut self, exclude: bool) -> Self {
        self.exclude_from_bom = exclude;
        self
    }

    /// Exclude from the board (`(on_board no)`) — a symbol that exists only on
    /// the schematic (a net-tie note, a simulation-only part).
    pub fn no_board(mut self, exclude: bool) -> Self {
        self.exclude_from_board = exclude;
        self
    }

    /// Set the mandatory **Datasheet** field (hidden, like KiCad's own).
    pub fn datasheet(mut self, url: &str) -> Self {
        self.datasheet = Some(url.to_string());
        self
    }

    /// Add a **user field** (`MPN`, `LCSC`, `Tolerance`, …), hidden — the form
    /// a BOM reads and a sheet does not draw.
    ///
    /// Repeating a name replaces the value rather than emitting the field
    /// twice: KiCad requires field names to be unique within a symbol
    /// (`SCH_SYMBOL::AddField`), and a duplicate is a file that fails to load
    /// cleanly.
    pub fn field(self, name: &str, value: &str) -> Self {
        self.field_visible(name, value, false)
    }

    /// [`Place::field`] with explicit visibility — a *visible* user field is
    /// drawn on the sheet, so it needs somewhere to go; it is stacked under the
    /// Value text.
    pub fn field_visible(mut self, name: &str, value: &str, visible: bool) -> Self {
        assert!(
            !name.is_empty(),
            "Place::field: a user field must have a name"
        );
        match self.user_fields.iter_mut().find(|(n, _, _)| n == name) {
            Some(slot) => *slot = (name.to_string(), value.to_string(), visible),
            None => self
                .user_fields
                .push((name.to_string(), value.to_string(), visible)),
        }
        self
    }

    pub fn rot(mut self, rot: Rot) -> Self {
        self.rot = rot;
        self
    }

    pub fn mirror(mut self, mirror: Mirror) -> Self {
        self.mirror = mirror;
        self
    }

    /// Put the Reference text centred at (dx, dy) mm **from the symbol origin
    /// in SHEET coordinates** (+x right, +y down, as rendered), reading
    /// horizontally whatever the symbol's orientation.
    ///
    /// Sheet coordinates — not the library frame — because that is what you
    /// are looking at when you decide the text is in the wrong place.
    pub fn ref_at(mut self, dx: f64, dy: f64) -> Self {
        self.ref_at = Some(Vector2I::new(mm(dx), mm(dy)));
        self
    }

    /// As [`Place::ref_at`], for the Value text.
    pub fn value_at(mut self, dx: f64, dy: f64) -> Self {
        self.value_at = Some(Vector2I::new(mm(dx), mm(dy)));
        self
    }

    /// [`Place::ref_at`] with an explicit [`Anchor`]: `Anchor::Left` makes
    /// `(dx, dy)` the text's LEFT edge instead of its centre, so a stack of
    /// fields lines up.
    pub fn ref_at_anchored(mut self, dx: f64, dy: f64, anchor: Anchor) -> Self {
        self.ref_at = Some(Vector2I::new(mm(dx), mm(dy)));
        self.ref_anchor = anchor;
        self
    }

    /// [`Place::value_at`] with an explicit [`Anchor`].
    pub fn value_at_anchored(mut self, dx: f64, dy: f64, anchor: Anchor) -> Self {
        self.value_at = Some(Vector2I::new(mm(dx), mm(dy)));
        self.value_anchor = anchor;
        self
    }

    /// Stack Reference over Value **beside** the symbol, clear of its
    /// body-and-pins bounding box on `side`, with the two lines sharing a
    /// margin (left-aligned for `Side::Right`, right-aligned for `Side::Left`).
    ///
    /// This is the commonest override there is — "put the designator and the
    /// value next to this vertical resistor" — and doing it by hand needs the
    /// transformed bbox and the text width, neither of which the author had.
    /// It overrides both the library's own field offsets and the bbox fallback.
    ///
    /// `Side::Top` / `Side::Bottom` stack the pair above / below the body,
    /// centred.
    pub fn fields_beside(mut self, side: Side) -> Self {
        self.beside = Some(side);
        self
    }

    fn orientation_code(&self) -> i32 {
        orientation_code(self.rot, self.mirror)
    }

    fn explicit(&self, id: FieldT) -> Option<Vector2I> {
        match id {
            FieldT::Reference => self.ref_at,
            FieldT::Value => self.value_at,
            _ => None,
        }
    }
}

const LIB: &str = "trailcam";

/// A sheet body rectangle on the parent sheet, in mm, snapped to the schematic
/// grid like every other point in this API.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetRect {
    pub pos: Vector2I,
    pub size: Vector2I,
}

impl SheetRect {
    /// `(x, y)` = the rectangle's top-left corner in mm, `(w, h)` = its size.
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        SheetRect {
            pos: at(x, y),
            size: Vector2I::new(snap_iu(mm(w)), snap_iu(mm(h))),
        }
    }
}

/// A handle to one **placement** of a child sheet on its parent.
///
/// It names both the child *screen* (the `.kicad_sch` file holding the
/// contents, reachable with [`Builder::sheet_body`]) and the `(sheet …)` item
/// that places it (which owns the sheet pins). [`Builder::sheet_again`] makes a
/// second placement of the same screen — that is what a repeated sheet is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetHandle {
    screen: usize,
    item: usize,
}

/// One child `.kicad_sch` file: its name on disk and the `Builder` authoring it.
struct ChildScreen {
    filename: String,
    builder: Builder,
}

/// One `(sheet …)` item on this sheet, and the child screen it points at.
struct SheetRec {
    screen: usize,
    sheet: SchSheet,
}

/// Bookkeeping carried down the sheet tree while instance data is attached.
struct HierCtx {
    /// Next page number to hand out (the root sheet is page 1).
    page: u32,
    /// Every reference designator already taken **anywhere in the flattened
    /// design**. Hierarchical annotation is per instance path, and KiCad's
    /// ERC rejects two instances that resolve to the same designator
    /// (`ERCE_DUPLICATE_REFERENCE`, `sch_reference_list.cpp:676-712`).
    used: HashSet<String>,
    /// Every reference designator pinned by [`Builder::set_instance_ref`],
    /// anywhere in the tree. Reserved BEFORE annotation so an unoverridden
    /// instance cannot claim one, and so a clash is reported instead of
    /// silently renaming the instance that did not ask for anything.
    reserved: HashSet<String>,
    project: String,
}

pub struct Builder {
    pub file: SchematicFile,
    parts: HashMap<String, LibSymbol>,
    real_parts: HashMap<String, LibSymbol>,
    /// Reference designators taken **on this sheet**. Annotation namespaces are
    /// per screen while authoring (so two sheets may both author `R1`); the
    /// flat design is made unique per instance path at [`Builder::finish`] /
    /// [`Builder::save`] time.
    used_refs: HashSet<String>,
    /// The designator each placed symbol was authored with, in `file.items`
    /// symbol order — the input to per-instance-path annotation. It must be
    /// kept separately because `SCH_SYMBOL::AddHierarchicalReference` rewrites
    /// the REFERENCE field from the first instance.
    authored_refs: Vec<String>,
    /// Child screens created with [`Builder::sheet`], one per `.kicad_sch`.
    children: Vec<ChildScreen>,
    /// `(sheet …)` items on this sheet, one per placement.
    sheets: Vec<SheetRec>,
    /// The project name written into every `(instances (project …))` clause;
    /// [`Builder::save`] fills it from the root file name.
    project: String,
    /// Connection point → unit OUTWARD direction (away from the symbol body),
    /// so labels/power symbols can be stubbed clear of the pin text instead of
    /// dropped on the pin. Derived from the pin's offset from the symbol origin
    /// (convention-independent, works for both synthetic and real symbols).
    pin_dirs: HashMap<(i32, i32), (i32, i32)>,
    pwr_count: u32,
    /// nickname → absolute path of every library passed to `load_lib`, so a
    /// project `sym-lib-table` can be emitted for them.
    loaded_libs: BTreeMap<String, String>,
    /// nickname → absolute path of every FOOTPRINT library registered with
    /// [`Builder::load_fp_lib`], for the project `fp-lib-table`.
    fp_libs: BTreeMap<String, String>,
    /// Run [`Builder::cleanup_now`] from `finish`/`finish_all`/`save`.
    /// Default-ON: see that method for why, and
    /// [`Builder::set_cleanup`] for the opt-out.
    cleanup: bool,
    /// Warnings the cleanup pass raised, most recent run last.
    cleanup_warnings: Vec<String>,
    /// The library nickname [`Builder::define`]d parts are filed under, and the
    /// stem of the `.kicad_sym` [`Builder::save`] writes for them.
    /// [`Builder::with_lib_name`] changes it.
    lib_name: String,
    /// Per-placement reference-designator overrides: `(sheet …)` item index →
    /// authored ref → the ref that placement's instance must carry. Set by
    /// [`Builder::set_instance_ref`] / [`Builder::sheet_again_with_refs`].
    instance_refs: HashMap<usize, BTreeMap<String, String>>,
}

impl Builder {
    pub fn new(title: &str) -> Self {
        let mut file = SchematicFile {
            uuid: Kiid::new(),
            // KiCad 9.0.2 is the oracle; emit a version it accepts.
            version: 20250114,
            ..Default::default()
        };
        file.title_block.title = title.to_string();
        Builder {
            file,
            parts: HashMap::new(),
            real_parts: HashMap::new(),
            used_refs: HashSet::new(),
            authored_refs: Vec::new(),
            children: Vec::new(),
            sheets: Vec::new(),
            project: String::new(),
            pin_dirs: HashMap::new(),
            pwr_count: 0,
            loaded_libs: BTreeMap::new(),
            fp_libs: BTreeMap::new(),
            cleanup: true,
            cleanup_warnings: Vec::new(),
            lib_name: LIB.to_string(),
            instance_refs: HashMap::new(),
        }
    }

    /// Rename the **custom symbol library** this builder files
    /// [`Builder::define`]d parts under (default `"trailcam"`).
    ///
    /// Why it matters: the nickname is not cosmetic. It is the `lib_id`
    /// library part of every synthetic symbol, the row [`Builder::save`] writes
    /// into the project `sym-lib-table`, and the *file name* of the
    /// `.kicad_sym` it exports next to the schematic — so an unrelated project
    /// generated with this crate ended up carrying a `trailcam.kicad_sym`.
    ///
    /// Must be called before the first `define` / `place`: a nickname change
    /// after a symbol has been *placed* would leave the sheet's `lib_symbols`
    /// cache keyed under the old id, which is a silently broken file. Already
    /// `define`d parts ARE retargeted, so `Builder::new(..)` →
    /// `with_lib_name(..)` → `define(..)` and `define(..)` →
    /// `with_lib_name(..)` behave the same.
    ///
    /// `"power"` is left alone: the synthetic power symbols and `PWR_FLAG`s
    /// deliberately impersonate KiCad's own `power` library.
    pub fn with_lib_name(&mut self, nickname: &str) {
        assert!(
            self.authored_refs.is_empty() && self.file.lib_symbols.is_empty(),
            "with_lib_name({nickname:?}): a symbol has already been PLACED, so the \
             sheet's lib_symbols cache is keyed under {:?} — call this before the \
             first place*()",
            self.lib_name
        );
        let old = std::mem::replace(&mut self.lib_name, nickname.to_string());
        for ls in self.parts.values_mut() {
            if ls.lib_id.library_name == old {
                ls.lib_id = LibId::new(nickname, &ls.name);
            }
        }
    }

    /// The custom-library nickname in force — see [`Builder::with_lib_name`].
    pub fn lib_name(&self) -> &str {
        &self.lib_name
    }

    /// The project name written into `(instances (project "…"))` clauses.
    /// [`Builder::save`] defaults it to the root schematic's file name, which
    /// is what KiCad itself stores; set it explicitly when the `.kicad_pro`
    /// has a different stem.
    pub fn set_project_name(&mut self, name: &str) {
        self.project = name.to_string();
    }

    /// Define a normal (non-power) library symbol.
    pub fn define(
        &mut self,
        name: &str,
        default_value: &str,
        prefix: &str,
        pins: &[Pin],
        body: Vec<LibSymbolDrawing>,
    ) {
        let mut ls = LibSymbol::new(name);
        ls.lib_id = LibId::new(&self.lib_name, name);
        ls.unit_count = 1;
        if let Some(f) = ls.field_mut(FieldT::Reference) {
            f.set_text(prefix);
        }
        if let Some(f) = ls.field_mut(FieldT::Value) {
            f.set_text(default_value);
        }
        for d in body {
            ls.drawings.push(d);
        }
        for p in pins {
            ls.drawings.push(LibSymbolDrawing::Pin(make_lib_pin(p)));
        }
        self.parts.insert(name.to_string(), ls);
    }

    fn define_power(&mut self, kind: &str) {
        let mut ls = LibSymbol::new(kind);
        ls.lib_id = LibId::new("power", kind);
        ls.options = LibSymbolOptions::GlobalPower;
        if let Some(f) = ls.field_mut(FieldT::Reference) {
            f.set_text("#PWR");
            f.text.visible = false;
        }
        if let Some(f) = ls.field_mut(FieldT::Value) {
            f.set_text(kind);
        }
        // Single hidden power-input pin at local origin. The net name is taken
        // from the pin NAME by connectivity, so name it after the rail.
        let mut pin = SchPin::new_lib_pin();
        pin.set_number("1");
        pin.set_name(kind);
        pin.position = Vector2I::new(0, 0);
        pin.pin_type = ElectricalPinType::PowerIn;
        pin.orientation = if kind == "GND" {
            PinOrientation::Down
        } else {
            PinOrientation::Up
        };
        pin.length = Some(0);
        pin.hidden = Some(true);
        ls.drawings.push(LibSymbolDrawing::Pin(pin));
        // Minimal glyph so the symbol is visible on the sheet.
        if kind == "GND" {
            ls.drawings.push(seg(0.0, 0.0, 0.0, 1.27));
            ls.drawings.push(seg(-1.27, 1.27, 1.27, 1.27));
            ls.drawings.push(seg(-0.762, 1.905, 0.762, 1.905));
            ls.drawings.push(seg(-0.254, 2.286, 0.254, 2.286));
        } else {
            ls.drawings.push(seg(0.0, 0.0, 0.0, -1.27));
            ls.drawings.push(seg(0.0, -2.54, -0.762, -1.27));
            ls.drawings.push(seg(0.0, -2.54, 0.762, -1.27));
            ls.drawings.push(seg(0.0, -1.27, 0.0, -2.54));
        }
        self.parts.insert(kind.to_string(), ls);
    }

    /// Place a previously-defined (synthetic) part at (x, y) mm.
    pub fn place(&mut self, name: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Sym {
        self.place_with(Place::part(name, refdes, value, footprint, x, y))
    }

    /// [`Builder::place`] with an orientation. The returned [`Sym`] resolves
    /// pins through the rotation/mirror, and the label/power helpers
    /// ([`Builder::glabel`], [`Builder::power`], [`Builder::pwr_flag`]) stub
    /// from the transformed connection points.
    #[allow(clippy::too_many_arguments)]
    pub fn place_rot(
        &mut self,
        name: &str,
        refdes: &str,
        value: &str,
        footprint: &str,
        x: f64,
        y: f64,
        rot: Rot,
        mirror: Mirror,
    ) -> Sym {
        self.place_with(Place::part(name, refdes, value, footprint, x, y).rot(rot).mirror(mirror))
    }

    /// Place a [`Place`] spec (the full-control form: orientation + explicit
    /// field positions).
    pub fn place_with(&mut self, spec: Place) -> Sym {
        let ls = self.lib_symbol_of(&spec.part);
        self.place_libsym(&ls, &spec)
    }

    /// The flattened `LibSymbol` a [`Place`] names (panics with the name if it
    /// was never defined / loaded).
    fn lib_symbol_of(&self, part: &PartRef) -> LibSymbol {
        match part {
            PartRef::Synthetic(name) => self
                .parts
                .get(name.as_str())
                .unwrap_or_else(|| panic!("part {name} not defined"))
                .clone(),
            PartRef::Real(lib_id) => self
                .real_parts
                .get(lib_id.as_str())
                .unwrap_or_else(|| panic!("real part {lib_id} not loaded"))
                .clone(),
        }
    }

    /// **Place a part so that one named pin lands exactly on `point`.**
    ///
    /// `Builder::place*` positions by symbol *origin*, which is why wire-first
    /// authoring had to hard-code each part's pin offset (3.81 mm for
    /// `Device:R`) and re-derive it for every rotation. This is the inverse: the
    /// pin position is the input and the origin is solved for, using the very
    /// same transform `place_libsym` will apply, so `sym.pin(pin) == point`
    /// holds by construction at every `Rot`/`Mirror`.
    ///
    /// `pin` is matched against pin NUMBERS first, then pin NAMES (so
    /// `place_pin_at(…, "VDD", p)` works on a real library part).
    ///
    /// The `(x, y)` in the [`Place`] is ignored — `point` replaces it. Note
    /// that the resulting origin is NOT re-snapped to the 1.27 mm grid: snapping
    /// it would move the pin off `point`, which is the one promise this call
    /// makes. Pass an on-grid `point` and use parts whose pin offsets are grid
    /// multiples (every KiCad library part is) and the origin lands on-grid too.
    pub fn place_pin_at(&mut self, spec: Place, pin: &str, point: Vector2I) -> Sym {
        let ls = self.lib_symbol_of(&spec.part);
        let local = lib_pin_local(&ls, pin).unwrap_or_else(|| {
            let known: Vec<String> = ls
                .drawings
                .iter()
                .filter_map(|d| match d {
                    LibSymbolDrawing::Pin(p) => Some(format!("{}/{}", p.number, p.name)),
                    _ => None,
                })
                .collect();
            panic!(
                "place_pin_at: {} has no pin numbered or named {pin:?} (has {known:?})",
                ls.lib_id.format()
            )
        });
        let t = orientation_transform(spec.rot, spec.mirror).transform_coordinate(local);
        let mut spec = spec;
        spec.pos = Vector2I::new(point.x - t.x, point.y - t.y);
        self.place_libsym(&ls, &spec)
    }

    /// Load a real `.kicad_sym` library under `nickname`; every symbol becomes
    /// placeable by `nickname:name` via [`Builder::place_real`]. `extends`
    /// chains are flattened so derived symbols (e.g. `AMS1117-3.3`) carry the
    /// parent's pins. This exercises the kicad-sch READER on real libraries.
    pub fn load_lib(&mut self, nickname: &str, path: &str) {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let lib = kicad_sch::load_symbol_lib(&bytes, path.to_string())
            .unwrap_or_else(|e| panic!("parse {path}: {e}"));
        let all = lib.file.symbols.clone();
        for s in &all {
            let mut flat = flatten(&all, s);
            flat.lib_id = LibId::new(nickname, &s.name);
            self.real_parts.insert(format!("{nickname}:{}", s.name), flat);
        }
        // Remember where the nickname came from so `write_sym_lib_table` can
        // point a project table row at the real file (D5 / ERC noise).
        self.loaded_libs
            .insert(nickname.to_string(), std::fs::canonicalize(path)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| path.to_string()));
    }

    /// Register a **footprint** library directory (a `*.pretty`) under
    /// `nickname`, so [`Builder::save`] can emit a project `fp-lib-table` row
    /// that resolves it.
    ///
    /// Why this exists: ERC's `footprint_link_issues`
    /// (`ERC_TESTER::TestFootprintLinkIssues`, `eeschema/erc/erc.cpp:1986`,
    /// default severity **warning**) resolves every symbol's `Footprint` field
    /// through the footprint-library tables. Without a table row for the
    /// nickname it reports **once per placed part** — the exact noise shape that
    /// the round-5 `sym-lib-table` fix removed from `lib_symbol_issues` (68 and
    /// ~250 warnings → 0 on the two live designs). The check and the emission
    /// are a matched pair.
    ///
    /// Panics if `dir` is not a directory: a row pointing at nothing would just
    /// move the problem from "no library" to "footprint not found".
    pub fn load_fp_lib(&mut self, nickname: &str, dir: &str) {
        let path = std::path::Path::new(dir);
        assert!(
            path.is_dir(),
            "load_fp_lib({nickname:?}): {dir:?} is not a directory — a footprint \
             library is a `*.pretty` folder of `.kicad_mod` files"
        );
        let abs = std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| dir.to_string());
        self.fp_libs.insert(nickname.to_string(), abs);
    }

    /// Place a real library symbol previously loaded via [`Builder::load_lib`],
    /// addressed as `nickname:name`.
    pub fn place_real(&mut self, lib_id: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Sym {
        self.place_with(Place::real(lib_id, refdes, value, footprint, x, y))
    }

    /// [`Builder::place_real`] with an orientation — the entry point rotated
    /// parts need. `rot` turns the symbol **counter-clockwise as seen on the
    /// sheet** (sheet Y is down, so R90 maps local +X to sheet -Y = "up");
    /// `mirror` is applied after the rotation, matching
    /// `SCH_SYMBOL::SetOrientation(SYM_ORIENT_x | SYM_MIRROR_y)`.
    #[allow(clippy::too_many_arguments)]
    pub fn place_real_rot(
        &mut self,
        lib_id: &str,
        refdes: &str,
        value: &str,
        footprint: &str,
        x: f64,
        y: f64,
        rot: Rot,
        mirror: Mirror,
    ) -> Sym {
        self.place_with(Place::real(lib_id, refdes, value, footprint, x, y).rot(rot).mirror(mirror))
    }

    /// Shared placement core: embed the symbol in the file's `lib_symbols`
    /// cache, emit instance pins for the writer, attach the flattened
    /// `lib_symbol` for connectivity, and record the root-sheet instance.
    fn place_libsym(&mut self, ls: &LibSymbol, spec: &Place) -> Sym {
        self.ensure_cached(ls);
        let refdes = self.unique_ref(&spec.refdes);
        let pos = spec.pos;

        let mut s = SchSymbol::new();
        s.lib_id = ls.lib_id.clone();
        s.pos = pos;
        s.prefix = prefix_of(&refdes);
        s.lib_symbol = Some(Box::new(ls.clone()));
        // The ONE place the orientation is applied: everything below (pin
        // points, pin_dirs, field positions) is derived from this transform.
        s.set_orientation(spec.orientation_code());
        let transform = s.symbol.transform;

        // Power symbols (#PWR/#FLG) hide their reference, like real KiCad.
        let show_ref = !ls.is_power();
        place_field(&mut s, ls, FieldT::Reference, &refdes, show_ref, spec, transform);
        place_field(&mut s, ls, FieldT::Value, &spec.value, true, spec, transform);
        set_field(&mut s, FieldT::Footprint, &spec.footprint, pos, false);

        // R7-07: DNP / exclusion flags and the metadata fields, so nothing has
        // to reach into `file.items.last_mut()` after the fact.
        s.symbol.dnp = spec.dnp;
        s.symbol.excluded_from_bom = spec.exclude_from_bom;
        s.symbol.excluded_from_board = spec.exclude_from_board;
        if let Some(url) = &spec.datasheet {
            set_field(&mut s, FieldT::Datasheet, url, pos, false);
        }
        // Visible user fields stack UNDER the Value text (1.27 mm apart, the
        // schematic grid pitch KiCad's own autoplace uses between fields);
        // hidden ones are parked on the Value position because nothing draws
        // them.
        let value_pos = s
            .field(FieldT::Value)
            .map(|f| f.text.pos)
            .unwrap_or(pos);
        let mut drawn = 0i32;
        for (name, text, visible) in &spec.user_fields {
            let at_p = if *visible {
                drawn += 1;
                Vector2I::new(value_pos.x, value_pos.y + drawn * mm(1.27))
            } else {
                value_pos
            };
            let ord = s.next_field_ordinal();
            let mut f = SchField::new(FieldParentKind::Symbol, FieldT::User, name);
            f.set_ordinal(ord);
            f.set_text(text);
            f.text.pos = at_p;
            f.text.attrs.size = Vector2I::new(mm(DEFAULT_TEXT_MM), mm(DEFAULT_TEXT_MM));
            f.text.visible = *visible;
            s.fields.push(f);
        }

        // Instance pins (one per lib pin, matched by number) + (number, name,
        // local position) for the returned handle. Also record each pin's
        // absolute connection point → facing direction, so labels/power
        // symbols can be stubbed outward (clear of the pin text).
        let mut local = Vec::new();
        for d in &ls.drawings {
            if let LibSymbolDrawing::Pin(p) = d {
                s.pins.push(SchPin::new_symbol_pin(&p.number, "", Kiid::new()));
                local.push((p.number.clone(), p.name.clone(), p.position));
                let t = transform.transform_coordinate(p.position);
                let abs = (t.x + pos.x, t.y + pos.y);
                // Outward = which side of the BODY the pin sits outside, taken
                // from the actual body geometry rather than the (sometimes
                // author-inconsistent) pin orientation. Mapped through the
                // placement transform.
                let lo = outward_from_body(&ls.drawings, p.position);
                let to = transform.transform_coordinate(lo);
                self.pin_dirs.insert(abs, (to.x.signum(), to.y.signum()));
            }
        }

        // NOTE(kicad parity): the `(instances …)` block is NOT written here.
        // A symbol's instance key is `SCH_SHEET_PATH::Path()`
        // (`sch_symbol.cpp:886`, `sch_sheet_path.cpp:438`) — the root SHEET's
        // uuid followed by one uuid per `(sheet …)` item down to this screen —
        // and a screen does not know its own paths until the whole tree is
        // assembled. Writing `KiidPath(vec![<this file's uuid>])` here (what
        // this did before) is structurally wrong for every child sheet and
        // silently survives, because `AddHierarchicalReference` copies the
        // first instance's reference into the REFERENCE field and resolution
        // falls back to it. Annotation now happens in `materialise()`.
        self.authored_refs.push(refdes.clone());
        self.file.items.push(SchItem::Symbol(Box::new(s)));
        Sym {
            pos,
            transform,
            pins: local,
            reference: refdes,
            body_box: body_bbox(ls, transform),
            outline_box: outline_bbox(ls, transform, true),
        }
    }

    /// Place a power symbol so its pin sits exactly on `pin_at`, forming/joining
    /// the global rail named `kind` (e.g. "+12V", "+5V", "+3V3", "GND").
    /// **Legacy, order-of-magnitude-surprising: prefer
    /// [`Builder::power_on_pin`] or [`Builder::power_at`].**
    ///
    /// Place a synthetic power glyph so it joins the global rail named `kind`
    /// (e.g. `"+12V"`, `"+5V"`, `"+3V3"`, `"GND"`).
    ///
    /// The surprise (R7-08): this call has **two behaviours** chosen by the
    /// point you hand it. If `pin_at` is a known symbol pin it draws a 2.54 mm
    /// stub outward and puts the glyph at the far end; if it is a wire node it
    /// puts the glyph exactly there and draws nothing. Same call, and nothing in
    /// the name says which you will get — so the two named forms exist and this
    /// one only dispatches between them.
    pub fn power(&mut self, kind: &str, pin_at: Vector2I) {
        if self.is_pin_point(pin_at) {
            self.power_on_pin(kind, pin_at);
        } else {
            self.power_at(kind, pin_at);
        }
    }

    /// Place a synthetic power glyph for rail `kind` **exactly at `p`**, drawing
    /// no wire. Use it on a wire node, a junction or a routed corner.
    pub fn power_at(&mut self, kind: &str, p: Vector2I) -> Sym {
        if !self.parts.contains_key(kind) {
            self.define_power(kind);
        }
        let refdes = self.next_pwr_ref();
        let ls = self.parts.get(kind).unwrap().clone();
        self.place_libsym_at(&ls, &refdes, kind, p)
    }

    /// Place a synthetic power glyph for rail `kind` on a **symbol pin**: a
    /// 2.54 mm stub is drawn outward from the pin (clear of its name text) and
    /// the glyph sits at the stub's far end.
    ///
    /// Panics if `pin` is not a pin connection point of a placed symbol — the
    /// whole point of the split is that "I meant a pin" is checkable.
    pub fn power_on_pin(&mut self, kind: &str, pin: Vector2I) -> Sym {
        assert!(
            self.is_pin_point(pin),
            "power_on_pin({kind:?}, {}): that is not a pin connection point of any \
             placed symbol — use power_at() for a wire node",
            fmt_mm(pin)
        );
        let (q, _) = self.stub(pin);
        self.power_at(kind, q)
    }

    /// Place a **real** library power symbol (`"power:GND"`, `"power:+3V3"`, …
    /// from a library loaded with [`Builder::load_lib`]) so its pin lands on
    /// `p`, with the `#PWRnn` reference allocated automatically.
    ///
    /// This is what `power()` cannot do: the synthetic glyph is a stand-in, and
    /// a design that wants KiCad's own artwork previously needed
    /// `place_real("power:GND", "#PWR07", …)` plus the author's own `#PWR`
    /// counter, kept in step with `power()`'s counter by hand.
    ///
    /// The symbol is positioned by its **pin**, not its origin, so it works for
    /// any library part whatever its internal offset. `p` is treated the way
    /// [`Builder::power_at`] treats it — exactly, with no stub; pass
    /// `power_real_on_pin` for the stubbed form.
    pub fn power_real(&mut self, lib_id: &str, p: Vector2I) -> Sym {
        let ls = self.lib_symbol_of(&PartRef::Real(lib_id.to_string()));
        let value = ls.name.clone();
        let refdes = self.next_pwr_ref();
        let pin = first_pin_number(&ls).unwrap_or_else(|| {
            panic!("power_real({lib_id:?}): that symbol has no pins, so it cannot join a rail")
        });
        self.place_pin_at(
            Place::real(lib_id, &refdes, &value, "", 0.0, 0.0),
            &pin,
            p,
        )
    }

    /// [`Builder::power_real`] on a **symbol pin**: stub outward 2.54 mm first,
    /// exactly like [`Builder::power_on_pin`].
    pub fn power_real_on_pin(&mut self, lib_id: &str, pin: Vector2I) -> Sym {
        assert!(
            self.is_pin_point(pin),
            "power_real_on_pin({lib_id:?}, {}): that is not a pin connection point \
             of any placed symbol — use power_real() for a wire node",
            fmt_mm(pin)
        );
        let (q, _) = self.stub(pin);
        self.power_real(lib_id, q)
    }

    /// **Draw a wire outward from a pin** (away from its body, clear of the pin
    /// name text) and return the far end.
    ///
    /// The public, length-controlled form of the 2.54 mm stub `power()`,
    /// `glabel()` and `hier_label()` draw for you. It is what breaks up a stack
    /// of power symbols on a 2.54 mm pin pitch: give adjacent pins different
    /// stub lengths and the glyphs stop landing on each other.
    ///
    /// ```ignore
    /// b.power_on_pin_len("+3V3", u.pin("3"), 2.54);
    /// b.power_on_pin_len("+3V3", u.pin("5"), 7.62);  // clear of the first
    /// ```
    ///
    /// Panics if `pin` is not a pin connection point — the direction is the
    /// pin's, and there is none to take otherwise.
    pub fn pin_stub(&mut self, pin: Vector2I, len_mm: f64) -> Vector2I {
        let &(ux, uy) = self.pin_dirs.get(&(pin.x, pin.y)).unwrap_or_else(|| {
            panic!(
                "pin_stub({}, {len_mm}): that is not a pin connection point of any \
                 placed symbol",
                fmt_mm(pin)
            )
        });
        assert!(
            ux != 0 || uy != 0,
            "pin_stub({}): this pin has no outward direction (its connection point \
             is inside its own body)",
            fmt_mm(pin)
        );
        let len = snap_iu(mm(len_mm));
        let q = Vector2I::new(pin.x + ux * len, pin.y + uy * len);
        if q != pin {
            self.wire(pin, q);
        }
        q
    }

    /// [`Builder::power_on_pin`] with an explicit stub length — the one-call form
    /// of `power_at(kind, pin_stub(pin, len_mm))`, which the borrow checker will
    /// not let you write inline.
    pub fn power_on_pin_len(&mut self, kind: &str, pin: Vector2I, len_mm: f64) -> Sym {
        let q = self.pin_stub(pin, len_mm);
        self.power_at(kind, q)
    }

    /// Is `p` the connection point of a pin of an already-placed symbol?
    ///
    /// This is the predicate `power()` dispatches on, exposed because an author
    /// who has to know cannot otherwise find out.
    pub fn is_pin_point(&self, p: Vector2I) -> bool {
        self.pin_dirs.contains_key(&(p.x, p.y))
    }

    /// The next free `#PWRnn` reference. Shared by every power/flag placement
    /// (synthetic and real) so one counter covers the sheet.
    fn next_pwr_ref(&mut self) -> String {
        loop {
            self.pwr_count += 1;
            let cand = format!("#PWR{:02}", self.pwr_count);
            if !self.used_refs.contains(&cand) {
                return cand;
            }
        }
    }

    /// `place_libsym` for an already-computed IU position (power symbols and
    /// flags, which are positioned from a pin point, not from mm).
    fn place_libsym_at(&mut self, ls: &LibSymbol, refdes: &str, value: &str, pos: Vector2I) -> Sym {
        let mut spec = Place::new(PartRef::Synthetic(String::new()), refdes, value, "", 0.0, 0.0);
        spec.pos = pos;
        self.place_libsym(ls, &spec)
    }

    /// Draw a short wire stub from a pin's connection point `p` outward (clear
    /// of the pin text) and return the stub's far end + a matching label spin.
    /// If `p` is not a known pin (e.g. a wire midpoint), returns `p` unchanged.
    fn stub(&mut self, p: Vector2I) -> (Vector2I, SpinStyle) {
        let Some(&(ux, uy)) = self.pin_dirs.get(&(p.x, p.y)) else {
            return (p, SpinStyle::Right);
        };
        if ux == 0 && uy == 0 {
            return (p, SpinStyle::Right);
        }
        // One grid unit: enough to lift the label off the pin text, short
        // enough that stubs from facing pins of adjacent parts don't overlap.
        let len = mm(2.54);
        let q = Vector2I::new(p.x + ux * len, p.y + uy * len);
        self.wire(p, q);
        let spin = if ux > 0 {
            SpinStyle::Right
        } else if ux < 0 {
            SpinStyle::Left
        } else if uy > 0 {
            SpinStyle::Bottom
        } else {
            SpinStyle::Up
        };
        (q, spin)
    }

    fn define_pwr_flag(&mut self, rail: &str) {
        let name = format!("FLG_{rail}");
        let mut ls = LibSymbol::new(&name);
        ls.lib_id = LibId::new("power", &name);
        ls.options = LibSymbolOptions::GlobalPower;
        if let Some(f) = ls.field_mut(FieldT::Reference) {
            f.set_text("#FLG");
            f.text.visible = false;
        }
        if let Some(f) = ls.field_mut(FieldT::Value) {
            f.set_text(rail);
        }
        let mut pin = SchPin::new_lib_pin();
        pin.set_number("1");
        pin.set_name(rail);
        pin.position = Vector2I::new(0, 0);
        pin.pin_type = ElectricalPinType::PowerOut;
        pin.orientation = PinOrientation::Up;
        pin.length = Some(0);
        pin.hidden = Some(true);
        ls.drawings.push(LibSymbolDrawing::Pin(pin));
        self.parts.insert(name, ls);
    }

    /// KiCad PWR_FLAG equivalent: drop a hidden power-OUTPUT source onto `rail`
    /// so ERC sees the rail as driven (use on rails fed only by passive nodes,
    /// e.g. a switching-regulator output).
    pub fn pwr_flag(&mut self, rail: &str, pin_at: Vector2I) {
        let name = format!("FLG_{rail}");
        if !self.parts.contains_key(&name) {
            self.define_pwr_flag(rail);
        }
        let (q, _) = self.stub(pin_at);
        self.pwr_count += 1;
        let refdes = format!("#FLG{:02}", self.pwr_count);
        let ls = self.parts.get(&name).unwrap().clone();
        self.place_libsym_at(&ls, &refdes, rail, q);
    }

    /// Attach JLCPCB/LCSC manufacturing data to an already-placed symbol,
    /// addressed by its FINAL reference designator (after collision
    /// renumbering). Overrides the Footprint field with the JLC footprint name
    /// (a bare `<name>.kicad_mod` basename that lives in some `*.pretty` under
    /// the footprint search path — pcbr resolves it by scanning) and appends a
    /// user `LCSC` field carrying the part number, which JLCPCB assembly reads.
    /// Panics if `refdes` was never placed (a loud BOM-vs-schematic mismatch).
    pub fn set_jlc(&mut self, refdes: &str, lcsc: &str, footprint: &str) {
        let sym = self
            .file
            .items
            .iter_mut()
            .find_map(|it| match it {
                SchItem::Symbol(s)
                    if s.field(FieldT::Reference).map(|f| f.text.text.as_str()) == Some(refdes) =>
                {
                    Some(s)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("set_jlc: no placed symbol with reference {refdes}"));

        // Override the Footprint field text (keeps geometry/visibility).
        if let Some(f) = sym.field_mut(FieldT::Footprint) {
            f.set_text(footprint);
        }

        // Append (or update) a user "LCSC" field with the part number.
        if let Some(f) = sym
            .fields
            .iter_mut()
            .find(|f| f.id == FieldT::User && f.name == "LCSC")
        {
            f.set_text(lcsc);
        } else {
            let ord = sym.next_field_ordinal();
            let mut f = SchField::new(FieldParentKind::Symbol, FieldT::User, "LCSC");
            f.set_ordinal(ord);
            f.set_text(lcsc);
            f.text.pos = Vector2I::new(sym.pos.x, sym.pos.y + mm(6.0));
            f.text.visible = false; // metadata, not drawn on the sheet
            sym.fields.push(f);
        }
    }

    /// **Move one field of an already-placed symbol**, addressed by its FINAL
    /// reference designator, to `(dx, dy)` mm from the symbol origin in SHEET
    /// coordinates — the same frame [`Place::ref_at`] uses.
    ///
    /// [`Place`] covers everything placed through `place_with`, but the power
    /// and flag helpers ([`Builder::power_at`], [`Builder::pwr_flag`]) build
    /// their own `Place` internally, so a rail glyph whose `Value` text lands on
    /// a neighbouring label had nowhere to go. Pass the reference the helper
    /// returned:
    ///
    /// ```ignore
    /// let g = b.power_on_pin("GND", u.pin("15"));
    /// b.set_field_pos(g.reference(), FieldT::Value, -3.81, 2.54);
    /// ```
    ///
    /// Panics if no placed symbol on this screen has that reference.
    pub fn set_field_pos(&mut self, refdes: &str, id: FieldT, dx: f64, dy: f64) {
        let d = (mm(dx), mm(dy));
        for it in &mut self.file.items {
            let SchItem::Symbol(s) = it else { continue };
            if s.field(FieldT::Reference).map(|f| f.text.text.as_str()) != Some(refdes) {
                continue;
            }
            let pos = Vector2I::new(s.pos.x + d.0, s.pos.y + d.1);
            if let Some(f) = s.field_mut(id) {
                f.text.pos = pos;
            }
            return;
        }
        panic!("set_field_pos: no placed symbol on this screen has reference {refdes:?}");
    }

    pub fn wire(&mut self, a: Vector2I, b: Vector2I) {
        let mut w = SchLine::new(a, SchLayerId::Wire);
        w.end = b;
        self.file.items.push(SchItem::Line(w));
    }

    pub fn junction(&mut self, p: Vector2I) {
        self.file
            .items
            .push(SchItem::Junction(SchJunction::new(p, 0, SchLayerId::Junction)));
    }

    /// A multi-segment wire run: one wire between each consecutive pair of
    /// points (an L- or Z-route in one call). Repeated points are skipped so a
    /// run never emits a zero-length wire.
    pub fn wires(&mut self, pts: &[Vector2I]) {
        for pair in pts.windows(2) {
            if pair[0] != pair[1] {
                self.wire(pair[0], pair[1]);
            }
        }
    }

    /// An L-route from `a` to `b` that goes **horizontal first**, then
    /// vertical. Returns the corner.
    ///
    /// The one-liner every generator wrote by hand: `wires(&[a, at(b.x, a.y),
    /// b])` with the corner spelled out in absolute coordinates. Degenerate
    /// routes (already aligned) emit ONE wire, and `a == b` emits none.
    pub fn route_hv(&mut self, a: Vector2I, b: Vector2I) -> Vector2I {
        let corner = Vector2I::new(b.x, a.y);
        self.wires(&[a, corner, b]);
        corner
    }

    /// An L-route from `a` to `b` that goes **vertical first**, then
    /// horizontal. Returns the corner. See [`Builder::route_hv`].
    pub fn route_vh(&mut self, a: Vector2I, b: Vector2I) -> Vector2I {
        let corner = Vector2I::new(a.x, b.y);
        self.wires(&[a, corner, b]);
        corner
    }

    /// A Z-route from `a` to `b` with the dog-leg on the vertical line `x`:
    /// horizontal to `x`, vertical to `b.y`, horizontal to `b`.
    pub fn route_z_h(&mut self, a: Vector2I, b: Vector2I, x: i32) -> Vector2I {
        self.wires(&[a, Vector2I::new(x, a.y), Vector2I::new(x, b.y), b]);
        Vector2I::new(x, a.y)
    }

    /// A Z-route from `a` to `b` with the dog-leg on the horizontal line `y`.
    pub fn route_z_v(&mut self, a: Vector2I, b: Vector2I, y: i32) -> Vector2I {
        self.wires(&[a, Vector2I::new(a.x, y), Vector2I::new(b.x, y), b]);
        Vector2I::new(a.x, y)
    }

    /// **Order-preserving fan-out**: route `pins[i]` to sheet row `rows[i]`,
    /// every route ending at `x_out`, through its own vertical lane so no two
    /// routes overlap collinearly and (for the intended monotone case) none
    /// cross.
    ///
    /// Each route is `pin → (lane, pin.y) → (lane, row) → (x_out, row)`; the
    /// lane column is a distinct 2.54 mm step between the pin column and
    /// `x_out`. Returns each route's final point `(x_out, rows[i])`, in input
    /// order, ready to label or wire on.
    ///
    /// Contract, asserted: `pins.len() == rows.len()`, the pins are strictly
    /// monotone in y and the rows are monotone the same way (that is what
    /// "order preserving" means, and it is what a pin header wired to a
    /// re-ordered connector needs). Lanes are handed out **furthest-travelling
    /// route first**, which is what makes the routes non-crossing when the rows
    /// all lie on one side of the pin column; `Builder::lint` catches anything
    /// unusual that falls outside that case.
    ///
    /// Purely geometric: it adds no junctions, because a fan is n separate
    /// nets.
    pub fn fan(&mut self, pins: &[Vector2I], rows: &[i32], x_out: i32) -> Vec<Vector2I> {
        assert_eq!(
            pins.len(),
            rows.len(),
            "fan: {} pins but {} rows",
            pins.len(),
            rows.len()
        );
        if pins.is_empty() {
            return Vec::new();
        }
        let down = pins.last().unwrap().y > pins[0].y;
        for w in pins.windows(2) {
            assert!(
                (w[1].y > w[0].y) == down && w[1].y != w[0].y,
                "fan: pins must be strictly monotone in y (got {:?} then {:?})",
                w[0],
                w[1]
            );
        }
        for w in rows.windows(2) {
            assert!(
                w[1] != w[0] && (w[1] > w[0]) == down,
                "fan: rows must be distinct and run the same way as the pins \
                 (got {} then {}), otherwise the routes cross or overlap by \
                 construction",
                w[0],
                w[1]
            );
        }

        // Lane direction: away from the pin column, towards `x_out`.
        let step = if x_out >= pins[0].x { mm(2.54) } else { -mm(2.54) };
        // Is the row block on the far side (in y) of the pins? The route that
        // travels FURTHEST in y takes the OUTERMOST lane, so a route's final
        // horizontal never re-crosses an inner lane.
        let pin_mid = (pins[0].y as i64 + pins.last().unwrap().y as i64) / 2;
        let row_mid = (rows[0] as i64 + *rows.last().unwrap() as i64) / 2;
        let n = pins.len() as i32;
        let rows_below = row_mid >= pin_mid;

        let mut out = Vec::with_capacity(pins.len());
        for (i, (&p, &row)) in pins.iter().zip(rows.iter()).enumerate() {
            // `rank` 0 = outermost lane. With rows below, the topmost pin
            // travels furthest; with rows above, the bottom-most one does.
            let rank = if rows_below == down { i as i32 } else { n - 1 - i as i32 };
            let lane = p.x + step * (n - rank);
            let end = Vector2I::new(x_out, row);
            self.wires(&[p, Vector2I::new(lane, p.y), Vector2I::new(lane, row), end]);
            out.push(end);
        }
        out
    }

    /// **Make `p` a proper tee**: split every already-emitted wire that passes
    /// *through* `p` into two segments meeting there, and drop a junction dot.
    ///
    /// Call it after the wires that cross at `p` exist.
    ///
    /// Why this exists rather than "just add a junction": a branch whose END
    /// lands in the MIDDLE of an unsplit trunk is the one schematic geometry
    /// whose meaning is **version-dependent**.
    ///
    /// * no junction → two nets in every KiCad, and in this port;
    /// * junction, trunk NOT split → **one** net in this port and in KiCad
    ///   master (`CONNECTION_GRAPH::updateItemConnectivity` gained an explicit
    ///   junction-at-wire-midpoint block in commit `6b8479c9`, 2026-03-02,
    ///   "Fix pin connectivity when junction is at wire midpoint", upstream
    ///   issue 23143) — but **two** nets in every 9.0.x, which predates that
    ///   fix. Silently: it changes the netlist, and therefore the board;
    /// * junction, trunk split → one net in every version. That is what this
    ///   does, so the sheet means the same thing wherever it is opened.
    ///
    /// The interactive wire tool always splits, which is why no file the GUI
    /// produced carries the ambiguous form (0 of 350 corpus schematics). Only a
    /// programmatic author can create it — hence this helper.
    pub fn tee(&mut self, p: Vector2I) {
        let mut split = Vec::new();
        for item in &mut self.file.items {
            let SchItem::Line(w) = item else { continue };
            if w.common.layer != SchLayerId::Wire {
                continue;
            }
            if !strictly_inside_segment(w.start, w.end, p) {
                continue;
            }
            // Shorten this segment to end at `p`, and remember the remainder.
            let far = w.end;
            w.end = p;
            split.push(far);
        }
        for far in split {
            self.wire(p, far);
        }
        if !self.file.items.iter().any(
            |it| matches!(it, SchItem::Junction(j) if j.pos == p),
        ) {
            self.junction(p);
        }
    }

    // -----------------------------------------------------------------
    // Schematic cleanup (R7-03) — what the wire tool does for a human
    // -----------------------------------------------------------------

    /// Turn the `finish()`-time schematic cleanup off (it is **on** by
    /// default).
    ///
    /// Leave it on unless you are deliberately pinning raw file geometry: the
    /// pass only ever makes the written sheet mean the same thing eeschema
    /// would give it, and running it is what makes `tee()` order-independent.
    pub fn set_cleanup(&mut self, on: bool) {
        self.cleanup = on;
    }

    /// The warnings the last cleanup run raised (also printed to stderr).
    pub fn cleanup_warnings(&self) -> &[String] {
        &self.cleanup_warnings
    }

    /// **Run the schematic cleanup now**, over this screen and every child
    /// screen, and return the warnings. Called automatically by
    /// [`Builder::finish`] / [`Builder::finish_all`] / [`Builder::save`] unless
    /// [`Builder::set_cleanup`] turned it off; call it by hand to see the
    /// result mid-authoring.
    ///
    /// Three things happen, in this order:
    ///
    /// 1. **Exact duplicate wires are removed** (same two endpoints, either
    ///    way round) and warned about. Drawing a chained run as overlapping
    ///    collinear wires is the authoring mistake that produces them.
    /// 2. **Partially overlapping collinear wires are warned about** but left
    ///    alone. They are not a connectivity error, but they are always a
    ///    drafting mistake, they hide a duplicated trunk, and merging them
    ///    automatically could delete a segment the author meant to keep. (For
    ///    comparison, KiCad only trims an overlap in one narrow interactive
    ///    case — `SCH_LINE_WIRE_BUS_TOOL::TrimOverLappingWires`,
    ///    `sch_line_wire_bus_tool.cpp:1353`, which needs a *selection* to
    ///    decide what to trim against.)
    /// 3. **Junctions are added where one is needed, and every wire is split
    ///    at every junction.** This is the pass that makes authoring order
    ///    irrelevant:
    ///    * `tee(p)` called BEFORE the trunk through `p` existed left a dot and
    ///      an unsplit trunk. Cleanup splits it.
    ///    * a branch drawn so its END lands mid-trunk, with no `tee` at all,
    ///      is the geometry whose meaning is version-dependent (see
    ///      [`Builder::tee`]). Cleanup gives it a dot and splits the trunk, so
    ///      it means one net everywhere.
    ///
    /// NOTE(kicad parity), read at
    /// `87de73b20bb971b71dcf7f67d54867249acbeb98`: step 3 is
    /// `SCH_LINE_WIRE_BUS_TOOL::AddJunctionsIfNeeded` →
    /// `AddJunction` → `BreakSegments`
    /// (`eeschema/tools/sch_line_wire_bus_tool.cpp:1397`, `:1485`, `:1444`)
    /// plus `BreakSegmentsOnJunctions` (`:1459`), with the "is a junction
    /// needed here?" predicate being `SCH_SCREEN::IsExplicitJunctionNeeded`
    /// (`eeschema/sch_screen.cpp:538`) over
    /// `JUNCTION_HELPERS::AnalyzePoint` (`eeschema/junction_helpers.cpp:32`).
    /// [`needs_junction_at`] is the port of that predicate, including the
    /// collinear pre-merge and the deferred mid-point exit angles — which is
    /// why a plain L-corner or a straight continuation gets no dot, and three
    /// wire ends or a wire end on a trunk do.
    ///
    /// So a branch whose end lands mid-trunk **connects in eeschema too**: the
    /// wire tool adds the dot for you the moment you release the mouse. This
    /// pass is not inventing a rule, it is catching up with the interactive
    /// editor, which is why it is default-on.
    pub fn cleanup_now(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();
        self.cleanup_tree(&mut warnings);
        warnings
    }

    fn cleanup_tree(&mut self, warnings: &mut Vec<String>) {
        let start = warnings.len();
        self.dedupe_wires(warnings);
        self.warn_collinear_overlaps(warnings);
        self.break_and_junction();
        self.cleanup_warnings = warnings[start..].to_vec();
        for w in &self.cleanup_warnings {
            eprintln!("trailcam-gen cleanup: {w}");
        }
        for c in &mut self.children {
            c.builder.cleanup_tree(warnings);
        }
    }

    /// Step 1: drop exact duplicate wires (same endpoints, either order).
    fn dedupe_wires(&mut self, warnings: &mut Vec<String>) {
        let mut seen: HashSet<(i32, i32, i32, i32)> = HashSet::new();
        let mut drop_idx: HashSet<usize> = HashSet::new();
        for (i, a, b) in wire_segments(&self.file) {
            let key = if (a.x, a.y) <= (b.x, b.y) {
                (a.x, a.y, b.x, b.y)
            } else {
                (b.x, b.y, a.x, a.y)
            };
            if !seen.insert(key) {
                drop_idx.insert(i);
                warnings.push(format!(
                    "duplicate wire {} → {} removed",
                    fmt_mm(a),
                    fmt_mm(b)
                ));
            }
        }
        if drop_idx.is_empty() {
            return;
        }
        let mut n = 0usize;
        self.file.items.retain(|_| {
            let keep = !drop_idx.contains(&n);
            n += 1;
            keep
        });
    }

    /// Step 2: warn about collinear wires whose spans overlap in more than a
    /// point (a duplicated or unsplit trunk).
    fn warn_collinear_overlaps(&mut self, warnings: &mut Vec<String>) {
        let wires = wire_segments(&self.file);
        for (i, &(_, a1, b1)) in wires.iter().enumerate() {
            for &(_, a2, b2) in &wires[i + 1..] {
                if collinear_overlap_len(a1, b1, a2, b2) > 0 {
                    warnings.push(format!(
                        "overlapping collinear wires {} → {} and {} → {}: one net, \
                         two segments over the shared span — draw the run as \
                         abutting wires (`wires(&[..])`) instead",
                        fmt_mm(a1),
                        fmt_mm(b1),
                        fmt_mm(a2),
                        fmt_mm(b2)
                    ));
                }
            }
        }
    }

    /// Connection points of sheet pins that are **not yet** in `file.items`.
    ///
    /// A `(sheet …)` item lives in `self.sheets` until `materialise()` folds it
    /// in, so anything that inspects `file.items` alone — the cleanup pass,
    /// [`Builder::lint`] — would not see a wire's far end landing on a sheet pin
    /// and would call it dangling. Both ask for this list as well.
    pub fn pending_sheet_pins(&self) -> Vec<Vector2I> {
        self.sheets
            .iter()
            .flat_map(|rec| rec.sheet.pins.iter().map(|p| p.label.text.text.pos))
            .collect()
    }

    /// Step 3: add every needed junction, then split every wire at every
    /// junction.
    fn break_and_junction(&mut self) {
        // Decide from the ORIGINAL geometry: breaking a segment never changes
        // which points are junctions, so one pass is enough and the result does
        // not depend on the order the points are visited in.
        let mut candidates: Vec<Vector2I> = Vec::new();
        for (_, a, b) in wire_segments(&self.file) {
            candidates.push(a);
            candidates.push(b);
        }
        let mut dots: HashSet<(i32, i32)> = HashSet::new();
        for it in &self.file.items {
            match it {
                SchItem::Junction(j) => {
                    candidates.push(j.pos);
                    dots.insert((j.pos.x, j.pos.y));
                }
                SchItem::Symbol(s) => candidates.extend(symbol_pin_points(s).into_iter().map(|(_, p)| p)),
                _ => {}
            }
        }
        candidates.extend(label_points(&self.file));
        candidates.extend(sheet_pin_points(&self.file).into_iter().map(|(_, p)| p));
        let pending = self.pending_sheet_pins();
        candidates.extend(pending.iter().copied());
        candidates.sort_by_key(|p| (p.x, p.y));
        candidates.dedup();

        let mut add: Vec<Vector2I> = Vec::new();
        let mut split_at: Vec<Vector2I> = Vec::new();
        for p in candidates {
            let has_dot = dots.contains(&(p.x, p.y));
            let is_j = needs_junction_at(&self.file, p, has_dot, &pending);
            if is_j && !has_dot {
                add.push(p);
            }
            if is_j || has_dot {
                split_at.push(p);
            }
        }
        for p in split_at {
            self.split_wires_at(p);
        }
        for p in add {
            self.junction(p);
        }
    }

    /// Split every wire that passes strictly through `p` into two segments
    /// meeting there (`SCH_LINE_WIRE_BUS_TOOL::BreakSegments`, which uses
    /// `SCH_SCREEN::GetBusesAndWires( p, /* aIgnoreEndpoints */ true )` —
    /// `sch_screen.cpp:1324` — so a wire that merely ENDS at `p` is left
    /// alone).
    fn split_wires_at(&mut self, p: Vector2I) {
        let mut split = Vec::new();
        for item in &mut self.file.items {
            let SchItem::Line(w) = item else { continue };
            if w.common.layer != SchLayerId::Wire {
                continue;
            }
            if !strictly_inside_segment(w.start, w.end, p) {
                continue;
            }
            let far = w.end;
            w.end = p;
            split.push(far);
        }
        for far in split {
            self.wire(p, far);
        }
    }

    pub fn no_connect(&mut self, p: Vector2I) {
        self.file.items.push(SchItem::NoConnect(SchNoConnect::new(p)));
    }

    /// A single global label connected to pin point `p` via a short stub so the
    /// label text sits clear of the pin.
    pub fn glabel(&mut self, p: Vector2I, name: &str) {
        self.glabel_shaped(p, name, LabelFlagShape::Bidi);
    }

    /// [`Builder::glabel`] with an explicit **flag shape** (Input / Output /
    /// Bidi / Tristate / Passive), keeping the automatic stub and spin.
    ///
    /// The shape is the arrow drawn on the flag — the thing that tells a reader
    /// which way the signal goes, and the reason both live generators were
    /// pushing `SchGlobalLabel` onto `file.items` by hand.
    pub fn glabel_shaped(&mut self, p: Vector2I, name: &str, shape: LabelFlagShape) {
        let (q, spin) = self.stub(p);
        let mut l = SchGlobalLabel::new(q, name);
        l.label.shape = shape;
        l.label.set_spin_style(spin);
        self.file.items.push(SchItem::GlobalLabel(l));
    }

    /// A global label at **exactly `p`** with an explicit spin and shape: no
    /// stub, no guessing.
    ///
    /// [`SpinStyle`] is the direction the label's flag points AWAY from its
    /// connection point — `Right` for a label read left-to-right off the right
    /// end of a wire, `Left` off the left end, `Up`/`Bottom` for a vertical run.
    pub fn glabel_at(&mut self, p: Vector2I, name: &str, spin: SpinStyle, shape: LabelFlagShape) {
        let mut l = SchGlobalLabel::new(p, name);
        l.label.shape = shape;
        l.label.set_spin_style(spin);
        self.file.items.push(SchItem::GlobalLabel(l));
    }

    /// A **local label** — the plain `(label …)` that names a net inside one
    /// screen, which this API had no call for at all.
    ///
    /// Stubbed and spun automatically like [`Builder::glabel`] when `p` is a
    /// symbol pin point; placed exactly at `p` otherwise.
    ///
    /// A local label's text is drawn **beside its connection point, clear of the
    /// wire** (`SCH_LABEL_BASE::GetSchematicTextOffset`: `round(0.15 × size) +
    /// pen width` on the axis across the run), and it extends away from the
    /// anchor by its *rendered* width, which is the number an author cannot
    /// guess. Measure it with [`text_width_mm`] and space the labels along the
    /// run:
    ///
    /// ```ignore
    /// let mut x = first_branch_x;
    /// for name in names {
    ///     b.label_at(at(x, trunk_y), name, SpinStyle::Right);
    ///     x += text_width_mm(name, DEFAULT_TEXT_MM) + 1.27; // no overprint
    /// }
    /// ```
    ///
    /// Measured, for the record: at the default 1.27 mm height a label box is
    /// ≈1.75 mm tall and sits ≈0.35 mm off its wire, so labels on adjacent
    /// **2.54 mm rows** do *not* collide — only names spaced along a run by less
    /// than their width do. [`crate::lint::LintKind::TextOverText`] reports both.
    pub fn label(&mut self, p: Vector2I, name: &str) {
        let (q, spin) = self.stub(p);
        self.label_at(q, name, spin);
    }

    /// A local label at **exactly `p`** with an explicit spin — the
    /// placement-controlled form, for a label on a wire that no pin defines.
    pub fn label_at(&mut self, p: Vector2I, name: &str, spin: SpinStyle) {
        let mut l = kicad_sch::SchLabel::new(p, name);
        l.label.set_spin_style(spin);
        self.file.items.push(SchItem::Label(l));
    }

    /// Connect every point in `pts` onto one named net via coincident global
    /// labels.
    pub fn net(&mut self, name: &str, pts: &[Vector2I]) {
        for &p in pts {
            self.glabel(p, name);
        }
    }

    /// Free-standing notes text.
    pub fn text(&mut self, p: Vector2I, s: &str) {
        self.file
            .items
            .push(SchItem::Text(SchText::new(p, s, SchLayerId::Notes)));
    }

    /// **Move everything already authored on THIS screen by (dx, dy) mm.**
    ///
    /// Re-homing a flat block onto its own page needed a hand-written shifter
    /// over symbols and their fields, wires, junctions, no-connects, every label
    /// kind, text and shapes — including rebuilding `ShapePolySet` outlines by
    /// hand (R7-12).
    ///
    /// **What moves, exhaustively** (the enumeration is the contract; a
    /// "silently ignores some child kinds" translate is worse than none):
    ///
    /// | item | what is shifted |
    /// |---|---|
    /// | `Symbol` | position **and every field's text position** |
    /// | `Line` (wire / bus / notes) | start, end |
    /// | `Junction`, `NoConnect`, `BusEntry` | position |
    /// | `Label`, `GlobalLabel`, `HierLabel`, `DirectiveLabel` | position **and their fields** (a global label's intersheet-refs field) |
    /// | `Text` | position |
    /// | `TextBox`, `RuleArea` | the box outline and the text |
    /// | `Shape` | start, end, arc centre/mid, every bezier point, every `ShapePolySet` outline and hole |
    /// | `Bitmap` | position |
    /// | `Sheet` | body position, its fields, and every sheet pin — including a `(sheet …)` not yet folded into `file.items` |
    ///
    /// **What it PANICS on rather than silently skipping**: `Table` and `Group`.
    /// A table's cell geometry and a group's membership are not a simple offset
    /// and this has no test coverage for them, so it refuses loudly.
    ///
    /// **What it deliberately does NOT move**: the contents of *child screens*.
    /// A child `.kicad_sch` has its own coordinate space; moving the parent's
    /// `(sheet …)` rectangle is the whole of "move the sheet". Call `translate`
    /// on the child builder ([`Builder::sheet_body`]) to move its insides.
    ///
    /// `(dx, dy)` are **snapped to the 1.27 mm grid** like every other point in
    /// this API, so an on-grid sheet stays on-grid.
    pub fn translate(&mut self, dx: f64, dy: f64) {
        self.translate_iu(at(dx, dy));
    }

    /// [`Builder::translate`] in internal units, unsnapped — for shifting by a
    /// delta that was computed from existing geometry.
    pub fn translate_iu(&mut self, d: Vector2I) {
        if d.x == 0 && d.y == 0 {
            return;
        }
        for it in &mut self.file.items {
            move_item(it, d);
        }
        // `(sheet …)` items still in the pending list (before `materialise`).
        for rec in &mut self.sheets {
            move_sheet(&mut rec.sheet, d);
        }
        // The pin-point → outward-direction map is keyed by absolute position.
        self.pin_dirs = self
            .pin_dirs
            .drain()
            .map(|((x, y), v)| ((x + d.x, y + d.y), v))
            .collect();
    }

    // -----------------------------------------------------------------
    // Hierarchical sheets
    // -----------------------------------------------------------------

    /// Add a child sheet: a `(sheet …)` item on *this* sheet plus a brand-new
    /// child `.kicad_sch` screen to author into with [`Builder::sheet_body`].
    ///
    /// `name` is the sheet's `Sheetname` (it also names the sheet in
    /// hierarchical net names, e.g. `/divider/OUT`); `filename` is the child
    /// file written next to the root by [`Builder::save`] (`.kicad_sch` is
    /// appended if missing). The child inherits every library and synthetic
    /// part this builder has loaded so far.
    ///
    /// Everything the file format needs beyond that — instance paths, the
    /// sheet item's `(instances)` block, page numbers — is derived at
    /// [`Builder::save`] / [`Builder::finish`] time; there is nothing to
    /// bookkeep by hand.
    pub fn sheet(&mut self, name: &str, filename: &str, rect: SheetRect) -> SheetHandle {
        let filename = if filename.ends_with(".kicad_sch") {
            filename.to_string()
        } else {
            format!("{filename}.kicad_sch")
        };
        if self.children.iter().any(|c| c.filename == filename) {
            panic!(
                "sheet {filename:?} already exists on this sheet — use `sheet_again` for a \
                 second placement of the same child screen"
            );
        }

        let mut child = Builder::new(&self.file.title_block.title);
        child.parts = self.parts.clone();
        child.real_parts = self.real_parts.clone();
        child.loaded_libs = self.loaded_libs.clone();
        child.fp_libs = self.fp_libs.clone();
        child.cleanup = self.cleanup;
        child.lib_name = self.lib_name.clone();

        let screen = self.children.len();
        self.children.push(ChildScreen { filename: filename.clone(), builder: child });
        let item = self.push_sheet_item(screen, name, &filename, rect);
        SheetHandle { screen, item }
    }

    /// Place an **already-created** child screen a second (third, …) time.
    ///
    /// This is a repeated sheet: one `.kicad_sch`, one set of symbols, several
    /// `(sheet …)` items. Each placement is its own instance path, so every
    /// symbol in the shared screen gets one `(path … (reference …))` entry per
    /// placement, and the designators are made unique across the flattened
    /// design automatically.
    pub fn sheet_again(&mut self, base: SheetHandle, name: &str, rect: SheetRect) -> SheetHandle {
        let filename = self.children[base.screen].filename.clone();
        let item = self.push_sheet_item(base.screen, name, &filename, rect);
        SheetHandle { screen: base.screen, item }
    }

    fn push_sheet_item(
        &mut self,
        screen: usize,
        name: &str,
        filename: &str,
        rect: SheetRect,
    ) -> usize {
        let mut sheet = SchSheet::new(rect.pos, rect.size);
        if let Some(f) = sheet.fields.iter_mut().find(|f| f.id == FieldT::SheetName) {
            f.set_text(name);
        }
        if let Some(f) = sheet.fields.iter_mut().find(|f| f.id == FieldT::SheetFilename) {
            f.set_text(filename);
        }
        autoplace_sheet_fields(&mut sheet);
        let item = self.sheets.len();
        self.sheets.push(SheetRec { screen, sheet });
        item
    }

    /// The [`Builder`] authoring the child sheet's own `.kicad_sch`.
    ///
    /// ```ignore
    /// let div = b.sheet("divider", "divider", SheetRect::new(50.0, 40.0, 25.0, 20.0));
    /// let c = b.sheet_body(div);
    /// let r1 = c.place_real("Device:R", "R1", "10k", "", 50.0, 40.0);
    /// ```
    pub fn sheet_body(&mut self, sheet: SheetHandle) -> &mut Builder {
        &mut self.children[sheet.screen].builder
    }

    /// Add a sheet pin to one placement, on `side` of the body, `offset` mm
    /// along that edge from the rectangle's top-left corner. Returns the pin's
    /// **connection point**, ready to wire to.
    ///
    /// The pin connects to the `SchHierLabel` of the same name inside the child
    /// screen — [`Builder::hier_label`] — and that pairing is checked when the
    /// file set is written.
    ///
    /// The side is taken explicitly rather than derived from a position:
    /// `SCH_SHEET_PIN::SetSide` (`sch_sheet_pin.cpp:161`) *moves* the pin to
    /// the named edge, so a pin whose side and position disagree silently
    /// relocates on the next round-trip and takes its net with it.
    pub fn sheet_pin(
        &mut self,
        sheet: SheetHandle,
        name: &str,
        side: SheetSide,
        offset: f64,
    ) -> Vector2I {
        self.sheet_pin_shaped(sheet, name, side, offset, LabelFlagShape::Input)
    }

    /// [`Builder::sheet_pin`] with an explicit label shape (input / output /
    /// bidirectional / tri-state / passive).
    pub fn sheet_pin_shaped(
        &mut self,
        sheet: SheetHandle,
        name: &str,
        side: SheetSide,
        offset: f64,
        shape: LabelFlagShape,
    ) -> Vector2I {
        let rec = &mut self.sheets[sheet.item];
        let (pos, size) = (rec.sheet.pos, rec.sheet.size);
        let off = snap_iu(mm(offset));

        let (p, span) = match side {
            SheetSide::Left => (Vector2I::new(pos.x, pos.y + off), size.y),
            SheetSide::Right => (Vector2I::new(pos.x + size.x, pos.y + off), size.y),
            SheetSide::Top => (Vector2I::new(pos.x + off, pos.y), size.x),
            SheetSide::Bottom => (Vector2I::new(pos.x + off, pos.y + size.y), size.x),
            SheetSide::Undefined => {
                panic!("sheet_pin {name:?}: SheetSide::Undefined is not an edge")
            }
        };
        assert!(
            (0..=span).contains(&off),
            "sheet_pin {name:?}: offset {offset} mm is off the {side:?} edge \
             (0 .. {} mm)",
            span as f64 / 10000.0
        );
        if rec.sheet.pins.iter().any(|q| q.label.text.text.text == name) {
            panic!("sheet_pin {name:?}: this sheet already has a pin with that name");
        }

        // `SchSheetPin::new` DERIVES the edge from the position
        // (`ConstrainOnEdge( pos, true )`), which is ambiguous at a corner and
        // at the midpoint of a square sheet. The side is authored here, so
        // apply it explicitly and then re-apply the along-edge coordinate:
        // `set_side` only snaps the perpendicular one
        // (`sch_sheet_pin.cpp:161`), and `constrain_on_edge(.., false)`
        // re-applies the *current* edge and takes the along-edge coordinate
        // from `p` (`sch_sheet_pin.cpp:205`).
        let mut pin = SchSheetPin::with_default_side(pos, size, p, name);
        pin.label.shape = shape;
        pin.set_side(side, pos, size);
        pin.constrain_on_edge(p, pos, size, false);
        let connection = pin.label.text.text.pos;
        rec.sheet.pins.push(pin);
        connection
    }

    /// **Override where a sheet symbol's own name / filename text goes**
    /// (R7-13, #65).
    ///
    /// `SCH_SHEET::AutoplaceFields` puts both fields **down the sides, rotated
    /// 90°, for any sheet taller than it is wide** (`is_vertical_orientation`),
    /// which is most sheets on a portrait page — and there they print straight
    /// through the sheet-pin names. There was no way to say otherwise.
    ///
    /// `(dx, dy)` is in mm from the sheet body's **top-left corner**, in sheet
    /// coordinates, and the text is forced back to horizontal. Pass
    /// [`FieldT::SheetName`] or [`FieldT::SheetFilename`].
    pub fn sheet_field_pos(&mut self, sheet: SheetHandle, id: FieldT, dx: f64, dy: f64) {
        assert!(
            matches!(id, FieldT::SheetName | FieldT::SheetFilename),
            "sheet_field_pos: a (sheet …) has only SheetName and SheetFilename fields, \
             not {id:?}"
        );
        let rec = &mut self.sheets[sheet.item];
        let pos = rec.sheet.pos;
        let Some(f) = rec.sheet.fields.iter_mut().find(|f| f.id == id) else {
            return;
        };
        f.text.pos = Vector2I::new(pos.x + mm(dx), pos.y + mm(dy));
        f.text.attrs.angle = ANGLE_0;
        f.text.attrs.halign = GrTextHAlign::Left;
        f.text.attrs.valign = GrTextVAlign::Bottom;
    }

    /// Keep a tall sheet's name and filename **horizontal**, above and below the
    /// body the way a wide sheet's are, instead of rotated down its sides.
    ///
    /// The common case of [`Builder::sheet_field_pos`]; it re-runs KiCad's own
    /// autoplace margins with the vertical branch forced off, so the offsets
    /// match a wide sheet's exactly.
    pub fn sheet_fields_horizontal(&mut self, sheet: SheetHandle) {
        let rec = &mut self.sheets[sheet.item];
        autoplace_sheet_fields_horizontal(&mut rec.sheet);
    }

    /// A `(sheet …)` item's own fields — `(id, text position, angle in degrees)`
    /// — before [`Builder::materialise`] folds the item into `file.items`.
    /// Companion to [`Builder::pending_sheet_pins`], for asserting on field
    /// placement.
    pub fn pending_sheet_fields(&self, sheet: SheetHandle) -> Vec<(FieldT, Vector2I, f64)> {
        self.sheets[sheet.item]
            .sheet
            .fields
            .iter()
            .map(|f| (f.id, f.text.pos, f.text.attrs.angle.as_degrees()))
            .collect()
    }

    /// **Derive this sheet's pins from the child's hierarchical labels**
    /// (R7-13): one sheet pin per `hier_label` already authored in the child
    /// screen, on the edge you name, with the shape taken from the label itself
    /// and the along-edge offsets allocated automatically at 2.54 mm pitch.
    ///
    /// Every generator was writing this by hand — recording each `hier_label`
    /// while authoring and then asserting that the hand-written pin spec covers
    /// them — because a pin/label mismatch is silent connectivity loss at the
    /// sheet boundary (what [`Builder::save`] then fails on).
    ///
    /// `sides` must name **every** hier label on the child screen and nothing
    /// else: an uncovered label or an unknown name panics with the name, which
    /// is the assertion the authors were writing anyway. The shape is *not*
    /// taken from the caller — the child already declared it on the label, and
    /// two sources of truth for it is how they drift.
    ///
    /// Returns `(name, connection point)` in the order of `sides`, ready to
    /// route from.
    pub fn sheet_pins_from_labels(
        &mut self,
        sheet: SheetHandle,
        sides: &[(&str, SheetSide)],
    ) -> Vec<(String, Vector2I)> {
        let child = &self.children[sheet.screen].builder;
        let mut labels: BTreeMap<String, LabelFlagShape> = BTreeMap::new();
        for it in &child.file.items {
            if let SchItem::HierLabel(l) = it {
                labels.insert(l.label.text.text.text.clone(), l.label.shape);
            }
        }

        for (name, _) in sides {
            assert!(
                labels.contains_key(*name),
                "sheet_pins_from_labels: {name:?} is not a hier_label on {:?} \
                 (it has {:?})",
                self.children[sheet.screen].filename,
                labels.keys().collect::<Vec<_>>()
            );
        }
        for name in labels.keys() {
            assert!(
                sides.iter().any(|(n, _)| n == name),
                "sheet_pins_from_labels: hier_label {name:?} in {:?} is not in the \
                 side map, so its net would stop at the sheet boundary",
                self.children[sheet.screen].filename
            );
        }

        // Allocate along-edge offsets at the 2.54 mm pin pitch, starting one
        // pitch in from the corner (a pin ON a corner is ambiguous) and skipping
        // anything already occupied by an explicit `sheet_pin` call.
        let (pos, size) = {
            let rec = &self.sheets[sheet.item];
            (rec.sheet.pos, rec.sheet.size)
        };
        let mut taken: Vec<(SheetSide, i32)> = self.sheets[sheet.item]
            .sheet
            .pins
            .iter()
            .map(|p| {
                let q = p.label.text.text.pos;
                let side = p.side;
                let off = match side {
                    SheetSide::Top | SheetSide::Bottom => q.x - pos.x,
                    _ => q.y - pos.y,
                };
                (side, off)
            })
            .collect();

        let pitch = mm(2.54);
        let mut out = Vec::new();
        for (name, side) in sides {
            let span = match side {
                SheetSide::Top | SheetSide::Bottom => size.x,
                SheetSide::Left | SheetSide::Right => size.y,
                SheetSide::Undefined => panic!(
                    "sheet_pins_from_labels: {name:?} — SheetSide::Undefined is not an edge"
                ),
            };
            let mut off = pitch;
            while taken.iter().any(|&(s, o)| s == *side && o == off) {
                off += pitch;
            }
            assert!(
                off <= span - pitch,
                "sheet_pins_from_labels: the {side:?} edge is full — {name:?} would land \
                 at {} mm on a {} mm edge. Make the sheet body taller/wider or spread the \
                 pins over more edges.",
                off as f64 / 10000.0,
                span as f64 / 10000.0
            );
            taken.push((*side, off));
            let shape = labels[*name];
            let at_p =
                self.sheet_pin_shaped(sheet, name, *side, off as f64 / 10000.0, shape);
            out.push(((*name).to_string(), at_p));
        }
        out
    }

    /// A hierarchical label — the child-side terminal that a sheet pin of the
    /// same name connects to. Stubbed clear of a pin exactly like
    /// [`Builder::glabel`] when `p` is a symbol pin point.
    pub fn hier_label(&mut self, p: Vector2I, name: &str, shape: LabelFlagShape) {
        let (q, spin) = self.stub(p);
        self.hier_label_at(q, name, shape, spin);
    }

    /// A hierarchical label at **exactly `p`** with an explicit spin: no stub,
    /// no guessing.
    ///
    /// [`Builder::hier_label`] could only stub off a *known pin* and chose the
    /// spin itself, so a label terminating a routed run — which is most of them
    /// on a wire-first sheet — had no way to say which way its flag points.
    pub fn hier_label_at(
        &mut self,
        p: Vector2I,
        name: &str,
        shape: LabelFlagShape,
        spin: SpinStyle,
    ) {
        let mut l = SchHierLabel::new(p, name);
        l.label.shape = shape;
        // NOTE(kicad parity): `SCH_HIERLABEL::SetSpinStyle` (`sch_label.cpp`)
        // also re-centres vertically, unlike the global-label form.
        l.label.set_spin_style_centered(spin);
        self.file.items.push(SchItem::HierLabel(l));
    }

    /// Every hierarchical-label name on this screen, in authoring order and
    /// de-duplicated — the input to [`Builder::sheet_pins_from_labels`].
    pub fn hier_label_names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for it in &self.file.items {
            if let SchItem::HierLabel(l) = it {
                let n = &l.label.text.text.text;
                if !out.iter().any(|x| x == n) {
                    out.push(n.clone());
                }
            }
        }
        out
    }

    /// Reference designators are authored per-block, so blocks collide (two
    /// `U1`s, two `J1`s). Keep the first occurrence; bump the trailing number
    /// on any collision so the whole sheet has unique references (required for
    /// a valid netlist / ERC).
    fn unique_ref(&mut self, refdes: &str) -> String {
        next_free_ref(&mut self.used_refs, refdes)
    }

    /// **Rename an already-placed symbol's reference designator** (R7-11).
    ///
    /// `authored_refs` is captured at `place` time and is what
    /// [`Builder::save`] derives every `(path … (reference …))` entry from, so
    /// setting the Reference *field* by hand after placement used to be lost in
    /// a hierarchy with no warning at all — the reported workaround was to
    /// generate the whole design twice.
    ///
    /// This updates the field, the annotation input and the per-screen
    /// uniqueness set together, so a rename-after-wiring workflow is safe.
    /// (The silent-loss hole is closed from the other side too: `save()` now
    /// adopts the live Reference field even if it was poked directly — see
    /// [`Builder::adopt_live_refs`].)
    ///
    /// Panics if `old` is not on this screen, or if `new` is already taken on
    /// it: both are the mistake, not a thing to paper over.
    pub fn rename_ref(&mut self, old: &str, new: &str) {
        if old == new {
            return;
        }
        assert!(
            !self.used_refs.contains(new),
            "rename_ref({old:?} → {new:?}): {new:?} is already used on this screen"
        );
        let mut nth = 0usize;
        let mut found = None;
        for it in &mut self.file.items {
            let SchItem::Symbol(s) = it else { continue };
            if s.field(FieldT::Reference).map(|f| f.text.text.as_str()) == Some(old) {
                if let Some(f) = s.field_mut(FieldT::Reference) {
                    f.set_text(new);
                }
                s.prefix = prefix_of(new);
                found = Some(nth);
                break;
            }
            nth += 1;
        }
        let nth = found.unwrap_or_else(|| {
            panic!("rename_ref({old:?} → {new:?}): no placed symbol on this screen has reference {old:?}")
        });
        if let Some(slot) = self.authored_refs.get_mut(nth) {
            *slot = new.to_string();
        }
        self.used_refs.remove(old);
        self.used_refs.insert(new.to_string());
    }

    /// Bring `authored_refs` back in step with the live Reference fields.
    ///
    /// The belt to [`Builder::rename_ref`]'s braces: an author who reaches into
    /// `b.file.items` and sets a Reference field directly (which this crate has
    /// no way to forbid) used to have the change silently discarded by the
    /// annotation pass. Run from [`Builder::materialise`] *before* any instance
    /// is attached, so the live field is still the author's value —
    /// `SCH_SYMBOL::AddHierarchicalReference` overwrites it from the first
    /// instance.
    ///
    /// Panics if two symbols on one screen carry the same Reference: that is a
    /// duplicate designator, which ERC rejects
    /// (`ERCE_DUPLICATE_REFERENCE`), and it can only arise from a hand edit.
    fn adopt_live_refs(&mut self) {
        let live: Vec<String> = self
            .file
            .items
            .iter()
            .filter_map(|it| match it {
                SchItem::Symbol(s) => Some(
                    s.field(FieldT::Reference)
                        .map_or(String::new(), |f| f.text.text.clone()),
                ),
                _ => None,
            })
            .collect();
        let mut seen: HashSet<&str> = HashSet::new();
        for r in &live {
            assert!(
                r.is_empty() || seen.insert(r.as_str()),
                "two symbols on one screen carry the reference {r:?} — a duplicate \
                 designator ERC rejects. Use rename_ref() rather than setting the \
                 Reference field by hand."
            );
        }
        for (nth, r) in live.into_iter().enumerate() {
            if r.is_empty() {
                continue;
            }
            match self.authored_refs.get_mut(nth) {
                Some(slot) if *slot != r => {
                    self.used_refs.remove(slot);
                    self.used_refs.insert(r.clone());
                    *slot = r;
                }
                Some(_) => {}
                // A symbol pushed onto `file.items` directly: no authored entry
                // to fix, and `hier_pass` already falls back to the live field.
                None => {}
            }
        }
        for c in &mut self.children {
            c.builder.adopt_live_refs();
        }
    }

    /// **Pin one placement's reference designators** (R7-10).
    ///
    /// `save()` annotates per instance path: the FIRST placement of a screen
    /// gets the authored refs and every later one gets whatever
    /// `next_free_ref` hands out, which for a repeated sheet means the second
    /// channel's parts are named by allocation order. The reported workaround
    /// was to create the repeated sheet *last* so the single-instance sheets
    /// claimed their refs first, then rewrite the `(path … (reference …))`
    /// entries with a Python script.
    ///
    /// `sheet` is the placement (a [`SheetHandle`] from [`Builder::sheet`] or
    /// [`Builder::sheet_again`]); `authored` is the ref the symbol was `place`d
    /// with **inside the child screen**; `refdes` is what that placement's
    /// instance must carry.
    ///
    /// Scope: the symbols on the screen this `(sheet …)` points AT. Sheets
    /// nested below it are not covered — give them their own handles.
    ///
    /// Every override is reserved before annotation runs, so an unoverridden
    /// instance can never quietly steal one; a collision, an unknown
    /// `authored`, or two overrides asking for the same `refdes` all panic.
    pub fn set_instance_ref(&mut self, sheet: SheetHandle, authored: &str, refdes: &str) {
        let slot = self.instance_refs.entry(sheet.item).or_default();
        if let Some(prev) = slot.insert(authored.to_string(), refdes.to_string()) {
            assert_eq!(
                prev, refdes,
                "set_instance_ref: {authored:?} on this placement is already pinned to \
                 {prev:?}"
            );
        }
    }

    /// [`Builder::sheet_again`] plus a whole [`Builder::set_instance_ref`] map
    /// in one call — the shape a repeated channel actually wants:
    ///
    /// ```ignore
    /// let ch2 = b.sheet_again_with_refs(ch1, "Channel 2", rect,
    ///                                   &[("R1", "R11"), ("C1", "C11"), ("U1", "U11")]);
    /// ```
    pub fn sheet_again_with_refs(
        &mut self,
        base: SheetHandle,
        name: &str,
        rect: SheetRect,
        refs: &[(&str, &str)],
    ) -> SheetHandle {
        let h = self.sheet_again(base, name, rect);
        for (authored, refdes) in refs {
            self.set_instance_ref(h, authored, refdes);
        }
        h
    }

    fn ensure_cached(&mut self, ls: &LibSymbol) {
        let key = ls.lib_id.format();
        if !self.file.lib_symbols.iter().any(|(k, _)| k == &key) {
            self.file.lib_symbols.push((key, ls.clone()));
        }
    }

    /// Write the schematic **and everything ERC needs to resolve its symbol
    /// libraries**: `<dir>/<name>.kicad_sch`, one `.kicad_sym` per nickname
    /// whose symbols were built here, and a project-local `sym-lib-table`
    /// listing every nickname used on the sheet.
    ///
    /// Why: `lib_symbol_issues` raises one warning *per placed symbol* when a
    /// nickname is not in a symbol-library table ("The current configuration
    /// does not include the symbol library 'Device'"), which is 100 % of the
    /// ERC report on a generated sheet and buries real findings. A
    /// project-local table next to the schematic IS honoured
    /// (`kicad-erc/src/lib_symbol_issues.rs` reads `<schematic dir>/
    /// sym-lib-table`), so emitting one removes the whole class.
    ///
    /// Libraries exported here get a `${KIPRJMOD}/<nick>.kicad_sym` URI — the
    /// form KiCad itself writes, and the form `lib_symbol_issues` resolves
    /// against the schematic's own directory. Libraries brought in with
    /// [`Builder::load_lib`] keep their absolute path (they live outside the
    /// project).
    ///
    /// A hierarchy is written as a **file set**: the root plus one
    /// `.kicad_sch` per child screen created with [`Builder::sheet`], named as
    /// that call named it. Libraries are collected over the whole tree.
    ///
    /// Returns the ROOT schematic's path.
    pub fn save(mut self, dir: &std::path::Path, name: &str) -> std::io::Result<std::path::PathBuf> {
        std::fs::create_dir_all(dir)?;

        if self.project.is_empty() {
            self.project = name.to_string();
        }

        // Group every sheet's lib_symbols by nickname; anything whose nickname
        // was not `load_lib`ed is ours to export. Deduplicated by symbol name
        // because child screens carry their own copy of a shared symbol.
        let mut own: BTreeMap<String, BTreeMap<String, LibSymbol>> = BTreeMap::new();
        let mut used: BTreeMap<String, String> = BTreeMap::new();
        self.collect_libs(&mut own, &mut used);

        for (nick, symbols) in &own {
            let mut lib = SymbolLibFile::default();
            for s in symbols.values() {
                let mut s = s.clone();
                // A library file keeps the bare symbol name; the nickname
                // lives in the table row.
                s.lib_id = LibId::new("", &s.name);
                lib.symbols.push(s);
            }
            let path = dir.join(format!("{nick}.kicad_sym"));
            std::fs::write(&path, save_symbol_lib_to_string(&lib))?;
            used.insert(nick.clone(), format!("${{KIPRJMOD}}/{nick}.kicad_sym"));
        }

        let mut table = String::from("(sym_lib_table\n  (version 7)\n");
        for (nick, uri) in &used {
            // One row per line starting with `(lib ` — kicad-netlist's table
            // reader is line-based.
            table.push_str(&format!(
                "  (lib (name \"{nick}\")(type \"KiCad\")(uri \"{uri}\")(options \"\")(descr \"\"))\n"
            ));
        }
        table.push_str(")\n");
        std::fs::write(dir.join("sym-lib-table"), table)?;

        self.write_fp_lib_table(dir)?;

        let files = self.finish_all(name);
        for (file_name, text) in &files {
            std::fs::write(dir.join(file_name), text)?;
        }
        Ok(dir.join(format!("{name}.kicad_sch")))
    }

    // -----------------------------------------------------------------
    // fp-lib-table (the matched pair for ERC's `footprint_link_issues`)
    // -----------------------------------------------------------------

    /// Every footprint-library nickname the design's `Footprint` fields name,
    /// over the whole sheet tree, plus how many parts use each.
    ///
    /// A field with no `':'` has an EMPTY nickname, which is how it reaches ERC:
    /// `LIB_ID::Parse` puts the whole string in the item name, and
    /// `HasLibrary("")` then fails. It is collected here under `""` so
    /// [`Builder::footprint_libs_unresolved`] can name the problem.
    pub fn footprint_libs_used(&self) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        self.collect_fp_refs(&mut out);
        out
    }

    fn collect_fp_refs(&self, out: &mut BTreeMap<String, usize>) {
        for it in &self.file.items {
            let SchItem::Symbol(s) = it else { continue };
            let Some(f) = s.field(FieldT::Footprint) else { continue };
            let text = f.text.text.as_str();
            if text.is_empty() {
                continue; // `if( footprint.IsEmpty() ) continue;`
            }
            if text.contains("${") || text.contains("$(") {
                continue; // ERC skips text-variable fields too
            }
            let nick = text.split_once(':').map(|(n, _)| n).unwrap_or("");
            *out.entry(nick.to_string()).or_insert(0) += 1;
        }
        for c in &self.children {
            c.builder.collect_fp_refs(out);
        }
    }

    /// Where a footprint-library nickname resolves to, if anywhere.
    ///
    /// Order: an explicit [`Builder::load_fp_lib`] registration, then
    /// `<project dir>/<nick>.pretty`, then KiCad's stock footprint directory
    /// (`$KICAD9_FOOTPRINT_DIR`, `$KICAD_FOOTPRINT_DIR`, then
    /// `/usr/share/kicad/footprints`) — the last is what the stock GLOBAL
    /// `fp-lib-table` points at, so a row we write for it resolves to exactly
    /// the same directory.
    fn resolve_fp_lib(&self, nick: &str, project_dir: &std::path::Path) -> Option<std::path::PathBuf> {
        if nick.is_empty() {
            return None;
        }
        if let Some(p) = self.fp_libs.get(nick) {
            return Some(std::path::PathBuf::from(p));
        }
        let local = project_dir.join(format!("{nick}.pretty"));
        if local.is_dir() {
            return Some(local);
        }
        for var in ["KICAD9_FOOTPRINT_DIR", "KICAD_FOOTPRINT_DIR"] {
            if let Ok(root) = std::env::var(var) {
                let cand = std::path::Path::new(&root).join(format!("{nick}.pretty"));
                if cand.is_dir() {
                    return Some(cand);
                }
            }
        }
        let stock = std::path::Path::new("/usr/share/kicad/footprints").join(format!("{nick}.pretty"));
        stock.is_dir().then_some(stock)
    }

    /// The footprint-library nicknames the design references but that `save()`
    /// cannot resolve, as `(nickname, how many parts use it)`.
    ///
    /// Call it before [`Builder::save`] to fail a build rather than ship a
    /// design whose parts ERC cannot resolve. `save()` warns about exactly these
    /// on stderr. The empty nickname `""` means a `Footprint` field with no
    /// `Library:` prefix.
    pub fn footprint_libs_unresolved(&self, project_dir: &std::path::Path) -> Vec<(String, usize)> {
        self.footprint_libs_used()
            .into_iter()
            .filter(|(nick, _)| self.resolve_fp_lib(nick, project_dir).is_none())
            .collect()
    }

    /// Write `<dir>/fp-lib-table` with one row per **resolvable** footprint
    /// library the design references.
    ///
    /// Two deliberate decisions, because "emit a row for every nickname" would
    /// move the problem rather than fix it:
    ///
    ///  * a nickname that resolves to a directory INSIDE the project gets a
    ///    `${KIPRJMOD}/<nick>.pretty` URI — the form KiCad itself writes, and
    ///    the form `footprint_link_issues` expands against the schematic's own
    ///    directory. One outside the project keeps its absolute path, exactly as
    ///    `sym-lib-table` already does for a `load_lib`ed symbol library;
    ///  * a nickname we CANNOT resolve gets **no row at all**, and a warning on
    ///    stderr naming it and the number of parts affected. Writing a
    ///    speculative `${KIPRJMOD}/<nick>.pretty` row would be worse twice over:
    ///    ERC would then report "Footprint 'x' not found in library 'y'" once per
    ///    part instead of "the configuration does not include 'y'" — same noise,
    ///    less informative — and, because a project row OVERRIDES the global
    ///    table by nickname (`footprint_link_issues.rs`, global first then
    ///    project), it would *break* a nickname the user's global table already
    ///    resolves correctly.
    ///
    /// Rows are `type "KiCad"`: only that plugin gets the footprint-existence
    /// check, because every other one needs an importer this port does not have.
    fn write_fp_lib_table(&self, dir: &std::path::Path) -> std::io::Result<()> {
        let used = self.footprint_libs_used();
        let mut table = String::from("(fp_lib_table\n  (version 7)\n");
        for (nick, count) in &used {
            match self.resolve_fp_lib(nick, dir) {
                Some(path) => {
                    let uri = match (std::fs::canonicalize(dir), std::fs::canonicalize(&path)) {
                        (Ok(d), Ok(p)) => match p.strip_prefix(&d) {
                            Ok(rel) => format!("${{KIPRJMOD}}/{}", rel.to_string_lossy()),
                            Err(_) => p.to_string_lossy().into_owned(),
                        },
                        _ => path.to_string_lossy().into_owned(),
                    };
                    table.push_str(&format!(
                        "  (lib (name \"{nick}\")(type \"KiCad\")(uri \"{uri}\")(options \"\")(descr \"\"))\n"
                    ));
                }
                None if nick.is_empty() => eprintln!(
                    "trailcam-gen: {count} part(s) have a Footprint field with no \
                     \"Library:\" prefix, so ERC's footprint_link_issues will report \
                     them with an empty library name. Use \"<nick>:<footprint>\" and \
                     register the library with `load_fp_lib`."
                ),
                None => eprintln!(
                    "trailcam-gen: footprint library {nick:?} ({count} part(s)) is not \
                     registered and no {nick}.pretty was found in the project or the \
                     stock footprint directory — NO fp-lib-table row was written for \
                     it (a row pointing nowhere would only change which \
                     footprint_link_issues message ERC prints, and would shadow a \
                     working global table row). Call \
                     `load_fp_lib({nick:?}, \"/path/to/{nick}.pretty\")`."
                ),
            }
        }
        table.push_str(")\n");
        std::fs::write(dir.join("fp-lib-table"), table)
    }

    fn collect_libs(
        &self,
        own: &mut BTreeMap<String, BTreeMap<String, LibSymbol>>,
        used: &mut BTreeMap<String, String>,
    ) {
        for (_, ls) in &self.file.lib_symbols {
            let nick = ls.lib_id.library_name.clone();
            if nick.is_empty() {
                continue;
            }
            match self.loaded_libs.get(&nick) {
                Some(path) => {
                    used.insert(nick, path.clone());
                }
                None => {
                    own.entry(nick).or_default().insert(ls.name.clone(), ls.clone());
                }
            }
        }
        for c in &self.children {
            c.builder.collect_libs(own, used);
        }
    }

    /// Finalize the whole hierarchy: `(file name, contents)` for every
    /// `.kicad_sch` in the design, **root first**.
    pub fn finish_all(mut self, name: &str) -> Vec<(String, String)> {
        self.materialise();
        let mut out = vec![(
            format!("{name}.kicad_sch"),
            save_schematic_to_string(&self.file),
        )];
        self.emit_children(&mut out);
        out
    }

    fn emit_children(&self, out: &mut Vec<(String, String)>) {
        for c in &self.children {
            out.push((c.filename.clone(), save_schematic_to_string(&c.builder.file)));
            c.builder.emit_children(out);
        }
    }

    /// Finalize and serialize the ROOT sheet to `.kicad_sch` text.
    ///
    /// A hierarchy is a file *set*, so this is only the whole design when there
    /// are no child sheets; use [`Builder::finish_all`] or [`Builder::save`]
    /// otherwise.
    pub fn finish(mut self) -> String {
        self.materialise();
        save_schematic_to_string(&self.file)
    }

    /// Attach all hierarchical instance data to the tree and fold the
    /// `(sheet …)` items into `file.items`.
    ///
    /// NOTE(kicad parity), verified against
    /// `87de73b20bb971b71dcf7f67d54867249acbeb98`:
    ///
    /// * a **symbol**'s instance key is `SCH_SHEET_PATH::Path()`
    ///   (`sch_symbol.cpp:886` `GetRef`, built in `sch_sheet_path.cpp:438`):
    ///   the root SHEET's uuid — which is the root file's `(uuid …)` — then one
    ///   uuid per `(sheet …)` item down to the screen. So a root symbol is
    ///   `/<root>` and a child symbol `/<root>/<sheet item>`;
    /// * a **sheet item**'s instance key is that same path with its own uuid
    ///   popped off, i.e. the path of the sheet that *contains* it
    ///   (`SCH_SHEET_PATH::SetPageNumber`, `sch_sheet_path.cpp:773-792`, and
    ///   `SCH_SHEET_LIST::AddNewSheetInstances`, `:1713`), and it carries the
    ///   page number;
    /// * the trailing `(sheet_instances …)` block holds only the **root**
    ///   instance — `SCH_IO_KICAD_SEXPR::Format` writes it under
    ///   `aSheet->HasRootInstance()`, true only for a zero-length path
    ///   (`sch_io_kicad_sexpr.cpp:616-623`, `sch_sheet.cpp:1766`). A child
    ///   `.kicad_sch` therefore has **no** `sheet_instances` at all, which is
    ///   exactly what `demos/complex_hierarchy/ampli_ht.kicad_sch` shows.
    fn materialise(&mut self) {
        self.check_sheet_pins();

        // R7-11: a Reference field edited after placement must reach the
        // instance paths. Do it BEFORE `hier_pass`, which overwrites the field
        // from the first instance it attaches.
        self.adopt_live_refs();

        let root_uuid = self.file.uuid;
        let mut reserved = HashSet::new();
        collect_instance_refs(self, &mut reserved);
        let mut ctx = HierCtx {
            page: 1,
            used: reserved.clone(),
            reserved,
            project: self.project.clone(),
        };
        hier_pass(self, &[root_uuid], &mut ctx, None);

        self.file.sheet_instances.push(SchSheetInstance {
            path: KiidPath::from_string("/"),
            page_number: "1".to_string(),
            project_name: ctx.project.clone(),
            dnp: false,
            excluded_from_bom: false,
            excluded_from_sim: false,
            excluded_from_board: false,
            excluded_from_pos_files: false,
            variants: Default::default(),
        });

        flush_sheets(self);

        // R7-03: split every wire at every junction and every point that needs
        // one, so the written sheet nets the same way in every KiCad version and
        // does not depend on the order `tee()` was called in. Opt out with
        // `set_cleanup(false)` when pinning raw geometry.
        //
        // Deliberately AFTER `flush_sheets`: the `(sheet …)` items are in
        // `file.items` by then, so a wire ending on a sheet pin is seen as the
        // connection it is. Nothing above this reads the wires, so the order is
        // free.
        if self.cleanup {
            let mut warnings = Vec::new();
            self.cleanup_tree(&mut warnings);
        }
    }

    /// Every sheet pin must have a hierarchical label of the same name inside
    /// the child screen, and vice versa.
    ///
    /// A mismatch is silent connectivity loss — the net simply stops at the
    /// sheet boundary — and it is what KiCad's ERC reports as
    /// `ERCE_HIERACIAL_LABEL`. It is far cheaper to fail here, at generation
    /// time, with both names in hand.
    fn check_sheet_pins(&self) {
        for rec in &self.sheets {
            let child = &self.children[rec.screen].builder;
            let labels: HashSet<&str> = child
                .file
                .items
                .iter()
                .filter_map(|it| match it {
                    SchItem::HierLabel(l) => Some(l.label.text.text.text.as_str()),
                    _ => None,
                })
                .collect();
            let pins: HashSet<&str> = rec
                .sheet
                .pins
                .iter()
                .map(|p| p.label.text.text.text.as_str())
                .collect();
            let sheet_name = rec.sheet.name().to_string();
            for p in &pins {
                assert!(
                    labels.contains(p),
                    "sheet {sheet_name:?}: pin {p:?} has no matching hier_label in \
                     {:?} — the net would stop at the sheet boundary",
                    self.children[rec.screen].filename
                );
            }
            for l in &labels {
                assert!(
                    pins.contains(l),
                    "sheet {sheet_name:?}: hier_label {l:?} in {:?} has no matching \
                     sheet_pin — the net would stop at the sheet boundary",
                    self.children[rec.screen].filename
                );
            }
        }
        for c in &self.children {
            c.builder.check_sheet_pins();
        }
    }
}

/// Walk one screen at one instance path: annotate its symbols for that path,
/// then descend into every `(sheet …)` item it places.
///
/// A screen placed more than once is visited once per placement, which is how
/// its symbols acquire one `(path … (reference …))` entry per instance.
fn hier_pass(
    b: &mut Builder,
    path: &[Kiid],
    ctx: &mut HierCtx,
    overrides: Option<&BTreeMap<String, String>>,
) {
    let mut unused: BTreeMap<&str, &str> = overrides
        .map(|m| m.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect())
        .unwrap_or_default();
    let mut nth = 0usize;
    for item in &mut b.file.items {
        let SchItem::Symbol(s) = item else { continue };
        let authored = b
            .authored_refs
            .get(nth)
            .cloned()
            .unwrap_or_else(|| s.field(FieldT::Reference).map_or(String::new(), |f| f.text.text.clone()));
        nth += 1;

        // R7-10: a pinned per-instance designator wins, and was reserved before
        // the pass so nothing else can have taken it.
        let reference = match overrides.and_then(|m| m.get(&authored)) {
            Some(pinned) => {
                unused.remove(authored.as_str());
                pinned.clone()
            }
            None => {
                assert!(
                    !ctx.reserved.contains(&authored),
                    "instance annotation: {authored:?} is pinned to another placement by \
                     set_instance_ref, so this instance would silently be renamed. Pin \
                     this one too, or choose a designator outside the authored range."
                );
                next_free_ref(&mut ctx.used, &authored)
            }
        };

        let mut inst = SchSymbolInstance::new();
        inst.path = KiidPath(path.to_vec());
        inst.reference = reference;
        inst.unit = 1;
        inst.project_name = ctx.project.clone();
        inst.dnp = s.symbol.dnp;
        inst.excluded_from_bom = s.symbol.excluded_from_bom;
        inst.excluded_from_board = s.symbol.excluded_from_board;
        s.add_hierarchical_reference(inst);
    }
    assert!(
        unused.is_empty(),
        "set_instance_ref: {unused:?} — no symbol with that authored reference is on \
         the screen this placement points at (the override is applied to the sheet's \
         OWN screen, not to sheets nested below it)"
    );

    for i in 0..b.sheets.len() {
        ctx.page += 1;
        let page_number = ctx.page.to_string();
        let sheet_uuid = b.sheets[i].sheet.common.uuid;
        let screen = b.sheets[i].screen;

        b.sheets[i].sheet.instances.push(SchSheetInstance {
            path: KiidPath(path.to_vec()),
            page_number,
            project_name: ctx.project.clone(),
            dnp: false,
            excluded_from_bom: false,
            excluded_from_sim: false,
            excluded_from_board: false,
            excluded_from_pos_files: false,
            variants: Default::default(),
        });

        let mut child_path = path.to_vec();
        child_path.push(sheet_uuid);
        let child_overrides = b.instance_refs.get(&i).cloned();
        hier_pass(
            &mut b.children[screen].builder,
            &child_path,
            ctx,
            child_overrides.as_ref(),
        );
    }
}

/// Every designator pinned with [`Builder::set_instance_ref`] anywhere in the
/// tree, so annotation can reserve them all before it starts. Two placements
/// asking for the same designator is a duplicate-reference bug; say so here,
/// where both names are in hand.
fn collect_instance_refs(b: &Builder, out: &mut HashSet<String>) {
    for (item, map) in &b.instance_refs {
        for (authored, refdes) in map {
            assert!(
                out.insert(refdes.clone()),
                "set_instance_ref: {refdes:?} is pinned twice (sheet item {item}, \
                 authored {authored:?}) — two instances cannot share a designator"
            );
        }
    }
    for c in &b.children {
        collect_instance_refs(&c.builder, out);
    }
}

/// Move each screen's `(sheet …)` items into its `file.items`, once.
fn flush_sheets(b: &mut Builder) {
    for rec in std::mem::take(&mut b.sheets) {
        b.file.items.push(SchItem::Sheet(rec.sheet));
    }
    for c in &mut b.children {
        flush_sheets(&mut c.builder);
    }
}

/// Take `refdes` if free, else bump its trailing number until one is.
/// Zero padding is preserved (`#PWR01` → `#PWR03`, not `#PWR3`).
fn next_free_ref(used: &mut HashSet<String>, refdes: &str) -> String {
    if used.insert(refdes.to_string()) {
        return refdes.to_string();
    }
    let prefix: String = refdes.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    let digits = &refdes[prefix.len()..];
    let width = if digits.starts_with('0') { digits.len() } else { 1 };
    let start: u32 = digits.parse().unwrap_or(0);
    let mut n = start;
    loop {
        n += 1;
        let cand = format!("{prefix}{n:0width$}");
        if used.insert(cand.clone()) {
            return cand;
        }
    }
}

/// `SCH_SHEET::AutoplaceFields` (`sch_sheet.cpp:901-941`): the sheet name sits
/// one margin ABOVE the top-left corner, left/bottom justified; the file name
/// one (smaller) margin BELOW the bottom-left corner, left/top justified. The
/// margin is `round(penWidth/2) + 4` IU plus half (name) or 0.4× (file name)
/// the larger text dimension. A sheet taller than it is wide puts both fields
/// down the sides, rotated.
fn autoplace_sheet_fields(sheet: &mut SchSheet) {
    let vertical = sheet.is_vertical_orientation();
    autoplace_sheet_fields_with(sheet, vertical);
}

/// [`autoplace_sheet_fields`] with the vertical branch forced OFF — the
/// override [`Builder::sheet_fields_horizontal`] exposes, for a tall sheet whose
/// side-mounted rotated fields print through its pin names (R7-13 #65).
fn autoplace_sheet_fields_horizontal(sheet: &mut SchSheet) {
    autoplace_sheet_fields_with(sheet, false);
}

fn autoplace_sheet_fields_with(sheet: &mut SchSheet, vertical: bool) {
    let (pos, size) = (sheet.pos, sheet.size);
    let border = (sheet.border_width as f64 / 2.0).round() as i32 + 4;

    for (id, scale) in [(FieldT::SheetName, 0.5f64), (FieldT::SheetFilename, 0.4f64)] {
        let Some(f) = sheet.fields.iter_mut().find(|f| f.id == id) else {
            continue;
        };
        let ts = f.text.attrs.size;
        let margin = border + (ts.x.max(ts.y) as f64 * scale).round() as i32;
        let name = id == FieldT::SheetName;

        f.text.pos = match (vertical, name) {
            (true, true) => Vector2I::new(pos.x - margin, pos.y + size.y),
            (true, false) => Vector2I::new(pos.x + size.x + margin, pos.y + size.y),
            (false, true) => Vector2I::new(pos.x, pos.y - margin),
            (false, false) => Vector2I::new(pos.x, pos.y + size.y + margin),
        };
        f.text.attrs.angle = if vertical { ANGLE_90 } else { ANGLE_0 };
        f.text.attrs.halign = GrTextHAlign::Left;
        f.text.attrs.valign = if name {
            GrTextVAlign::Bottom
        } else {
            GrTextVAlign::Top
        };
    }
}

// ---------------------------------------------------------------------------
// Translation (R7-12)
// ---------------------------------------------------------------------------

fn shift(p: &mut Vector2I, d: Vector2I) {
    p.x += d.x;
    p.y += d.y;
}

fn move_text(t: &mut kicad_eda::EdaText, d: Vector2I) {
    shift(&mut t.pos, d);
}

fn move_fields(fields: &mut [SchField], d: Vector2I) {
    for f in fields {
        move_text(&mut f.text, d);
    }
}

fn move_shape(sh: &mut SchShape, d: Vector2I) {
    let s = &mut sh.shape;
    shift(&mut s.start, d);
    shift(&mut s.end, d);
    shift(&mut s.arc_center, d);
    shift(&mut s.arc_mid_data.mid, d);
    shift(&mut s.arc_mid_data.start, d);
    shift(&mut s.arc_mid_data.end, d);
    shift(&mut s.arc_mid_data.center, d);
    for p in &mut s.bezier_points {
        shift(p, d);
    }
    // `ShapePolySet::move_by` walks every outline AND hole (and the cached
    // triangulation), which is the bit a hand-written shifter got wrong.
    s.poly.move_by(d);
}

fn move_label(l: &mut kicad_sch::SchLabelBase, d: Vector2I) {
    move_text(&mut l.text.text, d);
    move_fields(&mut l.fields, d);
}

fn move_sheet(sh: &mut SchSheet, d: Vector2I) {
    shift(&mut sh.pos, d);
    move_fields(&mut sh.fields, d);
    for p in &mut sh.pins {
        move_label(&mut p.label, d);
    }
}

/// Shift one screen item. Panics on the kinds whose geometry is not a plain
/// offset — see [`Builder::translate`] for the enumeration.
fn move_item(it: &mut SchItem, d: Vector2I) {
    match it {
        SchItem::Symbol(s) => {
            shift(&mut s.pos, d);
            move_fields(&mut s.fields, d);
        }
        SchItem::Line(l) => {
            shift(&mut l.start, d);
            shift(&mut l.end, d);
        }
        SchItem::Junction(j) => shift(&mut j.pos, d),
        SchItem::NoConnect(n) => shift(&mut n.pos, d),
        SchItem::BusEntry(b) => shift(&mut b.pos, d),
        SchItem::Text(t) => move_text(&mut t.text, d),
        SchItem::Label(l) => move_label(&mut l.label, d),
        SchItem::GlobalLabel(l) => move_label(&mut l.label, d),
        SchItem::HierLabel(l) => move_label(&mut l.label, d),
        SchItem::DirectiveLabel(l) => move_label(&mut l.label, d),
        SchItem::TextBox(tb) => {
            move_shape(&mut tb.shape, d);
            move_text(&mut tb.text, d);
        }
        SchItem::RuleArea(ra) => move_shape(&mut ra.shape, d),
        SchItem::Shape(sh) => move_shape(sh, d),
        SchItem::Bitmap(b) => shift(&mut b.reference_image.pos, d),
        SchItem::Sheet(sh) => move_sheet(sh, d),
        SchItem::Table(_) => panic!(
            "translate: this screen holds a (table …), whose per-cell geometry this \
             call does not move — shifting the rest would silently break the sheet. \
             Author the table after translating, or file the gap."
        ),
        SchItem::Group(_) => panic!(
            "translate: this screen holds a (group …); group membership is by uuid \
             and its own bookkeeping is not modelled here. Author the group after \
             translating, or file the gap."
        ),
    }
}

/// The pin NUMBER of a symbol's first pin — the terminal of a single-pin power
/// symbol, whatever the library chose to number it.
fn first_pin_number(ls: &LibSymbol) -> Option<String> {
    ls.drawings.iter().find_map(|d| match d {
        LibSymbolDrawing::Pin(p) => Some(p.number.clone()),
        _ => None,
    })
}

/// A library pin's LOCAL connection point, matched by pin NUMBER first and pin
/// NAME second (a real part's numbers are package-specific, its names carry the
/// function).
fn lib_pin_local(ls: &LibSymbol, pin: &str) -> Option<Vector2I> {
    let pins = || {
        ls.drawings.iter().filter_map(|d| match d {
            LibSymbolDrawing::Pin(p) => Some(p),
            _ => None,
        })
    };
    pins()
        .find(|p| p.number == pin)
        .or_else(|| pins().find(|p| p.name == pin))
        .map(|p| p.position)
}

fn make_lib_pin(p: &Pin) -> SchPin {
    let mut pin = SchPin::new_lib_pin();
    pin.set_number(&p.num);
    pin.set_name(&p.name);
    pin.position = p.pos;
    pin.orientation = p.orient;
    pin.pin_type = p.typ;
    pin.length = Some(p.len);
    pin
}

fn set_field(s: &mut SchSymbol, id: FieldT, text: &str, pos: Vector2I, visible: bool) {
    if let Some(f) = s.field_mut(id) {
        f.set_text(text);
        f.text.pos = pos;
        f.text.visible = visible;
    }
}

// ---------------------------------------------------------------------------
// Geometry / screen inspection, shared by the cleanup pass and `lint`
// ---------------------------------------------------------------------------

/// Every wire segment on a screen as `(item index, start, end)`, zero-length
/// ones dropped (`AnalyzePoint` skips them: `junction_helpers.cpp:146`).
pub(crate) fn wire_segments(file: &SchematicFile) -> Vec<(usize, Vector2I, Vector2I)> {
    file.items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| match it {
            SchItem::Line(w) if w.common.layer == SchLayerId::Wire && w.start != w.end => {
                Some((i, w.start, w.end))
            }
            _ => None,
        })
        .collect()
}

/// Absolute connection points of one placed symbol's pins, as
/// `(pin number, point)`.
///
/// NOTE(kicad parity): `SCH_SYMBOL::GetPinPhysicalPosition` /
/// `kicad-sch-conn`'s `symbol_pin_position` — `pos + transform · lib_pin.pos`.
pub(crate) fn symbol_pin_points(s: &SchSymbol) -> Vec<(String, Vector2I)> {
    let Some(ls) = s.lib_symbol.as_ref() else {
        return Vec::new();
    };
    ls.drawings
        .iter()
        .filter_map(|d| match d {
            LibSymbolDrawing::Pin(p) => {
                let t = s.symbol.transform.transform_coordinate(p.position);
                Some((p.number.clone(), Vector2I::new(s.pos.x + t.x, s.pos.y + t.y)))
            }
            _ => None,
        })
        .collect()
}

/// Every connection point a label kind contributes, with a flag for whether it
/// is a label (labels set `breakLines` but contribute no exit angle —
/// `junction_helpers.cpp:196-215`) rather than a sheet pin (which does).
pub(crate) fn label_points(file: &SchematicFile) -> Vec<Vector2I> {
    file.items
        .iter()
        .filter_map(|it| match it {
            SchItem::GlobalLabel(l) => Some(l.label.text.text.pos),
            SchItem::HierLabel(l) => Some(l.label.text.text.pos),
            SchItem::Label(l) => Some(l.label.text.text.pos),
            _ => None,
        })
        .collect()
}

/// Every sheet pin's connection point, as `(sheet item index, point)`.
pub(crate) fn sheet_pin_points(file: &SchematicFile) -> Vec<(usize, Vector2I)> {
    let mut out = Vec::new();
    for (i, it) in file.items.iter().enumerate() {
        if let SchItem::Sheet(sh) = it {
            for p in &sh.pins {
                out.push((i, p.label.text.text.pos));
            }
        }
    }
    out
}

/// Is `p` on segment `a..b`, endpoints INCLUDED? (`IsPointOnSegment`.)
pub(crate) fn point_on_segment(a: Vector2I, b: Vector2I, p: Vector2I) -> bool {
    if p == a || p == b {
        return true;
    }
    strictly_inside_segment(a, b, p)
}

/// The reduced (primitive) direction from `a` to `b` — the key that stands in
/// for `SCH_LINE::GetAngleFrom`'s integer degrees in the exit-angle set.
pub(crate) fn reduced_dir(a: Vector2I, b: Vector2I) -> (i32, i32) {
    let (mut dx, mut dy) = (b.x - a.x, b.y - a.y);
    let g = gcd(dx.unsigned_abs(), dy.unsigned_abs()) as i32;
    if g > 1 {
        dx /= g;
        dy /= g;
    }
    (dx, dy)
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a.max(1)
    } else {
        gcd(b, a % b)
    }
}

/// A point in mm, for messages.
pub(crate) fn fmt_mm(p: Vector2I) -> String {
    format!("({:.2}, {:.2})", p.x as f64 / 10000.0, p.y as f64 / 10000.0)
}

/// Length of the shared span of two COLLINEAR segments, or 0 when they are not
/// collinear or touch in at most a point.
pub(crate) fn collinear_overlap_len(a1: Vector2I, b1: Vector2I, a2: Vector2I, b2: Vector2I) -> i64 {
    let d = ((b1.x - a1.x) as i64, (b1.y - a1.y) as i64);
    // Both endpoints of the second segment must lie on the first's infinite line.
    for q in [a2, b2] {
        let v = ((q.x - a1.x) as i64, (q.y - a1.y) as i64);
        if d.0 * v.1 - d.1 * v.0 != 0 {
            return 0;
        }
    }
    let len2 = d.0 * d.0 + d.1 * d.1;
    if len2 == 0 {
        return 0;
    }
    // Project onto the first segment's parameter, scaled by len2.
    let t = |q: Vector2I| ((q.x - a1.x) as i64) * d.0 + ((q.y - a1.y) as i64) * d.1;
    let (lo1, hi1) = (0, len2);
    let (mut lo2, mut hi2) = (t(a2), t(b2));
    if lo2 > hi2 {
        std::mem::swap(&mut lo2, &mut hi2);
    }
    (hi1.min(hi2) - lo1.max(lo2)).max(0)
}

/// **Is an explicit junction dot needed at `p`?** — the port of
/// `SCH_SCREEN::IsExplicitJunctionNeeded` (`eeschema/sch_screen.cpp:538`) over
/// `JUNCTION_HELPERS::AnalyzePoint` (`eeschema/junction_helpers.cpp:32`), read
/// at `87de73b20bb971b71dcf7f67d54867249acbeb98`. Buses and bus entries are out
/// of scope (this authoring layer never emits them).
///
/// The rule, faithfully: build a set of **exit angles** at `p`, and
/// `isJunction = exitAngles.size() >= 3`.
///
///  * collinear wires through `p` are MERGED first, unless there is already a
///    dot there (the C++ `do { … } while( merged )` loop is skipped when
///    `hasExplicitJunctionDot`). So a straight continuation drawn as two
///    abutting segments counts as one line;
///  * a (merged) wire with an ENDPOINT at `p` contributes 1 exit angle and sets
///    `breakLines`;
///  * a (merged) wire passing STRICTLY THROUGH `p` contributes 2 exit angles
///    (both directions) — but only if `breakLines` was set by something else.
///    That deferral (`junction_helpers.cpp:221-231`) is what stops two crossing
///    wires from being read as a junction;
///  * a symbol or sheet connected at `p` contributes one *unique* angle each
///    (`uniqueAngle++`, `:180-192`), so a pin never cancels a wire's angle;
///  * a label connected at `p` sets `breakLines` and contributes NO angle
///    (`:194-215`).
///
/// Worked consequences, both reachable from ordinary authoring order:
///  * an L-corner — two wire ends, not collinear — is 2 angles: no dot;
///  * a branch END landing mid-trunk is 1 (the branch) + 2 (the trunk, now
///    un-deferred) = 3: **a dot, and the trunk gets split**. That is why the
///    cleanup pass makes the sloppy geometry mean what eeschema means by it.
///
/// `extra_pins` are connection points that behave like a symbol pin but are not
/// in `file.items` yet — see [`Builder::pending_sheet_pins`].
pub(crate) fn needs_junction_at(
    file: &SchematicFile,
    p: Vector2I,
    has_dot: bool,
    extra_pins: &[Vector2I],
) -> bool {
    // Every wire whose segment contains `p` (endpoints included).
    let at: Vec<(Vector2I, Vector2I)> = wire_segments(file)
        .into_iter()
        .filter(|&(_, a, b)| point_on_segment(a, b, p))
        .map(|(_, a, b)| (a, b))
        .collect();

    let mut break_lines = false;
    // Exit angles contributed immediately, and the deferred mid-point ones.
    let mut angles: HashSet<(i32, i32)> = HashSet::new();
    let mut deferred: HashSet<(i32, i32)> = HashSet::new();
    let mut unique = 0usize;

    if has_dot {
        // No collinear merge: every segment is analysed on its own.
        for (a, b) in &at {
            if *a == p || *b == p {
                break_lines = true;
                let other = if *a == p { *b } else { *a };
                angles.insert(reduced_dir(p, other));
            } else {
                deferred.insert(reduced_dir(p, *a));
                deferred.insert(reduced_dir(p, *b));
            }
        }
    } else {
        // Merge collinear wires: all of these pass through `p`, so "collinear
        // and touching" is just "same undirected direction through `p`".
        // Per direction, note which of the two rays from `p` is covered.
        let mut rays: HashMap<(i32, i32), (bool, bool)> = HashMap::new();
        for &(a, b) in &at {
            let d = undirected_dir(a, b);
            let e = rays.entry(d).or_insert((false, false));
            for q in [a, b] {
                if q == p {
                    continue;
                }
                // Which ray does `q` sit on, measured against `d`?
                let v = ((q.x - p.x) as i64, (q.y - p.y) as i64);
                if v.0 * d.0 as i64 + v.1 * d.1 as i64 > 0 {
                    e.0 = true;
                } else {
                    e.1 = true;
                }
            }
        }
        for (d, (fwd, bwd)) in rays {
            match (fwd, bwd) {
                // The merged line straddles `p`: a mid-point, deferred.
                (true, true) => {
                    deferred.insert(d);
                    deferred.insert((-d.0, -d.1));
                }
                // The merged line ENDS at `p`.
                (true, false) => {
                    break_lines = true;
                    angles.insert(d);
                }
                (false, true) => {
                    break_lines = true;
                    angles.insert((-d.0, -d.1));
                }
                (false, false) => {}
            }
        }
    }

    for it in &file.items {
        match it {
            SchItem::Symbol(s) => {
                if symbol_pin_points(s).iter().any(|(_, q)| *q == p) {
                    break_lines = true;
                    unique += 1;
                }
            }
            SchItem::Sheet(sh) => {
                if sh.pins.iter().any(|q| q.label.text.text.pos == p) {
                    break_lines = true;
                    unique += 1;
                }
            }
            // A label sets `breakLines` and contributes NO exit angle
            // (`junction_helpers.cpp:194-215`).
            SchItem::Label(l) if l.label.text.text.pos == p => break_lines = true,
            SchItem::GlobalLabel(l) if l.label.text.text.pos == p => break_lines = true,
            SchItem::HierLabel(l) if l.label.text.text.pos == p => break_lines = true,
            _ => {}
        }
    }

    if extra_pins.contains(&p) {
        break_lines = true;
        unique += 1;
    }

    if break_lines {
        angles.extend(deferred);
    }
    angles.len() + unique >= 3
}

/// A canonical (sign-normalised) reduced direction, so `a→b` and `b→a` give the
/// same key — what "collinear" needs.
fn undirected_dir(a: Vector2I, b: Vector2I) -> (i32, i32) {
    let (dx, dy) = reduced_dir(a, b);
    if (dx, dy) < (-dx, -dy) {
        (-dx, -dy)
    } else {
        (dx, dy)
    }
}

/// Is `p` on segment `a..b`, strictly between the two endpoints?
///
/// Exact in `i64`: collinear (zero cross product) **and** inside the segment's
/// span, with both endpoints excluded — a wire that merely *ends* at `p` is
/// already a coincident endpoint and must not be split.
fn strictly_inside_segment(a: Vector2I, b: Vector2I, p: Vector2I) -> bool {
    if p == a || p == b || a == b {
        return false;
    }
    let (abx, aby) = ((b.x - a.x) as i64, (b.y - a.y) as i64);
    let (apx, apy) = ((p.x - a.x) as i64, (p.y - a.y) as i64);
    if abx * apy - aby * apx != 0 {
        return false;
    }
    let dot = apx * abx + apy * aby;
    let len2 = abx * abx + aby * aby;
    dot > 0 && dot < len2
}

/// `Some(true)` when every pin sits at or below the body (so the free side is
/// ABOVE), `Some(false)` when every pin sits at or above it, `None` when the
/// pins straddle the body (the usual 2-pin passive or IC).
fn pin_free_side(ls: &LibSymbol, transform: Transform) -> Option<bool> {
    let (_, y0, _, y1) = outline_bbox(ls, transform, false)?;
    let mut min_pin = i32::MAX;
    let mut max_pin = i32::MIN;
    for d in &ls.drawings {
        let LibSymbolDrawing::Pin(p) = d else { continue };
        let t = transform.transform_coordinate(p.position);
        min_pin = min_pin.min(t.y);
        max_pin = max_pin.max(t.y);
    }
    if min_pin > max_pin {
        return None; // no pins at all
    }
    if min_pin >= y1 {
        return Some(true);
    }
    if max_pin <= y0 {
        return Some(false);
    }
    None
}

/// The sheet-frame offset a field gets from an explicit override or from the
/// library, or `None` when it would fall back to the bounding-box rule.
fn resolved_offset(
    ls: &LibSymbol,
    spec: &Place,
    id: FieldT,
    transform: Transform,
) -> Option<Vector2I> {
    if let Some(off) = spec.explicit(id) {
        return Some(off);
    }
    let lib_pos = ls.field(id).map(|f| f.text.pos).unwrap_or_default();
    (lib_pos != Vector2I::new(0, 0)).then(|| transform.transform_coordinate(lib_pos))
}

/// Does the symbol have exactly two pins that sit on the same sheet column,
/// one above the other, once the placement transform is applied?
///
/// That is the geometry whose wire runs vertically through the symbol origin,
/// so a field parked "below" the body lands ON the wire. A vertical `Device:R`
/// in a series run is the case; a horizontal one is not.
fn two_pin_vertical(ls: &LibSymbol, transform: Transform) -> bool {
    let mut pins = Vec::new();
    for d in &ls.drawings {
        if let LibSymbolDrawing::Pin(p) = d {
            pins.push(transform.transform_coordinate(p.position));
            if pins.len() > 2 {
                return false;
            }
        }
    }
    pins.len() == 2 && pins[0].x == pins[1].x && pins[0].y != pins[1].y
}

/// The x shift that turns a `Center`-justified field into a `Left`- or
/// `Right`-anchored one: half the *measured* text width.
///
/// Emulating the justification instead of storing it is deliberate — see
/// [`Anchor`]. It also means the caller gets alignment that is exact for the
/// string actually being drawn, rather than for a `2.2 + 0.55 × chars`
/// estimate.
fn anchor_shift(text: &str, size: i32, anchor: Anchor) -> i32 {
    match anchor {
        Anchor::Center => 0,
        Anchor::Left => text_extents_iu(text, size).x / 2,
        Anchor::Right => -text_extents_iu(text, size).x / 2,
    }
}

/// One field's offset from the symbol origin for [`Place::fields_beside`]:
/// Reference over Value, clear of the body-and-pins bbox on `side`, with the
/// two lines sharing a margin (so they read as a block).
fn beside_offset(
    ls: &LibSymbol,
    transform: Transform,
    id: FieldT,
    text: &str,
    size: i32,
    side: Side,
) -> Vector2I {
    let gap = mm(1.27);
    let sep = mm(1.27); // half the 2.54 mm stack pitch
    let (x0, y0, x1, y1) = outline_bbox(ls, transform, true).unwrap_or((0, 0, 0, 0));
    let first = id == FieldT::Reference;
    match side {
        Side::Right => Vector2I::new(
            x1 + gap + anchor_shift(text, size, Anchor::Left),
            (y0 + y1) / 2 + if first { -sep } else { sep },
        ),
        Side::Left => Vector2I::new(
            x0 - gap + anchor_shift(text, size, Anchor::Right),
            (y0 + y1) / 2 + if first { -sep } else { sep },
        ),
        Side::Top => Vector2I::new(0, y0 - gap - if first { 2 * sep } else { 0 }),
        Side::Bottom => Vector2I::new(0, y1 + gap + if first { 0 } else { 2 * sep }),
    }
}

/// The offset the bbox fallback uses for a **vertical 2-pin** part, where
/// "below" is the wire.
///
/// If the partner mandatory field already resolves to an offset that is beside
/// the body (`|dx| > |dy|`, which is exactly what `Device:R`'s library
/// Reference offset `(2.032, 0)` gives), stack under/over it at the SAME x, so
/// the pair reads as one block. Otherwise left-align just clear of the
/// body-and-pins bbox on the right.
fn fallback_beside_offset(
    ls: &LibSymbol,
    transform: Transform,
    id: FieldT,
    text: &str,
    size: i32,
    partner: Option<Vector2I>,
) -> Vector2I {
    let sep = mm(1.27);
    let first = id == FieldT::Reference;
    match partner {
        Some(o) if o.x.abs() > o.y.abs() => {
            Vector2I::new(o.x, o.y + if first { -2 * sep } else { 2 * sep })
        }
        _ => {
            let side = if partner.map(|o| o.x).unwrap_or(0) < 0 {
                Side::Left
            } else {
                Side::Right
            };
            beside_offset(ls, transform, id, text, size, side)
        }
    }
}

/// Store a field at `p` with the one orientation-independent justification
/// (`Center`/`Center`) and the angle that renders horizontally.
fn set_centred_field(
    s: &mut SchSymbol,
    id: FieldT,
    text: &str,
    p: Vector2I,
    visible: bool,
    transform: Transform,
) {
    set_field(s, id, text, p, visible);
    if let Some(f) = s.field_mut(id) {
        f.text.attrs.angle = horizontal_angle(transform);
        f.text.attrs.halign = GrTextHAlign::Center;
        f.text.attrs.valign = GrTextVAlign::Center;
    }
}

/// Position one mandatory field of a freshly-placed symbol.
///
/// Order of preference:
///  1. an explicit `.ref_at()` / `.value_at()` — sheet-frame offset from the
///     symbol origin, [`Anchor`]-adjusted, forced to read horizontally;
///  2. [`Place::fields_beside`] — the pair stacked clear of the bbox on one
///     side;
///  3. the LIBRARY's own field offset, mapped through the placement transform
///     (what eeschema does when you drop a symbol: the C++ keeps the field
///     position in the symbol's *unrotated* frame and applies the transform on
///     read, so the fields rotate with the body and keep the library's
///     justification / text angle);
///  4. if the library gives no offset for that field (both coordinates 0 —
///     true for every `Builder::define`d symbol, and for `Device:R`'s Value),
///     just clear of the body bounding box: Reference above, Value below, in
///     SHEET coordinates and reading horizontally — EXCEPT for a 2-pin part
///     whose pins are top/bottom, where "below" is the wire and the pair goes
///     BESIDE the body instead ([`fallback_beside_offset`]).
///
/// Rendering notes that are easy to get wrong (see
/// `kicad-sch-plot/src/text.rs`, `SCH_FIELD::Plot`):
///   * the plotter flips a field's text angle horizontal↔vertical whenever the
///     symbol transform has `y1 != 0` (i.e. for R90/R270). So a field that
///     must read horizontally on a 90°-rotated symbol has to be STORED with
///     angle 90. [`horizontal_angle`] does that.
///   * the field is plotted centred on its bounding-box centre, and that box
///     is built in the unrotated frame and then transformed — so a non-centred
///     justification flips side under `Mirror::Y` / R180 (a `Right`-aligned
///     field renders left-aligned). Only `Center`/`Center` is orientation
///     independent, which is what branches 1 and 3 use.
fn place_field(
    s: &mut SchSymbol,
    ls: &LibSymbol,
    id: FieldT,
    text: &str,
    visible: bool,
    spec: &Place,
    transform: Transform,
) {
    let pos = spec.pos;
    // The field's own text height, as `SchSymbol::new` defaulted it (50 mil);
    // the anchor emulation needs it to measure the string.
    let size = s
        .field(id)
        .map(|f| f.text.attrs.size.y)
        .unwrap_or_else(|| mm(DEFAULT_TEXT_MM));

    if let Some(off) = spec.explicit(id) {
        let anchor = if id == FieldT::Reference {
            spec.ref_anchor
        } else {
            spec.value_anchor
        };
        let dx = off.x + anchor_shift(text, size, anchor);
        set_centred_field(s, id, text, Vector2I::new(pos.x + dx, pos.y + off.y), visible, transform);
        return;
    }

    if let Some(side) = spec.beside {
        let off = beside_offset(ls, transform, id, text, size, side);
        set_centred_field(s, id, text, Vector2I::new(pos.x + off.x, pos.y + off.y), visible, transform);
        return;
    }

    let lib_field = ls.field(id);
    let lib_pos = lib_field.map(|f| f.text.pos).unwrap_or_default();

    if lib_pos != Vector2I::new(0, 0) {
        let t = transform.transform_coordinate(lib_pos);
        set_field(s, id, text, Vector2I::new(pos.x + t.x, pos.y + t.y), visible);
        if let (Some(src), Some(f)) = (lib_field.cloned(), s.field_mut(id)) {
            f.text.attrs.angle = src.text.attrs.angle;
            f.text.attrs.halign = src.text.attrs.halign;
            f.text.attrs.valign = src.text.attrs.valign;
            f.text.attrs.size = src.text.attrs.size;
        }
        return;
    }

    // Fallback: clear of the (transformed) body-AND-PINS bounding box, so the
    // text cannot land on a pin line, a pin name or a pin number either.
    let gap = mm(1.27); // half a 1.27 mm text height + 0.635 mm of air
    // Reference above / Value below — unless the OTHER mandatory field has a
    // library offset that already puts it on that side, in which case take the
    // opposite one. (`Device:R` at R270 is the case that bites: its Reference
    // offset rotates to 2.03 mm *below* the origin, which is where the Value
    // fallback would otherwise land, and the two texts overprint.)
    let partner = if id == FieldT::Reference {
        FieldT::Value
    } else {
        FieldT::Reference
    };
    let partner_off = resolved_offset(ls, spec, partner, transform);

    // A 2-pin part whose pins are TOP and BOTTOM after the transform — a
    // vertical `Device:R` in a series run, the single most common part on a
    // schematic — has its wire running straight through the "below" slot, so
    // "below" is exactly where the Value must NOT go. Put the pair BESIDE the
    // body instead, which is what eeschema's own autoplace does.
    if two_pin_vertical(ls, transform) {
        let off = fallback_beside_offset(ls, transform, id, text, size, partner_off);
        set_centred_field(s, id, text, Vector2I::new(pos.x + off.x, pos.y + off.y), visible, transform);
        return;
    }

    let partner_dy = partner_off.map(|o| o.y);
    let above = match pin_free_side(ls, transform) {
        // Every pin is on one side of the body (a power symbol's single pin at
        // the origin, say): the text goes on the other side, so it never lands
        // on the wire. Before this, a `+3V3` glyph — which points UP — had its
        // rail name printed DOWN on the stub.
        Some(free_above) => free_above,
        None => match partner_dy {
            Some(dy) if dy > 0 => true,
            Some(dy) if dy < 0 => false,
            _ => id == FieldT::Reference,
        },
    };
    let p = match outline_bbox(ls, transform, true) {
        Some((_, y0, _, y1)) => {
            let y = if above { y0 - gap } else { y1 + gap };
            Vector2I::new(pos.x, pos.y + y)
        }
        // No body graphics at all: keep the historical ±3 mm.
        None => {
            let y = if above { -mm(3.0) } else { mm(3.0) };
            Vector2I::new(pos.x, pos.y + y)
        }
    };
    set_field(s, id, text, p, visible);
    if let Some(f) = s.field_mut(id) {
        f.text.attrs.angle = horizontal_angle(transform);
        f.text.attrs.halign = GrTextHAlign::Center;
        f.text.attrs.valign = GrTextVAlign::Center;
    }
}

/// The field text angle that renders HORIZONTALLY under `transform`.
///
/// `SCH_FIELD::Plot` (`kicad-sch-plot/src/text.rs`): the stored angle is
/// swapped horizontal↔vertical when the symbol transform has `y1 != 0`, which
/// is exactly the R90/R270 cases. So a rotated symbol needs a stored angle of
/// 90 to read horizontally, and an unrotated one needs 0.
pub fn horizontal_angle(transform: Transform) -> EdaAngle {
    if transform.y1 != 0 {
        ANGLE_90
    } else {
        ANGLE_0
    }
}

/// Body bounding box of a library symbol **in sheet coordinates relative to
/// the placement origin** (i.e. transform applied, origin not added).
/// Graphics only — pins and fields excluded. `None` when the symbol has no
/// body graphics (e.g. a bare `PWR_FLAG`).
pub fn body_bbox(ls: &LibSymbol, transform: Transform) -> Option<(i32, i32, i32, i32)> {
    outline_bbox(ls, transform, false)
}

/// [`body_bbox`], optionally including every pin (both its connection point
/// and the body end of its line, which is where KiCad draws the pin number).
pub fn outline_bbox(
    ls: &LibSymbol,
    transform: Transform,
    with_pins: bool,
) -> Option<(i32, i32, i32, i32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    let mut any = false;
    let mut acc = |p: Vector2I| {
        let t = transform.transform_coordinate(p);
        x0 = x0.min(t.x);
        y0 = y0.min(t.y);
        x1 = x1.max(t.x);
        y1 = y1.max(t.y);
        any = true;
    };
    for p in body_points(&ls.drawings) {
        acc(p);
    }
    if with_pins {
        for d in &ls.drawings {
            let LibSymbolDrawing::Pin(p) = d else { continue };
            let len = p.length.unwrap_or(0);
            acc(p.position);
            // NOTE(kicad parity): `SCH_PIN::PlotPinType` draws `Up` towards
            // -Y and `Down` towards +Y in the (screen-down) symbol frame.
            acc(match p.orientation {
                PinOrientation::Right => Vector2I::new(p.position.x + len, p.position.y),
                PinOrientation::Left => Vector2I::new(p.position.x - len, p.position.y),
                PinOrientation::Up => Vector2I::new(p.position.x, p.position.y - len),
                PinOrientation::Down => Vector2I::new(p.position.x, p.position.y + len),
                PinOrientation::Inherit => p.position,
            });
        }
    }
    any.then_some((x0, y0, x1, y1))
}

/// Every extreme point of a symbol's body graphics, in the library frame.
/// Handles both the `start`/`end` shapes and polyline outlines (which is what
/// [`seg`] and every real `.kicad_sym` line produces).
fn body_points(drawings: &[LibSymbolDrawing]) -> Vec<Vector2I> {
    let mut pts = Vec::new();
    for d in drawings {
        let LibSymbolDrawing::Shape(sh) = d else {
            continue;
        };
        match sh.shape.shape {
            ShapeT::Poly => {
                if sh.shape.poly.outline_count() > 0 {
                    let o = sh.shape.poly.outline(0);
                    for i in 0..o.point_count() {
                        pts.push(o.cpoint(i));
                    }
                }
            }
            ShapeT::Circle => {
                let c = sh.shape.get_center();
                let r = sh.shape.get_radius();
                pts.push(Vector2I::new(c.x - r, c.y - r));
                pts.push(Vector2I::new(c.x + r, c.y + r));
            }
            ShapeT::Arc => {
                pts.push(sh.shape.start);
                pts.push(sh.shape.get_arc_mid());
                pts.push(sh.shape.end);
            }
            _ => {
                pts.push(sh.shape.start);
                pts.push(sh.shape.end);
            }
        }
    }
    pts
}

fn prefix_of(refdes: &str) -> String {
    refdes
        .chars()
        .take_while(|c| c.is_alphabetic() || *c == '#')
        .collect()
}

/// The OUTWARD direction for a pin: which face of the symbol body the pin sits
/// beyond, taken from the body's shape geometry (robust regardless of how the
/// pin's orientation was authored). Falls back to the pin's dominant offset
/// from the origin when there is no body shape (e.g. power symbols).
fn outward_from_body(drawings: &[LibSymbolDrawing], pin: Vector2I) -> Vector2I {
    let (mut minx, mut miny, mut maxx, mut maxy) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    let mut any = false;
    for v in body_points(drawings) {
        minx = minx.min(v.x);
        miny = miny.min(v.y);
        maxx = maxx.max(v.x);
        maxy = maxy.max(v.y);
        any = true;
    }
    if any {
        let left = minx - pin.x;
        let right = pin.x - maxx;
        let up = miny - pin.y;
        let down = pin.y - maxy;
        let m = left.max(right).max(up).max(down);
        if m > 0 {
            if m == left {
                return Vector2I::new(-1, 0);
            }
            if m == right {
                return Vector2I::new(1, 0);
            }
            if m == up {
                return Vector2I::new(0, -1);
            }
            return Vector2I::new(0, 1);
        }
    }
    if pin.x.abs() >= pin.y.abs() {
        Vector2I::new(pin.x.signum(), 0)
    } else {
        Vector2I::new(0, pin.y.signum())
    }
}

/// Resolve a real symbol's `extends` (inheritance) chain so that a derived
/// symbol carries the root ancestor's pins and graphics (`LIB_SYMBOL::Flatten`).
/// Derived symbols override the inherited fields/identity.
fn flatten(all: &[LibSymbol], sym: &LibSymbol) -> LibSymbol {
    if sym.parent_name.is_empty() {
        return sym.clone();
    }
    let Some(parent) = all.iter().find(|s| s.name == sym.parent_name) else {
        return sym.clone();
    };
    let mut base = flatten(all, parent);
    base.name = sym.name.clone();
    base.lib_id = sym.lib_id.clone();
    base.parent_name = String::new();
    base.options = sym.options;
    // Derived fields override inherited ones (matched by canonical id/name).
    for df in &sym.fields {
        if let Some(bf) = base
            .fields
            .iter_mut()
            .find(|f| f.id == df.id && f.name == df.name)
        {
            *bf = df.clone();
        } else {
            base.fields.push(df.clone());
        }
    }
    base
}
