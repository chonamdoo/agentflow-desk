#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TestHarness {
    root: PathBuf,
    srv: RunningServer,
}

impl TestHarness {
    async fn start(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-mobile-parity-e2e-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: TEST_TOKEN.to_string(),
            version: "0.7.10-mobile-parity-e2e".to_string(),
            host_mode: HostMode::Normal,
            headless_host: false,
            instance_id: format!("inst-mobile-parity-{seq}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let srv = spawn_server(cfg, None).await.expect("spawn server");
        Self { root, srv }
    }

    fn port(&self) -> u16 {
        self.srv.port()
    }

    fn root(&self) -> &Path {
        &self.root
    }

    async fn stop(self) {
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn send_http(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = match json_body {
        Some(v) => Bytes::from(serde_json::to_vec(v).expect("encode json")),
        None => Bytes::new(),
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    if json_body.is_some() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let resp = sender
        .send_request(builder.body(Full::new(bytes)).expect("build request"))
        .await
        .expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

struct P256Keypair {
    pkcs8_pem_path: PathBuf,
    spki_b64: String,
}

impl P256Keypair {
    fn generate(dir: &Path, name: &str) -> Self {
        let raw_path = dir.join(format!("{name}-raw.pem"));
        let pkcs8_pem_path = dir.join(format!("{name}-pkcs8.pem"));
        let spki_der_path = dir.join(format!("{name}-pub.der"));
        assert!(
            Command::new("openssl")
                .args([
                    "ecparam",
                    "-name",
                    "prime256v1",
                    "-genkey",
                    "-noout",
                    "-out"
                ])
                .arg(&raw_path)
                .status()
                .expect("openssl ecparam")
                .success()
        );
        assert!(
            Command::new("openssl")
                .args(["pkcs8", "-topk8", "-nocrypt", "-in"])
                .arg(&raw_path)
                .arg("-out")
                .arg(&pkcs8_pem_path)
                .status()
                .expect("openssl pkcs8")
                .success()
        );
        assert!(
            Command::new("openssl")
                .args(["ec", "-in"])
                .arg(&pkcs8_pem_path)
                .args(["-pubout", "-outform", "DER", "-out"])
                .arg(&spki_der_path)
                .status()
                .expect("openssl pubout")
                .success()
        );
        let spki_der = fs::read(&spki_der_path).expect("read spki");
        Self {
            pkcs8_pem_path,
            spki_b64: base64_std(&spki_der),
        }
    }

    fn sign(&self, payload: &str) -> String {
        let tmp_msg = self.pkcs8_pem_path.with_extension("msg");
        let tmp_sig = self.pkcs8_pem_path.with_extension("sig");
        fs::write(&tmp_msg, payload.as_bytes()).expect("write msg");
        assert!(
            Command::new("openssl")
                .args(["dgst", "-sha256", "-sign"])
                .arg(&self.pkcs8_pem_path)
                .arg("-out")
                .arg(&tmp_sig)
                .arg(&tmp_msg)
                .status()
                .expect("openssl sign")
                .success()
        );
        let sig = fs::read(&tmp_sig).expect("read sig");
        base64_std(&sig)
    }
}

fn base64_std(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

async fn pair_mobile(port: u16, device_id: &str, spki_b64: Option<&str>) -> (String, String) {
    let (st, issued) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "allowLoopback": true, "scope": "mobile:standard" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "mobile-pair: {issued}");
    let mut payload = json!({
        "code": issued["code"],
        "env": issued["environmentId"],
        "deviceId": device_id,
        "deviceName": device_id,
        "platform": "ios",
    });
    if let Some(pk) = spki_b64 {
        payload["biometricPublicKey"] = json!(pk);
    }
    let (st, exchanged) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&payload),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair exchange: {exchanged}");
    (
        exchanged["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string(),
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string(),
    )
}

#[tokio::test]
async fn p256_biometric_estop_and_approval_ticket_journey() {
    let h = TestHarness::start("bio-estop-ticket").await;
    let kp_a = P256Keypair::generate(h.root(), "phone-a");
    let kp_b = P256Keypair::generate(h.root(), "phone-b");

    let (sid_a, tok_a) = pair_mobile(h.port(), "dev-phone-a", Some(&kp_a.spki_b64)).await;
    let (sid_b, tok_b) = pair_mobile(h.port(), "dev-phone-b", Some(&kp_b.spki_b64)).await;
    let (_sid_nokey, tok_nokey) = pair_mobile(h.port(), "dev-nokey", None).await;

    let (st, devices_resp) =
        send_http(h.port(), "GET", "/api/mobile/devices", Some(&tok_a), None).await;
    assert_eq!(st, StatusCode::OK, "{devices_resp}");
    assert_eq!(devices_resp["push"]["apns"], false);
    assert_eq!(devices_resp["push"]["fcm"], false);
    let devices = devices_resp["devices"].as_array().expect("devices array");
    assert!(
        devices
            .iter()
            .any(|d| d["id"] == sid_a && d["is_current"] == true)
    );
    assert!(
        devices
            .iter()
            .any(|d| d["id"] == sid_b && d["is_current"] == false)
    );

    let (st, rel_inactive) = send_http(
        h.port(),
        "POST",
        "/api/bots/estop/release-challenge",
        Some(&tok_a),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{rel_inactive}");
    assert_eq!(rel_inactive["error"]["code"], "estop_not_active");

    let (st, engaged) = send_http(
        h.port(),
        "POST",
        "/api/bots/estop",
        Some(&tok_a),
        Some(&json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{engaged}");
    assert_eq!(engaged["estop"], true);

    let (st, owner_chal) = send_http(
        h.port(),
        "POST",
        "/api/bots/estop/release-challenge",
        Some(TEST_TOKEN),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{owner_chal}");
    assert_eq!(owner_chal["error"]["code"], "release_challenge_mobile_only");

    let (st, nokey_chal) = send_http(
        h.port(),
        "POST",
        "/api/bots/estop/release-challenge",
        Some(&tok_nokey),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{nokey_chal}");
    assert_eq!(nokey_chal["error"]["code"], "biometric_key_missing");

    let (st, chal) = send_http(
        h.port(),
        "POST",
        "/api/bots/estop/release-challenge",
        Some(&tok_a),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{chal}");
    let ch_id = chal["biometricChallengeId"].as_str().expect("id");
    let ch_payload = chal["signingPayload"].as_str().expect("payload");
    assert!(ch_id.starts_with("tbc_"), "{ch_id}");
    assert!(ch_payload.starts_with("agentflow-bio-v1\n"), "{ch_payload}");

    let wrong_sig = kp_b.sign(ch_payload);
    let (st, bad_release) = send_http(
        h.port(),
        "POST",
        "/api/bots/estop",
        Some(&tok_a),
        Some(&json!({
            "active": false,
            "reason": "wrong phone key",
            "biometricChallengeId": ch_id,
            "biometricSignature": wrong_sig,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{bad_release}");
    assert_eq!(bad_release["error"]["code"], "biometric_required");

    let (st, chal2) = send_http(
        h.port(),
        "POST",
        "/api/bots/estop/release-challenge",
        Some(&tok_a),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{chal2}");
    let ch2_id = chal2["biometricChallengeId"].as_str().expect("id2");
    let ch2_payload = chal2["signingPayload"].as_str().expect("payload2");
    let valid_sig = kp_a.sign(ch2_payload);

    let (st, cross_device) = send_http(
        h.port(),
        "POST",
        "/api/bots/estop",
        Some(&tok_b),
        Some(&json!({
            "active": false,
            "biometricChallengeId": ch2_id,
            "biometricSignature": valid_sig,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{cross_device}");
    assert_eq!(cross_device["error"]["code"], "release_challenge_invalid");

    let (st, released) = send_http(
        h.port(),
        "POST",
        "/api/bots/estop",
        Some(&tok_a),
        Some(&json!({
            "active": false,
            "reason": "verified operator thumbprint",
            "biometricChallengeId": ch2_id,
            "biometricSignature": valid_sig,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{released}");
    assert_eq!(released["estop"], false);
    assert_eq!(released["clearedBy"], sid_a);

    let (st, replay_release) = send_http(
        h.port(),
        "POST",
        "/api/bots/estop",
        Some(&tok_a),
        Some(&json!({
            "active": false,
            "biometricChallengeId": ch2_id,
            "biometricSignature": valid_sig,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{replay_release}");
    assert_eq!(replay_release["error"]["code"], "estop_not_active");

    let (st, created_bot) = send_http(
        h.port(),
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({
            "name": "Parity Ops Bot",
            "role": "ops",
            "provider": "claude",
            "permissionTier": "T1",
            "domains": ["inbox"],
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");
    let bot_id = created_bot["bot"]["botId"].as_str().expect("botId");

    let (st, eval_resp) = send_http(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/tools/evaluate"),
        Some(TEST_TOKEN),
        Some(&json!({
            "tool": "computer_click",
            "turnKey": "tk-bio-1",
            "slot": 0,
            "actionClass": "write_scoped",
            "reversible": false,
            "route": "host",
            "target": { "kind": "app", "value": "com.apple.Safari" },
            "args": { "bundleId": "com.apple.Safari", "x": 10, "y": 20 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{eval_resp}");
    assert_eq!(eval_resp["effect"], "ask");
    assert_eq!(eval_resp["actionClass"], "destructive");
    let approval_id = eval_resp["approvalId"].as_str().expect("approvalId");
    let payload_sha256 = eval_resp["payloadSha256"].as_str().expect("payloadSha256");
    let policy_epoch = eval_resp["policyEpoch"].as_i64().expect("policyEpoch");

    let (st, issued_tkt) = send_http(
        h.port(),
        "POST",
        "/api/bots/tickets/issue",
        Some(&tok_a),
        Some(&json!({
            "approvalId": approval_id,
            "action": "approve",
            "payloadSha256": payload_sha256,
            "policyEpoch": policy_epoch,
            "channel": "mobile",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{issued_tkt}");
    let ticket_obj = issued_tkt["ticket"].clone();
    let ticket_id = ticket_obj["ticketId"]
        .as_str()
        .expect("ticketId")
        .to_string();

    let (st, unsigned_dispatch) = send_http(
        h.port(),
        "POST",
        "/api/bots/tickets/dispatch",
        Some(&tok_a),
        Some(&json!({ "kind": "ticket", "ticket": ticket_obj })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{unsigned_dispatch}");
    assert_eq!(unsigned_dispatch["error"]["code"], "biometric_required");

    let (st, other_phone_chal) = send_http(
        h.port(),
        "POST",
        "/api/bots/tickets/biometric-challenge",
        Some(&tok_b),
        Some(&json!({ "ticketId": ticket_id })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{other_phone_chal}");
    assert_eq!(
        other_phone_chal["error"]["code"],
        "approval_ticket_device_mismatch"
    );

    let (st, owner_tkt_chal) = send_http(
        h.port(),
        "POST",
        "/api/bots/tickets/biometric-challenge",
        Some(TEST_TOKEN),
        Some(&json!({ "ticketId": ticket_id })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{owner_tkt_chal}");
    assert_eq!(
        owner_tkt_chal["error"]["code"],
        "biometric_challenge_mobile_only"
    );

    let (st, missing_tkt_chal) = send_http(
        h.port(),
        "POST",
        "/api/bots/tickets/biometric-challenge",
        Some(&tok_a),
        Some(&json!({ "ticketId": "tkt_missing_123" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_tkt_chal}");
    assert_eq!(
        missing_tkt_chal["error"]["code"],
        "approval_ticket_not_found"
    );

    let (st, tkt_chal) = send_http(
        h.port(),
        "POST",
        "/api/bots/tickets/biometric-challenge",
        Some(&tok_a),
        Some(&json!({ "ticketId": ticket_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tkt_chal}");
    let t_ch_id = tkt_chal["biometricChallengeId"].as_str().expect("t_ch_id");
    let t_payload = tkt_chal["signingPayload"].as_str().expect("t_payload");
    let t_sig = kp_a.sign(t_payload);

    let (st, dispatched) = send_http(
        h.port(),
        "POST",
        "/api/bots/tickets/dispatch",
        Some(&tok_a),
        Some(&json!({
            "kind": "ticket",
            "ticket": ticket_obj,
            "biometricChallengeId": t_ch_id,
            "biometricSignature": t_sig,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{dispatched}");
    assert_eq!(dispatched["ok"], true);
    assert_eq!(dispatched["dispatched"], true);
    assert_eq!(dispatched["kind"], "ticket");

    use af_desk_server::routes_batch3::mobile_crypto::verify_p256_der_signature;
    verify_p256_der_signature(&kp_a.spki_b64, t_payload.as_bytes(), &t_sig).expect("direct verify");
    assert!(verify_p256_der_signature(&kp_a.spki_b64, b"tampered", &t_sig).is_err());
    assert!(verify_p256_der_signature("not-base64!", t_payload.as_bytes(), &t_sig).is_err());

    h.stop().await;
}
