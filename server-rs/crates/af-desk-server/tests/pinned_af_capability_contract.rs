#![forbid(unsafe_code)]

#[path = "common/fake_provider.rs"]
pub mod fake_provider;
#[path = "common/sandbox_env.rs"]
pub mod sandbox_env;

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use af_desk_server::features::af_cli::cli::{
    build_screen_af_op_argv, default_xdg_af_state_root_if_locked_from,
    resolve_af_executable_with_env,
};
use af_desk_server::features::af_cli::compositions::CUSTOM_WORKFLOW_CAPABILITY;
use af_desk_server::features::af_cli::review::{
    AFDESK_AGY_REVIEW_CAPABILITY, AFDESK_REVIEW_CAPABILITY,
};
use af_desk_server::git_env::command_std_without_git_env;
use http::{Method, StatusCode};
use sandbox_env::SandboxHarness;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BASELINE: [&str; 4] = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"];
const PINNED_CAPABILITIES: [&str; 5] = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"];
const PINNED_VERSION: &str = "2.0.0-alpha.2";
const PINNED_MACOS_ARM64_SHA256: &str =
    "acb0c4f586e9a615ca030090017f3e39fdb041fa8f36c77109f6195984642a7f";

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
    let path = resolve_af_executable_with_env(&state, None, None, None).expect("locked af.path");
    let lock: Value =
        serde_json::from_slice(&fs::read(state.join("tools.lock.json")).unwrap()).unwrap();
    let copy = dir.join("af");
    fs::copy(path, &copy).expect("copy pinned af");
    let digest = format!("{:x}", Sha256::digest(fs::read(&copy).unwrap()));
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
    (copy, digest, version.to_owned())
}

fn run(h: &SandboxHarness, program: impl AsRef<OsStr>, args: &[&str], code: i32) -> String {
    let output = command_std_without_git_env(program)
        .env_clear()
        .env("HOME", &h.home_dir)
        .env("TMPDIR", &h.root)
        .env("PATH", "/usr/bin:/bin")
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
    let h = SandboxHarness::start("pinned-kit").await;
    let (af, digest, version) = verified_af(&h.root);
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
    let h = SandboxHarness::start("pinned-help").await;
    let (af, _, _) = verified_af(&h.root);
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
            json!({"run":run_id,"argv":["--expect","deadbeef"]}),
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
    for op in ["pm-start", "unhold", "approve", "decide", "act"] {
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

#[tokio::test]
async fn desk_diagnostics_argv_reads_pinned_board() {
    let h = SandboxHarness::start("pinned-board").await;
    let (af, _, _) = verified_af(&h.root);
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
    fs::write(
        h.data_dir.join("tools.lock.json"),
        json!({"schema":1,"af":{"path":af}}).to_string(),
    )
    .unwrap();
    for (endpoint, body) in [
        ("/api/af/diagnostics/compare", json!({"projectId":id})),
        ("/api/af/board", json!({"project":id})),
    ] {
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
        let audit = fs::read_to_string(h.data_dir.join("af-calls.jsonl")).unwrap();
        let call: Value = serde_json::from_str(audit.lines().last().unwrap()).unwrap();
        assert_eq!(call["argv"], json!(["status", "--board"]));
    }
    h.shutdown().await;
}
