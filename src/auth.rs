/** Login (browser loopback, or a device code when headless) + whoami / logout. */
use crate::api::{api_base, api_fetch, read_json, Opts};
use crate::creds::{clear_credentials, load_credentials, save_credentials};
use crate::err::{err, R};
use crate::state::load_state;
use crate::ui::{note, ok, open_browser, say};
use crate::util::{b64_encode, random_bytes, urlencode};
use serde_json::{json, Value};
use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

fn random_state() -> String {
    b64_encode(&random_bytes(16), true)
}

fn html_response(status: u16, reason: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} {reason}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn login_loop(state: &str) -> R<String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("login failed: {e}"))?;
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let url = format!(
        "{}/v1/auth/cli?port={}&state={}",
        api_base(),
        port,
        urlencode(state)
    );
    say("Opening browser for aft.page login…");
    note(&url);
    open_browser(&url);
    let _ = listener.set_nonblocking(true);

    let deadline = Instant::now() + Duration::from_secs(10 * 60);
    loop {
        if Instant::now() >= deadline {
            return err("login timed out (10 minutes)");
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                let (pathname, query) = target.split_once('?').unwrap_or((target, ""));

                if pathname != "/callback" {
                    let body = "not found";
                    let _ = stream.write_all(html_response(404, "Not Found", body).as_bytes());
                    continue;
                }
                let params = parse_query(query);
                let got_state = params
                    .iter()
                    .find(|(k, _)| k == "state")
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                let got_code = params
                    .iter()
                    .find(|(k, _)| k == "code")
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                if got_state != state || got_code.is_empty() {
                    let body = "<p>Login failed (bad state). You can close this tab.</p>";
                    let _ = stream.write_all(html_response(400, "Bad Request", body).as_bytes());
                    return err("login callback missing code or state");
                }
                let body = "<p>Logged in. You can close this tab and return to the terminal.</p>";
                let _ = stream.write_all(html_response(200, "OK", body).as_bytes());
                let _ = stream.flush();
                return Ok(got_code);
            }
            Err(ref e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return err(format!("login failed: {e}")),
        }
    }
}

/**
 * No browser on this machine: SSH sessions, CI, and Linux without a display.
 * The loopback callback cannot reach them, so they log in with a code.
 */
fn is_headless() -> bool {
    let set = |k: &str| std::env::var_os(k).map(|v| !v.is_empty()).unwrap_or(false);
    if set("SSH_CONNECTION") || set("SSH_TTY") || set("CI") {
        return true;
    }
    cfg!(target_os = "linux") && !set("DISPLAY") && !set("WAYLAND_DISPLAY")
}

/** Device-code login: approve a short code from any browser that is signed in. */
fn device_login() -> R<Value> {
    let res = api_fetch("/v1/auth/device", Opts::get().method("POST").no_token())?;
    let start = read_json(&res.body);
    let device_code = start
        .get("deviceCode")
        .and_then(Value::as_str)
        .unwrap_or("");
    let user_code = start.get("userCode").and_then(Value::as_str).unwrap_or("");
    if !res.ok() || device_code.is_empty() {
        return err(start
            .get("hint")
            .or_else(|| start.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("login failed ({})", res.status)));
    }
    let uri = start
        .get("verificationUri")
        .and_then(Value::as_str)
        .unwrap_or("");
    let full = start
        .get("verificationUriComplete")
        .and_then(Value::as_str)
        .unwrap_or(uri);
    let interval = start
        .get("interval")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .max(1);
    let expires = start
        .get("expiresIn")
        .and_then(Value::as_u64)
        .unwrap_or(600);
    say(&format!("On any device, open: {full}"));
    say(&format!("Code: {user_code}  (or open {uri} and type it)"));
    note("Waiting for approval…");

    let deadline = Instant::now() + Duration::from_secs(expires);
    loop {
        if Instant::now() >= deadline {
            return err("The code expired. Run: aft login");
        }
        std::thread::sleep(Duration::from_secs(interval));
        let res = api_fetch(
            "/v1/auth/device/token",
            Opts::get()
                .method("POST")
                .json(json!({ "deviceCode": device_code }))
                .no_token(),
        )?;
        let body = read_json(&res.body);
        if res.ok() {
            return Ok(body);
        }
        match body.get("error").and_then(Value::as_str) {
            Some("authorization_pending") => continue,
            Some("expired_token") => return err("The code expired. Run: aft login"),
            _ => return err(format!("login failed ({})", res.status)),
        }
    }
}

fn browser_login() -> R<Value> {
    let state = random_state();
    let code = login_loop(&state)?;
    let res = api_fetch(
        "/v1/auth/cli/exchange",
        Opts::get()
            .method("POST")
            .json(json!({ "code": code, "state": state }))
            .no_token(),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("exchange failed ({})", res.status)));
    }
    Ok(body)
}

pub fn cmd_login(args: &[String]) -> R<()> {
    let has = |f: &str| args.iter().any(|a| a == f);
    let device = has("--device") || (!has("--browser") && is_headless());
    let body = if device {
        device_login()?
    } else {
        browser_login()?
    };
    let token = body.get("token").and_then(Value::as_str).unwrap_or("");
    if token.is_empty() {
        return err("login failed: no token");
    }
    let email = body.get("email").and_then(Value::as_str);
    let expires_at = body.get("expiresAt").and_then(Value::as_str);
    save_credentials(token, email, expires_at)?;
    ok(&format!("Logged in as {}", email.unwrap_or("unknown")));
    println!("{}", email.unwrap_or("ok"));
    claim_cwd_site()?;
    Ok(())
}

fn claim_cwd_site() -> R<()> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let state = match load_state(&cwd) {
        Some(s) => s,
        None => return Ok(()),
    };
    let edit_token = match state.edit_token {
        Some(t) => t,
        None => return Ok(()),
    };
    let res = api_fetch(
        "/v1/claim/session",
        Opts::get()
            .method("POST")
            .json(json!({ "slug": state.slug, "editToken": edit_token })),
    )?;
    let claim = read_json(&res.body);
    if res.ok() {
        if !claim
            .get("already")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            ok(&format!("Claimed {}. URL lasts.", state.slug));
        }
        return Ok(());
    }
    if claim.get("error").and_then(Value::as_str) == Some("already_claimed") {
        note(&format!(
            "{} is already claimed by someone else.",
            state.slug
        ));
    }
    Ok(())
}

/** Print this folder's claim link again (and when it expires). */
pub fn cmd_claim_link() -> R<()> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let state = match load_state(&cwd) {
        Some(s) => s,
        None => return err("No aft site in this folder. Deploy first: aft deploy"),
    };
    let edit_token = match state.edit_token {
        Some(t) => t,
        None => {
            ok(&format!(
                "{} is already yours. Nothing to claim.",
                state.slug
            ));
            return Ok(());
        }
    };
    let res = api_fetch(
        "/v1/claim/link",
        Opts::get()
            .method("POST")
            .json(json!({ "slug": state.slug, "editToken": edit_token }))
            .no_token(),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("could not get the claim link ({})", res.status)));
    }
    if body.get("owned").and_then(Value::as_bool).unwrap_or(false) {
        ok(&format!("{} is already claimed.", state.slug));
        return Ok(());
    }
    let url = body.get("claimUrl").and_then(Value::as_str).unwrap_or("");
    if let Some(e) = body.get("expiresAt").and_then(Value::as_str) {
        note(&format!(
            "Claim before {e} or the site is deleted. Don't share this link."
        ));
    }
    println!("{url}");
    Ok(())
}

pub fn cmd_logout() -> R<()> {
    clear_credentials();
    ok("Logged out.");
    Ok(())
}

pub fn cmd_whoami() -> R<()> {
    let has_env = std::env::var("AFT_TOKEN")
        .map(|t| !t.is_empty())
        .unwrap_or(false);
    let has_creds = load_credentials()
        .and_then(|c| {
            c.get("token")
                .and_then(Value::as_str)
                .map(|s| !s.is_empty())
        })
        .unwrap_or(false);
    if !has_env && !has_creds {
        return err("Not logged in. Run: aft login");
    }
    let res = api_fetch("/v1/me", Opts::get())?;
    let body = read_json(&res.body);
    if !res.ok() {
        return err(body
            .get("error")
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("unauthorized ({})", res.status)));
    }
    let who = body
        .get("email")
        .and_then(Value::as_str)
        .or_else(|| body.get("id").and_then(Value::as_str))
        .unwrap_or("");
    println!("{who}");
    Ok(())
}
