/**
 * Detect → engine kind + build plan. The API runs the same detection
 * server-side; the CLI's signals are the subset it sends.
 */
use serde_json::Value;
use std::path::Path;

pub struct Choice {
    pub id: &'static str,
    pub label: &'static str,
    pub out_dir: &'static str,
    pub build_script: Option<&'static str>,
    pub runtime: &'static str,
    pub static_deployable: bool,
    pub note: Option<&'static str>,
}

pub const FRAMEWORK_CHOICES: &[Choice] = &[
    Choice {
        id: "static",
        label: "Static HTML",
        out_dir: ".",
        build_script: None,
        runtime: "static",
        static_deployable: true,
        note: None,
    },
    Choice {
        id: "vite",
        label: "Vite / React / Vue",
        out_dir: "dist",
        build_script: Some("build"),
        runtime: "static",
        static_deployable: true,
        note: None,
    },
    Choice {
        id: "create-react-app",
        label: "CRA / Rsbuild",
        out_dir: "build",
        build_script: Some("build"),
        runtime: "static",
        static_deployable: true,
        note: None,
    },
    Choice {
        id: "next-static",
        label: "Next.js (static export)",
        out_dir: "out",
        build_script: Some("build"),
        runtime: "static",
        static_deployable: true,
        note: None,
    },
    Choice {
        id: "next-ssr",
        label: "Next.js",
        out_dir: ".",
        build_script: None,
        runtime: "next",
        static_deployable: false,
        note: None,
    },
    Choice {
        id: "django",
        label: "Django / container",
        out_dir: ".",
        build_script: None,
        runtime: "container",
        static_deployable: false,
        note: Some("Paste the public GitHub repo on aft.page/run."),
    },
    Choice {
        id: "container",
        label: "Server / container",
        out_dir: ".",
        build_script: None,
        runtime: "container",
        static_deployable: false,
        note: Some("Paste the public GitHub repo on aft.page/run."),
    },
    Choice {
        id: "not-a-site",
        label: "Not a site",
        out_dir: ".",
        build_script: None,
        runtime: "not_a_site",
        static_deployable: false,
        note: Some("Database, cache, or queue — not a website."),
    },
    Choice {
        id: "worker",
        label: "Custom server",
        out_dir: ".",
        build_script: None,
        runtime: "worker",
        static_deployable: false,
        note: Some("Needs upstream in aft.json."),
    },
];

pub fn choice_by_id(id: &str) -> Option<&'static Choice> {
    FRAMEWORK_CHOICES.iter().find(|c| c.id == id)
}

#[derive(Default, Clone)]
pub struct Signals {
    pub pkg: Option<Value>,
    pub next_config_text: Option<String>,
    pub has_vite_config: bool,
    pub has_manage_py: bool,
    pub has_mix_exs: bool,
    pub has_run_py: bool,
    pub has_wsgi_py: bool,
    pub has_app_py: bool,
    pub has_alembic_ini: bool,
    pub has_migrations_env: bool,
    pub requirements_txt: Option<String>,
    pub pyproject_toml: Option<String>,
    pub cargo_toml: Option<String>,
    pub gemfile: Option<String>,
    pub go_mod: Option<String>,
    pub go_main_text: Option<String>,
    pub has_index_html: bool,
    pub has_dockerfile: bool,
    pub has_compose: bool,
    pub has_uv_lock: bool,
    pub has_server_js: bool,
    pub has_index_js: bool,
}

pub struct Detect {
    pub kind: &'static str,
    pub stack: String,
}

#[derive(Clone, Debug, Default)]
pub struct BuildPlan {
    pub runtime: String,
    pub stack: String,
    pub install: Option<String>,
    pub build: Option<String>,
    pub output_dirs: Option<Vec<String>>,
    pub start: Option<String>,
    pub port: Option<u32>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DetectedProject {
    pub framework: String,
    pub label: String,
    pub out_dir: String,
    pub build_script: Option<String>,
    pub runtime: String,
    pub static_deployable: bool,
    pub note: Option<String>,
    pub plan: Option<BuildPlan>,
}

fn has_dep(pkg: Option<&Value>, name: &str) -> bool {
    let pkg = match pkg {
        Some(p) => p,
        None => return false,
    };
    let in_deps = pkg.get("dependencies").and_then(|d| d.get(name)).is_some();
    let in_dev = pkg
        .get("devDependencies")
        .and_then(|d| d.get(name))
        .is_some();
    in_deps || in_dev
}

fn has_script(pkg: Option<&Value>, name: &str) -> bool {
    match pkg {
        Some(p) => p.get("scripts").and_then(|s| s.get(name)).is_some(),
        None => false,
    }
}

fn next_config_is_static_export(text: &str) -> bool {
    let mut start = 0usize;
    while let Some(pos) = text[start..].find("output") {
        let idx = start + pos;
        let mut j = idx + 6;
        let bytes = text.as_bytes();
        while j < bytes.len() && (bytes[j] as char).is_whitespace() {
            j += 1;
        }
        if j < bytes.len() && bytes[j] == b':' {
            j += 1;
            while j < bytes.len() && (bytes[j] as char).is_whitespace() {
                j += 1;
            }
            if j < bytes.len() && (bytes[j] == b'\'' || bytes[j] == b'"') {
                let q = bytes[j];
                let rest = &text[j + 1..];
                if rest.starts_with("export") && rest.as_bytes().get(6) == Some(&q) {
                    return true;
                }
            }
        }
        start = idx + 6;
    }
    false
}

fn pip_has(text: &str, name: &str) -> bool {
    let name_l = name.to_lowercase();
    for line in text.split('\n') {
        let l = line.to_lowercase();
        if let Some(rest) = l.strip_prefix(&name_l) {
            match rest.chars().next() {
                None => return true,
                Some(c)
                    if c == '>'
                        || c == '<'
                        || c == '='
                        || c == '!'
                        || c == '['
                        || c.is_whitespace() =>
                {
                    return true
                }
                _ => {}
            }
        }
    }
    false
}

fn toml_dep(text: &str, name: &str) -> bool {
    let t = text.to_lowercase();
    let n = name.to_lowercase();
    let bytes = t.as_bytes();
    let mut start = 0usize;
    while let Some(pos) = t[start..].find(&n) {
        let idx = start + pos;
        let before_ok = idx == 0 || {
            let c = bytes[idx - 1] as char;
            c.is_whitespace() || c == '"' || c == '\'' || c == '[' || c == ')'
        };
        let after_idx = idx + n.len();
        let after = &t[after_idx..];
        let ab = after.as_bytes();
        let mut k = 0usize;
        while k < ab.len() && (ab[k] as char).is_whitespace() {
            k += 1;
        }
        let after_ok = (k < ab.len() && ab[k] == b'=')
            || ab
                .first()
                .map(|&c| matches!(c as char, '>' | '<' | '=' | '!' | '"' | '\'' | ']'))
                .unwrap_or(false);
        if before_ok && after_ok {
            return true;
        }
        start = idx + n.len();
    }
    false
}

fn gem_has(text: &str, name: &str) -> bool {
    let t = text.to_lowercase();
    let n = name.to_lowercase();
    let b = t.as_bytes();
    let mut start = 0usize;
    while let Some(pos) = t[start..].find("gem") {
        let idx = start + pos;
        let mut j = idx + 3;
        let mut spaces = 0;
        while j < b.len() && (b[j] as char).is_whitespace() {
            j += 1;
            spaces += 1;
        }
        if spaces > 0 && j < b.len() && (b[j] == b'\'' || b[j] == b'"') {
            let q = b[j];
            let rest = &t[j + 1..];
            if rest.starts_with(&n) && rest.as_bytes().get(n.len()) == Some(&q) {
                return true;
            }
        }
        start = idx + 3;
    }
    false
}

type Named = (&'static str, &'static str);

const NODE_WEB: &[Named] = &[
    ("express", "Express"),
    ("fastify", "Fastify"),
    ("koa", "Koa"),
    ("hono", "Hono"),
    ("@nestjs/core", "NestJS"),
];
const NODE_QUEUE: &[Named] = &[("bullmq", "BullMQ"), ("bull", "Bull")];
const NODE_REDIS: &[Named] = &[("ioredis", "Redis"), ("redis", "Redis")];
const NODE_DB: &[Named] = &[
    ("@prisma/client", "Prisma"),
    ("pg", "Postgres"),
    ("mongoose", "MongoDB"),
    ("better-sqlite3", "SQLite"),
];
const PIP_WEB: &[Named] = &[
    ("django", "Django"),
    ("flask", "Flask"),
    ("fastapi", "FastAPI"),
];
const PIP_QUEUE: &[Named] = &[("celery", "Celery"), ("rq", "RQ")];
const PIP_REDIS: &[Named] = &[("redis", "Redis")];
const PIP_DB: &[Named] = &[("psycopg2", "Postgres"), ("sqlalchemy", "SQLAlchemy")];
const CARGO_WEB: &[Named] = &[
    ("axum", "Axum"),
    ("actix-web", "Actix"),
    ("rocket", "Rocket"),
];
const GEM_WEB: &[Named] = &[("rails", "Rails"), ("sinatra", "Sinatra")];
const GEM_QUEUE: &[Named] = &[("sidekiq", "Sidekiq")];
const GO_WEB: &[Named] = &[
    ("github.com/gin-gonic/gin", "Gin"),
    ("github.com/labstack/echo", "Echo"),
    ("github.com/gofiber/fiber", "Fiber"),
];
const GO_INFRA: &[Named] = &[
    ("github.com/lib/pq", "Postgres"),
    ("github.com/redis/go-redis", "Redis"),
];

fn first_named<F: Fn(&str) -> bool>(items: &[Named], has: F) -> Option<String> {
    for (name, label) in items {
        if has(name) {
            return Some((*label).to_string());
        }
    }
    None
}

fn static_build_stack(pkg: Option<&Value>, s: &Signals) -> String {
    if has_dep(pkg, "next")
        && s.next_config_text
            .as_deref()
            .map(next_config_is_static_export)
            .unwrap_or(false)
    {
        return "Next.js export".into();
    }
    if has_dep(pkg, "@angular/core") {
        return "Angular".into();
    }
    if has_dep(pkg, "vue") {
        return "Vue".into();
    }
    if has_dep(pkg, "vite") || s.has_vite_config {
        return "Vite".into();
    }
    if has_dep(pkg, "react-scripts") {
        return "Create React App".into();
    }
    if has_dep(pkg, "@rsbuild/core") {
        return "Rsbuild".into();
    }
    if has_dep(pkg, "react") {
        return "React".into();
    }
    "static_build".into()
}

fn static_output_dirs(stack: &str) -> Vec<String> {
    if stack == "Create React App" {
        return ["build", "dist", "out"]
            .iter()
            .map(|s| s.to_string())
            .collect();
    }
    if stack == "Next.js export" {
        return ["out", "dist", "build"]
            .iter()
            .map(|s| s.to_string())
            .collect();
    }
    ["dist", "out", "build"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/** Same order as api/src/engine-kind.ts detectEngine. */
pub fn detect_from_signals(s: &Signals) -> Detect {
    if s.has_dockerfile || s.has_compose {
        return Detect {
            kind: "container",
            stack: "Docker".into(),
        };
    }

    let pkg = s.pkg.as_ref();
    let pip = [s.requirements_txt.as_deref(), s.pyproject_toml.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    let has_python = s.has_manage_py
        || s.requirements_txt.is_some()
        || s.pyproject_toml.is_some()
        || s.has_uv_lock
        || s.pyproject_toml
            .as_deref()
            .map(|t| t.contains("[tool.uv]"))
            .unwrap_or(false);

    if has_dep(pkg, "next") {
        if s.next_config_text
            .as_deref()
            .map(next_config_is_static_export)
            .unwrap_or(false)
        {
            return Detect {
                kind: "static_build",
                stack: "Next.js export".into(),
            };
        }
        return Detect {
            kind: "next",
            stack: "Next.js".into(),
        };
    }

    if has_dep(pkg, "vite")
        || has_dep(pkg, "@vitejs/plugin-react")
        || s.has_vite_config
        || has_dep(pkg, "react-scripts")
        || has_dep(pkg, "@rsbuild/core")
        || (has_dep(pkg, "@angular/core") && has_script(pkg, "build"))
    {
        return Detect {
            kind: "static_build",
            stack: static_build_stack(pkg, s),
        };
    }

    if let Some(stack) = first_named(NODE_WEB, |n| has_dep(pkg, n)) {
        return Detect {
            kind: "container",
            stack,
        };
    }

    if has_script(pkg, "build") && (has_dep(pkg, "react") || has_dep(pkg, "vue")) {
        return Detect {
            kind: "static_build",
            stack: if has_dep(pkg, "vue") {
                "Vue".into()
            } else {
                "React".into()
            },
        };
    }

    if s.has_manage_py {
        return Detect {
            kind: "container",
            stack: "Django".into(),
        };
    }
    if let Some(stack) = first_named(PIP_WEB, |n| pip_has(&pip, n) || toml_dep(&pip, n)) {
        return Detect {
            kind: "container",
            stack,
        };
    }

    if s.has_mix_exs {
        return Detect {
            kind: "container",
            stack: "Phoenix".into(),
        };
    }

    let gem_web = s
        .gemfile
        .as_deref()
        .and_then(|g| first_named(GEM_WEB, |n| gem_has(g, n)));
    if let Some(stack) = gem_web {
        return Detect {
            kind: "container",
            stack,
        };
    }

    let rs_web = s
        .cargo_toml
        .as_deref()
        .and_then(|c| first_named(CARGO_WEB, |n| toml_dep(c, n)));
    if let Some(stack) = rs_web {
        return Detect {
            kind: "container",
            stack,
        };
    }

    let go_web = s
        .go_mod
        .as_deref()
        .and_then(|g| first_named(GO_WEB, |n| g.contains(n)));
    if let Some(stack) = go_web {
        return Detect {
            kind: "container",
            stack,
        };
    }
    if let Some(main) = s.go_main_text.as_deref() {
        if main.contains("net/http")
            && (main.contains("ListenAndServe") || main.contains("http.Server"))
        {
            return Detect {
                kind: "container",
                stack: "Go".into(),
            };
        }
    }

    if has_python {
        if let Some(stack) = first_named(PIP_QUEUE, |n| pip_has(&pip, n) || toml_dep(&pip, n)) {
            return Detect {
                kind: "not_a_site",
                stack,
            };
        }
        if let Some(stack) = first_named(PIP_REDIS, |n| pip_has(&pip, n) || toml_dep(&pip, n)) {
            return Detect {
                kind: "not_a_site",
                stack,
            };
        }
        if let Some(stack) = first_named(PIP_DB, |n| pip_has(&pip, n) || toml_dep(&pip, n)) {
            return Detect {
                kind: "not_a_site",
                stack,
            };
        }
    }

    if let Some(g) = s.gemfile.as_deref() {
        if let Some(stack) = first_named(GEM_QUEUE, |n| gem_has(g, n)) {
            return Detect {
                kind: "not_a_site",
                stack,
            };
        }
    }
    if let Some(g) = s.go_mod.as_deref() {
        if let Some(stack) = first_named(GO_INFRA, |n| g.contains(n)) {
            return Detect {
                kind: "not_a_site",
                stack,
            };
        }
    }

    if let Some(stack) = first_named(NODE_QUEUE, |n| has_dep(pkg, n)) {
        return Detect {
            kind: "not_a_site",
            stack,
        };
    }
    if let Some(stack) = first_named(NODE_REDIS, |n| has_dep(pkg, n)) {
        return Detect {
            kind: "not_a_site",
            stack,
        };
    }
    if let Some(stack) = first_named(NODE_DB, |n| has_dep(pkg, n)) {
        return Detect {
            kind: "not_a_site",
            stack,
        };
    }

    // A plain `node:http` server names no framework, so its start script and
    // entry file are the signal.
    let has_start = has_script(pkg, "start");
    if !s.has_index_html && has_start && (s.has_server_js || s.has_index_js) {
        return Detect {
            kind: "container",
            stack: "Node".into(),
        };
    }
    if s.has_index_html {
        return Detect {
            kind: "static",
            stack: "static".into(),
        };
    }
    Detect {
        kind: "unknown",
        stack: "unknown".into(),
    }
}

fn flask_entry(s: &Signals) -> Option<&'static str> {
    if s.has_run_py {
        Some("run.py")
    } else if s.has_wsgi_py {
        Some("wsgi.py")
    } else if s.has_app_py {
        Some("app.py")
    } else {
        None
    }
}

pub fn build_plan_from_signals(s: &Signals) -> BuildPlan {
    let got = detect_from_signals(s);
    let pkg = s.pkg.as_ref();

    if got.kind == "static" {
        return BuildPlan {
            runtime: "static".into(),
            stack: got.stack,
            ..Default::default()
        };
    }
    if got.kind == "static_build" {
        return BuildPlan {
            runtime: "static_build".into(),
            stack: got.stack.clone(),
            install: Some("npm install --legacy-peer-deps".into()),
            build: Some("npm run build".into()),
            output_dirs: Some(static_output_dirs(&got.stack)),
            ..Default::default()
        };
    }
    if got.kind == "next" {
        return BuildPlan {
            runtime: "next".into(),
            stack: got.stack,
            install: Some("npm install --legacy-peer-deps".into()),
            build: Some("next build".into()),
            ..Default::default()
        };
    }
    if got.kind == "container" {
        let port = 8080u32;
        let stack = got.stack.clone();
        let mut start: Option<String> = None;
        if stack == "Docker" {
            start = Some("docker run --rm -p 8080:8080 aft-run".into());
        } else if has_script(pkg, "start") {
            start = Some("npm start".into());
        } else if stack == "Django" || s.has_manage_py {
            start = Some("python3 manage.py runserver 0.0.0.0:8080".into());
        } else if stack == "Phoenix" || s.has_mix_exs {
            start = Some("mix phx.server".into());
        } else if stack == "Rails" {
            start = Some("bundle exec rails server -b 0.0.0.0 -p 8080".into());
        } else if stack == "Sinatra" || stack == "Hanami" || stack == "Grape" {
            start = Some("bundle exec rackup -o 0.0.0.0 -p 8080".into());
        } else if stack == "Flask" {
            let prefix = flask_entry(s)
                .map(|e| format!("FLASK_APP={e} "))
                .unwrap_or_default();
            start = Some(format!(
                "{prefix}python3 -m flask run --host 0.0.0.0 --port 8080"
            ));
        } else if stack == "FastAPI" {
            start = Some("python3 -m uvicorn main:app --host 0.0.0.0 --port 8080".into());
        } else if has_script(pkg, "dev") {
            start = Some("npm run dev -- --host 0.0.0.0 --port 8080".into());
        }

        let pkg_has_manifests = match pkg {
            Some(p) => {
                p.get("dependencies").is_some()
                    || p.get("devDependencies").is_some()
                    || p.get("scripts").is_some()
            }
            None => false,
        };
        let install: Option<String> = if stack == "Docker" {
            None
        } else if stack == "Phoenix" || s.has_mix_exs {
            Some("mix local.hex --force && mix local.rebar --force && mix deps.get".into())
        } else if stack == "Rails" || stack == "Sinatra" || stack == "Hanami" || stack == "Grape" {
            Some("bundle install".into())
        } else if pkg_has_manifests {
            Some("npm install --legacy-peer-deps".into())
        } else if s.has_uv_lock {
            Some("uv sync".into())
        } else if s.requirements_txt.is_some() {
            Some("python3 -m pip install -r requirements.txt".into())
        } else if s.pyproject_toml.is_some() {
            Some("python3 -m pip install .".into())
        } else {
            None
        };

        let pip = [s.requirements_txt.as_deref(), s.pyproject_toml.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
        let flask_migrate = stack == "Flask"
            && (s.has_alembic_ini
                || s.has_migrations_env
                || pip.contains("flask-migrate")
                || pip.contains("alembic"));
        let flask_build = if flask_migrate {
            let prefix = flask_entry(s)
                .map(|e| format!("FLASK_APP={e} "))
                .unwrap_or_default();
            Some(format!("{prefix}python3 -m flask db upgrade"))
        } else {
            None
        };
        let django_build = if stack == "Django" || s.has_manage_py {
            Some("python3 manage.py migrate --noinput".to_string())
        } else {
            None
        };

        if stack == "Docker" {
            return BuildPlan {
                runtime: "container".into(),
                stack,
                start: Some(
                    "docker run --network=host --rm -e PORT=8080 -p 8080:8080 aft-run".into(),
                ),
                port: Some(port),
                build: Some("docker build --network=host -t aft-run .".into()),
                reason: Some(
                    "Dockerfile — aft builds the image and runs it from this folder.".into(),
                ),
                ..Default::default()
            };
        }
        let build = if let Some(b) = django_build {
            Some(b)
        } else {
            flask_build
        };
        return BuildPlan {
            runtime: "container".into(),
            stack: stack.clone(),
            install,
            start,
            port: Some(port),
            reason: Some(format!(
                "{stack} — aft builds and runs it from this folder."
            )),
            build,
            ..Default::default()
        };
    }
    if got.kind == "not_a_site" {
        return BuildPlan {
            runtime: "not_a_site".into(),
            stack: got.stack.clone(),
            reason: Some(format!(
                "{} is not a website (database, cache, or queue). Nothing to host.",
                got.stack
            )),
            ..Default::default()
        };
    }
    BuildPlan {
        runtime: "unknown".into(),
        stack: got.stack,
        reason: Some("Could not detect a shippable site.".into()),
        ..Default::default()
    }
}

fn project_from_engine(got: &Detect, pkg: Option<&Value>, plan: BuildPlan) -> DetectedProject {
    let base = |id: &str| choice_by_id(id).unwrap();
    if got.kind == "static" {
        let c = base("static");
        return DetectedProject {
            framework: "static".into(),
            label: c.label.into(),
            out_dir: c.out_dir.into(),
            build_script: c.build_script.map(|s| s.to_string()),
            runtime: c.runtime.into(),
            static_deployable: c.static_deployable,
            note: None,
            plan: Some(plan),
        };
    }
    if got.kind == "next" {
        let c = base("next-ssr");
        return DetectedProject {
            framework: "next-ssr".into(),
            label: c.label.into(),
            out_dir: c.out_dir.into(),
            build_script: if has_script(pkg, "build") {
                Some("build".into())
            } else {
                None
            },
            runtime: c.runtime.into(),
            static_deployable: c.static_deployable,
            note: None,
            plan: Some(plan),
        };
    }
    if got.kind == "static_build" || got.kind == "vite" {
        if got.stack == "Next.js export" {
            let c = base("next-static");
            return DetectedProject {
                framework: "next-static".into(),
                label: c.label.into(),
                out_dir: c.out_dir.into(),
                build_script: if has_script(pkg, "build") {
                    Some("build".into())
                } else {
                    None
                },
                runtime: c.runtime.into(),
                static_deployable: c.static_deployable,
                note: Some("Detected output: 'export'.".into()),
                plan: Some(plan),
            };
        }
        if got.stack == "Create React App" || got.stack == "React" {
            let c = base("create-react-app");
            let out_dir = plan
                .output_dirs
                .as_ref()
                .and_then(|d| d.first().cloned())
                .unwrap_or_else(|| "build".into());
            return DetectedProject {
                framework: "create-react-app".into(),
                label: if got.stack == "React" {
                    "React".into()
                } else {
                    "CRA / Rsbuild".into()
                },
                out_dir,
                build_script: Some("build".into()),
                runtime: c.runtime.into(),
                static_deployable: c.static_deployable,
                note: None,
                plan: Some(plan),
            };
        }
        let label = if has_dep(pkg, "vue") {
            "Vue (Vite)"
        } else if has_dep(pkg, "react") {
            "React (Vite)"
        } else {
            ""
        };
        let label = if label.is_empty() {
            got.stack.clone()
        } else {
            label.to_string()
        };
        let c = base("vite");
        let out_dir = plan
            .output_dirs
            .as_ref()
            .and_then(|d| d.first().cloned())
            .unwrap_or_else(|| "dist".into());
        return DetectedProject {
            framework: "vite".into(),
            label,
            out_dir,
            build_script: if has_script(pkg, "build") {
                Some("build".into())
            } else {
                None
            },
            runtime: c.runtime.into(),
            static_deployable: c.static_deployable,
            note: None,
            plan: Some(plan),
        };
    }
    if got.kind == "container" {
        if got.stack == "Django" {
            let c = base("django");
            return DetectedProject {
                framework: "django".into(),
                label: c.label.into(),
                out_dir: c.out_dir.into(),
                build_script: None,
                runtime: c.runtime.into(),
                static_deployable: c.static_deployable,
                note: c.note.map(|s| s.to_string()),
                plan: Some(plan),
            };
        }
        let c = base("container");
        let note = plan
            .reason
            .clone()
            .unwrap_or_else(|| format!("{} — aft builds and runs it from this folder.", got.stack));
        return DetectedProject {
            framework: "container".into(),
            label: got.stack.clone(),
            out_dir: c.out_dir.into(),
            build_script: None,
            runtime: c.runtime.into(),
            static_deployable: c.static_deployable,
            note: Some(note),
            plan: Some(plan),
        };
    }
    if got.kind == "not_a_site" {
        let c = base("not-a-site");
        let note = plan.reason.clone().unwrap_or_else(|| {
            format!(
                "{} is not a website (database, cache, or queue).",
                got.stack
            )
        });
        return DetectedProject {
            framework: "not-a-site".into(),
            label: got.stack.clone(),
            out_dir: c.out_dir.into(),
            build_script: None,
            runtime: c.runtime.into(),
            static_deployable: c.static_deployable,
            note: Some(note),
            plan: Some(plan),
        };
    }
    DetectedProject {
        framework: "unknown".into(),
        label: "Unknown".into(),
        out_dir: "dist".into(),
        build_script: None,
        runtime: "static".into(),
        static_deployable: false,
        note: Some("Could not detect a site aft can host.".into()),
        plan: Some(plan),
    }
}

fn exists(path: &Path) -> bool {
    path.exists()
}

fn read_text(cwd: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(cwd.join(name)).ok()
}

fn read_pkg(cwd: &Path) -> Option<Value> {
    let raw = read_text(cwd, "package.json")?;
    serde_json::from_str(&raw).ok()
}

pub fn detect_project(cwd: &Path) -> DetectedProject {
    let has_index = exists(&cwd.join("index.html"));
    let pkg = read_pkg(cwd);
    let mut next_config_text = None;
    for f in ["next.config.js", "next.config.mjs", "next.config.ts"] {
        if let Some(t) = read_text(cwd, f) {
            next_config_text = Some(t);
            break;
        }
    }
    let signals = Signals {
        pkg,
        next_config_text,
        has_vite_config: exists(&cwd.join("vite.config.ts"))
            || exists(&cwd.join("vite.config.js"))
            || exists(&cwd.join("vite.config.mjs")),
        has_manage_py: exists(&cwd.join("manage.py")),
        has_mix_exs: exists(&cwd.join("mix.exs")),
        has_run_py: exists(&cwd.join("run.py")),
        has_wsgi_py: exists(&cwd.join("wsgi.py")),
        has_app_py: exists(&cwd.join("app.py")),
        has_alembic_ini: exists(&cwd.join("alembic.ini")),
        has_migrations_env: exists(&cwd.join("migrations").join("env.py")),
        requirements_txt: read_text(cwd, "requirements.txt"),
        pyproject_toml: read_text(cwd, "pyproject.toml"),
        cargo_toml: read_text(cwd, "Cargo.toml"),
        gemfile: read_text(cwd, "Gemfile"),
        go_mod: read_text(cwd, "go.mod"),
        go_main_text: read_text(cwd, "main.go"),
        has_index_html: has_index,
        has_dockerfile: exists(&cwd.join("Dockerfile")),
        has_compose: exists(&cwd.join("docker-compose.yml"))
            || exists(&cwd.join("docker-compose.yaml"))
            || exists(&cwd.join("compose.yml"))
            || exists(&cwd.join("compose.yaml")),
        has_uv_lock: exists(&cwd.join("uv.lock")),
        has_server_js: exists(&cwd.join("server.js")),
        has_index_js: exists(&cwd.join("index.js")),
    };
    let got = detect_from_signals(&signals);
    let plan = build_plan_from_signals(&signals);
    project_from_engine(&got, signals.pkg.as_ref(), plan)
}

/** Map a menu choice id → DetectedProject shape. */
pub fn project_from_choice(id: &str, detected: Option<&DetectedProject>) -> DetectedProject {
    let base = choice_by_id(id).or_else(|| choice_by_id("static")).unwrap();
    let same = detected.map(|d| d.framework == id).unwrap_or(false);
    let build_script = match (
        detected.and_then(|d| d.build_script.clone()),
        base.build_script,
    ) {
        (Some(det), Some(_)) => Some(det),
        _ => base.build_script.map(|s| s.to_string()),
    };
    DetectedProject {
        framework: id.to_string(),
        label: if same {
            detected.unwrap().label.clone()
        } else {
            base.label.into()
        },
        out_dir: if same {
            detected.unwrap().out_dir.clone()
        } else {
            base.out_dir.into()
        },
        build_script,
        runtime: base.runtime.into(),
        static_deployable: base.static_deployable,
        note: base
            .note
            .map(|s| s.to_string())
            .or_else(|| detected.and_then(|d| d.note.clone())),
        plan: detected.and_then(|d| d.plan.clone()),
    }
}
