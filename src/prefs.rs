/** ~/.config/aft.page/cli.json — analytics + update prefs. */
use crate::err::R;
use crate::util::{home_dir, restrict_permissions};
use serde_json::{json, Map, Value};
use std::path::PathBuf;

pub fn prefs_path() -> PathBuf {
    if let Ok(p) = std::env::var("AFT_CLI_PREFS") {
        return PathBuf::from(p);
    }
    home_dir().join(".config").join("aft.page").join("cli.json")
}

pub fn load_prefs() -> Value {
    match std::fs::read_to_string(prefs_path()) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(v) if v.is_object() => v,
            _ => json!({}),
        },
        Err(_) => json!({}),
    }
}

pub fn save_prefs(patch: &Value) -> R<Value> {
    let cur = load_prefs();
    let mut next: Map<String, Value> = cur.as_object().cloned().unwrap_or_default();
    if let Some(p) = patch.as_object() {
        for (k, v) in p {
            next.insert(k.clone(), v.clone());
        }
    }
    let value = Value::Object(next);
    let path = prefs_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let text = format!("{}\n", serde_json::to_string_pretty(&value).unwrap());
    std::fs::write(&path, text).map_err(|e| format!("could not save prefs: {e}"))?;
    restrict_permissions(&path);
    Ok(value)
}

pub fn prefs_get(value: &Value, key: &str) -> Option<Value> {
    value.get(key).cloned()
}
