#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::write::sha256_lower_hex;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const VALID_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-qa-strict-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn load_shared_fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../app/packages/contracts/test/fixtures/qa-evidence-strict-samples.json");
    let text = fs::read_to_string(&path).expect("read shared fixture");
    serde_json::from_str(&text).expect("parse shared fixture")
}

fn is_millis_utc_z(ts: &str) -> bool {
    let shape: String = ts
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    shape == "0000-00-00T00:00:00.000Z"
}

fn assert_strict_record_envelope(rec: &Value) {
    assert_eq!(rec["schema"], "mobile-qa-evidence/1");
    assert!(rec.get("id").is_none(), "record leaked id: {rec}");
    assert!(
        rec.get("rawDeviceSerial").is_none(),
        "record leaked rawDeviceSerial: {rec}"
    );
    let submitted_at = rec["submittedAt"].as_str().expect("submittedAt");
    assert!(
        is_millis_utc_z(submitted_at),
        "bad submittedAt: {submitted_at}"
    );
    assert_eq!(rec["verdict"]["isStoreApproval"], false);
    assert_eq!(rec["verdict"]["isAfRunDone"], false);
    assert_eq!(rec["verdict"]["isM6ObserveGate"], false);
}

async fn send_request(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Vec<u8>) {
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
            serde_json::to_vec(v).expect("encode json")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let collected = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    (status, collected)
}

async fn send_json(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let (status, bytes) = send_request(port, method, path, body).await;
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn start_test_server(
    label: &str,
) -> (
    u16,
    PathBuf,
    PathBuf,
    Arc<ServerState>,
    tokio::task::JoinHandle<()>,
) {
    let root = temp_dir(label);
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.9.0-qa-strict".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: format!("inst-{label}"),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });
    (port, root, data_dir, state, srv_task)
}

#[tokio::test]
async fn qa_evidence_http_strict_parse_verdict_and_legacy_isolation() {
    let (port, root, data_dir, state, srv_task) = start_test_server("strict").await;
    let fixture = load_shared_fixture();

    let (st, empty) = send_json(port, "GET", "/api/qa-evidence", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(empty["schema"], "mobile-qa-evidence/1");
    assert!(empty.get("items").is_none());
    assert!(is_millis_utc_z(
        empty["generatedAt"].as_str().expect("generatedAt")
    ));
    assert_eq!(empty["records"].as_array().expect("records").len(), 0);
    assert_eq!(
        empty["countsByLayer"],
        json!({
            "release_build": 0,
            "android_qa_observation": 0,
            "static_preflight": 0,
            "manual_verification": 0,
            "store_decision": 0
        })
    );

    for bad_query in [
        "/api/qa-evidence?unknown=1",
        "/api/qa-evidence?layer=",
        "/api/qa-evidence?layer=release_build&layer=static_preflight",
        "/api/qa-evidence?currentBuildSha=NOTHEX",
    ] {
        let (st, err) = send_json(port, "GET", bad_query, None).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_query}");
        assert_eq!(err["error"]["code"], "invalid_request", "{bad_query}");
    }

    let qa_root = data_dir.join("qa-evidence");
    fs::create_dir_all(qa_root.join("release")).expect("mkdir release");
    fs::create_dir_all(qa_root.join("android-qa")).expect("mkdir android-qa");
    fs::create_dir_all(qa_root.join("shots")).expect("mkdir shots");
    let note_bytes = b"release checklist verified";
    fs::write(qa_root.join("release/notes.txt"), note_bytes).expect("write note");
    fs::write(qa_root.join("android-qa/frames.png"), VALID_PNG).expect("write frames");
    fs::write(qa_root.join("shots/ok.png"), VALID_PNG).expect("write ok");
    let note_sha = sha256_lower_hex(note_bytes);
    let png_sha = sha256_lower_hex(VALID_PNG);

    for case in fixture["invalidSubmitCases"]
        .as_array()
        .expect("invalidSubmitCases")
    {
        let name = case["name"].as_str().expect("case name");
        let (st, err) = send_json(port, "POST", "/api/qa-evidence", Some(&case["payload"])).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{name}: {err}");
    }

    let (st, bad_step_err) = send_json(
        port,
        "POST",
        "/api/qa-evidence",
        Some(&{
            let mut bad = fixture["validSubmitSamples"]["android_qa_observation"].clone();
            bad["artifacts"] = json!([]);
            bad["transitions"][0]["stepId"] = json!("Tap login");
            bad["transitions"][0]["actionSent"] = json!(true);
            bad["transitions"][0]["verificationMatched"] = json!(false);
            bad
        }),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "stepId with space: {bad_step_err}"
    );
    assert_eq!(bad_step_err["error"]["code"], "invalid_request");

    let (st, bad_platform_case) = send_json(
        port,
        "POST",
        "/api/qa-evidence",
        Some(&{
            let mut bad = fixture["validSubmitSamples"]["static_preflight"].clone();
            bad["staticPreflight"]["expectedPlatform"] = json!("iOS");
            bad["staticPreflight"]["actualPlatform"] = json!("android");
            bad
        }),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "expectedPlatform iOS: {bad_platform_case}"
    );
    assert_eq!(bad_platform_case["error"]["code"], "invalid_request");

    let (st, after_invalid) = send_json(port, "GET", "/api/qa-evidence", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        after_invalid["records"].as_array().expect("records").len(),
        0,
        "invalid POST must store nothing"
    );

    let mut manual_id = String::new();
    let mut static_id = String::new();
    for layer in [
        "release_build",
        "android_qa_observation",
        "static_preflight",
        "manual_verification",
        "store_decision",
    ] {
        let mut payload = fixture["validSubmitSamples"][layer].clone();
        if layer == "release_build" {
            payload["artifacts"][0]["sha256"] = json!(note_sha);
            payload["artifacts"][0]["sizeBytes"] = json!(note_bytes.len());
        } else if layer == "android_qa_observation" {
            payload["artifacts"][0]["sha256"] = json!(png_sha);
            payload["artifacts"][0]["sizeBytes"] = json!(VALID_PNG.len());
            payload["device"]["deviceSerialHash"] = Value::Null;
            payload["rawDeviceSerial"] = json!("EMU-RAW-SERIAL-99");
        }
        let (st, created) = send_json(port, "POST", "/api/qa-evidence", Some(&payload)).await;
        assert_eq!(st, StatusCode::CREATED, "{layer}: {created}");
        assert_strict_record_envelope(&created);
        assert_eq!(created["verdict"]["status"], "observed_valid", "{layer}");
        if layer == "android_qa_observation" {
            assert_eq!(
                created["device"]["deviceSerialHash"],
                sha256_lower_hex(b"EMU-RAW-SERIAL-99")
            );
        }
        if layer == "manual_verification" {
            manual_id = created["evidenceId"]
                .as_str()
                .expect("manual id")
                .to_string();
        }
        if layer == "static_preflight" {
            static_id = created["evidenceId"]
                .as_str()
                .expect("static id")
                .to_string();
        }
    }

    for case in fixture["nonPassingValidSubmitCases"]
        .as_array()
        .expect("nonPassingValidSubmitCases")
    {
        let name = case["name"].as_str().expect("name");
        let (st, created) =
            send_json(port, "POST", "/api/qa-evidence", Some(&case["payload"])).await;
        assert_eq!(st, StatusCode::CREATED, "{name}: {created}");
        assert_strict_record_envelope(&created);
        assert_eq!(
            created["verdict"]["status"], case["expectedStatus"],
            "{name}"
        );
        assert_eq!(
            created["verdict"]["blockingAndIncompleteCoexist"], case["expectedCoexist"],
            "{name}"
        );
    }

    let (st, bad_path_disk) = send_json(
        port,
        "POST",
        "/api/qa-evidence",
        Some(&json!({
            "projectId": "proj-mobile",
            "layer": "release_build",
            "hostCli": "codex",
            "build": fixture["validSubmitSamples"]["release_build"]["build"],
            "artifacts": [{
                "artifactId": "bad-sha",
                "kind": "moru_screenshot_jpeg",
                "relativePath": "shots/ok.png",
                "mimeType": "image/png",
                "sha256": "0".repeat(64),
                "sizeBytes": VALID_PNG.len(),
                "capturedAt": "2026-12-22T04:30:00.000Z",
                "humanExportApproved": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_path_disk["error"]["code"], "artifact_unverified");

    let db = state.db.as_ref().expect("server db");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_evidence_records \
             SET record_json = json_set(record_json, '$.staticPreflight.blockingCount', 1) \
             WHERE evidence_id = ?1",
            af_desk_db::rusqlite::params![static_id],
        )?;
        Ok(())
    })
    .expect("tamper stored static preflight");
    let (st, tampered_get) =
        send_json(port, "GET", &format!("/api/qa-evidence/{static_id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_strict_record_envelope(&tampered_get);
    assert_eq!(tampered_get["verdict"]["status"], "blocked_or_incomplete");

    let (st, superseded_list) = send_json(
        port,
        "GET",
        &format!(
            "/api/qa-evidence?currentBuildSha={}&currentDeclarationVersion=2026-12",
            "f".repeat(40)
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let superseded_rec = superseded_list["records"]
        .as_array()
        .expect("records")
        .iter()
        .find(|r| r["evidenceId"] == manual_id)
        .expect("manual record present");
    assert_eq!(
        superseded_rec["verdict"]["status"],
        "superseded_previous_build"
    );

    let legacy_raw_id = "../legacy/bad-id";
    db.create_qa_evidence(
        &json!({
            "evidenceId": legacy_raw_id,
            "projectId": "proj-mobile",
            "layer": "static_preflight",
            "hostCli": "manual_external",
            "externalManualHandoff": true,
            "unknownSecret": "must-not-leak",
            "rawDeviceSerial": "must-not-leak",
            "verdict": { "status": "observed_valid" },
            "artifacts": [{
                "artifactId": "legacy-img",
                "kind": "screenshot",
                "mimeType": "image/png",
                "relativePath": "shots/ok.png",
                "sha256": png_sha
            }]
        }),
        "desktop_owner:local-human",
    )
    .expect("insert legacy row");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE qa_evidence_records SET submitted_at = '2026-11-02T03:04:05.678901+00:00' \
             WHERE evidence_id = ?1",
            af_desk_db::rusqlite::params![legacy_raw_id],
        )?;
        conn.execute(
            "INSERT INTO qa_evidence_records \
             (evidence_id, project_id, layer, host_cli, external_manual_handoff, submitted_by, \
              submitted_at, verdict_status, record_json, created_seq) \
             VALUES ('qa-non-object', 'default', 'release_build', 'af-desk-server', 0, \
              'desktop_owner:local-human', '2026-11-02T03:04:05+00:00', 'recorded', '[]', 999)",
            [],
        )?;
        Ok(())
    })
    .expect("age legacy rows");

    let expected_alias = format!("qa-legacy-{}", sha256_lower_hex(legacy_raw_id.as_bytes()));
    let legacy_bad_step_id = "qa-legacy-bad-step-1";
    let mut legacy_bad_step = fixture["validRecordSamples"]["android_qa_observation"].clone();
    legacy_bad_step["evidenceId"] = json!(legacy_bad_step_id);
    legacy_bad_step["artifacts"] = json!([]);
    legacy_bad_step["transitions"][0]["stepId"] = json!("Tap login");
    legacy_bad_step["transitions"][0]["actionSent"] = json!(true);
    legacy_bad_step["transitions"][0]["verificationMatched"] = json!(false);
    legacy_bad_step["verdict"]["status"] = json!("observed_valid");
    db.create_qa_evidence(&legacy_bad_step, "desktop_owner:local-human")
        .expect("insert legacy bad step row");

    let (st, list_with_legacy) = send_json(port, "GET", "/api/qa-evidence", None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(list_with_legacy.get("items").is_none());
    let records = list_with_legacy["records"].as_array().expect("records");
    assert_eq!(records.len(), 11);
    assert!(!list_with_legacy.to_string().contains("must-not-leak"));
    let counts = &list_with_legacy["countsByLayer"];
    assert_eq!(counts["release_build"], 2);
    assert_eq!(counts["android_qa_observation"], 2);
    assert_eq!(counts["static_preflight"], 4);
    assert_eq!(counts["manual_verification"], 1);
    assert_eq!(counts["store_decision"], 2);
    let bad_step_entry = records
        .iter()
        .find(|r| r["evidenceId"] == legacy_bad_step_id)
        .expect("legacy bad step listed");
    assert_strict_record_envelope(bad_step_entry);
    assert_eq!(bad_step_entry["verdict"]["status"], "unverified_source");
    let valid_android_entry = records
        .iter()
        .find(|r| r["layer"] == "android_qa_observation" && r["evidenceId"] != legacy_bad_step_id)
        .expect("valid android record listed");
    assert_eq!(valid_android_entry["verdict"]["status"], "observed_valid");
    let (st, bad_step_detail) = send_json(
        port,
        "GET",
        &format!("/api/qa-evidence/{legacy_bad_step_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bad_step_detail["verdict"]["status"], "unverified_source");
    let legacy_entry = records
        .iter()
        .find(|r| r["evidenceId"] == expected_alias)
        .expect("legacy alias listed");
    assert_strict_record_envelope(legacy_entry);
    assert_eq!(legacy_entry["verdict"]["status"], "unverified_source");
    assert_eq!(legacy_entry["submittedAt"], "2026-11-02T03:04:05.678Z");
    let non_object = records
        .iter()
        .find(|r| r["evidenceId"] == "qa-non-object")
        .expect("row with a non-object body listed");
    assert_eq!(non_object["verdict"]["status"], "unverified_source");
    assert!(
        !legacy_entry["verdict"]["reasons"]
            .as_array()
            .expect("reasons")
            .is_empty()
    );

    let (st, legacy_detail) = send_json(
        port,
        "GET",
        &format!("/api/qa-evidence/{expected_alias}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(legacy_detail["verdict"]["status"], "unverified_source");

    let (st, img_bytes) = send_request(
        port,
        "GET",
        &format!("/api/qa-evidence/{expected_alias}/image?artifactId=legacy-img"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(img_bytes.as_slice(), VALID_PNG);

    let (st, missing_alias) = send_json(
        port,
        "GET",
        &format!("/api/qa-evidence/qa-legacy-{}", "0".repeat(64)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(missing_alias["error"]["code"], "evidence_not_found");

    let (st, bad_ev_id) = send_json(port, "GET", "/api/qa-evidence/..bad", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_ev_id["error"]["code"], "invalid_request");

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}
