/** aft env — secrets vault (requires aft login + claimed site). */
use crate::api::{api_fetch, read_json, Opts};
use crate::err::{err, R};
use crate::project::{require_login, resolve_project};
use crate::ui::{ebold, fail, note, ok, say};
use serde_json::{json, Value};

pub fn cmd_env(args: &[String]) -> R<()> {
    require_login()?;
    let sub = args.first().map(|s| s.as_str());
    let rest = if args.len() > 1 { &args[1..] } else { &[][..] };
    let project = resolve_project(None)?;
    let slug = project.slug;

    match sub {
        Some("list") | Some("ls") | None => list_env(&slug),
        Some("set") => set_env(&slug, rest),
        Some("unset") | Some("rm") | Some("delete") => {
            unset_env(&slug, rest.first().map(|s| s.as_str()))
        }
        Some("-h") | Some("--help") | Some("help") => {
            println!("Usage:\n  aft env list\n  aft env set NAME=value\n  aft env set NAME value\n  aft env unset NAME\n\nRequires aft login and a claimed site.");
            Ok(())
        }
        Some(other) => err(format!(
            "Unknown aft env command: {other}\nRun: aft env --help"
        )),
    }
}

fn list_env(slug: &str) -> R<()> {
    let res = api_fetch(
        &format!("/v1/sites/{}/secrets", crate::util::urlencode(slug)),
        Opts::get(),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        auth_hint(res.status, &body);
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("env list failed ({})", res.status)));
    }
    let names: Vec<String> = body
        .get("secrets")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if names.is_empty() {
        note(&format!("No secrets on {slug}.aft.page"));
        note("Add one: aft env set NAME=value");
        return Ok(());
    }
    say(&format!("{} secrets", ebold(slug)));
    for name in names {
        println!("  {name}");
    }
    Ok(())
}

fn set_env(slug: &str, rest: &[String]) -> R<()> {
    let (name, value) = if rest.is_empty() {
        return err("usage: aft env set NAME=value");
    } else if rest.len() == 1 && rest[0].contains('=') {
        let i = rest[0].find('=').unwrap();
        (rest[0][..i].to_string(), rest[0][i + 1..].to_string())
    } else if rest.len() >= 2 {
        (rest[0].clone(), rest[1..].join(" "))
    } else {
        return err("usage: aft env set NAME=value");
    };
    let name = name.trim().to_string();
    put_env_secret(slug, &name, &value, false)?;
    Ok(())
}

/** PUT one secret; used by aft env set and aft migrate vercel. */
pub fn put_env_secret(
    slug: &str,
    name: &str,
    value: &str,
    quiet: bool,
) -> R<(bool, Option<String>)> {
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
    {
        return err("secret name must match [A-Za-z0-9_.-]+");
    }
    if value.is_empty() {
        return err("value required");
    }
    let res = api_fetch(
        &format!(
            "/v1/sites/{}/secrets/{}",
            crate::util::urlencode(slug),
            crate::util::urlencode(name)
        ),
        Opts::get().method("PUT").json(json!({ "value": value })),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        auth_hint(res.status, &body);
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("env set failed ({})", res.status)));
    }
    if !quiet {
        ok(&format!("Set {name} on {slug}.aft.page"));
    }
    Ok((
        body.get("synced").and_then(Value::as_bool).unwrap_or(false),
        body.get("syncReason")
            .and_then(Value::as_str)
            .map(|s| s.to_string()),
    ))
}

fn unset_env(slug: &str, name: Option<&str>) -> R<()> {
    let name = name.unwrap_or("").trim();
    if name.is_empty() {
        return err("usage: aft env unset NAME");
    }
    let res = api_fetch(
        &format!(
            "/v1/sites/{}/secrets/{}",
            crate::util::urlencode(slug),
            crate::util::urlencode(name)
        ),
        Opts::get().method("DELETE"),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        auth_hint(res.status, &body);
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("env unset failed ({})", res.status)));
    }
    ok(&format!("Removed {name}"));
    Ok(())
}

fn auth_hint(status: u16, body: &Value) {
    if status == 401 || status == 403 {
        fail("Secrets need a claimed site you own.");
        note("Claim on the live URL, then: aft login");
    } else if let Some(e) = body.get("error").and_then(Value::as_str) {
        fail(e);
    }
}
