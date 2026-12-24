#![forbid(unsafe_code)]

use af_desk_server::git_env::git_std_command;
use af_desk_server::providers::SupportedProvider;
use af_journey_runner::sandbox::{OutOfProcessSandbox, RunnerPaths, SandboxLaunchConfig};
use af_journey_runner::schema::GitRepoFixture;
use http::{Method, StatusCode};
use serde_json::json;

#[tokio::test]
async fn real_server_hides_and_never_commits_untracked_provider_settings_dirs() {
    let srv = OutOfProcessSandbox::start(SandboxLaunchConfig {
        label: "provider-dirs".into(),
        paths: RunnerPaths {
            server_bin: env!("CARGO_BIN_EXE_af-desk-server").into(),
            migrations_dir: af_desk_db::test_support::migrations_dir(),
            ..Default::default()
        },
        git_repos: vec![GitRepoFixture {
            name: "main".into(),
            init_git: true,
            initial_files: [("README.md".to_string(), "seed\n".to_string())].into(),
            ..Default::default()
        }],
        ..Default::default()
    })
    .await
    .expect("start af-desk-server");

    let mut hidden = Vec::new();
    let mut visible = Vec::new();
    for provider in SupportedProvider::ALL {
        for dir in provider.descriptor().settings_dirs() {
            hidden.push(format!("{dir}/notes.md"));
            hidden.push(format!("nested/{dir}/notes.md"));
            visible.push(format!("src/{}/notes.md", dir.trim_start_matches('.')));
        }
    }
    visible.sort_unstable();
    assert!(visible.len() >= SupportedProvider::ALL.len());
    for path in hidden.iter().chain(&visible) {
        srv.write_repo_file("main", path, "note\n")
            .expect("write file");
    }

    let repo = &srv.repos["main"];
    let (status, created) = srv
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({ "role": "worker", "cwd": repo })),
        )
        .await
        .expect("create session");
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["session"]["id"].as_str().expect("session id");

    let (status, listed) = srv
        .request(
            Method::GET,
            &format!("/api/sessions/{sid}/git/status"),
            None,
        )
        .await
        .expect("git status");
    assert_eq!(status, StatusCode::OK, "{listed}");
    let mut listed_paths: Vec<&str> = listed["files"]
        .as_array()
        .expect("files")
        .iter()
        .filter_map(|file| file["path"].as_str())
        .collect();
    listed_paths.sort_unstable();
    assert_eq!(listed_paths, visible);

    let (status, committed) = srv
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/git/commit"),
            Some(json!({ "message": "commit visible files" })),
        )
        .await
        .expect("git commit");
    assert_eq!(status, StatusCode::OK, "{committed}");
    let shown = git_std_command()
        .args(["show", "--name-only", "--pretty=format:", "HEAD"])
        .current_dir(repo)
        .output()
        .expect("git show");
    assert!(shown.status.success());
    let shown = String::from_utf8(shown.stdout).expect("utf8 paths");
    let mut committed_paths: Vec<&str> = shown.lines().filter(|line| !line.is_empty()).collect();
    committed_paths.sort_unstable();
    assert_eq!(committed_paths, visible);

    srv.shutdown().await;
}
