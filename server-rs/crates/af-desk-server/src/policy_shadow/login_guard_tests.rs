use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

use super::{
    LoginGuard, WriteTargetsInput, build_protected_path_input_with_home,
    is_forbidden_config_filename, is_protected_config_write_target_for_policy,
    is_protected_path_for_policy, registered_provider_home_env_vars,
};
use crate::config::{Config, HostMode};
use crate::features::read_api::system_fs::is_forbidden_config_relative_path;
use crate::providers::ReadOnlySupport;
use crate::providers::tests::LOCAL_DESCRIPTOR;
use crate::providers::{ProviderDescriptor, SupportedProvider, registered_descriptors};
use crate::server::{RunningServer, spawn_server};
use crate::session_runner::is_home_or_root_folder;

const CHILD_ROOT_ENV: &str = "AF_LOGIN_GUARD_CHILD_ROOT";
const CHILD_FINISHED_FILE: &str = "child-finished";
const TOKEN: &str = "login-guard-token-0123456789abcdef";
const BOT_ID: &str = "login-guard";
const CANARY: &str = "login-canary";

const DENIED_LOGIN_PATHS: &[&str] = &[
    ".claude/settings.json",
    ".claude/.credentials.json",
    ".codex/config.toml",
    ".codex/auth.json",
    ".gemini/oauth_creds.json",
    ".gemini/antigravity-cli/settings.json",
    ".gemini/antigravity-cli/oauth_creds.json",
    ".config/agy/token",
    ".agy/token",
    ".synthetic/profile/token",
    ".synthetic/synthetic-login.json",
    ".synthetic-store/token",
    ".synthetic-store/synthetic-store.json",
    ".config/synthetic/token",
];

const ALLOWED_PATHS: &[&str] = &[
    ".claude-notes/a.md",
    ".codex-notes/a.md",
    ".gemini/GEMINI.md",
    ".gemini/config/skills/a/SKILL.md",
    ".gemini-notes/a.md",
    ".config/agy-notes/a.md",
    ".config/other/a.md",
    ".agy-notes/a.md",
    ".synthetic-notes/a.md",
    ".synthetic-store-notes/a.md",
    ".config/synthetic-notes/a.md",
];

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
        super::stop_deny_message(af_protocol::policy::PolicyDenyReason::ProtectedPath)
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
            "policy_shadow::login_guard_tests::running_server_guards_every_provider_login_path",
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

#[test]
fn config_api_filename_guard_covers_every_provider_credential_file() {
    for descriptor in registered_descriptors() {
        assert_eq!(
            descriptor.credential_file_names().count() == 0,
            descriptor.id == LOCAL_DESCRIPTOR.id,
            "{}",
            descriptor.id
        );
        for name in descriptor.credential_file_names() {
            assert!(is_forbidden_config_filename(name), "{name}");
            assert!(is_forbidden_config_filename(&format!(
                "nested/{}",
                name.to_ascii_uppercase()
            )));
            assert!(!is_forbidden_config_filename(&format!("{name}.md")));
            assert!(!is_forbidden_config_filename(&format!("{name}/notes.md")));
        }
    }
}

#[test]
fn config_read_guard_blocks_every_provider_credential_file() {
    for name in registered_descriptors().flat_map(ProviderDescriptor::credential_file_names) {
        for blocked in [name.to_string(), format!("nested/{name}")] {
            assert!(
                is_forbidden_config_relative_path(Path::new(&blocked)),
                "{blocked}"
            );
        }
        assert!(!is_forbidden_config_relative_path(Path::new(&format!(
            "nested/{name}.md"
        ))));
    }
}

#[test]
fn config_write_guard_blocks_every_provider_credential_file() {
    let base = Path::new("/af-login-guard-project");
    let guarded = |rel: &str| {
        is_protected_config_write_target_for_policy(
            af_protocol::policy::ConfigWriteRoot::Project,
            base,
            rel,
            &base.join(rel),
            Path::new("/af-login-guard-data"),
            None,
        )
    };
    for name in registered_descriptors().flat_map(ProviderDescriptor::credential_file_names) {
        assert!(guarded(name), "{name}");
        assert!(guarded(&format!("nested/{name}")), "{name}");
        assert!(!guarded(&format!("nested/{name}.md")), "{name}");
    }
}

const LINK_CASES: &[(&str, &str)] = &[
    (".claude/.credentials.json", ""),
    (".codex/auth.json", ""),
    (".synthetic/synthetic-login.json", ""),
    (".claude", "/token"),
    (".codex", "/token"),
    (".synthetic", "/token"),
    (".synthetic-store/synthetic-store.json", ""),
    (".synthetic-store", "/token"),
    (".config", "/synthetic/token"),
];

fn blocked_by_every_guard(target: &Path, base: &Path, home: &str) -> bool {
    let data = base.join("data");
    let direct = is_protected_path_for_policy(target, &data, Some(home));
    let turn =
        af_protocol::policy::has_protected_write_target(&build_protected_path_input_with_home(
            &data,
            Some(home),
            &WriteTargetsInput::Targets(vec![target.to_path_buf()]),
        ));
    let config = is_protected_config_write_target_for_policy(
        af_protocol::policy::ConfigWriteRoot::Project,
        base,
        "notes.md",
        target,
        &data,
        Some(home),
    );
    assert_eq!([turn, config], [direct, direct], "{}", target.display());
    direct
}

#[test]
fn linked_login_paths_are_blocked_by_name_and_at_their_real_location() {
    let root = std::env::temp_dir().join(format!("af-login-links-{}", uuid::Uuid::new_v4()));
    for (index, (link_rel, inner)) in LINK_CASES.iter().enumerate() {
        let base = root.join(index.to_string());
        let home = base.join("home");
        let data = base.join("data");
        let real = base.join("real");
        let link = home.join(link_rel);
        fs::create_dir_all(link.parent().expect("link parent")).expect("mkdir link parent");
        if inner.is_empty() {
            fs::write(&real, CANARY).expect("real file");
        } else {
            fs::create_dir_all(&real).expect("real dir");
        }
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        let home_name = home.to_str().expect("utf-8 home");
        let resolved_home = fs::canonicalize(&home).expect("canonicalize home");
        let resolved_name = resolved_home.to_str().expect("utf-8 home");
        let guard = LoginGuard::for_home(&data, Some(home_name));
        for shared in af_protocol::policy::collect_protected_login_dirs_with_env(
            Some(&data),
            Some(home_name),
            &[],
        ) {
            assert!(guard.resolved_dirs.contains(&shared), "{shared}");
        }
        let rel = format!("{link_rel}{inner}");
        let blocked = |target: &str| blocked_by_every_guard(Path::new(target), &base, home_name);
        for name in [
            format!("{home_name}/{rel}"),
            format!("{resolved_name}/{rel}"),
            format!("{home_name}/./{rel}"),
            format!("{home_name}//{rel}"),
            format!("{home_name}/missing/../{rel}"),
        ] {
            for spelled_home in [home_name, resolved_name] {
                assert!(
                    blocked_by_every_guard(Path::new(&name), &base, spelled_home),
                    "HOME={spelled_home} {name}"
                );
            }
        }
        for spelled in every_spelling(&resolved_folder(&base).join("real")) {
            let spelled = spelled.display();
            assert!(blocked(&format!("{spelled}{inner}")), "{rel} {spelled}");
            assert!(
                !blocked(&format!("{spelled}-notes/a.md")),
                "{rel} {spelled}"
            );
        }
        assert!(!blocked(&format!("{home_name}/notes/{rel}.md")), "{rel}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_linked_login_folder_is_found_without_permission_to_open_it() {
    use std::os::unix::fs::PermissionsExt;
    with_plain_home(|root| {
        let home = root.join("home");
        let home_name = home.to_str().expect("utf-8 home");
        let real = root.join("real");
        fs::create_dir_all(&real).expect("mkdir real");
        std::os::unix::fs::symlink(&real, home.join(".synthetic-store")).expect("symlink");
        fs::set_permissions(&real, fs::Permissions::from_mode(0o000)).expect("close real");
        assert!(fs::read_dir(&real).is_err());
        let blocked = is_protected_path_for_policy(&real, &root.join("data"), Some(home_name));
        fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).expect("reopen real");
        assert!(blocked);
    });
}

#[test]
fn login_links_that_lead_to_a_shared_folder_or_nowhere_block_nothing_else() {
    with_plain_home(|root| {
        let home = root.join("home");
        let home_name = home.to_str().expect("utf-8 home");
        let link = home.join(".synthetic-store");
        let notes = home.join("repo/notes.md");
        for (target, target_blocked) in [
            (PathBuf::from("/"), false),
            (root.to_path_buf(), false),
            (home.clone(), false),
            (link.clone(), false),
            (root.join("missing"), true),
        ] {
            std::os::unix::fs::symlink(&target, &link).expect("symlink");
            assert!(
                blocked_by_every_guard(&link.join("token"), root, home_name),
                "{}",
                target.display()
            );
            assert!(
                !blocked_by_every_guard(&notes, root, home_name),
                "{}",
                target.display()
            );
            let env_link = link.to_str().expect("utf-8 link");
            for (home, env) in [(Some(home_name), &[][..]), (None, &[(env_link, false)][..])] {
                let dirs = LoginGuard::for_home_and_env(root, home, env).into_dirs();
                assert!(!dirs.contains(&"/".to_string()), "{}", target.display());
            }
            if target_blocked {
                assert!(blocked_by_every_guard(
                    &target.join("token"),
                    root,
                    home_name
                ));
            }
            fs::remove_file(&link).expect("remove link");
        }
    });
}

#[test]
fn a_login_link_to_a_folder_that_holds_a_settings_folder_blocks_only_the_login_files_there() {
    with_plain_home(|root| {
        let home = root.join("home");
        let home_name = home.to_str().expect("utf-8 home");
        let shared = root.join("shared");
        fs::create_dir_all(shared.join("claude")).expect("mkdir shared");
        for (name, target) in [
            (".claude", shared.join("claude")),
            (".synthetic-store", shared.clone()),
        ] {
            std::os::unix::fs::symlink(target, home.join(name)).expect("symlink");
        }
        for (target, blocked) in [
            (home.join(".synthetic-store/token"), true),
            (shared.join("synthetic-store.json"), true),
            (shared.join("claude/token"), true),
            (shared.join("notes.md"), false),
        ] {
            assert_eq!(
                blocked_by_every_guard(&target, root, home_name),
                blocked,
                "{}",
                target.display()
            );
        }
        let settings = home.join(".claude");
        assert!(!is_protected_config_write_target_for_policy(
            af_protocol::policy::ConfigWriteRoot::Claude,
            &settings,
            "settings.json",
            &settings.join("settings.json"),
            &root.join("data"),
            Some(home_name),
        ));
    });
}

#[test]
fn login_store_names_ignore_letter_case() {
    let home = "/af-login-store-home";
    for name in [
        ".Synthetic-Store/token",
        ".config/SYNTHETIC/token",
        ".CONFIG/synthetic",
    ] {
        assert!(
            is_protected_path_for_policy(
                &Path::new(home).join(name),
                Path::new("/af-login-store-data"),
                Some(home)
            ),
            "{name}"
        );
    }
}

#[test]
fn login_names_ignore_letter_case_and_the_macos_private_prefix() {
    let data = Path::new("/af-login-name-data");
    for root in ["/etc", "/tmp", "/var"] {
        let short = format!("{root}/af-login-name");
        let long = format!("/private{short}");
        let spellings = [
            (short.clone(), false),
            (short.to_uppercase(), false),
            (long.clone(), true),
            (long.to_uppercase(), true),
        ];
        for (saved, saved_private) in &spellings {
            for (asked, asked_private) in &spellings {
                let same_dir = saved_private == asked_private || cfg!(target_os = "macos");
                for (guard, dir) in [
                    (
                        LoginGuard::for_home_and_env(data, None, &[(saved, false)]),
                        "",
                    ),
                    (
                        LoginGuard::for_home_and_env(data, Some(saved), &[]),
                        "/.synthetic-store",
                    ),
                ] {
                    let token = format!("{asked}{dir}/token");
                    let notes = format!("{asked}{dir}-notes/a.md");
                    assert!(
                        !same_dir || guard.blocks_by_name(Path::new(&token)),
                        "{saved} {token}"
                    );
                    assert!(!guard.blocks_by_name(Path::new(&notes)), "{saved} {notes}");
                    let dirs = guard.into_dirs();
                    assert!(
                        !same_dir || af_protocol::policy::is_protected_write_target(&token, &dirs),
                        "{saved} {token}: {dirs:?}"
                    );
                    assert!(
                        !af_protocol::policy::is_protected_write_target(&notes, &dirs),
                        "{saved} {notes}: {dirs:?}"
                    );
                }
            }
        }
    }
    let guard = LoginGuard::for_home_and_env(data, None, &[("/variable/login", false)]);
    assert!(guard.blocks_by_name(Path::new("/variable/login/token")));
    assert!(!guard.blocks_by_name(Path::new("/private/variable/login/token")));
}

const PROFILE_ENV_ROOT: &str = "AF_LOGIN_GUARD_PROFILE_ENV_ROOT";
const PROFILE_ENV_KEY: &str = "AF_LOGIN_GUARD_PROFILE_ENV_KEY";

fn run_profile_env_child(test: &str, root: &Path, home: &Path, key: &str, value: &Path) {
    let mut child = Command::new(std::env::current_exe().expect("test binary"));
    child.args([
        "--exact",
        &format!("policy_shadow::login_guard_tests::{test}"),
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

fn without_private_prefix(path: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix("/private").ok()?;
    Some(Path::new("/").join(rest))
}

fn check_profile_env_dir(root: &Path, key: &str) {
    let value = PathBuf::from(std::env::var_os(key).expect("profile dir"));
    let home = std::env::var("HOME").expect("HOME");
    let real = fs::canonicalize(&value).expect("canonicalize profile dir");
    let named = if value.starts_with(root) {
        value.clone()
    } else {
        Path::new("/private").join(value.strip_prefix("/").expect("absolute profile dir"))
    };
    let detour = root.join("detour");
    let _ = fs::remove_file(&detour);
    std::os::unix::fs::symlink(&value, &detour).expect("symlink detour");
    let mut targets = vec![
        (value.join("token"), true),
        (value.join("./missing/../token"), true),
        (named.join("token"), true),
        (real.join("token"), true),
        (detour.join("token"), true),
        (format!("{}-notes/a.md", value.display()).into(), false),
        (format!("{}-notes/a.md", named.display()).into(), false),
    ];
    targets.extend(without_private_prefix(&named).map(|short| (short.join("token"), true)));
    for (target, expected) in targets {
        assert_eq!(
            blocked_by_every_guard(&target, root, &home),
            expected,
            "{key}={} {}",
            value.display(),
            target.display()
        );
    }
}

#[test]
fn profile_env_dirs_stay_blocked_by_name_for_every_provider() {
    if let Some(root) = std::env::var_os(PROFILE_ENV_ROOT) {
        let key = std::env::var(PROFILE_ENV_KEY).expect("profile env key");
        check_profile_env_dir(Path::new(&root), &key);
        return;
    }
    let root = fs::canonicalize(std::env::temp_dir())
        .expect("canonicalize temp dir")
        .join(format!("af-profile-env-{}", uuid::Uuid::new_v4()));
    for dir in ["plain", "real", "parent/profile", "data", "home"] {
        fs::create_dir_all(root.join(dir)).expect("mkdir");
    }
    for (real, link) in [("real", "link"), ("parent", "parent-link")] {
        std::os::unix::fs::symlink(root.join(real), root.join(link)).expect("symlink");
    }
    for (key, _) in registered_provider_home_env_vars() {
        for dir in ["plain", "link", "parent-link/profile"] {
            let value = root.join(dir);
            for value in without_private_prefix(&value).into_iter().chain([value]) {
                run_profile_env_child(
                    "profile_env_dirs_stay_blocked_by_name_for_every_provider",
                    &root,
                    &root.join("home"),
                    key,
                    &value,
                );
            }
        }
    }
    let _ = fs::remove_dir_all(&root);
}

fn resolved_folder(path: &Path) -> PathBuf {
    fs::canonicalize(path).expect("canonicalize folder")
}

fn with_linked_home(run: impl FnOnce(&Path)) {
    let root = std::env::temp_dir().join(format!("af-linked-home-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(root.join("Home")).expect("mkdir home");
    std::os::unix::fs::symlink(root.join("Home"), root.join("Home-Link")).expect("symlink home");
    run(&root);
    let _ = fs::remove_dir_all(&root);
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

#[test]
fn every_spelling_of_a_folder_gets_the_same_verdict() {
    with_plain_home(|root| {
        let home = root.join("home");
        let other_homes = other_spellings(&home);
        let mut pairs = vec![(home.clone(), home.clone())];
        pairs.extend(
            other_homes
                .iter()
                .map(|other| (other.clone(), home.clone())),
        );
        pairs.extend(
            other_homes
                .iter()
                .map(|other| (home.clone(), other.clone())),
        );
        pairs.extend(
            other_homes
                .iter()
                .cloned()
                .zip(other_homes.iter().rev().cloned()),
        );
        for (spelled_home, target_home) in pairs {
            let home_name = spelled_home.to_str().expect("utf-8 home");
            for (rels, blocked) in [
                (DENIED_LOGIN_PATHS, true),
                (ALLOWED_PATHS, false),
                (&["repo/notes.md"][..], false),
            ] {
                for rel in rels {
                    let target = target_home.join(rel);
                    assert_eq!(
                        blocked_by_every_guard(&target, root, home_name),
                        blocked,
                        "HOME={home_name} {}",
                        target.display()
                    );
                }
            }
        }
    });
}

#[test]
fn links_to_plain_folders_stay_open() {
    with_plain_home(|root| {
        let home = root.join("home");
        let home_name = home.to_str().expect("utf-8 home");
        let links = root.join("links");
        fs::create_dir_all(&links).expect("mkdir links");
        let mut target = home.join("repo");
        for name in ["first", "second", "third"] {
            let link = links.join(name);
            std::os::unix::fs::symlink(&target, &link).expect("symlink");
            for spelled in every_spelling(&link) {
                for inner in ["notes.md", "missing/notes.md"] {
                    let path = spelled.join(inner);
                    assert!(
                        !blocked_by_every_guard(&path, root, home_name),
                        "{}",
                        path.display()
                    );
                }
            }
            target = link;
        }
        std::os::unix::fs::symlink(root.join("unplugged/repo"), links.join("gone"))
            .expect("symlink");
        assert!(!blocked_by_every_guard(
            &links.join("gone/notes.md"),
            root,
            home_name
        ));
    });
}

#[test]
fn home_and_root_folders_are_recognized_in_every_spelling() {
    with_plain_home(|root| {
        let home = root.join("home");
        let links = root.join("links");
        fs::create_dir_all(&links).expect("mkdir links");
        fs::create_dir_all(root.join("home-notes")).expect("mkdir sibling");
        for (name, target) in [
            ("home", home.clone()),
            ("home-again", links.join("home")),
            ("root", PathBuf::from("/")),
            ("repo", home.join("repo")),
            ("repo-again", links.join("repo")),
        ] {
            std::os::unix::fs::symlink(target, links.join(name)).expect("symlink");
        }
        let mut home_names = every_spelling(&home);
        home_names.extend(every_spelling(&links.join("home")));
        let mut home_folders = home_names.clone();
        home_folders.extend([links.join("home-again"), home.join("repo/..")]);
        #[cfg(target_os = "macos")]
        home_folders.push(spelled_by_inode(&home));
        let mut plain_folders = vec![root.join("home-notes"), root.join("missing/repo")];
        for folder in [
            home.join("repo"),
            links.join("repo-again"),
            links.join("home/repo"),
        ] {
            plain_folders.extend(every_spelling(&folder));
        }
        for home_name in &home_names {
            for folder in &home_folders {
                assert!(
                    is_home_or_root_folder(folder, Some(home_name)),
                    "HOME={} {}",
                    home_name.display(),
                    folder.display()
                );
            }
            for folder in &plain_folders {
                assert!(
                    !is_home_or_root_folder(folder, Some(home_name)),
                    "HOME={} {}",
                    home_name.display(),
                    folder.display()
                );
            }
        }
        for folder in [Path::new("/"), &links.join("root")] {
            assert!(is_home_or_root_folder(folder, None), "{}", folder.display());
        }
        assert!(!is_home_or_root_folder(&home, None));
    });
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

#[test]
fn protected_folder_message_names_no_provider_folder() {
    let message = super::stop_deny_message(af_protocol::policy::PolicyDenyReason::ProtectedPath);
    for dir in registered_descriptors().flat_map(ProviderDescriptor::private_home_dirs) {
        assert!(!message.contains(dir), "{dir}: {message}");
    }
    assert!(message.contains("실제 위치") && message.contains("다시 골라"));
}

#[test]
fn every_spelling_of_a_profile_dir_gets_the_same_verdict() {
    with_plain_home(|root| {
        for (profile, spelled_profile) in [root, Path::new("/usr/local/af-login-name")]
            .map(|base| base.join("profile"))
            .iter()
            .flat_map(|dir| every_spelling(dir).into_iter().map(move |name| (dir, name)))
        {
            let sibling = profile.with_file_name("profile-notes");
            let value = spelled_profile.to_str().expect("utf-8 profile");
            for follows_links in [true, false] {
                let guard = || LoginGuard::for_home_and_env(root, None, &[(value, follows_links)]);
                for target in every_spelling(&profile.join("token")) {
                    let resolved = af_protocol::policy::resolve_path_for_policy(&target);
                    assert!(
                        af_protocol::policy::is_protected_write_target(
                            &resolved,
                            &guard().into_dirs()
                        ),
                        "{value} {}",
                        target.display()
                    );
                    assert!(
                        follows_links || guard().blocks_by_name(&target),
                        "{value} {}",
                        target.display()
                    );
                }
                for target in every_spelling(&sibling.join("a.md")) {
                    let resolved = af_protocol::policy::resolve_path_for_policy(&target);
                    assert!(
                        !guard().blocks_by_name(&target)
                            && !af_protocol::policy::is_protected_write_target(
                                &resolved,
                                &guard().into_dirs()
                            ),
                        "{value} {}",
                        target.display()
                    );
                }
            }
        }
    });
}

#[cfg(target_os = "macos")]
#[test]
fn a_path_that_hides_its_folder_is_blocked_like_any_unresolved_path() {
    with_plain_home(|root| {
        let home = root.join("home");
        let home_name = home.to_str().expect("utf-8 home");
        let hidden = spelled_by_inode(&home);
        for target in [hidden.clone(), hidden.join("repo/notes.md")] {
            assert!(
                blocked_by_every_guard(&target, root, home_name),
                "{}",
                target.display()
            );
            assert!(
                LoginGuard::for_home(root, Some(home_name)).blocks_by_name(&target),
                "{}",
                target.display()
            );
        }
    });
}

const DEFAULT_LOGIN_DIR: &str = ".gemini/antigravity-cli";

#[test]
fn default_login_dir_settings_stay_writable_when_a_profile_env_var_repeats_that_dir() {
    if let Some(root) = std::env::var_os(PROFILE_ENV_ROOT) {
        let root = Path::new(&root);
        let home = std::env::var("HOME").expect("HOME");
        let login_dir = Path::new(&home).join(DEFAULT_LOGIN_DIR);
        let settings = login_dir.join("settings.json");
        assert!(!is_protected_config_write_target_for_policy(
            af_protocol::policy::ConfigWriteRoot::Agy,
            &login_dir,
            "settings.json",
            &settings,
            &root.join("data"),
            Some(&home),
        ));
        assert!(blocked_by_every_guard(&settings, root, &home));
        return;
    }
    with_linked_home(|root| {
        let linked_home = root.join("Home-Link");
        let linked_homes = [
            (linked_home.clone(), linked_home.clone()),
            (linked_home.clone(), root.join("home-link")),
            (linked_home, root.join("Home")),
        ];
        let named_homes = [
            ("/af-default-login/Home", "/af-default-login/Home"),
            ("/af-default-login/Home", "/af-default-login/home"),
            ("/var/af-default-login/Home", "/var/af-default-login/home"),
            ("/var/af-default-login", "/private/var/af-default-login"),
            ("/private/var/af-default-login", "/var/af-default-login"),
            ("/tmp/af-default-login", "/private/tmp/af-default-login"),
            ("/private/tmp/af-default-login", "/tmp/af-default-login"),
            ("/private/tmp/af-default-login", "/TMP/AF-Default-Login"),
        ]
        .map(|(home, repeated_home)| (PathBuf::from(home), PathBuf::from(repeated_home)));
        let resolved_home = resolved_folder(&root.join("Home"));
        let spelled_homes: Vec<_> = other_spellings(&resolved_home)
            .into_iter()
            .flat_map(|spelled| {
                [
                    (spelled.clone(), resolved_home.clone()),
                    (resolved_home.clone(), spelled),
                ]
            })
            .collect();
        for (home, repeated_home) in linked_homes
            .iter()
            .chain(&named_homes)
            .chain(&spelled_homes)
        {
            for (key, _) in registered_provider_home_env_vars() {
                run_profile_env_child(
                    "default_login_dir_settings_stay_writable_when_a_profile_env_var_repeats_that_dir",
                    root,
                    home,
                    key,
                    &repeated_home.join(DEFAULT_LOGIN_DIR),
                );
            }
        }
    });
}

#[test]
fn provider_without_login_or_settings_leaves_every_other_guard_in_place() {
    assert_eq!(LOCAL_DESCRIPTOR.private_home_dirs().count(), 0);
    assert_eq!(LOCAL_DESCRIPTOR.credential_files().count(), 0);
    assert_eq!(LOCAL_DESCRIPTOR.credential_file_names().count(), 0);
    assert_eq!(LOCAL_DESCRIPTOR.credential_env_vars().count(), 0);
    let data = Path::new("/af-local-provider-data");
    let home = "/af-local-provider-home";
    let without_registry =
        af_protocol::policy::collect_protected_login_dirs_with_env(Some(data), Some(home), &[]);
    let guard = LoginGuard::for_home_and_env(data, Some(home), &[]).into_dirs();
    for dir in &without_registry {
        assert!(guard.contains(dir), "{dir}");
    }
    let without_home = LoginGuard::for_home_and_env(data, None, &[]).into_dirs();
    for dirs in [&without_registry, &guard, &without_home] {
        assert!(dirs.contains(&"/af-local-provider-data/vault".to_string()));
        for dir in dirs {
            assert!(dir.len() > 1 && dir != home, "{dir:?}");
        }
    }
    for rel in [".claude", ".codex", ".gemini/antigravity-cli"] {
        assert!(af_protocol::policy::is_protected_write_target(
            &format!("{home}/{rel}/token"),
            &without_registry
        ));
    }
    for (rels, expected) in [(DENIED_LOGIN_PATHS, true), (ALLOWED_PATHS, false)] {
        for rel in rels {
            let target = Path::new(home).join(rel);
            assert_eq!(
                is_protected_path_for_policy(&target, data, Some(home)),
                expected,
                "{rel}"
            );
        }
    }
    assert!(is_forbidden_config_filename("auth.json"));
    assert!(!is_forbidden_config_filename("notes.md"));
}
