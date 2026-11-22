/** Terminal styling — no deps, quiet when not a TTY. Mirrors ui.js. */
use crate::err::{CliError, R};
use crate::util::now_unix_ms;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn wrap(enabled: bool, code: &str, s: &str) -> String {
    if enabled {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn bold(s: &str) -> String {
    wrap(std::io::stdout().is_terminal(), "1", s)
}
pub fn dim(s: &str) -> String {
    wrap(std::io::stdout().is_terminal(), "2", s)
}
pub fn green(s: &str) -> String {
    wrap(std::io::stdout().is_terminal(), "32", s)
}
pub fn cyan(s: &str) -> String {
    wrap(std::io::stdout().is_terminal(), "36", s)
}
pub fn yellow(s: &str) -> String {
    wrap(std::io::stdout().is_terminal(), "33", s)
}

pub fn ebold(s: &str) -> String {
    wrap(std::io::stderr().is_terminal(), "1", s)
}
pub fn edim(s: &str) -> String {
    wrap(std::io::stderr().is_terminal(), "2", s)
}
pub fn egreen(s: &str) -> String {
    wrap(std::io::stderr().is_terminal(), "32", s)
}
pub fn eyellow(s: &str) -> String {
    wrap(std::io::stderr().is_terminal(), "33", s)
}
pub fn ered(s: &str) -> String {
    wrap(std::io::stderr().is_terminal(), "31", s)
}

pub fn say(msg: &str) {
    eprintln!("{msg}");
}
pub fn ok(msg: &str) {
    eprintln!("{} {msg}", egreen("✓"));
}
pub fn fail(msg: &str) {
    eprintln!("{} {msg}", ered("✗"));
}
pub fn note(msg: &str) {
    eprintln!("{}", edim(msg));
}

/** Open a URL without a shell, so a hostile URL can't inject commands. */
pub fn open_browser(url: &str) {
    // CI has no one to click, and a runner with a signed-in browser would claim
    // the site into whatever account that browser holds.
    if std::env::var_os("CI").is_some() {
        return;
    }
    let (cmd, args): (&str, Vec<&str>) = if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else if cfg!(target_os = "windows") {
        ("rundll32", vec!["url.dll,FileProtocolHandler", url])
    } else {
        ("xdg-open", vec![url])
    };
    let _ = Command::new(cmd)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn format_duration(ms: u64) -> String {
    let sec = std::cmp::max(1, ((ms as f64) / 1000.0).round() as u64);
    if sec < 60 {
        return format!("{sec}s");
    }
    let m = sec / 60;
    let s = sec % 60;
    if s != 0 {
        format!("{m}m {s}s")
    } else {
        format!("{m}m")
    }
}

pub fn is_verbose(args: &[String]) -> bool {
    args.iter().any(|a| a == "--verbose" || a == "-v")
        || std::env::var("AFT_VERBOSE")
            .map(|v| v == "1")
            .unwrap_or(false)
}

pub fn strip_verbose_flags(args: &[String]) -> Vec<String> {
    args.iter()
        .filter(|a| *a != "--verbose" && *a != "-v")
        .cloned()
        .collect()
}

pub struct CmdOut {
    pub stdout: String,
    pub stderr: String,
}

fn dump_failure_log(stdout: &str, stderr: &str) {
    let combined = format!("{stdout}\n{stderr}");
    let combined = combined.trim();
    if combined.is_empty() {
        return;
    }
    let dir =
        std::env::temp_dir().join(format!("aft-cli-{}-{}", std::process::id(), now_unix_ms()));
    if std::fs::create_dir_all(&dir).is_ok() {
        let path = dir.join("deploy.log");
        if std::fs::write(&path, combined).is_ok() {
            note(&format!("Full log: {}", path.display()));
        }
    }
}

/** Run a subprocess; quiet by default. fail_message is what the user sees. */
pub fn run_cmd(
    cmd: &str,
    args: &[&str],
    cwd: &Path,
    verbose: bool,
    fail_message: &str,
) -> R<CmdOut> {
    let mut real: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    if cmd == "npm" && !verbose {
        real.push("--loglevel=error".into());
        real.push("--no-audit".into());
        real.push("--no-fund".into());
    }
    let mut c = Command::new(cmd);
    c.args(&real).current_dir(cwd);
    if !verbose {
        c.env("npm_config_loglevel", "error")
            .env("npm_config_audit", "false")
            .env("npm_config_fund", "false");
    }
    if verbose {
        c.stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit());
        let status = c
            .status()
            .map_err(|e| CliError::new(format!("{fail_message}: {e}")))?;
        if !status.success() {
            return Err(CliError::new(fail_message));
        }
        return Ok(CmdOut {
            stdout: String::new(),
            stderr: String::new(),
        });
    }
    let out = c
        .output()
        .map_err(|e| CliError::new(format!("{fail_message}: {e}")))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() {
        dump_failure_log(&stdout, &stderr);
        return Err(CliError::new(fail_message));
    }
    Ok(CmdOut { stdout, stderr })
}

const SPIN: [&str; 4] = ["◐", "◓", "◑", "◒"];

/** One deploy phase: spinner when TTY, plain ✓ line when quiet. */
pub fn run_step<T, F>(label: &str, verbose: bool, f: F) -> R<T>
where
    F: FnOnce() -> R<T>,
{
    let start = now_unix_ms();
    let done_label = label.trim_end_matches('…').to_string();

    if verbose {
        say(label);
        return f();
    }

    if !std::io::stderr().is_terminal() {
        say(label);
        let result = f()?;
        ok(&format!(
            "{} ({})",
            done_label,
            format_duration(now_unix_ms() - start)
        ));
        return Ok(result);
    }

    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let lbl = label.to_string();
    let handle = std::thread::spawn(move || {
        let mut i = 0usize;
        while !stop2.load(Ordering::SeqCst) {
            eprint!("\r{} {}", SPIN[i % SPIN.len()], lbl);
            let _ = std::io::stderr().flush();
            i += 1;
            std::thread::sleep(Duration::from_millis(90));
        }
    });

    let result = f();

    stop.store(true, Ordering::SeqCst);
    let _ = handle.join();
    let elapsed = edim(&format!("({})", format_duration(now_unix_ms() - start)));
    eprint!("\r{} {} {}\n", egreen("✓"), done_label, elapsed);
    result
}
