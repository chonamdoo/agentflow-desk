#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use af_journey_runner::fake_cli::{
    FakeProviderSpec, InvocationRecord, SESSION_PROVIDERS, SUPPORTED_PROVIDERS,
};
use af_journey_runner::sandbox::{OutOfProcessSandbox, RunnerPaths, SandboxLaunchConfig};
use af_journey_runner::self_test::run_class_a_self_tests;
use http::{Method, StatusCode};
use serde_json::json;

fn ensure_paths() -> RunnerPaths {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("root");
    let runner_bin = PathBuf::from(env!("CARGO_BIN_EXE_af-journey-runner"));
    let server_bin = BIN
        .get_or_init(|| {
            if let Ok(raw) = std::env::var("AFDESK_SERVER_BIN")
                && !raw.trim().is_empty()
            {
                return PathBuf::from(raw.trim());
            }
            let mf = root.join("server-rs/Cargo.toml").display().to_string();
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let st = Command::new(cargo)
                .args(["build", "--locked", "--quiet", "--manifest-path", &mf])
                .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
                .status()
                .expect("cargo build");
            assert!(st.success());
            let name = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
            runner_bin.parent().expect("dir").join(name)
        })
        .clone();
    assert!(server_bin.is_file());
    let migrations_dir = root.join("server-rs/crates/af-desk-db/migrations");
    RunnerPaths {
        server_bin,
        runner_bin,
        migrations_dir,
        ui_cache_dir: None,
        fixtures_dir: None,
    }
}

fn has_instr(rec: &InvocationRecord, needle: &str) -> bool {
    rec.instructions_text
        .as_deref()
        .is_some_and(|t| t.contains(needle))
}

#[tokio::test]
async fn class_a_self_tests_pass_out_of_process() {
    let paths = ensure_paths();
    run_class_a_self_tests(&paths)
        .await
        .expect("Class A self-tests");
}

#[tokio::test]
async fn fake_cli_records_structured_invocations_and_executes_script_rules() {
    let paths = ensure_paths();
    let mut providers = BTreeMap::new();
    for p in SUPPORTED_PROVIDERS {
        providers.insert(p.to_string(), FakeProviderSpec::default());
    }
    let mut cfg = SandboxLaunchConfig::minimal("record-script", &paths, providers);
    let script = json!([
        {"provider": "codex", "promptContains": "trigger-write", "action": "write_workspace_file", "filePath": "report.md", "fileContent": "# report\n"},
        {"provider": "claude", "promptContains": "trigger-429", "action": "fail_429_rate_limit"}
    ]);
    cfg.fake_script = serde_json::from_value(script).expect("script rules");
    let sb = OutOfProcessSandbox::start(cfg)
        .await
        .expect("start sandbox");
    let tone = "항상 〔끝〕으로 끝낸다.";
    let patch = json!({"responseStyle": {"preset": "custom", "customText": tone}});
    let (st, _) = sb
        .request(Method::PATCH, "/api/settings", Some(patch))
        .await
        .expect("tone");
    assert_eq!(st, StatusCode::OK);
    let cwd = sb.path("repos/main").display().to_string();
    let cases = [
        (
            "claude",
            "claude-sonnet-4-6",
            "medium",
            "상태 확인",
            "completed",
        ),
        ("codex", "gpt-5.4", "high", "trigger-write", "completed"),
        ("agy", "gemini-2.5-pro", "", "에이지와이 확인", "completed"),
        ("claude", "claude-sonnet-4-6", "", "trigger-429", "failed"),
    ];
    let mut agy_sid = String::new();
    for (p, m, e, text, want) in cases {
        let mut body = json!({"provider": p, "model": m, "text": text, "cwd": cwd});
        if !e.is_empty() {
            body["effort"] = json!(e);
        }
        let (st, res) = sb
            .request(Method::POST, "/api/sessions", Some(body))
            .await
            .expect("post");
        assert_eq!(st, StatusCode::CREATED);
        let sid = res["sessionId"].as_str().expect("sid");
        let snap = sb.wait_for_session_terminal(sid).await.expect("term");
        assert_eq!(snap["turns"][0]["status"], want);
        if p == "agy" {
            agy_sid = sid.to_string();
        }
    }
    let (st, _) = sb
        .request(
            Method::POST,
            &format!("/api/sessions/{agy_sid}/messages"),
            Some(json!({"text": "에이지와이 이어서"})),
        )
        .await
        .expect("agy followup");
    assert_eq!(st, StatusCode::OK);
    let agy_snap = sb
        .wait_for_session_terminal(&agy_sid)
        .await
        .expect("agy term 2");
    assert_eq!(agy_snap["turns"].as_array().map(Vec::len), Some(2));
    assert_eq!(agy_snap["turns"][1]["status"], "completed");
    let r = sb.read_invocations().expect("jsonl");
    assert_eq!(r.len(), 5);
    assert_eq!((r[0].seq, r[0].provider.as_str()), (1, "claude"));
    assert_eq!(r[0].model.as_deref(), Some("claude-sonnet-4-6"));
    assert_eq!(r[0].effort.as_deref(), Some("medium"));
    assert!(has_instr(&r[0], tone) && r[0].prompt_text.contains("상태 확인"));
    assert_eq!((r[1].seq, r[1].provider.as_str()), (2, "codex"));
    assert_eq!(r[1].model.as_deref(), Some("gpt-5.4"));
    assert_eq!(r[1].effort.as_deref(), Some("high"));
    assert!(sb.path("repos/main/report.md").is_file());
    assert_eq!((r[2].seq, r[2].provider.as_str()), (3, "agy"));
    assert_eq!(r[2].model.as_deref(), Some("gemini-2.5-pro"));
    assert!(
        r[2].account_env_key
            .as_deref()
            .is_some_and(|k| k.starts_with("home/"))
    );
    assert!(has_instr(&r[2], tone));
    assert_eq!(r[3].seq, 4);
    assert_eq!((r[4].seq, r[4].provider.as_str()), (5, "agy"));
    assert_eq!(r[4].resume_token.as_deref(), Some("agy-s-1"));
    assert!(r[4].prompt_text.contains("에이지와이 이어서"));
    sb.shutdown().await;
}

#[test]
fn cli_self_test_subcommand_exits_zero() {
    let p = ensure_paths();
    let srv = p.server_bin.display().to_string();
    let mig = p.migrations_dir.display().to_string();
    let args = ["self-test", "--server-bin", &srv, "--migrations-dir", &mig];
    let out = Command::new(&p.runner_bin)
        .args(args)
        .output()
        .expect("cli");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""selfTests":"pass""#));

    for bad in [
        &["self-test", "--server-bin"][..],
        &["self-test", "unexpected-arg"][..],
    ] {
        let bad_out = Command::new(&p.runner_bin)
            .args(bad)
            .output()
            .expect("bad cli");
        assert_eq!(bad_out.status.code(), Some(2));
    }
}

#[cfg(unix)]
#[test]
fn cli_run_executes_every_class_a_self_test_and_fails_closed() {
    use std::os::unix::fs::PermissionsExt;

    let p = ensure_paths();
    let dir = std::env::temp_dir().join(format!("af-run-self-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let journeys = dir.join("journeys");
    std::fs::create_dir_all(&journeys).expect("mkdir");

    let run_with = |name: &str, broken_label: Option<&str>| {
        let log = dir.join(format!("{name}.log"));
        let wrapper = dir.join(name);
        let broken = broken_label.map_or_else(String::new, |label| {
            format!("case \"$*\" in *af-j-l1-{label}-*) exit 1 ;; esac\n")
        });
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n{broken}exec '{}' \"$@\"\n",
            log.display(),
            p.server_bin.display()
        );
        std::fs::write(&wrapper, script).expect("write wrapper");
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755))
            .expect("chmod wrapper");
        let out = Command::new(&p.runner_bin)
            .args(["run", "--tier", "fake", "--dir"])
            .arg(&journeys)
            .arg("--server-bin")
            .arg(&wrapper)
            .arg("--migrations-dir")
            .arg(&p.migrations_dir)
            .output()
            .expect("spawn runner");
        (out, std::fs::read_to_string(&log).unwrap_or_default())
    };

    let labels: Vec<String> = SESSION_PROVIDERS
        .iter()
        .map(|provider| format!("unstubbed-{provider}"))
        .chain(["fail", "env-sanitized", "loopback"].map(String::from))
        .collect();
    let (out, started) = run_with("all-pass", None);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr={stderr}");
    assert!(stderr.contains("no matching journeys"), "stderr={stderr}");
    for label in &labels {
        let marker = format!("af-j-l1-{label}-");
        assert!(
            started.contains(&marker),
            "{label} never started: {started}"
        );
    }
    assert_eq!(started.lines().count(), labels.len(), "{started}");

    for label in &labels {
        let (out, _) = run_with(label, Some(label));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{label}: stderr={stderr}");
        assert!(
            stderr.contains("server start failed"),
            "{label}: stderr={stderr}"
        );
        assert!(
            !stderr.contains("no matching journeys"),
            "{label}: stderr={stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn same_build_rejects_crossed_sandbox_observations() {
    async fn start() -> OutOfProcessSandbox {
        let providers = SUPPORTED_PROVIDERS
            .iter()
            .map(|p| (p.to_string(), FakeProviderSpec::default()))
            .collect();
        OutOfProcessSandbox::start(SandboxLaunchConfig::minimal(
            "target-identity",
            &ensure_paths(),
            providers,
        ))
        .await
        .expect("environment: launch sandbox")
    }

    async fn seed(sb: &OutOfProcessSandbox, id: &str) {
        let body = json!({
            "botId":id,"slug":id,"displayName":id,"role":"assistant",
            "agentHarness":"claude","model":"claude-sonnet-4-6","instructionsMd":"Test target"
        });
        let (status, _) = sb
            .request(Method::POST, "/api/bots", Some(body))
            .await
            .expect("environment: create bot");
        assert_eq!(
            status,
            StatusCode::CREATED,
            "environment: seed POST /api/bots returned unexpected HTTP status"
        );
    }

    async fn read(sb: &OutOfProcessSandbox) -> Vec<String> {
        let (status, body) = sb
            .request(Method::GET, "/api/bots", None)
            .await
            .expect("environment: read roster");
        assert_eq!(status, StatusCode::OK, "GET /api/bots");
        body["bots"]
            .as_array()
            .expect("roster")
            .iter()
            .map(|bot| bot["botId"].as_str().expect("bot id").to_owned())
            .collect()
    }

    let digest = || {
        af_journey_runner::state_model::file_sha256_hex(&ensure_paths().server_bin)
            .expect("environment: hash server binary")
    };
    let sha = digest();
    let mut a = start().await;
    let mut b = start().await;
    assert_eq!(sha, digest());
    let roots = [a.root.clone(), b.root.clone()];
    assert_ne!(a.port, b.port);
    assert_ne!(a.db_path(), b.db_path());
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let ids = [format!("alpha-{nonce}"), format!("beta-{nonce}")];
    seed(&a, &ids[0]).await;
    seed(&b, &ids[1]).await;
    let left = read(&a).await;
    let right = read(&b).await;
    assert_eq!(left.len(), right.len());
    let matches = |roster: &[String], index: usize| {
        roster
            .iter()
            .filter(|id| ids.contains(id))
            .eq([&ids[index]])
    };
    assert!(matches(&left, 0) && matches(&right, 1));
    assert!(!matches(&left, 1) && !matches(&right, 0));
    a.stop_server().await;
    drop(a);
    assert!(!roots[0].exists());
    assert!(matches(&read(&b).await, 1));
    b.stop_server().await;
    drop(b);
    assert!(!roots[1].exists());
    eprintln!(
        "same build {sha}: AA BB matched, AB BA rejected despite equal counts, B survived A shutdown"
    );
}
