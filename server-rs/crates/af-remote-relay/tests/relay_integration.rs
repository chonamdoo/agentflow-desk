use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use af_remote_relay::admission::{compute_hmac_sha256, unix_now_secs};
use af_remote_relay::{
    ClientAttachedPayload, ClientAuthOk, ClientDetachedPayload, ClientHello, ClientTicket,
    ConfigError, DEFAULT_MAX_FRAME_BYTES, EnvelopeKind, HostAuthOk, HostHello, MetricsSnapshot,
    RELAY_ENVELOPE_HEADER_LEN, RELAY_SUBPROTOCOL, RelayChallenge, RelayConfig, RelayEnvelope,
    RelayErrorFrame, RelayServer, SecretBytes, client_ticket_message, host_proof_message,
};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type WsClient = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn make_ed25519_keypair() -> (Ed25519KeyPair, [u8; 32]) {
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let mut pubkey = [0u8; 32];
    pubkey.copy_from_slice(kp.public_key().as_ref());
    (kp, pubkey)
}

const TEST_CLIENT_TICKET_SECRET: [u8; 32] = [0x77u8; 32];
static NEXT_TEST_JTI: AtomicU64 = AtomicU64::new(1);

fn dev_ed25519_config(allowlist: HashMap<String, [u8; 32]>) -> RelayConfig {
    let mut config = RelayConfig::with_ed25519_allowlist("127.0.0.1:0".parse().unwrap(), allowlist);
    config.client_ticket_secret = Some(SecretBytes::new(TEST_CLIENT_TICKET_SECRET.to_vec()));
    config
}

fn test_client_ticket(host_id: &str, session_slot: &str) -> Option<ClientTicket> {
    let seq = NEXT_TEST_JTI.fetch_add(1, Ordering::Relaxed);
    let jti = format!("test-jti-{seq}");
    let expires_at_unix_secs = unix_now_secs() + 60;
    let msg = client_ticket_message(host_id, session_slot, &jti, expires_at_unix_secs);
    let mac = hex::encode(compute_hmac_sha256(&TEST_CLIENT_TICKET_SECRET, &msg));
    Some(ClientTicket {
        host_id: host_id.to_string(),
        session_slot: session_slot.to_string(),
        jti,
        expires_at_unix_secs,
        mac,
    })
}

async fn connect_ws(addr: SocketAddr, path: &str) -> WsClient {
    let url = format!("ws://{addr}{path}");
    let mut req = url.into_client_request().unwrap();
    req.headers_mut()
        .insert("sec-websocket-protocol", RELAY_SUBPROTOCOL.parse().unwrap());
    let (ws, resp) = tokio_tungstenite::connect_async(req).await.unwrap();
    assert_eq!(
        resp.headers()
            .get("sec-websocket-protocol")
            .and_then(|v| v.to_str().ok()),
        Some(RELAY_SUBPROTOCOL)
    );
    ws
}

async fn recv_text(ws: &mut WsClient) -> String {
    match tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("timed out waiting for text frame")
        .expect("stream ended unexpectedly")
        .expect("ws read error")
    {
        Message::Text(text) => text.to_string(),
        other => panic!("expected text frame, got {other:?}"),
    }
}

async fn recv_binary(ws: &mut WsClient) -> Bytes {
    loop {
        match tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .expect("timed out waiting for binary frame")
            .expect("stream ended unexpectedly")
            .expect("ws read error")
        {
            Message::Binary(data) => return data,
            Message::Ping(p) => {
                ws.send(Message::Pong(p)).await.unwrap();
            }
            other => panic!("expected binary frame, got {other:?}"),
        }
    }
}

async fn recv_envelope(ws: &mut WsClient, max_payload: usize) -> RelayEnvelope {
    let data = recv_binary(ws).await;
    RelayEnvelope::decode(&data, max_payload).unwrap()
}

async fn auth_host_ed25519(
    ws: &mut WsClient,
    host_id: &str,
    kp: &Ed25519KeyPair,
    replace_existing: bool,
) -> Result<HostAuthOk, RelayErrorFrame> {
    let challenge: RelayChallenge = serde_json::from_str(&recv_text(ws).await).unwrap();
    let now = unix_now_secs();
    let expires = now + 30;
    let msg = host_proof_message(host_id, &challenge.nonce, now, expires, replace_existing);
    let hello = HostHello {
        host_id: host_id.to_string(),
        timestamp_unix_secs: now,
        expires_at_unix_secs: expires,
        signature: hex::encode(kp.sign(&msg).as_ref()),
        replace_existing,
    };
    ws.send(Message::Text(serde_json::to_string(&hello).unwrap().into()))
        .await
        .unwrap();
    let reply = recv_text(ws).await;
    if let Ok(ok) = serde_json::from_str::<HostAuthOk>(&reply) {
        Ok(ok)
    } else {
        Err(serde_json::from_str::<RelayErrorFrame>(&reply).unwrap())
    }
}

async fn auth_host_hmac(
    ws: &mut WsClient,
    host_id: &str,
    secret: &[u8],
    replace_existing: bool,
) -> Result<HostAuthOk, RelayErrorFrame> {
    let challenge: RelayChallenge = serde_json::from_str(&recv_text(ws).await).unwrap();
    let now = unix_now_secs();
    let expires = now + 30;
    let msg = host_proof_message(host_id, &challenge.nonce, now, expires, replace_existing);
    let hello = HostHello {
        host_id: host_id.to_string(),
        timestamp_unix_secs: now,
        expires_at_unix_secs: expires,
        signature: hex::encode(compute_hmac_sha256(secret, &msg)),
        replace_existing,
    };
    ws.send(Message::Text(serde_json::to_string(&hello).unwrap().into()))
        .await
        .unwrap();
    let reply = recv_text(ws).await;
    if let Ok(ok) = serde_json::from_str::<HostAuthOk>(&reply) {
        Ok(ok)
    } else {
        Err(serde_json::from_str::<RelayErrorFrame>(&reply).unwrap())
    }
}

async fn auth_client(
    ws: &mut WsClient,
    host_id: &str,
    session_slot: &str,
    client_conn_id: &str,
    ticket: Option<ClientTicket>,
) -> Result<ClientAuthOk, RelayErrorFrame> {
    let _challenge: RelayChallenge = serde_json::from_str(&recv_text(ws).await).unwrap();
    let hello = ClientHello {
        host_id: host_id.to_string(),
        session_slot: session_slot.to_string(),
        client_conn_id: client_conn_id.to_string(),
        ticket,
    };
    ws.send(Message::Text(serde_json::to_string(&hello).unwrap().into()))
        .await
        .unwrap();
    let reply = recv_text(ws).await;
    if let Ok(ok) = serde_json::from_str::<ClientAuthOk>(&reply) {
        Ok(ok)
    } else {
        Err(serde_json::from_str::<RelayErrorFrame>(&reply).unwrap())
    }
}

async fn http_get(addr: SocketAddr, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).to_string();
    let status_line = text.lines().next().unwrap_or("");
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("0")
        .parse()
        .unwrap_or(0);
    let body = text.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
    (code, body)
}

async fn wait_for_zero_active(server: &RelayServer) {
    let metrics = server.metrics();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        let snap = metrics.snapshot();
        if snap.active_hosts == 0 && snap.active_clients == 0 && snap.pending_auth == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    panic!(
        "connections did not tear down cleanly: {:?}",
        metrics.snapshot()
    );
}

#[tokio::test]
async fn default_config_requires_client_ticket_secret() {
    let (_kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-a".to_string(), pubkey);
    let config = RelayConfig::with_ed25519_allowlist("127.0.0.1:0".parse().unwrap(), allowlist);
    assert!(matches!(
        config.validate(),
        Err(ConfigError::MissingClientTicketSecret)
    ));
}

#[tokio::test]
async fn ws_upgrade_rejects_missing_or_wrong_subprotocol() {
    let (_kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-a".to_string(), pubkey);
    let server = RelayServer::start(dev_ed25519_config(allowlist))
        .await
        .unwrap();
    let addr = server.local_addr();

    let url = format!("ws://{addr}/v1/relay/client");
    let no_proto = url.clone().into_client_request().unwrap();
    let err = tokio_tungstenite::connect_async(no_proto)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("400"));

    let mut wrong_proto = url.into_client_request().unwrap();
    wrong_proto
        .headers_mut()
        .insert("sec-websocket-protocol", "other-proto-v9".parse().unwrap());
    let err2 = tokio_tungstenite::connect_async(wrong_proto)
        .await
        .unwrap_err();
    assert!(err2.to_string().contains("400"));

    server.shutdown().await;
}

#[tokio::test]
async fn ed25519_bidirectional_forwarding_and_zero_knowledge_healthz() {
    let (kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("secret-host-name".to_string(), pubkey);
    let max_payload = DEFAULT_MAX_FRAME_BYTES - RELAY_ENVELOPE_HEADER_LEN;
    let server = RelayServer::start(dev_ed25519_config(allowlist))
        .await
        .unwrap();
    let addr = server.local_addr();

    let mut host = connect_ws(addr, "/v1/relay/host").await;
    let host_ok = auth_host_ed25519(&mut host, "secret-host-name", &kp, false)
        .await
        .unwrap();
    assert_eq!(host_ok.max_frame_bytes, DEFAULT_MAX_FRAME_BYTES);

    let mut client = connect_ws(addr, "/v1/relay/client").await;
    let client_ok = auth_client(
        &mut client,
        "secret-host-name",
        "private-slot-1",
        "conn-1",
        test_client_ticket("secret-host-name", "private-slot-1"),
    )
    .await
    .unwrap();
    assert!(!client_ok.handover);
    assert!(!client_ok.pending_handover);

    let attached_env = recv_envelope(&mut host, max_payload).await;
    assert_eq!(attached_env.kind, EnvelopeKind::ClientAttached);
    let attached: ClientAttachedPayload = serde_json::from_slice(&attached_env.payload).unwrap();
    assert_eq!(attached.session_slot, "private-slot-1");
    assert_eq!(attached.client_conn_id, "conn-1");
    assert!(!attached.handover);
    assert!(!attached.requires_activation);
    let route_id = attached_env.route_id;

    let opaque_c2h = Bytes::from_static(&[0x00, 0xff, 0xfe, 0x13, 0x37, 0x80, 0x99]);
    client
        .send(Message::Binary(opaque_c2h.clone()))
        .await
        .unwrap();
    let fwd_to_host = recv_envelope(&mut host, max_payload).await;
    assert_eq!(fwd_to_host.kind, EnvelopeKind::Data);
    assert_eq!(fwd_to_host.route_id, route_id);
    assert_eq!(fwd_to_host.payload, opaque_c2h);

    let max_boundary = Bytes::from(vec![0xaau8; max_payload]);
    let host_reply = RelayEnvelope::data(route_id, max_boundary.clone())
        .encode(max_payload)
        .unwrap();
    assert_eq!(host_reply.len(), DEFAULT_MAX_FRAME_BYTES);
    host.send(Message::Binary(host_reply)).await.unwrap();
    let fwd_to_client = recv_binary(&mut client).await;
    assert_eq!(fwd_to_client, max_boundary);

    let (status, body) = http_get(addr, "/healthz").await;
    assert_eq!(status, 200);
    assert!(!body.contains("secret-host-name"));
    assert!(!body.contains("private-slot-1"));
    assert!(!body.contains("conn-1"));
    assert!(!body.contains("127.0.0.1"));
    let snap: MetricsSnapshot = serde_json::from_str(&body).unwrap();
    assert_eq!(snap.active_hosts, 1);
    assert_eq!(snap.active_clients, 1);
    assert_eq!(snap.forwarded_frames, 2);
    assert_eq!(
        snap.forwarded_bytes,
        (opaque_c2h.len() + max_boundary.len()) as u64
    );

    let (ready_status, _) = http_get(addr, "/readyz").await;
    assert_eq!(ready_status, 200);
    let (index_status, index_body) = http_get(addr, "/index.html").await;
    assert_eq!(index_status, 404);
    assert!(!index_body.to_lowercase().contains("<html"));

    client.close(None).await.unwrap();
    let detached_env = recv_envelope(&mut host, max_payload).await;
    assert_eq!(detached_env.kind, EnvelopeKind::ClientDetached);
    assert_eq!(detached_env.route_id, route_id);

    host.close(None).await.unwrap();
    wait_for_zero_active(&server).await;
    server.shutdown().await;
}

#[tokio::test]
async fn hmac_per_host_isolation_and_client_ticket_replay_is_rejected() {
    let host_secret = SecretBytes::new(vec![0x33u8; 32]);
    let other_host_secret = SecretBytes::new(vec![0x55u8; 32]);
    let ticket_secret = SecretBytes::new(vec![0x44u8; 32]);
    let mut host_secrets = HashMap::new();
    host_secrets.insert("mac-host".to_string(), host_secret.clone());
    host_secrets.insert("other-host".to_string(), other_host_secret);
    let mut config = RelayConfig::with_hmac_allowlist("127.0.0.1:0".parse().unwrap(), host_secrets);
    config.client_ticket_secret = Some(ticket_secret.clone());
    let server = RelayServer::start(config).await.unwrap();
    let addr = server.local_addr();

    let mut host = connect_ws(addr, "/v1/relay/host").await;
    auth_host_hmac(&mut host, "mac-host", host_secret.as_bytes(), false)
        .await
        .unwrap();

    let mut spoof = connect_ws(addr, "/v1/relay/host").await;
    let spoof_err = auth_host_hmac(&mut spoof, "other-host", host_secret.as_bytes(), false)
        .await
        .unwrap_err();
    assert_eq!(spoof_err.error, "unauthorized");

    let mut no_ticket_client = connect_ws(addr, "/v1/relay/client").await;
    let err = auth_client(&mut no_ticket_client, "mac-host", "slot-1", "c1", None)
        .await
        .unwrap_err();
    assert_eq!(err.error, "unauthorized");

    let expires = unix_now_secs() + 30;
    let msg = client_ticket_message("mac-host", "slot-1", "jti-once", expires);
    let ticket = ClientTicket {
        host_id: "mac-host".to_string(),
        session_slot: "slot-1".to_string(),
        jti: "jti-once".to_string(),
        expires_at_unix_secs: expires,
        mac: hex::encode(compute_hmac_sha256(ticket_secret.as_bytes(), &msg)),
    };

    let mut c1 = connect_ws(addr, "/v1/relay/client").await;
    auth_client(&mut c1, "mac-host", "slot-1", "c1", Some(ticket.clone()))
        .await
        .unwrap();

    let mut replay = connect_ws(addr, "/v1/relay/client").await;
    let replay_err = auth_client(&mut replay, "mac-host", "slot-1", "c2", Some(ticket))
        .await
        .unwrap_err();
    assert_eq!(replay_err.error, "unauthorized");

    server.shutdown().await;
}

#[tokio::test]
async fn unauthorized_host_cannot_hijack_active_slot() {
    let (good_kp, good_pub) = make_ed25519_keypair();
    let (evil_kp, _) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("seoul-host".to_string(), good_pub);
    let max_payload = DEFAULT_MAX_FRAME_BYTES - RELAY_ENVELOPE_HEADER_LEN;
    let server = RelayServer::start(dev_ed25519_config(allowlist))
        .await
        .unwrap();
    let addr = server.local_addr();

    let mut good_host = connect_ws(addr, "/v1/relay/host").await;
    auth_host_ed25519(&mut good_host, "seoul-host", &good_kp, false)
        .await
        .unwrap();

    let mut evil_host = connect_ws(addr, "/v1/relay/host").await;
    let evil_err = auth_host_ed25519(&mut evil_host, "seoul-host", &evil_kp, true)
        .await
        .unwrap_err();
    assert_eq!(evil_err.error, "unauthorized");

    let mut dup_no_replace = connect_ws(addr, "/v1/relay/host").await;
    let dup_err = auth_host_ed25519(&mut dup_no_replace, "seoul-host", &good_kp, false)
        .await
        .unwrap_err();
    assert_eq!(dup_err.error, "host_slot_occupied");

    let mut client = connect_ws(addr, "/v1/relay/client").await;
    auth_client(
        &mut client,
        "seoul-host",
        "slot-a",
        "c1",
        test_client_ticket("seoul-host", "slot-a"),
    )
    .await
    .unwrap();
    let attached = recv_envelope(&mut good_host, max_payload).await;
    assert_eq!(attached.kind, EnvelopeKind::ClientAttached);

    client
        .send(Message::Binary(Bytes::from_static(b"still-connected")))
        .await
        .unwrap();
    let data = recv_envelope(&mut good_host, max_payload).await;
    assert_eq!(data.payload, Bytes::from_static(b"still-connected"));

    let mut takeover_host = connect_ws(addr, "/v1/relay/host").await;
    auth_host_ed25519(&mut takeover_host, "seoul-host", &good_kp, true)
        .await
        .unwrap();
    assert_eq!(server.metrics().snapshot().active_hosts, 1);

    server.shutdown().await;
}

#[tokio::test]
async fn mobile_handover_retires_old_route_only_after_host_activation() {
    let (kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-1".to_string(), pubkey);
    let max_payload = DEFAULT_MAX_FRAME_BYTES - RELAY_ENVELOPE_HEADER_LEN;
    let mut config = dev_ed25519_config(allowlist);
    config.handover_timeout = Duration::from_millis(250);
    let server = RelayServer::start(config).await.unwrap();
    let addr = server.local_addr();

    let mut host = connect_ws(addr, "/v1/relay/host").await;
    auth_host_ed25519(&mut host, "host-1", &kp, false)
        .await
        .unwrap();

    let mut c1 = connect_ws(addr, "/v1/relay/client").await;
    let ok1 = auth_client(
        &mut c1,
        "host-1",
        "mobile-slot",
        "conn-wifi",
        test_client_ticket("host-1", "mobile-slot"),
    )
    .await
    .unwrap();
    assert!(!ok1.handover);
    let att1 = recv_envelope(&mut host, max_payload).await;
    assert_eq!(att1.kind, EnvelopeKind::ClientAttached);
    let route1 = att1.route_id;

    drop(c1);
    let det1 = recv_envelope(&mut host, max_payload).await;
    assert_eq!(det1.kind, EnvelopeKind::ClientDetached);
    assert_eq!(det1.route_id, route1);

    let mut c2 = connect_ws(addr, "/v1/relay/client").await;
    let ok2 = auth_client(
        &mut c2,
        "host-1",
        "mobile-slot",
        "conn-5g",
        test_client_ticket("host-1", "mobile-slot"),
    )
    .await
    .unwrap();
    assert!(ok2.handover);
    assert!(!ok2.pending_handover);
    let att2 = recv_envelope(&mut host, max_payload).await;
    assert_eq!(att2.kind, EnvelopeKind::ClientAttached);
    let att2_meta: ClientAttachedPayload = serde_json::from_slice(&att2.payload).unwrap();
    assert!(att2_meta.handover);
    assert!(!att2_meta.requires_activation);
    assert_eq!(att2_meta.client_conn_id, "conn-5g");
    let route2 = att2.route_id;
    assert_ne!(route1, route2);

    let mut c_timeout = connect_ws(addr, "/v1/relay/client").await;
    let ok_timeout = auth_client(
        &mut c_timeout,
        "host-1",
        "mobile-slot",
        "conn-stale",
        test_client_ticket("host-1", "mobile-slot"),
    )
    .await
    .unwrap();
    assert!(ok_timeout.handover);
    assert!(ok_timeout.pending_handover);
    let att_timeout = recv_envelope(&mut host, max_payload).await;
    assert_eq!(att_timeout.kind, EnvelopeKind::ClientAttached);
    let att_timeout_meta: ClientAttachedPayload =
        serde_json::from_slice(&att_timeout.payload).unwrap();
    assert!(att_timeout_meta.requires_activation);
    let stale_route = att_timeout.route_id;

    let det_timeout = recv_envelope(&mut host, max_payload).await;
    assert_eq!(det_timeout.kind, EnvelopeKind::ClientDetached);
    assert_eq!(det_timeout.route_id, stale_route);
    let det_timeout_meta: ClientDetachedPayload =
        serde_json::from_slice(&det_timeout.payload).unwrap();
    assert_eq!(det_timeout_meta.reason, "handover_timeout");

    c2.send(Message::Binary(Bytes::from_static(b"c2-still-active")))
        .await
        .unwrap();
    let msg_c2 = recv_envelope(&mut host, max_payload).await;
    assert_eq!(msg_c2.route_id, route2);
    assert_eq!(msg_c2.payload, Bytes::from_static(b"c2-still-active"));

    let mut c3 = connect_ws(addr, "/v1/relay/client").await;
    let ok3 = auth_client(
        &mut c3,
        "host-1",
        "mobile-slot",
        "conn-lte",
        test_client_ticket("host-1", "mobile-slot"),
    )
    .await
    .unwrap();
    assert!(ok3.handover);
    assert!(ok3.pending_handover);
    let att3 = recv_envelope(&mut host, max_payload).await;
    assert_eq!(att3.kind, EnvelopeKind::ClientAttached);
    let att3_meta: ClientAttachedPayload = serde_json::from_slice(&att3.payload).unwrap();
    assert!(att3_meta.requires_activation);
    let route3 = att3.route_id;

    c2.send(Message::Binary(Bytes::from_static(b"before-activate")))
        .await
        .unwrap();
    let before = recv_envelope(&mut host, max_payload).await;
    assert_eq!(before.route_id, route2);
    assert_eq!(before.payload, Bytes::from_static(b"before-activate"));

    let activate = RelayEnvelope::control(EnvelopeKind::ActivateRoute, route3, Bytes::new())
        .encode(max_payload)
        .unwrap();
    host.send(Message::Binary(activate)).await.unwrap();

    let det2 = recv_envelope(&mut host, max_payload).await;
    assert_eq!(det2.kind, EnvelopeKind::ClientDetached);
    assert_eq!(det2.route_id, route2);
    let det2_meta: ClientDetachedPayload = serde_json::from_slice(&det2.payload).unwrap();
    assert_eq!(det2_meta.reason, "handover");

    c3.send(Message::Binary(Bytes::from_static(b"after-handover")))
        .await
        .unwrap();
    let msg = recv_envelope(&mut host, max_payload).await;
    assert_eq!(msg.route_id, route3);
    assert_eq!(msg.payload, Bytes::from_static(b"after-handover"));

    let snap = server.metrics().snapshot();
    assert_eq!(snap.active_hosts, 1);
    assert_eq!(snap.active_clients, 1);
    assert_eq!(snap.handover_count, 2);

    server.shutdown().await;
}

#[tokio::test]
async fn flooding_client_is_isolated_from_host_and_healthy_client() {
    let (kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-1".to_string(), pubkey);
    let max_payload = DEFAULT_MAX_FRAME_BYTES - RELAY_ENVELOPE_HEADER_LEN;
    let mut config = dev_ed25519_config(allowlist);
    config.client_rate_burst = 2;
    config.client_rate_per_sec = 1;
    let server = RelayServer::start(config).await.unwrap();
    let addr = server.local_addr();

    let mut host = connect_ws(addr, "/v1/relay/host").await;
    auth_host_ed25519(&mut host, "host-1", &kp, false)
        .await
        .unwrap();

    let mut flooder = connect_ws(addr, "/v1/relay/client").await;
    auth_client(
        &mut flooder,
        "host-1",
        "s-flood",
        "c-flood",
        test_client_ticket("host-1", "s-flood"),
    )
    .await
    .unwrap();
    let flood_route = recv_envelope(&mut host, max_payload).await.route_id;

    let mut healthy = connect_ws(addr, "/v1/relay/client").await;
    auth_client(
        &mut healthy,
        "host-1",
        "s-ok",
        "c-ok",
        test_client_ticket("host-1", "s-ok"),
    )
    .await
    .unwrap();
    let healthy_route = recv_envelope(&mut host, max_payload).await.route_id;

    for _ in 0..5 {
        let _ = flooder
            .send(Message::Binary(Bytes::from_static(b"x")))
            .await;
    }

    let mut saw_flood_detach = false;
    for _ in 0..8 {
        let env = recv_envelope(&mut host, max_payload).await;
        if env.kind == EnvelopeKind::ClientDetached && env.route_id == flood_route {
            let meta: ClientDetachedPayload = serde_json::from_slice(&env.payload).unwrap();
            assert_eq!(meta.reason, "rate_limited");
            saw_flood_detach = true;
            break;
        }
    }
    assert!(saw_flood_detach);

    healthy
        .send(Message::Binary(Bytes::from_static(b"still-healthy")))
        .await
        .unwrap();
    let msg = loop {
        let env = recv_envelope(&mut host, max_payload).await;
        if env.kind == EnvelopeKind::Data && env.route_id == healthy_route {
            break env;
        }
    };
    assert_eq!(msg.payload, Bytes::from_static(b"still-healthy"));

    let reply = RelayEnvelope::data(healthy_route, Bytes::from_static(b"host-alive"))
        .encode(max_payload)
        .unwrap();
    host.send(Message::Binary(reply)).await.unwrap();
    assert_eq!(
        recv_binary(&mut healthy).await,
        Bytes::from_static(b"host-alive")
    );

    server.shutdown().await;
}

#[tokio::test]
async fn oversized_frame_client_cap_query_rejection_and_rate_limit() {
    let (kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-1".to_string(), pubkey);
    let max_payload = DEFAULT_MAX_FRAME_BYTES - RELAY_ENVELOPE_HEADER_LEN;
    let mut config = dev_ed25519_config(allowlist);
    config.max_clients_per_host = 2;
    config.ip_rate_burst = 6;
    config.ip_rate_per_sec = 1;
    let server = RelayServer::start(config).await.unwrap();
    let addr = server.local_addr();

    let (query_status, _) = http_get(addr, "/v1/relay/client?token=secret").await;
    assert_eq!(query_status, 400);

    let mut host = connect_ws(addr, "/v1/relay/host").await;
    auth_host_ed25519(&mut host, "host-1", &kp, false)
        .await
        .unwrap();

    let mut c1 = connect_ws(addr, "/v1/relay/client").await;
    auth_client(
        &mut c1,
        "host-1",
        "s1",
        "c1",
        test_client_ticket("host-1", "s1"),
    )
    .await
    .unwrap();
    let _ = recv_envelope(&mut host, max_payload).await;

    let mut c2 = connect_ws(addr, "/v1/relay/client").await;
    auth_client(
        &mut c2,
        "host-1",
        "s2",
        "c2",
        test_client_ticket("host-1", "s2"),
    )
    .await
    .unwrap();
    let _ = recv_envelope(&mut host, max_payload).await;

    let mut c3 = connect_ws(addr, "/v1/relay/client").await;
    let limit_err = auth_client(
        &mut c3,
        "host-1",
        "s3",
        "c3",
        test_client_ticket("host-1", "s3"),
    )
    .await
    .unwrap_err();
    assert_eq!(limit_err.error, "client_limit_reached");

    c1.send(Message::Binary(Bytes::from(vec![0u8; max_payload + 1])))
        .await
        .unwrap();
    let det = recv_envelope(&mut host, max_payload).await;
    assert_eq!(det.kind, EnvelopeKind::ClientDetached);

    let mut saw_rate_limit = false;
    for _ in 0..8 {
        let (code, _) = http_get(addr, "/v1/relay/client").await;
        if code == 429 {
            saw_rate_limit = true;
            break;
        }
    }
    assert!(saw_rate_limit);

    let snap = server.metrics().snapshot();
    assert_eq!(snap.rejected_client_limit, 1);
    assert!(snap.rejected_oversized_frames >= 1);
    assert!(snap.rejected_rate_limit >= 1);

    server.shutdown().await;
}

#[tokio::test]
async fn slow_consumer_is_isolated_and_drain_closes_cleanly() {
    let (kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-1".to_string(), pubkey);
    let max_payload = DEFAULT_MAX_FRAME_BYTES - RELAY_ENVELOPE_HEADER_LEN;
    let mut config = dev_ed25519_config(allowlist);
    config.max_queue_depth = 2;
    let server = RelayServer::start(config).await.unwrap();
    let addr = server.local_addr();

    let mut host = connect_ws(addr, "/v1/relay/host").await;
    auth_host_ed25519(&mut host, "host-1", &kp, false)
        .await
        .unwrap();

    let mut slow = connect_ws(addr, "/v1/relay/client").await;
    auth_client(
        &mut slow,
        "host-1",
        "slow",
        "c-slow",
        test_client_ticket("host-1", "slow"),
    )
    .await
    .unwrap();
    let slow_route = recv_envelope(&mut host, max_payload).await.route_id;

    let mut healthy = connect_ws(addr, "/v1/relay/client").await;
    auth_client(
        &mut healthy,
        "host-1",
        "healthy",
        "c-ok",
        test_client_ticket("host-1", "healthy"),
    )
    .await
    .unwrap();
    let healthy_route = recv_envelope(&mut host, max_payload).await.route_id;

    let big_payload = Bytes::from(vec![0x55u8; max_payload]);
    for _ in 0..32 {
        let env = RelayEnvelope::data(slow_route, big_payload.clone())
            .encode(max_payload)
            .unwrap();
        let _ = host.send(Message::Binary(env)).await;
    }

    let ok_env = RelayEnvelope::data(healthy_route, Bytes::from_static(b"healthy-ok"))
        .encode(max_payload)
        .unwrap();
    host.send(Message::Binary(ok_env)).await.unwrap();
    let got = recv_binary(&mut healthy).await;
    assert_eq!(got, Bytes::from_static(b"healthy-ok"));

    let offline_addr = addr;
    drop(slow);
    server.initiate_drain();
    let (ready_code, _) = http_get(offline_addr, "/readyz").await;
    assert_eq!(ready_code, 503);
    let (ws_code, _) = http_get(offline_addr, "/v1/relay/client").await;
    assert_eq!(ws_code, 503);

    wait_for_zero_active(&server).await;
    server.shutdown().await;
}

#[tokio::test]
async fn client_offline_host_and_auth_timeout_are_rejected() {
    let (_kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-1".to_string(), pubkey);
    let mut config = dev_ed25519_config(allowlist);
    config.auth_timeout = Duration::from_millis(200);
    let server = RelayServer::start(config).await.unwrap();
    let addr = server.local_addr();

    let mut client = connect_ws(addr, "/v1/relay/client").await;
    let offline_err = auth_client(
        &mut client,
        "host-1",
        "s1",
        "c1",
        test_client_ticket("host-1", "s1"),
    )
    .await
    .unwrap_err();
    assert_eq!(offline_err.error, "host_offline");

    let mut idle_client = connect_ws(addr, "/v1/relay/client").await;
    let _challenge = recv_text(&mut idle_client).await;
    let timeout_err: RelayErrorFrame =
        serde_json::from_str(&recv_text(&mut idle_client).await).unwrap();
    assert_eq!(timeout_err.error, "auth_timeout");

    let mut binary_before_auth = connect_ws(addr, "/v1/relay/client").await;
    let _challenge = recv_text(&mut binary_before_auth).await;
    binary_before_auth
        .send(Message::Binary(Bytes::from_static(b"premature")))
        .await
        .unwrap();
    let bin_err: RelayErrorFrame =
        serde_json::from_str(&recv_text(&mut binary_before_auth).await).unwrap();
    assert_eq!(bin_err.error, "auth_required");

    let snap = server.metrics().snapshot();
    assert_eq!(snap.rejected_host_offline, 1);
    assert_eq!(snap.rejected_auth, 2);

    wait_for_zero_active(&server).await;
    server.shutdown().await;
}

#[tokio::test]
async fn drain_interrupts_pre_auth_connections_immediately() {
    let (_kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-1".to_string(), pubkey);
    let mut config = dev_ed25519_config(allowlist);
    config.auth_timeout = Duration::from_secs(30);
    let server = RelayServer::start(config).await.unwrap();
    let addr = server.local_addr();

    let mut pre_auth_host = connect_ws(addr, "/v1/relay/host").await;
    let _host_challenge = recv_text(&mut pre_auth_host).await;
    let mut pre_auth_client = connect_ws(addr, "/v1/relay/client").await;
    let _client_challenge = recv_text(&mut pre_auth_client).await;

    server.initiate_drain();

    let host_err: RelayErrorFrame =
        serde_json::from_str(&recv_text(&mut pre_auth_host).await).unwrap();
    assert_eq!(host_err.error, "relay_draining");
    let client_err: RelayErrorFrame =
        serde_json::from_str(&recv_text(&mut pre_auth_client).await).unwrap();
    assert_eq!(client_err.error, "relay_draining");

    wait_for_zero_active(&server).await;
    server.shutdown().await;
}

#[tokio::test]
async fn host_processes_activate_route_and_ping_under_sustained_outbound_flood() {
    let (kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-1".to_string(), pubkey);
    let max_payload = DEFAULT_MAX_FRAME_BYTES - RELAY_ENVELOPE_HEADER_LEN;
    let mut config = dev_ed25519_config(allowlist);
    config.ping_interval = Duration::from_millis(50);
    config.idle_timeout = Duration::from_secs(30);
    config.max_queue_depth = 1024;
    config.max_clients_per_host = 16;
    config.max_total_clients = 16;
    config.client_rate_burst = 50_000;
    config.client_rate_per_sec = 50_000;
    config.client_byte_burst = 50 * 1024 * 1024;
    config.client_bytes_per_sec = 50 * 1024 * 1024;
    let server = RelayServer::start(config).await.unwrap();
    let addr = server.local_addr();

    let mut host = connect_ws(addr, "/v1/relay/host").await;
    auth_host_ed25519(&mut host, "host-1", &kp, false)
        .await
        .unwrap();

    let mut flooders = Vec::new();
    for idx in 0..2 {
        let mut flooder = connect_ws(addr, "/v1/relay/client").await;
        let slot = format!("s-flood-{idx}");
        let conn = format!("c-flood-{idx}");
        auth_client(
            &mut flooder,
            "host-1",
            &slot,
            &conn,
            test_client_ticket("host-1", &slot),
        )
        .await
        .unwrap();
        let _ = recv_envelope(&mut host, max_payload).await;
        flooders.push(flooder);
    }

    let mut c_active = connect_ws(addr, "/v1/relay/client").await;
    let ok_active = auth_client(
        &mut c_active,
        "host-1",
        "s-handover",
        "c-active",
        test_client_ticket("host-1", "s-handover"),
    )
    .await
    .unwrap();
    assert!(!ok_active.pending_handover);
    let active_env = recv_envelope(&mut host, max_payload).await;
    assert_eq!(active_env.kind, EnvelopeKind::ClientAttached);
    let active_route = active_env.route_id;

    let mut c_pending = connect_ws(addr, "/v1/relay/client").await;
    let ok_pending = auth_client(
        &mut c_pending,
        "host-1",
        "s-handover",
        "c-pending",
        test_client_ticket("host-1", "s-handover"),
    )
    .await
    .unwrap();
    assert!(ok_pending.pending_handover);
    let pending_env = recv_envelope(&mut host, max_payload).await;
    assert_eq!(pending_env.kind, EnvelopeKind::ClientAttached);
    let pending_route = pending_env.route_id;

    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let flood_sent = Arc::new(AtomicU64::new(0));
    let host_seen_data = Arc::new(AtomicU64::new(0));
    let mut flood_tasks = Vec::new();
    for mut flooder in flooders {
        let rx = stop_rx.clone();
        let sent = Arc::clone(&flood_sent);
        let seen = Arc::clone(&host_seen_data);
        flood_tasks.push(tokio::spawn(async move {
            let payload = Bytes::from_static(&[0x42u8; 64]);
            while !*rx.borrow() {
                let in_flight = sent
                    .load(Ordering::Relaxed)
                    .saturating_sub(seen.load(Ordering::Relaxed));
                if in_flight >= 512 {
                    tokio::task::yield_now().await;
                    continue;
                }
                if flooder
                    .send(Message::Binary(payload.clone()))
                    .await
                    .is_err()
                {
                    break;
                }
                sent.fetch_add(1, Ordering::Relaxed);
            }
        }));
    }

    let mut seen_data = 0usize;
    let warmup_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while seen_data < 20 && tokio::time::Instant::now() < warmup_deadline {
        match tokio::time::timeout(Duration::from_secs(1), host.next()).await {
            Ok(Some(Ok(Message::Binary(raw)))) => {
                let env = RelayEnvelope::decode(&raw, max_payload).unwrap();
                if env.kind == EnvelopeKind::Data {
                    seen_data += 1;
                    host_seen_data.fetch_add(1, Ordering::Relaxed);
                }
            }
            Ok(Some(Ok(Message::Ping(p)))) => {
                let _ = host.send(Message::Pong(p)).await;
            }
            _ => break,
        }
    }
    assert!(seen_data >= 20);
    let warmup_sent = flood_sent.load(Ordering::Relaxed);

    let activate = RelayEnvelope::control(EnvelopeKind::ActivateRoute, pending_route, Bytes::new())
        .encode(max_payload)
        .unwrap();
    host.send(Message::Binary(activate)).await.unwrap();

    let mut saw_handover_detach = false;
    let mut saw_ping = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while !(saw_handover_detach && saw_ping) && tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let msg = tokio::time::timeout(remaining, host.next())
            .await
            .expect("timed out waiting for ActivateRoute and Ping under outbound flood")
            .expect("host stream ended")
            .expect("host ws error");
        match msg {
            Message::Binary(raw) => {
                let env = RelayEnvelope::decode(&raw, max_payload).unwrap();
                if env.kind == EnvelopeKind::Data {
                    host_seen_data.fetch_add(1, Ordering::Relaxed);
                } else if env.kind == EnvelopeKind::ClientDetached && env.route_id == active_route {
                    let meta: ClientDetachedPayload = serde_json::from_slice(&env.payload).unwrap();
                    assert_eq!(meta.reason, "handover");
                    saw_handover_detach = true;
                }
            }
            Message::Ping(p) => {
                saw_ping = true;
                let _ = host.send(Message::Pong(p)).await;
            }
            _ => {}
        }
    }

    assert!(saw_handover_detach);
    assert!(saw_ping);
    for task in &flood_tasks {
        assert!(
            !task.is_finished(),
            "flood task exited before ActivateRoute and Ping completed"
        );
    }
    let sent_after = flood_sent.load(Ordering::Relaxed);
    assert!(
        sent_after > warmup_sent,
        "expected flood sent count ({sent_after}) > warmup ({warmup_sent})"
    );
    assert_eq!(server.metrics().snapshot().backpressure_disconnects, 0);

    let _ = stop_tx.send(true);
    for task in flood_tasks {
        let _ = task.await;
    }

    server.shutdown().await;
}

#[tokio::test]
async fn client_receives_pong_under_sustained_outbound_flood() {
    let (kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-1".to_string(), pubkey);
    let max_payload = DEFAULT_MAX_FRAME_BYTES - RELAY_ENVELOPE_HEADER_LEN;
    let mut config = dev_ed25519_config(allowlist);
    config.ping_interval = Duration::from_secs(30);
    config.idle_timeout = Duration::from_secs(30);
    config.max_queue_depth = 4096;
    config.host_rate_burst = 50_000;
    config.host_rate_per_sec = 50_000;
    config.host_byte_burst = 50 * 1024 * 1024;
    config.host_bytes_per_sec = 50 * 1024 * 1024;
    let server = RelayServer::start(config).await.unwrap();
    let addr = server.local_addr();

    let mut host = connect_ws(addr, "/v1/relay/host").await;
    auth_host_ed25519(&mut host, "host-1", &kp, false)
        .await
        .unwrap();

    let mut client = connect_ws(addr, "/v1/relay/client").await;
    auth_client(
        &mut client,
        "host-1",
        "s-client-fair",
        "c-fair",
        test_client_ticket("host-1", "s-client-fair"),
    )
    .await
    .unwrap();
    let route_id = recv_envelope(&mut host, max_payload).await.route_id;

    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let flood_sent = Arc::new(AtomicU64::new(0));
    let client_seen_data = Arc::new(AtomicU64::new(0));
    let task_sent = Arc::clone(&flood_sent);
    let task_seen = Arc::clone(&client_seen_data);
    let flood_task = tokio::spawn(async move {
        let frame = RelayEnvelope::data(route_id, Bytes::from_static(&[0x33u8; 64]))
            .encode(max_payload)
            .unwrap();
        while !*stop_rx.borrow() {
            let in_flight = task_sent
                .load(Ordering::Relaxed)
                .saturating_sub(task_seen.load(Ordering::Relaxed));
            if in_flight >= 1024 {
                tokio::task::yield_now().await;
                continue;
            }
            if host.send(Message::Binary(frame.clone())).await.is_err() {
                break;
            }
            task_sent.fetch_add(1, Ordering::Relaxed);
            tokio::task::yield_now().await;
        }
    });

    let mut seen_data = 0usize;
    let warmup_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while seen_data < 20 && tokio::time::Instant::now() < warmup_deadline {
        if let Ok(Some(Ok(Message::Binary(_)))) =
            tokio::time::timeout(Duration::from_secs(1), client.next()).await
        {
            seen_data += 1;
            client_seen_data.fetch_add(1, Ordering::Relaxed);
        } else {
            break;
        }
    }
    assert!(seen_data >= 20);
    let warmup_sent = flood_sent.load(Ordering::Relaxed);

    let marker = Bytes::from_static(b"fair-pong");
    client.send(Message::Ping(marker.clone())).await.unwrap();

    let mut saw_pong = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while !saw_pong && tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let msg = tokio::time::timeout(remaining, client.next())
            .await
            .expect("timed out waiting for Pong under outbound flood")
            .expect("client stream ended")
            .expect("client ws error");
        match msg {
            Message::Binary(_) => {
                client_seen_data.fetch_add(1, Ordering::Relaxed);
            }
            Message::Pong(payload) if payload == marker => {
                saw_pong = true;
            }
            _ => {}
        }
    }

    assert!(saw_pong);
    assert!(
        !flood_task.is_finished(),
        "flood task exited before Pong completed"
    );
    let sent_after = flood_sent.load(Ordering::Relaxed);
    assert!(
        sent_after > warmup_sent,
        "expected flood sent count ({sent_after}) > warmup ({warmup_sent})"
    );
    assert_eq!(server.metrics().snapshot().backpressure_disconnects, 0);

    let _ = stop_tx.send(true);
    let _ = flood_task.await;

    server.shutdown().await;
}

#[tokio::test]
async fn rejects_absolute_uri_and_connect_method() {
    let (_kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-1".to_string(), pubkey);
    let server = RelayServer::start(dev_ed25519_config(allowlist))
        .await
        .unwrap();
    let addr = server.local_addr();

    let mut abs_stream = TcpStream::connect(addr).await.unwrap();
    abs_stream
        .write_all(
            b"GET http://evil.example/v1/relay/host HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        )
        .await
        .unwrap();
    let mut abs_buf = Vec::new();
    abs_stream.read_to_end(&mut abs_buf).await.unwrap();
    let abs_resp = String::from_utf8_lossy(&abs_buf);
    assert!(abs_resp.starts_with("HTTP/1.1 400"), "{abs_resp}");

    let mut connect_stream = TcpStream::connect(addr).await.unwrap();
    connect_stream
        .write_all(
            b"CONNECT 127.0.0.1:4317 HTTP/1.1\r\nHost: 127.0.0.1:4317\r\nConnection: close\r\n\r\n",
        )
        .await
        .unwrap();
    let mut connect_buf = Vec::new();
    connect_stream.read_to_end(&mut connect_buf).await.unwrap();
    let connect_resp = String::from_utf8_lossy(&connect_buf);
    assert!(
        connect_resp.starts_with("HTTP/1.1 400") || connect_resp.starts_with("HTTP/1.1 404"),
        "{connect_resp}"
    );
    assert!(server.metrics().snapshot().rejected_auth >= 1);

    server.shutdown().await;
}

#[tokio::test]
async fn default_config_forwards_4mib_response_burst_without_disconnecting_host() {
    let (kp, pubkey) = make_ed25519_keypair();
    let mut allowlist = HashMap::new();
    allowlist.insert("host-1".to_string(), pubkey);
    let max_payload = DEFAULT_MAX_FRAME_BYTES - RELAY_ENVELOPE_HEADER_LEN;
    let server = RelayServer::start(dev_ed25519_config(allowlist))
        .await
        .unwrap();
    let addr = server.local_addr();

    let mut host = connect_ws(addr, "/v1/relay/host").await;
    auth_host_ed25519(&mut host, "host-1", &kp, false)
        .await
        .unwrap();

    let mut client = connect_ws(addr, "/v1/relay/client").await;
    auth_client(
        &mut client,
        "host-1",
        "s-burst-4m",
        "c-burst-4m",
        test_client_ticket("host-1", "s-burst-4m"),
    )
    .await
    .unwrap();
    let attached = recv_envelope(&mut host, max_payload).await;
    assert_eq!(attached.kind, EnvelopeKind::ClientAttached);
    let route_id = attached.route_id;

    let body_frames: usize = 256;
    let total_frames: usize = body_frames + 2;
    let chunk_size: usize = 16 * 1024;

    let response_header = RelayEnvelope::data(route_id, Bytes::from_static(b"http-response-head"))
        .encode(max_payload)
        .unwrap();
    host.send(Message::Binary(response_header)).await.unwrap();

    for idx in 0..body_frames {
        let mut data = vec![0x5Au8; chunk_size];
        data[0] = (idx & 0xff) as u8;
        let encoded = RelayEnvelope::data(route_id, Bytes::from(data))
            .encode(max_payload)
            .unwrap();
        host.send(Message::Binary(encoded)).await.unwrap();
    }

    let response_end = RelayEnvelope::data(route_id, Bytes::from_static(b"http-response-end"))
        .encode(max_payload)
        .unwrap();
    host.send(Message::Binary(response_end)).await.unwrap();

    assert_eq!(
        recv_binary(&mut client).await,
        Bytes::from_static(b"http-response-head")
    );
    for idx in 0..body_frames {
        let payload = recv_binary(&mut client).await;
        assert_eq!(payload.len(), chunk_size);
        assert_eq!(payload[0], (idx & 0xff) as u8);
    }
    assert_eq!(
        recv_binary(&mut client).await,
        Bytes::from_static(b"http-response-end")
    );

    let sentinel = Bytes::from_static(b"after-4mib-burst");
    let encoded_sentinel = RelayEnvelope::data(route_id, sentinel.clone())
        .encode(max_payload)
        .unwrap();
    host.send(Message::Binary(encoded_sentinel)).await.unwrap();
    assert_eq!(recv_binary(&mut client).await, sentinel);
    let snap = server.metrics().snapshot();
    assert_eq!(snap.rejected_rate_limit, 0);
    assert_eq!(snap.backpressure_disconnects, 0);
    assert!(snap.forwarded_frames >= (total_frames + 1) as u64);

    let _ = client.close(None).await;
    let _ = host.close(None).await;
    wait_for_zero_active(&server).await;
    server.shutdown().await;
}
