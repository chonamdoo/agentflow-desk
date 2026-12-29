#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::write::{now_millis, sha256_lower_hex};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use futures_util::StreamExt;
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

#[path = "../support/dashboard_decisions.rs"]
mod dashboard_decisions;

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
        enable_ssh_attach: false,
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

    let (st_ro_prev, ro_prev) = send_request(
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
    assert_eq!(st_ro_prev, StatusCode::FORBIDDEN, "{ro_prev}");
    assert_eq!(ro_prev["error"]["code"], "forbidden");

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
    assert!(b1.get("htmlPreview").is_none());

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
    assert_eq!(b2["htmlPreview"]["schema"], "afdesk.html-preview/1");
    assert_eq!(b2["htmlPreview"]["supported"], true);
    assert_eq!(b2["htmlPreview"]["nodes"][0]["kind"], "heading");
    assert_eq!(b2["htmlPreview"]["nodes"][0]["text"], "요약");
    assert_eq!(b2["htmlPreview"]["nodes"][1]["kind"], "paragraph");
    assert_eq!(b2["htmlPreview"]["nodes"][1]["text"], "안전 본문");

    let (st_unauth, _) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-html/bundle"),
        None,
        None,
    )
    .await;
    assert_eq!(st_unauth, StatusCode::UNAUTHORIZED);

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

#[tokio::test]
async fn n01_r2_preview_isolation_confirm_binding_receipt_replay_milestone_revalidation_and_page_ownership()
 {
    let root = temp_dir("r2-hardening");
    let server = spawn_test_server(&root).await;
    let port = server.port();

    let bot_a = create_bot(port, "r2-alpha", "R2 Alpha").await;
    let bot_b = create_bot(port, "r2-beta", "R2 Beta").await;
    let ro_token = issue_readonly_mobile_token(port).await;

    let (st_pg, pg_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-shared-collision",
            "title": "Bot A Owned Page",
            "sourceKind": "page_blocks_v1",
            "blocks": [{ "kind": "text", "text": "alpha-only" }]
        })),
    )
    .await;
    assert_eq!(st_pg, StatusCode::CREATED, "{pg_resp}");

    let (st_hijack, hijack_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_b}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-shared-collision",
            "title": "Hijacked by Bot B",
            "sourceKind": "page_blocks_v1",
            "blocks": [{ "kind": "text", "text": "beta-overwrite" }]
        })),
    )
    .await;
    assert_eq!(st_hijack, StatusCode::CONFLICT, "{hijack_resp}");
    assert_eq!(hijack_resp["error"]["code"], "page_id_owned_by_other_bot");

    let (st_a_bundle, a_bundle) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-shared-collision/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_a_bundle, StatusCode::OK, "{a_bundle}");
    assert_eq!(a_bundle["bundle"]["title"], "Bot A Owned Page");

    let (st_p1, p1) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/preview"),
        Some(TEST_TOKEN),
        Some(&json!({
            "goal": "목표 v1",
            "staleAfterSec": 120,
            "starterQuestions": [
                { "questionId": "q1", "label": "질문1", "prompt": "초기 질문 v1-1" },
                { "questionId": "q2", "label": "질문2", "prompt": "초기 질문 v1-2" },
                { "questionId": "q3", "label": "질문3", "prompt": "초기 질문 v1-3" }
            ],
            "milestones": [
                {
                    "milestoneId": "ms-1",
                    "title": "마일스톤 1",
                    "status": "in_progress",
                    "evidenceLinks": [
                        { "kind": "bot_page", "targetId": "pg-shared-collision", "label": "소유 페이지" },
                        { "kind": "work_item", "targetId": "wi-other-project", "label": "타 범위 작업" }
                    ]
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_p1, StatusCode::OK, "{p1}");
    let sha_v1 = p1["preview"]["previewSha256"]
        .as_str()
        .expect("sha_v1")
        .to_string();

    let (st_before_c1, before_c1) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/dashboard"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_before_c1, StatusCode::OK, "{before_c1}");
    assert_eq!(before_c1["staleAfterSec"], 900);
    assert_eq!(
        before_c1["starterQuestions"][0]["questionId"],
        "starter-goal"
    );
    assert_eq!(before_c1["preview"]["staleAfterSec"], 120);
    assert_eq!(
        before_c1["preview"]["milestones"][0]["evidenceLinks"][0]["verified"],
        true
    );
    assert_eq!(
        before_c1["preview"]["milestones"][0]["evidenceLinks"][1]["verified"],
        false
    );

    let (st_empty_ms, empty_ms) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": true,
            "previewSha256": sha_v1,
            "requestId": "req-bad-empty",
            "milestones": []
        })),
    )
    .await;
    assert_eq!(st_empty_ms, StatusCode::BAD_REQUEST, "{empty_ms}");
    assert_eq!(empty_ms["error"]["code"], "invalid_confirm_milestones");

    let (st_bad_ms, bad_ms) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": true,
            "previewSha256": sha_v1,
            "requestId": "req-bad-title",
            "milestones": [
                { "milestoneId": "ms-1", "title": "미리보기 외 제목", "status": "completed" }
            ]
        })),
    )
    .await;
    assert_eq!(st_bad_ms, StatusCode::CONFLICT, "{bad_ms}");
    assert_eq!(bad_ms["error"]["code"], "confirm_milestone_mismatch");

    let (st_c1, c1) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": true,
            "previewSha256": sha_v1,
            "requestId": "req-v1",
            "milestones": [
                { "milestoneId": "ms-1", "title": "마일스톤 1", "status": "completed" }
            ]
        })),
    )
    .await;
    assert_eq!(st_c1, StatusCode::OK, "{c1}");
    assert_eq!(c1["confirmedVersion"], 1);
    assert_eq!(c1["confirmed"]["staleAfterSec"], 120);

    let (st_p2, p2) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/preview"),
        Some(TEST_TOKEN),
        Some(&json!({
            "goal": "목표 v2",
            "staleAfterSec": 30,
            "starterQuestions": [
                { "questionId": "q2-1", "label": "질문2-1", "prompt": "초기 질문 v2-1" },
                { "questionId": "q2-2", "label": "질문2-2", "prompt": "초기 질문 v2-2" },
                { "questionId": "q2-3", "label": "질문2-3", "prompt": "초기 질문 v2-3" }
            ],
            "milestones": [
                { "milestoneId": "ms-2", "title": "마일스톤 2", "status": "planned" }
            ]
        })),
    )
    .await;
    assert_eq!(st_p2, StatusCode::OK, "{p2}");
    let sha_v2 = p2["preview"]["previewSha256"]
        .as_str()
        .expect("sha_v2")
        .to_string();

    let (st_mid, mid_dash) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/dashboard"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_mid, StatusCode::OK, "{mid_dash}");
    assert_eq!(mid_dash["staleAfterSec"], 120);
    assert_eq!(mid_dash["starterQuestions"][0]["questionId"], "q1");

    let (st_rev_pg, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages/pg-shared-collision/revoke"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_rev_pg, StatusCode::OK);

    let (st_after_rev_pg, after_rev_pg) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/dashboard"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_after_rev_pg, StatusCode::OK, "{after_rev_pg}");
    assert_eq!(
        after_rev_pg["milestones"][0]["evidenceLinks"][0]["verified"],
        false
    );
    assert_eq!(
        after_rev_pg["confirmed"]["milestones"][0]["evidenceLinks"][0]["verified"],
        false
    );

    let (st_c2, c2) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": true,
            "previewSha256": sha_v2,
            "requestId": "req-v2"
        })),
    )
    .await;
    assert_eq!(st_c2, StatusCode::OK, "{c2}");
    assert_eq!(c2["confirmedVersion"], 2);
    assert_eq!(c2["confirmed"]["staleAfterSec"], 30);

    let (st_replay_v1, replay_v1) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/confirm"),
        Some(TEST_TOKEN),
        Some(&json!({
            "confirm": true,
            "previewSha256": sha_v1,
            "requestId": "req-v1"
        })),
    )
    .await;
    assert_eq!(st_replay_v1, StatusCode::OK, "{replay_v1}");
    assert_eq!(replay_v1["idempotentReplay"], true);
    assert_eq!(replay_v1["confirmedVersion"], 1);
    assert_eq!(replay_v1["confirmed"]["version"], 1);
    assert_eq!(replay_v1["confirmed"]["layoutSha256"], sha_v1);
    assert_eq!(replay_v1["confirmed"]["requestId"], "req-v1");
    assert_eq!(
        replay_v1["confirmed"]["milestones"][0]["evidenceLinks"][0]["verified"],
        false
    );

    let now = now_millis();
    let (st_m_init, _) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/metrics"),
        Some(TEST_TOKEN),
        Some(&json!({
            "metrics": [
                {
                    "metricId": "unknown_cost",
                    "label": "미상 비용",
                    "value": null,
                    "unit": "USD",
                    "staleAfterSec": 450,
                    "updatedAt": null
                },
                {
                    "metricId": "known_total",
                    "label": "확인된 건수",
                    "value": 10.0,
                    "unit": "items",
                    "staleAfterSec": 300,
                    "updatedAt": now
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_m_init, StatusCode::OK);

    let (st_m_partial, m_partial) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/dashboard/metrics"),
        Some(TEST_TOKEN),
        Some(&json!({
            "metrics": [
                {
                    "metricId": "unknown_cost",
                    "delta": 2.5,
                    "updatedAt": now
                },
                {
                    "metricId": "known_total",
                    "delta": 3.0,
                    "updatedAt": now
                }
            ]
        })),
    )
    .await;
    assert_eq!(st_m_partial, StatusCode::OK, "{m_partial}");
    let arr = m_partial["metrics"].as_array().expect("metrics");
    let unk = arr
        .iter()
        .find(|m| m["metricId"] == "unknown_cost")
        .expect("unknown_cost");
    assert!(unk["value"].is_null());
    assert_eq!(unk["valueState"], "unknown");
    assert_eq!(unk["unit"], "USD");
    assert_eq!(unk["staleAfterSec"], 450);

    let known = arr
        .iter()
        .find(|m| m["metricId"] == "known_total")
        .expect("known_total");
    assert_eq!(known["value"], 13.0);
    assert_eq!(known["unit"], "items");
    assert_eq!(known["staleAfterSec"], 300);

    for (method, suffix) in [
        ("POST", "dashboard/delete"),
        ("POST", "dashboard/restore"),
        ("POST", "dashboard/revoke"),
        ("DELETE", "dashboard"),
    ] {
        let (st_ro, ro_resp) = send_request(
            port,
            method,
            &format!("/api/bots/{bot_a}/{suffix}"),
            Some(&ro_token),
            None,
        )
        .await;
        assert_eq!(st_ro, StatusCode::FORBIDDEN, "{suffix}: {ro_resp}");
        assert_eq!(ro_resp["error"]["code"], "forbidden");
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

type C13WsClient = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn send_request_with_headers(
    port: u16,
    method: &str,
    path: &str,
    auth: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, http::HeaderMap, Value) {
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
    let headers = resp.headers().clone();
    let collected = resp.into_body().collect().await.expect("read body");
    let val = serde_json::from_slice(&collected.to_bytes()).unwrap_or(Value::Null);
    (status, headers, val)
}

async fn connect_c13_ws(port: u16) -> C13WsClient {
    let mut req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("ws connect");
    let hello = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("hello timeout")
        .expect("hello frame")
        .expect("hello ok");
    let hello_json: Value =
        serde_json::from_str(hello.to_text().expect("hello text")).expect("hello json");
    assert_eq!(hello_json["type"], "hello");
    ws
}

async fn next_page_updated_event(
    ws: &mut C13WsClient,
    expected_page_id: &str,
    expected_action: &str,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !rem.is_zero(),
            "timed out waiting for bot.page_updated ({expected_page_id}, {expected_action})"
        );
        let frame = tokio::time::timeout(rem, ws.next())
            .await
            .expect("ws timeout")
            .expect("ws stream open")
            .expect("ws frame ok");
        let Ok(text) = frame.to_text() else {
            continue;
        };
        let Ok(msg) = serde_json::from_str::<Value>(text) else {
            continue;
        };
        if let Some(events) = msg.get("events").and_then(Value::as_array) {
            for ev in events {
                if ev.get("type").and_then(Value::as_str) == Some("bot.page_updated")
                    && ev["payload"]["pageId"].as_str() == Some(expected_page_id)
                    && ev["payload"]["action"].as_str() == Some(expected_action)
                {
                    return ev.clone();
                }
            }
        }
        if msg.get("type").and_then(Value::as_str) == Some("event") {
            let ev = &msg["event"];
            if ev.get("type").and_then(Value::as_str) == Some("bot.page_updated")
                && ev["payload"]["pageId"].as_str() == Some(expected_page_id)
                && ev["payload"]["action"].as_str() == Some(expected_action)
            {
                return ev.clone();
            }
        }
    }
}

fn assert_strict_page_updated_payload(payload: &Value) -> i64 {
    let obj = payload.as_object().expect("payload object");
    for key in obj.keys() {
        assert!(
            matches!(
                key.as_str(),
                "pageId"
                    | "botId"
                    | "title"
                    | "visibility"
                    | "action"
                    | "bundleSha256"
                    | "updatedAt"
            ),
            "unexpected BotPageUpdatedPayload key: {key} in {payload}"
        );
    }
    assert!(obj.get("pageId").and_then(Value::as_str).is_some());
    assert!(obj.get("botId").and_then(Value::as_str).is_some());
    assert!(obj.get("action").and_then(Value::as_str).is_some());
    assert!(
        obj.get("updatedAt").and_then(Value::as_i64).is_none(),
        "BotPageUpdatedPayload.updatedAt must be ISO-8601 string, not integer: {payload}"
    );
    let updated_at_iso = obj
        .get("updatedAt")
        .and_then(Value::as_str)
        .expect("BotPageUpdatedPayload.updatedAt string");
    assert!(
        updated_at_iso.ends_with('Z'),
        "BotPageUpdatedPayload.updatedAt must carry UTC Z offset: {updated_at_iso}"
    );
    let parsed_ts = chrono::DateTime::parse_from_rfc3339(updated_at_iso).unwrap_or_else(|err| {
        panic!("BotPageUpdatedPayload.updatedAt must be valid RFC3339 ({updated_at_iso}): {err}")
    });
    let sha = obj
        .get("bundleSha256")
        .and_then(Value::as_str)
        .expect("bundleSha256");
    assert_eq!(sha.len(), 64);
    parsed_ts.timestamp_millis()
}

fn assert_strict_stored_bundle_keys(bundle: &Value) {
    let obj = bundle.as_object().expect("bundle object");
    for key in obj.keys() {
        assert!(
            matches!(
                key.as_str(),
                "pageId"
                    | "title"
                    | "sourceKind"
                    | "cspHeader"
                    | "blocks"
                    | "content"
                    | "dataSnapshot"
            ),
            "unexpected storedPageSchema key: {key} in {bundle}"
        );
    }
    assert_eq!(obj["cspHeader"], "default-src 'none'; sandbox");
}

#[tokio::test]
async fn c13_bot_pages_persist_both_formats_hashes_fail_closed_and_stream_live_events() {
    let root = temp_dir("c13-pages");
    let server = spawn_test_server(&root).await;
    let port = server.port();

    let bot_a = create_bot(port, "c13-bot-a", "C13 Bot A").await;
    let bot_b = create_bot(port, "c13-bot-b", "C13 Bot B").await;

    let mut ws = connect_c13_ws(port).await;

    let blocks_v1_body = json!({
        "pageId": "pg-c13-blocks",
        "sourceKind": "page_blocks_v1",
        "blocksSpec": {
            "schemaVersion": "page_blocks_v1",
            "title": "Sales Snapshot",
            "subtitle": "Week 1",
            "blocks": [
                {
                    "kind": "Callout",
                    "tone": "info",
                    "title": "Summary",
                    "body": "Initial release metrics"
                },
                {
                    "kind": "DataTable",
                    "columns": [
                        { "key": "region", "label": "Region", "dataType": "string" },
                        { "key": "orders", "label": "Orders", "dataType": "number" }
                    ]
                }
            ]
        },
        "dataSnapshot": {
            "dateColumn": "day",
            "columns": [
                { "key": "day", "label": "Day", "dataType": "date" },
                { "key": "region", "label": "Region", "dataType": "string" },
                { "key": "orders", "label": "Orders", "dataType": "number" }
            ],
            "rows": [
                { "day": "2026-12-01", "region": "KR", "orders": 12 },
                { "day": "2026-12-02", "region": "US", "orders": 18 }
            ],
            "declaredKpis": [
                {
                    "id": "kpi-orders",
                    "label": "Total Orders",
                    "column": "orders",
                    "op": "sum",
                    "expectedValue": 30
                }
            ]
        }
    });
    let (st_b1, p_b1) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&blocks_v1_body),
    )
    .await;
    assert_eq!(st_b1, StatusCode::CREATED, "{p_b1}");
    assert_eq!(p_b1["pageId"], "pg-c13-blocks");
    assert_eq!(p_b1["botId"], bot_a);
    assert_eq!(p_b1["ownerId"], "local-human");
    assert_eq!(p_b1["title"], "Sales Snapshot");
    assert_eq!(p_b1["sourceKind"], "page_blocks_v1");
    assert_eq!(p_b1["currentVersion"], 1);
    assert_eq!(p_b1["compilerVersion"], "v1");
    let blocks_sha_v1 = p_b1["compiledSha256"].as_str().expect("sha v1").to_string();
    let blocks_src_v1 = p_b1["sourceSha256"].as_str().expect("src v1").to_string();
    let blocks_ds_v1 = p_b1["dataSnapshotSha256"]
        .as_str()
        .expect("ds v1")
        .to_string();

    let ev_b1 = next_page_updated_event(&mut ws, "pg-c13-blocks", "created").await;
    let ev_b1_updated_ms = assert_strict_page_updated_payload(&ev_b1["payload"]);
    assert_eq!(
        ev_b1_updated_ms,
        p_b1["updatedAt"].as_i64().expect("p_b1 updatedAt")
    );
    assert_eq!(ev_b1["payload"]["bundleSha256"], blocks_sha_v1);
    assert_eq!(ev_b1["payload"]["botId"], bot_a);

    let blocks_v2_body = json!({
        "pageId": "pg-c13-blocks",
        "title": "Sales Snapshot",
        "sourceKind": "page_blocks_v1",
        "blocksSpec": {
            "schemaVersion": "page_blocks_v1",
            "title": "Sales Snapshot",
            "subtitle": "Week 2 updated",
            "blocks": [
                {
                    "kind": "Callout",
                    "tone": "success",
                    "title": "Summary",
                    "body": "Updated metrics after reconciliation"
                },
                {
                    "kind": "DataTable",
                    "columns": [
                        { "key": "region", "label": "Region", "dataType": "string" },
                        { "key": "orders", "label": "Orders", "dataType": "number" }
                    ]
                }
            ]
        },
        "dataSnapshot": {
            "dateColumn": "day",
            "columns": [
                { "key": "day", "label": "Day", "dataType": "date" },
                { "key": "region", "label": "Region", "dataType": "string" },
                { "key": "orders", "label": "Orders", "dataType": "number" }
            ],
            "rows": [
                { "day": "2026-12-01", "region": "KR", "orders": 15 },
                { "day": "2026-12-02", "region": "US", "orders": 25 }
            ],
            "declaredKpis": [
                {
                    "id": "kpi-orders",
                    "label": "Total Orders",
                    "column": "orders",
                    "op": "sum",
                    "expectedValue": 40
                }
            ]
        }
    });
    let (st_b2, p_b2) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&blocks_v2_body),
    )
    .await;
    assert_eq!(st_b2, StatusCode::CREATED, "{p_b2}");
    assert_eq!(p_b2["currentVersion"], 2);
    let blocks_sha_v2 = p_b2["compiledSha256"].as_str().expect("sha v2").to_string();
    let blocks_src_v2 = p_b2["sourceSha256"].as_str().expect("src v2").to_string();
    let blocks_ds_v2 = p_b2["dataSnapshotSha256"]
        .as_str()
        .expect("ds v2")
        .to_string();
    assert_ne!(
        blocks_sha_v2, blocks_sha_v1,
        "content/row update with identical title must change compiledSha256"
    );
    assert_ne!(
        blocks_src_v2, blocks_src_v1,
        "block update with identical title must change sourceSha256"
    );
    assert_ne!(
        blocks_ds_v2, blocks_ds_v1,
        "row update must change dataSnapshotSha256"
    );

    let ev_b2 = next_page_updated_event(&mut ws, "pg-c13-blocks", "updated").await;
    let ev_b2_updated_ms = assert_strict_page_updated_payload(&ev_b2["payload"]);
    assert_eq!(
        ev_b2_updated_ms,
        p_b2["updatedAt"].as_i64().expect("p_b2 updatedAt")
    );
    assert_eq!(ev_b2["payload"]["bundleSha256"], blocks_sha_v2);

    let html_v1_body = json!({
        "pageId": "pg-c13-html",
        "title": "HTML Report",
        "sourceKind": "html_subset",
        "htmlSource": "<section><h2>Q4</h2><p>Alpha v1</p></section>",
        "dataSnapshot": {
            "columns": [
                { "key": "metric", "label": "Metric", "dataType": "string" },
                { "key": "val", "label": "Value", "dataType": "number" }
            ],
            "rows": [{ "metric": "latency_ms", "val": 42 }]
        }
    });
    let (st_h1, p_h1) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&html_v1_body),
    )
    .await;
    assert_eq!(st_h1, StatusCode::CREATED, "{p_h1}");
    assert_eq!(p_h1["currentVersion"], 1);
    let html_sha_v1 = p_h1["compiledSha256"]
        .as_str()
        .expect("html sha v1")
        .to_string();
    let ev_h1 = next_page_updated_event(&mut ws, "pg-c13-html", "created").await;
    let ev_h1_updated_ms = assert_strict_page_updated_payload(&ev_h1["payload"]);
    assert_eq!(
        ev_h1_updated_ms,
        p_h1["updatedAt"].as_i64().expect("p_h1 updatedAt")
    );

    let html_v2_body = json!({
        "pageId": "pg-c13-html",
        "title": "HTML Report",
        "sourceKind": "html_subset",
        "htmlSource": "<section><h2>Q4</h2><p>Alpha v2 revised</p></section>",
        "dataSnapshot": {
            "columns": [
                { "key": "metric", "label": "Metric", "dataType": "string" },
                { "key": "val", "label": "Value", "dataType": "number" }
            ],
            "rows": [{ "metric": "latency_ms", "val": 31 }]
        }
    });
    let (st_h2, p_h2) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&html_v2_body),
    )
    .await;
    assert_eq!(st_h2, StatusCode::CREATED, "{p_h2}");
    assert_eq!(p_h2["currentVersion"], 2);
    let html_sha_v2 = p_h2["compiledSha256"]
        .as_str()
        .expect("html sha v2")
        .to_string();
    assert_ne!(html_sha_v2, html_sha_v1);
    let ev_h2 = next_page_updated_event(&mut ws, "pg-c13-html", "updated").await;
    let ev_h2_updated_ms = assert_strict_page_updated_payload(&ev_h2["payload"]);
    assert_eq!(
        ev_h2_updated_ms,
        p_h2["updatedAt"].as_i64().expect("p_h2 updatedAt")
    );

    for (label, bad_body, expected_code) in [
        (
            "traversal pageId",
            json!({ "pageId": "../escape", "title": "Bad", "sourceKind": "page_blocks_v1" }),
            "invalid_page_id",
        ),
        (
            "unknown sourceKind",
            json!({ "pageId": "pg-bad-kind", "title": "Bad", "sourceKind": "markdown" }),
            "invalid_source_kind",
        ),
        (
            "empty title",
            json!({ "pageId": "pg-bad-title", "title": "   ", "sourceKind": "page_blocks_v1" }),
            "invalid_page_title",
        ),
        (
            "html_subset with blocks",
            json!({
                "pageId": "pg-bad-html-blocks",
                "title": "Bad",
                "sourceKind": "html_subset",
                "htmlSource": "<p>ok</p>",
                "blocks": [{ "kind": "Callout", "tone": "info", "title": "x", "body": "y" }]
            }),
            "invalid_page_payload",
        ),
        (
            "page_blocks_v1 with htmlSource",
            json!({
                "pageId": "pg-bad-blocks-html",
                "title": "Bad",
                "sourceKind": "page_blocks_v1",
                "htmlSource": "<p>nope</p>"
            }),
            "invalid_page_payload",
        ),
        (
            "conflicting content and htmlSource",
            json!({
                "pageId": "pg-bad-conflict",
                "title": "Bad",
                "sourceKind": "html_subset",
                "content": "<p>one</p>",
                "htmlSource": "<p>two</p>"
            }),
            "invalid_page_payload",
        ),
        (
            "invalid dataSnapshot column dataType",
            json!({
                "pageId": "pg-bad-ds",
                "title": "Bad",
                "sourceKind": "page_blocks_v1",
                "dataSnapshot": {
                    "columns": [{ "key": "a", "label": "A", "dataType": "bogus" }],
                    "rows": []
                }
            }),
            "invalid_data_snapshot",
        ),
        (
            "non-positive ttlSeconds",
            json!({
                "pageId": "pg-bad-ttl",
                "title": "Bad",
                "sourceKind": "page_blocks_v1",
                "ttlSeconds": 0
            }),
            "invalid_page_expiry",
        ),
    ] {
        let (st_bad, bad_resp) = send_request(
            port,
            "POST",
            &format!("/api/bots/{bot_a}/pages"),
            Some(TEST_TOKEN),
            Some(&bad_body),
        )
        .await;
        assert_eq!(
            st_bad,
            StatusCode::BAD_REQUEST,
            "case {label} should be 400: {bad_resp}"
        );
        assert_eq!(
            bad_resp["error"]["code"], expected_code,
            "case {label}: {bad_resp}"
        );
    }

    let (st_hijack, hijack_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_b}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-c13-blocks",
            "title": "Hijacked",
            "sourceKind": "page_blocks_v1",
            "blocks": [{ "kind": "Callout", "tone": "danger", "title": "bad", "body": "bad" }]
        })),
    )
    .await;
    assert_eq!(st_hijack, StatusCode::CONFLICT, "{hijack_resp}");
    assert_eq!(hijack_resp["error"]["code"], "page_id_owned_by_other_bot");

    let (st_kind_swap, kind_swap_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-c13-blocks",
            "title": "Sales Snapshot",
            "sourceKind": "html_subset",
            "htmlSource": "<p>swap</p>"
        })),
    )
    .await;
    assert_eq!(st_kind_swap, StatusCode::CONFLICT, "{kind_swap_resp}");
    assert_eq!(kind_swap_resp["error"]["code"], "page_source_kind_mismatch");

    let blocking_bundle_dir = root.join("data/pages/pg-disk-fail/bundle.json");
    fs::create_dir_all(&blocking_bundle_dir).expect("create blocking bundle dir");
    let (st_disk_fail, disk_fail_resp) = send_request(
        port,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-disk-fail",
            "title": "Disk Failure Page",
            "sourceKind": "page_blocks_v1",
            "blocks": []
        })),
    )
    .await;
    assert_eq!(
        st_disk_fail,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{disk_fail_resp}"
    );
    assert_eq!(disk_fail_resp["error"]["code"], "page_bundle_write_failed");

    let (st_list_pre, list_pre) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_list_pre, StatusCode::OK, "{list_pre}");
    let pre_ids: Vec<&str> = list_pre["pages"]
        .as_array()
        .expect("pages array")
        .iter()
        .filter_map(|p| p["pageId"].as_str())
        .collect();
    assert_eq!(
        pre_ids.len(),
        2,
        "failed/invalid posts must create zero DB rows: {pre_ids:?}"
    );
    assert!(pre_ids.contains(&"pg-c13-blocks"));
    assert!(pre_ids.contains(&"pg-c13-html"));

    drop(ws);
    server.shutdown().await;

    let server2 = spawn_test_server(&root).await;
    let port2 = server2.port();
    let mut ws2 = connect_c13_ws(port2).await;

    let (st_gb, hdr_gb, gb) = send_request_with_headers(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-c13-blocks/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_gb, StatusCode::OK, "{gb}");
    assert!(
        hdr_gb
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("sandbox")),
        "missing sandbox CSP header: {hdr_gb:?}"
    );
    assert_strict_stored_bundle_keys(&gb["bundle"]);
    assert_eq!(gb["page"]["currentVersion"], 2);
    assert_eq!(gb["page"]["ownerId"], "local-human");
    assert_eq!(gb["page"]["compilerVersion"], "v1");
    assert_eq!(gb["page"]["compiledSha256"], blocks_sha_v2);
    assert_eq!(gb["page"]["sourceSha256"], blocks_src_v2);
    assert_eq!(gb["page"]["dataSnapshotSha256"], blocks_ds_v2);
    assert_eq!(gb["bundle"]["blocks"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        gb["bundle"]["blocks"][0]["body"],
        "Updated metrics after reconciliation"
    );
    assert_eq!(
        gb["bundle"]["dataSnapshot"]["columns"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );
    assert_eq!(gb["bundle"]["dataSnapshot"]["rows"][1]["orders"], 25);
    assert_eq!(
        gb["bundle"]["dataSnapshot"]["declaredKpis"][0]["expectedValue"],
        40.0
    );
    let disk_blocks_bytes =
        fs::read(root.join("data/pages/pg-c13-blocks/bundle.json")).expect("read blocks bundle");
    assert_eq!(sha256_lower_hex(&disk_blocks_bytes), blocks_sha_v2);

    let (st_gh, gh) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-c13-html/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_gh, StatusCode::OK, "{gh}");
    assert_strict_stored_bundle_keys(&gh["bundle"]);
    assert_eq!(gh["page"]["currentVersion"], 2);
    assert_eq!(gh["page"]["compiledSha256"], html_sha_v2);
    assert_eq!(
        gh["bundle"]["content"],
        "<section><h2>Q4</h2><p>Alpha v2 revised</p></section>"
    );
    assert_eq!(gh["bundle"]["blocks"], json!([]));
    assert_eq!(gh["bundle"]["dataSnapshot"]["rows"][0]["val"], 31);

    let (st_lib, lib_resp) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/library"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_lib, StatusCode::OK, "{lib_resp}");
    let lib_entry = lib_resp["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|e| e["id"] == "pg-c13-blocks")
        .expect("blocks page in library");
    assert_eq!(lib_entry["integrity"], "DRAFT");
    assert_eq!(lib_entry["version"], 2);
    assert_eq!(lib_entry["expectedSha256"], blocks_sha_v2);

    let (st_pair, pair_resp) = send_request(
        port2,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "scope": "mobile:readonly", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_pair, StatusCode::OK, "mobile-pair must return 200 OK");
    let code = pair_resp["code"].as_str().expect("pair code");
    let (st_ex, ex_resp) = send_request(
        port2,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({ "code": code, "deviceName": "C13 Reader", "scope": "mobile:readonly" })),
    )
    .await;
    assert_eq!(st_ex, StatusCode::OK, "pair-exchange must return 200 OK");
    let ro_token = ex_resp["sessionToken"].as_str().expect("ro token");

    let (st_ro_get, _) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-c13-blocks/bundle"),
        Some(ro_token),
        None,
    )
    .await;
    assert_eq!(st_ro_get, StatusCode::OK);
    let (st_ro_revoke, _) = send_request(
        port2,
        "POST",
        &format!("/api/bots/{bot_a}/pages/pg-c13-blocks/revoke"),
        Some(ro_token),
        None,
    )
    .await;
    assert_eq!(st_ro_revoke, StatusCode::FORBIDDEN);

    let (st_other_revoke, other_revoke) = send_request(
        port2,
        "POST",
        &format!("/api/bots/{bot_b}/pages/pg-c13-blocks/revoke"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_other_revoke, StatusCode::NOT_FOUND, "{other_revoke}");
    assert_eq!(other_revoke["error"]["code"], "page_not_found");

    let html_bundle_path = root.join("data/pages/pg-c13-html/bundle.json");
    let html_bundle_backup = fs::read(&html_bundle_path).expect("backup html bundle");
    fs::write(&html_bundle_path, b"{\"tampered\":true}").expect("tamper html bundle");
    let (st_tampered, tampered_resp) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-c13-html/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(
        st_tampered,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{tampered_resp}"
    );
    assert_eq!(
        tampered_resp["error"]["code"],
        "page_bundle_integrity_mismatch"
    );

    fs::remove_file(&html_bundle_path).expect("remove html bundle");
    let (st_missing, missing_resp) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-c13-html/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(
        st_missing,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{missing_resp}"
    );
    assert_eq!(missing_resp["error"]["code"], "page_bundle_missing");
    fs::write(&html_bundle_path, &html_bundle_backup).expect("restore html bundle");

    let (st_rev, rev_resp) = send_request(
        port2,
        "POST",
        &format!("/api/bots/{bot_a}/pages/pg-c13-blocks/revoke"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_rev, StatusCode::OK, "{rev_resp}");
    assert_eq!(rev_resp["revoked"], true);
    let ev_rev = next_page_updated_event(&mut ws2, "pg-c13-blocks", "revoked").await;
    let ev_rev_updated_ms = assert_strict_page_updated_payload(&ev_rev["payload"]);
    assert_eq!(
        ev_rev_updated_ms,
        rev_resp["page"]["updatedAt"]
            .as_i64()
            .expect("revoked page updatedAt")
    );
    assert_eq!(ev_rev["payload"]["bundleSha256"], blocks_sha_v2);

    let (st_rev_get, rev_get) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-c13-blocks/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_rev_get, StatusCode::GONE, "{rev_get}");
    assert_eq!(rev_get["error"]["code"], "page_revoked");

    let (st_rev_upd, rev_upd) = send_request(
        port2,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-c13-blocks",
            "title": "Resurrect attempt",
            "sourceKind": "page_blocks_v1",
            "blocks": []
        })),
    )
    .await;
    assert_eq!(st_rev_upd, StatusCode::CONFLICT, "{rev_upd}");
    assert_eq!(rev_upd["error"]["code"], "page_revoked");

    let exp_at = now_millis() + 300;
    let (st_exp_create, exp_create) = send_request(
        port2,
        "POST",
        &format!("/api/bots/{bot_a}/pages"),
        Some(TEST_TOKEN),
        Some(&json!({
            "pageId": "pg-c13-expiring",
            "title": "Short TTL Page",
            "sourceKind": "html_subset",
            "htmlSource": "<p>temporary</p>",
            "expiresAt": exp_at
        })),
    )
    .await;
    assert_eq!(st_exp_create, StatusCode::CREATED, "{exp_create}");
    let (st_exp_before, _) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-c13-expiring/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_exp_before, StatusCode::OK);

    tokio::time::sleep(Duration::from_millis(450)).await;
    let (st_exp_after, exp_after) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-c13-expiring/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_exp_after, StatusCode::GONE, "{exp_after}");
    assert_eq!(exp_after["error"]["code"], "page_expired");

    drop(ws2);
    server2.shutdown().await;

    let server3 = spawn_test_server(&root).await;
    let port3 = server3.port();
    let (st_rev_restart, rev_restart) = send_request(
        port3,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-c13-blocks/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_rev_restart, StatusCode::GONE, "{rev_restart}");
    assert_eq!(rev_restart["error"]["code"], "page_revoked");

    let (st_exp_restart, exp_restart) = send_request(
        port3,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-c13-expiring/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_exp_restart, StatusCode::GONE, "{exp_restart}");
    assert_eq!(exp_restart["error"]["code"], "page_expired");

    server3.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn c13_r2_legacy_hash_upgrade_and_concurrent_publish_rollback_parity() {
    let root = temp_dir("c13-r2-parity");
    let server = spawn_test_server(&root).await;
    let port = server.port();

    let bot_a = create_bot(port, "c13-r2-bot", "C13 R2 Bot").await;

    let seed_legacy_row = |db: &af_desk_db::DeskDb, page_id: &str, title: &str, kind: &str| {
        let now = now_millis();
        let legacy_sha =
            af_desk_db::write_bots::legacy_bot_page_metadata_sha256(&bot_a, page_id, title, kind);
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_pages (page_id, bot_id, owner_id, title, source_kind, current_version, \
                 visibility, allowed_readers_json, bundle_path, compiled_sha256, source_sha256, \
                 data_snapshot_sha256, assets_sha256, style_sha256, compiler_version, created_at, updated_at) \
                 VALUES (?1, ?2, 'local-human', ?3, ?4, 1, 'private', '[]', ?5, ?6, ?6, ?6, ?6, ?6, 'v1', ?7, ?7)",
                af_desk_db::rusqlite::params![
                    page_id,
                    bot_a,
                    title,
                    kind,
                    format!("pages/{page_id}"),
                    legacy_sha,
                    now
                ],
            )?;
            Ok(())
        })
        .expect("seed legacy page row");
        legacy_sha
    };

    let db_path = root.join("data/agentflow.db");
    let migrations = af_desk_db::test_support::migrations_dir();
    let db = af_desk_db::DeskDb::open(&db_path, Some(&migrations)).expect("open db");

    let legacy_ok_sha = seed_legacy_row(&db, "pg-legacy-ok", "Legacy Valid", "html_subset");
    let _ = seed_legacy_row(&db, "pg-legacy-missing", "Legacy Missing", "html_subset");
    let _ = seed_legacy_row(&db, "pg-legacy-corrupt", "Legacy Corrupt", "html_subset");
    let _ = seed_legacy_row(&db, "pg-legacy-mismatch", "Legacy Mismatch", "html_subset");

    let ok_dir = root.join("data/pages/pg-legacy-ok");
    fs::create_dir_all(&ok_dir).expect("mkdir legacy ok");
    let ok_bundle_bytes = serde_json::to_vec_pretty(&json!({
        "pageId": "pg-legacy-ok",
        "title": "Legacy Valid",
        "sourceKind": "html_subset",
        "content": "<section><p>legacy preserved body</p></section>",
        "blocks": [],
        "cspHeader": "default-src 'none'; sandbox"
    }))
    .expect("serialize legacy bundle");
    let ok_bundle_path = ok_dir.join("bundle.json");
    fs::write(&ok_bundle_path, &ok_bundle_bytes).expect("write legacy ok bundle");
    let expected_upgraded_sha = sha256_lower_hex(&ok_bundle_bytes);
    assert_ne!(expected_upgraded_sha, legacy_ok_sha);

    let corrupt_dir = root.join("data/pages/pg-legacy-corrupt");
    fs::create_dir_all(&corrupt_dir).expect("mkdir legacy corrupt");
    fs::write(corrupt_dir.join("bundle.json"), b"{not valid json").expect("write corrupt");

    let mismatch_dir = root.join("data/pages/pg-legacy-mismatch");
    fs::create_dir_all(&mismatch_dir).expect("mkdir legacy mismatch");
    fs::write(
        mismatch_dir.join("bundle.json"),
        serde_json::to_vec(&json!({
            "pageId": "pg-legacy-mismatch",
            "title": "Wrong Title",
            "sourceKind": "html_subset",
            "content": "<p>bad</p>",
            "blocks": [],
            "cspHeader": "default-src 'none'; sandbox"
        }))
        .expect("serialize mismatch"),
    )
    .expect("write mismatch");

    let (st_ok, ok_resp) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-legacy-ok/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "{ok_resp}");
    assert_eq!(ok_resp["page"]["compiledSha256"], expected_upgraded_sha);
    assert_ne!(ok_resp["page"]["sourceSha256"], legacy_ok_sha);
    assert_eq!(
        ok_resp["bundle"]["content"],
        "<section><p>legacy preserved body</p></section>"
    );

    let (st_miss, miss_resp) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-legacy-missing/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_miss, StatusCode::INTERNAL_SERVER_ERROR, "{miss_resp}");
    assert_eq!(miss_resp["error"]["code"], "page_bundle_missing");

    let (st_cor, cor_resp) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-legacy-corrupt/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_cor, StatusCode::INTERNAL_SERVER_ERROR, "{cor_resp}");
    assert_eq!(cor_resp["error"]["code"], "page_bundle_corrupt");

    let (st_mis, mis_resp) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-legacy-mismatch/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_mis, StatusCode::INTERNAL_SERVER_ERROR, "{mis_resp}");
    assert_eq!(mis_resp["error"]["code"], "page_bundle_integrity_mismatch");

    fs::write(&ok_bundle_path, b"{\"tampered\":\"after-upgrade\"}").expect("tamper upgraded");
    let (st_tamp_after, tamp_after) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-legacy-ok/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(
        st_tamp_after,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{tamp_after}"
    );
    assert_eq!(
        tamp_after["error"]["code"],
        "page_bundle_integrity_mismatch"
    );
    fs::write(&ok_bundle_path, &ok_bundle_bytes).expect("restore upgraded");

    let race_body_1 = json!({
        "pageId": "pg-concurrent",
        "title": "Concurrent Page",
        "sourceKind": "html_subset",
        "htmlSource": "<section><p>writer-one-payload</p></section>"
    });
    let race_body_2 = json!({
        "pageId": "pg-concurrent",
        "title": "Concurrent Page",
        "sourceKind": "html_subset",
        "htmlSource": "<section><p>writer-two-payload</p></section>"
    });
    let pages_path = format!("/api/bots/{bot_a}/pages");
    let ((st_r1, r1), (st_r2, r2)) = tokio::join!(
        send_request(
            port,
            "POST",
            &pages_path,
            Some(TEST_TOKEN),
            Some(&race_body_1)
        ),
        send_request(
            port,
            "POST",
            &pages_path,
            Some(TEST_TOKEN),
            Some(&race_body_2)
        )
    );
    assert_eq!(st_r1, StatusCode::CREATED, "{r1}");
    assert_eq!(st_r2, StatusCode::CREATED, "{r2}");

    let (st_conc_pre, conc_pre) = send_request(
        port,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-concurrent/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_conc_pre, StatusCode::OK, "{conc_pre}");
    assert_eq!(conc_pre["page"]["currentVersion"], 2);
    let winning_sha = conc_pre["page"]["compiledSha256"]
        .as_str()
        .expect("winning sha")
        .to_string();
    let winning_content = conc_pre["bundle"]["content"]
        .as_str()
        .expect("winning content")
        .to_string();
    let disk_conc =
        fs::read(root.join("data/pages/pg-concurrent/bundle.json")).expect("read conc bundle");
    assert_eq!(sha256_lower_hex(&disk_conc), winning_sha);

    let head_before_rollback = db.head_seq().expect("head before rollback");
    let prepared_fail = db
        .prepare_bot_page_upsert(
            &bot_a,
            &json!({
                "pageId": "pg-concurrent",
                "title": "Concurrent Page",
                "sourceKind": "html_subset",
                "htmlSource": "<section><p>must-roll-back</p></section>"
            }),
        )
        .expect("prepare rollback case");
    let rollback_err = db
        .commit_bot_page_upsert_with_publish(&prepared_fail, || {
            Err(af_desk_db::DbError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "simulated rename failure",
            )))
        })
        .expect_err("publish failure must abort commit");
    assert!(matches!(rollback_err, af_desk_db::DbError::Io(_)));
    assert_eq!(
        db.head_seq().expect("head after rollback"),
        head_before_rollback,
        "failed publish must roll back bot.page_updated event"
    );
    drop(db);

    server.shutdown().await;

    let server2 = spawn_test_server(&root).await;
    let port2 = server2.port();

    let (st_ok2, ok2) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-legacy-ok/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_ok2, StatusCode::OK, "{ok2}");
    assert_eq!(ok2["page"]["compiledSha256"], expected_upgraded_sha);

    let (st_conc2, conc2) = send_request(
        port2,
        "GET",
        &format!("/api/bots/{bot_a}/pages/pg-concurrent/bundle"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_conc2, StatusCode::OK, "{conc2}");
    assert_eq!(conc2["page"]["currentVersion"], 2);
    assert_eq!(conc2["page"]["compiledSha256"], winning_sha);
    assert_eq!(conc2["bundle"]["content"], winning_content);

    server2.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
