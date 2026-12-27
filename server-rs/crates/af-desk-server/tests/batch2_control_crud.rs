#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch2::automations_github_qa::{
    MAX_REMOTE_IMAGE_BYTES, validate_ssrf_remote_image_url,
};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-b2-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn send_req(
    port: u16,
    method: &str,
    path: &str,
    json_body: Option<&Value>,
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
    let bytes = match json_body {
        Some(v) => bytes::Bytes::from(serde_json::to_vec(v).expect("encode")),
        None => bytes::Bytes::new(),
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    if json_body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(Full::new(bytes)).expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn batch2_control_crud_af_compositions_secrets_ssrf_and_qa() {
    let root = temp_dir("e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b2".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-b2".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let server = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg,
        root.join("discovery-home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = server.port();

    let (st, created_proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_dir.display().to_string(), "name": "B2Proj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created_proj["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();

    let (st, patched) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "pinned": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched["pinned"], true);

    let (st, _) = send_req(
        port,
        "PUT",
        "/api/projects/order",
        Some(&json!({ "projectIds": [pid] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, settings) = send_req(
        port,
        "PATCH",
        "/api/settings",
        Some(&json!({ "locale": "en" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(settings["locale"], "en");

    let (st, wrote) = send_req(
        port,
        "PUT",
        "/api/files",
        Some(&json!({
            "root": "project",
            "projectId": pid,
            "path": "notes.txt",
            "content": "v1"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sha1 = wrote["sha256"].as_str().expect("sha").to_string();

    let (st, _) = send_req(
        port,
        "PUT",
        "/api/files",
        Some(&json!({
            "root": "project",
            "projectId": pid,
            "path": "notes.txt",
            "content": "v2",
            "expectedSha256": "0000"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = send_req(
        port,
        "PUT",
        "/api/files",
        Some(&json!({
            "root": "project",
            "projectId": pid,
            "path": "notes.txt",
            "content": "v2",
            "expectedSha256": sha1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_req(
        port,
        "PUT",
        "/api/files",
        Some(&json!({ "root": "claude", "path": ".credentials.json", "content": "{}" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, _) = send_req(
        port,
        "PUT",
        "/api/secrets/openai_api_key",
        Some(&json!({ "value": "sk-secret-value-never-echo" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, secrets_list) = send_req(port, "GET", "/api/secrets", None).await;
    assert_eq!(st, StatusCode::OK);
    let secrets_str = secrets_list.to_string();
    assert!(secrets_str.contains("openai_api_key"));
    assert!(!secrets_str.contains("sk-secret-value-never-echo"));

    let af_bin_dir = repo_dir.join(".agent-flow").join("bin");
    fs::create_dir_all(&af_bin_dir).expect("mkdir .agent-flow/bin");
    let af_mock = af_bin_dir.join("af");
    fs::write(
        &af_mock,
        "#!/bin/sh\n\
         file=\"$4\"\n\
         if grep -q 'INVALID_YAML' \"$file\"; then\n\
           echo '{\"ok\":false,\"digest\":\"0000000000000000000000000000000000000000000000000000000000000000\",\"errors\":[{\"code\":\"V02\",\"message\":\"invalid node in graph\"}]}'\n\
           exit 2\n\
         fi\n\
         echo '{\"ok\":true,\"digest_expanded\":\"exp1\",\"fuel_bound\":4,\"expanded\":{\"id\":\"comp1\",\"version\":1,\"entry\":\"spec\",\"nodes\":[{\"name\":\"spec\",\"kind\":\"spec\",\"phase\":\"spec_pending\",\"scope\":\"run\",\"collector\":false,\"params\":{}},{\"name\":\"done\",\"kind\":\"done\",\"phase\":null,\"scope\":\"run\",\"collector\":false,\"params\":{\"disposition\":\"pr\"}}],\"edges\":[{\"from\":\"spec\",\"key\":\"baselined\",\"to\":\"done\",\"class\":\"forward\",\"collector\":null,\"generated\":false}]},\"errors\":[]}'\n",
    )
    .expect("write mock af");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&af_mock, fs::Permissions::from_mode(0o755)).expect("chmod mock af");
    }

    let kit_dir = repo_dir.join(".git").join("agent-flow").join("kit");
    fs::create_dir_all(&kit_dir).expect("mkdir kit");
    fs::write(
        kit_dir.join("kit.json"),
        json!({ "version": "2.5.0", "capabilities": ["afdesk/5"] }).to_string(),
    )
    .expect("write kit.json");

    let (st, list_before) = send_req(
        port,
        "GET",
        &format!("/api/af/compositions?project={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list_before["kit"]["supportsCustomWorkflows"], true);
    assert_eq!(
        list_before["builtins"].as_array().expect("builtins").len(),
        7
    );
    assert_eq!(list_before["customs"].as_array().expect("customs").len(), 0);

    let (st, check_ok) = send_req(
        port,
        "POST",
        "/api/af/compositions/check",
        Some(&json!({ "project": pid, "yaml": "id: comp1\nversion: 1\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(check_ok["ok"], true);
    assert_eq!(check_ok["disposition"], "pr");

    let (st, check_bad) = send_req(
        port,
        "POST",
        "/api/af/compositions/check",
        Some(&json!({ "project": pid, "yaml": "INVALID_YAML\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(check_bad["ok"], false);
    assert_eq!(check_bad["errors"][0]["code"], "V02");

    let (st, builtin_ro) = send_req(
        port,
        "PUT",
        "/api/af/compositions/core-stage1",
        Some(&json!({ "project": pid, "yaml": "id: core-stage1\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(builtin_ro["error"]["code"], "builtin_composition_readonly");

    let (st, comp_invalid) = send_req(
        port,
        "PUT",
        "/api/af/compositions/comp1",
        Some(&json!({ "project": pid, "yaml": "INVALID_YAML\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(comp_invalid["error"]["code"], "composition_invalid");

    let (st, comp) = send_req(
        port,
        "PUT",
        "/api/af/compositions/comp1",
        Some(&json!({ "project": pid, "yaml": "id: comp1\nversion: 1\n", "expectedSha256": Value::Null })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(comp["relPath"], ".agent-flow/compositions/comp1.yaml");
    let csha = comp["sha256"].as_str().expect("csha").to_string();

    let (st, conflict) = send_req(
        port,
        "PUT",
        "/api/af/compositions/comp1",
        Some(&json!({ "project": pid, "expectedSha256": "0000000000000000000000000000000000000000000000000000000000000000", "yaml": "id: comp1\nversion: 1\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "composition_conflict");
    assert_eq!(conflict["currentSha256"], csha);

    let (st, comp_updated) = send_req(
        port,
        "PUT",
        "/api/af/compositions/comp1",
        Some(&json!({ "project": pid, "expectedSha256": csha, "yaml": "id: comp1\nversion: 1\nkind: graph\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_ne!(comp_updated["sha256"], csha);

    let (st, list_after) = send_req(
        port,
        "GET",
        &format!("/api/af/compositions?project={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list_after["customs"].as_array().expect("customs").len(), 1);
    assert_eq!(list_after["customs"][0]["id"], "comp1");

    let (st, deleted) = send_req(
        port,
        "DELETE",
        &format!("/api/af/compositions/comp1?project={pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(deleted["deleted"], true);

    let (st, _) = send_req(
        port,
        "PATCH",
        "/api/settings",
        Some(&json!({
            "af": {
                "workflowDefaults": {
                    "core-stage1": {
                        "provider": "claude-code",
                        "model": "opus",
                        "effort": "high",
                        "steps": {
                            "work": {
                                "provider": "codex",
                                "model": "gpt-5.4",
                                "effort": "xhigh"
                            }
                        }
                    }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, resolved_models) = send_req(
        port,
        "POST",
        "/api/af/compositions/resolve-models",
        Some(&json!({
            "flowKey": "core-stage1",
            "stepIds": ["work", "review"],
            "fallbackProvider": "antigravity"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(resolved_models["default"]["provider"], "claude");
    assert_eq!(resolved_models["default"]["model"], "opus");
    assert_eq!(resolved_models["steps"]["work"]["provider"], "codex");
    assert_eq!(resolved_models["steps"]["work"]["model"], "gpt-5.4");
    assert_eq!(resolved_models["steps"]["work"]["effort"], "xhigh");
    assert_eq!(resolved_models["steps"]["work"]["inherited"], false);
    assert_eq!(resolved_models["steps"]["review"]["provider"], "claude");
    assert_eq!(resolved_models["steps"]["review"]["model"], "opus");
    assert_eq!(resolved_models["steps"]["review"]["inherited"], true);

    let (st, auto) = send_req(
        port,
        "POST",
        "/api/automations",
        Some(&json!({ "name": "Hourly", "trigger": {}, "action": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let auid = auto["id"].as_str().expect("auid").to_string();
    let (st, run) = send_req(
        port,
        "POST",
        &format!("/api/automations/{auid}/run"),
        Some(&json!({ "projectId": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(run["status"], "started");
    let run_id = run["run"]["id"].as_str().expect("run_id").to_string();
    let (st, cancelled) = send_req(
        port,
        "POST",
        &format!("/api/automations/runs/{run_id}/cancel"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cancelled["status"], "cancelled");

    let (st, qa) = send_req(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({ "projectId": pid, "commitSha": "deadbeef" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let qid = qa["requestId"].as_str().expect("qid").to_string();
    let (st, approved) = send_req(
        port,
        "POST",
        &format!("/api/qa/requests/{qid}/approve"),
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(approved["state"], "approved");

    assert!(validate_ssrf_remote_image_url("http://127.0.0.1/a.png").is_err());
    assert!(validate_ssrf_remote_image_url("http://169.254.169.254/latest").is_err());
    assert!(validate_ssrf_remote_image_url("http://localhost:8080/a.png").is_err());
    assert!(validate_ssrf_remote_image_url("file:///etc/passwd").is_err());

    let (st, _) = send_req(port, "POST", "/api/auth/ws-ticket", Some(&json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(port, "POST", "/api/af/unknown-bad-op", Some(&json!({}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn batch2_af_project_add_remove_install_argv_and_registration_sync() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp_dir("af-proj-ops");
    let data_dir = root.join("home");
    let lock_dir = root.join("lock");
    let state_root = root.join("state-root");
    let repo_dir = root.join("sample-repo");
    fs::create_dir_all(&data_dir).expect("home");
    fs::create_dir_all(&state_root).expect("state-root");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo .git");

    let args_log = root.join("af-args.log");
    let fake_af = root.join("af-stub");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"state-root\" ]; then\n\
           echo '{{\"resolved\":\"{}\"}}'\n\
           exit 0\n\
         fi\n\
         case \"$1\" in --version|capabilities) exit 0 ;; esac\n\
         printf '%s\\n' \"$*\" >> \"{}\"\n\
         if [ \"$1\" = \"project\" ] && [ \"$2\" = \"add\" ]; then\n\
           printf '{{\"added\":true,\"kit\":{{\"action\":\"installed\",\"capabilities\":[\"afdesk/5\"],\"differs_from_machine\":false,\"digest\":\"{sha}\",\"version\":\"2.0.0\"}},\"project\":{{\"id\":\"proj-added-1\",\"path\":\"%s\"}}}}\\n' \"$3\"\n\
           exit 0\n\
         fi\n\
         echo '{{\"ok\":true}}'\n",
        state_root.display(),
        args_log.display(),
        sha = "a".repeat(64),
    );
    fs::write(&fake_af, script).expect("write af-stub");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod af-stub");
    fs::write(
        data_dir.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": fake_af.display().to_string() } }).to_string(),
    )
    .expect("write tools.lock.json");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b2".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-b2-proj".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });

    let (st, missing_path_err) =
        send_req(port, "POST", "/api/af/project-add", Some(&json!({}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(missing_path_err["error"]["code"], "invalid_request");

    let repo_str = repo_dir.display().to_string();
    let (st, add_res) = send_req(
        port,
        "POST",
        "/api/af/project-add",
        Some(&json!({ "path": repo_str })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(add_res["code"], 0);
    assert_eq!(add_res["registration"]["project"]["id"], "proj-added-1");
    assert_eq!(add_res["registration"]["project"]["path"], repo_str);

    let (st, projects) = send_req(port, "GET", "/api/projects", None).await;
    assert_eq!(st, StatusCode::OK);
    let list = projects.as_array().expect("projects array");
    assert!(
        list.iter()
            .any(|p| p["id"] == "proj-added-1" && p["path"] == repo_str),
        "project-add must sync project into Desk SQLite DB: {projects}"
    );

    let (st, rem_res) = send_req(
        port,
        "POST",
        "/api/af/project-remove",
        Some(&json!({ "id": "proj-added-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rem_res["code"], 0);

    let (st, projects_after_remove) = send_req(port, "GET", "/api/projects", None).await;
    assert_eq!(st, StatusCode::OK);
    let list_after = projects_after_remove.as_array().expect("projects array");
    assert!(
        !list_after.iter().any(|p| p["id"] == "proj-added-1"),
        "project-remove must archive project in Desk SQLite DB: {projects_after_remove}"
    );

    let (st, inst_res) = send_req(
        port,
        "POST",
        "/api/af/install",
        Some(&json!({ "path": repo_str, "removeV1Registrations": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(inst_res["code"], 0);

    let logged = fs::read_to_string(&args_log).expect("read args log");
    let lines: Vec<&str> = logged.lines().collect();
    assert_eq!(
        lines,
        vec![
            format!("project add {repo_str}"),
            "project remove proj-added-1".to_string(),
            format!("install --root {repo_str} --remove-v1-registrations"),
        ]
    );

    srv_task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn batch2_af_state_root_tools_lock_resolution_without_home_lock() {
    use std::os::unix::fs::PermissionsExt;

    use af_desk_server::routes_batch2::af_cli::{
        AfCallKind, AfInvokeOptions, default_xdg_af_state_root_if_locked_from, invoke_af_with_env,
    };

    let root = temp_dir("af-xdg-lock");
    let data_dir = root.join("home");
    let fake_user_home = root.join("user-home");
    let state_root = fake_user_home.join(".local/state/agent-flow");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("home");
    fs::create_dir_all(&state_root).expect("state_root");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo .git");

    assert_eq!(
        default_xdg_af_state_root_if_locked_from(None, Some(fake_user_home.to_str().unwrap())),
        None
    );

    let fake_af = root.join("af-stub");
    fs::write(
        &fake_af,
        "#!/bin/sh\necho \"$1 $2 $3|STATE=$AGENT_FLOW_STATE_ROOT\"\n",
    )
    .expect("write af-stub");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod");
    fs::write(
        state_root.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": fake_af.display().to_string() } }).to_string(),
    )
    .expect("write state root lock");

    let discovered =
        default_xdg_af_state_root_if_locked_from(None, Some(fake_user_home.to_str().unwrap()))
            .expect("discovered default state root");
    assert_eq!(discovered, state_root.display().to_string());

    let out = invoke_af_with_env(
        AfInvokeOptions {
            home_dir: &data_dir,
            cwd: &data_dir,
            argv: &[
                "project".to_string(),
                "add".to_string(),
                repo_dir.display().to_string(),
            ],
            kind: AfCallKind::Write,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: None,
        },
        None,
        Some(&discovered),
    )
    .await
    .expect("invoke_af_with_env should resolve state root tools.lock.json");
    assert_eq!(out.code, Some(0));
    assert!(
        out.stdout
            .contains(&format!("project add {}", repo_dir.display()))
    );
    assert!(
        out.stdout
            .contains(&format!("STATE={}", state_root.display()))
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn batch2_af_project_remove_reconciles_pending_cleanup_and_archives_by_path() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp_dir("af-proj-remove-reconcile");
    let data_dir = root.join("home");
    let lock_dir = root.join("lock");
    let state_root = root.join("state-root");
    let repo_cleanup = root.join("repo-cleanup");
    let repo_unfinished = root.join("repo-unfinished");
    let reconciled_flag = root.join("reconciled.flag");
    fs::create_dir_all(&data_dir).expect("home");
    fs::create_dir_all(&state_root).expect("state-root");
    fs::create_dir_all(repo_cleanup.join(".git")).expect("repo_cleanup .git");
    fs::create_dir_all(repo_unfinished.join(".git")).expect("repo_unfinished .git");

    let args_log = root.join("af-args.log");
    let fake_af = root.join("af-stub");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"state-root\" ]; then\n\
           echo '{{\"resolved\":\"{}\"}}'\n\
           exit 0\n\
         fi\n\
         case \"$1\" in --version|capabilities) exit 0 ;; esac\n\
         printf '%s\\n' \"$*\" >> \"{}\"\n\
         if [ \"$1\" = \"reconcile\" ]; then\n\
           touch \"{}\"\n\
           echo '{{\"ok\":true}}'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"project\" ] && [ \"$2\" = \"remove\" ] && [ \"$3\" = \"{}\" ]; then\n\
           if [ ! -f \"{}\" ]; then\n\
             echo 'af: project_busy: 1 pending cleanup item(s)' >&2\n\
             exit 2\n\
           fi\n\
           echo '{{\"removed\":true}}'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"project\" ] && [ \"$2\" = \"remove\" ] && [ \"$3\" = \"proj-unfinished\" ]; then\n\
           echo 'af: project_busy: 1 unfinished runs, 1 pending cleanup' >&2\n\
           exit 2\n\
         fi\n\
         echo '{{\"ok\":true}}'\n",
        state_root.display(),
        args_log.display(),
        reconciled_flag.display(),
        repo_cleanup.display(),
        reconciled_flag.display(),
    );
    fs::write(&fake_af, script).expect("write af-stub");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod af-stub");
    fs::write(
        data_dir.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": fake_af.display().to_string() } }).to_string(),
    )
    .expect("write tools.lock.json");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b2".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-b2-reconcile".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let server = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg,
        root.join("discovery-home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = server.port();
    let state = server.state();
    let db = state.db.as_ref().expect("db");
    db.create_project(&json!({
        "id": "proj-cleanup",
        "name": "CleanupRepo",
        "path": repo_cleanup.display().to_string(),
    }))
    .expect("seed proj-cleanup");
    db.create_project(&json!({
        "id": "proj-unfinished",
        "name": "UnfinishedRepo",
        "path": repo_unfinished.display().to_string(),
    }))
    .expect("seed proj-unfinished");

    let (st, rem_cleanup) = send_req(
        port,
        "POST",
        "/api/af/project-remove",
        Some(&json!({ "id": repo_cleanup.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rem_cleanup["code"], 0);

    let (st, rem_unfinished) = send_req(
        port,
        "POST",
        "/api/af/project-remove",
        Some(&json!({ "id": "proj-unfinished" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rem_unfinished["code"], 2);

    let (st, projects) = send_req(port, "GET", "/api/projects", None).await;
    assert_eq!(st, StatusCode::OK);
    let list = projects.as_array().expect("projects array");
    assert!(
        !list.iter().any(|p| p["id"] == "proj-cleanup"),
        "proj-cleanup should be archived after reconcile+retry: {projects}"
    );
    assert!(
        list.iter().any(|p| p["id"] == "proj-unfinished"),
        "proj-unfinished should remain active when removal is blocked by unfinished runs: {projects}"
    );

    let logged = fs::read_to_string(&args_log).expect("read args log");
    let lines: Vec<&str> = logged
        .lines()
        .filter(|line| {
            !matches!(
                *line,
                "status --project proj-unfinished --board"
                    | "status --project proj-cleanup --board"
            )
        })
        .collect();
    assert_eq!(
        lines,
        vec![
            format!("project remove {}", repo_cleanup.display()),
            "reconcile".to_string(),
            format!("project remove {}", repo_cleanup.display()),
            "project remove proj-unfinished".to_string(),
        ]
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn patch_project_autonomy_validates_and_drives_session_creation_inheritance() {
    let root = temp_dir("proj-autonomy");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b2-autonomy".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-b2-autonomy".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let server = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg,
        root.join("discovery-home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = server.port();

    let (st, created_proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_dir.display().to_string(), "name": "AutonomyProj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created_proj["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();
    assert_eq!(created_proj["project"]["autonomy"], Value::Null);
    assert_eq!(created_proj["project"]["autonomyMode"], "assisted");

    let (st, bad_patch) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "autonomy": "assisted" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_patch["error"]["code"], "invalid_autonomy");

    let (st, sess_default) = send_req(
        port,
        "POST",
        "/api/sessions",
        Some(&json!({ "projectId": pid, "role": "worker", "provider": "codex" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(sess_default["session"]["autonomy"], "auto");

    let (st, patched_sup) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "autonomy": "supervised" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched_sup["autonomy"], "supervised");

    let (st, sess_sup) = send_req(
        port,
        "POST",
        "/api/sessions",
        Some(&json!({ "projectId": pid, "role": "worker", "provider": "codex" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(sess_sup["session"]["autonomy"], "supervised");

    let (st, patched_full) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "autonomy": "full" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched_full["autonomy"], "full");

    let (st, sess_full) = send_req(
        port,
        "POST",
        "/api/sessions",
        Some(&json!({ "projectId": pid, "role": "worker", "provider": "claude" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(sess_full["session"]["autonomy"], "full");

    let (st, patched_ro) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "autonomy": "read_only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched_ro["autonomy"], "read_only");

    let (st, sess_ro) = send_req(
        port,
        "POST",
        "/api/sessions",
        Some(&json!({ "projectId": pid, "role": "worker", "provider": "codex" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(sess_ro["session"]["autonomy"], "read_only");

    let (st, patched_null) = send_req(
        port,
        "PATCH",
        &format!("/api/projects/{pid}"),
        Some(&json!({ "autonomy": null })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(patched_null["autonomy"], Value::Null);

    let (st, sess_reset) = send_req(
        port,
        "POST",
        "/api/sessions",
        Some(&json!({ "projectId": pid, "role": "worker", "provider": "claude" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(sess_reset["session"]["autonomy"], "auto");

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn github_dispatch_precedes_qa_for_qa_requests_github_approve() {
    let root = temp_dir("github-dispatch-qa");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b2".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-b2-gh-qa".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });

    let (st, created_proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_dir.display().to_string(), "name": "GhQaProj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created_proj["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();

    let (st, created_qa) = send_req(
        port,
        "POST",
        "/api/qa/requests",
        Some(&json!({
            "requestId": "github",
            "projectId": pid,
            "afRun": "run-gh-dispatch",
            "commitSha": "deadbeef"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(created_qa["requestId"], "github");
    assert_eq!(created_qa["state"], "draft");

    let (st, body) = send_req(
        port,
        "POST",
        "/api/qa/requests/github/approve",
        Some(&json!({ "approvedBy": "owner" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "unexpected body: {body}");
    assert_eq!(body["error"]["code"], "not_found");

    let (st, list_body) = send_req(port, "GET", "/api/qa/requests", None).await;
    assert_eq!(st, StatusCode::OK);
    let stored = list_body["requests"]
        .as_array()
        .expect("requests array")
        .iter()
        .find(|item| item["requestId"] == "github")
        .expect("github qa request present");
    assert_eq!(stored["state"], "draft");

    srv_task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

const REMOTE_IMAGE_PUBLIC_HOST: &str = "203.0.113.10";
const REMOTE_IMAGE_PNG: &[u8] = b"\x89PNG\r\n\x1a\nremote-image-test-bytes";

async fn send_raw(
    port: u16,
    method: &str,
    path: &str,
    json_body: Option<&Value>,
) -> (StatusCode, http::HeaderMap, Vec<u8>) {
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
        Some(v) => bytes::Bytes::from(serde_json::to_vec(v).expect("encode")),
        None => bytes::Bytes::new(),
    };
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    if json_body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let resp = sender
        .send_request(builder.body(Full::new(bytes)).expect("req"))
        .await
        .expect("send");
    let status = resp.status();
    let headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes()
        .to_vec();
    (status, headers, raw)
}

fn remote_image_upstream_reply(path: &str, port: u16) -> Vec<u8> {
    let redirect = |location: String| {
        format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .into_bytes()
    };
    let ok = |content_type: Option<&str>, body: &[u8], with_length: bool| {
        let mut head = "HTTP/1.1 200 OK\r\nConnection: close\r\n".to_string();
        if let Some(ct) = content_type {
            head.push_str(&format!("Content-Type: {ct}\r\n"));
        }
        if with_length {
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("\r\n");
        let mut out = head.into_bytes();
        out.extend_from_slice(body);
        out
    };
    let oversized = vec![0u8; MAX_REMOTE_IMAGE_BYTES + 1];
    match path.split('?').next().unwrap_or_default() {
        "/ok.png" => ok(Some("image/png"), REMOTE_IMAGE_PNG, true),
        "/early-hints.png" => {
            let mut out =
                b"HTTP/1.1 103 Early Hints\r\nLink: </ok.png>; rel=preload\r\n\r\n".to_vec();
            out.extend(ok(Some("image/png"), REMOTE_IMAGE_PNG, true));
            out
        }
        "/redirect-ok" => redirect("/ok.png".to_string()),
        "/redirect-loopback" => redirect(format!("http://127.0.0.1:{port}/ok.png")),
        "/redirect-private" => redirect(format!("http://10.0.0.7:{port}/ok.png")),
        "/redirect-metadata" => redirect("http://169.254.169.254/latest/meta-data".to_string()),
        "/redirect-localhost" => redirect(format!("http://localhost:{port}/ok.png")),
        "/loop" => redirect("/loop".to_string()),
        "/big.png" => ok(Some("image/png"), &oversized, true),
        "/big-stream.png" => ok(Some("image/png"), &oversized, false),
        "/page.html" => ok(Some("text/html; charset=utf-8"), b"<html></html>", true),
        "/untyped" => ok(None, REMOTE_IMAGE_PNG, true),
        _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
    }
}

async fn spawn_remote_image_upstream() -> (u16, Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind upstream");
    let port = listener.local_addr().expect("upstream addr").port();
    let hits = Arc::new(std::sync::Mutex::new(Vec::new()));
    let recorded = Arc::clone(&hits);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let recorded = Arc::clone(&recorded);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&buf).into_owned();
                let path = head
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                recorded.lock().expect("hits").push(path.clone());
                let _ = stream
                    .write_all(&remote_image_upstream_reply(&path, port))
                    .await;
                let _ = stream.shutdown().await;
            });
        }
    });
    (port, hits)
}

async fn fetch_remote_image_via_grant(
    port: u16,
    url: &str,
) -> (StatusCode, http::HeaderMap, Vec<u8>) {
    let (st, grant) = send_req(
        port,
        "POST",
        "/api/remote-image",
        Some(&json!({ "url": url })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{url}: {grant}");
    let id = grant["id"].as_str().expect("grant id").to_string();
    send_raw(port, "GET", &format!("/api/remote-image/{id}"), None).await
}

fn error_code(bytes: &[u8]) -> String {
    serde_json::from_slice::<Value>(bytes).unwrap_or(Value::Null)["error"]["code"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn hit_count(hits: &std::sync::Mutex<Vec<String>>, path: &str) -> usize {
    hits.lock()
        .expect("hits")
        .iter()
        .filter(|p| *p == path)
        .count()
}

#[tokio::test]
async fn remote_image_fetch_requires_single_use_grant_and_blocks_private_hosts() {
    let root = temp_dir("remote-image");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b2".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-b2-remote-image".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });

    let (up_port, hits) = spawn_remote_image_upstream().await;
    let up_addr: std::net::SocketAddr = format!("127.0.0.1:{up_port}").parse().expect("addr");
    state.batch2_state.set_test_remote_image_connect_override(
        &format!("{REMOTE_IMAGE_PUBLIC_HOST}:{up_port}"),
        Some(up_addr),
    );
    let public = |path: &str| format!("http://{REMOTE_IMAGE_PUBLIC_HOST}:{up_port}{path}");

    for blocked in [
        format!("http://127.0.0.1:{up_port}/ok.png"),
        format!("http://localhost:{up_port}/ok.png"),
        format!("http://[::1]:{up_port}/ok.png"),
        format!("http://10.0.0.7:{up_port}/ok.png"),
        format!("http://192.168.1.20:{up_port}/ok.png"),
        "http://169.254.169.254/latest/meta-data".to_string(),
        format!("http://[::ffff:127.0.0.1]:{up_port}/ok.png"),
        "file:///etc/passwd".to_string(),
    ] {
        let (st, body) = send_req(
            port,
            "POST",
            "/api/remote-image",
            Some(&json!({ "url": blocked })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{blocked}: {body}");
        assert_eq!(body["error"]["code"], "ssrf_blocked", "{blocked}: {body}");
    }
    assert!(hits.lock().expect("hits").is_empty());

    let (st, _, body) =
        send_raw(port, "GET", "/api/remote-image/never-issued-grant-id", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(error_code(&body), "image_not_found");
    let (st, _, _) = send_raw(
        port,
        "GET",
        &format!("/api/remote-image?url={}", public("/ok.png")),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert!(hits.lock().expect("hits").is_empty());

    let (st, grant) = send_req(
        port,
        "POST",
        "/api/remote-image",
        Some(&json!({ "url": public("/ok.png") })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{grant}");
    let id = grant["id"].as_str().expect("grant id").to_string();
    assert!(
        (16..=64).contains(&id.len())
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "{id}"
    );
    let expires_at =
        chrono::DateTime::parse_from_rfc3339(grant["expiresAt"].as_str().expect("expiresAt"))
            .expect("expiresAt is RFC 3339");
    assert!(expires_at > chrono::Utc::now());
    assert!(hits.lock().expect("hits").is_empty());

    let (st, headers, body) = send_raw(port, "GET", &format!("/api/remote-image/{id}"), None).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(body, REMOTE_IMAGE_PNG);
    assert_eq!(headers["content-type"], "image/png");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(
        headers["content-security-policy"],
        "default-src 'none'; style-src 'unsafe-inline'; sandbox"
    );
    assert_eq!(hit_count(&hits, "/ok.png"), 1);
    let (st, _, body) = send_raw(port, "GET", &format!("/api/remote-image/{id}"), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(error_code(&body), "image_not_found");
    assert_eq!(hit_count(&hits, "/ok.png"), 1);

    let bracketed = "/ok.png?filter[w]=800";
    let (st, _, body) = fetch_remote_image_via_grant(port, &public(bracketed)).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(body, REMOTE_IMAGE_PNG);
    assert_eq!(hit_count(&hits, bracketed), 1);

    let (st, _, body) = fetch_remote_image_via_grant(port, &public("/early-hints.png")).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(body, REMOTE_IMAGE_PNG);

    let rebinding_host = "203.0.113.11";
    state.batch2_state.set_test_remote_image_resolution(
        &format!("{rebinding_host}:{up_port}"),
        Some(vec![up_addr]),
    );
    let (st, _, body) = fetch_remote_image_via_grant(
        port,
        &format!("http://{rebinding_host}:{up_port}/rebound.png"),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "{}",
        String::from_utf8_lossy(&body)
    );
    assert_eq!(error_code(&body), "ssrf_blocked");
    assert_eq!(hit_count(&hits, "/rebound.png"), 0);

    let (st, _, body) = fetch_remote_image_via_grant(port, &public("/redirect-ok")).await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(body, REMOTE_IMAGE_PNG);
    assert_eq!(hit_count(&hits, "/ok.png"), 2);

    for path in [
        "/redirect-loopback",
        "/redirect-private",
        "/redirect-metadata",
        "/redirect-localhost",
    ] {
        let (st, _, body) = fetch_remote_image_via_grant(port, &public(path)).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{path}: {}",
            String::from_utf8_lossy(&body)
        );
        assert_eq!(error_code(&body), "ssrf_blocked", "{path}");
        assert_eq!(hit_count(&hits, path), 1, "{path}");
    }
    assert_eq!(hit_count(&hits, "/ok.png"), 2);

    let (st, _, body) = fetch_remote_image_via_grant(port, &public("/loop")).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(&body), "fetch_failed");
    assert_eq!(hit_count(&hits, "/loop"), 4);

    for path in ["/big.png", "/big-stream.png"] {
        let (st, _, body) = fetch_remote_image_via_grant(port, &public(path)).await;
        assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE, "{path}");
        assert_eq!(error_code(&body), "too_large", "{path}");
    }

    for path in ["/page.html", "/untyped"] {
        let (st, _, body) = fetch_remote_image_via_grant(port, &public(path)).await;
        assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{path}");
        assert_eq!(error_code(&body), "not_an_image", "{path}");
    }

    let (st, _, body) = fetch_remote_image_via_grant(port, &public("/missing.png")).await;
    assert_eq!(st, StatusCode::BAD_GATEWAY);
    assert_eq!(error_code(&body), "fetch_failed");

    srv_task.abort();
    state.release_lock();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn remote_image_url_guard_blocks_reserved_ranges() {
    for blocked in [
        "http://0.1.2.3/a.png",
        "http://0.255.255.255/a.png",
        "http://198.18.0.1/a.png",
        "http://198.19.255.254/a.png",
        "http://240.0.0.1/a.png",
        "http://254.1.2.3/a.png",
        "http://[64:ff9b::808:808]/a.png",
        "http://[64:ff9b::7f00:1]/a.png",
        "http://[64:ff9b:1::808:808]/a.png",
        "http://[64:ff9b:1:ffff::1]/a.png",
        "http://[2002:808:808::1]/a.png",
        "http://[2002:7f00:1::1]/a.png",
    ] {
        assert!(
            validate_ssrf_remote_image_url(blocked).is_err(),
            "{blocked} must be blocked"
        );
    }
    for allowed in [
        "http://1.0.0.1/a.png",
        "http://198.17.255.254/a.png",
        "http://198.20.0.1/a.png",
        "http://203.0.113.10/a.png",
        "http://[64:ff9c::808:808]/a.png",
        "http://[64:ff9b:2::808:808]/a.png",
        "http://[2001:4860::8888]/a.png",
        "http://[2003::1]/a.png",
    ] {
        assert!(
            validate_ssrf_remote_image_url(allowed).is_ok(),
            "{allowed} must stay allowed"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn composition_put_rechecks_sha256_after_validation_and_delete_enforces_expected_sha256() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp_dir("comp-cas");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");

    let started_path = root.join("check.started");
    let release_fifo = root.join("check.release");
    let mkfifo_status = std::process::Command::new("mkfifo")
        .arg(&release_fifo)
        .status()
        .expect("mkfifo");
    assert!(mkfifo_status.success(), "mkfifo must succeed");

    let af_bin_dir = repo_dir.join(".agent-flow").join("bin");
    fs::create_dir_all(&af_bin_dir).expect("mkdir .agent-flow/bin");
    let af_mock = af_bin_dir.join("af");
    let script = format!(
        "#!/bin/sh\n\
         file=\"$4\"\n\
         if grep -q 'SLOW_CHECK' \"$file\"; then\n\
           printf '1\\n' > '{}'\n\
           read _ < '{}'\n\
         fi\n\
         echo '{{\"ok\":true,\"digest_expanded\":\"exp1\",\"fuel_bound\":4,\"expanded\":{{\"id\":\"race-comp\",\"version\":1,\"entry\":\"spec\",\"nodes\":[{{\"name\":\"spec\",\"kind\":\"spec\",\"phase\":\"spec_pending\",\"scope\":\"run\",\"collector\":false,\"params\":{{}}}},{{\"name\":\"done\",\"kind\":\"done\",\"phase\":null,\"scope\":\"run\",\"collector\":false,\"params\":{{\"disposition\":\"pr\"}}}}],\"edges\":[{{\"from\":\"spec\",\"key\":\"baselined\",\"to\":\"done\",\"class\":\"forward\",\"collector\":null,\"generated\":false}}]}},\"errors\":[]}}'\n",
        started_path.display(),
        release_fifo.display(),
    );
    fs::write(&af_mock, script).expect("write mock af");
    fs::set_permissions(&af_mock, fs::Permissions::from_mode(0o755)).expect("chmod mock af");

    let kit_dir = repo_dir.join(".git").join("agent-flow").join("kit");
    fs::create_dir_all(&kit_dir).expect("mkdir kit");
    fs::write(
        kit_dir.join("kit.json"),
        json!({ "version": "2.5.0", "capabilities": ["afdesk/5"] }).to_string(),
    )
    .expect("write kit.json");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b2".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-b2-cas".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let server = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg,
        root.join("discovery-home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = server.port();

    let (st, created_proj) = send_req(
        port,
        "POST",
        "/api/projects",
        Some(&json!({ "path": repo_dir.display().to_string(), "name": "CompCasProj" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created_proj["project"]["id"]
        .as_str()
        .expect("pid")
        .to_string();

    let (st, bad_id) = send_req(
        port,
        "PUT",
        "/api/af/compositions/BAD_ID",
        Some(&json!({ "project": pid, "yaml": "id: bad\nversion: 1\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_id["error"]["code"], "invalid_composition_id");

    let (st, missing_yaml) = send_req(
        port,
        "PUT",
        "/api/af/compositions/race-comp",
        Some(&json!({ "project": pid })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(missing_yaml["error"]["code"], "invalid_composition_yaml");

    let yaml_v1 = "id: race-comp\nversion: 1\n";
    let (st, created) = send_req(
        port,
        "PUT",
        "/api/af/compositions/race-comp",
        Some(&json!({ "project": pid, "yaml": yaml_v1, "expectedSha256": Value::Null })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sha_v1 = created["sha256"].as_str().expect("sha_v1").to_string();

    let slow_body = json!({
        "project": pid,
        "yaml": "id: race-comp\nversion: 1\nsummary: SLOW_CHECK\n",
        "expectedSha256": sha_v1,
    });
    let slow_put = tokio::spawn(async move {
        send_req(
            port,
            "PUT",
            "/api/af/compositions/race-comp",
            Some(&slow_body),
        )
        .await
    });

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while !started_path.exists() {
        assert!(
            !slow_put.is_finished(),
            "slow PUT exited before reaching af validation"
        );
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for slow PUT validation"
        );
        tokio::task::yield_now().await;
    }

    let yaml_v2 = "id: race-comp\nversion: 1\nkind: graph\n";
    let (st, fast_put) = send_req(
        port,
        "PUT",
        "/api/af/compositions/race-comp",
        Some(&json!({ "project": pid, "yaml": yaml_v2, "expectedSha256": sha_v1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sha_v2 = fast_put["sha256"].as_str().expect("sha_v2").to_string();
    assert_ne!(sha_v2, sha_v1);

    let (st, stale_delete) = send_req(
        port,
        "DELETE",
        &format!("/api/af/compositions/race-comp?project={pid}&expectedSha256={sha_v1}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(stale_delete["error"]["code"], "composition_conflict");
    assert_eq!(stale_delete["currentSha256"], sha_v2);

    tokio::fs::write(&release_fifo, "go\n")
        .await
        .expect("release slow PUT");
    let (st, slow_resp) = slow_put.await.expect("join slow PUT");
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(slow_resp["error"]["code"], "composition_conflict");
    assert_eq!(slow_resp["currentSha256"], sha_v2);

    let disk_yaml = fs::read_to_string(
        repo_dir
            .join(".agent-flow")
            .join("compositions")
            .join("race-comp.yaml"),
    )
    .expect("read composition after conflict");
    assert_eq!(disk_yaml, yaml_v2);

    for bad_body in [
        json!([]),
        json!("str"),
        json!(123),
        json!(true),
        Value::Null,
    ] {
        let (st, resp) = send_req(
            port,
            "DELETE",
            &format!("/api/af/compositions/race-comp?project={pid}"),
            Some(&bad_body),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "body={bad_body}: {resp}");
        assert_eq!(
            resp["error"]["code"], "invalid_request",
            "body={bad_body}: {resp}"
        );
    }
    assert!(
        repo_dir
            .join(".agent-flow")
            .join("compositions")
            .join("race-comp.yaml")
            .exists()
    );

    let (st, matched_delete) = send_req(
        port,
        "DELETE",
        &format!("/api/af/compositions/race-comp?project={pid}&expectedSha256={sha_v2}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(matched_delete["deleted"], true);
    assert!(
        !repo_dir
            .join(".agent-flow")
            .join("compositions")
            .join("race-comp.yaml")
            .exists()
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn archived_queue_patch_with_attachment_writes_zero_files_on_disk() {
    let root = temp_dir("archived-queue-patch-att");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b2".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-b2-archived-patch".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    };
    let server = af_desk_server::server::spawn_server_with_isolated_discovery(
        cfg,
        root.join("discovery-home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = server.port();
    let state = server.state();
    let db = state.db.as_ref().expect("db");

    for (role, expected_code) in [
        ("worker", "session_archived"),
        ("pm", "role_session_archived"),
    ] {
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "codex", "role": role, "cwd": "/tmp" }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let (msg, _) = db
            .enqueue_session_message_with_sender(
                &sess.id,
                &json!({ "text": "original" }),
                Some("human"),
                &[],
                None,
                None,
            )
            .expect("enqueue");
        db.set_session_archived(&sess.id, true)
            .expect("archive session");

        let (st, resp) = send_req(
            port,
            "PATCH",
            &format!("/api/sessions/{}/queue/{}", sess.id, msg.id),
            Some(&json!({
                "input": {
                    "text": "edited",
                    "attachments": [
                        {
                            "name": "leak.txt",
                            "mimeType": "text/plain",
                            "dataBase64": "aGVsbG8="
                        }
                    ]
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{role}: {resp}");
        assert_eq!(resp["error"]["code"], expected_code, "{role}: {resp}");

        let chat_att_root = data_dir.join("chat-attachments");
        let sess_dir = chat_att_root.join("sessions").join(&sess.id);
        let entry_count = if sess_dir.exists() {
            fs::read_dir(&sess_dir).expect("read sess dir").count()
        } else {
            0
        };
        assert_eq!(
            entry_count, 0,
            "{role}: orphaned attachment files in session dir"
        );
        fn count_files(dir: &std::path::Path) -> usize {
            if !dir.exists() {
                return 0;
            }
            let mut count = 0;
            for entry in fs::read_dir(dir).expect("read dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    count += count_files(&path);
                } else {
                    count += 1;
                }
            }
            count
        }
        assert_eq!(
            count_files(&chat_att_root),
            0,
            "{role}: orphaned attachment files under chat-attachments"
        );
        assert_eq!(
            db.list_queued_messages(&sess.id).expect("list")[0].input["text"],
            "original"
        );
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
