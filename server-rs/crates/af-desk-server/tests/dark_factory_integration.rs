#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::boot_hold::{
    is_boot_hold_blocked_autonomy_mode, is_boot_hold_blocked_start_path,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::features::af_cli::projector::ProjectionRefreshOutcome;
use af_desk_server::server::{RunningServer, spawn_server};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

#[path = "common/af_board.rs"]
mod af_board;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("af-dark-factory-{label}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn http_req(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

fn test_config(root: &Path, token: &str, host_mode: HostMode) -> Config {
    let lock_home = root.join("home");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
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
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "df-inst".to_string(),
        headless_host: host_mode == HostMode::BootHold,
        enable_ssh_attach: false,
        host_mode,
        resume_cmd: None,
        attach_port: None,
    }
}

async fn registered_factory(root: &Path, token: &str, name: &str) -> (RunningServer, String) {
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    let config = test_config(root, token, HostMode::Normal);
    let board = root.join("board.json");
    fs::write(&board, r#"{"schema":"af-board/1","projects":[]}"#).expect("empty board");
    af_board::install_fake_af(
        &root.join("bin"),
        &root.join("data"),
        &root.join("state"),
        &board,
        None,
    );
    let srv = spawn_server(config, None).await.expect("spawn server");
    let (st, created) = http_req(
        srv.port(),
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": name, "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"].as_str().expect("pid").to_string();
    let registered = json!({"schema":"af-board/1","projects":[
        {"id":pid,"path":repo,"board":{"runs":[]}}
    ]});
    let next = root.join("next.json");
    fs::write(&next, registered.to_string()).expect("write registration");
    fs::rename(next, board).expect("publish registration");
    let outcome = srv
        .state()
        .af_projector
        .as_ref()
        .expect("active projector")
        .refresh_now()
        .await
        .expect("refresh registry");
    assert!(matches!(outcome, ProjectionRefreshOutcome::Applied(report) if report.is_complete()));
    (srv, pid)
}

#[tokio::test]
async fn registered_project_uses_retained_factory_records_and_protected_write_path() {
    let root = unique_temp_dir("registered-project");
    let repo = root.join("repo");
    let protected = repo.join(".git");
    fs::create_dir_all(&protected).expect("create repo");
    let token = "df-registry-test-token-0123456789";
    let config = test_config(&root, token, HostMode::Normal);
    let srv = af_desk_server::server::spawn_server_without_af_projector(config, None)
        .await
        .expect("spawn server");
    let state = srv.state();
    let db = state.db.as_ref().expect("db");
    db.create_project(&json!({"id":"stored", "path":repo}))
        .expect("stored project");
    db.create_project(&json!({"id":"stored-private", "path":protected}))
        .expect("protected project");
    db.create_factory_digest("stored", &json!({"metadata":{"projectId":"stored"}}))
        .expect("retained digest");
    af_desk_db::ProjectionWriter::for_data_dir(&root.join("data"))
        .apply_snapshot_value(&json!({"schema":"af-board/1","projects":[
            {"id":"registered", "path":repo, "board":{"runs":[]}},
            {"id":"registered-private", "path":protected, "board":{"runs":[]}}
        ]}))
        .expect("registered projects");

    for (method, route, input) in [
        (
            Method::PUT,
            "vision",
            json!({"path":"VISION.md", "vision":"# Goals"}),
        ),
        (Method::PUT, "autonomy", json!({"mode":"manual"})),
        (Method::POST, "kill-switch", json!({"active":true})),
    ] {
        let (status, result) = http_req(
            srv.port(),
            token,
            method,
            &format!("/api/projects/registered/{route}"),
            Some(input),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{route}: {result}");
        assert_eq!(result["projectId"], "registered");
        if route != "vision" {
            assert_eq!(result["project"]["id"], "registered");
        }
    }
    let stored = db.get_project("stored").expect("reload stored project");
    assert!(stored.kill_switch);
    assert_eq!(stored.autonomy_mode, "manual");
    assert_eq!(stored.vision_path, "VISION.md");
    assert_eq!(
        fs::read_to_string(repo.join("VISION.md")).expect("vision"),
        "# Goals"
    );
    let (status, factory) = http_req(
        srv.port(),
        token,
        Method::GET,
        "/api/projects/registered/factory",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{factory}");
    assert_eq!(factory["projectId"], "registered");
    assert_eq!(factory["loop"]["projectId"], "registered");
    let digest = &factory["digests"][0]["digest"];
    assert_eq!(digest["projectId"], "registered");
    assert_eq!(digest["metadata"]["projectId"], "stored");

    let (status, settings) = http_req(
        srv.port(),
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {"defaultModels":{"codex":"policy-model"}, "allowlist":[
                {"provider":"codex","model":"policy-model","account":"default"}
            ]},
            "autonomy":{"default":"auto", "ownerCap":"full", "unattendedCap":"full"}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    let (status, decision) = http_req(
        srv.port(), token, Method::POST, "/api/policy/evaluate",
        Some(json!({"provider":"codex","surface":"workflow","projectId":"registered-private","autonomy":"auto"})),
    ).await;
    assert_eq!(status, StatusCode::OK, "{decision}");
    assert_eq!(decision["code"], "protected_path", "{decision}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn boot_hold_blocks_factory_mutations_and_allows_reads_downgrades_and_kill_switch() {
    assert!(is_boot_hold_blocked_autonomy_mode("dark_factory"));
    assert!(is_boot_hold_blocked_autonomy_mode("software_factory"));
    assert!(is_boot_hold_blocked_autonomy_mode("autopilot"));
    assert!(!is_boot_hold_blocked_autonomy_mode("manual"));
    assert!(!is_boot_hold_blocked_autonomy_mode("assisted"));
    for sub in ["tick", "scout", "admit", "resume"] {
        assert!(is_boot_hold_blocked_start_path(
            "POST",
            &format!("/api/projects/p1/factory/{sub}")
        ));
    }
    assert!(!is_boot_hold_blocked_start_path(
        "GET",
        "/api/projects/p1/factory"
    ));
    assert!(!is_boot_hold_blocked_start_path(
        "POST",
        "/api/projects/p1/kill-switch"
    ));
    assert!(!is_boot_hold_blocked_start_path(
        "POST",
        "/api/factory/kill-switch"
    ));

    let root = unique_temp_dir("boot-hold");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    let token = "df-boot-hold-token-0123456789abcdef";

    let normal_srv = spawn_server(test_config(&root, token, HostMode::Normal), None)
        .await
        .expect("spawn normal");
    let (st, created) = http_req(
        normal_srv.port(),
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "BH Proj", "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"].as_str().expect("pid").to_string();
    normal_srv.shutdown().await;

    let hold_srv = spawn_server(test_config(&root, token, HostMode::BootHold), None)
        .await
        .expect("spawn boot-hold");
    let port = hold_srv.port();

    for blocked_mode in ["software_factory", "dark_factory"] {
        let (st, err) = http_req(
            port,
            token,
            Method::PUT,
            &format!("/api/projects/{pid}/autonomy"),
            Some(json!({ "mode": blocked_mode })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "mode={blocked_mode}");
        assert_eq!(
            err["error"]["code"], "host_boot_hold",
            "mode={blocked_mode}"
        );
    }

    for safe_mode in ["manual", "assisted"] {
        let (st, ok_down) = http_req(
            port,
            token,
            Method::PUT,
            &format!("/api/projects/{pid}/autonomy"),
            Some(json!({ "mode": safe_mode })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "safe_mode={safe_mode}");
        assert_eq!(ok_down["mode"], safe_mode);
    }

    for sub in ["tick", "scout", "admit", "resume"] {
        let (st, err) = http_req(
            port,
            token,
            Method::POST,
            &format!("/api/projects/{pid}/factory/{sub}"),
            Some(json!({ "workKey": "issue-1" })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "sub={sub}");
        assert_eq!(err["error"]["code"], "host_boot_hold", "sub={sub}");
    }

    let (st, _) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/vision"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, proj_stop) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/kill-switch"),
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(proj_stop["killSwitch"], true);
    assert_eq!(proj_stop["state"], "stopped");

    let (st, global_stop) = http_req(
        port,
        token,
        Method::POST,
        "/api/factory/kill-switch",
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(global_stop["killSwitch"], true);

    hold_srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn vision_endpoint_resolves_disk_order_and_blocks_traversal_and_symlinks() {
    let root = unique_temp_dir("vision-security");
    let repo = root.join("repo");
    let outside = root.join("outside");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    fs::create_dir_all(&outside).expect("mkdir outside");
    let secret = outside.join("secret.md");
    fs::write(&secret, "TOP SECRET").expect("write secret");

    let token = "df-vision-token-0123456789abcdef";
    let srv = spawn_server(test_config(&root, token, HostMode::Normal), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Vision Proj", "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created["project"]["visionPath"], ".agent-flow/VISION.md");
    let pid = created["project"]["id"].as_str().expect("pid").to_string();

    let (st, empty_vis) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/vision"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(empty_vis["exists"], false);
    assert_eq!(empty_vis["path"], ".agent-flow/VISION.md");
    assert_eq!(empty_vis["vision"], "");

    fs::write(repo.join("Vision.md"), "# Root Vision").expect("write root Vision.md");
    let (st, root_vis) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/vision"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(root_vis["exists"], true);
    assert_eq!(root_vis["path"], "Vision.md");
    assert_eq!(root_vis["vision"], "# Root Vision");

    fs::remove_file(repo.join("Vision.md")).expect("remove root Vision.md");
    let (st, written) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "vision": "# Configured Vision\n- Ship safely" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(written["exists"], true);
    assert_eq!(written["path"], ".agent-flow/VISION.md");
    assert_eq!(
        fs::read_to_string(repo.join(".agent-flow/VISION.md")).expect("disk vision"),
        "# Configured Vision\n- Ship safely"
    );

    let (st, trav_err) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "path": "../outside/secret.md", "vision": "pwned" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(trav_err["error"]["code"], "invalid_path");
    assert_eq!(fs::read_to_string(&secret).expect("secret"), "TOP SECRET");

    fs::write(repo.join(".git/config"), "[core]\n").expect("write git config");
    fs::write(repo.join("package.json"), r#"{"name":"demo"}"#).expect("write pkg json");
    for forbidden_target in [".git/config", "package.json", ".envrc"] {
        let (st, bad_target) = http_req(
            port,
            token,
            Method::PUT,
            &format!("/api/projects/{pid}/vision"),
            Some(json!({ "path": forbidden_target, "vision": "overwrite" })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "target={forbidden_target}");
        assert_eq!(
            bad_target["error"]["code"], "invalid_vision_path",
            "target={forbidden_target}"
        );
    }
    assert_eq!(
        fs::read_to_string(repo.join(".git/config")).expect("git config intact"),
        "[core]\n"
    );
    assert_eq!(
        fs::read_to_string(repo.join("package.json")).expect("package.json intact"),
        r#"{"name":"demo"}"#
    );

    let (st, switched_vis) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "path": "VISION.md", "vision": "# Root Override Vision" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(switched_vis["path"], "VISION.md");
    let (st, reread_vis) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/vision"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reread_vis["path"], "VISION.md");
    assert_eq!(reread_vis["vision"], "# Root Override Vision");

    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let reference = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o644)
            .open(repo.join("reference.md"))
            .expect("create reference with host umask");
        let new_doc = fs::metadata(repo.join("VISION.md")).expect("stat VISION.md");
        assert_eq!(
            new_doc.permissions().mode() & 0o777,
            reference.metadata().unwrap().permissions().mode() & 0o777
        );
        fs::set_permissions(
            repo.join(".agent-flow/VISION.md"),
            fs::Permissions::from_mode(0o640),
        )
        .expect("set existing document mode");
    }

    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "path": ".agent-flow/VISION.md", "vision": "# Configured Vision\n- Ship safely" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let updated = fs::metadata(repo.join(".agent-flow/VISION.md")).expect("stat existing doc");
        assert_eq!(updated.permissions().mode() & 0o777, 0o640);
        fs::remove_file(repo.join(".agent-flow/VISION.md")).expect("remove vision");
        symlink(&secret, repo.join(".agent-flow/VISION.md")).expect("symlink vision");

        let (st, sym_get) = http_req(
            port,
            token,
            Method::GET,
            &format!("/api/projects/{pid}/vision"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(sym_get["error"]["code"], "symlink_rejected");

        let (st, sym_put) = http_req(
            port,
            token,
            Method::PUT,
            &format!("/api/projects/{pid}/vision"),
            Some(json!({ "vision": "overwrite attempt" })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(sym_put["error"]["code"], "symlink_rejected");
        assert_eq!(fs::read_to_string(&secret).expect("secret"), "TOP SECRET");
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn autonomy_kill_switch_gates_tick_scout_hygiene_and_snapshot_automations() {
    let root = unique_temp_dir("factory-lifecycle");
    let token = "df-lifecycle-token-0123456789abcdef";
    let (srv, pid) = registered_factory(&root, token, "Lifecycle Proj").await;
    let port = srv.port();

    let (st, patch_bypass) = http_req(
        port,
        token,
        Method::PATCH,
        &format!("/api/projects/{pid}"),
        Some(json!({ "autonomyMode": "dark_factory" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(patch_bypass["error"]["code"], "use_autonomy_endpoint");

    let (st, bad_mode) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "supervised" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_mode["error"]["code"], "invalid_autonomy_mode");

    let (st, disabled_err) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "dark_factory" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(disabled_err["error"]["code"], "factory_disabled");

    let (st, downgrade_ok) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "manual" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(downgrade_ok["mode"], "manual");

    let (st, _) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "factory": { "enabled": true },
            "automations": { "enabled": true }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, snap_auto) = http_req(port, token, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(snap_auto["features"]["automations"], true);

    let (st, vis_err) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "software_factory" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(vis_err["error"]["code"], "vision_required");

    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "vision": "# Goals\n- Keep quality bar high" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, sf_ok) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "autopilot", "limits": { "maxConcurrentBuilds": 2, "dailyBudgetUsd": 20.0 } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sf_ok["mode"], "software_factory");
    assert_eq!(sf_ok["state"], "idle");

    let (st, missing_admit) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects/nonexistent-project-id/factory/admit",
        Some(json!({ "workKey": "ghost-1", "stage": "queued" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(missing_admit["error"]["code"], "project_not_found");

    let (st, scout_denied) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/scout"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(scout_denied["error"]["code"], "not_dark_factory_mode");

    let (st, df_ok) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "dark_factory" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(df_ok["mode"], "dark_factory");

    let (st, snap) = http_req(port, token, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    let snap_proj = snap["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|p| p["id"] == pid)
        .expect("project in snapshot");
    assert_eq!(snap_proj["autonomyMode"], "dark_factory");

    let (st, scout_honest) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/scout"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(scout_honest["state"], "idle");
    assert_eq!(scout_honest["executed"], false);

    {
        let state_ref = srv.state();
        let db = state_ref.db.as_ref().expect("db");
        db.upsert_factory_item(
            &pid,
            Some("item-hygiene"),
            "reviewing",
            "issue-42",
            &json!({
                "id": "item-hygiene",
                "workKey": "issue-42",
                "stage": "reviewing",
                "mergeChecks": [
                    { "prNumber": 7, "state": "closed", "merged": false },
                    { "prNumber": 8, "state": "open" }
                ]
            }),
        )
        .expect("seed item-hygiene");
        db.upsert_factory_item(
            &pid,
            Some("item-held"),
            "held",
            "issue-43",
            &json!({
                "id": "item-held",
                "workKey": "issue-43",
                "stage": "held"
            }),
        )
        .expect("seed item-held");
    }

    let (st, factory_state) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(factory_state["held"].as_array().map(Vec::len), Some(1));
    assert_eq!(factory_state["held"][0]["id"], "item-held");
    let hygiene_item = factory_state["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["id"] == "item-hygiene")
        .expect("hygiene item");
    let checks = hygiene_item["item"]["mergeChecks"]
        .as_array()
        .expect("checks");
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0]["prNumber"], 8);

    let (st, stop_res) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/kill-switch"),
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(stop_res["killSwitch"], true);
    assert_eq!(stop_res["state"], "stopped");

    let (st, snap_stopped) = http_req(port, token, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    let stopped_proj = snap_stopped["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|p| p["id"] == pid)
        .expect("project");
    assert_eq!(stopped_proj["killSwitch"], true);

    let (st, tick_blocked) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/tick"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(tick_blocked["error"]["code"], "project_kill_switch_active");

    let (st, g_stop) = http_req(
        port,
        token,
        Method::POST,
        "/api/factory/kill-switch",
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let rev = g_stop["revision"].as_u64().expect("rev");

    let (st, resume_blocked) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/resume"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        resume_blocked["error"]["code"],
        "factory_global_kill_switch_active"
    );

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/factory/kill-switch",
        Some(json!({ "active": false, "expectedRevision": rev })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, resumed) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/resume"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(resumed["killSwitch"], false);
    assert_eq!(resumed["state"], "idle");

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/admit"),
        Some(json!({
            "id": "item-queued-active",
            "workKey": "issue-44",
            "stage": "queued"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    {
        let state_ref = srv.state();
        let db = state_ref.db.as_ref().expect("db");
        db.upsert_factory_item(
            &pid,
            Some("item-queued-held"),
            "queued",
            "issue-45",
            &json!({
                "id": "item-queued-held",
                "workKey": "issue-45",
                "stage": "queued",
                "held": true
            }),
        )
        .expect("seed item-queued-held");
    }

    let (st, tick_honest) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/tick"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(tick_honest["state"], "idle");
    assert_eq!(tick_honest["executed"], false);
    assert_eq!(tick_honest["queuedCount"], 1);
    assert_eq!(
        tick_honest["loop"]["limits"],
        json!({ "maxConcurrentBuilds": 2, "dailyBudgetUsd": 20.0 })
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn autonomy_put_requires_daily_budget_for_autonomous_modes_and_preserves_state_on_409() {
    let root = unique_temp_dir("autonomy-budget");
    let token = "df-budget-token-0123456789abcdef";
    let (srv, pid) = registered_factory(&root, token, "Budget Proj").await;
    let port = srv.port();

    let (st, _) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "vision": "# Goals\n- Require daily budget" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, manual_ok) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "manual" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(manual_ok["mode"], "manual");

    let (st, patch_auto_merge) = http_req(
        port,
        token,
        Method::PATCH,
        &format!("/api/projects/{pid}"),
        Some(json!({ "factoryLimits": { "autoMerge": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{patch_auto_merge}");
    assert_eq!(patch_auto_merge["error"]["code"], "auto_merge_unavailable");
    {
        let db = af_desk_db::DeskDb::open(
            &root.join("data").join("agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open db");
        db.update_project(&pid, &json!({ "factoryLimits": { "autoMerge": true } }))
            .expect("seed legacy autoMerge limit");
    }
    let (st, downgrade) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "manual" })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "manual downgrade must not be blocked by stored limits: {downgrade}"
    );
    let (st, _) = http_req(
        port,
        token,
        Method::PATCH,
        &format!("/api/projects/{pid}"),
        Some(json!({ "factoryLimits": null })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    for autonomous_mode in ["software_factory", "dark_factory"] {
        let (st, err) = http_req(
            port,
            token,
            Method::PUT,
            &format!("/api/projects/{pid}/autonomy"),
            Some(json!({ "mode": autonomous_mode })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "mode={autonomous_mode} body={err}"
        );
        assert_eq!(
            err["error"]["code"], "daily_budget_required",
            "mode={autonomous_mode} body={err}"
        );
        assert!(
            err["error"]["message"]
                .as_str()
                .is_some_and(|m| !m.is_empty()),
            "mode={autonomous_mode} body={err}"
        );

        let (st, snap) = http_req(port, token, Method::GET, "/api/snapshot", None).await;
        assert_eq!(st, StatusCode::OK);
        let snap_proj = snap["projects"]
            .as_array()
            .expect("projects")
            .iter()
            .find(|p| p["id"] == pid)
            .expect("project in snapshot");
        assert_eq!(
            snap_proj["autonomyMode"], "manual",
            "mode must not persist on 409 for {autonomous_mode}"
        );
        assert_eq!(snap_proj["factoryLimits"], Value::Null);

        let (st, factory_state) = http_req(
            port,
            token,
            Method::GET,
            &format!("/api/projects/{pid}/factory"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(factory_state["loop"]["loop"]["mode"], "manual");
        assert_eq!(
            factory_state["worker"],
            json!({ "attached": false, "reason": "no_autonomous_worker_attached" })
        );
    }

    let (st, zero_budget_err) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "software_factory", "limits": { "dailyBudgetUsd": 0.0 } })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{zero_budget_err}");
    assert_eq!(zero_budget_err["error"]["code"], "daily_budget_required");

    let (st, auto_merge_err) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "software_factory",
            "limits": { "dailyBudgetUsd": 25.0, "autoMerge": true }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{auto_merge_err}");
    assert_eq!(auto_merge_err["error"]["code"], "auto_merge_unavailable");

    let (st, item_budget_err) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "software_factory",
            "limits": { "dailyBudgetUsd": 25.0, "itemBudgetUsd": 0.0 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{item_budget_err}");
    assert_eq!(item_budget_err["error"]["code"], "invalid_item_budget");

    let (st, sf_ok) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "software_factory", "limits": { "dailyBudgetUsd": 25.0 } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sf_ok}");
    assert_eq!(sf_ok["mode"], "software_factory");
    assert_eq!(sf_ok["factoryLimits"]["dailyBudgetUsd"], 25.0);

    let (st, df_inherited_ok) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "dark_factory" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{df_inherited_ok}");
    assert_eq!(df_inherited_ok["mode"], "dark_factory");
    assert_eq!(df_inherited_ok["factoryLimits"]["dailyBudgetUsd"], 25.0);

    let (st, clear_budget_err) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "software_factory", "limits": Value::Null })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{clear_budget_err}");
    assert_eq!(clear_budget_err["error"]["code"], "daily_budget_required");

    let (st, snap_after_clear) = http_req(port, token, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    let snap_proj = snap_after_clear["projects"]
        .as_array()
        .expect("projects")
        .iter()
        .find(|p| p["id"] == pid)
        .expect("project in snapshot");
    assert_eq!(snap_proj["autonomyMode"], "dark_factory");
    assert_eq!(snap_proj["factoryLimits"]["dailyBudgetUsd"], 25.0);

    let (st, replace_without_budget_err) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "software_factory", "limits": { "maxOpenPrs": 1 } })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{replace_without_budget_err}");
    assert_eq!(
        replace_without_budget_err["error"]["code"],
        "daily_budget_required"
    );

    let (st, manual_clear_ok) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "manual", "limits": Value::Null })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{manual_clear_ok}");
    assert_eq!(manual_clear_ok["mode"], "manual");
    assert_eq!(manual_clear_ok["factoryLimits"], Value::Null);

    let (st, df_with_budget_ok) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "dark_factory", "limits": { "dailyBudgetUsd": 15.0 } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{df_with_budget_ok}");
    assert_eq!(df_with_budget_ok["mode"], "dark_factory");
    assert_eq!(df_with_budget_ok["factoryLimits"]["dailyBudgetUsd"], 15.0);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn factory_settings_reject_unknown_keys_and_auto_merge_across_routes() {
    let root = unique_temp_dir("settings-strict");
    let token = "df-settings-strict-token-0123456";

    let (srv, pid) = registered_factory(&root, token, "Strict Settings Proj").await;
    let port = srv.port();

    let (st, _) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "vision": "# Goals\n- Keep settings honest" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let valid_limits = json!({
        "dailyBudgetUsd": 25.0,
        "maxConcurrentBuilds": 2,
        "mainCiWatchSeconds": 2700
    });
    let (st, saved) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "software_factory",
            "limits": valid_limits,
            "tuning": { "spotCheckPercent": 25 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved}");

    let (st, state) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{state}");
    let get_limits = state["loop"]["loop"]["limits"].clone();
    let get_tuning = state["loop"]["loop"]["tuning"].clone();
    let (st, round_trip) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "software_factory",
            "limits": get_limits,
            "tuning": get_tuning
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{round_trip}");
    assert_eq!(round_trip["factoryLimits"]["mainCiWatchSeconds"], 2700);

    let (st, bad_mode) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "unknown_mode" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_mode}");
    assert_eq!(bad_mode["error"]["code"], "invalid_autonomy_mode");

    for bad_put in [
        json!({ "mode": "software_factory", "limits": { "dailyBudgetUsd": 10.0, "maxConcurrent": 1 } }),
        json!({ "mode": "software_factory", "limits": { "dailyBudgetUsd": 10.0, "watchTimeoutMin": 45 } }),
        json!({ "mode": "software_factory", "limits": "bad" }),
        json!({ "mode": "software_factory", "tuning": { "watchTimeoutMin": 45 } }),
        json!({ "mode": "software_factory", "tuning": { "maxOpenPrs": 3 } }),
        json!({ "mode": "software_factory", "tuning": { "spotCheckPercent": 101 } }),
        json!({ "mode": "software_factory", "tuning": { "spotCheckPercent": -1 } }),
        json!({ "mode": "software_factory", "tuning": { "spotCheckPercent": "25" } }),
        json!({ "mode": "software_factory", "tuning": { "learnFromReviews": "true" } }),
        json!({ "mode": "software_factory", "tuning": { "learnFromReviews": 1 } }),
        json!({ "mode": "software_factory", "tuning": { "learnFromReviews": {} } }),
        json!({ "mode": "manual", "extra": true }),
    ] {
        let (st, err) = http_req(
            port,
            token,
            Method::PUT,
            &format!("/api/projects/{pid}/autonomy"),
            Some(bad_put.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "put={bad_put} err={err}");
        assert_eq!(
            err["error"]["code"], "invalid_request",
            "put={bad_put} err={err}"
        );
    }

    let event_seq_before: i64 = {
        let db = af_desk_db::DeskDb::open(
            &root.join("data").join("agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open db");
        db.with_conn(|conn| {
            let seq = conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |row| {
                row.get(0)
            })?;
            Ok(seq)
        })
        .expect("read event seq before bad patch")
    };

    for bad_patch in [
        json!([]),
        json!("str"),
        json!(123),
        json!(null),
        json!({ "extra": true }),
        json!({ "factoryLimits": { "dailyBudgetUsd": 25 }, "unknown": true }),
        json!({ "factoryLimits": { "dailyBudgetUsd": 10.0, "maxConcurrent": 1 } }),
        json!({ "tuning": { "spotCheckPercent": 10 } }),
        json!({ "tuning": { "learnFromReviews": false } }),
        json!({ "limits": { "dailyBudgetUsd": 10.0 } }),
    ] {
        let (st, err) = http_req(
            port,
            token,
            Method::PATCH,
            &format!("/api/projects/{pid}"),
            Some(bad_patch.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "patch={bad_patch} err={err}");
        assert_eq!(
            err["error"]["code"], "invalid_request",
            "patch={bad_patch} err={err}"
        );
    }

    let event_seq_after: i64 = {
        let db = af_desk_db::DeskDb::open(
            &root.join("data").join("agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open db");
        db.with_conn(|conn| {
            let seq = conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |row| {
                row.get(0)
            })?;
            Ok(seq)
        })
        .expect("read event seq after bad patch")
    };
    assert_eq!(event_seq_after, event_seq_before);

    let (st, after_reject_proj) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{after_reject_proj}");
    assert_eq!(after_reject_proj["factoryLimits"], valid_limits);

    let (st, after_reject) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{after_reject}");
    assert_eq!(after_reject["loop"]["loop"]["limits"], valid_limits);

    for mode in ["manual", "assisted", "software_factory", "dark_factory"] {
        let (st, err) = http_req(
            port,
            token,
            Method::PUT,
            &format!("/api/projects/{pid}/autonomy"),
            Some(json!({ "mode": mode, "limits": { "dailyBudgetUsd": 10.0, "autoMerge": true } })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "mode={mode} err={err}");
        assert_eq!(
            err["error"]["code"], "auto_merge_unavailable",
            "mode={mode} err={err}"
        );
    }

    let (st, dual_auto_merge) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "manual",
            "limits": { "dailyBudgetUsd": 10.0 },
            "factoryLimits": { "dailyBudgetUsd": 10.0, "autoMerge": true }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dual_auto_merge}");
    assert_eq!(dual_auto_merge["error"]["code"], "auto_merge_unavailable");

    let (st, patch_err) = http_req(
        port,
        token,
        Method::PATCH,
        &format!("/api/projects/{pid}"),
        Some(json!({ "factoryLimits": { "autoMerge": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{patch_err}");
    assert_eq!(patch_err["error"]["code"], "auto_merge_unavailable");

    let (st, learn_off) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "software_factory",
            "tuning": { "learnFromReviews": false }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{learn_off}");
    assert_eq!(learn_off["loop"]["tuning"]["learnFromReviews"], false);
    assert_eq!(learn_off["loop"]["tuning"]["spotCheckPercent"], 25);

    let (st, state_learn_off) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{state_learn_off}");
    assert_eq!(
        state_learn_off["loop"]["loop"]["tuning"]["learnFromReviews"],
        false
    );
    assert_eq!(
        state_learn_off["loop"]["loop"]["tuning"]["spotCheckPercent"],
        25
    );

    let (st, spot_only) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "software_factory",
            "tuning": { "spotCheckPercent": 40 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{spot_only}");
    assert_eq!(spot_only["loop"]["tuning"]["spotCheckPercent"], 40);
    assert_eq!(spot_only["loop"]["tuning"]["learnFromReviews"], false);

    let (st, learn_null) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "software_factory",
            "tuning": { "learnFromReviews": null }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{learn_null}");
    assert!(
        learn_null["loop"]["tuning"]
            .get("learnFromReviews")
            .is_none()
    );
    assert_eq!(learn_null["loop"]["tuning"]["spotCheckPercent"], 40);

    let (st, learn_on) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "software_factory",
            "tuning": { "learnFromReviews": true }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{learn_on}");
    assert_eq!(learn_on["loop"]["tuning"]["learnFromReviews"], true);

    let (st, clear_tuning_null) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "software_factory",
            "tuning": { "spotCheckPercent": null }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{clear_tuning_null}");

    {
        let db = af_desk_db::DeskDb::open(
            &root.join("data").join("agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open db");
        db.set_project_factory_mode(
            &pid,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0, "maxConcurrent": 2, "watchTimeoutMin": 45, "autoMerge": true })),
        )
        .expect("seed legacy unknown keys");
        let stored = db.get_project(&pid).expect("stored project");
        assert_eq!(
            stored
                .factory_limits
                .as_ref()
                .and_then(|v| v.get("maxConcurrent")),
            Some(&json!(2))
        );
    }
    let (st, list_read) = http_req(port, token, Method::GET, "/api/projects", None).await;
    assert_eq!(st, StatusCode::OK, "{list_read}");
    let listed_limits = list_read
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == pid))
        .and_then(|row| row.get("factoryLimits"))
        .cloned()
        .expect("listed factoryLimits");
    assert_eq!(listed_limits, json!({ "dailyBudgetUsd": 25.0 }));

    let (st, project_read) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{project_read}");
    let get_project_limits = project_read["factoryLimits"].clone();
    assert_eq!(get_project_limits, json!({ "dailyBudgetUsd": 25.0 }));
    let (st, round_trip_project) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "software_factory", "limits": get_project_limits })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{round_trip_project}");
    assert_eq!(
        round_trip_project["factoryLimits"],
        json!({ "dailyBudgetUsd": 25.0 })
    );

    {
        let db = af_desk_db::DeskDb::open(
            &root.join("data").join("agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open db");
        db.set_project_factory_mode(
            &pid,
            "software_factory",
            Some(&json!({ "dailyBudgetUsd": 25.0, "maxConcurrent": 2, "watchTimeoutMin": 45 })),
        )
        .expect("re-seed legacy unknown keys");
    }
    let (st, legacy_read) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_read}");
    let legacy_loop_limits = legacy_read["loop"]["loop"]["limits"].clone();
    assert_eq!(legacy_loop_limits, json!({ "dailyBudgetUsd": 25.0 }));
    let (st, round_trip_loop) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "software_factory", "limits": legacy_loop_limits })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{round_trip_loop}");
    assert_eq!(
        round_trip_loop["factoryLimits"],
        json!({ "dailyBudgetUsd": 25.0 })
    );

    {
        let db = af_desk_db::DeskDb::open(
            &root.join("data").join("agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET factory_limits = ?1 WHERE id = ?2",
                af_desk_db::rusqlite::params!["{not-json", &pid],
            )?;
            Ok(())
        })
        .expect("seed corrupted factory_limits");
    }
    let (st, corrupted_proj) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{corrupted_proj}");
    let (st, corrupted_factory) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{corrupted_factory}");

    for (unreadable, new_bad) in [
        (
            json!({ "enabled": true, "later": 1 }),
            json!({ "enabled": true, "later": 2 }),
        ),
        (Value::Null, json!("bad")),
        (json!("on"), json!("off")),
    ] {
        let seeded_limits = json!({
            "dailyBudgetUsd": 25.0,
            "postMergeWatch": unreadable
        });
        {
            let db = af_desk_db::DeskDb::open(
                &root.join("data").join("agentflow.db"),
                Some(&migrations_dir()),
            )
            .expect("open db");
            let encoded = serde_json::to_string(&seeded_limits).expect("encode seeded limits");
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE projects SET factory_limits = ?1 WHERE id = ?2",
                    af_desk_db::rusqlite::params![&encoded, &pid],
                )?;
                conn.execute(
                    "UPDATE factory_loops SET loop = json_set(loop, '$.limits', json(?1)) WHERE project_id = ?2",
                    af_desk_db::rusqlite::params![&encoded, &pid],
                )?;
                Ok(())
            })
            .expect("seed unreadable postMergeWatch");
        }
        let (st, proj_get) = http_req(
            port,
            token,
            Method::GET,
            &format!("/api/projects/{pid}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{proj_get}");
        assert_eq!(
            proj_get["factoryLimits"], seeded_limits,
            "unreadable={unreadable}"
        );
        let (st, factory_get) = http_req(
            port,
            token,
            Method::GET,
            &format!("/api/projects/{pid}/factory"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{factory_get}");
        assert_eq!(
            factory_get["loop"]["loop"]["limits"], seeded_limits,
            "unreadable={unreadable}"
        );

        let round_trip_limits = proj_get["factoryLimits"].clone();
        let (st, put_ok) = http_req(
            port,
            token,
            Method::PUT,
            &format!("/api/projects/{pid}/autonomy"),
            Some(json!({ "mode": "software_factory", "limits": round_trip_limits })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "unreadable={unreadable} put={put_ok}");
        assert_eq!(
            put_ok["factoryLimits"], seeded_limits,
            "unreadable={unreadable}"
        );

        let (st, patch_ok) = http_req(
            port,
            token,
            Method::PATCH,
            &format!("/api/projects/{pid}"),
            Some(json!({ "factoryLimits": round_trip_limits })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "unreadable={unreadable} patch={patch_ok}"
        );
        assert_eq!(
            patch_ok["factoryLimits"], seeded_limits,
            "unreadable={unreadable}"
        );

        let bad_limits = json!({
            "dailyBudgetUsd": 25.0,
            "postMergeWatch": new_bad
        });
        for (method, path, payload) in [
            (
                Method::PUT,
                format!("/api/projects/{pid}/autonomy"),
                json!({ "mode": "software_factory", "limits": bad_limits }),
            ),
            (
                Method::PUT,
                format!("/api/projects/{pid}/autonomy"),
                json!({
                    "mode": "software_factory",
                    "limits": round_trip_limits,
                    "factoryLimits": bad_limits
                }),
            ),
            (
                Method::PATCH,
                format!("/api/projects/{pid}"),
                json!({ "factoryLimits": bad_limits }),
            ),
        ] {
            let (st, err) = http_req(port, token, method, &path, Some(payload)).await;
            assert_eq!(
                st,
                StatusCode::BAD_REQUEST,
                "unreadable={unreadable} err={err}"
            );
            assert_eq!(
                err["error"]["code"], "invalid_request",
                "unreadable={unreadable} err={err}"
            );
        }
        let (st, after_watch_reject) = http_req(
            port,
            token,
            Method::GET,
            &format!("/api/projects/{pid}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{after_watch_reject}");
        assert_eq!(
            after_watch_reject["factoryLimits"], seeded_limits,
            "unreadable={unreadable}"
        );
    }

    let (st, downgrade) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "manual", "limits": Value::Null, "tuning": Value::Null })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{downgrade}");
    assert_eq!(downgrade["mode"], "manual");
    assert_eq!(
        downgrade["factoryLimits"],
        json!({ "postMergeWatch": "on" })
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn factory_resume_route_clears_kill_switch_and_resume_required_items() {
    use af_factory_core::{IssueRef, ItemEvent, StageData, WorkType, admit_issue, next};

    let root = unique_temp_dir("resume-items");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    let token = "df-resume-items-token-0123456789";

    let srv = spawn_server(test_config(&root, token, HostMode::Normal), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Resume Route Proj", "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"].as_str().expect("pid").to_string();

    let (st, _) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/kill-switch"),
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let server_state = srv.state();
    let db = server_state.db.as_ref().expect("db");
    let queued = admit_issue(
        "item-resume-1",
        IssueRef {
            repo: "acme/demo".to_string(),
            number: 99,
            title: "Stopped build".to_string(),
            author: "maintainer".to_string(),
            labels: vec![],
            created_at: 1_764_892_800,
        },
        true,
        WorkType::Bug,
        Some("req-old".to_string()),
    )
    .expect("admit");
    let initiated = next(&queued, ItemEvent::StartInitiated).expect("initiated");
    let aborted = next(
        &initiated,
        ItemEvent::KillSwitchAborted {
            next_request_id: "req-next".to_string(),
        },
    )
    .expect("kill aborted");
    db.insert_factory_item_from_issue(
        &pid,
        &aborted,
        &ItemEvent::KillSwitchAborted {
            next_request_id: "req-next".to_string(),
        },
        "2025-12-05T00:00:00Z",
    )
    .expect("seed item");

    let (st, resumed) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/resume"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resumed}");
    assert_eq!(resumed["killSwitch"], false);
    assert_eq!(resumed["project"]["killSwitch"], false);
    assert!(!db.get_project(&pid).expect("reload project").kill_switch);
    assert_eq!(resumed["resumedItems"], 1);

    let row = db
        .get_factory_item_state(&pid, "item-resume-1")
        .expect("get item")
        .expect("row");
    assert_eq!(
        row.state.data,
        StageData::Queued {
            request_id: "req-next".to_string(),
            resume_required: false,
        }
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn vision_put_and_autonomy_enable_validate_vision_protected_paths_fail_closed() {
    let root = unique_temp_dir("vision-protected-api");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    let token = "df-vision-prot-token-0123456789ab";
    let srv = spawn_server(test_config(&root, token, HostMode::Normal), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Vision Prot API", "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"].as_str().expect("pid").to_string();
    let (st, _) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let vis_url = format!("/api/projects/{pid}/vision");
    let auto_url = format!("/api/projects/{pid}/autonomy");
    let enable_body = json!({ "mode": "software_factory", "limits": { "dailyBudgetUsd": 20.0 } });
    async fn put(port: u16, token: &str, url: &str, body: Value) -> (StatusCode, Value) {
        http_req(port, token, Method::PUT, url, Some(body)).await
    }
    fn assert_err(res: (StatusCode, Value), status: StatusCode, code: &str) {
        assert_eq!(
            (res.0, res.1["error"]["code"].as_str()),
            (status, Some(code))
        );
    }

    let r = put(
        port,
        token,
        &vis_url,
        json!({ "vision": "# 수정 금지 경로\n- ../outside/**\n" }),
    )
    .await;
    assert_err(r, StatusCode::BAD_REQUEST, "invalid_vision_protected_paths");
    assert!(!repo.join(".agent-flow/VISION.md").exists());

    fs::create_dir_all(repo.join(".agent-flow")).expect("mkdir .agent-flow");
    fs::write(
        repo.join(".agent-flow/VISION.md"),
        "# Protected Paths\n- {auth,billing}/**\n",
    )
    .expect("seed");
    let r = put(port, token, &auto_url, enable_body.clone()).await;
    assert_err(r, StatusCode::BAD_REQUEST, "invalid_vision_protected_paths");

    let valid =
        "# 목표\n- 안전\n\n# 수정 금지 경로\n- auth/**\n\n# Protected Paths\n- `billing/**`\n";
    assert_eq!(
        put(port, token, &vis_url, json!({ "vision": valid }))
            .await
            .0,
        StatusCode::OK
    );
    let (st, ok_auto) = put(port, token, &auto_url, enable_body).await;
    assert_eq!(
        (st, ok_auto["mode"].as_str()),
        (StatusCode::OK, Some("software_factory"))
    );

    for empty_doc in ["", "   \n\t "] {
        let r = put(port, token, &vis_url, json!({ "vision": empty_doc })).await;
        assert_err(r, StatusCode::CONFLICT, "vision_required");
    }
    assert_eq!(
        fs::read_to_string(repo.join(".agent-flow/VISION.md")).expect("read"),
        valid
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn factory_scorecard_aggregates_events_14d_git_reverts_and_interventions() {
    use af_desk_db::factory::FactoryInboxNoticeInput;
    use af_factory_core::{
        CiStatus, DiffIntegrity, GateReport, InboxKind, IssueRef, ItemEvent, PrRef, WorkType,
        admit_issue,
    };

    fn run_git(dir: &Path, args: &[&str]) -> String {
        let out = af_desk_server::git_env::git_std_command()
            .args(args)
            .current_dir(dir)
            .env("LC_ALL", "C")
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    let root = unique_temp_dir("scorecard-http");
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("mkdir repo");
    run_git(&repo, &["init", "-b", "main"]);
    run_git(&repo, &["config", "user.name", "Scorecard Fixture"]);
    run_git(&repo, &["config", "user.email", "fixture@example.invalid"]);
    fs::write(repo.join("app.txt"), "base\n").expect("write base");
    run_git(&repo, &["add", "app.txt"]);
    run_git(&repo, &["commit", "-m", "chore: initial"]);

    fs::write(repo.join("app.txt"), "feature 1\n").expect("write f1");
    run_git(&repo, &["add", "app.txt"]);
    run_git(&repo, &["commit", "-m", "feat: first factory merge"]);
    let sha1 = run_git(&repo, &["rev-parse", "HEAD"]);

    fs::write(repo.join("other.txt"), "feature 2\n").expect("write f2");
    run_git(&repo, &["add", "other.txt"]);
    run_git(&repo, &["commit", "-m", "feat: second factory merge"]);
    let sha2 = run_git(&repo, &["rev-parse", "HEAD"]);

    run_git(&repo, &["revert", "--no-edit", &sha1]);

    let token = "df-scorecard-token-0123456789abcdef";
    let srv = spawn_server(test_config(&root, token, HostMode::Normal), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Scorecard Repo", "path": repo, "defaultBranch": "main" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"].as_str().expect("pid").to_string();

    let missing_repo_path = root.join("missing-repo");
    let (st, missing_created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Missing Repo", "path": missing_repo_path })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let missing_pid = missing_created["project"]["id"]
        .as_str()
        .expect("missing pid")
        .to_string();

    let now_ts = chrono::Utc::now().timestamp();
    let ts_iso = |offset: i64| -> String {
        chrono::DateTime::<chrono::Utc>::from_timestamp(now_ts + offset, 0)
            .expect("ts")
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };

    let db = srv.state().db.as_ref().expect("db").clone();

    let item1 = admit_issue(
        "http-sc-1",
        IssueRef {
            repo: "fixture/repo".to_string(),
            number: 1,
            title: "First merge".to_string(),
            author: "maintainer".to_string(),
            labels: vec![],
            created_at: now_ts - 500,
        },
        true,
        WorkType::Bug,
        Some("req-http-1".to_string()),
    )
    .expect("item1");
    let row1 = db
        .insert_factory_item_from_issue(
            &pid,
            &item1,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-http-1".to_string()),
            },
            &ts_iso(-400),
        )
        .expect("insert 1");
    let row1 = db
        .apply_item_event(
            &pid,
            &row1.id,
            row1.rev,
            &ItemEvent::StartInitiated,
            &ts_iso(-380),
        )
        .expect("start 1");
    let row1 = db
        .apply_item_event(
            &pid,
            &row1.id,
            row1.rev,
            &ItemEvent::StartAccepted {
                run: "run-http-1".to_string(),
            },
            &ts_iso(-370),
        )
        .expect("acc 1");
    let row1 = db
        .apply_item_event(
            &pid,
            &row1.id,
            row1.rev,
            &ItemEvent::RunDone { sha: sha1.clone() },
            &ts_iso(-350),
        )
        .expect("done 1");
    let row1 = db
        .apply_item_event(
            &pid,
            &row1.id,
            row1.rev,
            &ItemEvent::Published {
                pr: PrRef {
                    number: 11,
                    url: "https://example.invalid/pr/11".to_string(),
                    head_sha: sha1.clone(),
                },
            },
            &ts_iso(-340),
        )
        .expect("pub 1");
    let row1 = db
        .apply_item_event(
            &pid,
            &row1.id,
            row1.rev,
            &ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: true,
                    head_sha: sha1.clone(),
                    reviewable_lines: 30,
                    reviewable_files: 1,
                    protected_paths: vec![],
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: vec![],
                },
                at: now_ts - 330,
            },
            &ts_iso(-330),
        )
        .expect("gates 1");
    let row1 = db
        .apply_item_event(
            &pid,
            &row1.id,
            row1.rev,
            &ItemEvent::CiObserved {
                status: CiStatus::Green,
            },
            &ts_iso(-300),
        )
        .expect("ci 1");
    db.apply_item_event(
        &pid,
        &row1.id,
        row1.rev,
        &ItemEvent::MergedObserved {
            sha: sha1.clone(),
            watch_main_ci: false,
            at: now_ts - 120,
        },
        &ts_iso(-120),
    )
    .expect("merge 1");

    let item2 = admit_issue(
        "http-sc-2",
        IssueRef {
            repo: "fixture/repo".to_string(),
            number: 2,
            title: "Second merge".to_string(),
            author: "stranger".to_string(),
            labels: vec![],
            created_at: now_ts - 600,
        },
        false,
        WorkType::Feature,
        None,
    )
    .expect("item2");
    let row2 = db
        .insert_factory_item_from_issue(
            &pid,
            &item2,
            &ItemEvent::IssueSeen {
                trusted: false,
                work_type: WorkType::Feature,
                request_id: None,
            },
            &ts_iso(-500),
        )
        .expect("insert 2");
    let row2 = db
        .apply_item_event(
            &pid,
            &row2.id,
            row2.rev,
            &ItemEvent::Admitted {
                by: "owner".to_string(),
                work_type: WorkType::Feature,
                request_id: "req-http-2".to_string(),
            },
            &ts_iso(-480),
        )
        .expect("admit 2");
    let row2 = db
        .apply_item_event(
            &pid,
            &row2.id,
            row2.rev,
            &ItemEvent::StartInitiated,
            &ts_iso(-460),
        )
        .expect("start 2");
    let row2 = db
        .apply_item_event(
            &pid,
            &row2.id,
            row2.rev,
            &ItemEvent::StartAccepted {
                run: "run-http-2".to_string(),
            },
            &ts_iso(-450),
        )
        .expect("acc 2");
    let row2 = db
        .apply_item_event(
            &pid,
            &row2.id,
            row2.rev,
            &ItemEvent::RunDone { sha: sha2.clone() },
            &ts_iso(-440),
        )
        .expect("done 2");
    let row2 = db
        .apply_item_event(
            &pid,
            &row2.id,
            row2.rev,
            &ItemEvent::Published {
                pr: PrRef {
                    number: 12,
                    url: "https://example.invalid/pr/12".to_string(),
                    head_sha: sha2.clone(),
                },
            },
            &ts_iso(-430),
        )
        .expect("pub 2");
    let row2 = db
        .apply_item_event(
            &pid,
            &row2.id,
            row2.rev,
            &ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: true,
                    head_sha: sha2.clone(),
                    reviewable_lines: 70,
                    reviewable_files: 3,
                    protected_paths: vec![],
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: vec![],
                },
                at: now_ts - 420,
            },
            &ts_iso(-420),
        )
        .expect("gates 2");
    let row2 = db
        .apply_item_event(
            &pid,
            &row2.id,
            row2.rev,
            &ItemEvent::CiObserved {
                status: CiStatus::Green,
            },
            &ts_iso(-280),
        )
        .expect("ci 2");
    db.apply_item_event(
        &pid,
        &row2.id,
        row2.rev,
        &ItemEvent::MergedObserved {
            sha: sha2.clone(),
            watch_main_ci: false,
            at: now_ts - 60,
        },
        &ts_iso(-60),
    )
    .expect("merge 2");

    let inbox_rec = db
        .raise_factory_inbox_notice(&FactoryInboxNoticeInput {
            project_id: &pid,
            item_id: "http-sc-2",
            core_kind: &InboxKind::ReadyToMerge,
            wire_kind: "pr_review",
            priority: "normal",
            title: "Ready PR #12",
            body: None,
            pr: None,
        })
        .expect("raise inbox");
    assert_eq!(
        db.mutate_inbox_items(&[inbox_rec.id], "resolved", Some(&json!({ "note": "ok" })))
            .expect("resolve"),
        1
    );

    let (st, sc) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory/scorecard?days=30"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    for key in [
        "projectId",
        "days",
        "since",
        "finished",
        "merged",
        "failed",
        "firstPass",
        "reviseRounds",
        "reverted",
        "spotChecked",
        "spotProblems",
        "costUsd",
        "builders",
        "reviewers",
        "pairs",
        "scorecard",
        "metrics",
        "revertScan",
    ] {
        assert!(sc.get(key).is_some(), "missing field {key}: {sc}");
    }
    assert_eq!(sc["projectId"], pid);
    assert_eq!(sc["days"], 30);
    assert_eq!(sc["finished"], 2);
    assert_eq!(sc["merged"], 2);
    assert_eq!(sc["failed"], 0);
    assert_eq!(sc["firstPass"], 1);
    assert_eq!(sc["scorecard"]["firstPass"], 1);
    assert_eq!(sc["reviseRounds"], 0);
    assert_eq!(sc["reverted"], 1);
    assert_eq!(sc["scorecard"]["reverted"], 1);
    assert_eq!(sc["revertScan"]["available"], true);
    assert_eq!(sc["revertScan"]["within14dCount"], 1);
    assert_eq!(sc["metrics"]["merged_count"], 2);
    assert_eq!(sc["metrics"]["reverted_within_14d_count"], 1);
    assert_eq!(sc["metrics"]["revert_rate_14d"], 0.5);
    assert_eq!(sc["metrics"]["first_try_pass_rate"], 1.0);
    assert_eq!(sc["metrics"]["human_interventions"], 2);
    assert_eq!(sc["metrics"]["resolved_inbox_items"], 1);
    assert_eq!(sc["metrics"]["total_reviewable_lines"], 100);
    assert_eq!(sc["metrics"]["total_reviewable_files"], 4);
    assert_eq!(sc["metrics"]["median_intake_to_ready_seconds"], 160);
    assert_eq!(sc["metrics"]["revise_rounds"], Value::Null);

    let (st, missing_sc) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{missing_pid}/factory/scorecard?days=30"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(missing_sc["revertScan"]["available"], false);
    assert_eq!(missing_sc["revertScan"]["reason"], "repo_missing");
    assert_eq!(missing_sc["metrics"]["revert_rate_14d"], Value::Null);

    let spot_repo = root.join("spot-repo");
    fs::create_dir_all(&spot_repo).expect("mkdir spot-repo");
    run_git(&spot_repo, &["init", "-b", "main"]);
    run_git(&spot_repo, &["config", "user.name", "Spot Fixture"]);
    run_git(
        &spot_repo,
        &["config", "user.email", "fixture@example.invalid"],
    );
    let merge_old_ts = now_ts - 20 * 86_400;
    let revert_old_ts = now_ts - 18 * 86_400;
    let run_git_at = |dir: &Path, args: &[&str], ts: i64| -> String {
        let ts_s = ts.to_string();
        let out = af_desk_server::git_env::git_std_command()
            .args(args)
            .current_dir(dir)
            .env("LC_ALL", "C")
            .env("GIT_AUTHOR_DATE", &ts_s)
            .env("GIT_COMMITTER_DATE", &ts_s)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    fs::write(spot_repo.join("s.txt"), "base\n").expect("write base");
    run_git_at(&spot_repo, &["add", "s.txt"], merge_old_ts - 100);
    run_git_at(
        &spot_repo,
        &["commit", "-m", "chore: base"],
        merge_old_ts - 100,
    );
    fs::write(spot_repo.join("s.txt"), "old feature\n").expect("write feat");
    run_git_at(&spot_repo, &["add", "s.txt"], merge_old_ts);
    run_git_at(
        &spot_repo,
        &["commit", "-m", "feat: old merge"],
        merge_old_ts,
    );
    let old_sha = run_git(&spot_repo, &["rev-parse", "HEAD"]);
    run_git_at(
        &spot_repo,
        &["revert", "--no-edit", &old_sha],
        revert_old_ts,
    );

    let (st, spot_created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Spot Repo", "path": spot_repo, "defaultBranch": "main" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let spot_pid = spot_created["project"]["id"]
        .as_str()
        .expect("spot pid")
        .to_string();
    let old_iso = chrono::DateTime::<chrono::Utc>::from_timestamp(merge_old_ts, 0)
        .expect("ts")
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let spot_item = admit_issue(
        "http-spot-1",
        IssueRef {
            repo: "fixture/spot".to_string(),
            number: 55,
            title: "Older spot-checked merge".to_string(),
            author: "maintainer".to_string(),
            labels: vec![],
            created_at: merge_old_ts - 300,
        },
        true,
        WorkType::Bug,
        Some("req-spot-1".to_string()),
    )
    .expect("spot item");
    let sr = db
        .insert_factory_item_from_issue(
            &spot_pid,
            &spot_item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-spot-1".to_string()),
            },
            &old_iso,
        )
        .expect("insert spot");
    let sr = db
        .apply_item_event(
            &spot_pid,
            &sr.id,
            sr.rev,
            &ItemEvent::StartInitiated,
            &old_iso,
        )
        .expect("spot start");
    let sr = db
        .apply_item_event(
            &spot_pid,
            &sr.id,
            sr.rev,
            &ItemEvent::StartAccepted {
                run: "run-spot-1".to_string(),
            },
            &old_iso,
        )
        .expect("spot accept");
    let sr = db
        .apply_item_event(
            &spot_pid,
            &sr.id,
            sr.rev,
            &ItemEvent::RunDone {
                sha: old_sha.clone(),
            },
            &old_iso,
        )
        .expect("spot done");
    let sr = db
        .apply_item_event(
            &spot_pid,
            &sr.id,
            sr.rev,
            &ItemEvent::Published {
                pr: PrRef {
                    number: 55,
                    url: "https://example.invalid/pr/55".to_string(),
                    head_sha: old_sha.clone(),
                },
            },
            &old_iso,
        )
        .expect("spot pub");
    let sr = db
        .apply_item_event(
            &spot_pid,
            &sr.id,
            sr.rev,
            &ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: true,
                    head_sha: old_sha.clone(),
                    reviewable_lines: 12,
                    reviewable_files: 1,
                    protected_paths: vec![],
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: vec![],
                },
                at: merge_old_ts,
            },
            &old_iso,
        )
        .expect("spot gates");
    let sr = db
        .apply_item_event(
            &spot_pid,
            &sr.id,
            sr.rev,
            &ItemEvent::CiObserved {
                status: CiStatus::Green,
            },
            &old_iso,
        )
        .expect("spot ci");
    let sr = db
        .apply_item_event(
            &spot_pid,
            &sr.id,
            sr.rev,
            &ItemEvent::MergedObserved {
                sha: old_sha.clone(),
                watch_main_ci: false,
                at: merge_old_ts,
            },
            &old_iso,
        )
        .expect("spot merged");
    let mut item = sr.to_api_json().unwrap()["item"].take();
    item["spotCheck"] = json!({
        "state": "pending",
        "reason": "untrusted_author",
        "sampledAt": old_iso
    });
    db.upsert_factory_item(
        &spot_pid,
        Some(&sr.id),
        sr.state.stage().as_str(),
        &sr.work_key,
        &item,
    )
    .unwrap();
    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{spot_pid}/factory/items/http-spot-1/spot-check"),
        Some(json!({ "state": "problem", "note": "reverted earlier" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, spot_sc) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{spot_pid}/factory/scorecard?days=7"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(spot_sc["merged"], 1);
    assert_eq!(spot_sc["reverted"], 1);
    assert_eq!(spot_sc["spotChecked"], 1);
    assert_eq!(spot_sc["spotProblems"], 1);
    assert_eq!(spot_sc["revertScan"]["available"], true);
    assert_eq!(spot_sc["revertScan"]["within14dCount"], 1);
    assert_eq!(spot_sc["metrics"]["reverted_within_14d_count"], 1);
    assert_eq!(spot_sc["metrics"]["revert_rate_14d"], 1.0);

    let dt_repo = root.join("downtime-repo");
    fs::create_dir_all(&dt_repo).expect("mkdir dt-repo");
    run_git(&dt_repo, &["init", "-b", "main"]);
    run_git(&dt_repo, &["config", "user.name", "Downtime Fixture"]);
    run_git(
        &dt_repo,
        &["config", "user.email", "fixture@example.invalid"],
    );
    let dt_merge_ts = now_ts - 5 * 86_400;
    let dt_revert_ts = now_ts - 4 * 86_400;
    fs::write(dt_repo.join("d.txt"), "base\n").expect("write dt base");
    run_git_at(&dt_repo, &["add", "d.txt"], dt_merge_ts - 200);
    run_git_at(
        &dt_repo,
        &["commit", "-m", "chore: dt base"],
        dt_merge_ts - 200,
    );
    fs::write(dt_repo.join("d.txt"), "merged feature\n").expect("write dt feat");
    run_git_at(&dt_repo, &["add", "d.txt"], dt_merge_ts);
    run_git_at(
        &dt_repo,
        &["commit", "-m", "feat: downtime merge"],
        dt_merge_ts,
    );
    let dt_sha = run_git(&dt_repo, &["rev-parse", "HEAD"]);
    run_git_at(&dt_repo, &["revert", "--no-edit", &dt_sha], dt_revert_ts);

    let (st, dt_created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Downtime Repo", "path": dt_repo, "defaultBranch": "main" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let dt_pid = dt_created["project"]["id"]
        .as_str()
        .expect("dt pid")
        .to_string();
    let dt_now_iso = ts_iso(0);
    let dt_item = admit_issue(
        "http-dt-1",
        IssueRef {
            repo: "fixture/downtime".to_string(),
            number: 77,
            title: "Downtime merge observed late".to_string(),
            author: "maintainer".to_string(),
            labels: vec![],
            created_at: dt_merge_ts - 100,
        },
        true,
        WorkType::Bug,
        Some("req-dt-1".to_string()),
    )
    .expect("dt item");
    let dr = db
        .insert_factory_item_from_issue(
            &dt_pid,
            &dt_item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-dt-1".to_string()),
            },
            &ts_iso(-300),
        )
        .expect("insert dt");
    let dr = db
        .apply_item_event(
            &dt_pid,
            &dr.id,
            dr.rev,
            &ItemEvent::StartInitiated,
            &ts_iso(-290),
        )
        .expect("dt start");
    let dr = db
        .apply_item_event(
            &dt_pid,
            &dr.id,
            dr.rev,
            &ItemEvent::StartAccepted {
                run: "run-dt-1".to_string(),
            },
            &ts_iso(-280),
        )
        .expect("dt acc");
    let dr = db
        .apply_item_event(
            &dt_pid,
            &dr.id,
            dr.rev,
            &ItemEvent::RunDone {
                sha: dt_sha.clone(),
            },
            &ts_iso(-270),
        )
        .expect("dt done");
    let dr = db
        .apply_item_event(
            &dt_pid,
            &dr.id,
            dr.rev,
            &ItemEvent::Published {
                pr: PrRef {
                    number: 77,
                    url: "https://example.invalid/pr/77".to_string(),
                    head_sha: dt_sha.clone(),
                },
            },
            &ts_iso(-260),
        )
        .expect("dt pub");
    let dr = db
        .apply_item_event(
            &dt_pid,
            &dr.id,
            dr.rev,
            &ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: true,
                    head_sha: dt_sha.clone(),
                    reviewable_lines: 24,
                    reviewable_files: 2,
                    protected_paths: vec![],
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: vec![],
                },
                at: now_ts - 250,
            },
            &ts_iso(-250),
        )
        .expect("dt gates");
    let dr = db
        .apply_item_event(
            &dt_pid,
            &dr.id,
            dr.rev,
            &ItemEvent::CiObserved {
                status: CiStatus::Green,
            },
            &ts_iso(-240),
        )
        .expect("dt ci");
    db.apply_item_event(
        &dt_pid,
        &dr.id,
        dr.rev,
        &ItemEvent::MergedObserved {
            sha: dt_sha.clone(),
            watch_main_ci: false,
            at: now_ts,
        },
        &dt_now_iso,
    )
    .expect("dt merge observed at now");

    let (st, dt_sc) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{dt_pid}/factory/scorecard?days=30"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dt_sc["reverted"], 1);
    assert_eq!(dt_sc["revertScan"]["available"], true);
    assert_eq!(dt_sc["metrics"]["revert_rate_14d"], 1.0);

    let (st, unk_created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Unknown Sha Repo", "path": dt_repo, "defaultBranch": "main" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let unk_pid = unk_created["project"]["id"]
        .as_str()
        .expect("unk pid")
        .to_string();
    let unk_item = admit_issue(
        "http-unk-1",
        IssueRef {
            repo: "fixture/unknown".to_string(),
            number: 78,
            title: "Missing git merge sha".to_string(),
            author: "maintainer".to_string(),
            labels: vec![],
            created_at: now_ts - 200,
        },
        true,
        WorkType::Bug,
        Some("req-unk-1".to_string()),
    )
    .expect("unk item");
    let ur = db
        .insert_factory_item_from_issue(
            &unk_pid,
            &unk_item,
            &ItemEvent::IssueSeen {
                trusted: true,
                work_type: WorkType::Bug,
                request_id: Some("req-unk-1".to_string()),
            },
            &ts_iso(-150),
        )
        .expect("insert unk");
    let missing_sha = "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".to_string();
    let ur = db
        .apply_item_event(
            &unk_pid,
            &ur.id,
            ur.rev,
            &ItemEvent::StartInitiated,
            &ts_iso(-140),
        )
        .expect("unk start");
    let ur = db
        .apply_item_event(
            &unk_pid,
            &ur.id,
            ur.rev,
            &ItemEvent::StartAccepted {
                run: "run-unk-1".to_string(),
            },
            &ts_iso(-130),
        )
        .expect("unk acc");
    let ur = db
        .apply_item_event(
            &unk_pid,
            &ur.id,
            ur.rev,
            &ItemEvent::RunDone {
                sha: missing_sha.clone(),
            },
            &ts_iso(-120),
        )
        .expect("unk done");
    let ur = db
        .apply_item_event(
            &unk_pid,
            &ur.id,
            ur.rev,
            &ItemEvent::Published {
                pr: PrRef {
                    number: 78,
                    url: "https://example.invalid/pr/78".to_string(),
                    head_sha: missing_sha.clone(),
                },
            },
            &ts_iso(-110),
        )
        .expect("unk pub");
    let ur = db
        .apply_item_event(
            &unk_pid,
            &ur.id,
            ur.rev,
            &ItemEvent::GatesEvaluated {
                report: GateReport {
                    passed: true,
                    head_sha: missing_sha.clone(),
                    reviewable_lines: 10,
                    reviewable_files: 1,
                    protected_paths: vec![],
                    diff_integrity: DiffIntegrity::Complete,
                    failure_reason: None,
                    comment_policy_violations: 0,
                    comment_policy_summary: vec![],
                },
                at: now_ts - 100,
            },
            &ts_iso(-100),
        )
        .expect("unk gates");
    let ur = db
        .apply_item_event(
            &unk_pid,
            &ur.id,
            ur.rev,
            &ItemEvent::CiObserved {
                status: CiStatus::Green,
            },
            &ts_iso(-90),
        )
        .expect("unk ci");
    db.apply_item_event(
        &unk_pid,
        &ur.id,
        ur.rev,
        &ItemEvent::MergedObserved {
            sha: missing_sha,
            watch_main_ci: false,
            at: now_ts - 80,
        },
        &ts_iso(-80),
    )
    .expect("unk merged");

    let (st, unk_sc) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{unk_pid}/factory/scorecard?days=30"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(unk_sc["reverted"], 0);
    assert_eq!(unk_sc["revertScan"]["available"], false);
    assert_eq!(unk_sc["revertScan"]["reason"], "merge_timestamp_unknown");
    assert_eq!(unk_sc["metrics"]["revert_rate_14d"], Value::Null);
    let sc_stages = unk_sc["stageDurations"]
        .as_array()
        .expect("scorecard stageDurations array");
    assert!(!sc_stages.is_empty());
    assert!(
        sc_stages
            .iter()
            .any(|s| s["stage"] == "building" && s["itemCount"].as_i64().unwrap_or(0) >= 1),
        "unexpected scorecard stageDurations: {sc_stages:?}"
    );

    let (item_st, item_detail) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{unk_pid}/factory/items/{}", ur.id),
        None,
    )
    .await;
    assert_eq!(item_st, StatusCode::OK);
    let item_stages = item_detail["stageDurations"]
        .as_array()
        .expect("item stageDurations array");
    assert!(
        item_stages
            .iter()
            .any(|s| s["stage"] == "queued" && s["durationMs"] == 10_000)
    );
    assert!(
        item_stages
            .iter()
            .any(|s| s["stage"] == "building" && s["durationMs"] == 20_000)
    );
    assert!(
        item_stages
            .iter()
            .any(|s| s["stage"] == "verifying" && s["durationMs"] == 30_000)
    );
    assert!(
        item_stages
            .iter()
            .any(|s| s["stage"] == "ready" && s["durationMs"] == 10_000)
    );
    assert_eq!(item_detail["totalDurationMs"], 70_000);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
