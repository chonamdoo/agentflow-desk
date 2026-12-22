use std::fs;
use std::path::Path;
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
use crate::providers::{ProviderDescriptor, registered_descriptors};
use crate::server::spawn_server;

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
            "policy_shadow::login_guard_tests::running_server_guards_every_provider_login_path",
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

#[test]
fn config_api_filename_guard_covers_every_provider_credential_file() {
    for descriptor in registered_descriptors() {
        assert_ne!(
            descriptor.credential_file_names().count(),
            0,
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

struct LinkCase {
    link: &'static str,
    inner: &'static str,
    real_path_blocked: bool,
}

const LINK_CASES: &[LinkCase] = &[
    LinkCase {
        link: ".claude/.credentials.json",
        inner: "",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".codex/auth.json",
        inner: "",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".synthetic/synthetic-login.json",
        inner: "",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".claude",
        inner: "/token",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".codex",
        inner: "/token",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".synthetic",
        inner: "/token",
        real_path_blocked: true,
    },
    LinkCase {
        link: ".synthetic-store/synthetic-store.json",
        inner: "",
        real_path_blocked: false,
    },
    LinkCase {
        link: ".synthetic-store",
        inner: "/token",
        real_path_blocked: false,
    },
    LinkCase {
        link: ".config",
        inner: "/synthetic/token",
        real_path_blocked: false,
    },
];

#[test]
fn linked_login_paths_stay_blocked_by_name_and_only_settings_links_are_followed() {
    let root = std::env::temp_dir().join(format!("af-login-links-{}", uuid::Uuid::new_v4()));
    for (index, case) in LINK_CASES.iter().enumerate() {
        let base = root.join(index.to_string());
        let home = base.join("home");
        let data = base.join("data");
        let real = base.join("real");
        let link = home.join(case.link);
        fs::create_dir_all(link.parent().expect("link parent")).expect("mkdir link parent");
        if case.inner.is_empty() {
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
        let rel = format!("{}{}", case.link, case.inner);
        let blocked = |target: &str| {
            let target = Path::new(target);
            let direct = is_protected_path_for_policy(target, &data, Some(home_name));
            let turn = af_protocol::policy::has_protected_write_target(
                &build_protected_path_input_with_home(
                    &data,
                    Some(home_name),
                    &WriteTargetsInput::Targets(vec![target.to_path_buf()]),
                ),
            );
            let config = is_protected_config_write_target_for_policy(
                af_protocol::policy::ConfigWriteRoot::Project,
                &base,
                "notes.md",
                target,
                &data,
                Some(home_name),
            );
            assert_eq!([turn, config], [direct, direct], "{}", target.display());
            direct
        };
        for name in [
            format!("{home_name}/{rel}"),
            format!("{resolved_name}/{rel}"),
            format!("{home_name}/./{rel}"),
            format!("{home_name}//{rel}"),
            format!("{home_name}/missing/../{rel}"),
        ] {
            assert!(blocked(&name), "{name}");
        }
        let real_path = format!("{}{}", real.display(), case.inner);
        assert_eq!(blocked(&real_path), case.real_path_blocked, "{rel}");
        assert!(!blocked(&format!("{home_name}/notes/{rel}.md")), "{rel}");
    }
    let _ = fs::remove_dir_all(&root);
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
