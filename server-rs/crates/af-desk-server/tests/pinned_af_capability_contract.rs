#![forbid(unsafe_code)]

#[path = "common/fake_provider.rs"]
pub mod fake_provider;
#[path = "support/pinned_queued_cap.rs"]
mod pinned_queued_cap;
#[path = "common/sandbox_env.rs"]
pub mod sandbox_env;

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use af_desk_server::features::af_cli::attach::AfAttachConfig;
use af_desk_server::features::af_cli::attach_inbox::{af_action_choice_key, af_action_key};
use af_desk_server::features::af_cli::cli::{
    TestAfExecEnv, build_screen_af_op_argv, default_xdg_af_state_root_if_locked_from,
    resolve_af_executable_with_env, set_test_af_exec_env,
};
use af_desk_server::features::af_cli::compositions::CUSTOM_WORKFLOW_CAPABILITY;
use af_desk_server::features::af_cli::review::{
    AFDESK_AGY_REVIEW_CAPABILITY, AFDESK_REVIEW_CAPABILITY,
};
use af_desk_server::git_env::command_std_without_git_env;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use sandbox_env::SandboxHarness;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;

const BASELINE: [&str; 4] = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"];
const PINNED_CAPABILITIES: [&str; 5] = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"];
const PINNED_VERSION: &str = "2.0.0-alpha.2";
const PINNED_MACOS_ARM64_SHA256: &str =
    "acb0c4f586e9a615ca030090017f3e39fdb041fa8f36c77109f6195984642a7f";

const BLOCKED_PROVIDERS: [&str; 5] = ["claude", "codex", "agy", "omp", "pi"];

fn blocked_provider_path(root: &Path) -> PathBuf {
    let blocked = root.join("blocked-providers");
    fs::create_dir_all(&blocked).expect("create blocked providers dir");
    for name in BLOCKED_PROVIDERS {
        let path = blocked.join(name);
        if !path.exists() {
            let script =
                format!("#!/bin/sh\nprintf 'blocked provider cli: %s\\n' {name} >&2\nexit 97\n");
            fs::write(&path, script).expect("write blocked provider script");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .expect("chmod blocked provider script");
        }
    }
    PathBuf::from(format!("{}:/usr/bin:/bin", blocked.display()))
}

async fn start_pinned_harness(
    label: &str,
    attach: AfAttachConfig,
) -> (SandboxHarness, PathBuf, String, String) {
    start_harness_with_af(label, attach, verified_af).await
}

async fn start_harness_with_af(
    label: &str,
    attach: AfAttachConfig,
    af_source: fn(&Path) -> (PathBuf, String, String),
) -> (SandboxHarness, PathBuf, String, String) {
    let resolved = Mutex::new(None);
    let h =
        SandboxHarness::start_with_attach_and_setup(label, attach, |root, home_dir, data_dir| {
            let (af, digest, version) = af_source(root);
            let state_root = home_dir.join(".local/state/agent-flow");
            fs::create_dir_all(&state_root).expect("create isolated state root");
            let path = blocked_provider_path(root);
            set_test_af_exec_env(
                data_dir.to_path_buf(),
                Some(TestAfExecEnv {
                    home_dir: home_dir.to_path_buf(),
                    state_root,
                    path,
                    tmp_dir: root.to_path_buf(),
                }),
            );
            fs::write(
                data_dir.join("tools.lock.json"),
                json!({
                    "schema": 1,
                    "af": { "path": af, "sha256": digest, "version": version }
                })
                .to_string(),
            )
            .expect("write isolated tools.lock.json");
            *resolved.lock().expect("resolved lock") = Some((af, digest, version));
        })
        .await;
    let (af, digest, version) = resolved
        .into_inner()
        .expect("resolved lock")
        .expect("resolved af");
    (h, af, digest, version)
}

async fn start_without_background_af(label: &str) -> (SandboxHarness, PathBuf, String, String) {
    let attach = AfAttachConfig {
        poll_interval: Duration::from_secs(300),
        ..AfAttachConfig::default()
    };
    start_pinned_harness(label, attach).await
}

fn normalize_macos_system_prefix(path: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        for (link, real) in [("/tmp", "/private/tmp"), ("/var", "/private/var")] {
            if let Ok(rest) = path.strip_prefix(link) {
                return Path::new(real).join(rest);
            }
        }
    }
    path.to_path_buf()
}

fn reject_any_symlink_ancestor(path: &Path, expect_dir: bool) {
    assert!(
        path.is_absolute(),
        "path must be absolute: {}",
        path.display()
    );
    let normalized = normalize_macos_system_prefix(path);
    let mut cur = PathBuf::new();
    for component in normalized.components() {
        assert!(
            !matches!(component, Component::ParentDir),
            "path must not contain '..': {}",
            path.display()
        );
        cur.push(component);
        let meta = fs::symlink_metadata(&cur)
            .unwrap_or_else(|err| panic!("missing {}: {err}", cur.display()));
        assert!(
            !meta.file_type().is_symlink(),
            "path must not traverse a symlink: {}",
            cur.display()
        );
    }
    let meta = fs::symlink_metadata(&normalized)
        .unwrap_or_else(|err| panic!("missing {}: {err}", normalized.display()));
    assert!(
        if expect_dir {
            meta.is_dir()
        } else {
            meta.is_file()
        },
        "unexpected file type at {}",
        normalized.display()
    );
}

fn isolated_state_root(h: &SandboxHarness) -> PathBuf {
    h.home_dir.join(".local/state/agent-flow")
}

fn verified_af(dir: &Path) -> (PathBuf, String, String) {
    let state = env::var_os("AGENT_FLOW_STATE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            default_xdg_af_state_root_if_locked_from(
                env::var("XDG_STATE_HOME").ok().as_deref(),
                env::var("HOME").ok().as_deref(),
            )
            .expect("pinned af requires tools.lock.json in the agent-flow state root")
            .into()
        });
    assert!(
        state.is_absolute(),
        "AGENT_FLOW_STATE_ROOT must be absolute: {}",
        state.display()
    );
    reject_any_symlink_ancestor(&state, true);
    let lock_path = state.join("tools.lock.json");
    reject_any_symlink_ancestor(&lock_path, false);
    let path = resolve_af_executable_with_env(&state, None, None, None).expect("locked af.path");
    reject_any_symlink_ancestor(&path, false);
    let lock: Value = serde_json::from_slice(&fs::read(&lock_path).unwrap()).unwrap();
    let bytes = fs::read(&path).expect("read pinned af");
    let digest = format!("{:x}", Sha256::digest(&bytes));
    assert_eq!(
        lock["af"]["sha256"], digest,
        "tools.lock.json af digest mismatch"
    );
    assert_eq!(
        digest, PINNED_MACOS_ARM64_SHA256,
        "pinned macOS arm64 af digest mismatch"
    );
    let version = lock["af"]["version"].as_str().expect("locked af.version");
    assert_eq!(version, PINNED_VERSION, "unexpected locked af.version");
    let copy = dir.join("af");
    fs::write(&copy, bytes).expect("copy pinned af");
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o755)).expect("chmod pinned af");
    (copy, digest, version.to_owned())
}

fn run(h: &SandboxHarness, program: impl AsRef<OsStr>, args: &[&str], code: i32) -> String {
    let output = command_std_without_git_env(program)
        .env_clear()
        .env("HOME", &h.home_dir)
        .env("XDG_STATE_HOME", h.home_dir.join(".local/state"))
        .env("AGENT_FLOW_STATE_ROOT", isolated_state_root(h))
        .env("TMPDIR", &h.root)
        .env("PATH", blocked_provider_path(&h.root))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(&h.repo_dir)
        .stdin(Stdio::null())
        .args(args)
        .output()
        .expect("run isolated command");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "{args:?}: {stdout}{stderr}"
    );
    if code == 0 {
        stdout
    } else {
        format!("{stderr}{stdout}")
    }
}

fn require_usage(help: &str, command: &str, flags: &[&str]) -> Result<(), String> {
    let usage = help
        .lines()
        .skip_while(|line| !line.starts_with("usage: af "))
        .take_while(|line| {
            !line.trim().is_empty() && (line.starts_with("usage: ") || line.starts_with(' '))
        })
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ");
    let segments = usage
        .trim_start_matches("usage: ")
        .split(" | af ")
        .enumerate()
        .filter_map(|(index, segment)| {
            let invocation = if index == 0 {
                segment.strip_prefix("af ")?
            } else {
                segment
            };
            invocation.strip_prefix(command)?.strip_prefix(' ')
        })
        .collect::<Vec<_>>();
    if segments.is_empty() {
        return Err(format!("missing subcommand: af {command}"));
    }
    for flag in flags {
        if !segments.iter().any(|s| {
            s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .any(|word| word == *flag)
        }) {
            return Err(format!("af {command} missing flag {flag}"));
        }
    }
    Ok(())
}

fn require_kit(kit: &Value, digest: &str, version: &str) -> Result<(), String> {
    for (field, expected) in [
        ("/binary/sha256", json!(digest)),
        ("/kit/version", json!(version)),
        ("/kit/capabilities", json!(PINNED_CAPABILITIES)),
    ] {
        if kit.pointer(field) != Some(&expected) {
            return Err(format!(
                "kit.json {field}: expected {expected}, got {:?}",
                kit.pointer(field)
            ));
        }
    }
    Ok(())
}

async fn assert_desk_claims(
    h: &SandboxHarness,
    repo: &Path,
    caps: &[&str],
    missing_expected: &[&str],
) {
    let (status, project) = h
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({"path":repo,"name":"Contract"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let id = project["project"]["id"].as_str().unwrap();
    let (status, composition) = h
        .request(
            Method::GET,
            &format!("/api/af/compositions?project={id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{composition}");
    assert_eq!(composition["kit"]["capabilities"], json!(caps));
    assert_eq!(
        composition["kit"]["supportsCustomWorkflows"],
        caps.contains(&CUSTOM_WORKFLOW_CAPABILITY)
    );
    let (status, review) = h
        .request(
            Method::GET,
            &format!("/api/af/review/status?projectId={id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert_eq!(review["kitCapabilities"], json!(caps));
    assert_eq!(review["supportsReviewConfig"], false);
    assert_eq!(review["degradedReason"], "kit_too_old");
    assert_eq!(review["maxParallelCap"], 2);
    assert!(
        review["units"]
            .as_array()
            .unwrap()
            .iter()
            .all(|unit| unit["provider"] != "agy")
    );
    let requirements = [
        CUSTOM_WORKFLOW_CAPABILITY,
        AFDESK_REVIEW_CAPABILITY,
        AFDESK_AGY_REVIEW_CAPABILITY,
    ];
    assert_eq!(requirements, ["afdesk/5", "afdesk/6", "afdesk/8"]);
    let missing: Vec<_> = requirements
        .into_iter()
        .filter(|c| !caps.contains(c))
        .collect();
    assert_eq!(missing, missing_expected);
    println!("kit={caps:?}, missing={missing:?}, Desk API gates matched");
}

#[tokio::test]
async fn installed_kit_matches_desk() {
    let (h, af, digest, version) =
        start_pinned_harness("pinned-kit", AfAttachConfig::default()).await;
    run(&h, "git", &["init", "-q"], 0);
    let actual_version = run(&h, &af, &["--version"], 0);
    assert_eq!(actual_version.trim(), format!("af {version}"));
    run(&h, &af, &["install"], 0);
    let relative = ".git/agent-flow/kit/kit.json";
    let kit: Value = serde_json::from_slice(&fs::read(h.repo_dir.join(relative)).unwrap()).unwrap();
    require_kit(&kit, &digest, &version).unwrap();
    println!("af {version}, sha256={digest}");
    assert_desk_claims(
        &h,
        &h.repo_dir,
        &PINNED_CAPABILITIES,
        &["afdesk/6", "afdesk/8"],
    )
    .await;
    let (status, snapshot) = h.request(Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(snapshot["capabilities"]["schema"], 1);
    for id in [
        "af.stage_models",
        "af.parallel_review",
        "af.effort_max",
        "af.unverified_start_models",
    ] {
        assert_eq!(
            snapshot["capabilities"]["items"][id],
            json!({"state":"unavailable","reason":"disabled"}),
            "{id}"
        );
    }
    let old_repo = h.root.join("downgrade-fixture");
    run(&h, "git", &["init", "-q", old_repo.to_str().unwrap()], 0);
    let old_path = old_repo.join(relative);
    fs::create_dir_all(old_path.parent().unwrap()).unwrap();
    let mut old_kit = kit;
    old_kit["kit"]["capabilities"] = json!(BASELINE);
    let error = require_kit(&old_kit, &digest, &version).unwrap_err();
    assert!(error.starts_with("kit.json /kit/capabilities"));
    println!("removed afdesk/5: {error}");
    fs::write(old_path, serde_json::to_vec(&old_kit).unwrap()).unwrap();
    assert_desk_claims(
        &h,
        &old_repo,
        &BASELINE,
        &["afdesk/5", "afdesk/6", "afdesk/8"],
    )
    .await;
    h.shutdown().await;
}

#[tokio::test]
async fn pinned_cli_advertises_desk_commands_and_flags() {
    let (h, af, _, _) = start_pinned_harness("pinned-help", AfAttachConfig::default()).await;
    run(&h, "git", &["init", "-q"], 0);
    let help = run(&h, &af, &["--help"], 0);
    for (command, flags) in [
        ("status", &["--board", "--run", "--summary"][..]),
        (
            "scope exec",
            &["--run", "--role", "--task", "--attempt", "--status-file"],
        ),
        ("composition list", &["--routing", "--brief"]),
        ("start", &["--composition", "--managed"]),
        ("abort", &["--run"]),
        ("pause", &["--run"]),
        ("resume", &["--run"]),
        ("merge", &["--run", "--expect"]),
        ("retro", &["--run", "--json"]),
        ("install", &[]),
    ] {
        require_usage(&help, command, flags).unwrap();
    }
    run(&h, &af, &["install"], 0);
    let run_id = "019a1b2c-3d4e-7f80-9123-456789abcdef";
    let target = json!({"project": ".", "run": run_id});
    for (op, body, code, expected) in [
        ("project-add", json!({"path":"."}), 0, r#""added":true"#),
        ("board", json!({}), 0, r#""cards":[]"#),
        ("reconcile", json!({}), 0, r#""converged":true"#),
        (
            "hold-global",
            json!({"mode":"clear"}),
            2,
            "needs_human: global hold",
        ),
        ("hold", json!({"mode":"clear"}), 2, "needs_human: hold"),
        (
            "claim",
            json!({"project":".","card":"test"}),
            0,
            r#""verb":"host.claim""#,
        ),
        (
            "abort",
            json!({"project":".","requestId":run_id}),
            2,
            "request_not_found:",
        ),
        (
            "abort",
            json!({"project":".","card":"test"}),
            2,
            "origin_not_found:",
        ),
        ("abort-run", target.clone(), 2, "no such run:"),
        ("close", target.clone(), 4, r#""why":"run_not_found""#),
        ("publish", target.clone(), 2, "no such run:"),
        ("pause", target.clone(), 2, "needs_human: pause"),
        ("resume", target.clone(), 2, "needs_human: resume"),
        (
            "merge",
            json!({"run":run_id,"expect":"0123456789abcdef0123456789abcdef01234567"}),
            2,
            "merge: active merge requires a human principal",
        ),
        ("retro", target.clone(), 2, "cannot open run"),
        ("project-remove", json!({"id":"."}), 0, r#""removed":true"#),
    ] {
        let (argv, _) = build_screen_af_op_argv(op, &body, &|_, _| None)
            .unwrap()
            .unwrap();
        let args: Vec<_> = argv.iter().map(String::as_str).collect();
        let result = run(&h, &af, &args, code);
        assert!(result.contains(expected), "{op} {args:?}: {result}");
    }
    for op in ["pm-start", "unhold", "approve", "decide"] {
        let (argv, _) = build_screen_af_op_argv(op, &target, &|_, _| None)
            .unwrap()
            .unwrap();
        assert_eq!(argv[0], op);
        let args: Vec<_> = argv.iter().map(String::as_str).collect();
        let refusal = run(&h, &af, &args, 2);
        assert_eq!(
            refusal.lines().next(),
            Some(format!("af: unknown or unsupported command: \"{}\"", args.join(" ")).as_str())
        );
    }
    assert!(
        build_screen_af_op_argv("act", &target, &|_, _| None)
            .unwrap()
            .is_none(),
        "synthetic af act must never be constructed"
    );
    assert_eq!(
        build_screen_af_op_argv("install", &json!({"project": "proj-c13"}), &|_, _| None)
            .unwrap()
            .unwrap(),
        (
            vec![
                "install".to_string(),
                "--project".to_string(),
                "proj-c13".to_string()
            ],
            true
        )
    );
    for (op, body, usage, expected) in [
        (
            "install",
            json!({"path":"."}),
            run(&h, &af, &["install", "--help"], 0),
            vec!["install", "--root", ".", "--remove-v1-registrations"],
        ),
        ("doctor", json!({}), help.clone(), vec!["doctor"]),
    ] {
        let (argv, _) = build_screen_af_op_argv(op, &body, &|_, _| None)
            .unwrap()
            .unwrap();
        assert_eq!(argv, expected);
        let flags: Vec<_> = argv
            .iter()
            .map(String::as_str)
            .filter(|a| a.starts_with("--"))
            .collect();
        require_usage(&usage, op, &flags).unwrap();
    }
    let start = run(&h, &af, &["start", "--help"], 2);
    let composition = json!({
        "composition": "core-stage1", "route": "route.json", "provider": "claude",
        "model": "claude-fable-5-2", "title": "Contract", "spec": "plan.md", "effort": "high",
        "profile": "default", "allowDirty": true, "reuseExistingWorktree": true, "noApproval": true
    });
    let flow = json!({"flow": "test@1", "reason": "Contract"});
    for (body, required) in [
        (
            composition,
            &[
                "--composition",
                "--route",
                "--model",
                "--managed",
                "--effort",
                "--title",
                "--provider",
                "--spec",
                "--profile",
                "--allow-dirty",
                "--reuse-existing-worktree",
                "--no-approval",
            ][..],
        ),
        (flow, &["--flow", "--reason"]),
    ] {
        let (argv, _) = build_screen_af_op_argv("start", &body, &|_, _| None)
            .unwrap()
            .unwrap();
        assert_eq!(argv.first().map(String::as_str), Some("start"));
        let mut probe: Vec<_> = argv.iter().map(String::as_str).collect();
        probe.extend(["--exec-arg", "contract", "--host"]);
        let flags: Vec<_> = probe
            .iter()
            .copied()
            .filter(|arg| arg.starts_with("--") && *arg != "--host")
            .collect();
        for flag in required.iter().chain(["--request-id", "--origin"].iter()) {
            assert!(flags.contains(flag), "Desk omitted {flag}: {argv:?}");
        }
        require_usage(&start, "start", &flags).unwrap();
        let refusal = run(&h, &af, &probe, 2);
        assert!(
            refusal.lines().next() == Some("af: invalid_args: --host needs a value")
                || refusal.lines().next() == Some("af: start: --host needs a value"),
            "{refusal}"
        );
    }
    assert_eq!(
        require_usage(&start.replace("--model", "--models"), "start", &["--model"]),
        Err("af start missing flag --model".into())
    );
    assert_eq!(
        require_usage(
            &help.replace("af scope exec ", "af scope execute "),
            "scope exec",
            &[]
        ),
        Err("missing subcommand: af scope exec".into())
    );
    h.shutdown().await;
}

async fn registered_project(label: &str) -> (SandboxHarness, String) {
    let (h, af, _, _) = start_without_background_af(label).await;
    run(&h, "git", &["init", "-q"], 0);
    let registration: Value =
        serde_json::from_str(&run(&h, &af, &["project", "add", "."], 0)).unwrap();
    let id = registration["project"]["id"].as_str().unwrap();
    let snapshot = run(&h, &af, &["status", "--all", "--board"], 0);
    assert!(
        af_desk_db::ProjectionWriter::for_data_dir(&h.data_dir)
            .apply_snapshot_json(&snapshot)
            .unwrap()
            .is_complete()
    );
    (h, id.to_owned())
}

#[tokio::test]
async fn desk_reconcile_limits_project_selectors_to_registered_repositories() {
    let (h, id) = registered_project("pinned-reconcile").await;
    let repo = h.repo_dir.canonicalize().unwrap();
    let subdir = repo.join("nested folder");
    fs::create_dir(&subdir).unwrap();
    let file = subdir.join("notes.txt");
    fs::write(&file, "notes").unwrap();
    let endpoint = "/api/af/reconcile";
    for body in [
        json!({"project":repo,"all":true}),
        json!({"project":subdir,"all":true}),
        json!({"project":file,"all":true}),
        json!({"project":id,"all":true}),
    ] {
        let calls_before = count_af_calls(&h.data_dir);
        let (status, response) = h.request(Method::POST, endpoint, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["code"], 0, "{response}");
        let result: Value = serde_json::from_str(response["stdout"].as_str().unwrap()).unwrap();
        assert_eq!(result["converged"], true, "{result}");
        af_call_after(
            &h.data_dir,
            calls_before,
            &json!(["reconcile", "--project", id, "--all"]),
        );
    }

    run(&h, "git", &["init", "-q", "other"], 0);
    let escape = repo.join("escape");
    std::os::unix::fs::symlink(&h.home_dir, &escape).unwrap();
    let before = count_af_calls(&h.data_dir);
    for path in [
        h.home_dir.clone(),
        repo.join("other"),
        repo.join("missing"),
        escape,
    ] {
        let (status, response) = h
            .request(
                Method::POST,
                endpoint,
                Some(json!({"project":path,"all":true})),
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path:?}: {response}");
        assert_eq!(response["error"]["code"], "project_not_found");
    }
    let (status, response) = h
        .request(
            Method::POST,
            endpoint,
            Some(json!({"project":id,"argv":["--project",repo,"--all"]})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
    assert_eq!(response["error"]["code"], "invalid_request");
    assert_eq!(count_af_calls(&h.data_dir), before);
    h.shutdown().await;
}

#[tokio::test]
async fn desk_reconcile_matches_aliases_once_and_rejects_duplicate_registered_roots() {
    let (h, id) = registered_project("pinned-reconcile-alias").await;
    let af = h.root.join("af");
    let mut board: Value =
        serde_json::from_str(&run(&h, &af, &["status", "--all", "--board"], 0)).unwrap();
    let repo = h.repo_dir.canonicalize().unwrap();
    let alias = h.root.join("repo-alias");
    std::os::unix::fs::symlink(&repo, &alias).unwrap();
    let mut other = board["projects"][0].clone();
    assert_eq!(other["id"], id);
    other["id"] = json!("second-project");
    board["projects"][0]["path"] = json!(alias);
    let projection = af_desk_db::ProjectionWriter::for_data_dir(&h.data_dir);
    assert!(
        projection
            .apply_snapshot_json(&board.to_string())
            .unwrap()
            .is_complete()
    );
    let request = json!({"project":repo,"all":true});
    let (status, response) = h
        .request(Method::POST, "/api/af/reconcile", Some(request.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["code"], 0, "{response}");
    board["projects"].as_array_mut().unwrap().push(other);
    assert!(
        projection
            .apply_snapshot_json(&board.to_string())
            .unwrap()
            .is_complete()
    );
    let before = count_af_calls(&h.data_dir);
    let (status, response) = h
        .request(Method::POST, "/api/af/reconcile", Some(request))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{response}");
    assert_eq!(count_af_calls(&h.data_dir), before);
    h.shutdown().await;
}

#[tokio::test]
async fn desk_diagnostics_argv_reads_pinned_board() {
    let (h, id) = registered_project("pinned-board").await;
    for (endpoint, body) in [
        ("/api/af/diagnostics/compare", json!({"projectId":id})),
        ("/api/af/board", json!({"project":id})),
    ] {
        let calls_before = count_af_calls(&h.data_dir);
        let (status, response) = h.request(Method::POST, endpoint, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["code"], 0, "{response}");
        let board: Value = serde_json::from_str(response["stdout"].as_str().unwrap()).unwrap();
        assert_eq!(board["project"]["id"], id);
        assert_eq!(
            board["project"]["path"],
            json!(h.repo_dir.canonicalize().unwrap())
        );
        assert!(board["cards"].is_array(), "{board}");
        af_call_after(&h.data_dir, calls_before, &json!(["status", "--board"]));
    }
    h.shutdown().await;
}

async fn send_with_bearer(
    port: u16,
    method: Method,
    path: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("json"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    if !payload.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(Bytes::from(payload)))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

fn af_call_after(data_dir: &Path, calls_before: usize, argv: &Value) -> Value {
    let audit = fs::read_to_string(data_dir.join("af-calls.jsonl")).unwrap();
    audit
        .lines()
        .filter(|line| !line.trim().is_empty())
        .skip(calls_before)
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|call| &call["argv"] == argv)
        .unwrap_or_else(|| panic!("no new af call {argv} after {calls_before} in {audit}"))
}

fn count_af_calls(data_dir: &Path) -> usize {
    fs::read_to_string(data_dir.join("af-calls.jsonl"))
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

#[tokio::test]
async fn desk_act_and_install_enforce_board_revalidation_human_surface_and_computed_inbox() {
    let (h, _, _, _) = start_without_background_af("pinned-act-inbox").await;
    run(&h, "git", &["init", "-q"], 0);
    let repo_path = h.repo_dir.canonicalize().unwrap();
    let (st, added) = h
        .request(
            Method::POST,
            "/api/af/project-add",
            Some(json!({ "path": repo_path })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{added}");
    assert_eq!(added["code"], 0, "{added}");
    let registration: Value =
        serde_json::from_str(added["stdout"].as_str().unwrap_or("")).expect("project-add json");
    let project_id = registration["project"]["id"].as_str().unwrap().to_string();

    let approve_argv = json!([
        "continue",
        "--run",
        "019a1b2c-3d4e-7f80-9123-456789abcd01",
        "--approve",
        "appr-tok-1"
    ]);
    let approve_action = json!({
        "op": "approve",
        "label": "작업 승인하기",
        "approval_id": "appr-tok-1",
        "question": "승인 필요 작업",
        "argv": approve_argv
    });
    let approve_key = af_action_key(&approve_action).expect("approve action key");

    let wt_path = repo_path.join("wt/decision").display().to_string();
    let legacy_choice_argv = json!([
        "decision",
        "answer",
        "--worktree",
        wt_path,
        "--run",
        "019a1b2c-3d4e-7f80-9123-456789abcd02",
        "--option",
        "1",
        "--",
        "dec-e2e"
    ]);
    let valid_choice_argv = json!([
        "decision",
        "answer",
        "--worktree",
        wt_path,
        "--run",
        "019a1b2c-3d4e-7f80-9123-456789abcd02",
        "--option",
        "2",
        "--if-unanswered",
        "--",
        "dec-e2e"
    ]);
    let legacy_choice = json!({
        "label": "빠르게 실행",
        "value": "fast",
        "argv": legacy_choice_argv
    });
    let valid_choice = json!({
        "label": "안전하게 실행",
        "value": "safe",
        "argv": valid_choice_argv
    });
    let decide_action = json!({
        "op": "decide",
        "decision": "dec-e2e",
        "question": "실행 방식을 선택하세요",
        "choices": [legacy_choice, valid_choice]
    });
    let decide_key = af_action_key(&decide_action).expect("decide action key");
    let legacy_choice_key = af_action_choice_key(&legacy_choice).expect("legacy choice key");
    let valid_choice_key = af_action_choice_key(&valid_choice).expect("valid choice key");

    let spec_action = json!({
        "op": "spec_approve",
        "label": "규격 승인",
        "rev": 2,
        "delta": "update contract",
        "argv": ["spec", "approve", "--worktree", wt_path, "rev-2"]
    });
    let dup_action = json!({
        "op": "approve",
        "label": "중복 승인",
        "approval_id": "dup-tok",
        "argv": [
            "continue",
            "--run",
            "019a1b2c-3d4e-7f80-9123-456789abcd03",
            "--approve",
            "dup-tok"
        ]
    });
    let dup_key = af_action_key(&dup_action).expect("dup key");

    let seeded_board = json!({
        "schema": "af-board/1",
        "state_root": "/custom/mismatch/state",
        "projects": [{
            "id": project_id,
            "path": repo_path,
            "board": {
                "cards": [
                    {
                        "key": "card-approve",
                        "origin": "card:card-approve",
                        "title": "승인 카드",
                        "provider": "claude",
                        "host": "host-1",
                        "request_id": "req-app",
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                        "card_state": "NEEDS_YOU"
                    },
                    {
                        "key": "card-decide",
                        "origin": "card:card-decide",
                        "title": "결정 카드",
                        "provider": "claude",
                        "host": "host-1",
                        "request_id": "req-dec",
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd02",
                        "card_state": "NEEDS_YOU"
                    },
                    {
                        "key": "card-dup",
                        "origin": "card:card-dup",
                        "title": "중복 카드",
                        "provider": "claude",
                        "host": "host-1",
                        "request_id": "req-dup",
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd03",
                        "card_state": "NEEDS_YOU"
                    },
                    {
                        "key": "card-stale",
                        "origin": "card:card-stale",
                        "title": "진행중 카드",
                        "provider": "claude",
                        "host": "host-1",
                        "request_id": "req-stale",
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd04",
                        "card_state": "WORKING"
                    }
                ],
                "runs": [
                    {
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                        "desired": "live",
                        "card_state": "NEEDS_YOU",
                        "actions": [approve_action, spec_action]
                    },
                    {
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd02",
                        "desired": "live",
                        "card_state": "NEEDS_YOU",
                        "actions": [decide_action]
                    },
                    {
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd03",
                        "desired": "live",
                        "card_state": "NEEDS_YOU",
                        "actions": [dup_action, dup_action]
                    },
                    {
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd04",
                        "desired": "live",
                        "card_state": "WORKING",
                        "worktree": wt_path,
                        "actions": [approve_action]
                    }
                ]
            }
        }]
    });
    let report = af_desk_db::ProjectionWriter::for_data_dir(&h.data_dir)
        .apply_snapshot_json(&seeded_board.to_string())
        .unwrap();
    assert!(report.is_complete(), "{report:?}");

    let (st, inbox_resp) = h.request(Method::GET, "/api/inbox", None).await;
    assert_eq!(st, StatusCode::OK, "{inbox_resp}");
    let inbox_items = inbox_resp
        .as_array()
        .unwrap_or_else(|| panic!("expected inbox array, got: {inbox_resp}"));
    let ids: Vec<&str> = inbox_items
        .iter()
        .filter_map(|i| i["id"].as_str())
        .collect();
    assert!(
        ids.contains(&format!("af:{project_id}:card-approve:approval:0").as_str()),
        "missing approval inbox item: {ids:?}"
    );
    assert!(
        ids.contains(&format!("af:{project_id}:card-approve:spec_approval:1").as_str()),
        "missing spec_approval inbox item: {ids:?}"
    );
    assert!(
        ids.contains(&format!("af:{project_id}:card-decide:question:0").as_str()),
        "missing question inbox item: {ids:?}"
    );
    let db = af_desk_db::DeskDb::open(
        &h.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    assert!(
        db.list_inbox(None, None, 100).expect("db inbox").is_empty(),
        "computed af inbox items must never be persisted in DB"
    );

    let calls_before = count_af_calls(&h.data_dir);
    let (st, install_ok) = h
        .request(
            Method::POST,
            "/api/af/install",
            Some(json!({ "project": project_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{install_ok}");
    assert_eq!(install_ok["code"], 0, "{install_ok}");
    let install_call = af_call_after(
        &h.data_dir,
        calls_before,
        &json!(["install", "--project", project_id]),
    );
    assert_eq!(install_call["human"], true);
    assert_eq!(install_call["kind"], "write");

    let (st, install_missing) = h
        .request(
            Method::POST,
            "/api/af/install",
            Some(json!({ "project": "unregistered-id-9999" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{install_missing}");
    assert_eq!(install_missing["code"], 2, "{install_missing}");
    assert!(
        install_missing["stderr"]
            .as_str()
            .unwrap_or("")
            .contains("project_not_found"),
        "{install_missing}"
    );

    let calls_before = count_af_calls(&h.data_dir);
    let (st, hold_clear) = h
        .request(
            Method::POST,
            "/api/af/hold",
            Some(json!({ "project": project_id, "mode": "clear" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hold_clear}");
    assert_eq!(hold_clear["code"], 0, "{hold_clear}");
    let hold_call = af_call_after(&h.data_dir, calls_before, &json!(["hold", "--clear"]));
    assert_eq!(hold_call["human"], true);

    for (endpoint, body, expected_argv) in [
        (
            "/api/af/abort",
            json!({ "project": project_id, "card": "card-approve" }),
            json!(["abort", "--origin", "card:card-approve"]),
        ),
        (
            "/api/af/abort",
            json!({ "project": project_id, "requestId": "019a1b2c-3d4e-7f80-9123-456789abcd01" }),
            json!(["abort", "--request", "019a1b2c-3d4e-7f80-9123-456789abcd01"]),
        ),
        (
            "/api/af/abort-run",
            json!({ "project": project_id, "run": "019a1b2c-3d4e-7f80-9123-456789abcd01" }),
            json!(["abort", "--run", "019a1b2c-3d4e-7f80-9123-456789abcd01"]),
        ),
        (
            "/api/af/pause",
            json!({ "project": project_id, "run": "019a1b2c-3d4e-7f80-9123-456789abcd01" }),
            json!(["pause", "--run", "019a1b2c-3d4e-7f80-9123-456789abcd01"]),
        ),
        (
            "/api/af/resume",
            json!({ "project": project_id, "run": "019a1b2c-3d4e-7f80-9123-456789abcd01" }),
            json!(["resume", "--run", "019a1b2c-3d4e-7f80-9123-456789abcd01"]),
        ),
    ] {
        let calls_before = count_af_calls(&h.data_dir);
        let (st, op_resp) = h.request(Method::POST, endpoint, Some(body)).await;
        assert_eq!(st, StatusCode::OK, "{endpoint}: {op_resp}");
        assert!(
            !op_resp["stderr"]
                .as_str()
                .unwrap_or("")
                .contains("needs_human"),
            "{endpoint} must carry AF_HUMAN_SURFACE=1: {op_resp}"
        );
        let call = af_call_after(&h.data_dir, calls_before, &expected_argv);
        assert_eq!(call["human"], true, "{endpoint}");
        assert_eq!(call["kind"], "write", "{endpoint}");
    }

    let (st, hold_set) = h
        .request(
            Method::POST,
            "/api/af/hold-global",
            Some(json!({ "mode": "pause" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hold_set}");
    assert_eq!(
        hold_set["code"], 0,
        "real pinned af hold --global --pause must exit 0: {hold_set}"
    );
    let (st, compare_held) = h
        .request(
            Method::POST,
            "/api/af/diagnostics/compare",
            Some(json!({ "projectId": project_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{compare_held}");
    assert_eq!(compare_held["code"], 0, "{compare_held}");
    let board_held: Value = serde_json::from_str(compare_held["stdout"].as_str().unwrap().trim())
        .expect("held board json");
    assert_eq!(
        board_held["control"]["hold"]["mode"], "pause",
        "real pinned af ledger must reflect active hold: {board_held}"
    );
    let (st, hold_cleared) = h
        .request(
            Method::POST,
            "/api/af/hold-global",
            Some(json!({ "mode": "clear" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hold_cleared}");
    assert_eq!(
        hold_cleared["code"], 0,
        "real pinned af hold --global --clear must exit 0: {hold_cleared}"
    );
    let (st, compare_cleared) = h
        .request(
            Method::POST,
            "/api/af/diagnostics/compare",
            Some(json!({ "projectId": project_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{compare_cleared}");
    assert_eq!(compare_cleared["code"], 0, "{compare_cleared}");
    let board_cleared: Value =
        serde_json::from_str(compare_cleared["stdout"].as_str().unwrap().trim())
            .expect("cleared board json");
    assert!(
        board_cleared["control"]["hold"].is_null(),
        "real pinned af ledger must reflect cleared hold: {board_cleared}"
    );

    let (st, issued) = h
        .request(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "scope": "mobile:standard", "allowLoopback": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{issued}");
    let pair_code = issued["code"].as_str().unwrap().to_string();
    let (st, exchanged) = send_with_bearer(
        h.server().port(),
        Method::POST,
        "/api/auth/pair/exchange",
        None,
        Some(json!({
            "code": pair_code,
            "deviceName": "StdActPhone",
            "scope": "mobile:standard"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{exchanged}");
    let std_token = exchanged["sessionToken"].as_str().unwrap().to_string();

    let (st, issued_ro) = h
        .request(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "scope": "mobile:readonly", "allowLoopback": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{issued_ro}");
    let ro_code = issued_ro["code"].as_str().unwrap().to_string();
    let (st, exchanged_ro) = send_with_bearer(
        h.server().port(),
        Method::POST,
        "/api/auth/pair/exchange",
        None,
        Some(json!({
            "code": ro_code,
            "deviceName": "ReadonlyActPhone",
            "scope": "mobile:readonly"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{exchanged_ro}");
    let ro_token = exchanged_ro["sessionToken"].as_str().unwrap().to_string();

    let calls_before_rejections = count_af_calls(&h.data_dir);

    let (st, ro_denied) = send_with_bearer(
        h.server().port(),
        Method::POST,
        "/api/af/act",
        Some(&ro_token),
        Some(json!({
            "project": project_id,
            "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
            "op": "approve",
            "index": 0,
            "action_key": approve_key
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_denied}");
    assert_ne!(ro_denied["error"]["code"], "owner_approval_required");

    let (st, phone_stale) = send_with_bearer(
        h.server().port(),
        Method::POST,
        "/api/af/act",
        Some(&std_token),
        Some(json!({
            "project": project_id,
            "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
            "op": "approve",
            "index": 0,
            "action_key": "mismatched-key"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{phone_stale}");
    assert_eq!(phone_stale["error"]["code"], "action_unavailable");

    for (expected_status, expected_code, payload) in [
        (
            StatusCode::BAD_REQUEST,
            "invalid_request",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                "op": "approve",
                "index": 0
            }),
        ),
        (
            StatusCode::BAD_REQUEST,
            "invalid_request",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                "op": "approve",
                "index": 0,
                "action_key": approve_key,
                "argv": ["status"]
            }),
        ),
        (
            StatusCode::CONFLICT,
            "action_unavailable",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                "op": "approve",
                "index": 0,
                "action_key": "mismatched-key"
            }),
        ),
        (
            StatusCode::CONFLICT,
            "action_unavailable",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                "op": "approve",
                "index": 1,
                "action_key": approve_key
            }),
        ),
        (
            StatusCode::CONFLICT,
            "action_unavailable",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd02",
                "op": "decide",
                "index": 0,
                "action_key": decide_key,
                "choice": "빠르게 실행",
                "choice_key": legacy_choice_key
            }),
        ),
        (
            StatusCode::CONFLICT,
            "action_unavailable",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd03",
                "op": "approve",
                "index": 0,
                "action_key": dup_key
            }),
        ),
        (
            StatusCode::CONFLICT,
            "action_unavailable",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd04",
                "op": "approve",
                "index": 0,
                "action_key": approve_key
            }),
        ),
    ] {
        let (st, resp) = h.request(Method::POST, "/api/af/act", Some(payload)).await;
        assert_eq!(st, expected_status, "{resp}");
        assert_eq!(resp["error"]["code"], expected_code, "{resp}");
    }

    assert_eq!(
        count_af_calls(&h.data_dir),
        calls_before_rejections,
        "rejected /api/af/act calls must produce 0 CLI invocations"
    );

    let count_write_calls = |dir: &Path| {
        fs::read_to_string(dir.join("af-calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|v| v["kind"] == "write")
            .count()
    };
    let writes_before_forged = count_write_calls(&h.data_dir);

    let (st, forged_approve) = h
        .request(
            Method::POST,
            "/api/af/act",
            Some(json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                "op": "approve",
                "index": 0,
                "action_key": approve_key
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{forged_approve}");
    assert_eq!(forged_approve["error"]["code"], "action_unavailable");

    let (st, forged_decide) = h
        .request(
            Method::POST,
            "/api/af/act",
            Some(json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd02",
                "op": "decide",
                "index": 0,
                "action_key": decide_key,
                "choice": "안전하게 실행",
                "choice_key": valid_choice_key
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{forged_decide}");
    assert_eq!(forged_decide["error"]["code"], "action_unavailable");
    assert_eq!(
        count_write_calls(&h.data_dir),
        writes_before_forged,
        "stale/forged projection rows absent from real pinned af ledger must produce 0 write CLI calls"
    );

    h.shutdown().await;
}

fn read_af_calls(data_dir: &Path) -> Vec<Value> {
    fs::read_to_string(data_dir.join("af-calls.jsonl"))
        .expect("af-calls.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect()
}

fn is_review_or_floor_af_call(call: &Value) -> bool {
    let Some(argv) = call["argv"].as_array() else {
        return false;
    };
    argv.iter()
        .any(|arg| matches!(arg.as_str(), Some("review" | "--review-floor")))
        || argv
            .windows(2)
            .any(|pair| pair[0].as_str() == Some("project") && pair[1].as_str() == Some("set"))
}

#[tokio::test]
async fn pinned_kit_refuses_review_policy_writes_as_kit_too_old_without_af_review_set() {
    let (h, id) = registered_project("pinned-review-policy").await;
    let af = h.root.join("af");
    run(&h, &af, &["install"], 0);
    let kit: Value =
        serde_json::from_slice(&fs::read(h.repo_dir.join(".git/agent-flow/kit/kit.json")).unwrap())
            .unwrap();
    assert_eq!(kit["kit"]["capabilities"], json!(PINNED_CAPABILITIES));
    let refused_set = run(
        &h,
        &af,
        &["review", "set", "--project", &id, "--policy-stdin"],
        2,
    );
    assert!(
        refused_set.contains("unknown or unsupported command: \"review set --policy-stdin\""),
        "{refused_set}"
    );
    let refused_floor = run(
        &h,
        &af,
        &["project", "set", &id, "--review-floor", "single"],
        2,
    );
    assert!(
        refused_floor.contains("unknown or unsupported command")
            && (refused_floor.contains("project set") || refused_floor.contains("--review-floor")),
        "{refused_floor}"
    );

    let (board_status, board_response) = h
        .request(Method::POST, "/api/af/board", Some(json!({"project": id})))
        .await;
    assert_eq!(board_status, StatusCode::OK, "{board_response}");
    assert_eq!(board_response["code"], 0, "{board_response}");
    let calls_before = read_af_calls(&h.data_dir);
    assert!(
        calls_before
            .iter()
            .any(|call| call["argv"] == json!(["status", "--board"])),
        "expected read-only af status call in af-calls.jsonl: {calls_before:?}"
    );

    let (status, review) = h
        .request(
            Method::GET,
            &format!("/api/af/review/status?projectId={id}&refresh=1"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert_eq!(review["supportsReviewConfig"], false, "{review}");
    assert_eq!(review["supportsPolicyConfig"], false, "{review}");
    assert_eq!(review["degradedReason"], "kit_too_old", "{review}");

    let policy = json!({
        "projectId": id,
        "revision": "rev-1",
        "parallel": true,
        "maxRounds": 2,
        "slots": [{
            "id": "slot-claude-a",
            "primary": {"provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high"},
            "backups": [{"provider": "codex", "accountId": "acc-x1", "model": "gpt-6-3-astra", "effort": "high"}]
        }]
    });
    let legacy = json!({
        "projectId": id,
        "slots": [{"provider": "claude"}, {"provider": "codex"}],
        "maxParallel": 2
    });
    let floor = json!({"projectId": id, "floor": "single", "confirm": true});
    for (method, endpoint, body) in [
        (Method::PUT, "/api/af/review/config", policy),
        (Method::PUT, "/api/af/review/config", legacy),
        (Method::POST, "/api/af/review/floor", floor),
    ] {
        let (status, response) = h.request(method, endpoint, Some(body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{endpoint}: {response}");
        assert_eq!(
            response["error"]["code"], "kit_too_old",
            "{endpoint}: {response}"
        );
    }
    let all_calls = read_af_calls(&h.data_dir);
    assert_eq!(all_calls.len(), calls_before.len(), "{all_calls:?}");
    assert!(
        all_calls
            .iter()
            .any(|call| call["argv"] == json!(["status", "--board"])),
        "expected recorded read-only status call in af-calls.jsonl: {all_calls:?}"
    );
    let forbidden_calls: Vec<Value> = all_calls
        .into_iter()
        .filter(is_review_or_floor_af_call)
        .collect();
    assert_eq!(forbidden_calls, Vec::<Value>::new());

    let (status, snapshot) = h.request(Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        snapshot["capabilities"]["items"]["af.parallel_review"],
        json!({"state":"unavailable","reason":"disabled"})
    );
    h.shutdown().await;
}

fn core_af_of_this_tree(dir: &Path) -> (PathBuf, String, String) {
    let built = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../core/target/release/af");
    let bytes = fs::read(&built).unwrap_or_else(|err| {
        panic!(
            "{}: {err}; run `python3 tools/dev-check.py core-build` first",
            built.display()
        )
    });
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let copy = dir.join("af");
    fs::write(&copy, bytes).expect("copy core af");
    fs::set_permissions(&copy, fs::Permissions::from_mode(0o755)).expect("chmod core af");
    (copy, digest, PINNED_VERSION.to_owned())
}

const BINDING_WORKER: &str = r#"#!/bin/sh
sid="desk-worker-$$"
mkdir -p .agent-flow-scratch
printf '{"type":"system","subtype":"init","session_id":"%s"}\n' "$sid"
esc() { printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g' | awk '{printf "%s%s", s, $0; s="\\n"}'; }
ws=$(basename "$PWD")
cmd=$(for a in "$@"; do printf '%s\n' "$a"; done | sed -n 's/.*`\(af continue --worktree [^`]*\)`.*/\1/p')
call() {
  out=$(eval "$1" 2>> .agent-flow-scratch/"$sid".err)
  printf '{"session_id":"%s","cwd":"%s","tool_name":"Bash","tool_use_id":"toolu_1","hook_event_name":"PostToolUse","tool_input":{"command":"%s"},"tool_response":{"stdout":"%s","stderr":"","interrupted":false,"isImage":false}}' \
    "$sid" "$(esc "$PWD")" "$(esc "$1")" "$(esc "$out")" \
    | af hook bind-host-worktree --host claude >> .agent-flow-scratch/"$sid".hook 2>> .agent-flow-scratch/"$sid".err
}
printf '%s' "$cmd" > .agent-flow-scratch/last-take-over
[ -z "$cmd" ] || call "$cmd"
call "af continue --worktree $ws"
printf '%s\n' "$sid" >> .agent-flow-scratch/desk-workers
exit 0
"#;

fn hook(h: &SandboxHarness, af: &Path, ws: &Path, name: &str, payload: &Value) -> String {
    use std::io::Write;
    let mut args = vec!["hook", name];
    if name == "bind-host-worktree" || name == "session-render" {
        args.extend(["--host", "claude"]);
    }
    let mut child = command_std_without_git_env(af)
        .env_clear()
        .env("HOME", &h.home_dir)
        .env("XDG_STATE_HOME", h.home_dir.join(".local/state"))
        .env("AGENT_FLOW_STATE_ROOT", isolated_state_root(h))
        .env("PATH", blocked_provider_path(&h.root))
        .current_dir(ws)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hook");
    child
        .stdin
        .take()
        .expect("hook stdin")
        .write_all(payload.to_string().as_bytes())
        .expect("write hook payload");
    let out = child.wait_with_output().expect("hook output");
    assert!(
        out.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("hook stdout")
}

struct RealRun {
    id: String,
    ws: PathBuf,
}

fn start_real_run(h: &SandboxHarness, af: &Path, host: &str, card: &str, n: u32) -> RealRun {
    let spec = h.root.join("spec.md");
    fs::write(&spec, "- S1: the change works (verify: manual)\n").expect("write spec");
    let request = format!("0190a1b2-c3d4-7e5f-8a9b-{n:012}");
    let started = run(
        h,
        af,
        &[
            "start",
            "--composition",
            "core-stage1",
            "--spec",
            spec.to_str().expect("spec path"),
            "--request-id",
            &request,
            "--origin",
            card,
            "--host",
            host,
            "--provider",
            "claude",
            "--exec-arg",
            "--permission-mode",
            "--exec-arg",
            "auto",
        ],
        0,
    );
    let id = started
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|line| line["run"].as_str().map(ToString::to_string))
        .expect("started run");
    let ws = PathBuf::from(
        real_board_row(h, af, &id)["worktree"]
            .as_str()
            .expect("run worktree"),
    );
    let git = |args: &[&str]| {
        let mut full = vec!["-C", ws.to_str().expect("ws path")];
        full.extend(args);
        run(h, "git", &full, 0)
    };
    git(&["add", "-f", "--", ".agent-flow/spec.md"]);
    git(&[
        "-c",
        "user.name=w",
        "-c",
        "user.email=w@e",
        "commit",
        "-q",
        "-m",
        "spec",
    ]);
    let plan = h.root.join(format!("plan-{n}.json"));
    fs::write(
        &plan,
        json!({"schema": 1, "spec_rev": 1, "tasks": [{"task_id": "t1", "title": "the work",
            "criteria": ["S1"], "write_scope": ["**"]}]})
        .to_string(),
    )
    .expect("write plan");
    run(h, af, &["continue", "--run", &id], 0);
    run(
        h,
        af,
        &[
            "plan",
            "submit",
            plan.to_str().expect("plan path"),
            "--run",
            &id,
        ],
        0,
    );
    run(h, af, &["continue", "--run", &id], 0);
    RealRun { id, ws }
}

fn real_board_row(h: &SandboxHarness, af: &Path, id: &str) -> Value {
    let board: Value =
        serde_json::from_str(&run(h, af, &["status", "--board", "--run", id], 0)).expect("board");
    board["runs"][0].clone()
}

fn bind_session(h: &SandboxHarness, af: &Path, real: &RealRun, session: &str) {
    let command = format!("af continue --run {}", real.id);
    let stdout = run(h, af, &["continue", "--run", &real.id], 0);
    hook(
        h,
        af,
        &real.ws,
        "bind-host-worktree",
        &json!({"session_id": session, "cwd": real.ws, "tool_name": "Bash", "tool_use_id": "toolu_1",
            "hook_event_name": "PostToolUse", "tool_input": {"command": command},
            "tool_response": {"stdout": stdout, "stderr": "", "interrupted": false, "isImage": false}}),
    );
    assert_eq!(real_board_row(h, af, &real.id)["owner_session_id"], session);
}

fn session_start(
    h: &SandboxHarness,
    af: &Path,
    real: &RealRun,
    session: &str,
    source: &str,
) -> String {
    hook(
        h,
        af,
        &real.ws,
        "session-render",
        &json!({"session_id": session, "cwd": real.ws, "hook_event_name": "SessionStart",
            "source": source, "transcript_path": h.root.join("transcript.jsonl")}),
    )
}

fn attempt_token(h: &SandboxHarness, af: &Path, real: &RealRun, session: &str) -> String {
    let raw = session_start(h, af, real, session, "compact");
    raw.split("AF_ATTEMPT_TOKEN=")
        .nth(1)
        .unwrap_or_else(|| panic!("no attempt token for {session}: {raw}"))
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect()
}

fn render_with(h: &SandboxHarness, af: &Path, id: &str, token: &str) -> String {
    let script = format!(
        "AF_ATTEMPT_TOKEN={token} exec {} render --task t1 --run {id} 2>/dev/null",
        af.display()
    );
    let output = command_std_without_git_env("/bin/sh")
        .env_clear()
        .env("HOME", &h.home_dir)
        .env("XDG_STATE_HOME", h.home_dir.join(".local/state"))
        .env("AGENT_FLOW_STATE_ROOT", isolated_state_root(h))
        .env("PATH", blocked_provider_path(&h.root))
        .current_dir(&h.repo_dir)
        .args(["-c", &script])
        .output()
        .expect("render");
    String::from_utf8(output.stdout).expect("render stdout")
}

fn last_worker(real: &RealRun) -> String {
    fs::read_to_string(real.ws.join(".agent-flow-scratch/desk-workers"))
        .unwrap_or_default()
        .lines()
        .last()
        .unwrap_or_default()
        .to_string()
}

async fn tick_and_wait(h: &SandboxHarness) {
    let attach = h.server().af_attach().expect("attach supervisor");
    let report = attach.tick_once().await;
    assert!(!report.attached_runs.is_empty(), "{report:?}");
    for _ in 0..1200 {
        if attach.attach_status().active_runs.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("workers still running: {:?}", attach.attach_status());
}

#[tokio::test]
async fn desk_takes_over_only_its_own_finished_worker_with_the_core_of_this_tree() {
    use af_desk_db::af_attach_worker_sessions::AttachWorkerStart;
    use af_desk_server::session_cli_process::capture_attach_supervisor;
    use std::os::unix::process::CommandExt;

    let (h, af, _, _) = start_harness_with_af(
        "core-take-over",
        AfAttachConfig {
            poll_interval: Duration::from_secs(300),
            exit_rewake_delay: Duration::from_secs(300),
            admit_wait_timeout: Duration::from_secs(20),
            ..AfAttachConfig::default()
        },
        core_af_of_this_tree,
    )
    .await;
    let claude = h.root.join("claude-worker");
    fs::write(&claude, BINDING_WORKER).expect("write worker");
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).expect("chmod worker");
    let lock = json!({"schema": 1, "af": {"path": af}, "providers": {"claude": {"path": claude}}});
    for dir in [h.data_dir.clone(), isolated_state_root(&h)] {
        fs::write(dir.join("tools.lock.json"), lock.to_string()).expect("write tools.lock.json");
    }
    run(&h, "git", &["init", "-q", "-b", "main"], 0);
    fs::write(h.repo_dir.join("README.md"), "base\n").expect("write readme");
    run(&h, "git", &["add", "README.md"], 0);
    run(
        &h,
        "git",
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@e",
            "commit",
            "-q",
            "-m",
            "base",
        ],
        0,
    );
    run(&h, &af, &["install"], 0);
    run(&h, &af, &["scope", "init"], 0);
    run(&h, &af, &["project", "add", "."], 0);
    let host = run(&h, &af, &["host", "id"], 0).trim().to_string();

    let desk = start_real_run(&h, &af, &host, "card:desk", 1);
    let person = start_real_run(&h, &af, &host, "card:person", 2);
    bind_session(&h, &af, &person, "person-in-a-terminal");
    tick_and_wait(&h).await;
    let first = last_worker(&desk);
    let before = real_board_row(&h, &af, &desk.id);
    assert_eq!(before["owner_session_id"], first, "{before}");
    let old_token = attempt_token(&h, &af, &desk, &first);
    assert!(!render_with(&h, &af, &desk.id, &old_token).is_empty());

    tick_and_wait(&h).await;
    let second = last_worker(&desk);
    assert_ne!(first, second);
    let after = real_board_row(&h, &af, &desk.id);
    assert_eq!(after["owner_session_id"], second, "{after}");
    assert_eq!(
        after["attempt"]["n"].as_u64(),
        before["attempt"]["n"].as_u64().map(|n| n + 1),
        "{after}"
    );
    let new_token = attempt_token(&h, &af, &desk, &second);
    assert_ne!(old_token, new_token);
    assert_eq!(render_with(&h, &af, &desk.id, &old_token), "");
    assert!(!render_with(&h, &af, &desk.id, &new_token).is_empty());

    let row = real_board_row(&h, &af, &person.id);
    assert_eq!(row["owner_session_id"], "person-in-a-terminal", "{row}");
    assert_eq!(row["attempt"]["n"], before["attempt"]["n"], "{row}");
    run(&h, &af, &["abort", "--run", &person.id], 0);

    let running = start_real_run(&h, &af, &host, "card:running", 3);
    bind_session(&h, &af, &running, "still-running");
    let mut live = command_std_without_git_env("/bin/sleep")
        .arg("600")
        .process_group(0)
        .spawn()
        .expect("spawn live supervisor");
    af_desk_db::DeskDb::open(
        &h.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db")
    .record_attach_worker_running(&AttachWorkerStart {
        run_id: running.id.clone(),
        owner_session_id: "still-running".to_string(),
        provider: "claude".to_string(),
        supervisor: capture_attach_supervisor(live.id()).expect("live identity"),
    })
    .expect("record running worker");

    let command = h
        .data_dir
        .join("af-attach/take-over")
        .join(format!("{}.json", desk.id));
    let delivered = desk.ws.join(".agent-flow-scratch/last-take-over");
    assert!(command.exists());
    assert!(
        fs::read_to_string(&delivered)
            .expect("delivered command")
            .contains("--command")
    );
    session_start(&h, &af, &desk, &second, "resume");
    assert_eq!(
        real_board_row(&h, &af, &desk.id)["owner_session_id"],
        Value::Null
    );
    tick_and_wait(&h).await;
    assert_ne!(last_worker(&desk), second);
    assert!(!command.exists());
    assert_eq!(
        fs::read_to_string(&delivered).expect("delivered command"),
        ""
    );
    assert_eq!(
        real_board_row(&h, &af, &desk.id)["attempt"]["n"],
        after["attempt"]["n"]
    );
    let row = real_board_row(&h, &af, &running.id);
    assert_eq!(row["owner_session_id"], "still-running", "{row}");
    assert_eq!(row["attempt"]["n"], before["attempt"]["n"], "{row}");
    live.kill().expect("stop own child");
    live.wait().expect("reap own child");

    let board = run(&h, &af, &["status", "--all", "--board"], 0);
    let bindings = fs::read_to_string(
        h.repo_dir
            .join(".git/agent-flow/runs")
            .join(&desk.id)
            .join("bindings.jsonl"),
    )
    .expect("binding log");
    let digests: Vec<String> = bindings
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|line| line["nonce_digest"].as_str().map(ToString::to_string))
        .collect();
    assert!(!digests.is_empty());
    for secret in digests.iter().map(String::as_str).chain([
        old_token.as_str(),
        new_token.as_str(),
        "transcript.jsonl",
    ]) {
        assert!(!board.contains(secret), "{secret} is on the board");
    }
    h.shutdown().await;
}
