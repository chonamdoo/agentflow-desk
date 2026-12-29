#![forbid(unsafe_code)]

use std::fs;
use std::io::{Read as _, Write as _};
use std::net::TcpListener as StdTcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::write::{now_iso, sha256_lower_hex};
use af_desk_server::capability::Capability;
use af_desk_server::chat_attachments::encode_base64;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[path = "common/fake_provider.rs"]
pub mod fake_provider;

const TOKEN: &str = "smalls-parity-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

const ONE_BY_ONE_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

struct Harness {
    server: RunningServer,
    data_dir: PathBuf,
    discovery_bin: PathBuf,
    discovery_home: PathBuf,
    root: PathBuf,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-smalls-{label}-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        Self::boot(root).await
    }

    async fn restart(self) -> Self {
        self.server.shutdown().await;
        Self::boot(self.root).await
    }

    async fn boot(root: PathBuf) -> Self {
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
            migrations_dir: Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle"),
            ),
            version: "0.0.0-smalls".to_string(),
            instance_id: "smalls-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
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

        Self {
            server,
            data_dir,
            discovery_bin,
            discovery_home,
            root,
        }
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn send_req(
    port: u16,
    token: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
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
        .method(method.parse::<Method>().expect("method"))
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"));
    let payload = if let Some(raw) = body {
        builder = builder.header("content-type", "application/json");
        raw.as_bytes().to_vec()
    } else {
        Vec::new()
    };
    let req = builder.body(Full::new(Bytes::from(payload))).expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw_bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let json_val = serde_json::from_slice(&raw_bytes).unwrap_or_else(|_| json!({}));
    (status, json_val)
}

async fn fetch_raw(port: u16, token: &str, path: &str) -> (StatusCode, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read");
    let sep = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("http headers");
    let head = String::from_utf8_lossy(&buf[..sep]);
    let code: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(500);
    (
        StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        buf[sep + 4..].to_vec(),
    )
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms).expect("chmod");
    }
}

fn spawn_mock_image_http_server(expected_auth_header: &'static str) -> String {
    let listener = StdTcpListener::bind("127.0.0.1:0").expect("bind mock http");
    let addr = listener.local_addr().expect("addr");
    let png_b64 = encode_base64(ONE_BY_ONE_PNG);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut s = stream;
            let mut buf = [0u8; 8192];
            let Ok(n) = s.read(&mut buf) else {
                continue;
            };
            let req = String::from_utf8_lossy(&buf[..n]);
            let lower = req.to_ascii_lowercase();
            let authorized = lower.contains(&expected_auth_header.to_ascii_lowercase());
            let body = if !authorized {
                json!({ "error": { "message": "missing key" } }).to_string()
            } else if req.starts_with("POST /v1/images/generations") {
                json!({ "data": [{ "b64_json": png_b64 }] }).to_string()
            } else if req.contains("generateContent") {
                json!({
                    "candidates": [{
                        "content": {
                            "parts": [{
                                "inlineData": {
                                    "mimeType": "image/png",
                                    "data": png_b64
                                }
                            }]
                        }
                    }]
                })
                .to_string()
            } else {
                json!({ "error": "not found" }).to_string()
            };
            let status_line = if authorized {
                "HTTP/1.1 200 OK"
            } else {
                "HTTP/1.1 401 Unauthorized"
            };
            let resp = format!(
                "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });
    format!("http://{addr}")
}

fn spawn_recording_image_server() -> (String, std::sync::mpsc::Receiver<Value>) {
    let listener = StdTcpListener::bind("127.0.0.1:0").expect("bind recording http");
    let addr = listener.local_addr().expect("addr");
    let png_b64 = encode_base64(ONE_BY_ONE_PNG);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut raw = Vec::new();
            let mut buf = [0u8; 8192];
            let body = loop {
                let Ok(n) = stream.read(&mut buf) else {
                    break None;
                };
                if n == 0 {
                    break None;
                }
                raw.extend_from_slice(&buf[..n]);
                let Some(head_end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
                    continue;
                };
                if let Ok(body) = serde_json::from_slice::<Value>(&raw[head_end + 4..]) {
                    break Some(body);
                }
            };
            let Some(body) = body else {
                continue;
            };
            let reply = if body.get("contents").is_some() {
                json!({ "candidates": [{ "content": { "parts": [{
                    "inlineData": { "mimeType": "image/png", "data": png_b64 }
                }] } }] })
            } else {
                json!({ "data": [{ "b64_json": png_b64 }] })
            }
            .to_string();
            let _ = tx.send(body);
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .as_bytes(),
            );
        }
    });
    (format!("http://{addr}"), rx)
}

#[tokio::test]
async fn images_test_asks_for_the_saved_size_and_quality() {
    let h = Harness::start("img-output").await;
    let (api, requests) = spawn_recording_image_server();
    h.server
        .state()
        .batch2_state
        .set_test_image_api_bases(Some(format!("{api}/v1")), Some(api));
    for key in ["openai.apiKey", "gemini.apiKey"] {
        let (status, body) = send_req(
            h.port(),
            TOKEN,
            "PUT",
            &format!("/api/secrets/{key}"),
            Some(r#"{"value":"test-key"}"#),
        )
        .await;
        assert!(status.is_success(), "save {key}: {body}");
    }
    let saved = json!({
        "defaultSize": "1536x1024",
        "quality": "high",
        "projects": { "proj-a": { "defaultSize": "1024x1536", "quality": "medium" } }
    });
    let unknown = json!({ "defaultSize": "9x9" });
    for (settings, request, size, quality, aspect_ratio) in [
        (json!({}), json!({}), "1024x1024", "low", "1:1"),
        (
            json!({ "quality": "auto" }),
            json!({}),
            "1024x1024",
            "low",
            "1:1",
        ),
        (
            json!({ "quality": "auto", "qualityChosen": true }),
            json!({}),
            "1024x1024",
            "auto",
            "1:1",
        ),
        (
            json!({ "quality": "auto", "qualityChosen": "true" }),
            json!({}),
            "1024x1024",
            "low",
            "1:1",
        ),
        (saved.clone(), json!({}), "1536x1024", "high", "3:2"),
        (
            saved,
            json!({ "projectId": "proj-a" }),
            "1024x1536",
            "medium",
            "2:3",
        ),
        (unknown, json!({}), "1024x1024", "low", "1:1"),
    ] {
        fs::write(
            h.data_dir.join("settings.json"),
            json!({ "imageGeneration": settings }).to_string(),
        )
        .expect("settings");
        for engine in ["openai", "gemini"] {
            let mut body = request.clone();
            body["engine"] = json!(engine);
            body["generate"] = json!(true);
            let (status, reply) = send_req(
                h.port(),
                TOKEN,
                "POST",
                "/api/images/test",
                Some(&body.to_string()),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{engine}: {reply}");
            assert_eq!(reply["ok"], true, "{engine}: {reply}");
            let sent = requests
                .recv_timeout(Duration::from_secs(5))
                .expect("image request");
            if engine == "openai" {
                assert_eq!(sent["size"], size);
                assert_eq!(sent["quality"], quality);
            } else {
                assert_eq!(
                    sent["generationConfig"]["imageConfig"]["aspectRatio"],
                    aspect_ratio
                );
            }
        }
    }
}

async fn record_image_requests(h: &Harness) -> std::sync::mpsc::Receiver<Value> {
    let (api, requests) = spawn_recording_image_server();
    h.server
        .state()
        .batch2_state
        .set_test_image_api_bases(Some(format!("{api}/v1")), Some(api));
    let (status, body) = send_req(
        h.port(),
        TOKEN,
        "PUT",
        "/api/secrets/openai.apiKey",
        Some(r#"{"value":"test-key"}"#),
    )
    .await;
    assert!(status.is_success(), "save key: {body}");
    requests
}

async fn assert_shown_and_sent_quality(
    h: &Harness,
    requests: &std::sync::mpsc::Receiver<Value>,
    project: Option<&str>,
    want: &str,
) {
    let (status, settings) = send_req(h.port(), TOKEN, "GET", "/api/settings", None).await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    let images = &settings["imageGeneration"];
    let shown = match project {
        Some(id) => &images["projects"][id]["quality"],
        None => &images["quality"],
    };
    assert_eq!(*shown, want, "shown for {project:?}: {images}");
    assert!(
        !images.to_string().contains("qualityChosen"),
        "the mark stays in the server: {images}"
    );

    let mut body = json!({ "engine": "openai", "generate": true });
    if let Some(id) = project {
        body["projectId"] = json!(id);
    }
    let (status, reply) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(&body.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["ok"], true, "{reply}");
    let sent = requests
        .recv_timeout(Duration::from_secs(5))
        .expect("image request");
    assert_eq!(sent["quality"], want, "sent for {project:?}");
}

fn stored_images(h: &Harness) -> Value {
    let raw = fs::read_to_string(h.data_dir.join("settings.json")).expect("settings");
    let settings: Value = serde_json::from_str(&raw).expect("settings json");
    settings["imageGeneration"].clone()
}

async fn patch_images(h: &Harness, images: Value) {
    let patch = json!({ "imageGeneration": images }).to_string();
    let (status, body) = send_req(h.port(), TOKEN, "PATCH", "/api/settings", Some(&patch)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn images_quality_auto_counts_only_when_picked_and_saved_by_this_server() {
    let h = Harness::start("img-auto").await;
    let old = json!({
        "imageGeneration": {
            "quality": "auto",
            "projects": { "proj-a": { "quality": "auto" } }
        }
    })
    .to_string();
    fs::write(h.data_dir.join("settings.json"), &old).expect("old settings");
    let requests = record_image_requests(&h).await;
    assert_shown_and_sent_quality(&h, &requests, None, "low").await;
    assert_shown_and_sent_quality(&h, &requests, Some("proj-a"), "low").await;
    assert_eq!(
        fs::read_to_string(h.data_dir.join("settings.json")).expect("settings"),
        old,
        "reading must not rewrite the old file"
    );

    patch_images(&h, json!({ "dailyCap": 40 })).await;
    assert_shown_and_sent_quality(&h, &requests, None, "low").await;
    assert_eq!(stored_images(&h)["quality"], "auto");
    assert!(!stored_images(&h).to_string().contains("qualityChosen"));

    patch_images(
        &h,
        json!({ "projects": { "proj-a": { "dailyCap": 7, "quality": "low" } } }),
    )
    .await;
    assert_shown_and_sent_quality(&h, &requests, Some("proj-a"), "low").await;
    assert!(!stored_images(&h).to_string().contains("qualityChosen"));

    patch_images(&h, json!({ "quality": "auto" })).await;
    assert_shown_and_sent_quality(&h, &requests, None, "auto").await;
    assert_shown_and_sent_quality(&h, &requests, Some("proj-a"), "low").await;

    patch_images(
        &h,
        json!({ "projects": { "proj-a": { "quality": "auto" } } }),
    )
    .await;
    assert_shown_and_sent_quality(&h, &requests, Some("proj-a"), "auto").await;

    let h = h.restart().await;
    let requests = record_image_requests(&h).await;
    assert_shown_and_sent_quality(&h, &requests, None, "auto").await;
    assert_shown_and_sent_quality(&h, &requests, Some("proj-a"), "auto").await;

    for quality in ["low", "medium", "high"] {
        patch_images(&h, json!({ "quality": quality })).await;
        assert_shown_and_sent_quality(&h, &requests, None, quality).await;
    }
    h.shutdown().await;
}

#[tokio::test]
async fn images_test_without_saved_settings_shows_and_sends_low_quality() {
    let h = Harness::start("img-unsaved").await;
    let requests = record_image_requests(&h).await;
    assert_shown_and_sent_quality(&h, &requests, None, "low").await;
    patch_images(&h, json!({ "dailyCap": 9 })).await;
    let stored = stored_images(&h);
    assert!(
        stored.get("quality").is_none(),
        "a filled-in value must not be saved: {stored}"
    );
    assert_shown_and_sent_quality(&h, &requests, None, "low").await;
    h.shutdown().await;
}

#[tokio::test]
async fn images_connection_test_e2e_covers_engines_artifacts_and_negative_inputs() {
    let h = Harness::start("img-test").await;
    let openai_mock = spawn_mock_image_http_server("authorization: bearer sk-openai-test");
    let gemini_mock = spawn_mock_image_http_server("x-goog-api-key: gem-key-test");
    h.server
        .state()
        .batch2_state
        .set_test_image_api_bases(Some(format!("{openai_mock}/v1")), Some(gemini_mock));

    let (status_bad_eng, body_bad_eng) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"invalid-eng"}"#),
    )
    .await;
    assert_eq!(status_bad_eng, StatusCode::BAD_REQUEST);
    assert_eq!(body_bad_eng["error"]["code"], "invalid_image_engine");

    let (status_bad_proj, body_bad_proj) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"projectId":"../escape"}"#),
    )
    .await;
    assert_eq!(status_bad_proj, StatusCode::BAD_REQUEST);
    assert_eq!(body_bad_proj["error"]["code"], "invalid_image_test_request");

    let (status_no_eng, body_no_eng) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"openai"}"#),
    )
    .await;
    assert_eq!(status_no_eng, StatusCode::OK);
    assert_eq!(body_no_eng["ok"], false);
    assert_eq!(body_no_eng["error"]["code"], "no_image_engine");

    let _ = send_req(
        h.port(),
        TOKEN,
        "PUT",
        "/api/secrets/openai.apiKey",
        Some(r#"{"value":"sk-openai-test"}"#),
    )
    .await;
    let _ = send_req(
        h.port(),
        TOKEN,
        "PUT",
        "/api/secrets/gemini.apiKey",
        Some(r#"{"value":"gem-key-test"}"#),
    )
    .await;

    let (status_dry, body_dry) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"gemini","generate":false}"#),
    )
    .await;
    assert_eq!(status_dry, StatusCode::OK);
    assert_eq!(body_dry["ok"], true);
    assert_eq!(body_dry["engine"], "gemini");
    assert!(body_dry.get("artifact").is_none());

    let (engines_st, engines_body) =
        send_req(h.port(), TOKEN, "GET", "/api/images/engines", None).await;
    assert_eq!(engines_st, StatusCode::OK);
    let advertised_openai_model = engines_body["engines"]
        .as_array()
        .expect("engines")
        .iter()
        .find(|e| e["id"] == "openai")
        .and_then(|e| e["defaultModel"].as_str())
        .expect("openai defaultModel")
        .to_string();

    let (status_oai, body_oai) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"openai","generate":true}"#),
    )
    .await;
    assert_eq!(status_oai, StatusCode::OK, "openai resp: {body_oai}");
    assert_eq!(body_oai["ok"], true);
    assert_eq!(body_oai["engine"], "openai");
    assert_eq!(
        body_oai["model"].as_str(),
        Some(advertised_openai_model.as_str()),
        "generated model must match advertised OpenAI defaultModel"
    );
    let art_id = body_oai["artifact"]["id"].as_str().expect("artifact id");
    let (art_status, art_bytes) =
        fetch_raw(h.port(), TOKEN, &format!("/api/artifacts/{art_id}")).await;
    assert_eq!(art_status, StatusCode::OK);
    assert_eq!(art_bytes, ONE_BY_ONE_PNG);

    let (status_gem, body_gem) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"gemini","generate":true}"#),
    )
    .await;
    assert_eq!(status_gem, StatusCode::OK, "gemini resp: {body_gem}");
    assert_eq!(body_gem["ok"], true);
    assert_eq!(body_gem["engine"], "gemini");

    let codex_png = h.root.join("codex-generated.png");
    fs::write(&codex_png, ONE_BY_ONE_PNG).expect("write codex png");
    let codex_script = format!(
        r#"#!/bin/sh
if [ "$1" = "app-server" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":1,"result":{{}}}}\n'
        ;;
      *'"method":"thread/start"'*)
        printf '{{"jsonrpc":"2.0","id":2,"result":{{"thread":{{"id":"th-img-1"}}}}}}\n'
        ;;
      *'"method":"turn/start"'*)
        printf '{{"jsonrpc":"2.0","method":"item/completed","params":{{"item":{{"id":"it-1","generatedImages":[{{"path":"{}"}}]}}}}}}\n'
        printf '{{"jsonrpc":"2.0","method":"turn/completed","params":{{}}}}\n'
        exit 0
        ;;
    esac
  done
fi
"#,
        codex_png.display()
    );
    write_executable(&h.discovery_bin.join("codex"), &codex_script);
    fs::create_dir_all(h.discovery_home.join(".codex")).expect(".codex dir");

    let (status_cdx, body_cdx) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"codex","generate":true}"#),
    )
    .await;
    assert_eq!(status_cdx, StatusCode::OK, "codex resp: {body_cdx}");
    assert_eq!(body_cdx["ok"], true);
    assert_eq!(body_cdx["engine"], "codex");

    fs::write(
        h.data_dir.join("settings.json"),
        json!({
            "imageGeneration": {
                "dailyCap": 5,
                "projects": {
                    "proj-a": { "dailyCap": 1 },
                    "proj-b": { "dailyCap": 1 },
                    "proj-c": { "dailyCap": 4 }
                }
            }
        })
        .to_string(),
    )
    .expect("settings");

    let (st_a1, body_a1) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"openai","projectId":"proj-a","generate":true}"#),
    )
    .await;
    assert_eq!(st_a1, StatusCode::OK);
    assert_eq!(body_a1["ok"], true, "proj-a 1st should pass: {body_a1}");

    let (st_b1, body_b1) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"openai","projectId":"proj-b","generate":true}"#),
    )
    .await;
    assert_eq!(st_b1, StatusCode::OK);
    assert_eq!(
        body_b1["ok"], true,
        "proj-b unused dailyCap=1 must not be exhausted by proj-a: {body_b1}"
    );

    let (st_a2, body_a2) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"openai","projectId":"proj-a","generate":true}"#),
    )
    .await;
    assert_eq!(st_a2, StatusCode::OK);
    assert_eq!(body_a2["ok"], false);
    assert_eq!(body_a2["error"]["code"], "daily_cap_exceeded");

    let (st_c1, body_c1) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"openai","projectId":"proj-c","generate":true}"#),
    )
    .await;
    assert_eq!(st_c1, StatusCode::OK);
    assert_eq!(
        body_c1["ok"], false,
        "global dailyCap=5 already exceeded: {body_c1}"
    );
    assert_eq!(body_c1["error"]["code"], "daily_cap_exceeded");

    fs::write(
        h.data_dir.join("settings.json"),
        json!({ "imageGeneration": { "dailyCap": 1 } }).to_string(),
    )
    .expect("settings");
    let (status_cap, body_cap) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/images/test",
        Some(r#"{"engine":"openai","generate":true}"#),
    )
    .await;
    assert_eq!(status_cap, StatusCode::OK);
    assert_eq!(body_cap["ok"], false);
    assert_eq!(body_cap["error"]["code"], "daily_cap_exceeded");

    h.shutdown().await;
}

#[tokio::test]
async fn setup_claude_sdk_e2e_covers_missing_install_ready_and_failure() {
    let h = Harness::start("claude-sdk").await;

    let (status_init, body_init) =
        send_req(h.port(), TOKEN, "GET", "/api/setup/claude-sdk", None).await;
    assert_eq!(status_init, StatusCode::OK);
    assert_eq!(body_init["state"], "missing");
    assert_eq!(body_init["version"], "0.3.330");
    assert_eq!(body_init["source"], "deps");

    let (status_bad, _) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/setup/claude-sdk/install",
        Some(r#"[1,2]"#),
    )
    .await;
    assert_eq!(status_bad, StatusCode::BAD_REQUEST);

    let deps_dir = h.data_dir.join("deps");
    let npm_ok = format!(
        r#"#!/bin/sh
echo "Downloading @anthropic-ai/claude-agent-sdk@0.3.330"
/bin/mkdir -p "{}/node_modules/@anthropic-ai/claude-agent-sdk"
printf '{{"name":"@anthropic-ai/claude-agent-sdk","version":"0.3.330"}}\n' > "{}/node_modules/@anthropic-ai/claude-agent-sdk/package.json"
exit 0
"#,
        deps_dir.display(),
        deps_dir.display()
    );
    write_executable(&h.discovery_bin.join("npm"), &npm_ok);

    let (status_start, _) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/setup/claude-sdk/install",
        Some("{}"),
    )
    .await;
    assert_eq!(status_start, StatusCode::OK);

    let mut ready = false;
    for _ in 0..40 {
        let (_, poll) = send_req(h.port(), TOKEN, "GET", "/api/setup/claude-sdk", None).await;
        if poll["state"] == "ready" {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "claude sdk install should reach ready state");
    h.shutdown().await;

    let h_fail = Harness::start("claude-sdk-fail").await;
    write_executable(
        &h_fail.discovery_bin.join("npm"),
        "#!/bin/sh\necho 'npm error code E503' >&2\necho 'npm error 503 Service Unavailable - GET https://registry.npmjs.org/@anthropic-ai%2fclaude-agent-sdk' >&2\necho 'npm error A complete log of this run can be found in: /tmp/2026-12-08T00_00_00_000Z-debug-0.log' >&2\nexit 1\n",
    );
    let _ = send_req(
        h_fail.port(),
        TOKEN,
        "POST",
        "/api/setup/claude-sdk/install",
        Some("{}"),
    )
    .await;
    let mut failed = Value::Null;
    for _ in 0..40 {
        let (_, poll) = send_req(h_fail.port(), TOKEN, "GET", "/api/setup/claude-sdk", None).await;
        if poll["state"] == "failed" {
            failed = poll;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(failed["state"], "failed");
    assert!(
        failed["error"]
            .as_str()
            .is_some_and(|m| m.contains("503 Service Unavailable") && m.contains("E503")),
        "failed payload={failed}"
    );
    h_fail.shutdown().await;
}
#[tokio::test]
async fn providers_history_e2e_covers_preview_hide_and_guards() {
    let h = Harness::start("prov-hist").await;

    let (status_unknown, body_unknown) =
        send_req(h.port(), TOKEN, "GET", "/api/providers/bogus/history", None).await;
    assert_eq!(status_unknown, StatusCode::BAD_REQUEST);
    assert_eq!(body_unknown["error"]["code"], "unknown_provider");

    let (status_unsup, body_unsup) = send_req(
        h.port(),
        TOKEN,
        "GET",
        "/api/providers/claude/history",
        None,
    )
    .await;
    assert_eq!(status_unsup, StatusCode::CONFLICT);
    assert_eq!(body_unsup["error"]["code"], "unsupported");

    let proj_dir = h.root.join("repo");
    fs::create_dir_all(&proj_dir).expect("proj");
    let proj_path = proj_dir.to_string_lossy().to_string();
    let db = h.server.state().db.clone().expect("db");
    let (proj_rec, _) = db
        .create_project(&json!({
            "name": "hist-proj",
            "path": proj_path,
        }))
        .expect("proj");

    let (sess_idle, _) = db
        .create_session(
            &json!({
                "projectId": proj_rec.id,
                "role": "agent",
                "provider": "codex",
                "title": "Idle Codex Session",
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("idle sess");
    db.set_session_resume_token_if_identity_matches(&sess_idle.id, "th-owned-idle", "codex", None)
        .expect("resume idle");

    let (sess_running, _) = db
        .create_session(
            &json!({
                "projectId": proj_rec.id,
                "role": "agent",
                "provider": "codex",
                "title": "Running Codex Session",
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("running sess");
    db.set_session_resume_token_if_identity_matches(
        &sess_running.id,
        "th-owned-running",
        "codex",
        None,
    )
    .expect("resume running");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET status = 'running' WHERE id = ?1",
            [&sess_running.id],
        )?;
        Ok(())
    })
    .expect("mark running");

    let archive_log = h.root.join("archived.log");
    let unarchive_log = h.root.join("unarchived.log");
    let hidden_flag = h.root.join("th-owned-idle.archived");
    let codex_script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
PATH="$PATH:/usr/bin:/bin"
if [ "$1" = "app-server" ]; then
  while IFS= read -r line; do
    req_id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "${{req_id:-1}}"
        ;;
      *'"method":"thread/list"'*)
        if [ -f "{hidden_flag}" ]; then
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"data":[{{"id":"th-owned-running","preview":"Owned running thread","updatedAt":1760000200}},{{"id":"th-user-private","preview":"Private user thread","updatedAt":1760000300}}],"nextCursor":null}}}}\n' "${{req_id:-2}}"
        else
          printf '{{"jsonrpc":"2.0","id":%s,"result":{{"data":[{{"id":"th-owned-idle","preview":"Owned idle thread","updatedAt":1760000100}},{{"id":"th-owned-running","preview":"Owned running thread","updatedAt":1760000200}},{{"id":"th-user-private","preview":"Private user thread","updatedAt":1760000300}}],"nextCursor":null}}}}\n' "${{req_id:-2}}"
        fi
        ;;
      *'"method":"thread/archive"'*)
        : > "{hidden_flag}"
        printf '%s\n' "$line" >> "{archive_log}"
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "${{req_id:-2}}"
        ;;
      *'"method":"thread/unarchive"'*)
        rm -f "{hidden_flag}"
        printf '%s\n' "$line" >> "{unarchive_log}"
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"thread":{{"id":"th-owned-idle"}}}}}}\n' "${{req_id:-2}}"
        ;;
    esac
  done
elif [ "$1" = "exec" ] || [ "$2" = "exec" ]; then
  if [ -f "{hidden_flag}" ]; then
    printf 'Error: thread/resume: thread/resume failed: session th-owned-idle is archived. Run `codex unarchive th-owned-idle` to unarchive it first. (code -32600)\n' >&2
    exit 1
  fi
  printf '{{"type":"thread.started","thread_id":"th-owned-idle"}}\n'
  printf '{{"type":"item.completed","item":{{"type":"agent_message","text":"resumed-after-hide-ok"}}}}\n'
  printf '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}\n'
fi
"#,
        hidden_flag = hidden_flag.display(),
        archive_log = archive_log.display(),
        unarchive_log = unarchive_log.display(),
    );
    write_executable(&h.discovery_bin.join("codex"), &codex_script);
    h.server.set_test_provider_exec_env(Some(
        af_desk_server::providers::drivers::TestProviderExecEnv {
            bin_dir: h.discovery_bin.clone(),
            home_dir: h.discovery_home.clone(),
            child_env: std::collections::BTreeMap::from([
                ("HOME".to_string(), h.discovery_home.display().to_string()),
                (
                    "PATH".to_string(),
                    format!("{}:/usr/bin:/bin", h.discovery_bin.display()),
                ),
            ]),
            stripped_env_prefixes: Vec::new(),
        },
    ));

    let (status_prev, body_prev) =
        send_req(h.port(), TOKEN, "GET", "/api/providers/codex/history", None).await;
    assert_eq!(status_prev, StatusCode::OK, "preview={body_prev}");
    assert_eq!(body_prev["providerId"], "codex");
    assert_eq!(body_prev["recorded"], 2);
    let entries = body_prev["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["resumeToken"], "th-owned-idle");
    assert_eq!(entries[0]["sessionId"], sess_idle.id);

    let (status_unconfirmed, body_unconfirmed) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/providers/codex/history/hide",
        Some(r#"{"confirm":false}"#),
    )
    .await;
    assert_eq!(status_unconfirmed, StatusCode::BAD_REQUEST);
    assert_eq!(body_unconfirmed["error"]["code"], "confirmation_required");
    assert!(!archive_log.exists());

    let (status_hide, body_hide) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/providers/codex/history/hide",
        Some(r#"{"confirm":true}"#),
    )
    .await;
    assert_eq!(status_hide, StatusCode::OK, "hide={body_hide}");
    assert_eq!(body_hide["hidden"], json!(["th-owned-idle"]));
    let logged = fs::read_to_string(&archive_log).expect("archive log");
    assert!(logged.contains("th-owned-idle"));
    assert!(!logged.contains("th-user-private"));
    assert!(!logged.contains("th-owned-running"));

    let (status_after_hide, body_after_hide) =
        send_req(h.port(), TOKEN, "GET", "/api/providers/codex/history", None).await;
    assert_eq!(status_after_hide, StatusCode::OK);
    assert_eq!(
        body_after_hide["entries"]
            .as_array()
            .expect("entries after hide")
            .len(),
        0
    );

    let (status_msg, body_msg) = send_req(
        h.port(),
        TOKEN,
        "POST",
        &format!("/api/sessions/{}/messages", sess_idle.id),
        Some(r#"{"text":"Continue hidden Codex thread"}"#),
    )
    .await;
    assert_eq!(status_msg, StatusCode::OK, "send message={body_msg}");

    let mut resumed_ok = false;
    for _ in 0..80 {
        let sess_now = db.get_session(&sess_idle.id).expect("session");
        let turns = db.list_turns(&sess_idle.id).expect("turns");
        if sess_now.status == "idle" && turns.last().is_some_and(|t| t.status == "completed") {
            assert_eq!(sess_now.resume_token.as_deref(), Some("th-owned-idle"));
            let items = db.list_items(&sess_idle.id).expect("list items");
            let items_json = serde_json::to_value(&items).expect("serialize items");
            assert!(
                items_json.to_string().contains("resumed-after-hide-ok"),
                "expected resumed assistant reply, got items={items_json}"
            );
            resumed_ok = true;
            break;
        }
        assert!(
            turns.last().is_none_or(|t| t.status != "failed"),
            "unexpected turn failure resuming hidden codex thread: {turns:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        resumed_ok,
        "timed out waiting for resumed hidden codex turn"
    );
    let unarch_logged = fs::read_to_string(&unarchive_log).expect("unarchive log");
    assert!(unarch_logged.contains("th-owned-idle"));
    assert!(
        hidden_flag.exists(),
        "thread should stay re-hidden after turn"
    );
    let (status_still_hidden, body_still_hidden) =
        send_req(h.port(), TOKEN, "GET", "/api/providers/codex/history", None).await;
    assert_eq!(status_still_hidden, StatusCode::OK);
    assert_eq!(
        body_still_hidden["entries"]
            .as_array()
            .expect("entries still hidden")
            .len(),
        0
    );

    h.shutdown().await;
}

#[tokio::test]
async fn studios_backup_verify_and_bot_command_e2e_cover_integrity_and_auth() {
    let h = Harness::start("studios").await;

    let (_, bad_schema) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/backup/verify",
        Some(r#"{"schema":2}"#),
    )
    .await;
    assert_eq!(bad_schema["verification"]["valid"], false);
    assert_eq!(
        bad_schema["verification"]["errors"][0]["code"],
        "invalid_schema"
    );

    let catalog = json!({
        "schema": 1,
        "studios": [{ "id": "studio-1", "name": "Demo Studio" }],
        "sessions": [{ "id": "sess-1", "studioId": "studio-1" }],
        "deliverables": [{
            "id": "deliv-1",
            "studioId": "studio-1",
            "sessionId": "sess-1",
            "storageKey": "report.md",
            "sha256": sha256_lower_hex(b"# Verified Report\n")
        }],
        "evidence": []
    });
    let catalog_bytes = serde_json::to_vec(&catalog).expect("catalog json");
    let deliv_bytes = b"# Verified Report\n";
    let f1 = json!({
        "relativePath": "catalog.json",
        "sizeBytes": catalog_bytes.len(),
        "sha256": sha256_lower_hex(&catalog_bytes),
        "contentBase64": encode_base64(&catalog_bytes)
    });
    let f2 = json!({
        "relativePath": "studio-1/artifacts/report.md",
        "sizeBytes": deliv_bytes.len(),
        "sha256": sha256_lower_hex(deliv_bytes),
        "contentBase64": encode_base64(deliv_bytes)
    });
    let canonical = json!({
        "schema": 1,
        "kind": "agentflow.studio.backup_manifest",
        "scopeStudioId": "studio-1",
        "files": [
            {
                "relativePath": f1["relativePath"],
                "sizeBytes": f1["sizeBytes"],
                "sha256": f1["sha256"]
            },
            {
                "relativePath": f2["relativePath"],
                "sizeBytes": f2["sizeBytes"],
                "sha256": f2["sha256"]
            }
        ]
    });
    let manifest_sha = sha256_lower_hex(serde_json::to_string(&canonical).unwrap().as_bytes());
    let valid_bundle = json!({
        "schema": 1,
        "kind": "agentflow.studio.backup_manifest",
        "scopeStudioId": "studio-1",
        "createdAt": now_iso(),
        "fileCount": 2,
        "totalBytes": catalog_bytes.len() + deliv_bytes.len(),
        "files": [f1, f2],
        "manifestSha256": manifest_sha
    });

    let (status_ok, body_ok) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/backup/verify",
        Some(&valid_bundle.to_string()),
    )
    .await;
    assert_eq!(status_ok, StatusCode::OK, "verify={body_ok}");
    assert_eq!(body_ok["verification"]["valid"], true);
    assert_eq!(body_ok["verification"]["verifiedFileCount"], 2);

    let mut tampered = valid_bundle.clone();
    tampered["manifestSha256"] = json!("a".repeat(64));
    let (status_tamper, body_tamper) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/backup/verify",
        Some(&tampered.to_string()),
    )
    .await;
    assert_eq!(status_tamper, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body_tamper["verification"]["valid"], false);
    assert_eq!(
        body_tamper["verification"]["errors"][0]["code"],
        "manifest_sha256_mismatch"
    );

    let (status_secret, body_secret) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(r#"{"command":"/bot create youtube-shorts-factory sk-ant-secret"}"#),
    )
    .await;
    assert_eq!(status_secret, StatusCode::BAD_REQUEST);
    assert_eq!(body_secret["error"]["code"], "plaintext_secret_forbidden");

    let (status_recipes, body_recipes) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(r#"{"command":"/bot recipes"}"#),
    )
    .await;
    assert_eq!(status_recipes, StatusCode::OK);
    assert!(
        !body_recipes["recipes"]
            .as_array()
            .expect("recipes")
            .is_empty()
    );

    let (status_create, body_create) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(r#"{"command":"/bot create youtube-shorts-factory \"Shorts Hub\" --locales ko,en --platforms youtube_shorts"}"#),
    )
    .await;
    assert_eq!(status_create, StatusCode::CREATED, "create={body_create}");
    let studio_id = body_create["studio"]["id"].as_str().expect("studio id");

    let (status_run, body_run) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(
            &json!({ "command": format!("/bot run {studio_id} \"Rust Release Note\"") })
                .to_string(),
        ),
    )
    .await;
    assert_eq!(status_run, StatusCode::CREATED, "run={body_run}");
    assert_eq!(body_run["session"]["status"], "not_executed");
    assert!(body_run["session"].get("model").is_none());
    assert!(body_run["session"].get("provider").is_none());
    assert!(body_run["session"].get("contextUsedPct").is_none());
    assert!(body_run["session"].get("activeCount").is_none());
    let art_id = body_run["artifacts"][0]["id"].as_str().expect("art id");
    let art_sha = body_run["artifacts"][0]["sha256"]
        .as_str()
        .expect("art sha");

    let (status_no_confirm, body_no_confirm) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(&json!({ "command": format!("/bot approve {studio_id} {art_id}") }).to_string()),
    )
    .await;
    assert_eq!(status_no_confirm, StatusCode::BAD_REQUEST);
    assert_eq!(
        body_no_confirm["error"]["code"],
        "human_confirmation_required"
    );

    let (status_bad_sha, body_bad_sha) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(
            &json!({
                "command": format!("/bot approve {studio_id} {art_id}"),
                "confirmedHuman": true,
                "expectedSha256": "1".repeat(64)
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status_bad_sha, StatusCode::CONFLICT);
    assert_eq!(body_bad_sha["error"]["code"], "sha256_mismatch");

    let (status_approve, body_approve) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(
            &json!({
                "command": format!("/bot approve {studio_id} {art_id}"),
                "confirmedHuman": true,
                "expectedSha256": art_sha,
                "note": "Checked"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status_approve, StatusCode::OK, "approve={body_approve}");
    assert_eq!(body_approve["deliverable"]["verified"], true);
    assert_eq!(
        body_approve["deliverable"]["verificationStatus"],
        "approved"
    );

    let (status_vault, body_vault) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(&json!({ "command": format!("/bot vault {studio_id}") }).to_string()),
    )
    .await;
    assert_eq!(status_vault, StatusCode::OK);
    assert_eq!(body_vault["items"].as_array().expect("items").len(), 2);

    let (status_caps, body_caps) = send_req(h.port(), TOKEN, "GET", "/api/snapshot", None).await;
    assert_eq!(status_caps, StatusCode::OK);
    for cap in [
        Capability::ImagesConnectionTest,
        Capability::SetupClaudeSdk,
        Capability::ProvidersHistory,
        Capability::StudiosBackupVerify,
        Capability::StudiosBotCommand,
    ] {
        assert_eq!(
            body_caps["capabilities"]["items"][cap.id()]["state"],
            "available",
            "capability {} must be available",
            cap.id()
        );
    }

    h.shutdown().await;
}

#[tokio::test]
async fn studios_bot_command_enforces_mobile_readonly_and_bot_self_approval_guards() {
    let h = Harness::start("studios-guards").await;
    let body = json!({
        "command": "/bot approve studio-1 art-1",
        "confirmedHuman": true,
        "expectedSha256": "a".repeat(64),
    });
    let srv_state = h.server.state();
    let payload = serde_json::to_vec(&body).expect("json");
    let ctx = af_desk_server::routes_batch3::Batch3Context {
        model_discovery: &srv_state.model_discovery,
        db: srv_state.db.as_ref().expect("db"),
        b2: &srv_state.batch2_state,
        state: &srv_state.batch3_state,
        realtime: &srv_state.batch4_state,
        data_dir: &h.data_dir,
        host_state: &srv_state.host_state,
        ingress_mode: &af_desk_server::auth::IngressMode::Local,
        actor: "mobile:readonly",
        bearer_token: None,
        install_token: "tok",
        version: "0.1.0",
        port: 0,
        csp_host: None,
        skip_csp: true,
        raw_query: None,
        body: &payload,
    };
    let ro_resp = af_desk_server::routes_batch3::studios_smalls::handle(
        &Method::POST,
        "/studios/bot/command",
        &ctx,
    )
    .expect("route");
    assert_eq!(ro_resp.status(), StatusCode::FORBIDDEN);
    let ro_bytes = ro_resp
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let ro_json: Value = serde_json::from_slice(&ro_bytes).expect("json");
    assert_eq!(ro_json["error"]["code"], "forbidden");

    let bot_ctx = af_desk_server::routes_batch3::Batch3Context {
        actor: "bot:auto-runner",
        ..ctx
    };
    let bot_resp = af_desk_server::routes_batch3::studios_smalls::handle(
        &Method::POST,
        "/studios/bot/command",
        &bot_ctx,
    )
    .expect("route");
    assert_eq!(bot_resp.status(), StatusCode::FORBIDDEN);
    let bot_bytes = bot_resp
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let bot_json: Value = serde_json::from_slice(&bot_bytes).expect("json");
    assert_eq!(bot_json["error"]["code"], "bot_self_approval_denied");
    h.shutdown().await;
}

#[tokio::test]
async fn studios_negative_error_codes_cover_all_rejection_paths() {
    let h = Harness::start("studios-neg").await;

    let (st_bad_cmd, body_bad_cmd) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(r#"{"command":"/bot unknown-verb"}"#),
    )
    .await;
    assert_eq!(st_bad_cmd, StatusCode::BAD_REQUEST);
    assert_eq!(body_bad_cmd["error"]["code"], "invalid_bot_command");

    let (st_arr, body_arr) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/backup/verify",
        Some("[1,2]"),
    )
    .await;
    assert_eq!(st_arr, StatusCode::BAD_REQUEST);
    assert_eq!(body_arr["error"]["code"], "bad_request");

    let (st_rec, body_rec) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(r#"{"command":"/bot create nonexistent-recipe \"Demo\""}"#),
    )
    .await;
    assert_eq!(st_rec, StatusCode::NOT_FOUND);
    assert_eq!(body_rec["error"]["code"], "recipe_not_found");

    let (st_run, body_run) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(r#"{"command":"/bot run missing-studio \"Topic\""}"#),
    )
    .await;
    assert_eq!(st_run, StatusCode::NOT_FOUND);
    assert_eq!(body_run["error"]["code"], "studio_not_found");

    let (st_vault, body_vault) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(r#"{"command":"/bot vault missing-studio"}"#),
    )
    .await;
    assert_eq!(st_vault, StatusCode::NOT_FOUND);
    assert_eq!(body_vault["error"]["code"], "studio_not_found");

    let (st_bad_id, body_bad_id) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(r#"{"command":"/bot status INVALID!"}"#),
    )
    .await;
    assert_eq!(st_bad_id, StatusCode::BAD_REQUEST);
    assert_eq!(body_bad_id["error"]["code"], "invalid_studio_id");

    let (st_target, body_target) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(r#"{"command":"/bot status missing-target-1"}"#),
    )
    .await;
    assert_eq!(st_target, StatusCode::NOT_FOUND);
    assert_eq!(body_target["error"]["code"], "status_target_not_found");

    let (_, created) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(r#"{"command":"/bot create youtube-shorts-factory \"Neg Studio\""}"#),
    )
    .await;
    let studio_id = created["studio"]["id"].as_str().expect("studio id");

    let (st_no_sha, body_no_sha) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(
            &json!({
                "command": format!("/bot approve {studio_id} art-1"),
                "confirmedHuman": true
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(st_no_sha, StatusCode::BAD_REQUEST);
    assert_eq!(body_no_sha["error"]["code"], "expected_sha256_required");

    let (st_deliv, body_deliv) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(
            &json!({
                "command": format!("/bot approve {studio_id} missing-art"),
                "confirmedHuman": true,
                "expectedSha256": "a".repeat(64)
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(st_deliv, StatusCode::NOT_FOUND);
    assert_eq!(body_deliv["error"]["code"], "deliverable_not_found");

    {
        let srv_state = h.server.state();
        let mut map = srv_state.batch3_state.studios.lock().expect("studios lock");
        let studio = map.get_mut(studio_id).expect("studio entry");
        studio["deliverables"] = json!([
            {
                "id": "art-missing-sha",
                "artifactId": "art-missing-sha",
                "verificationStatus": "pending",
                "verified": false
            }
        ]);
    }
    let (st_empty_sha, body_empty_sha) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/bot/command",
        Some(
            &json!({
                "command": format!("/bot approve {studio_id} art-missing-sha"),
                "confirmedHuman": true,
                "expectedSha256": "a".repeat(64)
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(st_empty_sha, StatusCode::CONFLICT);
    assert_eq!(body_empty_sha["error"]["code"], "sha256_mismatch");

    h.shutdown().await;
}

#[tokio::test]
async fn studio_sessions_normalize_saved_and_submitted_running_status_to_not_executed() {
    let h = Harness::start("studios-status").await;
    let seed = json!({
        "studios": {
            "studio-legacy": {
                "id": "studio-legacy",
                "name": "Legacy Studio",
                "sessions": [
                    { "id": "sess-old-run", "studioId": "studio-legacy", "title": "Old run", "status": "running" },
                    { "id": "sess-old-act", "studioId": "studio-legacy", "title": "Old act", "status": "active" },
                    { "id": "sess-old-stopped", "studioId": "studio-legacy", "title": "Old stopped", "status": "stopped" }
                ],
                "deliverables": []
            }
        },
        "recipes": {}
    });
    fs::write(
        h.data_dir.join("studios.json"),
        serde_json::to_string(&seed).expect("seed json"),
    )
    .expect("write studios seed");

    let (st_list, body_list) = send_req(h.port(), TOKEN, "GET", "/api/studios", None).await;
    assert_eq!(st_list, StatusCode::OK);
    let sessions = body_list["studios"][0]["sessions"]
        .as_array()
        .expect("sessions");
    assert_eq!(sessions[0]["status"], "not_executed");
    assert_eq!(sessions[1]["status"], "not_executed");
    assert_eq!(sessions[2]["status"], "stopped");

    let (st_create_studio, body_create_studio) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios",
        Some(r#"{"id":"studio-new","name":"New","sessions":[{"id":"sess-in","title":"In","status":"running"}]}"#),
    )
    .await;
    assert_eq!(st_create_studio, StatusCode::CREATED);
    assert_eq!(body_create_studio["sessions"][0]["status"], "not_executed");

    let (st_patch_studio, body_patch_studio) = send_req(
        h.port(),
        TOKEN,
        "PATCH",
        "/api/studios/studio-new",
        Some(r#"{"sessions":[{"id":"sess-in2","title":"In2","status":"active"}]}"#),
    )
    .await;
    assert_eq!(st_patch_studio, StatusCode::OK);
    assert_eq!(body_patch_studio["sessions"][0]["status"], "not_executed");

    let (st_default, body_default) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/studio-legacy/sessions",
        Some(r#"{"id":"sess-default","title":"Default"}"#),
    )
    .await;
    assert_eq!(st_default, StatusCode::CREATED);
    assert_eq!(body_default["session"]["status"], "not_executed");

    let (st_run, body_run) = send_req(
        h.port(),
        TOKEN,
        "POST",
        "/api/studios/studio-legacy/sessions",
        Some(r#"{"id":"sess-run","title":"Run","status":"running"}"#),
    )
    .await;
    assert_eq!(st_run, StatusCode::CREATED);
    assert_eq!(body_run["session"]["status"], "not_executed");

    let (st_patch, body_patch) = send_req(
        h.port(),
        TOKEN,
        "PATCH",
        "/api/studios/studio-legacy/sessions/sess-default",
        Some(r#"{"status":"running"}"#),
    )
    .await;
    assert_eq!(st_patch, StatusCode::OK);
    assert_eq!(body_patch["session"]["status"], "not_executed");

    let (st_patch_stopped, body_patch_stopped) = send_req(
        h.port(),
        TOKEN,
        "PATCH",
        "/api/studios/studio-legacy/sessions/sess-default",
        Some(r#"{"status":"stopped"}"#),
    )
    .await;
    assert_eq!(st_patch_stopped, StatusCode::OK);
    assert_eq!(body_patch_stopped["session"]["status"], "stopped");

    h.shutdown().await;
}

async fn wait_for_turn_count_idle(port: u16, sid: &str, expected_turns: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (status, snap) = send_req(
            port,
            TOKEN,
            "GET",
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let turns = snap["turns"].as_array().cloned().unwrap_or_default();
        if snap["session"]["status"] == "idle"
            && turns.len() >= expected_turns
            && turns.iter().all(|t| {
                matches!(
                    t["status"].as_str(),
                    Some("completed" | "failed" | "interrupted")
                )
            })
        {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "session {sid} did not reach {expected_turns} settled turns: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

#[tokio::test]
async fn session_artifacts_bind_thread_and_item_without_rewriting_legacy_rows() {
    let h = Harness::start("artifact-thread-item").await;
    let work_dir = h.root.join("ws");
    fs::create_dir_all(&work_dir).expect("ws");

    let fake_cli = h.root.join("fake-cli.sh");
    fake_provider::build_universal_fake_cli(&fake_cli, &fake_provider::FakeCliSpec::default());

    h.server.set_test_provider_bin(Some(fake_cli));
    let port = h.port();
    let db = h.server.state().db.clone().expect("db");

    let png_bytes: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 1, 2, 3, 4, 5, 6, 7,
    ];
    let png_b64 = encode_base64(&png_bytes);

    for provider in SupportedProvider::ALL {
        let provider_id = provider.id();
        let (status, created) = send_req(
            port,
            TOKEN,
            "POST",
            "/api/sessions",
            Some(
                &json!({
                    "provider": provider_id,
                    "cwd": work_dir.display().to_string(),
                    "input": {
                        "text": "initial artifact turn",
                        "attachments": [{
                            "type": "image",
                            "mediaType": "image/png",
                            "name": "initial.png",
                            "source": { "type": "base64", "data": png_b64 }
                        }]
                    }
                })
                .to_string(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{provider_id}: {created}");
        let sid = created["sessionId"].as_str().expect("sid").to_string();
        let snap1 = wait_for_turn_count_idle(port, &sid, 1).await;
        assert_eq!(
            snap1["turns"][0]["status"], "completed",
            "{provider_id}: {snap1}"
        );

        let legacy_art_id = format!("art-legacy-3224-{provider_id}");
        let legacy_bytes = format!("legacy attachment content for {provider_id}\n");
        let legacy_rel_path = format!("chat-attachments/sessions/{sid}/legacy-{provider_id}.txt");
        let legacy_abs_path = h.data_dir.join(&legacy_rel_path);
        fs::create_dir_all(legacy_abs_path.parent().expect("legacy parent"))
            .expect("create legacy attachment dir");
        fs::write(&legacy_abs_path, legacy_bytes.as_bytes()).expect("write legacy attachment");
        let legacy_sha256 = sha256_lower_hex(legacy_bytes.as_bytes());
        db.register_artifact(&af_desk_db::write_sessions::RegisterArtifactParams {
            id: &legacy_art_id,
            kind: "file",
            name: "legacy.txt",
            media_type: "text/plain",
            rel_path: &legacy_rel_path,
            size_bytes: legacy_bytes.len() as i64,
            sha256: Some(&legacy_sha256),
            project_id: None,
            session_id: Some(&sid),
            thread_id: None,
            item_id: None,
        })
        .expect("seed legacy artifact");

        let (status, steered) = send_req(
            port,
            TOKEN,
            "POST",
            &format!("/api/sessions/{sid}/steer"),
            Some(
                &json!({
                    "input": {
                        "text": "followup artifact turn",
                        "attachments": [{
                            "type": "image",
                            "mediaType": "image/png",
                            "name": "followup.png",
                            "source": { "type": "base64", "data": png_b64 }
                        }]
                    }
                })
                .to_string(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{provider_id}: {steered}");
        let snap2 = wait_for_turn_count_idle(port, &sid, 2).await;
        assert_eq!(
            snap2["turns"][1]["status"], "completed",
            "{provider_id}: {snap2}"
        );

        let items = db.list_items(&sid).expect("items");
        let initial_item = items
            .iter()
            .find(|rec| rec.item["input"]["text"].as_str() == Some("initial artifact turn"))
            .expect("initial user item");
        let followup_item = items
            .iter()
            .find(|rec| rec.item["input"]["text"].as_str() == Some("followup artifact turn"))
            .expect("followup user item");
        let initial_art_id = initial_item.item["input"]["attachments"][0]["source"]["artifactId"]
            .as_str()
            .expect("initial artifactId")
            .to_string();
        let followup_art_id = followup_item.item["input"]["attachments"][0]["source"]["artifactId"]
            .as_str()
            .expect("followup artifactId")
            .to_string();
        let initial_thread_id = initial_item.thread_id.clone();
        let followup_thread_id = followup_item.thread_id.clone();
        let initial_item_id = initial_item.item["id"]
            .as_str()
            .expect("initial item id")
            .to_string();
        let followup_item_id = followup_item.item["id"]
            .as_str()
            .expect("followup item id")
            .to_string();

        let (missing_status, missing_resp) = send_req(
            port,
            TOKEN,
            "POST",
            &format!("/api/sessions/{sid}/queue"),
            Some(
                &json!({
                    "input": {
                        "text": "missing artifact queue message",
                        "attachments": [{
                            "type": "file",
                            "mediaType": "text/plain",
                            "name": "missing.txt",
                            "source": { "type": "artifact", "artifactId": format!("art-missing-4589-{provider_id}") }
                        }]
                    }
                })
                .to_string(),
            ),
        )
        .await;
        assert_eq!(
            missing_status,
            StatusCode::CONFLICT,
            "{provider_id}: {missing_resp}"
        );
        assert_eq!(
            missing_resp["error"]["code"], "attachment_unavailable",
            "{provider_id}: {missing_resp}"
        );

        let (status, queued) = send_req(
            port,
            TOKEN,
            "POST",
            &format!("/api/sessions/{sid}/queue"),
            Some(
                &json!({
                    "input": {
                        "text": "queued artifact message",
                        "attachments": [
                            {
                                "type": "image",
                                "mediaType": "image/png",
                                "name": "queued.png",
                                "source": { "type": "base64", "data": png_b64 }
                            },
                            {
                                "type": "image",
                                "mediaType": "image/png",
                                "name": "removed.png",
                                "source": { "type": "base64", "data": png_b64 }
                            },
                            {
                                "type": "file",
                                "mediaType": "text/plain",
                                "name": "legacy.txt",
                                "source": { "type": "artifact", "artifactId": legacy_art_id }
                            },
                            {
                                "type": "image",
                                "mediaType": "image/png",
                                "name": "initial.png",
                                "source": { "type": "artifact", "artifactId": initial_art_id }
                            }
                        ]
                    }
                })
                .to_string(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{provider_id}: {queued}");
        let queue_msg_id = queued["message"]["id"]
            .as_str()
            .expect("queue message id")
            .to_string();
        let queued_att_meta = queued["message"]["input"]["attachments"][0].clone();
        let queued_art_id = queued_att_meta["source"]["artifactId"]
            .as_str()
            .expect("queued artifactId")
            .to_string();
        let removed_art_id = queued["message"]["input"]["attachments"][1]["source"]["artifactId"]
            .as_str()
            .expect("removed artifactId")
            .to_string();

        let (status_pre, list_pre) = send_req(
            port,
            TOKEN,
            "GET",
            &format!("/api/artifacts?sessionId={sid}"),
            None,
        )
        .await;
        assert_eq!(status_pre, StatusCode::OK, "{provider_id}: {list_pre}");
        let entries_pre = list_pre.as_array().expect("artifacts array");
        let find_pre = |id: &str| {
            entries_pre
                .iter()
                .find(|entry| entry["id"].as_str() == Some(id))
                .unwrap_or_else(|| panic!("{provider_id}: missing artifact {id}: {list_pre}"))
        };
        assert!(
            find_pre(&queued_art_id)["threadId"].is_null(),
            "{provider_id}"
        );
        assert!(
            find_pre(&queued_art_id)["itemId"].is_null(),
            "{provider_id}"
        );
        assert!(
            find_pre(&legacy_art_id)["threadId"].is_null(),
            "{provider_id}"
        );
        assert!(
            find_pre(&legacy_art_id)["itemId"].is_null(),
            "{provider_id}"
        );
        assert_eq!(
            find_pre(&initial_art_id)["threadId"].as_str(),
            Some(initial_thread_id.as_str()),
            "{provider_id}"
        );
        assert_eq!(
            find_pre(&initial_art_id)["itemId"].as_str(),
            Some(initial_item_id.as_str()),
            "{provider_id}"
        );

        let (status, patched) = send_req(
            port,
            TOKEN,
            "PATCH",
            &format!("/api/sessions/{sid}/queue/{queue_msg_id}"),
            Some(
                &json!({
                    "input": {
                        "text": "patched queued artifact message",
                        "attachments": [
                            queued_att_meta,
                            {
                                "type": "file",
                                "mediaType": "text/plain",
                                "name": "legacy.txt",
                                "source": { "type": "artifact", "artifactId": legacy_art_id }
                            },
                            {
                                "type": "image",
                                "mediaType": "image/png",
                                "name": "initial.png",
                                "source": { "type": "artifact", "artifactId": initial_art_id }
                            },
                            {
                                "type": "image",
                                "mediaType": "image/png",
                                "name": "patched.png",
                                "source": { "type": "base64", "data": png_b64 }
                            }
                        ]
                    }
                })
                .to_string(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{provider_id}: {patched}");
        let patched_atts = patched["input"]["attachments"]
            .as_array()
            .expect("patched attachments");
        assert_eq!(patched_atts.len(), 4, "{provider_id}: {patched}");
        assert!(
            patched_atts
                .iter()
                .all(|att| att["source"]["artifactId"].as_str() != Some(removed_art_id.as_str())),
            "{provider_id}: removed attachment still queued: {patched}"
        );
        let patched_art_id = patched_atts[3]["source"]["artifactId"]
            .as_str()
            .expect("patched artifactId")
            .to_string();

        let (status_patch_list, list_patch) = send_req(
            port,
            TOKEN,
            "GET",
            &format!("/api/artifacts?sessionId={sid}"),
            None,
        )
        .await;
        assert_eq!(
            status_patch_list,
            StatusCode::OK,
            "{provider_id}: {list_patch}"
        );
        let entries_patch = list_patch.as_array().expect("artifacts array");
        let find_patch = |id: &str| {
            entries_patch
                .iter()
                .find(|entry| entry["id"].as_str() == Some(id))
                .unwrap_or_else(|| panic!("{provider_id}: missing artifact {id}: {list_patch}"))
        };
        assert!(
            find_patch(&queued_art_id)["threadId"].is_null(),
            "{provider_id}"
        );
        assert!(
            find_patch(&queued_art_id)["itemId"].is_null(),
            "{provider_id}"
        );
        assert!(
            find_patch(&patched_art_id)["threadId"].is_null(),
            "{provider_id}"
        );
        assert!(
            find_patch(&patched_art_id)["itemId"].is_null(),
            "{provider_id}"
        );
        assert!(
            find_patch(&legacy_art_id)["threadId"].is_null(),
            "{provider_id}"
        );
        assert!(
            find_patch(&legacy_art_id)["itemId"].is_null(),
            "{provider_id}"
        );

        let (status, sent_now) = send_req(
            port,
            TOKEN,
            "POST",
            &format!("/api/sessions/{sid}/queue/{queue_msg_id}/send-now"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{provider_id}: {sent_now}");
        let snap3 = wait_for_turn_count_idle(port, &sid, 3).await;
        assert_eq!(
            snap3["turns"][2]["status"], "completed",
            "{provider_id}: {snap3}"
        );

        let items_after = db.list_items(&sid).expect("items after send-now");
        let promoted_item = items_after
            .iter()
            .find(|rec| {
                rec.item["input"]["text"].as_str() == Some("patched queued artifact message")
            })
            .expect("promoted queued user item");
        let promoted_art_ids: Vec<&str> = promoted_item.item["input"]["attachments"]
            .as_array()
            .expect("promoted attachments")
            .iter()
            .filter_map(|att| att["source"]["artifactId"].as_str())
            .collect();
        assert_eq!(
            promoted_art_ids,
            vec![
                queued_art_id.as_str(),
                legacy_art_id.as_str(),
                initial_art_id.as_str(),
                patched_art_id.as_str(),
            ],
            "{provider_id}: {promoted_item:?}"
        );
        let promoted_item_id = promoted_item.item["id"].as_str().expect("promoted item id");
        let sent_flag_count: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM desk_flags WHERE key = ?1",
                    [format!("queued_msg_artifacts:{sid}:{queue_msg_id}")],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("sent flag count");
        assert_eq!(sent_flag_count, 0, "{provider_id}");

        let (status_drop_q, dropped_q) = send_req(
            port,
            TOKEN,
            "POST",
            &format!("/api/sessions/{sid}/queue"),
            Some(
                &json!({
                    "input": {
                        "text": "queue message to drop",
                        "attachments": [{
                            "type": "image",
                            "mediaType": "image/png",
                            "name": "drop.png",
                            "source": { "type": "base64", "data": png_b64 }
                        }]
                    }
                })
                .to_string(),
            ),
        )
        .await;
        assert_eq!(
            status_drop_q,
            StatusCode::CREATED,
            "{provider_id}: {dropped_q}"
        );
        let drop_msg_id = dropped_q["message"]["id"].as_str().expect("drop msg id");
        let drop_art_id = dropped_q["message"]["input"]["attachments"][0]["source"]["artifactId"]
            .as_str()
            .expect("drop artifactId")
            .to_string();
        let (status_del_q, deleted_q) = send_req(
            port,
            TOKEN,
            "DELETE",
            &format!("/api/sessions/{sid}/queue/{drop_msg_id}"),
            None,
        )
        .await;
        assert_eq!(status_del_q, StatusCode::OK, "{provider_id}: {deleted_q}");
        let flag_count: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM desk_flags WHERE key = ?1",
                    [format!("queued_msg_artifacts:{sid}:{drop_msg_id}")],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("flag count");
        assert_eq!(flag_count, 0, "{provider_id}");

        let (status1, list1) = send_req(
            port,
            TOKEN,
            "GET",
            &format!("/api/artifacts?sessionId={sid}"),
            None,
        )
        .await;
        assert_eq!(status1, StatusCode::OK, "{provider_id}: {list1}");
        let (status2, list2) = send_req(
            port,
            TOKEN,
            "GET",
            &format!("/api/artifacts?sessionId={sid}"),
            None,
        )
        .await;
        assert_eq!(status2, StatusCode::OK, "{provider_id}: {list2}");
        assert_eq!(list1, list2, "{provider_id}");

        let entries = list1.as_array().expect("artifacts array");
        let find_art = |id: &str| {
            entries
                .iter()
                .find(|entry| entry["id"].as_str() == Some(id))
                .unwrap_or_else(|| panic!("{provider_id}: missing artifact {id}: {list1}"))
        };

        let initial_art = find_art(&initial_art_id);
        assert_eq!(
            initial_art["threadId"].as_str(),
            Some(initial_thread_id.as_str()),
            "{provider_id}"
        );
        assert_eq!(
            initial_art["itemId"].as_str(),
            Some(initial_item_id.as_str()),
            "{provider_id}"
        );

        let followup_art = find_art(&followup_art_id);
        assert_eq!(
            followup_art["threadId"].as_str(),
            Some(followup_thread_id.as_str()),
            "{provider_id}"
        );
        assert_eq!(
            followup_art["itemId"].as_str(),
            Some(followup_item_id.as_str()),
            "{provider_id}"
        );

        let queued_art = find_art(&queued_art_id);
        assert_eq!(
            queued_art["threadId"].as_str(),
            Some(promoted_item.thread_id.as_str()),
            "{provider_id}"
        );
        assert_eq!(
            queued_art["itemId"].as_str(),
            Some(promoted_item_id),
            "{provider_id}"
        );

        let patched_art = find_art(&patched_art_id);
        assert_eq!(
            patched_art["threadId"].as_str(),
            Some(promoted_item.thread_id.as_str()),
            "{provider_id}"
        );
        assert_eq!(
            patched_art["itemId"].as_str(),
            Some(promoted_item_id),
            "{provider_id}"
        );

        let removed_art = find_art(&removed_art_id);
        assert!(removed_art["threadId"].is_null(), "{provider_id}");
        assert!(removed_art["itemId"].is_null(), "{provider_id}");

        let dropped_art = find_art(&drop_art_id);
        assert!(dropped_art["threadId"].is_null(), "{provider_id}");
        assert!(dropped_art["itemId"].is_null(), "{provider_id}");

        let legacy_art = find_art(&legacy_art_id);
        assert!(legacy_art["threadId"].is_null(), "{provider_id}");
        assert!(legacy_art["itemId"].is_null(), "{provider_id}");

        let (meta_status, meta) = send_req(
            port,
            TOKEN,
            "GET",
            &format!("/api/artifacts/{initial_art_id}/meta"),
            None,
        )
        .await;
        assert_eq!(meta_status, StatusCode::OK, "{provider_id}: {meta}");
        assert_eq!(
            meta["threadId"].as_str(),
            Some(initial_thread_id.as_str()),
            "{provider_id}"
        );
        assert_eq!(
            meta["itemId"].as_str(),
            Some(initial_item_id.as_str()),
            "{provider_id}"
        );
    }

    h.shutdown().await;
}

#[tokio::test]
async fn queued_busy_message_artifacts_bind_and_clear_on_delete() {
    let h = Harness::start("artifact-busy-queue").await;
    let work_dir = h.root.join("ws");
    fs::create_dir_all(&work_dir).expect("ws");

    let real_fake_cli = h.root.join("fake-cli.sh");
    fake_provider::build_universal_fake_cli(&real_fake_cli, &fake_provider::FakeCliSpec::default());
    let gate_file = h.root.join("gate.hold");
    fs::write(&gate_file, "hold").expect("gate file");
    let gated_cli = h.root.join("gated-fake-cli.sh");
    let wrapper = format!(
        "#!/bin/sh\ngate=\"{}\"\ni=0\nwhile [ -f \"$gate\" ] && [ \"$i\" -lt 200 ]; do\n  sleep 0.05\n  i=$((i + 1))\ndone\nexec \"{}\" \"$@\"\n",
        gate_file.display(),
        real_fake_cli.display()
    );
    fake_provider::write_executable(&gated_cli, &wrapper);

    h.server.set_test_provider_bin(Some(gated_cli));
    let port = h.port();
    let db = h.server.state().db.clone().expect("db");

    let png_bytes: Vec<u8> = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 1, 2, 3, 4, 5, 6, 7,
    ];
    let png_b64 = encode_base64(&png_bytes);
    let provider_id = SupportedProvider::ALL[0].id();

    let (status, created) = send_req(
        port,
        TOKEN,
        "POST",
        "/api/sessions",
        Some(
            &json!({
                "provider": provider_id,
                "cwd": work_dir.display().to_string(),
                "input": {
                    "text": "blocking initial turn",
                    "attachments": [{
                        "type": "image",
                        "mediaType": "image/png",
                        "name": "block.png",
                        "source": { "type": "base64", "data": png_b64 }
                    }]
                }
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let legacy_art_id = "art-legacy-busy-3224";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, session_id, thread_id, item_id, created_at)
             VALUES (?1, 'file', 'legacy.txt', 'text/plain', 'artifacts/legacy.txt', 1, ?2, NULL, NULL, '2026-12-01T00:00:00Z')",
            [legacy_art_id, sid.as_str()],
        )?;
        Ok(())
    })
    .expect("seed legacy artifact");

    let (keep_status, keep_resp) = send_req(
        port,
        TOKEN,
        "POST",
        &format!("/api/sessions/{sid}/messages"),
        Some(
            &json!({
                "whenBusy": "queue",
                "input": {
                    "text": "busy queued keep",
                    "attachments": [{
                        "type": "image",
                        "mediaType": "image/png",
                        "name": "busy-keep.png",
                        "source": { "type": "base64", "data": png_b64 }
                    }]
                }
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(keep_status, StatusCode::OK, "{keep_resp}");
    assert_eq!(keep_resp["status"], "queued", "{keep_resp}");

    let (del_status, del_resp) = send_req(
        port,
        TOKEN,
        "POST",
        &format!("/api/sessions/{sid}/messages"),
        Some(
            &json!({
                "whenBusy": "queue",
                "input": {
                    "text": "busy queued delete",
                    "attachments": [{
                        "type": "image",
                        "mediaType": "image/png",
                        "name": "busy-del.png",
                        "source": { "type": "base64", "data": png_b64 }
                    }]
                }
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(del_status, StatusCode::OK, "{del_resp}");
    assert_eq!(del_resp["status"], "queued", "{del_resp}");
    let del_turn_id = del_resp["turnId"].as_str().expect("del turnId").to_string();

    let items_before = db.list_items(&sid).expect("items before delete");
    let block_item = items_before
        .iter()
        .find(|rec| rec.item["input"]["text"].as_str() == Some("blocking initial turn"))
        .expect("block item");
    let keep_item = items_before
        .iter()
        .find(|rec| rec.item["input"]["text"].as_str() == Some("busy queued keep"))
        .expect("keep item");
    let del_item = items_before
        .iter()
        .find(|rec| rec.item["input"]["text"].as_str() == Some("busy queued delete"))
        .expect("del item");
    let block_art_id = block_item.item["input"]["attachments"][0]["source"]["artifactId"]
        .as_str()
        .expect("block art id")
        .to_string();
    let keep_art_id = keep_item.item["input"]["attachments"][0]["source"]["artifactId"]
        .as_str()
        .expect("keep art id")
        .to_string();
    let del_art_id = del_item.item["input"]["attachments"][0]["source"]["artifactId"]
        .as_str()
        .expect("del art id")
        .to_string();
    let del_item_id = del_item.item["id"]
        .as_str()
        .expect("del item id")
        .to_string();

    let (list_st_before, list_before) = send_req(
        port,
        TOKEN,
        "GET",
        &format!("/api/artifacts?sessionId={sid}"),
        None,
    )
    .await;
    assert_eq!(list_st_before, StatusCode::OK, "{list_before}");
    let before_entries = list_before.as_array().expect("artifacts array");
    let find_before = |id: &str| {
        before_entries
            .iter()
            .find(|entry| entry["id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("missing artifact {id}: {list_before}"))
    };
    assert_eq!(
        find_before(&keep_art_id)["threadId"].as_str(),
        Some(keep_item.thread_id.as_str())
    );
    assert_eq!(
        find_before(&keep_art_id)["itemId"].as_str(),
        keep_item.item["id"].as_str()
    );
    assert_eq!(
        find_before(&del_art_id)["threadId"].as_str(),
        Some(del_item.thread_id.as_str())
    );
    assert_eq!(
        find_before(&del_art_id)["itemId"].as_str(),
        Some(del_item_id.as_str())
    );

    let (cancel_st, cancel_resp) = send_req(
        port,
        TOKEN,
        "DELETE",
        &format!("/api/sessions/{sid}/queue/turn-{del_turn_id}"),
        None,
    )
    .await;
    assert_eq!(cancel_st, StatusCode::OK, "{cancel_resp}");

    let items_after_del = db.list_items(&sid).expect("items after delete");
    let cancelled_item = items_after_del
        .iter()
        .find(|rec| rec.item["id"].as_str() == Some(del_item_id.as_str()))
        .expect("cancelled item");
    assert_eq!(cancelled_item.item["status"], "cancelled");
    assert_eq!(
        cancelled_item.item["input"]["attachments"]
            .as_array()
            .expect("cancelled attachments")
            .len(),
        0
    );

    let (list_st_after, list_after) = send_req(
        port,
        TOKEN,
        "GET",
        &format!("/api/artifacts?sessionId={sid}"),
        None,
    )
    .await;
    assert_eq!(list_st_after, StatusCode::OK, "{list_after}");
    let after_entries = list_after.as_array().expect("artifacts array");
    let find_after = |id: &str| {
        after_entries
            .iter()
            .find(|entry| entry["id"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("missing artifact {id}: {list_after}"))
    };
    assert!(find_after(&del_art_id)["threadId"].is_null());
    assert!(find_after(&del_art_id)["itemId"].is_null());
    assert_eq!(
        find_after(&del_art_id)["sessionId"].as_str(),
        Some(sid.as_str())
    );
    assert_eq!(
        find_after(&keep_art_id)["threadId"].as_str(),
        Some(keep_item.thread_id.as_str())
    );
    assert_eq!(
        find_after(&keep_art_id)["itemId"].as_str(),
        keep_item.item["id"].as_str()
    );
    assert_eq!(
        find_after(&block_art_id)["threadId"].as_str(),
        Some(block_item.thread_id.as_str())
    );
    assert_eq!(
        find_after(&block_art_id)["itemId"].as_str(),
        block_item.item["id"].as_str()
    );
    assert!(find_after(legacy_art_id)["threadId"].is_null());
    assert!(find_after(legacy_art_id)["itemId"].is_null());

    let _ = fs::remove_file(&gate_file);
    let snap = wait_for_turn_count_idle(port, &sid, 2).await;
    assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
    assert_eq!(snap["turns"][1]["status"], "completed", "{snap}");

    h.shutdown().await;
}
