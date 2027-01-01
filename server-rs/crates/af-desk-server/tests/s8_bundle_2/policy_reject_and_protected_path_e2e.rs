#![forbid(unsafe_code)]

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "policy-p7-p8-e2e-test-token-0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-p7p8-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn test_config_with_mode(data_dir: &Path, lock_dir: &Path, host_mode: HostMode) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.7.14-p7p8-e2e".to_string(),
        host_mode,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-p7p8-e2e".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    }
}

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    test_config_with_mode(data_dir, lock_dir, HostMode::Normal)
}

async fn http_req_with_token(
    port: u16,
    token: Option<&str>,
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
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, format!("127.0.0.1:{port}"));
    if let Some(tok) = token {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    if !bytes.is_empty() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let req = builder
        .body(Full::new(Bytes::from(bytes)))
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

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    http_req_with_token(port, Some(TEST_TOKEN), method, path, body).await
}

#[tokio::test]
async fn p7_workflow_approval_reject_records_rejected_and_blocks_missing_approved() {
    let root = unique_temp_dir("p7-wf");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, bot) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "p7-bot",
            "slug": "p7-bot",
            "displayName": "P7 Bot",
            "agentHarness": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, wf) = http_req(
        port,
        Method::POST,
        "/api/bots/p7-bot/workflows",
        Some(json!({
            "workflowId": "p7-approval",
            "name": "P7 Approval",
            "enabled": true,
            "steps": [
                {
                    "stepName": "gate-1",
                    "kind": "ask_owner",
                    "question": "Approve deploy?",
                    "outputKey": "d1"
                },
                {
                    "stepName": "gate-2",
                    "kind": "ask_owner",
                    "question": "Approve publish?",
                    "outputKey": "d2"
                }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{wf}");

    let (st, started) = http_req(
        port,
        Method::POST,
        "/api/bots/p7-bot/workflows/p7-approval/run",
        Some(json!({ "workflowRunId": "p7run1" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();

    for bad_body in [
        json!({}),
        json!({ "output": {} }),
        json!({ "approved": "false" }),
        json!({ "approved": false, "output": { "approved": true } }),
    ] {
        let (st, bad) = http_req(
            port,
            Method::POST,
            &format!("/api/bots/workflows/p7run1/handoffs/{hid}/complete"),
            Some(bad_body.clone()),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "body={bad_body} resp={bad}");
        assert_eq!(bad["error"]["code"], "invalid_workflow_handoff", "{bad}");
    }

    let (st, rejected) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/workflows/p7run1/handoffs/{hid}/complete"),
        Some(json!({ "approved": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["workflowRun"]["status"], "CANCELLED", "{rejected}");
    assert_eq!(rejected["workflowRun"]["completedSteps"], 0, "{rejected}");
    let steps = rejected["steps"].as_array().expect("steps");
    assert!(
        steps
            .iter()
            .any(|s| s["stepIndex"] == 0 && s["status"] == "rejected"),
        "expected step 0 rejected in {rejected}"
    );
    assert!(
        !steps
            .iter()
            .any(|s| s["stepIndex"] == 0 && s["status"] == "succeeded"),
        "step 0 must not be succeeded in {rejected}"
    );
    assert!(
        !steps.iter().any(|s| s["stepIndex"] == 1),
        "step 1 must have 0 execution rows in {rejected}"
    );
    let handoffs = rejected["handoffs"].as_array().expect("handoffs");
    assert!(
        !handoffs.iter().any(|h| h["stepIndex"] == 1),
        "step 1 must have 0 handoffs in {rejected}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn p8_protected_paths_block_agent_config_write_and_execution_starts() {
    let root = unique_temp_dir("p8-prot");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");
    fs::create_dir_all(repo_dir.join("a")).expect("mkdir a");
    let git_cfg = repo_dir.join(".git/config");
    fs::write(&git_cfg, "[core]\n\trepositoryformatversion = 0\n").expect("seed .git/config");
    let before = fs::read_to_string(&git_cfg).expect("read seed");

    #[cfg(unix)]
    {
        symlink(repo_dir.join(".git"), repo_dir.join("git_link")).expect("symlink git_link");
        symlink(&git_cfg, repo_dir.join("git_cfg_link")).expect("symlink git_cfg_link");
        symlink(repo_dir.join("loop_b"), repo_dir.join("loop_a")).expect("symlink loop_a");
        symlink(repo_dir.join("loop_a"), repo_dir.join("loop_b")).expect("symlink loop_b");
    }

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "P8 Repo",
            "path": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let backups_dir = data_dir.join("backups").join("agent-config");
    let count_backup_files = |dir: &Path| -> usize {
        fs::read_dir(dir)
            .map(|rd| rd.flatten().count())
            .unwrap_or(0)
    };
    let backups_before = count_backup_files(&backups_dir);

    let mut forbidden_paths = vec![
        ".git/config",
        ".GIT/config",
        "a/../.git/config",
        ".git/hooks/pre-commit",
        ".agent-flow/state.json",
    ];
    #[cfg(unix)]
    {
        forbidden_paths.push("git_link/config");
        forbidden_paths.push("git_link/hooks/pre-commit");
        forbidden_paths.push("git_cfg_link");
    }

    for endpoint in ["/api/agent-config/file", "/api/files"] {
        for rel in &forbidden_paths {
            let (st, resp) = http_req(
                port,
                Method::PUT,
                endpoint,
                Some(json!({
                    "root": "project",
                    "projectId": pid,
                    "path": rel,
                    "content": "OVERWRITTEN\n"
                })),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::FORBIDDEN,
                "endpoint={endpoint} rel={rel} resp={resp}"
            );
            assert_eq!(
                resp["error"]["code"], "forbidden_file",
                "endpoint={endpoint} rel={rel} resp={resp}"
            );
        }
    }
    assert_eq!(fs::read_to_string(&git_cfg).expect("read after"), before);
    assert!(!repo_dir.join(".git/hooks/pre-commit").exists());
    assert!(!repo_dir.join(".agent-flow/state.json").exists());
    assert_eq!(
        count_backup_files(&backups_dir),
        backups_before,
        "403 rejections must not create backup files"
    );

    let (st, read_files_git) = http_req(
        port,
        Method::GET,
        &format!("/api/files?root=project&projectId={pid}&path=.git/config"),
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "#677 R1 GET /api/files .git/config: {read_files_git}"
    );
    assert_eq!(
        read_files_git["error"]["code"], "forbidden_file",
        "#677 R1 GET /api/files .git/config: {read_files_git}"
    );

    let (st, read_cfg_git) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/file?root=project&projectId={pid}&path=.git/config"),
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "#677 R1 GET /api/agent-config/file .git/config: {read_cfg_git}"
    );
    assert_eq!(
        read_cfg_git["error"]["code"], "forbidden_file",
        "#677 R1 GET /api/agent-config/file .git/config: {read_cfg_git}"
    );

    for (method, path, body) in [
        (
            Method::GET,
            "/api/agent-config/file?root=home&path=.ssh/id_rsa",
            None,
        ),
        (
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "home",
                "path": ".ssh/id_rsa",
                "content": "NOPE\n"
            })),
        ),
        (
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "agentflow",
                "path": ".env",
                "content": "SECRET=1\n"
            })),
        ),
        (
            Method::GET,
            "/api/agent-config/file?root=project&path=.env",
            None,
        ),
        (
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "project",
                "path": ".env",
                "content": "SECRET=1\n"
            })),
        ),
    ] {
        let (st, resp) = http_req(port, method.clone(), path, body).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "R2 early guard {method} {path}: {resp}"
        );
        assert_eq!(
            resp["error"]["code"], "forbidden_file",
            "R2 early guard {method} {path}: {resp}"
        );
    }

    let (st_home_disallowed, resp_home_disallowed) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "home",
            "path": "notes.md",
            "content": "disallowed\n"
        })),
    )
    .await;
    assert_eq!(
        st_home_disallowed,
        StatusCode::BAD_REQUEST,
        "home root outside allowed provider prefixes must return 400: {resp_home_disallowed}"
    );
    assert_eq!(resp_home_disallowed["error"]["code"], "invalid_path");

    let (st_home_cred, resp_home_cred) = http_req(
        port,
        Method::PUT,
        "/api/agent-config/file",
        Some(json!({
            "root": "home",
            "path": ".claude/.credentials.json",
            "content": "{}\n"
        })),
    )
    .await;
    assert_eq!(
        st_home_cred,
        StatusCode::FORBIDDEN,
        "home root protected credential target must return 403: {resp_home_cred}"
    );
    assert_eq!(resp_home_cred["error"]["code"], "forbidden_file");

    #[cfg(unix)]
    {
        let loop_path = repo_dir.join("loop_a").display().to_string();
        let (st, list_loop) = http_req(
            port,
            Method::GET,
            &format!("/api/fs/list?path={loop_path}"),
            None,
        )
        .await;
        assert_eq!(
            st,
            StatusCode::NOT_FOUND,
            "H2 symlink loop must not expose parent cwd: {list_loop}"
        );
        assert_eq!(
            list_loop["error"]["code"], "folder_not_found",
            "{list_loop}"
        );
    }

    let mut protected_cwds = vec![
        repo_dir.join(".git").display().to_string(),
        repo_dir.join(".GIT").display().to_string(),
        repo_dir.join("a/../.git").display().to_string(),
        repo_dir.join(".agent-flow").display().to_string(),
    ];
    #[cfg(unix)]
    {
        protected_cwds.push(repo_dir.join("git_link").display().to_string());
    }

    for cwd in &protected_cwds {
        let (st, resp) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "text": "should be denied by P8",
                "cwd": cwd
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "cwd={cwd} resp={resp}");
        assert_eq!(
            resp["error"]["code"], "protected_path",
            "cwd={cwd} resp={resp}"
        );
    }

    let (st, git_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Protected Git Dir Project",
            "path": repo_dir.join(".git").display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{git_proj}");
    let git_pid = git_proj["project"]["id"]
        .as_str()
        .expect("git_pid")
        .to_string();

    let (st, auto_created) = http_req(
        port,
        Method::POST,
        "/api/automations",
        Some(json!({
            "name": "P8 Protected Auto",
            "enabled": true,
            "target": { "projectId": git_pid },
            "action": {
                "prompt": "must not run",
                "provider": "claude"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{auto_created}");
    let auto_id = auto_created["id"].as_str().expect("auto_id");

    let (st, auto_run) = http_req(
        port,
        Method::POST,
        &format!("/api/automations/{auto_id}/run"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{auto_run}");
    assert_eq!(auto_run["error"]["code"], "protected_path", "{auto_run}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn config_save_works_in_every_locatable_folder_and_explains_the_rest() {
    use std::os::unix::fs::MetadataExt;

    let temp = unique_temp_dir("spelled-config");
    let root = fs::canonicalize(&temp).expect("canonicalize root");
    for dir in [
        "data",
        "lock",
        "usual/.agent-flow",
        "volume/.agent-flow",
        "hidden/.agent-flow",
    ] {
        fs::create_dir_all(root.join(dir)).expect("mkdir");
    }
    let hidden = fs::metadata(root.join("hidden")).expect("hidden metadata");
    let srv = spawn_server(test_config(&root.join("data"), &root.join("lock")), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    for (name, path, expected) in [
        (
            "usual",
            root.join("usual").display().to_string(),
            StatusCode::OK,
        ),
        (
            "volume",
            format!("/System/Volumes/Data{}/volume", root.display()),
            StatusCode::OK,
        ),
        (
            "hidden",
            format!("/.vol/{}/{}", hidden.dev(), hidden.ino()),
            StatusCode::FORBIDDEN,
        ),
    ] {
        let (st, proj) = http_req(
            port,
            Method::POST,
            "/api/projects",
            Some(json!({ "name": name, "path": path })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{name}: {proj}");
        for (endpoint, config_root, file, place) in [
            ("/api/agent-config/file", "project", "a.md", "a.md"),
            ("/api/files", "project", "b.md", "b.md"),
            (
                "/api/agent-config/file",
                "agentflow",
                "INSTRUCTIONS.md",
                ".agent-flow/INSTRUCTIONS.md",
            ),
        ] {
            let (st, saved) = http_req(
                port,
                Method::PUT,
                endpoint,
                Some(json!({
                    "root": config_root,
                    "projectId": proj["project"]["id"],
                    "path": file,
                    "content": name
                })),
            )
            .await;
            assert_eq!(st, expected, "{name} {endpoint} {file}: {saved}");
            assert_eq!(
                fs::read_to_string(root.join(name).join(place)).is_ok_and(|text| text == name),
                expected == StatusCode::OK,
                "{name} {endpoint} {file}: {saved}"
            );
            if expected == StatusCode::FORBIDDEN {
                assert_eq!(saved["error"]["code"], "forbidden_file", "{saved}");
                assert!(
                    saved["error"]["message"]
                        .as_str()
                        .is_some_and(|text| text.contains("실제 위치를 확인할 수 없어요")),
                    "{endpoint} {file}: {saved}"
                );
            }
        }
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[tokio::test]
async fn p8_issue_677_config_read_blocks_git_and_symlinks_and_keeps_normal_reads() {
    let root = unique_temp_dir("p8-677-read");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    let other_repo_dir = root.join("other_repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");
    fs::create_dir_all(repo_dir.join(".github/workflows")).expect("mkdir .github/workflows");
    fs::create_dir_all(repo_dir.join("sub")).expect("mkdir sub");
    fs::create_dir_all(repo_dir.join(".agent-flow")).expect("mkdir .agent-flow");
    fs::create_dir_all(other_repo_dir.join(".git")).expect("mkdir other .git");

    fs::write(
        repo_dir.join(".git/config"),
        "[remote \"origin\"]\n\turl = https://user:secret@example.test/repo.git\n",
    )
    .expect("write .git/config");
    fs::write(repo_dir.join(".git/HEAD"), "ref: refs/heads/main\n").expect("write .git/HEAD");
    fs::write(
        other_repo_dir.join(".git/config"),
        "[remote \"origin\"]\n\turl = https://other:secret@example.test/other.git\n",
    )
    .expect("write other .git/config");
    fs::write(repo_dir.join("README.md"), "# Safe Read\n").expect("write README.md");
    fs::write(repo_dir.join(".gitignore"), "target/\n").expect("write .gitignore");
    fs::write(repo_dir.join(".gitattributes"), "* text=auto\n").expect("write .gitattributes");
    fs::write(repo_dir.join(".github/workflows/ci.yml"), "name: ci\n").expect("write ci.yml");

    #[cfg(unix)]
    {
        symlink(
            repo_dir.join(".git/HEAD"),
            repo_dir.join("link-git-head.md"),
        )
        .expect("symlink inside .git/HEAD");
        symlink(
            other_repo_dir.join(".git/config"),
            repo_dir.join("link-outside-git.md"),
        )
        .expect("symlink outside .git/config");
        symlink(repo_dir.join(".git"), repo_dir.join("symdir-git")).expect("symlink dir -> .git");
        symlink(
            repo_dir.join(".git/missing"),
            repo_dir.join("broken-git-link.md"),
        )
        .expect("broken symlink -> .git/missing");
        symlink(
            repo_dir.join(".git/config"),
            repo_dir.join(".agent-flow/INSTRUCTIONS.md"),
        )
        .expect("symlink .agent-flow/INSTRUCTIONS.md -> .git/config");
    }

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Issue 677 Read Guard Project",
            "path": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_ok_files, ok_files) = http_req(
        port,
        Method::GET,
        &format!("/api/files?root=project&projectId={pid}&path=README.md"),
        None,
    )
    .await;
    assert_eq!(st_ok_files, StatusCode::OK, "{ok_files}");
    assert_eq!(ok_files["content"], "# Safe Read\n");

    let (st_ok_ac, ok_ac) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/file?root=project&projectId={pid}&path=README.md"),
        None,
    )
    .await;
    assert_eq!(st_ok_ac, StatusCode::OK, "{ok_ac}");
    assert_eq!(ok_ac["content"], "# Safe Read\n");

    let (st_trav_files, body_trav_files) = http_req(
        port,
        Method::GET,
        &format!("/api/files?root=project&projectId={pid}&path=../outside.txt"),
        None,
    )
    .await;
    assert_eq!(
        st_trav_files,
        StatusCode::BAD_REQUEST,
        "non-.git traversal keeps 400 invalid_path: {body_trav_files}"
    );
    assert_eq!(body_trav_files["error"]["code"], "invalid_path");

    let (st_env_ac, body_env_ac) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/file?root=project&projectId={pid}&path=.env"),
        None,
    )
    .await;
    assert_eq!(
        st_env_ac,
        StatusCode::FORBIDDEN,
        "R3 credential file read denied: {body_env_ac}"
    );
    assert_eq!(body_env_ac["error"]["code"], "forbidden_file");

    let blocked_paths = [
        ".git/config",
        ".GIT/config",
        ".git%5Cconfig",
        ".git/HEAD",
        "sub/../.git/config",
        #[cfg(unix)]
        "link-git-head.md",
        #[cfg(unix)]
        "link-outside-git.md",
        #[cfg(unix)]
        "symdir-git/config",
        #[cfg(unix)]
        "broken-git-link.md",
    ];
    for safe_rel in [".gitignore", ".gitattributes", ".github/workflows/ci.yml"] {
        let (st_safe_files, body_safe_files) = http_req(
            port,
            Method::GET,
            &format!("/api/files?root=project&projectId={pid}&path={safe_rel}"),
            None,
        )
        .await;
        assert_eq!(
            st_safe_files,
            StatusCode::OK,
            "safe file must remain readable via /api/files path={safe_rel} body={body_safe_files}"
        );
        let (st_safe_ac, body_safe_ac) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/file?root=project&projectId={pid}&path={safe_rel}"),
            None,
        )
        .await;
        assert_eq!(
            st_safe_ac,
            StatusCode::OK,
            "safe file must remain readable via /api/agent-config/file path={safe_rel} body={body_safe_ac}"
        );
    }
    for rel in blocked_paths {
        let (st_files, body_files) = http_req(
            port,
            Method::GET,
            &format!("/api/files?root=project&projectId={pid}&path={rel}"),
            None,
        )
        .await;
        assert_eq!(
            st_files,
            StatusCode::FORBIDDEN,
            "GET /api/files path={rel} body={body_files}"
        );
        assert_eq!(
            body_files["error"]["code"], "forbidden_file",
            "GET /api/files path={rel} body={body_files}"
        );

        let (st_ac, body_ac) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/file?root=project&projectId={pid}&path={rel}"),
            None,
        )
        .await;
        assert_eq!(
            st_ac,
            StatusCode::FORBIDDEN,
            "GET /api/agent-config/file path={rel} body={body_ac}"
        );
        assert_eq!(
            body_ac["error"]["code"], "forbidden_file",
            "GET /api/agent-config/file path={rel} body={body_ac}"
        );
    }

    #[cfg(unix)]
    {
        let (st_af_sym, body_af_sym) = http_req(
            port,
            Method::GET,
            &format!("/api/agent-config/file?root=agentflow&projectId={pid}&path=INSTRUCTIONS.md"),
            None,
        )
        .await;
        assert_eq!(
            st_af_sym,
            StatusCode::FORBIDDEN,
            "agentflow symlink -> .git/config body={body_af_sym}"
        );
        assert_eq!(
            body_af_sym["error"]["code"], "forbidden_file",
            "agentflow symlink -> .git/config body={body_af_sym}"
        );
    }

    let (st_diff_git, body_diff_git) = http_req(
        port,
        Method::POST,
        "/api/agent-config/diff",
        Some(json!({
            "root": "project",
            "projectId": pid,
            "path": ".git/config",
            "content": "nope\n"
        })),
    )
    .await;
    assert_eq!(
        st_diff_git,
        StatusCode::FORBIDDEN,
        "POST /api/agent-config/diff .git/config body={body_diff_git}"
    );
    assert_eq!(body_diff_git["error"]["code"], "forbidden_file");

    let (st_gp, git_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Direct Git Dir Read Guard Project",
            "path": repo_dir.join(".git").display().to_string()
        })),
    )
    .await;
    assert_eq!(st_gp, StatusCode::CREATED, "{git_proj}");
    let git_pid = git_proj["project"]["id"]
        .as_str()
        .expect("git project id")
        .to_string();

    let (st_gp_files, body_gp_files) = http_req(
        port,
        Method::GET,
        &format!("/api/files?root=project&projectId={git_pid}&path=config"),
        None,
    )
    .await;
    assert_eq!(
        st_gp_files,
        StatusCode::FORBIDDEN,
        "project rooted at .git must deny GET /api/files path=config: {body_gp_files}"
    );
    assert_eq!(body_gp_files["error"]["code"], "forbidden_file");

    let (st_gp_ac, body_gp_ac) = http_req(
        port,
        Method::GET,
        &format!("/api/agent-config/file?root=project&projectId={git_pid}&path=config"),
        None,
    )
    .await;
    assert_eq!(
        st_gp_ac,
        StatusCode::FORBIDDEN,
        "project rooted at .git must deny GET /api/agent-config/file path=config: {body_gp_ac}"
    );
    assert_eq!(body_gp_ac["error"]["code"], "forbidden_file");

    let (st_gp_diff, body_gp_diff) = http_req(
        port,
        Method::POST,
        "/api/agent-config/diff",
        Some(json!({
            "root": "project",
            "projectId": git_pid,
            "path": "config",
            "content": "nope\n"
        })),
    )
    .await;
    assert_eq!(
        st_gp_diff,
        StatusCode::FORBIDDEN,
        "project rooted at .git must deny POST /api/agent-config/diff path=config: {body_gp_diff}"
    );
    assert_eq!(body_gp_diff["error"]["code"], "forbidden_file");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn c14_workflow_reject_restart_stale_generation_and_auth_guards_e2e() {
    let root = unique_temp_dir("c14-wf");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    let db_path = data_dir.join("agentflow.db");

    for provider in ["claude", "codex", "agy"] {
        let srv1 = spawn_server(test_config(&data_dir, &lock_dir), None)
            .await
            .expect("spawn server 1");
        let port1 = srv1.port();
        let bot_id = format!("c14-bot-{provider}");
        let wf_id = format!("c14-wf-{provider}");
        let reject_run_id = format!("c14-rej-{provider}");
        let gen_run_id = format!("c14-gen-{provider}");
        let rel_reject = format!("side-effect/reject-{provider}.txt");
        let rel_gen = format!("side-effect/gen-{provider}.txt");
        let ws_root = data_dir.join("bots").join(&bot_id).join("workspace");
        let reject_effect = ws_root.join(&rel_reject);
        let gen_effect = ws_root.join(&rel_gen);

        let (st, bot) = http_req(
            port1,
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": format!("C14 {provider} Bot"),
                "agentHarness": provider
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "provider={provider} bot={bot}");

        let (st, wf_rej) = http_req(
            port1,
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "workflowId": wf_id,
                "name": format!("C14 Reject {provider}"),
                "enabled": true,
                "steps": [
                    {
                        "stepName": "gate-1",
                        "kind": "ask_owner",
                        "question": "Approve external write?",
                        "outputKey": "d1"
                    },
                    {
                        "stepName": "write-effect",
                        "kind": "file",
                        "mode": "write",
                        "relPath": rel_reject,
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "stepName": "gate-2",
                        "kind": "ask_owner",
                        "question": "Approve publish?",
                        "outputKey": "d2"
                    }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "provider={provider} wf={wf_rej}");

        let (st, started) = http_req(
            port1,
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
            Some(json!({
                "workflowRunId": reject_run_id,
                "initialState": { "payload": "MUST_NOT_EXIST" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "provider={provider} {started}");
        let hid1 = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid1")
            .to_string();
        assert!(!reject_effect.exists());

        let (st, rejected) = http_req(
            port1,
            Method::POST,
            &format!("/api/bots/workflows/{reject_run_id}/handoffs/{hid1}/complete"),
            Some(json!({ "approved": false })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "provider={provider} {rejected}");
        assert_eq!(rejected["workflowRun"]["status"], "CANCELLED");
        assert_eq!(rejected["workflowRun"]["completedSteps"], 0);
        let seq_after_reject = rejected["workflowRun"]["stateSeq"].as_i64().expect("seq");
        assert!(!reject_effect.exists());

        srv1.shutdown().await;

        let srv2 = spawn_server(test_config(&data_dir, &lock_dir), None)
            .await
            .expect("spawn server 2 after restart");
        let port2 = srv2.port();

        for replay_body in [
            json!({ "approved": true }),
            json!({ "output": { "approved": true } }),
            json!({ "generation": 1, "output": { "approved": true } }),
        ] {
            let (st, replay) = http_req(
                port2,
                Method::POST,
                &format!("/api/bots/workflows/{reject_run_id}/handoffs/{hid1}/complete"),
                Some(replay_body.clone()),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::CONFLICT,
                "provider={provider} body={replay_body} resp={replay}"
            );
            assert_eq!(
                replay["error"]["code"], "workflow_run_terminal",
                "provider={provider} resp={replay}"
            );
        }

        let (st, trace_after_restart) = http_req(
            port2,
            Method::GET,
            &format!("/api/bots/workflows/{reject_run_id}/steps"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{trace_after_restart}");
        assert_eq!(trace_after_restart["workflowRun"]["status"], "CANCELLED");
        assert_eq!(
            trace_after_restart["workflowRun"]["stateSeq"],
            seq_after_reject
        );
        let steps_arr = trace_after_restart["steps"].as_array().expect("steps");
        assert!(
            steps_arr
                .iter()
                .any(|s| s["stepIndex"] == 0 && s["status"] == "rejected")
        );
        assert!(
            !steps_arr
                .iter()
                .any(|s| s["stepIndex"] == 0 && s["status"] == "succeeded")
        );
        assert!(
            !steps_arr
                .iter()
                .any(|s| s["stepIndex"] == 1 || s["stepIndex"] == 2)
        );
        assert!(
            !trace_after_restart["handoffs"]
                .as_array()
                .expect("handoffs")
                .iter()
                .any(|h| h["stepIndex"] == 1 || h["stepIndex"] == 2)
        );
        assert!(!reject_effect.exists());

        let gen_wf_id = format!("c14-gen-wf-{provider}");
        let (st, wf_gen) = http_req(
            port2,
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows"),
            Some(json!({
                "workflowId": gen_wf_id,
                "name": format!("C14 Gen {provider}"),
                "enabled": true,
                "steps": [
                    {
                        "stepName": "gate-1",
                        "kind": "ask_owner",
                        "question": "Approve current gen?",
                        "outputKey": "d1"
                    },
                    {
                        "stepName": "write-effect",
                        "kind": "file",
                        "mode": "write",
                        "relPath": rel_gen,
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "stepName": "gate-2",
                        "kind": "ask_owner",
                        "question": "Final gate?",
                        "outputKey": "d2"
                    }
                ]
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{wf_gen}");

        let (st, gen_started) = http_req(
            port2,
            Method::POST,
            &format!("/api/bots/{bot_id}/workflows/{gen_wf_id}/run"),
            Some(json!({
                "workflowRunId": gen_run_id,
                "initialState": { "payload": format!("OK_{provider}") }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{gen_started}");
        let hid_gen1 = gen_started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_gen1")
            .to_string();
        let hid_gen2 = format!("hoff_gen2_{provider}");
        let db =
            af_desk_db::DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db for gen2");
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) SELECT ?1,workflow_run_id,step_index,2,kind,?3,goal_json,?4,'dispatched',NULL,NULL,?5,?5 FROM workflow_handoffs WHERE handoff_id=?2",
                af_desk_db::rusqlite::params![
                    hid_gen2,
                    hid_gen1,
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    now_ms + 300_000,
                    now_ms
                ],
            )?;
            Ok(())
        })
        .expect("insert gen2");

        let (st, stale_gen1) = http_req(
            port2,
            Method::POST,
            &format!("/api/bots/workflows/{gen_run_id}/handoffs/{hid_gen1}/complete"),
            Some(json!({ "approved": true })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{stale_gen1}");
        assert_eq!(stale_gen1["error"]["code"], "handoff_stale_generation");
        assert!(!gen_effect.exists());

        for bad_gen_body in [
            json!({ "approved": true, "generation": 0 }),
            json!({ "approved": true, "generation": "2" }),
            json!({ "generation": 1, "output": { "approved": true, "generation": 2 } }),
        ] {
            let (st, bad_gen) = http_req(
                port2,
                Method::POST,
                &format!("/api/bots/workflows/{gen_run_id}/handoffs/{hid_gen2}/complete"),
                Some(bad_gen_body.clone()),
            )
            .await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "body={bad_gen_body} {bad_gen}");
            assert_eq!(bad_gen["error"]["code"], "invalid_workflow_handoff");
        }
        assert!(!gen_effect.exists());

        for stale_gen_body in [
            json!({ "generation": 1, "output": { "approved": true } }),
            json!({ "generation": 1, "output": { "approved": true, "generation": null } }),
        ] {
            let (st, wrong_gen) = http_req(
                port2,
                Method::POST,
                &format!("/api/bots/workflows/{gen_run_id}/handoffs/{hid_gen2}/complete"),
                Some(stale_gen_body.clone()),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::CONFLICT,
                "body={stale_gen_body} resp={wrong_gen}"
            );
            assert_eq!(
                wrong_gen["error"]["code"], "handoff_stale_generation",
                "body={stale_gen_body} resp={wrong_gen}"
            );
            assert!(!gen_effect.exists());
        }

        let (st, ok_gen2) = http_req(
            port2,
            Method::POST,
            &format!("/api/bots/workflows/{gen_run_id}/handoffs/{hid_gen2}/complete"),
            Some(json!({ "generation": 2, "output": { "approved": true } })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "provider={provider} {ok_gen2}");
        assert_eq!(ok_gen2["workflowRun"]["status"], "WAITING_HANDOFF");
        assert_eq!(ok_gen2["workflowRun"]["currentStepIndex"], 2);
        assert_eq!(ok_gen2["workflowRun"]["completedSteps"], 2);
        let seq_after_ok = ok_gen2["workflowRun"]["stateSeq"].as_i64().expect("seq");
        assert_eq!(
            fs::read_to_string(&gen_effect).expect("read gen effect"),
            format!("OK_{provider}")
        );

        let (st, dup_retry) = http_req(
            port2,
            Method::POST,
            &format!("/api/bots/workflows/{gen_run_id}/handoffs/{hid_gen2}/complete"),
            Some(json!({ "generation": 2, "output": { "approved": true } })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT, "{dup_retry}");
        assert_eq!(dup_retry["error"]["code"], "handoff_already_completed");

        let (st, after_retry) = http_req(
            port2,
            Method::GET,
            &format!("/api/bots/workflows/{gen_run_id}/steps"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{after_retry}");
        assert_eq!(after_retry["workflowRun"]["stateSeq"], seq_after_ok);
        let step1_execs = after_retry["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .filter(|s| s["stepIndex"] == 1)
            .count();
        assert_eq!(
            step1_execs, 1,
            "retry must not re-run step 1: {after_retry}"
        );

        srv2.shutdown().await;
    }

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn guard server");
    let port = srv.port();
    let bot_id = "c14-guard-bot";
    let wf_id = "c14-guard-wf";
    let run_id = "c14-guard-run";
    let guard_effect = data_dir
        .join("bots")
        .join(bot_id)
        .join("workspace")
        .join("guard.txt");

    let (st, _) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": bot_id,
            "slug": bot_id,
            "displayName": "C14 Guard Bot",
            "agentHarness": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/{bot_id}/workflows"),
        Some(json!({
            "workflowId": wf_id,
            "name": "C14 Guard WF",
            "enabled": true,
            "steps": [
                {
                    "stepName": "gate-1",
                    "kind": "ask_owner",
                    "question": "Approve guarded write?",
                    "outputKey": "d1"
                },
                {
                    "stepName": "write-effect",
                    "kind": "file",
                    "mode": "write",
                    "relPath": "guard.txt",
                    "contentFromStateKey": "payload",
                    "outputKey": "wrote"
                }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, started) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/{bot_id}/workflows/{wf_id}/run"),
        Some(json!({
            "workflowRunId": run_id,
            "initialState": { "payload": "BLOCKED" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let hid = started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid")
        .to_string();

    let (st, ro_pair) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "allowLoopback": true, "scope": "mobile:readonly" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ro_pair}");
    let (st, ro_auth) = http_req_with_token(
        port,
        None,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({
            "code": ro_pair["code"],
            "env": ro_pair["environmentId"],
            "deviceId": "dev-c14-ro",
            "deviceName": "dev-c14-ro",
            "platform": "ios"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ro_auth}");
    let ro_token = ro_auth["sessionToken"]
        .as_str()
        .or_else(|| ro_auth["accessToken"].as_str())
        .or_else(|| ro_auth["token"].as_str())
        .expect("ro token");

    let (st, ro_denied) = http_req_with_token(
        port,
        Some(ro_token),
        Method::POST,
        &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
        Some(json!({ "approved": true })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_denied}");
    assert!(!guard_effect.exists());

    let (st, std_pair) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "allowLoopback": true, "scope": "mobile:standard" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{std_pair}");
    let (st, std_auth) = http_req_with_token(
        port,
        None,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({
            "code": std_pair["code"],
            "env": std_pair["environmentId"],
            "deviceId": "dev-c14-std",
            "deviceName": "dev-c14-std",
            "platform": "android"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{std_auth}");
    let std_token = std_auth["sessionToken"]
        .as_str()
        .or_else(|| std_auth["accessToken"].as_str())
        .or_else(|| std_auth["token"].as_str())
        .expect("std token");

    let (st, revoke_dev) = http_req_with_token(
        port,
        Some(std_token),
        Method::DELETE,
        "/api/mobile/devices/current",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{revoke_dev}");

    let (st, revoked_resp) = http_req_with_token(
        port,
        Some(std_token),
        Method::POST,
        &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
        Some(json!({ "approved": true })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{revoked_resp}");
    assert!(!guard_effect.exists());

    let (st, disabled_prov) = http_req(
        port,
        Method::PATCH,
        "/api/providers/claude",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{disabled_prov}");

    let (st, offline_prov) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
        Some(json!({ "approved": true })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{offline_prov}");
    assert_eq!(offline_prov["error"]["code"], "provider_disabled");
    assert!(!guard_effect.exists());

    let (st, reenabled) = http_req(
        port,
        Method::PATCH,
        "/api/providers/claude",
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reenabled}");

    srv.shutdown().await;

    let bh_srv = spawn_server(
        test_config_with_mode(&data_dir, &lock_dir, HostMode::BootHold),
        None,
    )
    .await
    .expect("spawn boot-hold server");
    let (st, bh_resp) = http_req(
        bh_srv.port(),
        Method::POST,
        &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
        Some(json!({ "approved": true })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{bh_resp}");
    assert_eq!(bh_resp["error"]["code"], "host_boot_hold");
    assert!(!guard_effect.exists());
    bh_srv.shutdown().await;

    let srv_rev = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server for policy revoke");
    let (st, patched_bot) = http_req(
        srv_rev.port(),
        Method::PATCH,
        &format!("/api/bots/{bot_id}"),
        Some(json!({ "autonomyLevel": 0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{patched_bot}");

    let (st, stale_ep) = http_req(
        srv_rev.port(),
        Method::POST,
        &format!("/api/bots/workflows/{run_id}/handoffs/{hid}/complete"),
        Some(json!({ "approved": true })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_ep}");
    assert_eq!(stale_ep["error"]["code"], "stale_policy_epoch");
    assert!(!guard_effect.exists());

    let estop_bot_id = "c14-estop-e2e-bot";
    let estop_wf_id = "c14-estop-e2e-wf";
    let estop_run_id = "c14-estop-e2e-run";
    let estop_effect = data_dir
        .join("bots")
        .join(estop_bot_id)
        .join("workspace")
        .join("estop-e2e.txt");
    let (st, _) = http_req(
        srv_rev.port(),
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": estop_bot_id,
            "slug": estop_bot_id,
            "displayName": "C14 EStop Bot",
            "agentHarness": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let db_ep =
        af_desk_db::DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db for estop epoch");
    db_ep
        .with_conn(|c| {
            c.execute(
                "UPDATE bots SET policy_epoch=4 WHERE bot_id=?1",
                [estop_bot_id],
            )?;
            Ok(())
        })
        .expect("set policy_epoch=4");
    let (st, _) = http_req(
        srv_rev.port(),
        Method::POST,
        &format!("/api/bots/{estop_bot_id}/workflows"),
        Some(json!({
            "workflowId": estop_wf_id,
            "name": "C14 EStop WF",
            "enabled": true,
            "steps": [
                {
                    "stepName": "gate-1",
                    "kind": "ask_owner",
                    "question": "Approve before estop?",
                    "outputKey": "d1"
                },
                {
                    "stepName": "write-effect",
                    "kind": "file",
                    "mode": "write",
                    "relPath": "estop-e2e.txt",
                    "contentFromStateKey": "payload",
                    "outputKey": "wrote"
                }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, estop_started) = http_req(
        srv_rev.port(),
        Method::POST,
        &format!("/api/bots/{estop_bot_id}/workflows/{estop_wf_id}/run"),
        Some(json!({
            "workflowRunId": estop_run_id,
            "initialState": { "payload": "MUST_NOT_WRITE_AFTER_ESTOP" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{estop_started}");
    let hid_estop = estop_started["outcome"]["pendingHandoff"]["handoffId"]
        .as_str()
        .expect("hid_estop")
        .to_string();
    let (st, estop_on) = http_req(
        srv_rev.port(),
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{estop_on}");
    let (st, estop_off) = http_req(
        srv_rev.port(),
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{estop_off}");
    let (st, estop_stale) = http_req(
        srv_rev.port(),
        Method::POST,
        &format!("/api/bots/workflows/{estop_run_id}/handoffs/{hid_estop}/complete"),
        Some(json!({ "approved": true })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{estop_stale}");
    assert_eq!(estop_stale["error"]["code"], "stale_policy_epoch");
    assert!(!estop_effect.exists());

    let (st, final_trace) = http_req(
        srv_rev.port(),
        Method::GET,
        &format!("/api/bots/workflows/{run_id}/steps"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{final_trace}");
    assert_eq!(final_trace["workflowRun"]["status"], "WAITING_HANDOFF");
    assert_eq!(final_trace["workflowRun"]["completedSteps"], 0);
    assert!(
        !final_trace["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .any(|s| s["stepIndex"] == 1)
    );
    assert!(!guard_effect.exists());

    srv_rev.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn git_status_real_server_expands_untracked_dirs_hides_sensitive_paths_and_caps_bulk() {
    let root = unique_temp_dir("git-status-porcelain-z");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo = root.join("repo");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&repo).expect("mkdir repo");

    let run_git = |args: &[&str]| {
        let out = af_desk_server::git_env::git_std_command()
            .args(args)
            .current_dir(&repo)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.email", "c2@example.test"]);
    run_git(&["config", "user.name", "C2 Test"]);
    fs::write(repo.join(".gitignore"), "ignored.log\n").expect("write gitignore");
    fs::write(repo.join("orig.txt"), "base\n").expect("write orig");
    run_git(&["add", "-A"]);
    run_git(&["commit", "-m", "init"]);

    fs::create_dir_all(repo.join("dir-a/sub")).expect("mkdir dir-a");
    fs::write(repo.join("dir-a/sub/visible.txt"), "ok\n").expect("write visible");
    fs::write(repo.join("dir-a/.env"), "SECRET=1\n").expect("write env");
    fs::write(repo.join("dir-a/server.pem"), "PEM\n").expect("write pem");
    fs::create_dir_all(repo.join(".ssh")).expect("mkdir ssh");
    fs::write(repo.join(".ssh/id_rsa"), "KEY\n").expect("write key");
    fs::create_dir_all(repo.join(".agent-flow")).expect("mkdir af");
    fs::write(repo.join(".agent-flow/state.json"), "{}\n").expect("write af state");
    fs::create_dir_all(repo.join("한글 폴더")).expect("mkdir korean");
    fs::write(repo.join("한글 폴더/파일 -> 이름 .txt"), "ko\n").expect("write korean");
    fs::write(repo.join(" leading-space.txt"), "lead\n").expect("write leading space");
    fs::write(repo.join("report.md"), "plain report\n").expect("write plain report");
    fs::create_dir_all(repo.join("back")).expect("mkdir back");
    fs::write(repo.join("back/slash.txt"), "NESTED_SLASH_BODY\n").expect("write nested slash");
    let outside_secret = root.join("outside-escape.txt");
    fs::write(&outside_secret, "OUTSIDE_SECRET\n").expect("write outside");
    #[cfg(unix)]
    {
        fs::write(repo.join("\"report.md\""), "quoted report\n").expect("write quoted report");
        let leading_bs_name = format!("{}{}", '\\', "report.md");
        fs::write(
            repo.join(&leading_bs_name),
            "LEADING_BACKSLASH_REPORT_BODY\n",
        )
        .expect("write leading backslash report");
        fs::write(repo.join("back\\slash.txt"), "LITERAL_BACKSLASH_BODY\n")
            .expect("write root literal backslash");
        fs::write(repo.join("a\\b.txt"), "bs-root\n").expect("write root backslash");
        fs::write(repo.join("dir-a/back\\slash.txt"), "bs\n").expect("write backslash");
        fs::write(repo.join("dir-a/*"), "literal glob\n").expect("write literal star");
        fs::write(repo.join("dir-a/bracket[1].txt"), "bracket\n").expect("write bracket");
        fs::write(repo.join(":(top)literal.txt"), "magic prefix\n").expect("write magic prefix");
        std::os::unix::fs::symlink(&outside_secret, repo.join("escape-link.txt"))
            .expect("symlink escape");
    }
    fs::write(repo.join("ignored.log"), "skip\n").expect("write ignored");
    run_git(&["mv", "orig.txt", "renamed -> target.txt"]);

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let (st_s, s_resp) = http_req(
        srv.port(),
        Method::POST,
        "/api/sessions",
        Some(json!({ "role": "worker", "cwd": repo.to_str().expect("repo path") })),
    )
    .await;
    assert_eq!(st_s, StatusCode::CREATED, "{s_resp}");
    let sid = s_resp["session"]["id"].as_str().expect("sid").to_string();

    let (st, body) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/git/status"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["branch"], "main");
    assert_eq!(body["clean"], false);
    assert_eq!(body["truncated"], false);
    assert_eq!(body["pathEncoding"], "raw");
    let paths: Vec<&str> = body["files"]
        .as_array()
        .expect("files array")
        .iter()
        .filter_map(|f| f["path"].as_str())
        .collect();
    assert!(paths.contains(&"dir-a/sub/visible.txt"), "{paths:?}");
    assert!(!paths.contains(&"dir-a/"), "{paths:?}");
    assert!(paths.contains(&"한글 폴더/파일 -> 이름 .txt"), "{paths:?}");
    assert!(paths.contains(&" leading-space.txt"), "{paths:?}");
    assert!(paths.contains(&"report.md"), "{paths:?}");
    assert!(paths.contains(&"back/slash.txt"), "{paths:?}");
    assert!(paths.contains(&"renamed -> target.txt"), "{paths:?}");
    let rename_entry = body["files"]
        .as_array()
        .expect("files array")
        .iter()
        .find(|f| f["path"] == "renamed -> target.txt")
        .expect("rename entry");
    assert_eq!(rename_entry["status"], "R ");
    assert_eq!(rename_entry["origPath"], "orig.txt");
    #[cfg(unix)]
    {
        assert!(paths.contains(&"\"report.md\""), "{paths:?}");
        assert!(paths.contains(&"\\report.md"), "{paths:?}");
        assert!(paths.contains(&"back\\slash.txt"), "{paths:?}");
        assert!(paths.contains(&"a\\b.txt"), "{paths:?}");
        assert!(paths.contains(&"dir-a/back\\slash.txt"), "{paths:?}");
        assert!(paths.contains(&"dir-a/*"), "{paths:?}");
        assert!(paths.contains(&"dir-a/bracket[1].txt"), "{paths:?}");
        assert!(paths.contains(&":(top)literal.txt"), "{paths:?}");
    }
    assert!(!paths.contains(&"dir-a/.env"), "{paths:?}");
    assert!(!paths.contains(&"dir-a/server.pem"), "{paths:?}");
    assert!(!paths.contains(&".ssh/id_rsa"), "{paths:?}");
    assert!(!paths.contains(&".agent-flow/state.json"), "{paths:?}");
    assert!(!paths.contains(&"ignored.log"), "{paths:?}");

    let (st_files, files_body) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/files"),
        None,
    )
    .await;
    assert_eq!(st_files, StatusCode::OK, "{files_body}");
    let listed_paths: Vec<&str> = files_body["entries"]
        .as_array()
        .expect("entries array")
        .iter()
        .filter_map(|e| e["path"].as_str())
        .collect();
    assert!(listed_paths.contains(&"back/slash.txt"), "{listed_paths:?}");
    assert!(listed_paths.contains(&"report.md"), "{listed_paths:?}");
    assert!(
        listed_paths.contains(&" leading-space.txt"),
        "{listed_paths:?}"
    );
    #[cfg(unix)]
    {
        assert!(
            listed_paths.contains(&"back\\slash.txt"),
            "{listed_paths:?}"
        );
        assert!(listed_paths.contains(&"\\report.md"), "{listed_paths:?}");
        assert!(listed_paths.contains(&"\"report.md\""), "{listed_paths:?}");
    }

    let (st_nested, nested_body) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/files/content?path=back%2Fslash.txt"),
        None,
    )
    .await;
    assert_eq!(st_nested, StatusCode::OK, "{nested_body}");
    assert_eq!(nested_body["path"], "back/slash.txt");
    assert_eq!(nested_body["content"], "NESTED_SLASH_BODY\n");

    let (st_plain, plain_body) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/files/content?path=report.md"),
        None,
    )
    .await;
    assert_eq!(st_plain, StatusCode::OK, "{plain_body}");
    assert_eq!(plain_body["path"], "report.md");
    assert_eq!(plain_body["content"], "plain report\n");

    let (st_lead, lead_body) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/files/content?path=%20leading-space.txt"),
        None,
    )
    .await;
    assert_eq!(st_lead, StatusCode::OK, "{lead_body}");
    assert_eq!(lead_body["path"], " leading-space.txt");
    assert_eq!(lead_body["content"], "lead\n");

    let (st_trav, trav_body) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/files/content?path=..%2Foutside-escape.txt"),
        None,
    )
    .await;
    assert_eq!(st_trav, StatusCode::BAD_REQUEST, "{trav_body}");
    assert_eq!(trav_body["error"]["code"], "invalid_path");

    #[cfg(unix)]
    {
        let (st_bs, bs_body) = http_req(
            srv.port(),
            Method::GET,
            &format!("/api/sessions/{sid}/files/content?path=back%5Cslash.txt"),
            None,
        )
        .await;
        assert_eq!(st_bs, StatusCode::OK, "{bs_body}");
        assert_eq!(bs_body["path"], "back\\slash.txt");
        assert_eq!(bs_body["content"], "LITERAL_BACKSLASH_BODY\n");

        let (st_quoted, quoted_body) = http_req(
            srv.port(),
            Method::GET,
            &format!("/api/sessions/{sid}/files/content?path=%22report.md%22"),
            None,
        )
        .await;
        assert_eq!(st_quoted, StatusCode::OK, "{quoted_body}");
        assert_eq!(quoted_body["path"], "\"report.md\"");
        assert_eq!(quoted_body["content"], "quoted report\n");

        let (st_lead_bs, lead_bs_body) = http_req(
            srv.port(),
            Method::GET,
            &format!("/api/sessions/{sid}/files/content?path=%5Creport.md"),
            None,
        )
        .await;
        assert_eq!(st_lead_bs, StatusCode::OK, "{lead_bs_body}");
        assert_eq!(lead_bs_body["path"], "\\report.md");
        assert_eq!(lead_bs_body["content"], "LEADING_BACKSLASH_REPORT_BODY\n");

        let (st_no_fallback, _) = http_req(
            srv.port(),
            Method::GET,
            &format!("/api/sessions/{sid}/files/content?path=%5C%20leading-space.txt"),
            None,
        )
        .await;
        assert_eq!(st_no_fallback, StatusCode::NOT_FOUND);

        let (st_sym, sym_body) = http_req(
            srv.port(),
            Method::GET,
            &format!("/api/sessions/{sid}/files/content?path=escape-link.txt"),
            None,
        )
        .await;
        assert_eq!(st_sym, StatusCode::BAD_REQUEST, "{sym_body}");
        assert_eq!(sym_body["error"]["code"], "invalid_path");

        fs::remove_file(repo.join("escape-link.txt")).expect("remove symlink before commit");
    }

    let (st_commit, commit_body) = http_req(
        srv.port(),
        Method::POST,
        &format!("/api/sessions/{sid}/git/commit"),
        Some(json!({ "message": "commit visible files without sensitive untracked" })),
    )
    .await;
    assert_eq!(st_commit, StatusCode::OK, "{commit_body}");
    let show_out = af_desk_server::git_env::git_std_command()
        .args(["show", "--name-only", "--pretty=format:", "-z", "HEAD"])
        .current_dir(&repo)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("git show HEAD");
    assert!(show_out.status.success());
    let committed: Vec<String> = show_out
        .stdout
        .split(|&b| b == 0)
        .filter(|b| !b.is_empty())
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .collect();
    assert!(
        committed.iter().any(|p| p == "dir-a/sub/visible.txt"),
        "expected visible file committed: {committed:?}"
    );
    assert!(
        committed.iter().any(|p| p == " leading-space.txt"),
        "expected leading-space file committed: {committed:?}"
    );
    assert!(
        committed.iter().any(|p| p == "report.md"),
        "expected plain report committed: {committed:?}"
    );
    #[cfg(unix)]
    {
        assert!(
            committed.iter().any(|p| p == "\"report.md\""),
            "expected literal quoted report committed: {committed:?}"
        );
        assert!(
            committed.iter().any(|p| p == "a\\b.txt"),
            "expected literal root backslash file committed: {committed:?}"
        );
        assert!(
            committed.iter().any(|p| p == "dir-a/back\\slash.txt"),
            "expected literal backslash file committed: {committed:?}"
        );
        assert!(
            committed.iter().any(|p| p == "dir-a/*"),
            "expected literal star pathspec file committed: {committed:?}"
        );
        assert!(
            committed.iter().any(|p| p == "dir-a/bracket[1].txt"),
            "expected literal bracket pathspec file committed: {committed:?}"
        );
        assert!(
            committed.iter().any(|p| p == ":(top)literal.txt"),
            "expected literal magic-prefix pathspec file committed: {committed:?}"
        );
    }
    assert!(
        !committed.iter().any(|p| p == "dir-a/.env"),
        "sensitive .env must never be staged/committed by stageAll: {committed:?}"
    );
    assert!(
        !committed.iter().any(|p| p == ".ssh/id_rsa"),
        "sensitive .ssh/id_rsa must never be staged/committed by stageAll: {committed:?}"
    );

    let bulk_dir = repo.join("bulk-untracked");
    fs::create_dir_all(&bulk_dir).expect("mkdir bulk");
    for i in 0..1_050usize {
        fs::write(bulk_dir.join(format!("f-{i:04}.txt")), "x").expect("write bulk file");
    }
    let (st_bulk, bulk_body) = http_req(
        srv.port(),
        Method::GET,
        &format!("/api/sessions/{sid}/git/status"),
        None,
    )
    .await;
    assert_eq!(st_bulk, StatusCode::OK, "{bulk_body}");
    assert_eq!(bulk_body["clean"], false);
    assert_eq!(bulk_body["truncated"], true);
    assert_eq!(bulk_body["files"].as_array().map(Vec::len), Some(1_000));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn issue_5092_project_config_hardlink_mode_and_concurrent_save_e2e() {
    use std::os::unix::fs::PermissionsExt;

    let root = unique_temp_dir("issue-5092-project-e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_dir = root.join("repo");
    for dir in [&data_dir, &lock_dir, &repo_dir] {
        fs::create_dir_all(dir).expect("mkdir");
    }

    let srv = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st_proj, proj_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "id": "p5092", "name": "p5092", "path": repo_dir })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{proj_body}");

    let outside = root.join("outside-target.md");
    let linked = repo_dir.join("linked.md");
    fs::write(&outside, "secret-outside\n").expect("write outside");
    fs::hard_link(&outside, &linked).expect("hard link");
    for url in [
        "/api/files?root=project&projectId=p5092&path=linked.md",
        "/api/agent-config/file?root=project&projectId=p5092&path=linked.md",
    ] {
        let (st, body) = http_req(port, Method::GET, url, None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "GET {url}: {body}");
        assert_eq!(body["error"]["code"], "forbidden_file");
    }

    let cfg = repo_dir.join("project-config.md");
    fs::write(&cfg, "v0\n").expect("write cfg");
    fs::set_permissions(&cfg, fs::Permissions::from_mode(0o600)).expect("chmod 0600");
    let (st_get, get_body) = http_req(
        port,
        Method::GET,
        "/api/agent-config/file?root=project&projectId=p5092&path=project-config.md",
        None,
    )
    .await;
    assert_eq!(st_get, StatusCode::OK, "{get_body}");
    let sha = get_body["sha256"].as_str().expect("sha256").to_string();

    let (st_a, st_b) = tokio::join!(
        http_req(
            port,
            Method::PUT,
            "/api/agent-config/file",
            Some(json!({
                "root": "project",
                "projectId": "p5092",
                "path": "project-config.md",
                "content": "v1-a\n",
                "expectedSha256": sha,
            })),
        ),
        http_req(
            port,
            Method::PUT,
            "/api/files",
            Some(json!({
                "root": "project",
                "projectId": "p5092",
                "path": "project-config.md",
                "content": "v1-b\n",
                "expectedSha256": sha,
            })),
        ),
    );
    let mut statuses = [st_a.0, st_b.0];
    statuses.sort_by_key(|s| s.as_u16());
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
    assert_eq!(
        fs::metadata(&cfg).expect("meta").permissions().mode() & 0o777,
        0o600
    );

    let (st_cur, cur_body) = http_req(
        port,
        Method::GET,
        "/api/agent-config/file?root=project&projectId=p5092&path=project-config.md",
        None,
    )
    .await;
    assert_eq!(st_cur, StatusCode::OK, "{cur_body}");
    let cur_sha_upper = cur_body["sha256"]
        .as_str()
        .expect("sha256")
        .to_ascii_uppercase();
    let (st_upper, body_upper) = http_req(
        port,
        Method::PUT,
        "/api/files",
        Some(json!({
            "root": "project",
            "projectId": "p5092",
            "path": "project-config.md",
            "content": "v2-upper\n",
            "expectedSha256": cur_sha_upper,
        })),
    )
    .await;
    assert_eq!(st_upper, StatusCode::OK, "{body_upper}");
    let deleted_sha = body_upper["sha256"].as_str().expect("sha256").to_string();

    let (st_del, body_del) = http_req(
        port,
        Method::DELETE,
        "/api/agent-config/file?root=project&projectId=p5092&path=project-config.md",
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::OK, "{body_del}");
    assert!(!cfg.exists());

    let (st_stale_missing, body_stale_missing) = http_req(
        port,
        Method::PUT,
        "/api/files",
        Some(json!({
            "root": "project",
            "projectId": "p5092",
            "path": "project-config.md",
            "content": "should-not-recreate\n",
            "expectedSha256": deleted_sha,
        })),
    )
    .await;
    assert_eq!(
        st_stale_missing,
        StatusCode::CONFLICT,
        "stale expectedSha256 after delete must return 409: {body_stale_missing}"
    );
    assert_eq!(body_stale_missing["error"]["code"], "file_conflict");
    assert!(!cfg.exists());

    let empty_sha_upper = af_desk_db::write::sha256_lower_hex(b"").to_ascii_uppercase();
    let (st_create_empty, body_create_empty) = http_req(
        port,
        Method::PUT,
        "/api/files",
        Some(json!({
            "root": "project",
            "projectId": "p5092",
            "path": "project-config.md",
            "content": "recreated-with-empty-sha\n",
            "expectedSha256": empty_sha_upper,
        })),
    )
    .await;
    assert_eq!(st_create_empty, StatusCode::OK, "{body_create_empty}");
    assert!(cfg.exists());

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
