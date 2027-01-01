use std::fs;
use std::path::{Path, PathBuf};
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
use crate::providers::{ReadOnlySupport, SupportedProvider};
use crate::server::{RunningServer, spawn_server};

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
        work_tasks: None,
        session: None,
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

async fn start_session(port: u16, cwd: &Path) -> (StatusCode, Value) {
    let (status, body) = call(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "model": "claude-sonnet-4-6",
            "text": "login guard",
            "cwd": cwd
        })),
    )
    .await;
    let error = serde_json::from_str::<Value>(&body)
        .map(|value| value["error"].clone())
        .unwrap_or_default();
    (status, error)
}

#[cfg(target_os = "macos")]
async fn probe_hidden_folder(port: u16, repo: &Path) {
    let hidden = spelled_by_inode(repo);
    let (status, error) = start_session(port, &hidden).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
    assert_eq!(error["code"], "protected_path");
    assert_eq!(
        error["message"],
        crate::policy_shadow::stop_deny_message(
            af_protocol::policy::PolicyDenyReason::ProtectedPath
        )
    );
    let (status, project) = call(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "id": "hidden", "name": "hidden", "path": hidden })),
    )
    .await;
    assert!(status.is_success(), "{project}");
    let (status, written) = call(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "project",
            "projectId": "hidden",
            "path": "notes.md",
            "content": "hidden"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{written}");
    assert!(
        written.contains("forbidden_file") && written.contains("실제 위치를 확인할 수 없어요"),
        "{written}"
    );
}

async fn probe_lost_settings_folder(port: u16, home: &Path) {
    let folder = home.join(".codex");
    let _ = fs::remove_dir_all(&folder);
    std::os::unix::fs::symlink(&folder, &folder).expect("self link");
    for (endpoint, refusal) in [
        (
            "/api/agent-config/file",
            "Credential or daemon state files cannot be modified",
        ),
        (
            "/api/files",
            "Writing protected or credential files is not allowed",
        ),
    ] {
        let (status, written) = call(
            port,
            Method::PUT,
            endpoint,
            Some(json!({ "root": "codex", "path": "notes.md", "content": "lost" })),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{endpoint}: {written}");
        let written: Value = serde_json::from_str(&written).expect("error json");
        assert_eq!(
            (&written["error"]["code"], &written["error"]["message"]),
            (&json!("forbidden_file"), &json!(refusal)),
            "{endpoint}"
        );
    }
}

async fn probe_spelled_folders(port: u16, home: &Path, root: &Path) {
    let home = fs::canonicalize(home).expect("canonicalize home");
    let root = fs::canonicalize(root).expect("canonicalize root");
    let home_rel = home.strip_prefix(&root).expect("home under root");
    for rel in [".claude", ".codex", ".synthetic"] {
        fs::create_dir_all(home.join(rel)).expect("mkdir login dir");
        for cwd in every_spelling(&home.join(rel)) {
            let (status, error) = start_session(port, &cwd).await;
            assert_eq!(
                (status, &error["code"]),
                (StatusCode::FORBIDDEN, &json!("protected_path")),
                "{}",
                cwd.display()
            );
        }
    }
    for (index, spelled_root) in every_spelling(&root).iter().enumerate() {
        let id = format!("spelled-{index}");
        let (status, project) = call(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "id": id, "name": id, "path": spelled_root })),
        )
        .await;
        assert!(status.is_success(), "{project}");
        let project: Value = serde_json::from_str(&project).expect("project json");
        let project_id = project["project"]["id"].as_str().expect("project id");
        let plain = if fs::canonicalize(spelled_root).is_ok() {
            StatusCode::OK
        } else {
            StatusCode::BAD_REQUEST
        };
        for (rel, expected) in [
            (home_rel.join("repo/notes.md"), plain),
            (PathBuf::from("data/vault/a.md"), StatusCode::FORBIDDEN),
            (home_rel.join(".codex/a.md"), StatusCode::FORBIDDEN),
            (home_rel.join(".synthetic/a.md"), StatusCode::FORBIDDEN),
        ] {
            let (status, written) = call(
                port,
                Method::PUT,
                "/api/agent-config/file",
                Some(json!({
                    "root": "project",
                    "projectId": project_id,
                    "path": rel,
                    "content": "spelled"
                })),
            )
            .await;
            assert_eq!(
                status,
                expected,
                "{} {}: {written}",
                spelled_root.display(),
                rel.display()
            );
        }
    }
}

async fn probe_lost_project_folder(port: u16, root: &Path) {
    let lost = root.join("lost-loop");
    std::os::unix::fs::symlink(&lost, &lost).expect("self link");
    let (status, project) = call(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "id": "lost", "name": "lost", "path": lost.join("app") })),
    )
    .await;
    assert!(status.is_success(), "{project}");
    let project: Value = serde_json::from_str(&project).expect("project json");
    let (status, written) = call(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "agentflow",
            "projectId": project["project"]["id"],
            "path": "INSTRUCTIONS.md",
            "content": "lost"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{written}");
    assert!(
        written.contains("forbidden_file") && written.contains("실제 위치를 확인할 수 없어요"),
        "{written}"
    );
}

async fn probe_linked_login_folder(port: u16, home: &Path, root: &Path) {
    let config = home.join(".config");
    fs::create_dir_all(&config).expect("mkdir config");
    let linked = root.join("linked-store");
    for (name, expected) in [
        ("linked-store", StatusCode::FORBIDDEN),
        ("linked-store-notes", StatusCode::OK),
    ] {
        let folder = root.join(name);
        fs::create_dir_all(&folder).expect("mkdir folder");
        if folder == linked {
            std::os::unix::fs::symlink(&linked, config.join("synthetic")).expect("symlink store");
        }
        let (status, project) = call(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "id": name, "name": name, "path": folder })),
        )
        .await;
        assert!(status.is_success(), "{project}");
        let (status, written) = call(
            port,
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "project",
                "projectId": name,
                "path": "notes.md",
                "content": "linked"
            })),
        )
        .await;
        assert_eq!(status, expected, "{name}: {written}");
        assert_eq!(
            folder.join("notes.md").exists(),
            expected == StatusCode::OK,
            "{name}"
        );
    }
    let (status, error) = start_session(port, &linked).await;
    assert_eq!(
        (status, &error["code"]),
        (StatusCode::FORBIDDEN, &json!("protected_path"))
    );
}

async fn spawn_guarded_server(root: &Path) -> RunningServer {
    spawn_server(
        Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: TOKEN.to_string(),
            version: "0.0.0-login-guard".to_string(),
            host_mode: HostMode::Normal,
            headless_host: true,
            enable_ssh_attach: false,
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
    .expect("spawn server")
}

async fn probe_running_server(root: &Path) {
    let home = Path::new(&std::env::var("HOME").expect("HOME")).to_path_buf();
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir repo");
    let server = spawn_guarded_server(root).await;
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
    probe_linked_login_folder(port, &home, root).await;
    #[cfg(target_os = "macos")]
    probe_hidden_folder(port, &repo).await;
    probe_lost_settings_folder(port, &home).await;
    probe_lost_project_folder(port, root).await;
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
            "tests::sessions::running_server_guards_every_provider_login_path",
            "--nocapture",
        ])
        .env(CHILD_ROOT_ENV, &root)
        .env("AFDESK_TEST_PROVIDER_BIN", "/usr/bin/true")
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

const PROFILE_ENV_ROOT: &str = "AF_LOGIN_GUARD_PROFILE_ENV_ROOT";
const PROFILE_ENV_KEY: &str = "AF_LOGIN_GUARD_PROFILE_ENV_KEY";

fn resolved_folder(path: &Path) -> PathBuf {
    fs::canonicalize(path).expect("canonicalize folder")
}

#[cfg(target_os = "macos")]
fn other_spellings(path: &Path) -> Vec<PathBuf> {
    [
        "/System/Volumes/Data",
        "/system/volumes/data",
        "/.nofollow",
        "/.resolve/1",
        "/.nofollow/System/Volumes/Data",
    ]
    .map(|prefix| PathBuf::from(format!("{prefix}{}", path.display())))
    .to_vec()
}

#[cfg(not(target_os = "macos"))]
fn other_spellings(_path: &Path) -> Vec<PathBuf> {
    Vec::new()
}

fn every_spelling(path: &Path) -> Vec<PathBuf> {
    let mut names = other_spellings(path);
    names.push(path.to_path_buf());
    names
}

#[cfg(target_os = "macos")]
fn spelled_by_inode(path: &Path) -> PathBuf {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path).expect("metadata");
    PathBuf::from(format!("/.vol/{}/{}", meta.dev(), meta.ino()))
}

fn with_plain_home(run: impl FnOnce(&Path)) {
    let root = std::env::temp_dir().join(format!("af-spelled-home-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("home/repo")).expect("mkdir home");
    let resolved = fs::canonicalize(&root).expect("canonicalize root");
    run(&resolved);
    let _ = fs::remove_dir_all(&root);
}

fn run_profile_env_child(test: &str, root: &Path, home: &Path, key: &str, value: &Path) {
    let mut child = Command::new(std::env::current_exe().expect("test binary"));
    child.args([
        "--exact",
        &format!("tests::sessions::{test}"),
        "--nocapture",
    ]);
    for (other, _) in registered_provider_home_env_vars() {
        child.env_remove(other);
    }
    let output = child
        .env(PROFILE_ENV_ROOT, root)
        .env(PROFILE_ENV_KEY, key)
        .env("HOME", home)
        .env(key, value)
        .output()
        .expect("run child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "HOME={} {key}={} {stdout}{}",
        home.display(),
        value.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

const SESSION_RUNS_FILE: &str = "session-runs";

async fn run_session_in(
    port: u16,
    root: &Path,
    provider: &str,
    project_id: Option<&str>,
    autonomy: Option<&str>,
    cwd: &Path,
) -> (Vec<PathBuf>, Value) {
    let runs = root.join(SESSION_RUNS_FILE);
    fs::write(&runs, "").expect("clear runs");
    let (status, created) = call(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": provider,
            "role": "worker",
            "projectId": project_id,
            "autonomy": autonomy,
            "text": "home folder",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{provider} {}: {created}",
        cwd.display()
    );
    let created: Value = serde_json::from_str(&created).expect("session json");
    let session_id = created["session"]["id"].as_str().expect("session id");
    let snapshot_path = format!("/api/sessions/{session_id}/snapshot");
    for _ in 0..400 {
        let (status, snapshot) = call(port, Method::GET, &snapshot_path, None).await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        let snapshot: Value = serde_json::from_str(&snapshot).expect("snapshot json");
        if matches!(
            snapshot["turns"][0]["status"].as_str(),
            Some("completed" | "failed")
        ) {
            let folders = fs::read_to_string(&runs).expect("read runs");
            return (
                folders.lines().map(PathBuf::from).collect(),
                snapshot["turns"][0]["error"].clone(),
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("{provider} turn stayed open for {}", cwd.display());
}

async fn probe_home_sessions(root: &Path) {
    let home = resolved_folder(&root.join("home"));
    let repo = home.join("repo");
    let links = root.join("links");
    let mut home_folders = every_spelling(&home);
    home_folders.extend([links.join("home"), links.join("home-again")]);
    let server = spawn_guarded_server(root).await;
    let port = server.port();
    let mut refuses_links = Vec::new();
    for supported in SupportedProvider::ALL {
        let provider = supported.id();
        for cwd in &home_folders {
            let (runs, _) = run_session_in(port, root, provider, None, None, cwd).await;
            assert!(
                !runs.is_empty()
                    && runs
                        .iter()
                        .all(|run| run.parent().is_some_and(|dir| dir.ends_with("scratch"))),
                "{provider} {}: {runs:?}",
                cwd.display()
            );
        }
        let (runs, error) = run_session_in(port, root, provider, None, None, &repo).await;
        assert!(
            !runs.is_empty() && runs.iter().all(|run| *run == repo),
            "{provider}: {runs:?} {error}"
        );
        let linked = links.join("repo-again");
        let (runs, error) = run_session_in(port, root, provider, None, None, &linked).await;
        assert!(
            runs.iter().all(|run| *run == repo),
            "{provider}: {runs:?} {error}"
        );
        if runs.is_empty() {
            refuses_links.push((provider, error["code"].clone()));
        }
        #[cfg(target_os = "macos")]
        if supported.descriptor().capabilities.read_only == ReadOnlySupport::Native {
            let hidden = spelled_by_inode(&repo);
            let id = format!("hidden-{provider}");
            let (status, project) = call(
                port,
                Method::POST,
                "/api/projects",
                Some(json!({ "id": id, "name": id, "path": hidden })),
            )
            .await;
            assert!(status.is_success(), "{project}");
            let project: Value = serde_json::from_str(&project).expect("project json");
            let project_id = project["project"]["id"].as_str().expect("project id");
            for (project_id, cwd) in [
                (None, hidden.as_path()),
                (Some(project_id), hidden.as_path()),
                (Some(project_id), Path::new(".")),
            ] {
                let (runs, error) =
                    run_session_in(port, root, provider, project_id, Some("read_only"), cwd).await;
                assert!(runs.is_empty(), "{provider} {project_id:?}: {runs:?}");
                assert_eq!(
                    error["code"], "invalid_session_cwd",
                    "{provider} {project_id:?}: {error}"
                );
                let advice = if project_id.is_some() {
                    "다시 추가"
                } else {
                    "다시 골라"
                };
                assert!(
                    error["message"]
                        .as_str()
                        .is_some_and(|message| message.contains(advice)),
                    "{provider} {project_id:?}: {error}"
                );
            }
        }
    }
    assert_eq!(
        refuses_links,
        [("claude", json!("claude_isolation_path_rejected"))]
    );
    probe_spelled_folders(port, &home, root).await;
    probe_pm_history(port, root).await;
    server.shutdown().await;
}

async fn settled_turns(port: u16, session_id: &str, count: usize) -> Vec<Value> {
    let path = format!("/api/sessions/{session_id}/snapshot");
    for _ in 0..400 {
        let (status, snapshot) = call(port, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        let snapshot: Value = serde_json::from_str(&snapshot).expect("snapshot json");
        if let Some(turns) = snapshot["turns"].as_array()
            && turns.len() >= count
            && turns
                .iter()
                .all(|turn| matches!(turn["status"].as_str(), Some("completed" | "failed")))
        {
            return turns.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("turn {count} stayed open in {session_id}");
}

async fn say(port: u16, session_id: &str, seen: usize) -> Vec<Value> {
    let (status, sent) = call(
        port,
        Method::POST,
        &format!("/api/sessions/{session_id}/messages"),
        Some(json!({ "text": "again" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    settled_turns(port, session_id, seen + 1).await
}

fn folders_run_in(root: &Path) -> Vec<PathBuf> {
    fs::read_to_string(root.join(SESSION_RUNS_FILE))
        .unwrap_or_default()
        .lines()
        .map(PathBuf::from)
        .collect()
}

fn forget_runs(root: &Path) {
    fs::write(root.join(SESSION_RUNS_FILE), "").expect("clear runs");
}

async fn posted(port: u16, path: &str, body: Value) -> (StatusCode, Value) {
    let (status, reply) = call(port, Method::POST, path, Some(body)).await;
    (status, serde_json::from_str(&reply).expect("reply json"))
}

fn assert_refused_folder(error: &Value, context: &str, advice: &str) {
    assert_eq!(error["code"], "invalid_session_cwd", "{context}: {error}");
    assert!(
        error["message"]
            .as_str()
            .is_some_and(|message| message.contains(advice)),
        "{context}: {error}"
    );
}

async fn probe_absent_session_folder(root: &Path) {
    let server = spawn_guarded_server(root).await;
    let port = server.port();
    for supported in SupportedProvider::ALL {
        let provider = supported.id();
        let folder = resolved_folder(root).join(format!("unplugged-{provider}"));
        let id = format!("unplugged-{provider}");
        let (status, project) = posted(
            port,
            "/api/projects",
            json!({ "id": id, "name": id, "path": folder }),
        )
        .await;
        assert!(status.is_success(), "{project}");
        let project_id = project["project"]["id"].as_str().expect("project id");
        forget_runs(root);

        let start = json!({ "provider": provider, "role": "worker", "projectId": project_id, "text": "go" });
        for (body, advice) in [
            (start.clone(), "다시 추가"),
            (
                json!({ "provider": provider, "role": "worker", "cwd": folder, "text": "go" }),
                "다시 골라",
            ),
        ] {
            let (status, refused) = posted(port, "/api/sessions", body).await;
            assert_eq!(status, StatusCode::CONFLICT, "{provider}: {refused}");
            assert_refused_folder(&refused["error"], provider, advice);
        }
        let (_, listed) = call(port, Method::GET, "/api/sessions", None).await;
        assert!(!listed.contains(project_id), "{provider}: {listed}");
        assert_eq!(folders_run_in(root), Vec::<PathBuf>::new(), "{provider}");

        fs::create_dir_all(&folder).expect("folder appears");
        let (status, created) = posted(port, "/api/sessions", start).await;
        assert_eq!(status, StatusCode::CREATED, "{provider}: {created}");
        let session_id = created["session"]["id"].as_str().expect("session id");
        let first = settled_turns(port, session_id, 1).await;
        let ran = folders_run_in(root);
        assert!(
            !ran.is_empty() && ran.iter().all(|run| *run == folder),
            "{provider}: {ran:?}"
        );

        fs::remove_dir_all(&folder).expect("folder goes away");
        forget_runs(root);
        let turns = say(port, session_id, 1).await;
        assert_refused_folder(&turns[1]["error"], provider, "다시 추가");
        assert_eq!(turns[0], first[0], "{provider}");
        if supported.descriptor().capabilities.read_only == ReadOnlySupport::Native {
            let side_path = format!("/api/sessions/{session_id}/side-chat");
            let (status, side) = posted(port, &side_path, json!({ "question": "why" })).await;
            assert_eq!(status, StatusCode::CREATED, "{provider}: {side}");
            let side_id = side["sessionId"].as_str().expect("side session id");
            let side_turns = settled_turns(port, side_id, 1).await;
            assert_refused_folder(&side_turns[0]["error"], provider, "다시 추가");
        }
        assert_eq!(folders_run_in(root), Vec::<PathBuf>::new(), "{provider}");

        fs::create_dir_all(&folder).expect("folder returns");
        let turns = say(port, session_id, turns.len()).await;
        assert_ne!(
            turns[2]["error"]["code"], "invalid_session_cwd",
            "{provider}: {turns:?}"
        );
        let ran = folders_run_in(root);
        assert!(
            !ran.is_empty() && ran.iter().all(|run| *run == folder),
            "{provider}: {ran:?}"
        );
    }
    server.shutdown().await;
}

async fn probe_pm_history(port: u16, root: &Path) {
    for supported in SupportedProvider::ALL {
        let provider = supported.id();
        let folder = root.join(format!("pm-folder-{provider}"));
        let link = root.join(format!("pm-link-{provider}"));
        fs::create_dir_all(&folder).expect("mkdir pm folder");
        std::os::unix::fs::symlink(&folder, &link).expect("symlink");
        let id = format!("pm-history-{provider}");
        let (status, project) = call(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "id": id, "name": id, "path": link })),
        )
        .await;
        assert!(status.is_success(), "{project}");
        let needs_sandbox = matches!(
            supported.descriptor().capabilities.read_only,
            ReadOnlySupport::Locked(_)
        );
        if needs_sandbox {
            let (status, saved) = call(
                port,
                Method::PATCH,
                "/api/settings",
                Some(json!({ "providers": { "agyReadOnlySandbox": true } })),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{provider}: {saved}");
        }
        let (status, created) = call(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({ "projectId": id, "provider": provider, "role": "pm", "text": "plan" })),
        )
        .await;
        if needs_sandbox && !cfg!(target_os = "macos") {
            assert_eq!(
                status,
                StatusCode::SERVICE_UNAVAILABLE,
                "{provider}: {created}"
            );
            continue;
        }
        assert_eq!(status, StatusCode::CREATED, "{provider}: {created}");
        let created: Value = serde_json::from_str(&created).expect("session json");
        let session_id = created["session"]["id"].as_str().expect("session id");
        let mut turns = settled_turns(port, session_id, 1).await;
        fs::remove_dir_all(&folder).expect("remove the link target");
        turns = say(port, session_id, turns.len()).await;
        fs::remove_file(&link).expect("remove the link");
        turns = say(port, session_id, turns.len()).await;
        assert!(
            turns
                .iter()
                .all(|turn| turn["error"]["code"] != "invalid_session_cwd"),
            "{provider}: {turns:?}"
        );
        std::os::unix::fs::symlink(&link, &link).expect("self link");
        let after = say(port, session_id, turns.len()).await;
        let refused = &after[after.len() - 1]["error"];
        assert_eq!(
            refused["code"], "invalid_session_cwd",
            "{provider}: {after:?}"
        );
        assert!(
            refused["message"]
                .as_str()
                .is_some_and(|message| message.contains("다시 추가")),
            "{provider}: {refused}"
        );
        let history = |list: &[Value]| {
            list.iter()
                .map(|turn| (turn["id"].clone(), turn["status"].clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            history(&after[..turns.len()]),
            history(&turns),
            "{provider}"
        );
    }
}

fn with_recorded_session_runs(test: &str) {
    with_plain_home(|root| {
        use std::os::unix::fs::PermissionsExt;
        let home = root.join("home");
        let links = root.join("links");
        for dir in [&links, &root.join("lock")] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        for (name, target) in [
            ("home", home.clone()),
            ("home-again", links.join("home")),
            ("repo", home.join("repo")),
            ("repo-again", links.join("repo")),
        ] {
            std::os::unix::fs::symlink(target, links.join(name)).expect("symlink");
        }
        let provider = root.join("fake-provider");
        fs::write(
            &provider,
            format!(
                "#!/bin/sh\npwd -P >> '{}'\n",
                root.join(SESSION_RUNS_FILE).display()
            ),
        )
        .expect("write provider");
        fs::set_permissions(&provider, fs::Permissions::from_mode(0o755)).expect("chmod provider");
        run_profile_env_child(test, root, &home, "AFDESK_TEST_PROVIDER_BIN", &provider);
    });
}

#[test]
fn every_provider_keeps_sessions_out_of_the_home_folder() {
    if let Some(root) = std::env::var_os(PROFILE_ENV_ROOT) {
        tokio::runtime::Runtime::new()
            .expect("runtime")
            .block_on(probe_home_sessions(Path::new(&root)));
        return;
    }
    with_recorded_session_runs("every_provider_keeps_sessions_out_of_the_home_folder");
}

#[test]
fn every_provider_waits_for_the_session_folder() {
    if let Some(root) = std::env::var_os(PROFILE_ENV_ROOT) {
        tokio::runtime::Runtime::new()
            .expect("runtime")
            .block_on(probe_absent_session_folder(Path::new(&root)));
        return;
    }
    with_recorded_session_runs("every_provider_waits_for_the_session_folder");
}
