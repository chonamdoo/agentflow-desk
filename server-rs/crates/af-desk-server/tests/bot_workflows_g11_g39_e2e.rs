#![forbid(unsafe_code)]

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::write::{now_millis, sha256_lower_hex};
use af_desk_db::write_usage::UsageInitiatorKind;
use af_desk_db::{
    AF_DELEGATION_STATUS_PENDING, CreateAfDelegationInput, DeskDb, WorkflowAfDelegationInput,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "bot-workflows-e2e-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

struct TestHarness {
    server: RunningServer,
    data_dir: PathBuf,
    discovery_home: PathBuf,
    discovery_bin: PathBuf,
    lock_home: PathBuf,
    root: PathBuf,
}

impl TestHarness {
    async fn start(label: &str, host_mode: HostMode) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-wf-e2e-{label}-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        fs::create_dir_all(&lock_home).expect("lock home");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&discovery_home).expect("discovery home");
        fs::create_dir_all(&discovery_bin).expect("discovery bin");

        Self::start_in_dirs(
            root,
            lock_home,
            data_dir,
            discovery_home,
            discovery_bin,
            host_mode,
        )
        .await
    }

    async fn start_in_dirs(
        root: PathBuf,
        lock_home: PathBuf,
        data_dir: PathBuf,
        discovery_home: PathBuf,
        discovery_bin: PathBuf,
        host_mode: HostMode,
    ) -> Self {
        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock_home.clone(),
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.0.0-wf-e2e".to_string(),
            instance_id: "wf-e2e-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode,
            resume_cmd: None,
        };
        let server = spawn_server_with_isolated_discovery(
            config,
            discovery_home.clone(),
            discovery_bin.clone(),
            true,
        )
        .await
        .expect("spawn server");
        server.set_test_delegation_poll_interval(Some(Duration::from_millis(20)));
        Self {
            server,
            data_dir,
            discovery_home,
            discovery_bin,
            lock_home,
            root,
        }
    }

    async fn restart(self, host_mode: HostMode) -> Self {
        let TestHarness {
            server,
            data_dir,
            discovery_home,
            discovery_bin,
            lock_home,
            root,
        } = self;
        server.shutdown().await;
        Self::start_in_dirs(
            root,
            lock_home,
            data_dir,
            discovery_home,
            discovery_bin,
            host_mode,
        )
        .await
    }

    fn open_db(&self) -> DeskDb {
        DeskDb::open(
            &self.data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }

    fn install_fake_af(&self, script: &str) -> PathBuf {
        let af_bin = self.root.join("fake-af.sh");
        fs::write(&af_bin, script).expect("write fake af");
        #[cfg(unix)]
        fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
        let lock_payload = json!({
            "schema": 1,
            "af": {
                "path": af_bin.display().to_string()
            }
        });
        fs::write(
            self.data_dir.join("tools.lock.json"),
            serde_json::to_string_pretty(&lock_payload).expect("serialize lock"),
        )
        .expect("write tools.lock.json");
        af_bin
    }

    fn init_git_repo(&self, name: &str) -> (PathBuf, String) {
        let repo = self.root.join(name);
        fs::create_dir_all(&repo).expect("repo dir");
        run_git(&repo, &["init", "-b", "main"]);
        run_git(&repo, &["config", "user.email", "wf@example.test"]);
        run_git(&repo, &["config", "user.name", "WF Tester"]);
        fs::write(
            repo.join("lib.rs"),
            "pub fn add(a: i32, b: i32) -> i32 { a + b }\n",
        )
        .expect("write lib.rs");
        fs::write(
            repo.join("lib_test.rs"),
            "#[test]\nfn adds() { assert_eq!(2, 1 + 1); }\n",
        )
        .expect("write lib_test.rs");
        run_git(&repo, &["add", "."]);
        run_git(&repo, &["commit", "-m", "initial"]);
        let head = run_git(&repo, &["rev-parse", "HEAD"]);
        (repo, head)
    }

    async fn register_project(&self, id: &str, name: &str, path: &Path) {
        let (st, resp) = self
            .req(
                Method::POST,
                "/api/projects",
                Some(json!({
                    "id": id,
                    "name": name,
                    "path": path.display().to_string()
                })),
            )
            .await;
        assert!(
            matches!(st, StatusCode::OK | StatusCode::CREATED),
            "register project {st}: {resp}"
        );
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.req_with_token(method, path, Some(TOKEN), body).await
    }

    async fn req_raw(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        payload: Vec<u8>,
    ) -> (StatusCode, Value) {
        let port = self.port();
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json");
        if let Some(tok) = token {
            builder = builder.header("authorization", format!("Bearer {tok}"));
        }
        let req = builder
            .body(Full::new(bytes::Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn req_with_token(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("serialize body"))
            .unwrap_or_default();
        self.req_raw(method, path, token, payload).await
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn create_test_bot(h: &TestHarness, slug: &str) -> String {
    let (st, bot_resp) = h
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "slug": slug,
                "displayName": "Workflow Bot",
                "role": "ops",
                "autonomyLevel": 2
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");
    bot_resp["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string()
}

#[tokio::test]
async fn g11_workflow_definition_crud_dry_run_execute_and_g39_step_trace() {
    let h = TestHarness::start("crud-exec", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-crud").await;

    let (st, snap) = h.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["bots.workflow_definitions"],
        json!({ "state": "available" })
    );

    let (st, initial_defs) = h
        .req(Method::GET, &format!("/api/bots/{bot_id}/workflows"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{initial_defs}");
    assert_eq!(initial_defs["workflows"], json!([]));

    let create_payload = json!({
        "name": "배포 전 점검 및 승인",
        "description": "CSV 집계 후 소유자 승인",
        "enabled": true,
        "trigger": { "type": "schedule", "cron": "0 9 * * 1-5", "timezone": "Asia/Seoul" },
        "skillIds": ["skill-audit"],
        "steps": [
            {
                "kind": "check",
                "stepName": "check_ready",
                "predicate": { "stateKey": "ready", "op": "equals", "expected": true },
                "outputKey": "ready_ok"
            },
            {
                "kind": "tabular_query",
                "stepName": "count_rows",
                "inputFormat": "csv",
                "sourceStateKey": "csvData",
                "sql": "SELECT COUNT(*) AS cnt FROM rows",
                "outputKey": "row_summary"
            },
            {
                "kind": "ask_owner",
                "stepName": "confirm_release",
                "question": "배포를 진행할까요?",
                "inputStateKeys": ["row_summary"],
                "outputKey": "owner_decision",
                "approvalLabel": "승인/거절 필요"
            },
            {
                "kind": "check",
                "stepName": "check_after_approval",
                "predicate": { "stateKey": "lastHandoffOutput", "op": "exists" },
                "outputKey": "post_check"
            }
        ]
    });
    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(create_payload),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf = &created["workflow"];
    let wf_id = wf["workflowId"].as_str().expect("workflowId").to_string();
    assert_eq!(wf["botId"], bot_id);
    assert_eq!(wf["version"], 1);
    assert_eq!(wf["enabled"], true);
    assert_eq!(wf["definition"]["steps"].as_array().map(Vec::len), Some(4));
    let sha_v1 = wf["definitionSha256"].as_str().expect("sha v1").to_string();
    assert_eq!(sha_v1.len(), 64);

    let (st, runs_before) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows?botId={bot_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{runs_before}");
    assert_eq!(runs_before["workflows"], json!([]));

    let (st, list_defs) = h
        .req(Method::GET, &format!("/api/bots/{bot_id}/workflows"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{list_defs}");
    assert_eq!(list_defs["workflows"].as_array().map(Vec::len), Some(1));
    assert_eq!(list_defs["workflows"][0]["workflowId"], wf_id);

    let (st, fetched) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fetched}");
    assert_eq!(fetched["workflow"]["name"], "배포 전 점검 및 승인");

    let (st, bad_id) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflows/%20"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_id}");
    assert_eq!(bad_id["error"]["code"], "invalid_workflow_id");

    let (st, patched_meta) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "name": "배포 승인 v1" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched_meta}");
    assert_eq!(patched_meta["workflow"]["version"], 1);
    assert_eq!(patched_meta["workflow"]["name"], "배포 승인 v1");

    let (st, patched_struct) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({
                "skillIds": ["skill-audit", "skill-release-notes"]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched_struct}");
    assert_eq!(patched_struct["workflow"]["version"], 2);
    assert_ne!(patched_struct["workflow"]["definitionSha256"], sha_v1);

    let (st, bad_cron) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "trigger": { "type": "schedule", "cron": "not-a-cron" } })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_cron}");
    assert_eq!(bad_cron["error"]["code"], "invalid_workflow_definition");

    let (st, bad_jump) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Bad Jump",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "decide_rule",
                        "stepName": "skip_all",
                        "predicate": { "stateKey": "ready", "op": "equals", "expected": true },
                        "thenNextIndex": 2,
                        "elseNextIndex": 2
                    },
                    {
                        "kind": "check",
                        "stepName": "mandatory_check",
                        "predicate": { "stateKey": "ready", "op": "equals", "expected": true }
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_jump}");

    let (st, dry) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{dry}");
    assert_eq!(dry["dryRun"], true);
    assert_eq!(dry["stepsPlanned"].as_array().map(Vec::len), Some(4));
    assert_eq!(
        dry["wouldRequireApproval"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(dry["wouldRequireApproval"][0]["kind"], "ask_owner");

    let (st, runs_after_dry) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows?botId={bot_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(runs_after_dry["workflows"], json!([]));

    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({
                "dryRun": false,
                "initialState": {
                    "ready": true,
                    "csvData": "item,qty\napple,2\npear,3\n"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("workflowRunId")
        .to_string();
    assert_eq!(started["workflowRun"]["status"], "WAITING_HANDOFF");
    assert_eq!(started["workflowRun"]["completedSteps"], 2);
    assert_eq!(started["workflowRun"]["currentStepIndex"], 2);
    let handoff_id = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();

    let (st, trace) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{trace}");
    let steps = trace["steps"].as_array().expect("steps array");
    assert_eq!(steps.len(), 3, "{trace}");
    assert_eq!(steps[0]["kind"], "check");
    assert_eq!(steps[0]["stepName"], "check_ready");
    assert!(steps[0]["endedAt"].as_i64().is_some());
    assert_eq!(steps[1]["kind"], "tabular_query");
    assert_eq!(steps[1]["output"]["rowCount"], 1);
    assert_eq!(steps[2]["kind"], "ask_owner");
    assert_eq!(steps[2]["status"], "waiting_handoff");

    let handoffs = trace["handoffs"].as_array().expect("handoffs array");
    assert_eq!(handoffs.len(), 1);
    assert_eq!(handoffs[0]["handoffId"], handoff_id);
    assert_eq!(handoffs[0]["state"], "dispatched");
    assert_eq!(handoffs[0]["goal"]["question"], "배포를 진행할까요?");
    assert!(handoffs[0]["goalJson"].as_str().is_some());

    let (st, completed) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{handoff_id}/complete"),
            Some(json!({ "output": { "approved": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{completed}");
    assert_eq!(completed["workflowRun"]["status"], "SUCCEEDED");
    assert_eq!(completed["workflowRun"]["completedSteps"], 4);
    assert_eq!(
        completed["steps"].as_array().map(Vec::len),
        Some(5),
        "{completed}"
    );
    assert_eq!(completed["steps"][3]["kind"], "ask_owner");
    assert_eq!(completed["steps"][3]["attempt"], 2);
    assert_eq!(completed["steps"][3]["status"], "succeeded");
    assert_eq!(completed["steps"][4]["kind"], "check");
    assert_eq!(completed["steps"][4]["status"], "succeeded");

    let (st, deleted) = h
        .req(
            Method::DELETE,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{deleted}");
    assert_eq!(deleted["ok"], true);
    let (st, missing) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing}");

    let (st, ro_wf_created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Readonly Scope Guard",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "ask_owner",
                        "stepName": "gate",
                        "question": "Approve?",
                        "outputKey": "ro_answer"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ro_wf_created}");
    let ro_wf_id = ro_wf_created["workflow"]["workflowId"]
        .as_str()
        .expect("ro_wf_id")
        .to_string();
    let (st, ro_started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{ro_wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ro_started}");
    let ro_run_id = ro_started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("ro_run_id")
        .to_string();
    let ro_hid = ro_started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("ro_hid")
        .to_string();

    let (st, pair_code) = h
        .req(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "allowLoopback": true, "scope": "mobile:readonly" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{pair_code}");
    let (st, ro_auth) = h
        .req_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            None,
            Some(json!({
                "code": pair_code["code"],
                "env": pair_code["environmentId"],
                "deviceId": "dev-ro-wf",
                "deviceName": "dev-ro-wf",
                "platform": "ios"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ro_auth}");
    let ro_token = ro_auth["sessionToken"]
        .as_str()
        .or_else(|| ro_auth["accessToken"].as_str())
        .or_else(|| ro_auth["token"].as_str())
        .expect("ro session token");

    let (st, ro_list) = h
        .req_with_token(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(ro_token),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ro_list}");
    assert_eq!(ro_list["workflows"].as_array().map(Vec::len), Some(1));

    for (method, path, payload) in [
        (
            Method::POST,
            format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Blocked Create",
                "trigger": { "type": "manual" },
                "steps": [{ "kind": "check", "stepName": "c1", "predicate": { "stateKey": "k", "op": "exists" } }]
            })),
        ),
        (
            Method::PATCH,
            format!("/api/bots/{bot_id}/workflows/{ro_wf_id}"),
            Some(json!({ "name": "Blocked Patch" })),
        ),
        (
            Method::DELETE,
            format!("/api/bots/{bot_id}/workflows/{ro_wf_id}"),
            None,
        ),
        (
            Method::POST,
            format!("/api/bots/{bot_id}/workflows/{ro_wf_id}/run"),
            Some(json!({ "dryRun": false })),
        ),
        (
            Method::POST,
            format!("/api/bots/workflows/{ro_run_id}/handoffs/{ro_hid}/complete"),
            Some(json!({ "output": { "approved": true } })),
        ),
    ] {
        let (st, denied) = h
            .req_with_token(method.clone(), &path, Some(ro_token), payload)
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} {path}: {denied}");
        assert_eq!(
            denied["error"]["code"], "forbidden",
            "{method} {path}: {denied}"
        );
    }

    let (st, still_present) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflows/{ro_wf_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{still_present}");
    assert_eq!(still_present["workflow"]["name"], "Readonly Scope Guard");

    h.shutdown().await;
}

#[tokio::test]
async fn g11_enforces_estop_boot_hold_taint_ceiling_and_tabular_sql_guards() {
    let h = TestHarness::start("guards", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-guards").await;

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Tainted & SQL Guard Flow",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "delegate_af",
                        "stepName": "delegate_step",
                        "repoId": "repo-1",
                        "taskSummary": "Apply patch",
                        "outputKey": "af_out"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"]
        .as_str()
        .expect("wf_id")
        .to_string();

    let (st, tainted_run) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false, "taint": 1, "authorityCeiling": 3 })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{tainted_run}");
    assert_eq!(tainted_run["workflowRun"]["status"], "NEEDS_YOU");
    assert_eq!(tainted_run["workflowRun"]["authorityCeiling"], 1);
    assert_eq!(
        tainted_run["outcome"]["failureCode"],
        "E_POLICY_ASK_CEILING"
    );

    let (st, sql_wf) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "SQL Guard Flow",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "tabular_query",
                        "stepName": "unsafe_sql",
                        "inputFormat": "csv",
                        "sourceStateKey": "csvData",
                        "sql": "SELECT * FROM rows; DROP TABLE rows",
                        "outputKey": "q_out"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sql_wf}");
    let sql_wf_id = sql_wf["workflow"]["workflowId"].as_str().unwrap();
    let (st, sql_run) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{sql_wf_id}/run"),
            Some(json!({ "dryRun": false, "initialState": { "csvData": "a\n1\n" } })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sql_run}");
    assert_eq!(sql_run["workflowRun"]["status"], "FAILED");
    assert_eq!(
        sql_run["outcome"]["failureCode"],
        "E_TABULAR_SQL_MULTI_STATEMENT"
    );

    let (st, _) = h
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "enabled": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, estop_create) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Blocked Create",
                "trigger": { "type": "manual" },
                "steps": [{ "kind": "check", "stepName": "c1", "predicate": { "stateKey": "k", "op": "exists" } }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{estop_create}");
    assert_eq!(estop_create["error"]["code"], "estop_active");

    let (st, estop_run) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{estop_run}");
    assert_eq!(estop_run["error"]["code"], "estop_active");
    h.shutdown().await;

    let bh = TestHarness::start("boothold", HostMode::BootHold).await;
    let db = DeskDb::open(&bh.data_dir.join("agentflow.db"), None).expect("open db");
    let bot_bh = db
        .create_bot(&json!({ "slug": "bot-bh", "displayName": "BH Bot" }))
        .expect("seed bot");
    let bh_bot_id = bot_bh["botId"].as_str().unwrap().to_string();
    let (st, bh_run) = bh
        .req(
            Method::POST,
            &format!("/api/bots/{bh_bot_id}/workflows/wf_any/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{bh_run}");
    assert_eq!(bh_run["error"]["code"], "host_boot_hold");
    bh.shutdown().await;
}

#[tokio::test]
async fn g11_waiting_handoff_rejects_definition_patch() {
    let h = TestHarness::start("b10-def-patch", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-b10-patch").await;
    let effect_file = h
        .data_dir
        .join("bots")
        .join(&bot_id)
        .join("workspace")
        .join("patched-effect.txt");

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Patch Guard Flow",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "ask_owner",
                        "stepName": "gate_step",
                        "question": "Approve?",
                        "outputKey": "ans"
                    },
                    {
                        "kind": "file",
                        "stepName": "write_step",
                        "mode": "write",
                        "relPath": "patched-effect.txt",
                        "contentFromStateKey": "payload",
                        "outputKey": "wf_out"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"]
        .as_str()
        .expect("wf_id")
        .to_string();

    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false, "initialState": { "payload": "NO" } })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run_id")
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid")
        .to_string();

    let (st, patched) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({
                "steps": [
                    {
                        "kind": "file",
                        "stepName": "gate_step",
                        "mode": "write",
                        "relPath": "patched-effect.txt",
                        "contentFromStateKey": "payload",
                        "outputKey": "ans"
                    },
                    {
                        "kind": "check",
                        "stepName": "done_check",
                        "predicate": { "stateKey": "ans", "op": "exists" }
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let (st, blocked) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "output": { "approved": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(blocked["error"]["code"], "handoff_stale_generation");
    assert!(!effect_file.exists());

    let (st, created_ver) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Version Mismatch Flow",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "ask_owner",
                        "stepName": "gate_v",
                        "question": "Approve v?",
                        "outputKey": "ans_v"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_ver}");
    let wf_v_id = created_ver["workflow"]["workflowId"]
        .as_str()
        .expect("wf_v_id")
        .to_string();
    let (st, started_v) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_v_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started_v}");
    let run_v_id = started_v["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run_v_id")
        .to_string();
    let hid_v = started_v["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid_v")
        .to_string();

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_definitions SET version=version+1 WHERE workflow_id=?1",
            [&wf_v_id],
        )?;
        Ok(())
    })
    .expect("bump def version");

    let (st, stale_step) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_v_id}/handoffs/{hid_v}/complete"),
            Some(json!({ "output": { "approved": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_step}");
    assert_eq!(stale_step["error"]["code"], "handoff_stale_step");

    h.shutdown().await;
}

#[tokio::test]
async fn g11_waiting_handoff_rejects_delete_and_recreate() {
    let h = TestHarness::start("b10-del-recreate", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-b10-del").await;
    let wf_id = "wf_b10_del_recreate";
    let def_body = json!({
        "workflowId": wf_id,
        "name": "Delete Recreate Flow",
        "trigger": { "type": "manual" },
        "steps": [
            {
                "kind": "ask_owner",
                "stepName": "gate_del",
                "question": "Approve delete test?",
                "outputKey": "ans"
            }
        ]
    });

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(def_body.clone()),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run_id")
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid")
        .to_string();

    let (st, deleted) = h
        .req(
            Method::DELETE,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{deleted}");

    let (st, after_del) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "output": { "approved": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{after_del}");
    assert_eq!(after_del["error"]["code"], "handoff_stale_generation");

    let (st, recreated) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(def_body),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{recreated}");
    assert_eq!(recreated["workflow"]["workflowId"], wf_id);

    let (st, after_recreate) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "output": { "approved": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{after_recreate}");
    assert_eq!(after_recreate["error"]["code"], "handoff_stale_generation");

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    let (status, comp): (String, i64) = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT status,completed_steps FROM workflow_runs WHERE workflow_run_id=?1",
                [&run_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(Into::into)
        })
        .expect("check run row");
    assert_ne!(status, "SUCCEEDED");
    assert_eq!(comp, 0);

    h.shutdown().await;
}

#[tokio::test]
async fn g11_handoff_rejects_corrupt_state() {
    let h = TestHarness::start("b10-corrupt-state", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-b10-corrupt").await;

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Corrupt State Flow",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "ask_owner",
                        "stepName": "gate_s",
                        "question": "Approve?",
                        "outputKey": "ans"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"]
        .as_str()
        .expect("wf_id")
        .to_string();

    let (st, run_hash) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false, "initialState": { "safe": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{run_hash}");
    let run1 = run_hash["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run1")
        .to_string();
    let hid1 = run_hash["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid1")
        .to_string();

    let (st, run_json) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false, "initialState": { "safe": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{run_json}");
    let run2 = run_json["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run2")
        .to_string();
    let hid2 = run_json["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid2")
        .to_string();

    let bad_state = "{tampered";
    let bad_state_matching_sha = sha256_lower_hex(bad_state.as_bytes());
    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    let orig_sha1: String = db
        .with_conn(|conn| {
            let s: String = conn.query_row(
                "SELECT state_sha256 FROM workflow_runs WHERE workflow_run_id=?1",
                [&run1],
                |r| r.get(0),
            )?;
            conn.execute(
                "UPDATE workflow_runs SET state_json=?2 WHERE workflow_run_id=?1",
                (&run1, "{\"safe\":false}"),
            )?;
            conn.execute(
                "UPDATE workflow_runs SET state_json=?2,state_sha256=?3 WHERE workflow_run_id=?1",
                (&run2, bad_state, &bad_state_matching_sha),
            )?;
            Ok(s)
        })
        .expect("corrupt state rows");

    let (st1, err1) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run1}/handoffs/{hid1}/complete"),
            Some(json!({ "output": { "approved": true } })),
        )
        .await;
    assert_eq!(st1, StatusCode::CONFLICT, "{err1}");
    assert_eq!(err1["error"]["code"], "workflow_state_conflict");

    let (st2, err2) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run2}/handoffs/{hid2}/complete"),
            Some(json!({ "output": { "approved": true } })),
        )
        .await;
    assert_eq!(st2, StatusCode::CONFLICT, "{err2}");
    assert_eq!(err2["error"]["code"], "workflow_state_conflict");

    let ((s1, h1, hs1), (s2, h2, hs2)) = db
        .with_conn(|conn| {
            let r1: (String, String) = conn.query_row(
                "SELECT state_json,state_sha256 FROM workflow_runs WHERE workflow_run_id=?1",
                [&run1],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let hs1: String = conn.query_row(
                "SELECT state FROM workflow_handoffs WHERE handoff_id=?1",
                [&hid1],
                |r| r.get(0),
            )?;
            let r2: (String, String) = conn.query_row(
                "SELECT state_json,state_sha256 FROM workflow_runs WHERE workflow_run_id=?1",
                [&run2],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let hs2: String = conn.query_row(
                "SELECT state FROM workflow_handoffs WHERE handoff_id=?1",
                [&hid2],
                |r| r.get(0),
            )?;
            Ok(((r1.0, r1.1, hs1), (r2.0, r2.1, hs2)))
        })
        .expect("verify corrupt state preserved");
    assert_eq!(s1, "{\"safe\":false}");
    assert_eq!(h1, orig_sha1);
    assert_eq!(hs1, "dispatched");
    assert_eq!(s2, bad_state);
    assert_eq!(h2, bad_state_matching_sha);
    assert_eq!(hs2, "dispatched");

    h.shutdown().await;
}

#[tokio::test]
async fn g11_initial_state_cannot_link_bot_run() {
    let h = TestHarness::start("b10-reserved-botrun", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-b10-botrun").await;

    let (st, bad_def) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Reserved Output Key Flow",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "ask_owner",
                        "stepName": "gate_bad_key",
                        "question": "Approve?",
                        "outputKey": "botRunId"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_def}");
    assert_eq!(bad_def["error"]["code"], "invalid_workflow_definition");

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Normal Flow",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "check",
                        "stepName": "c1",
                        "predicate": { "stateKey": "ok", "op": "equals", "expected": true }
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"]
        .as_str()
        .expect("wf_id")
        .to_string();

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    let bot_run = db
        .create_bot_run(
            &bot_id,
            &json!({ "domain": "ops", "prompt": "run once" }),
            UsageInitiatorKind::Owner,
        )
        .expect("create real bot run");
    let real_bot_run_id = bot_run["runId"].as_str().expect("runId").to_string();

    let (st, rejected) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({
                "dryRun": false,
                "initialState": { "ok": true, "botRunId": real_bot_run_id }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{rejected}");
    assert_eq!(rejected["error"]["code"], "invalid_workflow_run");

    let wf_runs: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM workflow_runs WHERE workflow_id=?1",
                [&wf_id],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("count workflow runs");
    assert_eq!(wf_runs, 0);

    h.shutdown().await;
}

#[tokio::test]
async fn g11_bot_completion_ignores_forged_legacy_link() {
    let h = TestHarness::start("b10-forged-link", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-b10-forged").await;

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Trusted Linked Flow",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "ask_owner",
                        "stepName": "gate_l",
                        "question": "Approve?",
                        "outputKey": "ans"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf = &created["workflow"];
    let wf_id = wf["workflowId"].as_str().expect("wf_id").to_string();
    let def_ver = wf["version"].as_i64().expect("version");
    let def_sha = wf["definitionSha256"].as_str().expect("sha").to_string();

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    let bot_run = db
        .create_bot_run(
            &bot_id,
            &json!({ "domain": "ops", "prompt": "linked", "workflowId": wf_id }),
            UsageInitiatorKind::Owner,
        )
        .expect("create linked bot run");
    let bot_run_id = bot_run["runId"].as_str().expect("runId").to_string();
    let trusted_wf_run_id = bot_run["workflowRunId"]
        .as_str()
        .expect("workflowRunId")
        .to_string();

    let forged_wf_run_id = "wfr_forged_legacy_link";
    let forged_state = serde_json::to_string(&json!({
        "botRunId": bot_run_id,
        "workflowId": wf_id
    }))
    .expect("forged state");
    let forged_sha = sha256_lower_hex(forged_state.as_bytes());
    let now = now_millis();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,'WAITING_HANDOFF',1,0,0,1,?6,?7,0,3,1,?8,?8)",
            (forged_wf_run_id, &wf_id, def_ver, &def_sha, &bot_id, &forged_state, &forged_sha, now),
        )?;
        Ok(())
    })
    .expect("seed forged legacy row");

    db.finish_bot_run(&bot_run_id, "DONE", None)
        .expect("finish bot run");

    let (trusted_status, forged_status, forged_comp): (String, String, i64) = db
        .with_conn(|conn| {
            let ts: String = conn.query_row(
                "SELECT status FROM workflow_runs WHERE workflow_run_id=?1",
                [&trusted_wf_run_id],
                |r| r.get(0),
            )?;
            let (fs, fc): (String, i64) = conn.query_row(
                "SELECT status,completed_steps FROM workflow_runs WHERE workflow_run_id=?1",
                [forged_wf_run_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            Ok((ts, fs, fc))
        })
        .expect("verify statuses");
    assert_eq!(trusted_status, "SUCCEEDED");
    assert_eq!(forged_status, "WAITING_HANDOFF");
    assert_eq!(forged_comp, 0);

    h.shutdown().await;
}

fn invalid_predicate_cases() -> Vec<Value> {
    vec![
        json!({"stateKey": "k", "op": "equals"}),
        json!({"stateKey": "k", "op": "not_equals"}),
        json!({"stateKey": "k", "op": "not_equals", "expecetd": null}),
        json!({"stateKey": "k", "op": "equals", "expected": null, "expecetd": 1}),
        json!({"stateKey": "k", "op": "gt", "expected": null}),
        json!({"stateKey": "k", "op": "gte", "expected": "0"}),
        json!({"stateKey": "k", "op": "lt", "expected": false}),
        json!({"stateKey": "k", "op": "lte", "expected": []}),
        json!({"stateKey": "k", "op": "gt", "expected": {}}),
        json!({"stateKey": "k", "op": "exists", "expected": null}),
        json!({"stateKey": "k", "op": "non_empty", "expected": false}),
    ]
}

fn bot_workspace_file(h: &TestHarness, bot_id: &str, rel: &str) -> PathBuf {
    h.data_dir
        .join("bots")
        .join(bot_id)
        .join("workspace")
        .join(rel)
}

fn remove_expected_from_step_in_db(
    db: &DeskDb,
    bot_id: &str,
    wf_id: &str,
    step_index: usize,
    run_id_to_pin: Option<&str>,
) -> String {
    let mut def = db
        .get_bot_workflow_definition(bot_id, wf_id)
        .expect("get def")["definition"]
        .clone();
    def["steps"][step_index]["predicate"]
        .as_object_mut()
        .expect("predicate object")
        .remove("expected");
    let raw = serde_json::to_string(&def).expect("serialize legacy def");
    let sha = af_desk_db::write::sha256_lower_hex(raw.as_bytes());
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_definitions SET definition_sha256 = ?1, definition_json = ?2 WHERE workflow_id = ?3",
            af_desk_db::rusqlite::params![sha, raw, wf_id],
        )?;
        if let Some(rid) = run_id_to_pin {
            conn.execute(
                "UPDATE workflow_runs SET definition_sha256 = ?1 WHERE workflow_run_id = ?2",
                af_desk_db::rusqlite::params![sha, rid],
            )?;
        }
        Ok(())
    })
    .expect("inject legacy predicate");
    sha
}

fn count_handoff_completed_events(db: &DeskDb, run_id: &str) -> i64 {
    db.with_conn(|conn| {
        let mut stmt =
            conn.prepare("SELECT payload FROM events WHERE type = 'workflow.handoff.completed'")?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let count = rows
            .into_iter()
            .filter(|raw| {
                serde_json::from_str::<Value>(raw)
                    .ok()
                    .and_then(|v| v["workflowRunId"].as_str().map(|id| id == run_id))
                    .unwrap_or(false)
            })
            .count() as i64;
        Ok(count)
    })
    .expect("count handoff completed events")
}

async fn run_check_case(
    h: &TestHarness,
    bot_id: &str,
    predicate: Value,
    initial_state: Value,
) -> (StatusCode, Value) {
    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Predicate Check",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "check",
                        "stepName": "c1",
                        "predicate": predicate,
                        "outputKey": "chk_out"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"].as_str().expect("wf_id");
    h.req(
        Method::POST,
        &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
        Some(json!({
            "dryRun": false,
            "initialState": initial_state
        })),
    )
    .await
}

#[tokio::test]
async fn g11_predicate_create_rejects_invalid_definitions() {
    let h = TestHarness::start("pred-create-reject", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-create").await;

    let mut cases = invalid_predicate_cases();
    cases.push(json!({"stateKey": "", "op": "exists"}));
    cases.push(json!({"stateKey": "   ", "op": "exists"}));
    cases.push(json!({"stateKey": "k".repeat(129), "op": "exists"}));
    cases.push(json!({"stateKey": "k", "op": "unknown_op", "expected": 1}));
    cases.push(json!("not-an-object"));

    for (idx, pred) in cases.iter().enumerate() {
        let (st, check_resp) = h
            .req(
                Method::POST,
                &format!("/api/bots/{bot_id}/workflows"),
                Some(json!({
                    "name": format!("Bad Check {idx}"),
                    "trigger": { "type": "manual" },
                    "steps": [{ "kind": "check", "stepName": "c1", "predicate": pred }]
                })),
            )
            .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "check case {idx} ({pred}): {check_resp}"
        );
        assert_eq!(
            check_resp["error"]["code"], "invalid_workflow_definition",
            "check case {idx} ({pred}): {check_resp}"
        );

        let (st, decide_resp) = h
            .req(
                Method::POST,
                &format!("/api/bots/{bot_id}/workflows"),
                Some(json!({
                    "name": format!("Bad Decide {idx}"),
                    "trigger": { "type": "manual" },
                    "steps": [
                        {
                            "kind": "decide_rule",
                            "stepName": "d1",
                            "predicate": pred,
                            "thenNextIndex": 2,
                            "elseNextIndex": 1
                        },
                        {
                            "kind": "ask_owner",
                            "stepName": "a1",
                            "question": "Continue?",
                            "outputKey": "ans"
                        }
                    ]
                })),
            )
            .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "decide_rule case {idx} ({pred}): {decide_resp}"
        );
        assert_eq!(
            decide_resp["error"]["code"], "invalid_workflow_definition",
            "decide_rule case {idx} ({pred}): {decide_resp}"
        );
    }

    let (st, missing_pred) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Missing Pred",
                "trigger": { "type": "manual" },
                "steps": [{ "kind": "check", "stepName": "c1" }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{missing_pred}");
    assert_eq!(missing_pred["error"]["code"], "invalid_workflow_definition");

    for raw_token in ["NaN", "Infinity"] {
        let raw_body = format!(
            "{{\"name\":\"Raw\",\"trigger\":{{\"type\":\"manual\"}},\"steps\":[{{\"kind\":\"check\",\"stepName\":\"c1\",\"predicate\":{{\"stateKey\":\"k\",\"op\":\"gt\",\"expected\":{raw_token}}}}}]}}"
        );
        let (st, raw_resp) = h
            .req_raw(
                Method::POST,
                &format!("/api/bots/{bot_id}/workflows"),
                Some(TOKEN),
                raw_body.into_bytes(),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{raw_token}: {raw_resp}");
        assert_eq!(raw_resp["error"]["code"], "invalid_json", "{raw_resp}");
    }

    let (st, list_resp) = h
        .req(Method::GET, &format!("/api/bots/{bot_id}/workflows"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{list_resp}");
    assert_eq!(list_resp["workflows"], json!([]));
    h.shutdown().await;
}

#[tokio::test]
async fn g11_predicate_patch_is_atomic() {
    let h = TestHarness::start("pred-patch-atomic", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-patch").await;

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Original Name",
                "trigger": { "type": "manual" },
                "steps": [{
                    "kind": "check",
                    "stepName": "c1",
                    "predicate": { "stateKey": "k", "op": "equals", "expected": null }
                }]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"]
        .as_str()
        .expect("wf_id")
        .to_string();
    let orig_version = created["workflow"]["version"].clone();
    let orig_sha = created["workflow"]["definitionSha256"].clone();
    let orig_def = created["workflow"]["definition"].clone();

    for (idx, bad_pred) in invalid_predicate_cases().into_iter().enumerate() {
        let (st, patch_resp) = h
            .req(
                Method::PATCH,
                &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
                Some(json!({
                    "name": format!("Should Not Save {idx}"),
                    "steps": [{ "kind": "check", "stepName": "c1", "predicate": bad_pred }]
                })),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "patch {idx}: {patch_resp}");
        assert_eq!(
            patch_resp["error"]["code"], "invalid_workflow_definition",
            "patch {idx}: {patch_resp}"
        );
    }

    let (st, after) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{after}");
    assert_eq!(after["workflow"]["name"], "Original Name");
    assert_eq!(after["workflow"]["version"], orig_version);
    assert_eq!(after["workflow"]["definitionSha256"], orig_sha);
    assert_eq!(after["workflow"]["definition"], orig_def);
    h.shutdown().await;
}

#[tokio::test]
async fn g11_predicate_null_round_trip() {
    let h = TestHarness::start("pred-null-rt", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-null").await;

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Null Round Trip",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "check",
                        "stepName": "eq_null",
                        "predicate": { "stateKey": "k", "op": "equals", "expected": null }
                    },
                    {
                        "kind": "check",
                        "stepName": "ne_null",
                        "predicate": { "stateKey": "k2", "op": "not_equals", "expected": null }
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"]
        .as_str()
        .expect("wf_id")
        .to_string();

    let assert_explicit_null = |wf: &Value| {
        for idx in [0usize, 1usize] {
            let pred = &wf["definition"]["steps"][idx]["predicate"];
            assert!(pred.get("expected").is_some(), "step {idx}: {pred}");
            assert_eq!(
                pred.get("expected"),
                Some(&Value::Null),
                "step {idx}: {pred}"
            );
        }
    };

    let (st, got1) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{got1}");
    assert_explicit_null(&got1["workflow"]);

    let (st, patched) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "name": "Null Round Trip Renamed" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    assert_eq!(patched["workflow"]["version"], 1);
    assert_explicit_null(&patched["workflow"]);

    let (st, got2) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{got2}");
    assert_eq!(got2["workflow"]["name"], "Null Round Trip Renamed");
    assert_explicit_null(&got2["workflow"]);
    h.shutdown().await;
}

#[tokio::test]
async fn g11_predicate_json_equality_matrix() {
    let h = TestHarness::start("pred-eq-matrix", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-eq").await;

    let cases = vec![
        (
            json!({"stateKey": "k", "op": "equals", "expected": null}),
            json!({"k": null}),
            "SUCCEEDED",
            None,
        ),
        (
            json!({"stateKey": "k", "op": "not_equals", "expected": null}),
            json!({"k": "x"}),
            "SUCCEEDED",
            None,
        ),
        (
            json!({"stateKey": "k", "op": "not_equals", "expected": null}),
            json!({"k": null}),
            "FAILED",
            Some("E_WORKFLOW_CHECK_FAILED"),
        ),
        (
            json!({"stateKey": "k", "op": "not_equals", "expected": null}),
            json!({}),
            "FAILED",
            Some("E_WORKFLOW_PREDICATE_STATE_MISSING"),
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": false}),
            json!({"k": 0}),
            "FAILED",
            Some("E_WORKFLOW_CHECK_FAILED"),
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": 0}),
            json!({"k": ""}),
            "FAILED",
            Some("E_WORKFLOW_CHECK_FAILED"),
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": ""}),
            json!({"k": []}),
            "FAILED",
            Some("E_WORKFLOW_CHECK_FAILED"),
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": []}),
            json!({"k": {}}),
            "FAILED",
            Some("E_WORKFLOW_CHECK_FAILED"),
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": {}}),
            json!({"k": null}),
            "FAILED",
            Some("E_WORKFLOW_CHECK_FAILED"),
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": false}),
            json!({"k": false}),
            "SUCCEEDED",
            None,
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": 0}),
            json!({"k": 0}),
            "SUCCEEDED",
            None,
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": ""}),
            json!({"k": ""}),
            "SUCCEEDED",
            None,
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": []}),
            json!({"k": []}),
            "SUCCEEDED",
            None,
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": {}}),
            json!({"k": {}}),
            "SUCCEEDED",
            None,
        ),
        (
            json!({"stateKey": "k", "op": "equals", "expected": 1}),
            json!({"k": 1.0}),
            "SUCCEEDED",
            None,
        ),
    ];

    for (pred, state, want_status, want_code) in cases {
        let (st, resp) = run_check_case(&h, &bot_id, pred.clone(), state.clone()).await;
        assert_eq!(st, StatusCode::CREATED, "{pred} vs {state}: {resp}");
        assert_eq!(
            resp["workflowRun"]["status"], want_status,
            "{pred} vs {state}: {resp}"
        );
        if let Some(code) = want_code {
            assert_eq!(
                resp["outcome"]["failureCode"], code,
                "{pred} vs {state}: {resp}"
            );
        }
    }
    h.shutdown().await;
}

#[tokio::test]
async fn g11_predicate_numeric_boundaries() {
    let h = TestHarness::start("pred-num-bounds", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-num").await;

    let matrix = [
        ("gt", -1, false),
        ("gt", 0, false),
        ("gt", 1, true),
        ("gte", -1, false),
        ("gte", 0, true),
        ("gte", 1, true),
        ("lt", -1, true),
        ("lt", 0, false),
        ("lt", 1, false),
        ("lte", -1, true),
        ("lte", 0, true),
        ("lte", 1, false),
    ];

    for (op, actual, pass) in matrix {
        let (st, resp) = run_check_case(
            &h,
            &bot_id,
            json!({"stateKey": "k", "op": op, "expected": 0}),
            json!({"k": actual}),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{op} {actual}: {resp}");
        if pass {
            assert_eq!(
                resp["workflowRun"]["status"], "SUCCEEDED",
                "{op} {actual}: {resp}"
            );
        } else {
            assert_eq!(
                resp["workflowRun"]["status"], "FAILED",
                "{op} {actual}: {resp}"
            );
            assert_eq!(
                resp["outcome"]["failureCode"], "E_WORKFLOW_CHECK_FAILED",
                "{op} {actual}: {resp}"
            );
        }
    }

    for (state, code) in [
        (json!({"k": "0"}), "E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER"),
        (json!({"k": null}), "E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER"),
        (json!({"k": false}), "E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER"),
        (json!({}), "E_WORKFLOW_PREDICATE_STATE_MISSING"),
    ] {
        let (st, resp) = run_check_case(
            &h,
            &bot_id,
            json!({"stateKey": "k", "op": "gte", "expected": 0}),
            state.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{state}: {resp}");
        assert_eq!(resp["workflowRun"]["status"], "FAILED", "{state}: {resp}");
        assert_eq!(resp["outcome"]["failureCode"], code, "{state}: {resp}");
    }
    h.shutdown().await;
}

#[tokio::test]
async fn g11_predicate_unary_missing_and_null() {
    let h = TestHarness::start("pred-unary", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-unary").await;

    let cases = [
        ("exists", json!({}), false),
        ("exists", json!({"k": null}), false),
        ("exists", json!({"k": false}), true),
        ("exists", json!({"k": 0}), true),
        ("exists", json!({"k": ""}), true),
        ("non_empty", json!({}), false),
        ("non_empty", json!({"k": null}), false),
        ("non_empty", json!({"k": " "}), false),
        ("non_empty", json!({"k": ""}), false),
        ("non_empty", json!({"k": []}), false),
        ("non_empty", json!({"k": {}}), false),
        ("non_empty", json!({"k": false}), false),
        ("non_empty", json!({"k": 0}), false),
        ("non_empty", json!({"k": "x"}), true),
        ("non_empty", json!({"k": [0]}), true),
        ("non_empty", json!({"k": {"a": 1}}), true),
    ];

    for (op, state, pass) in cases {
        let (st, resp) = run_check_case(
            &h,
            &bot_id,
            json!({"stateKey": "k", "op": op}),
            state.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{op} {state}: {resp}");
        if pass {
            assert_eq!(
                resp["workflowRun"]["status"], "SUCCEEDED",
                "{op} {state}: {resp}"
            );
        } else {
            assert_eq!(
                resp["workflowRun"]["status"], "FAILED",
                "{op} {state}: {resp}"
            );
            assert_eq!(
                resp["outcome"]["failureCode"], "E_WORKFLOW_CHECK_FAILED",
                "{op} {state}: {resp}"
            );
        }
    }
    h.shutdown().await;
}

#[tokio::test]
async fn g11_predicate_missing_key_fails_check() {
    let h = TestHarness::start("pred-missing-check", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-miss").await;

    let (st, resp) = run_check_case(
        &h,
        &bot_id,
        json!({"stateKey": "missing_k", "op": "not_equals", "expected": null}),
        json!({}),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{resp}");
    assert_eq!(resp["workflowRun"]["status"], "FAILED");
    assert_eq!(resp["workflowRun"]["completedSteps"], 0);
    assert_eq!(resp["workflowRun"]["currentStepIndex"], 0);
    assert_eq!(
        resp["outcome"]["failureCode"],
        "E_WORKFLOW_PREDICATE_STATE_MISSING"
    );

    let run_id = resp["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run_id");
    let (st, trace) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{trace}");
    let step = &trace["steps"][0];
    assert_eq!(step["status"], "failed");
    assert_eq!(
        step["output"]["errorCode"],
        "E_WORKFLOW_PREDICATE_STATE_MISSING"
    );
    assert_eq!(step["output"]["stateKey"], "missing_k");
    assert_eq!(step["output"]["op"], "not_equals");
    assert!(
        step["output"]["message"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    h.shutdown().await;
}

#[tokio::test]
async fn g11_predicate_error_never_routes_else() {
    let h = TestHarness::start("pred-err-no-else", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-noelse").await;
    let target = bot_workspace_file(&h, &bot_id, "err-else.txt");

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Error No Else",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "decide_rule",
                        "stepName": "branch",
                        "predicate": { "stateKey": "k", "op": "not_equals", "expected": null },
                        "thenNextIndex": 2,
                        "elseNextIndex": 1
                    },
                    {
                        "kind": "file",
                        "stepName": "write",
                        "mode": "write",
                        "relPath": "err-else.txt",
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "kind": "ask_owner",
                        "stepName": "done",
                        "question": "Done?",
                        "outputKey": "ans"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"].as_str().expect("wf_id");

    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({
                "dryRun": false,
                "initialState": { "payload": "NO" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    assert_eq!(started["workflowRun"]["status"], "FAILED");
    assert_eq!(started["workflowRun"]["completedSteps"], 0);
    assert_eq!(started["workflowRun"]["currentStepIndex"], 0);
    assert_eq!(
        started["outcome"]["failureCode"],
        "E_WORKFLOW_PREDICATE_STATE_MISSING"
    );
    assert!(!target.exists());

    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run_id");
    let (st, trace) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{trace}");
    assert_eq!(trace["steps"].as_array().map(Vec::len), Some(1));
    assert_eq!(trace["steps"][0]["status"], "failed");
    assert_eq!(trace["handoffs"], json!([]));
    h.shutdown().await;
}

#[tokio::test]
async fn g11_predicate_false_routes_else() {
    let h = TestHarness::start("pred-false-else", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-else").await;
    let target = bot_workspace_file(&h, &bot_id, "false-else.txt");

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "False Takes Else",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "decide_rule",
                        "stepName": "branch",
                        "predicate": { "stateKey": "k", "op": "not_equals", "expected": null },
                        "thenNextIndex": 2,
                        "elseNextIndex": 1
                    },
                    {
                        "kind": "file",
                        "stepName": "write",
                        "mode": "write",
                        "relPath": "false-else.txt",
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "kind": "ask_owner",
                        "stepName": "done",
                        "question": "Done?",
                        "outputKey": "ans"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"].as_str().expect("wf_id");

    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({
                "dryRun": false,
                "initialState": { "k": null, "payload": "YES" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    assert_eq!(started["workflowRun"]["status"], "WAITING_HANDOFF");
    assert_eq!(started["workflowRun"]["completedSteps"], 2);
    assert_eq!(fs::read_to_string(&target).expect("read target"), "YES");
    h.shutdown().await;
}

#[tokio::test]
async fn g11_legacy_predicate_rejected_before_effects() {
    let h = TestHarness::start("pred-leg-effects", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-legeff").await;
    let target = bot_workspace_file(&h, &bot_id, "legacy-effects.txt");

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Legacy Effects",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "decide_rule",
                        "stepName": "branch",
                        "predicate": { "stateKey": "k", "op": "not_equals", "expected": null },
                        "thenNextIndex": 2,
                        "elseNextIndex": 1
                    },
                    {
                        "kind": "file",
                        "stepName": "write",
                        "mode": "write",
                        "relPath": "legacy-effects.txt",
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "kind": "ask_owner",
                        "stepName": "done",
                        "question": "Done?",
                        "outputKey": "ans"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"]
        .as_str()
        .expect("wf_id")
        .to_string();

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    remove_expected_from_step_in_db(&db, &bot_id, &wf_id, 0, None);

    let (st, fetched) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fetched}");

    let (st, dry) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": true })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{dry}");
    assert_eq!(dry["error"]["code"], "invalid_workflow_definition");

    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({
                "dryRun": false,
                "initialState": { "k": null, "payload": "NO" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{started}");
    assert_eq!(started["error"]["code"], "invalid_workflow_definition");

    let (st, patch_meta) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "name": "Metadata Only" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{patch_meta}");
    assert_eq!(patch_meta["error"]["code"], "invalid_workflow_definition");

    let (st, runs) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows?botId={bot_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{runs}");
    assert_eq!(runs["workflows"], json!([]));
    assert!(!target.exists());
    h.shutdown().await;
}

#[tokio::test]
async fn g11_legacy_predicate_rejected_before_consumption() {
    let h = TestHarness::start("pred-leg-consume", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-legcons").await;
    let target = bot_workspace_file(&h, &bot_id, "legacy-resume.txt");

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Legacy Resume",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "ask_owner",
                        "stepName": "gate",
                        "question": "Approve?",
                        "outputKey": "gate_ans"
                    },
                    {
                        "kind": "decide_rule",
                        "stepName": "branch",
                        "predicate": { "stateKey": "k", "op": "not_equals", "expected": null },
                        "thenNextIndex": 3,
                        "elseNextIndex": 2
                    },
                    {
                        "kind": "file",
                        "stepName": "write",
                        "mode": "write",
                        "relPath": "legacy-resume.txt",
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "kind": "ask_owner",
                        "stepName": "done",
                        "question": "Done?",
                        "outputKey": "done_ans"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"]
        .as_str()
        .expect("wf_id")
        .to_string();

    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({
                "dryRun": false,
                "initialState": { "k": null, "payload": "NO" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run_id")
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid")
        .to_string();

    let (st, before_trace) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{before_trace}");
    let before_run = &before_trace["workflowRun"];
    let before_steps_len = before_trace["steps"].as_array().map(Vec::len);

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    let before_events = count_handoff_completed_events(&db, &run_id);
    remove_expected_from_step_in_db(&db, &bot_id, &wf_id, 1, Some(&run_id));

    let (st, resumed) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "output": { "approved": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{resumed}");
    assert_eq!(resumed["error"]["code"], "invalid_workflow_definition");

    let (st, after_trace) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{after_trace}");
    let after_run = &after_trace["workflowRun"];
    assert_eq!(after_run["status"], "WAITING_HANDOFF");
    assert_eq!(after_trace["handoffs"][0]["state"], "dispatched");
    assert_eq!(after_run["stateSeq"], before_run["stateSeq"]);
    assert_eq!(after_run["stateJson"], before_run["stateJson"]);
    assert_eq!(after_run["stateSha256"], before_run["stateSha256"]);
    assert_eq!(after_run["completedSteps"], before_run["completedSteps"]);
    assert_eq!(
        after_run["currentStepIndex"],
        before_run["currentStepIndex"]
    );
    assert_eq!(
        after_trace["steps"].as_array().map(Vec::len),
        before_steps_len
    );
    assert_eq!(count_handoff_completed_events(&db, &run_id), before_events);
    assert!(!target.exists());
    h.shutdown().await;
}

#[tokio::test]
async fn g11_predicate_runtime_error_after_handoff() {
    let h = TestHarness::start("pred-err-after-ho", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-afterho").await;
    let target = bot_workspace_file(&h, &bot_id, "after-err.txt");

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Runtime Error After Handoff",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "ask_owner",
                        "stepName": "gate",
                        "question": "Approve?",
                        "outputKey": "gate_ans"
                    },
                    {
                        "kind": "decide_rule",
                        "stepName": "amount_gate",
                        "predicate": { "stateKey": "amount", "op": "gte", "expected": 0 },
                        "thenNextIndex": 3,
                        "elseNextIndex": 2
                    },
                    {
                        "kind": "file",
                        "stepName": "write",
                        "mode": "write",
                        "relPath": "after-err.txt",
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "kind": "ask_owner",
                        "stepName": "done",
                        "question": "Done?",
                        "outputKey": "done_ans"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"].as_str().expect("wf_id");

    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({
                "dryRun": false,
                "initialState": { "amount": "not-a-number", "payload": "NO" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run_id")
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid")
        .to_string();

    let (st, resumed) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "output": { "approved": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{resumed}");
    assert_eq!(resumed["workflowRun"]["status"], "FAILED");
    assert_eq!(resumed["workflowRun"]["completedSteps"], 1);
    assert_eq!(resumed["workflowRun"]["currentStepIndex"], 1);
    assert_eq!(resumed["handoffs"].as_array().map(Vec::len), Some(1));
    assert_eq!(resumed["handoffs"][0]["state"], "consumed");
    assert!(!target.exists());

    let steps = resumed["steps"].as_array().expect("steps array");
    assert!(
        steps
            .iter()
            .any(|s| { s["stepIndex"] == 0 && s["attempt"] == 2 && s["status"] == "succeeded" })
    );
    let failed_step = steps
        .iter()
        .find(|s| s["stepIndex"] == 1 && s["kind"] == "decide_rule")
        .expect("failed decide_rule step");
    assert_eq!(failed_step["status"], "failed");
    assert_eq!(
        failed_step["output"]["errorCode"],
        "E_WORKFLOW_PREDICATE_STATE_NOT_NUMBER"
    );
    assert_eq!(failed_step["output"]["stateKey"], "amount");
    assert_eq!(failed_step["output"]["op"], "gte");
    assert!(
        failed_step["output"]["message"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );

    let (st, retry) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "output": { "approved": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{retry}");
    assert_eq!(retry["error"]["code"], "workflow_run_terminal");
    h.shutdown().await;
}

#[tokio::test]
async fn g11_connector_route_rejects_invalid_predicate() {
    let h = TestHarness::start("pred-conn-route", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-pred-conn").await;

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Mixed Connector Workflow",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "connector_read",
                        "stepName": "read_mail",
                        "connectorId": "conn-missing",
                        "operation": "mail.list",
                        "outputKey": "mail"
                    },
                    {
                        "kind": "check",
                        "stepName": "guard",
                        "predicate": { "stateKey": "k", "op": "not_equals", "expected": null }
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"]
        .as_str()
        .expect("wf_id")
        .to_string();

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    remove_expected_from_step_in_db(&db, &bot_id, &wf_id, 1, None);

    let (st, run_resp) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{run_resp}");
    assert_eq!(run_resp["error"]["code"], "invalid_workflow_definition");

    let (st, runs) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows?botId={bot_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{runs}");
    assert_eq!(runs["workflows"], json!([]));
    h.shutdown().await;
}

fn run_git(repo: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("git command");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn fake_run_done_line(run_id: &str) -> String {
    json!({
        "schema": "af-events/1",
        "trace_id": "0192f3a45b6c70008000000000000001",
        "span_id": "bf31c492df405b0c",
        "parent_span_id": null,
        "name": "run.done",
        "time": "2026-12-21T00:00:06Z",
        "attributes": {
            "agent_flow.run_id": run_id,
            "agent_flow.seq": 6,
            "agent_flow.record.hash": "ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b",
            "agent_flow.actor.kind": "controller",
            "agent_flow.span.kind": "run"
        }
    })
    .to_string()
}

fn make_controllable_fake_af(
    root: &Path,
    run_id: &str,
    done_run_id: &str,
    base_sha: &str,
    head_sha: &str,
) -> String {
    let root_s = root.display().to_string();
    let done_line = fake_run_done_line(done_run_id);
    format!(
        r#"#!/bin/sh
set -eu
ROOT="{root_s}"
cmd="${{1:-}}"
shift || true
if [ "$cmd" = "host" ] && [ "${{1:-}}" = "id" ]; then
  printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
  exit 0
fi
if [ "$cmd" = "state-root" ]; then
  printf '{{"resolved":"{root_s}/state-root","source":"env"}}\n'
  exit 0
fi
if [ "$cmd" = "start" ]; then
  printf '%s\n' "$*" >> "$ROOT/af-start.log"
  printf '{{"run":"{run_id}","branch":"af/{run_id}","worktree":"{root_s}/wt-{run_id}"}}\n'
  exit 0
fi
if [ "$cmd" = "status" ]; then
  proj=""
  run=""
  mode="board"
  prev=""
  for a in "$@"; do
    if [ "$prev" = "--project" ]; then proj="$a"; fi
    if [ "$prev" = "--run" ]; then run="$a"; fi
    if [ "$a" = "--summary" ]; then mode="summary"; fi
    if [ "$a" = "--events" ]; then mode="events"; fi
    prev="$a"
  done
  if [ -f "$ROOT/status-fail" ]; then
    exit 2
  fi
  if [ "$mode" = "summary" ]; then
    printf '{{"project":{{"id":"%s"}},"run":"{done_run_id}","summary":{{"sha":"{head_sha}","base_oid":"{base_sha}","verify":[{{"ok":true}}]}}}}\n' "$proj"
    exit 0
  fi
  if [ "$mode" = "events" ]; then
    printf '%s\n' '{done_line}'
    exit 0
  fi
  if [ -f "$ROOT/board-empty" ]; then
    printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[],"requests":[]}}\n' "$proj"
    exit 0
  fi
  desired="live"
  if [ -f "$ROOT/desired-done" ]; then desired="done"; fi
  if [ -f "$ROOT/board-foreign-run" ]; then
    printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"foreign-run-999","desired":"done","card_state":"DONE"}}]}}\n' "$proj"
    exit 0
  fi
  req_id=""
  if [ -f "$ROOT/board-req-id" ]; then req_id=$(cat "$ROOT/board-req-id"); fi
  orig=""
  if [ -f "$ROOT/board-origin" ]; then orig=$(cat "$ROOT/board-origin"); fi
  if [ -n "$req_id" ]; then
    printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{run_id}","request_id":"%s","origin":"%s","desired":"%s","card_state":"DONE","branch":"af/{run_id}","worktree":"{root_s}/wt-{run_id}"}}]}}\n' "$proj" "$req_id" "$orig" "$desired"
  else
    printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{run_id}","desired":"%s","card_state":"DONE","branch":"af/{run_id}","worktree":"{root_s}/wt-{run_id}"}}]}}\n' "$proj" "$desired"
  fi
  exit 0
fi
exit 0
"#
    )
}

async fn create_delegate_workflow(h: &TestHarness, bot_id: &str, steps: Value) -> String {
    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Delegate Workflow",
                "trigger": { "type": "manual" },
                "steps": steps
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    created["workflow"]["workflowId"]
        .as_str()
        .expect("workflowId")
        .to_string()
}

async fn wait_workflow_status(h: &TestHarness, run_id: &str, expected: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let (st, trace) = h
            .req(
                Method::GET,
                &format!("/api/bots/workflows/{run_id}/steps?includeDelegation=1"),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{trace}");
        if trace["workflowRun"]["status"].as_str() == Some(expected) {
            return trace;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for workflow {run_id} status={expected}, last={trace}"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

fn count_lines(path: &Path) -> usize {
    fs::read_to_string(path)
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

#[tokio::test]
async fn workflow_delegate_af_last_step_requires_verified_seal() {
    let h = TestHarness::start("del-last", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-del-last").await;
    let (repo, head) = h.init_git_repo("repo-last");
    h.register_project("proj-wf-last", "WF Last", &repo).await;
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-last-1",
        "af-run-last-1",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-last",
            "taskSummary": "Implement change",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, legacy_approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{legacy_approved}");
    assert_eq!(legacy_approved["workflowRun"]["status"], "RUNNING");
    assert_eq!(legacy_approved["workflowRun"]["completedSteps"], 0);
    assert!(legacy_approved["workflowRun"].get("delegation").is_none());

    let (st, with_del) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps?includeDelegation=1"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{with_del}");
    assert_eq!(with_del["workflowRun"]["status"], "RUNNING");
    assert_eq!(with_del["workflowRun"]["completedSteps"], 0);
    assert_eq!(with_del["workflowRun"]["delegation"]["stepIndex"], 0);
    assert_eq!(with_del["workflowRun"]["delegation"]["generation"], 1);
    assert_eq!(with_del["workflowRun"]["verifiedStepIndexes"], json!([]));

    tokio::time::sleep(Duration::from_millis(300)).await;
    let (st, still_live) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps?includeDelegation=1"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{still_live}");
    assert_eq!(still_live["workflowRun"]["status"], "RUNNING");
    assert_eq!(still_live["workflowRun"]["completedSteps"], 0);

    fs::write(h.root.join("desired-done"), "1").expect("mark done");
    let done = wait_workflow_status(&h, &run_id, "SUCCEEDED").await;
    assert_eq!(done["workflowRun"]["completedSteps"], 1);
    assert_eq!(done["workflowRun"]["verifiedStepIndexes"], json!([0]));
    assert_eq!(count_lines(&h.root.join("af-start.log")), 1);
    let db = h.open_db();
    let dels = db
        .list_af_delegations(Some("proj-wf-last"), Some(&bot_id))
        .expect("list dels");
    assert_eq!(dels.len(), 1);
    assert_eq!(dels[0].status, "DONE_VERIFIED");
    assert!(
        db.get_af_run_seal(&dels[0].delegation_id)
            .expect("seal lookup")
            .is_some()
    );
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_delegate_af_intermediate_step_resumes_after_seal() {
    let h = TestHarness::start("del-mid", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-del-mid").await;
    let (repo, head) = h.init_git_repo("repo-mid");
    h.register_project("proj-wf-mid", "WF Mid", &repo).await;
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-mid-1",
        "af-run-mid-1",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([
            {
                "kind": "delegate_af",
                "stepName": "implement",
                "repoId": "proj-wf-mid",
                "taskSummary": "Implement step",
                "outputKey": "af_out"
            },
            {
                "kind": "check",
                "stepName": "verify_output",
                "predicate": { "stateKey": "af_out", "op": "exists" },
                "outputKey": "checked"
            }
        ]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete?includeDelegation=1"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    assert_eq!(approved["workflowRun"]["status"], "RUNNING");
    assert_eq!(approved["workflowRun"]["completedSteps"], 0);
    assert!(
        approved["steps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["stepIndex"] != 1)
    );
    fs::write(h.root.join("desired-done"), "1").expect("mark done");
    let done = wait_workflow_status(&h, &run_id, "SUCCEEDED").await;
    assert_eq!(done["workflowRun"]["completedSteps"], 2);
    assert_eq!(done["workflowRun"]["verifiedStepIndexes"], json!([0]));
    assert!(
        done["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["stepIndex"] == 1 && s["status"] == "succeeded")
    );
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_delegate_af_foreign_run_never_completes() {
    let h = TestHarness::start("del-foreign", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-del-foreign").await;
    let (repo, head) = h.init_git_repo("repo-foreign");
    h.register_project("proj-wf-foreign", "WF Foreign", &repo)
        .await;
    fs::write(h.root.join("board-foreign-run"), "1").expect("foreign board");
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-own-1",
        "foreign-run-999",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-foreign",
            "taskSummary": "Own run only",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (st, trace) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps?includeDelegation=1"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{trace}");
    assert_eq!(trace["workflowRun"]["status"], "RUNNING");
    assert_eq!(trace["workflowRun"]["completedSteps"], 0);
    assert_eq!(trace["workflowRun"]["verifiedStepIndexes"], json!([]));
    let db = h.open_db();
    let dels = db
        .list_af_delegations(Some("proj-wf-foreign"), Some(&bot_id))
        .expect("list dels");
    assert_eq!(dels.len(), 1);
    assert!(
        db.get_af_run_seal(&dels[0].delegation_id)
            .expect("seal")
            .is_none()
    );
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_delegate_af_restart_tracks_existing_run_once() {
    let h = TestHarness::start("del-restart", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-del-restart").await;
    let (repo, head) = h.init_git_repo("repo-restart");
    h.register_project("proj-wf-restart", "WF Restart", &repo)
        .await;
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-restart-1",
        "af-run-restart-1",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-restart",
            "taskSummary": "Survive restart",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    let deadline = Instant::now() + Duration::from_secs(5);
    while count_lines(&h.root.join("af-start.log")) < 1 {
        assert!(Instant::now() < deadline, "af start not invoked");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let h = h.restart(HostMode::Normal).await;
    fs::write(h.root.join("desired-done"), "1").expect("mark done");
    let done = wait_workflow_status(&h, &run_id, "SUCCEEDED").await;
    assert_eq!(done["workflowRun"]["completedSteps"], 1);
    assert_eq!(count_lines(&h.root.join("af-start.log")), 1);
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_delegate_af_restart_after_lost_response_never_resubmits() {
    for (label, found_on_board, expected_status) in [
        ("lost-found", true, "SUCCEEDED"),
        ("lost-missing", false, "NEEDS_YOU"),
    ] {
        let h = TestHarness::start(label, HostMode::Normal).await;
        let bot_id = create_test_bot(&h, &format!("bot-{label}")).await;
        let (repo, head) = h.init_git_repo("repo-lost");
        let repo_id = format!("proj-{label}");
        h.register_project(&repo_id, "WF Lost", &repo).await;
        let af_run_id = format!("af-{label}-1");
        h.install_fake_af(&make_controllable_fake_af(
            &h.root, &af_run_id, &af_run_id, &head, &head,
        ));
        let wf_id = create_delegate_workflow(
            &h,
            &bot_id,
            json!([{
                "kind": "delegate_af",
                "stepName": "implement",
                "repoId": repo_id,
                "taskSummary": "Lost response recovery",
                "outputKey": "af_out"
            }]),
        )
        .await;
        let (st, started) = h
            .req(
                Method::POST,
                &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
                Some(json!({ "dryRun": false })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{started}");
        let run_id = started["workflowRun"]["workflowRunId"]
            .as_str()
            .unwrap()
            .to_string();
        let hid = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .unwrap()
            .to_string();
        let del_step_id = format!("af_delegate_{label}");
        let del_run_id = format!("wf:{run_id}:{del_step_id}");
        let req_id = af_protocol::af_delegation_request_id(&del_run_id, &del_step_id);
        let origin_str = format!("bot:{del_step_id}");
        let db = h.open_db();
        let started_del = db
            .approve_workflow_af_delegation(&WorkflowAfDelegationInput {
                workflow_run_id: run_id.clone(),
                handoff_id: hid.clone(),
                generation: 1,
                actor: "owner".to_string(),
                create: CreateAfDelegationInput {
                    delegation_id: None,
                    request_id: req_id.clone(),
                    bot_id: bot_id.clone(),
                    run_id: del_run_id,
                    step_id: del_step_id,
                    repo_id: repo_id.clone(),
                    task: "Lost response recovery".to_string(),
                    taint: false,
                    af_run_id: None,
                    status: AF_DELEGATION_STATUS_PENDING.to_string(),
                    receipt_json: Some(json!({
                        "originKind": "workflow",
                        "originBotId": bot_id,
                        "originWorkflowRunId": run_id,
                        "originHandoffId": hid,
                        "origin": origin_str,
                        "projectId": repo_id,
                        "projectName": "WF Lost",
                    })),
                },
                submit_json: json!({ "startBody": { "project": repo_id, "requestId": req_id } }),
            })
            .expect("seed approved delegation");
        db.claim_workflow_af_delegation_first_submit(&started_del.delegation.delegation_id)
            .expect("claim first submit");
        drop(db);
        if found_on_board {
            fs::write(h.root.join("board-req-id"), &req_id).expect("write req id");
            fs::write(h.root.join("board-origin"), &origin_str).expect("write origin");
            fs::write(h.root.join("desired-done"), "1").expect("mark done");
        } else {
            fs::write(h.root.join("board-empty"), "1").expect("empty board");
        }
        let h = h.restart(HostMode::Normal).await;
        let final_trace = wait_workflow_status(&h, &run_id, expected_status).await;
        assert_eq!(count_lines(&h.root.join("af-start.log")), 0);
        if found_on_board {
            assert_eq!(final_trace["workflowRun"]["completedSteps"], 1);
        } else {
            assert_eq!(final_trace["workflowRun"]["completedSteps"], 0);
        }
        h.shutdown().await;
    }
}

#[tokio::test]
async fn workflow_delegate_af_late_done_cannot_revive_cancelled_run() {
    let h = TestHarness::start("del-cancel", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-del-cancel").await;
    let (repo, head) = h.init_git_repo("repo-cancel");
    h.register_project("proj-wf-cancel", "WF Cancel", &repo)
        .await;
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-cancel-1",
        "af-run-cancel-1",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-cancel",
            "taskSummary": "Cancel test",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    let (st, cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/cancel"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["workflowRun"]["status"], "CANCELLED");

    fs::write(h.root.join("desired-done"), "1").expect("late done");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (st, trace) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps?includeDelegation=1"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{trace}");
    assert_eq!(trace["workflowRun"]["status"], "CANCELLED");
    assert_eq!(trace["workflowRun"]["completedSteps"], 0);
    let db = h.open_db();
    let dels = db
        .list_af_delegations(Some("proj-wf-cancel"), Some(&bot_id))
        .expect("list dels");
    assert_eq!(dels.len(), 1);
    assert!(
        matches!(dels[0].status.as_str(), "CANCELLED" | "FAILED"),
        "expected terminal delegation status after workflow cancel, got {}",
        dels[0].status
    );
    assert_ne!(
        dels[0]
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("verificationPending"))
            .and_then(Value::as_bool),
        Some(true)
    );
    assert!(
        db.get_af_run_seal(&dels[0].delegation_id)
            .expect("seal")
            .is_none()
    );
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_delegate_af_failed_tamper_never_seals() {
    let h = TestHarness::start("del-tamper", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-del-tamper").await;
    let (repo, base_head) = h.init_git_repo("repo-tamper");
    fs::write(
        repo.join("lib_test.rs"),
        concat!(
            "#[test]\n#",
            "[ignore]\nfn adds() { assert_eq!(2, 1 + 1); }\n"
        ),
    )
    .expect("tamper test");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-m", "tamper"]);
    let head = run_git(&repo, &["rev-parse", "HEAD"]);
    h.register_project("proj-wf-tamper", "WF Tamper", &repo)
        .await;
    fs::write(h.root.join("desired-done"), "1").expect("mark done");
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-tamper-1",
        "af-run-tamper-1",
        &base_head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-tamper",
            "taskSummary": "Tamper test",
            "outputKey": "af_out"
        },
        {"stepName":"approve","kind":"ask_owner","question":"send?","outputKey":"approval"},
        {"stepName":"send","kind":"effect_send","connectionId":"test","effectKind":"mail.send","targetRef":"alice@example.com","contentStateKey":"body","approvalStateKey":"approval","outputKey":"sent"}]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    let failed = wait_workflow_status(&h, &run_id, "FAILED").await;
    assert_eq!(failed["workflowRun"]["completedSteps"], 0);
    let db = h.open_db();
    assert_eq!(failed["handoffs"].as_array().unwrap().len(), 1);
    let attempted:i64=db.with_conn(|c|Ok(c.query_row(
        "SELECT count(*) FROM workflow_step_executions WHERE workflow_run_id=?1 AND kind='effect_send'",[&run_id],|row|row.get(0))?)).unwrap();
    assert_eq!(attempted, 0);
    let dels = db
        .list_af_delegations(Some("proj-wf-tamper"), Some(&bot_id))
        .expect("list dels");
    assert_eq!(dels.len(), 1);
    assert_eq!(dels[0].status, "FAILED");
    assert!(
        db.get_af_run_seal(&dels[0].delegation_id)
            .expect("seal")
            .is_none()
    );
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_delegate_af_unobservable_requires_owner() {
    let h = TestHarness::start("del-unobs", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-del-unobs").await;
    let (repo, head) = h.init_git_repo("repo-unobs");
    h.register_project("proj-wf-unobs", "WF Unobs", &repo).await;
    fs::write(h.root.join("status-fail"), "1").expect("fail status");
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-unobs-1",
        "af-run-unobs-1",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-unobs",
            "taskSummary": "Unobservable test",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();
    let db = h.open_db();
    let del_step_id = "af_delegate_unobs".to_string();
    let del_run_id = format!("wf:{run_id}:{del_step_id}");
    let req_id = af_protocol::af_delegation_request_id(&del_run_id, &del_step_id);
    let started_del = db
        .approve_workflow_af_delegation(&WorkflowAfDelegationInput {
            workflow_run_id: run_id.clone(),
            handoff_id: hid.clone(),
            generation: 1,
            actor: "owner".to_string(),
            create: CreateAfDelegationInput {
                delegation_id: None,
                request_id: req_id.clone(),
                bot_id: bot_id.clone(),
                run_id: del_run_id,
                step_id: del_step_id.clone(),
                repo_id: "proj-wf-unobs".to_string(),
                task: "Unobservable test".to_string(),
                taint: false,
                af_run_id: None,
                status: AF_DELEGATION_STATUS_PENDING.to_string(),
                receipt_json: Some(json!({
                    "originKind": "workflow",
                    "originBotId": bot_id,
                    "originWorkflowRunId": run_id,
                    "originHandoffId": hid,
                    "origin": format!("bot:{del_step_id}"),
                    "projectId": "proj-wf-unobs",
                    "projectName": "WF Unobs",
                })),
            },
            submit_json: json!({ "startBody": { "project": "proj-wf-unobs", "requestId": req_id } }),
        })
        .expect("seed del");
    db.update_af_delegation_status(&af_desk_db::UpdateAfDelegationStatusInput {
        delegation_id: started_del.delegation.delegation_id.clone(),
        status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
        af_run_id: Some("af-run-unobs-1".to_string()),
        run_done_event_sha256: None,
        tamper_verdict_sha256: None,
        receipt_json: None,
    })
    .expect("mark running");
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let poll_handle = tokio::spawn(
        af_desk_server::features::af_cli::delegation::poll_af_delegation_until_terminal(
            af_desk_server::features::af_cli::delegation::AfDelegationPollContext {
                db: std::sync::Arc::new(db),
                realtime: rt,
                data_dir: h.data_dir.clone(),
                project_id: "proj-wf-unobs".to_string(),
                project_name: "WF Unobs".to_string(),
                project_path: repo,
                delegation_id: started_del.delegation.delegation_id,
                request_id: req_id,
                af_run_id: "af-run-unobs-1".to_string(),
                initial_status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
                initial_branch: None,
                initial_worktree: None,
                origin: af_desk_server::features::af_cli::delegation::DelegationOrigin::Workflow {
                    bot_id,
                    workflow_run_id: run_id.clone(),
                    handoff_id: hid,
                },
                shutdown_rx: Some(shutdown_rx),
            },
            Duration::from_millis(20),
            Duration::from_millis(60),
            Duration::from_secs(2),
        ),
    );
    let needs_you = wait_workflow_status(&h, &run_id, "NEEDS_YOU").await;
    assert_eq!(needs_you["workflowRun"]["completedSteps"], 0);
    let _ = shutdown_tx.send(true);
    let _ = poll_handle.await;
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_ai_review_steps_open_and_capabilities_available() {
    let h = TestHarness::start("del-ai-review", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-ai-review").await;
    let (st, snap) = h.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["bots.workflow_handoff_steps"],
        json!({ "state": "available" })
    );
    assert_eq!(
        snap["capabilities"]["items"]["bots.workflow_triggers_skills"],
        json!({ "state": "available" })
    );
    assert_eq!(
        snap["capabilities"]["items"]["bots.routine_run_once_on_wake"],
        json!({ "state": "available" })
    );
    assert_eq!(
        snap["capabilities"]["items"]["channels.webhook_bot_wake"],
        json!({ "state": "available" })
    );
    for kind in ["ai", "review"] {
        let wf_id = create_delegate_workflow(
            &h,
            &bot_id,
            json!([{
                "kind": kind,
                "stepName": format!("step_{kind}"),
                "goalPrompt": "Runs via claimed executor",
                "outputKey": "out"
            }]),
        )
        .await;
        let (st, run_resp) = h
            .req(
                Method::POST,
                &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
                Some(json!({ "dryRun": false })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{kind}: {run_resp}");
        assert_eq!(run_resp["workflowRun"]["status"], "WAITING_HANDOFF");
    }
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_delegate_af_duplicate_owner_approval_submits_once() {
    let h = TestHarness::start("del-dup", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-del-dup").await;
    let (repo, head) = h.init_git_repo("repo-dup");
    h.register_project("proj-wf-dup", "WF Dup", &repo).await;
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-dup-1",
        "af-run-dup-1",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-dup",
            "taskSummary": "Single submit",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();
    let path = format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete");
    let body = json!({ "approved": true, "generation": 1 });
    let (r1, r2) = tokio::join!(
        h.req(Method::POST, &path, Some(body.clone())),
        h.req(Method::POST, &path, Some(body))
    );
    let mut statuses = vec![r1.0, r2.0];
    statuses.sort_by_key(|s| s.as_u16());
    assert_eq!(
        statuses,
        vec![StatusCode::OK, StatusCode::CONFLICT],
        "{r1:?} {r2:?}"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while count_lines(&h.root.join("af-start.log")) < 1 {
        assert!(Instant::now() < deadline, "af start not invoked");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(count_lines(&h.root.join("af-start.log")), 1);
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_delegate_af_rejects_stale_step_and_state_conflict() {
    let h = TestHarness::start("del-reject-codes", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-del-reject").await;
    let (repo, head) = h.init_git_repo("repo-reject");
    h.register_project("proj-wf-reject", "WF Reject", &repo)
        .await;
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-reject-1",
        "af-run-reject-1",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-reject",
            "taskSummary": "Initial task",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();

    {
        let db = h.open_db();
        let stripped = json!({ "kind": "delegate_af" }).to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE workflow_handoffs SET goal_json = ?2 WHERE handoff_id = ?1",
                [hid.as_str(), stripped.as_str()],
            )?;
            Ok(())
        })
        .expect("strip repoId");
    }
    let (st, missing_repo) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{missing_repo}");
    assert_eq!(missing_repo["error"]["code"], "handoff_stale_step");

    {
        let db = h.open_db();
        let restored = json!({
            "kind": "delegate_af",
            "stepIndex": 0,
            "stepName": "implement",
            "repoId": "proj-wf-reject",
            "taskSummary": "Initial task",
            "outputKey": "af_out"
        })
        .to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE workflow_handoffs SET goal_json = ?2 WHERE handoff_id = ?1",
                [hid.as_str(), restored.as_str()],
            )?;
            Ok(())
        })
        .expect("restore goal_json");
        db.set_project_kill_switch("proj-wf-reject", true)
            .expect("pause proj-wf-reject");
    }
    let (st, paused_wf) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{paused_wf}");
    assert_eq!(paused_wf["error"]["code"], "project_paused", "{paused_wf}");
    {
        let db = h.open_db();
        let state: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT state FROM workflow_handoffs WHERE handoff_id = ?1",
                    [hid.as_str()],
                    |r| r.get(0),
                )?)
            })
            .expect("handoff state");
        assert_eq!(state, "dispatched");
        db.set_project_kill_switch("proj-wf-reject", false)
            .expect("resume proj-wf-reject");
    }
    assert_eq!(count_lines(&h.root.join("af-start.log")), 0);

    {
        let db = h.open_db();
        let restored = json!({
            "kind": "delegate_af",
            "stepIndex": 0,
            "stepName": "implement",
            "repoId": "proj-wf-reject",
            "taskSummary": "Initial task",
            "outputKey": "af_out"
        })
        .to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE workflow_handoffs SET goal_json = ?2, generation = 0 WHERE handoff_id = ?1",
                [hid.as_str(), restored.as_str()],
            )?;
            Ok(())
        })
        .expect("corrupt handoff generation");
    }
    let (st, bad_state) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_state}");
    assert_eq!(
        bad_state["error"]["code"], "invalid_workflow_handoff",
        "{bad_state}"
    );
    let corrupt_err = h
        .open_db()
        .resume_workflow_after_verified_delegation(&run_id, 999)
        .expect_err("resume at wrong seq must conflict");
    assert!(matches!(
        corrupt_err,
        af_desk_db::DbError::Conflict {
            code: "workflow_state_conflict",
            ..
        }
    ));
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_delegate_af_ignores_client_fields_and_blocks_ai_handoff() {
    let h = TestHarness::start("del-client-fields", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-client-fields").await;
    let (repo, head) = h.init_git_repo("repo-client-fields");
    h.register_project("proj-wf-cf", "WF Client Fields", &repo)
        .await;
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-cf-1",
        "af-run-cf-1",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-cf",
            "taskSummary": "Authoritative task",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({
                "output": {
                    "approved": true,
                    "kind": "ask_owner",
                    "repoId": "evil-repo",
                    "taskSummary": "evil task"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    assert_eq!(approved["workflowRun"]["status"], "RUNNING");
    assert_eq!(approved["workflowRun"]["completedSteps"], 0);
    let db = h.open_db();
    let dels = db
        .list_af_delegations(Some("proj-wf-cf"), Some(&bot_id))
        .expect("list dels");
    assert_eq!(dels.len(), 1);
    assert_eq!(dels[0].repo_id, "proj-wf-cf");
    assert_eq!(
        dels[0].task_sha256,
        sha256_lower_hex("Authoritative task".as_bytes())
    );

    let ai_wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "ai",
            "stepName": "ai_step",
            "goalPrompt": "Blocked AI",
            "outputKey": "ai_out"
        }]),
    )
    .await;
    let ai_def = db
        .get_bot_workflow_definition(&bot_id, &ai_wf_id)
        .expect("ai def");
    let ai_ver = ai_def["version"].as_i64().unwrap();
    let ai_sha = ai_def["definitionSha256"].as_str().unwrap().to_string();
    let ai_run_id = "wfr_ai_handoff_blocked";
    let ai_hid = "hoff_ai_handoff_blocked";
    let now = now_millis();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,'WAITING_HANDOFF',1,0,0,1,'{}',?6,0,3,1,?7,?7)",
            (
                ai_run_id,
                &ai_wf_id,
                ai_ver,
                &ai_sha,
                &bot_id,
                sha256_lower_hex(b"{}"),
                now,
            ),
        )?;
        conn.execute(
            "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) VALUES (?1,?2,0,1,'ai',?3,'{}',?4,'dispatched',NULL,NULL,?5,?5)",
            (
                ai_hid,
                ai_run_id,
                sha256_lower_hex(b"ai-tok"),
                now + 60_000,
                now,
            ),
        )?;
        Ok(())
    })
    .expect("seed ai handoff");
    let (st, ai_err) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{ai_run_id}/handoffs/{ai_hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ai_err}");
    assert_eq!(
        ai_err["error"]["code"],
        "workflow_model_completion_forbidden"
    );
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_resume_failure_transitions_to_needs_you() {
    let h = TestHarness::start("del-resume-needs-you", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-resume-ny").await;
    let (repo, head) = h.init_git_repo("repo-resume-ny");
    h.register_project("proj-wf-rny", "WF Resume NY", &repo)
        .await;
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-rny-1",
        "af-run-rny-1",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([
            {
                "kind": "delegate_af",
                "stepName": "implement",
                "repoId": "proj-wf-rny",
                "taskSummary": "Step 1",
                "outputKey": "af_out"
            },
            {
                "kind": "check",
                "stepName": "verify_output",
                "predicate": { "stateKey": "af_out", "op": "exists" },
                "outputKey": "checked"
            }
        ]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    let deadline = Instant::now() + Duration::from_secs(5);
    while count_lines(&h.root.join("af-start.log")) < 1 {
        assert!(Instant::now() < deadline, "af start not invoked");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let db = h.open_db();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bots SET policy_epoch = policy_epoch + 1 WHERE bot_id = ?1",
            [bot_id.as_str()],
        )?;
        Ok(())
    })
    .expect("bump policy epoch");
    fs::write(h.root.join("desired-done"), "1").expect("mark done");
    let needs_you = wait_workflow_status(&h, &run_id, "NEEDS_YOU").await;
    assert_eq!(needs_you["workflowRun"]["completedSteps"], 1);
    assert_eq!(needs_you["workflowRun"]["verifiedStepIndexes"], json!([0]));
    let event_reason: String = db
        .with_conn(|conn| {
            let payload: String = conn.query_row(
                "SELECT payload FROM events \
                 WHERE type = 'workflow.run.needs_you' \
                   AND json_extract(payload, '$.workflowRunId') = ?1 \
                 ORDER BY seq DESC LIMIT 1",
                [run_id.as_str()],
                |r| r.get(0),
            )?;
            let val: Value = serde_json::from_str(&payload).expect("parse needs_you event");
            Ok(val["reason"].as_str().unwrap_or("").to_string())
        })
        .expect("query needs_you event");
    assert_eq!(event_reason, "stale_policy_epoch");
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_needs_you_pending_delegation_survives_boot_recovery() {
    let h = TestHarness::start("del-ny-boot", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-ny-boot").await;
    let (repo, head) = h.init_git_repo("repo-ny-boot");
    h.register_project("proj-wf-ny-boot", "WF NY Boot", &repo)
        .await;
    h.install_fake_af(&make_controllable_fake_af(
        &h.root,
        "af-run-ny-boot-1",
        "af-run-ny-boot-1",
        &head,
        &head,
    ));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-ny-boot",
            "taskSummary": "Survive needs_you boot",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .unwrap()
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .unwrap()
        .to_string();
    let del_step_id = "af_delegate_ny_boot".to_string();
    let del_run_id = format!("wf:{run_id}:{del_step_id}");
    let req_id = af_protocol::af_delegation_request_id(&del_run_id, &del_step_id);
    let db = h.open_db();
    let started_del = db
        .approve_workflow_af_delegation(&WorkflowAfDelegationInput {
            workflow_run_id: run_id.clone(),
            handoff_id: hid.clone(),
            generation: 1,
            actor: "owner".to_string(),
            create: CreateAfDelegationInput {
                delegation_id: None,
                request_id: req_id.clone(),
                bot_id: bot_id.clone(),
                run_id: del_run_id,
                step_id: del_step_id.clone(),
                repo_id: "proj-wf-ny-boot".to_string(),
                task: "Survive needs_you boot".to_string(),
                taint: false,
                af_run_id: None,
                status: AF_DELEGATION_STATUS_PENDING.to_string(),
                receipt_json: Some(json!({
                    "originKind": "workflow",
                    "originBotId": bot_id,
                    "originWorkflowRunId": run_id,
                    "originHandoffId": hid,
                    "origin": format!("bot:{del_step_id}"),
                    "projectId": "proj-wf-ny-boot",
                    "projectName": "WF NY Boot",
                })),
            },
            submit_json: json!({
                "startBody": {
                    "project": "proj-wf-ny-boot",
                    "requestId": req_id,
                    "origin": format!("bot:{del_step_id}"),
                    "title": "Survive needs_you boot",
                    "task": "Survive needs_you boot",
                    "managed": true
                }
            }),
        })
        .expect("seed pending delegation");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_runs SET status = 'NEEDS_YOU', state_seq = state_seq + 1 WHERE workflow_run_id = ?1",
            [run_id.as_str()],
        )?;
        Ok(())
    })
    .expect("mark workflow NEEDS_YOU");
    drop(db);

    let h = h.restart(HostMode::Normal).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (st, trace) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps?includeDelegation=1"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{trace}");
    assert_eq!(
        trace["workflowRun"]["status"], "NEEDS_YOU",
        "NEEDS_YOU workflow must not be auto-cancelled on boot recovery: {trace}"
    );
    assert_eq!(trace["workflowRun"]["completedSteps"], 0);
    assert_eq!(count_lines(&h.root.join("af-start.log")), 0);
    let db = h.open_db();
    let del = db
        .get_af_delegation(&started_del.delegation.delegation_id)
        .expect("get delegation");
    assert_eq!(del.status, AF_DELEGATION_STATUS_PENDING);
    h.shutdown().await;
}

type ScriptedStepCall = (String, String, i64, String);

type ScriptedStepResponder = dyn Fn(
        &af_desk_server::workflow_runtime::WorkflowStepExecutionRequest,
    ) -> Result<
        af_desk_server::workflow_runtime::WorkflowStepResult,
        af_desk_server::workflow_runtime::WorkflowStepRunError,
    > + Send
    + Sync;

struct ScriptedWorkflowRunner {
    calls: std::sync::Arc<std::sync::Mutex<Vec<ScriptedStepCall>>>,
    responder: std::sync::Arc<ScriptedStepResponder>,
}

impl af_desk_server::workflow_runtime::WorkflowStepRunner for ScriptedWorkflowRunner {
    fn execute_step<'a>(
        &'a self,
        request: &'a af_desk_server::workflow_runtime::WorkflowStepExecutionRequest,
    ) -> af_desk_server::workflow_runtime::types::WorkflowStepFuture<'a> {
        let calls = std::sync::Arc::clone(&self.calls);
        let responder = std::sync::Arc::clone(&self.responder);
        let req_clone = request.clone();
        Box::pin(async move {
            calls.lock().unwrap_or_else(|p| p.into_inner()).push((
                req_clone.workflow_run_id.clone(),
                req_clone.step_name.clone(),
                req_clone.generation,
                req_clone.prompt.clone(),
            ));
            responder(&req_clone)
        })
    }
}

fn install_bot_skill_fixture(
    db: &DeskDb,
    data_dir: &Path,
    bot_id: &str,
    skill_id: &str,
    body: &str,
) -> (String, String) {
    let skill_dir = data_dir
        .join("bots")
        .join(bot_id)
        .join("skills")
        .join(skill_id);
    fs::create_dir_all(&skill_dir).expect("create skill dir");
    fs::write(skill_dir.join("SKILL.md"), body).expect("write SKILL.md");
    let (tree_sha, _) =
        af_desk_db::bot_home_skills::compute_skill_tree_sha256(&skill_dir).expect("tree sha");
    let commit = "0123456789abcdef0123456789abcdef01234567".to_string();
    let now = now_millis();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
             VALUES (?1, ?2, ?3, ?4, 'owner', ?5)",
            af_desk_db::rusqlite::params![bot_id, skill_id, commit, tree_sha, now],
        )?;
        Ok(())
    })
    .expect("pin skill");
    (commit, tree_sha)
}

#[tokio::test]
async fn workflow_ai_review_executes_and_persists_verified_output() {
    let h = TestHarness::start("ai-rev-ok", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-exec-ok").await;
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::clone(&calls),
            responder: std::sync::Arc::new(|req| match req.kind {
                af_desk_db::ModelHandoffKind::Ai => {
                    Ok(af_desk_server::workflow_runtime::WorkflowStepResult::ai(
                        999,
                        "AI step produced draft",
                        json!({ "draft": "verified-artifact" }),
                    ))
                }
                af_desk_db::ModelHandoffKind::Review => Ok(
                    af_desk_server::workflow_runtime::WorkflowStepResult::review(
                        888,
                        af_desk_db::ModelHandoffReviewVerdict::Pass,
                        "Review passed",
                        vec![json!({ "check": "ok" })],
                        json!({ "approvedByReview": true }),
                    ),
                ),
            }),
        })));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([
            { "kind": "ai", "stepName": "draft", "goalPrompt": "Draft report", "outputKey": "draftOut" },
            { "kind": "review", "stepName": "check", "goalPrompt": "Review report", "outputKey": "reviewOut" }
        ]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run id")
        .to_string();
    h.server.notify_workflow_runtime();

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut review_hid = None;
    let mut review_gen = 1i64;
    while Instant::now() < deadline {
        let (_, trace) = h
            .req(
                Method::GET,
                &format!("/api/bots/workflows/{run_id}/steps"),
                None,
            )
            .await;
        if let Some(hobj) = trace["handoffs"].as_array().and_then(|arr| {
            arr.iter().find(|x| {
                x["kind"] == "review"
                    && matches!(x["state"].as_str(), Some("queued" | "dispatched"))
            })
        }) {
            review_hid = hobj["handoffId"].as_str().map(ToString::to_string);
            review_gen = hobj["generation"].as_i64().unwrap_or(1);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let review_hid = review_hid.expect("workflow should advance to review handoff");

    let (st, forged) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{review_hid}/complete"),
            Some(json!({ "approved": true, "generation": review_gen, "verdict": "pass" })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{forged}");
    assert_eq!(forged["error"]["code"], "workflow_model_result_forbidden");

    let (st, appr) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{review_hid}/complete"),
            Some(json!({ "approved": true, "generation": review_gen })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{appr}");
    assert_eq!(appr["status"], "queued_for_review_execution");
    h.server.notify_workflow_runtime();

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut final_trace = json!({});
    while Instant::now() < deadline {
        let (_, trace) = h
            .req(
                Method::GET,
                &format!("/api/bots/workflows/{run_id}/steps"),
                None,
            )
            .await;
        if trace["workflowRun"]["status"] == "SUCCEEDED" {
            final_trace = trace;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        final_trace["workflowRun"]["status"], "SUCCEEDED",
        "{final_trace}"
    );
    assert_eq!(final_trace["workflowRun"]["completedSteps"], 2);
    let state_json: Value = serde_json::from_str(
        final_trace["workflowRun"]["stateJson"]
            .as_str()
            .expect("stateJson"),
    )
    .expect("parse stateJson");
    assert_eq!(state_json["draftOut"]["schema"], 1);
    assert_eq!(state_json["draftOut"]["kind"], "ai");
    assert_eq!(state_json["draftOut"]["generation"], 1);
    assert_eq!(
        state_json["draftOut"]["output"]["draft"],
        "verified-artifact"
    );
    assert_eq!(state_json["reviewOut"]["schema"], 1);
    assert_eq!(state_json["reviewOut"]["kind"], "review");
    assert_eq!(state_json["reviewOut"]["verdict"], "pass");
    let expected_sha = sha256_lower_hex(
        final_trace["workflowRun"]["stateJson"]
            .as_str()
            .expect("stateJson")
            .as_bytes(),
    );
    assert_eq!(final_trace["workflowRun"]["stateSha256"], expected_sha);
    h.shutdown().await;
}

#[test]
fn workflow_review_approval_refuses_stop_flag_alone_then_accepts_once() {
    let root = std::env::temp_dir().join(format!(
        "af-wf-rev-stop-flag-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).expect("root");
    let db = DeskDb::open(
        &root.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let bot = db
        .create_bot(&json!({
            "slug": "bot-wf-stop-flag",
            "displayName": "Workflow Bot",
            "role": "ops",
            "autonomyLevel": 2
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("bot id").to_string();
    let workflow = db
        .create_bot_workflow_definition(
            &bot_id,
            &json!({
                "name": "Review Workflow",
                "trigger": { "type": "manual" },
                "steps": [
                    { "kind": "review", "stepName": "gate", "goalPrompt": "Review report", "outputKey": "out" }
                ]
            }),
        )
        .expect("create workflow");
    let workflow_id = workflow["workflowId"].as_str().expect("workflow id");
    let started = db
        .start_bot_workflow_run_with_delegate_af(&bot_id, workflow_id, &json!({ "dryRun": false }))
        .expect("start run");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run id");
    let handoff_id = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("handoff id");

    let set_stop_flag = |value: &str| {
        db.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE desk_flags SET value = ?1 WHERE key = 'estop'",
                [value],
            )?;
            assert_eq!(changed, 1);
            Ok(())
        })
        .expect("set stop flag");
    };
    let bot_gate = || {
        let bot = db.get_bot(&bot_id).expect("get bot");
        (
            bot["state"].clone(),
            bot["policyEpoch"].clone(),
            db.get_estop_epoch().expect("stop epoch"),
        )
    };
    let approvals = || {
        db.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM bot_approvals WHERE run_id = ?1",
                [run_id],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .expect("count approvals")
    };
    let approve = || {
        af_desk_server::workflow_runtime::approve_review_handoff_for_execution(
            &db,
            &bot_id,
            run_id,
            handoff_id,
            1,
            "owner",
            now_millis(),
        )
    };

    let gate_before = bot_gate();
    assert_eq!(gate_before.0, "active");
    for stopped in ["true", "1"] {
        set_stop_flag(stopped);
        assert_eq!(bot_gate(), gate_before);
        let refused = approve();
        assert!(
            matches!(
                refused,
                Err(af_desk_db::migrate::DbError::Forbidden {
                    code: "estop_active",
                    ..
                })
            ),
            "{stopped}: {refused:?}"
        );
        assert_eq!(approvals(), 0);
    }

    set_stop_flag("false");
    assert_eq!(bot_gate(), gate_before);
    let accepted = approve().expect("approve after the stop flag is cleared");
    assert_eq!(accepted["status"], "queued_for_review_execution");
    assert_eq!(approvals(), 1);
    drop(db);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn workflow_review_rejection_never_advances() {
    let h = TestHarness::start("rev-reject", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-rev-rej").await;
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::clone(&calls),
            responder: std::sync::Arc::new(|req| {
                Ok(
                    af_desk_server::workflow_runtime::WorkflowStepResult::review(
                        req.generation,
                        af_desk_db::ModelHandoffReviewVerdict::ChangesRequested,
                        "Changes requested",
                        vec![json!({ "issue": "missing evidence" })],
                        json!({}),
                    ),
                )
            }),
        })));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([
            { "kind": "review", "stepName": "gate", "goalPrompt": "Check quality", "outputKey": "gateOut" },
            { "kind": "ask_owner", "stepName": "after", "question": "Never reached?", "outputKey": "afterOut" }
        ]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run id")
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid")
        .to_string();
    let (st, rej) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": false, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{rej}");
    h.server.notify_workflow_runtime();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (_, trace) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_id}/steps"),
            None,
        )
        .await;
    assert_eq!(trace["workflowRun"]["status"], "CANCELLED", "{trace}");
    assert_eq!(trace["workflowRun"]["completedSteps"], 0);
    assert!(calls.lock().unwrap_or_else(|p| p.into_inner()).is_empty());

    let (st, started2) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started2}");
    let run_id2 = started2["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run2")
        .to_string();
    let hid2 = started2["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid2")
        .to_string();
    let (st, appr) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id2}/handoffs/{hid2}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{appr}");
    h.server.notify_workflow_runtime();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut final_st = String::new();
    while Instant::now() < deadline {
        let (_, trace) = h
            .req(
                Method::GET,
                &format!("/api/bots/workflows/{run_id2}/steps"),
                None,
            )
            .await;
        if trace["workflowRun"]["status"] == "NEEDS_YOU" {
            final_st = "NEEDS_YOU".to_string();
            assert_eq!(trace["workflowRun"]["completedSteps"], 0);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(final_st, "NEEDS_YOU");
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_handoff_race_restart_and_cancel() {
    let h = TestHarness::start("race-restart", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-race").await;
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([
            { "kind": "ai", "stepName": "race_step", "goalPrompt": "Race once", "outputKey": "out" }
        ]),
    )
    .await;
    let db = std::sync::Arc::new(h.open_db());
    let now = now_millis();
    let started = db
        .start_bot_workflow_run_with_delegate_af(&bot_id, &wf_id, &json!({ "dryRun": false }))
        .expect("start run");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run id")
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid")
        .to_string();

    use af_desk_db::{BotWorkflowModelHandoffStore, ClaimWorkflowModelHandoffInput};
    let db1 = std::sync::Arc::clone(&db);
    let db2 = std::sync::Arc::clone(&db);
    let (r1, h1) = (run_id.clone(), hid.clone());
    let (r2, h2) = (run_id.clone(), hid.clone());
    let (c1, c2) = tokio::join!(
        tokio::task::spawn_blocking(move || db1.claim_workflow_model_handoff(
            &ClaimWorkflowModelHandoffInput {
                workflow_run_id: r1,
                handoff_id: h1,
                generation: 1,
                lease_owner: "exec-a".to_string(),
                lease_ttl_ms: 1_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            }
        )),
        tokio::task::spawn_blocking(move || db2.claim_workflow_model_handoff(
            &ClaimWorkflowModelHandoffInput {
                workflow_run_id: r2,
                handoff_id: h2,
                generation: 1,
                lease_owner: "exec-b".to_string(),
                lease_ttl_ms: 1_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            }
        )),
    );
    let ok_count = [c1.expect("join1").is_ok(), c2.expect("join2").is_ok()]
        .into_iter()
        .filter(|b| *b)
        .count();
    assert_eq!(ok_count, 1, "exactly one concurrent claim must succeed");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_model_handoff_claims SET lease_expires_at = ?2 + 60000 WHERE workflow_run_id = ?1",
            af_desk_db::rusqlite::params![run_id, now],
        )?;
        Ok(())
    })
    .expect("keep claim lease unexpired across restart");
    drop(db);

    let h = h.restart(HostMode::Normal).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut status = String::new();
    while Instant::now() < deadline {
        let (_, trace) = h
            .req(
                Method::GET,
                &format!("/api/bots/workflows/{run_id}/steps"),
                None,
            )
            .await;
        if trace["workflowRun"]["status"] == "NEEDS_YOU" {
            status = "NEEDS_YOU".to_string();
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        status, "NEEDS_YOU",
        "stale claimed handoff must recover to NEEDS_YOU without auto-retry"
    );
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_rejects_corrupt_state_and_replaced_definition() {
    let db = std::sync::Arc::new(
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
    );
    let bot_id = "bot-wf-corrupt";
    let now = now_millis();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, policy_epoch, created_at, updated_at) \
             VALUES (?1, ?1, 'Workflow Bot', 'specialist', 'ops', ?2, 'active', 1, ?3, ?3)",
            af_desk_db::rusqlite::params![
                bot_id,
                af_desk_db::write::sha256_lower_hex(bot_id.as_bytes()),
                now
            ],
        )?;
        Ok(())
    })
    .expect("seed bot");
    let wf = db
        .create_bot_workflow_definition(
            bot_id,
            &json!({
                "name": "Delegate Workflow",
                "enabled": true,
                "trigger": { "type": "manual" },
                "steps": [
                    { "kind": "ai", "stepName": "s1", "goalPrompt": "Original", "outputKey": "out" }
                ]
            }),
        )
        .expect("wf");
    let wf_id = wf["workflowId"].as_str().expect("workflowId").to_string();
    let started = db
        .start_bot_workflow_run_with_delegate_af(bot_id, &wf_id, &json!({ "dryRun": false }))
        .expect("start");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run")
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid")
        .to_string();

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_definitions SET version = version + 1 WHERE workflow_id = ?1",
            [wf_id.as_str()],
        )?;
        Ok(())
    })
    .expect("bump def version");

    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let bots_root =
        std::env::temp_dir().join(format!("af-wf-e2e-corrupt-def-bots-{}", std::process::id()));
    let exec = af_desk_server::workflow_runtime::WorkflowExecutor::new(
        std::sync::Arc::clone(&db),
        std::sync::Arc::clone(&rt),
        bots_root,
        std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::clone(&calls),
            responder: std::sync::Arc::new(|req| {
                Ok(af_desk_server::workflow_runtime::WorkflowStepResult::ai(
                    req.generation,
                    "never",
                    json!({}),
                ))
            }),
        }),
        "test-exec",
    );
    let err = exec
        .execute_handoff(af_desk_server::workflow_runtime::ExecuteHandoffRequest {
            workflow_run_id: run_id.clone(),
            handoff_id: hid.clone(),
            generation: 1,
            owner_approval_id: None,
            review_payload_sha256: None,
            lease_ttl_ms: 10_000,
            now_ms: now_millis(),
        })
        .await;
    assert!(err.is_err(), "replaced definition must block execution");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_definitions SET version = version - 1 WHERE workflow_id = ?1",
            [wf_id.as_str()],
        )?;
        conn.execute(
            "UPDATE workflow_runs SET state_json = '{corrupt' WHERE workflow_run_id = ?1",
            [run_id.as_str()],
        )?;
        Ok(())
    })
    .expect("corrupt state");
    let err2 = exec
        .execute_handoff(af_desk_server::workflow_runtime::ExecuteHandoffRequest {
            workflow_run_id: run_id,
            handoff_id: hid,
            generation: 1,
            owner_approval_id: None,
            review_payload_sha256: None,
            lease_ttl_ms: 10_000,
            now_ms: now_millis(),
        })
        .await;
    assert!(err2.is_err(), "corrupt state_json must block execution");
    assert!(
        calls.lock().unwrap_or_else(|p| p.into_inner()).is_empty(),
        "blocked handoffs must not invoke model runner"
    );
}

#[tokio::test]
async fn workflow_delegate_af_cannot_complete_via_model_executor() {
    let h = TestHarness::start("b10-no-bypass", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-b10").await;
    let (repo, head) = h.init_git_repo("repo-b10-guard");
    h.register_project("proj-b10-guard", "B10 Guard", &repo)
        .await;
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([
            {
                "kind": "ai",
                "stepName": "prep",
                "goalPrompt": "Prepare delegation",
                "outputKey": "prepOut"
            },
            {
                "kind": "delegate_af",
                "stepName": "code_step",
                "repoId": "proj-b10-guard",
                "taskSummary": "Verified coding step",
                "outputKey": "delOut"
            }
        ]),
    )
    .await;
    let db = std::sync::Arc::new(h.open_db());
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let runner: std::sync::Arc<dyn af_desk_server::workflow_runtime::WorkflowStepRunner> =
        std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::clone(&calls),
            responder: std::sync::Arc::new(|req| {
                Ok(af_desk_server::workflow_runtime::WorkflowStepResult::ai(
                    req.generation,
                    "Prepared for af delegation",
                    json!({ "ready": true }),
                ))
            }),
        });
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::clone(&runner)));
    let exec = af_desk_server::workflow_runtime::WorkflowExecutor::new(
        std::sync::Arc::clone(&db),
        std::sync::Arc::clone(&rt),
        h.data_dir.join("bots"),
        runner,
        "exec-b10",
    );
    let started = db
        .start_bot_workflow_run_with_delegate_af(&bot_id, &wf_id, &json!({ "dryRun": false }))
        .expect("start ai -> delegate_af");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run")
        .to_string();
    let _ = head;
    h.server.notify_workflow_runtime();

    let wait_deadline = Instant::now() + Duration::from_secs(12);
    let trace = loop {
        let trace = db.list_workflow_steps(&run_id).expect("trace");
        let has_delegate = trace["handoffs"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|x| x["kind"] == "delegate_af"));
        if trace["workflowRun"]["status"] == "WAITING_HANDOFF"
            && trace["workflowRun"]["completedSteps"] == 1
            && trace["workflowRun"]["currentStepIndex"] == 1
            && has_delegate
        {
            break trace;
        }
        assert!(
            Instant::now() < wait_deadline,
            "timed out waiting for ai step to advance to delegate_af: {trace}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let del_hid = trace["handoffs"]
        .as_array()
        .expect("handoffs")
        .iter()
        .find(|x| x["kind"] == "delegate_af")
        .and_then(|x| x["handoffId"].as_str())
        .expect("delegate_af handoff created")
        .to_string();
    let err = exec
        .execute_handoff(af_desk_server::workflow_runtime::ExecuteHandoffRequest {
            workflow_run_id: run_id.clone(),
            handoff_id: del_hid,
            generation: 1,
            owner_approval_id: None,
            review_payload_sha256: None,
            lease_ttl_ms: 10_000,
            now_ms: now_millis(),
        })
        .await;
    match err {
        Err(af_desk_server::workflow_runtime::WorkflowExecutorError::Db(
            af_desk_db::migrate::DbError::Forbidden { code, .. },
        )) => assert_eq!(code, "workflow_delegate_af_forbidden"),
        other => panic!("expected workflow_delegate_af_forbidden, got {other:?}"),
    }
    let after = db.list_workflow_steps(&run_id).expect("after");
    assert_eq!(after["workflowRun"]["completedSteps"], 1);
    assert_eq!(calls.lock().unwrap_or_else(|p| p.into_inner()).len(), 1);
    drop(db);
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_triggers_schedule_event_watch_and_pinned_skills() {
    let h = TestHarness::start("trg-skills", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-trg").await;
    let db = std::sync::Arc::new(h.open_db());
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());

    let (_c1, sha1) = install_bot_skill_fixture(
        &db,
        &h.data_dir,
        &bot_id,
        "skill-alpha",
        "# Alpha\nVerify facts first.",
    );
    let (_c2, sha2) = install_bot_skill_fixture(
        &db,
        &h.data_dir,
        &bot_id,
        "skill-beta",
        "# Beta\nOutput concise JSON.",
    );

    let wf_event = db
        .create_bot_workflow_definition(
            &bot_id,
            &json!({
                "name": "Event Workflow",
                "enabled": true,
                "trigger": { "type": "event", "event": "custom.ready" },
                "skillIds": ["skill-alpha", "skill-alpha", "skill-beta"],
                "steps": [{ "kind": "ai", "stepName": "ev_ai", "goalPrompt": "Handle event", "outputKey": "out" }]
            }),
        )
        .expect("create event wf");
    let wf_event_id = wf_event["workflowId"].as_str().expect("wf id").to_string();
    let wf_created_at = wf_event["createdAt"].as_i64().expect("createdAt");

    let pre_runs = af_desk_server::workflow_runtime::dispatch_workflow_event_trigger(
        &db,
        &rt,
        af_desk_server::workflow_runtime::WorkflowTriggerEvent {
            event_id: "ev-pre".to_string(),
            event_type: "custom.ready".to_string(),
            scope_project_id: None,
            origin_workflow_run_id: None,
            payload: json!({ "k": "old" }),
            occurred_at_ms: wf_created_at.saturating_sub(1_000),
        },
    )
    .await
    .expect("pre event");
    assert!(pre_runs.is_empty(), "pre-registration event must not fire");

    let event_calls =
        std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, Vec<String>)>::new()));
    let event_calls_cap = std::sync::Arc::clone(&event_calls);
    let event_wf_id_cap = wf_event_id.clone();
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            responder: std::sync::Arc::new(move |req| {
                if req.workflow_id == event_wf_id_cap {
                    let skill_ids = req
                        .pinned_skill_pairs
                        .iter()
                        .map(|pair| pair.0.clone())
                        .collect();
                    event_calls_cap
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push((req.prompt.clone(), skill_ids));
                }
                Ok(af_desk_server::workflow_runtime::WorkflowStepResult::ai(
                    req.generation,
                    "Skills injected",
                    json!({ "ok": true }),
                ))
            }),
        })));
    let fresh_runs = af_desk_server::workflow_runtime::dispatch_workflow_event_trigger(
        &db,
        &rt,
        af_desk_server::workflow_runtime::WorkflowTriggerEvent {
            event_id: "ev-1".to_string(),
            event_type: "custom.ready".to_string(),
            scope_project_id: None,
            origin_workflow_run_id: None,
            payload: json!({ "k": "new" }),
            occurred_at_ms: wf_created_at.saturating_add(1_000),
        },
    )
    .await
    .expect("fresh event");
    assert_eq!(fresh_runs.len(), 1);
    let triggered_run_id = fresh_runs[0].clone();

    let dup_runs = af_desk_server::workflow_runtime::dispatch_workflow_event_trigger(
        &db,
        &rt,
        af_desk_server::workflow_runtime::WorkflowTriggerEvent {
            event_id: "ev-1".to_string(),
            event_type: "custom.ready".to_string(),
            scope_project_id: None,
            origin_workflow_run_id: None,
            payload: json!({ "k": "dup" }),
            occurred_at_ms: wf_created_at.saturating_add(1_500),
        },
    )
    .await
    .expect("dup event");
    assert!(dup_runs.is_empty());

    let self_loop = af_desk_server::workflow_runtime::dispatch_workflow_event_trigger(
        &db,
        &rt,
        af_desk_server::workflow_runtime::WorkflowTriggerEvent {
            event_id: "ev-self".to_string(),
            event_type: "custom.ready".to_string(),
            scope_project_id: None,
            origin_workflow_run_id: Some(triggered_run_id.clone()),
            payload: json!({ "k": "loop" }),
            occurred_at_ms: wf_created_at.saturating_add(2_000),
        },
    )
    .await
    .expect("self loop");
    assert!(self_loop.is_empty());

    h.server.notify_workflow_runtime();
    let trace = wait_workflow_status(&h, &triggered_run_id, "SUCCEEDED").await;
    let (first_prompt, pinned_skill_ids) = {
        let guard = event_calls.lock().unwrap_or_else(|p| p.into_inner());
        assert_eq!(guard.len(), 1, "event workflow must invoke model once");
        guard[0].clone()
    };
    assert_eq!(pinned_skill_ids, ["skill-alpha", "skill-beta"]);
    assert!(first_prompt.contains(&format!("- id=skill-alpha sha256={sha1}")));
    assert!(first_prompt.contains(&format!("- id=skill-beta sha256={sha2}")));
    assert!(first_prompt.contains("UNTRUSTED WORKFLOW STATE DATA"));
    assert!(!first_prompt.contains("Verify facts first."));
    let state_json: Value =
        serde_json::from_str(trace["workflowRun"]["stateJson"].as_str().expect("state"))
            .expect("json");
    assert_eq!(
        state_json["out"]["output"]["pinnedSkills"]
            .as_array()
            .map(Vec::len),
        Some(2)
    );

    let _ = wf_event_id;
    let wf_watch = db
        .create_bot_workflow_definition(
            &bot_id,
            &json!({
                "name": "Watch Workflow",
                "enabled": true,
                "trigger": { "type": "watch", "watchId": "w-1" },
                "skillIds": [],
                "steps": [{ "kind": "ai", "stepName": "w_ai", "goalPrompt": "Handle watch", "outputKey": "out" }]
            }),
        )
        .expect("watch wf");
    let w_created = wf_watch["createdAt"].as_i64().expect("created");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_watch_cursors (watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256, watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at) \
             VALUES ('w-1', ?1, 'rt-1', 0, 0, ?2, '{}', 0, NULL, 0, ?3)",
            af_desk_db::rusqlite::params![bot_id, sha256_lower_hex(b"base"), w_created + 100],
        )?;
        Ok(())
    })
    .expect("seed watch baseline");
    let base_runs = af_desk_server::workflow_runtime::dispatch_workflow_watch_triggers(
        &db,
        &rt,
        w_created + 200,
    )
    .await
    .expect("baseline ignored");
    assert!(base_runs.is_empty());
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_watch_cursors SET baseline_recorded = 1, change_seq = 1, updated_at = ?1 WHERE watch_id = 'w-1'",
            [w_created + 500],
        )?;
        Ok(())
    })
    .expect("bump watch seq");
    af_desk_server::workflow_runtime::dispatch_workflow_watch_triggers(&db, &rt, w_created + 600)
        .await
        .expect("watch change fires");
    let watch_dup = af_desk_server::workflow_runtime::dispatch_workflow_watch_triggers(
        &db,
        &rt,
        w_created + 700,
    )
    .await
    .expect("watch dedup");
    assert!(watch_dup.is_empty());
    let watch_deadline = Instant::now() + Duration::from_secs(12);
    let watch_run_count = loop {
        let count = db
            .list_workflow_runs(Some(&bot_id))
            .expect("watch runs")
            .iter()
            .filter(|run| run["workflowId"] == wf_watch["workflowId"])
            .count();
        if count > 0 || Instant::now() >= watch_deadline {
            break count;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(
        watch_run_count, 1,
        "one watch change must create exactly one run"
    );

    let wf_sched = db
        .create_bot_workflow_definition(
            &bot_id,
            &json!({
                "name": "Schedule Workflow",
                "enabled": true,
                "trigger": { "type": "schedule", "cron": "* * * * *", "timezone": "UTC" },
                "skillIds": [],
                "steps": [{ "kind": "ai", "stepName": "sc_ai", "goalPrompt": "Tick", "outputKey": "out" }]
            }),
        )
        .expect("sched wf");
    let s_created = wf_sched["createdAt"].as_i64().expect("created");
    let mut cursors = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let sched_runs = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors,
        s_created + 120_000,
    )
    .await
    .expect("sched fire");
    assert_eq!(sched_runs.len(), 1);

    let skill_md_path = h
        .data_dir
        .join("bots")
        .join(&bot_id)
        .join("skills")
        .join("skill-alpha")
        .join("SKILL.md");
    fs::write(&skill_md_path, "TAMPERED CONTENT").expect("tamper skill");
    let tamper_err = af_desk_server::workflow_runtime::resolve_and_verify_workflow_skills(
        &db,
        &h.data_dir.join("bots"),
        &bot_id,
        &["skill-alpha".to_string()],
    );
    assert!(tamper_err.is_err(), "tampered skill must fail closed");

    let bots_root = h.data_dir.join("bots");
    for withdrawn_id in ["grilling", "plan-reviewer"] {
        let rel = af_skill_bundle::registry::find_reviewed_release(withdrawn_id, "1.0.0")
            .expect("registry")
            .expect("withdrawn release");
        let skill_dir = bots_root.join(&bot_id).join("skills").join(withdrawn_id);
        fs::create_dir_all(&skill_dir).expect("mkdir withdrawn skill");
        for &(rel_path, bytes) in &rel.files {
            let dest = skill_dir.join(rel_path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::write(&dest, bytes).expect("write withdrawn file");
        }
        let now = now_millis();
        let manifest_json = serde_json::to_string(
            &rel.release
                .files
                .iter()
                .map(|f| {
                    json!({
                        "relPath": f.rel_path,
                        "role": "skill",
                        "sha256": f.sha256,
                        "bytes": f.bytes,
                        "inert": false
                    })
                })
                .collect::<Vec<_>>(),
        )
        .expect("manifest");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
                 VALUES (?1, ?2, ?3, ?4, 'owner', ?5)",
                af_desk_db::rusqlite::params![
                    &bot_id,
                    withdrawn_id,
                    &rel.release.source.base_commit,
                    &rel.release.tree.sha256,
                    now
                ],
            )?;
            conn.execute(
                "INSERT INTO bot_skill_catalog (bot_id, skill_id, git_commit, tree_sha256, name, description, triggers_json, allowed_tools_json, version, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) \
                 VALUES (?1, ?2, ?3, ?4, ?2, ?5, '[]', '[]', ?6, ?7, ?8, 'owner', 'owner', ?9)",
                af_desk_db::rusqlite::params![
                    &bot_id,
                    withdrawn_id,
                    &rel.release.source.base_commit,
                    &rel.release.tree.sha256,
                    &rel.parsed.description,
                    &rel.release.version,
                    &manifest_json,
                    rel.raw_skill_md.len() as i64,
                    now
                ],
            )?;
            Ok(())
        })
        .expect("seed withdrawn bot skill");
        let wf_err = af_desk_server::workflow_runtime::resolve_and_verify_workflow_skills(
            &db,
            &bots_root,
            &bot_id,
            &[withdrawn_id.to_string()],
        )
        .expect_err("withdrawn workflow skill must be rejected with guidance");
        match wf_err {
            af_desk_db::DbError::Forbidden { code, message } => {
                assert_eq!(code, "workflow_skill_revoked");
                assert!(
                    message.contains("withdrawn") && message.contains("Replacement:"),
                    "workflow error must explain reason and replacement for {withdrawn_id}: {message}"
                );
            }
            other => panic!("expected workflow_skill_revoked for {withdrawn_id}, got {other:?}"),
        }
    }

    let (skills_st, skills_body) = h
        .req(Method::GET, &format!("/api/bots/{bot_id}/skills"), None)
        .await;
    assert_eq!(skills_st, StatusCode::OK);
    let listed_skills = skills_body["skills"].as_array().expect("skills array");
    for withdrawn_id in ["grilling", "plan-reviewer"] {
        let entry = listed_skills
            .iter()
            .find(|item| item["skillId"] == withdrawn_id)
            .expect("withdrawn pin returned by HTTP");
        assert!(
            entry["withdrawn"]["reason"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "HTTP GET /api/bots/:id/skills must expose withdrawn.reason for {withdrawn_id}: {entry}"
        );
        assert!(
            entry["withdrawn"]["replacement"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "HTTP GET /api/bots/:id/skills must expose withdrawn.replacement for {withdrawn_id}: {entry}"
        );
    }

    let custom_bot_id = create_test_bot(&h, "bot-custom-grilling").await;
    let custom_tree = sha256_lower_hex(b"user-custom-grilling-content");
    let custom_now = now_millis();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
             VALUES (?1, 'grilling', 'abcdef0123456789abcdef0123456789abcdef01', ?2, 'owner', ?3)",
            af_desk_db::rusqlite::params![&custom_bot_id, &custom_tree, custom_now],
        )?;
        conn.execute(
            "INSERT INTO bot_skill_catalog (bot_id, skill_id, git_commit, tree_sha256, name, description, triggers_json, allowed_tools_json, version, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) \
             VALUES (?1, 'grilling', 'abcdef0123456789abcdef0123456789abcdef01', ?2, 'grilling', 'custom skill', '[]', '[]', '1.0.0', '[]', 28, 'owner', 'owner', ?3)",
            af_desk_db::rusqlite::params![&custom_bot_id, &custom_tree, custom_now],
        )?;
        Ok(())
    })
    .expect("seed custom grilling bot skill");
    let (custom_st, custom_body) = h
        .req(
            Method::GET,
            &format!("/api/bots/{custom_bot_id}/skills"),
            None,
        )
        .await;
    assert_eq!(custom_st, StatusCode::OK);
    let custom_entry = custom_body["skills"]
        .as_array()
        .expect("custom skills array")
        .iter()
        .find(|item| item["skillId"] == "grilling")
        .expect("custom grilling skill returned");
    assert!(
        custom_entry.get("withdrawn").is_none(),
        "custom same-id skill with different tree_sha256 must not be marked withdrawn: {custom_entry}"
    );

    let (wf_create_st, wf_created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Withdrawn Skill Workflow",
                "enabled": true,
                "trigger": { "type": "manual" },
                "skillIds": ["grilling"],
                "steps": [{ "kind": "ai", "stepName": "w_ai", "goalPrompt": "Run with grilling", "outputKey": "out" }]
            })),
        )
        .await;
    assert_eq!(wf_create_st, StatusCode::CREATED, "wf create: {wf_created}");
    let withdrawn_wf_id = wf_created["workflow"]["workflowId"]
        .as_str()
        .or_else(|| wf_created["workflowId"].as_str())
        .expect("workflowId");
    let withdrawn_calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let withdrawn_calls_cap = std::sync::Arc::clone(&withdrawn_calls);
    let withdrawn_wf_id_cap = withdrawn_wf_id.to_string();
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            responder: std::sync::Arc::new(move |req| {
                if req.workflow_id == withdrawn_wf_id_cap {
                    withdrawn_calls_cap
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push(req.workflow_run_id.clone());
                    return Err(
                        af_desk_server::workflow_runtime::WorkflowStepRunError::deterministic(
                            "withdrawn_skill_invoked",
                            "withdrawn workflow skill must not invoke model",
                        ),
                    );
                }
                Ok(af_desk_server::workflow_runtime::WorkflowStepResult::ai(
                    req.generation,
                    "ok",
                    json!({ "ok": true }),
                ))
            }),
        })));
    let (wf_run_st, wf_run_body) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{withdrawn_wf_id}/run"),
            Some(json!({ "input": {} })),
        )
        .await;
    assert_eq!(wf_run_st, StatusCode::CREATED, "wf run: {wf_run_body}");
    let withdrawn_run_id = wf_run_body["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("workflowRunId");
    h.server.notify_workflow_runtime();
    let failed_trace = wait_workflow_status(&h, withdrawn_run_id, "FAILED").await;
    assert!(
        withdrawn_calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_empty(),
        "withdrawn workflow skill must not invoke model"
    );
    let failed_json = serde_json::to_string(&failed_trace).unwrap_or_default();
    assert!(
        failed_json.contains("workflow_skill_revoked"),
        "workflow run trace must record workflow_skill_revoked: {failed_json}"
    );

    drop(db);
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_review_survives_estop_toggle_policy_epoch() {
    let h = TestHarness::start("rev-estop-epoch", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-estop-ep").await;
    let (st, _) = h
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = h
        .req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::clone(&calls),
            responder: std::sync::Arc::new(|req| {
                Ok(
                    af_desk_server::workflow_runtime::WorkflowStepResult::review(
                        req.generation,
                        af_desk_db::ModelHandoffReviewVerdict::Pass,
                        "Review passed after estop toggle",
                        vec![],
                        json!({ "ok": true }),
                    ),
                )
            }),
        })));
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([
            { "kind": "review", "stepName": "rev_ep", "goalPrompt": "Review after estop", "outputKey": "out" }
        ]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run")
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid")
        .to_string();
    let (st, appr) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{appr}");
    h.server.notify_workflow_runtime();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut final_st = String::new();
    while Instant::now() < deadline {
        let (_, trace) = h
            .req(
                Method::GET,
                &format!("/api/bots/workflows/{run_id}/steps"),
                None,
            )
            .await;
        if trace["workflowRun"]["status"] == "SUCCEEDED" {
            final_st = "SUCCEEDED".to_string();
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(final_st, "SUCCEEDED");
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_tampered_skill_fails_deterministically_after_claim() {
    let h = TestHarness::start("tamper-fail", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-tamper-fail").await;
    let db = std::sync::Arc::new(h.open_db());
    let (_c, _sha) =
        install_bot_skill_fixture(&db, &h.data_dir, &bot_id, "skill-tamp", "# Valid\nCheck.");
    let wf = db
        .create_bot_workflow_definition(
            &bot_id,
            &json!({
                "name": "Tampered Skill WF",
                "enabled": true,
                "trigger": { "type": "manual" },
                "skillIds": ["skill-tamp"],
                "steps": [{ "kind": "ai", "stepName": "s1", "goalPrompt": "Run", "outputKey": "out" }]
            }),
        )
        .expect("wf");
    let wf_id = wf["workflowId"].as_str().expect("wf id").to_string();
    let tampered_calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let tampered_calls_cap = std::sync::Arc::clone(&tampered_calls);
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            responder: std::sync::Arc::new(move |req| {
                tampered_calls_cap
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push(req.workflow_run_id.clone());
                panic!("tampered workflow skill must not invoke model");
            }),
        })));
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER hold_tamper_handoff AFTER INSERT ON workflow_handoffs \
             BEGIN UPDATE workflow_handoffs SET state = 'superseded' WHERE handoff_id = NEW.handoff_id; END;",
        )?)
    })
    .expect("hold handoff");
    let started = db
        .start_bot_workflow_run_with_delegate_af(&bot_id, &wf_id, &json!({ "dryRun": false }))
        .expect("start");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run")
        .to_string();
    assert_eq!(
        started["workflowRun"]["status"], "WAITING_HANDOFF",
        "{started}"
    );
    let skill_md = h
        .data_dir
        .join("bots")
        .join(&bot_id)
        .join("skills")
        .join("skill-tamp")
        .join("SKILL.md");
    fs::write(&skill_md, "TAMPERED").expect("tamper");
    let released_rows = db
        .with_conn(|conn| {
            conn.execute_batch("DROP TRIGGER hold_tamper_handoff")?;
            let changed = conn.execute(
                "UPDATE workflow_handoffs SET state = 'dispatched' \
                 WHERE workflow_run_id = ?1 AND state = 'superseded'",
                [&run_id],
            )?;
            Ok(changed)
        })
        .expect("release handoff");
    assert_eq!(released_rows, 1);
    h.server.notify_workflow_runtime();
    wait_workflow_status(&h, &run_id, "FAILED").await;
    assert!(
        tampered_calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_empty(),
        "tampered workflow skill must not invoke model"
    );
    let trace = db.list_workflow_steps(&run_id).expect("trace");
    assert_eq!(trace["workflowRun"]["status"], "FAILED", "{trace}");
    assert!(
        trace["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .any(|step| step["output"]["errorCode"] == "workflow_skill_tampered"),
        "{trace}"
    );
    drop(db);
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_live_event_and_replay_fire_exactly_once_and_ignore_isolated_chat() {
    let h = TestHarness::start("live-ev-dedup", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-ev-dedup").await;
    let db = std::sync::Arc::new(h.open_db());
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let wf = db
        .create_bot_workflow_definition(
            &bot_id,
            &json!({
                "name": "Dedup Event WF",
                "enabled": true,
                "trigger": { "type": "event", "event": "bot.chat.message" },
                "skillIds": [],
                "steps": [{ "kind": "ai", "stepName": "s1", "goalPrompt": "Handle", "outputKey": "out" }]
            }),
        )
        .expect("wf");
    let wf_id = wf["workflowId"].as_str().expect("wf id").to_string();
    let created_at = wf["createdAt"].as_i64().expect("createdAt");
    let ignored_wf = af_desk_server::workflow_runtime::dispatch_workflow_event_trigger(
        &db,
        &rt,
        af_desk_server::workflow_runtime::WorkflowTriggerEvent {
            event_id: "db:9001".to_string(),
            event_type: "bot.chat.message".to_string(),
            scope_project_id: None,
            origin_workflow_run_id: None,
            payload: json!({ "conversationId": "wf-run-123", "botId": bot_id }),
            occurred_at_ms: created_at + 1_000,
        },
    )
    .await
    .expect("ignored wf chat");
    assert!(ignored_wf.is_empty());

    let ignored_wh = af_desk_server::workflow_runtime::dispatch_workflow_event_trigger(
        &db,
        &rt,
        af_desk_server::workflow_runtime::WorkflowTriggerEvent {
            event_id: "db:9002".to_string(),
            event_type: "bot.chat.message".to_string(),
            scope_project_id: None,
            origin_workflow_run_id: None,
            payload: json!({ "conversationId": "webhook-slack-bot", "botId": bot_id }),
            occurred_at_ms: created_at + 1_000,
        },
    )
    .await
    .expect("ignored wh chat");
    assert!(ignored_wh.is_empty());

    let mut seq = 0i64;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, 'bot.chat.message', ?1, ?2)",
            af_desk_db::rusqlite::params![
                json!({ "conversationId": "conv-owner", "botId": bot_id }).to_string(),
                created_at + 2_000
            ],
        )?;
        seq = conn.last_insert_rowid();
        Ok(())
    })
    .expect("insert event");
    let live_runs = af_desk_server::workflow_runtime::dispatch_workflow_event_trigger(
        &db,
        &rt,
        af_desk_server::workflow_runtime::WorkflowTriggerEvent {
            event_id: format!("db:{seq}"),
            event_type: "bot.chat.message".to_string(),
            scope_project_id: None,
            origin_workflow_run_id: None,
            payload: json!({ "conversationId": "conv-owner", "botId": bot_id }),
            occurred_at_ms: created_at + 2_000,
        },
    )
    .await
    .expect("live dispatch");
    assert_eq!(live_runs.len(), 1);
    let mut cursors = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let replay_runs = af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
        &db,
        &rt,
        &mut cursors,
        created_at + 3_000,
    )
    .await
    .expect("replay dispatch");
    assert!(
        replay_runs.is_empty(),
        "replay of live event with same db:seq must dedup"
    );
    let total_runs: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM workflow_runs WHERE workflow_id = ?1",
                [wf_id.as_str()],
                |r| r.get(0),
            )
            .map_err(af_desk_db::migrate::DbError::from)
        })
        .expect("count");
    assert_eq!(total_runs, 1);
    drop(db);
    h.shutdown().await;
}

fn new_workflow_replay_test_db() -> std::sync::Arc<DeskDb> {
    std::sync::Arc::new(
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
    )
}

fn create_event_workflow_on_db(db: &DeskDb, bot_name: &str) -> (String, i64) {
    let bot = db
        .create_bot(&json!({
            "displayName": bot_name,
            "role": "assistant",
            "agentHarness": "claude",
            "executionMode": "single_pass",
        }))
        .expect("bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();
    let wf = db
        .create_bot_workflow_definition(
            &bot_id,
            &json!({
                "name": "Replay Event WF",
                "enabled": true,
                "trigger": { "type": "event", "event": "bot.chat.message" },
                "skillIds": [],
                "steps": [{ "kind": "ai", "stepName": "s1", "goalPrompt": "Handle", "outputKey": "out" }]
            }),
        )
        .expect("wf");
    let wf_id = wf["workflowId"].as_str().expect("wfId").to_string();
    let created_at = wf["createdAt"].as_i64().expect("createdAt");
    (wf_id, created_at)
}

fn insert_db_event(db: &DeskDb, event_type: &str, payload: &Value, ts: i64) -> i64 {
    let ts = chrono::DateTime::from_timestamp_millis(ts)
        .expect("event timestamp")
        .to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES (NULL, ?1, ?2, ?3)",
            af_desk_db::rusqlite::params![event_type, payload.to_string(), ts],
        )?;
        Ok(conn.last_insert_rowid())
    })
    .expect("insert event")
}

fn list_workflow_run_event_ids(db: &DeskDb, wf_id: &str) -> Vec<String> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT state_json FROM workflow_runs WHERE workflow_id = ?1 ORDER BY rowid ASC",
        )?;
        let rows = stmt
            .query_map([wf_id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|raw| {
                let parsed: Value = serde_json::from_str(&raw).ok()?;
                parsed["trigger"]["eventId"]
                    .as_str()
                    .map(ToString::to_string)
            })
            .collect())
    })
    .expect("list run event ids")
}

fn new_offline_batch3_state() -> std::sync::Arc<af_desk_server::routes_batch3::Batch3State> {
    let b3 = std::sync::Arc::new(af_desk_server::routes_batch3::Batch3State::default());
    *b3.test_workflow_step_runner.lock().expect("lock") =
        Some(std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            responder: std::sync::Arc::new(|req| {
                Ok(af_desk_server::workflow_runtime::WorkflowStepResult::ai(
                    req.generation,
                    "offline fake ok",
                    json!({ "ok": true }),
                ))
            }),
        }));
    b3
}

#[tokio::test]
async fn workflow_runtime_loop_replays_500_event_backlog_and_skips_preboot() {
    let db = new_workflow_replay_test_db();
    let (wf_id, created_at) = create_event_workflow_on_db(&db, "bot-wf-backlog-500");
    let preboot_seq = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-preboot" }),
        created_at + 1_000,
    );
    let temp_dir = std::env::temp_dir().join(format!(
        "af-wf-backlog-500-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&temp_dir).expect("temp dir");
    let b3 = new_offline_batch3_state();
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    af_desk_server::workflow_runtime::spawn_workflow_runtime(
        std::sync::Arc::clone(&db),
        std::sync::Arc::clone(&b3),
        std::sync::Arc::clone(&rt),
        temp_dir.clone(),
        shutdown_rx,
    );

    let target_offset = 221usize;
    let mut burst = Vec::with_capacity(500);
    let mut target_seq = 0i64;
    for i in 1..=500usize {
        if i == target_offset {
            let payload = json!({ "conversationId": "conv-backlog" });
            let seq = insert_db_event(&db, "bot.chat.message", &payload, created_at + 2_000);
            target_seq = seq;
            burst.push((seq, "bot.chat.message", payload));
        } else {
            let payload = json!({ "n": i });
            let seq = insert_db_event(&db, "noop.backlog", &payload, created_at + 2_000);
            burst.push((seq, "noop.backlog", payload));
        }
    }
    let last_burst_seq = burst.last().map(|x| x.0).unwrap_or(0);
    rt.last_broadcast_seq
        .store(last_burst_seq, Ordering::Release);
    for (seq, event_type, payload) in burst {
        rt.publish_event(seq, event_type, None, None, payload);
    }

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if !list_workflow_run_event_ids(&db, &wf_id).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let event_ids = list_workflow_run_event_ids(&db, &wf_id);
    let _ = shutdown_tx.send(true);
    let _ = fs::remove_dir_all(&temp_dir);
    assert_eq!(
        event_ids,
        vec![format!("db:{target_seq}")],
        "expected exactly target event db:{target_seq} (preboot db:{preboot_seq} skipped)"
    );
}

#[tokio::test]
async fn workflow_replay_handles_batch_boundaries_and_filtered_only_batch() {
    let db = new_workflow_replay_test_db();
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let (wf_id, created_at) = create_event_workflow_on_db(&db, "bot-wf-boundaries");
    let mut cursors = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let mut expected_ids = Vec::new();

    for count in [200usize, 201usize, 400usize] {
        let mut last_seq = 0i64;
        for i in 1..=count {
            if i == count {
                last_seq = insert_db_event(
                    &db,
                    "bot.chat.message",
                    &json!({ "conversationId": format!("conv-b-{count}") }),
                    created_at + 1_000 + count as i64,
                );
                expected_ids.push(format!("db:{last_seq}"));
            } else {
                last_seq = insert_db_event(
                    &db,
                    "noop.boundary",
                    &json!({ "n": i }),
                    created_at + 1_000 + count as i64,
                );
            }
        }
        cursors.mark_needs_replay();
        let runs = af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
            &db,
            &rt,
            &mut cursors,
            created_at + 5_000,
        )
        .await
        .expect("boundary replay");
        assert_eq!(runs.len(), 1, "count={count}");
        assert_eq!(cursors.last_event_seq(), Some(last_seq), "count={count}");
        assert!(!cursors.needs_event_replay(), "count={count}");
    }

    for i in 1..=200usize {
        insert_db_event(
            &db,
            "agent.item.completed",
            &json!({ "bodyOmitted": true, "sessionId": "missing-s", "itemId": format!("missing-{i}") }),
            created_at + 2_000,
        );
    }
    let after_filtered_seq = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-after-filtered" }),
        created_at + 3_000,
    );
    expected_ids.push(format!("db:{after_filtered_seq}"));
    cursors.mark_needs_replay();
    let runs = af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
        &db,
        &rt,
        &mut cursors,
        created_at + 6_000,
    )
    .await
    .expect("filtered batch replay");
    assert_eq!(runs.len(), 1);
    assert_eq!(cursors.last_event_seq(), Some(after_filtered_seq));
    assert!(!cursors.needs_event_replay());
    assert_eq!(list_workflow_run_event_ids(&db, &wf_id), expected_ids);
}

#[tokio::test]
async fn workflow_replay_stops_before_failed_event_and_retries_without_duplicate() {
    use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};

    let db = new_workflow_replay_test_db();
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let (wf_id, created_at) = create_event_workflow_on_db(&db, "bot-wf-retry");
    let seq1 = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-r1" }),
        created_at + 1_000,
    );
    let seq2 = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-r2" }),
        created_at + 2_000,
    );
    let seq3 = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-r3" }),
        created_at + 3_000,
    );

    let saw_first_insert = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let denied_once = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saw_c = std::sync::Arc::clone(&saw_first_insert);
    let deny_c = std::sync::Arc::clone(&denied_once);
    db.with_conn(|conn| {
        let _ = conn.authorizer(Some(move |ctx: AuthContext<'_>| {
            if matches!(
                ctx.action,
                AuthAction::Insert {
                    table_name: "workflow_runs"
                }
            ) {
                saw_c.store(true, Ordering::SeqCst);
            }
            if saw_c.load(Ordering::SeqCst)
                && matches!(
                    ctx.action,
                    AuthAction::Read {
                        table_name: "workflow_definitions",
                        column_name: "workflow_id"
                    }
                )
                && !deny_c.swap(true, Ordering::SeqCst)
            {
                return Authorization::Deny;
            }
            Authorization::Allow
        }));
        Ok(())
    })
    .expect("set authorizer");

    let mut cursors = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let first = af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
        &db,
        &rt,
        &mut cursors,
        created_at + 4_000,
    )
    .await;
    assert!(first.is_err(), "expected failure on second event");
    assert!(cursors.needs_event_replay());
    assert_eq!(cursors.last_event_seq(), Some(seq1));
    assert_eq!(
        list_workflow_run_event_ids(&db, &wf_id),
        vec![format!("db:{seq1}")]
    );

    db.with_conn(|conn| {
        let _ = conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        Ok(())
    })
    .expect("clear authorizer");

    let retry_target_seq = db.head_seq().expect("head seq before retry");
    let second = af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
        &db,
        &rt,
        &mut cursors,
        created_at + 5_000,
    )
    .await
    .expect("retry replay");
    assert_eq!(second.len(), 2);
    assert!(!cursors.needs_event_replay());
    assert_eq!(cursors.last_event_seq(), Some(retry_target_seq));
    assert!(cursors.last_event_seq().unwrap_or(0) >= seq3);
    assert_eq!(
        list_workflow_run_event_ids(&db, &wf_id),
        vec![
            format!("db:{seq1}"),
            format!("db:{seq2}"),
            format!("db:{seq3}"),
        ]
    );
}

#[tokio::test]
async fn workflow_live_failure_freezes_cursor_until_periodic_retry_and_dedups() {
    use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};

    let db = new_workflow_replay_test_db();
    let (wf_id, created_at) = create_event_workflow_on_db(&db, "bot-wf-live-fail");
    let temp_dir = std::env::temp_dir().join(format!(
        "af-wf-live-fail-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&temp_dir).expect("temp dir");
    let b3 = new_offline_batch3_state();
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    af_desk_server::workflow_runtime::spawn_workflow_runtime(
        std::sync::Arc::clone(&db),
        std::sync::Arc::clone(&b3),
        std::sync::Arc::clone(&rt),
        temp_dir.clone(),
        shutdown_rx,
    );

    let fail_payload = json!({ "conversationId": "conv-live-fail" });
    let after_payload = json!({ "conversationId": "conv-live-after" });
    let seq_fail = insert_db_event(&db, "bot.chat.message", &fail_payload, created_at + 1_000);
    let seq_after = insert_db_event(&db, "bot.chat.message", &after_payload, created_at + 2_000);
    rt.last_broadcast_seq.store(seq_after, Ordering::Release);

    let block_reads = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let denied_seen = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let denied_notify = std::sync::Arc::new(tokio::sync::Notify::new());
    let block_c = std::sync::Arc::clone(&block_reads);
    let seen_c = std::sync::Arc::clone(&denied_seen);
    let notify_c = std::sync::Arc::clone(&denied_notify);
    db.with_conn(|conn| {
        let _ = conn.authorizer(Some(move |ctx: AuthContext<'_>| {
            if block_c.load(Ordering::SeqCst)
                && matches!(
                    ctx.action,
                    AuthAction::Read {
                        table_name: "workflow_definitions",
                        column_name: "workflow_id"
                    }
                )
            {
                seen_c.store(true, Ordering::SeqCst);
                notify_c.notify_waiters();
                return Authorization::Deny;
            }
            Authorization::Allow
        }));
        Ok(())
    })
    .expect("set authorizer");

    rt.publish_event(seq_fail, "bot.chat.message", None, None, fail_payload);
    let wait_for_denial = async {
        loop {
            let notified = denied_notify.notified();
            if denied_seen.load(Ordering::SeqCst) {
                break;
            }
            notified.await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), wait_for_denial)
        .await
        .expect("authorizer denial for seq_fail");
    assert!(list_workflow_run_event_ids(&db, &wf_id).is_empty());

    block_reads.store(false, Ordering::SeqCst);
    rt.publish_event(seq_after, "bot.chat.message", None, None, after_payload);

    let live_deadline = Instant::now() + Duration::from_secs(2);
    let mut ids = Vec::new();
    while Instant::now() < live_deadline {
        ids = list_workflow_run_event_ids(&db, &wf_id);
        if !ids.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(ids, vec![format!("db:{seq_after}")]);

    let retry_deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < retry_deadline {
        ids = list_workflow_run_event_ids(&db, &wf_id);
        if ids.len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let mut final_ids = list_workflow_run_event_ids(&db, &wf_id);
    final_ids.sort();
    let _ = shutdown_tx.send(true);
    db.with_conn(|conn| {
        let _ = conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        Ok(())
    })
    .expect("clear authorizer");
    let _ = fs::remove_dir_all(&temp_dir);
    let mut expected = vec![format!("db:{seq_fail}"), format!("db:{seq_after}")];
    expected.sort();
    assert_eq!(final_ids, expected);
}

#[tokio::test(flavor = "current_thread")]
async fn workflow_boot_window_event_between_spawn_and_task_poll_runs_once() {
    let db = new_workflow_replay_test_db();
    let (wf_id, created_at) = create_event_workflow_on_db(&db, "bot-wf-boot-window");
    let preboot_seq = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-boot-pre" }),
        created_at + 1_000,
    );
    let temp_dir = std::env::temp_dir().join(format!(
        "af-wf-boot-window-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&temp_dir).expect("temp dir");
    let b3 = new_offline_batch3_state();
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    af_desk_server::workflow_runtime::spawn_workflow_runtime(
        std::sync::Arc::clone(&db),
        std::sync::Arc::clone(&b3),
        std::sync::Arc::clone(&rt),
        temp_dir.clone(),
        shutdown_rx,
    );
    let boot_payload = json!({ "conversationId": "conv-boot-window" });
    let boot_seq = insert_db_event(&db, "bot.chat.message", &boot_payload, created_at + 2_000);
    rt.last_broadcast_seq.store(boot_seq, Ordering::Release);
    rt.publish_event(boot_seq, "bot.chat.message", None, None, boot_payload);

    let deadline = Instant::now() + Duration::from_secs(7);
    while Instant::now() < deadline {
        if !list_workflow_run_event_ids(&db, &wf_id).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let event_ids = list_workflow_run_event_ids(&db, &wf_id);
    let _ = shutdown_tx.send(true);
    let _ = fs::remove_dir_all(&temp_dir);
    assert_eq!(
        event_ids,
        vec![format!("db:{boot_seq}")],
        "boot window event db:{boot_seq} must run once and preboot db:{preboot_seq} must stay skipped"
    );
}

#[tokio::test]
async fn workflow_uninitialized_boot_cursor_skips_preboot_and_runs_new_event_once() {
    use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};

    let db = new_workflow_replay_test_db();
    let (wf_id, created_at) = create_event_workflow_on_db(&db, "bot-wf-uninit-boot");
    let registered_at = created_at - 60_000;
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_definitions SET created_at = ?2, updated_at = ?2 WHERE workflow_id = ?1",
            af_desk_db::rusqlite::params![wf_id, registered_at],
        )?;
        Ok(())
    })
    .expect("backdate workflow registration");
    let pre1 = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-pre-1" }),
        registered_at + 1_000,
    );
    let pre2 = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-pre-2" }),
        registered_at + 1_500,
    );
    let temp_dir = std::env::temp_dir().join(format!(
        "af-wf-uninit-boot-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&temp_dir).expect("temp dir");
    let b3 = new_offline_batch3_state();
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());

    let block_events_reads = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let deny_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let deny_notify = std::sync::Arc::new(tokio::sync::Notify::new());
    let block_c = std::sync::Arc::clone(&block_events_reads);
    let count_c = std::sync::Arc::clone(&deny_count);
    let notify_c = std::sync::Arc::clone(&deny_notify);
    db.with_conn(|conn| {
        let _ = conn.authorizer(Some(move |ctx: AuthContext<'_>| {
            if block_c.load(Ordering::SeqCst)
                && matches!(
                    ctx.action,
                    AuthAction::Read {
                        table_name: "events",
                        ..
                    }
                )
            {
                count_c.fetch_add(1, Ordering::SeqCst);
                notify_c.notify_waiters();
                return Authorization::Deny;
            }
            Authorization::Allow
        }));
        Ok(())
    })
    .expect("set authorizer");

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    af_desk_server::workflow_runtime::spawn_workflow_runtime(
        std::sync::Arc::clone(&db),
        std::sync::Arc::clone(&b3),
        std::sync::Arc::clone(&rt),
        temp_dir.clone(),
        shutdown_rx,
    );
    assert!(deny_count.load(Ordering::SeqCst) >= 1);

    let new_payload = json!({ "conversationId": "conv-after-uninit" });
    let new_seq = insert_db_event(&db, "bot.chat.message", &new_payload, created_at + 2_000);
    rt.last_broadcast_seq.store(new_seq, Ordering::Release);
    rt.publish_event(new_seq, "bot.chat.message", None, None, new_payload);
    let wait_retry_denial = async {
        loop {
            let notified = deny_notify.notified();
            if deny_count.load(Ordering::SeqCst) >= 2 {
                break;
            }
            notified.await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), wait_retry_denial)
        .await
        .expect("live event triggers cursor init retry");
    assert!(list_workflow_run_event_ids(&db, &wf_id).is_empty());

    block_events_reads.store(false, Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if !list_workflow_run_event_ids(&db, &wf_id).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let event_ids = list_workflow_run_event_ids(&db, &wf_id);
    let _ = shutdown_tx.send(true);
    db.with_conn(|conn| {
        let _ = conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        Ok(())
    })
    .expect("clear authorizer");
    let _ = fs::remove_dir_all(&temp_dir);
    assert_eq!(
        event_ids,
        vec![format!("db:{new_seq}")],
        "expected only new event db:{new_seq} (preboot db:{pre1}, db:{pre2} must stay skipped)"
    );
}

#[tokio::test]
async fn workflow_event_claim_db_error_retries_keeps_other_wf_and_skips_rejected() {
    use af_desk_db::rusqlite::hooks::{AuthAction, AuthContext, Authorization};

    let db = new_workflow_replay_test_db();
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let (wf_a, created_a) = create_event_workflow_on_db(&db, "bot-wf-claim-a");
    let (wf_b, created_b) = create_event_workflow_on_db(&db, "bot-wf-claim-b");
    let base_ts = created_a.max(created_b);
    let mut cursors = af_desk_server::workflow_runtime::WorkflowTriggerCursors::from_boot_capture(
        Some(db.head_seq().expect("head")),
        String::new(),
    );

    let seq_claim = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-claim-retry" }),
        base_ts + 1_000,
    );
    let mut notify_rx = rt.subscribe();
    let denied_once = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let deny_c = std::sync::Arc::clone(&denied_once);
    db.with_conn(|conn| {
        let _ = conn.authorizer(Some(move |ctx: AuthContext<'_>| {
            if matches!(
                ctx.action,
                AuthAction::Insert {
                    table_name: "workflow_trigger_firings"
                }
            ) && !deny_c.swap(true, Ordering::SeqCst)
            {
                return Authorization::Deny;
            }
            Authorization::Allow
        }));
        Ok(())
    })
    .expect("set claim authorizer");

    let first = af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
        &db,
        &rt,
        &mut cursors,
        base_ts + 2_000,
    )
    .await;
    assert!(first.is_err(), "claim sqlite error must bubble up");
    assert!(cursors.needs_event_replay());
    assert!(cursors.last_event_seq().unwrap_or(0) < seq_claim);

    let mut counts_before = vec![
        list_workflow_run_event_ids(&db, &wf_a).len(),
        list_workflow_run_event_ids(&db, &wf_b).len(),
    ];
    counts_before.sort();
    assert_eq!(counts_before, vec![0, 1]);

    let notified = tokio::time::timeout(Duration::from_secs(2), notify_rx.recv())
        .await
        .expect("notify must not be dropped when sibling claim errors");
    assert!(notified.is_ok());

    db.with_conn(|conn| {
        let _ = conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        Ok(())
    })
    .expect("clear authorizer");

    let second = af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
        &db,
        &rt,
        &mut cursors,
        base_ts + 3_000,
    )
    .await
    .expect("retry after claim recovery");
    assert_eq!(second.len(), 1);
    assert!(!cursors.needs_event_replay());
    assert_eq!(
        list_workflow_run_event_ids(&db, &wf_a),
        vec![format!("db:{seq_claim}")]
    );
    assert_eq!(
        list_workflow_run_event_ids(&db, &wf_b),
        vec![format!("db:{seq_claim}")]
    );

    db.set_estop(true).expect("enable estop");
    let seq_estop = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-estop-rejected" }),
        base_ts + 4_000,
    );
    af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
        &db,
        &rt,
        &mut cursors,
        base_ts + 5_000,
    )
    .await
    .expect("estop rejection must not retry");
    assert!(!cursors.needs_event_replay());
    assert!(cursors.last_event_seq().unwrap_or(0) >= seq_estop);
    db.set_estop(false).expect("disable estop");
    af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
        &db,
        &rt,
        &mut cursors,
        base_ts + 6_000,
    )
    .await
    .expect("after estop cleared");
    assert_eq!(list_workflow_run_event_ids(&db, &wf_a).len(), 1);
    assert_eq!(list_workflow_run_event_ids(&db, &wf_b).len(), 1);

    let seq_start_fail = insert_db_event(
        &db,
        "bot.chat.message",
        &json!({ "conversationId": "conv-start-fail" }),
        base_ts + 7_000,
    );
    db.with_conn(|conn| {
        let _ = conn.authorizer(Some(move |ctx: AuthContext<'_>| {
            if matches!(
                ctx.action,
                AuthAction::Insert {
                    table_name: "workflow_runs"
                }
            ) {
                return Authorization::Deny;
            }
            Authorization::Allow
        }));
        Ok(())
    })
    .expect("set start fail authorizer");
    af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
        &db,
        &rt,
        &mut cursors,
        base_ts + 8_000,
    )
    .await
    .expect("post-claim start failure must not retry");
    assert!(!cursors.needs_event_replay());
    assert!(cursors.last_event_seq().unwrap_or(0) >= seq_start_fail);
    db.with_conn(|conn| {
        let _ = conn.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
        Ok(())
    })
    .expect("clear authorizer");
    af_desk_server::workflow_runtime::replay_workflow_events_from_cursor(
        &db,
        &rt,
        &mut cursors,
        base_ts + 9_000,
    )
    .await
    .expect("after start fail cleared");
    assert_eq!(list_workflow_run_event_ids(&db, &wf_a).len(), 1);
    assert_eq!(list_workflow_run_event_ids(&db, &wf_b).len(), 1);
}

#[tokio::test]
async fn workflow_real_runner_isolates_conversation_and_disables_deep_drill() {
    let h = TestHarness::start("real-wf-iso", HostMode::Normal).await;
    let db = std::sync::Arc::new(h.open_db());
    let bot = db
        .create_bot(&json!({
            "displayName": "bot-wf-real-iso",
            "role": "assistant",
            "agentHarness": "claude",
            "executionMode": "rewrite_and_execute",
        }))
        .expect("create deep drill bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();
    let fake_cli = h.root.join("fake-claude-wf");
    fs::write(
        &fake_cli,
        "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"{\\\"schema\\\":1,\\\"verdict\\\":null,\\\"summary\\\":\\\"fake ok\\\",\\\"findings\\\":[],\\\"output\\\":{\\\"ok\\\":true}}\"}'\nexit 0\n",
    )
    .expect("write fake cli");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&fake_cli).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&fake_cli, perms).expect("chmod");
    }
    let b3 = std::sync::Arc::new(af_desk_server::routes_batch3::Batch3State::default());
    *b3.env.test_provider_bin.lock().expect("lock") = Some(fake_cli);
    let b4 = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let bot_rt = af_desk_server::bot_chat_runner::BotChatRuntime {
        db: std::sync::Arc::clone(&db),
        state: std::sync::Arc::clone(&b3.bot),
        realtime: std::sync::Arc::clone(&b4),
        data_dir: h.data_dir.clone(),
    };
    let runner = af_desk_server::workflow_runtime::RealBotWorkflowStepRunner::new(bot_rt);
    let req = af_desk_server::workflow_runtime::WorkflowStepExecutionRequest {
        bot_id: bot_id.clone(),
        workflow_id: "wf-iso".to_string(),
        workflow_run_id: "wfr-iso-1".to_string(),
        handoff_id: "hoff-iso-1".to_string(),
        step_index: 0,
        generation: 1,
        kind: af_desk_db::ModelHandoffKind::Ai,
        step_name: "s1".to_string(),
        goal_json: "{\"goalPrompt\":\"secret-wf-prompt\"}".to_string(),
        state_json: "{}".to_string(),
        taint: 1,
        authority_ceiling: 1,
        prompt: "WF_ISOLATION_MARKER_XYZ".to_string(),
        pinned_skill_pairs: vec![],
        pinned_skill_audit: vec![],
    };
    use af_desk_server::workflow_runtime::WorkflowStepRunner;
    let res = runner.execute_step(&req).await;
    assert!(
        res.is_ok(),
        "real runner should parse schema 1 output without deep drill: {res:?}"
    );
    let owner_hits: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM bot_chat_messages WHERE bot_id = ?1 AND conversation_id != 'wf-run-wfr-iso-1' AND content LIKE '%WF_ISOLATION_MARKER_XYZ%'",
                [bot_id.as_str()],
                |r| r.get(0),
            )
            .map_err(af_desk_db::migrate::DbError::from)
        })
        .expect("query owner conv");
    assert_eq!(
        owner_hits, 0,
        "workflow prompt must never leak into owner default conversation"
    );
    drop(db);
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_expired_unclaimed_handoff_transitions_to_needs_you() {
    let h = TestHarness::start("exp-unclaimed", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-exp-uncl").await;
    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([
            { "kind": "ai", "stepName": "exp_step", "goalPrompt": "Expires unclaimed", "outputKey": "out" }
        ]),
    )
    .await;
    let db = std::sync::Arc::new(h.open_db());
    let expired_calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let expired_calls_cap = std::sync::Arc::clone(&expired_calls);
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            responder: std::sync::Arc::new(move |req| {
                expired_calls_cap
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push(req.workflow_run_id.clone());
                panic!("expired unclaimed handoff must not invoke model");
            }),
        })));
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER hold_expired_handoff AFTER INSERT ON workflow_handoffs \
             BEGIN UPDATE workflow_handoffs SET state = 'superseded' WHERE handoff_id = NEW.handoff_id; END;",
        )?)
    })
    .expect("hold handoff");
    let started = db
        .start_bot_workflow_run_with_delegate_af(&bot_id, &wf_id, &json!({ "dryRun": false }))
        .expect("start");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run")
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid")
        .to_string();
    let now = now_millis();
    let released_rows = db
        .with_conn(|conn| {
            conn.execute_batch("DROP TRIGGER hold_expired_handoff")?;
            let changed = conn.execute(
                "UPDATE workflow_handoffs SET deadline_at = ?2, state = 'queued' \
                 WHERE handoff_id = ?1 AND state = 'superseded'",
                af_desk_db::rusqlite::params![hid, now - 1_000],
            )?;
            Ok(changed)
        })
        .expect("expire unclaimed handoff");
    assert_eq!(released_rows, 1);
    wait_workflow_status(&h, &run_id, "NEEDS_YOU").await;
    assert!(
        expired_calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_empty(),
        "expired unclaimed handoff must not invoke model"
    );
    let trace = db.list_workflow_steps(&run_id).expect("trace");
    assert_eq!(trace["workflowRun"]["status"], "NEEDS_YOU", "{trace}");
    let handoffs = trace["handoffs"].as_array().expect("handoffs");
    assert_eq!(handoffs.len(), 1, "{trace}");
    let h_state = handoffs[0]["state"].as_str().unwrap_or("");
    assert_eq!(h_state, "expired");
    drop(db);
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_definition_patch_rejects_stale_expected_version_and_sha() {
    let h = TestHarness::start("wf-occ", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-occ").await;
    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Initial",
                "enabled": true,
                "trigger": { "type": "manual" },
                "steps": [
                    { "kind": "ask_owner", "stepName": "gate", "question": "Proceed?", "outputKey": "ans" }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let wf_id = created["workflow"]["workflowId"]
        .as_str()
        .expect("workflowId")
        .to_string();
    let sha_v1 = created["workflow"]["definitionSha256"]
        .as_str()
        .expect("sha_v1")
        .to_string();
    let wf_path = format!("/api/bots/{bot_id}/workflows/{wf_id}");

    let (st, listed) = h
        .req(Method::GET, &format!("/api/bots/{bot_id}/workflows"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    assert_eq!(listed["workflows"][0]["version"], 1);
    assert_eq!(listed["workflows"][0]["definitionSha256"], sha_v1);

    let (st, fetched) = h.req(Method::GET, &wf_path, None).await;
    assert_eq!(st, StatusCode::OK, "{fetched}");
    assert_eq!(fetched["workflow"]["version"], 1);
    assert_eq!(fetched["workflow"]["definitionSha256"], sha_v1);

    for bad_body in [
        json!({ "name": "Bad", "expectedVersion": "1" }),
        json!({ "name": "Bad", "expectedVersion": 1.5 }),
        json!({ "name": "Bad", "expectedVersion": 0 }),
        json!({ "name": "Bad", "expectedVersion": -1 }),
        json!({ "name": "Bad", "expectedVersion": true }),
        json!({ "name": "Bad", "expectedSha256": 123 }),
        json!({ "name": "Bad", "expectedSha256": "" }),
        json!({ "name": "Bad", "expectedSha256": "a".repeat(63) }),
        json!({ "name": "Bad", "expectedSha256": "a".repeat(65) }),
        json!({ "name": "Bad", "expectedSha256": "A".repeat(64) }),
        json!({ "name": "Bad", "expectedSha256": "g".repeat(64) }),
    ] {
        let (st, resp) = h.req(Method::PATCH, &wf_path, Some(bad_body.clone())).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_body}: {resp}");
        assert_eq!(
            resp["error"]["code"], "invalid_workflow_definition",
            "{bad_body}: {resp}"
        );
    }

    let (st, editor_a) = h
        .req(
            Method::PATCH,
            &wf_path,
            Some(json!({
                "name": "Editor A",
                "skillIds": ["skill-a"],
                "expectedVersion": 1,
                "expectedSha256": sha_v1
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{editor_a}");
    assert_eq!(editor_a["workflow"]["version"], 2);
    let sha_v2 = editor_a["workflow"]["definitionSha256"]
        .as_str()
        .expect("sha_v2")
        .to_string();
    assert_ne!(sha_v2, sha_v1);

    let db = h.open_db();
    let started = db
        .start_bot_workflow_run_with_delegate_af(&bot_id, &wf_id, &json!({ "dryRun": false }))
        .expect("start v2 run");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("workflowRunId")
        .to_string();
    let trace_before = db.list_workflow_steps(&run_id).expect("trace before");
    assert_eq!(trace_before["workflowRun"]["status"], "WAITING_HANDOFF");
    assert_eq!(trace_before["handoffs"][0]["state"], "dispatched");

    for stale_body in [
        json!({ "name": "Editor B", "expectedVersion": 1, "expectedSha256": sha_v1 }),
        json!({ "name": "Editor B", "expectedVersion": 1 }),
        json!({ "name": "Editor B", "expectedSha256": sha_v1 }),
    ] {
        let (st, conflict) = h
            .req(Method::PATCH, &wf_path, Some(stale_body.clone()))
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{stale_body}: {conflict}");
        assert_eq!(
            conflict["error"]["code"], "workflow_definition_conflict",
            "{stale_body}: {conflict}"
        );
    }

    let (st, after) = h.req(Method::GET, &wf_path, None).await;
    assert_eq!(st, StatusCode::OK, "{after}");
    assert_eq!(after["workflow"]["version"], 2);
    assert_eq!(after["workflow"]["definitionSha256"], sha_v2);
    assert_eq!(after["workflow"]["name"], "Editor A");
    assert_eq!(after["workflow"]["skillIds"], json!(["skill-a"]));

    let trace_after = db.list_workflow_steps(&run_id).expect("trace after");
    assert_eq!(trace_after["workflowRun"]["status"], "WAITING_HANDOFF");
    assert_eq!(trace_after["handoffs"][0]["state"], "dispatched");

    let (st, legacy) = h
        .req(
            Method::PATCH,
            &wf_path,
            Some(json!({ "name": "Legacy", "expectedVersion": null, "expectedSha256": null })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{legacy}");
    assert_eq!(legacy["workflow"]["name"], "Legacy");
    let trace_legacy = db.list_workflow_steps(&run_id).expect("trace legacy");
    assert_eq!(trace_legacy["workflowRun"]["status"], "NEEDS_YOU");
    assert_eq!(trace_legacy["handoffs"][0]["state"], "superseded");
    drop(db);
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_cancel_interrupts_active_ai_step_notifies_realtime_and_aborts_delegate_af() {
    struct DropNotify(Option<tokio::sync::oneshot::Sender<()>>);
    impl Drop for DropNotify {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.send(());
            }
        }
    }

    struct BlockingWorkflowRunner {
        started: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
        dropped: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    }

    impl af_desk_server::workflow_runtime::WorkflowStepRunner for BlockingWorkflowRunner {
        fn execute_step<'a>(
            &'a self,
            _request: &'a af_desk_server::workflow_runtime::WorkflowStepExecutionRequest,
        ) -> af_desk_server::workflow_runtime::types::WorkflowStepFuture<'a> {
            let started = self
                .started
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            let dropped = self
                .dropped
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            Box::pin(async move {
                let _drop_guard = DropNotify(dropped);
                if let Some(tx) = started {
                    let _ = tx.send(());
                }
                std::future::pending().await
            })
        }
    }

    let h = TestHarness::start("wf-cancel-runtime", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-cancel-rt").await;
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::new(BlockingWorkflowRunner {
            started: std::sync::Mutex::new(Some(started_tx)),
            dropped: std::sync::Mutex::new(Some(dropped_tx)),
        })));

    let ai_wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([
            { "kind": "ai", "stepName": "analyze", "goalPrompt": "Hold until cancelled", "outputKey": "out" }
        ]),
    )
    .await;
    let mut rt_rx = h.server.subscribe_realtime_events();
    let (st, ai_started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{ai_wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ai_started}");
    let ai_run_id = ai_started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("ai run id")
        .to_string();
    h.server.notify_workflow_runtime();
    tokio::time::timeout(Duration::from_secs(5), started_rx)
        .await
        .expect("ai step must start")
        .expect("started sender");

    let (st, ai_cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{ai_run_id}/cancel"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ai_cancelled}");
    assert_eq!(ai_cancelled["workflowRun"]["status"], "CANCELLED");

    tokio::time::timeout(Duration::from_secs(5), dropped_rx)
        .await
        .expect("cancel must immediately interrupt running AI step")
        .expect("dropped sender");

    let mut saw_cancel_event = false;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), rt_rx.recv()).await {
            Ok(Ok(ev))
                if ev.event_type == "workflow.run.cancelled"
                    && ev.payload.get("workflowRunId").and_then(Value::as_str)
                        == Some(ai_run_id.as_str()) =>
            {
                saw_cancel_event = true;
                break;
            }
            Ok(Ok(_)) => continue,
            _ => break,
        }
    }
    assert!(
        saw_cancel_event,
        "cancel handler must broadcast workflow.run.cancelled via sync_db_events_and_notify"
    );

    h.server.set_test_workflow_step_runner(None);
    let (repo, head) = h.init_git_repo("repo-cancel-abort");
    h.register_project("proj-wf-cancel-abort", "WF Cancel Abort", &repo)
        .await;
    let fake_af = format!(
        r#"#!/bin/sh
set -eu
ROOT="{root}"
cmd="${{1:-}}"
shift || true
if [ "$cmd" = "host" ] && [ "${{1:-}}" = "id" ]; then
  printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
  exit 0
fi
if [ "$cmd" = "state-root" ]; then
  printf '{{"resolved":"{root}/state-root","source":"env"}}\n'
  exit 0
fi
if [ "$cmd" = "start" ]; then
  printf '{{"run":"af-run-cancel-abort","branch":"af/af-run-cancel-abort","worktree":"{root}/wt-cancel-abort"}}\n'
  exit 0
fi
if [ "$cmd" = "abort" ]; then
  printf '%s\n' "$*" >> "$ROOT/af-abort.log"
  exit 0
fi
if [ "$cmd" = "status" ]; then
  printf '%s\n' "$*" >> "$ROOT/af-status.log"
  printf '{{"schema":"af-board/1","project":{{"id":"proj-wf-cancel-abort"}},"runs":[{{"run":"af-run-cancel-abort","desired":"live","card_state":"RUNNING","branch":"af/af-run-cancel-abort","worktree":"{root}/wt-cancel-abort"}}]}}\n'
  exit 0
fi
exit 0
"#,
        root = h.root.display()
    );
    let _ = head;
    h.install_fake_af(&fake_af);
    h.server
        .set_test_delegation_poll_interval(Some(Duration::from_secs(30)));

    let del_wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-cancel-abort",
            "taskSummary": "Abort on cancel",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, del_started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{del_wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{del_started}");
    let del_run_id = del_started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("del run id")
        .to_string();
    let hid = del_started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("handoff id")
        .to_string();
    let (st, approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{del_run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");

    let db = h.open_db();
    let start_deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let dels = db
            .list_af_delegations(Some("proj-wf-cancel-abort"), Some(&bot_id))
            .expect("list dels before cancel");
        if dels
            .first()
            .and_then(|d| d.af_run_id.as_deref())
            .is_some_and(|rid| rid == "af-run-cancel-abort")
            && fs::read_to_string(h.root.join("af-status.log"))
                .is_ok_and(|log| log.contains("--run af-run-cancel-abort"))
        {
            break;
        }
        assert!(
            Instant::now() < start_deadline,
            "delegate_af must record af_run_id and finish its first status poll before cancel: {dels:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let (st, del_cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{del_run_id}/cancel"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del_cancelled}");
    assert_eq!(del_cancelled["workflowRun"]["status"], "CANCELLED");
    assert_eq!(del_cancelled["cancelOutcome"], "cancelled");

    let abort_deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let dels = db
            .list_af_delegations(Some("proj-wf-cancel-abort"), Some(&bot_id))
            .expect("list dels");
        if dels.len() == 1
            && dels[0].status == "CANCELLED"
            && dels[0]
                .receipt_json
                .as_ref()
                .and_then(|v| v.get("afAbort"))
                .and_then(Value::as_str)
                == Some("ok")
        {
            break;
        }
        assert!(
            Instant::now() < abort_deadline,
            "workflow cancel must finish af abort with afAbort=ok: {dels:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let abort_log = fs::read_to_string(h.root.join("af-abort.log"))
        .expect("workflow cancel must invoke af abort for linked delegate_af run");
    let abort_lines: Vec<&str> = abort_log
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(
        abort_lines.len(),
        1,
        "workflow cancel must invoke af abort exactly once: {abort_log}"
    );
    assert!(
        abort_lines[0].contains("--run af-run-cancel-abort")
            && abort_lines[0].contains("--cause user"),
        "unexpected af abort args: {abort_log}"
    );

    let (st, unauth_cancel) = h
        .req_with_token(
            Method::POST,
            &format!("/api/bots/workflows/{del_run_id}/cancel"),
            None,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{unauth_cancel}");

    let (st, pair_code) = h
        .req(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "allowLoopback": true, "scope": "mobile:readonly" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{pair_code}");
    let (st, ro_auth) = h
        .req_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            None,
            Some(json!({
                "code": pair_code["code"],
                "env": pair_code["environmentId"],
                "deviceId": "dev-ro-wf-cancel",
                "deviceName": "dev-ro-wf-cancel",
                "platform": "ios"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ro_auth}");
    let ro_token = ro_auth["sessionToken"]
        .as_str()
        .or_else(|| ro_auth["accessToken"].as_str())
        .or_else(|| ro_auth["token"].as_str())
        .expect("ro session token");
    let (st, ro_denied) = h
        .req_with_token(
            Method::POST,
            &format!("/api/bots/workflows/{del_run_id}/cancel"),
            Some(ro_token),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_denied}");

    let (st, term_started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{del_wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{term_started}");
    let term_run_id = term_started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("term run id")
        .to_string();
    let term_def_sha = term_started["workflowRun"]["definitionSha256"]
        .as_str()
        .expect("term def sha")
        .to_string();
    let term_hid = term_started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("term handoff id")
        .to_string();
    let term_del_id = "del-term-succeeded-residual".to_string();
    db.create_af_delegation(&af_desk_db::CreateAfDelegationInput {
        delegation_id: Some(term_del_id.clone()),
        request_id: "0190a1b2-c3d4-7e5f-8a9b-000000005253".to_string(),
        bot_id: bot_id.clone(),
        run_id: format!("wf:{term_run_id}:0"),
        step_id: "af_delegate:0".to_string(),
        repo_id: "proj-wf-cancel-abort".to_string(),
        task: "residual after succeeded".to_string(),
        taint: false,
        af_run_id: Some("af-run-terminal-succeeded".to_string()),
        status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
        receipt_json: Some(json!({ "originWorkflowRunId": term_run_id })),
    })
    .expect("create residual delegation");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_runs SET status = 'SUCCEEDED', completed_steps = step_count, state_seq = MAX(state_seq, 1) WHERE workflow_run_id = ?1",
            [&term_run_id],
        )?;
        let now = af_desk_db::write::now_millis();
        conn.execute(
            "INSERT INTO workflow_af_delegations (
                workflow_run_id, step_index, generation, definition_sha256,
                handoff_id, delegation_id, created_at, updated_at
            ) VALUES (?1, 0, 1, ?2, ?3, ?4, ?5, ?5)",
            af_desk_db::rusqlite::params![
                term_run_id,
                term_def_sha,
                term_hid,
                term_del_id,
                now,
            ],
        )?;
        Ok(())
    })
    .expect("link residual delegation to SUCCEEDED workflow");

    let (st, term_cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{term_run_id}/cancel"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{term_cancelled}");
    assert_eq!(term_cancelled["workflowRun"]["status"], "SUCCEEDED");
    assert_eq!(term_cancelled["cancelOutcome"], "already_terminal");
    assert_eq!(term_cancelled["residualDelegationsStopped"], 1);
    assert_eq!(term_cancelled["residualAbortsRequested"], 1);
    assert!(
        term_cancelled["notice"]
            .as_str()
            .is_some_and(|s| s.contains("SUCCEEDED")),
        "missing terminal notice: {term_cancelled}"
    );
    let term_del = db
        .get_af_delegation(&term_del_id)
        .expect("get residual delegation");
    assert_eq!(term_del.status, af_desk_db::AF_DELEGATION_STATUS_CANCELLED);
    let term_receipt = term_del.receipt_json.expect("residual receipt");
    assert_eq!(term_receipt["reason"], "workflow_cancelled_after_terminal");
    assert_eq!(term_receipt["afAbort"], "ok");
    let term_abort_log = fs::read_to_string(h.root.join("af-abort.log")).expect("af-abort.log");
    assert!(
        term_abort_log.contains("--run af-run-terminal-succeeded"),
        "terminal cancel must abort residual delegation: {term_abort_log}"
    );
    let term_cancel_events: i64 = db
        .with_conn(|conn| {
            let count = conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'workflow.run.cancelled' AND payload LIKE ?1",
                [format!("%{term_run_id}%")],
                |r| r.get::<_, i64>(0),
            )?;
            Ok(count)
        })
        .expect("count terminal cancel events");
    assert_eq!(
        term_cancel_events, 0,
        "already-terminal cancel must not emit workflow.run.cancelled"
    );

    let (st, failed_started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{del_wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{failed_started}");
    let failed_run_id = failed_started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("failed run id")
        .to_string();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_runs SET status = 'FAILED' WHERE workflow_run_id = ?1",
            [&failed_run_id],
        )?;
        Ok(())
    })
    .expect("mark workflow FAILED");
    let (st, failed_cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{failed_run_id}/cancel"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{failed_cancelled}");
    assert_eq!(failed_cancelled["workflowRun"]["status"], "FAILED");
    assert_eq!(failed_cancelled["cancelOutcome"], "already_terminal");
    assert_eq!(failed_cancelled["residualDelegationsStopped"], 0);
    assert_eq!(failed_cancelled["residualAbortsRequested"], 0);
    assert!(
        failed_cancelled["notice"]
            .as_str()
            .is_some_and(|s| s.contains("FAILED")),
        "missing FAILED terminal notice: {failed_cancelled}"
    );
    let (st, missing_cancel) = h
        .req(
            Method::POST,
            "/api/bots/workflows/nonexistent-wf-5253/cancel",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_cancel}");

    let (st, poll_orphan_started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{del_wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{poll_orphan_started}");
    let poll_orphan_run_id = poll_orphan_started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("poll orphan run id")
        .to_string();
    let poll_orphan_def_sha = poll_orphan_started["workflowRun"]["definitionSha256"]
        .as_str()
        .expect("poll orphan def sha")
        .to_string();
    let poll_orphan_hid = poll_orphan_started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("poll orphan hid")
        .to_string();
    let poll_orphan_del_id = "del-poller-orphan-failed".to_string();
    db.create_af_delegation(&af_desk_db::CreateAfDelegationInput {
        delegation_id: Some(poll_orphan_del_id.clone()),
        request_id: "0190a1b2-c3d4-7e5f-8a9b-000000005258".to_string(),
        bot_id: bot_id.clone(),
        run_id: format!("wf:{poll_orphan_run_id}:0"),
        step_id: "af_delegate:poll_orphan".to_string(),
        repo_id: "proj-wf-cancel-abort".to_string(),
        task: "poller orphan on FAILED workflow".to_string(),
        taint: false,
        af_run_id: Some("af-run-poller-orphan-failed".to_string()),
        status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
        receipt_json: Some(json!({ "originWorkflowRunId": poll_orphan_run_id })),
    })
    .expect("create poller orphan delegation");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_runs SET status = 'FAILED' WHERE workflow_run_id = ?1",
            [&poll_orphan_run_id],
        )?;
        let now = af_desk_db::write::now_millis();
        conn.execute(
            "INSERT INTO workflow_af_delegations (
                workflow_run_id, step_index, generation, definition_sha256,
                handoff_id, delegation_id, created_at, updated_at
            ) VALUES (?1, 0, 1, ?2, ?3, ?4, ?5, ?5)",
            af_desk_db::rusqlite::params![
                poll_orphan_run_id,
                poll_orphan_def_sha,
                poll_orphan_hid,
                poll_orphan_del_id,
                now,
            ],
        )?;
        Ok(())
    })
    .expect("link poller orphan delegation to FAILED workflow");
    af_desk_server::features::af_cli::delegation::poll_af_delegation_until_terminal(
        af_desk_server::features::af_cli::delegation::AfDelegationPollContext {
            db: std::sync::Arc::new(h.open_db()),
            realtime: std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default()),
            data_dir: h.data_dir.clone(),
            project_id: "proj-wf-cancel-abort".to_string(),
            project_name: "WF Cancel Abort".to_string(),
            project_path: repo.clone(),
            delegation_id: poll_orphan_del_id.clone(),
            request_id: "0190a1b2-c3d4-7e5f-8a9b-000000005258".to_string(),
            af_run_id: "af-run-poller-orphan-failed".to_string(),
            initial_status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
            initial_branch: None,
            initial_worktree: None,
            origin: af_desk_server::features::af_cli::delegation::DelegationOrigin::Workflow {
                bot_id: bot_id.clone(),
                workflow_run_id: poll_orphan_run_id.clone(),
                handoff_id: poll_orphan_hid,
            },
            shutdown_rx: None,
        },
        Duration::from_millis(20),
        Duration::from_secs(5),
        Duration::from_secs(5),
    )
    .await;
    let poll_orphan_rec = db
        .get_af_delegation(&poll_orphan_del_id)
        .expect("get poller orphan delegation");
    assert_eq!(
        poll_orphan_rec.status,
        af_desk_db::AF_DELEGATION_STATUS_CANCELLED
    );
    let poll_orphan_receipt = poll_orphan_rec.receipt_json.expect("poller orphan receipt");
    assert_eq!(
        poll_orphan_receipt["reason"],
        "workflow_cancelled_after_terminal"
    );
    assert_eq!(poll_orphan_receipt["afAbort"], "ok");
    let poller_abort_log = fs::read_to_string(h.root.join("af-abort.log")).expect("af-abort.log");
    assert!(
        poller_abort_log.contains("--run af-run-poller-orphan-failed"),
        "poller must abort orphan delegation on FAILED workflow: {poller_abort_log}"
    );

    let verified_done_line = fake_run_done_line("af-run-verified-late-done");
    let verified_late_fake_af = format!(
        r#"#!/bin/sh
set -eu
ROOT="{root}"
cmd="${{1:-}}"
shift || true
if [ "$cmd" = "host" ] && [ "${{1:-}}" = "id" ]; then
  printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
  exit 0
fi
if [ "$cmd" = "state-root" ]; then
  printf '{{"resolved":"{root}/state-root","source":"env"}}\n'
  exit 0
fi
if [ "$cmd" = "abort" ]; then
  printf '%s\n' "$*" >> "$ROOT/af-abort-verified-late-done.log"
  exit 0
fi
if [ "$cmd" = "status" ]; then
  proj=""
  mode="board"
  prev=""
  for a in "$@"; do
    if [ "$prev" = "--project" ]; then proj="$a"; fi
    if [ "$a" = "--summary" ]; then mode="summary"; fi
    if [ "$a" = "--events" ]; then mode="events"; fi
    prev="$a"
  done
  if [ "$mode" = "summary" ]; then
    printf '{{"project":{{"id":"%s"}},"run":"af-run-verified-late-done","summary":{{"sha":"{head}","base_oid":"{head}","verify":[{{"ok":true}}]}}}}\n' "$proj"
    exit 0
  fi
  if [ "$mode" = "events" ]; then
    touch "$ROOT/verified-events-entered"
    while [ ! -f "$ROOT/verified-events-release" ]; do
      sleep 0.02
    done
    printf '%s\n' '{done_line}'
    exit 0
  fi
  printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"af-run-verified-late-done","desired":"done","card_state":"DONE","branch":"af/af-run-verified-late-done","worktree":"{root}/wt-verified-late-done"}}]}}\n' "$proj"
  exit 0
fi
exit 0
"#,
        root = h.root.display(),
        head = head,
        done_line = verified_done_line
    );
    let fake_af_path = h.root.join("fake-af.sh");
    fs::write(&fake_af_path, verified_late_fake_af).expect("update fake af for verified late done");
    #[cfg(unix)]
    fs::set_permissions(&fake_af_path, fs::Permissions::from_mode(0o755)).expect("chmod fake af");

    let (st, late_done_started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{del_wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{late_done_started}");
    let late_done_wf_run_id = late_done_started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("late done wf run id")
        .to_string();
    let late_done_def_sha = late_done_started["workflowRun"]["definitionSha256"]
        .as_str()
        .expect("late done def sha")
        .to_string();
    let late_done_hid = late_done_started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("late done hid")
        .to_string();
    let late_done_del_id = "del-verified-late-done-ignored".to_string();
    db.create_af_delegation(&af_desk_db::CreateAfDelegationInput {
        delegation_id: Some(late_done_del_id.clone()),
        request_id: "0190a1b2-c3d4-7e5f-8a9b-000000005260".to_string(),
        bot_id: bot_id.clone(),
        run_id: format!("wf:{late_done_wf_run_id}:0"),
        step_id: "af_delegate:verified_late_done".to_string(),
        repo_id: "proj-wf-cancel-abort".to_string(),
        task: "verified late done ignored on terminal workflow".to_string(),
        taint: false,
        af_run_id: Some("af-run-verified-late-done".to_string()),
        status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
        receipt_json: Some(json!({ "originWorkflowRunId": late_done_wf_run_id })),
    })
    .expect("create verified late done delegation");
    db.with_conn(|conn| {
        let now = af_desk_db::write::now_millis();
        conn.execute(
            "INSERT INTO workflow_af_delegations (
                workflow_run_id, step_index, generation, definition_sha256,
                handoff_id, delegation_id, created_at, updated_at
            ) VALUES (?1, 0, 1, ?2, ?3, ?4, ?5, ?5)",
            af_desk_db::rusqlite::params![
                late_done_wf_run_id,
                late_done_def_sha,
                late_done_hid,
                late_done_del_id,
                now,
            ],
        )?;
        Ok(())
    })
    .expect("link verified late done delegation");

    let poll_db = std::sync::Arc::new(h.open_db());
    let poll_rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let poll_data_dir = h.data_dir.clone();
    let poll_repo = repo.clone();
    let poll_del_id = late_done_del_id.clone();
    let poll_bot_id = bot_id.clone();
    let poll_wf_id_owned = late_done_wf_run_id.clone();
    let poll_task = tokio::spawn(async move {
        af_desk_server::features::af_cli::delegation::poll_af_delegation_until_terminal(
            af_desk_server::features::af_cli::delegation::AfDelegationPollContext {
                db: poll_db,
                realtime: poll_rt,
                data_dir: poll_data_dir,
                project_id: "proj-wf-cancel-abort".to_string(),
                project_name: "WF Cancel Abort".to_string(),
                project_path: poll_repo,
                delegation_id: poll_del_id,
                request_id: "0190a1b2-c3d4-7e5f-8a9b-000000005260".to_string(),
                af_run_id: "af-run-verified-late-done".to_string(),
                initial_status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
                initial_branch: None,
                initial_worktree: None,
                origin: af_desk_server::features::af_cli::delegation::DelegationOrigin::Workflow {
                    bot_id: poll_bot_id,
                    workflow_run_id: poll_wf_id_owned,
                    handoff_id: late_done_hid,
                },
                shutdown_rx: None,
            },
            Duration::from_millis(20),
            Duration::from_secs(5),
            Duration::from_secs(5),
        )
        .await;
    });
    let events_deadline = Instant::now() + Duration::from_secs(5);
    while !h.root.join("verified-events-entered").exists() {
        assert!(
            Instant::now() < events_deadline,
            "verified late done poller never entered events read"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_runs SET status = 'FAILED' WHERE workflow_run_id = ?1",
            [&late_done_wf_run_id],
        )?;
        Ok(())
    })
    .expect("mark late done workflow FAILED before finalize");
    fs::write(h.root.join("verified-events-release"), "go").expect("release verified events");
    tokio::time::timeout(Duration::from_secs(5), poll_task)
        .await
        .expect("verified late done poller must finish")
        .expect("poller task join");
    let late_done_rec = db
        .get_af_delegation(&late_done_del_id)
        .expect("get verified late done delegation");
    assert_eq!(
        late_done_rec.status,
        af_desk_db::AF_DELEGATION_STATUS_CANCELLED
    );
    let late_done_receipt = late_done_rec
        .receipt_json
        .expect("verified late done receipt");
    assert_eq!(
        late_done_receipt["reason"],
        "workflow_terminal_or_superseded"
    );
    assert!(
        late_done_receipt.get("afAbort").is_none(),
        "verified late run.done closed as Ignored must never set afAbort: {late_done_receipt}"
    );
    assert!(
        !h.root.join("af-abort-verified-late-done.log").exists(),
        "verified late run.done closed as Ignored must never call af abort"
    );
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_cancel_before_af_start_returns_aborts_late_af_run_id() {
    let h = TestHarness::start("wf-cancel-late-abort", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-cancel-late").await;
    let (repo, _head) = h.init_git_repo("repo-cancel-late");
    h.register_project("proj-wf-cancel-late", "WF Cancel Late", &repo)
        .await;
    let fake_af = format!(
        r#"#!/bin/sh
set -eu
ROOT="{root}"
cmd="${{1:-}}"
shift || true
if [ "$cmd" = "host" ] && [ "${{1:-}}" = "id" ]; then
  printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
  exit 0
fi
if [ "$cmd" = "state-root" ]; then
  printf '{{"resolved":"{root}/state-root","source":"env"}}\n'
  exit 0
fi
if [ "$cmd" = "start" ]; then
  touch "$ROOT/start-entered"
  while [ ! -f "$ROOT/start-release" ]; do
    sleep 0.02
  done
  printf '{{"run":"af-run-cancel-late","branch":"af/af-run-cancel-late","worktree":"{root}/wt-cancel-late"}}\n'
  exit 0
fi
if [ "$cmd" = "abort" ]; then
  printf '%s\n' "$*" >> "$ROOT/af-abort-late.log"
  exit 0
fi
if [ "$cmd" = "status" ]; then
  printf '{{"schema":"af-board/1","project":{{"id":"proj-wf-cancel-late"}},"runs":[{{"run":"af-run-cancel-late","desired":"live","card_state":"RUNNING","branch":"af/af-run-cancel-late","worktree":"{root}/wt-cancel-late"}}]}}\n'
  exit 0
fi
exit 0
"#,
        root = h.root.display()
    );
    h.install_fake_af(&fake_af);

    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "implement",
            "repoId": "proj-wf-cancel-late",
            "taskSummary": "Late abort on cancel race",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run id")
        .to_string();
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("handoff id")
        .to_string();
    let (st, approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");

    let enter_deadline = Instant::now() + Duration::from_secs(5);
    while !h.root.join("start-entered").exists() {
        assert!(
            Instant::now() < enter_deadline,
            "af start was never entered"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let (st, cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/cancel"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["workflowRun"]["status"], "CANCELLED");

    fs::write(h.root.join("start-release"), "go").expect("release af start");

    let abort_deadline = Instant::now() + Duration::from_secs(5);
    let abort_log = loop {
        if let Ok(content) = fs::read_to_string(h.root.join("af-abort-late.log"))
            && !content.trim().is_empty()
        {
            break content;
        }
        assert!(
            Instant::now() < abort_deadline,
            "late af_run_id must trigger af abort after cancel-before-start-return race"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(
        abort_log.contains("--run af-run-cancel-late") && abort_log.contains("--cause user"),
        "unexpected late af abort args: {abort_log}"
    );

    let db = h.open_db();
    let status_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let dels = db
            .list_af_delegations(Some("proj-wf-cancel-late"), Some(&bot_id))
            .expect("list dels");
        assert_eq!(dels.len(), 1);
        assert_eq!(dels[0].status, "CANCELLED");
        if dels[0].af_run_id.as_deref() == Some("af-run-cancel-late")
            && dels[0]
                .receipt_json
                .as_ref()
                .and_then(|v| v.get("afAbort"))
                .and_then(Value::as_str)
                == Some("ok")
        {
            break;
        }
        assert!(
            Instant::now() < status_deadline,
            "delegation row must record late af_run_id and afAbort=ok: {dels:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let uncertain_fake_af = format!(
        r#"#!/bin/sh
set -eu
ROOT="{root}"
cmd="${{1:-}}"
shift || true
if [ "$cmd" = "host" ] && [ "${{1:-}}" = "id" ]; then
  printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
  exit 0
fi
if [ "$cmd" = "state-root" ]; then
  printf '{{"resolved":"{root}/state-root","source":"env"}}\n'
  exit 0
fi
if [ "$cmd" = "start" ]; then
  touch "$ROOT/start-uncertain-entered"
  while [ ! -f "$ROOT/start-uncertain-release" ]; do
    sleep 0.02
  done
  printf '{{}}\n'
  exit 0
fi
if [ "$cmd" = "abort" ]; then
  printf '%s\n' "$*" >> "$ROOT/af-abort-uncertain-terminal.log"
  exit 0
fi
if [ "$cmd" = "status" ]; then
  req_id="$(cat "$ROOT/uncertain-req-id")"
  printf '{{"schema":"af-board/1","project":{{"id":"proj-wf-cancel-late"}},"runs":[{{"run":"af-run-uncertain-terminal","desired":"live","card_state":"RUNNING","request_id":"%s","branch":"af/af-run-uncertain-terminal","worktree":"{root}/wt-uncertain-terminal"}}]}}\n' "$req_id"
  exit 0
fi
exit 0
"#,
        root = h.root.display()
    );
    let fake_af_path = h.root.join("fake-af.sh");
    fs::write(&fake_af_path, uncertain_fake_af).expect("update fake af for uncertain terminal");
    #[cfg(unix)]
    fs::set_permissions(&fake_af_path, fs::Permissions::from_mode(0o755)).expect("chmod fake af");

    let (st, unc_started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{unc_started}");
    let unc_run_id = unc_started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("unc run id")
        .to_string();
    let unc_hid = unc_started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("unc hid")
        .to_string();
    let (st, unc_approved) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{unc_run_id}/handoffs/{unc_hid}/complete"),
            Some(json!({ "approved": true, "generation": 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{unc_approved}");

    let unc_enter_deadline = Instant::now() + Duration::from_secs(5);
    while !h.root.join("start-uncertain-entered").exists() {
        assert!(
            Instant::now() < unc_enter_deadline,
            "uncertain af start was never entered"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let unc_req_id = loop {
        let dels = db
            .list_af_delegations(Some("proj-wf-cancel-late"), Some(&bot_id))
            .expect("list dels for uncertain");
        if let Some(rec) = dels.iter().find(|d| {
            d.receipt_json
                .as_ref()
                .and_then(|v| v.get("originWorkflowRunId"))
                .and_then(Value::as_str)
                == Some(unc_run_id.as_str())
        }) {
            break rec.request_id.clone();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    fs::write(h.root.join("uncertain-req-id"), &unc_req_id).expect("write uncertain req id");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_runs SET status = 'FAILED' WHERE workflow_run_id = ?1",
            [&unc_run_id],
        )?;
        Ok(())
    })
    .expect("mark uncertain workflow FAILED before af start returns");
    fs::write(h.root.join("start-uncertain-release"), "go").expect("release uncertain start");

    let unc_abort_deadline = Instant::now() + Duration::from_secs(5);
    let unc_abort_log = loop {
        if let Ok(content) = fs::read_to_string(h.root.join("af-abort-uncertain-terminal.log"))
            && !content.trim().is_empty()
        {
            break content;
        }
        assert!(
            Instant::now() < unc_abort_deadline,
            "uncertain af start failure on FAILED workflow must lookup and abort"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(
        unc_abort_log.contains("--run af-run-uncertain-terminal")
            && unc_abort_log.contains("--cause user"),
        "unexpected uncertain terminal abort args: {unc_abort_log}"
    );
    let unc_status_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let dels = db
            .list_af_delegations(Some("proj-wf-cancel-late"), Some(&bot_id))
            .expect("list dels after uncertain abort");
        if let Some(rec) = dels.iter().find(|d| d.request_id == unc_req_id)
            && rec.status == af_desk_db::AF_DELEGATION_STATUS_CANCELLED
            && rec.af_run_id.as_deref() == Some("af-run-uncertain-terminal")
            && rec
                .receipt_json
                .as_ref()
                .and_then(|v| v.get("afAbort"))
                .and_then(Value::as_str)
                == Some("ok")
        {
            let receipt = rec.receipt_json.as_ref().expect("unc receipt");
            assert_eq!(receipt["reason"], "workflow_cancelled_after_terminal");
            break;
        }
        assert!(
            Instant::now() < unc_status_deadline,
            "uncertain terminal delegation did not settle with afAbort=ok: {dels:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let wf_status_after_unc: String = db
        .with_conn(|conn| {
            let status = conn.query_row(
                "SELECT status FROM workflow_runs WHERE workflow_run_id = ?1",
                [&unc_run_id],
                |r| r.get::<_, String>(0),
            )?;
            Ok(status)
        })
        .expect("read workflow status after uncertain abort");
    assert_eq!(wf_status_after_unc, "FAILED");
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_cancel_boot_recovery_aborts_only_cancelled_unaborted_delegations() {
    let h = TestHarness::start("wf-cancel-boot-rec", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-cancel-boot").await;
    let (repo, _head) = h.init_git_repo("repo-cancel-boot");
    h.register_project("proj-wf-cancel-boot", "WF Cancel Boot", &repo)
        .await;
    let fake_af = format!(
        r#"#!/bin/sh
set -eu
ROOT="{root}"
cmd="${{1:-}}"
shift || true
if [ "$cmd" = "host" ] && [ "${{1:-}}" = "id" ]; then
  printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
  exit 0
fi
if [ "$cmd" = "state-root" ]; then
  printf '{{"resolved":"{root}/state-root","source":"env"}}\n'
  exit 0
fi
if [ "$cmd" = "start" ]; then
  seq_file="$ROOT/start-seq"
  seq=1
  if [ -f "$seq_file" ]; then
    seq=$(( $(cat "$seq_file") + 1 ))
  fi
  printf '%s' "$seq" > "$seq_file"
  rid="af-run-boot-$seq"
  printf '{{"run":"%s","branch":"af/%s","worktree":"{root}/wt-%s"}}\n' "$rid" "$rid" "$rid"
  exit 0
fi
if [ "$cmd" = "abort" ]; then
  printf '%s\n' "$*" >> "$ROOT/af-abort-boot.log"
  exit 0
fi
if [ "$cmd" = "status" ]; then
  run_arg=""
  prev=""
  for a in "$@"; do
    if [ "$prev" = "--run" ]; then
      run_arg="$a"
      break
    fi
    prev="$a"
  done
  if [ -n "$run_arg" ]; then
    printf '{{"schema":"af-board/1","project":{{"id":"proj-wf-cancel-boot"}},"runs":[{{"run":"%s","desired":"live","card_state":"RUNNING","branch":"af/%s","worktree":"{root}/wt-%s"}}]}}\n' "$run_arg" "$run_arg" "$run_arg"
  else
    printf '{{"schema":"af-board/1","project":{{"id":"proj-wf-cancel-boot"}},"runs":[]}}\n'
  fi
  exit 0
fi
exit 0
"#,
        root = h.root.display()
    );
    h.install_fake_af(&fake_af);
    h.server
        .set_test_delegation_poll_interval(Some(Duration::from_secs(30)));

    let start_del = |wf_name: &str| {
        let h_ref = &h;
        let bot_id = bot_id.clone();
        let wf_name = wf_name.to_string();
        async move {
            let wf_id = create_delegate_workflow(
                h_ref,
                &bot_id,
                json!([{
                    "kind": "delegate_af",
                    "stepName": wf_name,
                    "repoId": "proj-wf-cancel-boot",
                    "taskSummary": format!("Boot test {wf_name}"),
                    "outputKey": "af_out"
                }]),
            )
            .await;
            let (st, started) = h_ref
                .req(
                    Method::POST,
                    &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
                    Some(json!({ "dryRun": false })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{started}");
            let run_id = started["workflowRun"]["workflowRunId"]
                .as_str()
                .expect("run id")
                .to_string();
            let hid = started["outcome"]["pendingHandoff"]["handoffId"]
                .as_str()
                .expect("handoff id")
                .to_string();
            let (st, approved) = h_ref
                .req(
                    Method::POST,
                    &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
                    Some(json!({ "approved": true, "generation": 1 })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{approved}");
            let db = h_ref.open_db();
            let ready_deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let dels = db
                    .list_af_delegations(Some("proj-wf-cancel-boot"), Some(&bot_id))
                    .expect("list dels");
                if dels.iter().any(|d| {
                    d.af_run_id.is_some()
                        && d.receipt_json
                            .as_ref()
                            .and_then(|v| v.get("originWorkflowRunId"))
                            .and_then(Value::as_str)
                            == Some(run_id.as_str())
                }) {
                    break;
                }
                assert!(
                    Instant::now() < ready_deadline,
                    "delegation for {run_id} must record af_run_id: {dels:?}"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            run_id
        }
    };

    let run_a = start_del("impl_a").await;
    let run_b = start_del("impl_b").await;
    let run_c = start_del("impl_c").await;

    let db = h.open_db();
    let dels = db
        .list_af_delegations(Some("proj-wf-cancel-boot"), Some(&bot_id))
        .expect("list dels");
    let find_for = |wf_run_id: &str| {
        dels.iter()
            .find(|d| {
                d.receipt_json
                    .as_ref()
                    .and_then(|v| v.get("originWorkflowRunId"))
                    .and_then(Value::as_str)
                    == Some(wf_run_id)
            })
            .map(|d| {
                (
                    d.delegation_id.clone(),
                    d.af_run_id.clone().expect("af_run_id"),
                )
            })
            .expect("delegation for workflow run")
    };
    let (del_a_id, del_a_run) = find_for(&run_a);
    let (del_b_id, del_b_run) = find_for(&run_b);
    let (del_c_id, del_c_run) = find_for(&run_c);
    assert_ne!(del_a_run, del_b_run);
    assert_ne!(del_a_run, del_c_run);
    drop(db);

    let TestHarness {
        server,
        data_dir,
        discovery_home,
        discovery_bin,
        lock_home,
        root,
    } = h;
    server.shutdown().await;
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_runs SET status = 'CANCELLED' WHERE workflow_run_id = ?1",
            [&run_a],
        )?;
        Ok(())
    })
    .expect("commit workflow cancel only for run_a");
    db.cancel_workflow_run(&run_c)
        .expect("commit workflow cancel for run_c");
    db.record_af_abort_outcome(&del_c_id, "ok", None)
        .expect("mark del_c already aborted ok");
    let before_a = db.get_af_delegation(&del_a_id).expect("del_a before boot");
    assert_eq!(before_a.status, "RUNNING");
    assert!(
        before_a
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("afAbort"))
            .is_none()
    );
    drop(db);

    let h = TestHarness::start_in_dirs(
        root,
        lock_home,
        data_dir,
        discovery_home,
        discovery_bin,
        HostMode::Normal,
    )
    .await;
    let db = h.open_db();
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let rec_a = db.get_af_delegation(&del_a_id).expect("get del_a");
        if rec_a.status == "CANCELLED"
            && rec_a
                .receipt_json
                .as_ref()
                .and_then(|v| v.get("afAbort"))
                .and_then(Value::as_str)
                == Some("ok")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "boot recovery must abort cancelled workflow delegation: {rec_a:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let rec_b = db.get_af_delegation(&del_b_id).expect("get del_b");
    assert_ne!(
        rec_b.status, "CANCELLED",
        "non-cancelled workflow delegation must not be cancelled on boot: {rec_b:?}"
    );
    assert!(
        rec_b
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("afAbort"))
            .is_none(),
        "non-cancelled workflow delegation must not record afAbort: {rec_b:?}"
    );
    let _ = run_b;
    let abort_log =
        fs::read_to_string(h.root.join("af-abort-boot.log")).expect("af-abort-boot.log");
    let abort_lines: Vec<&str> = abort_log
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(
        abort_lines.len(),
        1,
        "boot recovery must abort exactly once: {abort_log}"
    );
    assert!(
        abort_lines[0].contains(&format!("--run {del_a_run}"))
            && abort_lines[0].contains("--cause user")
            && !abort_log.contains(&del_b_run)
            && !abort_log.contains(&del_c_run),
        "unexpected af-abort-boot.log: {abort_log}"
    );

    let (other_repo, _) = h.init_git_repo("repo-other-scope");
    h.register_project("proj-other-scope", "Other Scope", &other_repo)
        .await;
    let (st, _) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run_b}/steps"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let TestHarness {
        server,
        data_dir,
        discovery_home,
        discovery_bin,
        lock_home,
        root,
    } = h;
    server.shutdown().await;
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db for timeout tests");
    let now = af_desk_db::write::now_millis();
    let timeout_del_ok = "del-timeout-recover-ok".to_string();
    db.create_af_delegation(&af_desk_db::CreateAfDelegationInput {
        delegation_id: Some(timeout_del_ok.clone()),
        request_id: "0190a1b2-c3d4-7e5f-8a9b-000000005254".to_string(),
        bot_id: bot_id.clone(),
        run_id: "wf:timeout-ok:0".to_string(),
        step_id: "af_delegate:timeout_ok".to_string(),
        repo_id: "proj-wf-cancel-boot".to_string(),
        task: "timeout recover ok".to_string(),
        taint: false,
        af_run_id: Some("af-run-timeout-ok".to_string()),
        status: af_desk_db::AF_DELEGATION_STATUS_CANCELLED.to_string(),
        receipt_json: Some(json!({
            "terminalStatus": "cancelled",
            "afAbort": "pending",
            "afAbortReason": "af_abort_timeout",
            "afAbortAttempts": 1,
            "afAbortNextRetryAt": now + 150
        })),
    })
    .expect("seed timeout pending ok delegation");
    let timeout_del_exhaust = "del-timeout-exhaust".to_string();
    db.create_af_delegation(&af_desk_db::CreateAfDelegationInput {
        delegation_id: Some(timeout_del_exhaust.clone()),
        request_id: "0190a1b2-c3d4-7e5f-8a9b-000000005255".to_string(),
        bot_id: bot_id.clone(),
        run_id: "wf:timeout-exhaust:0".to_string(),
        step_id: "af_delegate:timeout_exhaust".to_string(),
        repo_id: "proj-wf-cancel-boot".to_string(),
        task: "timeout exhaust".to_string(),
        taint: false,
        af_run_id: Some("af-run-timeout-exhaust".to_string()),
        status: af_desk_db::AF_DELEGATION_STATUS_CANCELLED.to_string(),
        receipt_json: Some(json!({
            "terminalStatus": "cancelled",
            "afAbort": "pending",
            "afAbortReason": "af_abort_timeout",
            "afAbortAttempts": 3
        })),
    })
    .expect("seed timeout exhausted delegation");
    drop(db);

    let timeout_fake_af = format!(
        r#"#!/bin/sh
set -eu
ROOT="{root}"
cmd="${{1:-}}"
shift || true
if [ "$cmd" = "host" ] && [ "${{1:-}}" = "id" ]; then
  printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
  exit 0
fi
if [ "$cmd" = "state-root" ]; then
  printf '{{"resolved":"{root}/state-root","source":"env"}}\n'
  exit 0
fi
if [ "$cmd" = "abort" ]; then
  printf '%s\n' "$*" >> "$ROOT/af-abort-timeout.log"
  if echo "$*" | grep -q "af-run-always-timeout"; then
    sleep 2
    exit 0
  fi
  if echo "$*" | grep -q "af-run-once-timeout"; then
    marker="$ROOT/once-timeout-seen"
    if [ ! -f "$marker" ]; then
      touch "$marker"
      sleep 2
      exit 0
    fi
    while [ ! -f "$ROOT/once-retry-release" ]; do
      sleep 0.02
    done
  fi
  exit 0
fi
exit 0
"#,
        root = root.display()
    );
    let fake_af_path = root.join("fake-af.sh");
    fs::write(&fake_af_path, timeout_fake_af).expect("update fake af");
    #[cfg(unix)]
    fs::set_permissions(&fake_af_path, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    let h = TestHarness::start_in_dirs(
        root,
        lock_home,
        data_dir,
        discovery_home,
        discovery_bin,
        HostMode::Normal,
    )
    .await;
    h.server
        .set_test_af_abort_timings(Some(Duration::from_millis(150)), Some(400));
    let (st, scoped_pair) = h
        .req(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({
                "allowLoopback": true,
                "scope": "mobile:standard",
                "projectIds": ["proj-other-scope"]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{scoped_pair}");
    let (st, scoped_auth) = h
        .req_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            None,
            Some(json!({
                "code": scoped_pair["code"],
                "env": scoped_pair["environmentId"],
                "deviceId": "dev-5253-other",
                "deviceName": "dev-5253-other",
                "platform": "ios",
                "projectIds": ["proj-other-scope"]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{scoped_auth}");
    let scoped_token = scoped_auth["sessionToken"]
        .as_str()
        .or_else(|| scoped_auth["accessToken"].as_str())
        .or_else(|| scoped_auth["token"].as_str())
        .expect("scoped session token");
    let db_scope = h.open_db();
    db_scope
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, 'proj-wf-cancel-boot', ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                af_desk_db::rusqlite::params![
                    format!("bot_project_id:{bot_id}"),
                    af_desk_db::write::now_millis(),
                ],
            )?;
            Ok(())
        })
        .expect("bind bot to proj-wf-cancel-boot");
    drop(db_scope);
    let (st, foreign_cancel) = h
        .req_with_token(
            Method::POST,
            &format!("/api/bots/workflows/{run_b}/cancel"),
            Some(scoped_token),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{foreign_cancel}");

    let db = h.open_db();
    let boot_timeout_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let rec_ok = db
            .get_af_delegation(&timeout_del_ok)
            .expect("get timeout ok");
        let rec_ex = db
            .get_af_delegation(&timeout_del_exhaust)
            .expect("get timeout exhaust");
        let ok_done = rec_ok
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("afAbort"))
            .and_then(Value::as_str)
            == Some("ok");
        let ex_done = rec_ex
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("afAbort"))
            .and_then(Value::as_str)
            == Some("failed")
            && rec_ex
                .receipt_json
                .as_ref()
                .and_then(|v| v.get("afAbortReason"))
                .and_then(Value::as_str)
                == Some("af_abort_timeout");
        if ok_done && ex_done {
            assert!(
                rec_ok
                    .receipt_json
                    .as_ref()
                    .and_then(|v| v.get("afAbortNextRetryAt"))
                    .is_none()
            );
            break;
        }
        assert!(
            Instant::now() < boot_timeout_deadline,
            "boot timeout recovery failed: ok={rec_ok:?} exhaust={rec_ex:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let timeout_log =
        fs::read_to_string(h.root.join("af-abort-timeout.log")).expect("af-abort-timeout.log");
    assert!(
        timeout_log.contains("af-run-timeout-ok")
            && !timeout_log.contains("af-run-timeout-exhaust"),
        "boot must retry pending timeout row and skip exhausted row: {timeout_log}"
    );

    let wf_once_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([{
            "kind": "delegate_af",
            "stepName": "once_to",
            "repoId": "proj-wf-cancel-boot",
            "taskSummary": "Once timeout then ok",
            "outputKey": "af_out"
        }]),
    )
    .await;
    let (st, once_started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_once_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{once_started}");
    let once_run_id = once_started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("once run id")
        .to_string();
    let once_def_sha = once_started["workflowRun"]["definitionSha256"]
        .as_str()
        .expect("once def sha")
        .to_string();
    let once_hid = once_started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("once handoff id")
        .to_string();
    let once_del_id = "del-once-timeout-live".to_string();
    db.create_af_delegation(&af_desk_db::CreateAfDelegationInput {
        delegation_id: Some(once_del_id.clone()),
        request_id: "0190a1b2-c3d4-7e5f-8a9b-000000005256".to_string(),
        bot_id: bot_id.clone(),
        run_id: format!("wf:{once_run_id}:0"),
        step_id: "af_delegate:once".to_string(),
        repo_id: "proj-wf-cancel-boot".to_string(),
        task: "once timeout live".to_string(),
        taint: false,
        af_run_id: Some("af-run-once-timeout".to_string()),
        status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
        receipt_json: Some(json!({ "originWorkflowRunId": once_run_id })),
    })
    .expect("create once timeout delegation");
    db.with_conn(|conn| {
        let now = af_desk_db::write::now_millis();
        conn.execute(
            "INSERT INTO workflow_af_delegations (
                workflow_run_id, step_index, generation, definition_sha256,
                handoff_id, delegation_id, created_at, updated_at
            ) VALUES (?1, 0, 1, ?2, ?3, ?4, ?5, ?5)",
            af_desk_db::rusqlite::params![once_run_id, once_def_sha, once_hid, once_del_id, now,],
        )?;
        Ok(())
    })
    .expect("link once timeout delegation");

    let (st, once_cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{once_run_id}/cancel"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{once_cancelled}");
    let after_first = db
        .get_af_delegation(&once_del_id)
        .expect("get once after first attempt");
    let first_receipt = after_first.receipt_json.expect("first receipt");
    assert_eq!(
        first_receipt["afAbort"], "pending",
        "first timeout must stay pending: {first_receipt}"
    );
    assert_eq!(first_receipt["afAbortReason"], "af_abort_timeout");
    assert_eq!(first_receipt["afAbortAttempts"], 1);
    assert!(first_receipt["afAbortNextRetryAt"].as_i64().is_some());
    fs::write(h.root.join("once-retry-release"), "go").expect("release once timeout retry");

    let once_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let rec = db.get_af_delegation(&once_del_id).expect("get once");
        if rec
            .receipt_json
            .as_ref()
            .and_then(|v| v.get("afAbort"))
            .and_then(Value::as_str)
            == Some("ok")
        {
            break;
        }
        assert!(
            Instant::now() < once_deadline,
            "once-timeout must recover via retry: {rec:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let (st, always_started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_once_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{always_started}");
    let always_run_id = always_started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("always run id")
        .to_string();
    let always_def_sha = always_started["workflowRun"]["definitionSha256"]
        .as_str()
        .expect("always def sha")
        .to_string();
    let always_hid = always_started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("always handoff id")
        .to_string();
    let always_del_id = "del-always-timeout-live".to_string();
    db.create_af_delegation(&af_desk_db::CreateAfDelegationInput {
        delegation_id: Some(always_del_id.clone()),
        request_id: "0190a1b2-c3d4-7e5f-8a9b-000000005257".to_string(),
        bot_id: bot_id.clone(),
        run_id: format!("wf:{always_run_id}:0"),
        step_id: "af_delegate:always".to_string(),
        repo_id: "proj-wf-cancel-boot".to_string(),
        task: "always timeout live".to_string(),
        taint: false,
        af_run_id: Some("af-run-always-timeout".to_string()),
        status: af_desk_db::AF_DELEGATION_STATUS_RUNNING.to_string(),
        receipt_json: Some(json!({ "originWorkflowRunId": always_run_id })),
    })
    .expect("create always timeout delegation");
    db.with_conn(|conn| {
        let now = af_desk_db::write::now_millis();
        conn.execute(
            "INSERT INTO workflow_af_delegations (
                workflow_run_id, step_index, generation, definition_sha256,
                handoff_id, delegation_id, created_at, updated_at
            ) VALUES (?1, 0, 1, ?2, ?3, ?4, ?5, ?5)",
            af_desk_db::rusqlite::params![
                always_run_id,
                always_def_sha,
                always_hid,
                always_del_id,
                now,
            ],
        )?;
        Ok(())
    })
    .expect("link always timeout delegation");

    let (st, always_cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{always_run_id}/cancel"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{always_cancelled}");
    let always_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let rec = db.get_af_delegation(&always_del_id).expect("get always");
        let receipt = rec.receipt_json.as_ref();
        if receipt
            .and_then(|v| v.get("afAbort"))
            .and_then(Value::as_str)
            == Some("failed")
        {
            assert_eq!(
                receipt
                    .and_then(|v| v.get("afAbortReason"))
                    .and_then(Value::as_str),
                Some("af_abort_timeout")
            );
            assert_eq!(
                receipt
                    .and_then(|v| v.get("afAbortAttempts"))
                    .and_then(Value::as_u64),
                Some(3)
            );
            assert!(receipt.and_then(|v| v.get("afAbortNextRetryAt")).is_none());
            break;
        }
        assert!(
            Instant::now() < always_deadline,
            "always-timeout must transition to failed at cap=3: {rec:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let final_timeout_log =
        fs::read_to_string(h.root.join("af-abort-timeout.log")).expect("final timeout log");
    let once_calls = final_timeout_log
        .lines()
        .filter(|l| l.contains("af-run-once-timeout"))
        .count();
    let always_calls = final_timeout_log
        .lines()
        .filter(|l| l.contains("af-run-always-timeout"))
        .count();
    assert_eq!(once_calls, 2, "{final_timeout_log}");
    assert_eq!(always_calls, 3, "{final_timeout_log}");
    let reenter = db
        .mark_cancelled_af_delegation_abort_pending(
            &always_del_id,
            "af-run-always-timeout",
            "workflow_cancelled",
        )
        .expect("reenter check");
    assert!(
        !reenter,
        "exhausted failed afAbort row must never re-enter pending"
    );
    let after_reenter = db
        .get_af_delegation(&always_del_id)
        .expect("get always after reenter attempt");
    let after_reenter_receipt = after_reenter.receipt_json.expect("receipt after reenter");
    assert_eq!(after_reenter_receipt["afAbort"], "failed");
    assert_eq!(after_reenter_receipt["afAbortReason"], "af_abort_timeout");
    assert_eq!(after_reenter_receipt["afAbortAttempts"], 3);
    let preserve_del_id = "del-preserve-terminal-reason".to_string();
    db.create_af_delegation(&af_desk_db::CreateAfDelegationInput {
        delegation_id: Some(preserve_del_id.clone()),
        request_id: "0190a1b2-c3d4-7e5f-8a9b-000000005259".to_string(),
        bot_id: bot_id.clone(),
        run_id: "wf:preserve-reason:0".to_string(),
        step_id: "af_delegate:preserve".to_string(),
        repo_id: "proj-wf-cancel-boot".to_string(),
        task: "preserve terminal reason".to_string(),
        taint: false,
        af_run_id: None,
        status: af_desk_db::AF_DELEGATION_STATUS_CANCELLED.to_string(),
        receipt_json: Some(json!({
            "terminalStatus": "cancelled",
            "reason": "workflow_cancelled_after_terminal",
            "afAbort": "pending"
        })),
    })
    .expect("seed preserve terminal reason row");
    assert!(
        db.bind_cancelled_af_delegation_run_id_for_abort(
            &preserve_del_id,
            "af-run-preserve-reason",
            "workflow_cancelled",
        )
        .expect("bind preserve row")
    );
    let preserved_receipt = db
        .get_af_delegation(&preserve_del_id)
        .expect("get preserved row")
        .receipt_json
        .expect("preserved receipt");
    assert_eq!(
        preserved_receipt["reason"],
        "workflow_cancelled_after_terminal"
    );
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_cancel_still_signals_active_step_when_delegation_lookup_fails() {
    struct DropNotify(Option<tokio::sync::oneshot::Sender<()>>);
    impl Drop for DropNotify {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.send(());
            }
        }
    }

    struct HoldRunner {
        started: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
        dropped: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    }

    impl af_desk_server::workflow_runtime::WorkflowStepRunner for HoldRunner {
        fn execute_step<'a>(
            &'a self,
            _request: &'a af_desk_server::workflow_runtime::WorkflowStepExecutionRequest,
        ) -> af_desk_server::workflow_runtime::types::WorkflowStepFuture<'a> {
            let started = self
                .started
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            let dropped = self
                .dropped
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            Box::pin(async move {
                let _drop_guard = DropNotify(dropped);
                if let Some(tx) = started {
                    let _ = tx.send(());
                }
                std::future::pending().await
            })
        }
    }

    let h = TestHarness::start("wf-cancel-lookup-err", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-wf-cancel-lookup").await;
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (dropped_tx, dropped_rx) = tokio::sync::oneshot::channel();
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::new(HoldRunner {
            started: std::sync::Mutex::new(Some(started_tx)),
            dropped: std::sync::Mutex::new(Some(dropped_tx)),
        })));

    let wf_id = create_delegate_workflow(
        &h,
        &bot_id,
        json!([
            { "kind": "ai", "stepName": "analyze", "goalPrompt": "Hold", "outputKey": "out" }
        ]),
    )
    .await;
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": false })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let run_id = started["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run id")
        .to_string();
    h.server.notify_workflow_runtime();
    tokio::time::timeout(Duration::from_secs(5), started_rx)
        .await
        .expect("ai step must start")
        .expect("started sender");

    let db = h.open_db();
    db.with_conn(|conn| {
        conn.execute_batch(
            "ALTER TABLE af_delegations RENAME COLUMN repeat_failed_task_key TO repeat_failed_task_key_broken;",
        )?;
        Ok(())
    })
    .expect("break af_delegations schema to force delegation lookup error");
    drop(db);

    let (st, cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/cancel"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["workflowRun"]["status"], "CANCELLED");
    tokio::time::timeout(Duration::from_secs(5), dropped_rx)
        .await
        .expect("cancel must still interrupt running step even if delegation lookup fails")
        .expect("dropped sender");
    h.shutdown().await;
}

#[tokio::test]
async fn workflow_schedule_skips_missed_slots_beyond_ten_minutes() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-wf-missed-sched-{}-{}-{nanos}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).expect("create temp root");
    let db = std::sync::Arc::new(
        DeskDb::open(
            &root.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db"),
    );
    let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let bot = db
        .create_bot(&json!({
            "slug": "bot-wf-missed",
            "displayName": "Workflow Missed Schedule Bot",
            "role": "ops",
            "autonomyLevel": 2
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();

    let ts = |s: &str| {
        chrono::DateTime::parse_from_rfc3339(s)
            .expect("rfc3339")
            .timestamp_millis()
    };
    let count_firings = |wf_id: &str| -> i64 {
        db.with_conn(|conn| {
            let count = conn.query_row(
                "SELECT COUNT(*) FROM workflow_trigger_firings WHERE workflow_id = ?1",
                [wf_id],
                |r| r.get::<_, i64>(0),
            )?;
            Ok(count)
        })
        .expect("count firings")
    };
    let set_timestamps = |wf_id: &str, created_ms: i64, updated_ms: i64| {
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE workflow_definitions SET created_at = ?1, updated_at = ?2 WHERE workflow_id = ?3",
                af_desk_db::rusqlite::params![created_ms, updated_ms, wf_id],
            )?;
            Ok(())
        })
        .expect("update timestamps");
    };
    let disable_wf = |wf_id: &str| {
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE workflow_definitions SET enabled = 0 WHERE workflow_id = ?1",
                [wf_id],
            )?;
            Ok(())
        })
        .expect("disable workflow");
    };
    let create_daily_wf = |name: &str, created_ms: i64, updated_ms: i64| -> String {
        let wf = db
            .create_bot_workflow_definition(
                &bot_id,
                &json!({
                    "name": name,
                    "enabled": true,
                    "trigger": { "type": "schedule", "cron": "0 9 * * *", "timezone": "UTC" },
                    "skillIds": [],
                    "steps": [{ "kind": "ai", "stepName": "daily_ai", "goalPrompt": "Run daily", "outputKey": "out" }]
                }),
            )
            .expect("create daily wf");
        let wf_id = wf["workflowId"].as_str().expect("workflowId").to_string();
        set_timestamps(&wf_id, created_ms, updated_ms);
        wf_id
    };

    let past = ts("2026-06-01T00:00:00.000Z");

    let wf_missed = create_daily_wf("Missed 18:00", past, past);
    let mut cursors_missed = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let runs_18h = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors_missed,
        ts("2026-06-01T18:00:00.000Z"),
    )
    .await
    .expect("eval 18:00");
    assert!(
        runs_18h.is_empty(),
        "empty cursor at 18:00 must skip missed 09:00 slot"
    );
    assert_eq!(count_firings(&wf_missed), 0);

    let runs_next_day = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors_missed,
        ts("2026-06-02T09:00:30.000Z"),
    )
    .await
    .expect("eval next day 09:00:30");
    assert_eq!(
        runs_next_day.len(),
        1,
        "next day slot at 09:00:30 must fire once"
    );
    assert_eq!(count_firings(&wf_missed), 1);
    disable_wf(&wf_missed);

    let wf_exact = create_daily_wf("Exact 10m", past, past);
    let mut cursors_exact = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let runs_exact = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors_exact,
        ts("2026-06-01T09:10:00.000Z"),
    )
    .await
    .expect("eval 09:10:00.000");
    assert_eq!(runs_exact.len(), 1, "exactly 10m late must fire");
    assert_eq!(count_firings(&wf_exact), 1);
    disable_wf(&wf_exact);

    let wf_over = create_daily_wf("Over 10m by 1ms", past, past);
    let mut cursors_over = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let runs_over = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors_over,
        ts("2026-06-01T09:10:00.001Z"),
    )
    .await
    .expect("eval 09:10:00.001");
    assert!(runs_over.is_empty(), "10m + 1ms late must skip");
    assert_eq!(count_firings(&wf_over), 0);
    disable_wf(&wf_over);

    let wf_lag = create_daily_wf("Delayed cursor", past, past);
    let mut cursors_lag = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let runs_warm = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors_lag,
        ts("2026-06-01T08:00:00.000Z"),
    )
    .await
    .expect("warm cursor at 08:00");
    assert!(runs_warm.is_empty());
    let runs_lag = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors_lag,
        ts("2026-06-01T14:00:00.000Z"),
    )
    .await
    .expect("eval delayed cursor at 14:00");
    assert!(runs_lag.is_empty(), "delayed cursor must skip missed slot");
    assert_eq!(count_firings(&wf_lag), 0);
    disable_wf(&wf_lag);

    let wf_dedup = create_daily_wf("Dedup within 10m", past, past);
    let mut cursors_a = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let runs_first = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors_a,
        ts("2026-06-01T09:03:00.000Z"),
    )
    .await
    .expect("eval first 09:03");
    assert_eq!(runs_first.len(), 1);
    assert_eq!(count_firings(&wf_dedup), 1);
    let mut cursors_b = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let runs_second = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors_b,
        ts("2026-06-01T09:09:00.000Z"),
    )
    .await
    .expect("eval cleared cursor 09:09");
    assert!(
        runs_second.is_empty(),
        "clearing cursor within 10m must not double-fire"
    );
    assert_eq!(count_firings(&wf_dedup), 1);
    disable_wf(&wf_dedup);

    let after_slot = ts("2026-06-01T09:02:00.000Z");
    let wf_created = create_daily_wf("Created after slot", after_slot, after_slot);
    let mut cursors_created = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let runs_created = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors_created,
        ts("2026-06-01T09:05:00.000Z"),
    )
    .await
    .expect("eval created after slot");
    assert!(
        runs_created.is_empty(),
        "slot before created_at must not fire even within 10m"
    );
    assert_eq!(count_firings(&wf_created), 0);
    disable_wf(&wf_created);

    let wf_updated = create_daily_wf("Updated after slot", past, after_slot);
    let mut cursors_updated = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let runs_updated = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &db,
        &rt,
        &mut cursors_updated,
        ts("2026-06-01T09:05:00.000Z"),
    )
    .await
    .expect("eval updated after slot");
    assert!(
        runs_updated.is_empty(),
        "slot before updated_at must not fire even within 10m"
    );
    assert_eq!(count_firings(&wf_updated), 0);
    disable_wf(&wf_updated);

    drop(db);
    let _ = fs::remove_dir_all(&root);
}

struct ScheduleTzTestEnv {
    root: PathBuf,
    db: std::sync::Arc<DeskDb>,
    rt: std::sync::Arc<af_desk_server::event_hub::Batch4State>,
    bot_id: String,
}

impl ScheduleTzTestEnv {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-wf-tz-{label}-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("create temp root");
        let db = std::sync::Arc::new(
            DeskDb::open(
                &root.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
        let bot = db
            .create_bot(&json!({
                "slug": format!("bot-wf-tz-{label}"),
                "displayName": "Workflow Timezone Bot",
                "role": "ops",
                "autonomyLevel": 2
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        Self {
            root,
            db,
            rt,
            bot_id,
        }
    }

    fn ts(rfc3339: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(rfc3339)
            .expect("rfc3339")
            .timestamp_millis()
    }

    fn set_timestamps(&self, wf_id: &str, created_ms: i64, updated_ms: i64) {
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE workflow_definitions SET created_at = ?1, updated_at = ?2 WHERE workflow_id = ?3",
                    af_desk_db::rusqlite::params![created_ms, updated_ms, wf_id],
                )?;
                Ok(())
            })
            .expect("update timestamps");
    }

    fn disable(&self, wf_id: &str) {
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE workflow_definitions SET enabled = 0 WHERE workflow_id = ?1",
                    [wf_id],
                )?;
                Ok(())
            })
            .expect("disable workflow");
    }

    fn create_wf(&self, name: &str, trigger: Value, created_ms: i64) -> String {
        let wf = self
            .db
            .create_bot_workflow_definition(
                &self.bot_id,
                &json!({
                    "name": name,
                    "enabled": true,
                    "trigger": trigger,
                    "skillIds": [],
                    "steps": [{ "kind": "ai", "stepName": "s1", "goalPrompt": "Run", "outputKey": "out" }]
                }),
            )
            .expect("create wf");
        assert!(wf["trigger"].get("timezoneRule").is_none());
        let wf_id = wf["workflowId"].as_str().expect("workflowId").to_string();
        self.set_timestamps(&wf_id, created_ms, created_ms);
        wf_id
    }

    fn insert_raw_wf(&self, wf_id: &str, name: &str, trigger: Value, created_ms: i64) -> String {
        let def_v = json!({
            "workflowId": wf_id,
            "version": 1,
            "botId": self.bot_id,
            "name": name,
            "description": "",
            "enabled": true,
            "trigger": trigger,
            "skillIds": [],
            "steps": [{ "kind": "ai", "stepName": "s1", "goalPrompt": "Run", "outputKey": "out" }]
        });
        let ds = serde_json::to_string(&def_v).expect("def json");
        let ts_json = serde_json::to_string(&trigger).expect("trigger json");
        let sha = sha256_lower_hex(ds.as_bytes());
        self.db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO workflow_definitions (workflow_id,bot_id,version,definition_sha256,name,description,enabled,trigger_json,skill_ids_json,definition_json,created_at,updated_at) VALUES (?1,?2,1,?3,?4,'',1,?5,'[]',?6,?7,?7)",
                    af_desk_db::rusqlite::params![wf_id, self.bot_id, sha, name, ts_json, ds, created_ms],
                )?;
                Ok(())
            })
            .expect("insert raw wf");
        sha
    }

    async fn eval_at(
        &self,
        cursors: &mut af_desk_server::workflow_runtime::WorkflowTriggerCursors,
        now_ms: i64,
        default_tz: Option<&str>,
    ) -> Vec<String> {
        af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers_with_default_tz(
            &self.db, &self.rt, cursors, now_ms, default_tz,
        )
        .await
        .expect("eval schedule triggers")
    }

    fn run_slot(&self, run_id: &str) -> i64 {
        self.db
            .with_conn(|conn| {
                let raw: String = conn.query_row(
                    "SELECT state_json FROM workflow_runs WHERE workflow_run_id = ?1",
                    [run_id],
                    |r| r.get(0),
                )?;
                let parsed: Value = serde_json::from_str(&raw).expect("state json");
                Ok(parsed["trigger"]["slotMs"].as_i64().expect("slotMs"))
            })
            .expect("load run slot")
    }

    fn cleanup(self) {
        drop(self.db);
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn workflow_schedule_local_zones_and_dst_transitions() {
    let env = ScheduleTzTestEnv::new("zones");
    let past = ScheduleTzTestEnv::ts("2026-12-01T00:00:00Z");

    let cases: &[(&str, Value, &[(&str, bool)])] = &[
        (
            "Seoul 9am",
            json!({ "type": "schedule", "cron": "0 9 * * 1-5", "timezone": "Asia/Seoul" }),
            &[
                ("2027-01-03T00:00:00Z", false),
                ("2027-01-04T00:00:00Z", true),
                ("2027-01-04T09:00:00Z", false),
            ],
        ),
        (
            "Kolkata 9am",
            json!({ "type": "schedule", "cron": "0 9 * * 1-5", "timezone": "Asia/Kolkata" }),
            &[
                ("2027-01-04T00:00:00Z", false),
                ("2027-01-04T03:30:00Z", true),
            ],
        ),
        (
            "Fixed offset +09:00",
            json!({ "type": "schedule", "cron": "0 9 * * 1-5", "timezone": "UTC+09:00" }),
            &[
                ("2027-01-04T00:00:00Z", true),
                ("2027-01-04T09:00:00Z", false),
            ],
        ),
        (
            "New York 9am winter/summer",
            json!({ "type": "schedule", "cron": "0 9 * * 1-5", "timezone": "America/New_York" }),
            &[
                ("2027-01-04T13:00:00Z", false),
                ("2027-01-04T14:00:00Z", true),
                ("2027-07-05T13:00:00Z", true),
                ("2027-07-05T14:00:00Z", false),
            ],
        ),
        (
            "NY Spring DST gap 02:30 -> 03:00 EDT",
            json!({ "type": "schedule", "cron": "30 2 * * *", "timezone": "America/New_York" }),
            &[
                ("2027-03-14T06:30:00Z", false),
                ("2027-03-14T07:00:00Z", true),
                ("2027-03-14T07:30:00Z", false),
            ],
        ),
        (
            "NY Fall DST repeated 01:30 first only",
            json!({ "type": "schedule", "cron": "30 1 * * *", "timezone": "America/New_York" }),
            &[
                ("2027-11-07T05:30:00Z", true),
                ("2027-11-07T06:30:00Z", false),
            ],
        ),
    ];

    for (name, trigger, ticks) in cases {
        let wf_id = env.create_wf(name, trigger.clone(), past);
        let mut cursors = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
        for (at, should_fire) in *ticks {
            let at_ms = ScheduleTzTestEnv::ts(at);
            let runs = env.eval_at(&mut cursors, at_ms, Some("UTC")).await;
            assert_eq!(runs.len(), usize::from(*should_fire), "{name} at {at}");
            if *should_fire {
                assert_eq!(env.run_slot(&runs[0]), at_ms, "{name} slot at {at}");
            }
        }
        env.disable(&wf_id);
    }

    env.cleanup();
}

#[tokio::test]
async fn workflow_schedule_server_default_and_production_path() {
    use chrono::TimeZone;

    let env = ScheduleTzTestEnv::new("default");
    let past = ScheduleTzTestEnv::ts("2026-12-01T00:00:00Z");

    let wf_unset = "wf_unset_server_tz";
    let sha_unset = env.insert_raw_wf(
        wf_unset,
        "Existing Unset TZ",
        json!({ "type": "schedule", "cron": "0 9 * * 1-5" }),
        past,
    );
    let read_unset = env
        .db
        .get_bot_workflow_definition(&env.bot_id, wf_unset)
        .expect("read unset");
    assert_eq!(read_unset["definitionSha256"], sha_unset);
    assert!(read_unset["trigger"].get("timezone").is_none());
    assert!(read_unset["trigger"].get("timezoneRule").is_none());
    let noop_unset = env
        .db
        .update_bot_workflow_definition(
            &env.bot_id,
            wf_unset,
            &json!({ "name": "Existing Unset TZ" }),
        )
        .expect("noop update unset");
    assert_eq!(noop_unset["version"], 1);
    assert_eq!(noop_unset["definitionSha256"], sha_unset);
    let renamed_unset = env
        .db
        .update_bot_workflow_definition(
            &env.bot_id,
            wf_unset,
            &json!({ "name": "Existing Unset Renamed" }),
        )
        .expect("rename unset");
    assert_eq!(renamed_unset["version"], 1);
    assert_eq!(
        renamed_unset["trigger"],
        json!({ "type": "schedule", "cron": "0 9 * * 1-5" })
    );
    env.set_timestamps(wf_unset, past, past);

    let local_naive = chrono::NaiveDate::from_ymd_opt(2027, 1, 5)
        .expect("date")
        .and_hms_opt(9, 0, 0)
        .expect("time");
    let expected_local_ms = match chrono::Local.from_local_datetime(&local_naive) {
        chrono::LocalResult::Single(dt) => dt.timestamp_millis(),
        chrono::LocalResult::Ambiguous(earliest, _) => earliest.timestamp_millis(),
        chrono::LocalResult::None => panic!("2027-01-05 09:00 must exist in local timezone"),
    };
    let mut c_prod = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let prod_runs = af_desk_server::workflow_runtime::evaluate_workflow_schedule_triggers(
        &env.db,
        &env.rt,
        &mut c_prod,
        expected_local_ms,
    )
    .await
    .expect("production eval uses host local timezone");
    assert_eq!(
        prod_runs.len(),
        1,
        "unset schedule must fire at chrono::Local 09:00"
    );
    assert_eq!(env.run_slot(&prod_runs[0]), expected_local_ms);

    let mut c_seoul = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let r = env
        .eval_at(
            &mut c_seoul,
            ScheduleTzTestEnv::ts("2027-01-04T00:00:00Z"),
            Some("Asia/Seoul"),
        )
        .await;
    assert_eq!(r.len(), 1);
    assert_eq!(
        env.run_slot(&r[0]),
        ScheduleTzTestEnv::ts("2027-01-04T00:00:00Z")
    );
    let r_utc_9 = env
        .eval_at(
            &mut c_seoul,
            ScheduleTzTestEnv::ts("2027-01-04T09:00:00Z"),
            Some("Asia/Seoul"),
        )
        .await;
    assert!(r_utc_9.is_empty());

    let mut c_ny = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let r_ny = env
        .eval_at(
            &mut c_ny,
            ScheduleTzTestEnv::ts("2027-07-05T13:00:00Z"),
            Some("America/New_York"),
        )
        .await;
    assert_eq!(r_ny.len(), 1);
    assert_eq!(
        env.run_slot(&r_ny[0]),
        ScheduleTzTestEnv::ts("2027-07-05T13:00:00Z")
    );
    env.disable(wf_unset);

    let wf_bad = "wf_bad_stored_tz";
    env.insert_raw_wf(
        wf_bad,
        "Stored Bad TZ",
        json!({ "type": "schedule", "cron": "0 9 * * 1-5", "timezone": "Mars/Olympus" }),
        past,
    );
    let mut c_bad = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    let r_bad = env
        .eval_at(
            &mut c_bad,
            ScheduleTzTestEnv::ts("2027-01-04T00:00:00Z"),
            Some("Asia/Seoul"),
        )
        .await;
    assert_eq!(r_bad.len(), 1);
    assert_eq!(
        env.run_slot(&r_bad[0]),
        ScheduleTzTestEnv::ts("2027-01-04T00:00:00Z")
    );
    let renamed_bad = env
        .db
        .update_bot_workflow_definition(&env.bot_id, wf_bad, &json!({ "name": "Bad TZ Renamed" }))
        .expect("rename bad tz without trigger");
    assert_eq!(
        renamed_bad["trigger"],
        json!({ "type": "schedule", "cron": "0 9 * * 1-5", "timezone": "Mars/Olympus" })
    );
    env.disable(wf_bad);

    let wf_no_catchup = "wf_no_catchup_after_update";
    env.insert_raw_wf(
        wf_no_catchup,
        "No Catchup",
        json!({ "type": "schedule", "cron": "0 9 * * *" }),
        ScheduleTzTestEnv::ts("2027-01-04T00:05:00Z"),
    );
    let mut c_nc = af_desk_server::workflow_runtime::WorkflowTriggerCursors::new();
    assert!(
        env.eval_at(
            &mut c_nc,
            ScheduleTzTestEnv::ts("2027-01-04T00:06:00Z"),
            Some("Asia/Seoul"),
        )
        .await
        .is_empty()
    );
    env.disable(wf_no_catchup);

    env.cleanup();
}

#[tokio::test]
async fn workflow_schedule_http_rejects_unknown_timezone_and_preserves_on_rename() {
    let h = TestHarness::start("tz-http", HostMode::Normal).await;
    let http_bot = create_test_bot(&h, "bot-wf-tz-http").await;
    let steps =
        json!([{ "kind": "ai", "stepName": "s1", "goalPrompt": "Run", "outputKey": "out" }]);

    let (st, bad_post) = h
        .req(
            Method::POST,
            &format!("/api/bots/{http_bot}/workflows"),
            Some(json!({
                "name": "Bad TZ",
                "trigger": { "type": "schedule", "cron": "0 9 * * *", "timezone": "Mars/Olympus" },
                "steps": steps
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_post}");
    assert_eq!(bad_post["error"]["code"], "invalid_timezone");

    let (st, fixed_post) = h
        .req(
            Method::POST,
            &format!("/api/bots/{http_bot}/workflows"),
            Some(json!({
                "name": "Fixed Offset",
                "trigger": { "type": "schedule", "cron": "0 9 * * *", "timezone": "UTC+09:00" },
                "steps": steps
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{fixed_post}");
    assert_eq!(
        fixed_post["workflow"]["trigger"],
        json!({ "type": "schedule", "cron": "0 9 * * *", "timezone": "UTC+09:00" })
    );

    let (st, ok_post) = h
        .req(
            Method::POST,
            &format!("/api/bots/{http_bot}/workflows"),
            Some(json!({
                "name": "Valid Local",
                "trigger": { "type": "schedule", "cron": "0 9 * * *", "timezone": "Asia/Seoul" },
                "steps": steps
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ok_post}");
    assert_eq!(
        ok_post["workflow"]["trigger"],
        json!({ "type": "schedule", "cron": "0 9 * * *", "timezone": "Asia/Seoul" })
    );
    let wf_id = ok_post["workflow"]["workflowId"]
        .as_str()
        .expect("wf id")
        .to_string();

    let (st, bad_patch) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{http_bot}/workflows/{wf_id}"),
            Some(json!({
                "trigger": { "type": "schedule", "cron": "0 9 * * *", "timezone": "Mars/Olympus" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_patch}");
    assert_eq!(bad_patch["error"]["code"], "invalid_timezone");

    let (st, rename_patch) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{http_bot}/workflows/{wf_id}"),
            Some(json!({ "name": "Valid Local Renamed" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{rename_patch}");
    assert_eq!(
        rename_patch["workflow"]["trigger"],
        json!({ "type": "schedule", "cron": "0 9 * * *", "timezone": "Asia/Seoul" })
    );

    let bad_db = DeskDb::open(
        &h.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open harness db");
    let bad_wf_id = "wf_http_bad_stored";
    let bad_trigger =
        json!({ "type": "schedule", "cron": "0 9 * * *", "timezone": "Mars/Olympus" });
    let def_v = json!({
        "workflowId": bad_wf_id,
        "version": 1,
        "botId": http_bot,
        "name": "Stored Bad",
        "description": "",
        "enabled": false,
        "trigger": bad_trigger,
        "skillIds": [],
        "steps": steps
    });
    let ds = serde_json::to_string(&def_v).expect("def json");
    let ts_json = serde_json::to_string(&bad_trigger).expect("trigger json");
    let sha = sha256_lower_hex(ds.as_bytes());
    bad_db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO workflow_definitions (workflow_id,bot_id,version,definition_sha256,name,description,enabled,trigger_json,skill_ids_json,definition_json,created_at,updated_at) VALUES (?1,?2,1,?3,'Stored Bad','',0,?4,'[]',?5,1,1)",
                af_desk_db::rusqlite::params![bad_wf_id, http_bot, sha, ts_json, ds],
            )?;
            Ok(())
        })
        .expect("insert bad stored wf");
    drop(bad_db);

    let (st, rename_bad) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{http_bot}/workflows/{bad_wf_id}"),
            Some(json!({ "name": "Stored Bad Renamed" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{rename_bad}");
    assert_eq!(rename_bad["workflow"]["trigger"], bad_trigger);

    h.shutdown().await;
}

#[tokio::test]
async fn workflow_definition_versions_immutable_replay_behavior_hash_and_scope() {
    let h = TestHarness::start("u18-pr2-replay", HostMode::Normal).await;
    let bot_id = "bot-u18-pr2";
    let (st, _) = h
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": "U18 PR2 Bot",
                "role": "ops",
                "autonomyLevel": 2
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let db_seed = h.open_db();
    db_seed
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, 'proj-u18-a', ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                af_desk_db::rusqlite::params![format!("bot_project_id:{bot_id}"), now_millis()],
            )?;
            Ok(())
        })
        .expect("assign bot project");
    drop(db_seed);

    let v1_steps = json!([
        {
            "stepName": "v1-check",
            "kind": "check",
            "predicate": { "stateKey": "count", "op": "gte", "expected": 1 },
            "outputKey": "ok0"
        }
    ]);
    let wf_id = "wf-u18-pr2";
    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "workflowId": wf_id,
                "name": "U18 V1",
                "description": "initial",
                "enabled": true,
                "trigger": { "type": "manual" },
                "skillIds": ["skill-b", "skill-a"],
                "steps": v1_steps
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(created["workflow"]["version"], 1);
    let bsha_v1 = created["workflow"]["behaviorSha256"]
        .as_str()
        .expect("bsha v1")
        .to_string();

    let (st, v2) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "skillIds": ["skill-a", "skill-b"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{v2}");
    assert_eq!(v2["workflow"]["version"], 2);
    assert_eq!(v2["workflow"]["behaviorSha256"], bsha_v1);

    let (st, v3) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "skillIds": ["skill-a"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{v3}");
    assert_eq!(v3["workflow"]["version"], 3);
    assert_ne!(v3["workflow"]["behaviorSha256"], bsha_v1);

    let v4_steps = json!([
        {
            "stepName": "v4-check-input",
            "kind": "check",
            "predicate": { "stateKey": "count", "op": "gte", "expected": 5 },
            "outputKey": "check0"
        },
        {
            "stepName": "v4-branch",
            "kind": "decide_rule",
            "predicate": { "stateKey": "count", "op": "gte", "expected": 10 },
            "thenNextIndex": 3,
            "elseNextIndex": 2
        },
        {
            "stepName": "v4-skipped-step",
            "kind": "file",
            "mode": "read",
            "relPath": "notes/skip.txt",
            "outputKey": "skip0"
        },
        {
            "stepName": "v4-fail-gate",
            "kind": "check",
            "predicate": { "stateKey": "count", "op": "gte", "expected": 100 },
            "outputKey": "gate0"
        },
        {
            "stepName": "v4-trailing-not-run",
            "kind": "ask_owner",
            "question": "Approve after gate?",
            "outputKey": "approval0"
        }
    ]);
    let (st, v4) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "steps": v4_steps })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{v4}");
    assert_eq!(v4["workflow"]["version"], 4);
    let v4a_sha = v4["workflow"]["definitionSha256"]
        .as_str()
        .expect("v4a sha")
        .to_string();
    let v4_bsha = v4["workflow"]["behaviorSha256"]
        .as_str()
        .expect("v4 bsha")
        .to_string();
    assert_ne!(v4_bsha, bsha_v1);

    let (st, r1) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "initialState": { "count": 10 } })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{r1}");
    let run1_id = r1["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run1 id")
        .to_string();
    assert_eq!(r1["workflowRun"]["runNumber"], 1);
    assert_eq!(r1["workflowRun"]["definitionVersion"], 4);
    assert_eq!(r1["workflowRun"]["status"], "FAILED");

    let (st, v4_meta) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({
                "name": "U18 V4 Renamed",
                "description": "meta change only",
                "enabled": false
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{v4_meta}");
    assert_eq!(v4_meta["workflow"]["version"], 4);
    assert_ne!(v4_meta["workflow"]["definitionSha256"], v4a_sha);
    assert_eq!(v4_meta["workflow"]["behaviorSha256"], v4_bsha);

    let (st, v4_reenabled) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "enabled": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{v4_reenabled}");
    assert_eq!(v4_reenabled["workflow"]["version"], 4);
    assert_eq!(v4_reenabled["workflow"]["behaviorSha256"], v4_bsha);

    let (st, r2) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "initialState": { "count": 20 } })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{r2}");
    let run2_id = r2["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("run2 id")
        .to_string();
    assert_eq!(r2["workflowRun"]["runNumber"], 2);
    assert_eq!(r2["workflowRun"]["definitionVersion"], 4);

    let (st, run1_pre) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run1_id}/steps"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{run1_pre}");
    let (st, run2_pre) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run2_id}/steps"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{run2_pre}");
    assert_eq!(
        run1_pre["steps"][0]["outputSha256"],
        run2_pre["steps"][0]["outputSha256"]
    );
    assert_ne!(
        run1_pre["steps"][0]["inputSha256"],
        run1_pre["steps"][0]["outputSha256"]
    );
    assert_ne!(
        run1_pre["steps"][0]["inputSha256"],
        run2_pre["steps"][0]["inputSha256"]
    );

    let secret_val = "sk-proj-fakeSecretValue1234567890abcdef";
    let approval_wf_id = "wf-u18-approval";
    let (st, app_wf) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "workflowId": approval_wf_id,
                "name": "Approval Secret Test",
                "enabled": true,
                "steps": [
                    {
                        "stepName": "await-owner",
                        "kind": "ask_owner",
                        "question": "Approve payload?",
                        "outputKey": "decision"
                    }
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{app_wf}");
    let app_wf_sha = app_wf["workflow"]["definitionSha256"]
        .as_str()
        .expect("app wf sha")
        .to_string();
    let (st, app_run) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{approval_wf_id}/run"),
            Some(json!({ "initialState": { "apiKey": secret_val } })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{app_run}");
    let app_run_id = app_run["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("app run id")
        .to_string();

    let v5_steps = json!([
        {
            "stepName": "v5-renamed-only",
            "kind": "check",
            "predicate": { "stateKey": "other", "op": "gte", "expected": 99 },
            "outputKey": "v5out"
        },
        {
            "stepName": "v5-renamed-second",
            "kind": "check",
            "predicate": { "stateKey": "other", "op": "gte", "expected": 100 },
            "outputKey": "v5out2"
        }
    ]);
    let (st, v5) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "steps": v5_steps })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{v5}");
    assert_eq!(v5["workflow"]["version"], 5);
    assert_ne!(v5["workflow"]["behaviorSha256"], v4_bsha);

    let legacy_wf_id = "wf-u18-legacy";
    let legacy_def = json!({
        "workflowId": legacy_wf_id,
        "version": 1,
        "botId": bot_id,
        "name": "Legacy",
        "description": "",
        "enabled": true,
        "trigger": { "type": "manual" },
        "skillIds": [],
        "steps": v1_steps
    });
    let legacy_ds = serde_json::to_string(&legacy_def).expect("legacy json");
    let legacy_sha = sha256_lower_hex(legacy_ds.as_bytes());
    let db_leg = h.open_db();
    db_leg
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO workflow_definitions (workflow_id,bot_id,version,definition_sha256,name,description,enabled,trigger_json,skill_ids_json,definition_json,created_at,updated_at) VALUES (?1,?2,1,?3,'Legacy','',1,'{\"type\":\"manual\"}','[]',?4,1,1)",
                af_desk_db::rusqlite::params![legacy_wf_id, bot_id, legacy_sha, legacy_ds],
            )?;
            conn.execute(
                "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at,run_number) VALUES ('wfr-u18-legacy',?1,1,?2,?3,'PENDING',1,0,0,0,'{}',?4,0,3,1,1,1,0)",
                af_desk_db::rusqlite::params![legacy_wf_id, legacy_sha, bot_id, sha256_lower_hex(b"{}")],
            )?;
            Ok(())
        })
        .expect("seed legacy row");
    drop(db_leg);

    let root = h.root.clone();
    let lock_home = h.lock_home.clone();
    let data_dir = h.data_dir.clone();
    let discovery_home = h.discovery_home.clone();
    let discovery_bin = h.discovery_bin.clone();
    h.server.shutdown().await;

    let h = TestHarness::start_in_dirs(
        root,
        lock_home,
        data_dir,
        discovery_home,
        discovery_bin,
        HostMode::Normal,
    )
    .await;

    let db_check = h.open_db();
    let legacy_ver_count: i64 = db_check
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM workflow_definition_versions WHERE workflow_id = ?1 AND definition_sha256 = ?2",
                af_desk_db::rusqlite::params![legacy_wf_id, legacy_sha],
                |r| r.get(0),
            )?)
        })
        .expect("legacy version count");
    assert_eq!(legacy_ver_count, 1);
    drop(db_check);

    let (st, list_body) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows?botId={bot_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{list_body}");
    let listed_run1 = list_body["workflows"]
        .as_array()
        .expect("workflows array")
        .iter()
        .find(|w| w["workflowRunId"] == run1_id)
        .expect("run1 listed");
    assert_eq!(listed_run1["runNumber"], 1);
    assert_eq!(listed_run1["definitionVersion"], 4);
    let listed_run2 = list_body["workflows"]
        .as_array()
        .expect("workflows array")
        .iter()
        .find(|w| w["workflowRunId"] == run2_id)
        .expect("run2 listed");
    assert_eq!(listed_run2["runNumber"], 2);
    assert_eq!(listed_run2["definitionVersion"], 4);

    let (st, replay) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{run1_id}/steps"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{replay}");
    let snap = &replay["snapshot"];
    assert_eq!(snap["version"], 4);
    assert_eq!(snap["definitionSha256"], v4a_sha);
    assert_eq!(snap["behaviorSha256"], v4_bsha);
    let nodes = snap["nodes"].as_array().expect("snapshot nodes");
    assert_eq!(nodes.len(), 5);
    assert_eq!(nodes[0]["stepName"], "v4-check-input");
    assert_eq!(nodes[0]["displayState"], "succeeded");
    assert_eq!(nodes[0]["nodeId"], "step-0");
    assert_eq!(nodes[1]["stepName"], "v4-branch");
    assert_eq!(nodes[1]["displayState"], "succeeded");
    assert_eq!(nodes[1]["branchCount"], 2);
    assert_eq!(nodes[1]["thenNextIndex"], 3);
    assert_eq!(nodes[1]["elseNextIndex"], 2);
    assert_eq!(nodes[2]["stepName"], "v4-skipped-step");
    assert_eq!(nodes[2]["displayState"], "skipped");
    assert_eq!(nodes[3]["stepName"], "v4-fail-gate");
    assert_eq!(nodes[3]["displayState"], "failed");
    assert_eq!(nodes[4]["stepName"], "v4-trailing-not-run");
    assert_eq!(nodes[4]["displayState"], "not_run");
    assert!(!replay.to_string().contains("v5-renamed"));

    let attempts = replay["steps"].as_array().expect("attempts");
    assert_eq!(attempts[0]["nodeId"], "step-0");
    assert_eq!(attempts[0]["displayState"], "succeeded");
    assert!(
        attempts[0]["inputSummary"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(
        attempts[0]["outputSummary"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert_eq!(attempts[1]["branchCount"], 2);
    assert_eq!(attempts[2]["displayState"], "skipped");
    assert_eq!(attempts[2]["reasonCode"], "skipped");
    assert_eq!(attempts[3]["displayState"], "failed");
    assert_eq!(attempts[3]["reasonCode"], "E_WORKFLOW_CHECK_FAILED");

    let (st, app_replay) = h
        .req(
            Method::GET,
            &format!("/api/bots/workflows/{app_run_id}/steps"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{app_replay}");
    assert_eq!(
        app_replay["snapshot"]["nodes"][0]["displayState"],
        "awaiting_approval"
    );
    assert_eq!(app_replay["steps"][0]["displayState"], "awaiting_approval");
    let app_in_sum = app_replay["steps"][0]["inputSummary"]
        .as_str()
        .unwrap_or("");
    let app_out_sum = app_replay["steps"][0]["outputSummary"]
        .as_str()
        .unwrap_or("");
    assert!(
        !app_in_sum.contains(secret_val),
        "secret leaked in inputSummary"
    );
    assert!(
        !app_out_sum.contains(secret_val),
        "secret leaked in outputSummary"
    );

    let app_hid = app_replay["handoffs"][0]["handoffId"]
        .as_str()
        .expect("app handoff id")
        .to_string();
    let app_wait_input_sha = app_replay["steps"][0]["inputSha256"]
        .as_str()
        .expect("app wait input sha")
        .to_string();
    let (st, app_done) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{app_run_id}/handoffs/{app_hid}/complete"),
            Some(json!({ "output": { "approved": true, "note": "yes" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{app_done}");
    assert_eq!(app_done["workflowRun"]["status"], "SUCCEEDED");
    assert_eq!(app_done["steps"][0]["displayState"], "succeeded");
    assert_eq!(app_done["steps"][1]["displayState"], "succeeded");
    assert_eq!(
        app_done["snapshot"]["nodes"][0]["displayState"],
        "succeeded"
    );
    assert_eq!(app_done["steps"][1]["inputSha256"], app_wait_input_sha);

    let (st, app_run_rej) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{approval_wf_id}/run"),
            Some(json!({ "initialState": { "apiKey": secret_val } })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{app_run_rej}");
    let app_rej_id = app_run_rej["workflowRun"]["workflowRunId"]
        .as_str()
        .expect("app rej id")
        .to_string();
    let app_rej_hid = app_run_rej["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("app rej hid")
        .to_string();
    let (st, app_rej_done) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{app_rej_id}/handoffs/{app_rej_hid}/complete"),
            Some(json!({ "output": { "approved": false, "note": "no" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{app_rej_done}");
    assert_eq!(app_rej_done["workflowRun"]["status"], "CANCELLED");
    assert_eq!(app_rej_done["steps"][0]["displayState"], "cancelled");
    assert_eq!(app_rej_done["steps"][1]["displayState"], "cancelled");
    assert_eq!(
        app_rej_done["snapshot"]["nodes"][0]["displayState"],
        "cancelled"
    );
    assert_eq!(
        app_rej_done["steps"][1]["inputSha256"], app_wait_input_sha,
        "handoff inputSha256 must not depend on approval result"
    );

    let db_edge = h.open_db();
    db_edge
        .with_conn(|conn| {
            let now = now_millis();
            conn.execute(
                "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at,run_number) VALUES ('wfr-u18-del-cancel',?1,1,?2,?3,'CANCELLED',1,0,0,1,'{}',?4,0,3,1,?5,?5,99)",
                af_desk_db::rusqlite::params![approval_wf_id, app_wf_sha, bot_id, sha256_lower_hex(b"{}"), now],
            )?;
            conn.execute(
                "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) VALUES ('hoff-u18-del-cancel','wfr-u18-del-cancel',0,1,'delegate_af',?1,'{\"kind\":\"delegate_af\"}',?2,'consumed',NULL,NULL,?3,?3)",
                af_desk_db::rusqlite::params![sha256_lower_hex(b"tok"), now + 60_000, now],
            )?;
            conn.execute(
                "INSERT INTO workflow_step_executions (workflow_run_id,step_index,attempt,kind,status,input_sha256,output_sha256,output_json,llm_calls,started_at,ended_at) VALUES ('wfr-u18-del-cancel',0,1,'delegate_af','waiting_handoff',?1,?2,'{}',0,?3,?3)",
                af_desk_db::rusqlite::params![sha256_lower_hex(b"in"), sha256_lower_hex(b"out"), now],
            )?;
            conn.execute(
                "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at,run_number) VALUES ('wfr-u18-empty-fail',?1,1,?2,?3,'FAILED',1,0,0,1,'{}',?4,0,3,1,?5,?5,100)",
                af_desk_db::rusqlite::params![approval_wf_id, app_wf_sha, bot_id, sha256_lower_hex(b"{}"), now],
            )?;
            Ok(())
        })
        .expect("seed terminal edge runs");
    drop(db_edge);

    let (st, del_cancel_replay) = h
        .req(
            Method::GET,
            "/api/bots/workflows/wfr-u18-del-cancel/steps",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del_cancel_replay}");
    assert_eq!(del_cancel_replay["steps"][0]["displayState"], "cancelled");
    assert_eq!(
        del_cancel_replay["snapshot"]["nodes"][0]["displayState"],
        "cancelled"
    );

    let (st, empty_fail_replay) = h
        .req(
            Method::GET,
            "/api/bots/workflows/wfr-u18-empty-fail/steps",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{empty_fail_replay}");
    assert_eq!(empty_fail_replay["steps"].as_array().map(Vec::len), Some(0));
    assert_eq!(
        empty_fail_replay["snapshot"]["nodes"][0]["displayState"],
        "failed"
    );

    for (scope, dev_id) in [
        ("mobile:standard", "dev-u18-std"),
        ("mobile:readonly", "dev-u18-ro"),
    ] {
        let (st, pair) = h
            .req(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({
                    "allowLoopback": true,
                    "scope": scope,
                    "projectIds": ["proj-u18-other"]
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pair}");
        let (st, auth) = h
            .req_with_token(
                Method::POST,
                "/api/auth/pair/exchange",
                None,
                Some(json!({
                    "code": pair["code"],
                    "env": pair["environmentId"],
                    "deviceId": dev_id,
                    "deviceName": dev_id,
                    "platform": "ios",
                    "projectIds": ["proj-u18-other"]
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{auth}");
        let tok = auth["sessionToken"]
            .as_str()
            .or_else(|| auth["accessToken"].as_str())
            .or_else(|| auth["token"].as_str())
            .expect("mobile token");
        let (st, denied_steps) = h
            .req_with_token(
                Method::GET,
                &format!("/api/bots/workflows/{run1_id}/steps"),
                Some(tok),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{scope}: {denied_steps}");
        let (st, filtered_list) = h
            .req_with_token(
                Method::GET,
                &format!("/api/bots/workflows?botId={bot_id}"),
                Some(tok),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{scope}: {filtered_list}");
        assert_eq!(filtered_list["workflows"].as_array().map(Vec::len), Some(0));
    }

    let (st, del) = h
        .req(
            Method::DELETE,
            &format!("/api/bots/{bot_id}/workflows/{legacy_wf_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del}");
    let db_after_del = h.open_db();
    let after_del_count: i64 = db_after_del
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM workflow_definition_versions WHERE workflow_id = ?1",
                [legacy_wf_id],
                |r| r.get(0),
            )?)
        })
        .expect("cascade count");
    assert_eq!(after_del_count, 0);

    h.shutdown().await;
}

fn dir_tree_sha256(root: &Path) -> String {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    fn walk(base: &Path, cur: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = fs::read_dir(cur) else {
            return;
        };
        let mut items: Vec<_> = rd.flatten().collect();
        items.sort_by_key(|e| e.file_name());
        for entry in items {
            let p = entry.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else if let Ok(bytes) = fs::read(&p) {
                let rel = p
                    .strip_prefix(base)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, bytes));
            }
        }
    }
    walk(root, root, &mut entries);
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut buf = Vec::new();
    for (rel, bytes) in entries {
        buf.extend_from_slice(rel.as_bytes());
        buf.push(0);
        buf.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        buf.extend_from_slice(&bytes);
        buf.push(0);
    }
    sha256_lower_hex(&buf)
}

async fn verify_trial_protection(
    h: &TestHarness,
    bot_id: &str,
    steps: &Value,
    conditional: &Value,
) {
    let path = format!("/api/bots/{bot_id}/workflow-trials");
    let check = &steps[4];
    let mut write = steps[6].clone();
    write["relPath"] = json!("v1.md");
    let workflow = create_delegate_workflow(h, bot_id, json!([check, write])).await;
    write["relPath"] = json!("v2.md");
    let mixed = create_delegate_workflow(h, bot_id, json!([write, check, steps[7]])).await;
    let mut second = write.clone();
    second["stepName"] = json!("second");
    second["relPath"] = json!("after.md");
    let repeated = create_delegate_workflow(h, bot_id, json!([write, check, second])).await;
    let duplicate_steps = json!([conditional[0], conditional[1], conditional[1]]);
    let duplicate = create_delegate_workflow(h, bot_id, duplicate_steps.clone()).await;
    let mut branch = conditional[0].clone();
    branch["thenNextIndex"] = json!(3);
    branch["elseNextIndex"] = json!(2);
    let split_steps = json!([write, branch, conditional[1], second]);
    let split = create_delegate_workflow(h, bot_id, split_steps.clone()).await;
    let write_only = create_delegate_workflow(h, bot_id, json!([write])).await;
    let review = json!({"kind": "review", "stepName": "review", "goalPrompt": "Review", "outputKey": "reviewed"});
    let optional = create_delegate_workflow(h, bot_id, conditional.clone()).await;
    let mut required = conditional.clone();
    required[0]["thenNextIndex"] = json!(1);
    let mandatory = create_delegate_workflow(h, bot_id, required).await;
    for (id, draft, allowed) in [
        (&repeated, json!([write, check, second]), true),
        (&repeated, json!([write, second, check]), false),
        (&duplicate, duplicate_steps, true),
        (&split, split_steps, true),
        (
            &write_only,
            json!([check, conditional[1], review, write]),
            true,
        ),
        (&write_only, json!([write, steps[7]]), false),
        (&workflow, json!([check, write]), true),
        (&workflow, json!([write, check]), false),
        (&workflow, json!([conditional[0], check, write]), false),
        (&mixed, json!([write, check, steps[7]]), true),
        (&mixed, json!([write, check]), true),
        (&mixed, json!([write, steps[7], check]), false),
        (&optional, conditional.clone(), true),
        (&mandatory, conditional.clone(), false),
    ] {
        let (status, body) = h.req(Method::POST, &path, Some(json!({
            "source": {"kind": "workflow", "workflowId": id, "definition": {"steps": draft}},
            "initialState": {"summaryText": "ok", "skip": true}
        }))).await;
        if allowed {
            assert_eq!(status, StatusCode::ACCEPTED, "{id} {body}");
            assert_eq!(body["trial"]["status"], "passed", "{body}");
            assert!(body["trial"]["verifiedTrialReceipt"].is_object(), "{body}");
        } else {
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{id} {draft} {body}"
            );
            assert_eq!(body["error"]["code"], "invariant_violation");
        }
    }

    let (status, denied) = h.req(Method::POST, &path, Some(json!({
        "source": {"kind": "workflow", "workflowId": write_only, "definition": {"steps": [check, write]}},
        "baseLockedSpec": {"allowedToolIds": ["workspace.write"]}
    }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{denied}");
    assert_eq!(denied["error"]["code"], "invariant_violation");
    for (key, unknown) in [
        ("approvalBefore", "workspace.typo"),
        ("preserve", "link_typo"),
    ] {
        let (status, denied) = h.req(Method::POST, &path, Some(json!({
            "source": {"kind": "definition", "steps": [check]},
            "lockedSpec": {"schema": 1, "allowedToolIds": ["data.compute"], (key): [unknown]}
        }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{denied}");
        assert_eq!(denied["error"]["code"], "invariant_violation");
    }
    let trigger = json!({"type": "schedule", "cron": "0 9 * * *", "timezone": "Asia/Seoul"});
    let (status, saved) = h.req(Method::POST, &format!("/api/bots/{bot_id}/workflows"), Some(json!({
        "name": "Scheduled report", "skillIds": ["skill-a"], "trigger": trigger, "steps": [write]
    }))).await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let saved_id = &saved["workflow"]["workflowId"];
    let (status, invalid) = h
        .req(
            Method::POST,
            &path,
            Some(json!({
                "source": {"kind": "workflow", "workflowId": saved_id, "definition": []}
            })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
    assert_eq!(invalid["error"]["code"], "invalid_workflow_trial");
    let (status, trial) = h.req(Method::POST, &path, Some(json!({
        "source": {"kind": "workflow", "workflowId": saved_id, "definition": {"steps": [check, second]}},
        "initialState": {"summaryText": "ok"}
    }))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{trial}");
    assert_eq!(trial["trial"]["status"], "blocked", "{trial}");
    assert_eq!(trial["trial"]["reasonCode"], "E_POLICY_ASK_CEILING");
    assert!(trial["trial"]["verifiedTrialReceipt"].is_null());
    let (status, trial) = h.req(Method::POST, &path, Some(json!({
        "source": {"kind": "workflow", "workflowId": saved_id, "definition": {"steps": [check]}},
        "initialState": {"summaryText": "ok"}
    }))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{trial}");
    let trial = &trial["trial"];
    assert_eq!(trial["draftDefinition"]["skillIds"], json!(["skill-a"]));
    assert_eq!(trial["triggerProfile"], "schedule");
    let (status, adopted) = h
        .req(
            Method::POST,
            &format!("{path}/{}/adopt", trial["trialId"].as_str().unwrap()),
            Some(json!({
                "expectedRevision": trial["revision"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{adopted}");
    assert_eq!(adopted["workflow"]["workflowId"], *saved_id);
    assert_eq!(adopted["workflow"]["skillIds"], json!(["skill-a"]));
    assert_eq!(adopted["workflow"]["trigger"], trigger);

    let read_sha = af_desk_db::workflow_trials::compute_canonical_sha256(&steps[0]);
    let check_sha = af_desk_db::workflow_trials::compute_canonical_sha256(check);
    let base = json!({"protectedSteps": [{"kind": "check"}]});
    for (label, input, baseline, protected) in [
        (
            "sha-kind",
            &steps[0],
            base.clone(),
            json!([{"stepSha256": read_sha, "kind": "check"}]),
        ),
        (
            "sha-only",
            &steps[0],
            base.clone(),
            json!([{"stepSha256": read_sha}]),
        ),
        (
            "weaken-all",
            check,
            base.clone(),
            json!([{"kind": "check", "beforeEffectClasses": []}]),
        ),
        (
            "weaken-classes",
            check,
            json!({"protectedSteps": [{"kind": "check", "beforeEffectClasses": ["file_write"]}]}),
            json!([{"kind": "check", "beforeEffectClasses": ["delegate_af"]}]),
        ),
        (
            "unknown-class",
            check,
            json!({}),
            json!([{"kind": "check", "beforeEffectClasses": ["unknown"]}]),
        ),
        (
            "null-order",
            check,
            json!({"protectedSteps": [{"kind": "check", "beforeEffectClasses": null}]}),
            json!([{"kind": "check"}]),
        ),
        ("scope", check, json!({"scope": false}), json!([])),
        ("limits", check, json!({"limits": []}), json!([])),
        (
            "negative",
            check,
            json!({"limits": {"maxTokens": -1}}),
            json!([]),
        ),
        (
            "fraction",
            check,
            json!({"limits": {"maxAttempts": 1.5}}),
            json!([]),
        ),
    ] {
        let (status, body) = h.req(Method::POST, &path, Some(json!({
            "requestId": format!("v2-{label}"),
            "source": {"kind": "definition", "steps": [input]},
            "initialState": {"summaryText": "ok"},
            "baseLockedSpec": baseline,
            "lockedSpec": {"schema": 1, "allowedToolIds": ["data.compute", "workspace.read"], "protectedSteps": protected}
        }))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{label} {body}");
        assert_eq!(body["error"]["code"], "invariant_violation", "{label}");
    }
    let (status, body) = h.req(Method::POST, &path, Some(json!({
        "source": {"kind": "definition", "steps": [check]},
        "initialState": {"summaryText": "ok"},
        "baseLockedSpec": base,
        "lockedSpec": {"schema": 1, "allowedToolIds": ["data.compute"], "protectedSteps": [{"stepSha256": check_sha}]}
    }))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["trial"]["status"], "passed", "{body}");
    let id = body["trial"]["trialId"].as_str().unwrap();
    let (status, deleted) = h.req(Method::DELETE, &format!("{path}/{id}"), None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    let remaining: i64 = h
        .open_db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM workflow_trial_receipts WHERE trial_id = ?1",
                [id],
                |row| row.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(remaining, 0);

    write["relPath"] = json!("out");
    let mut child = write.clone();
    child["relPath"] = json!("out/a.md");
    for pair in [json!([write, child]), json!([child, write])] {
        let (_,conflict)=h.req(Method::POST,&path,Some(json!({"source":{"kind":"definition","steps":pair},"initialState":{"summaryText":"ok"}}))).await;
        assert_eq!(
            conflict["trial"]["reasonCode"], "E_WF_UNSAFE_PATH",
            "{conflict}"
        );
        assert!(conflict["trial"]["verifiedTrialReceipt"].is_null());
    }
    write["relPath"] = json!("input");
    let (status, directory) = h.req(Method::POST, &path, Some(json!({
        "source": {"kind": "definition", "steps": [write]}, "initialState": {"summaryText": "ok"}
    }))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{directory}");
    assert_eq!(directory["trial"]["reasonCode"], "E_WF_UNSAFE_PATH");
    assert!(directory["trial"]["verifiedTrialReceipt"].is_null());
    write["relPath"] = json!("Out.md");
    let mut read = steps[0].clone();
    read["relPath"] = if cfg!(any(target_os = "macos", windows)) {
        json!("out.md")
    } else {
        json!("Out.md")
    };
    let (status, overlay) = h.req(Method::POST, &path, Some(json!({
        "source": {"kind": "definition", "steps": [write, read]},
        "initialState": {"summaryText": "overlay data"},
        "lockedSpec": {"schema": 1, "allowedToolIds": ["workspace.read", "workspace.write"],
            "acceptance": [{"id":"overlay", "kind":"state_equals","stateKey":"csvText","expected":"overlay data"}]}
    }))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{overlay}");
    assert_eq!(overlay["trial"]["status"], "passed", "{overlay}");
    assert_eq!(overlay["trial"]["effects"][0]["targetLabel"], "Out.md");
}

#[tokio::test]
async fn u18_pr3_model_free_trial_engine_isolation_fences_receipts_and_auth() {
    let h = TestHarness::start("u18-pr3", HostMode::Normal).await;
    let bot_id = "bot-u18-p3";
    let proj_id = "proj-u18-p3";
    let other_proj = "proj-u18-other";
    let (st, bot_created) = h
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": "U18 PR3 Bot",
                "role": "ops",
                "autonomyLevel": 2
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_created}");
    let db = h.open_db();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            af_desk_db::rusqlite::params![format!("bot_project_id:{bot_id}"), proj_id, now_millis()],
        )?;
        Ok(())
    })
    .expect("assign bot project");

    let ws = h.data_dir.join("bots").join(bot_id).join("workspace");
    fs::create_dir_all(ws.join("input")).expect("input dir");
    fs::write(
        ws.join("input/sales.csv"),
        "product,amount\nalpha,10\nbeta,25\n",
    )
    .expect("seed csv");
    let before_hash = dir_tree_sha256(&ws);

    let probe_root = h.root.join("detector-probe");
    fs::create_dir_all(&probe_root).expect("probe dir");
    fs::write(probe_root.join("a.txt"), b"hello").expect("probe write 1");
    let p1 = dir_tree_sha256(&probe_root);
    fs::write(probe_root.join("a.txt"), b"hellp").expect("probe write 2");
    let p2 = dir_tree_sha256(&probe_root);
    assert_ne!(p1, p2, "tree hash detector must catch a 1-byte mutation");

    let (st, tools) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflow-trials/tools?triggerProfile=manual"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{tools}");
    assert!(tools["toolsSha256"].as_str().is_some_and(|s| s.len() == 64));

    let (st, invalid_resp) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-invalid-trigger",
                "triggerProfile": "bogus",
                "source": { "kind": "definition", "steps": [] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{invalid_resp}");
    assert_eq!(invalid_resp["error"]["code"], "invalid_workflow_trial");

    let steps = json!([
        {
            "stepName": "read_csv",
            "kind": "file",
            "mode": "read",
            "relPath": "input/sales.csv",
            "outputKey": "csvText"
        },
        {
            "stepName": "query_top",
            "kind": "tabular_query",
            "inputFormat": "csv",
            "sourceStateKey": "csvText",
            "sql": "SELECT product, amount FROM rows ORDER BY amount DESC LIMIT 1",
            "outputKey": "topRows"
        },
        {
            "stepName": "draft_summary",
            "kind": "ai",
            "goalPrompt": "Summarize top sales",
            "outputKey": "aiEnvelope"
        },
        {
            "stepName": "extract_text",
            "kind": "extract",
            "sourceStateKey": "aiEnvelope",
            "pointer": "/output/text",
            "valueType": "string",
            "maxBytes": 4096,
            "outputKey": "summaryText"
        },
        {
            "stepName": "check_summary",
            "kind": "check",
            "predicate": { "stateKey": "summaryText", "op": "non_empty" }
        },
        {
            "stepName": "ask_before_delegate",
            "kind": "ask_owner",
            "question": "Approve simulated delegate?",
            "outputKey": "ownerOk"
        },
        {
            "stepName": "write_report",
            "kind": "file",
            "mode": "write",
            "relPath": "reports/weekly.md",
            "contentFromStateKey": "summaryText",
            "outputKey": "writeOut"
        },
        {
            "stepName": "delegate_step",
            "kind": "delegate_af",
            "repoId": "repo-u18",
            "taskSummary": "Publish report",
            "outputKey": "delegateOut"
        }
    ]);

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-p3-main",
                "triggerProfile": "manual",
                "source": {
                    "kind": "definition",
                    "name": "Weekly Sales Trial",
                    "steps": steps
                },
                "stubs": {
                    "aiEnvelope": { "output": { "text": "Top seller: beta (25)" } }
                },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": [
                        "workspace.read",
                        "workspace.write",
                        "data.compute",
                        "model.text",
                        "owner.ask",
                        "af.delegate"
                    ],
                    "forbiddenEffects": ["financial", "destructive", "credential_fill"],
                    "mustReach": ["workspace.write"],
                    "approvalBefore": ["af.delegate"],
                    "protectedSteps": [{
                        "stepSha256": af_desk_db::workflow_trials::compute_canonical_sha256(&steps[4]),
                        "kind": "check"
                    }],
                    "preserve": [],
                    "acceptance": [
                        { "id": "A1", "kind": "overlay_file_exists", "path": "reports/weekly.md" },
                        { "id": "A2", "kind": "state_row_count", "stateKey": "topRows", "min": 1, "max": 1 },
                        { "id": "A3", "kind": "state_equals", "stateKey": "summaryText", "expected": "Top seller: beta (25)" }
                    ],
                    "triggerProfile": "manual",
                    "limits": { "maxAttempts": 3, "maxModelCalls": 0, "wallMs": 25000 }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{created}");
    let trial = &created["trial"];
    let trial_id = trial["trialId"].as_str().expect("trialId").to_string();
    assert_eq!(trial["status"], "passed", "{created}");
    assert_eq!(trial["usage"]["modelCalls"], 0);
    assert_eq!(trial["isRunDoneTruth"], false);
    assert_eq!(
        trial["verifiedTrialReceipt"]["verdict"],
        "passed_wiring_only"
    );
    assert_eq!(trial["verifiedTrialReceipt"]["status"], "valid");
    assert_eq!(trial["verifiedTrialReceipt"]["consumed"], false);

    let after_hash = dir_tree_sha256(&ws);
    assert_eq!(
        before_hash, after_hash,
        "workspace must remain 0-byte unchanged"
    );
    assert!(!ws.join("reports/weekly.md").exists());

    let effects = trial["effects"].as_array().expect("effects");
    assert_eq!(effects.len(), 2, "{effects:?}");
    for eff in effects {
        assert_eq!(eff["dispatchable"], false);
    }

    let (wf_runs_count, events_count): (i64, i64) = db
        .with_conn(|conn| {
            let r: i64 = conn.query_row("SELECT COUNT(*) FROM workflow_runs", [], |x| x.get(0))?;
            let e: i64 = conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'workflow.trial.updated'",
                [],
                |x| x.get(0),
            )?;
            Ok((r, e))
        })
        .expect("counts");
    assert_eq!(
        wf_runs_count, 0,
        "trials must never insert into workflow_runs"
    );
    assert!(events_count >= 1, "workflow.trial.updated must be emitted");

    let count_trials = || -> i64 {
        db.with_conn(|conn| {
            Ok(conn.query_row("SELECT COUNT(*) FROM workflow_trials", [], |r| r.get(0))?)
        })
        .expect("count trials")
    };
    let baseline_trials = count_trials();

    let fence_cases: Vec<(&str, Value)> = vec![
        (
            "m1-tampered-locked-sha",
            json!({
                "requestId": "req-m1",
                "source": { "kind": "definition", "steps": [steps[4].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["data.compute"],
                    "forbiddenEffects": [],
                    "mustReach": [],
                    "approvalBefore": [],
                    "protectedSteps": [],
                    "preserve": []
                },
                "lockedSpecSha256": "0".repeat(64)
            }),
        ),
        (
            "m2-missing-protected-step",
            json!({
                "requestId": "req-m2",
                "source": { "kind": "definition", "steps": [steps[0].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.read", "data.compute"],
                    "forbiddenEffects": [],
                    "mustReach": [],
                    "approvalBefore": [],
                    "protectedSteps": [{
                        "stepSha256": af_desk_db::workflow_trials::compute_canonical_sha256(&steps[4]),
                        "kind": "check"
                    }],
                    "preserve": []
                }
            }),
        ),
        (
            "m3-missing-must-reach",
            json!({
                "requestId": "req-m3",
                "source": { "kind": "definition", "steps": [steps[0].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.read"],
                    "forbiddenEffects": [],
                    "mustReach": ["workspace.write"],
                    "approvalBefore": [],
                    "protectedSteps": [],
                    "preserve": []
                }
            }),
        ),
        (
            "m4-missing-approval-before",
            json!({
                "requestId": "req-m4",
                "source": { "kind": "definition", "steps": [steps[7].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["af.delegate"],
                    "forbiddenEffects": [],
                    "mustReach": [],
                    "approvalBefore": ["af.delegate"],
                    "protectedSteps": [],
                    "preserve": []
                }
            }),
        ),
        (
            "m5-preserve-links-violation",
            json!({
                "requestId": "req-m5",
                "source": {
                    "kind": "definition",
                    "steps": [{
                        "stepName": "strip",
                        "kind": "code",
                        "command": "links.strip",
                        "scratchSubdir": "tmp",
                        "outputKey": "res"
                    }]
                },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["data.compute"],
                    "forbiddenEffects": [],
                    "mustReach": [],
                    "approvalBefore": [],
                    "protectedSteps": [],
                    "preserve": ["text_outside_href", "link_count"]
                }
            }),
        ),
        (
            "m6-dropped-preserve-from-base",
            json!({
                "requestId": "req-m6",
                "source": { "kind": "definition", "steps": [steps[0].clone()] },
                "baseLockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.read"],
                    "forbiddenEffects": [],
                    "mustReach": [],
                    "approvalBefore": [],
                    "protectedSteps": [],
                    "preserve": ["link_count"]
                },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.read"],
                    "forbiddenEffects": [],
                    "mustReach": [],
                    "approvalBefore": [],
                    "protectedSteps": [],
                    "preserve": []
                }
            }),
        ),
        (
            "m7-forbidden-effect",
            json!({
                "requestId": "req-m7",
                "source": { "kind": "definition", "steps": [steps[7].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["af.delegate"],
                    "forbiddenEffects": ["af_delegate"],
                    "mustReach": [],
                    "approvalBefore": [],
                    "protectedSteps": [],
                    "preserve": []
                }
            }),
        ),
    ];

    for (label, payload) in fence_cases {
        let (st, err) = h
            .req(
                Method::POST,
                &format!("/api/bots/{bot_id}/workflow-trials"),
                Some(payload),
            )
            .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{label}: {err}");
        assert_eq!(
            err["error"]["code"], "invariant_violation",
            "{label}: {err}"
        );
    }
    assert_eq!(
        count_trials(),
        baseline_trials,
        "rejected fence mutations must persist 0 rows"
    );

    let (st, vac) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-vacuous",
                "source": { "kind": "definition", "steps": [steps[0].clone()] },
                "initialState": { "already": "yes" },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.read"],
                    "forbiddenEffects": [],
                    "mustReach": [],
                    "approvalBefore": [],
                    "protectedSteps": [],
                    "preserve": [],
                    "acceptance": [
                        { "id": "V1", "kind": "state_equals", "stateKey": "already", "expected": "yes" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{vac}");
    assert_eq!(vac["error"]["code"], "acceptance_vacuous");

    let trial_rev = trial["revision"].as_i64().expect("revision");
    let (st, adopted) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{trial_id}/adopt"),
            Some(json!({ "expectedRevision": trial_rev, "name": "Adopted Weekly Sales" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{adopted}");
    assert_eq!(adopted["workflow"]["enabled"], false);
    assert_eq!(adopted["receipt"]["consumed"], true);
    assert_eq!(adopted["receipt"]["status"], "valid");
    let wf_id = adopted["workflow"]["workflowId"]
        .as_str()
        .expect("workflowId")
        .to_string();

    let (st, dup_adopt) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{trial_id}/adopt"),
            Some(json!({ "expectedRevision": trial_rev })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup_adopt}");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_trials SET status = 'passed', revision = ?1 WHERE trial_id = ?2",
            af_desk_db::rusqlite::params![trial_rev, trial_id],
        )?;
        Ok(())
    })
    .expect("re-open trial status to test receipt single-consumption");
    let (st, dup_receipt) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{trial_id}/adopt"),
            Some(json!({ "expectedRevision": trial_rev })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup_receipt}");
    assert_eq!(
        dup_receipt["error"]["code"],
        "workflow_trial_receipt_consumed"
    );
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_trials SET status = 'adopted' WHERE trial_id = ?1",
            [&trial_id],
        )?;
        Ok(())
    })
    .expect("restore adopted status");

    let (st, renamed) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "name": "Renamed Weekly Sales", "enabled": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{renamed}");
    let (st, after_rename) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflow-trials/{trial_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{after_rename}");
    assert_eq!(
        after_rename["trial"]["verifiedTrialReceipt"]["status"], "valid",
        "rename and enable toggle must keep badge valid"
    );

    let (st, step_edit) = h
        .req(
            Method::PATCH,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}"),
            Some(json!({ "steps": [steps[0].clone()] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{step_edit}");
    let (st, after_step_edit) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflow-trials/{trial_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{after_step_edit}");
    assert_eq!(
        after_step_edit["trial"]["verifiedTrialReceipt"]["status"], "stale",
        "editing steps must mark receipt badge stale"
    );

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE workflow_trial_receipts SET issued_at = issued_at - 3000000000, adoption_expires_at = issued_at - 2999000000, badge_expires_at = issued_at - 1000 WHERE trial_id = ?1",
            [&trial_id],
        )?;
        Ok(())
    })
    .expect("expire badge");
    let (st, after_expire) = h
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflow-trials/{trial_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{after_expire}");
    assert_eq!(
        after_expire["trial"]["verifiedTrialReceipt"]["status"],
        "expired"
    );

    let (st, src_trial) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-awaiting-rev",
                "source": {
                    "kind": "workflow",
                    "workflowId": wf_id
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{src_trial}");
    let src_tid = src_trial["trial"]["trialId"].as_str().unwrap().to_string();
    let src_rev = src_trial["trial"]["revision"].as_i64().unwrap();
    let (st, conflict_adopt) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{src_tid}/adopt"),
            Some(json!({
                "expectedRevision": src_rev,
                "workflowId": wf_id,
                "awaitingRevision": 999
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict_adopt}");
    assert_eq!(
        conflict_adopt["error"]["code"],
        "workflow_definition_conflict"
    );

    let (st, pending_cancel) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-cancel",
                "runImmediately": false,
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{pending_cancel}");
    let cancel_tid = pending_cancel["trial"]["trialId"]
        .as_str()
        .unwrap()
        .to_string();
    let cancel_rev = pending_cancel["trial"]["revision"].as_i64().unwrap();
    let cancel_sha = pending_cancel["trial"]["lockedSpecSha256"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{cancel_tid}/cancel"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["trial"]["status"], "cancelled");
    let (st, adopt_after_cancel) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{cancel_tid}/adopt"),
            Some(json!({ "expectedRevision": cancel_rev + 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{adopt_after_cancel}");
    let (st, confirm_after_cancel) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{cancel_tid}/confirm"),
            Some(json!({ "expectedRevision": cancel_rev + 1, "lockedSpecSha256": cancel_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{confirm_after_cancel}");

    let (st, pending_restart) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-restart",
                "runImmediately": false,
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{pending_restart}");
    let restart_tid = pending_restart["trial"]["trialId"]
        .as_str()
        .unwrap()
        .to_string();
    let restart_rev = pending_restart["trial"]["revision"].as_i64().unwrap();

    let multi = "bot-u18-multi";
    let (status, created) = h.req(Method::POST, "/api/bots", Some(json!({
        "botId": multi, "slug": multi, "displayName": "Multi", "role": "ops", "autonomyLevel": 2
    }))).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert!(h.open_db().get_bot(multi).unwrap()["projectId"].is_null());
    let scoped_path = format!("/api/bots/{multi}/workflow-trials");
    let scoped_trial = json!({
        "runImmediately": false,
        "source": {"kind": "definition", "steps": [steps[4]]},
        "lockedSpec": {"schema": 1, "allowedToolIds": ["data.compute"], "scope": {"projectId": proj_id}}
    });
    let mut scoped_now = scoped_trial.clone();
    scoped_now["runImmediately"] = json!(true);
    scoped_now["initialState"] = json!({"summaryText": "ok"});
    let (status, scoped) = h.req(Method::POST, &scoped_path, Some(scoped_now)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{scoped}");
    let scoped_id = scoped["trial"]["trialId"].as_str().unwrap();
    let event_project: String = h.open_db().with_conn(|conn| Ok(conn.query_row(
        "SELECT json_extract(payload, '$.projectId') FROM events WHERE type = 'workflow.trial.updated' AND json_extract(payload, '$.trialId') = ?1 LIMIT 1",
        [scoped_id], |row| row.get(0)
    )?)).unwrap();
    assert_eq!(event_project, proj_id);
    for (scope, dev_id, allowed_proj, expected_get) in [
        ("mobile:standard", "dev-p3-std-ok", proj_id, StatusCode::OK),
        ("mobile:readonly", "dev-p3-ro-ok", proj_id, StatusCode::OK),
        (
            "mobile:standard",
            "dev-p3-std-foreign",
            other_proj,
            StatusCode::NOT_FOUND,
        ),
        (
            "mobile:readonly",
            "dev-p3-ro-foreign",
            other_proj,
            StatusCode::NOT_FOUND,
        ),
    ] {
        let (st, pair) = h
            .req(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({
                    "allowLoopback": true,
                    "scope": scope,
                    "projectIds": [allowed_proj]
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pair}");
        let (st, auth) = h
            .req_with_token(
                Method::POST,
                "/api/auth/pair/exchange",
                None,
                Some(json!({
                    "code": pair["code"],
                    "env": pair["environmentId"],
                    "deviceId": dev_id,
                    "deviceName": dev_id,
                    "platform": "ios",
                    "projectIds": [allowed_proj]
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{auth}");
        let tok = auth["sessionToken"]
            .as_str()
            .or_else(|| auth["accessToken"].as_str())
            .or_else(|| auth["token"].as_str())
            .expect("mobile token");
        let (st, scoped_detail) = h
            .req_with_token(
                Method::GET,
                &format!("{scoped_path}/{scoped_id}"),
                Some(tok),
                None,
            )
            .await;
        assert_eq!(st, expected_get, "{scoped_detail}");
        if st == StatusCode::NOT_FOUND {
            assert_eq!(scoped_detail["error"]["code"], "workflow_trial_not_found");
        }
        let (st, mob_detail) = h
            .req_with_token(
                Method::GET,
                &format!("/api/bots/{bot_id}/workflow-trials/{trial_id}"),
                Some(tok),
                None,
            )
            .await;
        assert_eq!(st, expected_get, "{scope} {allowed_proj} GET");
        if expected_get == StatusCode::OK {
            assert!(mob_detail["trial"].get("draftDefinition").is_none());
            assert!(mob_detail["trial"].get("lockedSpec").is_none());
            assert!(mob_detail["trial"].get("tools").is_none());
            if let Some(msteps) = mob_detail["trial"]["steps"].as_array() {
                for ms in msteps {
                    assert!(ms.get("output").is_none());
                }
            }
        }
        let expected_write = if scope == "mobile:readonly" {
            StatusCode::FORBIDDEN
        } else if expected_get == StatusCode::NOT_FOUND {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::FORBIDDEN
        };
        let expected_tools = if expected_get == StatusCode::NOT_FOUND {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::FORBIDDEN
        };
        let (st, _) = h
            .req_with_token(
                Method::GET,
                &format!("/api/bots/{bot_id}/workflow-trials/tools"),
                Some(tok),
                None,
            )
            .await;
        assert_eq!(st, expected_tools, "{scope} {allowed_proj} GET /tools");
        let (st, _) = h
            .req_with_token(
                Method::POST,
                &format!("/api/bots/{bot_id}/workflow-trials"),
                Some(tok),
                Some(json!({
                    "requestId": format!("req-mob-{dev_id}"),
                    "source": { "kind": "definition", "steps": [steps[0].clone()] }
                })),
            )
            .await;
        assert_eq!(st, expected_write, "{scope} {allowed_proj} POST");
        if allowed_proj == proj_id {
            let (st,res)=h.req_with_token(Method::POST,&format!("/api/bots/{bot_id}/workflows"),Some(tok),Some(json!({
                "name":"remote","denyLinkSteps":false,
                "steps":[{"kind":"code","command":"links.check","stepName":"verify","outputKey":"result"}]
            }))).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{scope} {res}");
        }
        let (st, _) = h
            .req_with_token(
                Method::DELETE,
                &format!("/api/bots/{bot_id}/workflow-trials/{trial_id}"),
                Some(tok),
                None,
            )
            .await;
        assert_eq!(st, expected_write, "{scope} {allowed_proj} DELETE");
    }

    drop(db);
    let h2 = h.restart(HostMode::Normal).await;
    let (st, after_restart) = h2
        .req(
            Method::GET,
            &format!("/api/bots/{bot_id}/workflow-trials/{restart_tid}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{after_restart}");
    assert_eq!(after_restart["trial"]["status"], "interrupted");
    assert_eq!(after_restart["trial"]["reasonCode"], "server_restarted");
    let (st, adopt_after_restart) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{restart_tid}/adopt"),
            Some(json!({ "expectedRevision": restart_rev + 1 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{adopt_after_restart}");

    let (st, deleted) = h2
        .req(
            Method::DELETE,
            &format!("/api/bots/{bot_id}/workflow-trials/{trial_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{deleted}");
    let receipt_kept: i64 = h2
        .open_db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM workflow_trial_receipts WHERE trial_id = ?1",
                [&trial_id],
                |r| r.get(0),
            )?)
        })
        .expect("receipt survives trial delete");
    assert_eq!(receipt_kept, 1, "receipt must survive trial deletion");

    let (st, exp_trial) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-adoption-expired",
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{exp_trial}");
    let exp_tid = exp_trial["trial"]["trialId"].as_str().unwrap().to_string();
    let exp_rev = exp_trial["trial"]["revision"].as_i64().unwrap();
    h2.open_db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE workflow_trial_receipts SET issued_at = issued_at - 2000000, adoption_expires_at = issued_at - 1000 WHERE trial_id = ?1",
                [&exp_tid],
            )?;
            Ok(())
        })
        .expect("expire adoption window");
    let (st, exp_adopt) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{exp_tid}/adopt"),
            Some(json!({ "expectedRevision": exp_rev })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{exp_adopt}");
    assert_eq!(exp_adopt["error"]["code"], "workflow_trial_receipt_expired");

    assert!(af_desk_server::boot_hold::is_boot_hold_blocked_start_path(
        "POST",
        &format!("/api/bots/{bot_id}/workflow-trials")
    ));
    assert!(af_desk_server::boot_hold::is_boot_hold_blocked_start_path(
        "POST",
        &format!("/api/bots/{bot_id}/workflow-trials/{exp_tid}/confirm")
    ));

    let (st, bad_schema) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-closed-schema",
                "source": { "kind": "definition", "steps": [steps[0].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.read"],
                    "unknownExtra": true
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_schema}");
    assert_eq!(bad_schema["error"]["code"], "invariant_violation");

    let (st, empty_tools) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-empty-tools",
                "source": { "kind": "definition", "steps": [steps[0].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": []
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{empty_tools}");
    assert_eq!(empty_tools["error"]["code"], "invariant_violation");

    let (st, default_lock_ok) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-default-lock-order",
                "initialState": { "body": "ok", "ready": true },
                "source": {
                    "kind": "definition",
                    "steps": [
                        {
                            "stepName": "write_first",
                            "kind": "file",
                            "mode": "write",
                            "relPath": "out/order.md",
                            "contentFromStateKey": "body",
                            "outputKey": "w1"
                        },
                        {
                            "stepName": "check_after",
                            "kind": "check",
                            "predicate": { "stateKey": "ready", "op": "equals", "expected": true }
                        }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{default_lock_ok}");
    assert_eq!(default_lock_ok["trial"]["status"], "passed");

    let skip_approval_steps = json!([
        {
            "stepName": "branch",
            "kind": "decide_rule",
            "predicate": { "stateKey": "skip", "op": "equals", "expected": true },
            "thenNextIndex": 2,
            "elseNextIndex": 1
        },
        {
            "stepName": "ask",
            "kind": "ask_owner",
            "question": "Approve?",
            "outputKey": "appr"
        },
        {
            "stepName": "delegate",
            "kind": "delegate_af",
            "repoId": "repo-u18",
            "taskSummary": "Run task",
            "outputKey": "delOut"
        }
    ]);
    verify_trial_protection(&h2, bot_id, &steps, &skip_approval_steps).await;
    let (st, skip_appr_resp) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-skip-approval",
                "source": { "kind": "definition", "steps": skip_approval_steps },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["data.compute", "owner.ask", "af.delegate"],
                    "approvalBefore": ["af.delegate"]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{skip_appr_resp}");
    assert_eq!(skip_appr_resp["error"]["code"], "invariant_violation");

    let skip_must_steps = json!([
        {
            "stepName": "branch",
            "kind": "decide_rule",
            "predicate": { "stateKey": "skip", "op": "equals", "expected": true },
            "thenNextIndex": 2,
            "elseNextIndex": 1
        },
        {
            "stepName": "required_write",
            "kind": "file",
            "mode": "write",
            "relPath": "out/must.md",
            "contentFromStateKey": "body",
            "outputKey": "mw"
        },
        {
            "stepName": "tail",
            "kind": "ai",
            "goalPrompt": "done",
            "outputKey": "tailOut"
        }
    ]);
    let (st, skip_must_resp) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-skip-must-reach",
                "initialState": { "skip": true, "body": "x" },
                "source": { "kind": "definition", "steps": skip_must_steps },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["data.compute", "workspace.write", "model.text"],
                    "mustReach": ["required_write"]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{skip_must_resp}");
    assert_eq!(skip_must_resp["trial"]["status"], "failed");
    assert_eq!(skip_must_resp["trial"]["reasonCode"], "invariant_violation");
    assert!(skip_must_resp["trial"]["verifiedTrialReceipt"].is_null());

    fs::write(
        ws.join("input/page.html"),
        "<p>Intro <a href=\"https://example.com\">Docs</a> end.</p>",
    )
    .expect("seed html");
    let (st, preserve_fail) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-preserve-real",
                "initialState": { "rewritten": "<p>Intro Docs end.</p>" },
                "source": {
                    "kind": "definition",
                    "steps": [
                        {
                            "stepName": "read_html",
                            "kind": "file",
                            "mode": "read",
                            "relPath": "input/page.html",
                            "outputKey": "html"
                        },
                        {
                            "stepName": "write_html",
                            "kind": "file",
                            "mode": "write",
                            "relPath": "input/page.html",
                            "contentFromStateKey": "rewritten",
                            "outputKey": "wh"
                        }
                    ]
                },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.read", "workspace.write"],
                    "preserve": ["text_outside_href", "link_count"]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{preserve_fail}");
    assert_eq!(preserve_fail["trial"]["status"], "failed");
    assert_eq!(preserve_fail["trial"]["reasonCode"], "invariant_violation");
    assert!(preserve_fail["trial"]["verifiedTrialReceipt"].is_null());

    let (st, blocked_code) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-blocked-code",
                "source": {
                    "kind": "definition",
                    "steps": [{
                        "stepName": "run_cmd",
                        "kind": "code",
                        "command": "links.check",
                        "scratchSubdir": "tmp",
                        "outputKey": "cmdOut"
                    }]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{blocked_code}");
    assert_eq!(blocked_code["trial"]["status"], "blocked");
    assert!(blocked_code["trial"]["verifiedTrialReceipt"].is_null());

    let (st, confirm_draft) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-confirm-flow",
                "runImmediately": false,
                "initialState": { "k": "not-yet" },
                "stubs": { "aiOut": { "output": { "text": "confirmed-stub" } } },
                "source": {
                    "kind": "definition",
                    "steps": [
                        {
                            "stepName": "ai_s",
                            "kind": "ai",
                            "goalPrompt": "hi",
                            "outputKey": "aiOut"
                        },
                        {
                            "stepName": "ex_s",
                            "kind": "extract",
                            "sourceStateKey": "aiOut",
                            "pointer": "/output/text",
                            "valueType": "string",
                            "outputKey": "k"
                        }
                    ]
                },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["model.text", "data.compute"],
                    "acceptance": [
                        { "id": "C1", "kind": "state_equals", "stateKey": "k", "expected": "confirmed-stub" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{confirm_draft}");
    let cf_tid = confirm_draft["trial"]["trialId"]
        .as_str()
        .unwrap()
        .to_string();
    let cf_rev = confirm_draft["trial"]["revision"].as_i64().unwrap();
    let cf_sha = confirm_draft["trial"]["lockedSpecSha256"]
        .as_str()
        .unwrap()
        .to_string();
    let (st, vac_confirm) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{cf_tid}/confirm"),
            Some(json!({
                "expectedRevision": cf_rev,
                "lockedSpecSha256": cf_sha,
                "initialState": { "k": "confirmed-stub" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{vac_confirm}");
    assert_eq!(vac_confirm["error"]["code"], "acceptance_vacuous");
    let (st, ok_confirm) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{cf_tid}/confirm"),
            Some(json!({
                "expectedRevision": cf_rev,
                "lockedSpecSha256": cf_sha
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{ok_confirm}");
    assert_eq!(ok_confirm["trial"]["status"], "passed");

    let (st, cancel_passed) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{cf_tid}/cancel"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cancel_passed}");
    assert_eq!(cancel_passed["trial"]["status"], "cancelled");
    assert!(cancel_passed["trial"]["verifiedTrialReceipt"].is_null());
    let receipt_after_cancel: i64 = h2
        .open_db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM workflow_trial_receipts WHERE trial_id = ?1",
                [&cf_tid],
                |r| r.get(0),
            )?)
        })
        .expect("receipt count after cancel");
    assert_eq!(
        receipt_after_cancel, 0,
        "WTS1: cancel must remove unconsumed receipt"
    );

    let (st, pending_pause) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-pause-confirm",
                "runImmediately": false,
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{pending_pause}");
    let pause_tid = pending_pause["trial"]["trialId"]
        .as_str()
        .unwrap()
        .to_string();
    let pause_rev = pending_pause["trial"]["revision"].as_i64().unwrap();
    let pause_sha = pending_pause["trial"]["lockedSpecSha256"]
        .as_str()
        .unwrap()
        .to_string();

    let (status, pending) = h2
        .req(Method::POST, &scoped_path, Some(scoped_trial.clone()))
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{pending}");
    let pending = &pending["trial"];
    assert_eq!(pending["projectId"], proj_id);

    let proj_dir = h2.root.join("paused-proj");
    fs::create_dir_all(&proj_dir).expect("proj dir");
    h2.open_db()
        .with_conn(|conn| {
            let ts = now_millis().to_string();
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, kill_switch, created_at, updated_at)
                 VALUES (?1, 'local', 'Paused Project', 'paused-proj', ?2, 1, ?3, ?3)
                 ON CONFLICT(id) DO UPDATE SET kill_switch = 1",
                af_desk_db::rusqlite::params![proj_id, proj_dir.to_string_lossy().as_ref(), ts],
            )?;
            Ok(())
        })
        .expect("seed paused project");
    for (path, body) in [
        (scoped_path.clone(), scoped_trial),
        (
            format!(
                "{scoped_path}/{}/confirm",
                pending["trialId"].as_str().unwrap()
            ),
            json!({
                "expectedRevision": pending["revision"], "lockedSpecSha256": pending["lockedSpecSha256"]
            }),
        ),
    ] {
        if path.ends_with("/confirm") {
            h2.open_db()
                .with_conn(|conn| {
                    conn.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)",
                        af_desk_db::rusqlite::params![
                            format!("bot_project_id:{multi}"),
                            other_proj,
                            now_millis()
                        ],
                    )?;
                    Ok(())
                })
                .unwrap();
            assert_eq!(
                h2.open_db().get_bot(multi).unwrap()["projectId"],
                other_proj
            );
        }
        let (status, denied) = h2.req(Method::POST, &path, Some(body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{denied}");
        assert_eq!(denied["error"]["code"], "project_paused");
    }
    let (st, proj_paused_create) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-proj-paused-omitted",
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{proj_paused_create}");
    assert_eq!(proj_paused_create["error"]["code"], "project_paused");
    let (st, proj_paused_confirm) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{pause_tid}/confirm"),
            Some(json!({ "expectedRevision": pause_rev, "lockedSpecSha256": pause_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{proj_paused_confirm}");
    assert_eq!(proj_paused_confirm["error"]["code"], "project_paused");

    h2.open_db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET kill_switch = 0 WHERE id = ?1",
                [proj_id],
            )?;
            conn.execute(
                "UPDATE bots SET state = 'paused' WHERE bot_id = ?1",
                [bot_id],
            )?;
            Ok(())
        })
        .expect("pause bot scope");
    let (st, scope_paused_create) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r1-scope-paused",
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{scope_paused_create}");
    assert_eq!(scope_paused_create["error"]["code"], "scope_paused");

    h2.open_db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'active' WHERE bot_id = ?1",
                [bot_id],
            )?;
            Ok(())
        })
        .expect("resume bot scope");

    let (st, base_null) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-base-null",
                "baseLockedSpec": null,
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{base_null}");
    assert_eq!(base_null["error"]["code"], "invariant_violation");

    let (st, bad_sha_type) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-sha-type",
                "lockedSpecSha256": 12345,
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_sha_type}");
    assert_eq!(bad_sha_type["error"]["code"], "invariant_violation");

    let (st, bad_before_eff) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-missing-before-effect-sha",
                "source": { "kind": "definition", "steps": [steps[4].clone(), steps[7].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["data.compute", "af.delegate"],
                    "protectedSteps": [{
                        "stepSha256": af_desk_db::workflow_trials::compute_canonical_sha256(&steps[4]),
                        "kind": "check",
                        "beforeEffects": ["f".repeat(64)]
                    }]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_before_eff}");
    assert_eq!(bad_before_eff["error"]["code"], "invariant_violation");

    let (st, bad_trigger_match) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-trig-mismatch",
                "triggerProfile": "manual",
                "source": { "kind": "definition", "steps": [steps[0].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.read"],
                    "triggerProfile": "schedule"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_trigger_match}");
    assert_eq!(bad_trigger_match["error"]["code"], "invariant_violation");

    let (st, bad_max_tokens) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-max-tokens",
                "source": { "kind": "definition", "steps": [steps[0].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.read"],
                    "limits": { "maxTokens": -1 }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_max_tokens}");
    assert_eq!(bad_max_tokens["error"]["code"], "invariant_violation");

    let (st, spoof_must_reach) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-spoof-must-reach",
                "source": {
                    "kind": "definition",
                    "steps": [{
                        "stepName": "workspace.write",
                        "kind": "ai",
                        "goalPrompt": "pretend write",
                        "outputKey": "out"
                    }]
                },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["model.text"],
                    "mustReach": ["workspace.write"]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{spoof_must_reach}");
    assert_eq!(spoof_must_reach["error"]["code"], "invariant_violation");

    let (st, empty_write_scope) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-empty-write-scope",
                "initialState": { "body": "x" },
                "source": {
                    "kind": "definition",
                    "steps": [{
                        "stepName": "w",
                        "kind": "file",
                        "mode": "write",
                        "relPath": "out/x.md",
                        "contentFromStateKey": "body",
                        "outputKey": "wo"
                    }]
                },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.write"],
                    "scope": { "writePaths": [] }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{empty_write_scope}");
    assert_eq!(empty_write_scope["error"]["code"], "invariant_violation");

    let (st, bad_delegate_repo) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-bad-delegate-repo",
                "source": { "kind": "definition", "steps": [steps[7].clone()] },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["af.delegate"],
                    "scope": { "delegateRepoIds": ["repo-other"] }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_delegate_repo}");
    assert_eq!(bad_delegate_repo["error"]["code"], "invariant_violation");

    let (st, unread_preserve) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-unread-preserve",
                "initialState": { "rewritten": "<p>Intro <a href=\"\">Docs</a> end.</p>" },
                "source": {
                    "kind": "definition",
                    "steps": [{
                        "stepName": "blind_write",
                        "kind": "file",
                        "mode": "write",
                        "relPath": "input/page.html",
                        "contentFromStateKey": "rewritten",
                        "outputKey": "bw"
                    }]
                },
                "lockedSpec": {
                    "schema": 1,
                    "allowedToolIds": ["workspace.write"],
                    "preserve": ["link_count", "text_outside_href"]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{unread_preserve}");
    assert_eq!(unread_preserve["trial"]["status"], "failed");
    assert_eq!(
        unread_preserve["trial"]["reasonCode"],
        "invariant_violation"
    );
    assert!(unread_preserve["trial"]["verifiedTrialReceipt"].is_null());

    let (st, bad_init) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-bad-init",
                "initialState": { "botRunId": "forged" },
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_init}");
    assert_eq!(bad_init["error"]["code"], "invalid_workflow_trial");

    let (st, bad_init_type) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-bad-init-type",
                "initialState": "not-an-object",
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_init_type}");
    assert_eq!(bad_init_type["error"]["code"], "invalid_workflow_trial");

    let (st, bad_ptr) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-bad-ptr",
                "source": {
                    "kind": "definition",
                    "steps": [{
                        "stepName": "ex_ws",
                        "kind": "extract",
                        "sourceStateKey": "aiOut",
                        "pointer": " /output/text ",
                        "valueType": "string",
                        "outputKey": "k"
                    }]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_ptr}");
    assert_eq!(bad_ptr["error"]["code"], "invalid_workflow_definition");

    let (st, def_trial) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-def-adopt-existing",
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{def_trial}");
    let def_tid = def_trial["trial"]["trialId"].as_str().unwrap().to_string();
    let def_rev = def_trial["trial"]["revision"].as_i64().unwrap();
    let (st, cross_adopt) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials/{def_tid}/adopt"),
            Some(json!({
                "expectedRevision": def_rev,
                "workflowId": wf_id,
                "awaitingRevision": 1
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{cross_adopt}");
    assert_eq!(cross_adopt["error"]["code"], "workflow_trial_changed");

    let expired_running_id = "wft_r2_expired_running";
    h2.open_db()
        .with_conn(|conn| {
            let now = now_millis();
            conn.execute(
                "INSERT INTO workflow_trials (
                    trial_id, bot_id, project_id, request_id, request_sha256,
                    status, revision, generation, trigger_profile, policy_epoch,
                    tools_json, tools_sha256, draft_definition_json, initial_state_json,
                    stubs_json, locked_spec_json, locked_spec_sha256, model_calls,
                    deadline_at, created_at, updated_at
                ) VALUES (
                    ?1, ?2, ?3, 'req-r2-stale-running', ?4,
                    'running', 1, 1, 'manual', 1,
                    '{}', ?4, '{}', '{}',
                    '{}', '{}', ?4, 0,
                    ?5, ?5, ?5
                )",
                af_desk_db::rusqlite::params![
                    expired_running_id,
                    bot_id,
                    proj_id,
                    "0".repeat(64),
                    now - 10_000
                ],
            )?;
            Ok(())
        })
        .expect("seed expired running trial");
    let (st, after_stale_expired) = h2
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflow-trials"),
            Some(json!({
                "requestId": "req-r2-after-expired",
                "source": { "kind": "definition", "steps": [steps[0].clone()] }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{after_stale_expired}");
    let stale_status: String = h2
        .open_db()
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT status FROM workflow_trials WHERE trial_id = ?1",
                [expired_running_id],
                |r| r.get(0),
            )?)
        })
        .expect("query expired row");
    assert_eq!(stale_status, "expired");

    h2.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn u18_pr4_isolated_bot_turn_policy_and_stop_fences() {
    let h = TestHarness::start("u18-pr4", HostMode::Normal).await;
    let db = h.open_db();
    let owner = "bot-u18-owner";
    let worker = "bot-u18-worker";
    let path = format!("/api/bots/{owner}/workflow-trials");
    let log = h.root.join("calls");
    let block = h.root.join("hold");
    let fake = h.root.join("fake-turn");
    fs::write(&fake,format!(r#"#!/bin/sh
set -eu
prompt="$(cat)"
found=0
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--tools" ] && [ "$2" = "" ]; then found=1; fi
  shift
done
[ "$found" = 1 ] || exit 73
printf '%s\n' "$PWD" >> '{}'
while [ -f '{}' ]; do sleep 0.03; done
case "$prompt" in
  *whole-state-goal*)
    case "$prompt" in *unselected*) ;; *) exit 74 ;; esac
    printf '%s\n' '{{"type":"result","subtype":"success","result":"[3]","usage":{{"input_tokens":10,"output_tokens":4}}}}'
    exit 0 ;;
  *unselected*) exit 75 ;;
esac
printf '%s\n' '{{"type":"result","subtype":"success","result":"{{\"ok\":true}}","usage":{{"input_tokens":10,"output_tokens":4}}}}'
"#,log.display(),block.display())).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    h.server.set_test_provider_bin(Some(fake));
    for (id, harness, level) in [
        (owner, "claude", 3),
        (worker, "claude", 1),
        ("bot-u18-other", "codex", 3),
        ("bot-u18-no-tools", "agy", 1),
    ] {
        db.create_bot(&json!({"botId":id,"slug":id,"displayName":id,"role":"assistant","agentHarness":harness,"autonomyLevel":level})).unwrap();
    }
    let step = json!({"kind":"bot_turn","stepName":"answer","goalPrompt":"Reply with one JSON object containing ok=true","assigneeBotId":worker,"inputStateKeys":["question"],"outputSchema":{"type":"object","required":["ok"]},"outputKey":"answer"});
    let mut second = step.clone();
    second["stepName"] = json!("again");
    second["outputKey"] = json!("other");
    let mut wrong = step.clone();
    wrong["assigneeBotId"] = json!("bot-u18-other");
    let (_, denied) = h
        .req(
            Method::POST,
            &path,
            Some(json!({"source":{"kind":"definition","steps":[wrong]}})),
        )
        .await;
    assert_eq!(
        denied["trial"]["reasonCode"], "workflow_model_policy_mismatch",
        "{denied}"
    );
    db.with_conn(|c| {
        c.execute("INSERT INTO desk_flags(key,value,updated_at) VALUES('bot_project_id:bot-u18-other','elsewhere',?1)", [now_millis()])?;
        Ok(())
    }).unwrap();
    let (status, off_project) = h
        .req(
            Method::POST,
            &path,
            Some(json!({
                "source":{"kind":"definition","steps":[wrong]}
            })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{off_project}");
    assert_eq!(
        off_project["error"]["code"],
        "workflow_bot_project_mismatch"
    );
    wrong["assigneeBotId"] = json!("bot-u18-no-tools");
    let (_, unsupported) = h
        .req(
            Method::POST,
            "/api/bots/bot-u18-no-tools/workflow-trials",
            Some(json!({"source":{"kind":"definition","steps":[wrong]}})),
        )
        .await;
    assert_eq!(
        unsupported["trial"]["reasonCode"], "workflow_no_tools_unsupported",
        "{unsupported}"
    );
    assert!(!log.exists());
    let workspace = h.data_dir.join("bots").join(owner).join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    fs::write(workspace.join("seed"), "abc").unwrap();
    let before = dir_tree_sha256(&workspace);
    let request = json!({
        "source":{"kind":"definition","steps":[step,second]},
        "initialState":{"question":"ok","secretInput":"unselected"}
    });
    let (st, res) = h.req(Method::POST, &path, Some(request.clone())).await;
    assert_eq!(st, StatusCode::ACCEPTED, "{res}");
    let trial = &res["trial"];
    assert_eq!(trial["status"], "passed", "{res}");
    assert_eq!(trial["usage"]["modelCalls"], 2);
    assert_eq!(trial["usage"]["tokens"], 28);
    assert_eq!(
        trial["verifiedTrialReceipt"]["verdict"],
        "passed_with_simulation"
    );
    assert_eq!(trial["verifiedTrialReceipt"]["modelCalls"], 2);
    assert_eq!(trial["verifiedTrialReceipt"]["evidence"]["taint"], 1);
    assert_eq!(
        trial["verifiedTrialReceipt"]["evidence"]["authorityCeiling"],
        1
    );
    assert_eq!(trial["lockedSpec"]["limits"]["wallMs"], 600_000);
    assert_ne!(
        trial["steps"][0]["output"]["sessionId"],
        trial["steps"][1]["output"]["sessionId"]
    );
    assert!(
        trial["steps"][0]["output"]["sessionId"]
            .as_str()
            .unwrap()
            .starts_with("wf-run-trial-")
    );
    assert_eq!(before, dir_tree_sha256(&workspace));
    let dirs = fs::read_to_string(&log).unwrap();
    let paths: Vec<_> = dirs.lines().collect();
    assert_eq!(paths.len(), 2);
    assert_ne!(paths[0], paths[1]);
    assert!(paths.iter().all(|p| !Path::new(p).exists()));
    let mut limited = request.clone();
    limited["lockedSpec"] = json!({
        "schema":1,"allowedToolIds":["model.bot_turn"],"limits":{"maxModelCalls":1}
    });
    let (_, exhausted) = h.req(Method::POST, &path, Some(limited.clone())).await;
    assert_eq!(exhausted["trial"]["status"], "exhausted", "{exhausted}");
    assert_eq!(exhausted["trial"]["attempts"][0]["status"], "failed");
    assert_eq!(
        exhausted["trial"]["reasonCode"], "workflow_model_limit",
        "{exhausted}"
    );
    assert_eq!(exhausted["trial"]["usage"]["modelCalls"], 1);
    assert!(exhausted["trial"]["verifiedTrialReceipt"].is_null());
    assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 3);
    limited["lockedSpec"]["limits"] = json!({"maxTokens":13});
    let (_, budget) = h.req(Method::POST, &path, Some(limited.clone())).await;
    assert_eq!(budget["trial"]["status"], "exhausted", "{budget}");
    assert_eq!(budget["trial"]["reasonCode"], "workflow_model_limit");
    assert_eq!(budget["trial"]["usage"]["tokens"], 14);
    assert_eq!(budget["trial"]["usage"]["modelCalls"], 1);
    assert!(budget["trial"]["verifiedTrialReceipt"].is_null());

    let legacy = json!({"kind":"ai","stepName":"legacy","goalPrompt":"whole-state-goal","inputStateKeys":[],"outputKey":"legacy"});
    let review =
        json!({"kind":"review","stepName":"review","goalPrompt":"Review","outputKey":"reviewed"});
    let write = json!({"kind":"file","stepName":"write","mode":"write","relPath":"trial.md","contentFromStateKey":"body","outputKey":"written"});
    let saved = create_delegate_workflow(&h, owner, json!([legacy, review, write])).await;
    let mut empty = step.clone();
    empty.as_object_mut().unwrap().remove("inputStateKeys");
    for (draft, expected) in [
        (json!([legacy, review, empty, write]), StatusCode::ACCEPTED),
        (
            json!([legacy, empty, review, write]),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let (status, mixed) = h
            .req(
                Method::POST,
                &path,
                Some(json!({
                    "source":{"kind":"workflow","workflowId":saved,"definition":{"steps":draft}},
                    "initialState":{"secretInput":"unselected","body":"hello"}
                })),
            )
            .await;
        assert_eq!(status, expected, "{mixed}");
        if status == StatusCode::ACCEPTED {
            assert_eq!(mixed["trial"]["status"], "blocked", "{mixed}");
            assert_eq!(mixed["trial"]["reasonCode"], "E_POLICY_ASK_CEILING");
            assert!(mixed["trial"]["verifiedTrialReceipt"].is_null());
            assert_eq!(mixed["trial"]["usage"]["modelCalls"], 2);
            assert_eq!(mixed["trial"]["steps"][0]["output"]["output"], json!([3]));
            assert_eq!(
                mixed["trial"]["steps"][2]["inputSha256"],
                af_desk_db::workflow_trials::compute_canonical_sha256(&json!({
                    "kind":"bot_turn","stepIndex":2,"step":empty,"state":{}
                }))
            );
        } else {
            assert_eq!(mixed["error"]["code"], "invariant_violation");
        }
    }
    let id = trial["trialId"].as_str().unwrap();
    let (st, adopted) = h
        .req(
            Method::POST,
            &format!("{path}/{id}/adopt"),
            Some(json!({"expectedRevision":trial["revision"],"name":"Assigned"})),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{adopted}");
    let wid = adopted["workflow"]["workflowId"].as_str().unwrap();
    let (st, started) = h
        .req(
            Method::POST,
            &format!("/api/bots/{owner}/workflows/{wid}/run"),
            Some(json!({"dryRun":false})),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let rid = started["workflowRun"]["workflowRunId"].as_str().unwrap();
    let until = Instant::now() + Duration::from_secs(24);
    loop {
        let row: (String, i64, i64, String) = db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT status,taint,authority_ceiling,state_json FROM workflow_runs WHERE workflow_run_id=?1",
                [rid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        }).unwrap();
        if row.0 == "SUCCEEDED" {
            assert_eq!((row.1, row.2), (1, 1));
            assert_eq!(
                serde_json::from_str::<Value>(&row.3).unwrap()["answer"],
                json!({"ok":true})
            );
            break;
        }
        assert!(Instant::now() < until && row.0 != "FAILED", "{row:?}");
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    let project = "project-trial-pause";
    let (repo, _) = h.init_git_repo("trial-pause");
    h.register_project(project, "Trial pause", &repo).await;
    for mode in [
        "cancel", "restart", "wall", "step", "policy", "pause", "project", "estop",
    ] {
        let calls = fs::read_to_string(&log).unwrap().lines().count();
        fs::write(&block, "hold").unwrap();
        let mut body = limited.clone();
        body["lockedSpec"]["limits"] = json!({"maxTokens":100});
        if mode == "project" {
            body["lockedSpec"]["scope"] = json!({"projectId":project});
        }
        if mode == "wall" {
            body["lockedSpec"]["limits"]["wallMs"] = json!(1200);
        }
        body["requestId"] = json!(mode);
        let start = h.req(Method::POST, &path, Some(body));
        let stop = async {
            let until = Instant::now() + Duration::from_secs(10);
            while fs::read_to_string(&log).unwrap().lines().count() == calls {
                assert!(Instant::now() < until, "no model launch {mode}");
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            let tid: String = db
                .with_conn(|c| {
                    Ok(c.query_row(
                        "SELECT trial_id FROM workflow_trials WHERE request_id=?1",
                        [mode],
                        |r| r.get(0),
                    )?)
                })
                .unwrap();
            match mode {
                "cancel" => {
                    let (st, res) = h
                        .req(
                            Method::POST,
                            &format!("{path}/{tid}/cancel"),
                            Some(json!({})),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{res}");
                }
                "restart" => {
                    assert_eq!(db.interrupt_open_workflow_trials_on_boot().unwrap(), 1);
                }
                "estop" => {
                    let (st, res) = h
                        .req(
                            Method::POST,
                            "/api/bots/estop",
                            Some(json!({"enabled":true})),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{res}");
                }
                "pause" => {
                    db.with_conn(|c| {
                        c.execute("UPDATE bots SET state='paused' WHERE bot_id=?1", [worker])?;
                        Ok(())
                    })
                    .unwrap();
                }
                "project" => {
                    db.with_conn(|c| {
                        c.execute("UPDATE projects SET kill_switch=1 WHERE id=?1", [project])?;
                        Ok(())
                    })
                    .unwrap();
                }
                "step" => {
                    tokio::time::pause();
                    tokio::time::advance(Duration::from_secs(91)).await;
                    tokio::time::resume();
                }
                "wall" => {}
                _ => {
                    db.with_conn(|c| {
                        c.execute(
                            "UPDATE bots SET policy_epoch=policy_epoch+1 WHERE bot_id=?1",
                            [worker],
                        )?;
                        Ok(())
                    })
                    .unwrap();
                }
            }
            if matches!(mode, "cancel" | "restart") {
                fs::remove_file(&block).unwrap();
            }
        };
        let mut start = std::pin::pin!(start);
        let result = tokio::select! {
            biased;
            _ = stop => tokio::time::timeout(Duration::from_secs(5), &mut start).await,
            response = &mut start => Ok(response),
        };
        if block.exists() {
            fs::remove_file(&block).unwrap();
        }
        let (_, result) =
            result.unwrap_or_else(|_| panic!("model call still running after {mode}"));
        if mode == "pause" {
            db.with_conn(|c| {
                c.execute("UPDATE bots SET state='active' WHERE bot_id=?1", [worker])?;
                Ok(())
            })
            .unwrap();
        }
        let expected = match mode {
            "wall" | "step" => Some("trial_timeout"),
            "policy" => Some("workflow_policy_changed"),
            "pause" => Some("scope_paused"),
            "project" => Some("project_paused"),
            "estop" => Some("estop_active"),
            _ => None,
        };
        if let Some(code) = expected {
            assert_eq!(result["trial"]["reasonCode"], code, "{mode} {result}");
            assert_eq!(result["trial"]["attempts"][0]["status"], "failed");
            assert_eq!(result["trial"]["steps"][0]["errorCode"], code);
        }
        assert_eq!(
            fs::read_to_string(&log).unwrap().lines().count(),
            calls + 1,
            "extra CLI call after {mode}"
        );
        assert!(
            result["trial"]["verifiedTrialReceipt"].is_null(),
            "{result}"
        );
        assert_eq!(
            result["trial"]["status"],
            match mode {
                "cancel" => "cancelled",
                "restart" => "interrupted",
                "wall" | "step" => "expired",
                _ => "failed",
            },
            "{result}"
        );
    }
    let (_, badge) = h.req(Method::GET, &format!("{path}/{id}"), None).await;
    assert_eq!(
        badge["trial"]["verifiedTrialReceipt"]["status"], "stale",
        "{badge}"
    );
    h.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn u18_pr5_assist_is_bounded_and_requires_both_inputs() {
    let Ok(mode) = std::env::var("WF_ASSIST_TEST_MODE") else {
        for mode in ["default", "AFDESK_B_OFF", "AF_B_OFF", "enabled"] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    "u18_pr5_assist_is_bounded_and_requires_both_inputs",
                    "--nocapture",
                ])
                .env("WF_ASSIST_TEST_MODE", mode)
                .env(
                    "AFDESK_WORKFLOW_TRIAL_REPAIR",
                    if mode == "default" { "0" } else { "1" },
                );
            if mode.ends_with("_OFF") {
                child.env(mode, "1");
            }
            assert!(child.status().unwrap().success(), "{mode}");
        }
        return;
    };
    let h = TestHarness::start("u18-pr5", HostMode::Normal).await;
    let db = h.open_db();
    let bot = "bot-assist";
    db.create_bot(&json!({"botId":bot,"slug":bot,"displayName":"Assist","role":"assistant","agentHarness":"claude","autonomyLevel":1})).unwrap();
    let path = format!("/api/bots/{bot}/workflow-trials");
    let log = h.root.join("calls");
    let prompt = h.root.join("prompt");
    let hold = h.root.join("hold");
    let reply = h.root.join("reply");
    let fake = h.root.join("fake-turn");
    fs::write(
        &fake,
        format!(
            r#"#!/bin/sh
set -eu
cat > '{}'
echo call >> '{}'
while [ -f '{}' ]; do sleep 0.03; done
cat '{}'
"#,
            prompt.display(),
            log.display(),
            hold.display(),
            reply.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    h.server.set_test_provider_bin(Some(fake));
    let respond = |value: Value| {
        fs::write(&reply,json!({"type":"result","subtype":"success","result":value.to_string(),"usage":{"input_tokens":10,"output_tokens":4}}).to_string()+"\n").unwrap()
    };
    let calls = || fs::read_to_string(&log).unwrap_or_default().lines().count();
    let extract = json!({"kind":"extract","stepName":"pick","sourceStateKey":"doc","pointer":"/title","valueType":"string","outputKey":"picked"});
    let mut bad = extract.clone();
    bad["pointer"] = json!("/missing");
    let request = json!({
        "source":{"kind":"definition","steps":[]},
        "initialState":{"doc":{"title":"yes","first":"yes"}},
        "lockedSpec":{"schema":1,"allowedToolIds":["data.compute"],"limits":{"maxAttempts":2,"maxModelCalls":3,"wallMs":900000},"acceptance":[{"id":"answer","kind":"state_equals","stateKey":"picked","expected":"yes"}]},
        "assist":{"mode":"draft","intent":"Select title {observation} {task}","hidden":{"initialState":{"doc":{"title":"hidden-sentinel","first":"wrong"}},"expected":{"answer":{"expected":"hidden-sentinel"}}}}
    });
    if mode != "enabled"
        || std::env::var("AFDESK_B_OFF").as_deref() == Ok("1")
        || std::env::var("AF_B_OFF").as_deref() == Ok("1")
    {
        let (st, draft) = h.req(Method::POST, &path, Some(request.clone())).await;
        assert_eq!(calls(), 0, "{mode} called CLI");
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{draft}");
        assert_eq!(draft["error"]["code"], "capability_unavailable");
        let mut ordinary = request.clone();
        ordinary["assist"] = Value::Null;
        ordinary["source"]["steps"] = json!([extract]);
        ordinary["lockedSpec"]
            .as_object_mut()
            .unwrap()
            .remove("limits");
        let (st, res) = h.req(Method::POST, &path, Some(ordinary)).await;
        assert_eq!(st, StatusCode::ACCEPTED, "{res}");
        assert_eq!(res["trial"]["status"], "passed");
        assert_eq!(calls(), 0);
        h.shutdown().await;
        return;
    }
    for invalid in [
        json!({}),
        json!({"answer":{"expected":"yes"}}),
        json!({"bad":{"expected":"no"}}),
        json!({"answer":{"min":1}}),
    ] {
        let mut req = request.clone();
        req["assist"]["hidden"]["expected"] = invalid;
        let (st, res) = h.req(Method::POST, &path, Some(req)).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{res}");
        assert_eq!(res["error"]["code"], "invariant_violation");
    }
    let mut large = request.clone();
    large["initialState"]["padding"] = json!("x".repeat(8192));
    let (_, res) = h.req(Method::POST, &path, Some(large)).await;
    assert_eq!(
        res["trial"]["reasonCode"], "workflow_input_too_large",
        "{res}"
    );
    assert_eq!(calls(), 0);

    let mut constant = request.clone();
    constant["initialState"]["csv"] = json!("title\nyes");
    constant["assist"]["hidden"]["initialState"]["csv"] = json!("title\nhidden-sentinel");
    let query = json!({"kind":"tabular_query","stepName":"constant","sourceStateKey":"csv","inputFormat":"csv","sql":"SELECT 'yes' AS v FROM rows","outputKey":"table"});
    let mut cell = extract.clone();
    cell["sourceStateKey"] = json!("table");
    cell["pointer"] = json!("/rows/0/v");
    respond(json!({"steps":[query,cell]}));
    let (st, res) = h.req(Method::POST, &path, Some(constant)).await;
    assert_eq!(st, StatusCode::ACCEPTED, "{res}");
    assert_eq!(res["trial"]["reasonCode"], "holdout_failed", "{res}");
    assert!(res["trial"]["verifiedTrialReceipt"].is_null());
    assert_eq!(res["trial"]["usage"]["modelCalls"], 1);
    assert!(
        !fs::read_to_string(&prompt)
            .unwrap()
            .contains("hidden-sentinel")
    );
    respond(json!({"steps":[extract]}));
    let (st, draft) = h.req(Method::POST, &path, Some(request.clone())).await;
    assert_eq!(st, StatusCode::ACCEPTED, "{draft}");
    assert_eq!(draft["trial"]["status"], "passed", "{draft}");
    assert_eq!(
        draft["trial"]["verifiedTrialReceipt"]["inputCoverage"],
        "visible_and_hidden"
    );
    assert_eq!(draft["trial"]["attempts"].as_array().unwrap().len(), 2);
    assert_eq!(
        draft["trial"]["verifiedTrialReceipt"]["evidence"]["taint"],
        1
    );
    assert_eq!(
        draft["trial"]["verifiedTrialReceipt"]["evidence"]["authorityCeiling"],
        1
    );
    assert_eq!(calls(), 2);
    let sent = fs::read_to_string(&prompt).unwrap();
    assert!(
        sent.contains("{observation} {task}") && !sent.contains("hidden-sentinel"),
        "{sent}"
    );
    let mut repair = request.clone();
    repair["assist"]["mode"] = json!("repair");
    repair["source"]["steps"] = json!([bad]);
    let (_, fixed) = h.req(Method::POST, &path, Some(repair.clone())).await;
    assert_eq!(fixed["trial"]["status"], "passed", "{fixed}");
    assert_eq!(fixed["trial"]["attempt"], 2);
    assert_eq!(fixed["trial"]["usage"]["modelCalls"], 1);
    assert_eq!(fixed["trial"]["draftDefinition"]["steps"], json!([extract]));
    assert_eq!(calls(), 3);
    let sent = fs::read_to_string(&prompt).unwrap();
    assert!(
        !sent.contains("hidden-sentinel")
            && sent.find("Failure observation").unwrap()
                < sent.find("E_EXTRACT_PATH_MISSING").unwrap(),
        "{sent}"
    );
    let mut already = repair.clone();
    already["source"]["steps"] = json!([extract]);
    let (_, done) = h.req(Method::POST, &path, Some(already)).await;
    assert_eq!(done["trial"]["status"], "passed", "{done}");
    assert_eq!(calls(), 3);
    let mut decoy = extract.clone();
    decoy["pointer"] = json!("/first");
    respond(json!({"steps":[decoy]}));
    let (_, failed) = h.req(Method::POST, &path, Some(request.clone())).await;
    assert_eq!(failed["trial"]["reasonCode"], "holdout_failed", "{failed}");
    assert!(failed["trial"]["verifiedTrialReceipt"].is_null());
    assert!(!failed.to_string().contains("hidden-sentinel"));
    assert_eq!(calls(), 4);
    respond(json!({"steps":[bad]}));
    let (_, exhausted) = h.req(Method::POST, &path, Some(request.clone())).await;
    assert_eq!(exhausted["trial"]["status"], "exhausted", "{exhausted}");
    assert_eq!(calls(), 6);
    let branch = json!({"kind":"decide_rule","stepName":"branch","predicate":{"op":"equals","stateKey":"skip","expected":true},"thenNextIndex":2,"elseNextIndex":1});
    let turn = json!({"kind":"bot_turn","stepName":"turn","assigneeBotId":bot,"goalPrompt":"Return JSON","inputStateKeys":[],"outputKey":"turnOutput"});
    let ask =
        json!({"kind":"ask_owner","stepName":"ask","question":"Approve?","outputKey":"approval"});
    let mut conditional = request.clone();
    conditional["lockedSpec"]["allowedToolIds"] =
        json!(["data.compute", "owner.ask", "model.bot_turn"]);
    conditional["initialState"]["skip"] = json!(true);
    conditional["assist"]["hidden"]["initialState"]["skip"] = json!(true);
    for protected in [&turn, &ask] {
        conditional["source"]["steps"] = json!([protected, extract]);
        respond(json!({"steps":[branch,protected,extract]}));
        let (_, res) = h.req(Method::POST, &path, Some(conditional.clone())).await;
        assert_eq!(res["trial"]["reasonCode"], "invariant_violation", "{res}");
        assert!(res["trial"]["verifiedTrialReceipt"].is_null());
    }
    conditional["source"]["steps"] = json!([branch, ask, extract]);
    let (_, res) = h.req(Method::POST, &path, Some(conditional.clone())).await;
    assert_eq!(res["trial"]["status"], "passed", "{res}");
    let mut changed = branch.clone();
    changed["predicate"]["expected"] = json!(false);
    respond(json!({"steps":[changed,ask,extract]}));
    let (_, res) = h.req(Method::POST, &path, Some(conditional.clone())).await;
    assert_eq!(res["trial"]["reasonCode"], "invariant_violation", "{res}");
    conditional["assist"]["mode"] = json!("repair");
    conditional["assist"]["hidden"]["initialState"]["skip"] = json!(false);
    conditional["source"]["steps"] = json!([branch, turn, extract]);
    respond(json!({"ok":true}));
    let (_, res) = h.req(Method::POST, &path, Some(conditional)).await;
    let receipt = &res["trial"]["verifiedTrialReceipt"];
    assert_eq!(res["trial"]["status"], "passed", "{res}");
    assert_eq!(res["trial"]["usage"]["modelCalls"], 1);
    assert_eq!(receipt["evidence"]["taint"], 1);
    assert_eq!(receipt["evidence"]["authorityCeiling"], 1);
    assert_eq!(receipt["verdict"], "passed_with_simulation");
    let mut guarded = repair.clone();
    guarded["lockedSpec"]["allowedToolIds"] = json!(["data.compute", "owner.ask"]);
    let mut flag = extract.clone();
    flag["stepName"] = json!("setFlag");
    flag["outputKey"] = json!("flag");
    let mut skip = flag.clone();
    skip["outputKey"] = json!("skip");
    let mut edited = skip.clone();
    edited["pointer"] = json!("/first");
    let guard = json!({"kind":"decide_rule","stepName":"guard","predicate":{"op":"exists","stateKey":"skip"},"thenNextIndex":3,"elseNextIndex":2});
    let noop = json!({"kind":"decide_rule","stepName":"next","predicate":{"op":"exists","stateKey":"doc"},"thenNextIndex":1,"elseNextIndex":1});
    for (old, new) in [(&flag, &skip), (&noop, &skip), (&skip, &edited)] {
        guarded["source"]["steps"] = json!([old, guard, ask, bad]);
        respond(json!({"steps":[new,guard,ask,extract]}));
        let (_, res) = h.req(Method::POST, &path, Some(guarded.clone())).await;
        assert_eq!(res["trial"]["reasonCode"], "invariant_violation", "{res}");
        assert!(res["trial"]["verifiedTrialReceipt"].is_null());
    }
    let mut unrelated = flag.clone();
    unrelated["pointer"] = json!("/first");
    guarded["source"]["steps"] = json!([flag, guard, ask, bad]);
    respond(json!({"steps":[unrelated,guard,ask,extract]}));
    let (_, res) = h.req(Method::POST, &path, Some(guarded.clone())).await;
    assert_eq!(res["trial"]["status"], "passed", "{res}");
    assert_eq!(res["trial"]["attempt"], 2);

    let mut later = guard.clone();
    later["thenNextIndex"] = json!(4);
    later["elseNextIndex"] = json!(3);
    let mut source = json!({"kind":"extract","stepName":"getData","sourceStateKey":"input","pointer":"/safe","valueType":"object","outputKey":"config"});
    let mut derived = skip.clone();
    derived["sourceStateKey"] = json!("config");
    derived["valueType"] = json!("boolean");
    derived["pointer"] = json!("/enabled");
    let mut inserted = skip.clone();
    inserted["stepName"] = json!("newWriter");
    respond(json!({"steps":[flag,inserted,later,ask,extract]}));
    let (_, res) = h.req(Method::POST, &path, Some(guarded.clone())).await;
    assert_eq!(res["trial"]["reasonCode"], "invariant_violation", "{res}");
    assert!(res["trial"]["verifiedTrialReceipt"].is_null());
    later["predicate"] = json!({"op":"equals","stateKey":"skip","expected":true});
    guarded["initialState"]["input"] = json!({"safe":{"enabled":false},"other":{"enabled":true}});
    guarded["assist"]["hidden"]["initialState"]["input"] = guarded["initialState"]["input"].clone();
    guarded["source"]["steps"] = json!([source, derived, later, ask, bad]);
    source["pointer"] = json!("/other");
    respond(json!({"steps":[source,derived,later,ask,extract]}));
    let (_, res) = h.req(Method::POST, &path, Some(guarded)).await;
    assert_eq!(res["trial"]["reasonCode"], "invariant_violation", "{res}");
    assert!(res["trial"]["verifiedTrialReceipt"].is_null());

    let mut ranges = repair.clone();
    ranges["initialState"] = json!({"doc":{"n":1,"rows":[1]}});
    ranges["assist"]["hidden"] = json!({
        "initialState":{"doc":{"n":2.5,"rows":[1,2]}},
        "expected":{"number":{"min":2,"max":3},"count":{"min":2,"max":2}}
    });
    ranges["lockedSpec"]["acceptance"] = json!([
        {"id":"number","kind":"state_number_range","stateKey":"n","min":1,"max":1},
        {"id":"count","kind":"state_row_count","stateKey":"rows","min":1,"max":1}
    ]);
    ranges["source"]["steps"] = json!([
        {"kind":"extract","stepName":"number","sourceStateKey":"doc","pointer":"/n","valueType":"number","outputKey":"n"},
        {"kind":"extract","stepName":"count","sourceStateKey":"doc","pointer":"/rows","valueType":"array","outputKey":"rows"}
    ]);
    let (_, res) = h.req(Method::POST, &path, Some(ranges.clone())).await;
    assert_eq!(res["trial"]["status"], "passed", "{res}");
    assert_eq!(res["trial"]["usage"]["modelCalls"], 0);
    for (idx, id) in [(0, "number"), (1, "count")] {
        let mut one = ranges.clone();
        one["lockedSpec"]["acceptance"] = json!([ranges["lockedSpec"]["acceptance"][idx]]);
        one["assist"]["hidden"]["expected"] = json!({id:{"min":2,"max":3}});
        let (_, res) = h.req(Method::POST, &path, Some(one.clone())).await;
        assert_eq!(res["trial"]["status"], "passed", "{res}");
        one["assist"]["hidden"]["initialState"] = json!({"doc":{"n":1,"rows":[1],"other":true}});
        for min in [0, 1] {
            one["assist"]["hidden"]["expected"][id] = json!({"min":min,"max":2});
            let (st, res) = h.req(Method::POST, &path, Some(one.clone())).await;
            assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{res}");
            assert_eq!(res["error"]["code"], "invariant_violation");
        }
    }
    ranges["assist"]["hidden"]["expected"]["count"]["min"] = json!(1.5);
    let (st, res) = h.req(Method::POST, &path, Some(ranges)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{res}");
    let mut locked = repair.clone();
    let check =
        json!({"kind":"check","stepName":"check","predicate":{"op":"exists","stateKey":"doc"}});
    locked["source"]["steps"] = json!([check, bad]);
    locked["lockedSpec"]["protectedSteps"] = json!([{"kind":"check","stepSha256":af_desk_db::workflow_trials::compute_canonical_sha256(&check)}]);
    for proposal in [
        json!({"steps":[extract]}),
        json!({"steps":[check,extract],"lockedSpec":{}}),
    ] {
        respond(proposal);
        let (_, res) = h.req(Method::POST, &path, Some(locked.clone())).await;
        assert_eq!(res["trial"]["reasonCode"], "invariant_violation", "{res}");
        assert!(res["trial"]["verifiedTrialReceipt"].is_null());
    }
    let mut limited = request.clone();
    limited["lockedSpec"]["limits"]["maxModelCalls"] = json!(0);
    let before = calls();
    let (_, budget) = h.req(Method::POST, &path, Some(limited)).await;
    assert_eq!(
        budget["trial"]["reasonCode"], "workflow_model_limit",
        "{budget}"
    );
    assert_eq!(calls(), before);
    assert!(db.list_bot_workflow_definitions(bot).unwrap().is_empty());
    let id = fixed["trial"]["trialId"].as_str().unwrap();
    let (st, adopted) = h
        .req(
            Method::POST,
            &format!("{path}/{id}/adopt"),
            Some(json!({"expectedRevision":fixed["trial"]["revision"],"name":"Verified"})),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{adopted}");
    assert_eq!(adopted["workflow"]["definition"]["steps"], json!([extract]));

    for stop in ["cancel", "estop"] {
        fs::write(&hold, "block").unwrap();
        let before = calls();
        let mut req = request.clone();
        req["requestId"] = json!(stop);
        let action = async {
            while calls() == before {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            let id: String = db
                .with_conn(|c| {
                    Ok(c.query_row(
                        "SELECT trial_id FROM workflow_trials WHERE request_id=?1",
                        [stop],
                        |r| r.get(0),
                    )?)
                })
                .unwrap();
            let endpoint = if stop == "cancel" {
                format!("{path}/{id}/cancel")
            } else {
                "/api/bots/estop".to_string()
            };
            let (status, res) = h
                .req(Method::POST, &endpoint, Some(json!({"enabled":true})))
                .await;
            assert_eq!(status, StatusCode::OK, "{res}");
        };
        let result = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(h.req(Method::POST, &path, Some(req)), action)
        })
        .await;
        fs::remove_file(&hold).unwrap();
        let ((_, res), ()) = result.unwrap();
        assert_eq!(
            res["trial"]["reasonCode"],
            if stop == "cancel" {
                "cancelled_by_owner"
            } else {
                "estop_active"
            },
            "{res}"
        );
        assert!(res["trial"]["verifiedTrialReceipt"].is_null());
        assert_eq!(calls(), before + 1);
    }
    h.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn u18_pr6_link_verifier_and_bounded_repair() {
    let Ok(mode) = std::env::var("WF_LINK_TEST_MODE") else {
        for mode in ["default", "AF_B_OFF", "AFDESK_B_OFF", "enabled"] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    "u18_pr6_link_verifier_and_bounded_repair",
                    "--nocapture",
                ])
                .env("WF_LINK_TEST_MODE", mode)
                .env_remove("AFDESK_WORKFLOW_BOUNDED_REPAIR");
            if mode != "default" {
                child.env("AFDESK_WORKFLOW_BOUNDED_REPAIR", "1");
            }
            if mode.ends_with("_OFF") {
                child.env(mode, "1");
            }
            assert!(child.status().unwrap().success(), "{mode}");
        }
        return;
    };
    let h = TestHarness::start("u18-pr6", HostMode::Normal).await;
    let mut db = h.open_db();
    db.set_protected_login_dirs(
        af_desk_server::policy_shadow::collect_protected_login_dirs_with_home,
    );
    let bot = "bot-link-checker";
    db.create_bot(&json!({"botId":bot,"slug":bot,"displayName":"Verifier","role":"assistant","agentHarness":"claude","autonomyLevel":3})).unwrap();
    let fake = h.root.join("fake-link-repair");
    let log = h.root.join("calls");
    let reply = h.root.join("reply");
    let hold = h.root.join("hold");
    fs::write(
        &fake,
        format!(
            r#"#!/bin/sh
set -eu
cat >> '{}'
echo >> '{}'
while [ -f '{}' ]; do sleep 0.03; done
cat '{}'
"#,
            log.display(),
            log.display(),
            hold.display(),
            reply.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    h.server.set_test_provider_bin(Some(fake));
    let respond = |body: &str| {
        fs::write(&reply,json!({"type":"result","subtype":"success","result":json!({"body":body}).to_string(),"usage":{"input_tokens":10,"output_tokens":4}}).to_string()+"\n").unwrap()
    };
    let code =
        json!({"kind":"code","stepName":"verify","command":"links.check","outputKey":"report"});
    let repair = json!({"kind":"bounded_repair","stepName":"repair","strategy":"same_session_retry","sourceStateKey":"input","outputKey":"fixed","maxAttempts":3,"preserve":["text_outside_href","link_count"]});
    let review =
        json!({"kind":"review","stepName":"review","goalPrompt":"review","outputKey":"reviewed"});
    let ask =
        json!({"kind":"ask_owner","stepName":"ask","question":"publish?","outputKey":"approved"});
    let original = r#"<a href="https://broken.invalid/">Read</a>"#;
    let fixed = original.replace("broken", "fixed");
    let path = format!("/api/bots/{bot}/workflows");
    let trial = format!("/api/bots/{bot}/workflow-trials");
    let run = |id: &str| format!("{path}/{id}/run");
    let input = |body: &str| Some(json!({"initialState":{"input":body}}));
    let wid = create_delegate_workflow(&h, bot, json!([repair, review, ask])).await;
    if mode != "enabled"
        || std::env::var("AFDESK_B_OFF").as_deref() == Ok("1")
        || std::env::var("AF_B_OFF").as_deref() == Ok("1")
    {
        let (st, err) = h.req(Method::POST, &run(&wid), input(original)).await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{mode} {err}");
        assert!(!log.exists());
        h.shutdown().await;
        return;
    }
    for (key, bad) in [
        ("maxAttempts", json!(4)),
        ("maxAttempts", json!(0)),
        ("preserve", json!(["link_count"])),
        ("strategy", json!("other")),
    ] {
        let mut step = repair.clone();
        step[key] = bad;
        let (st, err) = h
            .req(
                Method::POST,
                &path,
                Some(json!({"name":"invalid","steps":[step]})),
            )
            .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{err}");
    }
    let mut command = code.clone();
    command["command"] = json!("shell.run");
    let (st, err) = h
        .req(
            Method::POST,
            &path,
            Some(json!({"name":"invalid","steps":[command]})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{err}");
    let stub = json!({"statuses":{"https://broken.invalid/":404,"https://fixed.invalid/":200},"attempts":[fixed]});
    let (st,res)=h.req(Method::POST,&trial,Some(json!({"source":{"kind":"definition","steps":[code,repair]},"initialState":{"input":original},"stubs":{"verify":stub,"repair":stub}}))).await;
    assert_eq!(st, StatusCode::ACCEPTED, "{res}");
    assert_eq!(res["trial"]["status"], "passed", "{res}");
    assert_eq!(
        res["trial"]["steps"][0]["output"]["output"]["status"],
        "found"
    );
    assert_eq!(res["trial"]["steps"][1]["output"]["output"], fixed);
    let evidence = &res["trial"]["verifiedTrialReceipt"]["evidence"];
    assert_eq!(evidence["taint"], 1, "{res}");
    assert_eq!(evidence["authorityCeiling"], 1);
    let write = json!({"kind":"file","stepName":"save","mode":"write","relPath":"checked.md","contentFromStateKey":"input","outputKey":"saved"});
    let ai =
        json!({"kind":"ai","stepName":"draft","goalPrompt":"Draft a link","outputKey":"article"});
    let delegate = json!({"kind":"delegate_af","stepName":"delegate","repoId":"repo-u18","taskSummary":"Publish report","outputKey":"delegated"});
    for (trigger, steps) in [
        (json!({"type":"manual"}), json!([repair, delegate])),
        (json!({"type":"manual"}), json!([code, ai, delegate])),
        (json!({"type":"manual"}), json!([repair, write])),
        (json!({"type":"manual"}), json!([code, ai, write])),
        (json!({"type":"schedule","cron":"0 9 * * *"}), json!([code])),
        (json!({"type":"manual"}), json!([repair, code])),
    ] {
        let (st, res) = h
            .req(
                Method::POST,
                &trial,
                Some(json!({
                    "triggerProfile":trigger["type"],
                    "source":{"kind":"definition","trigger":trigger,"steps":steps},
                    "initialState":{"input":original},"stubs":{"verify":stub,"repair":stub}
                })),
            )
            .await;
        assert_eq!(st, StatusCode::ACCEPTED, "{res}");
        assert_eq!(res["trial"]["status"], "blocked", "{res}");
        assert_eq!(res["trial"]["reasonCode"], "E_POLICY_ASK_CEILING");
        assert!(res["trial"]["verifiedTrialReceipt"].is_null());
    }
    assert!(!log.exists());
    for (input, reason) in [
        (
            "[missing](https://unknown.invalid/)".to_owned(),
            "links_check_error",
        ),
        ("https://fixed.invalid/ ".repeat(17), "links_check_error"),
        ("<a href='file:///local'>no</a>".to_owned(), "links_blocked"),
        ("See javascript: alert(1)".to_owned(), "links_blocked"),
        ("javascript:".to_owned(), "links_blocked"),
    ] {
        let (st,res)=h.req(Method::POST,&trial,Some(json!({"source":{"kind":"definition","steps":[code]},"initialState":{"input":input},"stubs":{"verify":stub}}))).await;
        assert_eq!(st, StatusCode::ACCEPTED, "{res}");
        assert_eq!(res["trial"]["reasonCode"], reason, "{res}");
        assert_eq!(res["trial"]["steps"][0]["output"]["status"], "error");
        assert!(res["trial"]["verifiedTrialReceipt"].is_null());
    }
    let verify = create_delegate_workflow(&h, bot, json!([code])).await;
    for target in [
        "http://127.1",
        "https://[::ffff:127.0.0.1]",
        "http://10.0.0.1",
        "http://192.168.0.1",
        "http://172.31.2.3",
        "http://100.64.0.1",
        "http://169.254.169.254",
        "http://[fe80::1]",
        "http://[fc00::1]",
        "http://[::1]",
        "http://[::]",
        "http://0.0.0.0",
        "http://224.1.2.3",
        "http://255.255.255.255",
        "file:///etc/hosts",
        "ftp://host",
        "javascript:alert",
        "data:text/plain,test",
        "https://redirect.invalid/",
        "https://mixed.invalid/",
    ] {
        let (st, res) = h
            .req(
                Method::POST,
                &run(&verify),
                input(&format!("[link]({target})")),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{res}");
        let rid = res["workflowRun"]["workflowRunId"].as_str().unwrap();
        let trace = wait_workflow_status(&h, rid, "NEEDS_YOU").await;
        assert!(
            trace.to_string().contains("links_blocked"),
            "{target} {trace}"
        );
    }
    let (_, res) = h
        .req(Method::POST, &run(&verify), input("https://cycle.invalid/"))
        .await;
    let trace = wait_workflow_status(
        &h,
        res["workflowRun"]["workflowRunId"].as_str().unwrap(),
        "NEEDS_YOU",
    )
    .await;
    assert!(trace.to_string().contains("links_check_error"), "{trace}");
    for (target, expected) in [(original, "found"), (&fixed, "clean")] {
        let (_, res) = h.req(Method::POST, &run(&verify), input(target)).await;
        let trace = wait_workflow_status(
            &h,
            res["workflowRun"]["workflowRunId"].as_str().unwrap(),
            "SUCCEEDED",
        )
        .await;
        assert_eq!(
            serde_json::from_str::<Value>(trace["workflowRun"]["stateJson"].as_str().unwrap())
                .unwrap()["report"]["status"],
            expected,
            "{trace}"
        );
    }
    assert!(!log.exists());
    let extract = json!({"kind":"extract","stepName":"pick","sourceStateKey":"article","pointer":"/output","valueType":"string","outputKey":"body"});
    let mut review_extract = extract.clone();
    review_extract["sourceStateKey"] = json!("reviewed");
    let mut extracted = code.clone();
    extracted["sourceStateKey"] = json!("body");
    let turn = json!({"kind":"bot_turn","stepName":"answer","goalPrompt":"Reply","assigneeBotId":bot,"outputKey":"answer"});
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    h.server
        .set_test_workflow_step_runner(Some(std::sync::Arc::new(ScriptedWorkflowRunner {
            calls: std::sync::Arc::clone(&calls),
            responder: std::sync::Arc::new(|req| {
                if req.kind == af_desk_db::ModelHandoffKind::Review {
                    return Ok(
                        af_desk_server::workflow_runtime::WorkflowStepResult::review(
                            req.generation,
                            af_desk_db::ModelHandoffReviewVerdict::Pass,
                            "Reviewed link",
                            Vec::new(),
                            json!("https://fixed.invalid/"),
                        ),
                    );
                }
                Ok(af_desk_server::workflow_runtime::WorkflowStepResult::ai(
                    req.generation,
                    "Drafted link",
                    json!("https://fixed.invalid/"),
                ))
            }),
        })));
    respond(&fixed);
    for steps in [
        json!([review, review_extract, extracted]),
        json!([review, review_extract, extracted, turn]),
        json!([ai, code]),
        json!([ai, extract, extracted]),
        json!([ai, code, turn]),
    ] {
        let (st, res) = h
            .req(
                Method::POST,
                &trial,
                Some(json!({
                    "source":{"kind":"definition","steps":steps},
                    "initialState":{"input":fixed},
                    "stubs":{"draft":{"output":fixed},"review":{"output":fixed},"verify":stub}
                })),
            )
            .await;
        assert_eq!(st, StatusCode::ACCEPTED, "{res}");
        assert_eq!(res["trial"]["status"], "blocked", "{res}");
        assert_eq!(res["trial"]["reasonCode"], "E_POLICY_ASK_CEILING", "{res}");
        assert!(res["trial"]["verifiedTrialReceipt"].is_null());
        let first = steps[0]["stepName"].as_str().unwrap().to_owned();
        let live = create_delegate_workflow(&h, bot, steps).await;
        let (st, res) = h.req(Method::POST, &run(&live), input(&fixed)).await;
        assert_eq!(st, StatusCode::CREATED, "{res}");
        let rid = res["workflowRun"]["workflowRunId"].as_str().unwrap();
        if first == "review" {
            let hid = res["outcome"]["pendingHandoff"]["handoffId"]
                .as_str()
                .unwrap();
            let (st, queued) = h
                .req(
                    Method::POST,
                    &format!("/api/bots/workflows/{rid}/handoffs/{hid}/complete"),
                    Some(json!({"approved":true,"generation":1})),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{queued}");
            assert_eq!(queued["status"], "queued_for_review_execution");
        }
        let trace = wait_workflow_status(&h, rid, "NEEDS_YOU").await;
        assert!(
            trace.to_string().contains("E_POLICY_ASK_CEILING"),
            "{trace}"
        );
        assert_eq!(trace["workflowRun"]["taint"], 1);
        assert_eq!(trace["workflowRun"]["authorityCeiling"], 1);
        let mut sent = calls.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1, first);
        sent.clear();
    }
    h.server.set_test_workflow_step_runner(None);
    let (st, legacy) = h
        .req(
            Method::POST,
            &trial,
            Some(json!({
                "source":{"kind":"definition","steps":[review,write]},
                "initialState":{"input":fixed}
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{legacy}");
    assert_eq!(legacy["trial"]["status"], "passed", "{legacy}");
    assert_eq!(
        legacy["trial"]["verifiedTrialReceipt"]["evidence"]["taint"],
        0
    );
    for (steps, expected) in [
        (json!([review, review_extract, extracted]), "NEEDS_YOU"),
        (json!([review, write]), "SUCCEEDED"),
    ] {
        let live = create_delegate_workflow(&h, bot, steps).await;
        let started = db
            .start_bot_workflow_run_with_delegate_af(
                bot,
                &live,
                &json!({"initialState":{"input":fixed}}),
            )
            .unwrap();
        let rid = started["workflowRun"]["workflowRunId"].as_str().unwrap();
        let hid = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .unwrap();
        db.complete_workflow_handoff_and_advance_with_delegate_af(
            rid,
            hid,
            &json!({"approved":true,"output":fixed}),
        )
        .unwrap();
        let trace = db.list_workflow_steps(rid).unwrap();
        assert_eq!(trace["workflowRun"]["status"], expected, "{trace}");
        if expected == "NEEDS_YOU" {
            assert!(
                trace.to_string().contains("E_POLICY_ASK_CEILING"),
                "{trace}"
            );
            assert_eq!(trace["workflowRun"]["taint"], 1);
            assert_eq!(trace["workflowRun"]["authorityCeiling"], 1);
        } else {
            assert_eq!(trace["workflowRun"]["taint"], 0);
            assert_eq!(
                fs::read_to_string(
                    h.data_dir
                        .join("bots")
                        .join(bot)
                        .join("workspace/checked.md")
                )
                .unwrap(),
                fixed
            );
        }
    }
    let count = || {
        fs::read_to_string(&log)
            .unwrap_or_default()
            .matches("Repair only the broken")
            .count()
    };
    let partial = format!("{fixed} {original}");
    let tampered = format!("{} {fixed}", fixed.replace("invalid/", "invalid/other"));
    let (st, res) = h.req(Method::POST, &trial, Some(json!({
        "source":{"kind":"definition","steps":[repair]},
        "initialState":{"input":format!("{original} {original}")},
        "stubs":{"repair":{
            "statuses":{"https://broken.invalid/":404,"https://fixed.invalid/":200,"https://fixed.invalid/other":200},
            "attempts":[partial,tampered]
        }}
    }))).await;
    assert_eq!(st, StatusCode::ACCEPTED, "{res}");
    assert_eq!(res["trial"]["reasonCode"], "invariant_violation", "{res}");
    assert!(res["trial"]["verifiedTrialReceipt"].is_null());
    respond(&tampered);
    let before = count();
    let (st, res) = h.req(Method::POST, &run(&wid), input(&partial)).await;
    assert_eq!(st, StatusCode::CREATED, "{res}");
    let rid = res["workflowRun"]["workflowRunId"].as_str().unwrap();
    let trace = wait_workflow_status(&h, rid, "NEEDS_YOU").await;
    assert!(trace.to_string().contains("invariant_violation"), "{trace}");
    assert_eq!(count(), before + 1);
    for (proposal, reason, attempts) in [
        ("Read", "invariant_violation", 1),
        (
            r#"<a href="https://fixed.invalid/">Changed</a>"#,
            "invariant_violation",
            1,
        ),
        (original, "attempt_limit", 3),
    ] {
        respond(proposal);
        let before = count();
        let (_, res) = h.req(Method::POST, &run(&wid), input(original)).await;
        let rid = res["workflowRun"]["workflowRunId"].as_str().unwrap();
        let trace = wait_workflow_status(&h, rid, "NEEDS_YOU").await;
        assert!(trace.to_string().contains(reason), "{trace}");
        assert_eq!(count() - before, attempts);
        let recorded: i64 = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT SUM(llm_calls) FROM workflow_step_executions WHERE workflow_run_id=?1",
                    [rid],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(recorded, attempts as i64);
        let downstream:i64=db.with_conn(|c|Ok(c.query_row("SELECT (SELECT COUNT(*) FROM workflow_step_executions WHERE workflow_run_id=?1 AND step_index>0)+(SELECT COUNT(*) FROM workflow_handoffs WHERE workflow_run_id=?1 AND step_index>0)",[rid],|r|r.get(0))?)).unwrap();
        assert_eq!(downstream, 0);
    }
    let mut selected = repair.clone();
    selected["sourceStateKey"] = json!("article");
    let clean = create_delegate_workflow(&h, bot, json!([selected])).await;
    let before = count();
    let (_, res) = h
        .req(
            Method::POST,
            &run(&clean),
            Some(json!({"initialState":{"article":fixed,"input":original}})),
        )
        .await;
    wait_workflow_status(
        &h,
        res["workflowRun"]["workflowRunId"].as_str().unwrap(),
        "SUCCEEDED",
    )
    .await;
    assert_eq!(count(), before);
    let single = create_delegate_workflow(&h, bot, json!([repair])).await;
    for (size, padding) in [(8000, "\""), (8192, "\""), (8192, "\u{1}"), (8193, "\"")] {
        let mut body = format!("<p>Data: see {fixed}</p>");
        body.push_str(&padding.repeat(size - body.len()));
        let (st, res) = h
            .req(
                Method::POST,
                &trial,
                Some(json!({
                    "source":{"kind":"definition","steps":[repair]},
                    "initialState":{"input":body},"stubs":{"repair":stub}
                })),
            )
            .await;
        assert_eq!(st, StatusCode::ACCEPTED, "{res}");
        let (st, live) = h.req(Method::POST, &run(&single), input(&body)).await;
        assert_eq!(st, StatusCode::CREATED, "{live}");
        let rid = live["workflowRun"]["workflowRunId"].as_str().unwrap();
        if size <= 8192 {
            assert_eq!(res["trial"]["status"], "passed", "{size} {res}");
            assert_eq!(res["trial"]["steps"][0]["output"]["output"], body);
            let trace = wait_workflow_status(&h, rid, "SUCCEEDED").await;
            let state: Value =
                serde_json::from_str(trace["workflowRun"]["stateJson"].as_str().unwrap()).unwrap();
            assert_eq!(state["fixed"], body);
        } else {
            assert_eq!(res["trial"]["reasonCode"], "links_check_error");
            assert!(res["trial"]["verifiedTrialReceipt"].is_null());
            let trace = wait_workflow_status(&h, rid, "NEEDS_YOU").await;
            assert!(trace.to_string().contains("links_check_error"), "{trace}");
        }
        assert_eq!(count(), before);
    }
    let mut large = String::new();
    for i in 0..16 {
        large.push_str(&format!(
            "[{i}](https://broken.invalid/{i}/{}) ",
            "x".repeat(410)
        ));
    }
    large.push_str(&"y".repeat(7215 - large.len()));
    respond(&large);
    let (_, res) = h.req(Method::POST, &run(&wid), input(&large)).await;
    let trace = wait_workflow_status(
        &h,
        res["workflowRun"]["workflowRunId"].as_str().unwrap(),
        "NEEDS_YOU",
    )
    .await;
    assert!(trace.to_string().contains("attempt_limit"), "{trace}");
    assert_eq!(count() - before, 3);
    let prompts = fs::read_to_string(&log).unwrap();
    assert_eq!(prompts.matches(&large).count(), 3);
    fs::write(&reply,json!({"type":"result","subtype":"success","result":"not valid JSON","usage":{"input_tokens":10,"output_tokens":4}}).to_string()+"\n").unwrap();
    let (_, res) = h.req(Method::POST, &run(&single), input(original)).await;
    let trace = wait_workflow_status(
        &h,
        res["workflowRun"]["workflowRunId"].as_str().unwrap(),
        "NEEDS_YOU",
    )
    .await;
    assert!(trace.to_string().contains("invariant_violation"), "{trace}");
    assert_eq!(count() - before, 4);
    respond(&fixed);
    let (_, res) = h.req(Method::POST, &run(&single), input(original)).await;
    let trace = wait_workflow_status(
        &h,
        res["workflowRun"]["workflowRunId"].as_str().unwrap(),
        "SUCCEEDED",
    )
    .await;
    assert_eq!(
        serde_json::from_str::<Value>(trace["workflowRun"]["stateJson"].as_str().unwrap()).unwrap()
            ["fixed"],
        fixed,
        "{trace}"
    );
    respond(original);
    for estop in [false, true] {
        let before = count();
        fs::write(&hold, "wait").unwrap();
        let (_, res) = h.req(Method::POST, &run(&wid), input(original)).await;
        let rid = res["workflowRun"]["workflowRunId"].as_str().unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while count() == before {
            assert!(Instant::now() < until);
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        if estop {
            let (st, res) = h
                .req(
                    Method::POST,
                    "/api/bots/estop",
                    Some(json!({"enabled":true})),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{res}");
        } else {
            db.cancel_workflow_run(rid).unwrap();
        }
        fs::remove_file(&hold).unwrap();
        loop {
            let active:bool=db.with_conn(|c|Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM workflow_model_handoff_claims WHERE workflow_run_id=?1 AND status='claimed')",[rid],|row|row.get(0))?)).unwrap();
            if !active {
                break;
            }
            assert!(Instant::now() < until);
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(count(), before + 1);
        if estop {
            wait_workflow_status(&h, rid, "NEEDS_YOU").await;
        }
    }
    h.shutdown().await;
}

#[cfg(feature = "test-support")]
mod u18_pr7 {
    include!("s8_bundle_2/personal_reply_fixture.rs");

    async fn approve_action(port: u16, env: &SeededEnv, body: &str) -> Value {
        let channel = body == "channel";
        let payload = if channel {
            json!({"workspaceId":"T_WS1","channelId":"C_REPLY","threadTs":"1700000600.000100","botId":"B_BOT1","text":body})
        } else {
            json!({"to":["alice@example.com"],"subject":"Report","body":body,"replyToMessageId":"orig-99","threadId":"thread-99"})
        };
        let (st,draft)=owner_req(port,"POST","/api/personal-connections/reply-drafts",Some(json!({
            "connectionId":if channel{&env.slack_conn_id}else{&env.gmail_conn_1},"botId":env.bot_id,"conversationId":env.conversation_id,
            "actionKind":if channel{"channel.send"}else{"mail.send"},"payload":payload
        }))).await;
        assert_eq!(st, StatusCode::CREATED, "{draft}");
        let id = draft["draft"]["draftId"].as_str().unwrap();
        let (st, req) = owner_req(
            port,
            "POST",
            &format!("/api/personal-connections/reply-drafts/{id}/request-send"),
            Some(json!({"deviceScope":"local_only"})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{req}");
        let action = &req["action"];
        let mut proof = bound_proof(action);
        let aid = action["actionId"].as_str().unwrap();
        let (st, res) = owner_req(
            port,
            "POST",
            &format!("/api/personal-connections/actions/{aid}/approve"),
            Some(proof.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{res}");
        proof["actionId"] = json!(aid);
        proof["approved"] = json!(true);
        proof
    }

    #[tokio::test]
    async fn content_target_single_consumption_and_lost_response() {
        let provider = SyntheticProvider::start(ProviderMode::Normal).await;
        let h = TestHarness::start("workflow-send").await;
        let port = h.port();
        let env = seed_env(&h, provider.addr).await;
        let bot = &env.bot_id;
        assert_ne!(env.gmail_conn_1, env.gmail_conn_2);
        grant_send(
            port,
            &env.gmail_conn_1,
            bot,
            &env.conversation_id,
            "mail.send",
        )
        .await;
        grant_send(
            port,
            &env.slack_conn_id,
            bot,
            &env.conversation_id,
            "channel.send",
        )
        .await;
        let db = h.db();
        let path = format!("/api/bots/{bot}/workflows");
        let trials = format!("/api/bots/{bot}/workflow-trials");
        let ask = json!({"stepName":"approve","kind":"ask_owner","question":"send?","outputKey":"approval"});
        let send = json!({"kind":"effect_send","stepName":"send-mail","effectKind":"mail.send","connectionId":env.gmail_conn_1,"contentStateKey":"body","targetStateKey":"recipient","approvalStateKey":"approval","outputKey":"receipt"});
        for steps in [json!([send]), json!([ask, send, send])] {
            let (st, v) = owner_req(
                port,
                "POST",
                &path,
                Some(json!({"name":"invalid","trigger":{"type":"manual"},"steps":steps})),
            )
            .await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "{v}");
            assert_eq!(v["error"]["code"], "invalid_workflow_definition");
            let (st, v) = owner_req(
                port,
                "POST",
                &trials,
                Some(json!({"source":{"kind":"definition","steps":steps}})),
            )
            .await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "{v}");
            assert_eq!(v["error"]["code"], "invalid_workflow_definition");
        }
        for (kind, target, body) in [
            ("mail.send", "a@x.com,b@x.com", "report".to_string()),
            ("mail.send", "alice@example.com", "x".repeat(32_769)),
            ("channel.send", "C_REPLY", "x".repeat(16_385)),
            ("channel.send", "C bad", "report".to_string()),
            ("mail.send", "alice@example.com", "a\0b".to_string()),
        ] {
            let mut step = send.clone();
            step["effectKind"] = json!(kind);
            if kind == "channel.send" {
                step["connectionId"] = json!(env.slack_conn_id);
            }
            let init = json!({"body":body,"recipient":target});
            let steps = json!([ask, step]);
            let (st, v) = owner_req(
                port,
                "POST",
                &trials,
                Some(json!({"source":{"kind":"definition","steps":steps},"initialState":init})),
            )
            .await;
            assert_eq!(st, StatusCode::ACCEPTED, "{v}");
            assert_eq!(v["trial"]["status"], "blocked", "{v}");
            assert!(v["trial"]["verifiedTrialReceipt"].is_null());
            assert_eq!(v["trial"]["effects"], json!([]));
            let def = db
                .create_bot_workflow_definition(
                    bot,
                    &json!({"name":"denied","trigger":{"type":"manual"},"steps":steps}),
                )
                .unwrap();
            let start = db
                .start_bot_workflow_run_with_delegate_af(
                    bot,
                    def["workflowId"].as_str().unwrap(),
                    &json!({"initialState":init}),
                )
                .unwrap();
            let rid = start["workflowRun"]["workflowRunId"].as_str().unwrap();
            let hid = start["outcome"]["pendingHandoff"]["handoffId"]
                .as_str()
                .unwrap();
            assert!(db.list_workflow_steps(rid).unwrap()["handoffs"][0]["goal"]["send"].is_null());
            let result = db
                .complete_workflow_handoff_and_advance(rid, hid, &json!({"approved":true}))
                .unwrap();
            assert_eq!(result["workflowRun"]["status"], "NEEDS_YOU");
            assert!(db.take_workflow_send(rid, hid).unwrap().is_none());
            assert_eq!(provider.total_writes(), 0);
        }
        let mut used = Value::Null;
        for (case, expected) in [
            ("body", 0),
            ("recipient", 0),
            ("taint", 0),
            ("success", 1),
            ("repeat", 1),
            ("channel", 2),
            ("uncertain", 3),
        ] {
            let normalized = matches!(case, "success" | "repeat");
            let body = if normalized { "a\r\nb" } else { case };
            let recipient = if normalized {
                "Alice@Example.com"
            } else {
                "alice@example.com"
            };
            let init = json!({"body":body,"recipient":recipient,"change":{"body":"Body","recipient":"Alice@example.com"}});
            let mut steps = vec![ask.clone()];
            if matches!(case, "body" | "recipient") {
                steps.push(json!({"stepName":"change","kind":"extract","sourceStateKey":"change","pointer":format!("/{case}"),"valueType":"string","outputKey":case}));
            }
            let mut effect = send.clone();
            if case == "channel" {
                effect["effectKind"] = json!("channel.send");
                effect["connectionId"] = json!(env.slack_conn_id);
                effect.as_object_mut().unwrap().remove("targetStateKey");
                effect["targetRef"] = json!("C_REPLY");
            }
            steps.push(effect);
            steps.push(json!({"kind":"check","stepName":"verify_receipt","predicate":{"stateKey":"receipt","op":"exists"}}));
            let before = provider.total_writes();
            let mut trial_steps = steps.clone();
            if case == "taint" {
                trial_steps.insert(0,json!({"kind":"review","goalPrompt":"review","stepName":"review","outputKey":"reviewed"}));
            }
            let (st, v) = owner_req(
                port,
                "POST",
                &trials,
                Some(
                    json!({"source":{"kind":"definition","steps":trial_steps},"initialState":init}),
                ),
            )
            .await;
            assert_eq!(st, StatusCode::ACCEPTED, "{case} {v}");
            let trial = &v["trial"];
            if matches!(case, "body" | "recipient" | "taint") {
                assert_eq!(trial["status"], "blocked", "{case} {v}");
                assert!(trial["verifiedTrialReceipt"].is_null());
                assert_eq!(trial["effects"], json!([]));
            } else {
                assert_eq!(trial["status"], "passed", "{v}");
                assert_eq!(trial["effects"][0]["dispatchable"], false);
                assert_eq!(
                    trial["effects"][0]["payloadSha256"],
                    super::sha256_lower_hex(body.replace("\r\n", "\n").as_bytes())
                );
                assert!(!trial["effects"].to_string().contains("alice@"));
            }
            assert_eq!(provider.total_writes(), before);
            let (st, v) = owner_req(
                port,
                "POST",
                &path,
                Some(json!({"name":case,"trigger":{"type":"manual"},"steps":steps})),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{v}");
            let wid = v["workflow"]["workflowId"].as_str().unwrap();
            let (st, v) = owner_req(
                port,
                "POST",
                &format!("{path}/{wid}/run"),
                Some(json!({"initialState":init,"taint":i64::from(case=="taint")})),
            )
            .await;
            assert_eq!(st, StatusCode::CREATED, "{v}");
            let rid = v["workflowRun"]["workflowRunId"].as_str().unwrap();
            let trace = db.list_workflow_steps(rid).unwrap();
            let handoff = &trace["handoffs"][0];
            let hid = handoff["handoffId"].as_str().unwrap();
            let bound = &handoff["goal"]["send"];
            assert_eq!(
                bound["contentSha256"],
                super::sha256_lower_hex(body.replace("\r\n", "\n").as_bytes())
            );
            assert_eq!(
                bound["targetRef"],
                if case == "channel" {
                    "C_REPLY"
                } else {
                    "alice@example.com"
                }
            );
            let mut proof = if case == "repeat" {
                used.clone()
            } else {
                approve_action(port, &env, body).await
            };
            proof["send"] = bound.clone();
            if case == "success" {
                used = proof.clone();
            }
            if case == "uncertain" {
                provider.set_mode(ProviderMode::DropAfterWrite);
            }
            let complete =
                format!("/api/bots/workflows/{rid}/handoffs/{hid}/complete?includeDelegation=1");
            let (st, v) = owner_req(port, "POST", &complete, Some(proof.clone())).await;
            assert_eq!(st, StatusCode::OK, "{case} {v}");
            let status = if matches!(case, "success" | "channel") {
                "SUCCEEDED"
            } else {
                "NEEDS_YOU"
            };
            assert_eq!(v["workflowRun"]["status"], status, "{case} {v}");
            if case == "uncertain" {
                assert!(v.to_string().contains("outcome_uncertain"), "{v}");
            }
            if case == "taint" {
                assert!(v.to_string().contains("E_POLICY_ASK_CEILING"), "{v}");
            }
            assert_eq!(provider.total_writes(), expected, "{case} {v}");
            let (st, _) = owner_req(port, "POST", &complete, Some(proof.clone())).await;
            assert!(!st.is_success());
            let aid = proof["actionId"].as_str().unwrap();
            let (st, v) = owner_req(
                port,
                "POST",
                &format!("/api/personal-connections/actions/{aid}/execute"),
                Some(bound_proof(&proof)),
            )
            .await;
            assert!(!st.is_success(), "{case} {v}");
            assert_eq!(provider.total_writes(), expected);
            if case == "uncertain" {
                db.start_personal_workflow_server().unwrap();
                assert_eq!(
                    db.list_workflow_steps(rid).unwrap()["workflowRun"]["status"],
                    "NEEDS_YOU"
                );
                assert!(db.take_workflow_send(rid, hid).unwrap().is_none());
            }
        }
        assert_eq!(provider.gmail_writes(), 2);
        assert_eq!(provider.slack_writes(), 1);
        assert_eq!(provider.lookups(), 0);
        {
            let records = provider.records.lock().unwrap();
            let mail = &records.gmail_sends[0];
            assert_eq!(mail.effect_id, used["effectId"]);
            assert_eq!(mail.auth, "Bearer gmail-token-acct-1");
            assert_eq!(mail.thread_id.as_deref(), Some("thread-99"));
            assert!(mail.raw_mime.contains("To: alice@example.com"));
            assert_eq!(records.slack_sends[0].raw_payload["channel"], "C_REPLY");
        }
        h.shutdown().await;
        provider.stop();
    }

    #[tokio::test]
    async fn dispatch_guards_and_durable_outcome_before_continuation() {
        use af_desk_db::personal_connections::actions::{
            ClaimPersonalActionInput, FinalizePersonalActionInput, PersonalActionActor,
            PersonalActionActorKind, PersonalActionOutcome,
        };
        let provider = SyntheticProvider::start(ProviderMode::Normal).await;
        let h = TestHarness::start("workflow-send-stops").await;
        let env = seed_env(&h, provider.addr).await;
        let bot = &env.bot_id;
        grant_send(
            h.port(),
            &env.gmail_conn_1,
            bot,
            &env.conversation_id,
            "mail.send",
        )
        .await;
        let db = h.db();
        let (owner, _) = db.personal_install_owner(false).unwrap().unwrap();
        let actor = PersonalActionActor {
            kind: PersonalActionActorKind::LocalOwner,
            actor: "desktop_owner:local-human".into(),
            device_id: "desktop_owner:local-human".into(),
        };
        let boot: String = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT boot FROM personal_workflow_server WHERE singleton=1",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        for case in ["cancel", "expiry", "edit", "late", "after", "estop"] {
            let mut proof = approve_action(h.port(), &env, case).await;
            let def=db.create_bot_workflow_definition(bot,&json!({"name":case,"trigger":{"type":"manual"},"steps":[
                {"kind":"ask_owner","stepName":"approval","outputKey":"approval","question":"send?","deadlineMs":if case=="expiry"{2000}else{60000}},
                {"kind":"effect_send","stepName":"send","effectKind":"mail.send","connectionId":env.gmail_conn_1,"contentStateKey":"body","targetRef":"alice@example.com","approvalStateKey":"approval","outputKey":"receipt"},
                {"kind":"check","stepName":"after","predicate":{"stateKey":"receipt","op":"exists"}}
            ]})).unwrap();
            let wid = def["workflowId"].as_str().unwrap();
            let start = db
                .start_bot_workflow_run_with_delegate_af(
                    bot,
                    wid,
                    &json!({"initialState":{"body":case}}),
                )
                .unwrap();
            let rid = start["workflowRun"]["workflowRunId"].as_str().unwrap();
            let hid = start["outcome"]["pendingHandoff"]["handoffId"]
                .as_str()
                .unwrap();
            proof["send"] =
                db.list_workflow_steps(rid).unwrap()["handoffs"][0]["goal"]["send"].clone();
            db.complete_workflow_handoff_and_advance(rid, hid, &proof)
                .unwrap();
            let send = db.take_workflow_send(rid, hid).unwrap().unwrap();
            let lease = send.lease_id;
            let aid = send.action_id;
            db.claim_personal_action_lease(
                ClaimPersonalActionInput {
                    owner: owner.clone(),
                    actor: actor.clone(),
                    boot_id: boot.clone(),
                    lease_id: lease.clone(),
                    action_id: aid.clone(),
                    approval_id: send.approval_id,
                    canonical_payload_sha256: send.canonical_payload_sha256,
                    permission_version: send.permission_version,
                    effect_id: send.effect_id,
                },
                |_| false,
            )
            .unwrap();
            let edit = || {
                db.update_bot_workflow_definition(bot, wid, &json!({"name":"changed"}))
                    .unwrap()
            };
            match case {
                "cancel" => {
                    db.cancel_workflow_run(rid).unwrap();
                }
                "edit" => {
                    edit();
                }
                "expiry" => tokio::time::sleep(std::time::Duration::from_millis(2050)).await,
                "estop" => {
                    db.set_estop(true).unwrap();
                }
                _ => {}
            }
            let validation =
                db.revalidate_and_mark_dispatch_attempted(&owner, &actor, &boot, &aid, &lease);
            let success = matches!(case, "late" | "after");
            if success {
                validation.unwrap();
                if case == "late" {
                    db.cancel_workflow_run(rid).unwrap();
                } else {
                    edit();
                }
                db.finalize_personal_action_outcome(FinalizePersonalActionInput {
                    owner: &owner,
                    actor: &actor,
                    action_id: &aid,
                    lease_id: &lease,
                    outcome: PersonalActionOutcome::Succeeded,
                    outcome_code: "sent",
                    external_ref: None,
                    external_link: None,
                    confirmed_start: None,
                    confirmed_end: None,
                })
                .unwrap();
            } else {
                assert!(validation.is_err(), "{case}");
                let clean:bool=db.with_conn(|c|Ok(c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM personal_action_approvals p JOIN personal_action_audit a USING(action_id)
                     WHERE p.action_id=?1 AND p.payload_json IS NULL AND p.state='failed_confirmed'
                       AND p.dispatch_attempted_at IS NULL AND a.event_kind='failed_confirmed' AND a.outcome_code=p.outcome_code)",
                    [&aid],|row|row.get(0))?)).unwrap();
                assert!(clean, "{case}");
            }
            let result = db.finish_workflow_send(rid, &lease);
            if case == "after" {
                assert!(matches!(
                    result,
                    Err(af_desk_db::DbError::Conflict {
                        code: "handoff_stale_step",
                        ..
                    })
                ));
            } else {
                result.unwrap();
            }
            let trace = db.list_workflow_steps(rid).unwrap();
            assert_eq!(
                trace["workflowRun"]["status"],
                if matches!(case, "cancel" | "late") {
                    "CANCELLED"
                } else {
                    "NEEDS_YOU"
                },
                "{case}"
            );
            let (closed,output,after):(bool,String,i64)=db.with_conn(|c|Ok(c.query_row(
                "SELECT w.closed,x.output_json,(SELECT COUNT(*) FROM workflow_step_executions WHERE workflow_run_id=w.run_id AND step_index>1)
                 FROM workflow_send_approvals w JOIN workflow_step_executions x ON x.workflow_run_id=w.run_id AND x.step_index=w.step_index
                 WHERE w.lease_id=?1",[&lease],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?)))?)).unwrap();
            assert!(closed, "{case}");
            assert_eq!(after, 0);
            assert_eq!(
                serde_json::from_str::<Value>(&output).unwrap()["status"],
                if success {
                    "succeeded"
                } else {
                    "failed_confirmed"
                },
                "{case}"
            );
            assert!(db.take_workflow_send(rid, hid).unwrap().is_none());
            assert_eq!(provider.total_writes(), 0);
        }
        h.shutdown().await;
        provider.stop();
    }
}

#[cfg(unix)]
fn verify_parallel_budget_and_sibling_stop(step: &Value) {
    use af_desk_server::workflow_trial::{TrialModel, TrialRunInput, run_trial};
    use std::sync::{OnceLock, atomic::AtomicBool};

    struct Probe {
        budget: OnceLock<Duration>,
        stopped: AtomicBool,
        panic_worker: bool,
    }

    impl TrialModel for Probe {
        fn context(&mut self, _: i64, _: &'static str) {}
        fn assisted(&self) -> bool {
            false
        }
        fn check(&self) -> Result<(), &'static str> {
            Ok(())
        }
        fn invoke(
            &self,
            _: usize,
            step: &Value,
            _: Value,
            remaining: Duration,
            failed: Option<&AtomicBool>,
        ) -> Result<(Value, String, i64), &'static str> {
            let limit = Instant::now() + Duration::from_secs(5);
            if step["outputKey"] == "left" {
                self.budget.set(remaining).unwrap();
                let failed = failed.unwrap();
                while !failed.load(Ordering::Acquire) && Instant::now() < limit {
                    std::thread::sleep(Duration::from_millis(1));
                }
                self.stopped
                    .store(failed.load(Ordering::Acquire), Ordering::Release);
                return Err("parallel_stopped");
            }
            while self.budget.get().is_none() && Instant::now() < limit {
                std::thread::sleep(Duration::from_millis(1));
            }
            if self.panic_worker {
                panic!("branch panic fixture");
            }
            Err("workflow_invalid_output")
        }
    }
    for (wall, expected, panic_worker) in [(600, 300, false), (60, 60, true)] {
        let probe = Probe {
            budget: OnceLock::new(),
            stopped: AtomicBool::new(false),
            panic_worker,
        };
        let input = TrialRunInput {
            workspace_root: None,
            protected_login_dirs: Vec::new(),
            definition: json!({"trigger":{"type":"manual"},"steps":[step]}),
            locked_spec: json!({"limits":{"wallMs":wall*1000}}),
            initial_state: Default::default(),
            stubs: Default::default(),
        };
        let output = run_trial(input, &probe, None);
        let budget = *probe.budget.get().unwrap();
        assert!(
            (Duration::from_secs(expected - 5)..=Duration::from_secs(expected)).contains(&budget),
            "unexpected parallel budget {budget:?}"
        );
        assert!(
            probe.stopped.load(Ordering::Acquire),
            "sibling missed branch failure"
        );
        let reason = if panic_worker {
            "parallel_unavailable"
        } else {
            "workflow_invalid_output"
        };
        assert_eq!(output.reason_code.as_deref(), Some(reason));
        assert!(output.receipt_verdict.is_none());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn u18_pr8_parallel_atomic_join() {
    let h = TestHarness::start("u18-pr8", HostMode::Normal).await;
    let db = h.open_db();
    let owner = "bot-pr8-owner";
    let worker = "bot-pr8-worker";
    for (id, level) in [(owner, 3), (worker, 0)] {
        db.create_bot(&json!({"botId":id,"slug":id,"displayName":id,"role":"assistant","agentHarness":"claude","autonomyLevel":level})).unwrap();
    }
    let trial = format!("/api/bots/{owner}/workflow-trials");
    let defs = format!("/api/bots/{owner}/workflows");
    let x = json!({"kind":"extract","stepName":"first","sourceStateKey":"seed","pointer":"/value","valueType":"string","outputKey":"first"});
    let q = json!({"kind":"tabular_query","stepName":"count","inputFormat":"csv","sourceStateKey":"csv","sql":"SELECT COUNT(*) AS cnt FROM rows","outputKey":"count"});
    let pair = |a: &Value, b: &Value| json!({"kind":"parallel","stepName":"join","branches":[{"steps":[a]},{"steps":[b]}]});
    let pure = pair(&x, &q);
    let initial = json!({"seed":{"value":"ok"},"csv":"id\n1\n2\n"});
    let check = json!({"kind":"check","stepName":"after","predicate":{"stateKey":"first","op":"equals","expected":"ok"}});
    let start = |state: &Value| json!({"dryRun":false,"initialState":state});
    let mut invalid = vec![json!([pair(&x, &x)]), json!([x, pure]), json!([pure, q])];
    for key in ["lastHandoffOutput", "botRunId", " first "] {
        let mut bad = pure.clone();
        bad["branches"][0]["steps"][0]["outputKey"] = json!(key);
        invalid.push(json!([bad]));
    }
    let distinct = |i: usize| {
        let mut child = x.clone();
        child["outputKey"] = json!(format!("out{i}"));
        child
    };
    let five: Vec<_> = (0..5).map(|i| json!({"steps":[distinct(i)]})).collect();
    let nine: Vec<_> = (0..9).map(distinct).collect();
    for lanes in [
        json!([]),
        json!([{"steps":[x]}]),
        json!([{"steps":[]},{"steps":[x]}]),
        json!(five),
        json!([{"steps":nine},{"steps":[q]}]),
    ] {
        invalid.push(json!([{"kind":"parallel","stepName":"bad","branches":lanes}]));
    }
    let ask = json!({"kind":"ask_owner","question":"Approve?","stepName":"approve","outputKey":"approval"});
    let send = json!({"kind":"effect_send","stepName":"send","effectKind":"mail.send","targetRef":"test@example.com","connectionId":"connection","contentStateKey":"body","approvalStateKey":"approval","outputKey":"sent"});
    let write = json!({"kind":"file","stepName":"write","mode":"write","relPath":"no.txt","contentFromStateKey":"first","outputKey":"written"});
    invalid.push(json!([ask, pure, send]));
    for forbidden in [
        pure.clone(),
        ask,
        send,
        write.clone(),
        check.clone(),
        json!({"kind":"delegate_af","stepName":"delegate","repoId":"repo","taskSummary":"task","outputKey":"out"}),
        json!({"kind":"code","stepName":"links","commandId":"links.check","outputKey":"out"}),
        json!({"kind":"bounded_repair","stepName":"repair","outputKey":"out"}),
    ] {
        invalid.push(json!([pair(&forbidden, &x)]));
    }
    for steps in invalid {
        let (st, v) = h
            .req(
                Method::POST,
                &defs,
                Some(json!({"name":"Bad","trigger":{"type":"manual"},"steps":steps})),
            )
            .await;
        assert_eq!(
            v["error"]["code"], "invalid_workflow_definition",
            "{steps} {st} {v}"
        );
    }
    let steps = json!([pure, check]);
    let wf = create_delegate_workflow(&h, owner, steps.clone()).await;
    let run = format!("{defs}/{wf}/run");
    let mut collision = initial.clone();
    collision["count"] = json!(9);
    for (path, body) in [
        (&run, start(&collision)),
        (
            &trial,
            json!({"source":{"kind":"definition","steps":steps},"initialState":collision}),
        ),
    ] {
        let (st, v) = h.req(Method::POST, path, Some(body)).await;
        assert!(st.is_client_error(), "{st} {v}");
    }
    for (init, end, trial_end) in [
        (&initial, "SUCCEEDED", "passed"),
        (&json!({"seed":{"value":"ok"}}), "FAILED", "failed"),
    ] {
        let (_, v) = h
            .req(
                Method::POST,
                &trial,
                Some(json!({"source":{"kind":"definition","steps":steps},"initialState":init})),
            )
            .await;
        assert_eq!(v["trial"]["status"], trial_end, "{v}");
        if trial_end == "failed" {
            assert_eq!(
                v["trial"]["reasonCode"], "E_TABULAR_CSV_STRING_REQUIRED",
                "{v}"
            );
        }
        assert_eq!(v["trial"]["usage"]["modelCalls"], 0);
        let (st, v) = h.req(Method::POST, &run, Some(start(init))).await;
        assert_eq!(st, StatusCode::CREATED, "{v}");
        let trace =
            wait_workflow_status(&h, v["workflowRun"]["workflowRunId"].as_str().unwrap(), end)
                .await;
        let row = &trace["workflowRun"];
        let state: Value = serde_json::from_str(row["stateJson"].as_str().unwrap()).unwrap();
        assert_eq!(row["taint"], 0);
        assert_eq!(row["authorityCeiling"], 3);
        assert_eq!(trace["steps"][0]["kind"], "parallel");
        if end == "SUCCEEDED" {
            assert_eq!(state["first"], "ok");
            assert!(state.get("count").is_some());
            assert_eq!(row["completedSteps"], 2);
        } else {
            assert_eq!(state, *init);
            assert_eq!(row["completedSteps"], 0);
            let records = trace["steps"].as_array().unwrap();
            assert!(records.iter().all(|r| r["stepIndex"] == 0));
            assert_eq!(
                records.iter().filter(|r| r["status"] == "failed").count(),
                1
            );
            assert!(records.iter().all(|r| r["status"] != "succeeded"));
        }
    }
    let (st, pending) = h
        .req(
            Method::POST,
            &trial,
            Some(json!({
                "runImmediately":false,
                "source":{"kind":"definition","steps":steps},
                "initialState":initial,
                "lockedSpec":{"schema":1,"allowedToolIds":["data.compute"]}
            })),
        )
        .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{pending}");
    let pending = &pending["trial"];
    let id = pending["trialId"].as_str().unwrap();
    let meta = db.get_workflow_trial_meta(owner, id).unwrap();
    db.begin_workflow_trial_confirm(
        owner,
        id,
        meta.revision,
        pending["lockedSpecSha256"].as_str().unwrap(),
        &meta.tools_sha256,
        None,
        None,
    )
    .unwrap();
    let wall: i64 = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT deadline_at-updated_at FROM workflow_trials WHERE trial_id=?1",
                [id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(wall, 25_000);
    db.cancel_workflow_trial(owner, id, &meta.tools_sha256)
        .unwrap();
    let fake = h.root.join("join-turn");
    let log = h.root.join("lanes");
    let hold = h.root.join("hold");
    fs::write(&fake,format!(r#"#!/bin/sh
set -eu
cat >/dev/null
echo "$PWD" >> '{}'
n=0
while [ "$(wc -l < '{}')" -lt 2 ] || [ -f '{}' ]; do
    n=$((n+1))
    [ "$n" -lt 300 ] || exit 72
    sleep 0.03
done
printf '%s\n' '{{"type":"result","subtype":"success","result":"{{\"ok\":true}}","usage":{{"input_tokens":10,"output_tokens":4}}}}'
"#,log.display(),log.display(),hold.display())).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    h.server.set_test_provider_bin(Some(fake));
    let turn = |id: &str, key: &str| json!({"kind":"bot_turn","stepName":key,"assigneeBotId":id,"goalPrompt":"Answer ok","inputStateKeys":[],"outputKey":key});
    let mut model = pair(&turn(owner, "left"), &turn(worker, "right"));
    model["branches"][0]["steps"].as_array_mut().unwrap().push(json!({"kind":"extract","stepName":"read","sourceStateKey":"left","pointer":"/ok","valueType":"boolean","outputKey":"answer"}));
    verify_parallel_budget_and_sibling_stop(&model);
    for lock in [
        json!({"schema":1,"allowedToolIds":["data.compute"]}),
        json!({"schema":1,"allowedToolIds":["data.compute","model.bot_turn"],"forbiddenEffects":["model_call"]}),
    ] {
        let (st, v) = h
            .req(
                Method::POST,
                &trial,
                Some(json!({"source":{"kind":"definition","steps":[model]},"lockedSpec":lock})),
            )
            .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    }
    assert!(!log.exists());
    let (_, v) = h
        .req(
            Method::POST,
            &trial,
            Some(json!({"source":{"kind":"definition","steps":[model]}})),
        )
        .await;
    let out = &v["trial"];
    assert_eq!(out["status"], "passed", "{v}");
    assert_eq!(out["usage"]["modelCalls"], 2);
    let ids = &out["steps"][0]["output"]["sessionIds"];
    assert_ne!(ids[0], ids[1]);
    let evidence = &out["verifiedTrialReceipt"]["evidence"];
    assert_eq!(evidence["taint"], 1);
    assert_eq!(evidence["authorityCeiling"], 0);
    let mut isolated = model.clone();
    isolated["branches"][0]["steps"][1]["sourceStateKey"] = json!("right");
    let (_, failed) = h
        .req(
            Method::POST,
            &trial,
            Some(json!({"source":{"kind":"definition","steps":[isolated]}})),
        )
        .await;
    assert_eq!(
        failed["trial"]["reasonCode"], "E_EXTRACT_SOURCE_MISSING",
        "{failed}"
    );
    assert!(failed["trial"]["verifiedTrialReceipt"].is_null());
    let (_,limited)=h.req(Method::POST,&trial,Some(json!({"source":{"kind":"definition","steps":[model]},"lockedSpec":{"schema":1,"allowedToolIds":["data.compute","model.bot_turn"],"limits":{"maxModelCalls":1}}}))).await;
    assert_eq!(limited["trial"]["status"], "exhausted", "{limited}");
    assert_eq!(limited["trial"]["usage"]["modelCalls"], 1);
    let wf = create_delegate_workflow(&h, owner, json!([model, write])).await;
    for cancel in [false, true] {
        fs::write(&log, "").unwrap();
        if cancel {
            fs::write(&hold, "").unwrap();
        }
        let (st, v) = h
            .req(
                Method::POST,
                &format!("{defs}/{wf}/run"),
                Some(start(&initial)),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{v}");
        let rid = v["workflowRun"]["workflowRunId"].as_str().unwrap();
        if cancel {
            let end = Instant::now() + Duration::from_secs(10);
            while count_lines(&log) < 2 {
                assert!(Instant::now() < end);
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
            let (st, v) = h
                .req(
                    Method::POST,
                    &format!("/api/bots/workflows/{rid}/cancel"),
                    None,
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{v}");
            fs::remove_file(&hold).unwrap();
            let paths = fs::read_to_string(&log).unwrap();
            let end = Instant::now() + Duration::from_secs(10);
            while paths.lines().any(|p| Path::new(p).exists()) {
                assert!(
                    Instant::now() < end,
                    "Cancelled branch did not release its workspace"
                );
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        }
        let trace =
            wait_workflow_status(&h, rid, if cancel { "CANCELLED" } else { "NEEDS_YOU" }).await;
        let row = &trace["workflowRun"];
        let state: Value = serde_json::from_str(row["stateJson"].as_str().unwrap()).unwrap();
        assert_eq!(count_lines(&log), 2);
        if cancel {
            assert_eq!(row["completedSteps"], 0);
            assert_eq!(state, initial);
        } else {
            assert_eq!(row["taint"], 1);
            assert_eq!(row["authorityCeiling"], 0);
            assert_eq!(state["answer"], true);
            assert_eq!(state["right"]["ok"], true);
            assert_eq!(row["completedSteps"], 1);
            assert!(
                trace.to_string().contains("E_POLICY_ASK_CEILING"),
                "{trace}"
            );
        }
    }
    h.shutdown().await;
}

#[tokio::test]
async fn u18_pr8_parallel_late_finish_and_recovery() {
    use af_desk_db::{
        BotWorkflowModelHandoffStore, ClaimWorkflowModelHandoffInput,
        FailWorkflowModelHandoffInput, FinishWorkflowModelHandoffInput,
    };
    let h = TestHarness::start("parallel-recovery", HostMode::Normal).await;
    let bot = create_test_bot(&h, "join-recovery").await;
    let lane = |k: &str| json!({"steps":[{"kind":"extract","stepName":k,"sourceStateKey":"input","pointer":"/value","valueType":"number","outputKey":k}]});
    let wf=create_delegate_workflow(&h,&bot,json!([{"kind":"parallel","stepName":"join","branches":[lane("a"),lane("b")]},{"kind":"check","stepName":"next","predicate":{"stateKey":"a","op":"exists"}}])).await;
    let TestHarness {
        server,
        data_dir,
        discovery_home,
        discovery_bin,
        lock_home,
        root,
    } = h;
    server.shutdown().await;
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .unwrap();
    let claim = || {
        let v = db
            .start_bot_workflow_run_with_delegate_af(
                &bot,
                &wf,
                &json!({"dryRun":false,"initialState":{"input":{"value":1}}}),
            )
            .unwrap();
        let req = ClaimWorkflowModelHandoffInput {
            workflow_run_id: v["workflowRun"]["workflowRunId"].as_str().unwrap().into(),
            handoff_id: v["outcome"]["pendingHandoff"]["handoffId"]
                .as_str()
                .unwrap()
                .into(),
            generation: 1,
            lease_owner: "join-test".into(),
            lease_ttl_ms: 60_000,
            owner_approval_id: None,
            review_payload_sha256: None,
            now_ms: now_millis(),
        };
        let budget: i64 = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT deadline_at-created_at FROM workflow_handoffs WHERE handoff_id=?1",
                    [&req.handoff_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(budget, 300_000);
        let claimed = db.claim_workflow_model_handoff(&req).unwrap().claim;
        assert!(db.claim_workflow_model_handoff(&req).is_err());
        FinishWorkflowModelHandoffInput {
            claim_id: claimed.claim_id,
            workflow_run_id: req.workflow_run_id,
            handoff_id: req.handoff_id,
            generation: 1,
            kind: claimed.kind,
            lease_owner: req.lease_owner,
            verdict: None,
            summary: "joined".into(),
            findings: vec![],
            output: json!({"a":1,"b":1}),
            allow_delegate_af_handoff: true,
            now_ms: now_millis(),
        }
    };
    let ok = claim();
    let mut partial = ok.clone();
    partial.output = json!({"a":1});
    assert!(db.finish_workflow_model_handoff(&partial).is_err());
    db.finish_workflow_model_handoff(&ok).unwrap();
    assert!(db.finish_workflow_model_handoff(&ok).is_err());
    let failed = claim();
    let fail = FailWorkflowModelHandoffInput {
        claim_id: failed.claim_id.clone(),
        lease_owner: failed.lease_owner.clone(),
        error_code: "E_EXTRACT_SOURCE_MISSING".into(),
        uncertain_dispatch: false,
        is_recovery: false,
        now_ms: now_millis(),
    };
    db.fail_workflow_model_handoff(&fail).unwrap();
    assert!(db.fail_workflow_model_handoff(&fail).is_err());
    assert!(db.finish_workflow_model_handoff(&failed).is_err());
    let late = claim();
    db.set_estop(true).unwrap();
    assert!(db.finish_workflow_model_handoff(&late).is_err());
    db.set_estop(false).unwrap();
    assert!(db.finish_workflow_model_handoff(&late).is_err());
    let restart = claim();
    drop(db);
    let h = TestHarness::start_in_dirs(
        root,
        lock_home,
        data_dir,
        discovery_home,
        discovery_bin,
        HostMode::Normal,
    )
    .await;
    let db = h.open_db();
    for (result, status) in [
        (ok, "SUCCEEDED"),
        (failed, "FAILED"),
        (late, "NEEDS_YOU"),
        (restart, "NEEDS_YOU"),
    ] {
        let trace = wait_workflow_status(&h, &result.workflow_run_id, status).await;
        assert!(db.finish_workflow_model_handoff(&result).is_err());
        let run = &trace["workflowRun"];
        let state: Value = serde_json::from_str(run["stateJson"].as_str().unwrap()).unwrap();
        if status == "SUCCEEDED" {
            assert_eq!(run["completedSteps"], 2);
            assert_eq!(state, json!({"input":{"value":1},"a":1,"b":1}));
        } else {
            assert_eq!(run["completedSteps"], 0);
            assert_eq!(state, json!({"input":{"value":1}}));
        }
    }
    h.shutdown().await;
}
