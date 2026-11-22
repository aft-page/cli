/** Local rules + POST /v1/cli/preflight for agent-facing why/fix. */
use crate::api::{api_fetch, read_json, Opts};
use crate::detect::{detect_project, DetectedProject};
use crate::resolve::{has_index_html, is_repo_root, resolve_deploy_target, should_skip, Target};
use crate::version::local_version;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/** Built static output uploads file by file (deploy.rs), so its caps are the staged ones. */
const MAX_FILES: u64 = 5000;
const MAX_TOTAL_BYTES: u64 = 500 * 1024 * 1024;
const MAX_WALK: u64 = MAX_FILES + 1;

pub struct Advice {
    pub ok: bool,
    pub error: Option<String>,
    pub action: &'static str,
    pub source: &'static str,
    pub why: String,
    pub fix: String,
}

impl Advice {
    pub fn to_json(&self) -> Value {
        let mut obj = serde_json::Map::new();
        obj.insert("ok".into(), Value::Bool(self.ok));
        if let Some(e) = &self.error {
            obj.insert("error".into(), Value::String(e.clone()));
        }
        obj.insert("action".into(), Value::String(self.action.into()));
        obj.insert("source".into(), Value::String(self.source.into()));
        obj.insert("why".into(), Value::String(self.why.clone()));
        obj.insert("fix".into(), Value::String(self.fix.clone()));
        Value::Object(obj)
    }
}

pub struct Snapshot {
    pub framework: String,
    pub label: String,
    pub runtime: String,
    pub static_deployable: bool,
    pub out_dir: String,
    pub build_script: Option<String>,
    pub needs_build: bool,
    pub deploy_root_is_repo_root: bool,
    pub has_index_html: bool,
    pub has_package_json: bool,
    pub package_name: Option<String>,
    pub scripts: Vec<String>,
    pub deps: Vec<String>,
    pub file_count: Option<u64>,
    pub total_bytes: Option<u64>,
    pub sample_paths: Vec<String>,
    pub config_snippets: Vec<Value>,
    pub target: Target,
    pub detected: DetectedProject,
}

impl Snapshot {
    fn to_json(&self) -> Value {
        let mut obj = serde_json::Map::new();
        obj.insert("framework".into(), json!(self.framework));
        obj.insert("label".into(), json!(self.label));
        obj.insert("runtime".into(), json!(self.runtime));
        obj.insert("staticDeployable".into(), json!(self.static_deployable));
        obj.insert("outDir".into(), json!(self.out_dir));
        obj.insert("buildScript".into(), json!(self.build_script));
        obj.insert("needsBuild".into(), json!(self.needs_build));
        obj.insert(
            "deployRootIsRepoRoot".into(),
            json!(self.deploy_root_is_repo_root),
        );
        obj.insert("hasIndexHtml".into(), json!(self.has_index_html));
        obj.insert("hasPackageJson".into(), json!(self.has_package_json));
        if let Some(name) = &self.package_name {
            obj.insert("packageName".into(), json!(name));
        }
        obj.insert("scripts".into(), json!(self.scripts));
        obj.insert("deps".into(), json!(self.deps));
        if let Some(c) = self.file_count {
            obj.insert("fileCount".into(), json!(c));
        }
        if let Some(b) = self.total_bytes {
            obj.insert("totalBytes".into(), json!(b));
        }
        obj.insert("samplePaths".into(), json!(self.sample_paths));
        obj.insert(
            "configSnippets".into(),
            Value::Array(self.config_snippets.clone()),
        );
        Value::Object(obj)
    }
}

fn refuse(error: &str, why: &str, fix: &str) -> Advice {
    Advice {
        ok: false,
        error: Some(error.into()),
        action: "refuse",
        source: "rules",
        why: why.into(),
        fix: fix.into(),
    }
}

/** The subset of a snapshot the local rules read — lets tests build one cheaply. */
#[derive(Default, Clone)]
pub struct AdviceInput {
    pub deploy_root_is_repo_root: bool,
    pub file_count: Option<u64>,
    pub total_bytes: Option<u64>,
    pub runtime: String,
    pub framework: String,
    pub label: String,
    pub static_deployable: bool,
    pub needs_build: bool,
    pub build_script: Option<String>,
    pub has_index_html: bool,
    pub has_package_json: bool,
}

/** Same codes as api/src/cli-preflight.ts adviseFromSnapshot. */
pub fn advise_local(s: &AdviceInput) -> Advice {
    if s.deploy_root_is_repo_root && s.file_count.map(|c| c > 500).unwrap_or(false) {
        return refuse(
            "repo_root_upload",
            "You're at a git repo root with no built output — this would upload the whole repo (likely 500+ files).",
            "Run aft deploy inside a built output folder (dist/, out/, build/), or pass an explicit dir: aft deploy ./dist",
        );
    }
    if s.runtime == "not_a_site" || s.framework == "not-a-site" {
        let label = if s.label.is_empty() { "This" } else { &s.label };
        return refuse(
            "not_a_site",
            &format!("{label} is not a website (database, cache, or queue)."),
            "Nothing to host. Point aft at a web app (static, Vite, or Next.js).",
        );
    }
    if s.runtime == "container" || s.framework == "django" {
        let label = if s.label.is_empty() {
            "This server"
        } else {
            &s.label
        };
        return Advice {
            ok: false,
            error: Some("needs_container".into()),
            action: "run_source",
            source: "rules",
            why: format!("{label} will be built and checked by aft."),
            fix: "Run aft deploy to upload the source and follow its deployment job.".into(),
        };
    }
    if s.runtime == "next" && !s.static_deployable {
        return Advice {
            ok: true,
            error: None,
            action: "none",
            source: "rules",
            why: "Next.js source will be built and published by aft.".into(),
            fix: "Run aft deploy.".into(),
        };
    }
    if !s.runtime.is_empty() && s.runtime != "static" && !s.static_deployable {
        return refuse(
            "not_static",
            "This looks like a custom server app — set runtime + upstream in aft.json.",
            "Ship the server URL into aft.json, then aft deploy the mapping site.",
        );
    }
    if s.needs_build {
        if let Some(script) = &s.build_script {
            return Advice {
                ok: false,
                error: Some("needs_build".into()),
                action: "run_build",
                source: "rules",
                why: "This project is a bundler app with no dist/, out/, or build/ yet.".into(),
                fix: format!("Run npm run {script}, then deploy that output folder."),
            };
        }
    }
    if let Some(files) = s.file_count {
        if files > MAX_FILES {
            return refuse(
                "too_many_files",
                &format!("Upload would have {files} files (cap {MAX_FILES})."),
                "Deploy the built site, not the repo.",
            );
        }
    }
    if let Some(bytes) = s.total_bytes {
        if bytes > MAX_TOTAL_BYTES {
            return refuse(
                "payload_too_large",
                "Total upload is over 500 MB.",
                "Ship a built static dist/ only — no node_modules, no .next.",
            );
        }
    }
    if !s.has_index_html {
        let unknown = !s.has_package_json && (s.framework.is_empty() || s.framework == "unknown");
        return if unknown {
            refuse(
                "unknown_project",
                "No package.json frontend and no index.html.",
                "Ship a static site with index.html at the root (after build: dist/, out/, or build/).",
            )
        } else {
            refuse(
                "no_index",
                "The deploy root has no index.html, so the live URL would 404.",
                "Ship a static site with index.html at the root (after build: dist/, out/, or build/).",
            )
        };
    }
    Advice {
        ok: true,
        error: None,
        action: "none",
        source: "rules",
        why: "Artifact looks like a static site aft.page can host.".into(),
        fix: "Deploy the built output.".into(),
    }
}

fn walk_stats(root: &Path) -> (u64, u64, Vec<String>) {
    let mut sample = Vec::new();
    let mut file_count = 0u64;
    let mut total_bytes = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if file_count > MAX_WALK {
            break;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for ent in entries.flatten() {
            if file_count > MAX_WALK {
                break;
            }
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
            file_count += 1;
            if sample.len() < 40 {
                sample.push(rel);
            }
            if let Ok(md) = ent.metadata() {
                total_bytes += md.len();
            }
        }
    }
    (file_count, total_bytes, sample)
}

fn read_pkg_meta(project_root: &Path) -> (bool, Option<String>, Vec<String>, Vec<String>) {
    let raw = match std::fs::read_to_string(project_root.join("package.json")) {
        Ok(r) => r,
        Err(_) => return (false, None, Vec::new(), Vec::new()),
    };
    let pkg: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => return (false, None, Vec::new(), Vec::new()),
    };
    let mut deps: Vec<String> = Vec::new();
    for key in ["dependencies", "devDependencies"] {
        if let Some(map) = pkg.get(key).and_then(Value::as_object) {
            for k in map.keys() {
                deps.push(k.clone());
            }
        }
    }
    deps.truncate(40);
    let scripts: Vec<String> = pkg
        .get("scripts")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect::<Vec<String>>())
        .unwrap_or_default()
        .into_iter()
        .take(20)
        .collect();
    let package_name = pkg
        .get("name")
        .and_then(Value::as_str)
        .map(|s| s.to_string());
    (true, package_name, scripts, deps)
}

fn config_snippets(project_root: &Path) -> Vec<Value> {
    let names = [
        "next.config.js",
        "next.config.mjs",
        "next.config.ts",
        "aft.json",
    ];
    let mut out = Vec::new();
    for name in names {
        if out.len() >= 3 {
            break;
        }
        if let Ok(text) = std::fs::read_to_string(project_root.join(name)) {
            let text: String = text.chars().take(2048).collect();
            out.push(json!({ "name": name, "text": text }));
        }
    }
    out
}

impl Snapshot {
    pub fn advice_input(&self) -> AdviceInput {
        AdviceInput {
            deploy_root_is_repo_root: self.deploy_root_is_repo_root,
            file_count: self.file_count,
            total_bytes: self.total_bytes,
            runtime: self.runtime.clone(),
            framework: self.framework.clone(),
            label: self.label.clone(),
            static_deployable: self.static_deployable,
            needs_build: self.needs_build,
            build_script: self.build_script.clone(),
            has_index_html: self.has_index_html,
            has_package_json: self.has_package_json,
        }
    }
}

pub fn collect_snapshot(cwd: &Path, dir_arg: Option<&str>) -> Snapshot {
    let target = resolve_deploy_target(cwd, dir_arg);
    let detected = target
        .detected
        .clone()
        .unwrap_or_else(|| detect_project(&target.project_root));
    let (has_package_json, package_name, scripts, deps) = read_pkg_meta(&target.project_root);
    let (file_count, total_bytes, sample_paths) = if target.needs_build {
        (0u64, 0u64, Vec::new())
    } else {
        walk_stats(&target.deploy_root)
    };
    Snapshot {
        framework: detected.framework.clone(),
        label: detected.label.clone(),
        runtime: detected.runtime.clone(),
        static_deployable: detected.static_deployable,
        out_dir: detected.out_dir.clone(),
        build_script: detected.build_script.clone(),
        needs_build: target.needs_build,
        deploy_root_is_repo_root: is_repo_root(&target.deploy_root),
        has_index_html: has_index_html(&target.deploy_root),
        has_package_json,
        package_name,
        scripts,
        deps,
        file_count: Some(file_count),
        total_bytes: Some(total_bytes),
        sample_paths,
        config_snippets: config_snippets(&target.project_root),
        target,
        detected,
    }
}

pub fn fetch_advice(snapshot: &Snapshot) -> Option<Advice> {
    if std::env::var("AFT_PREFLIGHT")
        .map(|v| v == "0")
        .unwrap_or(false)
    {
        return None;
    }
    let body = snapshot.to_json();
    let mut payload = body.as_object().cloned().unwrap_or_default();
    payload.insert("version".into(), json!(local_version()));
    payload.insert("infer".into(), json!(true));
    let res = api_fetch(
        "/v1/cli/preflight",
        Opts::get().method("POST").json(Value::Object(payload)),
    );
    let res = match res {
        Ok(r) => r,
        Err(_) => return None,
    };
    let data = read_json(&res.body);
    if !res.ok() || !data.get("ok").map(Value::is_boolean).unwrap_or(false) {
        return None;
    }
    Some(Advice {
        ok: data.get("ok").and_then(Value::as_bool).unwrap_or(false),
        error: data
            .get("error")
            .and_then(Value::as_str)
            .map(|s| s.to_string()),
        action: match data.get("action").and_then(Value::as_str) {
            Some("run_build") => "run_build",
            Some("run_source") => "run_source",
            Some("refuse") => "refuse",
            _ => "none",
        },
        source: match data.get("source").and_then(Value::as_str) {
            Some("model") => "model",
            _ => "rules",
        },
        why: data
            .get("why")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        fix: data
            .get("fix")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

/** Rules locally; API inference when blocked (refuse). Local refusal wins. */
pub fn advise_deploy(snapshot: &Snapshot) -> Advice {
    let local = advise_local(&snapshot.advice_input());
    if local.ok || local.action == "run_build" || local.action == "run_source" {
        return local;
    }
    if local.action == "refuse" {
        return local;
    }
    fetch_advice(snapshot).unwrap_or(local)
}

/// Kept for callers that need the raw PathBuf type.
pub fn _pathbuf(_p: PathBuf) {}
