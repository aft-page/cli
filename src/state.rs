/** Read/write .aft/state.json (hosted slug + editToken). */
use crate::err::R;
use crate::slug::{is_valid_slug, sanitize_slug};
use crate::util::restrict_permissions;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub slug: String,
    pub edit_token: Option<String>,
}

pub fn load_state(dir: &Path) -> Option<State> {
    let raw = std::fs::read_to_string(dir.join(".aft").join("state.json")).ok()?;
    let data: Value = serde_json::from_str(&raw).ok()?;
    let slug = data.get("slug").and_then(Value::as_str).unwrap_or("");
    let edit_token = data.get("editToken").and_then(Value::as_str).unwrap_or("");
    if !slug.is_empty() && !edit_token.is_empty() {
        return Some(State {
            slug: slug.to_string(),
            edit_token: Some(edit_token.to_string()),
        });
    }
    // A signed-in deploy owns its site and gets no edit token: slug alone.
    if !slug.is_empty() {
        return Some(State {
            slug: slug.to_string(),
            edit_token: None,
        });
    }
    None
}

pub fn save_state(dir: &Path, slug: &str, edit_token: Option<&str>) -> R<()> {
    let folder = dir.join(".aft");
    std::fs::create_dir_all(&folder).ok();
    let path = folder.join("state.json");
    let body = json!({ "slug": slug, "editToken": edit_token });
    let text = format!("{}\n", serde_json::to_string_pretty(&body).unwrap());
    std::fs::write(&path, text).map_err(|e| format!("could not write .aft/state.json: {e}"))?;
    restrict_permissions(&path);
    Ok(())
}

pub fn read_aft_json_slug(dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(dir.join("aft.json")).ok()?;
    let json: Value = serde_json::from_str(&raw).ok()?;
    for field in ["slug", "name"] {
        let raw = json.get(field).map(value_to_string).unwrap_or_default();
        let slug = raw.to_lowercase().trim().to_string();
        if is_valid_slug(&slug) {
            return Some(slug);
        }
    }
    None
}

fn value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// readSlugHint's aft.json half — sanitized (not just validated).
pub fn read_aft_json_slug_sanitized(dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(dir.join("aft.json")).ok()?;
    let json: Value = serde_json::from_str(&raw).ok()?;
    let field = json
        .get("slug")
        .or_else(|| json.get("name"))
        .map(value_to_string)
        .unwrap_or_default();
    sanitize_slug(&field)
}
