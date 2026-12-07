#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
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

    async fn req_with_token(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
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
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("serialize body"))
            .unwrap_or_default();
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
