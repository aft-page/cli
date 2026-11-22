/** ~/.config/aft.page/credentials.json */
use crate::err::R;
use crate::util::{home_dir, restrict_permissions};
use serde_json::{json, Value};
use std::path::PathBuf;

pub fn credentials_path() -> PathBuf {
    if let Ok(p) = std::env::var("AFT_CREDENTIALS") {
        return PathBuf::from(p);
    }
    home_dir()
        .join(".config")
        .join("aft.page")
        .join("credentials.json")
}

pub fn load_credentials() -> Option<Value> {
    let raw = std::fs::read_to_string(credentials_path()).ok()?;
    let data: Value = serde_json::from_str(&raw).ok()?;
    if data
        .get("token")
        .and_then(Value::as_str)
        .map(|t| !t.is_empty())
        .unwrap_or(false)
    {
        return Some(data);
    }
    None
}

pub fn save_credentials(token: &str, email: Option<&str>, expires_at: Option<&str>) -> R<()> {
    let path = credentials_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let body = json!({
        "token": token,
        "email": email,
        "expiresAt": expires_at,
    });
    let text = format!("{}\n", serde_json::to_string_pretty(&body).unwrap());
    std::fs::write(&path, text).map_err(|e| format!("could not save credentials: {e}"))?;
    restrict_permissions(&path);
    Ok(())
}

pub fn clear_credentials() {
    let _ = std::fs::remove_file(credentials_path());
}
