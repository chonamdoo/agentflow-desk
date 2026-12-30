#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch3::voice::{VoiceModelPin, VoiceRuntimePin, VoiceTestConfig};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::vault::PersistenceMode;
use bytes::Bytes;
use http::header::{CACHE_CONTROL, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const TOKEN: &str = "voice-g55-e2e-token-0123456789abcdef0123456789";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn build_pcm16_wav(sample_rate: u32, channels: u16, sample_count: usize) -> Vec<u8> {
    let data_len = (sample_count * (channels as usize) * 2) as u32;
    let riff_len = 36 + data_len;
    let byte_rate = sample_rate * (channels as u32) * 2;
    let block_align = channels * 2;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(44 + data_len as usize, 0u8);
    out
}

fn write_exec_script(path: &Path, body: &str) {
    fs::write(path, body.as_bytes()).expect("write script");
    let mut perms = fs::metadata(path).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

struct VoiceFixture {
    server: RunningServer,
    root: PathBuf,
    data_dir: PathBuf,
}

impl VoiceFixture {
    async fn start(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-voice-g55-{label}-{}-{}-{nanos}",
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
            version: "0.0.0-voice-e2e".to_string(),
            instance_id: "voice-e2e-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn voice test server");
        Self {
            server,
            root,
            data_dir,
        }
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    async fn request_raw(
        &self,
        method: Method,
        path: &str,
        bearer: Option<&str>,
        content_type: Option<&str>,
        body: Vec<u8>,
    ) -> (StatusCode, http::HeaderMap, Vec<u8>) {
        let stream = TcpStream::connect(("127.0.0.1", self.port()))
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
            .header("host", format!("127.0.0.1:{}", self.port()));
        if let Some(tok) = bearer {
            builder = builder.header("authorization", format!("Bearer {tok}"));
        }
        if let Some(ct) = content_type {
            builder = builder.header("content-type", ct);
        }
        let req = builder
            .body(Full::new(Bytes::from(body)))
            .expect("build req");
        let resp = sender.send_request(req).await.expect("send req");
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes()
            .to_vec();
        (status, headers, bytes)
    }

    async fn check_stt(&self, path: &str, wav: &[u8], status: StatusCode, result: &str) {
        let (actual, _, body) = self
            .request_raw(
                Method::POST,
                path,
                Some(TOKEN),
                Some("audio/wav"),
                wav.to_vec(),
            )
            .await;
        assert_eq!(actual, status, "{path}");
        let data: Value = serde_json::from_slice(&body).expect("STT response");
        let field = if status.is_success() {
            &data["engine"]
        } else {
            &data["error"]["code"]
        };
        assert_eq!(field.as_str(), Some(result), "{path}");
    }

    async fn json_req(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("encode"))
            .unwrap_or_default();
        let ct = (!payload.is_empty()).then_some("application/json");
        let (status, _, bytes) = self
            .request_raw(method, path, Some(TOKEN), ct, payload)
            .await;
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

type MockRoutes = Arc<Mutex<HashMap<String, (u16, String, Vec<u8>)>>>;

struct MockHttpServer {
    port: u16,
    routes: MockRoutes,
    seen_headers: Arc<Mutex<Vec<String>>>,
    stop_tx: tokio::sync::oneshot::Sender<()>,
}

impl MockHttpServer {
    async fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind mock server");
        let port = listener.local_addr().expect("addr").port();
        let routes: MockRoutes = Arc::new(Mutex::new(HashMap::new()));
        let seen_headers: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let routes_ref = Arc::clone(&routes);
        let headers_ref = Arc::clone(&seen_headers);
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    accepted = listener.accept() => {
                        let Ok((mut stream, _)) = accepted else { break; };
                        let routes_ref = Arc::clone(&routes_ref);
                        let headers_ref = Arc::clone(&headers_ref);
                        tokio::spawn(async move {
                            let mut buf = Vec::new();
                            let mut tmp = [0u8; 4096];
                            let head_end = loop {
                                let Ok(n) = stream.read(&mut tmp).await else { return; };
                                if n == 0 { return; }
                                buf.extend_from_slice(&tmp[..n]);
                                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                    break pos + 4;
                                }
                            };
                            let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                            if let Ok(mut g) = headers_ref.lock() {
                                g.push(head.clone());
                            }
                            let content_len = head
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    k.trim().eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                                .unwrap_or(0);
                            while buf.len() < head_end + content_len {
                                let Ok(n) = stream.read(&mut tmp).await else { return; };
                                if n == 0 { break; }
                                buf.extend_from_slice(&tmp[..n]);
                            }
                            let first_line = head.lines().next().unwrap_or("");
                            let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                            let entry = routes_ref.lock().ok().and_then(|m| m.get(target).cloned());
                            let (status, ct, body) = entry.unwrap_or((
                                404,
                                "application/json".to_string(),
                                b"{\"error\":\"not_found\"}".to_vec(),
                            ));
                            let header = format!(
                                "HTTP/1.1 {status} OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(header.as_bytes()).await;
                            let _ = stream.write_all(&body).await;
                            let _ = stream.shutdown().await;
                        });
                    }
                }
            }
        });

        Self {
            port,
            routes,
            seen_headers,
            stop_tx,
        }
    }

    fn set_route(&self, path: &str, status: u16, ct: &str, body: Vec<u8>) {
        if let Ok(mut g) = self.routes.lock() {
            g.insert(path.to_string(), (status, ct.to_string(), body));
        }
    }

    fn shutdown(self) {
        let _ = self.stop_tx.send(());
    }
}

#[tokio::test]
async fn g55_local_whisper_sha256_fail_closed_and_stt_e2e() {
    let f = VoiceFixture::start("local-stt").await;
    let mock = MockHttpServer::start().await;

    for (method, path) in [
        (Method::GET, "/api/voice/local"),
        (Method::GET, "/api/voice/voices"),
        (Method::POST, "/api/tts"),
        (Method::POST, "/api/stt"),
        (Method::POST, "/api/utility/speech-summary"),
    ] {
        let (st, _, _) = f.request_raw(method, path, None, None, Vec::new()).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{path} must require auth");
    }

    let (st, snap) = f.json_req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["voice.speech"],
        json!({ "state": "available" })
    );
    assert_eq!(
        snap["capabilities"]["items"]["voice.local_stt"],
        json!({ "state": "available" })
    );

    assert_eq!(
        snap["capabilities"]["items"]["voice.stt_explicit_engine"],
        snap["capabilities"]["items"]["voice.speech"]
    );
    let whisper_log = f.root.join("whisper-invocations.log");
    let fake_whisper_script = format!(
        "#!/bin/sh\necho \"args:$*|vault=${{AFDESK_VAULT_KEY:-clean}}\" >> \"{}\"\nprintf \"[BLANK_AUDIO] hello local whisper (silence)\\n\"\n",
        whisper_log.display()
    );
    let whisper_bytes = fake_whisper_script.as_bytes().to_vec();
    let whisper_sha = sha256_hex(&whisper_bytes);
    let model_bytes = b"GGML-FAKE-MODEL-BYTES-FOR-G55-TEST".to_vec();
    let model_sha = sha256_hex(&model_bytes);

    let fake_afconvert = f.root.join("fake-afconvert.sh");
    let afconvert_log = f.root.join("afconvert.log");
    let valid_wav = build_pcm16_wav(16_000, 1, 3_200);
    let valid_wav_file = f.root.join("fixture-valid.wav");
    fs::write(&valid_wav_file, &valid_wav).expect("write valid wav fixture");
    write_exec_script(
        &fake_afconvert,
        &format!(
            "#!/bin/sh\necho \"$*\" >> \"{}\"\nout=\"\"\nfor arg in \"$@\"; do out=\"$arg\"; done\ncp \"{}\" \"$out\"\n",
            afconvert_log.display(),
            valid_wav_file.display()
        ),
    );

    mock.set_route(
        "/runtime/whisper-cli",
        200,
        "application/octet-stream",
        whisper_bytes.clone(),
    );
    mock.set_route(
        "/models/ggml-base.en-q5_1.bin",
        200,
        "application/octet-stream",
        b"TAMPERED-BAD-SHA256-BYTES".to_vec(),
    );

    let el = MockHttpServer::start().await;
    let oa = MockHttpServer::start().await;
    el.set_route(
        "/v1/speech-to-text",
        200,
        "application/json",
        br#"{"text":"sample","language_code":"en"}"#.to_vec(),
    );
    oa.set_route(
        "/v1/audio/transcriptions",
        200,
        "application/json",
        br#"{"text":"sample","language":"en"}"#.to_vec(),
    );
    let recipients = || {
        (
            el.seen_headers.lock().unwrap().len(),
            oa.seen_headers.lock().unwrap().len(),
        )
    };
    let vault = Arc::new(af_desk_server::vault::ServerVault::with_backends(
        Some(f.data_dir.clone()),
        Arc::new(af_desk_server::vault::InMemoryKeyStore::new()),
        Arc::new(af_desk_server::vault::MapEnvLookup::empty()),
    ));
    f.server.replace_test_vault(vault.clone());
    let test_cfg = VoiceTestConfig {
        platform: Some("darwin-arm64".to_string()),
        unsupported_reason: None,
        runtime_pin: Some(VoiceRuntimePin {
            version: "1.7.4-test".to_string(),
            url: Some(format!(
                "http://127.0.0.1:{}/runtime/whisper-cli",
                mock.port
            )),
            sha256: whisper_sha.clone(),
            bytes: whisper_bytes.len() as u64,
            local_bin: None,
        }),
        model_pins: Some(vec![VoiceModelPin {
            id: "base.en".to_string(),
            file: "ggml-base.en-q5_1.bin".to_string(),
            url: format!(
                "http://127.0.0.1:{}/models/ggml-base.en-q5_1.bin",
                mock.port
            ),
            sha256: model_sha.clone(),
            bytes: model_bytes.len() as u64,
            label: "Base (English)".to_string(),
            hint: "Fast, good accuracy".to_string(),
            english_only: true,
            recommended: true,
        }]),
        say_bin: None,
        afconvert_bin: Some(fake_afconvert.clone()),
        elevenlabs_base_url: Some(format!("http://127.0.0.1:{}", el.port)),
        openai_base_url: Some(format!("http://127.0.0.1:{}", oa.port)),
        allow_test_http: true,
    };
    f.server.set_test_voice_config(Some(test_cfg.clone()));

    let (st, bad_model) = f
        .json_req(
            Method::POST,
            "/api/voice/local/models/not-a-model/download",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_model["error"]["code"], "unknown_model");

    let (st, initial) = f.json_req(Method::GET, "/api/voice/local", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(initial["supported"], json!(true));
    assert_eq!(initial["runtime"]["state"], json!("missing"));
    assert_eq!(initial["models"][0]["state"], json!("missing"));

    let (st, _) = f
        .json_req(
            Method::POST,
            "/api/voice/local/models/base.en/download",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let mut failed_status = Value::Null;
    for _ in 0..80 {
        let (_, s) = f.json_req(Method::GET, "/api/voice/local", None).await;
        if s["runtime"]["state"] != "downloading" && s["models"][0]["state"] != "downloading" {
            failed_status = s;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(failed_status["runtime"]["state"], json!("installed"));
    assert_eq!(failed_status["models"][0]["state"], json!("failed"));
    assert!(
        !f.data_dir
            .join("models/whisper/ggml-base.en-q5_1.bin")
            .exists(),
        "corrupted model must not be promoted to disk"
    );

    let (st, _, stt_missing_model) = f
        .request_raw(
            Method::POST,
            "/api/stt?engine=local",
            Some(TOKEN),
            Some("audio/wav"),
            valid_wav.clone(),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    let err_json: Value = serde_json::from_slice(&stt_missing_model).expect("err json");
    assert_eq!(err_json["error"]["code"], "local_model_missing");
    for provider in ["elevenlabs", "openai"] {
        f.check_stt(
            &format!("/api/stt?engine={provider}"),
            &valid_wav,
            StatusCode::CONFLICT,
            "missing_api_key",
        )
        .await;
        vault
            .set_secret(
                &format!("{provider}.apiKey"),
                "mock-stt",
                PersistenceMode::MemoryOnly,
            )
            .unwrap();
    }
    for engine in ["browser", "openai", "elevenlabs", "local"] {
        let (st, _) = f
            .json_req(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "voice": { "dictation": { "engine": engine } } })),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
        if engine == "local" {
            f.check_stt(
                "/api/stt",
                &valid_wav,
                StatusCode::SERVICE_UNAVAILABLE,
                "local_model_missing",
            )
            .await;
        } else {
            f.check_stt(
                "/api/stt",
                &valid_wav,
                StatusCode::BAD_REQUEST,
                "stt_engine_required",
            )
            .await;
        }
    }
    for query in [
        "engine=",
        "engine=browser",
        "engine=unknown",
        "engine=local&%65ngine=openai",
        "engine=openai&engine=openai",
    ] {
        f.check_stt(
            &format!("/api/stt?{query}"),
            &valid_wav,
            StatusCode::BAD_REQUEST,
            "invalid_engine",
        )
        .await;
    }
    let path = f.data_dir.join("settings.json");
    let saved = fs::read(&path).unwrap();
    fs::write(&path, b"{").unwrap();
    f.check_stt(
        "/api/stt",
        &valid_wav,
        StatusCode::SERVICE_UNAVAILABLE,
        "settings_unreadable",
    )
    .await;
    assert_eq!(fs::read(&path).unwrap(), b"{");
    fs::write(&path, saved).unwrap();
    assert_eq!(recipients(), (0, 0));

    assert!(!whisper_log.exists());

    mock.set_route(
        "/models/ggml-base.en-q5_1.bin",
        200,
        "application/octet-stream",
        model_bytes.clone(),
    );
    let (st, _) = f
        .json_req(
            Method::POST,
            "/api/voice/local/models/base.en/download",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let mut ready_status = Value::Null;
    for _ in 0..80 {
        let (_, s) = f.json_req(Method::GET, "/api/voice/local", None).await;
        if s["models"][0]["state"] == "installed" && s["runtime"]["state"] == "installed" {
            ready_status = s;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(ready_status["models"][0]["state"], json!("installed"));
    assert_eq!(
        ready_status["models"][0]["sizeOnDisk"],
        json!(model_bytes.len())
    );

    let (st, _, raw_stt_body) = f
        .request_raw(
            Method::POST,
            "/api/stt?engine=local&language=en-US",
            Some(TOKEN),
            Some("audio/wav"),
            valid_wav.clone(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let raw_stt: Value = serde_json::from_slice(&raw_stt_body).expect("stt json");
    assert_eq!(raw_stt["text"], json!("hello local whisper"));
    f.check_stt("/api/stt", &valid_wav, StatusCode::OK, "local")
        .await;
    assert_eq!(raw_stt["engine"], json!("local"));
    assert_eq!(raw_stt["language"], json!("en"));
    assert!(raw_stt["elapsedMs"].is_u64());
    let log_text = fs::read_to_string(&whisper_log).expect("read whisper log");
    assert!(log_text.contains("|vault=clean"), "{log_text}");

    let boundary = "----afVoiceBoundary123";
    let mut mp_body = Vec::new();
    mp_body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"clip.m4a\"\r\nContent-Type: audio/mp4\r\n\r\n"
        )
        .as_bytes(),
    );
    mp_body.extend_from_slice(b"FAKE-M4A-BYTES");
    mp_body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    let (st, _, mp_stt_body) = f
        .request_raw(
            Method::POST,
            "/api/stt?engine=local",
            Some(TOKEN),
            Some(&format!("multipart/form-data; boundary={boundary}")),
            mp_body,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let mp_stt: Value = serde_json::from_slice(&mp_stt_body).expect("mp stt json");
    assert_eq!(mp_stt["text"], json!("hello local whisper"));
    let af_log = fs::read_to_string(&afconvert_log).expect("afconvert log");
    assert!(af_log.contains("-f WAVE -d LEI16@16000 -c 1"), "{af_log}");

    let too_long_wav = build_pcm16_wav(16_000, 1, 16_000 * 121);
    let (st, _, long_err) = f
        .request_raw(
            Method::POST,
            "/api/stt?engine=local",
            Some(TOKEN),
            Some("audio/wav"),
            too_long_wav,
        )
        .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);
    let long_json: Value = serde_json::from_slice(&long_err).expect("long json");
    assert_eq!(long_json["error"]["code"], "audio_too_long");

    let model_disk_path = f.data_dir.join("models/whisper/ggml-base.en-q5_1.bin");
    let mut tampered_model = model_bytes.clone();
    tampered_model[0] ^= 0xFF;
    fs::write(&model_disk_path, &tampered_model).expect("tamper model");
    let invocations_before = fs::read_to_string(&whisper_log).unwrap().lines().count();
    let (st, _, tamper_body) = f
        .request_raw(
            Method::POST,
            "/api/stt?engine=local",
            Some(TOKEN),
            Some("audio/wav"),
            valid_wav.clone(),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    let tamper_json: Value = serde_json::from_slice(&tamper_body).expect("tamper json");
    assert_eq!(
        tamper_json["error"]["code"],
        "local_model_checksum_mismatch"
    );
    assert_eq!(
        fs::read_to_string(&whisper_log).unwrap().lines().count(),
        invocations_before,
        "tampered model must fail closed before executing whisper-cli"
    );

    fs::write(&model_disk_path, &model_bytes).expect("restore model");

    let (st, _, too_large_body) = f
        .request_raw(
            Method::POST,
            "/api/stt?engine=local",
            Some(TOKEN),
            Some("audio/wav"),
            vec![0u8; 25 * 1024 * 1024 + 1],
        )
        .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);
    let too_large_json: Value = serde_json::from_slice(&too_large_body).expect("too large json");
    assert_eq!(too_large_json["error"]["code"], "audio_too_large");

    f.server.set_test_voice_config(Some(VoiceTestConfig {
        afconvert_bin: None,
        ..test_cfg.clone()
    }));
    let (st, _, unsup_body) = f
        .request_raw(
            Method::POST,
            "/api/stt?engine=local",
            Some(TOKEN),
            Some("audio/wav"),
            b"NOT-A-VALID-WAV-HEADER".to_vec(),
        )
        .await;
    assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let unsup_json: Value = serde_json::from_slice(&unsup_body).expect("unsupported audio json");
    assert_eq!(unsup_json["error"]["code"], "unsupported_audio");
    f.server.set_test_voice_config(Some(test_cfg.clone()));

    let runtime_disk_path = f
        .data_dir
        .join("models/whisper/runtime/darwin-arm64-1.7.4-test/whisper-cli");
    let mut tampered_rt = whisper_bytes.clone();
    tampered_rt[0] ^= 0x01;
    fs::write(&runtime_disk_path, &tampered_rt).expect("tamper runtime");
    let (st, _, rt_tamper_body) = f
        .request_raw(
            Method::POST,
            "/api/stt?engine=local",
            Some(TOKEN),
            Some("audio/wav"),
            valid_wav.clone(),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    let rt_tamper_json: Value = serde_json::from_slice(&rt_tamper_body).expect("rt tamper");
    assert_eq!(
        rt_tamper_json["error"]["code"],
        "local_runtime_checksum_mismatch"
    );
    assert_eq!(
        fs::read_to_string(&whisper_log).unwrap().lines().count(),
        invocations_before
    );

    assert_eq!(recipients(), (0, 0));
    f.check_stt(
        "/api/stt?engine=elevenlabs",
        &valid_wav,
        StatusCode::OK,
        "elevenlabs",
    )
    .await;
    assert_eq!(recipients(), (1, 0));
    f.check_stt(
        "/api/stt?engine=openai",
        &valid_wav,
        StatusCode::OK,
        "openai",
    )
    .await;
    assert_eq!(recipients(), (1, 1));
    el.shutdown();
    oa.shutdown();

    let (st, deleted) = f
        .json_req(Method::DELETE, "/api/voice/local/models/base.en", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(deleted["models"][0]["state"], json!("missing"));
    assert!(!model_disk_path.exists());

    mock.shutdown();
    f.shutdown().await;
}

#[tokio::test]
async fn g55_tts_voices_speech_summary_and_cloud_vault_isolation_e2e() {
    let f = VoiceFixture::start("tts-cloud").await;
    let mock = MockHttpServer::start().await;

    let fake_say = f.root.join("fake-say.sh");
    let fake_afconvert = f.root.join("fake-afconvert-tts.sh");
    let say_log = f.root.join("say.log");
    write_exec_script(
        &fake_say,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"-v\" ] && [ \"$2\" = \"?\" ]; then\n  printf \"Samantha            en_US    # Hello, I am Samantha.\\n\"\n  printf \"Yuna                ko_KR    # 안녕하세요, 유나입니다.\\n\"\n  exit 0\nfi\necho \"$*\" >> \"{}\"\nout=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"-o\" ]; then out=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nprintf \"FORM-FAKE-AIFF\" > \"$out\"\n",
            say_log.display()
        ),
    );
    let wav_sample = build_pcm16_wav(22_050, 1, 1_024);
    let wav_fixture = f.root.join("tts-sample.wav");
    fs::write(&wav_fixture, &wav_sample).expect("write tts sample");
    write_exec_script(
        &fake_afconvert,
        &format!(
            "#!/bin/sh\nout=\"\"\nfor arg in \"$@\"; do out=\"$arg\"; done\ncp \"{}\" \"$out\"\n",
            wav_fixture.display()
        ),
    );

    f.server.set_test_voice_config(Some(VoiceTestConfig {
        say_bin: Some(fake_say),
        afconvert_bin: Some(fake_afconvert),
        elevenlabs_base_url: Some(format!("http://127.0.0.1:{}", mock.port)),
        openai_base_url: Some(format!("http://127.0.0.1:{}", mock.port)),
        allow_test_http: true,
        ..Default::default()
    }));

    let (st, voices) = f.json_req(Method::GET, "/api/voice/voices", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(voices["voices"][0]["id"], json!("Samantha"));
    assert_eq!(voices["voices"][1]["id"], json!("Yuna"));
    assert_eq!(voices["voices"][1]["labels"]["locale"], json!("ko_KR"));

    let (st, bad_voice) = f
        .json_req(
            Method::POST,
            "/api/tts",
            Some(json!({ "text": "hello", "voiceId": "-unsafe" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_voice["error"]["code"], "invalid_voice_id");

    let (st, headers, tts_bytes) = f
        .request_raw(
            Method::POST,
            "/api/tts",
            Some(TOKEN),
            Some("application/json"),
            serde_json::to_vec(&json!({ "text": "Testing local speech", "voiceId": "Samantha" }))
                .unwrap(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(headers.get(CONTENT_TYPE).unwrap(), "audio/wav");
    assert_eq!(headers.get(CACHE_CONTROL).unwrap(), "no-store");
    assert_eq!(headers.get(X_CONTENT_TYPE_OPTIONS).unwrap(), "nosniff");
    assert_eq!(tts_bytes, wav_sample);
    let say_log_text = fs::read_to_string(&say_log).expect("say log");
    assert!(say_log_text.contains("-v Samantha"), "{say_log_text}");

    let md = "# Heading\n\nHere is [a report](https://example.com) with **bold** and `code`.\n\n```rust\nfn hidden() {}\n```\n\nSecond sentence! Third sentence should be dropped.";
    let (st, summary) = f
        .json_req(
            Method::POST,
            "/api/utility/speech-summary",
            Some(json!({ "text": md })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(summary["source"], json!("plain"));
    let summary_text = summary["text"].as_str().unwrap();
    assert!(summary_text.contains("Heading"));
    assert!(summary_text.contains("a report"));
    assert!(!summary_text.contains("fn hidden"));
    assert!(!summary_text.contains("Third sentence"));

    let (st, missing_key) = f
        .json_req(Method::GET, "/api/voice/voices?engine=elevenlabs", None)
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(missing_key["error"]["code"], "missing_api_key");

    let vault = Arc::new(af_desk_server::vault::ServerVault::new_for_runtime(Some(
        f.data_dir.clone(),
    )));
    vault
        .set_secret(
            "elevenlabs.apiKey",
            "el-secret-token-for-test",
            PersistenceMode::MemoryOnly,
        )
        .expect("set vault secret");
    f.server.replace_test_vault(vault);

    mock.set_route(
        "/v2/voices?page_size=100",
        200,
        "application/json",
        br#"{"voices":[{"voice_id":"v1","name":"Rachel","category":"premade"}]}"#.to_vec(),
    );
    let (st, el_voices) = f
        .json_req(Method::GET, "/api/voice/voices?engine=elevenlabs", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(el_voices["voices"][0]["id"], json!("v1"));

    mock.set_route(
        "/v1/speech-to-text",
        200,
        "application/json",
        br#"{"text":"cloud transcript","language_code":"en"}"#.to_vec(),
    );
    let (st, _, el_stt_body) = f
        .request_raw(
            Method::POST,
            "/api/stt?engine=elevenlabs&language=en",
            Some(TOKEN),
            Some("audio/webm"),
            b"WEBM-BYTES".to_vec(),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let el_stt: Value = serde_json::from_slice(&el_stt_body).expect("el stt");
    assert_eq!(el_stt["text"], json!("cloud transcript"));
    assert_eq!(el_stt["engine"], json!("elevenlabs"));
    {
        let seen = mock.seen_headers.lock().unwrap();
        assert!(
            seen.iter().any(|h| h
                .to_ascii_lowercase()
                .contains("xi-api-key: el-secret-token-for-test")),
            "expected xi-api-key header via curl stdin config"
        );
    }

    mock.shutdown();
    f.shutdown().await;
}

#[tokio::test]
async fn g55_default_voice_env_without_test_override_serves_local_status() {
    let f = VoiceFixture::start("default-env").await;
    let (st, status) = f.json_req(Method::GET, "/api/voice/local", None).await;
    assert_eq!(st, StatusCode::OK);
    let expected_os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        x => x,
    };
    let expected_arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        x => x,
    };
    assert_eq!(
        status["platform"],
        json!(format!("{expected_os}-{expected_arch}"))
    );
    assert!(
        status["models"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()),
        "default voice env must still expose pinned Whisper model catalog: {status}"
    );
    f.shutdown().await;
}
