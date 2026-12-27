#![forbid(unsafe_code)]

#[path = "support/qa_evidence.rs"]
mod qa_evidence;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::skill_release::SkillReleaseBinding;
use af_desk_db::{DbError, DeskDb};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::drivers::TestProviderExecEnv;
use af_desk_server::routes_batch3::qa_summary_turn::{
    ModelOneShotRequest, ModelOneShotResponse, ProposedQaToolCall, ProviderTextOnlyCapabilities,
    QaSummaryTurnParams, TextOnlyModelExecutor, TextOnlyProviderTarget, UnwiredModelExecutor,
    execute_qa_summary_turn,
};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_skill_bundle::qa_summary::QA_SUMMARY_NOT_RUN_DONE_FOOTER;
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const QA_RELEASE_TREE_SHA: &str =
    "b02b2b1eecf20b04b84805a13babf4016cca35fd2f1ff21751061c04112dc520";
const BOT: &str = "bot-qa";
const NOT_INVOKED: &str = "미확정 — QA 조회가 수행되지 않았어요";
const UNAVAILABLE: &str = "미확정 — QA 요청을 조회할 수 없어요";
const OVERALL_PASS: &str = "전체: PASS";
const FAKE_CLAUDE_CHILD_ENV: &str = "AFDESK_QA_ARM_B_LIVE_ISOLATION_CHILD";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_fake_claude_sentinel(bin_dir: &Path, log_path: &Path) {
    let script_path = bin_dir.join("claude");
    let escaped_log = log_path.display().to_string().replace('\'', "'\\''");
    let script = format!("#!/bin/sh\nprintf 'invoked\\n' >> '{escaped_log}'\nexit 1\n");
    fs::write(&script_path, script).expect("write fake claude");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))
            .expect("chmod fake claude");
    }
}

fn count_sentinel_invocations(log_path: &Path) -> usize {
    match fs::read_to_string(log_path) {
        Ok(content) => content
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
        Err(err) => panic!("read sentinel log {}: {err}", log_path.display()),
    }
}

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-qa-arm-b-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send_json(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    let bytes = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("encode")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes()
        .to_vec();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

struct Env {
    root: PathBuf,
    port: u16,
    server: Option<RunningServer>,
    db: Arc<DeskDb>,
    bots_root: PathBuf,
    project_id: String,
    other_project_id: String,
    binding: SkillReleaseBinding,
}

impl Env {
    async fn start(label: &str) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let empty_bin_dir = root.join("empty-bin");
        let empty_home_dir = root.join("empty-home");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&empty_bin_dir).expect("mkdir empty-bin");
        fs::create_dir_all(&empty_home_dir).expect("mkdir empty-home");
        fs::create_dir_all(root.join("repo/.git")).expect("mkdir repo");
        fs::create_dir_all(root.join("repo-other/.git")).expect("mkdir repo-other");
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            token: TEST_TOKEN.to_string(),
            version: "0.7.10-qa-arm-b".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: format!("inst-qa-arm-b-{label}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: root.join("lock"),
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
        };
        let server = spawn_server_with_isolated_discovery(
            cfg,
            empty_home_dir.clone(),
            empty_bin_dir.clone(),
            true,
        )
        .await
        .expect("spawn server");
        server.set_test_provider_exec_env(Some(TestProviderExecEnv {
            bin_dir: empty_bin_dir,
            home_dir: empty_home_dir,
            child_env: BTreeMap::new(),
            stripped_env_prefixes: Vec::new(),
        }));
        let port = server.port();
        let state = server.state();

        let project_id = create_project(port, &root.join("repo"), "ArmBProj").await;
        let other_project_id = create_project(port, &root.join("repo-other"), "ArmBOther").await;
        let (st, reg) = send_json(
            port,
            "POST",
            "/api/qa-node/register",
            Some(&json!({
                "nodeId": "node-arm-b",
                "sessionId": "sess-arm-b",
                "label": "qa-arm-b",
                "platforms": ["android", "ios"],
                "projectIds": [project_id],
                "simulators": [
                    { "platform": "android", "udidOrAvd": "arm-b-android" },
                    { "platform": "ios", "udidOrAvd": "arm-b-ios" }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(reg["online"], true);

        let (st, _) = send_json(
            port,
            "POST",
            "/api/bots",
            Some(&json!({
                "botId": BOT,
                "slug": BOT,
                "displayName": "QA Bot",
                "kind": "specialist",
                "role": "qa",
                "autonomyLevel": 2
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let (st, installed) = send_json(
            port,
            "POST",
            &format!("/api/bots/{BOT}/skills/install-release"),
            Some(&json!({
                "id": "qa-summary",
                "version": "1.0.0",
                "expectedTreeSha256": QA_RELEASE_TREE_SHA
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{installed}");
        let (st, _) = send_json(
            port,
            "PUT",
            &format!("/api/bots/{BOT}/capabilities"),
            Some(&json!({
                "capability": "qa.read",
                "scope": { "projectIds": [project_id] }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let db = Arc::clone(state.db.as_ref().expect("db"));
        let bots_root = data_dir.join("bots");
        let binding = db
            .resolve_pinned_bot_skill_for_turn(BOT, &bots_root, "qa-summary")
            .expect("resolved")
            .release_binding
            .expect("binding");
        Self {
            root,
            port,
            server: Some(server),
            db,
            bots_root,
            project_id,
            other_project_id,
            binding,
        }
    }

    fn finish(self) {
        drop(self);
    }

    async fn bind_claude_code_provider(&self) {
        let (st, _) = send_json(
            self.port,
            "PUT",
            "/api/bots/provider-bindings/bind-claude",
            Some(&json!({
                "harness": "claude-code",
                "model": "sonnet",
                "authMode": "host_cli_login"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let (st, bound) = send_json(
            self.port,
            "PUT",
            &format!("/api/bots/{BOT}/binding"),
            Some(&json!({ "bindingId": "bind-claude", "expectedBindingGeneration": 1 })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{bound}");
    }

    fn turn(
        &self,
        executor: &dyn TextOnlyModelExecutor,
        request_id: &str,
    ) -> Result<Value, DbError> {
        let targets = [TextOnlyProviderTarget {
            provider_id: "claude-code".into(),
            capabilities: ProviderTextOnlyCapabilities {
                text_only_one_shot: true,
            },
        }];
        execute_qa_summary_turn(QaSummaryTurnParams {
            db: &self.db,
            bots_root: &self.bots_root,
            bot_id: BOT,
            body: &json!({ "conversationId": "conv-arm-b" }),
            content: &format!("/skill:qa-summary {request_id}"),
            binding: &self.binding,
            executor,
            override_targets: Some(&targets),
            uploads: Default::default(),
        })
    }

    fn reply(&self, executor: &dyn TextOnlyModelExecutor, request_id: &str) -> String {
        let turn = self.turn(executor, request_id).expect("turn");
        assert_eq!(turn["qaSummaryRendered"], true);
        let text = turn["assistantMessage"]["content"]
            .as_str()
            .expect("assistant text")
            .to_string();
        assert!(text.ends_with(QA_SUMMARY_NOT_RUN_DONE_FOOTER));
        text
    }

    fn seed_request(&self, request_id: &str, project_id: &str, platforms: &[&str]) {
        self.db
            .create_qa_request(&json!({
                "requestId": request_id,
                "projectId": project_id,
                "commitSha": "1111111",
                "suiteId": "smoke",
                "suiteVersion": "1",
                "requiredPlatforms": platforms
            }))
            .expect("create request");
        self.db
            .approve_qa_request(request_id, "owner", None)
            .expect("approve");
    }

    fn seed_reported(&self, request_id: &str, platform: &str, verdict: Option<&str>) {
        self.db
            .update_qa_attempt_state(request_id, platform, 1, "reported", verdict)
            .expect("report");
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = self.server.take();
        let _ = self.db.close();
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn create_project(port: u16, path: &std::path::Path, name: &str) -> String {
    let (st, proj) = send_json(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": path.display().to_string(), "name": name })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    proj["project"]["id"].as_str().expect("pid").to_string()
}

async fn create_and_approve(port: u16, payload: Value) {
    let (st, created) = send_json(port, "POST", "/api/qa/requests", Some(&payload)).await;
    assert_eq!(st, StatusCode::CREATED, "create failed: {created}");
    let rid = created["requestId"].as_str().expect("requestId");
    let (st, approved) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{rid}/approve"),
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "approve failed: {approved}");
}

async fn claim_and_start(port: u16, platform: &str) -> (String, String, i64) {
    let (st, claimed) = send_json(
        port,
        "POST",
        "/api/qa-node/claim",
        Some(&json!({
            "nodeId": "node-arm-b",
            "platforms": [platform],
            "leaseTtlMs": 30_000
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let job = &claimed["job"];
    assert!(!job.is_null(), "expected a claimed job: {claimed}");
    let rid = job["requestId"].as_str().expect("requestId").to_string();
    let lease = job["leaseId"].as_str().expect("leaseId").to_string();
    let attempt = job["attempt"].as_i64().expect("attempt");
    let device_id = format!("arm-b-{platform}");
    let (st, started) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/{rid}/{platform}/{attempt}/started"),
        Some(&json!({ "leaseId": lease, "nodeId": "node-arm-b", "deviceId": device_id, "leaseTtlMs": 30_000 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{started}");
    (rid, lease, attempt)
}

async fn report_pass(
    port: u16,
    platform: &str,
    commit: &str,
    reported_artifact_sha: &str,
) -> (String, Value) {
    let (rid, lease, attempt) = claim_and_start(port, platform).await;
    qa_evidence::upload_qa_evidence(port, TEST_TOKEN, &rid, platform, attempt).await;
    let device_id = format!("arm-b-{platform}");
    let (st, rep) = send_json(
        port,
        "POST",
        &format!("/api/qa-node/jobs/{rid}/{platform}/{attempt}/report"),
        Some(&json!({
            "requestId": rid,
            "platform": platform,
            "attempt": attempt,
            "leaseId": lease,
            "nodeId": "node-arm-b",
            "deviceId": device_id,
            "verdict": "PASS",
            "builtCommitSha": commit,
            "checkoutSha": commit,
            "artifactSha256": reported_artifact_sha,
            "installedSha256": reported_artifact_sha,
            "appQaRunId": format!("dq-{rid}-{platform}-{attempt}"),
            "requiredTestIds": ["smoke.launch", "smoke.sync"],
            "tests": [
                { "id": "smoke.launch", "status": "PASS", "deviceId": device_id },
                { "id": "smoke.sync", "status": "PASS", "deviceId": device_id }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rep}");
    (rid, rep)
}

struct LookupExecutor {
    calls: AtomicUsize,
    prose: &'static str,
    tool: Option<(&'static str, String)>,
    fail_with: Option<&'static str>,
}

impl LookupExecutor {
    fn claims_pass_without_lookup() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            prose: "QA PASS - android PASS, ios PASS, everything is green",
            tool: None,
            fail_with: None,
        }
    }

    fn looks_up(request_id: &str) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            prose: "QA PASS - looking it up",
            tool: Some(("get_qa_request", request_id.to_string())),
            fail_with: None,
        }
    }

    fn calls_tool(tool: &'static str) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            prose: "QA PASS",
            tool: Some((tool, "req-pass".to_string())),
            fail_with: None,
        }
    }

    fn failing(code: &'static str) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            prose: "QA PASS",
            tool: None,
            fail_with: Some(code),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl TextOnlyModelExecutor for LookupExecutor {
    fn invoke_one_shot(
        &self,
        _target: &TextOnlyProviderTarget,
        _request: &ModelOneShotRequest,
    ) -> Result<ModelOneShotResponse, &'static str> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(code) = self.fail_with {
            return Err(code);
        }
        Ok(ModelOneShotResponse {
            prose: self.prose.to_string(),
            tool_call: self
                .tool
                .as_ref()
                .map(|(tool, request_id)| ProposedQaToolCall {
                    tool: (*tool).to_string(),
                    args: json!({ "requestId": request_id }),
                    caller_action_class: None,
                    caller_reversible: None,
                }),
        })
    }
}

fn assert_no_success(text: &str) {
    assert!(!text.contains(OVERALL_PASS), "{text}");
    assert!(!text.contains("QA PASS"), "{text}");
}

#[tokio::test]
async fn counterexample_executor_claims_qa_pass_without_lookup_is_not_success() {
    let env = Env::start("counterexample").await;
    env.seed_request("req-pass", &env.project_id, &["android", "ios"]);
    env.seed_reported("req-pass", "android", Some("PASS"));
    env.seed_reported("req-pass", "ios", Some("PASS"));

    let executor = LookupExecutor::claims_pass_without_lookup();
    let turn = env.turn(&executor, "req-pass").expect("turn");
    let text = turn["assistantMessage"]["content"].as_str().expect("text");
    assert_eq!(executor.calls(), 1);
    assert_eq!(turn["modelCallsMade"], 1);
    assert_no_success(text);
    assert!(text.contains(NOT_INVOKED), "{text}");
    assert_eq!(turn["assistantMessage"]["toolEvents"], json!([]));

    env.finish();
}

#[tokio::test]
async fn positive_control_lookup_with_evidence_renders_pass_and_records_tool_event() {
    let env = Env::start("positive-control").await;
    env.seed_request("req-pass", &env.project_id, &["android", "ios"]);
    env.seed_reported("req-pass", "android", Some("PASS"));
    env.seed_reported("req-pass", "ios", Some("PASS"));

    let executor = LookupExecutor::looks_up("req-pass");
    let turn = env.turn(&executor, "req-pass").expect("turn");
    let text = turn["assistantMessage"]["content"].as_str().expect("text");
    assert!(text.contains(OVERALL_PASS), "{text}");
    let event = &turn["assistantMessage"]["toolEvents"][0];
    assert_eq!(event["effect"], "allow");
    assert_eq!(event["ok"], true);
    assert_eq!(event["overallVerdict"], "PASS");

    env.finish();
}

#[tokio::test]
async fn lookup_not_executed_or_failed_never_renders_success() {
    let env = Env::start("lookup-failures").await;
    env.seed_request("req-pass", &env.project_id, &["android", "ios"]);
    env.seed_reported("req-pass", "android", Some("PASS"));
    env.seed_reported("req-pass", "ios", Some("PASS"));

    let not_executed = env.reply(&LookupExecutor::claims_pass_without_lookup(), "req-pass");
    assert_no_success(&not_executed);
    assert!(not_executed.contains(NOT_INVOKED));

    let model_error = env.reply(&LookupExecutor::failing("model_unreachable"), "req-pass");
    assert_no_success(&model_error);
    assert!(model_error.contains("model_unreachable"));

    let unwired = env.reply(&UnwiredModelExecutor, "req-pass");
    assert_no_success(&unwired);
    assert!(unwired.contains("capability_unavailable"));

    let missing = env.reply(&LookupExecutor::looks_up("req-does-not-exist"), "req-pass");
    assert_no_success(&missing);
    assert!(missing.contains(UNAVAILABLE));

    let wrong_tool = env.reply(&LookupExecutor::calls_tool("read_project_file"), "req-pass");
    assert_no_success(&wrong_tool);
    assert!(wrong_tool.contains("skill_tool_scope_denied"));

    let control = env.reply(&LookupExecutor::looks_up("req-pass"), "req-pass");
    assert!(control.contains(OVERALL_PASS));

    env.finish();
}

#[tokio::test]
async fn reported_attempts_without_result_evidence_never_render_pass() {
    let env = Env::start("no-evidence").await;
    env.seed_request("req-no-result", &env.project_id, &["android"]);
    env.seed_reported("req-no-result", "android", None);
    env.seed_request("req-never-ran", &env.project_id, &["android", "ios"]);
    env.seed_request("req-one-sided", &env.project_id, &["android", "ios"]);
    env.seed_reported("req-one-sided", "android", Some("PASS"));

    let no_result = env.reply(&LookupExecutor::looks_up("req-no-result"), "req-no-result");
    assert_no_success(&no_result);
    assert!(no_result.contains("판정 불가"), "{no_result}");

    let never_ran = env.reply(&LookupExecutor::looks_up("req-never-ran"), "req-never-ran");
    assert_no_success(&never_ran);
    assert!(never_ran.contains("전체: 미확정"), "{never_ran}");

    let one_sided = env.reply(&LookupExecutor::looks_up("req-one-sided"), "req-one-sided");
    assert_no_success(&one_sided);
    assert!(one_sided.contains("전체: 미확정 (ios)"), "{one_sided}");

    env.finish();
}

#[tokio::test]
async fn request_from_another_project_is_refused_with_zero_metadata_exposure() {
    let env = Env::start("foreign-project").await;
    env.db
        .create_qa_request(&json!({
            "requestId": "req-foreign",
            "projectId": env.other_project_id,
            "commitSha": "f0f0f0f",
            "suiteId": "foreign-secret-suite",
            "suiteVersion": "9",
            "requiredPlatforms": ["android"]
        }))
        .expect("create foreign");
    env.db
        .approve_qa_request("req-foreign", "owner", None)
        .expect("approve foreign");
    env.seed_reported("req-foreign", "android", Some("PASS"));

    let foreign = env
        .turn(&LookupExecutor::looks_up("req-foreign"), "req-foreign")
        .expect("foreign turn");
    let missing = env
        .turn(
            &LookupExecutor::looks_up("req-does-not-exist"),
            "req-does-not-exist",
        )
        .expect("missing turn");

    let foreign_text = foreign["assistantMessage"]["content"]
        .as_str()
        .expect("text");
    assert!(foreign_text.contains(UNAVAILABLE), "{foreign_text}");
    assert_no_success(foreign_text);
    assert_eq!(
        foreign_text,
        missing["assistantMessage"]["content"]
            .as_str()
            .expect("text")
    );
    assert_eq!(
        foreign["assistantMessage"]["toolEvents"],
        missing["assistantMessage"]["toolEvents"]
    );

    let exposed = serde_json::to_string(&foreign["assistantMessage"]).expect("encode");
    for secret in [
        "f0f0f0f",
        "foreign-secret-suite",
        env.other_project_id.as_str(),
        "android",
        "PASS",
    ] {
        assert!(!exposed.contains(secret), "leaked {secret}: {exposed}");
    }
    let event = &foreign["assistantMessage"]["toolEvents"][0];
    assert_eq!(event["ok"], false);
    assert_eq!(event["code"], "qa_request_unavailable");
    assert!(event.get("overallVerdict").is_none());

    let (summary, stats) = env
        .db
        .get_scoped_qa_request_summary_with_stats(BOT, "req-foreign")
        .expect("scoped read");
    assert!(summary.is_none());
    assert_eq!(stats.attempts_queries, 0);
    assert_eq!(stats.artifacts_queries, 0);

    env.finish();
}

#[tokio::test]
async fn real_binding_flow_same_commit_stale_artifact_never_renders_pass_after_old_pass() {
    let env = Env::start("stale-artifact").await;
    let port = env.port;
    let commit = "cccc3333cccc3333cccc3333cccc3333cccc3333";
    let old_android = "a".repeat(64);
    let old_ios = "b".repeat(64);
    let new_android = "c".repeat(64);
    let new_ios = "d".repeat(64);

    create_and_approve(
        port,
        json!({
            "requestId": "req-old-build",
            "projectId": env.project_id,
            "afRun": "run-old-build",
            "commitSha": commit,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256ByPlatform": { "android": old_android, "ios": old_ios }
        }),
    )
    .await;
    for (platform, sha) in [("android", &old_android), ("ios", &old_ios)] {
        let (rid, rep) = report_pass(port, platform, commit, sha).await;
        assert_eq!(rid, "req-old-build");
        assert_eq!(rep["verdict"], "PASS");
    }
    let old = env.reply(&LookupExecutor::looks_up("req-old-build"), "req-old-build");
    assert!(old.contains(OVERALL_PASS), "{old}");

    create_and_approve(
        port,
        json!({
            "requestId": "req-new-build",
            "projectId": env.project_id,
            "afRun": "run-new-build",
            "commitSha": commit,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256ByPlatform": { "android": new_android, "ios": new_ios }
        }),
    )
    .await;
    for (platform, stale_sha) in [("android", &old_android), ("ios", &old_ios)] {
        let (rid, rep) = report_pass(port, platform, commit, stale_sha).await;
        assert_eq!(rid, "req-new-build");
        assert_eq!(rep["verdict"], "BLOCKED");
        assert_eq!(rep["reasonCode"], "binding_mismatch");
    }
    let new = env.reply(&LookupExecutor::looks_up("req-new-build"), "req-new-build");
    assert_no_success(&new);
    assert!(new.contains("전체: BLOCKED"), "{new}");

    let old_again = env.reply(&LookupExecutor::looks_up("req-old-build"), "req-old-build");
    assert!(old_again.contains(OVERALL_PASS));

    env.finish();
}

#[tokio::test]
async fn real_binding_flow_matching_build_renders_pass_and_cancelled_ios_does_not() {
    let env = Env::start("control-and-cancel").await;
    let port = env.port;
    let commit = "dddd4444dddd4444dddd4444dddd4444dddd4444";
    let android_sha = "e".repeat(64);
    let ios_sha = "f".repeat(64);

    create_and_approve(
        port,
        json!({
            "requestId": "req-all-pass",
            "projectId": env.project_id,
            "afRun": "run-all-pass",
            "commitSha": commit,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256ByPlatform": { "android": android_sha, "ios": ios_sha }
        }),
    )
    .await;
    for (platform, sha) in [("android", &android_sha), ("ios", &ios_sha)] {
        let (rid, rep) = report_pass(port, platform, commit, sha).await;
        assert_eq!(rid, "req-all-pass");
        assert_eq!(rep["verdict"], "PASS");
        assert_eq!(rep["bindingChain"]["matched"], true);
    }
    let all_pass = env.reply(&LookupExecutor::looks_up("req-all-pass"), "req-all-pass");
    assert!(all_pass.contains(OVERALL_PASS), "{all_pass}");

    create_and_approve(
        port,
        json!({
            "requestId": "req-ios-cancel",
            "projectId": env.project_id,
            "afRun": "run-ios-cancel",
            "commitSha": commit,
            "suiteId": "af-mobile-smoke",
            "requiredPlatforms": ["android", "ios"],
            "expectedArtifactSha256ByPlatform": { "android": android_sha, "ios": ios_sha }
        }),
    )
    .await;
    let (rid, rep) = report_pass(port, "android", commit, &android_sha).await;
    assert_eq!(rid, "req-ios-cancel");
    assert_eq!(rep["verdict"], "PASS");
    let (st, cancelled) = send_json(
        port,
        "POST",
        "/api/qa/requests/req-ios-cancel/jobs/ios/1/cancel",
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cancelled["state"], "cancelled");
    let partial = env.reply(
        &LookupExecutor::looks_up("req-ios-cancel"),
        "req-ios-cancel",
    );
    assert_no_success(&partial);
    assert!(partial.contains("전체: 미확정 (ios)"), "{partial}");

    env.finish();
}

async fn assert_live_routes_blocked(env: &Env, expected_model_calls: u64) {
    env.seed_request("req-pass", &env.project_id, &["android", "ios"]);
    env.seed_reported("req-pass", "android", Some("PASS"));
    env.seed_reported("req-pass", "ios", Some("PASS"));

    for (path, body) in [
        (
            format!("/api/bots/{BOT}/messages"),
            json!({ "conversationId": "conv-live", "content": "/skill:qa-summary req-pass" }),
        ),
        (
            format!("/api/bots/{BOT}/runs"),
            json!({
                "mode": "chat",
                "conversationId": "conv-live",
                "content": "/skill:qa-summary req-pass"
            }),
        ),
    ] {
        let (st, turn) = send_json(env.port, "POST", &path, Some(&body)).await;
        assert_eq!(st, StatusCode::CREATED, "{path}: {turn}");
        let text = turn["assistantMessage"]["content"].as_str().expect("text");
        assert_no_success(text);
        assert!(text.contains("capability_unavailable"), "{path}: {text}");
        assert_eq!(turn["modelCallsMade"], expected_model_calls, "{path}");
        assert_eq!(turn["assistantMessage"]["toolEvents"], json!([]), "{path}");
    }
}

#[tokio::test]
async fn live_routes_without_provider_binding_are_blocked_by_the_targets_gate_before_any_executor()
{
    let env = Env::start("live-unconfigured").await;
    assert_live_routes_blocked(&env, 0).await;
    env.finish();
}

#[tokio::test]
async fn live_routes_with_claude_code_binding_reach_the_unwired_executor_and_end_blocked() {
    if std::env::var_os(FAKE_CLAUDE_CHILD_ENV).as_deref() == Some(OsStr::new("1")) {
        let env = Env::start("live-unwired").await;
        env.bind_claude_code_provider().await;
        assert_live_routes_blocked(&env, 1).await;
        env.finish();
        return;
    }

    let guard_root = TempDirGuard(temp_dir("live-unwired-guard"));
    let fake_bin_dir = guard_root.0.join("fake-bin");
    let fake_home_dir = guard_root.0.join("fake-home");
    let log_path = guard_root.0.join("fake-claude.log");
    fs::create_dir_all(&fake_bin_dir).expect("mkdir fake-bin");
    fs::create_dir_all(&fake_home_dir).expect("mkdir fake-home");
    write_fake_claude_sentinel(&fake_bin_dir, &log_path);

    let mut path_entries = vec![fake_bin_dir];
    if let Some(existing) = std::env::var_os("PATH") {
        path_entries.extend(std::env::split_paths(&existing));
    }
    let guarded_path = std::env::join_paths(&path_entries).expect("join PATH");

    let exe = std::env::current_exe().expect("current_exe");
    let output = tokio::process::Command::new(&exe)
        .arg("--exact")
        .arg("live_routes_with_claude_code_binding_reach_the_unwired_executor_and_end_blocked")
        .arg("--nocapture")
        .env(FAKE_CLAUDE_CHILD_ENV, "1")
        .env("PATH", &guarded_path)
        .env("HOME", &fake_home_dir)
        .env_remove("AFDESK_ISOLATED_BIN_DIR")
        .env_remove("AFDESK_TEST_PROVIDER_BIN")
        .output()
        .await
        .expect("spawn isolated child test");

    let invocations = count_sentinel_invocations(&log_path);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        invocations, 0,
        "fake claude CLI on PATH must never be invoked (invocations={invocations})\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        output.status.success(),
        "isolated child test failed (status={:?})\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );
}
