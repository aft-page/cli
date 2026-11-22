/** Write aft.json from package.json (or folder name) + framework detect. */
use crate::detect::{detect_project, project_from_choice, DetectedProject, FRAMEWORK_CHOICES};
use crate::err::{err, R};
use crate::prompt::{confirm, is_interactive, select_index};
use crate::slug::sanitize_slug;
use crate::ui::{note, ok, say};
use serde_json::{json, Value};
use std::path::Path;

fn derive_name(project_root: &Path) -> String {
    let mut name = project_root
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if let Ok(raw) = std::fs::read_to_string(project_root.join("package.json")) {
        if let Ok(pkg) = serde_json::from_str::<Value>(&raw) {
            let pkg_name = pkg.get("name").and_then(Value::as_str).unwrap_or("");
            if !pkg_name.is_empty() {
                name = pkg_name.rsplit('/').next().unwrap_or(pkg_name).to_string();
            }
        }
    }
    name
}

/** Pick framework: auto-detect, confirm or menu when TTY. */
pub fn choose_framework(project_root: &Path, interactive: bool) -> R<DetectedProject> {
    let detected = detect_project(project_root);
    if !interactive {
        return Ok(detected);
    }

    say(&format!("Detected: {}", detected.label));
    if let Some(n) = &detected.note {
        note(n);
    }

    if confirm("Use this?", true) {
        return Ok(detected);
    }

    let labels: Vec<String> = FRAMEWORK_CHOICES
        .iter()
        .map(|c| c.label.to_string())
        .collect();
    let default_index = FRAMEWORK_CHOICES
        .iter()
        .position(|c| c.id == detected.framework)
        .unwrap_or(0);
    let idx = select_index("Framework / runtime", &labels, default_index)?;
    Ok(project_from_choice(
        FRAMEWORK_CHOICES[idx].id,
        Some(&detected),
    ))
}

/** Create aft.json when missing. Returns new slug, or None if already present. */
pub fn ensure_aft_json(
    project_root: &Path,
    error_if_exists: bool,
    interactive: bool,
) -> R<Option<String>> {
    let aft_path = project_root.join("aft.json");
    if aft_path.exists() {
        if error_if_exists {
            return err("aft.json already exists");
        }
        return Ok(None);
    }

    let name = derive_name(project_root);
    let slug = match sanitize_slug(&name) {
        Some(s) => s,
        None => return err(format!("could not derive slug from \"{name}\"")),
    };

    let framework = choose_framework(project_root, interactive)?;
    let runtime = if framework.runtime.is_empty() {
        "static"
    } else {
        framework.runtime.as_str()
    };
    let manifest = json!({ "name": slug, "slug": slug, "runtime": runtime });
    if framework.note.is_some() && !framework.static_deployable && !interactive {
        if let Some(n) = &framework.note {
            note(n);
        }
    }

    let text = format!("{}\n", serde_json::to_string_pretty(&manifest).unwrap());
    std::fs::write(&aft_path, text).map_err(|e| format!("could not write aft.json: {e}"))?;
    Ok(Some(slug))
}

pub fn cmd_init() -> R<()> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let slug = ensure_aft_json(&cwd, true, is_interactive())?;
    ok(&format!("Wrote aft.json → {}", slug.unwrap_or_default()));
    note("Next: aft deploy");
    Ok(())
}
