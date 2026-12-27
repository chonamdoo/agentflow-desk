#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "projects-create-contract-token-0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-proj-contract-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn start_test_server(root: &Path) -> RunningServer {
    let lock_home = root.join("home");
    let data_dir = root.join("data");
    let discovery_home = root.join("discovery-home");
    let discovery_bin = root.join("discovery-bin");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&discovery_home).expect("mkdir discovery home");
    fs::create_dir_all(&discovery_bin).expect("mkdir discovery bin");
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.0.0-test".to_string(),
        instance_id: "proj-contract-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
        .await
        .expect("spawn server")
}

async fn send_post_json(port: u16, path: &str, body: &Value) -> (StatusCode, Value) {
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
    let payload = serde_json::to_vec(body).expect("serialize body");
    let req = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let json: Value = serde_json::from_slice(&bytes).expect("parse json");
    (status, json)
}

async fn send_get_json(port: u16, path: &str) -> (StatusCode, Value) {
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
    let req = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .body(Full::new(bytes::Bytes::new()))
        .expect("build get request");
    let resp = sender.send_request(req).await.expect("send get");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect get body")
        .to_bytes();
    let json: Value = serde_json::from_slice(&bytes).expect("parse get json");
    (status, json)
}

fn init_git_repo(dir: &Path, origin_url: Option<&str>) {
    fs::create_dir_all(dir).expect("mkdir repo");
    let run = |args: &[&str]| {
        let status = af_desk_server::git_env::git_std_command()
            .current_dir(dir)
            .args(args)
            .status()
            .expect("run git");
        assert!(status.success(), "git {args:?} failed");
    };
    run(&["init", "-q", "-b", "main"]);
    run(&["config", "user.email", "test@codeden.local"]);
    run(&["config", "user.name", "Contract Test"]);
    fs::write(dir.join("README.md"), "# Demo\n").expect("write readme");
    if let Some(url) = origin_url {
        run(&["remote", "add", "origin", url]);
    }
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "init"]);
}

#[tokio::test]
async fn post_projects_supports_create_project_request_source_and_legacy_path_contract() {
    let root = temp_dir("create");
    let _guard = TempDirGuard(root.clone());
    let server = start_test_server(&root).await;
    let port = server.port();

    let local_repo = root.join("local-pnpm-repo");
    init_git_repo(&local_repo, None);
    fs::write(
        local_repo.join("pnpm-lock.yaml"),
        "lockfileVersion: '9.0'\n",
    )
    .expect("write lockfile");

    let (st_local, body_local) = send_post_json(
        port,
        "/api/projects",
        &json!({
            "source": { "type": "local", "path": local_repo.display().to_string() },
            "name": "Local Pnpm Repo",
        }),
    )
    .await;
    assert_eq!(st_local, StatusCode::CREATED, "local={body_local}");
    assert_eq!(body_local["created"], json!(true));
    assert_eq!(body_local["project"]["kind"], json!("local"));
    assert_eq!(body_local["project"]["name"], json!("Local Pnpm Repo"));
    assert_eq!(
        body_local["project"]["path"],
        json!(local_repo.display().to_string())
    );
    assert_eq!(body_local["project"]["isGitRepo"], json!(true));
    assert_eq!(body_local["detected"]["isGitRepo"], json!(true));
    assert_eq!(body_local["detected"]["currentBranch"], json!("main"));
    assert_eq!(body_local["detected"]["packageManager"], json!("pnpm"));
    assert_eq!(
        body_local["detected"]["suggestedSetupCommands"],
        json!(["pnpm install"])
    );
    assert_eq!(body_local["detected"]["github"], Value::Null);

    let (st_idempotent, body_idempotent) = send_post_json(
        port,
        "/api/projects",
        &json!({
            "source": { "type": "local", "path": local_repo.display().to_string() },
        }),
    )
    .await;
    assert_eq!(st_idempotent, StatusCode::CREATED);
    assert_eq!(body_idempotent["created"], json!(false));
    assert_eq!(
        body_idempotent["project"]["id"],
        body_local["project"]["id"]
    );
    assert_eq!(body_idempotent["detected"]["packageManager"], json!("pnpm"));

    let gh_repo = root.join("gh-repo");
    init_git_repo(
        &gh_repo,
        Some("https://x-token:ghp_secret@github.com/acme/widget.git"),
    );
    let (st_gh, body_gh) = send_post_json(
        port,
        "/api/projects",
        &json!({
            "source": { "type": "local", "path": gh_repo.display().to_string() },
        }),
    )
    .await;
    assert_eq!(st_gh, StatusCode::CREATED, "gh={body_gh}");
    assert_eq!(body_gh["project"]["kind"], json!("github"));
    assert_eq!(body_gh["project"]["github"]["owner"], json!("acme"));
    assert_eq!(body_gh["project"]["github"]["repo"], json!("widget"));
    assert_eq!(
        body_gh["project"]["github"]["remoteUrl"],
        json!("https://github.com/acme/widget.git")
    );
    assert_eq!(
        body_gh["detected"]["remoteUrl"],
        json!("https://github.com/acme/widget.git")
    );
    assert_eq!(body_gh["detected"]["github"]["owner"], json!("acme"));

    let legacy_dir = root.join("legacy-dir");
    fs::create_dir_all(&legacy_dir).expect("mkdir legacy");
    let (st_legacy, body_legacy) = send_post_json(
        port,
        "/api/projects",
        &json!({
            "path": legacy_dir.display().to_string(),
            "noCommentPolicy": false,
        }),
    )
    .await;
    assert_eq!(st_legacy, StatusCode::CREATED, "legacy={body_legacy}");
    assert_eq!(body_legacy["created"], json!(true));
    assert_eq!(body_legacy["project"]["kind"], json!("local"));
    assert_eq!(body_legacy["detected"]["isGitRepo"], json!(false));

    let (st_empty, body_empty) = send_post_json(
        port,
        "/api/projects",
        &json!({ "source": { "type": "local", "path": "   " } }),
    )
    .await;
    assert_eq!(st_empty, StatusCode::BAD_REQUEST);
    assert_eq!(body_empty["error"]["code"], json!("invalid_request"));

    let (st_bad_type, body_bad_type) = send_post_json(
        port,
        "/api/projects",
        &json!({ "source": { "type": "ftp" } }),
    )
    .await;
    assert_eq!(st_bad_type, StatusCode::BAD_REQUEST);
    assert_eq!(body_bad_type["error"]["code"], json!("invalid_request"));

    let (st_missing, body_missing) = send_post_json(port, "/api/projects", &json!({})).await;
    assert_eq!(st_missing, StatusCode::BAD_REQUEST);
    assert_eq!(body_missing["error"]["code"], json!("invalid_request"));

    let explicit_dir = root.join("explicit-local-with-gh");
    fs::create_dir_all(&explicit_dir).expect("mkdir explicit");
    let (st_exp, body_exp) = send_post_json(
        port,
        "/api/projects",
        &json!({
            "source": { "type": "local", "path": explicit_dir.display().to_string() },
            "kind": "local",
            "name": "Explicit Local With GitHub",
            "github": {
                "owner": "acme",
                "repo": "explicit-local",
                "remoteUrl": "https://x-token:ghp_explicit_secret@github.com/acme/explicit-local.git",
                "defaultBranch": "main",
            },
        }),
    )
    .await;
    assert_eq!(st_exp, StatusCode::CREATED, "explicit={body_exp}");
    assert_eq!(body_exp["project"]["kind"], json!("local"));
    assert_eq!(body_exp["project"]["github"]["owner"], json!("acme"));
    assert_eq!(
        body_exp["project"]["github"]["repo"],
        json!("explicit-local")
    );
    assert_eq!(
        body_exp["project"]["github"]["remoteUrl"],
        json!("https://github.com/acme/explicit-local.git")
    );
    assert!(!body_exp.to_string().contains("ghp_explicit_secret"));
    let exp_id = body_exp["project"]["id"]
        .as_str()
        .expect("explicit id")
        .to_string();
    let (st_get_exp, body_get_exp) = send_get_json(port, &format!("/api/projects/{exp_id}")).await;
    assert_eq!(st_get_exp, StatusCode::OK, "get explicit={body_get_exp}");
    assert_eq!(body_get_exp["kind"], json!("local"));
    assert_eq!(body_get_exp["github"]["owner"], json!("acme"));
    assert_eq!(
        body_get_exp["github"]["remoteUrl"],
        json!("https://github.com/acme/explicit-local.git")
    );
    assert!(!body_get_exp.to_string().contains("ghp_explicit_secret"));

    let bare_src = root.join("bare-src.git");
    let seed_repo = root.join("seed-clone-repo");
    init_git_repo(&seed_repo, None);
    let bare_ok = af_desk_server::git_env::git_std_command()
        .args([
            "clone",
            "--bare",
            seed_repo.to_str().expect("seed utf8"),
            bare_src.to_str().expect("bare utf8"),
        ])
        .status()
        .expect("git clone --bare")
        .success();
    assert!(bare_ok, "bare clone setup");
    let file_url = format!("file://{}", bare_src.display());
    let (st_clone_default, body_clone_default) = send_post_json(
        port,
        "/api/projects",
        &json!({
            "source": { "type": "clone", "url": file_url },
        }),
    )
    .await;
    assert_eq!(
        st_clone_default,
        StatusCode::CREATED,
        "clone default={body_clone_default}"
    );
    let cloned_path = PathBuf::from(
        body_clone_default["project"]["path"]
            .as_str()
            .expect("cloned path"),
    );
    assert!(
        cloned_path.starts_with(root.join("data").join("clones")),
        "expected data_dir/clones confinement, got {}",
        cloned_path.display()
    );
    assert!(cloned_path.join(".git").exists());
    assert_eq!(body_clone_default["project"]["isGitRepo"], json!(true));
    assert_eq!(body_clone_default["detected"]["isGitRepo"], json!(true));

    let clone_parent = root.join("custom-clone-parent");
    fs::create_dir_all(&clone_parent).expect("mkdir clone parent");
    let (st_clone_parent, body_clone_parent) = send_post_json(
        port,
        "/api/projects",
        &json!({
            "source": {
                "type": "clone",
                "url": format!("file://{}", bare_src.display()),
                "parentDir": clone_parent.display().to_string(),
            },
        }),
    )
    .await;
    assert_eq!(
        st_clone_parent,
        StatusCode::CREATED,
        "clone parent={body_clone_parent}"
    );
    assert_eq!(
        body_clone_parent["project"]["path"],
        json!(clone_parent.join("bare-src").display().to_string())
    );

    server.shutdown().await;
}

fn bare_repo_url(root: &Path, marker: &str, folder: &str) -> String {
    let seed = root.join(format!("seed-{marker}"));
    fs::create_dir_all(&seed).expect("mkdir seed");
    fs::write(seed.join("marker.txt"), marker).expect("write marker");
    init_git_repo(&seed, None);
    let bare = root.join(marker).join(format!("{folder}.git"));
    fs::create_dir_all(bare.parent().expect("bare parent")).expect("mkdir bare parent");
    let cloned = af_desk_server::git_env::git_std_command()
        .args(["clone", "-q", "--bare"])
        .arg(&seed)
        .arg(&bare)
        .status()
        .expect("git clone --bare")
        .success();
    assert!(cloned, "bare clone setup");
    format!("file://{}", bare.display())
}

fn marker_of(dir: &Path) -> String {
    fs::read_to_string(dir.join("marker.txt")).expect("read marker")
}

#[tokio::test]
async fn git_import_without_a_path_is_named_after_the_repository() {
    let root = temp_dir("clone-name");
    let _guard = TempDirGuard(root.clone());
    let server = start_test_server(&root).await;
    let port = server.port();
    let clones = root.join("data").join("clones");
    let first_url = bare_repo_url(&root, "first", "sample-repo");
    let second_url = bare_repo_url(&root, "second", "sample-repo");

    let mut imported = Vec::new();
    for (url, marker) in [(&first_url, "first"), (&second_url, "second")] {
        let (status, body) = send_post_json(
            port,
            "/api/projects",
            &json!({ "source": { "type": "clone", "url": url } }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{marker}={body}");
        assert_eq!(body["created"], json!(true), "{marker}={body}");
        assert_eq!(body["project"]["name"], json!("sample-repo"), "{body}");
        let id = body["project"]["id"].as_str().expect("id").to_string();
        let path = PathBuf::from(body["project"]["path"].as_str().expect("path"));
        assert!(path.starts_with(&clones), "{}", path.display());
        assert_eq!(marker_of(&path), marker);
        imported.push((id, path));
    }
    assert_ne!(imported[0].0, imported[1].0);
    assert_ne!(imported[0].1, imported[1].1);
    assert_eq!(marker_of(&imported[0].1), "first");

    let (status, body) =
        send_post_json(port, "/api/projects/clone", &json!({ "url": first_url })).await;
    assert_eq!(status, StatusCode::CREATED, "app flow={body}");
    let app_path = PathBuf::from(body["path"].as_str().expect("app flow path"));
    assert_eq!(
        app_path.file_name().and_then(|name| name.to_str()),
        Some("sample-repo")
    );
    assert_eq!(
        app_path.parent().and_then(Path::parent),
        Some(clones.as_path())
    );
    assert!(imported.iter().all(|(_, path)| path != &app_path));

    let (status, body) = send_post_json(
        port,
        "/api/projects",
        &json!({
            "source": { "type": "clone", "url": first_url },
            "name": "Chosen Name",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "explicit name={body}");
    assert_eq!(body["project"]["name"], json!("Chosen Name"));

    let chosen = root.join("chosen-target");
    let (status, body) = send_post_json(
        port,
        "/api/projects/clone",
        &json!({ "url": first_url, "targetDir": chosen.display().to_string() }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "explicit target={body}");
    assert_eq!(body["path"], json!(chosen.display().to_string()));

    let before = fs::read_dir(&clones).expect("read clones").count();
    for tail in ["..", ".", ".git"] {
        let (status, body) = send_post_json(
            port,
            "/api/projects/clone",
            &json!({ "url": format!("{first_url}/{tail}") }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{tail}={body}");
    }
    assert_eq!(fs::read_dir(&clones).expect("read clones").count(), before);

    server.shutdown().await;
    let restarted = start_test_server(&root).await;
    for (id, _) in &imported {
        let (status, body) = send_get_json(restarted.port(), &format!("/api/projects/{id}")).await;
        assert_eq!(status, StatusCode::OK, "after restart={body}");
        assert_eq!(body["name"], json!("sample-repo"), "{body}");
    }
    restarted.shutdown().await;
}

#[tokio::test]
async fn post_projects_rejects_incomplete_github_and_stores_complete_github() {
    let root = temp_dir("github-validation");
    let _guard = TempDirGuard(root.clone());
    let server = start_test_server(&root).await;
    let port = server.port();

    let repo_dir = root.join("gh-validation-repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");

    for invalid_github in [
        json!({ "owner": "acme", "repo": "demo" }),
        json!({
            "owner": "acme",
            "repo": "demo",
            "remoteUrl": "https://github.com/acme/demo.git",
            "defaultBranch": "   ",
        }),
        json!("acme/demo"),
    ] {
        let (st, body) = send_post_json(
            port,
            "/api/projects",
            &json!({
                "name": "Invalid GitHub",
                "path": repo_dir.display().to_string(),
                "kind": "github",
                "github": invalid_github,
            }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "body={body}");
        assert_eq!(body["error"]["code"], json!("invalid_request"));
    }

    let (st_list, list) = send_get_json(port, "/api/projects").await;
    assert_eq!(st_list, StatusCode::OK, "list={list}");
    assert_eq!(list, json!([]));

    let complete_github = json!({
        "owner": "acme",
        "repo": "complete",
        "remoteUrl": "https://github.com/acme/complete.git",
        "defaultBranch": "main",
    });
    let (st_ok, body_ok) = send_post_json(
        port,
        "/api/projects",
        &json!({
            "name": "Complete GitHub",
            "path": repo_dir.display().to_string(),
            "kind": "github",
            "github": complete_github,
        }),
    )
    .await;
    assert_eq!(st_ok, StatusCode::CREATED, "ok={body_ok}");
    assert_eq!(body_ok["created"], json!(true));
    assert_eq!(body_ok["project"]["github"], complete_github);

    let project_id = body_ok["project"]["id"].as_str().expect("project id");
    let (st_get, body_get) = send_get_json(port, &format!("/api/projects/{project_id}")).await;
    assert_eq!(st_get, StatusCode::OK, "get={body_get}");
    assert_eq!(body_get["github"], complete_github);

    server.shutdown().await;
}
