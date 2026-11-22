/** aft domain(s) — custom domains. List is account-wide by default. */
use crate::api::{api_fetch, read_json, Opts};
use crate::err::{err, R};
use crate::project::{require_login, resolve_project};
use crate::ui::{ebold, edim, note, ok, say};
use crate::util::urlencode;
use serde_json::{json, Value};

pub fn cmd_domains(args: &[String]) -> R<()> {
    let flags: Vec<String> = args
        .iter()
        .filter(|a| a.starts_with("--"))
        .cloned()
        .collect();
    let positional: Vec<String> = args
        .iter()
        .filter(|a| !a.starts_with("--"))
        .cloned()
        .collect();
    let mut sub = positional.first().cloned();
    let mut rest: Vec<String> = positional.iter().skip(1).cloned().collect();

    let wants_help = flags.iter().any(|f| f == "--help");
    if wants_help || matches!(sub.as_deref(), Some("-h") | Some("--help") | Some("help")) {
        println!("Usage:\n  aft domains [--pending|--active|--error|--here]\n  aft domain add app.example.com\n  aft domain refresh app.example.com\n  aft domain remove app.example.com\n  aft domain request-access\n\nList shows every domain on your account (pending + active). Filter with flags.\nAdd/remove/refresh use this project (aft.json / .aft/state.json).\n\nOne custom domain per account is free — no approval. request-access asks for more.\n\nRequires aft login.");
        return Ok(());
    }

    // Shortcut: `aft domain app.example.com` → `aft domain add app.example.com`
    const KNOWN: &[&str] = &[
        "list",
        "ls",
        "add",
        "refresh",
        "remove",
        "rm",
        "delete",
        "request-access",
    ];
    if let Some(s) = sub.clone() {
        if !KNOWN.contains(&s.as_str()) && rest.is_empty() && s.contains('.') {
            rest = vec![s.clone()];
            sub = Some("add".into());
        }
    }

    require_login()?;

    match sub.as_deref() {
        None | Some("list") | Some("ls") => list_all_domains(&flags),
        Some("add") => {
            let p = resolve_project(None)?;
            add_domain(&p.slug, rest.first().map(|s| s.as_str()))
        }
        Some("refresh") => {
            let p = resolve_project(None)?;
            refresh_domain(&p.slug, rest.first().map(|s| s.as_str()))
        }
        Some("remove") | Some("rm") | Some("delete") => {
            let p = resolve_project(None)?;
            remove_domain(&p.slug, rest.first().map(|s| s.as_str()))
        }
        Some("request-access") => {
            let p = resolve_project(None)?;
            request_access(&p.slug)
        }
        Some(other) => err(format!(
            "Unknown aft domain command: {other}\nRun: aft domain --help"
        )),
    }
}

fn list_flags(args: &[String]) -> (Option<&'static str>, bool) {
    let has = |f: &str| args.iter().any(|a| a == f);
    let status = if has("--pending") {
        Some("pending")
    } else if has("--active") {
        Some("active")
    } else if has("--error") {
        Some("error")
    } else {
        None
    };
    (status, has("--here"))
}

fn list_all_domains(args: &[String]) -> R<()> {
    let (status, here) = list_flags(args);
    let mut q: Vec<String> = Vec::new();
    if let Some(s) = status {
        q.push(format!("status={s}"));
    }

    let mut here_slug: Option<String> = None;
    if here {
        match resolve_project(None) {
            Ok(p) => {
                here_slug = Some(p.slug.clone());
                q.push(format!("slug={}", urlencode(&p.slug)));
            }
            Err(_) => return err("No project here. Run from a deployed folder, or drop --here."),
        }
    }

    let path = format!(
        "/v1/me/domains{}",
        if q.is_empty() {
            String::new()
        } else {
            format!("?{}", q.join("&"))
        }
    );
    let res = api_fetch(&path, Opts::get())?;
    let body = read_json(&res.body);
    if !res.ok() {
        hint_domain_auth(res.status);
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("domains failed ({})", res.status)));
    }

    let domains = body
        .get("domains")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let cname = body
        .get("cname")
        .and_then(Value::as_str)
        .unwrap_or("cname.aft.page")
        .to_string();
    let access = body
        .get("access")
        .and_then(Value::as_str)
        .unwrap_or("none")
        .to_string();
    let allowance = body.get("allowance").cloned();

    if domains.is_empty() {
        if let Some(slug) = &here_slug {
            note(&format!("No custom domains on {slug}.aft.page"));
        } else {
            note("No custom domains yet.");
        }
        let free_remaining = allowance
            .as_ref()
            .and_then(|a| a.get("freeRemaining"))
            .and_then(Value::as_i64);
        let can_add = access == "approved"
            || free_remaining
                .map(|n| n > 0)
                .unwrap_or(access != "approved");
        if can_add {
            note("Add one: aft domain add app.example.com");
        } else {
            note("Your free domain is in use. Request more: aft domain request-access");
        }
        return Ok(());
    }

    let title = match &here_slug {
        Some(slug) => format!("{} domains", ebold(slug)),
        None => ebold(&format!("Domains ({})", domains.len())),
    };
    say(&title);

    for d in &domains {
        let phase = domain_phase(d);
        let detail = phase_detail(d);
        let project = match &here_slug {
            Some(_) => String::new(),
            None => format!(
                "  {}",
                edim(d.get("slug").and_then(Value::as_str).unwrap_or(""))
            ),
        };
        println!(
            "  {}  {}{}{}",
            d.get("hostname").and_then(Value::as_str).unwrap_or(""),
            phase,
            if detail.is_empty() {
                String::new()
            } else {
                format!(" {}", edim(&detail))
            },
            project
        );
        if needs_dns(d) || is_early(d) {
            print_records(d, "    ", &cname);
        }
    }
    Ok(())
}

fn add_domain(slug: &str, hostname: Option<&str>) -> R<()> {
    let hostname = hostname.unwrap_or("").trim();
    if hostname.is_empty() {
        return err("usage: aft domain add app.example.com");
    }
    let res = api_fetch(
        &format!("/v1/sites/{}/domains", urlencode(slug)),
        Opts::get()
            .method("POST")
            .json(json!({ "hostname": hostname })),
    )?;
    let body = read_json(&res.body);
    let domain = body.get("domain").cloned();
    if !res.ok() || domain.is_none() {
        if body.get("error").and_then(Value::as_str) == Some("limit") {
            note("One custom domain per account is free; that one is already attached.");
            note("Request more: aft domain request-access");
            return Ok(());
        }
        hint_domain_auth(res.status);
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("domain add failed ({})", res.status)));
    }
    print_domain_added(&domain.unwrap());
    Ok(())
}

fn refresh_domain(slug: &str, hostname: Option<&str>) -> R<()> {
    let hostname = hostname.unwrap_or("").trim();
    if hostname.is_empty() {
        return err("usage: aft domain refresh app.example.com");
    }
    let res = api_fetch(
        &format!(
            "/v1/sites/{}/domains/{}",
            urlencode(slug),
            urlencode(hostname)
        ),
        Opts::get().method("POST"),
    )?;
    let body = read_json(&res.body);
    let domain = body.get("domain").cloned();
    if !res.ok() || domain.is_none() {
        hint_domain_auth(res.status);
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("domain refresh failed ({})", res.status)));
    }
    print_domain_added(&domain.unwrap());
    Ok(())
}

fn remove_domain(slug: &str, hostname: Option<&str>) -> R<()> {
    let hostname = hostname.unwrap_or("").trim();
    if hostname.is_empty() {
        return err("usage: aft domain remove app.example.com");
    }
    let res = api_fetch(
        &format!(
            "/v1/sites/{}/domains/{}",
            urlencode(slug),
            urlencode(hostname)
        ),
        Opts::get().method("DELETE"),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        hint_domain_auth(res.status);
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("domain remove failed ({})", res.status)));
    }
    ok(&format!("Removed {hostname}"));
    Ok(())
}

fn request_access(slug: &str) -> R<()> {
    let res = api_fetch(
        &format!("/v1/sites/{}/domains/access", urlencode(slug)),
        Opts::get().method("POST"),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        hint_domain_auth(res.status);
        return err(body
            .get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("domain access failed ({})", res.status)));
    }
    if body.get("access").and_then(Value::as_str) == Some("approved") {
        ok("This account can already add more than one custom domain.");
        note("Add one: aft domain add app.example.com");
        return Ok(());
    }
    ok("Requested more custom domains.");
    note("One per account is already free: aft domain add app.example.com");
    Ok(())
}

fn print_domain_added(domain: &Value) {
    let phase = domain_phase(domain);
    ok(&format!(
        "{} ({phase})",
        domain.get("hostname").and_then(Value::as_str).unwrap_or("")
    ));
    let active = domain.get("status").and_then(Value::as_str) == Some("active");
    if active && !is_early(domain) {
        return;
    }
    if needs_dns(domain) || is_early(domain) {
        print_records(domain, "", "cname.aft.page");
        if is_early(domain) {
            note("Your site keeps running where it is. Add the TXT records now; switch the CNAME once this says active, with no downtime.");
            if active {
                return;
            }
        }
        note(&format!(
            "After DNS is live, run: aft domain refresh {}",
            domain.get("hostname").and_then(Value::as_str).unwrap_or("")
        ));
        return;
    }
    note(&format!(
        "Still going. Check again: aft domain refresh {}",
        domain.get("hostname").and_then(Value::as_str).unwrap_or("")
    ));
}

/** Human status — matches dashboard domainMeta; no raw SSL enums. */
pub fn domain_phase(d: &Value) -> String {
    let status = d.get("status").and_then(Value::as_str).unwrap_or("");
    if status == "active" {
        return "active".into();
    }
    if status == "error" {
        return "error".into();
    }
    let ssl = d
        .get("sslStatus")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    if ssl == "pending_validation" || ssl == "initializing" {
        return "issuing certificate".into();
    }
    if ssl == "pending_issuance" || ssl == "pending_deployment" {
        return "installing HTTPS".into();
    }
    if d.get("cfId").is_some() && !d.get("cfId").unwrap().is_null() {
        return "waiting on certificate".into();
    }
    "waiting for DNS".into()
}

/** Attached before its DNS moved: Cloudflare validates it by TXT, CNAME comes last. */
fn is_early(d: &Value) -> bool {
    d.get("sslTxtName")
        .and_then(Value::as_str)
        .map(|s| !s.is_empty())
        .unwrap_or(false)
}

/** The DNS records to add: ownership TXT, certificate TXT (early attach), CNAME. */
fn print_records(d: &Value, indent: &str, fallback_cname: &str) {
    let host = d.get("hostname").and_then(Value::as_str).unwrap_or("");
    for (name, value) in [("txtName", "txtValue"), ("sslTxtName", "sslTxtValue")] {
        if let (Some(tn), Some(tv)) = (
            d.get(name).and_then(Value::as_str),
            d.get(value).and_then(Value::as_str),
        ) {
            println!("{indent}TXT   {tn} = {tv}");
        }
    }
    let cname = d
        .get("cname")
        .and_then(Value::as_str)
        .unwrap_or(fallback_cname);
    let when = if is_early(d) {
        "  (last, to switch)"
    } else {
        ""
    };
    println!("{indent}CNAME {host} -> {cname}{when}");
}

/** Show TXT/CNAME until validation has moved past DNS. */
pub fn needs_dns(d: &Value) -> bool {
    if d.get("status").and_then(Value::as_str) == Some("active") {
        return false;
    }
    let ssl = d
        .get("sslStatus")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    if ssl == "pending_issuance" || ssl == "pending_deployment" || ssl == "active" {
        return false;
    }
    true
}

fn phase_detail(d: &Value) -> String {
    let status = d.get("status").and_then(Value::as_str).unwrap_or("");
    if status == "active" || status == "error" {
        return String::new();
    }
    let err = d.get("error").and_then(Value::as_str).unwrap_or("");
    if !err.is_empty() && !err.to_lowercase().contains("cname") {
        return err.to_string();
    }
    String::new()
}

fn hint_domain_auth(status: u16) {
    if status == 401 || status == 403 {
        note("Domains need a claimed site you own.");
        note("Claim on the live URL, then: aft login");
    }
}
