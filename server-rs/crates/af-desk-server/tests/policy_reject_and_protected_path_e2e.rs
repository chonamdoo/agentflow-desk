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

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.7.14-p7p8-e2e".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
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

async fn http_req(
    port: u16,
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
        .header(HOST, format!("127.0.0.1:{port}"))
        .header(AUTHORIZATION, format!("Bearer {TEST_TOKEN}"));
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
