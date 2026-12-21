#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write::{now_millis, sha256_lower_hex};
use af_desk_db::write_usage::UsageInitiatorKind;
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

        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.0.0-wf-e2e".to_string(),
            instance_id: "wf-e2e-inst".to_string(),
            attach_port: None,
            headless_host: false,
            host_mode,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn server");
        Self {
            server,
            data_dir,
            root,
        }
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

fn assert_delegate_af_unavailable(status: StatusCode, body: &Value) {
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "capability_unavailable", "{body}");
    assert_eq!(
        body["error"]["capability"], "bots.workflow_handoff_steps",
        "{body}"
    );
    assert_eq!(body["error"]["reason"], "disabled", "{body}");
}

#[tokio::test]
async fn g11_delegate_af_disabled_rejects_authorized_execution() {
    let h = TestHarness::start("b10-disabled-run", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-b10-disabled").await;

    let (st, snap) = h.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["bots.workflow_handoff_steps"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );

    let effect_file = h
        .data_dir
        .join("bots")
        .join(&bot_id)
        .join("workspace")
        .join("before-delegate.txt");

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "File Then Delegate",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "file",
                        "stepName": "write_before",
                        "mode": "write",
                        "relPath": "before-delegate.txt",
                        "contentFromStateKey": "payload",
                        "outputKey": "file_out"
                    },
                    {
                        "kind": "delegate_af",
                        "stepName": "delegate_step",
                        "repoId": "repo-1",
                        "taskSummary": "Ship change",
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

    let (st, dry) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({ "dryRun": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{dry}");
    assert_eq!(dry["dryRun"], true);
    assert_eq!(dry["wouldRequireApproval"][0]["kind"], "delegate_af");

    let (st, reserved) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({
                "dryRun": false,
                "initialState": { "botRunId": "forged-run-id", "payload": "boom" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{reserved}");
    assert_eq!(reserved["error"]["code"], "invalid_workflow_run");

    let (st, rejected) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({
                "dryRun": false,
                "taint": 0,
                "authorityCeiling": 3,
                "initialState": { "payload": "should-not-exist" }
            })),
        )
        .await;
    assert_delegate_af_unavailable(st, &rejected);
    assert!(!effect_file.exists());

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    let (runs, handoffs): (i64, i64) = db
        .with_conn(|conn| {
            let r: i64 = conn.query_row("SELECT COUNT(*) FROM workflow_runs", [], |x| x.get(0))?;
            let hf: i64 =
                conn.query_row("SELECT COUNT(*) FROM workflow_handoffs", [], |x| x.get(0))?;
            Ok((r, hf))
        })
        .expect("count rows");
    assert_eq!(runs, 0);
    assert_eq!(handoffs, 0);

    h.shutdown().await;
}

#[tokio::test]
async fn g11_delegate_af_disabled_rejects_existing_handoff() {
    let h = TestHarness::start("b10-disabled-hoff", HostMode::Normal).await;
    let bot_id = create_test_bot(&h, "bot-b10-hoff").await;

    let (st, created) = h
        .req(
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "name": "Legacy Pending Delegate",
                "trigger": { "type": "manual" },
                "steps": [
                    {
                        "kind": "delegate_af",
                        "stepName": "delegate_legacy",
                        "repoId": "repo-legacy",
                        "taskSummary": "Legacy coding task",
                        "outputKey": "af_out"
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

    let run_id = "wfr_legacy_delegate_1";
    let handoff_id = "hoff_legacy_delegate_1";
    let state_json = "{}";
    let state_sha = sha256_lower_hex(state_json.as_bytes());
    let goal_json = serde_json::to_string(&json!({
        "stepIndex": 0,
        "stepName": "delegate_legacy",
        "kind": "delegate_af",
        "outputKey": "af_out",
        "repoId": "repo-legacy",
        "taskSummary": "Legacy coding task",
        "handedState": {}
    }))
    .expect("goal json");
    let now = now_millis();

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,'WAITING_HANDOFF',1,0,0,1,?6,?7,0,3,1,?8,?8)",
            (run_id, &wf_id, def_ver, &def_sha, &bot_id, state_json, &state_sha, now),
        )?;
        conn.execute(
            "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) VALUES (?1,?2,0,1,'delegate_af',?3,?4,?5,'dispatched',NULL,NULL,?6,?6)",
            (
                handoff_id,
                run_id,
                sha256_lower_hex(b"legacy-token"),
                &goal_json,
                now + 60_000,
                now,
            ),
        )?;
        Ok(())
    })
    .expect("seed legacy pending delegate_af");

    let (st, rejected) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{handoff_id}/complete"),
            Some(json!({ "output": { "approved": true, "kind": "ask_owner" } })),
        )
        .await;
    assert_delegate_af_unavailable(st, &rejected);

    let (run_status, comp, cur, h_state): (String, i64, i64, String) = db
        .with_conn(|conn| {
            let (rs, co, cu): (String, i64, i64) = conn.query_row(
                "SELECT status,completed_steps,current_step_index FROM workflow_runs WHERE workflow_run_id=?1",
                [run_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let hs: String = conn.query_row(
                "SELECT state FROM workflow_handoffs WHERE handoff_id=?1",
                [handoff_id],
                |r| r.get(0),
            )?;
            Ok((rs, co, cu, hs))
        })
        .expect("read state after reject");
    assert_eq!(run_status, "WAITING_HANDOFF");
    assert_eq!(comp, 0);
    assert_eq!(cur, 0);
    assert_eq!(h_state, "dispatched");

    let (st, cancelled) = h
        .req(
            Method::POST,
            &format!("/api/bots/workflows/{run_id}/handoffs/{handoff_id}/complete"),
            Some(json!({ "output": { "approved": false } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["workflowRun"]["status"], "CANCELLED");
    assert_eq!(cancelled["workflowRun"]["completedSteps"], 0);

    h.shutdown().await;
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
