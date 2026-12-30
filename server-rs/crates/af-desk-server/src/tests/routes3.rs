use af_desk_db::DeskDb;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::routes_personal_assist::real_router_test_helpers::{
    REAL_TOKEN, TempRoot, every_route, real_request, total_rows,
};

#[tokio::test]
async fn real_http_router_returns_503_by_default_without_writing() {
    let root = TempRoot(std::env::temp_dir().join(format!(
        "af-pa-1082-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    )));
    let data_dir = root.0.join("data");
    for dir in ["home", "data", "discovery-home", "discovery-bin"] {
        std::fs::create_dir_all(root.0.join(dir)).expect("mkdir");
    }
    let config = crate::config::Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: REAL_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: root.0.join("home"),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.0.0-test".to_string(),
        instance_id: "pa-1082-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: crate::config::HostMode::Normal,
        resume_cmd: None,
    };
    let server = crate::server::spawn_server_with_isolated_discovery(
        config,
        root.0.join("discovery-home"),
        root.0.join("discovery-bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = server.local_addr.port();
    let (status, snapshot) = real_request(port, &Method::GET, "/api/snapshot", &Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{snapshot}");
    assert_eq!(
        snapshot["capabilities"]["items"]["personal_assist.reply_style"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    for (method, path, query, body) in every_route() {
        let uri = match query {
            Some(q) => format!("/api{path}?{q}"),
            None => format!("/api{path}"),
        };
        let (status, resp) = real_request(port, &method, &uri, &body).await;
        assert_eq!(
            status,
            StatusCode::SERVICE_UNAVAILABLE,
            "{method} {uri}: {resp}"
        );
        assert_eq!(resp["error"]["code"], "capability_unavailable", "{uri}");
        assert_eq!(
            resp["error"]["capability"], "personal_assist.reply_style",
            "{uri}"
        );
        assert_eq!(resp["error"]["reason"], "disabled", "{uri}");
    }
    server.shutdown().await;
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("reopen db");
    assert_eq!(total_rows(&db), 0);
}

#[tokio::test]
async fn issue_3309_snapshot_etag_session_etag_and_gzip_compression() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use http_body_util::{BodyExt, Full};
    use hyper::Request;
    use hyper_util::rt::TokioIo;
    use tokio::net::TcpStream;
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    let root = TempRoot(std::env::temp_dir().join(format!(
        "af-3309-opt-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    )));
    let data_dir = root.0.join("data");
    for dir in ["home", "data", "discovery-home", "discovery-bin"] {
        std::fs::create_dir_all(root.0.join(dir)).expect("mkdir");
    }
    let config = crate::config::Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: REAL_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: root.0.join("home"),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.0.0-test".to_string(),
        instance_id: "opt-3309".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: crate::config::HostMode::Normal,
        resume_cmd: None,
    };
    let server = crate::server::spawn_server_with_isolated_discovery(
        config,
        root.0.join("discovery-home"),
        root.0.join("discovery-bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = server.local_addr.port();
    let db = server.test_db().expect("db");

    let raw_http = |uri: String, inm: Option<String>, accept_enc: Option<String>| async move {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut builder = Request::builder()
            .method(Method::GET)
            .uri(uri)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {REAL_TOKEN}"));
        if let Some(v) = inm {
            builder = builder.header("if-none-match", v);
        }
        if let Some(v) = accept_enc {
            builder = builder.header("accept-encoding", v);
        }
        let req = builder
            .body(Full::new(bytes::Bytes::new()))
            .expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let headers = resp.headers().clone();
        let body = resp.into_body().collect().await.expect("body").to_bytes();
        (status, headers, body)
    };

    let (proj_st, proj_json) = real_request(
        port,
        &Method::POST,
        "/api/projects",
        &json!({ "name": "Opt", "slug": "opt-3309", "path": root.0.join("data") }),
    )
    .await;
    assert!(proj_st.is_success(), "{proj_json}");
    let project_id = proj_json["project"]["id"].as_str().expect("project id");
    let (sess_rec, _) = db
        .create_session(
            &json!({
                "projectId": project_id,
                "title": "Opt session",
                "provider": "codex",
                "cwd": root.0.join("data").to_string_lossy().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("session");
    let sid = sess_rec.id;
    let payload_text =
        "Repeated benchmark payload segment for compression measurement across endpoints. "
            .repeat(40);
    for i in 0..3 {
        let appended = db
            .append_session_turn_message(
                &sid,
                "messages",
                &json!({ "text": format!("Prompt {i}: hello world") }),
                af_desk_db::write_sessions::TurnOrigin::Owner,
            )
            .expect("append turn");
        let thread_id = appended["threadId"].as_str().expect("threadId");
        let turn_id = appended["turnId"]
            .as_str()
            .unwrap_or_else(|| panic!("missing turnId: {appended}"));
        db.complete_session_turn(
            &sid,
            thread_id,
            turn_id,
            &format!("Turn {i}: {payload_text}"),
            None,
            None,
        )
        .expect("complete turn");
    }

    let select_count = Arc::new(AtomicU64::new(0));
    db.set_test_select_counter(Some(Arc::clone(&select_count)))
        .expect("set counter");

    select_count.store(0, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(2200)).await;
    let bg_idle_selects = select_count.load(Ordering::SeqCst);

    let mut ws_conns = Vec::new();
    for _ in 0..5 {
        let mut req = format!("ws://127.0.0.1:{port}/ws")
            .into_client_request()
            .expect("ws req");
        req.headers_mut().insert(
            "authorization",
            format!("Bearer {REAL_TOKEN}").parse().expect("auth"),
        );
        let (ws, _) = connect_async(req).await.expect("ws connect");
        ws_conns.push(ws);
    }
    tokio::time::sleep(Duration::from_millis(150)).await;
    select_count.store(0, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(2200)).await;
    let ws_idle_selects = select_count.load(Ordering::SeqCst);
    let ws_only_delta = ws_idle_selects.saturating_sub(bg_idle_selects);
    assert!(
        ws_only_delta <= 4,
        "expected no per-client idle WS polling: bg={bg_idle_selects} ws={ws_idle_selects}"
    );
    drop(ws_conns);

    select_count.store(0, Ordering::SeqCst);
    let (snap_st1, snap_h1, snap_b1) = raw_http("/api/snapshot".to_string(), None, None).await;
    let snap_200_selects = select_count.load(Ordering::SeqCst);
    assert_eq!(snap_st1, StatusCode::OK);
    let snap_etag = snap_h1
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("snapshot etag")
        .to_string();
    let mut snap_304_selects_sum = 0u64;
    let mut snap_304_us_sum = 0u128;
    let runs = 5usize;
    for _ in 0..runs {
        select_count.store(0, Ordering::SeqCst);
        let t0 = Instant::now();
        let (st, h304, b304) =
            raw_http("/api/snapshot".to_string(), Some(snap_etag.clone()), None).await;
        snap_304_us_sum += t0.elapsed().as_micros();
        snap_304_selects_sum += select_count.load(Ordering::SeqCst);
        assert_eq!(st, StatusCode::NOT_MODIFIED);
        assert!(b304.is_empty());
        assert_eq!(
            h304.get("etag").and_then(|v| v.to_str().ok()),
            Some(snap_etag.as_str())
        );
        let vary = h304
            .get("vary")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        assert!(vary.contains("authorization"));
        assert!(vary.contains("cookie"));
        assert!(vary.contains("accept-encoding"));
        assert!(h304.contains_key("content-security-policy"));
    }
    assert!(
        (snap_304_selects_sum as f64 / runs as f64) < snap_200_selects as f64,
        "304 should run far fewer SELECTs than 200"
    );

    let (snap_gz_st, snap_gz_h, snap_gz_b) =
        raw_http("/api/snapshot".to_string(), None, Some("gzip".to_string())).await;
    assert_eq!(snap_gz_st, StatusCode::OK);
    assert_eq!(
        snap_gz_h
            .get("content-encoding")
            .and_then(|v| v.to_str().ok()),
        Some("gzip")
    );
    assert!(
        snap_gz_h
            .get("vary")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().contains("accept-encoding"))
    );
    assert!(snap_gz_b.len() < snap_b1.len());
    let snap_gz_etag = snap_gz_h
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("gzipped etag")
        .to_string();
    assert!(snap_gz_etag.starts_with("W/"));
    let (cross_st, _, _) = raw_http("/api/snapshot".to_string(), Some(snap_gz_etag), None).await;
    assert_eq!(cross_st, StatusCode::NOT_MODIFIED);

    let (af_st, _, _) = raw_http("/api/af/state".to_string(), None, None).await;
    assert_eq!(af_st, StatusCode::OK);

    let (mut_st, mut_json) = real_request(
        port,
        &Method::POST,
        "/api/projects",
        &json!({ "name": "Opt2", "slug": "opt-3309-b", "path": root.0.join("home") }),
    )
    .await;
    assert!(mut_st.is_success(), "{mut_json}");
    let (after_mut_st, after_mut_h, _) =
        raw_http("/api/snapshot".to_string(), Some(snap_etag.clone()), None).await;
    assert_eq!(after_mut_st, StatusCode::OK);
    assert_ne!(
        after_mut_h.get("etag").and_then(|v| v.to_str().ok()),
        Some(snap_etag.as_str())
    );

    let sess_path = format!("/api/sessions/{sid}/snapshot");
    let (s_st1, s_h1, s_b1) = raw_http(sess_path.clone(), None, None).await;
    assert_eq!(s_st1, StatusCode::OK);
    assert!(!s_h1.contains_key("etag"));
    assert!(
        s_h1.get("cache-control")
            .and_then(|v| v.to_str().ok())
            .is_none_or(|cc| !cc.to_ascii_lowercase().contains("no-store"))
    );

    let (sgz_st, sgz_h, sgz_b) = raw_http(sess_path.clone(), None, Some("gzip".to_string())).await;
    assert_eq!(sgz_st, StatusCode::OK);
    assert!(!sgz_h.contains_key("etag"));
    assert_eq!(
        sgz_h.get("content-encoding").and_then(|v| v.to_str().ok()),
        Some("gzip")
    );
    assert!(sgz_b.len() < s_b1.len());

    let detail_path = format!("/api/sessions/{sid}");
    let (d_st1, d_h1, _) = raw_http(detail_path.clone(), None, Some("gzip".to_string())).await;
    assert_eq!(d_st1, StatusCode::OK);
    let d_etag = d_h1
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("detail strong etag")
        .to_string();
    assert!(!d_etag.starts_with("W/"));
    assert!(!d_h1.contains_key("content-encoding"));
    let (d_st2, d_h2, d_b2) = raw_http(detail_path, Some(d_etag.clone()), None).await;
    assert_eq!(d_st2, StatusCode::NOT_MODIFIED);
    assert!(d_b2.is_empty());
    assert_eq!(
        d_h2.get("etag").and_then(|v| v.to_str().ok()),
        Some(d_etag.as_str())
    );

    let (health_st, health_h, health_b) =
        raw_http("/api/health".to_string(), None, Some("gzip".to_string())).await;
    assert_eq!(health_st, StatusCode::OK);
    assert!(health_b.len() < 1024);
    assert!(!health_h.contains_key("content-encoding"));

    let etag_cache = crate::event_hub::SnapshotEtagCache::default();
    let cache_key = [7u8; 32];
    etag_cache.insert(crate::event_hub::CachedSnapshotEtag {
        rev_key: cache_key,
        etag_opaque: "deadbeef".to_string(),
        locale: "en",
        expires_at_ms: Some(1_000),
        cli_fp_digest: "fp-a".to_string(),
        provider_accounts: Vec::new(),
    });
    assert!(etag_cache.lookup(&cache_key, 999).is_some());
    assert!(etag_cache.lookup(&cache_key, 1_000).is_none());

    println!(
        "AFTER_R2_3309 bg_only_2s_selects={bg_idle_selects} ws_idle_2s_n5_selects={ws_idle_selects} ws_only_delta={ws_only_delta} snap_200_selects={snap_200_selects} snap_200_bytes={} snap_304_avg_selects={:.1} snap_304_avg_us={:.1} snap_gz_bytes={} sess_snap_200_bytes={} sess_snap_gz_bytes={}",
        snap_b1.len(),
        snap_304_selects_sum as f64 / runs as f64,
        snap_304_us_sum as f64 / runs as f64,
        snap_gz_b.len(),
        s_b1.len(),
        sgz_b.len(),
    );

    db.set_test_select_counter(None).expect("clear counter");
    server.shutdown().await;
}

#[tokio::test]
async fn phase2_10wh_snapshot_fast_304_gzip_inbox_revision_and_settings_projects_weak_etag() {
    use http_body_util::{BodyExt, Full};
    use hyper::Request;
    use hyper_util::rt::TokioIo;
    use tokio::net::TcpStream;

    use crate::qa_browser::png_diff::inflate_raw_deflate;

    let root = TempRoot(std::env::temp_dir().join(format!(
        "af-phase2-10wh-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    )));
    let data_dir = root.0.join("data");
    for dir in ["home", "data", "discovery-home", "discovery-bin"] {
        std::fs::create_dir_all(root.0.join(dir)).expect("mkdir");
    }
    let config = crate::config::Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: REAL_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: root.0.join("home"),
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.0.0-test".to_string(),
        instance_id: "phase2-10wh".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: crate::config::HostMode::Normal,
        resume_cmd: None,
    };
    let server = crate::server::spawn_server_with_isolated_discovery(
        config,
        root.0.join("discovery-home"),
        root.0.join("discovery-bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = server.local_addr.port();
    let db = server.test_db().expect("db");

    let raw_http = |method: Method,
                    uri: String,
                    inm: Option<String>,
                    accept_enc: Option<String>,
                    json_body: Option<Value>| async move {
        let stream = TcpStream::connect(("127.0.0.1", port))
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
            .uri(uri)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {REAL_TOKEN}"));
        if let Some(v) = inm {
            builder = builder.header("if-none-match", v);
        }
        if let Some(v) = accept_enc {
            builder = builder.header("accept-encoding", v);
        }
        let body_bytes = match json_body {
            Some(v) => {
                builder = builder.header("content-type", "application/json");
                bytes::Bytes::from(serde_json::to_vec(&v).expect("json"))
            }
            None => bytes::Bytes::new(),
        };
        let req = builder.body(Full::new(body_bytes)).expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let headers = resp.headers().clone();
        let body = resp.into_body().collect().await.expect("body").to_bytes();
        (status, headers, body)
    };

    let (p_st, p_val) = real_request(
        port,
        &Method::POST,
        "/api/projects",
        &json!({ "name": "P1", "slug": "p1", "path": root.0.join("data") }),
    )
    .await;
    assert!(p_st.is_success(), "{p_val}");
    let project_id = p_val["project"]["id"].as_str().expect("project id");
    let (sess, _) = db
        .create_session(
            &json!({
                "projectId": project_id,
                "title": "Cache session",
                "provider": "codex",
                "cwd": root.0.join("data").to_string_lossy().to_string(),
            }),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("session");
    let mut prev_caps: Option<Value> = None;
    for _ in 0..40 {
        let (st, _, body) =
            raw_http(Method::GET, "/api/snapshot".to_string(), None, None, None).await;
        assert_eq!(st, StatusCode::OK);
        let parsed: Value = serde_json::from_slice(&body).expect("snapshot json");
        let caps = parsed["capabilities"].clone();
        if prev_caps.as_ref() == Some(&caps) {
            break;
        }
        prev_caps = Some(caps);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let appended = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "hello" }),
            af_desk_db::write_sessions::TurnOrigin::Owner,
        )
        .expect("append");
    db.complete_session_turn(
        &sess.id,
        appended["threadId"].as_str().expect("thread"),
        appended["turnId"].as_str().expect("turn"),
        &"compressible-snapshot-body-".repeat(60),
        None,
        None,
    )
    .expect("complete");

    let select_count = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    db.set_test_select_counter(Some(std::sync::Arc::clone(&select_count)))
        .expect("counter");

    select_count.store(0, std::sync::atomic::Ordering::SeqCst);
    let (s1, h1, b1) = raw_http(Method::GET, "/api/snapshot".to_string(), None, None, None).await;
    let miss_selects = select_count.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(s1, StatusCode::OK);
    let snap_etag = h1["etag"].to_str().expect("etag").to_string();
    assert!(snap_etag.starts_with("W/"));
    assert_eq!(h1["cache-control"], "no-cache");
    assert!(h1.contains_key("content-security-policy"));
    let j1: Value = serde_json::from_slice(&b1).expect("snap1 json");
    let rev1 = j1["afInboxVersion"]["revision"].as_u64().expect("rev1");

    let (s2, h2, b2) = raw_http(Method::GET, "/api/snapshot".to_string(), None, None, None).await;
    assert_eq!(s2, StatusCode::OK);
    assert_eq!(h2["etag"], snap_etag.as_str());
    let j2: Value = serde_json::from_slice(&b2).expect("snap2 json");
    let rev2 = j2["afInboxVersion"]["revision"].as_u64().expect("rev2");
    assert!(rev2 > rev1, "rev1={rev1} rev2={rev2}");

    select_count.store(0, std::sync::atomic::Ordering::SeqCst);
    let (s304, h304, b304) = raw_http(
        Method::GET,
        "/api/snapshot".to_string(),
        Some(snap_etag.clone()),
        Some("gzip".to_string()),
        None,
    )
    .await;
    let fast_304_selects = select_count.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(s304, StatusCode::NOT_MODIFIED);
    assert!(b304.is_empty());
    assert_eq!(h304["etag"], snap_etag.as_str());
    assert_eq!(h304["cache-control"], "no-cache");
    assert!(h304.contains_key("content-security-policy"));
    let snap_304_vary = h304["vary"].to_str().unwrap_or("").to_ascii_lowercase();
    assert!(snap_304_vary.contains("authorization"));
    assert!(snap_304_vary.contains("cookie"));
    assert!(snap_304_vary.contains("accept-encoding"));
    assert!(
        fast_304_selects < miss_selects,
        "miss={miss_selects} fast_304={fast_304_selects}"
    );

    let (sg1, hg1, bg1) = raw_http(
        Method::GET,
        "/api/snapshot".to_string(),
        None,
        Some("gzip".to_string()),
        None,
    )
    .await;
    assert_eq!(sg1, StatusCode::OK);
    assert_eq!(hg1.get_all("content-encoding").iter().count(), 1);
    assert_eq!(hg1["content-encoding"], "gzip");
    assert_eq!(hg1["etag"], snap_etag.as_str());
    assert_eq!(hg1["cache-control"], "no-cache");
    assert!(
        hg1["vary"]
            .to_str()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("accept-encoding")
    );
    assert!(hg1.contains_key("content-security-policy"));
    let inflated1 = inflate_raw_deflate(&bg1[10..bg1.len() - 8], b1.len() + 256).expect("inflate1");
    let jg1: Value = serde_json::from_slice(&inflated1).expect("snap gz1 json");
    let rev_gz1 = jg1["afInboxVersion"]["revision"].as_u64().expect("rev_gz1");
    assert!(rev_gz1 > rev2, "rev2={rev2} rev_gz1={rev_gz1}");

    let (sg2, hg2, bg2) = raw_http(
        Method::GET,
        "/api/snapshot".to_string(),
        None,
        Some("gzip".to_string()),
        None,
    )
    .await;
    assert_eq!(sg2, StatusCode::OK);
    assert_eq!(hg2["content-encoding"], "gzip");
    assert_eq!(hg2["etag"], snap_etag.as_str());
    let inflated2 = inflate_raw_deflate(&bg2[10..bg2.len() - 8], b1.len() + 256).expect("inflate2");
    let jg2: Value = serde_json::from_slice(&inflated2).expect("snap gz2 json");
    let rev_gz2 = jg2["afInboxVersion"]["revision"].as_u64().expect("rev_gz2");
    assert!(rev_gz2 > rev_gz1, "rev_gz1={rev_gz1} rev_gz2={rev_gz2}");

    let (st_set1, h_set1, b_set1) =
        raw_http(Method::GET, "/api/settings".to_string(), None, None, None).await;
    assert_eq!(st_set1, StatusCode::OK);
    let set_etag = h_set1["etag"].to_str().expect("settings etag").to_string();
    assert!(set_etag.starts_with("W/"));
    assert_eq!(h_set1["cache-control"], "no-cache");
    assert!(h_set1.contains_key("content-security-policy"));
    let set_vary = h_set1["vary"].to_str().unwrap_or("").to_ascii_lowercase();
    assert!(set_vary.contains("authorization"));
    assert!(set_vary.contains("cookie"));
    assert!(set_vary.contains("accept-encoding"));

    let (st_set_304, h_set_304, b_set_304) = raw_http(
        Method::GET,
        "/api/settings".to_string(),
        Some(set_etag.clone()),
        Some("gzip".to_string()),
        None,
    )
    .await;
    assert_eq!(st_set_304, StatusCode::NOT_MODIFIED);
    assert!(b_set_304.is_empty());
    assert_eq!(h_set_304["etag"], set_etag.as_str());
    assert_eq!(h_set_304["cache-control"], "no-cache");
    let set_304_vary = h_set_304["vary"]
        .to_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    assert!(set_304_vary.contains("accept-encoding"));

    let (st_patch, _, _) = raw_http(
        Method::PATCH,
        "/api/settings".to_string(),
        None,
        None,
        Some(json!({ "theme": "dark" })),
    )
    .await;
    assert_eq!(st_patch, StatusCode::OK);
    let (st_set2, h_set2, b_set2) = raw_http(
        Method::GET,
        "/api/settings".to_string(),
        Some(set_etag.clone()),
        None,
        None,
    )
    .await;
    assert_eq!(st_set2, StatusCode::OK);
    assert_ne!(h_set2["etag"].to_str().unwrap_or(""), set_etag.as_str());
    assert_ne!(b_set2, b_set1);

    let (st_snap_after_set, h_snap_after_set, _) = raw_http(
        Method::GET,
        "/api/snapshot".to_string(),
        Some(snap_etag.clone()),
        None,
        None,
    )
    .await;
    assert_eq!(st_snap_after_set, StatusCode::OK);
    assert_ne!(
        h_snap_after_set["etag"].to_str().unwrap_or(""),
        snap_etag.as_str()
    );

    let (st_proj1, h_proj1, b_proj1) =
        raw_http(Method::GET, "/api/projects".to_string(), None, None, None).await;
    assert_eq!(st_proj1, StatusCode::OK);
    let proj_etag = h_proj1["etag"].to_str().expect("projects etag").to_string();
    assert!(proj_etag.starts_with("W/"));
    assert_eq!(h_proj1["cache-control"], "no-cache");
    assert!(h_proj1.contains_key("content-security-policy"));
    let proj_vary = h_proj1["vary"].to_str().unwrap_or("").to_ascii_lowercase();
    assert!(proj_vary.contains("authorization"));
    assert!(proj_vary.contains("cookie"));
    assert!(proj_vary.contains("accept-encoding"));

    let (st_proj_304, h_proj_304, b_proj_304) = raw_http(
        Method::GET,
        "/api/projects".to_string(),
        Some(proj_etag.clone()),
        Some("gzip".to_string()),
        None,
    )
    .await;
    assert_eq!(st_proj_304, StatusCode::NOT_MODIFIED);
    assert!(b_proj_304.is_empty());
    assert_eq!(h_proj_304["etag"], proj_etag.as_str());
    assert_eq!(h_proj_304["cache-control"], "no-cache");
    assert!(
        h_proj_304["vary"]
            .to_str()
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("accept-encoding")
    );

    let (st_proj_create, _, _) = raw_http(
        Method::POST,
        "/api/projects".to_string(),
        None,
        None,
        Some(json!({ "name": "P2", "slug": "p2", "path": root.0.join("home") })),
    )
    .await;
    assert!(st_proj_create.is_success());
    let (st_proj2, h_proj2, b_proj2) = raw_http(
        Method::GET,
        "/api/projects".to_string(),
        Some(proj_etag.clone()),
        None,
        None,
    )
    .await;
    assert_eq!(st_proj2, StatusCode::OK);
    assert_ne!(h_proj2["etag"].to_str().unwrap_or(""), proj_etag.as_str());
    assert_ne!(b_proj2, b_proj1);

    db.set_test_select_counter(None).expect("clear counter");
    server.shutdown().await;
}

#[tokio::test]
async fn issue_3309_ws_hub_idle_has_zero_sqlite_selects_and_delivers_mutations() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use futures_util::StreamExt;
    use tokio::net::TcpListener;
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::Message;

    let db = Arc::new(
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
    );
    let realtime = Arc::new(crate::event_hub::Batch4State::default());
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let db_srv = Arc::clone(&db);
    let rt_srv = Arc::clone(&realtime);
    let srv_task = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept");
        let io = hyper_util::rt::TokioIo::new(stream);
        let svc = hyper::service::service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
            let db_req = Arc::clone(&db_srv);
            let rt_req = Arc::clone(&rt_srv);
            async move {
                let key = req
                    .headers()
                    .get("sec-websocket-key")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let accept =
                    tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes());
                let on_upgrade = hyper::upgrade::on(req);
                tokio::spawn(async move {
                    if let Ok(upgraded) = on_upgrade.await {
                        let mut ws = tokio_tungstenite::WebSocketStream::from_raw_socket(
                            hyper_util::rt::TokioIo::new(upgraded),
                            tokio_tungstenite::tungstenite::protocol::Role::Server,
                            None,
                        )
                        .await;
                        crate::features::realtime::ws_hub::serve_socket(
                            "/ws".to_string(),
                            &mut ws,
                            db_req,
                            rt_req,
                            "0.0.0-test".to_string(),
                            None,
                            crate::features::realtime::ws_hub::SocketContext {
                                data_dir: None,
                                personal: None,
                                subagent_control: None,
                                project_scope:
                                    crate::approved_recall::RecallProjectScope::Unrestricted,
                                viewer: crate::mobile_project_scope::WsEventViewer {
                                    owner: true,
                                    mobile_readonly: false,
                                },
                            },
                        )
                        .await;
                    }
                });
                Ok::<_, std::convert::Infallible>(
                    hyper::Response::builder()
                        .status(StatusCode::SWITCHING_PROTOCOLS)
                        .header("upgrade", "websocket")
                        .header("connection", "Upgrade")
                        .header("sec-websocket-accept", accept)
                        .body(http_body_util::Full::new(bytes::Bytes::new()))
                        .expect("upgrade resp"),
                )
            }
        });
        let _ = hyper::server::conn::http1::Builder::new()
            .serve_connection(io, svc)
            .with_upgrades()
            .await;
    });

    let (mut client, _) = connect_async(format!("ws://{addr}/ws"))
        .await
        .expect("ws connect");
    let hello = client.next().await.expect("hello").expect("ok");
    let Message::Text(hello_txt) = hello else {
        panic!("expected hello text");
    };
    let hello_json: Value = serde_json::from_str(&hello_txt).expect("hello json");
    assert_eq!(hello_json["type"], "hello");

    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    crate::event_hub::start_db_event_watcher(Arc::clone(&db), Arc::clone(&realtime), stop_rx)
        .await
        .expect("start db event watcher");
    tokio::time::sleep(Duration::from_millis(50)).await;

    let select_count = Arc::new(AtomicU64::new(0));
    db.set_test_select_counter(Some(Arc::clone(&select_count)))
        .expect("counter");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(select_count.load(Ordering::SeqCst), 0);

    db.append_event(None, "providers.updated", &json!({ "ok": true }))
        .expect("append");
    let pushed = tokio::time::timeout(Duration::from_secs(2), client.next())
        .await
        .expect("direct watcher event timeout")
        .expect("frame")
        .expect("ok");
    let Message::Text(ev_txt) = pushed else {
        panic!("expected event text");
    };
    let ev_json: Value = serde_json::from_str(&ev_txt).expect("event json");
    assert_eq!(ev_json["type"], "events");
    assert_eq!(ev_json["events"][0]["type"], "providers.updated");

    let _ = stop_tx.send(true);
    db.set_test_select_counter(None).expect("clear");
    drop(client);
    srv_task.abort();
}
