/** aft rollback / aft promote — login, or the edit token this folder's deploy saved. */
use crate::api::{api_fetch, read_json, Opts};
use crate::err::{err, R};
use crate::project::{edit_headers, resolve_project};
use crate::ui::{dim, ebold, edim, egreen, note, ok, say};
use crate::util::urlencode;
use serde_json::{json, Value};

/** `v7`, `7` or a deploy id: the API takes either a version number or an id. */
pub enum Target {
    Version(i64),
    DeployId(String),
}

pub fn target_of(arg: &str) -> Target {
    let trimmed = arg
        .strip_prefix('v')
        .or_else(|| arg.strip_prefix('V'))
        .unwrap_or(arg);
    if !trimmed.is_empty() && trimmed.len() <= 6 && trimmed.chars().all(|c| c.is_ascii_digit()) {
        Target::Version(trimmed.parse::<i64>().unwrap_or(0))
    } else {
        Target::DeployId(arg.to_string())
    }
}

fn pad_to(s: &str, width: usize) -> String {
    let mut out = s.to_string();
    while out.chars().count() < width {
        out.push(' ');
    }
    out
}

fn door(trigger: &str) -> &str {
    match trigger {
        "push" => "push",
        "manual" => "manual",
        "upload" => "upload",
        "cli" => "cli",
        "mcp" => "mcp",
        "rollback" => "rollback",
        "promote" => "promote",
        other => other,
    }
}

pub fn describe_deploy(d: &Value, current: &str) -> String {
    let id = d.get("id").and_then(Value::as_str).unwrap_or("");
    let held = d.get("held").and_then(Value::as_bool).unwrap_or(false);
    let mark = if id == current {
        egreen("●")
    } else if held {
        edim("◐")
    } else {
        edim("○")
    };
    let v = match d.get("version").and_then(Value::as_i64) {
        Some(n) => pad_to(&format!("v{n}"), 4),
        None => "    ".to_string(),
    };
    let when = d
        .get("createdAt")
        .and_then(Value::as_str)
        .map(|s| s.replacen('T', " ", 1).chars().take(16).collect::<String>())
        .unwrap_or_default();
    let mut bits: Vec<String> = Vec::new();
    let trigger = d.get("trigger").and_then(Value::as_str).unwrap_or("");
    let source = d.get("source").and_then(Value::as_str).unwrap_or("");
    let door_str = if trigger.is_empty() {
        source
    } else {
        door(trigger)
    };
    if !door_str.is_empty() {
        bits.push(door_str.to_string());
    }
    if let Some(r) = d.get("ref").and_then(Value::as_str) {
        if !r.is_empty() {
            bits.push(r.to_string());
        }
    }
    if let Some(c) = d.get("commit").and_then(Value::as_str) {
        if !c.is_empty() {
            bits.push(c.chars().take(7).collect());
        }
    }
    if let Some(l) = d.get("label").and_then(Value::as_str) {
        if !l.is_empty() {
            bits.push(format!("“{l}”"));
        }
    }
    if held {
        bits.push("preview".into());
    }
    let bits = bits.join(" · ");
    let why = match d.get("commitMessage").and_then(Value::as_str) {
        Some(msg) if !msg.is_empty() => {
            let author = d
                .get("commitAuthor")
                .and_then(Value::as_str)
                .map(|a| format!(" — @{a}"))
                .unwrap_or_default();
            format!("\n         {}", dim(&format!("{msg}{author}")))
        }
        _ => String::new(),
    };
    format!("  {mark} {v} {}  {bits}{why}", dim(&when))
}

pub fn cmd_rollback(args: &[String], kind: &str) -> R<()> {
    let project = resolve_project(None)?;
    let slug = project.slug.clone();
    let headers = match &project.state {
        Some(st) if st.slug == slug => edit_headers(Some(st)),
        _ => Vec::new(),
    };
    let target = args.iter().find(|a| !a.starts_with('-'));

    if target.is_none() || matches!(target.map(|t| t.as_str()), Some("list") | Some("ls")) {
        return list_deploys(&slug, headers);
    }
    let target = target.unwrap();

    say(&format!(
        "{} {slug} → {target}…",
        if kind == "promote" {
            "Making live"
        } else {
            "Rolling back"
        }
    ));
    let mut opts = Opts::get().method("POST");
    opts.headers = headers;
    opts.json = Some(match target_of(target) {
        Target::Version(v) => json!({ "version": v }),
        Target::DeployId(id) => json!({ "deployId": id }),
    });
    let res = api_fetch(&format!("/v1/sites/{}/{kind}", urlencode(&slug)), opts)?;
    let body = read_json(&res.body);
    if !res.ok() {
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("{kind} failed ({})", res.status)));
    }
    if let Some(v) = body.get("version").and_then(Value::as_i64) {
        ok(&format!("{slug} is now v{v}"));
    }
    let url = body
        .get("url")
        .and_then(Value::as_str)
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://{slug}.aft.page"));
    ok(&url);
    println!("{url}");
    Ok(())
}

fn list_deploys(slug: &str, headers: Vec<(String, String)>) -> R<()> {
    let mut opts = Opts::get();
    opts.headers = headers;
    let res = api_fetch(&format!("/v1/sites/{}/deploys", urlencode(slug)), opts)?;
    let body = read_json(&res.body);
    if !res.ok() {
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("deploys failed ({})", res.status)));
    }
    let current = body
        .get("currentDeployId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let deploys = body
        .get("deploys")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if deploys.is_empty() {
        note("No deploys recorded.");
        return Ok(());
    }
    say(&format!(
        "{} versions  (● live  ◐ held preview)",
        ebold(slug)
    ));
    for d in &deploys {
        println!("{}", describe_deploy(d, current));
    }
    note("Go back to one: aft rollback v<N>   ·   Make a held preview live: aft promote v<N>");
    Ok(())
}
