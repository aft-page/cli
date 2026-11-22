/** aft logs — recent requests, the app's console output and exceptions, plus rejected deploys. */
use crate::api::{api_fetch, read_json, Opts};
use crate::err::{CliError, R};
use crate::project::{require_login, resolve_project};
use crate::ui::{fail, note};
use crate::util::urlencode;
use serde_json::Value;

fn pad_to(s: &str, width: usize) -> String {
    let mut out = s.to_string();
    while out.chars().count() < width {
        out.push(' ');
    }
    out
}

pub fn cmd_logs(args: &[String]) -> R<()> {
    require_login()?;
    let project = resolve_project(None)?;
    let slug = project.slug;
    let limit = args
        .iter()
        .find(|a| !a.is_empty() && a.chars().all(|c| c.is_ascii_digit()))
        .and_then(|a| a.parse::<i64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(50)
        .clamp(1, 100) as usize;

    let res = api_fetch(&format!("/v1/sites/{}/logs", urlencode(&slug)), Opts::get())?;
    let body = read_json(&res.body);
    if !res.ok() {
        if res.status == 401 || res.status == 403 {
            fail("Logs need a site you own or can edit.");
            note("aft login, then run this in the project folder");
            return Err(CliError::printed(1));
        }
        return Err(CliError::new(
            body.get("hint")
                .or_else(|| body.get("error"))
                .and_then(Value::as_str)
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("failed ({})", res.status)),
        ));
    }

    let mut lines: Vec<(String, String)> = Vec::new();
    for e in body
        .get("events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let at = e
            .get("createdAt")
            .or_else(|| e.get("created_at"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let text = format!(
            "{}  {} {}",
            e.get("status").map(value_str).unwrap_or_default(),
            e.get("method").and_then(Value::as_str).unwrap_or(""),
            e.get("path").and_then(Value::as_str).unwrap_or("")
        );
        lines.push((at, text));
    }
    for l in body
        .get("appLogs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let at = l
            .get("createdAt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let level = l.get("level").and_then(Value::as_str).unwrap_or("");
        let path = l.get("path").and_then(Value::as_str);
        let mid = match path {
            Some(p) if !p.is_empty() => format!(
                " {} {}  ",
                l.get("method").and_then(Value::as_str).unwrap_or(""),
                p
            ),
            _ => "  ".to_string(),
        };
        let text = format!(
            "{}{}{}",
            pad_to(level, 9),
            mid,
            l.get("message").and_then(Value::as_str).unwrap_or("")
        );
        lines.push((at, text));
    }
    lines.sort_by(|a, b| b.0.cmp(&a.0));
    lines.truncate(limit);
    lines.reverse();
    for (at, text) in &lines {
        println!("{at}  {text}");
    }

    let empty_events = lines.is_empty();
    let failures = body
        .get("deployFailures")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for f in &failures {
        let at = f
            .get("createdAt")
            .or_else(|| f.get("created_at"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let hint = f.get("hint").and_then(Value::as_str);
        println!(
            "{at}  deploy rejected  {}{}",
            f.get("error").and_then(Value::as_str).unwrap_or(""),
            hint.map(|h| format!(" — {h}")).unwrap_or_default()
        );
    }
    if empty_events && failures.is_empty() {
        note(&format!("Nothing logged for {slug} yet. Errors, API calls, page loads and the app's console output are kept for 7 days."));
    }
    Ok(())
}

fn value_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}
