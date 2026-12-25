/** Pick deploy root (dist/out/build) and project root for state + aft.json. */
use crate::detect::{detect_project, DetectedProject};
use crate::slug::sanitize_slug;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const OUTPUT_DIRS: [&str; 3] = ["dist", "out", "build"];

const SKIP_DIR_NAMES: &[&str] = &[
    "node_modules",
    ".git",
    ".aft",
    ".npm",
    ".next",
    ".open-next",
    ".wrangler",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
];
const SKIP_FILE_PREFIX: &[&str] = &[".env"];
const SKIP_FILES: &[&str] = &[".DS_Store"];

pub fn should_skip(rel_path: &str) -> bool {
    for part in rel_path.split(['/', '\\']).filter(|p| !p.is_empty()) {
        if SKIP_DIR_NAMES.contains(&part) {
            return true;
        }
        if SKIP_FILES.contains(&part) {
            return true;
        }
        if SKIP_FILE_PREFIX
            .iter()
            .any(|pre| part == *pre || part.starts_with(&format!("{pre}.")))
        {
            return true;
        }
    }
    false
}

pub fn has_index_html(dir: &Path) -> bool {
    dir.join("index.html").exists() || dir.join("index.htm").exists()
}

pub fn is_repo_root(dir: &Path) -> bool {
    dir.join(".git").exists()
}

pub fn find_project_root(dir: &Path) -> Option<PathBuf> {
    let mut cur = dir.to_path_buf();
    loop {
        if cur.join("package.json").exists() {
            return Some(cur);
        }
        let parent = cur.parent()?.to_path_buf();
        if parent == cur {
            return None;
        }
        cur = parent;
    }
}

/// Whose aft.json and .aft/state.json a folder with its own page uses: its own,
/// unless it is build output (`dist/`, `dist/client/`) of the package above it.
/// Climbing further made sibling folders share one saved site, so deploying the
/// second replaced the first.
pub fn project_root_for(dir: &Path) -> PathBuf {
    for built in dir.ancestors() {
        let is_output = built
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| OUTPUT_DIRS.contains(&n));
        if let Some(parent) = built.parent() {
            if is_output && parent.join("package.json").exists() {
                return parent.to_path_buf();
            }
        }
    }
    dir.to_path_buf()
}

#[derive(Default, Clone)]
pub struct Target {
    pub deploy_root: PathBuf,
    pub project_root: PathBuf,
    pub needs_build: bool,
    pub detected: Option<DetectedProject>,
    pub kind: Option<String>,
}

pub fn resolve_deploy_target(cwd: &Path, explicit_dir: Option<&str>) -> Target {
    if let Some(dir) = explicit_dir {
        if dir != "." {
            let base = if Path::new(dir).is_absolute() {
                PathBuf::from(dir)
            } else {
                cwd.join(dir)
            };
            if base.join("package.json").exists() {
                let detected = detect_project(&base);
                for out in OUTPUT_DIRS {
                    let candidate = base.join(out);
                    if has_index_html(&candidate) {
                        return Target {
                            deploy_root: candidate,
                            project_root: base,
                            detected: Some(detected),
                            ..Default::default()
                        };
                    }
                }
                let out_dir = if detected.out_dir.is_empty() {
                    "dist"
                } else {
                    detected.out_dir.as_str()
                };
                let preferred = base.join(out_dir);
                if !detected.out_dir.is_empty()
                    && detected.out_dir != "."
                    && has_index_html(&preferred)
                {
                    return Target {
                        deploy_root: preferred,
                        project_root: base,
                        detected: Some(detected),
                        ..Default::default()
                    };
                }
                if detected.static_deployable
                    && !detected.out_dir.is_empty()
                    && detected.out_dir != "."
                {
                    return Target {
                        deploy_root: base.clone(),
                        project_root: base,
                        needs_build: true,
                        detected: Some(detected),
                        ..Default::default()
                    };
                }
                if !detected.static_deployable
                    && !detected.runtime.is_empty()
                    && detected.runtime != "static"
                {
                    return Target {
                        deploy_root: base.clone(),
                        project_root: base,
                        detected: Some(detected),
                        ..Default::default()
                    };
                }
                return Target {
                    deploy_root: base.clone(),
                    project_root: base,
                    detected: Some(detected),
                    ..Default::default()
                };
            }
            if has_index_html(&base) {
                let project_root = project_root_for(&base);
                return Target {
                    deploy_root: base,
                    project_root,
                    ..Default::default()
                };
            }
            return Target {
                deploy_root: base.clone(),
                project_root: base,
                ..Default::default()
            };
        }
    }

    if cwd.join("package.json").exists() {
        let detected = detect_project(cwd);
        for out in OUTPUT_DIRS {
            let candidate = cwd.join(out);
            if has_index_html(&candidate) {
                return Target {
                    deploy_root: candidate,
                    project_root: cwd.to_path_buf(),
                    detected: Some(detected),
                    ..Default::default()
                };
            }
        }
        let out_dir = if detected.out_dir.is_empty() {
            "dist"
        } else {
            detected.out_dir.as_str()
        };
        let preferred = cwd.join(out_dir);
        if !detected.out_dir.is_empty() && detected.out_dir != "." && has_index_html(&preferred) {
            return Target {
                deploy_root: preferred,
                project_root: cwd.to_path_buf(),
                detected: Some(detected),
                ..Default::default()
            };
        }
        if detected.static_deployable && !detected.out_dir.is_empty() && detected.out_dir != "." {
            return Target {
                deploy_root: cwd.to_path_buf(),
                project_root: cwd.to_path_buf(),
                needs_build: true,
                detected: Some(detected),
                ..Default::default()
            };
        }
        if !detected.static_deployable
            && !detected.runtime.is_empty()
            && detected.runtime != "static"
        {
            return Target {
                deploy_root: cwd.to_path_buf(),
                project_root: cwd.to_path_buf(),
                detected: Some(detected),
                ..Default::default()
            };
        }
        return Target {
            deploy_root: cwd.to_path_buf(),
            project_root: cwd.to_path_buf(),
            detected: Some(detected),
            ..Default::default()
        };
    }

    if has_index_html(cwd) {
        let project_root = project_root_for(cwd);
        return Target {
            deploy_root: cwd.to_path_buf(),
            project_root,
            ..Default::default()
        };
    }

    Target {
        deploy_root: cwd.to_path_buf(),
        project_root: cwd.to_path_buf(),
        ..Default::default()
    }
}

pub fn read_slug_hint(project_root: &Path) -> Option<String> {
    if let Ok(raw) = std::fs::read_to_string(project_root.join("aft.json")) {
        if let Ok(json) = serde_json::from_str::<Value>(&raw) {
            let field = json
                .get("slug")
                .or_else(|| json.get("name"))
                .and_then(value_to_string);
            if let Some(slug) = field.and_then(|s| sanitize_slug(&s)) {
                return Some(slug);
            }
        }
    }
    if let Ok(raw) = std::fs::read_to_string(project_root.join("package.json")) {
        if let Ok(json) = serde_json::from_str::<Value>(&raw) {
            let name = json
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_string();
            if let Some(slug) = sanitize_slug(&name) {
                return Some(slug);
            }
        }
    }
    let base = project_root
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    sanitize_slug(&base)
}

fn value_to_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Null => Some(String::new()),
        other => Some(other.to_string()),
    }
}

/** Attach project aft.json when deploying a build output folder. */
pub fn attach_project_manifest(
    files: Vec<Value>,
    project_root: &Path,
    deploy_root: &Path,
) -> Vec<Value> {
    if project_root == deploy_root {
        return files;
    }
    if files
        .iter()
        .any(|f| f.get("path").and_then(Value::as_str) == Some("aft.json"))
    {
        return files;
    }
    match std::fs::read_to_string(project_root.join("aft.json")) {
        Ok(content) => {
            let mut out = files;
            out.push(
                serde_json::json!({ "path": "aft.json", "content": content, "encoding": "utf8" }),
            );
            out
        }
        Err(_) => files,
    }
}
