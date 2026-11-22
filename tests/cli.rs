/** Binary-level checks: help/version output, flag guards, and the pre-upload build rule. */
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_aft")
}

fn run_aft(cwd: &Path, envs: &[(&str, &str)], args: &[&str]) -> Output {
    let mut c = Command::new(bin());
    c.args(args).current_dir(cwd);
    c.env("AFT_NO_ANALYTICS", "1");
    c.env("AFT_NO_UPDATE", "1");
    c.env("CI", "1");
    for (k, v) in envs {
        c.env(k, v);
    }
    c.output().expect("spawn aft")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).to_string()
}
fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).to_string()
}

fn mkdtemp(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "{prefix}-{}-{}",
        std::process::id(),
        aft::util::now_unix_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, content: &str) {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(path, content).unwrap();
}

const VERSION: &str = "0.4.8";

#[test]
fn help_lists_every_surface() {
    let cwd = std::env::temp_dir();
    let out = run_aft(&cwd, &[], &["--help"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let h = stdout(&out);
    for needle in [
        "aft deploy",
        "No login",
        "aft login",
        "aft rename",
        "aft env",
        "aft visibility",
        "aft invite",
        "aft sites",
        "aft rollback",
        "aft update",
        "aft migrate vercel",
        "aft domains",
        "--check",
        "--verbose",
        "aft version",
    ] {
        assert!(h.contains(needle), "help missing {needle:?}\n{h}");
    }
    assert!(h.contains(&format!("v{VERSION}")), "help missing version");
}

#[test]
fn version_and_banner() {
    let cwd = std::env::temp_dir();
    let out = run_aft(&cwd, &[], &["version"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), VERSION);
    let e = stderr(&out);
    assert!(e.contains("aft.page"), "{e}");
    assert!(e.contains("hosted"), "{e}");

    let quiet = run_aft(&cwd, &[], &["--no-banner", "version"]);
    assert!(quiet.status.success());
    assert!(
        !stderr(&quiet).contains("aft.page CLI"),
        "{}",
        stderr(&quiet)
    );
}

#[test]
fn deploy_help_never_deploys() {
    let cwd = std::env::temp_dir();
    for flag in ["--help", "-h"] {
        let out = run_aft(&cwd, &[], &["deploy", flag]);
        assert!(out.status.success(), "{}", stderr(&out));
        let h = stdout(&out);
        assert!(h.contains("aft deploy"), "{h}");
        assert!(!h.contains("Deploying 1 file"), "{h}");
    }
    let expires = run_aft(&cwd, &[], &["deploy", "--help", "--expires", "1h"]);
    assert!(expires.status.success());
    assert!(stdout(&expires).contains("--expires"));

    let domain = run_aft(&cwd, &[], &["domain", "--help"]);
    assert!(domain.status.success());
    let dh = stdout(&domain);
    assert!(dh.contains("aft domain add"), "{dh}");
    assert!(dh.contains("request-access"), "{dh}");
}

#[test]
fn env_requires_login() {
    let tmp = mkdtemp("aft-env");
    let out = run_aft(
        &tmp,
        &[
            ("AFT_TOKEN", ""),
            ("AFT_CREDENTIALS", "/definitely/missing/credentials.json"),
        ],
        &["env", "list"],
    );
    assert!(!out.status.success());
    let all = format!("{}{}", stdout(&out), stderr(&out));
    assert!(
        all.contains("Not logged in")
            || all.contains("aft login")
            || all.contains("No project slug"),
        "{all}"
    );
}

#[test]
fn invite_validates_before_auth_or_network() {
    let tmp = mkdtemp("aft-invite");
    let no_creds: &[(&str, &str)] = &[
        ("AFT_TOKEN", ""),
        ("AFT_CREDENTIALS", "/definitely/missing/credentials.json"),
    ];

    let help = run_aft(&tmp, no_creds, &["invite", "--help"]);
    assert!(help.status.success(), "{}", stderr(&help));
    let h = stdout(&help);
    assert!(h.contains("aft invite revoke"), "{h}");
    assert!(h.contains("part of Team"), "{h}");

    let role = run_aft(&tmp, no_creds, &["invite", "amit@example.com", "owner"]);
    assert!(!role.status.success());
    let all = format!("{}{}", stdout(&role), stderr(&role));
    assert!(all.contains("role must be view, edit or admin"), "{all}");
    assert!(!all.contains("Not logged in"), "must not reach auth: {all}");

    let email = run_aft(&tmp, no_creds, &["invite", "amit"]);
    assert!(!email.status.success());
    assert!(
        format!("{}{}", stdout(&email), stderr(&email)).contains("Not an email: amit"),
        "{}",
        stderr(&email)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn unknown_flag_stops_before_upload() {
    let tmp = mkdtemp("aft-flag");
    write(&tmp.join("index.html"), "<h1>x</h1>");
    let out = run_aft(
        &tmp,
        &[
            ("AFT_API", "http://127.0.0.1:9"),
            ("AFT_PREFLIGHT", "0"),
            ("AFT_TOKEN", ""),
        ],
        &["deploy", "--no-banner", "--bogus"],
    );
    assert!(!out.status.success());
    assert!(format!("{}{}", stdout(&out), stderr(&out)).contains("Unknown flag: --bogus"));
    assert!(
        !tmp.join("aft.json").exists(),
        "aft.json must not be written"
    );
}

#[test]
fn deploy_check_prints_json() {
    let tmp = mkdtemp("aft-check");
    write(&tmp.join("index.html"), "<h1>ok</h1>");
    let out = run_aft(
        &tmp,
        &[("AFT_PREFLIGHT", "0"), ("AFT_TOKEN", "")],
        &["deploy", "--no-banner", "--check"],
    );
    assert!(out.status.success(), "{}{}", stdout(&out), stderr(&out));
    let parsed: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("advice json");
    assert_eq!(parsed.get("ok").and_then(|v| v.as_bool()), Some(true));
}

#[test]
fn declared_build_replaces_stale_output() {
    let tmp = mkdtemp("aft-build");
    write(&tmp.join("out/index.html"), "<h1>stale</h1>");
    write(
        &tmp.join("package.json"),
        &serde_json::json!({ "name": "built", "scripts": { "build": "true" } }).to_string(),
    );
    write(
        &tmp.join("aft.json"),
        &serde_json::json!({ "name": "built", "runtime": "static", "build": "printf '<h1>fresh</h1>' > out/index.html" }).to_string(),
    );
    let envs: &[(&str, &str)] = &[
        ("AFT_API", "http://127.0.0.1:9"),
        ("AFT_PREFLIGHT", "0"),
        ("AFT_TOKEN", ""),
    ];

    // --prebuilt keeps the stale output.
    run_aft(&tmp, envs, &["deploy", "--no-banner", "--prebuilt"]);
    assert_eq!(
        std::fs::read_to_string(tmp.join("out/index.html")).unwrap(),
        "<h1>stale</h1>"
    );

    // A declared aft.json build runs before upload.
    run_aft(&tmp, envs, &["deploy", "--no-banner"]);
    assert_eq!(
        std::fs::read_to_string(tmp.join("out/index.html")).unwrap(),
        "<h1>fresh</h1>"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
