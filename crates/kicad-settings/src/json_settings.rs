//! Port of `common/settings/json_settings.cpp` / `include/settings/json_settings.h`
//! and the pimpl `include/settings/json_settings_internals.h`.
//!
//! The C++ design binds raw pointers to member fields into `PARAM_BASE` objects owned
//! by the `JSON_SETTINGS` base class.  In Rust the same binding is expressed through
//! shared [`crate::parameters::Setting`] handles (`Rc<RefCell<T>>`), so a parameter and
//! the owning settings struct both hold a handle onto the same storage.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::parameters::{Param, ParamBase, Setting, SettingsValue};

/// Mirror of the C++ `SETTINGS_LOC` enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsLoc {
    User,
    Project,
    Colors,
    Toolbars,
    /// Not stored in a file, but inside another `JSON_SETTINGS`.
    Nested,
    /// No directory prepended, full path in filename (used for `PROJECT_FILE`).
    None,
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("JSON parse error: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("invalid JSON pointer operation at '{0}'")]
    Pointer(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// `JSON_SETTINGS_INTERNALS::PointerFromString`: replace '.' with '/', prepend "/",
/// then interpret the result as an RFC 6901 JSON pointer (so `~1`/`~0` unescaping
/// applies, exactly as nlohmann does).
///
/// NOTE(kicad parity): because *every* dot is replaced, keys containing literal dots
/// can never be addressed; this matches the C++ behavior.
pub fn pointer_from_string(path: &str) -> Vec<String> {
    let replaced = path.replace('.', "/");

    replaced
        .split('/')
        .map(|tok| tok.replace("~1", "/").replace("~0", "~"))
        .collect()
}

/// Numeric array index per nlohmann `json_pointer::array_index`: digits only, no
/// leading zeros (except "0" itself).
fn array_index(token: &str) -> Option<usize> {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    if token.len() > 1 && token.starts_with('0') {
        return None;
    }

    token.parse().ok()
}

/// Read-only pointer lookup, mirroring `nlohmann::json::contains( ptr )` / `at( ptr )`.
fn value_at<'a>(mut value: &'a Value, tokens: &[String]) -> Option<&'a Value> {
    for token in tokens {
        match value {
            Value::Object(map) => value = map.get(token)?,
            Value::Array(arr) => {
                let idx = array_index(token)?;
                value = arr.get(idx)?;
            }
            _ => return None,
        }
    }

    Some(value)
}

/// Mutable pointer lookup without creation (`at( ptr )` non-const).
fn value_at_mut<'a>(mut value: &'a mut Value, tokens: &[String]) -> Option<&'a mut Value> {
    for token in tokens {
        match value {
            Value::Object(map) => value = map.get_mut(token)?,
            Value::Array(arr) => {
                let idx = array_index(token)?;
                value = arr.get_mut(idx)?;
            }
            _ => return None,
        }
    }

    Some(value)
}

/// Creating pointer lookup, mirroring nlohmann `operator[]( json_pointer )`:
/// - null values become arrays for numeric / "-" tokens, objects otherwise;
/// - missing object keys are inserted as null;
/// - "-" appends to arrays; an index beyond the end fills the array with nulls.
fn value_at_mut_create<'a>(
    mut value: &'a mut Value,
    tokens: &[String],
) -> Result<&'a mut Value, SettingsError> {
    for token in tokens {
        if value.is_null() {
            if token == "-" || array_index(token).is_some() {
                *value = Value::Array(Vec::new());
            } else {
                *value = Value::Object(Map::new());
            }
        }

        match value {
            Value::Object(map) => {
                value = map.entry(token.clone()).or_insert(Value::Null);
            }
            Value::Array(arr) => {
                let idx = if token == "-" {
                    arr.push(Value::Null);
                    arr.len() - 1
                } else {
                    array_index(token).ok_or_else(|| SettingsError::Pointer(token.clone()))?
                };

                while arr.len() <= idx {
                    arr.push(Value::Null);
                }

                value = &mut arr[idx];
            }
            _ => return Err(SettingsError::Pointer(token.clone())),
        }
    }

    Ok(value)
}

/// Recursive object merge mirroring `nlohmann::json::update( first, last, true )`
/// (merge_objects = true): object values merge recursively, everything else is
/// replaced.  A non-object target is replaced by an empty object first.
pub fn json_merge(target: &mut Value, source: &Value) {
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }

    let Value::Object(src) = source else {
        // C++ update() throws type_error if the source is not an object; callers in
        // this crate always pass objects, so treat it as a no-op.
        return;
    };

    let Value::Object(dst) = target else {
        unreachable!()
    };

    for (key, sval) in src {
        match (dst.get_mut(key), sval) {
            (Some(dval @ Value::Object(_)), Value::Object(_)) => json_merge(dval, sval),
            (Some(dval), _) => *dval = sval.clone(),
            (None, _) => {
                dst.insert(key.clone(), sval.clone());
            }
        }
    }
}

/// Top-level (non-recursive) merge mirroring `nlohmann::json::update( j )`.
/// Returns false (C++ would throw) if either side is not an object.
pub fn json_update_top_level(target: &mut Value, source: &Value) -> bool {
    if target.is_null() {
        *target = Value::Object(Map::new());
    }

    let (Value::Object(dst), Value::Object(src)) = (target, source) else {
        return false;
    };

    for (key, sval) in src {
        dst.insert(key.clone(), sval.clone());
    }

    true
}

/// Strip `//` and `/* */` comments outside of strings, mirroring nlohmann's
/// `ignore_comments = true` parse flag used by `JSON_SETTINGS::LoadFromFile`.
fn strip_json_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;

    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                // Copy the whole string literal verbatim.
                out.push(bytes[i]);
                i += 1;

                while i < bytes.len() {
                    out.push(bytes[i]);

                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        out.push(bytes[i + 1]);
                        i += 2;
                        continue;
                    }

                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }

                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i += 2;

                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }

                i = (i + 2).min(bytes.len());
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }

    // The scanner only ever copies whole bytes of valid UTF-8.
    String::from_utf8(out).unwrap_or_default()
}

/// Serialize with sorted keys and 2-space indentation, approximating nlohmann's
/// `std::setw( 2 ) << json` output (nlohmann objects are alphabetically sorted).
pub fn dump_pretty_sorted(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let ordered: BTreeMap<&String, &Value> = map.iter().collect();
                let mut out = Map::new();

                for (k, v) in ordered {
                    out.insert(k.clone(), sorted(v));
                }

                Value::Object(out)
            }
            Value::Array(arr) => Value::Array(arr.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }

    let mut text = serde_json::to_string_pretty(&sorted(value)).unwrap_or_default();
    text.push('\n'); // C++ writes a trailing std::endl
    text
}

/// Port of `JSON_SETTINGS_INTERNALS` (an nlohmann::json subclass holding the document
/// plus `m_original`, the document exactly as loaded from disk).
#[derive(Default)]
pub struct JsonSettingsInternals {
    doc: Value,
    pub(crate) original: Value,
}

impl JsonSettingsInternals {
    /// `m_internals->clear()`: keeps the JSON type but erases contents.  The document
    /// is always an object by the time KiCad calls this (the constructor stores
    /// `meta.filename`), so clearing yields `{}`.
    pub fn clear(&mut self) {
        match &mut self.doc {
            Value::Object(map) => map.clear(),
            Value::Array(arr) => arr.clear(),
            other => *other = Value::Null,
        }
    }

    pub fn doc(&self) -> &Value {
        &self.doc
    }

    pub fn doc_mut(&mut self) -> &mut Value {
        &mut self.doc
    }

    pub fn set_doc(&mut self, doc: Value) {
        self.doc = doc;
    }

    pub fn contains_pointer(&self, tokens: &[String]) -> bool {
        value_at(&self.doc, tokens).is_some()
    }

    pub fn contains_path(&self, path: &str) -> bool {
        self.contains_pointer(&pointer_from_string(path))
    }

    pub fn get_path(&self, path: &str) -> Option<&Value> {
        value_at(&self.doc, &pointer_from_string(path))
    }

    /// `At()` — mutable access without creation.
    pub fn at_path_mut(&mut self, path: &str) -> Option<&mut Value> {
        value_at_mut(&mut self.doc, &pointer_from_string(path))
    }

    /// `SetFromString()` / `operator[]` — creates intermediate objects.
    pub fn set_path(&mut self, path: &str, value: Value) -> Result<(), SettingsError> {
        let slot = value_at_mut_create(&mut self.doc, &pointer_from_string(path))?;
        *slot = value;
        Ok(())
    }
}

/// Migration function: receives the JSON document internals, returns success.
pub type Migrator = Box<dyn Fn(&mut JsonSettingsInternals) -> bool>;

/// Result of loading a settings document; mirrors the C++ `LoadFromFile` boolean
/// (`success`) plus the migration flag that C++ tracks locally.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadResult {
    /// False when `meta.version` could not be read (C++ returns false but still loads
    /// whatever it can).
    pub success: bool,
    /// True when a schema migration ran.
    pub migrated: bool,
}

/// Port of the C++ `JSON_SETTINGS` base class.  Concrete settings types own one of
/// these by composition instead of inheritance.
pub struct JsonSettings {
    filename: String,
    file_ext: String,
    location: SettingsLoc,
    schema_version: i32,
    params: Vec<Box<dyn ParamBase>>,
    migrators: BTreeMap<i32, (i32, Migrator)>,
    pub(crate) internals: JsonSettingsInternals,
    modified: bool,
    reset_params_if_missing: bool,
    is_future_format: bool,
}

impl JsonSettings {
    pub fn new(filename: &str, location: SettingsLoc, schema_version: i32) -> Self {
        let mut settings = JsonSettings {
            filename: filename.to_owned(),
            file_ext: "json".to_owned(),
            location,
            schema_version,
            params: Vec::new(),
            migrators: BTreeMap::new(),
            internals: JsonSettingsInternals::default(),
            modified: false,
            reset_params_if_missing: true,
            is_future_format: false,
        };

        let full = settings.full_filename();
        let _ = settings.internals.set_path("meta.filename", Value::String(full));

        // m_params.emplace_back( new PARAM<int>( "meta.version", &m_schemaVersion,
        //                                        m_schemaVersion, true ) );
        let version_param =
            Param::new("meta.version", Setting::new(schema_version), schema_version).read_only();
        settings.add_param(Box::new(version_param));

        settings
    }

    pub fn set_file_ext(&mut self, ext: &str) {
        self.file_ext = ext.to_owned();
    }

    pub fn filename(&self) -> &str {
        &self.filename
    }

    pub fn set_filename(&mut self, filename: &str) {
        self.filename = filename.to_owned();
    }

    pub fn location(&self) -> SettingsLoc {
        self.location
    }

    /// `GetFullFilename()`.
    pub fn full_filename(&self) -> String {
        if self.filename.rsplit('.').next() == Some(self.file_ext.as_str()) {
            self.filename.clone()
        } else {
            format!("{}.{}", self.filename, self.file_ext)
        }
    }

    pub fn schema_version(&self) -> i32 {
        self.schema_version
    }

    pub fn is_future_format(&self) -> bool {
        self.is_future_format
    }

    pub fn is_modified(&self) -> bool {
        self.modified
    }

    pub fn set_modified(&mut self, modified: bool) {
        self.modified = modified;
    }

    pub fn set_reset_params_if_missing(&mut self, reset: bool) {
        self.reset_params_if_missing = reset;
    }

    pub fn add_param(&mut self, param: Box<dyn ParamBase>) {
        self.params.push(param);
    }

    /// Remove every registered parameter, disabling `Load`/`Store`.  Mirrors the
    /// `m_params.clear()` done for the built-in classic color theme
    /// (`COLOR_SETTINGS::CreateBuiltinColorSettings`).
    pub fn clear_params(&mut self) {
        self.params.clear();
    }

    pub fn internals(&self) -> &JsonSettingsInternals {
        &self.internals
    }

    pub fn internals_mut(&mut self) -> &mut JsonSettingsInternals {
        &mut self.internals
    }

    /// `Contains()`.
    pub fn contains(&self, path: &str) -> bool {
        self.internals.contains_path(path)
    }

    /// `GetJson()` — returns a copy, mirroring the C++ optional-by-value API.
    pub fn get_json(&self, path: &str) -> Option<Value> {
        self.internals.get_path(path).cloned()
    }

    /// `Get<T>()` — empty optional if missing or mismatching type.
    pub fn get<T: SettingsValue>(&self, path: &str) -> Option<T> {
        self.internals.get_path(path).and_then(T::from_json)
    }

    /// `Set<T>()`.
    pub fn set<T: SettingsValue>(&mut self, path: &str, value: T) -> Result<(), SettingsError> {
        self.internals.set_path(path, value.to_json())
    }

    /// `JSON_SETTINGS::Load()`: update parameters from the current JSON document.
    pub fn load(&mut self) {
        let reset = self.reset_params_if_missing;
        let params = std::mem::take(&mut self.params);

        for param in &params {
            param.load(self, reset);
        }

        self.params = params;
    }

    /// `JSON_SETTINGS::Store()`: store parameters into the JSON document; returns true
    /// if any part of the document changed since the last save.
    pub fn store(&mut self) -> bool {
        let params = std::mem::take(&mut self.params);

        for param in &params {
            self.modified |= !param.matches_file(self);
            param.store(self);
        }

        self.params = params;
        self.modified
    }

    /// `ResetToDefaults()`.
    pub fn reset_to_defaults(&mut self) {
        for param in &self.params {
            param.set_default();
        }
    }

    /// `registerMigration()`.
    pub fn register_migration(
        &mut self,
        old_schema_version: i32,
        new_schema_version: i32,
        migrator: Migrator,
    ) {
        debug_assert!(new_schema_version > old_schema_version);
        debug_assert!(new_schema_version <= self.schema_version);
        self.migrators
            .insert(old_schema_version, (new_schema_version, migrator));
    }

    /// `Migrate()`: run registered migrators one after the other until the document is
    /// up-to-date.  Returns false when a migrator is missing or fails.
    pub fn migrate(&mut self) -> bool {
        let Some(mut filever) = self.get::<i32>("meta.version") else {
            // C++ Get<int> would throw here; Migrate is only called when the version
            // was successfully read.
            return false;
        };

        let migrators = std::mem::take(&mut self.migrators);
        let mut ok = true;

        while filever < self.schema_version {
            let Some((newver, migrator)) = migrators.get(&filever) else {
                ok = false;
                break;
            };

            if migrator(&mut self.internals) {
                filever = *newver;
                let _ = self
                    .internals
                    .set_path("meta.version", Value::from(filever));
            } else {
                ok = false;
                break;
            }
        }

        self.migrators = migrators;
        ok
    }

    /// String-based equivalent of `LoadFromFile()` (no legacy wxConfig migration: a
    /// parse failure is returned as an error instead of attempting `MigrateFromLegacy`).
    pub fn load_from_string(&mut self, text: &str) -> Result<LoadResult, SettingsError> {
        // First, load all params to default values
        self.internals.clear();
        self.load();

        let mut success = true;
        let mut migrated = false;

        let parsed: Value = serde_json::from_str(&strip_json_comments(text))?;
        self.internals.doc = parsed.clone();
        // Save whatever we loaded, before doing any migration etc
        self.internals.original = parsed;

        // If parse succeeds, check if schema migration is required
        let filever = match self.get::<i32>("meta.version") {
            Some(v) => v,
            None => {
                success = false;
                -1
            }
        };

        if filever >= 0 && filever < self.schema_version {
            // NOTE(kicad parity): a failed migration is only logged in C++; it does
            // not turn off `success`.
            if self.migrate() {
                migrated = true;
            }
        } else if filever > self.schema_version {
            self.is_future_format = true;
        }

        // Now that we have new data in the JSON structure, load the params again
        self.load();

        self.modified = false;

        Ok(LoadResult { success, migrated })
    }

    /// `LoadFromFile()` minus directory resolution and legacy-file handling.
    pub fn load_from_file(&mut self, path: &Path) -> Result<LoadResult, SettingsError> {
        let text = std::fs::read_to_string(path)?;
        self.load_from_string(&text)
    }

    /// String-based equivalent of `SaveToFile()`: stores parameters, then merges the
    /// stored document over the original file contents so unknown fields round-trip.
    /// Returns `None` when nothing was modified and `force` is false.
    pub fn save_to_string(&mut self, force: bool) -> Option<String> {
        let modified = self.store();

        if !modified && !force {
            return None;
        }

        let mut to_save = self.internals.original.clone();

        for param in &self.params {
            if param.clear_unknown_keys() {
                if let Ok(slot) = value_at_mut_create(
                    &mut to_save,
                    &pointer_from_string(param.json_path()),
                ) {
                    *slot = Value::Object(Map::new());
                }
            }
        }

        json_merge(&mut to_save, &self.internals.doc);

        self.modified = false;

        Some(dump_pretty_sorted(&to_save))
    }

    /// `FormatAsString()`: Store() then dump the internal document (NOT merged with the
    /// original file contents — this mirrors the C++ function).
    pub fn format_as_string(&mut self) -> String {
        self.store();
        dump_pretty_sorted(&self.internals.doc)
    }

    pub fn save_to_file(&mut self, path: &Path, force: bool) -> Result<bool, SettingsError> {
        match self.save_to_string(force) {
            Some(text) => {
                std::fs::write(path, text)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pointer_from_string_basic() {
        assert_eq!(
            pointer_from_string("board.design_settings.rules"),
            vec![
                "board".to_owned(),
                "design_settings".to_owned(),
                "rules".to_owned()
            ]
        );
        assert_eq!(pointer_from_string("meta"), vec!["meta".to_owned()]);
    }

    #[test]
    fn pointer_lookup_arrays() {
        let doc = json!({ "a": { "b": [10, 20, 30] } });
        assert_eq!(
            value_at(&doc, &pointer_from_string("a.b.1")),
            Some(&json!(20))
        );
        // Leading zeros are not valid array indices (nlohmann parity).
        assert_eq!(value_at(&doc, &pointer_from_string("a.b.01")), None);
        assert_eq!(value_at(&doc, &pointer_from_string("a.b.3")), None);
    }

    #[test]
    fn set_creates_intermediates() {
        let mut internals = JsonSettingsInternals::default();
        internals.set_path("a.b.c", json!(42)).unwrap();
        assert_eq!(internals.doc, json!({ "a": { "b": { "c": 42 } } }));
    }

    #[test]
    fn merge_objects_recursive() {
        let mut target = json!({ "a": { "x": 1, "y": 2 }, "keep": true });
        let source = json!({ "a": { "y": 3 }, "new": [1, 2] });
        json_merge(&mut target, &source);
        assert_eq!(
            target,
            json!({ "a": { "x": 1, "y": 3 }, "keep": true, "new": [1, 2] })
        );
    }

    #[test]
    fn comments_are_ignored() {
        let text = "{ // comment\n \"a\": 1, /* multi\nline */ \"b\": \"slash // not comment\" }";
        let value: Value = serde_json::from_str(&strip_json_comments(text)).unwrap();
        assert_eq!(value, json!({ "a": 1, "b": "slash // not comment" }));
    }
}
