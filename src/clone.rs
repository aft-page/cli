/** aft clone [slug] [dir] — a site's versions as a git repo. */
use crate::api::{api_fetch, read_json, Opts};
use crate::err::{err, R};
use crate::project::{edit_headers, resolve_project};
use crate::ui::{ok, say};
use crate::util::urlencode;
use serde_json::Value;
use std::process::Command;

/**
 * Git config from the environment for one command: the token rides as a header, so it never lands
 * in the clone's .git/config or the command line.
 */
pub fn token_env(token: &str) -> Vec<(&'static str, String)> {
    vec![
        ("GIT_CONFIG_COUNT", "1".to_string()),
        ("GIT_CONFIG_KEY_0", "http.extraHeader".to_string()),
        (
            "GIT_CONFIG_VALUE_0",
            format!("Authorization: Bearer {token}"),
        ),
    ]
}

pub fn cmd_clone(args: &[String]) -> R<()> {
    let positional: Vec<String> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .cloned()
        .collect();
    let slug_arg = positional.first().cloned();
    let dir_arg = positional.get(1).cloned();
    let here = resolve_project(None).ok();
    let slug = slug_arg.or_else(|| here.as_ref().map(|p| p.slug.clone()));
    let slug = match slug {
        Some(s) => s,
        None => return err("Which site? aft clone <slug>"),
    };

    // The token only speaks for the slug it was issued with.
    let headers = match &here {
        Some(p) if p.state.as_ref().map(|s| s.slug.as_str()) == Some(slug.as_str()) => {
            edit_headers(p.state.as_ref())
        }
        _ => Vec::new(),
    };

    let mut opts = Opts::get();
    opts.headers = headers;
    let res = api_fetch(&format!("/v1/sites/{}/git", urlencode(&slug)), opts)?;
    let body = read_json(&res.body);
    if res.status == 401 || res.status == 403 {
        return err(format!(
            "Not your site, or not signed in. Run aft login, then aft clone {slug}"
        ));
    }
    if !res.ok() {
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("clone failed ({})", res.status)));
    }

    let remote = body
        .get("remote")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let token = body
        .get("token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let dir = dir_arg.unwrap_or_else(|| slug.clone());
    say(&format!("Cloning {slug} into {dir}…"));

    let status = Command::new("git")
        .args(["clone", &remote, &dir])
        .envs(token_env(&token))
        .status();
    match status {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return err("git is not installed."),
        Err(e) => return err(format!("git clone failed: {e}")),
        Ok(s) if !s.success() => return err("git clone failed."),
        Ok(_) => {}
    }
    ok(&format!("{dir}: one commit per version (git log)"));
    Ok(())
}
