/**
 * Library assertions plus the binary-level help/version/deploy checks.
 */
use aft::api::{api_base, wait_for_job, JobOpts, DEFAULT_API};
use aft::clone::token_env;
use aft::deploy::{ensure_deployable, EnsureResult};
use aft::detect::{build_plan_from_signals, detect_from_signals, detect_project, Signals};
use aft::domains::{domain_phase, needs_dns};
use aft::migrate::{filter_migrate_keys, parse_dot_env};
use aft::preflight::{advise_local, AdviceInput};
use aft::prompt::is_interactive;
use aft::resolve::should_skip;
use aft::resolve::{read_slug_hint, resolve_deploy_target};
use aft::rollback::{describe_deploy, target_of, Target};
use aft::slug::sanitize_slug;
use aft::state::read_aft_json_slug;
use aft::version::{cmp_version, local_version};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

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

#[test]
fn core_helpers() {
    // Skip rules
    assert!(should_skip("node_modules/x"));
    assert!(should_skip(".git/config"));
    assert!(should_skip(".aft/state.json"));
    assert!(should_skip(".npm/_cacache/x"));
    assert!(should_skip(".next/server/app.js"));
    assert!(should_skip(".venv/lib/site-packages/flask.py"));
    assert!(should_skip(".env"));
    assert!(should_skip(".env.local"));
    assert!(should_skip(".DS_Store"));
    assert!(!should_skip("index.html"));
    assert!(!should_skip("dist/index.html"));

    assert_eq!(DEFAULT_API, "https://api.aft.page");

    let env = token_env("art_v1_x?expires=1");
    assert!(env.contains(&("GIT_CONFIG_COUNT", "1".to_string())));
    assert!(env.contains(&("GIT_CONFIG_KEY_0", "http.extraHeader".to_string())));
    assert!(env.contains(&(
        "GIT_CONFIG_VALUE_0",
        "Authorization: Bearer art_v1_x?expires=1".to_string()
    )));
}

#[test]
fn wait_for_job_reports_phases_and_failures() {
    // Phase changes fire once each, then the failed snapshot throws.
    let snaps = RefCell::new(VecDeque::from(vec![
        json!({ "status": "queued", "phase": "detecting" }),
        json!({ "status": "healing", "phase": "healing" }),
        json!({ "status": "failed", "phase": "failed", "reason": "Readiness timed out" }),
    ]));
    let seen = RefCell::new(Vec::<String>::new());
    let fetch = |_id: &str| -> aft::err::R<Value> { Ok(snaps.borrow_mut().pop_front().unwrap()) };
    let on_phase = |p: &str, _s: &Value| seen.borrow_mut().push(p.to_string());
    let err = wait_for_job(
        "run_1",
        JobOpts {
            on_phase: Some(&on_phase),
            poll_ms: 0,
            fetch_job: Some(&fetch),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        err.message.contains("Readiness timed out"),
        "{}",
        err.message
    );
    assert_eq!(*seen.borrow(), vec!["detecting", "healing", "failed"]);

    // reason + fix + build-log line, in order.
    let snaps2 = RefCell::new(VecDeque::from(vec![json!({
        "status": "failed",
        "phase": "failed",
        "reason": "Deployment exceeded twelve minutes",
        "fix": "Cut build time."
    })]));
    let fetch2 = |_id: &str| -> aft::err::R<Value> { Ok(snaps2.borrow_mut().pop_front().unwrap()) };
    let err2 = wait_for_job(
        "run_2",
        JobOpts {
            poll_ms: 0,
            fetch_job: Some(&fetch2),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        err2.message.contains(
            "twelve minutes\nFix: Cut build time.\nBuild log: GET https://api.aft.page/v1/jobs/run_2/log"
        ),
        "{}",
        err2.message
    );
}

#[test]
fn local_advice_codes() {
    let next = advise_local(&AdviceInput {
        runtime: "next".into(),
        static_deployable: false,
        ..Default::default()
    });
    assert_eq!(next.error, None);
    assert_eq!(next.action, "none");

    let django = advise_local(&AdviceInput {
        runtime: "container".into(),
        framework: "django".into(),
        ..Default::default()
    });
    assert_eq!(django.error.as_deref(), Some("needs_container"));
    assert_eq!(django.action, "run_source");

    let celery = advise_local(&AdviceInput {
        runtime: "not_a_site".into(),
        framework: "not-a-site".into(),
        label: "Celery".into(),
        ..Default::default()
    });
    assert_eq!(celery.error.as_deref(), Some("not_a_site"));

    let build = advise_local(&AdviceInput {
        needs_build: true,
        build_script: Some("build".into()),
        ..Default::default()
    });
    assert_eq!(build.action, "run_build");

    let ok = advise_local(&AdviceInput {
        has_index_html: true,
        file_count: Some(3),
        ..Default::default()
    });
    assert!(ok.ok);
}

#[test]
fn version_and_api_base() {
    assert_eq!(cmp_version("0.1.0", "0.2.2"), -1);
    assert_eq!(cmp_version("0.2.2", "0.2.2"), 0);
    assert_eq!(cmp_version("0.3.0", "0.2.2"), 1);
    let version_file =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/VERSION")).unwrap();
    assert_eq!(local_version(), version_file.trim());

    let prev = std::env::var("AFT_API").ok();
    std::env::set_var("AFT_API", "https://api.example.test/");
    assert_eq!(api_base(), "https://api.example.test");
    match prev {
        Some(p) => std::env::set_var("AFT_API", p),
        None => std::env::remove_var("AFT_API"),
    }

    assert_eq!(
        is_interactive(),
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
    );
}

#[test]
fn slug_and_env_parsing() {
    assert_eq!(sanitize_slug("My Cool App").as_deref(), Some("my-cool-app"));
    assert_eq!(sanitize_slug("my-app").as_deref(), Some("my-app"));
    assert_eq!(
        sanitize_slug("Include XI — Intelligence that sells. Systems that scale.").as_deref(),
        Some("include-xi-intelligence-that-sells-systems-that")
    );

    let parsed = parse_dot_env("FOO=bar\n# c\nBAZ=\"x y\"\n");
    assert!(parsed.contains(&("FOO".to_string(), "bar".to_string())));
    assert!(parsed.contains(&("BAZ".to_string(), "x y".to_string())));

    let filtered = filter_migrate_keys(
        vec![
            ("OPENROUTER_API_KEY".to_string(), "sk".to_string()),
            ("VERCEL_URL".to_string(), "x.vercel.app".to_string()),
            ("TURBO_CACHE".to_string(), "1".to_string()),
        ],
        false,
    );
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].0, "OPENROUTER_API_KEY");

    assert_eq!(read_aft_json_slug(Path::new("/definitely/missing")), None);
}

#[test]
fn rollback_targets_and_lines() {
    assert!(matches!(target_of("v7"), Target::Version(7)));
    assert!(matches!(target_of("7"), Target::Version(7)));
    assert!(matches!(
        target_of(&format!("run_{}", "a".repeat(32))),
        Target::DeployId(_)
    ));

    let line = describe_deploy(
        &json!({
            "id": "x", "version": 3, "createdAt": "2026-10-08T01:02:03Z",
            "trigger": "push", "ref": "main", "commit": "abcdef0123",
            "label": "launch", "commitMessage": "Fix header", "commitAuthor": "ada"
        }),
        "y",
    );
    assert!(line.contains("v3"), "{line}");
    assert!(line.contains("push · main · abcdef0 · “launch”"), "{line}");
    assert!(line.contains("Fix header — @ada"), "{line}");

    let held = describe_deploy(
        &json!({ "id": "z", "version": 4, "held": true, "trigger": "cli" }),
        "y",
    );
    assert!(held.contains("cli · preview"), "{held}");
}

#[test]
fn domain_phase_and_dns() {
    assert_eq!(
        domain_phase(&json!({ "status": "pending", "sslStatus": "pending_validation" })),
        "issuing certificate"
    );
    assert_eq!(
        domain_phase(&json!({ "status": "pending", "sslStatus": "pending_issuance" })),
        "installing HTTPS"
    );
    assert_eq!(domain_phase(&json!({ "status": "active" })), "active");
    assert!(needs_dns(
        &json!({ "status": "pending", "sslStatus": "pending_validation" })
    ));
    assert!(!needs_dns(
        &json!({ "status": "pending", "sslStatus": "pending_issuance" })
    ));
}

#[test]
fn detect_signal_table() {
    let cases: Vec<(Signals, &str, &str)> = vec![
        (
            Signals {
                pkg: Some(json!({ "dependencies": { "express": "4" } })),
                has_index_html: true,
                ..Default::default()
            },
            "kind",
            "container",
        ),
        (
            Signals {
                requirements_txt: Some("flask>=3\n".into()),
                ..Default::default()
            },
            "stack",
            "Flask",
        ),
        (
            Signals {
                requirements_txt: Some("celery==5\n".into()),
                ..Default::default()
            },
            "kind",
            "not_a_site",
        ),
        (
            Signals {
                gemfile: Some("gem 'rails'\n".into()),
                ..Default::default()
            },
            "stack",
            "Rails",
        ),
        (
            Signals {
                cargo_toml: Some("axum = \"0.7\"\n".into()),
                ..Default::default()
            },
            "stack",
            "Axum",
        ),
        (
            Signals {
                go_mod: Some("require github.com/gin-gonic/gin v1\n".into()),
                ..Default::default()
            },
            "stack",
            "Gin",
        ),
        (
            Signals {
                pkg: Some(json!({ "dependencies": { "ioredis": "5" } })),
                ..Default::default()
            },
            "kind",
            "not_a_site",
        ),
        (
            Signals {
                has_dockerfile: true,
                pkg: Some(json!({ "dependencies": { "next": "15" } })),
                ..Default::default()
            },
            "stack",
            "Docker",
        ),
        (
            Signals {
                pkg: Some(json!({ "devDependencies": { "vite": "5" } })),
                has_index_html: true,
                ..Default::default()
            },
            "kind",
            "static_build",
        ),
        (
            Signals {
                pkg: Some(json!({ "scripts": { "start": "node server.js" } })),
                has_server_js: true,
                ..Default::default()
            },
            "kind",
            "container",
        ),
    ];
    for (signals, field, expected) in cases {
        let got = detect_from_signals(&signals);
        let value = if field == "kind" {
            got.kind
        } else {
            got.stack.as_str()
        };
        assert_eq!(value, expected, "field={field}");
    }

    let plan = build_plan_from_signals(&Signals {
        has_uv_lock: true,
        requirements_txt: Some("flask>=3\n".into()),
        ..Default::default()
    });
    assert_eq!(plan.install.as_deref(), Some("uv sync"));
}

#[test]
fn resolve_and_deploy_targets() {
    std::env::set_var("AFT_PREFLIGHT", "0");
    let tmp = mkdtemp("aft-cli");

    // Vite project with a built dist/.
    let project = tmp.join("demo-app");
    write(&project.join("package.json"), &json!({ "name": "demo-app", "scripts": { "build": "echo ok" }, "devDependencies": { "vite": "5.0.0" } }).to_string());
    write(&project.join("dist/index.html"), "<title>Demo</title>\n");
    let picked = resolve_deploy_target(&project, Some("."));
    assert_eq!(picked.deploy_root, project.join("dist"));
    assert_eq!(picked.project_root, project);
    assert_eq!(read_slug_hint(&project).as_deref(), Some("demo-app"));

    // Absolute path dirArg behaves identically.
    let abs = resolve_deploy_target(&tmp.join("elsewhere"), Some(project.to_str().unwrap()));
    assert_eq!(abs.deploy_root, project.join("dist"));
    assert_eq!(abs.project_root, project);

    let det = detect_project(&project);
    assert_eq!(det.framework, "vite");
    assert_eq!(det.out_dir, "dist");

    // Vite source index.html at repo root must not win over dist/.
    write(&project.join("index.html"), "<div id=app></div>\n");
    let root_index = resolve_deploy_target(&project, Some("."));
    assert_eq!(root_index.deploy_root, project.join("dist"));
    assert!(!root_index.needs_build);

    // Vite source only → needs a build.
    let src_only = tmp.join("vite-src-only");
    write(&src_only.join("package.json"), &json!({ "name": "vite-src-only", "scripts": { "build": "echo ok" }, "devDependencies": { "vite": "5.0.0" } }).to_string());
    write(&src_only.join("index.html"), "<div id=app></div>\n");
    let needs = resolve_deploy_target(&src_only, Some("."));
    assert!(needs.needs_build);
    assert_eq!(needs.deploy_root, src_only);

    // A non-site (Slack bot) is refused for want of an index.html.
    let bot = tmp.join("slack-bot");
    write(
        &bot.join("package.json"),
        &json!({ "name": "slack-bot", "dependencies": { "@slack/bolt": "4.0.0" } }).to_string(),
    );
    write(&bot.join("index.js"), "console.log('bot')\n");
    assert!(!resolve_deploy_target(&bot, Some(".")).needs_build);
    let bot_advice = ensure_deployable(&bot, Some("."), true, false).unwrap();
    match bot_advice {
        EnsureResult::Check { advice, .. } => assert_eq!(advice.error.as_deref(), Some("no_index")),
        _ => panic!("expected check"),
    }
    assert!(ensure_deployable(&bot, Some("."), false, false).is_err());

    // Plain static site: ensureAftJson writes once, then is a no-op.
    let plain = tmp.join("plain-site");
    write(&plain.join("index.html"), "<h1>hi</h1>\n");
    assert_eq!(
        aft::init::ensure_aft_json(&plain, false, false)
            .unwrap()
            .as_deref(),
        Some("plain-site")
    );
    assert_eq!(
        aft::init::ensure_aft_json(&plain, false, false).unwrap(),
        None
    );
    let aft_json: Value =
        serde_json::from_str(&std::fs::read_to_string(plain.join("aft.json")).unwrap()).unwrap();
    assert_eq!(
        aft_json.get("runtime").and_then(Value::as_str),
        Some("static")
    );

    let abs_plain = resolve_deploy_target(&tmp.join("elsewhere"), Some(plain.to_str().unwrap()));
    assert_eq!(abs_plain.deploy_root, plain);
    assert_eq!(abs_plain.project_root, plain);

    // Sibling folders under one package.json keep their own site; build output
    // still belongs to the package above it.
    let mono = tmp.join("mono");
    write(&mono.join("package.json"), "{\"name\":\"mono\"}");
    for page in ["one", "two", "dist", "dist/client"] {
        write(&mono.join(page).join("index.html"), "<h1>hi</h1>\n");
    }
    for own in ["one", "two"] {
        let dir = mono.join(own);
        assert_eq!(resolve_deploy_target(&mono, Some(own)).project_root, dir);
        assert_eq!(resolve_deploy_target(&dir, None).project_root, dir);
    }
    for built in ["dist", "dist/client"] {
        assert_eq!(
            resolve_deploy_target(&mono.join(built), None).project_root,
            mono
        );
    }

    // Next.js source is deployable as-is.
    let next_dir = tmp.join("next-app");
    write(
        &next_dir.join("package.json"),
        &json!({ "name": "next-app", "dependencies": { "next": "15.0.0" } }).to_string(),
    );
    write(&next_dir.join("next.config.mjs"), "export default {}\n");
    let next_det = detect_project(&next_dir);
    assert_eq!(next_det.framework, "next-ssr");
    assert_eq!(next_det.runtime, "next");
    match ensure_deployable(&next_dir, Some("."), true, false).unwrap() {
        EnsureResult::Check { advice, .. } => {
            assert_eq!(advice.action, "none");
            assert_eq!(advice.error, None);
        }
        _ => panic!("expected check"),
    }
    match ensure_deployable(&next_dir, Some("."), false, false).unwrap() {
        EnsureResult::Target(t) => assert_eq!(t.deploy_root, next_dir),
        _ => panic!("expected target"),
    }

    // A plain server app uploads its source.
    let express = tmp.join("express-app");
    write(
        &express.join("package.json"),
        &json!({ "name": "express-app", "dependencies": { "express": "4" } }).to_string(),
    );
    write(
        &express.join("server.js"),
        "require('express')().listen(8080)\n",
    );
    match ensure_deployable(&express, Some("."), false, false).unwrap() {
        EnsureResult::Target(t) => {
            assert_eq!(t.kind.as_deref(), Some("source"));
            assert_eq!(t.deploy_root, express);
        }
        _ => panic!("expected target"),
    }
}

#[test]
fn repo_root_guard() {
    std::env::set_var("AFT_PREFLIGHT", "0");
    let tmp = mkdtemp("aft-repo");
    let repo_root = tmp.join("repo-root");
    write(&repo_root.join(".git"), "gitdir: ../real-git\n");
    write(
        &repo_root.join("package.json"),
        &json!({ "name": "repo-root" }).to_string(),
    );
    write(&repo_root.join("index.html"), "<h1>repo</h1>\n");
    for i in 0..520 {
        write(&repo_root.join(format!("f{i}.txt")), "x\n");
    }
    match ensure_deployable(&repo_root, Some("."), true, false).unwrap() {
        EnsureResult::Check { advice, .. } => {
            assert!(!advice.ok);
            assert_eq!(advice.error.as_deref(), Some("repo_root_upload"));
            assert!(advice.fix.contains("dist"));
        }
        _ => panic!("expected check"),
    }
    let err = match ensure_deployable(&repo_root, Some("."), false, false) {
        Err(e) => e,
        Ok(_) => panic!("expected a refusal"),
    };
    assert!(
        err.message.contains("dist") || err.message.contains("built output"),
        "{}",
        err.message
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn upload_prep_skips_and_encodes() {
    let tmp = mkdtemp("aft-files");
    write(&tmp.join("index.html"), "<h1>ok</h1>");
    write(&tmp.join("node_modules/x.js"), "skip me");
    write(&tmp.join("img.bin"), "a\0b");

    let files = aft::deploy::collect_files(&tmp).unwrap();
    let entries: Vec<(String, String)> = files
        .iter()
        .map(|f| {
            (
                f.get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                f.get("encoding")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            )
        })
        .collect();
    assert!(
        entries
            .iter()
            .any(|(p, e)| p == "index.html" && e == "utf8"),
        "{entries:?}"
    );
    assert!(
        entries.iter().any(|(p, e)| p == "img.bin" && e == "base64"),
        "{entries:?}"
    );
    assert!(
        !entries.iter().any(|(p, _)| p.contains("node_modules")),
        "{entries:?}"
    );

    let list = aft::deploy::list_files(&tmp).unwrap();
    assert_eq!(list.len(), 2);

    let _ = std::fs::remove_dir_all(&tmp);
}
