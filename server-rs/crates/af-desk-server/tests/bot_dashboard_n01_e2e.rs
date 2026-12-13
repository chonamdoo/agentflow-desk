#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::write::now_millis;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-n01-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn spawn_test_server(root: &Path) -> RunningServer {
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock dir");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        instance_id: "inst-n01".to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        resume_cmd: None,
        lock_home,
        data_dir: Some(data_dir),
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        web_dir: None,
        version: "0.1.0-test".to_string(),
    };
    spawn_server(cfg, None).await.expect("spawn server")
}

async fn send_request(
    port: u16,
    method: &str,
    path: &str,
    auth: Option<&str>,
    json_body: Option<&Value>,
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
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = auth {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let body_bytes = match json_body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("serialize body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(body_bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let collected = resp.into_body().collect().await.expect("read body");
    let val = serde_json::from_slice(&collected.to_bytes()).unwrap_or(Value::Null);
    (status, val)
}

async fn create_bot(port: u16, slug: &str, name: &str) -> String {
    let (st, resp) = send_request(
        port,
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({
            "slug": slug,
            "displayName": name,
            "role": "ops-analyst",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create bot failed: {resp}");
    resp["bot"]["botId"]
        .as_str()
        .or_else(|| resp["botId"].as_str())
        .expect("botId")
        .to_string()
}

async fn issue_readonly_mobile_token(port: u16) -> String {
    let (st_code, code_resp) = send_request(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "scope": "mobile:readonly", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_code, StatusCode::OK, "pairing code failed: {code_resp}");
    let code = code_resp["code"].as_str().expect("pairing code");
    let (st_ex, ex_resp) = send_request(
        port,
        "POST",
        "/api/auth/pair/exchange",
        Some(TEST_TOKEN),
        Some(&json!({
            "code": code,
            "deviceName": "ReadOnly Phone",
        })),
    )
    .await;
    assert_eq!(st_ex, StatusCode::OK, "exchange failed: {ex_resp}");
    ex_resp["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string()
}

#[tokio::test]
async fn n01_starter_questions_draft_rules_preview_confirm_idempotency_and_restart() {
    let root = temp_dir("lifecycle");
    let server = spawn_test_server(&root).await;
    let port = server.port();

    let bot_a = create_bot(port, "alpha-ops", "Alpha Ops").await;
    let bot_b = create_bot(port, "beta-ops", "Beta Ops").await;

    let (st, empty) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/dashboard"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(empty["state"], "empty");
    assert_eq!(empty["codingComplete"], false);
    let starters = empty["starterQuestions"].as_array().expect("3 starters");
    assert_eq!(starters.len(), 3);
    for q in starters {
        assert_eq!(q["autoSend"], false);
    }

    let (st_app, app_res) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/starter-draft"),
        Some(TEST_TOKEN),
        Some(&json!({
            "questionId": "starter-goal",
            "currentDraft": "기존 초안 메모",
            "mode": "append"
        })),
    )
    .await;
    assert_eq!(st_app, StatusCode::OK);
    assert_eq!(app_res["autoSend"], false);
    assert_eq!(app_res["sent"], false);
    assert_eq!(app_res["runCreated"], false);
    assert_eq!(app_res["preservedExistingDraft"], true);
    assert!(
        app_res["draft"]
            .as_str()
            .expect("draft")
            .starts_with("기존 초안 메모\n\n")
    );

    let (st_rep_deny, rep_deny) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/starter-draft"),
        Some(TEST_TOKEN),
        Some(&json!({
            "questionId": "starter-metrics",
            "currentDraft": "수정 중이던 초안",
            "mode": "replace"
        })),
    )
    .await;
    assert_eq!(st_rep_deny, StatusCode::CONFLICT, "{rep_deny}");
    assert_eq!(
        rep_deny["error"]["code"],
        "draft_replace_requires_explicit_confirm"
    );

    let (st_rep_ok, rep_ok) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/starter-draft"),
        Some(TEST_TOKEN),
        Some(&json!({
            "questionId": "starter-metrics",
            "currentDraft": "수정 중이던 초안",
            "mode": "replace",
            "explicitReplace": true
        })),
    )
    .await;
    assert_eq!(st_rep_ok, StatusCode::OK);
    assert_eq!(rep_ok["mode"], "replace");
    assert_eq!(rep_ok["sent"], false);
    assert_eq!(rep_ok["sideEffects"], 0);

    let (st_runs, runs_after_draft) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/runs"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_runs, StatusCode::OK);
    assert_eq!(runs_after_draft["runs"].as_array().expect("runs").len(), 0);

    let (st_prev, prev_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/preview"),
        Some(TEST_TOKEN),
        Some(&json!({
            "goal": "주간 운영 KPI 정합성과 승인 지연 0건 달성",
            "milestones": [
                { "milestoneId": "ms-1", "title": "데이터 원천 연결", "status": "in_progress" },
                { "milestoneId": "ms-2", "title": "주간 대시보드 확정", "status": "planned" }
            ],
            "staleAfterSec": 60
        })),
    )
    .await;
    assert_eq!(st_prev, StatusCode::OK, "{prev_resp}");
    assert_eq!(prev_resp["preview"]["previewOnly"], true);
    assert_eq!(prev_resp["preview"]["confirmed"], false);
    assert_eq!(prev_resp["preview"]["countsAsApproval"], false);
    assert_eq!(prev_resp["confirmedVersion"], 0);
    let preview_sha = prev_resp["preview"]["previewSha256"]
        .as_str()
        .expect("previewSha256")
        .to_string();

    let (st_spoof, spoof_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": true,
            "previewSha256": preview_sha,
            "requestId": "req-spoof",
            "actorKind": "agent"
        })),
    )
    .await;
    assert_eq!(st_spoof, StatusCode::FORBIDDEN, "{spoof_resp}");
    assert_eq!(spoof_resp["error"]["code"], "owner_confirmation_required");

    let (st_no_flag, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": false,
            "previewSha256": preview_sha,
            "requestId": "req-no-flag"
        })),
    )
    .await;
    assert_eq!(st_no_flag, StatusCode::BAD_REQUEST);

    let (st_bad_sha, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": true,
            "previewSha256": "deadbeef",
            "requestId": "req-bad-sha"
        })),
    )
    .await;
    assert_eq!(st_bad_sha, StatusCode::CONFLICT);

    let (st_conf1, conf1) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": true,
            "previewSha256": preview_sha,
            "requestId": "req-confirm-1",
            "milestones": [
                { "milestoneId": "ms-1", "title": "데이터 원천 연결", "status": "completed" },
                { "milestoneId": "ms-2", "title": "주간 대시보드 확정", "status": "in_progress" }
            ]
        })),
    )
    .await;
    assert_eq!(st_conf1, StatusCode::OK, "{conf1}");
    assert_eq!(conf1["confirmedVersion"], 1);
    assert_eq!(conf1["idempotentReplay"], false);
    assert_eq!(conf1["codingComplete"], false);
    assert_eq!(conf1["completionTruth"], "bot_milestone");
    assert_eq!(conf1["confirmed"]["milestones"][0]["status"], "completed");
    assert_eq!(conf1["confirmed"]["milestones"][0]["codingComplete"], false);

    let (st_conf_dup, conf_dup) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": true,
            "previewSha256": preview_sha,
            "requestId": "req-confirm-1"
        })),
    )
    .await;
    assert_eq!(st_conf_dup, StatusCode::OK);
    assert_eq!(conf_dup["confirmedVersion"], 1);
    assert_eq!(conf_dup["idempotentReplay"], true);

    let (st_conf_conflict, conf_conflict) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": true,
            "previewSha256": "other-sha",
            "requestId": "req-confirm-1"
        })),
    )
    .await;
    assert_eq!(st_conf_conflict, StatusCode::CONFLICT);
    assert_eq!(conf_conflict["error"]["code"], "request_id_conflict");

    let (st_b, dash_b) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_b}/dashboard"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_b, StatusCode::OK);
    assert_eq!(dash_b["state"], "empty");
    assert_eq!(dash_b["confirmedVersion"], 0);

    server.shutdown().await;
    let restarted = spawn_test_server(&root).await;
    let port2 = restarted.port();

    let (st_after, after_dash) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/dashboard"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_after, StatusCode::OK);
    assert_eq!(after_dash["state"], "confirmed");
    assert_eq!(after_dash["confirmedVersion"], 1);
    assert_eq!(
        after_dash["goal"],
        "주간 운영 KPI 정합성과 승인 지연 0건 달성"
    );
    assert_eq!(after_dash["codingComplete"], false);

    restarted.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn n01_metrics_unknown_vs_zero_dedup_stale_secrets_decisions_delete_restore_revoke_and_pages()
{
    let root = temp_dir("metrics-pages");
    let server = spawn_test_server(&root).await;
    let port = server.port();

    let bot_a = create_bot(port, "metrics-a", "Metrics A").await;
    let bot_b = create_bot(port, "metrics-b", "Metrics B").await;
    let ro_token = issue_readonly_mobile_token(port).await;

    let (st_ro_prev, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/preview"),
        Some(&ro_token),
        Some(&json!({
            "goal": "readonly must not write",
            "milestones": [{ "title": "blocked" }]
        })),
    )
    .await;
    assert_eq!(st_ro_prev, StatusCode::FORBIDDEN);

    let now = now_millis();
    let stale_ts = now - 3_600_000;
    let (st_m1, m1) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/metrics"),
        Some(TEST_TOKEN),
        Some(&json!({
            "metrics": [
                {
                    "metricId": "cost_usd",
                    "label": "미상 비용",
                    "value": null,
                    "unit": "USD",
                    "updatedAt": null,
                    "diagnostic": "api key sk-ant-secret-token-value-1234567890"
                },
                {
                    "metricId": "errors_zero",
                    "label": "실제 0건 오류",
                    "value": 0.0,
                    "unit": "count",
                    "updatedAt": now,
                    "staleAfterSec": 600
                },
                {
                    "metricId": "event_total",
                    "label": "중복 방지 합계",
                    "delta": 5.0,
                    "eventKey": "evt-001",
                    "updatedAt": now,
                    "staleAfterSec": 600
                },
                {
                    "metricId": "stale_metric",
                    "label": "오래된 지표",
                    "value": 12.0,
                    "updatedAt": stale_ts,
                    "staleAfterSec": 60
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_m1, StatusCode::OK, "{m1}");
    assert_eq!(m1["stale"], true);
    assert_eq!(m1["freshness"], "stale");

    let metrics_arr = m1["metrics"].as_array().expect("metrics");
    let cost_m = metrics_arr
        .iter()
        .find(|m| m["metricId"] == "cost_usd")
        .expect("cost_usd");
    assert!(cost_m["value"].is_null());
    assert_eq!(cost_m["valueState"], "unknown");
    assert_eq!(cost_m["isZero"], false);
    assert!(
        !cost_m["diagnostic"]
            .as_str()
            .unwrap_or("")
            .contains("sk-ant-secret-token-value-1234567890")
    );

    let zero_m = metrics_arr
        .iter()
        .find(|m| m["metricId"] == "errors_zero")
        .expect("errors_zero");
    assert_eq!(zero_m["value"], 0.0);
    assert_eq!(zero_m["valueState"], "known");
    assert_eq!(zero_m["isZero"], true);
    assert_eq!(zero_m["freshness"], "fresh");

    let stale_m = metrics_arr
        .iter()
        .find(|m| m["metricId"] == "stale_metric")
        .expect("stale_metric");
    assert_eq!(stale_m["freshness"], "stale");
    assert_eq!(stale_m["stale"], true);

    let (st_m2, m2) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/metrics"),
        Some(TEST_TOKEN),
        Some(&json!({
            "metrics": [
                {
                    "metricId": "event_total",
                    "delta": 5.0,
                    "eventKey": "evt-001",
                    "updatedAt": now
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_m2, StatusCode::OK);
    assert_eq!(m2["deduplicatedEvents"], 1);
    let total_m = m2["metrics"]
        .as_array()
        .expect("metrics")
        .iter()
        .find(|m| m["metricId"] == "event_total")
        .expect("event_total");
    assert_eq!(total_m["value"], 5.0);

    let (st_p1, p1) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-blocks",
            "title": "블록 뷰어",
            "sourceKind": "page_blocks_v1",
            "blocks": [{ "kind": "table", "rows": [["a", "1"]] }]
        })),
    )
    .await;
    assert_eq!(st_p1, StatusCode::CREATED, "{p1}");

    let (st_p2, p2) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-html",
            "title": "제한 HTML 뷰어",
            "sourceKind": "html_subset",
            "content": "<section><h2>요약</h2><p>안전 본문</p></section>"
        })),
    )
    .await;
    assert_eq!(st_p2, StatusCode::CREATED, "{p2}");

    let (st_p_exp, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-expired",
            "title": "만료 페이지",
            "sourceKind": "page_blocks_v1",
            "expiresAt": now - 5_000,
            "blocks": []
        })),
    )
    .await;
    assert_eq!(st_p_exp, StatusCode::CREATED);

    let (st_pb, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_b}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-other-bot",
            "title": "타 봇 페이지",
            "sourceKind": "page_blocks_v1",
            "blocks": []
        })),
    )
    .await;
    assert_eq!(st_pb, StatusCode::CREATED);

    let (st_dec_spoof, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/decisions"),
        Some(TEST_TOKEN),
        Some(&json!({
            "actorKind": "agent",
            "decisionItems": [
                {
                    "itemId": "dec-1",
                    "title": "에이전트 임의 종결 시도",
                    "status": "resolved"
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_dec_spoof, StatusCode::FORBIDDEN);

    let (st_dec, dec_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/decisions"),
        Some(TEST_TOKEN),
        Some(&json!({
            "decisionItems": [
                {
                    "itemId": "dec-1",
                    "title": "블록 뷰어 공개 여부 결정",
                    "reason": "근거 대조 필요",
                    "status": "open",
                    "evidenceLinks": [
                        { "kind": "bot_page", "targetId": "pg-blocks", "label": "내 봇 페이지" },
                        { "kind": "bot_page", "targetId": "pg-other-bot", "label": "타 봇 페이지" }
                    ]
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_dec, StatusCode::OK, "{dec_resp}");
    assert_eq!(
        dec_resp["decisionItems"][0]["evidenceLinks"][0]["verified"],
        true
    );
    assert_eq!(
        dec_resp["decisionItems"][0]["evidenceLinks"][1]["verified"],
        false
    );

    let (st_ro_get, ro_get) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/dashboard"),
        Some(&ro_token),
        None,
    )
    .await;
    assert_eq!(st_ro_get, StatusCode::OK, "{ro_get}");
    assert_eq!(ro_get["decisionItems"][0]["itemId"], "dec-1");

    let (st_b1, b1) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-blocks/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_b1, StatusCode::OK);
    assert_eq!(b1["bundle"]["sourceKind"], "page_blocks_v1");

    let (st_b2, b2) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-html/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_b2, StatusCode::OK);
    assert_eq!(b2["bundle"]["sourceKind"], "html_subset");

    let (st_b_exp, b_exp) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-expired/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_b_exp, StatusCode::GONE);
    assert_eq!(b_exp["error"]["code"], "page_expired");

    let (st_rev_pg, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages/pg-html/revoke"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_rev_pg, StatusCode::OK);
    let (st_rev_open, rev_open) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-html/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_rev_open, StatusCode::GONE);
    assert_eq!(rev_open["error"]["code"], "page_revoked");

    let (st_del, del_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/delete"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::OK);
    assert_eq!(del_resp["state"], "deleted");

    let (st_get_del, get_del) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/dashboard"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_get_del, StatusCode::OK);
    assert_eq!(get_del["state"], "deleted");
    assert_eq!(get_del["canRestore"], true);

    let (st_rest, rest_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/restore"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_rest, StatusCode::OK);
    assert_eq!(rest_resp["restored"], true);

    let (st_rev_dash, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/revoke"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_rev_dash, StatusCode::OK);

    let (st_after_rev, after_rev) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/dashboard"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_after_rev, StatusCode::GONE);
    assert_eq!(after_rev["error"]["code"], "dashboard_revoked");

    let (st_rest_rev, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/restore"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_rest_rev, StatusCode::GONE);

    server.shutdown().await;
    let restarted = spawn_test_server(&root).await;
    let port2 = restarted.port();

    let (st_b1_r, _) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-blocks/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_b1_r, StatusCode::OK);

    let (st_b2_r, _) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-html/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_b2_r, StatusCode::GONE);

    let (st_exp_r, _) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-expired/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_exp_r, StatusCode::GONE);

    let (st_dash_rev_r, _) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/dashboard"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_dash_rev_r, StatusCode::GONE);

    restarted.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
