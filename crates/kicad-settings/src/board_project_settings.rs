//! Port of the layer-preset schema migrations from
//! `common/project/board_project_settings.cpp` (`PARAM_LAYER_PRESET::MigrateToV9Layers`
//! and `MigrateToNamedRenderLayers`).  The full `PARAM_LAYER_PRESET` /
//! `PARAM_VIEWPORT` parameter classes are not ported; PROJECT_FILE keeps those
//! subtrees as raw JSON (see `project_file.rs`).

use serde_json::Value;

use crate::layer_ids::{board_layer_from_legacy_id, visibility_layer_name_from_render_offset};

/// `PARAM_LAYER_PRESET::MigrateToV9Layers`: renumber preset layers from the legacy
/// (pre-v9) layer ids to the v9 `PCB_LAYER_ID` numbering.
pub fn migrate_to_v9_layers(preset: &mut Value) {
    if !preset.is_object() || preset.get("layers").is_none() {
        return;
    }

    let mut new_layers: Vec<Value> = Vec::new();

    if let Some(Value::Array(layers)) = preset.get("layers") {
        for layer in layers {
            // wxCHECK2( layer.is_number_integer(), continue )
            let Some(id) = layer.as_i64() else { continue };
            new_layers.push(Value::from(board_layer_from_legacy_id(id as i32)));
        }
    }

    preset["layers"] = Value::Array(new_layers);

    if let Some(active) = preset.get("activeLayer") {
        // NOTE(kicad parity): C++ calls .get<int>() which would throw out of the
        // migration on a non-numeric value; we skip instead.
        if let Some(id) = active.as_i64() {
            preset["activeLayer"] = Value::from(board_layer_from_legacy_id(id as i32));
        }
    }
}

/// `PARAM_LAYER_PRESET::MigrateToNamedRenderLayers`: convert numeric GAL layer ids
/// (V8 numbering, starting at 125) to named visibility layers.  Ids without a
/// visibility-layer mapping are dropped.
pub fn migrate_to_named_render_layers(preset: &mut Value) {
    const V8_GAL_LAYER_ID_START: i64 = 125;

    if !preset.is_object() || preset.get("renderLayers").is_none() {
        return;
    }

    let mut new_layers: Vec<Value> = Vec::new();

    if let Some(Value::Array(layers)) = preset.get("renderLayers") {
        for layer in layers {
            let Some(id) = layer.as_i64() else { continue };
            let offset = (id - V8_GAL_LAYER_ID_START) as i32;

            if let Some(name) = visibility_layer_name_from_render_offset(offset) {
                new_layers.push(Value::String(name.to_owned()));
            }
        }
    }

    preset["renderLayers"] = Value::Array(new_layers);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn v9_layer_migration() {
        let mut preset = json!({
            "name": "Fabrication",
            "activeLayer": -2,
            "layers": [0, 1, 31, 44],
            "renderLayers": [125, 144]
        });

        migrate_to_v9_layers(&mut preset);
        assert_eq!(preset["layers"], json!([0, 4, 2, 25]));
        assert_eq!(preset["activeLayer"], json!(-2));

        migrate_to_named_render_layers(&mut preset);
        assert_eq!(preset["renderLayers"], json!(["vias", "tracks"]));
    }
}
