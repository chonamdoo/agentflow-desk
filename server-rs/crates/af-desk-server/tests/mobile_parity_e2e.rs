#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::{DeskDb, KNOWN_PROVIDER_IDS};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch3::mobile_crypto::{
    base64_decode, sign_jwt_es256, sign_jwt_rs256, verify_p256_der_signature,
};
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::vault::{InMemoryKeyStore, MapEnvLookup, ServerVault};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};

#[path = "support/fake_push.rs"]
mod fake_push;

use fake_push::{Pushes, start_fake_push};

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const UNSEEN_PROVIDER: &str = "unseen-provider";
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
        Self::open(root).await
    }

    async fn restart(self) -> Self {
        self.srv.shutdown().await;
        Self::open(self.root).await
    }

    async fn open(root: PathBuf) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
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
            enable_ssh_attach: false,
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

    async fn new_inbox_item(&self, pushes: &Pushes, id: &str) -> Vec<String> {
        DeskDb::open(
            &self.root.join("data/agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
        .append_event(
            None,
            "inbox.created",
            &json!({ "item": { "id": id, "kind": "message", "notify": "needs_you" } }),
        )
        .expect("append event");
        let (st, saved) = send_http(
            self.port(),
            "PATCH",
            "/api/settings",
            Some(TEST_TOKEN),
            Some(&json!({ "notifications": { "sound": true } })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{saved}");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while pushes.lock().expect("pushes").is_empty() {
            assert!(tokio::time::Instant::now() < deadline, "no push for {id}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
        std::mem::take(&mut *pushes.lock().expect("pushes"))
            .into_iter()
            .map(|(_, push)| {
                let delivery = push["deliveryId"].as_str().expect("deliveryId");
                delivery.split_once(':').expect("seq:id").1.to_string()
            })
            .collect()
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
    pair_mobile_with_scope(port, device_id, spki_b64, "mobile:standard").await
}

async fn pair_mobile_with_scope(
    port: u16,
    device_id: &str,
    spki_b64: Option<&str>,
    scope: &str,
) -> (String, String) {
    let (st, issued) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "allowLoopback": true, "scope": scope })),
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

fn trim_leading_zeros(slice: &[u8]) -> Vec<u8> {
    let pos = slice
        .iter()
        .position(|&b| b != 0)
        .unwrap_or(slice.len().saturating_sub(1));
    slice[pos..].to_vec()
}

fn raw_rs_to_der(r: &[u8], s: &[u8]) -> Vec<u8> {
    let mut r_enc = trim_leading_zeros(r);
    if r_enc[0] & 0x80 != 0 {
        r_enc.insert(0, 0x00);
    }
    let mut s_enc = trim_leading_zeros(s);
    if s_enc[0] & 0x80 != 0 {
        s_enc.insert(0, 0x00);
    }
    let inner_len = 2 + r_enc.len() + 2 + s_enc.len();
    let mut out = vec![0x30, inner_len as u8, 0x02, r_enc.len() as u8];
    out.extend_from_slice(&r_enc);
    out.push(0x02);
    out.push(s_enc.len() as u8);
    out.extend_from_slice(&s_enc);
    out
}

#[test]
fn openssl_cross_checks_p256_verify_es256_sign_and_rs256_sign() {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-mobile-crypto-test-{}-{seq}-{nanos}",
        std::process::id(),
    ));
    fs::create_dir_all(&dir).expect("temp dir");

    let ec_key_path = dir.join("ec_key.pem");
    let ec_pub_path = dir.join("ec_pub.der");
    let msg_path = dir.join("msg.bin");
    let sig_path = dir.join("sig.der");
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
            .arg(&ec_key_path)
            .status()
            .expect("openssl ecparam")
            .success()
    );
    let ec_pkcs8_path = dir.join("ec_pkcs8.pem");
    assert!(
        Command::new("openssl")
            .args(["pkcs8", "-topk8", "-nocrypt", "-in"])
            .arg(&ec_key_path)
            .arg("-out")
            .arg(&ec_pkcs8_path)
            .status()
            .expect("openssl pkcs8")
            .success()
    );
    assert!(
        Command::new("openssl")
            .args(["ec", "-in"])
            .arg(&ec_pkcs8_path)
            .args(["-pubout", "-outform", "DER", "-out"])
            .arg(&ec_pub_path)
            .status()
            .expect("openssl pubout")
            .success()
    );
    let msg = b"agentflow-bio-v1\ntbc_123\nestop-release:4\n-";
    fs::write(&msg_path, msg).expect("msg");
    assert!(
        Command::new("openssl")
            .args(["dgst", "-sha256", "-sign"])
            .arg(&ec_pkcs8_path)
            .arg("-out")
            .arg(&sig_path)
            .arg(&msg_path)
            .status()
            .expect("openssl sign")
            .success()
    );

    let spki_der = fs::read(&ec_pub_path).expect("spki");
    let spki_b64 = base64_std(&spki_der);
    let sig_der = fs::read(&sig_path).expect("sig");
    let sig_b64 = base64_std(&sig_der);
    verify_p256_der_signature(&spki_b64, msg, &sig_b64).expect("verify real openssl p256");
    assert!(verify_p256_der_signature(&spki_b64, b"tampered", &sig_b64).is_err());

    let ec_pem = fs::read_to_string(&ec_pkcs8_path).expect("ec pem");
    let jwt_es256 = sign_jwt_es256(
        r#"{"alg":"ES256","kid":"K1"}"#,
        r#"{"iss":"T1","iat":1700000000}"#,
        &ec_pem,
    )
    .expect("es256 jwt");
    let parts: Vec<&str> = jwt_es256.split('.').collect();
    assert_eq!(parts.len(), 3);
    let raw_es256 = base64_decode(parts[2]).expect("raw");
    assert_eq!(raw_es256.len(), 64);
    let der_es256 = raw_rs_to_der(&raw_es256[..32], &raw_es256[32..]);
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    verify_p256_der_signature(&spki_b64, signing_input.as_bytes(), &base64_std(&der_es256))
        .expect("es256 jwt must verify with same P-256 public key");

    let rsa_key_path = dir.join("rsa_pkcs8.pem");
    let rsa_pub_path = dir.join("rsa_pub.pem");
    assert!(
        Command::new("openssl")
            .args([
                "genpkey",
                "-algorithm",
                "RSA",
                "-pkeyopt",
                "rsa_keygen_bits:2048",
                "-out",
            ])
            .arg(&rsa_key_path)
            .status()
            .expect("openssl rsa")
            .success()
    );
    assert!(
        Command::new("openssl")
            .args(["pkey", "-in"])
            .arg(&rsa_key_path)
            .args(["-pubout", "-out"])
            .arg(&rsa_pub_path)
            .status()
            .expect("openssl rsa pub")
            .success()
    );
    let rsa_pem = fs::read_to_string(&rsa_key_path).expect("rsa pem");
    let jwt_rs256 = sign_jwt_rs256(
        r#"{"alg":"RS256","typ":"JWT"}"#,
        r#"{"iss":"bot@proj.iam.gserviceaccount.com"}"#,
        &rsa_pem,
    )
    .expect("rs256 jwt");
    let rparts: Vec<&str> = jwt_rs256.split('.').collect();
    let rs_input_path = dir.join("rs_in.txt");
    let rs_sig_path = dir.join("rs_sig.bin");
    fs::write(&rs_input_path, format!("{}.{}", rparts[0], rparts[1])).expect("rs in");
    let rs_sig = base64_decode(rparts[2]).expect("rs sig");
    fs::write(&rs_sig_path, &rs_sig).expect("rs sig file");
    assert!(
        Command::new("openssl")
            .args(["dgst", "-sha256", "-verify"])
            .arg(&rsa_pub_path)
            .arg("-signature")
            .arg(&rs_sig_path)
            .arg(&rs_input_path)
            .status()
            .expect("openssl verify rs256")
            .success()
    );

    let _ = fs::remove_dir_all(&dir);
}

async fn capture_pushes(h: &TestHarness) -> Pushes {
    let (push_config, captured) = start_fake_push(h.root(), Arc::default()).await;
    h.srv.set_mobile_push_config_override(Some(push_config));
    captured
}

#[tokio::test]
async fn a_script_approval_is_pushed_only_to_phones_that_may_see_it() {
    let h = TestHarness::start("push-script").await;
    let captured = capture_pushes(&h).await;

    let owner = async |method: &str, path: &str, body: Value, expected: StatusCode| {
        let (st, payload) = send_http(h.port(), method, path, Some(TEST_TOKEN), Some(&body)).await;
        assert_eq!(st, expected, "{path}: {payload}");
        payload
    };
    let skill_dir = h.root().join("data/skill-sources/script-skill");
    fs::create_dir_all(skill_dir.join("scripts")).expect("skill dir");
    fs::write(skill_dir.join("SKILL.md"), "# Script Skill\n").expect("SKILL.md");
    fs::write(skill_dir.join("scripts/run.sh"), "echo 1\n").expect("run.sh");
    let (tree_sha256, manifest) =
        af_desk_db::bot_home_skills::compute_skill_tree_sha256(&skill_dir).expect("tree sha");

    let mut projects = Vec::new();
    for (bot, in_project) in [
        ("bot-allowed", true),
        ("bot-other", true),
        ("bot-free", false),
    ] {
        let project_id = if in_project {
            let repo = h.root().join(bot);
            fs::create_dir_all(repo.join(".git")).expect("create repo");
            let created = owner(
                "POST",
                "/api/projects",
                json!({ "path": repo.to_string_lossy() }),
                StatusCode::CREATED,
            )
            .await;
            let id = created["project"]["id"].as_str().expect("project id");
            Some(id.to_string())
        } else {
            None
        };
        owner(
            "POST",
            "/api/bots",
            json!({
                "botId": bot, "slug": bot, "displayName": bot, "agentHarness": "codex",
                "subagentConfig": { "mode": "off" }, "projectId": project_id
            }),
            StatusCode::CREATED,
        )
        .await;
        let installed = h
            .root()
            .join("data/bots")
            .join(bot)
            .join("skills/sk-script");
        fs::create_dir_all(installed.join("scripts")).expect("installed skill dir");
        fs::copy(skill_dir.join("SKILL.md"), installed.join("SKILL.md")).expect("copy SKILL.md");
        fs::copy(
            skill_dir.join("scripts/run.sh"),
            installed.join("scripts/run.sh"),
        )
        .expect("copy run.sh");
        owner(
            "POST",
            &format!("/api/bots/{bot}/skills"),
            json!({
                "skillId": "sk-script",
                "gitCommit": "0123456789abcdef0123456789abcdef01234567",
                "treeSha256": tree_sha256,
                "name": "Script Skill",
                "description": "Runs helper",
                "manifest": manifest,
                "instructionsBytes": 16,
                "origin": "owner"
            }),
            StatusCode::CREATED,
        )
        .await;
        projects.extend(project_id);
    }

    for (device, project_ids) in [("all", vec![]), ("limited", vec![projects[0].clone()])] {
        let mut request = json!({ "allowLoopback": true, "scope": "mobile:standard" });
        if !project_ids.is_empty() {
            request["projectIds"] = json!(project_ids);
        }
        let issued = owner("POST", "/api/network/mobile-pair", request, StatusCode::OK).await;
        let (st, exchanged) = send_http(
            h.port(),
            "POST",
            "/api/auth/pair/exchange",
            None,
            Some(&json!({
                "code": issued["code"], "deviceId": device, "deviceName": device, "platform": "ios"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{exchanged}");
        let (st, registered) = send_http(
            h.port(),
            "POST",
            "/api/mobile/push-token",
            exchanged["sessionToken"].as_str(),
            Some(&json!({ "platform": "apns", "token": format!("apns-{device}") })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{registered}");
    }

    for (bot, expected) in [
        ("bot-other", vec!["/3/device/apns-all"]),
        (
            "bot-allowed",
            vec!["/3/device/apns-all", "/3/device/apns-limited"],
        ),
        ("bot-free", vec!["/3/device/apns-all"]),
    ] {
        captured.lock().expect("cap").clear();
        let run = owner(
            "POST",
            &format!("/api/bots/{bot}/runs"),
            json!({ "domain": "custom" }),
            StatusCode::CREATED,
        )
        .await;
        let asked = owner(
            "POST",
            &format!("/api/bots/{bot}/skills/activate"),
            json!({
                "runId": run["runId"],
                "skillId": "sk-script"
            }),
            StatusCode::FORBIDDEN,
        )
        .await;
        let card = format!(
            "apr:{}",
            asked["approval"]["approvalId"]
                .as_str()
                .expect("approvalId")
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while captured.lock().expect("cap").len() < expected.len() {
            assert!(tokio::time::Instant::now() < deadline, "{bot}: no push");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let pushes = captured.lock().expect("cap").clone();
        let mut reached: Vec<&str> = pushes.iter().map(|(path, _)| path.as_str()).collect();
        reached.sort_unstable();
        assert_eq!(reached, expected, "{bot}");
        assert!(pushes.iter().all(|(_, push)| push["cardId"] == card));
    }

    h.stop().await;
}

#[tokio::test]
async fn mobile_push_token_lifecycle_and_live_apns_fcm_dispatch() {
    let h = TestHarness::start("push-live").await;

    let captured = capture_pushes(&h).await;

    let (sid_ios, tok_ios) = pair_mobile(h.port(), "dev-ios", None).await;
    let (_sid_and, tok_and) = pair_mobile(h.port(), "dev-android", None).await;

    let (st, m_err) = send_http(
        h.port(),
        "GET",
        "/api/mobile/push-token",
        Some(&tok_ios),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{m_err}");
    assert_eq!(m_err["error"]["code"], "method_not_allowed");

    let (st, dev_req_err) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(TEST_TOKEN),
        Some(&json!({ "platform": "apns", "token": "tok" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{dev_req_err}");
    assert_eq!(dev_req_err["error"]["code"], "device_id_required");

    let (st, plat_err) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok_ios),
        Some(&json!({ "platform": "windows", "token": "tok" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{plat_err}");
    assert_eq!(plat_err["error"]["code"], "invalid_push_platform");

    let (st, tok_err) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok_ios),
        Some(&json!({ "platform": "apns", "token": "bad token" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{tok_err}");
    assert_eq!(tok_err["error"]["code"], "invalid_push_token");

    let (st, reg_ios) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok_ios),
        Some(&json!({ "platform": "apns", "token": "apns-tok-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reg_ios}");
    assert_eq!(reg_ios["registered"], true);
    assert_eq!(reg_ios["platform"], "apns");
    assert_eq!(reg_ios["serverPushEnabled"], true);

    let (st, reg_and) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok_and),
        Some(&json!({ "platform": "fcm", "token": "fcm-tok-2" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reg_and}");
    assert_eq!(reg_and["registered"], true);

    let (st, dev_list) =
        send_http(h.port(), "GET", "/api/mobile/devices", Some(&tok_ios), None).await;
    assert_eq!(st, StatusCode::OK, "{dev_list}");
    assert_eq!(dev_list["push"]["apns"], true);
    assert_eq!(dev_list["push"]["fcm"], true);

    let (st, del_ios) = send_http(
        h.port(),
        "DELETE",
        "/api/mobile/push-token",
        Some(&tok_ios),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{del_ios}");
    assert_eq!(del_ios["removed"], true);

    let (st, reg_ios2) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok_ios),
        Some(&json!({ "platform": "apns", "token": "apns-tok-1b" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reg_ios2}");

    let (st, created_bot) = send_http(
        h.port(),
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({
            "name": "Push Bot",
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
            "turnKey": "tk-push-1",
            "slot": 0,
            "actionClass": "write_scoped",
            "reversible": false,
            "route": "host",
            "target": { "kind": "app", "value": "com.apple.Safari" },
            "args": { "bundleId": "com.apple.Safari", "x": 1, "y": 2 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{eval_resp}");
    let approval_id = eval_resp["approvalId"].as_str().expect("approvalId");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if captured.lock().expect("cap").len() >= 2 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for APNs and FCM push delivery: {:?}",
            captured.lock().expect("cap")
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    {
        let pushes = captured.lock().expect("cap");
        let expected_card = format!("apr:{approval_id}");
        let apns_hit = pushes
            .iter()
            .find(|(p, _)| p == "/3/device/apns-tok-1b")
            .expect("apns push");
        assert_eq!(apns_hit.1["cardId"], expected_card);
        assert_eq!(
            apns_hit.1["aps"]["alert"]["body"],
            "Push Bot: 되돌릴 수 없게 지우기 승인 필요"
        );
        let fcm_hit = pushes
            .iter()
            .find(|(p, _)| p == "/fcm/send")
            .expect("fcm push");
        assert_eq!(fcm_hit.1["message"]["token"], "fcm-tok-2");
        assert_eq!(fcm_hit.1["message"]["data"]["cardId"], expected_card);
        assert_eq!(
            fcm_hit.1["message"]["notification"]["body"],
            "Push Bot: 되돌릴 수 없게 지우기 승인 필요"
        );
    }

    let (st, revoked) = send_http(
        h.port(),
        "DELETE",
        &format!("/api/mobile/devices/{sid_ios}"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{revoked}");

    captured.lock().expect("cap").clear();
    let (st, eval_resp2) = send_http(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/tools/evaluate"),
        Some(TEST_TOKEN),
        Some(&json!({
            "tool": "computer_click",
            "turnKey": "tk-push-2",
            "slot": 0,
            "actionClass": "write_scoped",
            "reversible": false,
            "route": "host",
            "target": { "kind": "app", "value": "com.apple.Safari" },
            "args": { "bundleId": "com.apple.Safari", "x": 3, "y": 4 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{eval_resp2}");

    let deadline2 = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if !captured.lock().expect("cap").is_empty() {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline2);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    {
        let pushes = captured.lock().expect("cap");
        assert!(
            pushes.iter().all(|(p, _)| p == "/fcm/send"),
            "revoked ios token must not receive push: {pushes:?}"
        );
    }

    let (_sid_gone, tok_gone) = pair_mobile(h.port(), "dev-gone", None).await;
    let (st, reg_gone) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok_gone),
        Some(&json!({ "platform": "apns", "token": "apns-gone-410" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reg_gone}");
    captured.lock().expect("cap").clear();
    let (st, eval_resp3) = send_http(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/tools/evaluate"),
        Some(TEST_TOKEN),
        Some(&json!({
            "tool": "computer_click",
            "turnKey": "tk-push-3",
            "slot": 0,
            "actionClass": "write_scoped",
            "reversible": false,
            "route": "host",
            "target": { "kind": "app", "value": "com.apple.Safari" },
            "args": { "bundleId": "com.apple.Safari", "x": 5, "y": 6 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{eval_resp3}");
    let deadline3 = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if captured
            .lock()
            .expect("cap")
            .iter()
            .any(|(p, _)| p == "/3/device/apns-gone-410")
        {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline3);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    captured.lock().expect("cap").clear();
    let (st, eval_resp4) = send_http(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/tools/evaluate"),
        Some(TEST_TOKEN),
        Some(&json!({
            "tool": "computer_click",
            "turnKey": "tk-push-4",
            "slot": 0,
            "actionClass": "write_scoped",
            "reversible": false,
            "route": "host",
            "target": { "kind": "app", "value": "com.apple.Safari" },
            "args": { "bundleId": "com.apple.Safari", "x": 7, "y": 8 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{eval_resp4}");
    let deadline4 = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if !captured.lock().expect("cap").is_empty() {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline4);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    {
        let pushes = captured.lock().expect("cap");
        assert!(
            pushes.iter().all(|(p, _)| p == "/fcm/send"),
            "410-pruned token must not be retried: {pushes:?}"
        );
    }

    h.stop().await;
}

#[tokio::test]
async fn outbound_send_approval_pushes_once_per_phone_without_the_message() {
    let h = TestHarness::start("push-send").await;
    h.srv
        .replace_test_vault(Arc::new(ServerVault::with_backends(
            Some(h.root().join("data")),
            Arc::new(InMemoryKeyStore::new()),
            Arc::new(MapEnvLookup::empty()),
        )));
    let upstream = TcpListener::bind(("127.0.0.1", 0)).await.expect("upstream");
    h.srv.set_connector_egress_override(
        "connector.test.example:80",
        upstream.local_addr().expect("upstream addr"),
    );
    let captured = capture_pushes(&h).await;
    for (device, platform) in [("dev-ios", "apns"), ("dev-android", "fcm")] {
        let (_, bearer) = pair_mobile(h.port(), device, None).await;
        let (st, registered) = send_http(
            h.port(),
            "POST",
            "/api/mobile/push-token",
            Some(&bearer),
            Some(&json!({ "platform": platform, "token": format!("{platform}-send") })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{registered}");
    }
    let (st, connector) = send_http(
        h.port(),
        "POST",
        "/api/connectors",
        Some(TEST_TOKEN),
        Some(&json!({
            "id": "slack-push",
            "kind": "slack",
            "label": "Slack Push",
            "accountLabel": "AcmeOps",
            "apiBaseUrl": "http://connector.test.example/api",
            "secrets": { "botToken": "xoxb-valid-slack-token-001" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{connector}");

    let mut bots = Vec::new();
    for provider in KNOWN_PROVIDER_IDS.iter().chain(&[UNSEEN_PROVIDER]) {
        let unseen = *provider == UNSEEN_PROVIDER;
        let name = format!("Send {provider}");
        let (st, created) = send_http(
            h.port(),
            "POST",
            "/api/bots",
            Some(TEST_TOKEN),
            Some(&json!({
                "displayName": name,
                "role": "engineer",
                "agentHarness": if unseen { "claude" } else { *provider },
                "model": "offline-model"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {created}");
        let bot = created["bot"]["botId"].as_str().expect("botId").to_string();
        if unseen {
            let renamed = DeskDb::open(&h.root().join("data").join("agentflow.db"), None)
                .expect("open db")
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE desk_flags SET value = replace(value, '\"claude\"', ?1) \
                         WHERE key = ?2 AND instr(value, '\"claude\"') > 0",
                        [
                            format!("\"{UNSEEN_PROVIDER}\""),
                            format!("bot_provider_pref:{bot}"),
                        ],
                    )
                    .map_err(af_desk_db::DbError::from)
                })
                .expect("rename the provider");
            assert_eq!(renamed, 1);
        }
        let (st, bound) = send_http(
            h.port(),
            "PUT",
            &format!("/api/connectors/bots/{bot}/bindings/slack-push"),
            Some(TEST_TOKEN),
            Some(&json!({ "mode": "send_with_approval", "ownerOnlyChat": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {bound}");
        bots.push((name, bot));
    }

    let mut expected = Vec::new();
    for (name, bot) in &bots {
        let (st, asked) = send_http(
            h.port(),
            "POST",
            "/api/connectors/slack-push/send-request",
            Some(TEST_TOKEN),
            Some(&json!({
                "botId": bot,
                "runId": format!("run-{bot}"),
                "preview": {
                    "connectorId": "slack-push",
                    "kind": "slack",
                    "accountLabel": "AcmeOps",
                    "recipientsOrTarget": ["C_PRIVATE_TARGET"],
                    "subject": "Private subject line",
                    "bodyPreview": "Private body text",
                    "attachmentCount": 0,
                    "attachmentSha256s": []
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{name}: {asked}");
        let card = format!("apr:{}", asked["approvalId"].as_str().expect("approvalId"));
        for path in ["/3/device/apns-send", "/fcm/send"] {
            expected.push((
                path.to_string(),
                card.clone(),
                format!("{name}: 보내기 승인 필요"),
            ));
        }

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while captured.lock().expect("cap").len() < expected.len() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{name}: {:?}",
                captured.lock().expect("cap")
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    tokio::time::sleep(Duration::from_millis(200)).await;

    let pushes = captured.lock().expect("cap").clone();
    let mut delivered = Vec::new();
    for (path, push) in &pushes {
        let (card, text) = if path == "/fcm/send" {
            (
                &push["message"]["data"]["cardId"],
                &push["message"]["notification"]["body"],
            )
        } else {
            (&push["cardId"], &push["aps"]["alert"]["body"])
        };
        delivered.push((
            path.clone(),
            card.as_str().expect("cardId").to_string(),
            text.as_str().expect("text").to_string(),
        ));
    }
    delivered.sort();
    expected.sort();
    assert_eq!(delivered, expected);
    let raw = json!(pushes).to_string();
    for private in [
        "C_PRIVATE_TARGET",
        "Private subject line",
        "Private body text",
        "AcmeOps",
    ] {
        assert!(!raw.contains(private), "{private} leaked: {raw}");
    }

    h.stop().await;
}

#[tokio::test]
async fn a_restart_does_not_push_old_things_again() {
    let first = TestHarness::start("push-restart").await;
    let (config, pushes) = start_fake_push(first.root(), Arc::default()).await;
    first
        .srv
        .set_mobile_push_config_override(Some(config.clone()));
    let (_, phone) = pair_mobile(first.port(), "dev-restart", None).await;
    let (st, registered) = send_http(
        first.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&phone),
        Some(&json!({ "platform": "apns", "token": "apns-restart" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{registered}");

    assert_eq!(first.new_inbox_item(&pushes, "before").await, ["before"]);
    let second = first.restart().await;
    second.srv.set_mobile_push_config_override(Some(config));
    assert_eq!(second.new_inbox_item(&pushes, "after").await, ["after"]);
    second.stop().await;
}

const FAKE_COMPUTER_HELPER: &str = r#"#!/usr/bin/env python3
import json, os, socket, sys

args = sys.argv[1:]
if "--agent" not in args or "--token-file" not in args:
    print(json.dumps({"accessibility": True, "screenRecording": True, "sessionLocked": False, "platform": "macos"}))
    sys.exit(0)
sock_path = args[args.index("--agent") + 1]
with open(args[args.index("--token-file") + 1], encoding="utf-8") as f:
    token = f.read().strip()
if os.path.exists(sock_path):
    os.unlink(sock_path)
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(sock_path)
srv.listen(4)
while True:
    conn, _ = srv.accept()
    with conn:
        rfile = conn.makefile("r", encoding="utf-8")
        wfile = conn.makefile("w", encoding="utf-8")
        auth = rfile.readline()
        if not auth or json.loads(auth).get("auth") != token:
            continue
        wfile.write(json.dumps({"ok": True, "ready": True}) + "\n")
        wfile.flush()
        for line in rfile:
            req = json.loads(line)
            with open("@LOG@", "a", encoding="utf-8") as f:
                f.write(req["method"] + "\n")
            result = {"performed": True, "verified": True, "summary": "ok"}
            wfile.write(json.dumps({"id": req["id"], "ok": True, "result": result}) + "\n")
            wfile.flush()
"#;

struct ApprovalRig {
    h: TestHarness,
    bot: String,
    other_bot: String,
}

impl ApprovalRig {
    async fn start(label: &str) -> Self {
        let h = TestHarness::start(label).await;
        let helper = h.root().join("fake-helper.py");
        let log = h.root().join("helper.log").display().to_string();
        fs::write(&helper, FAKE_COMPUTER_HELPER.replace("@LOG@", &log)).expect("write helper");
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).expect("chmod helper");
        h.srv.computer_use().set_test_helper(Some(helper));
        let mut rig = Self {
            h,
            bot: String::new(),
            other_bot: String::new(),
        };
        rig.bot = rig.create_bot("Risk Bot").await;
        rig.other_bot = rig.create_bot("Other Bot").await;
        rig
    }

    async fn create_bot(&self, name: &str) -> String {
        let body = json!({ "displayName": name, "role": "engineer" });
        let (st, created) = self.owner_post("/api/bots", &body).await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        created["bot"]["botId"].as_str().expect("botId").to_string()
    }

    async fn post(&self, bearer: &str, path: &str, body: &Value) -> (StatusCode, Value) {
        send_http(self.h.port(), "POST", path, Some(bearer), Some(body)).await
    }

    async fn owner_post(&self, path: &str, body: &Value) -> (StatusCode, Value) {
        self.post(TEST_TOKEN, path, body).await
    }

    async fn press_shortcut(&self, bearer: &str, approval_id: Option<&str>) -> Value {
        let mut body = json!({
            "method": "press_key",
            "params": {
                "bundleId": "com.example.notes",
                "key": "k",
                "modifiers": ["cmd"],
                "allowSystemShortcut": true
            }
        });
        if let Some(aid) = approval_id {
            body["approvalId"] = json!(aid);
        }
        let path = format!("/api/bots/{}/computer/action", self.bot);
        let (st, resp) = self.post(bearer, &path, &body).await;
        assert_eq!(st, StatusCode::OK, "{resp}");
        resp
    }

    async fn ask(&self, class: &str) -> String {
        let created = if class == "destructive" {
            self.press_shortcut(TEST_TOKEN, None).await
        } else {
            self.create_approval(TEST_TOKEN, class, None).await
        };
        let aid = created["approvalId"].as_str().expect("approvalId");
        assert_eq!(self.row(aid)["actionClass"], class);
        aid.to_string()
    }

    async fn create_approval(&self, bearer: &str, class: &str, sha: Option<&str>) -> Value {
        let mut body = json!({
            "runId": "run-risk",
            "stepId": format!("step-{}", TEMP_SEQ.fetch_add(1, Ordering::Relaxed)),
            "actionClass": class
        });
        if let Some(sha) = sha {
            body["payloadSha256"] = json!(sha);
        }
        let path = format!("/api/bots/{}/approvals", self.bot);
        let (st, created) = self.post(bearer, &path, &body).await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        created
    }

    async fn decide(
        &self,
        bearer: &str,
        bot: &str,
        approval_id: &str,
        route: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let path = format!("/api/bots/{bot}/approvals/{approval_id}/{route}");
        self.post(bearer, &path, &body).await
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(
            &self.h.root().join("data/agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }

    fn row(&self, approval_id: &str) -> Value {
        self.db()
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status, action_class, payload_sha256, policy_epoch, approved_at, \
                            approved_by, consumed_at, \
                            (SELECT COUNT(*) FROM events WHERE instr(payload, ?1) > 0) \
                     FROM bot_approvals WHERE approval_id = ?1",
                    [approval_id],
                    |r| {
                        Ok(json!({
                            "status": r.get::<_, String>(0)?,
                            "actionClass": r.get::<_, String>(1)?,
                            "payloadSha256": r.get::<_, String>(2)?,
                            "policyEpoch": r.get::<_, i64>(3)?,
                            "approvedAt": r.get::<_, Option<i64>>(4)?,
                            "approvedBy": r.get::<_, Option<String>>(5)?,
                            "consumedAt": r.get::<_, Option<i64>>(6)?,
                            "events": r.get::<_, i64>(7)?,
                        }))
                    },
                )
                .map_err(Into::into)
            })
            .expect("approval row")
    }

    async fn issue_ticket(&self, bearer: &str, approval_id: &str) -> Value {
        let row = self.row(approval_id);
        let body = json!({
            "approvalId": approval_id,
            "action": "approve",
            "payloadSha256": row["payloadSha256"],
            "policyEpoch": row["policyEpoch"],
            "channel": "mobile"
        });
        let (st, issued) = self.post(bearer, "/api/bots/tickets/issue", &body).await;
        assert_eq!(st, StatusCode::CREATED, "{issued}");
        issued["ticket"].clone()
    }

    fn presses(&self) -> usize {
        fs::read_to_string(self.h.root().join("helper.log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == "press_key")
            .count()
    }
}

#[tokio::test]
async fn phone_without_biometrics_cannot_approve_high_risk_bot_actions() {
    let rig = ApprovalRig::start("risk-routes").await;
    let port = rig.h.port();
    let key = P256Keypair::generate(rig.h.root(), "phone-risk");
    let (_, no_key) = pair_mobile(port, "dev-risk-nokey", None).await;
    let (_, phone) = pair_mobile(port, "dev-risk-key", Some(&key.spki_b64)).await;
    let (_, readonly) = pair_mobile_with_scope(port, "dev-risk-ro", None, "mobile:readonly").await;

    for class in ["destructive", "financial"] {
        let aid = rig.ask(class).await;
        let before = rig.row(&aid);
        for route in ["approve", "execute"] {
            for (who, bearer, code) in [
                ("no key", &no_key, "biometric_required"),
                ("key", &phone, "biometric_required"),
                ("readonly", &readonly, "forbidden"),
            ] {
                for bot in [rig.bot.as_str(), ""] {
                    let (st, body) = rig.decide(bearer, bot, &aid, route, json!({})).await;
                    let label = format!("{class} {route} {who} '{bot}': {body}");
                    assert_eq!(st, StatusCode::FORBIDDEN, "{label}");
                    assert_eq!(body["error"]["code"], code, "{label}");
                    assert_eq!(rig.row(&aid), before, "{label}");
                }
            }
        }
        if class == "destructive" {
            let retry = rig.press_shortcut(TEST_TOKEN, Some(&aid)).await;
            assert_eq!(retry["reason"], "approval_not_approved", "{retry}");
            assert_eq!(rig.presses(), 0);
        }

        let (st, denied) = rig
            .decide(
                &no_key,
                &rig.bot,
                &aid,
                "execute",
                json!({ "decision": "deny" }),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{class}: {denied}");
        assert_eq!(rig.row(&aid)["status"], "denied");

        let executed = if class == "destructive" {
            "approved"
        } else {
            "consumed"
        };
        for (route, status) in [("approve", "approved"), ("execute", executed)] {
            let aid = rig.ask(class).await;
            let (st, body) = rig
                .decide(TEST_TOKEN, &rig.bot, &aid, route, json!({}))
                .await;
            assert_eq!(st, StatusCode::OK, "owner {class} {route}: {body}");
            assert_eq!(body["status"], status, "owner {class} {route}");
            if class == "destructive" {
                let before = rig.presses();
                let first = rig.press_shortcut(TEST_TOKEN, Some(&aid)).await;
                assert_eq!(first["status"], "executed", "owner {route}: {first}");
                let second = rig.press_shortcut(TEST_TOKEN, Some(&aid)).await;
                assert_eq!(second["status"], "denied", "owner {route}: {second}");
                assert_eq!(rig.presses(), before + 1, "owner {route}");
            }
        }
    }

    for class in ["send", "write_external"] {
        for (route, status) in [("approve", "approved"), ("execute", "consumed")] {
            let aid = rig.ask(class).await;
            let (st, body) = rig.decide(&no_key, &rig.bot, &aid, route, json!({})).await;
            assert_eq!(st, StatusCode::OK, "phone {class} {route}: {body}");
            assert_eq!(body["status"], status, "phone {class} {route}");
        }
    }

    let aid = rig.ask("destructive").await;
    let ticket = rig.issue_ticket(&phone, &aid).await;
    let (st, challenge) = rig
        .post(
            &phone,
            "/api/bots/tickets/biometric-challenge",
            &json!({ "ticketId": ticket["ticketId"] }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{challenge}");
    let signature = key.sign(challenge["signingPayload"].as_str().expect("payload"));
    let (st, dispatched) = rig
        .post(
            &phone,
            "/api/bots/tickets/dispatch",
            &json!({
                "kind": "ticket",
                "ticket": ticket,
                "biometricChallengeId": challenge["biometricChallengeId"],
                "biometricSignature": signature
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{dispatched}");
    let before = rig.presses();
    let retry = rig.press_shortcut(TEST_TOKEN, Some(&aid)).await;
    assert_eq!(retry["status"], "executed", "{retry}");
    assert_eq!(rig.presses(), before + 1);

    rig.h.stop().await;
}

#[tokio::test]
async fn approval_of_another_bot_is_answered_like_a_missing_one() {
    let rig = ApprovalRig::start("risk-foreign").await;
    let (_, phone) = pair_mobile(rig.h.port(), "dev-foreign", None).await;
    let missing = "00000000-0000-4000-8000-000000000000";
    for class in ["destructive", "financial", "write_external"] {
        let aid = rig.ask(class).await;
        let before = rig.row(&aid);
        for bearer in [phone.as_str(), TEST_TOKEN] {
            for route in ["approve", "execute"] {
                let foreign = rig
                    .decide(bearer, &rig.other_bot, &aid, route, json!({}))
                    .await;
                let absent = rig
                    .decide(bearer, &rig.other_bot, missing, route, json!({}))
                    .await;
                assert_eq!(
                    foreign.0,
                    StatusCode::NOT_FOUND,
                    "{class} {route}: {foreign:?}"
                );
                assert_eq!(foreign.1["error"]["code"], "approval_not_found");
                assert_eq!(foreign, absent, "{class} {route}");
                assert_eq!(rig.row(&aid), before, "{class} {route}");
            }
        }
    }
    rig.h.stop().await;
}

#[tokio::test]
async fn low_risk_approval_cannot_run_a_destructive_action() {
    let rig = ApprovalRig::start("risk-downgrade").await;
    let (_, phone) = pair_mobile(rig.h.port(), "dev-downgrade", None).await;
    let asked = rig.ask("destructive").await;
    let sha = rig.row(&asked)["payloadSha256"]
        .as_str()
        .expect("payloadSha256")
        .to_string();
    for by_ticket in [false, true] {
        let created = rig
            .create_approval(&phone, "write_external", Some(&sha))
            .await;
        let aid = created["approvalId"].as_str().expect("approvalId");
        let (st, approved) = if by_ticket {
            let ticket = rig.issue_ticket(&phone, aid).await;
            let body = json!({ "kind": "ticket", "ticket": ticket });
            rig.post(&phone, "/api/bots/tickets/dispatch", &body).await
        } else {
            rig.decide(&phone, &rig.bot, aid, "approve", json!({}))
                .await
        };
        assert_eq!(st, StatusCode::OK, "{approved}");
        for bearer in [phone.as_str(), TEST_TOKEN] {
            let run = rig.press_shortcut(bearer, Some(aid)).await;
            assert_eq!(run["status"], "denied", "{run}");
            assert_eq!(run["reason"], "approval_action_class_mismatch", "{run}");
        }
        assert_eq!(rig.row(aid)["status"], "approved");
        assert_eq!(rig.presses(), 0);
    }
    assert_eq!(rig.row(&asked)["status"], "pending");
    rig.h.stop().await;
}

#[tokio::test]
async fn mobile_push_token_quiet_hours_validation_and_legacy_reregister() {
    let h = TestHarness::start("push-quiet-hours").await;
    let (sid, tok) = pair_mobile(h.port(), "dev-quiet-hours", None).await;
    let saved = || {
        DeskDb::open(
            &h.root().join("data/agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
        .list_mobile_push_tokens()
        .expect("list push tokens")
        .into_iter()
        .find(|row| row.device_id == sid.as_str())
        .expect("saved push token row")
    };

    let valid_quiet = af_desk_db::mobile_push::MobilePushQuietHours {
        enabled: true,
        start: "22:00".to_string(),
        end: "07:00".to_string(),
        timezone: "Asia/Seoul".to_string(),
    };
    let (st, reg_ok) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok),
        Some(&json!({
            "platform": "apns",
            "token": "apns-quiet-1",
            "quietHours": {
                "enabled": true,
                "start": "22:00",
                "end": "07:00",
                "timezone": "Asia/Seoul",
            },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reg_ok}");
    assert_eq!(reg_ok["ok"], true);
    assert_eq!(reg_ok["registered"], true);
    assert_eq!(reg_ok["platform"], "apns");
    let before = saved();
    assert_eq!(before.platform, "apns");
    assert_eq!(before.token, "apns-quiet-1");
    assert_eq!(before.quiet_hours, Some(valid_quiet.clone()));

    for (label, bad_quiet) in [
        (
            "invalid timezone",
            json!({
                "enabled": true,
                "start": "22:00",
                "end": "07:00",
                "timezone": "No/Such_Zone",
            }),
        ),
        (
            "empty timezone",
            json!({
                "enabled": true,
                "start": "22:00",
                "end": "07:00",
                "timezone": "   ",
            }),
        ),
        (
            "invalid start",
            json!({
                "enabled": true,
                "start": "24:00",
                "end": "07:00",
                "timezone": "Asia/Seoul",
            }),
        ),
        (
            "single digit time",
            json!({
                "enabled": true,
                "start": "7:5",
                "end": "07:00",
                "timezone": "Asia/Seoul",
            }),
        ),
        (
            "spaced time",
            json!({
                "enabled": true,
                "start": "07 : 05",
                "end": "07:00",
                "timezone": "Asia/Seoul",
            }),
        ),
        (
            "extra leading zero",
            json!({
                "enabled": true,
                "start": "007:005",
                "end": "07:00",
                "timezone": "Asia/Seoul",
            }),
        ),
        (
            "signed time",
            json!({
                "enabled": true,
                "start": "+09:+05",
                "end": "07:00",
                "timezone": "Asia/Seoul",
            }),
        ),
        (
            "invalid end",
            json!({
                "enabled": true,
                "start": "22:00",
                "end": "07:60",
                "timezone": "Asia/Seoul",
            }),
        ),
        (
            "malformed time",
            json!({
                "enabled": true,
                "start": "night",
                "end": "07:00",
                "timezone": "Asia/Seoul",
            }),
        ),
    ] {
        let (st, err) = send_http(
            h.port(),
            "POST",
            "/api/mobile/push-token",
            Some(&tok),
            Some(&json!({
                "platform": "fcm",
                "token": "fcm-should-not-save",
                "quietHours": bad_quiet,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{label}: {err}");
        assert_eq!(
            err["error"]["code"], "invalid_quiet_hours",
            "{label}: {err}"
        );
        assert_eq!(saved(), before, "{label}");
    }

    let (st, reg_legacy) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok),
        Some(&json!({
            "platform": "apns",
            "token": "apns-quiet-legacy",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reg_legacy}");
    assert_eq!(reg_legacy["registered"], true);
    let after_legacy = saved();
    assert_eq!(after_legacy.platform, "apns");
    assert_eq!(after_legacy.token, "apns-quiet-legacy");
    assert!(after_legacy.quiet_hours.is_none());

    let (st, reg_again) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok),
        Some(&json!({
            "platform": "fcm",
            "token": "fcm-quiet-2",
            "quietHours": {
                "enabled": true,
                "start": "22:00",
                "end": "07:00",
                "timezone": "Asia/Seoul",
            },
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reg_again}");
    assert_eq!(saved().quiet_hours, Some(valid_quiet));

    let (st, clear_null) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok),
        Some(&json!({
            "platform": "fcm",
            "token": "fcm-quiet-2",
            "quietHours": null,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{clear_null}");
    assert_eq!(clear_null["registered"], true);
    let after_null = saved();
    assert_eq!(after_null.platform, "fcm");
    assert_eq!(after_null.token, "fcm-quiet-2");
    assert!(after_null.quiet_hours.is_none());

    h.stop().await;
}

#[tokio::test]
async fn mobile_push_quiet_hours_delivery_and_clear() {
    let h = TestHarness::start("push-quiet-hours-delivery").await;
    let captured = capture_pushes(&h).await;
    let (_sid_apns_in, tok_apns_in) = pair_mobile(h.port(), "dev-quiet-apns-in", None).await;
    let (_sid_fcm_in, tok_fcm_in) = pair_mobile(h.port(), "dev-quiet-fcm-in", None).await;
    let (_sid_apns_out, tok_apns_out) = pair_mobile(h.port(), "dev-quiet-apns-out", None).await;
    let (_sid_apns_off, tok_apns_off) = pair_mobile(h.port(), "dev-quiet-apns-off", None).await;
    let (_sid_fcm_out, tok_fcm_out) = pair_mobile(h.port(), "dev-quiet-fcm-out", None).await;

    let now_utc = chrono::Utc::now();
    let in_start = (now_utc - chrono::Duration::hours(6))
        .format("%H:%M")
        .to_string();
    let in_end = (now_utc + chrono::Duration::hours(6))
        .format("%H:%M")
        .to_string();
    let out_start = (now_utc + chrono::Duration::hours(2))
        .format("%H:%M")
        .to_string();
    let out_end = (now_utc + chrono::Duration::hours(4))
        .format("%H:%M")
        .to_string();
    let quiet_in = json!({
        "enabled": true,
        "start": in_start,
        "end": in_end,
        "timezone": "UTC",
    });
    let quiet_out = json!({
        "enabled": true,
        "start": out_start,
        "end": out_end,
        "timezone": "UTC",
    });
    let quiet_off = json!({
        "enabled": false,
        "start": in_start,
        "end": in_end,
        "timezone": "UTC",
    });

    for (bearer, platform, token, quiet_hours) in [
        (tok_apns_in.as_str(), "apns", "apns-quiet-in", &quiet_in),
        (tok_fcm_in.as_str(), "fcm", "fcm-quiet-in", &quiet_in),
        (tok_apns_out.as_str(), "apns", "apns-quiet-out", &quiet_out),
        (tok_apns_off.as_str(), "apns", "apns-quiet-off", &quiet_off),
        (tok_fcm_out.as_str(), "fcm", "fcm-quiet-out", &quiet_out),
    ] {
        let (st, reg) = send_http(
            h.port(),
            "POST",
            "/api/mobile/push-token",
            Some(bearer),
            Some(&json!({
                "platform": platform,
                "token": token,
                "quietHours": quiet_hours,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{token}: {reg}");
        assert_eq!(reg["registered"], true, "{token}: {reg}");
    }

    let (st, created_bot) = send_http(
        h.port(),
        "POST",
        "/api/bots",
        Some(TEST_TOKEN),
        Some(&json!({
            "name": "Push Bot",
            "role": "ops",
            "provider": "claude",
            "permissionTier": "T1",
            "domains": ["inbox"],
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");
    let bot_id = created_bot["bot"]["botId"].as_str().expect("botId");

    let (st, eval_resp1) = send_http(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/tools/evaluate"),
        Some(TEST_TOKEN),
        Some(&json!({
            "tool": "computer_click",
            "turnKey": "tk-quiet-1",
            "slot": 0,
            "actionClass": "write_scoped",
            "reversible": false,
            "route": "host",
            "target": { "kind": "app", "value": "com.apple.Safari" },
            "args": { "bundleId": "com.apple.Safari", "x": 1, "y": 2 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{eval_resp1}");
    let approval_id1 = eval_resp1["approvalId"].as_str().expect("approvalId");
    let expected_card1 = format!("apr:{approval_id1}");

    let deadline1 = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if captured.lock().expect("cap").len() >= 5 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline1,
            "timed out waiting for round 1 quiet hours pushes: {:?}",
            captured.lock().expect("cap")
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let round1 = std::mem::take(&mut *captured.lock().expect("cap"));
    assert_eq!(round1.len(), 5, "{round1:?}");

    let apns_in = round1
        .iter()
        .find(|(p, _)| p == "/3/device/apns-quiet-in")
        .expect("apns-quiet-in");
    assert_eq!(apns_in.1["cardId"], expected_card1);
    assert_eq!(
        apns_in.1["aps"]["alert"]["body"],
        "Push Bot: 되돌릴 수 없게 지우기 승인 필요"
    );
    assert!(apns_in.1["aps"].get("sound").is_none(), "{apns_in:?}");

    let fcm_in = round1
        .iter()
        .find(|(p, body)| p == "/fcm/send" && body["message"]["token"] == "fcm-quiet-in")
        .expect("fcm-quiet-in");
    assert_eq!(fcm_in.1["message"]["data"]["cardId"], expected_card1);
    assert_eq!(
        fcm_in.1["message"]["notification"]["body"],
        "Push Bot: 되돌릴 수 없게 지우기 승인 필요"
    );
    assert_eq!(fcm_in.1["message"]["android"]["priority"], "HIGH");
    assert_eq!(
        fcm_in.1["message"]["android"]["notification"]["channel_id"],
        "agentflow_approvals_silent"
    );

    for apns_loud_path in ["/3/device/apns-quiet-out", "/3/device/apns-quiet-off"] {
        let hit = round1
            .iter()
            .find(|(p, _)| p == apns_loud_path)
            .expect(apns_loud_path);
        assert_eq!(hit.1["cardId"], expected_card1);
        assert_eq!(
            hit.1["aps"]["alert"]["body"],
            "Push Bot: 되돌릴 수 없게 지우기 승인 필요"
        );
        assert_eq!(
            hit.1["aps"]["sound"], "default",
            "{apns_loud_path}: {hit:?}"
        );
    }

    let fcm_out = round1
        .iter()
        .find(|(p, body)| p == "/fcm/send" && body["message"]["token"] == "fcm-quiet-out")
        .expect("fcm-quiet-out");
    assert_eq!(fcm_out.1["message"]["data"]["cardId"], expected_card1);
    assert_eq!(
        fcm_out.1["message"]["notification"]["body"],
        "Push Bot: 되돌릴 수 없게 지우기 승인 필요"
    );
    assert_eq!(fcm_out.1["message"]["android"]["priority"], "HIGH");
    assert!(
        fcm_out.1["message"]["android"]
            .get("notification")
            .is_none(),
        "{fcm_out:?}"
    );

    let (st, clear_apns) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok_apns_in),
        Some(&json!({
            "platform": "apns",
            "token": "apns-quiet-in",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{clear_apns}");
    assert_eq!(clear_apns["registered"], true);

    let (st, clear_fcm) = send_http(
        h.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&tok_fcm_in),
        Some(&json!({
            "platform": "fcm",
            "token": "fcm-quiet-in",
            "quietHours": null,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{clear_fcm}");
    assert_eq!(clear_fcm["registered"], true);

    let (st, eval_resp2) = send_http(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/tools/evaluate"),
        Some(TEST_TOKEN),
        Some(&json!({
            "tool": "computer_click",
            "turnKey": "tk-quiet-2",
            "slot": 0,
            "actionClass": "write_scoped",
            "reversible": false,
            "route": "host",
            "target": { "kind": "app", "value": "com.apple.Safari" },
            "args": { "bundleId": "com.apple.Safari", "x": 3, "y": 4 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{eval_resp2}");
    let approval_id2 = eval_resp2["approvalId"].as_str().expect("approvalId2");
    let expected_card2 = format!("apr:{approval_id2}");

    let deadline2 = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if captured.lock().expect("cap").len() >= 5 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline2,
            "timed out waiting for round 2 quiet hours pushes: {:?}",
            captured.lock().expect("cap")
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let round2 = std::mem::take(&mut *captured.lock().expect("cap"));
    assert_eq!(round2.len(), 5, "{round2:?}");

    let apns_cleared = round2
        .iter()
        .find(|(p, _)| p == "/3/device/apns-quiet-in")
        .expect("apns-quiet-in after clear");
    assert_eq!(apns_cleared.1["cardId"], expected_card2);
    assert_eq!(
        apns_cleared.1["aps"]["sound"], "default",
        "{apns_cleared:?}"
    );

    let fcm_cleared = round2
        .iter()
        .find(|(p, body)| p == "/fcm/send" && body["message"]["token"] == "fcm-quiet-in")
        .expect("fcm-quiet-in after clear");
    assert_eq!(fcm_cleared.1["message"]["data"]["cardId"], expected_card2);
    assert_eq!(fcm_cleared.1["message"]["android"]["priority"], "HIGH");
    assert!(
        fcm_cleared.1["message"]["android"]
            .get("notification")
            .is_none(),
        "{fcm_cleared:?}"
    );

    h.stop().await;
}

#[tokio::test]
async fn limit_reset_notification_push_respects_project_scope_quiet_hours_and_restart_dedup() {
    let h = TestHarness::start("limit-reset-push").await;
    let (config, captured) = start_fake_push(h.root(), Arc::default()).await;
    h.srv.set_mobile_push_config_override(Some(config.clone()));
    let db = h.srv.state().db.clone().expect("db");
    let proj_a_dir = h.root().join("proj-a");
    let proj_b_dir = h.root().join("proj-b");
    std::fs::create_dir_all(&proj_a_dir).expect("proj a dir");
    std::fs::create_dir_all(&proj_b_dir).expect("proj b dir");
    let proj_a = db
        .create_project(&json!({ "name": "Alpha", "path": proj_a_dir.display().to_string() }))
        .expect("proj a")
        .0
        .id;
    let proj_b = db
        .create_project(&json!({ "name": "Beta", "path": proj_b_dir.display().to_string() }))
        .expect("proj b")
        .0
        .id;

    let pair_scoped = |port: u16, device: &'static str, project_id: String| async move {
        let (st, issued) = send_http(
            port,
            "POST",
            "/api/network/mobile-pair",
            Some(TEST_TOKEN),
            Some(&json!({
                "allowLoopback": true,
                "scope": "mobile:standard",
                "projectIds": [project_id]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "mobile-pair: {issued}");
        let (st, exchanged) = send_http(
            port,
            "POST",
            "/api/auth/pair/exchange",
            None,
            Some(&json!({
                "code": issued["code"],
                "env": issued["environmentId"],
                "deviceId": device,
                "deviceName": device,
                "platform": "ios"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pair exchange: {exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
    };

    let tok_a = pair_scoped(h.port(), "phone-alpha", proj_a.clone()).await;
    let tok_b = pair_scoped(h.port(), "phone-beta", proj_b.clone()).await;
    let tok_q = pair_scoped(h.port(), "phone-quiet", proj_a.clone()).await;

    let now_utc = chrono::Utc::now();
    let quiet_in = json!({
        "enabled": true,
        "start": (now_utc - chrono::Duration::hours(6)).format("%H:%M").to_string(),
        "end": (now_utc + chrono::Duration::hours(6)).format("%H:%M").to_string(),
        "timezone": "UTC",
    });

    for (bearer, token, quiet_hours) in [
        (tok_a.as_str(), "tok-limit-alpha", None),
        (tok_b.as_str(), "tok-limit-beta", None),
        (tok_q.as_str(), "tok-limit-quiet", Some(&quiet_in)),
    ] {
        let mut payload = json!({ "platform": "apns", "token": token });
        if let Some(qh) = quiet_hours {
            payload["quietHours"] = qh.clone();
        }
        let (st, reg) = send_http(
            h.port(),
            "POST",
            "/api/mobile/push-token",
            Some(bearer),
            Some(&payload),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{token}: {reg}");
    }

    drop(db);
    let first_id = assert_project_limit_reset(&h, &captured, &proj_a, &tok_q, None).await;
    let next = h.restart().await;
    next.srv.set_mobile_push_config_override(Some(config));
    next.srv.notify_limit_resume_loop();
    let inbox_reader = pair_scoped(next.port(), "phone-reader", proj_a.clone()).await;
    let next_id =
        assert_project_limit_reset(&next, &captured, &proj_a, &inbox_reader, Some(&first_id)).await;
    assert_ne!(next_id, first_id);
    next.stop().await;
}

async fn assert_project_limit_reset(
    h: &TestHarness,
    captured: &Pushes,
    proj_a: &str,
    inbox_token: &str,
    previous: Option<&str>,
) -> String {
    let db = h.srv.state().db.clone().expect("db");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": proj_a,
                "role": "worker",
                "provider": "claude",
                "title": "Alpha Chat"
            }),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("session");
    let secret_body = "PRIVATE_CHAT_BODY_MUST_NOT_LEAK_4739";
    let turn = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": secret_body }),
            af_desk_db::write_sessions::TurnOrigin::Owner,
        )
        .expect("turn");
    let thread_id = turn["threadId"].as_str().expect("threadId");
    let turn_id = turn["turnId"].as_str().expect("turnId");
    let accounts = db.list_provider_accounts().expect("accounts");
    let login_in_use = db
        .session_login_in_use(&session.id, &session.provider)
        .expect("login");
    let account =
        af_desk_server::session_runner::next_turn_account(&session, &accounts, login_in_use)
            .unwrap_or_default();
    let due_at = chrono::Utc::now() - chrono::TimeDelta::minutes(1);
    db.fail_session_turn_with_limit_plan(
        af_desk_db::write_sessions::FailSessionTurnWithLimitPlanParams {
            session_id: &session.id,
            thread_id,
            turn_id,
            error_code: af_desk_db::limit_resume::USAGE_LIMIT_CODE,
            error_message: "usage limit reached",
            file_evidence: None,
            limit: af_desk_db::limit_resume::LimitFailurePlan {
                resets_at: Some(due_at.to_rfc3339()),
                action: af_desk_db::limit_resume::LimitFailureAction::Notify(
                    af_desk_db::limit_resume::LimitNotificationRequest {
                        notify_at: Ok(due_at),
                        target: af_desk_db::limit_resume::LimitResumeTarget::new(&session, account),
                        provenance: "owner".to_string(),
                        turn_wake: None,
                    },
                ),
            },
        },
    )
    .expect("fail turn");
    h.srv.notify_limit_resume_loop();

    let is_limit_reset = |payload: &Value| {
        payload["deliveryId"]
            .as_str()
            .is_some_and(|id| id.contains("limit-reset:"))
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if captured
            .lock()
            .expect("cap")
            .iter()
            .filter(|(_, payload)| is_limit_reset(payload))
            .count()
            >= 2
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for limit-reset pushes: {:?}",
            captured.lock().expect("cap")
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let pushes = std::mem::take(&mut *captured.lock().expect("cap"));
    assert!(
        !pushes
            .iter()
            .any(|(path, _)| path == "/3/device/tok-limit-beta"),
        "out-of-scope phone must not receive push: {pushes:?}"
    );
    assert!(
        !pushes
            .iter()
            .any(|(_, payload)| payload.to_string().contains(secret_body)),
        "push must not leak chat body: {pushes:?}"
    );
    let limit_pushes: Vec<&(String, Value)> = pushes
        .iter()
        .filter(|(_, payload)| is_limit_reset(payload))
        .collect();
    assert_eq!(limit_pushes.len(), 2, "{pushes:?}");
    let expected_id = format!("limit-reset:{}:{turn_id}", session.id);
    for (_, push) in &limit_pushes {
        assert_eq!(
            push["deliveryId"]
                .as_str()
                .and_then(|id| id.split_once(':'))
                .map(|(_, id)| id),
            Some(expected_id.as_str()),
            "replayed an old notification: {push}"
        );
    }
    let alpha_push = limit_pushes
        .iter()
        .find(|(path, _)| path == "/3/device/tok-limit-alpha")
        .expect("in-scope alpha push");
    assert_eq!(alpha_push.1["aps"]["sound"], "default", "{alpha_push:?}");
    let quiet_push = limit_pushes
        .iter()
        .find(|(path, _)| path == "/3/device/tok-limit-quiet")
        .expect("quiet-hours push");
    assert!(
        quiet_push.1["aps"].get("sound").is_none(),
        "quiet-hours push must be silent: {quiet_push:?}"
    );

    let (st_inbox, inbox) = send_http(h.port(), "GET", "/api/inbox", Some(inbox_token), None).await;
    assert_eq!(st_inbox, StatusCode::OK, "{inbox}");
    let items = inbox.as_array().expect("inbox items");
    for id in previous
        .into_iter()
        .chain(std::iter::once(expected_id.as_str()))
    {
        let matching: Vec<_> = items.iter().filter(|it| it["id"] == id).collect();
        assert_eq!(
            matching.len(),
            1,
            "expected one reset item for {id}: {inbox}"
        );
        assert!(matching[0]["body"].is_null());
    }
    expected_id
}

#[tokio::test]
async fn mobile_push_turn_completed_category_persistence_migration_and_delivery() {
    let h = TestHarness::start("push-turn-completed").await;
    let captured = capture_pushes(&h).await;

    let (st, snap) = send_http(h.port(), "GET", "/api/snapshot", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["notifications.turn_completed_category"],
        json!({ "state": "available" }),
        "{snap}"
    );
    assert_eq!(
        snap["settings"]["notifications"]["categories"]["turn_completed"],
        json!(false),
        "{snap}"
    );

    let (st, initial_settings) =
        send_http(h.port(), "GET", "/api/settings", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK, "{initial_settings}");
    assert_eq!(
        initial_settings["notifications"]["categories"]["turn_completed"],
        json!(false),
        "{initial_settings}"
    );

    let repo_allowed = h.root().join("repo-allowed");
    let repo_other = h.root().join("repo-other");
    fs::create_dir_all(repo_allowed.join(".git")).expect("mkdir allowed repo");
    fs::create_dir_all(repo_other.join(".git")).expect("mkdir other repo");

    let (st, proj_allowed_resp) = send_http(
        h.port(),
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        Some(&json!({ "name": "Allowed", "path": repo_allowed.to_string_lossy() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_allowed_resp}");
    let proj_allowed = proj_allowed_resp["project"]["id"]
        .as_str()
        .expect("allowed project id")
        .to_string();

    let (st, proj_other_resp) = send_http(
        h.port(),
        "POST",
        "/api/projects",
        Some(TEST_TOKEN),
        Some(&json!({ "name": "Other", "path": repo_other.to_string_lossy() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj_other_resp}");
    let proj_other = proj_other_resp["project"]["id"]
        .as_str()
        .expect("other project id")
        .to_string();

    let now_utc = chrono::Utc::now();
    let quiet_active = json!({
        "enabled": true,
        "start": (now_utc - chrono::Duration::hours(2)).format("%H:%M").to_string(),
        "end": (now_utc + chrono::Duration::hours(2)).format("%H:%M").to_string(),
        "timezone": "UTC",
    });

    for (device, projects, token, quiet_hours) in [
        (
            "dev-allowed-loud",
            vec![proj_allowed.clone()],
            "apns-allowed-loud",
            None,
        ),
        (
            "dev-allowed-quiet",
            vec![proj_allowed.clone()],
            "apns-allowed-quiet",
            Some(quiet_active),
        ),
        (
            "dev-other-scope",
            vec![proj_other.clone()],
            "apns-other-scope",
            None,
        ),
    ] {
        let (st, issued) = send_http(
            h.port(),
            "POST",
            "/api/network/mobile-pair",
            Some(TEST_TOKEN),
            Some(&json!({
                "allowLoopback": true,
                "scope": "mobile:standard",
                "projectIds": projects
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{issued}");
        let (st, exchanged) = send_http(
            h.port(),
            "POST",
            "/api/auth/pair/exchange",
            None,
            Some(&json!({
                "code": issued["code"],
                "env": issued["environmentId"],
                "deviceId": device,
                "deviceName": device,
                "platform": "ios"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{exchanged}");
        let mut reg_body = json!({ "platform": "apns", "token": token });
        if let Some(qh) = quiet_hours {
            reg_body["quietHours"] = qh;
        }
        let (st, reg) = send_http(
            h.port(),
            "POST",
            "/api/mobile/push-token",
            exchanged["sessionToken"].as_str(),
            Some(&reg_body),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{reg}");
    }

    let db = DeskDb::open(
        &h.root().join("data/agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let provider_id = KNOWN_PROVIDER_IDS[0];
    let (general_session, _) = db
        .create_session(
            &json!({
                "provider": provider_id,
                "cwd": repo_allowed.to_string_lossy(),
                "projectId": proj_allowed,
                "startedBy": { "kind": "user" }
            }),
            af_desk_db::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("general session");
    let (automation_session, _) = db
        .create_session(
            &json!({
                "provider": provider_id,
                "cwd": repo_allowed.to_string_lossy(),
                "projectId": proj_allowed,
                "startedBy": { "kind": "automation" }
            }),
            af_desk_db::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("automation session");

    let flush_events = |port: u16| async move {
        let (st, body) = send_http(
            port,
            "PATCH",
            "/api/settings",
            Some(TEST_TOKEN),
            Some(&json!({ "notifications": { "sound": true } })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
    };

    let wait_pushes = |pushes: &Pushes, want: usize| {
        let pushes = Arc::clone(pushes);
        async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while pushes.lock().expect("cap").len() < want {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out waiting for {want} pushes: {:?}",
                    pushes.lock().expect("cap")
                );
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
            std::mem::take(&mut *pushes.lock().expect("cap"))
        }
    };

    db.append_event(
        Some(&general_session.id),
        "agent.turn.completed",
        &json!({ "turnId": "turn-fresh-off" }),
    )
    .expect("append general done");
    db.append_event(
        Some(&general_session.id),
        "session.tool_approval.requested",
        &json!({ "approvalId": "apr-fresh-1" }),
    )
    .expect("append approval");
    db.append_event(
        None,
        "inbox.created",
        &json!({
            "item": {
                "id": "q-fresh-1",
                "kind": "question",
                "notify": "needs_you",
                "projectId": proj_allowed,
                "sessionId": general_session.id
            }
        }),
    )
    .expect("append question");
    db.append_event(
        Some(&general_session.id),
        "agent.turn.failed",
        &json!({ "turnId": "turn-fail-fresh-1" }),
    )
    .expect("append failure");
    db.append_event(
        Some(&automation_session.id),
        "agent.turn.completed",
        &json!({ "turnId": "turn-auto-fresh-1" }),
    )
    .expect("append automation done");
    flush_events(h.port()).await;

    let round_fresh = wait_pushes(&captured, 8).await;
    assert_eq!(round_fresh.len(), 8, "{round_fresh:?}");
    assert!(
        round_fresh
            .iter()
            .all(|(p, _)| p != "/3/device/apns-other-scope"),
        "out-of-scope phone must not receive allowed project pushes: {round_fresh:?}"
    );
    let loud_fresh_bodies: Vec<&str> = round_fresh
        .iter()
        .filter(|(p, _)| p == "/3/device/apns-allowed-loud")
        .map(|(_, body)| body["aps"]["alert"]["body"].as_str().expect("body"))
        .collect();
    assert_eq!(
        loud_fresh_bodies
            .iter()
            .filter(|b| **b == "Allowed: 승인을 기다려요")
            .count(),
        1,
        "{loud_fresh_bodies:?}"
    );
    assert_eq!(
        loud_fresh_bodies
            .iter()
            .filter(|b| **b == "Allowed: 답을 기다리는 질문이 있어요")
            .count(),
        1,
        "{loud_fresh_bodies:?}"
    );
    assert_eq!(
        loud_fresh_bodies
            .iter()
            .filter(|b| **b == "Allowed: 대화가 실패했어요")
            .count(),
        1,
        "{loud_fresh_bodies:?}"
    );
    assert_eq!(
        loud_fresh_bodies
            .iter()
            .filter(|b| **b == "Allowed: 대화가 끝났어요")
            .count(),
        1,
        "only automation completion should deliver when fresh turn_completed is off: {loud_fresh_bodies:?}"
    );

    let (st, enabled_resp) = send_http(
        h.port(),
        "PATCH",
        "/api/settings",
        Some(TEST_TOKEN),
        Some(&json!({
            "notifications": {
                "categories": {
                    "turn_completed": true,
                    "needs_you": false
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{enabled_resp}");
    assert_eq!(
        enabled_resp["notifications"]["categories"]["turn_completed"],
        json!(true)
    );
    assert_eq!(
        enabled_resp["notifications"]["categories"]["needs_you"],
        json!(false)
    );

    db.append_event(
        Some(&general_session.id),
        "agent.turn.completed",
        &json!({ "turnId": "turn-general-on" }),
    )
    .expect("append general done on");
    db.append_event(
        None,
        "inbox.created",
        &json!({
            "item": {
                "id": "msg-suppressed-1",
                "kind": "message",
                "notify": "needs_you",
                "projectId": proj_allowed
            }
        }),
    )
    .expect("append suppressed needs_you msg");
    flush_events(h.port()).await;

    let round_on = wait_pushes(&captured, 2).await;
    assert_eq!(round_on.len(), 2, "{round_on:?}");
    let loud_on = round_on
        .iter()
        .find(|(p, _)| p == "/3/device/apns-allowed-loud")
        .expect("loud phone");
    let quiet_on = round_on
        .iter()
        .find(|(p, _)| p == "/3/device/apns-allowed-quiet")
        .expect("quiet phone");
    assert_eq!(
        loud_on.1["aps"]["alert"]["body"],
        "Allowed: 대화가 끝났어요"
    );
    assert_eq!(loud_on.1["aps"]["sound"], "default");
    assert_eq!(
        quiet_on.1["aps"]["alert"]["body"],
        "Allowed: 대화가 끝났어요"
    );
    assert!(quiet_on.1["aps"].get("sound").is_none());

    let (st, disabled_resp) = send_http(
        h.port(),
        "PATCH",
        "/api/settings",
        Some(TEST_TOKEN),
        Some(&json!({ "notifications": { "categories": { "turn_completed": false } } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{disabled_resp}");
    assert_eq!(
        disabled_resp["notifications"]["categories"]["turn_completed"],
        json!(false)
    );

    let (st, legacy_patch_resp) = send_http(
        h.port(),
        "PATCH",
        "/api/settings",
        Some(TEST_TOKEN),
        Some(&json!({
            "notifications": {
                "categories": {
                    "needs_you": true,
                    "failure": true,
                    "factory": false,
                    "automation": true
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_patch_resp}");
    assert_eq!(
        legacy_patch_resp["notifications"]["categories"]["turn_completed"],
        json!(false),
        "legacy 4-key client write must preserve explicit turn_completed=false"
    );

    drop(db);
    let restarted = h.restart().await;
    let captured_after = capture_pushes(&restarted).await;
    let (st, after_restart_settings) = send_http(
        restarted.port(),
        "GET",
        "/api/settings",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{after_restart_settings}");
    assert_eq!(
        after_restart_settings["notifications"]["categories"]["turn_completed"],
        json!(false)
    );
    let db_after = DeskDb::open(
        &restarted.root().join("data/agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("reopen db");
    db_after
        .append_event(
            Some(&general_session.id),
            "agent.turn.completed",
            &json!({ "turnId": "turn-after-restart-off" }),
        )
        .expect("append general done after restart");
    db_after
        .append_event(
            None,
            "inbox.created",
            &json!({
                "item": {
                    "id": "msg-after-restart-on",
                    "kind": "message",
                    "notify": "needs_you",
                    "projectId": proj_allowed
                }
            }),
        )
        .expect("append needs_you after restart");
    flush_events(restarted.port()).await;
    let round_restart = wait_pushes(&captured_after, 2).await;
    assert_eq!(round_restart.len(), 2, "{round_restart:?}");
    assert!(
        round_restart
            .iter()
            .all(|(_, body)| body["aps"]["alert"]["body"] == "Allowed: 확인할 일이 있어요"),
        "{round_restart:?}"
    );
    drop(db_after);
    restarted.stop().await;

    let legacy_root = std::env::temp_dir().join(format!(
        "af-mobile-parity-e2e-legacy-turn-completed-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let legacy_data = legacy_root.join("data");
    fs::create_dir_all(&legacy_data).expect("mkdir legacy data");
    fs::write(
        legacy_data.join("settings.json"),
        json!({
            "version": 1,
            "notifications": {
                "categories": {
                    "needs_you": true
                }
            }
        })
        .to_string(),
    )
    .expect("seed legacy settings.json");
    let legacy = TestHarness::open(legacy_root).await;
    let legacy_pushes = capture_pushes(&legacy).await;
    let (st, legacy_settings) = send_http(
        legacy.port(),
        "GET",
        "/api/settings",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_settings}");
    assert_eq!(
        legacy_settings["notifications"]["categories"]["turn_completed"],
        json!(true),
        "existing install with needs_you=true must preserve turn_completed=true"
    );
    let (_sid, phone_tok) = pair_mobile(legacy.port(), "dev-legacy", None).await;
    let (st, reg) = send_http(
        legacy.port(),
        "POST",
        "/api/mobile/push-token",
        Some(&phone_tok),
        Some(&json!({ "platform": "apns", "token": "apns-legacy" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reg}");
    let legacy_db = DeskDb::open(
        &legacy.root().join("data/agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open legacy db");
    let (legacy_session, _) = legacy_db
        .create_session(
            &json!({
                "provider": provider_id,
                "cwd": "/tmp",
                "startedBy": { "kind": "user" }
            }),
            af_desk_db::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("legacy session");
    legacy_db
        .append_event(
            Some(&legacy_session.id),
            "agent.turn.completed",
            &json!({ "turnId": "turn-legacy-preserved" }),
        )
        .expect("append legacy done");
    flush_events(legacy.port()).await;
    let legacy_received = wait_pushes(&legacy_pushes, 1).await;
    assert_eq!(legacy_received.len(), 1, "{legacy_received:?}");
    assert_eq!(
        legacy_received[0].1["aps"]["alert"]["body"],
        "대화가 끝났어요"
    );
    drop(legacy_db);
    legacy.stop().await;
}
