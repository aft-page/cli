/** aft rename — requires aft login + claimed site. */
use crate::api::{api_fetch, read_json, Opts};
use crate::err::{err, R};
use crate::project::{require_login, resolve_project};
use crate::slug::sanitize_slug;
use crate::state::save_state;
use crate::ui::{fail, note, ok, say};
use serde_json::{json, Value};

pub fn cmd_rename(args: &[String]) -> R<()> {
    require_login()?;
    let next = match sanitize_slug(args.first().map(|s| s.as_str()).unwrap_or("")) {
        Some(s) => s,
        None => return err("usage: aft rename <new-slug>"),
    };

    let project = resolve_project(None)?;
    let from_slug = project.slug.clone();
    let cwd = project.cwd.clone();
    let state = project.state.clone();
    if next == from_slug {
        ok(&format!("Already {from_slug}.aft.page"));
        return Ok(());
    }

    say(&format!("Renaming {from_slug} → {next}…"));
    let res = api_fetch(
        &format!("/v1/sites/{}/rename", crate::util::urlencode(&from_slug)),
        Opts::get().method("POST").json(json!({ "slug": next })),
    )?;
    let body = read_json(&res.body);
    let new_slug = body.get("slug").and_then(Value::as_str).unwrap_or("");
    if !res.ok() || new_slug.is_empty() {
        if res.status == 401 || res.status == 403 {
            fail("Rename needs a claimed site you own.");
            note("Claim on the live URL (or preview), then: aft login && aft rename <slug>");
            return Err(crate::err::CliError::printed(1));
        }
        return err(body
            .get("hint")
            .or_else(|| body.get("message"))
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("rename failed ({})", res.status)));
    }
    let new_slug = new_slug.to_string();

    if let Some(st) = &state {
        if let Some(tok) = &st.edit_token {
            save_state(&cwd, &new_slug, Some(tok))?;
        }
    }

    if let Ok(raw) = std::fs::read_to_string(cwd.join("aft.json")) {
        if let Ok(mut json) = serde_json::from_str::<Value>(&raw) {
            if let Value::Object(m) = &mut json {
                m.insert("slug".into(), json!(new_slug));
                if m.get("name").map(|v| v.is_string()).unwrap_or(false) {
                    m.insert("name".into(), json!(new_slug));
                }
            }
            let _ = std::fs::write(
                cwd.join("aft.json"),
                format!("{}\n", serde_json::to_string_pretty(&json).unwrap()),
            );
        }
    }

    let url = body
        .get("url")
        .and_then(Value::as_str)
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://{new_slug}.aft.page"));
    ok(&url);
    println!("{url}");
    Ok(())
}
