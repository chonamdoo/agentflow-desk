use std::fs;
use std::path::Path;
use std::process::Command;

use af_desk_db::DeskDb;
use af_desk_db::conversation_recall::RecallAuditEntry;
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

use crate::batch1_context::Batch1Context;
use crate::config::{Config, HostMode};
use crate::conversation_recall::{
    OwnerTranscriptSearchRequest, handle_get_item_source, handle_list_recall_audit,
    handle_owner_transcript_search,
};
use crate::policy_shadow::login_guard_consts::{ALLOWED_PATHS, CANARY, DENIED_LOGIN_PATHS};
use crate::policy_shadow::registered_provider_home_env_vars;
use crate::server::spawn_server;

#[tokio::test]
async fn revalidation_failure_terminates_owner_search_audit_and_source_with_401_before_db_access() {
    let db = std::sync::Arc::new(
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
    );
    let (proj_a, _) = db
        .create_project(&json!({
            "name": "B2 Search A",
            "slug": "b2-search-a",
            "path": "/tmp/af-b2-search-a"
        }))
        .expect("proj a");
    let (proj_b, _) = db
        .create_project(&json!({
            "name": "B2 Search B",
            "slug": "b2-search-b",
            "path": "/tmp/af-b2-search-b"
        }))
        .expect("proj b");
    let (sess_a, _) = db
        .create_session(
            &json!({
                "projectId": proj_a.id,
                "role": "agent",
                "provider": "claude",
                "cwd": "/tmp/af-b2-search-a"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("sess a");
    let (sess_b, _) = db
        .create_session(
            &json!({
                "projectId": proj_b.id,
                "role": "agent",
                "provider": "claude",
                "cwd": "/tmp/af-b2-search-b"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("sess b");
    let text_a = "SYNTH_B2_SHARED_NEEDLE project A owner note";
    let text_b = "SYNTH_B2_SHARED_NEEDLE project B secret note";
    let turn_a = db
        .append_session_turn_message(
            &sess_a.id,
            "messages",
            &json!({ "text": text_a }),
            af_desk_db::write_sessions::TurnOrigin::Owner,
        )
        .expect("turn a");
    let turn_b = db
        .append_session_turn_message(
            &sess_b.id,
            "messages",
            &json!({ "text": text_b }),
            af_desk_db::write_sessions::TurnOrigin::Owner,
        )
        .expect("turn b");
    let item_b = turn_b["itemId"].as_str().expect("item b").to_string();
    let _ = turn_a;

    let mut unscoped_deny = RecallAuditEntry::new(
        "desktop_owner:local-human",
        "one_shot_quote",
        "deny",
        Some("invalid_request".to_string()),
    );
    unscoped_deny.client_message_id = Some("cmid-b2-r6-secret".to_string());
    db.record_recall_audit(&unscoped_deny).expect("seed audit");
    let audits_before = db.list_recall_audit(50).expect("audit").len();

    let host_state = crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
    let settings = json!({ "sessions": { "conversationQuote": true } });
    let b2_state = std::sync::Arc::new(crate::batch2_state::Batch2State::default());

    for (actor, bearer) in [
        ("mobile:standard", None),
        ("mobile:standard", Some("cds_revoked_r6")),
        ("mobile:readonly", Some("cds_revoked_r6")),
    ] {
        let b2_ctx = crate::routes_batch2::Batch2Context {
            db: &db,
            state: &b2_state,
            server_state: None,
            tailscale_serve: None,
            ssh_attach: None,
            ingress_mode: &crate::auth::IngressMode::Local,
            attach_session: None,
            actor,
            origin: None,
            peer_ip: None,
            bearer_token: bearer,
            tailscale_ingress_host: None,
            tailscale_authenticated: false,
            data_dir: Path::new("."),
            host_state: &host_state,
            model_discovery: None,
            install_token: "",
            version: "test",
            port: 0,
            csp_host: None,
            skip_csp: true,
            raw_query: Some("limit=50"),
            content_type: None,
            body: &[],
        };
        let mut ctx = b2_ctx.as_batch1();
        ctx.capability_probe = crate::capability::ProbeCtx::default().with_settings(&settings);
        assert_eq!(
            ctx.recall_scope
                .as_ref()
                .expect_err("revalidation failure must remain 401")
                .status,
            StatusCode::UNAUTHORIZED
        );

        let search_resp = handle_owner_transcript_search(
            &ctx,
            OwnerTranscriptSearchRequest {
                query_text: "SYNTH_B2_SHARED_NEEDLE".to_string(),
                project_id: None,
                session_id: None,
                role: None,
                exclude_archived: false,
                limit: 10,
                cursor: None,
            },
        )
        .await;
        assert_eq!(search_resp.status(), StatusCode::UNAUTHORIZED);
        let search_bytes = search_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let search_body = String::from_utf8_lossy(&search_bytes);
        assert!(search_body.contains("unauthorized"), "{search_body}");
        assert!(
            !search_body.contains("SYNTH_B2_SHARED_NEEDLE"),
            "{search_body}"
        );

        let audit_resp = handle_list_recall_audit(&ctx).await;
        assert_eq!(audit_resp.status(), StatusCode::UNAUTHORIZED);
        let audit_bytes = audit_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let audit_body = String::from_utf8_lossy(&audit_bytes);
        assert!(audit_body.contains("unauthorized"), "{audit_body}");
        assert!(!audit_body.contains("cmid-b2-r6-secret"), "{audit_body}");

        let source_resp = handle_get_item_source(&sess_b.id, &item_b, &ctx).await;
        assert_eq!(source_resp.status(), StatusCode::UNAUTHORIZED);
        let source_bytes = source_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let source_body = String::from_utf8_lossy(&source_bytes);
        assert!(source_body.contains("unauthorized"), "{source_body}");
        assert!(!source_body.contains(text_b), "{source_body}");
    }

    let scoped_ctx = Batch1Context {
        grant: af_policy::ElevationGrant::Absent,
        actor: "mobile:standard",
        db: &db,
        af_attach: None,
        data_dir: Path::new("."),
        version: "test",
        started_at: std::time::Instant::now(),
        host_state: &host_state,
        model_discovery: None,
        usage_cache: None,
        csp_host: None,
        skip_csp: true,
        host_mode: crate::config::HostMode::Normal,
        raw_query: None,
        capability_probe: crate::capability::ProbeCtx::default().with_settings(&settings),
        recall_scope: Ok(crate::approved_recall::RecallProjectScope::Projects(vec![
            proj_a.id.clone(),
        ])),
        subagent_control: None,
    };
    let scoped_search = handle_owner_transcript_search(
        &scoped_ctx,
        OwnerTranscriptSearchRequest {
            query_text: "SYNTH_B2_SHARED_NEEDLE".to_string(),
            project_id: None,
            session_id: None,
            role: None,
            exclude_archived: false,
            limit: 10,
            cursor: None,
        },
    )
    .await;
    assert_eq!(scoped_search.status(), StatusCode::OK);
    let scoped_bytes = scoped_search
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let scoped_body = String::from_utf8_lossy(&scoped_bytes);
    assert!(
        scoped_body.contains("project A owner note"),
        "{scoped_body}"
    );
    assert!(
        !scoped_body.contains("project B secret note"),
        "{scoped_body}"
    );

    let cross_source = handle_get_item_source(&sess_b.id, &item_b, &scoped_ctx).await;
    assert_eq!(cross_source.status(), StatusCode::FORBIDDEN);

    assert_eq!(
        db.list_recall_audit(50).expect("audit").len(),
        audits_before
    );
}

const CHILD_ROOT_ENV: &str = "AF_LOGIN_GUARD_CHILD_ROOT";
const CHILD_FINISHED_FILE: &str = "child-finished";
const TOKEN: &str = "login-guard-token-0123456789abcdef";
const BOT_ID: &str = "login-guard";

async fn call(port: u16, method: Method, path: &str, body: Option<Value>) -> (StatusCode, String) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body.map(|v| v.to_string()).unwrap_or_default();
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let response = sender.send_request(request).await.expect("send request");
    let status = response.status();
    let raw = response
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, String::from_utf8_lossy(&raw).into_owned())
}

async fn run_file_step(port: u16, index: usize, rel: &str) -> String {
    let workflow_id = format!("login-guard-{index}");
    let (status, created) = call(
        port,
        Method::POST,
        &format!("/api/bots/{BOT_ID}/workflows"),
        Some(json!({
            "workflowId": workflow_id,
            "name": workflow_id,
            "enabled": true,
            "steps": [{
                "stepName": "write",
                "kind": "file",
                "mode": "write",
                "relPath": format!("home/{rel}"),
                "contentFromStateKey": "body",
                "outputKey": "out"
            }]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{rel}: {created}");
    let (_, run) = call(
        port,
        Method::POST,
        &format!("/api/bots/{BOT_ID}/workflows/{workflow_id}/run"),
        Some(json!({ "initialState": { "body": CANARY } })),
    )
    .await;
    run
}

fn count_canary_files(dir: &Path) -> usize {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => count_canary_files(&entry.path()),
            Ok(kind) if kind.is_file() => {
                usize::from(fs::read(entry.path()).is_ok_and(|text| text == CANARY.as_bytes()))
            }
            _ => 0,
        })
        .sum()
}

async fn probe_config_api(port: u16, repo: &Path) {
    let (status, project) = call(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "id": "login-guard", "name": "Login Guard", "path": repo })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    for name in [
        ".credentials.json",
        "auth.json",
        "synthetic-login.json",
        "synthetic-store.json",
        "notes.md",
    ] {
        let expected = if name == "notes.md" {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        };
        fs::write(repo.join(name), CANARY).expect("seed file");
        let (status, read) = call(
            port,
            Method::GET,
            &format!("/api/agent-config/file?root=project&projectId=login-guard&path={name}"),
            None,
        )
        .await;
        assert_eq!(status, expected, "{name}: {read}");
        assert_eq!(read.contains(CANARY), expected == StatusCode::OK, "{name}");
        for endpoint in ["/api/agent-config/file", "/api/files"] {
            fs::write(repo.join(name), CANARY).expect("seed file");
            let (status, written) = call(
                port,
                Method::PUT,
                endpoint,
                Some(json!({
                    "root": "project",
                    "projectId": "login-guard",
                    "path": name,
                    "content": "overwritten"
                })),
            )
            .await;
            assert_eq!(status, expected, "{endpoint} {name}: {written}");
            assert_eq!(
                fs::read_to_string(repo.join(name)).expect("read file") == CANARY,
                expected == StatusCode::FORBIDDEN,
                "{endpoint} {name}"
            );
        }
    }
}

async fn probe_running_server(root: &Path) {
    let home = Path::new(&std::env::var("HOME").expect("HOME")).to_path_buf();
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir repo");
    let server = spawn_server(
        Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: TOKEN.to_string(),
            version: "0.0.0-login-guard".to_string(),
            host_mode: HostMode::Normal,
            headless_host: true,
            instance_id: "login-guard".to_string(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: root.join("lock"),
            data_dir: Some(root.join("data")),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        },
        None,
    )
    .await
    .expect("spawn server");
    let port = server.port();

    let (status, bot) = call(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": BOT_ID,
            "slug": BOT_ID,
            "displayName": "Login Guard",
            "agentHarness": "claude"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{bot}");

    for (index, rel) in DENIED_LOGIN_PATHS.iter().enumerate() {
        let run = run_file_step(port, index, rel).await;
        assert!(run.contains("E_WF_UNSAFE_PATH"), "{rel}: {run}");
    }
    assert_eq!(count_canary_files(&home), 0);
    for (index, rel) in ALLOWED_PATHS.iter().enumerate() {
        let run = run_file_step(port, DENIED_LOGIN_PATHS.len() + index, rel).await;
        assert!(run.contains("SUCCEEDED"), "{rel}: {run}");
        assert_eq!(count_canary_files(&home), index + 1, "{rel}");
    }

    probe_config_api(port, &repo).await;
    server.shutdown().await;
}

#[test]
fn running_server_guards_every_provider_login_path() {
    if let Some(root) = std::env::var_os(CHILD_ROOT_ENV) {
        tokio::runtime::Runtime::new()
            .expect("runtime")
            .block_on(probe_running_server(Path::new(&root)));
        fs::write(Path::new(&root).join(CHILD_FINISHED_FILE), "").expect("mark finished");
        return;
    }
    let root = std::env::temp_dir().join(format!("af-login-guard-{}", uuid::Uuid::new_v4()));
    let home = root.join("data/bots").join(BOT_ID).join("workspace/home");
    fs::create_dir_all(&home).expect("mkdir home");
    fs::create_dir_all(root.join("lock")).expect("mkdir lock");
    let mut child = Command::new(std::env::current_exe().expect("test binary"));
    child
        .args([
            "--exact",
            "cross_layer_tests::sessions::running_server_guards_every_provider_login_path",
            "--nocapture",
        ])
        .env(CHILD_ROOT_ENV, &root)
        .env("HOME", &home);
    for (key, _) in registered_provider_home_env_vars() {
        child.env_remove(key);
    }
    let output = child.output().expect("run child");
    let finished = root.join(CHILD_FINISHED_FILE).is_file();
    let _ = fs::remove_dir_all(&root);
    assert!(
        output.status.success() && finished,
        "finished={finished} {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
