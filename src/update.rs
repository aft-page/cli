/** Version check (on by default) + aft update. */
use crate::analytics::set_analytics;
use crate::api::http_request;
use crate::err::{err, R};
use crate::prefs::{load_prefs, save_prefs};
use crate::prompt::{confirm, is_interactive};
use crate::ui::{bold, note, ok, say, yellow};
use crate::util::iso_now;
use crate::version::{cmp_version, local_version};
use serde_json::json;
use std::process::Command;
use std::time::Duration;

pub const DEFAULT_CLI_BASE: &str = "https://aft.page/cli";
// An hour, not a day: releases can land hours apart, and a stale cache hid one (#73).
const CHECK_TTL_MS: u64 = 60 * 60 * 1000;

pub fn cli_base() -> String {
    let raw = std::env::var("AFT_CLI_BASE").unwrap_or_else(|_| DEFAULT_CLI_BASE.to_string());
    match raw.strip_suffix('/') {
        Some(s) => s.to_string(),
        None => raw,
    }
}

pub fn install_url() -> String {
    std::env::var("AFT_INSTALL_URL").unwrap_or_else(|_| "https://aft.page/install".to_string())
}

fn fetch_remote_version() -> Option<String> {
    let headers = vec![
        ("x-aft-client".to_string(), "cli".to_string()),
        ("x-aft-cli-version".to_string(), local_version()),
    ];
    let res = http_request(
        "GET",
        &format!("{}/VERSION", cli_base()),
        &headers,
        None,
        Duration::from_millis(2500),
    )?;
    if res.status != 200 {
        return None;
    }
    let text = res.body.trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/** A newer published CLI, checked now (no cache). For an unknown command: it may exist there. */
pub fn newer_version_now() -> Option<String> {
    if !update_checks_enabled(&load_prefs()) {
        return None;
    }
    let remote = fetch_remote_version()?;
    let _ = save_prefs(&json!({ "lastCheckAt": iso_now(), "lastRemoteVersion": remote }));
    (cmp_version(&local_version(), &remote) < 0).then_some(remote)
}

fn update_checks_enabled(prefs: &serde_json::Value) -> bool {
    if std::env::var("AFT_NO_UPDATE")
        .map(|v| v == "1")
        .unwrap_or(false)
    {
        return false;
    }
    // Default on — only off when explicitly disabled.
    prefs.get("updateCheck").and_then(|v| v.as_bool()) != Some(false)
}

/** Soft check. Never throws. May prompt to update when outdated + TTY. */
pub fn maybe_check_updates(force: bool) {
    let prefs = load_prefs();
    if !force && !update_checks_enabled(&prefs) {
        return;
    }

    if !force {
        if let Some(last) = prefs.get("lastCheckAt").and_then(|v| v.as_str()) {
            if let Some(age) = parse_iso_age_ms(last) {
                if age < CHECK_TTL_MS {
                    if let Some(known) = prefs.get("lastRemoteVersion").and_then(|v| v.as_str()) {
                        if cmp_version(&local_version(), known) < 0 {
                            note(&format!(
                                "CLI {} is behind {known} — run: aft update",
                                local_version()
                            ));
                        }
                    }
                    return;
                }
            }
        }
    }

    let remote = fetch_remote_version();
    let mut patch = serde_json::Map::new();
    patch.insert("lastCheckAt".into(), json!(iso_now()));
    if let Some(r) = &remote {
        patch.insert("lastRemoteVersion".into(), json!(r));
    }
    let _ = save_prefs(&serde_json::Value::Object(patch));

    let remote = match remote {
        Some(r) => r,
        None => return,
    };
    let local = local_version();
    let outdated = cmp_version(&local, &remote) < 0;
    if !outdated {
        return;
    }

    if prefs.get("lastNotifiedVersion").and_then(|v| v.as_str()) == Some(remote.as_str()) && !force
    {
        note(&format!("CLI {local} is behind {remote} — run: aft update"));
        return;
    }

    say("");
    say(&format!(
        "{} CLI update available: {} → {}",
        yellow("!"),
        bold(&local),
        bold(&remote)
    ));
    let _ = save_prefs(&json!({ "lastNotifiedVersion": remote }));

    if is_interactive() {
        if confirm("Update now?", true) {
            let _ = cmd_update(&[]);
        } else {
            note("Later: aft update");
        }
    } else {
        note("Run: aft update");
    }
}

/** Parse the ISO timestamp we write; returns age in ms, or None. */
fn parse_iso_age_ms(iso: &str) -> Option<u64> {
    // Accepts YYYY-MM-DDTHH:MM:SS[.mmm]Z — the shape iso_now() writes.
    let bytes = iso.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    let num = |a: usize, b: usize| iso.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, s) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let secs = days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s;
    let now = crate::util::now_unix_ms() as i64 / 1000;
    let age_ms = (now - secs) * 1000;
    if age_ms < 0 {
        None
    } else {
        Some(age_ms as u64)
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn cmd_update(args: &[String]) -> R<()> {
    let has = |f: &str| args.iter().any(|a| a == f);
    if has("--enable-analytics") {
        return set_analytics(true);
    }
    if has("--disable-analytics") {
        return set_analytics(false);
    }
    if has("--enable-check") {
        save_prefs(&json!({ "updateCheck": true }))?;
        ok("Update checks enabled");
        return Ok(());
    }
    if has("--disable-check") {
        save_prefs(&json!({ "updateCheck": false }))?;
        ok("Update checks disabled");
        return Ok(());
    }

    let url = install_url();
    say(&format!("Updating via {url}…"));
    let script = format!("curl -fsSL '{}' | sh", url.replace('\'', "'\\''"));
    let status = Command::new("sh").arg("-c").arg(script).status();
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => {
            return err(format!(
                "update failed (exit {})",
                s.code()
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "?".into())
            ))
        }
        Err(e) => return err(format!("update failed ({e})")),
    }
    ok(&format!(
        "Updated — local {} (restart shell if PATH was new)",
        local_version()
    ));
    Ok(())
}
