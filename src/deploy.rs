/** Walk a directory and deploy to api.aft.page. Mirrors deploy.js. */
use crate::api::{api_fetch, read_json, wait_for_job, JobOpts, Opts};
use crate::creds::load_credentials;
use crate::err::{CliError, R};
use crate::init::ensure_aft_json;
use crate::preflight::{advise_deploy, collect_snapshot, Advice, Snapshot};
use crate::prompt::{confirm, is_interactive};
use crate::resolve::{
    attach_project_manifest, find_project_root, read_slug_hint, should_skip, Target,
};
use crate::state::{load_state, read_aft_json_slug, save_state};
use crate::ui::{is_verbose, note, ok, open_browser, run_cmd, run_step, say, strip_verbose_flags};
use crate::util::{ago, urlencode};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

pub const DEPLOY_HELP: &str = "aft deploy — ship a live URL

Usage:
  aft deploy [dir]         Detect → build → upload → URL (defaults to current dir)
  aft deploy --check [dir] Print preflight JSON, do NOT upload
  aft deploy --slug <s>    Update site <s> (needs login or its edit token);
                           signed out with no token, asks for that name on a new site
  aft deploy --expires <t> Anon window (e.g. 1h, 24h; max 7d). Default is 60 minutes.
  aft deploy --label <t>   Name this version (e.g. \"before redesign\")
  aft deploy --hold        Build and keep it as a preview; production stays put
                           (go live later: aft promote <v#>)
  aft deploy --rebuild     Build first (aft.json \"build\", else npm run build)
  aft deploy --prebuilt    Upload the existing output as is; skip aft.json \"build\"
  aft deploy --verbose     Show full build logs
  aft deploy --no-banner   Skip the startup banner
  aft deploy --json        Print one JSON result on stdout (url, slug, version,
                           claimUrl…, or ok:false with the error) — for agents

Agents and humans run the same command. Questions and the browser only appear
at a terminal; from an agent or a script nothing waits for input, progress goes
to stderr, and stdout is the URL (or the --json result). Exit 0 = live, 1 = not.
Human mode also prints a Personal offer on stderr. --json does not.

Guards: refuses to upload a git repo root with 500+ files unless you pass an
explicit output dir (e.g. aft deploy ./dist). A built site may have up to
5,000 files (500 MB). When aft.json declares \"build\", it runs before every
deploy. Flags never deploy: --help / -h print this help and exit, and an
unknown flag stops before anything is written or uploaded.
";

const MAX_FILES: usize = 500;
const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
const STAGED_MAX_FILES: usize = 5000;
const ONE_REQUEST_BYTES: u64 = 20 * 1024 * 1024;
const INLINE_MAX_BYTES: u64 = 1024 * 1024;
const UPLOAD_CONCURRENCY: usize = 32;

const INLINE_NAMES: &[&str] = &[
    "aft.json",
    "index.html",
    "package.json",
    "requirements.txt",
    "pyproject.toml",
    "manage.py",
    "Dockerfile",
    "dockerfile",
    "next.config.js",
    "next.config.mjs",
    "next.config.ts",
];

fn phase_label(phase: &str) -> &str {
    match phase {
        "queued" => "Queued",
        "detecting" => "Detecting",
        "building" => "Building",
        "starting" => "Starting",
        "healing" => "Healing",
        other => other,
    }
}

fn update_refused(slug: &str, body: &Value, signed_in: bool) -> String {
    let error = body.get("error").and_then(Value::as_str).unwrap_or("");
    let str_of = |k: &str| body.get(k).and_then(Value::as_str).map(|s| s.to_string());
    match error {
        "unauthorized" => {
            if signed_in {
                "Your aft login has expired. Run: aft login — then deploy again.".into()
            } else {
                format!("{slug} is claimed. Run: aft login — then deploy again.")
            }
        }
        "forbidden" => format!(
            "You can't update {slug}. Ask its owner for edit access, or deploy without --slug to create a new site."
        ),
        "not_found" => format!("No site named {slug}. Deploy without --slug to create one."),
        "site_stopped_or_expired" => format!("{slug} has expired or was stopped."),
        _ => str_of("hint")
            .or_else(|| str_of("message"))
            .or_else(|| str_of("reason"))
            .or_else(|| str_of("error"))
            .unwrap_or_else(|| format!("update failed ({slug})")),
    }
}

#[derive(Clone)]
pub struct FileEntry {
    pub path: String,
    pub abs: PathBuf,
    pub size: u64,
    pub mtime_ms: u64,
}

fn mtime_ms(md: &std::fs::Metadata) -> u64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn walk_files(root: &Path) -> R<Vec<(String, PathBuf, u64, u64)>> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| format!("read failed: {e}"))?;
        for ent in entries.flatten() {
            let abs = ent.path();
            let rel = abs
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            if should_skip(&rel) {
                continue;
            }
            let ft = match ent.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            if ft.is_dir() {
                stack.push(abs);
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let md = ent.metadata().map_err(|e| format!("stat failed: {e}"))?;
            if md.len() > MAX_FILE_BYTES {
                return Err(CliError::new(format!("file too large (>25MB): {rel}")));
            }
            out.push((rel, abs, md.len(), mtime_ms(&md)));
        }
    }
    Ok(out)
}

/** Every deployable file with its size, without reading any of them. */
pub fn list_files(root: &Path) -> R<Vec<FileEntry>> {
    Ok(walk_files(root)?
        .into_iter()
        .map(|(path, abs, size, mtime_ms)| FileEntry {
            path,
            abs,
            size,
            mtime_ms,
        })
        .collect())
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/** The manifest a staged deploy sends: path + size, content only for what detect reads. */
fn staged_manifest(list: &[FileEntry], project_root: &Path, deploy_root: &Path) -> R<Vec<Value>> {
    let mut files: Vec<Value> = Vec::new();
    for f in list {
        if INLINE_NAMES.contains(&basename(&f.path)) && f.size <= INLINE_MAX_BYTES {
            let content = std::fs::read_to_string(&f.abs).unwrap_or_default();
            files.push(json!({ "path": f.path, "size": f.size, "content": content }));
        } else {
            files.push(json!({ "path": f.path, "size": f.size }));
        }
    }
    let files = attach_project_manifest(files, project_root, deploy_root);
    Ok(files
        .into_iter()
        .map(|f| match f {
            Value::Object(mut m) => {
                if !m.contains_key("size") {
                    let len = m
                        .get("content")
                        .and_then(Value::as_str)
                        .map(|s| s.len())
                        .unwrap_or(0);
                    m.insert("size".into(), json!(len));
                }
                Value::Object(m)
            }
            other => other,
        })
        .collect())
}

/** PUT each file the server asked for, a few at a time, retrying transient failures. */
fn upload_staged(list: &[FileEntry], upload: &Value) -> R<Value> {
    let job_id = upload
        .get("jobId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let token = upload
        .get("token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let paths: Vec<String> = upload
        .get("paths")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let total = paths.len();

    let by_path: HashMap<&str, &FileEntry> = list.iter().map(|f| (f.path.as_str(), f)).collect();
    let queue = Mutex::new(VecDeque::from(paths));
    let done = AtomicUsize::new(0);
    let shown = Mutex::new(0usize);
    let error: Mutex<Option<String>> = Mutex::new(None);

    let by_path = &by_path;
    let queue = &queue;
    let done = &done;
    let shown = &shown;
    let error = &error;
    let job_id = &job_id;
    let token = &token;

    std::thread::scope(|scope| {
        for _ in 0..UPLOAD_CONCURRENCY {
            scope.spawn(move || loop {
                if error.lock().unwrap().is_some() {
                    break;
                }
                let path = { queue.lock().unwrap().pop_front() };
                let path = match path {
                    Some(p) => p,
                    None => break,
                };
                let file = match by_path.get(path.as_str()) {
                    Some(f) => *f,
                    None => {
                        *error.lock().unwrap() =
                            Some(format!("upload asked for an unknown file: {path}"));
                        break;
                    }
                };
                let bytes = match std::fs::read(&file.abs) {
                    Ok(b) => b,
                    Err(e) => {
                        *error.lock().unwrap() = Some(format!("read failed ({path}): {e}"));
                        break;
                    }
                };
                let mut uploaded = false;
                for attempt in 1..=3 {
                    let res = api_fetch(
                        &format!("/v1/jobs/{}/files/{}", urlencode(job_id), urlencode(&path)),
                        Opts::get()
                            .method("PUT")
                            .header("x-aft-upload-token", token)
                            .body(bytes.clone()),
                    );
                    match res {
                        Ok(r) if r.ok() => {
                            uploaded = true;
                            break;
                        }
                        Ok(r) => {
                            if attempt >= 3 || (400..500).contains(&r.status) {
                                let body = read_json(&r.body);
                                let msg = body
                                    .get("reason")
                                    .or_else(|| body.get("error"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("upload failed")
                                    .to_string();
                                *error.lock().unwrap() = Some(format!("{msg} ({path})"));
                                break;
                            }
                        }
                        Err(e) => {
                            if attempt >= 3 {
                                *error.lock().unwrap() = Some(e.message);
                                break;
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(500 * attempt as u64));
                }
                if !uploaded {
                    break;
                }
                let d = done.fetch_add(1, Ordering::SeqCst) + 1;
                let mut sh = shown.lock().unwrap();
                if d == total || (d as f64 - *sh as f64) >= (total as f64) / 10.0 {
                    *sh = d;
                    say(&format!("Uploaded {d}/{total}"));
                }
            });
        }
    });

    if let Some(e) = error.lock().unwrap().clone() {
        return Err(CliError::new(e));
    }

    let res = api_fetch(
        &format!("/v1/jobs/{}/finish", urlencode(job_id)),
        Opts::get()
            .method("POST")
            .header("x-aft-upload-token", token),
    )?;
    let body = read_json(&res.body);
    if !res.ok() {
        let msg = body
            .get("reason")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("deploy failed")
            .to_string();
        return Err(CliError::new(msg));
    }
    Ok(body)
}

/** Every deployable file, inline — base64 for binaries. */
pub fn collect_files(root: &Path) -> R<Vec<Value>> {
    let mut out = Vec::new();
    for (rel, abs, _size, _mtime) in walk_files(root)? {
        let buf = std::fs::read(&abs).map_err(|e| format!("read failed: {e}"))?;
        let is_binary = buf.contains(&0);
        if is_binary {
            out.push(json!({
                "path": rel,
                "content": crate::util::b64_encode(&buf, false),
                "encoding": "base64",
            }));
        } else {
            out.push(json!({
                "path": rel,
                "content": String::from_utf8_lossy(&buf).to_string(),
                "encoding": "utf8",
            }));
        }
    }
    Ok(out)
}

fn run_build(project_root: &Path, script: &str, verbose: bool) -> R<()> {
    run_step("Building…", verbose, || {
        run_cmd(
            "npm",
            &["run", script],
            project_root,
            verbose,
            "Build failed",
        )
        .map(|_| ())
    })
}

fn throw_advice<T>(advice: &Advice) -> R<T> {
    Err(CliError::new(format!(
        "{}\n  fix: {}",
        advice.why, advice.fix
    )))
}

// Boxing Target would add an allocation on every deploy for no practical gain.
#[allow(clippy::large_enum_variant)]
pub enum EnsureResult {
    Check {
        snapshot: Box<Snapshot>,
        advice: Advice,
    },
    Target(Target),
}

pub fn ensure_deployable(
    cwd: &Path,
    dir_arg: Option<&str>,
    check_only: bool,
    verbose: bool,
) -> R<EnsureResult> {
    let mut snapshot = collect_snapshot(cwd, dir_arg);
    let mut advice = advise_deploy(&snapshot);

    if check_only {
        return Ok(EnsureResult::Check {
            snapshot: Box::new(snapshot),
            advice,
        });
    }

    if advice.ok {
        return Ok(EnsureResult::Target(snapshot.target));
    }

    if advice.action == "run_source" {
        let mut t = snapshot.target;
        t.deploy_root = t.project_root.clone();
        t.kind = Some("source".into());
        return Ok(EnsureResult::Target(t));
    }

    if advice.action == "run_build" {
        let script = snapshot
            .build_script
            .clone()
            .unwrap_or_else(|| "build".into());
        if is_interactive() {
            let go = confirm(&format!("No build output yet. Run npm run {script}?"), true);
            if !go {
                return throw_advice(&advice);
            }
        }
        run_build(&snapshot.target.project_root, &script, verbose)?;
        snapshot = collect_snapshot(cwd, dir_arg);
        advice = advise_deploy(&snapshot);
        if advice.ok {
            return Ok(EnsureResult::Target(snapshot.target));
        }
    }

    throw_advice(&advice)
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.get(i + 1).cloned()
}

const VALUE_FLAGS: &[&str] = &["--slug", "--expires", "--label"];
const KNOWN_FLAGS: &[&str] = &[
    "--help",
    "-h",
    "--check",
    "--slug",
    "--expires",
    "--label",
    "--hold",
    "--rebuild",
    "--prebuilt",
    "--json",
];

fn error_text(error: &str) -> Option<&'static str> {
    match error {
        "expires_claimed" => Some("--expires only applies to deploys without an account. Signed in, the site is yours and does not expire: drop --expires."),
        _ => None,
    }
}

fn read_aft_json_build(project_root: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(project_root.join("aft.json")).ok()?;
    let build = serde_json::from_str::<Value>(&raw)
        .ok()?
        .get("build")
        .cloned()?;
    match build {
        Value::String(s) if !s.trim().is_empty() => Some(s),
        _ => None,
    }
}

struct GitSource {
    label: String,
    committed_at_ms: u64,
}

fn git_source(dir: &Path) -> Option<GitSource> {
    let run = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let sha = run(&["rev-parse", "--short", "HEAD"])?;
    let dirty = run(&["status", "--porcelain"])
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    let committed_at = run(&["log", "-1", "--format=%ct"])
        .and_then(|s| s.parse::<u64>().ok())
        .map(|s| s * 1000)
        .unwrap_or(0);
    Some(GitSource {
        label: format!(
            "commit {sha}{}",
            if dirty { " + uncommitted changes" } else { "" }
        ),
        committed_at_ms: committed_at,
    })
}

/** First bare argument that is not the value of --slug / --expires. */
fn positional_dir(args: &[String]) -> Option<String> {
    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if !a.starts_with('-') && (i == 0 || !VALUE_FLAGS.contains(&args[i - 1].as_str())) {
            return Some(a.clone());
        }
        i += 1;
    }
    None
}

fn str_field(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(|s| s.to_string())
}

const UPGRADE_LINES: [&str; 2] = [
    "Personal is $19/mo. First 10: code FOUNDING10 is $9/mo for as long as you stay, and we build the one feature you want most.",
    "https://aft.page/pricing · https://aft.page/projects/?upgrade=1",
];

/// Paid when the response already says so. No extra request.
fn response_is_paid(body: &Value) -> bool {
    if body.get("paid").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    matches!(
        body.get("plan").and_then(Value::as_str),
        Some("personal") | Some("team")
    )
}

/// Human stderr only. `--json` stays a single JSON object on stdout.
pub fn human_upgrade(json_mode: bool, body: &Value) -> Option<[&'static str; 2]> {
    if json_mode || response_is_paid(body) {
        return None;
    }
    Some(UPGRADE_LINES)
}

pub fn cmd_deploy(args: &[String]) -> R<()> {
    let verbose = is_verbose(args);
    let filtered = strip_verbose_flags(args);
    if filtered.iter().any(|a| a == "--help" || a == "-h") {
        println!("{DEPLOY_HELP}");
        return Ok(());
    }

    let mut unknown: Vec<String> = Vec::new();
    for (i, a) in filtered.iter().enumerate() {
        if a.starts_with('-')
            && !KNOWN_FLAGS.contains(&a.as_str())
            && !(i > 0 && VALUE_FLAGS.contains(&filtered[i - 1].as_str()))
        {
            unknown.push(a.clone());
        }
    }
    if !unknown.is_empty() {
        return Err(CliError::new(format!(
            "Unknown flag: {}. Run: aft deploy --help",
            unknown.join(" ")
        )));
    }

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let dir_arg = positional_dir(&filtered);
    let slug_flag = flag_value(&filtered, "--slug");
    let expires_flag = flag_value(&filtered, "--expires");
    let label_flag = flag_value(&filtered, "--label");
    let hold_flag = filtered.iter().any(|a| a == "--hold");
    let json_flag = filtered.iter().any(|a| a == "--json");
    let check_only = filtered.iter().any(|a| a == "--check");

    if check_only {
        let result = ensure_deployable(&cwd, dir_arg.as_deref(), true, verbose)?;
        if let EnsureResult::Check { advice, .. } = result {
            println!(
                "{}",
                serde_json::to_string_pretty(&advice.to_json()).unwrap()
            );
            if !advice.ok {
                return Err(CliError::printed(2));
            }
        }
        return Ok(());
    }

    let mut target = match ensure_deployable(&cwd, dir_arg.as_deref(), false, verbose)? {
        EnsureResult::Target(t) => t,
        EnsureResult::Check { .. } => return Ok(()),
    };

    // A built site should not ship stale output when aft.json declares how to build it.
    if target.deploy_root != target.project_root
        && target.kind.as_deref() != Some("source")
        && !filtered.iter().any(|a| a == "--prebuilt")
    {
        let declared = read_aft_json_build(&target.project_root);
        if declared.is_some() || filtered.iter().any(|a| a == "--rebuild") {
            if let Some(declared) = declared {
                run_step("Building…", verbose, || {
                    run_cmd(
                        "sh",
                        &["-c", &declared],
                        &target.project_root,
                        verbose,
                        "Build failed",
                    )
                    .map(|_| ())
                })?;
            } else {
                run_build(&target.project_root, "build", verbose)?;
            }
            target = match ensure_deployable(&cwd, dir_arg.as_deref(), false, verbose)? {
                EnsureResult::Target(t) => t,
                EnsureResult::Check { .. } => return Ok(()),
            };
        }
    }

    let Target {
        deploy_root,
        project_root,
        kind,
        ..
    } = target;

    let init_slug = ensure_aft_json(&project_root, false, is_interactive())?;
    if let Some(s) = init_slug {
        note(&format!("Wrote aft.json → {s}"));
    }

    let list = list_files(&deploy_root)?;
    let total: u64 = list.iter().map(|f| f.size).sum();
    let built_at = list.iter().map(|f| f.mtime_ms).max().unwrap_or(0);
    let source = git_source(&project_root);
    let where_ = if deploy_root != project_root {
        format!(
            "{}/",
            deploy_root
                .strip_prefix(&project_root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default()
        )
    } else {
        "this folder".to_string()
    };
    say(&format!(
        "Using {where_} · built {}{}",
        ago(built_at),
        source
            .as_ref()
            .map(|s| format!(" · {}", s.label))
            .unwrap_or_default()
    ));
    if let Some(src) = &source {
        if deploy_root != project_root && src.committed_at_ms > built_at {
            note(&format!(
                "{where_} is older than the last commit. Run: aft deploy --rebuild"
            ));
        }
    }

    let staged =
        kind.as_deref() != Some("source") && (list.len() > MAX_FILES || total > ONE_REQUEST_BYTES);
    let files: Vec<Value> = if staged {
        if list.len() > STAGED_MAX_FILES {
            return Err(CliError::new(format!(
                "too many files ({}; max {STAGED_MAX_FILES})",
                list.len()
            )));
        }
        staged_manifest(&list, &project_root, &deploy_root)?
    } else {
        let files =
            attach_project_manifest(collect_files(&deploy_root)?, &project_root, &deploy_root);
        if files.len() > MAX_FILES {
            return Err(CliError::new(format!(
                "too many files ({}; max {MAX_FILES})",
                files.len()
            )));
        }
        files
    };
    if files.is_empty() {
        return Err(CliError::new("no files to deploy"));
    }
    let payload = if staged {
        json!({ "staged": true, "files": files })
    } else {
        json!({ "files": files })
    };

    let state = load_state(&project_root);
    // Earlier versions saved a subfolder's site in the package above it.
    if state.is_none() && slug_flag.is_none() {
        let above = project_root.parent().and_then(find_project_root);
        if let Some((dir, old)) = above.and_then(|d| load_state(&d).map(|s| (d, s))) {
            note(&format!(
                "{} belongs to {}. This folder gets its own site; to update {} from here instead, copy {} into this folder.",
                old.slug,
                dir.display(),
                old.slug,
                dir.join(".aft").display()
            ));
        }
    }
    let site_slug = slug_flag
        .clone()
        .or_else(|| state.as_ref().map(|s| s.slug.clone()));
    let edit_token = match (&site_slug, &state) {
        (Some(slug), Some(st)) if &st.slug == slug => st.edit_token.clone(),
        _ => None,
    };
    let signed_in = std::env::var("AFT_TOKEN")
        .map(|t| !t.is_empty())
        .unwrap_or(false)
        || load_credentials()
            .and_then(|c| {
                c.get("token")
                    .and_then(Value::as_str)
                    .map(|s| !s.is_empty())
            })
            .unwrap_or(false);
    let update = site_slug.is_some() && (edit_token.is_some() || signed_in);
    let name_hint = read_aft_json_slug(&project_root).or_else(|| read_slug_hint(&project_root));

    let deploy_path = |slug: Option<&str>| -> String {
        let mut params: Vec<String> = Vec::new();
        if let Some(s) = slug {
            params.push(format!("slug={}", urlencode(s)));
        }
        if let Some(e) = &expires_flag {
            params.push(format!("expires={}", urlencode(e)));
        }
        if let Some(l) = &label_flag {
            params.push(format!("label={}", urlencode(l)));
        }
        if hold_flag && slug.is_some() && update {
            params.push("hold=1".into());
        }
        if params.is_empty() {
            "/v1/deploy".to_string()
        } else {
            format!("/v1/deploy?{}", params.join("&"))
        }
    };

    let create = |slug: Option<&str>| -> R<crate::api::Resp> {
        api_fetch(
            &deploy_path(slug),
            Opts::get().method("POST").json(payload.clone()),
        )
    };

    if hold_flag && !update {
        return Err(CliError::new("--hold keeps an update as a preview, so it needs an existing site: pass --slug <site> (and log in or use its edit token), or deploy once without --hold."));
    }
    say(&format!(
        "Deploying {} file(s){}…",
        files.len(),
        if update {
            format!(" → {}", site_slug.clone().unwrap_or_default())
        } else {
            String::new()
        }
    ));

    let mut res = if update {
        let slug = site_slug.clone().unwrap_or_default();
        let mut opts = Opts::get().method("PATCH").json(payload.clone());
        if let Some(tok) = &edit_token {
            opts = opts.header("x-aft-edit-token", tok);
        }
        api_fetch(&deploy_path(Some(&slug)), opts)?
    } else {
        create(site_slug.as_deref().or(name_hint.as_deref()))?
    };
    let mut body = read_json(&res.body);

    if update && !res.ok() && res.status != 202 {
        let error = body.get("error").and_then(Value::as_str).unwrap_or("");
        let gone =
            slug_flag.is_none() && (error == "not_found" || error == "site_stopped_or_expired");
        if !gone {
            return Err(CliError::new(update_refused(
                site_slug.as_deref().unwrap_or(""),
                &body,
                signed_in,
            )));
        }
        note(&format!(
            "{} no longer exists — creating a new site. Its URL will be different.",
            site_slug.clone().unwrap_or_default()
        ));
        res = create(name_hint.as_deref())?;
        body = read_json(&res.body);
    }

    let status = res.status;
    let url_missing = body
        .get("url")
        .and_then(Value::as_str)
        .map(|u| u.is_empty())
        .unwrap_or(true);
    if status >= 400 || url_missing {
        let error = body.get("error").and_then(Value::as_str).unwrap_or("");
        let message = str_field(&body, "hint")
            .or_else(|| str_field(&body, "message"))
            .or_else(|| str_field(&body, "reason"))
            .or_else(|| error_text(error).map(|s| s.to_string()))
            .or_else(|| str_field(&body, "error"))
            .unwrap_or_else(|| format!("deploy failed ({status})"));
        let full = match str_field(&body, "fix") {
            Some(fix) => format!("{message}\nFix: {fix}"),
            None => message,
        };
        return Err(CliError::new(full));
    }

    let body_slug = str_field(&body, "slug").unwrap_or_default();
    if !update {
        if let Some(slug) = &site_slug {
            if &body_slug != slug {
                note(&format!("{slug} was taken — deployed as {body_slug}."));
            }
        }
    }

    let saved_token = body
        .get("editToken")
        .and_then(Value::as_str)
        .map(|s| s.to_string())
        .or_else(|| {
            if Some(&body_slug) == state.as_ref().map(|s| &s.slug) {
                state.as_ref().and_then(|s| s.edit_token.clone())
            } else {
                None
            }
        });
    save_state(&project_root, &body_slug, saved_token.as_deref())?;

    if status == 202 && body.get("status").and_then(Value::as_str) == Some("uploading") {
        if let Some(upload) = body.get("upload").cloned() {
            let merged = upload_staged(&list, &upload)?;
            if let (Value::Object(m), Value::Object(u)) = (&mut body, merged) {
                for (k, v) in u {
                    m.insert(k, v);
                }
            }
        }
    } else if status == 202 && body.get("jobId").is_some() {
        let job_id = body
            .get("jobId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(dn) = str_field(&body, "dataNotice") {
            note(&dn);
        }
        let on_phase = |phase: &str, _snap: &Value| say(&format!("{}…", phase_label(phase)));
        let snap = wait_for_job(
            &job_id,
            JobOpts {
                on_phase: Some(&on_phase),
                ..Default::default()
            },
        )?;
        if let Some(u) = str_field(&snap, "url") {
            body["url"] = json!(u);
        }
        if let Some(v) = snap.get("version") {
            if !v.is_null() {
                body["version"] = v.clone();
            }
        }
        body["held"] = json!(snap.get("held").and_then(Value::as_bool).unwrap_or(false));
    }

    let version = body.get("version").and_then(Value::as_i64);
    let held = body.get("held").and_then(Value::as_bool).unwrap_or(false)
        || body.get("status").and_then(Value::as_str) == Some("ready");
    let slug_out = body_slug;
    if update && version.is_some() {
        let v = version.unwrap();
        let previous = body.get("previousVersion").and_then(Value::as_i64);
        if held {
            let still = match previous {
                Some(p) => format!(" v{p}"),
                None => " what it did".into(),
            };
            ok(&format!(
                "Held {slug_out} as v{v} — a preview; production still serves{still}"
            ));
        } else {
            let was = previous.map(|p| format!(" (was v{p})")).unwrap_or_default();
            ok(&format!("Updated {slug_out} → v{v}{was} · same URL"));
        }
    } else if let Some(v) = version {
        ok(&format!("Created {slug_out} → v{v}"));
    }
    let url = str_field(&body, "url").unwrap_or_default();
    ok(&url);
    let claim_url = str_field(&body, "claimUrl");
    if json_flag {
        let mut out = serde_json::Map::new();
        out.insert("ok".into(), json!(true));
        out.insert("url".into(), json!(url));
        out.insert("slug".into(), json!(slug_out));
        out.insert("version".into(), json!(version));
        out.insert("held".into(), json!(held));
        if let Some(c) = &claim_url {
            out.insert("claimUrl".into(), json!(c));
        }
        if let Some(e) = str_field(&body, "expiresAt") {
            out.insert("expiresAt".into(), json!(e));
        }
        if let Some(d) = str_field(&body, "dataNotice") {
            out.insert("dataNotice".into(), json!(d));
        }
        if let Some(n) = str_field(&body, "notice") {
            out.insert("notice".into(), json!(n));
        }
        println!("{}", Value::Object(out));
    } else {
        println!("{url}");
    }
    if held {
        if let Some(v) = version {
            note(&format!("Go live: aft promote v{v}"));
        }
    }
    let anonymous =
        claim_url.is_some() && !body.get("owned").and_then(Value::as_bool).unwrap_or(false);
    if anonymous {
        note(&format!(
            "Claim to keep it: {} (don't share this link)",
            claim_url.clone().unwrap_or_default()
        ));
        if is_interactive() && !json_flag {
            open_browser(claim_url.as_deref().unwrap_or(""));
        }
    } else if let Some(c) = &claim_url {
        note(&format!("Claim: {c} (don't share this link)"));
    }
    if let Some(e) = str_field(&body, "expiresAt") {
        note(&format!("Expires: {e}"));
    }
    if body.get("status").and_then(Value::as_str) == Some("live") {
        if let Some(d) = str_field(&body, "dataNotice") {
            note(&d);
        }
    }
    if let Some(n) = str_field(&body, "notice") {
        note(&n);
    }
    if let Some(lines) = human_upgrade(json_flag, &body) {
        for line in lines {
            note(line);
        }
    }
    Ok(())
}

#[cfg(test)]
mod upgrade_tests {
    use super::human_upgrade;
    use serde_json::json;

    #[test]
    fn upgrade_is_human_only_and_skips_a_paid_plan() {
        let free = json!({});
        let lines = human_upgrade(false, &free).unwrap();
        assert!(lines[0].contains("FOUNDING10"));
        assert!(lines[1].contains("https://aft.page/pricing"));
        assert!(lines[1].contains("https://aft.page/projects/?upgrade=1"));
        assert!(human_upgrade(true, &free).is_none());
        assert!(human_upgrade(false, &json!({"paid": true})).is_none());
        assert!(human_upgrade(false, &json!({"plan": "personal"})).is_none());
        assert!(human_upgrade(false, &json!({"plan": "team"})).is_none());
        assert!(human_upgrade(false, &json!({"plan": "free"})).is_some());
    }
}

/// kept so ui helpers stay referenced where mirrors need them
#[allow(dead_code)]
fn _ui() {}
