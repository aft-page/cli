/** Import env from other hosts — vercel env pull → aft env vault. */
use crate::env::put_env_secret;
use crate::err::{err, R};
use crate::project::{require_login, resolve_project};
use crate::site_url::live_site_url;
use crate::ui::{note, ok, say};
use std::process::Command;

const SKIP_PREFIX: &[&str] = &["VERCEL_", "TURBO_", "NX_"];
const SKIP_EXACT: &[&str] = &["VERCEL"];

pub fn parse_dot_env(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let eq = match t.find('=') {
            Some(i) => i,
            None => continue,
        };
        let key = t[..eq].trim().to_string();
        let mut val = t[eq + 1..].trim().to_string();
        if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            val = val[1..val.len() - 1].to_string();
        }
        if !key.is_empty() {
            out.push((key, val));
        }
    }
    out
}

pub fn filter_migrate_keys(
    entries: Vec<(String, String)>,
    include_vercel: bool,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (name, value) in entries {
        if value.is_empty() {
            continue;
        }
        if !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
        {
            continue;
        }
        if !include_vercel
            && (SKIP_EXACT.contains(&name.as_str())
                || SKIP_PREFIX.iter().any(|p| name.starts_with(p)))
        {
            continue;
        }
        out.push((name, value));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn push_worker_secrets(
    cwd: &std::path::Path,
    pairs: &[(String, String)],
    worker_name: Option<&str>,
) -> Result<(), String> {
    let bulk: serde_json::Map<String, serde_json::Value> = pairs
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k.clone(), serde_json::json!(v)))
        .collect();
    if bulk.is_empty() {
        return Err("empty".into());
    }
    let dir = std::env::temp_dir().join(format!("aft-secrets-{}", crate::util::now_unix_ms()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("secrets.json");
    std::fs::write(&file, serde_json::to_string(&bulk).unwrap()).map_err(|e| e.to_string())?;
    let mut cmd = Command::new("npx");
    cmd.args(["wrangler", "secret", "bulk"]).arg(&file);
    if let Some(name) = worker_name {
        cmd.args(["--name", name]);
    }
    let r = cmd.current_dir(cwd).output().map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&dir);
    if !r.status.success() {
        let msg = format!(
            "{}\n{}",
            String::from_utf8_lossy(&r.stderr),
            String::from_utf8_lossy(&r.stdout)
        );
        let msg = msg.trim().to_string();
        return Err(if msg.is_empty() {
            "Could not apply secrets".into()
        } else {
            msg
        });
    }
    Ok(())
}

fn has_wrangler_config(cwd: &std::path::Path) -> bool {
    cwd.join("wrangler.jsonc").exists() || cwd.join("wrangler.toml").exists()
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.get(i + 1).cloned()
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn vercel_on_path() -> bool {
    Command::new("vercel")
        .arg("--version")
        .output()
        .map(|r| r.status.success())
        .unwrap_or(false)
}

fn pull_vercel_env(cwd: &std::path::Path, environment: &str) -> R<String> {
    let dir = std::env::temp_dir().join(format!("aft-vercel-{}", crate::util::now_unix_ms()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let env_path = dir.join(".env.vercel");
    let r = Command::new("vercel")
        .args(["env", "pull"])
        .arg(&env_path)
        .args(["--environment", environment, "--yes"])
        .current_dir(cwd)
        .output()
        .map_err(|e| format!("vercel env pull failed: {e}"))?;
    let result = if !r.status.success() {
        let msg = format!(
            "{}\n{}",
            String::from_utf8_lossy(&r.stderr),
            String::from_utf8_lossy(&r.stdout)
        );
        let msg = msg.trim().to_string();
        Err(if msg.is_empty() {
            "vercel env pull failed".to_string()
        } else {
            msg
        })
    } else {
        std::fs::read_to_string(&env_path).map_err(|e| format!("vercel env pull failed: {e}"))
    };
    let _ = std::fs::remove_dir_all(&dir);
    result.map_err(crate::err::CliError::from)
}

pub fn cmd_migrate(args: &[String]) -> R<()> {
    match args.first().map(|s| s.as_str()) {
        Some("vercel") => migrate_vercel(&args[1..]),
        None | Some("-h") | Some("--help") | Some("help") => {
            println!("Usage:\n  aft migrate vercel [--environment production|preview|development] [--dry-run]\n\nCopy env vars from your linked Vercel project into this site's secrets.\nSets NEXT_PUBLIC_APP_URL to https://<slug>.aft.page.\n\nRequires: aft login, Vercel CLI logged in, project linked in this folder.");
            Ok(())
        }
        Some(other) => err(format!(
            "Unknown migrate target: {other}\nRun: aft migrate --help"
        )),
    }
}

fn migrate_vercel(args: &[String]) -> R<()> {
    require_login()?;
    let project = resolve_project(None)?;
    let cwd = project.cwd.clone();
    let slug = project.slug.clone();
    let environment = flag_value(args, "--environment").unwrap_or_else(|| "production".into());
    let dry_run = has_flag(args, "--dry-run");
    let include_vercel = has_flag(args, "--include-vercel");

    if !vercel_on_path() {
        return err("Vercel CLI not found. Install it and log in, then retry.");
    }

    say(&format!("Reading Vercel {environment} env…"));
    let raw = pull_vercel_env(&cwd, &environment)?;
    let parsed = parse_dot_env(&raw);
    let mut pairs = filter_migrate_keys(parsed, include_vercel);

    let app_url = live_site_url(&slug, "aft.page");
    if !pairs.iter().any(|(k, _)| k == "NEXT_PUBLIC_APP_URL") {
        pairs.push(("NEXT_PUBLIC_APP_URL".into(), app_url.clone()));
    } else {
        pairs = pairs
            .into_iter()
            .map(|(k, v)| {
                if k == "NEXT_PUBLIC_APP_URL" {
                    (k, app_url.clone())
                } else {
                    (k, v)
                }
            })
            .collect();
    }
    pairs.sort_by(|a, b| a.0.cmp(&b.0));

    if pairs.is_empty() {
        note("No env vars to migrate after filtering.");
        return Ok(());
    }

    if dry_run {
        say(&format!(
            "Would set {} secret(s) on {slug}.aft.page:",
            pairs.len()
        ));
        for (name, _) in &pairs {
            println!("  {name}");
        }
        return Ok(());
    }

    let mut synced = 0;
    for (name, value) in &pairs {
        let result = put_env_secret(&slug, name, value, true)?;
        if result.0 {
            synced += 1;
        }
        ok(&format!("Set {name}"));
    }
    if has_wrangler_config(&cwd) && push_worker_secrets(&cwd, &pairs, None).is_ok() {
        ok(&format!(
            "{} secret(s) live on {slug}.aft.page",
            pairs.len()
        ));
        return Ok(());
    }
    ok(&format!(
        "{} secret(s) saved on {slug}.aft.page",
        pairs.len()
    ));
    if synced < pairs.len() {
        note("Run aft deploy if the app still errors.");
    }
    Ok(())
}
