/** Opt-in anonymous usage analytics + silent update checks. */
use crate::api::{api_base, http_request};
use crate::err::R;
use crate::prefs::{load_prefs, save_prefs};
use crate::prompt::{confirm, is_interactive};
use crate::ui::{bold, note, ok, say};
use crate::version::local_version;
use serde_json::json;
use std::time::Duration;

/** Ask once (TTY): anonymous usage analytics. Updates are always on. */
pub fn ensure_analytics_consent() -> R<bool> {
    if std::env::var("AFT_NO_ANALYTICS")
        .map(|v| v == "1")
        .unwrap_or(false)
    {
        save_prefs(&json!({ "analytics": false }))?;
        return Ok(false);
    }
    let prefs = load_prefs();
    if let Some(v) = prefs.get("analytics").and_then(|v| v.as_bool()) {
        return Ok(v);
    }
    if !is_interactive() {
        return Ok(false);
    }

    say("");
    say(&format!(
        "{} share anonymous CLI usage (command + version) to improve aft.",
        bold("Analytics:")
    ));
    note("No email. Logged-in actions already identify you on the server.");
    let yes = confirm("Share anonymous usage analytics?", true);
    save_prefs(&json!({ "analytics": yes }))?;
    if yes {
        note("Thanks. Change later: aft update --disable-analytics");
    } else {
        note("No analytics. Change later: aft update --enable-analytics");
    }
    Ok(yes)
}

/** Fire-and-forget POST /v1/cli/event when opted in. */
pub fn maybe_track_command(cmd: &str) {
    if cmd.is_empty()
        || std::env::var("AFT_NO_ANALYTICS")
            .map(|v| v == "1")
            .unwrap_or(false)
    {
        return;
    }
    let prefs = load_prefs();
    if prefs.get("analytics").and_then(|v| v.as_bool()) != Some(true) {
        return;
    }
    let body =
        serde_json::to_vec(&json!({ "cmd": cmd, "version": local_version() })).unwrap_or_default();
    let headers = vec![
        ("content-type".to_string(), "application/json".to_string()),
        ("x-aft-client".to_string(), "cli".to_string()),
        ("x-aft-cli-version".to_string(), local_version()),
    ];
    let _ = http_request(
        "POST",
        &format!("{}/v1/cli/event", api_base()),
        &headers,
        Some(body),
        Duration::from_millis(2000),
    );
}

pub fn set_analytics(enabled: bool) -> R<()> {
    save_prefs(&json!({ "analytics": enabled }))?;
    ok(if enabled {
        "Anonymous analytics enabled"
    } else {
        "Anonymous analytics disabled"
    });
    Ok(())
}
