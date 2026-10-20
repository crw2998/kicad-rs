//! Port of the pcbnew expression context: `pcbexpr_evaluator.cpp`
//! (`PCBEXPR_CONTEXT`, `PCBEXPR_VAR_REF` and its subclasses, `CreateVarRef`)
//! and `pcbexpr_functions.cpp` (the function library).
//!
//! The expression front-end itself (tokenizer, parser, codegen, VM) is the
//! [`kicad_eval`] crate. This module supplies the [`Resolver`] (variable and
//! function resolution) and the per-evaluation [`PcbExprContext`] that the
//! compiled u-code reads board items from, mirroring `PCBEXPR_CONTEXT`.
//!
//! ## Property lookup
//! The C++ resolves `A.<field>` through `PROPERTY_MANAGER` reflection. The
//! Rust [`crate::item::DrcItem`] exposes the concrete subset of properties that
//! `.kicad_dru` rules actually reference, and [`PcbVarRef`] maps a field name
//! onto one of them. Unknown fields produce a `ParseError` var-ref (→
//! "Unrecognized property"), exactly as in the C++.
//!
//! ## Function library
//! Every function registered by `PCBEXPR_BUILTIN_FUNCTIONS::RegisterAllFunctions`
//! is reproduced. Functions needing zone geometry / courtyards
//! (`intersectsArea`, `intersectsCourtyard`, `enclosedByArea`, `memberOf*`,
//! `fromTo`, `getField`) are wired to a [`GeometryProvider`] hook; when no
//! provider is installed they evaluate to the same conservative `0.0` the C++
//! returns when the relevant cache/board data is unavailable. See COVERAGE.md
//! for the per-function ported/stubbed table.

use std::any::Any;
use std::rc::Rc;

use kicad_eval::libeval_compiler::{Context, FuncCallRef, Resolver, Value, VarRef, VarType};
use kicad_eval::string_utils::wild_compare_string;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

use crate::drc_rule::DrcConstraintType;
use crate::item::{DrcItem, KicadT};

/// Hook for the geometry-dependent functions (`intersectsArea`,
/// `intersectsCourtyard`, `enclosedByArea`, `memberOf*`, `fromTo`,
/// `getField`). The wave-2 geometry providers can install one; without it the
/// functions return their documented conservative defaults.
pub trait GeometryProvider {
    /// `intersectsArea` / `insideArea` (`'x'` is a zone name or UUID, or A/B).
    /// `item` is the receiver's [`DrcItem`] snapshot (its `uuid` identifies
    /// the board item; `layer` carries the evaluation layer).
    fn intersects_area(&self, _item: Option<&DrcItem>, _arg: &str) -> bool {
        false
    }
    /// `enclosedByArea`.
    fn enclosed_by_area(&self, _item: Option<&DrcItem>, _arg: &str) -> bool {
        false
    }
    /// `intersectsCourtyard` (and the front/back variants distinguished by
    /// `side`: `None` = either, `Some(true)` = front, `Some(false)` = back).
    fn intersects_courtyard(
        &self,
        _item: Option<&DrcItem>,
        _arg: &str,
        _side: Option<bool>,
    ) -> bool {
        false
    }
    /// `memberOfFootprint('x')`: does the item's PARENT footprint match the
    /// footprint selector (reference wildcard, `lib:fp` FPID, or
    /// `${CLASS:name}`)? An item with no parent footprint is false.
    fn member_of_footprint(&self, _item: Option<&DrcItem>, _arg: &str) -> bool {
        false
    }
    /// `memberOfGroup` / `memberOf`.
    fn member_of_group(&self, _item: Option<&DrcItem>, _arg: &str) -> bool {
        false
    }
    /// `getField` — returns the field text (empty if unknown).
    fn get_field(&self, _item: Option<&DrcItem>, _field: &str) -> String {
        String::new()
    }
    /// `fromTo` — whether the item is on the given from/to path.
    #[allow(clippy::wrong_self_convention)]
    fn from_to(&self, _item: Option<&DrcItem>, _from: &str, _to: &str) -> bool {
        false
    }
}

/// The per-evaluation context state stashed in the libeval [`Context`]'s
/// `user_data`. Equivalent to `PCBEXPR_CONTEXT`'s item/layer/constraint fields.
pub struct PcbExprContext {
    /// `m_items[0]`, `m_items[1]`. Shared [`DrcItem`] snapshots, or `None`.
    pub items: [Option<Rc<DrcItem>>; 2],
    pub layer: PcbLayerId,
    pub constraint: DrcConstraintType,
    pub geometry: Option<Rc<dyn GeometryProvider>>,
}

impl PcbExprContext {
    pub fn new(constraint: DrcConstraintType, layer: PcbLayerId) -> Self {
        PcbExprContext { items: [None, None], layer, constraint, geometry: None }
    }

    pub fn item(&self, index: usize) -> Option<&DrcItem> {
        self.items.get(index).and_then(|i| i.as_deref())
    }
}

/// Fetch the [`PcbExprContext`] back out of a libeval [`Context`].
fn get_pcb_ctx(c: &Context) -> Option<&PcbExprContext> {
    c.user_data().and_then(|d| d.downcast_ref::<PcbExprContext>())
}

// ---------------------------------------------------------------------------
// VAR_REF
// ---------------------------------------------------------------------------

/// Which property a var-ref resolves to. Mirrors the specialised
/// `PCBEXPR_*_REF` classes plus the generic property path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    /// Bare object reference (`A`, `B`) — used as the receiver for method calls.
    Object,
    /// `L` — the active layer.
    Layer,
    Null,
    Type,
    NetClass,
    NetName,
    Net,
    Width,
    ItemLayer,
    Reference,
    Name,
    PositionX,
    PositionY,
    Orientation,
    LayerBottom,
    LayerTop,
    ViaType,
    PadType,
    PadShape,
    /// A property the model doesn't expose → "Unrecognized property".
    Unknown,
}

/// Port of `PCBEXPR_VAR_REF` (and the netclass/netname/type specialisations).
pub struct PcbVarRef {
    item_index: usize,
    field: Field,
    var_type: VarType,
}

impl PcbVarRef {
    fn new(item_index: usize, field: Field, var_type: VarType) -> Self {
        PcbVarRef { item_index, field, var_type }
    }
}

impl VarRef for PcbVarRef {
    fn var_type(&self) -> VarType {
        self.var_type
    }

    fn get_value(&self, ctx: &mut Context) -> Value {
        let Some(c) = get_pcb_ctx(ctx) else {
            return Value::undefined();
        };

        if self.field == Field::Null {
            return Value::null_value();
        }

        if self.field == Field::Layer {
            // `L` — the active layer.
            return Value::string(Lset::name(c.layer));
        }

        let Some(item) = c.item(self.item_index) else {
            return Value::undefined();
        };

        match self.field {
            Field::Object => Value::undefined(),
            Field::Type => match item.effective_type() {
                Some(t) => Value::string(t.type_name()),
                None => Value::undefined(),
            },
            Field::NetClass => {
                // Wildcard-aware constituent comparison is handled by
                // `equal_to` on a plain string here; the effective name is the
                // comma-joined constituent list, the same string the C++
                // `PCBEXPR_NETCLASS_VALUE::AsString()` yields. For wildcard /
                // constituent membership we expose the *first* constituent and
                // rely on `hasNetclass()`; equality against the effective name
                // works for the common single-class case.
                if item.netclass_names.is_empty() {
                    Value::undefined()
                } else {
                    Value::string(item.netclass_names.join(","))
                }
            }
            Field::NetName => match &item.net_name {
                Some(n) => Value::string(n.as_str()),
                None => Value::undefined(),
            },
            Field::Net => match &item.net_name {
                // The C++ PCBEXPR_NET_VALUE compares by netcode but stringifies
                // to the net name; a plain string is adequate for the
                // name-equality conditions the corpus uses.
                Some(n) => Value::string(n.as_str()),
                None => Value::undefined(),
            },
            Field::Width => match item.width {
                Some(w) => Value::number(w as f64),
                None => Value::undefined(),
            },
            Field::ItemLayer => match item.layer {
                Some(l) => Value::string(Lset::name(l)),
                None => Value::undefined(),
            },
            Field::Reference => match &item.reference {
                Some(r) => Value::string(r.as_str()),
                None => Value::undefined(),
            },
            Field::Name => match &item.name {
                Some(n) => Value::string(n.as_str()),
                None => Value::undefined(),
            },
            Field::PositionX => match item.position {
                Some((x, _)) => Value::number(x as f64),
                None => Value::undefined(),
            },
            Field::PositionY => match item.position {
                Some((_, y)) => Value::number(y as f64),
                None => Value::undefined(),
            },
            Field::Orientation => match item.orientation {
                Some(deg) => Value::number(deg),
                None => Value::undefined(),
            },
            Field::LayerBottom => match item.layer_bottom {
                Some(l) => Value::string(Lset::name(l)),
                None => Value::undefined(),
            },
            Field::LayerTop => match item.layer_top {
                Some(l) => Value::string(Lset::name(l)),
                None => Value::undefined(),
            },
            Field::ViaType => match item.via_kind {
                Some(k) => Value::string(k.name()),
                None => Value::undefined(),
            },
            Field::PadType => match item.pad_kind {
                Some(k) => Value::string(k.pad_type_name()),
                None => Value::undefined(),
            },
            Field::PadShape => Value::undefined(),
            _ => Value::undefined(),
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Map a (possibly `_`-separated) field name onto a [`Field`] and its
/// var-type. Mirrors `CreateVarRef`'s `field.Replace("_", " ")` plus the
/// property-manager type lookup.
fn resolve_field(field: &str) -> (Field, VarType) {
    let norm = field.to_ascii_lowercase();

    match norm.as_str() {
        "netclass" => (Field::NetClass, VarType::String),
        "componentclass" => (Field::NetClass, VarType::String), // see note in code
        "netname" => (Field::NetName, VarType::String),
        "net" => (Field::Net, VarType::String),
        "type" => (Field::Type, VarType::String),
        "width" => (Field::Width, VarType::Numeric),
        "layer" => (Field::ItemLayer, VarType::String),
        "reference" => (Field::Reference, VarType::String),
        "name" => (Field::Name, VarType::String),
        "position_x" | "position x" => (Field::PositionX, VarType::Numeric),
        "position_y" | "position y" => (Field::PositionY, VarType::Numeric),
        "orientation" => (Field::Orientation, VarType::NumericDouble),
        "layer_bottom" | "layer bottom" => (Field::LayerBottom, VarType::String),
        "layer_top" | "layer top" => (Field::LayerTop, VarType::String),
        "via_type" | "viatype" => (Field::ViaType, VarType::String),
        "pad_type" | "padtype" => (Field::PadType, VarType::String),
        "pad_shape" | "padshape" => (Field::PadShape, VarType::String),
        _ => (Field::Unknown, VarType::ParseError),
    }
}

// ---------------------------------------------------------------------------
// Resolver (CreateVarRef / CreateFuncCall)
// ---------------------------------------------------------------------------

/// The PCB expression resolver (`PCBEXPR_UCODE::CreateVarRef` /
/// `CreateFuncCall`). Stateless; the per-evaluation data lives in the context.
#[derive(Debug, Default, Clone, Copy)]
pub struct PcbExprResolver;

/// True if compiling this expression flagged a geometry-dependent function.
/// (Tracked via interior mutability is overkill here; callers can recompute by
/// scanning the source. Exposed as a free helper.)
pub fn expression_has_geometry_dependent_functions(expr: &str) -> bool {
    const GEO: &[&str] = &[
        "insidecourtyard",
        "insidefrontcourtyard",
        "insidebackcourtyard",
        "intersectscourtyard",
        "intersectsfrontcourtyard",
        "intersectsbackcourtyard",
        "insidearea",
        "intersectsarea",
        "enclosedbyarea",
    ];

    let lower = expr.to_ascii_lowercase();
    GEO.iter().any(|f| lower.contains(f))
}

impl Resolver for PcbExprResolver {
    fn create_var_ref(&self, var: &str, field: &str) -> Option<Rc<dyn VarRef>> {
        if var.eq_ignore_ascii_case("null") {
            return Some(Rc::new(PcbVarRef::new(0, Field::Null, VarType::Null)));
        }

        let item_index = match var {
            "A" | "AB" => 0,
            "B" => 1,
            "L" => 2,
            _ => return None,
        };

        if field.is_empty() {
            // Bare object reference (receiver for a method call).
            let f = if item_index == 2 { Field::Layer } else { Field::Object };
            return Some(Rc::new(PcbVarRef::new(item_index, f, VarType::Undefined)));
        }

        let (f, vtype) = resolve_field(field);
        Some(Rc::new(PcbVarRef::new(item_index, f, vtype)))
    }

    fn create_func_call(&self, name: &str) -> Option<FuncCallRef> {
        make_func_call(name)
    }
}

// ---------------------------------------------------------------------------
// Function library (pcbexpr_functions.cpp)
// ---------------------------------------------------------------------------

/// Recover the receiver item index from the method's var-ref. The compiler
/// passes the receiver `VAR_REF` (`A`/`B`) as the function's `self`.
fn receiver_index(vref: Option<&dyn VarRef>) -> usize {
    vref.and_then(|v| v.as_any().downcast_ref::<PcbVarRef>())
        .map(|r| r.item_index)
        .unwrap_or(0)
}

/// Pop a string argument (the C++ `aCtx->Pop()->AsString()`).
fn pop_string(ctx: &mut Context) -> String {
    ctx.pop().as_string()
}

fn push_bool(ctx: &mut Context, b: bool) {
    ctx.push(Value::number(if b { 1.0 } else { 0.0 }));
}

/// Build the `FuncCallRef` for a (case-insensitive) function name, mirroring
/// `PCBEXPR_BUILTIN_FUNCTIONS::Get(name.Lower())`.
fn make_func_call(name: &str) -> Option<FuncCallRef> {
    let lower = name.to_ascii_lowercase();

    let f: FuncCallRef = match lower.as_str() {
        "existsonlayer" => Rc::new(exists_on_layer),
        "isplated" => Rc::new(is_plated),
        "ismicrovia" => Rc::new(|c, v| via_predicate(c, v, ViaPred::Micro)),
        "isblindvia" => Rc::new(|c, v| via_predicate(c, v, ViaPred::Blind)),
        "isburiedvia" => Rc::new(|c, v| via_predicate(c, v, ViaPred::Buried)),
        "isblindburiedvia" => Rc::new(|c, v| via_predicate(c, v, ViaPred::BlindBuried)),
        "hasnetclass" => Rc::new(has_netclass),
        "hasexactnetclass" => Rc::new(has_exact_netclass),
        "hascomponentclass" => Rc::new(has_component_class),
        "indiffpair" => Rc::new(in_diff_pair),
        "iscoupleddiffpair" => Rc::new(is_coupled_diff_pair),
        "innetchain" => Rc::new(in_net_chain),
        "hasnetchain" => Rc::new(has_net_chain),
        "innetchainclass" => Rc::new(in_net_chain_class),
        // Geometry-dependent (delegated to the GeometryProvider hook).
        "intersectsarea" | "insidearea" => Rc::new(intersects_area),
        "enclosedbyarea" => Rc::new(enclosed_by_area),
        "intersectscourtyard" | "insidecourtyard" => {
            Rc::new(|c, v| intersects_courtyard(c, v, None))
        }
        "intersectsfrontcourtyard" | "insidefrontcourtyard" => {
            Rc::new(|c, v| intersects_courtyard(c, v, Some(true)))
        }
        "intersectsbackcourtyard" | "insidebackcourtyard" => {
            Rc::new(|c, v| intersects_courtyard(c, v, Some(false)))
        }
        "memberof" | "memberofgroup" => Rc::new(member_of_group),
        "memberoffootprint" => Rc::new(member_of_footprint),
        "getfield" => Rc::new(get_field),
        "fromto" => Rc::new(from_to),
        _ => return None,
    };

    Some(f)
}

/// `existsOnLayer('x')`.
fn exists_on_layer(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.item(idx))
        .map(|item| {
            // Match the layer name (wildcards allowed) against the item's set.
            if let Some(mask) = layer_mask_for_name(&arg) {
                (item.layer_set & mask).count() > 0
            } else {
                false
            }
        })
        .unwrap_or(false);

    if arg.is_empty() {
        ctx.report_error("Missing layer name argument to existsOnLayer().");
    }

    push_bool(ctx, result);
}

/// Build an [`Lset`] of layers whose canonical name matches `name` (wildcards
/// honoured), mirroring the C++ `m_LayerExpressionCache` population.
fn layer_mask_for_name(name: &str) -> Option<Lset> {
    let mut mask = Lset::new();
    let mut any = false;

    for layer in PcbLayerId::ALL {
        let lname = Lset::name(layer);

        if wild_compare_string(name, &lname, false) {
            mask.set(layer);
            any = true;
        }
    }

    if any {
        Some(mask)
    } else {
        None
    }
}

/// `isPlated()`.
fn is_plated(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let idx = receiver_index(vref);
    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.item(idx))
        .map(|item| {
            matches!(item.effective_type(), Some(KicadT::Via))
                || matches!(item.pad_kind, Some(crate::item::PadKind::Pth))
        })
        .unwrap_or(false);
    push_bool(ctx, result);
}

enum ViaPred {
    Micro,
    Blind,
    Buried,
    BlindBuried,
}

fn via_predicate(ctx: &mut Context, vref: Option<&dyn VarRef>, pred: ViaPred) {
    use crate::item::ViaKind;
    let idx = receiver_index(vref);
    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.item(idx))
        .map(|item| {
            if item.effective_type() != Some(KicadT::Via) {
                return false;
            }
            matches!(
                (item.via_kind, pred),
                (Some(ViaKind::Micro), ViaPred::Micro)
                    | (Some(ViaKind::Blind), ViaPred::Blind)
                    | (Some(ViaKind::Buried), ViaPred::Buried)
                    | (Some(ViaKind::Blind | ViaKind::Buried), ViaPred::BlindBuried)
            )
        })
        .unwrap_or(false);
    push_bool(ctx, result);
}

/// `hasNetclass('x')` — wildcard match against any constituent netclass name.
fn has_netclass(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error("Missing netclass name argument to hasNetclass()");
        push_bool(ctx, false);
        return;
    }

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.item(idx))
        .map(|item| {
            item.is_connected
                && item.netclass_names.iter().any(|nc| wild_compare_string(&arg, nc, false))
        })
        .unwrap_or(false);
    push_bool(ctx, result);
}

/// `hasExactNetclass('x')` — exact effective netclass-name match.
fn has_exact_netclass(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error("Missing netclass name argument to hasExactNetclass()");
        push_bool(ctx, false);
        return;
    }

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.item(idx))
        .map(|item| item.is_connected && item.netclass_names.join(",") == arg)
        .unwrap_or(false);
    push_bool(ctx, result);
}

/// `hasComponentClass('x')`.
fn has_component_class(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error("Missing component class name argument to hasComponentClass()");
        push_bool(ctx, false);
        return;
    }

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.item(idx))
        .map(|item| {
            item.component_class_names.iter().any(|cc| wild_compare_string(&arg, cc, false))
        })
        .unwrap_or(false);
    push_bool(ctx, result);
}

/// `inDiffPair('x')` — uses [`crate::engine::match_dp_suffix`] semantics. We
/// don't have a board to confirm the complement net exists, so (like the C++
/// fallback) we accept a base-name match.
fn in_diff_pair(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error("Missing diff-pair name argument to inDiffPair().");
        push_bool(ctx, false);
        return;
    }

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.item(idx))
        .and_then(|item| item.net_name.as_deref())
        .map(|net| {
            let m = crate::engine::match_dp_suffix(net);
            if m.polarity != 0 {
                if wild_compare_string(&arg, &m.base_name, false) {
                    return true;
                }
                if m.base_name.ends_with('_') {
                    let stripped = &m.base_name[..m.base_name.len() - 1];
                    if wild_compare_string(&arg, stripped, false) {
                        return true;
                    }
                }
            }
            false
        })
        .unwrap_or(false);
    push_bool(ctx, result);
}

/// `isCoupledDiffPair()` — A and B are the complement nets of a diff pair.
fn is_coupled_diff_pair(ctx: &mut Context, _vref: Option<&dyn VarRef>) {
    let result = get_pcb_ctx(ctx)
        .map(|c| {
            let Some(a) = c.item(0).and_then(|i| i.net_name.as_deref()) else {
                return false;
            };
            let m = crate::engine::match_dp_suffix(a);
            if m.polarity == 0 {
                return false;
            }
            // In a constraint context the engine may supply only A; accept if
            // B's net matches the computed complement, else (DP constraints)
            // accept any A that has a DP suffix.
            if let Some(b) = c.item(1).and_then(|i| i.net_name.as_deref()) {
                return b == m.complement_net;
            }
            matches!(
                c.constraint,
                DrcConstraintType::DiffPairGap
                    | DrcConstraintType::Length
                    | DrcConstraintType::NetChainLength
                    | DrcConstraintType::Skew
            )
        })
        .unwrap_or(false);
    push_bool(ctx, result);
}

/// `inNetChain('x')`.
fn in_net_chain(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error("Missing argument to 'inNetChain()'");
        push_bool(ctx, false);
        return;
    }

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.item(idx))
        .and_then(|item| item.net_chain.as_deref())
        .map(|chain| !chain.is_empty() && wild_compare_string(&arg, chain, false))
        .unwrap_or(false);
    push_bool(ctx, result);
}

/// `hasNetChain()`.
fn has_net_chain(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let idx = receiver_index(vref);
    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.item(idx))
        .and_then(|item| item.net_chain.as_deref())
        .map(|chain| !chain.is_empty())
        .unwrap_or(false);
    push_bool(ctx, result);
}

/// `inNetChainClass('x')`. Without net-settings data we can only confirm the
/// item is in a chain; class resolution returns false (documented stub).
fn in_net_chain_class(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let _idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error("Missing argument to 'inNetChainClass()'");
    }

    // No NET_SETTINGS in the Rust port → no chain→class mapping. A chain with
    // no class assignment matches nothing (mirrors the C++ early-out).
    push_bool(ctx, false);
}

/// `intersectsArea('x')` / `insideArea('x')`.
fn intersects_area(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error("Missing rule-area argument (A, B, or rule-area name) to intersectsArea().");
        push_bool(ctx, false);
        return;
    }

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.geometry.clone().map(|g| g.intersects_area(c.item(idx), &arg)))
        .unwrap_or(false);
    push_bool(ctx, result);
}

fn enclosed_by_area(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error("Missing rule-area argument (A, B, or rule-area name) to enclosedByArea().");
        push_bool(ctx, false);
        return;
    }

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.geometry.clone().map(|g| g.enclosed_by_area(c.item(idx), &arg)))
        .unwrap_or(false);
    push_bool(ctx, result);
}

fn intersects_courtyard(ctx: &mut Context, vref: Option<&dyn VarRef>, side: Option<bool>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error(
            "Missing footprint argument (A, B, or reference designator) to intersectsCourtyard().",
        );
        push_bool(ctx, false);
        return;
    }

    let result = get_pcb_ctx(ctx)
        .and_then(|c| {
            c.geometry.clone().map(|g| g.intersects_courtyard(c.item(idx), &arg, side))
        })
        .unwrap_or(false);
    push_bool(ctx, result);
}

fn member_of_group(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error("Missing group name argument to memberOfGroup().");
        push_bool(ctx, false);
        return;
    }

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.geometry.clone().map(|g| g.member_of_group(c.item(idx), &arg)))
        .unwrap_or(false);
    push_bool(ctx, result);
}

/// `memberOfFootprintFunc`.
fn member_of_footprint(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    if arg.is_empty() {
        ctx.report_error(
            "Missing footprint argument (reference designator) to memberOfFootprint().",
        );
        push_bool(ctx, false);
        return;
    }

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.geometry.clone().map(|g| g.member_of_footprint(c.item(idx), &arg)))
        .unwrap_or(false);
    push_bool(ctx, result);
}

fn get_field(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    let arg = pop_string(ctx);
    let idx = receiver_index(vref);

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.geometry.clone().map(|g| g.get_field(c.item(idx), &arg)))
        .unwrap_or_default();
    ctx.push(Value::string(result));
}

fn from_to(ctx: &mut Context, vref: Option<&dyn VarRef>) {
    // Arg order: the first arg is on top (compiler emits reversed).
    let from = pop_string(ctx);
    let to = pop_string(ctx);
    let idx = receiver_index(vref);

    let result = get_pcb_ctx(ctx)
        .and_then(|c| c.geometry.clone().map(|g| g.from_to(c.item(idx), &from, &to)))
        .unwrap_or(false);
    push_bool(ctx, result);
}
