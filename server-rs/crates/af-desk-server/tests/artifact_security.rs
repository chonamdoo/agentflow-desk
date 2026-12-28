#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::write::sha256_lower_hex;
use af_desk_server::artifact_security::{NOSNIFF_HEADER_VALUE, SANDBOXED_ARTIFACT_CSP};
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
const VALID_JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F'];
const VALID_WEBP: &[u8] = b"RIFF\x24\x00\x00\x00WEBPVP8 \x18\x00\x00\x00";
const VALID_GIF89: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct RawResponse {
    status: StatusCode,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-artsec-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send_request(
    port: u16,
    method: &str,
    path: &str,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> RawResponse {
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
    if let Some(ct) = content_type {
        builder = builder.header("content-type", ct);
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(body)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_ascii_lowercase(),
                v.to_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    RawResponse {
        status,
        headers,
        body,
    }
}

async fn send_json(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> (StatusCode, Value) {
    let resp = match body {
        Some(v) => {
            send_request(
                port,
                method,
                path,
                Some("application/json"),
                serde_json::to_vec(v).expect("encode json"),
            )
            .await
        }
        None => send_request(port, method, path, None, Vec::new()).await,
    };
    let parsed = serde_json::from_slice(&resp.body).unwrap_or(Value::Null);
    (resp.status, parsed)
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
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-sec".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: format!("inst-{label}"),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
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

fn assert_sandboxed_headers(resp: &RawResponse) {
    assert_eq!(
        resp.headers
            .get("content-security-policy")
            .map(String::as_str),
        Some(SANDBOXED_ARTIFACT_CSP)
    );
    assert_eq!(
        resp.headers
            .get("x-content-type-options")
            .map(String::as_str),
        Some(NOSNIFF_HEADER_VALUE)
    );
}

#[tokio::test]
async fn qa_evidence_image_enforces_sandbox_csp_and_nosniff_on_svg_spoofed_and_png() {
    let (port, root, data_dir, _state, srv_task) = start_test_server("qa-evidence").await;
    let repo_dir = root.join("repo");
    let (st, proj) = send_json(
        port,
        "POST",
        "/api/projects",
        Some(&json!({
            "name": "sec-proj",
            "path": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let shots_dir = data_dir.join("qa-evidence/shots");
    fs::create_dir_all(&shots_dir).expect("mkdir shots");

    let svg_bytes = b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"></svg>";
    fs::write(shots_dir.join("xss.svg"), svg_bytes).expect("write svg");
    let spoof_bytes = b"<script>alert(1)</script>";
    fs::write(shots_dir.join("spoof.png"), spoof_bytes).expect("write spoof");
    fs::write(shots_dir.join("valid.png"), VALID_PNG).expect("write png");

    let (st, svg_post_err) = send_json(
        port,
        "POST",
        "/api/qa-evidence",
        Some(&json!({
            "projectId": pid,
            "layer": "release_build",
            "hostCli": "manual_external",
            "build": {
                "platform": "android",
                "packageName": "com.example.sec",
                "sourceCommitSha": "a".repeat(40),
                "artifactSha256": "b".repeat(64),
                "versionCode": 1,
                "versionName": "1.0.0",
                "buildVariant": "release",
                "producer": "ci"
            },
            "artifacts": [{
                "artifactId": "svg-shot",
                "kind": "moru_screenshot_jpeg",
                "mimeType": "image/svg+xml",
                "relativePath": "shots/xss.svg",
                "sha256": sha256_lower_hex(svg_bytes),
                "sizeBytes": svg_bytes.len(),
                "capturedAt": "2026-12-22T04:30:00.000Z",
                "humanExportApproved": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(svg_post_err["error"]["code"], "invalid_request");

    let svg_rec = _state
        .db
        .as_ref()
        .expect("server db")
        .create_qa_evidence(
            &json!({
                "projectId": pid,
                "layer": "release_build",
                "artifacts": [{
                    "artifactId": "svg-shot",
                    "kind": "screenshot",
                    "mimeType": "image/svg+xml",
                    "relativePath": "shots/xss.svg",
                    "sha256": sha256_lower_hex(svg_bytes)
                }]
            }),
            "desktop_owner:local-human",
        )
        .expect("insert legacy svg record");
    let svg_id = svg_rec["evidenceId"].as_str().expect("svg evidenceId");

    let svg_resp = send_request(
        port,
        "GET",
        &format!("/api/qa-evidence/{svg_id}/image?artifactId=svg-shot"),
        None,
        Vec::new(),
    )
    .await;
    assert_eq!(svg_resp.status, StatusCode::OK);
    assert_sandboxed_headers(&svg_resp);
    assert_eq!(
        svg_resp.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert_eq!(
        svg_resp
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("attachment")
    );

    let (st, spoof_rec) = send_json(
        port,
        "POST",
        "/api/qa-evidence",
        Some(&json!({
            "projectId": pid,
            "layer": "release_build",
            "hostCli": "manual_external",
            "build": {
                "platform": "android",
                "packageName": "com.example.sec",
                "sourceCommitSha": "a".repeat(40),
                "artifactSha256": "b".repeat(64),
                "versionCode": 1,
                "versionName": "1.0.0",
                "buildVariant": "release",
                "producer": "ci"
            },
            "artifacts": [{
                "artifactId": "spoof-shot",
                "kind": "moru_screenshot_jpeg",
                "mimeType": "image/png",
                "relativePath": "shots/spoof.png",
                "sha256": sha256_lower_hex(spoof_bytes),
                "sizeBytes": spoof_bytes.len(),
                "capturedAt": "2026-12-22T04:30:00.000Z",
                "humanExportApproved": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let spoof_id = spoof_rec["evidenceId"].as_str().expect("spoof evidenceId");

    let spoof_resp = send_request(
        port,
        "GET",
        &format!("/api/qa-evidence/{spoof_id}/image?artifactId=spoof-shot"),
        None,
        Vec::new(),
    )
    .await;
    assert_eq!(spoof_resp.status, StatusCode::OK);
    assert_sandboxed_headers(&spoof_resp);
    assert_eq!(
        spoof_resp.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert_eq!(
        spoof_resp
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("attachment")
    );

    let (st, png_rec) = send_json(
        port,
        "POST",
        "/api/qa-evidence",
        Some(&json!({
            "projectId": pid,
            "layer": "release_build",
            "hostCli": "manual_external",
            "build": {
                "platform": "android",
                "packageName": "com.example.sec",
                "sourceCommitSha": "a".repeat(40),
                "artifactSha256": "b".repeat(64),
                "versionCode": 1,
                "versionName": "1.0.0",
                "buildVariant": "release",
                "producer": "ci"
            },
            "artifacts": [{
                "artifactId": "valid-shot",
                "kind": "moru_screenshot_jpeg",
                "mimeType": "image/png",
                "relativePath": "shots/valid.png",
                "sha256": sha256_lower_hex(VALID_PNG),
                "sizeBytes": VALID_PNG.len(),
                "capturedAt": "2026-12-22T04:30:00.000Z",
                "humanExportApproved": false
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let png_id = png_rec["evidenceId"].as_str().expect("png evidenceId");

    let png_resp = send_request(
        port,
        "GET",
        &format!("/api/qa-evidence/{png_id}/image?artifactId=valid-shot"),
        None,
        Vec::new(),
    )
    .await;
    assert_eq!(png_resp.status, StatusCode::OK);
    assert_sandboxed_headers(&png_resp);
    assert_eq!(
        png_resp.headers.get("content-type").map(String::as_str),
        Some("image/png")
    );
    assert_eq!(
        png_resp
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("inline")
    );
    assert_eq!(png_resp.body.as_slice(), VALID_PNG);

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn qa_node_upload_validates_image_magic_bytes_and_download_enforces_sandbox_csp() {
    let (port, root, data_dir, _state, srv_task) = start_test_server("qa-node").await;
    let repo_dir = root.join("repo");
    let (st, proj) = send_json(
        port,
        "POST",
        "/api/projects",
        Some(&json!({
            "name": "qa-sec-proj",
            "path": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, created) = send_json(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "projectId": pid,
            "afRun": "run-sec-1",
            "cardKey": "card-sec-1",
            "commitSha": "abc1234",
            "requiredPlatforms": ["android"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let qid = created["requestId"]
        .as_str()
        .expect("requestId")
        .to_string();
    let sha = created["payloadSha256"].as_str().expect("sha").to_string();

    let (st, _) = send_json(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/approve"),
        Some(&json!({ "expectedPayloadSha256": sha })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let forged_png = send_request(
        port,
        "PUT",
        &format!("/api/qa-node/jobs/{qid}/android/1/artifacts/xss.png"),
        Some("image/png"),
        b"<script>alert(1)</script>".to_vec(),
    )
    .await;
    assert_eq!(forged_png.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let forged_err: Value = serde_json::from_slice(&forged_png.body).expect("err json");
    assert_eq!(forged_err["error"]["code"], "invalid_image_signature");
    assert!(
        !data_dir
            .join(format!("qa-artifacts/{qid}/android/1/xss.png"))
            .exists()
    );

    let svg_upload = send_request(
        port,
        "PUT",
        &format!("/api/qa-node/jobs/{qid}/android/1/artifacts/xss.svg"),
        Some("image/svg+xml"),
        b"<svg onload=alert(1)></svg>".to_vec(),
    )
    .await;
    assert_eq!(svg_upload.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let svg_err: Value = serde_json::from_slice(&svg_upload.body).expect("err json");
    assert_eq!(svg_err["error"]["code"], "unsupported_image_type");
    assert!(
        !data_dir
            .join(format!("qa-artifacts/{qid}/android/1/xss.svg"))
            .exists()
    );

    let headerless_spoof = send_request(
        port,
        "PUT",
        &format!("/api/qa-node/jobs/{qid}/android/1/artifacts/noct.png"),
        None,
        b"<!doctype html><script>alert(1)</script>".to_vec(),
    )
    .await;
    assert_eq!(headerless_spoof.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert!(
        !data_dir
            .join(format!("qa-artifacts/{qid}/android/1/noct.png"))
            .exists()
    );

    for (name, mime, payload) in [
        ("shot.png", "image/png", VALID_PNG),
        ("shot.jpg", "image/jpeg", VALID_JPEG),
        ("shot.webp", "image/webp", VALID_WEBP),
        ("shot.gif", "image/gif", VALID_GIF89),
    ] {
        let ok = send_request(
            port,
            "PUT",
            &format!("/api/qa-node/jobs/{qid}/android/1/artifacts/{name}"),
            Some(mime),
            payload.to_vec(),
        )
        .await;
        assert_eq!(ok.status, StatusCode::OK, "valid {name} must succeed");
    }

    let html_bytes = b"<!doctype html><script>alert(1)</script>";
    let html_put = send_request(
        port,
        "PUT",
        &format!("/api/qa-node/jobs/{qid}/android/1/artifacts/report.html"),
        Some("text/html"),
        html_bytes.to_vec(),
    )
    .await;
    assert_eq!(html_put.status, StatusCode::OK);

    let html_get = send_request(
        port,
        "GET",
        &format!("/api/qa/requests/{qid}/jobs/android/1/artifacts/report.html"),
        None,
        Vec::new(),
    )
    .await;
    assert_eq!(html_get.status, StatusCode::OK);
    assert_sandboxed_headers(&html_get);
    assert_eq!(
        html_get.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert_eq!(
        html_get
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("attachment; filename=\"report.html\"")
    );
    assert_eq!(html_get.body.as_slice(), html_bytes);

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn session_artifacts_enforce_sandbox_csp_and_nosniff_for_html_svg_and_png() {
    let (port, root, data_dir, state, srv_task) = start_test_server("artifacts").await;
    let art_dir = data_dir.join("artifacts/s1");
    fs::create_dir_all(&art_dir).expect("mkdir artifacts");
    let html_bytes = b"<!doctype html><script>alert(1)</script>";
    let svg_bytes = b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"/>";
    fs::write(art_dir.join("page.html"), html_bytes).expect("write html");
    fs::write(art_dir.join("icon.svg"), svg_bytes).expect("write svg");
    fs::write(art_dir.join("spoof.png"), html_bytes).expect("write spoof");
    fs::write(art_dir.join("shot.png"), VALID_PNG).expect("write png");

    let repo_str = root.join("repo").display().to_string();
    state
        .db
        .as_ref()
        .expect("db")
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-sec', 'local', 'sec', 'sec', ?1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [&repo_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s1', 'p-sec', 'agent', '{\"kind\":\"human\"}', 'sec', 'wk', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'running', ?1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [&repo_str],
            )?;
            conn.execute(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
                 VALUES ('art-html', 'file', 'page.html', 'text/html', 'artifacts/s1/page.html', 40, 'p-sec', 's1', '2026-12-01T00:00:01Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
                 VALUES ('art-svg', 'image', 'icon.svg', 'image/svg+xml', 'artifacts/s1/icon.svg', 62, 'p-sec', 's1', '2026-12-01T00:00:02Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
                 VALUES ('art-spoof', 'image', 'spoof.png', 'image/png', 'artifacts/s1/spoof.png', 40, 'p-sec', 's1', '2026-12-01T00:00:03Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
                 VALUES ('art-png', 'image', 'shot.png', 'image/png', 'artifacts/s1/shot.png', 20, 'p-sec', 's1', '2026-12-01T00:00:04Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed artifacts");

    let html_resp = send_request(port, "GET", "/api/artifacts/art-html", None, Vec::new()).await;
    assert_eq!(html_resp.status, StatusCode::OK);
    assert_sandboxed_headers(&html_resp);
    assert_eq!(
        html_resp.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert_eq!(
        html_resp
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("attachment; filename=\"page.html\"")
    );

    let svg_resp = send_request(port, "GET", "/api/artifacts/art-svg", None, Vec::new()).await;
    assert_eq!(svg_resp.status, StatusCode::OK);
    assert_sandboxed_headers(&svg_resp);
    assert_eq!(
        svg_resp.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert_eq!(
        svg_resp
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("attachment; filename=\"icon.svg\"")
    );

    let spoof_resp = send_request(port, "GET", "/api/artifacts/art-spoof", None, Vec::new()).await;
    assert_eq!(spoof_resp.status, StatusCode::OK);
    assert_sandboxed_headers(&spoof_resp);
    assert_eq!(
        spoof_resp.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert_eq!(
        spoof_resp
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("attachment; filename=\"spoof.png\"")
    );

    let png_resp = send_request(port, "GET", "/api/artifacts/art-png", None, Vec::new()).await;
    assert_eq!(png_resp.status, StatusCode::OK);
    assert_sandboxed_headers(&png_resp);
    assert_eq!(
        png_resp.headers.get("content-type").map(String::as_str),
        Some("image/png")
    );
    assert_eq!(
        png_resp
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("inline; filename=\"shot.png\"")
    );
    assert_eq!(png_resp.body.as_slice(), VALID_PNG);

    let csv_resp = send_request(
        port,
        "GET",
        "/api/usage/export.csv?from=2026-12-01&to=2026-12-01",
        None,
        Vec::new(),
    )
    .await;
    assert_eq!(csv_resp.status, StatusCode::OK);
    assert_sandboxed_headers(&csv_resp);

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn session_artifacts_preserve_utf8_and_sanitize_control_filenames() {
    let (port, root, data_dir, state, srv_task) = start_test_server("artifacts-disp").await;
    let art_dir = data_dir.join("artifacts/s-disp");
    fs::create_dir_all(&art_dir).expect("mkdir artifacts");
    fs::write(art_dir.join("korean.png"), VALID_PNG).expect("write korean");
    fs::write(art_dir.join("ctrl.png"), VALID_PNG).expect("write ctrl");

    let repo_str = root.join("repo").display().to_string();
    state
        .db
        .as_ref()
        .expect("db")
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-disp', 'local', 'disp', 'disp', ?1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [&repo_str],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-disp', 'p-disp', 'agent', '{\"kind\":\"human\"}', 'disp', 'wk', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'running', ?1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [&repo_str],
            )?;
            conn.execute(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
                 VALUES ('art-ko', 'image', '결과.png', 'image/png', 'artifacts/s-disp/korean.png', 20, 'p-disp', 's-disp', '2026-12-01T00:00:01Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
                 VALUES ('art-ctrl', 'image', ?1, 'image/png', 'artifacts/s-disp/ctrl.png', 20, 'p-disp', 's-disp', '2026-12-01T00:00:02Z')",
                ["bad\x00name\x7f.png"],
            )?;
            Ok(())
        })
        .expect("seed artifacts");

    let ko_resp = send_request(port, "GET", "/api/artifacts/art-ko", None, Vec::new()).await;
    assert_eq!(ko_resp.status, StatusCode::OK);
    assert_sandboxed_headers(&ko_resp);
    assert_eq!(
        ko_resp
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("inline; filename=\"__.png\"; filename*=UTF-8''%EA%B2%B0%EA%B3%BC.png")
    );
    assert_eq!(ko_resp.body.as_slice(), VALID_PNG);

    let ctrl_resp = send_request(port, "GET", "/api/artifacts/art-ctrl", None, Vec::new()).await;
    assert_eq!(ctrl_resp.status, StatusCode::OK);
    assert_sandboxed_headers(&ctrl_resp);
    assert_eq!(
        ctrl_resp
            .headers
            .get("content-disposition")
            .map(String::as_str),
        Some("inline; filename=\"bad_name_.png\"")
    );
    assert_eq!(ctrl_resp.body.as_slice(), VALID_PNG);

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}

async fn send_request_with_headers(
    port: u16,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    include_auth: bool,
) -> RawResponse {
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
    if include_auth {
        builder = builder.header("authorization", format!("Bearer {TEST_TOKEN}"));
    }
    for &(name, value) in extra_headers {
        builder = builder.header(name, value);
    }
    let req = builder
        .body(Full::new(bytes::Bytes::new()))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
    let status = resp.status();
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_ascii_lowercase(),
                v.to_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let body = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    RawResponse {
        status,
        headers,
        body,
    }
}

#[tokio::test]
async fn file_viewer_f1_f2_f3_f4_f7_end_to_end() {
    let (port, root, data_dir, state, srv_task) = start_test_server("file-viewer").await;
    let repo = root.join("repo");
    let outside = root.join("outside");
    fs::create_dir_all(repo.join(".git")).expect("mkdir .git");
    fs::create_dir_all(repo.join("Tool.app/Contents/MacOS")).expect("mkdir app bundle");
    fs::create_dir_all(&outside).expect("mkdir outside");
    fs::write(outside.join("secret.txt"), b"OUTSIDE").expect("write outside");
    fs::write(repo.join(".env.local"), b"SECRET=1").expect("write env");
    fs::write(repo.join(".git/config"), b"[core]").expect("write git config");
    fs::write(repo.join("id_rsa"), b"PRIVATE KEY").expect("write id_rsa");
    fs::write(repo.join("range.txt"), b"0123456789").expect("write range");
    fs::write(repo.join("photo.png"), VALID_PNG).expect("write png");
    fs::write(repo.join("run.sh"), b"#!/bin/sh\necho hi\n").expect("write sh");
    fs::write(repo.join("tool.exe"), b"MZstub").expect("write exe");
    fs::write(repo.join("Tool.app/Contents/MacOS/Tool"), b"bin").expect("write app bin");
    let exec_plain = repo.join("plain_exec");
    fs::write(&exec_plain, b"echo ok\n").expect("write plain exec");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exec_plain, fs::Permissions::from_mode(0o755)).expect("chmod 755");
    }
    fs::write(
        repo.join("evil.html"),
        b"<!DOCTYPE html><html><body><h1>Title</h1><script>alert(1)</script><img src=\"https://evil.example/a\" onerror=\"alert(2)\"><a href=\"javascript:alert(3)\">x</a><foreignObject>z</foreignObject></body></html>",
    )
    .expect("write html");
    fs::write(
        repo.join("evil.svg"),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\" onload=\"alert(1)\"><script>alert(2)</script><foreignObject><p>x</p></foreignObject><image href=\"https://evil.example/i.png\" /><circle cx=\"5\" cy=\"5\" r=\"3\" fill=\"#000\" /></svg>",
    )
    .expect("write svg");
    let hard_orig = repo.join("hard_orig.txt");
    let hard_link = repo.join("hard_link.txt");
    fs::write(&hard_orig, b"HARD").expect("write hard orig");
    fs::hard_link(&hard_orig, &hard_link).expect("hard link");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.join("secret.txt"), repo.join("sym_out.txt"))
            .expect("symlink out");
        std::os::unix::fs::symlink(repo.join("range.txt"), repo.join("sym_in.txt"))
            .expect("symlink in");
        std::os::unix::fs::symlink(
            outside.join("does_not_exist.txt"),
            repo.join("dangling.txt"),
        )
        .expect("dangling symlink");
    }

    let art_dir = data_dir.join("artifacts/s-fv");
    fs::create_dir_all(&art_dir).expect("mkdir art");
    let art_orig = art_dir.join("a1.png");
    let art_hard = art_dir.join("a1_hard.png");
    fs::write(&art_orig, VALID_PNG).expect("write art");
    fs::hard_link(&art_orig, &art_hard).expect("hard link art");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let art_exec = art_dir.join("exec.png");
        fs::write(&art_exec, VALID_PNG).expect("write exec png");
        fs::set_permissions(&art_exec, fs::Permissions::from_mode(0o755)).expect("chmod exec png");
    }

    let repo_str = repo.display().to_string();
    let db = state.db.as_ref().expect("db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p-fv', 'local', 'fv', 'fv', ?1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [&repo_str],
        )?;
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-fv', 'p-fv', 'agent', '{\"kind\":\"human\"}', 'fv', 'wk', '{\"kind\":\"repo\"}', 'claude', 'assisted', 'running', ?1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [&repo_str],
        )?;
        conn.execute(
            "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
             VALUES ('art-hard', 'image', 'a1.png', 'image/png', 'artifacts/s-fv/a1.png', 20, 'p-fv', 's-fv', '2026-12-01T00:00:01Z')",
            [],
        )?;
        #[cfg(unix)]
        conn.execute(
            "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
             VALUES ('art-exec-png', 'image', 'exec.png', 'image/png', 'artifacts/s-fv/exec.png', 16, 'p-fv', 's-fv', '2026-12-01T00:00:02Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed db");

    let before_counts: (i64, i64, i64) = db
        .with_conn(|conn| {
            let s: i64 = conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
            let m: i64 = conn.query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))?;
            let a: i64 = conn.query_row("SELECT COUNT(*) FROM artifacts", [], |r| r.get(0))?;
            Ok((s, m, a))
        })
        .expect("count before");

    let unauth = send_request_with_headers(
        port,
        "GET",
        "/api/projects/p-fv/files/meta?path=range.txt",
        &[],
        false,
    )
    .await;
    assert_eq!(unauth.status, StatusCode::UNAUTHORIZED);

    let missing_proj = send_request_with_headers(
        port,
        "GET",
        "/api/projects/no-such-proj/files/meta?path=range.txt",
        &[],
        true,
    )
    .await;
    assert_eq!(missing_proj.status, StatusCode::NOT_FOUND);

    for blocked in [
        "..%2Foutside%2Fsecret.txt",
        "sub%5Csecret.txt",
        ".env.local",
        ".git%2Fconfig",
        "id_rsa",
        "hard_link.txt",
        "hard_orig.txt",
        #[cfg(unix)]
        "sym_out.txt",
        #[cfg(unix)]
        "sym_in.txt",
    ] {
        let resp = send_request_with_headers(
            port,
            "GET",
            &format!("/api/projects/p-fv/files/meta?path={blocked}"),
            &[],
            true,
        )
        .await;
        assert!(
            matches!(resp.status, StatusCode::FORBIDDEN | StatusCode::BAD_REQUEST),
            "expected deny for {blocked}, got {}",
            resp.status
        );
    }

    for sess_blocked in [
        ".env.local",
        "id_rsa",
        "hard_link.txt",
        #[cfg(unix)]
        "sym_in.txt",
    ] {
        let resp = send_request_with_headers(
            port,
            "GET",
            &format!("/api/sessions/s-fv/files/content?path={sess_blocked}"),
            &[],
            true,
        )
        .await;
        assert_eq!(
            resp.status,
            StatusCode::FORBIDDEN,
            "session file content must block {sess_blocked}"
        );
    }

    let art_hard_resp =
        send_request_with_headers(port, "GET", "/api/artifacts/art-hard", &[], true).await;
    assert_eq!(art_hard_resp.status, StatusCode::FORBIDDEN);

    #[cfg(unix)]
    {
        let art_exec_resp =
            send_request_with_headers(port, "GET", "/api/artifacts/art-exec-png", &[], true).await;
        assert_eq!(art_exec_resp.status, StatusCode::OK);
        assert_eq!(
            art_exec_resp
                .headers
                .get("content-type")
                .map(String::as_str),
            Some("application/octet-stream")
        );
        assert!(
            art_exec_resp
                .headers
                .get("content-disposition")
                .is_some_and(|d| d.starts_with("attachment;"))
        );

        let dangling_cfg = send_request_with_headers(
            port,
            "GET",
            "/api/files?root=project&projectId=p-fv&path=dangling.txt",
            &[],
            true,
        )
        .await;
        assert_eq!(dangling_cfg.status, StatusCode::FORBIDDEN);
        let sess_norm = send_request_with_headers(
            port,
            "GET",
            "/api/sessions/s-fv/files/content?path=.%2F%2Frange.txt",
            &[],
            true,
        )
        .await;
        assert_eq!(sess_norm.status, StatusCode::OK);
    }

    let meta_resp = send_request_with_headers(
        port,
        "GET",
        "/api/projects/p-fv/files/meta?path=range.txt",
        &[],
        true,
    )
    .await;
    assert_eq!(meta_resp.status, StatusCode::OK);
    let meta_json: Value = serde_json::from_slice(&meta_resp.body).expect("meta json");
    let first_etag = meta_json["etag"].as_str().expect("etag").to_string();
    assert_eq!(meta_json["sizeBytes"], 10);
    assert_eq!(meta_json["viewerKind"], "code");
    assert_eq!(meta_json["previewable"], true);

    let range_resp = send_request_with_headers(
        port,
        "GET",
        "/api/projects/p-fv/files/raw?path=range.txt",
        &[("range", "bytes=0-3")],
        true,
    )
    .await;
    assert_eq!(range_resp.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        range_resp.headers.get("content-range").map(String::as_str),
        Some("bytes 0-3/10")
    );
    assert_eq!(
        range_resp.headers.get("etag").map(String::as_str),
        Some(first_etag.as_str())
    );
    assert_eq!(
        range_resp
            .headers
            .get("x-content-type-options")
            .map(String::as_str),
        Some("nosniff")
    );
    assert_eq!(
        range_resp.headers.get("cache-control").map(String::as_str),
        Some("private, no-store")
    );
    assert_eq!(range_resp.body.as_slice(), b"0123");

    let oob_resp = send_request_with_headers(
        port,
        "GET",
        "/api/projects/p-fv/files/raw?path=range.txt",
        &[("range", "bytes=99-120")],
        true,
    )
    .await;
    assert_eq!(oob_resp.status, StatusCode::RANGE_NOT_SATISFIABLE);

    fs::write(repo.join("range.txt"), b"ABCDEFGHIJKLMN").expect("replace range");
    let stale_im = send_request_with_headers(
        port,
        "GET",
        "/api/projects/p-fv/files/raw?path=range.txt",
        &[("range", "bytes=4-7"), ("if-match", &first_etag)],
        true,
    )
    .await;
    assert_eq!(stale_im.status, StatusCode::PRECONDITION_FAILED);

    let stale_ir = send_request_with_headers(
        port,
        "GET",
        "/api/projects/p-fv/files/raw?path=range.txt",
        &[("range", "bytes=4-7"), ("if-range", &first_etag)],
        true,
    )
    .await;
    assert_eq!(stale_ir.status, StatusCode::OK);
    assert_eq!(stale_ir.body.as_slice(), b"ABCDEFGHIJKLMN");

    let html_preview = send_request_with_headers(
        port,
        "GET",
        "/api/projects/p-fv/files/preview?path=evil.html",
        &[],
        true,
    )
    .await;
    assert_eq!(html_preview.status, StatusCode::OK);
    assert_eq!(
        html_preview
            .headers
            .get("content-security-policy")
            .map(String::as_str),
        Some(af_desk_server::file_viewer::FILE_PREVIEW_CSP)
    );
    assert_eq!(
        html_preview
            .headers
            .get("x-content-type-options")
            .map(String::as_str),
        Some("nosniff")
    );
    assert_eq!(
        html_preview
            .headers
            .get("referrer-policy")
            .map(String::as_str),
        Some("no-referrer")
    );
    let html_body = String::from_utf8_lossy(&html_preview.body).to_ascii_lowercase();
    for banned in [
        "<script",
        "onerror",
        "javascript:",
        "<foreignobject",
        "https://",
    ] {
        assert!(!html_body.contains(banned), "found {banned} in {html_body}");
    }
    assert!(html_body.contains("<h1>title</h1>"));

    let svg_preview = send_request_with_headers(
        port,
        "GET",
        "/api/projects/p-fv/files/preview?path=evil.svg",
        &[],
        true,
    )
    .await;
    assert_eq!(svg_preview.status, StatusCode::OK);
    assert_eq!(
        svg_preview
            .headers
            .get("content-security-policy")
            .map(String::as_str),
        Some(af_desk_server::file_viewer::FILE_PREVIEW_CSP)
    );
    let svg_body = String::from_utf8_lossy(&svg_preview.body).to_ascii_lowercase();
    for banned in [
        "<script",
        "onload",
        "<foreignobject",
        "evil.example",
        "<image",
    ] {
        assert!(!svg_body.contains(banned), "found {banned} in {svg_body}");
    }
    assert!(svg_body.contains("<circle"));

    let raw_html = send_request_with_headers(
        port,
        "GET",
        "/api/projects/p-fv/files/raw?path=evil.html",
        &[],
        true,
    )
    .await;
    assert_eq!(raw_html.status, StatusCode::OK);
    assert_eq!(
        raw_html.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert!(
        raw_html
            .headers
            .get("content-disposition")
            .is_some_and(|d| d.starts_with("attachment;"))
    );

    let non_markup_preview = send_request_with_headers(
        port,
        "GET",
        "/api/projects/p-fv/files/preview?path=photo.png",
        &[],
        true,
    )
    .await;
    assert_eq!(
        non_markup_preview.status,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    for exec_path in [
        "run.sh",
        "tool.exe",
        "Tool.app%2FContents%2FMacOS%2FTool",
        #[cfg(unix)]
        "plain_exec",
    ] {
        let m = send_request_with_headers(
            port,
            "GET",
            &format!("/api/projects/p-fv/files/meta?path={exec_path}"),
            &[],
            true,
        )
        .await;
        assert_eq!(m.status, StatusCode::OK, "{exec_path}");
        let mj: Value = serde_json::from_slice(&m.body).expect("exec meta json");
        assert_eq!(mj["isExecutable"], true, "{exec_path}");
        assert_eq!(mj["viewerKind"], "executable", "{exec_path}");
        assert_eq!(mj["previewable"], false, "{exec_path}");

        let r = send_request_with_headers(
            port,
            "GET",
            &format!("/api/projects/p-fv/files/raw?path={exec_path}"),
            &[],
            true,
        )
        .await;
        assert_eq!(r.status, StatusCode::OK, "{exec_path}");
        assert!(
            r.headers
                .get("content-disposition")
                .is_some_and(|d| d.starts_with("attachment;")),
            "expected attachment for {exec_path}: {:?}",
            r.headers.get("content-disposition")
        );
    }

    let gallery =
        send_request_with_headers(port, "GET", "/api/projects/p-fv/files/gallery", &[], true).await;
    assert_eq!(gallery.status, StatusCode::OK);
    let g_json: Value = serde_json::from_slice(&gallery.body).expect("gallery json");
    let paths: Vec<&str> = g_json["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|i| i["path"].as_str())
        .collect();
    assert!(paths.contains(&"photo.png"), "{paths:?}");
    assert!(paths.contains(&"range.txt"), "{paths:?}");
    assert!(paths.contains(&"evil.html"), "{paths:?}");
    assert!(paths.contains(&"evil.svg"), "{paths:?}");
    for excluded in [
        ".env.local",
        "id_rsa",
        "hard_link.txt",
        "hard_orig.txt",
        "sym_out.txt",
        "sym_in.txt",
        "run.sh",
        "tool.exe",
        "plain_exec",
    ] {
        assert!(
            !paths.contains(&excluded),
            "gallery leaked {excluded}: {paths:?}"
        );
    }
    let indices: Vec<u64> = g_json["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|i| i["index"].as_u64())
        .collect();
    let expected_indices: Vec<u64> = (0..indices.len() as u64).collect();
    assert_eq!(indices, expected_indices);

    let after_counts: (i64, i64, i64) = db
        .with_conn(|conn| {
            let s: i64 = conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
            let m: i64 = conn.query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))?;
            let a: i64 = conn.query_row("SELECT COUNT(*) FROM artifacts", [], |r| r.get(0))?;
            Ok((s, m, a))
        })
        .expect("count after");
    assert_eq!(before_counts, after_counts);

    srv_task.abort();
    let _ = fs::remove_dir_all(&root);
}
