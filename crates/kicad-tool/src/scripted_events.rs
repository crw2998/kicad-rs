//! First-class synthesized event source for headless driving / gesture replay.
//!
//! Ports the low-level input conditioning of `TOOL_DISPATCHER`
//! (`common/tool/tool_dispatcher.cpp`) — the click-vs-drag threshold state
//! machine (`handleMouseButton` + the motion path) — but data-driven rather
//! than wall-clock: `DragTimeThreshold` (300 ms) and `DragDistanceThreshold`
//! (8 px) are carried as [`DragThresholds`].  Screen and world coordinates are
//! treated 1:1 (the harness supplies world coordinates directly).
//!
//! A JSON script `[{"move":[x,y]},{"click":"left"},{"key":"v"},{"drag":{...}}]`
//! is parsed into [`ScriptedInput`]s and fed through [`ScriptedEventSource`] to
//! produce the same `TOOL_EVENT` stream a real drag/click would.

use crate::any::AnyValue;
use crate::tool_action::ToolActionScope;
use crate::tool_event::{
    ToolEvent, BUT_AUX1, BUT_AUX2, BUT_LEFT, BUT_MIDDLE, BUT_RIGHT, MD_ALT, MD_ALTGR, MD_CTRL,
    MD_META, MD_SHIFT, MD_SUPER, TA_ACTION, TA_ACTIVATE, TA_CANCEL_TOOL, TA_KEY_PRESSED,
    TA_MOUSE_CLICK, TA_MOUSE_DBLCLICK, TA_MOUSE_DOWN, TA_MOUSE_DRAG, TA_MOUSE_MOTION, TA_MOUSE_UP,
    TC_COMMAND, TC_KEYBOARD, TC_MOUSE,
};
use crate::vec2::Vec2;

/// `WXK_ESCAPE`.
pub const KEY_ESCAPE: i32 = 27;

/// The drag-detection thresholds (`TOOL_DISPATCHER::DragTimeThreshold` /
/// `DragDistanceThreshold`), as data.
#[derive(Copy, Clone, Debug)]
pub struct DragThresholds {
    /// `DragTimeThreshold` (ms).  Carried for fidelity; the wall-clock branch is
    /// macOS-only and not applied here (documented in COVERAGE.md).
    pub time_ms: i64,
    /// `DragDistanceThreshold` (screen pixels).
    pub distance_px: f64,
}

impl Default for DragThresholds {
    fn default() -> Self {
        DragThresholds { time_ms: 300, distance_px: 8.0 }
    }
}

/// A high-level scripted input.  Convenience variants (`Click`/`Drag`) expand
/// through the same state machine as the granular ones (`Down`/`Move`/`Up`).
#[derive(Clone, Debug)]
pub enum ScriptedInput {
    /// Move the pointer to `(x, y)` in world coordinates.
    Move { x: f64, y: f64 },
    /// Physical button press.
    Down { button: u32 },
    /// Physical button release.
    Up { button: u32 },
    /// A full click (`Down` then `Up` with no motion).
    Click { button: u32 },
    /// Double click.
    DblClick { button: u32 },
    /// A full drag (`Down`, `Move` to `(to_x, to_y)`, `Up`).
    Drag { button: u32, to_x: f64, to_y: f64 },
    /// A key press with modifier bits.
    Key { code: i32, mods: u32 },
    /// Escape / cancel.
    Cancel,
    /// A command/activation action by name.
    Action { name: String, activate: bool, param: AnyValue },
}

#[derive(Clone, Default)]
struct ButtonState {
    pressed: bool,
    dragging: bool,
    drag_origin: Vec2,
    down_position: Vec2,
    down_timestamp: i64,
}

/// Turns [`ScriptedInput`]s into `TOOL_EVENT`s, mirroring the dispatcher's
/// per-button click/drag conditioning.
pub struct ScriptedEventSource {
    thresholds: DragThresholds,
    last_pos: Vec2,
    buttons: [ButtonState; 5],
    timestamp: i64,
}

fn button_index(button: u32) -> usize {
    match button {
        BUT_LEFT => 0,
        BUT_RIGHT => 1,
        BUT_MIDDLE => 2,
        BUT_AUX1 => 3,
        BUT_AUX2 => 4,
        _ => 0,
    }
}

fn button_bit(index: usize) -> u32 {
    match index {
        0 => BUT_LEFT,
        1 => BUT_RIGHT,
        2 => BUT_MIDDLE,
        3 => BUT_AUX1,
        4 => BUT_AUX2,
        _ => BUT_LEFT,
    }
}

impl Default for ScriptedEventSource {
    fn default() -> Self {
        Self::new(DragThresholds::default())
    }
}

impl ScriptedEventSource {
    pub fn new(thresholds: DragThresholds) -> Self {
        ScriptedEventSource {
            thresholds,
            last_pos: Vec2::ZERO,
            buttons: Default::default(),
            timestamp: 0,
        }
    }

    /// Current pointer position.
    pub fn position(&self) -> Vec2 {
        self.last_pos
    }

    /// Feed a whole script and collect the resulting events.
    pub fn run(&mut self, inputs: &[ScriptedInput]) -> Vec<ToolEvent> {
        let mut out = Vec::new();
        for input in inputs {
            self.feed(input, &mut out);
        }
        out
    }

    /// Feed one input, appending any resulting events.
    pub fn feed(&mut self, input: &ScriptedInput, out: &mut Vec<ToolEvent>) {
        match *input {
            ScriptedInput::Move { x, y } => self.do_move(Vec2::new(x, y), out),
            ScriptedInput::Down { button } => self.do_down(button, out),
            ScriptedInput::Up { button } => self.do_up(button, out),
            ScriptedInput::DblClick { button } => {
                let mut evt = ToolEvent::with_param_int(
                    TC_MOUSE,
                    TA_MOUSE_DBLCLICK,
                    button as i32,
                    ToolActionScope::Global,
                );
                evt.set_mouse_position(self.last_pos);
                out.push(evt);
            }
            ScriptedInput::Click { button } => {
                self.do_down(button, out);
                self.do_up(button, out);
            }
            ScriptedInput::Drag { button, to_x, to_y } => {
                self.do_down(button, out);
                self.do_move(Vec2::new(to_x, to_y), out);
                self.do_up(button, out);
            }
            ScriptedInput::Key { code, mods } => self.do_key(code, mods, out),
            ScriptedInput::Cancel => self.do_key(KEY_ESCAPE, 0, out),
            ScriptedInput::Action { ref name, activate, ref param } => {
                let action = if activate { TA_ACTIVATE } else { TA_ACTION };
                let mut evt =
                    ToolEvent::with_command(TC_COMMAND, action, name, ToolActionScope::Global);
                if param.has_value() {
                    evt.set_parameter_any(param.clone());
                }
                evt.set_mouse_position(self.last_pos);
                out.push(evt);
            }
        }
    }

    fn do_move(&mut self, new_pos: Vec2, out: &mut Vec<ToolEvent>) {
        let motion = new_pos != self.last_pos;
        self.last_pos = new_pos;

        if !motion {
            return;
        }

        let last = self.last_pos;
        let dist = self.thresholds.distance_px;
        let mut button_emitted = false;

        for i in 0..5 {
            let st = &mut self.buttons[i];
            if !st.pressed {
                continue;
            }

            if !st.dragging {
                let offset = last - st.drag_origin;
                if offset.x.abs() > dist || offset.y.abs() > dist {
                    st.dragging = true;
                }
            }

            if st.dragging {
                let drag_origin = st.drag_origin;
                let mut evt = ToolEvent::with_param_int(
                    TC_MOUSE,
                    TA_MOUSE_DRAG,
                    button_bit(i) as i32,
                    ToolActionScope::Global,
                );
                evt.set_mouse_drag_origin(drag_origin);
                evt.set_mouse_delta(last - drag_origin);
                evt.set_mouse_position(last);
                out.push(evt);
                button_emitted = true;
            }
        }

        if !button_emitted {
            let mut evt = ToolEvent::with_param_int(
                TC_MOUSE,
                TA_MOUSE_MOTION,
                0,
                ToolActionScope::Global,
            );
            evt.set_mouse_position(last);
            out.push(evt);
        }
    }

    fn do_down(&mut self, button: u32, out: &mut Vec<ToolEvent>) {
        self.timestamp += 1;
        let i = button_index(button);
        let last = self.last_pos;
        let ts = self.timestamp;

        let st = &mut self.buttons[i];
        st.down_timestamp = ts;
        if !st.pressed {
            st.drag_origin = last;
        }
        st.down_position = last;
        st.pressed = true;

        let mut evt = ToolEvent::with_param_int(
            TC_MOUSE,
            TA_MOUSE_DOWN,
            button as i32,
            ToolActionScope::Global,
        );
        evt.set_mouse_position(last);
        out.push(evt);
    }

    fn do_up(&mut self, button: u32, out: &mut Vec<ToolEvent>) {
        let i = button_index(button);
        let last = self.last_pos;

        let st = &mut self.buttons[i];
        st.pressed = false;
        let dragging = st.dragging;
        let down_position = st.down_position;
        st.dragging = false;

        let evt = if dragging {
            // A drag release reports at the current position.
            let mut e = ToolEvent::with_param_int(
                TC_MOUSE,
                TA_MOUSE_UP,
                button as i32,
                ToolActionScope::Global,
            );
            e.set_mouse_position(last);
            e
        } else {
            // A click reports at the button-down position.
            let mut e = ToolEvent::with_param_int(
                TC_MOUSE,
                TA_MOUSE_CLICK,
                button as i32,
                ToolActionScope::Global,
            );
            e.set_mouse_position(down_position);
            e
        };
        out.push(evt);
    }

    fn do_key(&mut self, code: i32, mods: u32, out: &mut Vec<ToolEvent>) {
        if code == KEY_ESCAPE {
            // ESC is the special cancel key; the dispatcher gives it no position.
            let evt = ToolEvent::with_param_int(
                TC_COMMAND,
                TA_CANCEL_TOOL,
                KEY_ESCAPE,
                ToolActionScope::Global,
            );
            out.push(evt);
        } else {
            let mut evt = ToolEvent::with_param_int(
                TC_KEYBOARD,
                TA_KEY_PRESSED,
                code | mods as i32,
                ToolActionScope::Global,
            );
            evt.set_mouse_position(self.last_pos);
            evt.set_has_position(true);
            out.push(evt);
        }
    }
}

/// Errors from [`parse_script`].
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid script: {0}")]
    Schema(String),
}

fn parse_button(v: &serde_json::Value) -> Result<u32, ScriptError> {
    let s = v
        .as_str()
        .ok_or_else(|| ScriptError::Schema("button must be a string".into()))?;
    match s {
        "left" => Ok(BUT_LEFT),
        "right" => Ok(BUT_RIGHT),
        "middle" => Ok(BUT_MIDDLE),
        "aux1" => Ok(BUT_AUX1),
        "aux2" => Ok(BUT_AUX2),
        other => Err(ScriptError::Schema(format!("unknown button '{other}'"))),
    }
}

fn parse_xy(v: &serde_json::Value) -> Result<(f64, f64), ScriptError> {
    let arr = v
        .as_array()
        .ok_or_else(|| ScriptError::Schema("expected [x, y]".into()))?;
    if arr.len() != 2 {
        return Err(ScriptError::Schema("expected [x, y]".into()));
    }
    let x = arr[0]
        .as_f64()
        .ok_or_else(|| ScriptError::Schema("x must be a number".into()))?;
    let y = arr[1]
        .as_f64()
        .ok_or_else(|| ScriptError::Schema("y must be a number".into()))?;
    Ok((x, y))
}

fn parse_mods(v: Option<&serde_json::Value>) -> Result<u32, ScriptError> {
    let Some(v) = v else {
        return Ok(0);
    };
    let arr = v
        .as_array()
        .ok_or_else(|| ScriptError::Schema("mods must be an array".into()))?;
    let mut mods = 0;
    for m in arr {
        let s = m
            .as_str()
            .ok_or_else(|| ScriptError::Schema("mod must be a string".into()))?;
        mods |= match s {
            "shift" => MD_SHIFT,
            "ctrl" => MD_CTRL,
            "alt" => MD_ALT,
            "super" => MD_SUPER,
            "meta" => MD_META,
            "altgr" => MD_ALTGR,
            other => return Err(ScriptError::Schema(format!("unknown modifier '{other}'"))),
        };
    }
    Ok(mods)
}

fn parse_key_code(v: &serde_json::Value) -> Result<i32, ScriptError> {
    if let Some(n) = v.as_i64() {
        return Ok(n as i32);
    }
    if let Some(s) = v.as_str() {
        let mut chars = s.chars();
        if let (Some(c), None) = (chars.next(), chars.clone().next()) {
            return Ok(c as i32);
        }
        return Err(ScriptError::Schema(format!("key '{s}' must be one character")));
    }
    Err(ScriptError::Schema("key must be a string or number".into()))
}

fn json_to_any(v: &serde_json::Value) -> AnyValue {
    match v {
        serde_json::Value::String(s) => AnyValue::new(s.clone()),
        serde_json::Value::Bool(b) => AnyValue::new(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                AnyValue::new(i)
            } else if let Some(f) = n.as_f64() {
                AnyValue::new(f)
            } else {
                AnyValue::empty()
            }
        }
        _ => AnyValue::empty(),
    }
}

/// Parse a JSON gesture script into [`ScriptedInput`]s.
pub fn parse_script(json: &str) -> Result<Vec<ScriptedInput>, ScriptError> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    let arr = value
        .as_array()
        .ok_or_else(|| ScriptError::Schema("top level must be an array".into()))?;

    let mut out = Vec::with_capacity(arr.len());
    for elem in arr {
        let obj = elem
            .as_object()
            .ok_or_else(|| ScriptError::Schema("each step must be an object".into()))?;

        if let Some(m) = obj.get("move") {
            let (x, y) = parse_xy(m)?;
            out.push(ScriptedInput::Move { x, y });
        } else if let Some(b) = obj.get("down") {
            out.push(ScriptedInput::Down { button: parse_button(b)? });
        } else if let Some(b) = obj.get("up") {
            out.push(ScriptedInput::Up { button: parse_button(b)? });
        } else if let Some(b) = obj.get("click") {
            out.push(ScriptedInput::Click { button: parse_button(b)? });
        } else if let Some(b) = obj.get("dblclick") {
            out.push(ScriptedInput::DblClick { button: parse_button(b)? });
        } else if let Some(d) = obj.get("drag") {
            let d = d
                .as_object()
                .ok_or_else(|| ScriptError::Schema("drag must be an object".into()))?;
            let button = parse_button(
                d.get("button")
                    .ok_or_else(|| ScriptError::Schema("drag needs a button".into()))?,
            )?;
            let (to_x, to_y) = parse_xy(
                d.get("to")
                    .ok_or_else(|| ScriptError::Schema("drag needs a 'to'".into()))?,
            )?;
            out.push(ScriptedInput::Drag { button, to_x, to_y });
        } else if let Some(k) = obj.get("key") {
            let code = parse_key_code(k)?;
            let mods = parse_mods(obj.get("mods"))?;
            out.push(ScriptedInput::Key { code, mods });
        } else if obj.contains_key("cancel") {
            out.push(ScriptedInput::Cancel);
        } else if let Some(a) = obj.get("action") {
            let name = a
                .as_str()
                .ok_or_else(|| ScriptError::Schema("action must be a name string".into()))?
                .to_string();
            let activate = obj.get("activate").and_then(|v| v.as_bool()).unwrap_or(false);
            let param = obj.get("param").map(json_to_any).unwrap_or_else(AnyValue::empty);
            out.push(ScriptedInput::Action { name, activate, param });
        } else {
            return Err(ScriptError::Schema(format!("unknown step: {elem}")));
        }
    }

    Ok(out)
}
