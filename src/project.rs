/** Shared project + auth helpers. */
use crate::creds::load_credentials;
use crate::err::{err, R};
use crate::state::{load_state, read_aft_json_slug, State};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub struct Creds(pub Value);

pub fn require_login() -> R<Creds> {
    if let Ok(tok) = std::env::var("AFT_TOKEN") {
        return Ok(Creds(json!({ "token": tok })));
    }
    match load_credentials() {
        Some(creds) => Ok(Creds(creds)),
        None => err("Not logged in. Run: aft login"),
    }
}

pub struct Project {
    pub cwd: PathBuf,
    pub slug: String,
    pub state: Option<State>,
}

/** Slug + optional editToken from cwd (.aft/state.json or aft.json). */
pub fn resolve_project(cwd: Option<&Path>) -> R<Project> {
    let cwd = cwd
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let state = load_state(&cwd);
    let slug = state
        .as_ref()
        .map(|s| s.slug.clone())
        .or_else(|| read_aft_json_slug(&cwd));
    match slug {
        Some(slug) => Ok(Project { cwd, slug, state }),
        None => err("No project slug here. Run aft deploy first (writes aft.json), or set slug in aft.json."),
    }
}

pub fn edit_headers(state: Option<&State>) -> Vec<(String, String)> {
    let mut headers = Vec::new();
    if let Some(tok) = state.and_then(|s| s.edit_token.clone()) {
        headers.push(("x-aft-edit-token".to_string(), tok));
    }
    headers
}
