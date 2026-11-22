/** Entry point + banner + help + dispatch (mirrors index.js). */
use crate::err::{CliError, R};
use crate::{
    analytics, auth, clone, deploy, domains, env, init, invite, logs, migrate, open, plugins,
    rename, rollback, sites, ui, update, version, visibility,
};
use serde_json::{json, Value};

fn banner() -> String {
    format!(
        "{} — hosted {} CLI (v{})\n{}",
        ui::bold("aft"),
        ui::cyan("aft.page"),
        version::local_version(),
        ui::dim("This is the hosted cloud CLI, not the separate self-hosted deployer.")
    )
}

fn help() -> String {
    let v = version::local_version();
    let mut s = String::new();
    s.push_str(&format!(
        "{} — ship a live URL {}\n",
        ui::bold("aft"),
        ui::dim(&format!("(v{v})"))
    ));
    s.push_str(&format!(
        "{}\n\n",
        ui::dim("Hosted aft.page CLI, not the separate self-hosted deployer.")
    ));
    s.push_str(&format!("{}\n", ui::bold("No login")));
    s.push_str("  aft deploy [dir]              Detect → build → URL (--verbose for full logs)\n");
    s.push_str("  aft deploy --check [dir]      Preflight JSON (no upload)\n");
    s.push_str("  aft claim-link                Print this folder's claim link again\n");
    s.push_str(
        "  aft login [--device]          Sign in (a code to approve when there's no browser)\n",
    );
    s.push_str("  aft version                   Print CLI version\n");
    s.push_str(
        "  aft init                      Write aft.json (detect + confirm; also on first deploy)\n",
    );
    s.push_str("  aft update                    Reinstall latest CLI from aft.page\n\n");
    s.push_str(&format!(
        "{} {}\n",
        ui::bold("Requires"),
        ui::cyan("aft login")
    ));
    s.push_str("  aft sites                     List your projects\n");
    s.push_str("  aft open                      Open this project's live URL\n");
    s.push_str("  aft rename <slug>             Change the site URL\n");
    s.push_str("  aft domains                   List all custom domains (pending + active)\n");
    s.push_str("  aft domain add <host>         Add a custom domain to this project\n");
    s.push_str("  aft domain remove <host>      Detach a custom domain from this project\n");
    s.push_str("  aft env list|set|unset        Secrets (same as project UI)\n");
    s.push_str("  aft migrate vercel            Copy Vercel env → aft secrets\n");
    s.push_str("  aft visibility public|private Who can open the live site\n");
    s.push_str(
        "  aft invite <email> [role]     Invite a viewer or collaborator (aft invite list)\n",
    );
    s.push_str(
        "  aft logs [n]                  Recent errors, API calls and page loads (7 days)\n",
    );
    s.push_str(
        "  aft rollback                  List versions (v1, v2…) with commit, door and label\n",
    );
    s.push_str("  aft rollback v<N>             Roll back to a prior version (or a deploy id)\n");
    s.push_str("  aft promote v<N>              Make a held preview version live\n");
    s.push_str(
        "  aft clone [slug] [dir]        Clone a site's versions with git (one commit each)\n",
    );
    s.push_str("  aft whoami / logout\n");
    s.push_str("  aft plugins add               Install Agent Plugin\n\n");
    s.push_str(&format!(
        "{}\n",
        ui::dim("Ship → aft login claims this folder’s site → manage like the dashboard.")
    ));
    s
}

pub fn dispatch(cmd: Option<&str>, args: &[String]) -> R<()> {
    match cmd {
        Some("login") => auth::cmd_login(args),
        Some("claim-link") => auth::cmd_claim_link(),
        Some("logout") => auth::cmd_logout(),
        Some("whoami") => auth::cmd_whoami(),
        Some("sites") | Some("ls") => sites::cmd_sites(),
        Some("deploy") => deploy::cmd_deploy(args),
        Some("domain") => domains::cmd_domains(args),
        Some("domains") => {
            let mut a = vec!["list".to_string()];
            a.extend_from_slice(args);
            domains::cmd_domains(&a)
        }
        Some("init") => init::cmd_init(),
        Some("update") => update::cmd_update(args),
        Some("migrate") => migrate::cmd_migrate(args),
        Some("open") => open::cmd_open(),
        Some("rollback") => rollback::cmd_rollback(args, "rollback"),
        Some("promote") => rollback::cmd_rollback(args, "promote"),
        Some("clone") => clone::cmd_clone(args),
        Some("rename") => rename::cmd_rename(args),
        Some("env") | Some("secrets") => env::cmd_env(args),
        Some("visibility") | Some("vis") => visibility::cmd_visibility(args),
        Some("invite") => invite::cmd_invite(args),
        Some("invites") => invite::cmd_invite(&["list".to_string()]),
        Some("logs") => logs::cmd_logs(args),
        Some("plugins") => plugins::cmd_plugins(args),
        Some("version") => {
            println!("{}", version::local_version());
            Ok(())
        }
        Some("-h") | Some("--help") | Some("help") | None => {
            println!("{}", help());
            Ok(())
        }
        Some(other) => {
            ui::fail(&format!("Unknown command: {other}"));
            if let Some(newer) = update::newer_version_now() {
                ui::note(&format!(
                    "CLI {} is behind {newer}, which may have it. Run: aft update",
                    version::local_version()
                ));
                return Err(CliError::printed(1));
            }
            println!("{}", help());
            Err(CliError::printed(1))
        }
    }
}

pub fn run() -> i32 {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let no_banner = argv.iter().any(|a| a == "--no-banner" || a == "-q")
        || std::env::var("AFT_NO_BANNER")
            .map(|v| v == "1")
            .unwrap_or(false);
    let rest: Vec<String> = argv
        .iter()
        .filter(|a| *a != "--no-banner" && *a != "-q")
        .cloned()
        .collect();
    let cmd = rest.first().map(|s| s.as_str());
    let args: Vec<String> = rest.iter().skip(1).cloned().collect();

    if !no_banner {
        ui::note(&banner());
    }

    let skip_update = matches!(
        cmd,
        Some("update") | Some("help") | Some("-h") | Some("--help") | None
    );
    if !skip_update {
        if let Err(e) = analytics::ensure_analytics_consent() {
            ui::fail(&e.message);
            return e.exit;
        }
        update::maybe_check_updates(false);
        let tracked = match cmd {
            Some("ls") => "sites",
            Some("vis") => "visibility",
            Some("secrets") => "env",
            Some(other) => other,
            None => "",
        };
        analytics::maybe_track_command(tracked);
    }

    match dispatch(cmd, &args) {
        Ok(()) => 0,
        Err(e) => {
            if !e.printed {
                ui::fail(&e.message);
            }
            if !e.printed && args.iter().any(|a| a == "--json") {
                let (error, fix) = match e.message.split_once("\nFix: ") {
                    Some((a, b)) => (a.to_string(), Some(b.to_string())),
                    None => (e.message.clone(), None),
                };
                let mut m = serde_json::Map::new();
                m.insert("ok".into(), json!(false));
                m.insert("error".into(), json!(error));
                if let Some(f) = fix {
                    m.insert("fix".into(), json!(f));
                }
                println!("{}", Value::Object(m));
            }
            e.exit
        }
    }
}
