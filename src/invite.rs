/** aft invite — viewer and collaborator invites (requires login + a claimed site you own). */
use crate::api::{api_fetch, read_json, Opts};
use crate::err::{err, CliError, R};
use crate::project::{require_login, resolve_project};
use crate::ui::{ebold, edim, note, ok};
use crate::util::{pad_to, urlencode};
use serde_json::{json, Value};

const USAGE: &str = "Usage:
  aft invite <email> [view|edit|admin]   Invite someone (default: view)
  aft invite list                        Pending invites and people with access
  aft invite revoke <email|id>           Revoke a pending invite

view is free. edit and admin are collaborators, part of Team.";

enum Action {
    Help,
    List,
    Add { email: String, role: String },
    Revoke { who: String },
}

pub fn cmd_invite(args: &[String]) -> R<()> {
    let action = parse_args(args)?;
    if matches!(action, Action::Help) {
        println!("{USAGE}");
        return Ok(());
    }
    require_login()?;
    let slug = resolve_project(None)?.slug;
    match action {
        Action::List => list(&slug),
        Action::Add { email, role } => add(&slug, &email, &role),
        Action::Revoke { who } => revoke(&slug, &who),
        Action::Help => Ok(()),
    }
}

/** Pure: parsing and validation never touch auth or the network. */
fn parse_args(args: &[String]) -> R<Action> {
    let first = args.first().map(|s| s.trim()).unwrap_or("");
    match first {
        "" => Ok(Action::List),
        "-h" | "--help" | "help" => Ok(Action::Help),
        "list" | "ls" => Ok(Action::List),
        "revoke" | "rm" | "remove" => {
            let who = args.get(1).map(|s| s.trim()).unwrap_or("");
            if who.is_empty() {
                return err("usage: aft invite revoke <email|id>");
            }
            Ok(Action::Revoke {
                who: who.to_string(),
            })
        }
        email => {
            if !is_email(email) {
                return err(format!("Not an email: {email}\n\n{USAGE}"));
            }
            let role = match args.get(1) {
                Some(raw) => parse_role(raw)?,
                None => "view".to_string(),
            };
            Ok(Action::Add {
                email: email.to_string(),
                role,
            })
        }
    }
}

fn parse_role(raw: &str) -> R<String> {
    match raw.trim().to_lowercase().as_str() {
        "view" | "viewer" => Ok("view".into()),
        "edit" | "editor" => Ok("edit".into()),
        "admin" => Ok("admin".into()),
        _ => err("role must be view, edit or admin"),
    }
}

fn is_email(s: &str) -> bool {
    if s.chars().any(char::is_whitespace) {
        return false;
    }
    match s.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        None => false,
    }
}

fn list(slug: &str) -> R<()> {
    let members = get(&format!("/v1/sites/{}/members", urlencode(slug)))?;
    let invites = get(&format!("/v1/sites/{}/invites", urlencode(slug)))?;
    let people = array(&members, "members");
    let pending = array(&invites, "invites");

    if people.is_empty() && pending.is_empty() {
        note(&format!("No one else on {slug}.aft.page yet."));
        note("Invite someone: aft invite name@company.com");
        return Ok(());
    }

    if !people.is_empty() {
        eprintln!("{}", ebold("With access"));
        for m in &people {
            println!(
                "  {} {}",
                pad_to(str_of(m, "email"), 32),
                role_label(str_of(m, "role"))
            );
        }
    }
    if !pending.is_empty() {
        if !people.is_empty() {
            println!();
        }
        eprintln!("{}", ebold("Pending invites"));
        for i in &pending {
            println!(
                "  {} {} {}",
                pad_to(str_of(i, "email"), 32),
                pad_to(role_label(str_of(i, "role")), 12),
                edim(&format!("expires {}", day(str_of(i, "expiresAt"))))
            );
        }
    }
    Ok(())
}

fn add(slug: &str, email: &str, role: &str) -> R<()> {
    let res = api_fetch(
        &format!("/v1/sites/{}/invites", urlencode(slug)),
        Opts::get()
            .method("POST")
            .json(json!({ "email": email, "role": role })),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        return Err(failure(res.status, &body));
    }
    ok(&format!(
        "Invited {email} as {} to {slug}.aft.page",
        role_label(role)
    ));
    note("They get an email from aft. The link lasts 7 days and needs that address to sign in.");
    Ok(())
}

fn revoke(slug: &str, who: &str) -> R<()> {
    let invites = get(&format!("/v1/sites/{}/invites", urlencode(slug)))?;
    let pending = array(&invites, "invites");
    let found = pending.iter().find(|i| matches_invite(i, who)).cloned();

    let Some(invite) = found else {
        let members = get(&format!("/v1/sites/{}/members", urlencode(slug)))?;
        let accepted = array(&members, "members")
            .iter()
            .any(|m| str_of(m, "email").eq_ignore_ascii_case(who));
        if accepted {
            return err(format!(
                "{who} already accepted — remove them on the access page:\nhttps://aft.page/project/?slug={slug}&tab=access"
            ));
        }
        return err(format!("No pending invite for {who}. Run: aft invite list"));
    };

    let id = str_of(&invite, "id");
    let email = str_of(&invite, "email");
    let res = api_fetch(
        &format!("/v1/sites/{}/invites/{}", urlencode(slug), urlencode(id)),
        Opts::get().method("DELETE"),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        return Err(failure(res.status, &body));
    }
    ok(&format!(
        "Revoked invite for {}",
        if email.is_empty() { who } else { email }
    ));
    Ok(())
}

fn get(path: &str) -> R<Value> {
    let res = api_fetch(path, Opts::get())?;
    let body = read_json(&res.body);
    if !res.ok() {
        return Err(failure(res.status, &body));
    }
    Ok(body)
}

fn failure(status: u16, body: &Value) -> CliError {
    if status == 401 || status == 403 {
        return CliError::new(
            "Invites need a claimed site you own.\nClaim it on the live URL, then: aft login",
        );
    }
    CliError::new(
        body.get("hint")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("invite failed ({status})")),
    )
}

fn matches_invite(invite: &Value, who: &str) -> bool {
    str_of(invite, "id") == who || str_of(invite, "email").eq_ignore_ascii_case(who)
}

fn array(body: &Value, key: &str) -> Vec<Value> {
    body.get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn role_label(role: &str) -> &str {
    match role {
        "view" => "viewer",
        "edit" => "editor",
        other => other,
    }
}

/** ISO timestamp → the calendar day, which is all an expiry needs. */
fn day(iso: &str) -> &str {
    iso.get(..10).unwrap_or(iso)
}
