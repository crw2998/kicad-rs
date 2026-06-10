//! Port of `include/settings/parameters.h` and `common/settings/parameters.cpp`.
//!
//! C++ params hold raw pointers into the owning settings object.  Here every bound
//! value lives in a shared [`Setting`] cell; the settings struct and the param each
//! hold a handle.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde_json::{Map, Value};

use crate::color4d::Color4d;
use crate::json_settings::JsonSettings;

/// Shared storage cell binding a settings field to its parameter
/// (the Rust equivalent of the C++ `ValueType*` member pointer).
pub struct Setting<T>(Rc<RefCell<T>>);

impl<T> Setting<T> {
    pub fn new(value: T) -> Self {
        Setting(Rc::new(RefCell::new(value)))
    }

    pub fn set(&self, value: T) {
        *self.0.borrow_mut() = value;
    }

    pub fn get(&self) -> T
    where
        T: Clone,
    {
        self.0.borrow().clone()
    }

    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&self.0.borrow())
    }

    pub fn update(&self, f: impl FnOnce(&mut T)) {
        f(&mut self.0.borrow_mut())
    }
}

impl<T> Clone for Setting<T> {
    fn clone(&self) -> Self {
        Setting(Rc::clone(&self.0))
    }
}

impl<T: Default> Default for Setting<T> {
    fn default() -> Self {
        Setting::new(T::default())
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Setting<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.borrow().fmt(f)
    }
}

/// JSON ⇄ typed value conversions mirroring `nlohmann::json::get<T>()` semantics
/// (`None` plays the role of a thrown `type_error`).
pub trait SettingsValue: Clone {
    fn from_json(value: &Value) -> Option<Self>;
    fn to_json(&self) -> Value;
}

/// nlohmann converts boolean / integer / unsigned / float JSON values to any
/// arithmetic target type via static_cast.
fn arithmetic_as_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

macro_rules! impl_settings_value_int {
    ($($ty:ty),*) => {$(
        impl SettingsValue for $ty {
            fn from_json(value: &Value) -> Option<Self> {
                match value {
                    Value::Bool(b) => Some(if *b { 1 } else { 0 }),
                    Value::Number(n) => {
                        if let Some(i) = n.as_i64() {
                            // NOTE(kicad parity): C++ static_cast wraps; Rust `as`
                            // also wraps for int→int conversions.
                            Some(i as $ty)
                        } else if let Some(u) = n.as_u64() {
                            Some(u as $ty)
                        } else {
                            // float → integer: static_cast truncates toward zero.
                            n.as_f64().map(|f| f as $ty)
                        }
                    }
                    _ => None,
                }
            }

            fn to_json(&self) -> Value {
                Value::from(*self)
            }
        }
    )*};
}

impl_settings_value_int!(i32, u32, i64, u64);

impl SettingsValue for f64 {
    fn from_json(value: &Value) -> Option<Self> {
        arithmetic_as_f64(value)
    }

    fn to_json(&self) -> Value {
        serde_json::Number::from_f64(*self)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    }
}

impl SettingsValue for bool {
    fn from_json(value: &Value) -> Option<Self> {
        value.as_bool()
    }

    fn to_json(&self) -> Value {
        Value::Bool(*self)
    }
}

impl SettingsValue for String {
    fn from_json(value: &Value) -> Option<Self> {
        value.as_str().map(str::to_owned)
    }

    fn to_json(&self) -> Value {
        Value::String(self.clone())
    }
}

impl SettingsValue for Value {
    fn from_json(value: &Value) -> Option<Self> {
        Some(value.clone())
    }

    fn to_json(&self) -> Value {
        self.clone()
    }
}

impl SettingsValue for Color4d {
    /// Mirrors `KIGFX::from_json`: requires a string; an unparseable string leaves the
    /// default-constructed (white) color in place.
    fn from_json(value: &Value) -> Option<Self> {
        value.as_str().map(Color4d::from_wx_string_or_default)
    }

    /// Mirrors `KIGFX::to_json` (CSS `rgb()` / `rgba()` form).
    fn to_json(&self) -> Value {
        Value::String(self.to_css_string())
    }
}

/// Port of `PARAM_BASE`.
pub trait ParamBase {
    fn json_path(&self) -> &str;
    fn clear_unknown_keys(&self) -> bool {
        false
    }
    fn load(&self, settings: &JsonSettings, reset_if_missing: bool);
    fn store(&self, settings: &mut JsonSettings);
    fn set_default(&self);
    fn matches_file(&self, settings: &JsonSettings) -> bool;
}

/// Port of `PARAM<ValueType>`.
pub struct Param<T> {
    path: String,
    read_only: bool,
    minmax: Option<(T, T)>,
    ptr: Setting<T>,
    default: T,
}

impl<T: SettingsValue> Param<T> {
    pub fn new(path: &str, ptr: Setting<T>, default: T) -> Self {
        Param {
            path: path.to_owned(),
            read_only: false,
            minmax: None,
            ptr,
            default,
        }
    }

    pub fn with_minmax(mut self, min: T, max: T) -> Self {
        self.minmax = Some((min, max));
        self
    }

    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }
}

impl<T: SettingsValue + PartialEq + PartialOrd> ParamBase for Param<T> {
    fn json_path(&self) -> &str {
        &self.path
    }

    fn load(&self, settings: &JsonSettings, reset_if_missing: bool) {
        if self.read_only {
            return;
        }

        if let Some(mut val) = settings.get::<T>(&self.path) {
            if let Some((min, max)) = &self.minmax {
                // C++: if( m_max < val || val < m_min ) val = m_default;
                if *max < val || val < *min {
                    val = self.default.clone();
                }
            }

            self.ptr.set(val);
        } else if reset_if_missing {
            self.ptr.set(self.default.clone());
        }
    }

    fn store(&self, settings: &mut JsonSettings) {
        let _ = settings.set(&self.path, self.ptr.get());
    }

    fn set_default(&self) {
        self.ptr.set(self.default.clone());
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        match settings.get::<T>(&self.path) {
            Some(val) => val == self.ptr.get(),
            None => false,
        }
    }
}

/// Port of `PARAM_PATH`: stores a path with directory separators normalized to
/// unix-style.  (The `fromFileFormat` direction is a no-op outside Windows.)
pub struct ParamPath {
    inner: Param<String>,
}

impl ParamPath {
    pub fn new(path: &str, ptr: Setting<String>, default: &str) -> Self {
        ParamPath {
            inner: Param::new(path, ptr, default.to_owned()),
        }
    }

    fn to_file_format(s: &str) -> String {
        s.replace('\\', "/")
    }
}

impl ParamBase for ParamPath {
    fn json_path(&self) -> &str {
        self.inner.json_path()
    }

    fn load(&self, settings: &JsonSettings, reset_if_missing: bool) {
        self.inner.load(settings, reset_if_missing);
        // fromFileFormat() is identity on non-Windows platforms.
    }

    fn store(&self, settings: &mut JsonSettings) {
        let _ = settings.set(
            self.inner.json_path(),
            Self::to_file_format(&self.inner.ptr.get()),
        );
    }

    fn set_default(&self) {
        self.inner.set_default();
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        match settings.get::<String>(self.inner.json_path()) {
            Some(val) => val == self.inner.ptr.get(),
            None => false,
        }
    }
}

/// Conversion trait for enums stored as integers (`PARAM_ENUM`).
pub trait EnumSetting: Copy {
    fn to_i32(self) -> i32;
    fn from_i32(value: i32) -> Option<Self>;
}

/// Port of `PARAM_ENUM<EnumType>`.
pub struct ParamEnum<E> {
    path: String,
    read_only: bool,
    ptr: Setting<E>,
    min: i32,
    max: i32,
    default: E,
}

impl<E: EnumSetting> ParamEnum<E> {
    pub fn new(path: &str, ptr: Setting<E>, default: E, min: E, max: E) -> Self {
        ParamEnum {
            path: path.to_owned(),
            read_only: false,
            ptr,
            min: min.to_i32(),
            max: max.to_i32(),
            default,
        }
    }
}

impl<E: EnumSetting + 'static> ParamBase for ParamEnum<E> {
    fn json_path(&self) -> &str {
        &self.path
    }

    fn load(&self, settings: &JsonSettings, reset_if_missing: bool) {
        if self.read_only {
            return;
        }

        if let Some(val) = settings.get::<i32>(&self.path) {
            if val >= self.min && val <= self.max {
                if let Some(e) = E::from_i32(val) {
                    self.ptr.set(e);
                }
            } else if reset_if_missing {
                self.ptr.set(self.default);
            }
        } else if reset_if_missing {
            self.ptr.set(self.default);
        }
    }

    fn store(&self, settings: &mut JsonSettings) {
        let _ = settings.set(&self.path, self.ptr.get().to_i32());
    }

    fn set_default(&self) {
        self.ptr.set(self.default);
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        match settings.get::<i32>(&self.path) {
            Some(val) => val == self.ptr.get().to_i32(),
            None => false,
        }
    }
}

/// Port of `PARAM_LAMBDA<ValueType>`: custom getter and setter functions.
pub struct ParamLambda<T> {
    path: String,
    read_only: bool,
    clear_unknown_keys: bool,
    getter: Box<dyn Fn() -> T>,
    setter: Box<dyn Fn(T)>,
    default: T,
}

impl<T: SettingsValue> ParamLambda<T> {
    pub fn new(
        path: &str,
        getter: Box<dyn Fn() -> T>,
        setter: Box<dyn Fn(T)>,
        default: T,
    ) -> Self {
        ParamLambda {
            path: path.to_owned(),
            read_only: false,
            clear_unknown_keys: false,
            getter,
            setter,
            default,
        }
    }

    pub fn set_clear_unknown_keys(mut self) -> Self {
        self.clear_unknown_keys = true;
        self
    }
}

impl<T: SettingsValue + PartialEq> ParamBase for ParamLambda<T> {
    fn json_path(&self) -> &str {
        &self.path
    }

    fn clear_unknown_keys(&self) -> bool {
        self.clear_unknown_keys
    }

    fn load(&self, settings: &JsonSettings, _reset_if_missing: bool) {
        if self.read_only {
            return;
        }

        // NOTE(kicad parity): PARAM_LAMBDA ignores aResetIfMissing — a missing value
        // always sets the default.
        match settings.get::<T>(&self.path) {
            Some(val) => (self.setter)(val),
            None => (self.setter)(self.default.clone()),
        }
    }

    fn store(&self, settings: &mut JsonSettings) {
        let _ = settings.set(&self.path, (self.getter)());
    }

    fn set_default(&self) {
        (self.setter)(self.default.clone());
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        match settings.get::<T>(&self.path) {
            Some(val) => val == (self.getter)(),
            None => false,
        }
    }
}

/// Value types usable with [`ParamScaled`].
pub trait ScaledValue: Copy + PartialOrd {
    fn to_f64(self) -> f64;
    /// Mirrors `KiROUND<double, ValueType>`: rounds to the nearest *integer* even for
    /// floating-point targets (a documented oddity of the C++ template).
    fn from_rounded(value: f64) -> Self;
}

impl ScaledValue for i32 {
    fn to_f64(self) -> f64 {
        f64::from(self)
    }

    fn from_rounded(value: f64) -> Self {
        value.round() as i32
    }
}

impl ScaledValue for f64 {
    fn to_f64(self) -> f64 {
        self
    }

    fn from_rounded(value: f64) -> Self {
        value.round()
    }
}

/// Port of `PARAM_SCALED<ValueType>`: scaling factor between the file value (always a
/// double) and the value used internally.
pub struct ParamScaled<T> {
    path: String,
    read_only: bool,
    ptr: Setting<T>,
    default: T,
    minmax: Option<(T, T)>,
    inv_scale: f64,
}

impl<T: ScaledValue> ParamScaled<T> {
    pub fn new(path: &str, ptr: Setting<T>, default: T, scale: f64) -> Self {
        ParamScaled {
            path: path.to_owned(),
            read_only: false,
            ptr,
            default,
            minmax: None,
            inv_scale: 1.0 / scale,
        }
    }

    pub fn with_minmax(mut self, min: T, max: T) -> Self {
        self.minmax = Some((min, max));
        self
    }
}

impl<T: ScaledValue + 'static> ParamBase for ParamScaled<T> {
    fn json_path(&self) -> &str {
        &self.path
    }

    fn load(&self, settings: &JsonSettings, reset_if_missing: bool) {
        if self.read_only {
            return;
        }

        let mut dval = self.default.to_f64() / self.inv_scale;

        if let Some(val) = settings.get::<f64>(&self.path) {
            dval = val;
        } else if !reset_if_missing {
            return;
        }

        let mut val = T::from_rounded(dval * self.inv_scale);

        if let Some((min, max)) = self.minmax {
            if val > max || val < min {
                val = self.default;
            }
        }

        self.ptr.set(val);
    }

    fn store(&self, settings: &mut JsonSettings) {
        let _ = settings.set(&self.path, self.ptr.get().to_f64() / self.inv_scale);
    }

    fn set_default(&self) {
        self.ptr.set(self.default);
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        match settings.get::<f64>(&self.path) {
            Some(val) => val == self.ptr.get().to_f64() / self.inv_scale,
            None => false,
        }
    }
}

/// Port of `PARAM_LIST<Type>`.
pub struct ParamList<T> {
    path: String,
    read_only: bool,
    ptr: Setting<Vec<T>>,
    default: Vec<T>,
    reset_if_empty: bool,
}

impl<T: SettingsValue> ParamList<T> {
    pub fn new(path: &str, ptr: Setting<Vec<T>>, default: Vec<T>) -> Self {
        ParamList {
            path: path.to_owned(),
            read_only: false,
            ptr,
            default,
            reset_if_empty: false,
        }
    }

    pub fn reset_if_empty(mut self) -> Self {
        self.reset_if_empty = true;
        self
    }

    fn load_impl(&self, settings: &JsonSettings, reset_if_missing: bool) {
        if self.read_only {
            return;
        }

        if let Some(js) = settings.get_json(&self.path) {
            let mut val = Vec::new();

            if let Value::Array(arr) = &js {
                for el in arr {
                    match T::from_json(el) {
                        Some(v) => val.push(v),
                        // C++ get<Type>() throws here, aborting the whole Load and
                        // leaving the previously-loaded value in place.
                        None => return,
                    }
                }
            }

            if val.is_empty() && self.reset_if_empty {
                self.ptr.set(self.default.clone());
            } else {
                self.ptr.set(val);
            }
        } else if reset_if_missing {
            self.ptr.set(self.default.clone());
        }
    }
}

impl<T: SettingsValue + PartialEq + 'static> ParamBase for ParamList<T> {
    fn json_path(&self) -> &str {
        &self.path
    }

    fn load(&self, settings: &JsonSettings, reset_if_missing: bool) {
        self.load_impl(settings, reset_if_missing);
    }

    fn store(&self, settings: &mut JsonSettings) {
        let js = Value::Array(self.ptr.with(|v| v.iter().map(T::to_json).collect()));
        let _ = settings.set(&self.path, js);
    }

    fn set_default(&self) {
        self.ptr.set(self.default.clone());
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        if let Some(Value::Array(arr)) = settings.get_json(&self.path) {
            // C++ skips elements whose typecast fails (unlike Load).
            let val: Vec<T> = arr.iter().filter_map(T::from_json).collect();
            return self.ptr.with(|v| *v == val);
        }

        false
    }
}

/// Port of `PARAM_PATH_LIST`: list of paths normalized to unix-style separators.
pub struct ParamPathList {
    inner: ParamList<String>,
}

impl ParamPathList {
    pub fn new(path: &str, ptr: Setting<Vec<String>>, default: Vec<String>) -> Self {
        ParamPathList {
            inner: ParamList::new(path, ptr, default),
        }
    }
}

impl ParamBase for ParamPathList {
    fn json_path(&self) -> &str {
        self.inner.json_path()
    }

    fn load(&self, settings: &JsonSettings, reset_if_missing: bool) {
        self.inner.load(settings, reset_if_missing);
        // fromFileFormat() is identity on non-Windows platforms.
    }

    fn store(&self, settings: &mut JsonSettings) {
        let js = Value::Array(self.inner.ptr.with(|v| {
            v.iter()
                .map(|s| Value::String(s.replace('\\', "/")))
                .collect()
        }));
        let _ = settings.set(self.inner.json_path(), js);
    }

    fn set_default(&self) {
        self.inner.set_default();
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        if let Some(Value::Array(arr)) = settings.get_json(self.inner.json_path()) {
            let mut val = Vec::new();

            for el in arr {
                match String::from_json(&el) {
                    Some(s) => val.push(s),
                    None => return false, // C++ throws out of MatchesFile → Store catches
                }
            }

            return self.inner.ptr.with(|v| *v == val);
        }

        false
    }
}

/// Port of `PARAM_SET<Type>` (C++ `std::set` is ordered, hence `BTreeSet`).
pub struct ParamSet<T: Ord> {
    path: String,
    read_only: bool,
    ptr: Setting<BTreeSet<T>>,
    default: BTreeSet<T>,
}

impl<T: SettingsValue + Ord> ParamSet<T> {
    pub fn new(path: &str, ptr: Setting<BTreeSet<T>>, default: BTreeSet<T>) -> Self {
        ParamSet {
            path: path.to_owned(),
            read_only: false,
            ptr,
            default,
        }
    }
}

impl<T: SettingsValue + Ord + 'static> ParamBase for ParamSet<T> {
    fn json_path(&self) -> &str {
        &self.path
    }

    fn load(&self, settings: &JsonSettings, reset_if_missing: bool) {
        if self.read_only {
            return;
        }

        if let Some(js) = settings.get_json(&self.path) {
            let mut val = BTreeSet::new();

            if let Value::Array(arr) = &js {
                for el in arr {
                    match T::from_json(el) {
                        Some(v) => {
                            val.insert(v);
                        }
                        None => return, // exception semantics: abort, keep old value
                    }
                }
            }

            self.ptr.set(val);
        } else if reset_if_missing {
            self.ptr.set(self.default.clone());
        }
    }

    fn store(&self, settings: &mut JsonSettings) {
        let js = Value::Array(self.ptr.with(|v| v.iter().map(T::to_json).collect()));
        let _ = settings.set(&self.path, js);
    }

    fn set_default(&self) {
        self.ptr.set(self.default.clone());
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        if let Some(Value::Array(arr)) = settings.get_json(&self.path) {
            let mut val = BTreeSet::new();

            for el in &arr {
                match T::from_json(el) {
                    Some(v) => {
                        val.insert(v);
                    }
                    None => return false,
                }
            }

            return self.ptr.with(|v| *v == val);
        }

        false
    }
}

/// Port of `PARAM_MAP<Value>` (`std::map<std::string, Value>` → `BTreeMap`).
/// The constructor enables clear-unknown-keys, exactly like the C++ class.
pub struct ParamMap<V> {
    path: String,
    read_only: bool,
    clear_unknown_keys: bool,
    ptr: Setting<BTreeMap<String, V>>,
    default: BTreeMap<String, V>,
}

impl<V: SettingsValue> ParamMap<V> {
    pub fn new(path: &str, ptr: Setting<BTreeMap<String, V>>, default: BTreeMap<String, V>) -> Self {
        ParamMap {
            path: path.to_owned(),
            read_only: false,
            clear_unknown_keys: true, // PARAM_MAP ctor calls SetClearUnknownKeys( true )
            ptr,
            default,
        }
    }
}

impl<V: SettingsValue + PartialEq + 'static> ParamBase for ParamMap<V> {
    fn json_path(&self) -> &str {
        &self.path
    }

    fn clear_unknown_keys(&self) -> bool {
        self.clear_unknown_keys
    }

    fn load(&self, settings: &JsonSettings, reset_if_missing: bool) {
        if self.read_only {
            return;
        }

        if let Some(js) = settings.get_json(&self.path) {
            if let Value::Object(obj) = &js {
                // NOTE(kicad parity): C++ clears the map first and fills it in place;
                // a mid-iteration type error leaves a partially-filled map behind.
                self.ptr.update(|map| map.clear());

                for (key, el) in obj {
                    match V::from_json(el) {
                        Some(v) => self.ptr.update(|map| {
                            map.insert(key.clone(), v);
                        }),
                        None => return,
                    }
                }
            }
        } else if reset_if_missing {
            self.ptr.set(self.default.clone());
        }
    }

    fn store(&self, settings: &mut JsonSettings) {
        let mut js = Map::new();

        self.ptr.with(|map| {
            for (k, v) in map {
                js.insert(k.clone(), v.to_json());
            }
        });

        let _ = settings.set(&self.path, Value::Object(js));
    }

    fn set_default(&self) {
        self.ptr.set(self.default.clone());
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        if let Some(Value::Object(obj)) = settings.get_json(&self.path) {
            if self.ptr.with(|m| m.len()) != obj.len() {
                return false;
            }

            let mut val = BTreeMap::new();

            for (key, el) in &obj {
                match V::from_json(el) {
                    Some(v) => {
                        val.insert(key.clone(), v);
                    }
                    None => return false,
                }
            }

            return self.ptr.with(|m| *m == val);
        }

        false
    }
}

/// Port of `PARAM_WXSTRING_MAP` (a `<wxString, wxString>` map helper).
/// `array_behavior` maps to `m_clearUnknownKeys`.
pub struct ParamStringMap {
    path: String,
    read_only: bool,
    clear_unknown_keys: bool,
    ptr: Setting<BTreeMap<String, String>>,
    default: BTreeMap<String, String>,
}

impl ParamStringMap {
    pub fn new(
        path: &str,
        ptr: Setting<BTreeMap<String, String>>,
        default: BTreeMap<String, String>,
        array_behavior: bool,
    ) -> Self {
        ParamStringMap {
            path: path.to_owned(),
            read_only: false,
            clear_unknown_keys: array_behavior,
            ptr,
            default,
        }
    }
}

impl ParamBase for ParamStringMap {
    fn json_path(&self) -> &str {
        &self.path
    }

    fn clear_unknown_keys(&self) -> bool {
        self.clear_unknown_keys
    }

    fn load(&self, settings: &JsonSettings, reset_if_missing: bool) {
        if self.read_only {
            return;
        }

        if let Some(js) = settings.get_json(&self.path) {
            if let Value::Object(obj) = &js {
                self.ptr.update(|map| map.clear());

                for (key, el) in obj {
                    match el.as_str() {
                        Some(v) => self.ptr.update(|map| {
                            map.insert(key.clone(), v.to_owned());
                        }),
                        None => return, // get<wxString> throws → abort mid-fill
                    }
                }
            }
        } else if reset_if_missing {
            self.ptr.set(self.default.clone());
        }
    }

    fn store(&self, settings: &mut JsonSettings) {
        let mut js = Map::new();

        self.ptr.with(|map| {
            for (k, v) in map {
                js.insert(k.clone(), Value::String(v.clone()));
            }
        });

        let _ = settings.set(&self.path, Value::Object(js));
    }

    fn set_default(&self) {
        self.ptr.set(self.default.clone());
    }

    fn matches_file(&self, settings: &JsonSettings) -> bool {
        if let Some(Value::Object(obj)) = settings.get_json(&self.path) {
            if self.ptr.with(|m| m.len()) != obj.len() {
                return false;
            }

            let mut val = BTreeMap::new();

            for (key, el) in &obj {
                match el.as_str() {
                    Some(v) => {
                        val.insert(key.clone(), v.to_owned());
                    }
                    None => return false,
                }
            }

            return self.ptr.with(|m| *m == val);
        }

        false
    }
}
