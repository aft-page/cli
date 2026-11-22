/** aft sites — list claimed projects (requires login). */
use crate::api::{api_fetch, read_json, Opts};
use crate::err::{err, R};
use crate::project::require_login;
use crate::ui::{ebold, edim, note};
use crate::util::pad_to;
use serde_json::Value;

pub fn cmd_sites() -> R<()> {
    require_login()?;
    let res = api_fetch("/v1/me/sites?limit=100", Opts::get())?;
    let body = read_json(&res.body);
    if !res.ok() {
        return err(body
            .get("error")
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("sites failed ({})", res.status)));
    }

    let owned = body
        .get("sites")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let shared = body
        .get("shared")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if owned.is_empty() && shared.is_empty() {
        note("No projects yet. Deploy something, claim it, then check back.");
        return Ok(());
    }

    if !owned.is_empty() {
        eprintln!("{}", ebold("Yours"));
        for s in &owned {
            let slug = s.get("slug").and_then(Value::as_str).unwrap_or("");
            let url = s
                .get("url")
                .and_then(Value::as_str)
                .map(|u| u.to_string())
                .unwrap_or_else(|| format!("https://{slug}.aft.page"));
            let vis = if s.get("visibility").and_then(Value::as_str) == Some("private") {
                edim(" private")
            } else {
                String::new()
            };
            println!("  {} {url}{vis}", pad_to(slug, 28));
        }
    }
    if !shared.is_empty() {
        if !owned.is_empty() {
            println!();
        }
        eprintln!("{}", ebold("Shared with you"));
        for s in &shared {
            let slug = s.get("slug").and_then(Value::as_str).unwrap_or("");
            let url = s
                .get("url")
                .and_then(Value::as_str)
                .map(|u| u.to_string())
                .unwrap_or_else(|| format!("https://{slug}.aft.page"));
            println!("  {} {url}", pad_to(slug, 28));
        }
    }
    Ok(())
}
