#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server_with_isolated_discovery;
use af_factory_core::{
    CiStatus, DiffIntegrity, GateReport, IssueRef, ItemEvent, PrRef, WorkType, admit_issue,
};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "w8-2b-e2e-test-token-0123456789abcdef0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-w8-2b-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("encode"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    if !bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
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
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn w8_2b_real_server_thread_export_and_factory_stage_durations_e2e() {
    let root = unique_temp_dir("e2e");
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    let discovery_home = root.join("discovery-home");
    let discovery_bin = root.join("discovery-bin");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&discovery_home).expect("discovery home");
    fs::create_dir_all(&discovery_bin).expect("discovery bin");
    fs::create_dir_all(&repo_dir).expect("repo dir");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.0.0-w8-2b-e2e".to_string(),
        instance_id: "w8-2b-e2e".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server_with_isolated_discovery(cfg, discovery_home, discovery_bin, true)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "W8 2B Project",
            "path": repo_dir.to_string_lossy(),
            "defaultBranch": "main"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let db = srv.state().db.as_ref().expect("db").clone();
    let (sess, _) = db
        .create_session(
            &json!({
                "projectId": pid,
                "role": "agent",
                "purpose": "Export full conversation",
                "workKey": "work:export-e2e",
                "title": "Full Export Check",
                "provider": "claude",
                "model": "claude-sonnet-4-5",
                "autonomy": "supervised",
                "cwd": repo_dir.to_string_lossy(),
                "branchName": "feat/export",
                "baseBranch": "main"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let secret_tok = format!("{}{}", "sk-ant-api03-", "e2e_secret_1234567890abcdef");
    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/messages", sess.id),
        Some(json!({
            "kind": "user_message",
            "text": format!("Please rotate {secret_tok}")
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{}/messages", sess.id),
        Some(json!({
            "kind": "assistant_message",
            "text": "Done rotating."
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, exported) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{}/export", sess.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let md_file = exported["fileName"].as_str().expect("fileName");
    let json_file = exported["jsonFileName"].as_str().expect("jsonFileName");
    assert!(md_file.ends_with(".md"));
    assert!(json_file.ends_with(".json"));
    let md = exported["markdown"].as_str().expect("markdown");
    assert!(md.contains("# Full Export Check"));
    assert!(md.contains("Done rotating."));
    assert!(!md.contains(&secret_tok));
    let json_doc = &exported["json"];
    assert_eq!(json_doc["schemaVersion"], 1);
    assert_eq!(json_doc["session"]["id"], sess.id);
    assert!(
        !serde_json::to_string(json_doc)
            .unwrap()
            .contains(&secret_tok)
    );

    let now_ts = chrono::Utc::now().timestamp();
    let ts_iso = |offset: i64| -> String {
        chrono::DateTime::<chrono::Utc>::from_timestamp(now_ts + offset, 0)
            .expect("ts")
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    let item = admit_issue(
        "w8-e2e-item-1",
        IssueRef {
            repo: "owner/repo".to_string(),
            number: 99,
            title: "Stage duration report".to_string(),
            author: "maintainer".to_string(),
            labels: vec![],
            created_at: now_ts - 120,
        },
        true,
        WorkType::Feature,
        Some("req-w8-1".to_string()),
    )
    .expect("admit issue");
    let row = db
        .insert_factory_item_from_issue(
            &pid,
            &item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Feature,
                request_id: Some("req-w8-1".to_string()),
            },
            &ts_iso(-120),
        )
        .expect("insert item");
    let sha = "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".to_string();
    let row = db
        .apply_item_event(
            &pid,
            &row.id,
            row.rev,
            &ItemEvent::StartInitiated,
            &ts_iso(-100),
        )
        .expect("start");
    let row = db
        .apply_item_event(
            &pid,
            &row.id,
            row.rev,
            &ItemEvent::StartAccepted {
                run: "run-w8-e2e-1".to_string(),
            },
            &ts_iso(-90),
        )
        .expect("accept");
    let row = db
        .apply_item_event(
            &pid,
            &row.id,
            row.rev,
            &ItemEvent::RunDone { sha: sha.clone() },
            &ts_iso(-60),
        )
        .expect("done");
    let row = db
        .apply_item_event(
            &pid,
            &row.id,
            row.rev,
            &ItemEvent::Published {
                pr: PrRef {
                    number: 99,
                    url: "https://example.invalid/pr/99".to_string(),
                    head_sha: sha.clone(),
                },
            },
            &ts_iso(-50),
        )
        .expect("publish");
    let row = db
        .apply_item_event(
            &pid,
            &row.id,
            row.rev,
            &ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: true,
                    head_sha: sha.clone(),
                    reviewable_lines: 12,
                    reviewable_files: 1,
                    protected_paths: vec![],
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: vec![],
                },
                at: now_ts - 45,
            },
            &ts_iso(-45),
        )
        .expect("gates");
    let row = db
        .apply_item_event(
            &pid,
            &row.id,
            row.rev,
            &ItemEvent::CiObserved {
                status: CiStatus::Green,
            },
            &ts_iso(-40),
        )
        .expect("ci");
    let row = db
        .apply_item_event(
            &pid,
            &row.id,
            row.rev,
            &ItemEvent::MergedObserved {
                sha,
                watch_main_ci: false,
                at: now_ts - 30,
            },
            &ts_iso(-30),
        )
        .expect("merge");

    let (st, item_res) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/factory/items/{}", row.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let item_stages = item_res["stageDurations"]
        .as_array()
        .expect("stageDurations");
    assert!(
        item_stages
            .iter()
            .any(|s| s["stage"] == "queued" && s["durationMs"] == 20_000)
    );
    assert!(
        item_stages
            .iter()
            .any(|s| s["stage"] == "building" && s["durationMs"] == 40_000)
    );
    assert!(
        item_stages
            .iter()
            .any(|s| s["stage"] == "verifying" && s["durationMs"] == 20_000)
    );
    assert!(
        item_stages
            .iter()
            .any(|s| s["stage"] == "ready" && s["durationMs"] == 10_000)
    );
    assert_eq!(item_res["totalDurationMs"], 90_000);

    let (st, scorecard) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/factory/scorecard?days=30"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sc_stages = scorecard["stageDurations"]
        .as_array()
        .expect("scorecard stageDurations");
    assert!(
        sc_stages
            .iter()
            .any(|s| s["stage"] == "building" && s["itemCount"] == 1)
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
