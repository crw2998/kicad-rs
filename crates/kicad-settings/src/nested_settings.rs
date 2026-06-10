//! Port of `common/settings/nested_settings.cpp`: a settings document stored inside a
//! parent `JSON_SETTINGS` document rather than its own file.
//!
//! Ownership differs from C++: the parent does not keep raw pointers to its nested
//! settings.  Concrete settings types own their nested children and call
//! [`NestedSettings::load_from_parent`] / [`NestedSettings::save_to_parent`] at the
//! points where C++ `JSON_SETTINGS::LoadFromFile` / `SaveToFile` would iterate
//! `m_nested_settings`.

use serde_json::Value;

use crate::json_settings::{json_update_top_level, JsonSettings, SettingsLoc};

pub struct NestedSettings {
    pub settings: JsonSettings,
    path: String,
}

impl NestedSettings {
    pub fn new(name: &str, schema_version: i32, path: &str) -> Self {
        NestedSettings {
            settings: JsonSettings::new(name, SettingsLoc::Nested, schema_version),
            path: path.to_owned(),
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// `NESTED_SETTINGS::LoadFromFile`: copy the subtree out of the parent document,
    /// migrate if needed, then load parameters.
    pub fn load_from_parent(&mut self, parent: &JsonSettings) -> bool {
        self.settings.internals.clear();
        let mut success = false;

        if let Some(subtree) = parent.internals.get_path(&self.path) {
            // m_internals->update( parent->m_internals->at( ptr ) ): top-level merge
            // into the cleared document; throws (→ success stays false) if the
            // subtree is not an object.
            let subtree = subtree.clone();
            success = json_update_top_level(self.settings.internals.doc_mut(), &subtree);
        }

        if success {
            let filever = match self.settings.get::<i32>("meta.version") {
                Some(v) => v,
                None => {
                    success = false;
                    -1
                }
            };

            if filever >= 0
                && filever < self.settings.schema_version()
                && !self.settings.migrate()
            {
                success = false;
            }
            // NOTE(kicad parity): a newer nested version only logs a warning.
        }

        self.settings.load();

        success
    }

    /// `NESTED_SETTINGS::SaveToFile`: store parameters and merge the document back
    /// into the parent at `path`.  Returns true if the parent was modified.
    pub fn save_to_parent(&mut self, parent: &mut JsonSettings, force: bool) -> bool {
        let mut modified = self.settings.store();

        let in_parent = parent.get_json(&self.path);

        match &in_parent {
            None => modified = true,
            Some(value) => {
                // !nlohmann::json::diff( internals, parent value ).empty()
                if value != self.settings.internals.doc() {
                    modified = true;
                }
            }
        }

        if modified || force {
            // ( *m_parent->m_internals )[m_path].update( *m_internals ): create the
            // path in the parent then top-level merge.
            let doc = self.settings.internals.doc().clone();

            if parent.internals.get_path(&self.path).is_none() {
                let _ = parent.internals.set_path(&self.path, Value::Null);
            }

            if let Some(slot) = parent.internals.at_path_mut(&self.path) {
                json_update_top_level(slot, &doc);
            }
        }

        modified
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameters::{Param, Setting};
    use serde_json::json;

    fn parent_with(doc: Value) -> JsonSettings {
        let mut parent = JsonSettings::new("parent", SettingsLoc::Project, 1);
        let text = doc.to_string();
        parent.load_from_string(&text).unwrap();
        parent
    }

    #[test]
    fn loads_subtree_from_parent() {
        let parent = parent_with(json!({
            "meta": { "version": 1 },
            "nested": { "meta": { "version": 2 }, "value": 42, "extra": "keep" }
        }));

        let mut nested = NestedSettings::new("nested", 2, "nested");
        let value = Setting::new(0);
        nested
            .settings
            .add_param(Box::new(Param::new("value", value.clone(), -1)));

        assert!(nested.load_from_parent(&parent));
        assert_eq!(value.get(), 42);
    }

    #[test]
    fn missing_version_fails_but_still_loads() {
        let parent = parent_with(json!({
            "meta": { "version": 1 },
            "nested": { "value": 7 }
        }));

        let mut nested = NestedSettings::new("nested", 2, "nested");
        let value = Setting::new(0);
        nested
            .settings
            .add_param(Box::new(Param::new("value", value.clone(), -1)));

        assert!(!nested.load_from_parent(&parent));
        assert_eq!(value.get(), 7); // Load() still runs, as in C++
    }

    #[test]
    fn save_merges_back_and_preserves_unknown_keys() {
        let mut parent = parent_with(json!({
            "meta": { "version": 1 },
            "nested": { "meta": { "version": 2 }, "value": 42, "extra": "keep" }
        }));

        let mut nested = NestedSettings::new("nested", 2, "nested");
        let value = Setting::new(0);
        nested
            .settings
            .add_param(Box::new(Param::new("value", value.clone(), -1)));
        nested.load_from_parent(&parent);

        value.set(99);
        assert!(nested.save_to_parent(&mut parent, false));

        assert_eq!(parent.get_json("nested.value"), Some(json!(99)));
        // unknown key inside the nested subtree survives
        assert_eq!(parent.get_json("nested.extra"), Some(json!("keep")));
        assert_eq!(parent.get_json("nested.meta.version"), Some(json!(2)));
    }

    #[test]
    fn nested_migration_runs() {
        let parent = parent_with(json!({
            "meta": { "version": 1 },
            "nested": { "meta": { "version": 0 }, "old_key": 1 }
        }));

        let mut nested = NestedSettings::new("nested", 1, "nested");
        nested.settings.register_migration(
            0,
            1,
            Box::new(|internals| {
                let v = internals.get_path("old_key").cloned().unwrap_or_default();
                internals.set_path("new_key", v).is_ok()
            }),
        );

        assert!(nested.load_from_parent(&parent));
        assert_eq!(
            nested.settings.get_json("new_key"),
            Some(serde_json::json!(1))
        );
        assert_eq!(nested.settings.get::<i32>("meta.version"), Some(1));
    }
}
