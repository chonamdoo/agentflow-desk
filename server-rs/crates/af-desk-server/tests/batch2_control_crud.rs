#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch2::automations_github_qa::validate_ssrf_remote_image_url;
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
    let run_id = run["id"].as_str().expect("run_id").to_string();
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
    let (st, body) = send_req(
        port,
        "POST",
        "/api/remote-image",
        Some(&json!({ "url": "https://93.184.216.34/pic.png" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body["error"]["code"], "capability_unavailable");
    assert_eq!(body["error"]["capability"], "images.remote_fetch");
    let (st, body) = send_req(port, "GET", "/api/remote-image/grant-1", None).await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body["error"]["code"], "capability_unavailable");
    assert_eq!(body["error"]["capability"], "images.remote_fetch");

    let (st, _) = send_req(port, "POST", "/api/auth/ws-ticket", Some(&json!({}))).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send_req(port, "POST", "/api/af/unknown-bad-op", Some(&json!({}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    srv_task.abort();
    state.release_lock();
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
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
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

    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let srv_task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });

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
    let lines: Vec<&str> = logged.lines().collect();
    assert_eq!(
        lines,
        vec![
            format!("project remove {}", repo_cleanup.display()),
            "reconcile".to_string(),
            format!("project remove {}", repo_cleanup.display()),
            "project remove proj-unfinished".to_string(),
        ]
    );

    srv_task.abort();
    state.release_lock();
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

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-b2-autonomy".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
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
        Some(&json!({ "projectId": pid, "provider": "codex" })),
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
        Some(&json!({ "projectId": pid, "provider": "codex" })),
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
        Some(&json!({ "projectId": pid, "provider": "claude" })),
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
        Some(&json!({ "projectId": pid, "provider": "codex" })),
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
        Some(&json!({ "projectId": pid, "provider": "claude" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(sess_reset["session"]["autonomy"], "auto");

    srv_task.abort();
    state.release_lock();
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
