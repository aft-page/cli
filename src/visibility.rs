/** aft visibility — public | private (requires login + claimed). */
use crate::api::{api_fetch, read_json, Opts};
use crate::err::{CliError, R};
use crate::project::{require_login, resolve_project};
use crate::ui::{fail, note, ok};
use crate::util::urlencode;
use serde_json::{json, Value};

pub fn cmd_visibility(args: &[String]) -> R<()> {
    require_login()?;
    let project = resolve_project(None)?;
    let slug = project.slug;
    let next = args
        .first()
        .map(|s| s.as_str())
        .unwrap_or("")
        .to_lowercase();

    if next != "public" && next != "private" {
        return Err(CliError::new("usage: aft visibility public|private"));
    }

    let res = api_fetch(
        &format!("/v1/sites/{}", urlencode(&slug)),
        Opts::get()
            .method("PATCH")
            .json(json!({ "visibility": next })),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        if res.status == 401 || res.status == 403 {
            fail("Visibility needs a claimed site you own.");
            note("Claim on the live URL, then: aft login");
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
    ok(&format!("{slug}.aft.page is {next}"));
    Ok(())
}
