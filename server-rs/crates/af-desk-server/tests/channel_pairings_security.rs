#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::Connection;
use af_desk_db::write::sha256_lower_hex;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("af-g33-{label}-{}-{seq}-{ns}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn cfg(lock_home: PathBuf, data_dir: PathBuf, token: &str) -> Config {
    Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.7.10-test".to_string(),
        instance_id: "g33-test".to_string(),
        attach_port: None,
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    }
}

async fn req(
    port: u16,
    token: &str,
    m: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let s = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(s))
        .await
        .expect("h1");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("json"))
        .unwrap_or_default();
    let r = Request::builder()
        .method(m)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("req");
    let resp = tx.send_request(r).await.expect("send");
    let st = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (st, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn post(port: u16, token: &str, path: &str, body: Value) -> (StatusCode, Value) {
    req(port, token, Method::POST, path, Some(body)).await
}

#[tokio::test]
async fn confirm_rejects_bogus_id_code_confirmed_human_false_and_invalid_inputs() {
    let temp = temp_dir("bogus");
    let (lock_home, data_dir) = (temp.join("lock"), temp.join("data"));
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    let tok = "g33-test-install-token-0123456789abcdef";
    let srv = spawn_server(cfg(lock_home, data_dir, tok), None)
        .await
        .expect("srv");
    let p = srv.port();

    let (st, b) = post(
        p,
        tok,
        "/api/channels/pairings/confirm",
        json!({"pairingId":"nonexistent-id","confirmationCode":"WRONG","confirmedHuman":false}),
    )
    .await;
    assert!(matches!(
        st,
        StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND
    ));
    assert_ne!(st, StatusCode::OK);
    assert_ne!(b["ok"], json!(true));
    assert_eq!(b["error"]["code"], "human_confirmation_required");

    let (st, b) = post(
        p,
        tok,
        "/api/channels/pairings/confirm",
        json!({"pairingId":"nonexistent-id","confirmationCode":"WRONG","confirmedHuman":true}),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(b["error"]["code"], "pairing_not_found");

    let rp = "/api/channels/pairings/request";
    assert_eq!(
        post(
            p,
            tok,
            rp,
            json!({"senderId":"s","displayName":"d","requestedScopes":["board:read"]})
        )
        .await
        .1["error"]["code"],
        "invalid_provider"
    );
    assert_eq!(
        post(
            p,
            tok,
            rp,
            json!({"provider":"telegram","displayName":"d","requestedScopes":["board:read"]})
        )
        .await
        .1["error"]["code"],
        "invalid_sender_id"
    );
    assert_eq!(
        post(
            p,
            tok,
            rp,
            json!({"provider":"telegram","senderId":"s","requestedScopes":["board:read"]})
        )
        .await
        .1["error"]["code"],
        "invalid_display_name"
    );
    assert_eq!(
        post(
            p,
            tok,
            rp,
            json!({"provider":"telegram","senderId":"s","displayName":"d","requestedScopes":"bad"})
        )
        .await
        .1["error"]["code"],
        "empty_channel_scopes"
    );
    assert_eq!(post(p, tok, rp, json!({"provider":"telegram","senderId":"s","displayName":"d","requestedScopes":["board:read"],"allowedProjects":"bad"})).await.1["error"]["code"], "invalid_project_id");
    assert_eq!(post(p, tok, rp, json!({"provider":"telegram","senderId":"s","displayName":"d","requestedScopes":["board:read"],"ttlMs":"bad"})).await.1["error"]["code"], "invalid_ttl");

    let cp = "/api/channels/pairings/confirm";
    assert_eq!(
        post(
            p,
            tok,
            cp,
            json!({"confirmationCode":"ABCD2345","confirmedHuman":true})
        )
        .await
        .1["error"]["code"],
        "invalid_pairing_id"
    );
    assert_eq!(
        post(
            p,
            tok,
            cp,
            json!({"id":"p1","pairingId":"p2","confirmationCode":"ABCD2345","confirmedHuman":true})
        )
        .await
        .1["error"]["code"],
        "invalid_pairing_id"
    );
    assert_eq!(
        post(
            p,
            tok,
            cp,
            json!({"pairingId":"p1","confirmationCode":"","confirmedHuman":true})
        )
        .await
        .1["error"]["code"],
        "invalid_confirmation_code"
    );
    assert_eq!(post(p, tok, cp, json!({"pairingId":"p1","confirmationCode":"ABCD2345","confirmedHuman":true,"grantedScopes":"bad"})).await.1["error"]["code"], "empty_channel_scopes");
    assert_eq!(post(p, tok, cp, json!({"pairingId":"p1","confirmationCode":"ABCD2345","confirmedHuman":true,"grantedProjects":"bad"})).await.1["error"]["code"], "invalid_project_id");
    assert_eq!(post(p, tok, cp, json!({"pairingId":"p1","confirmationCode":"ABCD2345","confirmedHuman":true,"isOwner":"yes"})).await.1["error"]["code"], "invalid_is_owner");
    assert_eq!(post(p, tok, cp, json!({"pairingId":"p1","confirmationCode":"ABCD2345","confirmedHuman":true,"ttlMs":"bad"})).await.1["error"]["code"], "invalid_ttl");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn start_confirm_persists_across_server_restart_and_stores_hashed_token_only() {
    let temp = temp_dir("persist");
    let (lock_home, data_dir) = (temp.join("lock"), temp.join("data"));
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    let tok = "g33-test-install-token-abcdef0123456789";

    let srv1 = spawn_server(cfg(lock_home.clone(), data_dir.clone(), tok), None)
        .await
        .expect("srv1");
    let p1 = srv1.port();

    let (st, r) = post(p1, tok, "/api/channels/pairings/request", json!({"provider":"telegram","senderId":"tg_ops_1","displayName":"Ops Phone","requestedScopes":["board:read","action:approve"],"allowedProjects":["proj-core"]})).await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = r["pending"]["pairingId"].as_str().expect("pid").to_string();
    let code = r["confirmationCode"].as_str().expect("code").to_string();
    assert_eq!(code.len(), 8);

    let (st, lb) = req(p1, tok, Method::GET, "/api/channels/pairings", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(lb["pending"].as_array().map(Vec::len), Some(1));
    assert!(!serde_json::to_string(&lb).expect("ser").contains(&code));

    let (st, b) = post(
        p1,
        tok,
        "/api/channels/pairings/confirm",
        json!({"pairingId":pid,"confirmationCode":code,"confirmedHuman":false}),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(b["error"]["code"], "human_confirmation_required");

    let (st, b) = post(
        p1,
        tok,
        "/api/channels/pairings/confirm",
        json!({"pairingId":pid,"confirmationCode":"WRONG999","confirmedHuman":true}),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(b["error"]["code"], "invalid_confirmation_code");

    let (st, ok) = post(
        p1,
        tok,
        "/api/channels/pairings/confirm",
        json!({"pairingId":pid,"confirmationCode":code,"confirmedHuman":true}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ok["ok"], json!(true));
    let minted = ok["token"].as_str().expect("token").to_string();
    assert!(minted.starts_with("cdc_") && minted.len() >= 68);
    let rec_id = ok["record"]["id"].as_str().expect("rec_id").to_string();
    assert_eq!(ok["record"]["provenance"], "channel:telegram");
    assert!(ok["record"].get("tokenHash").is_none() && ok["record"].get("pairingId").is_none());

    let (st, rep) = post(
        p1,
        tok,
        "/api/channels/pairings/confirm",
        json!({"pairingId":pid,"confirmationCode":code,"confirmedHuman":true}),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(rep["error"]["code"], "pairing_already_confirmed");
    srv1.shutdown().await;

    let exp_th = sha256_lower_hex(minted.as_bytes());
    let exp_ch = sha256_lower_hex(code.as_bytes());
    {
        let conn = Connection::open(data_dir.join("agentflow.db")).expect("sqlite");
        let th: String = conn
            .query_row(
                "SELECT token_hash FROM channel_pairings WHERE id = ?1",
                [&rec_id],
                |r| r.get(0),
            )
            .expect("th");
        assert_eq!(th, exp_th);
        let ch: String = conn
            .query_row(
                "SELECT confirmation_code_hash FROM channel_pairing_requests WHERE pairing_id = ?1",
                [&pid],
                |r| r.get(0),
            )
            .expect("ch");
        assert_eq!(ch, exp_ch);
        let plain: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM channel_pairings WHERE token_hash LIKE ?1",
                [format!("%{minted}%")],
                |r| r.get(0),
            )
            .expect("plain");
        assert_eq!(plain, 0);
    }

    let srv2 = spawn_server(cfg(lock_home, data_dir, tok), None)
        .await
        .expect("srv2");
    let p2 = srv2.port();
    let (st, after) = req(p2, tok, Method::GET, "/api/channels/pairings", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(after["pending"].as_array().map(Vec::len), Some(0));
    assert_eq!(after["pairings"][0]["id"], rec_id);
    let after_s = serde_json::to_string(&after).expect("ser");
    assert!(!after_s.contains(&minted) && !after_s.contains(&exp_th));

    let (st, d1) = req(
        p2,
        tok,
        Method::DELETE,
        &format!("/api/channels/pairings/{rec_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(d1["ok"], json!(true));
    let (st, d2) = req(
        p2,
        tok,
        Method::DELETE,
        &format!("/api/channels/pairings/{rec_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(d2["error"]["code"], "pairing_not_found");

    srv2.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn confirm_rejects_expired_request_locks_after_5_failures_and_blocks_scope_escalation() {
    let temp = temp_dir("edges");
    let (lock_home, data_dir) = (temp.join("lock"), temp.join("data"));
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    let tok = "g33-test-install-token-edges0123456789";
    let srv = spawn_server(cfg(lock_home, data_dir.clone(), tok), None)
        .await
        .expect("srv");
    let p = srv.port();

    let (st, er) = post(p, tok, "/api/channels/pairings/request", json!({"provider":"slack","senderId":"U_EXPIRED","displayName":"Expired","requestedScopes":["board:read"]})).await;
    assert_eq!(st, StatusCode::CREATED);
    let epid = er["pairingId"].as_str().expect("pid").to_string();
    Connection::open(data_dir.join("agentflow.db"))
        .expect("sqlite")
        .execute("UPDATE channel_pairing_requests SET expires_at = '2020-01-01T00:00:00.000Z' WHERE pairing_id = ?1", [&epid])
        .expect("expire");
    let (st, b) = post(
        p,
        tok,
        "/api/channels/pairings/confirm",
        json!({"pairingId":epid,"confirmationCode":er["confirmationCode"],"confirmedHuman":true}),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(b["error"]["code"], "pairing_expired");

    let (st, lr) = post(p, tok, "/api/channels/pairings/request", json!({"provider":"discord","senderId":"D_LOCK","displayName":"Lock","requestedScopes":["board:read"]})).await;
    assert_eq!(st, StatusCode::CREATED);
    let lpid = lr["pairingId"].as_str().expect("pid").to_string();
    let lcode = lr["confirmationCode"].as_str().expect("code").to_string();
    for i in 1..=4 {
        let (st, b) = post(p, tok, "/api/channels/pairings/confirm", json!({"pairingId":lpid,"confirmationCode":format!("BAD0000{i}"),"confirmedHuman":true})).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(b["error"]["code"], "invalid_confirmation_code");
    }
    for c in ["BAD00005", lcode.as_str()] {
        let (st, b) = post(
            p,
            tok,
            "/api/channels/pairings/confirm",
            json!({"pairingId":lpid,"confirmationCode":c,"confirmedHuman":true}),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(b["error"]["code"], "pairing_locked");
    }

    let (st, sr) = post(p, tok, "/api/channels/pairings/request", json!({"provider":"telegram","senderId":"tg_esc","displayName":"Esc","requestedScopes":["board:read"]})).await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, b) = post(p, tok, "/api/channels/pairings/confirm", json!({"pairingId":sr["pairingId"],"confirmationCode":sr["confirmationCode"],"confirmedHuman":true,"grantedScopes":["board:read","run:abort"]})).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(b["error"]["code"], "channel_scope_escalation");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}
