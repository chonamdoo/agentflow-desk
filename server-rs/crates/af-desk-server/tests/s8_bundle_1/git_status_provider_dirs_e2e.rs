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

#[tokio::test]
async fn real_server_rejects_conflict_commits_including_subdir_cwd_and_allows_resolved_merge() {
    let srv = OutOfProcessSandbox::start(SandboxLaunchConfig {
        label: "conflict-commit-e2e".into(),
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

    let repo = &srv.repos["main"];
    let sub = repo.join("sub");
    std::fs::create_dir_all(&sub).expect("mkdir sub");

    let run_git = |args: &[&str]| {
        let out = git_std_command()
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("git");
        (out.status.success(), out)
    };
    let git_ok = |args: &[&str]| -> String {
        let (ok, out) = run_git(args);
        assert!(
            ok,
            "git {args:?} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    let default_branch = git_ok(&["rev-parse", "--abbrev-ref", "HEAD"]);
    let (status, root_created) = srv
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({ "role": "worker", "cwd": repo })),
        )
        .await
        .expect("create root session");
    assert_eq!(status, StatusCode::CREATED, "{root_created}");
    let root_sid = root_created["session"]["id"].as_str().expect("root sid");

    let (status, sub_created) = srv
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({ "role": "worker", "cwd": sub })),
        )
        .await
        .expect("create sub session");
    assert_eq!(status, StatusCode::CREATED, "{sub_created}");
    let sub_sid = sub_created["session"]["id"].as_str().expect("sub sid");

    let conflict_content = "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch\n";
    srv.write_repo_file("main", "conflict.txt", conflict_content)
        .expect("write conflict");
    git_ok(&["add", "conflict.txt"]);
    let before_count = git_ok(&["rev-list", "--count", "HEAD"]);

    let (status, rejected) = srv
        .request(
            Method::POST,
            &format!("/api/sessions/{sub_sid}/git/commit"),
            Some(json!({ "message": "bypass via subdir", "stageAll": false })),
        )
        .await
        .expect("subdir commit request");
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["error"]["code"], "git_unresolved_conflict");
    assert_eq!(git_ok(&["rev-list", "--count", "HEAD"]), before_count);
    assert_eq!(git_ok(&["diff", "--cached", "--name-only"]), "conflict.txt");

    git_ok(&["reset", "--hard", "HEAD"]);
    git_ok(&["clean", "-fd"]);
    std::fs::create_dir_all(&sub).expect("recreate sub");

    git_ok(&["checkout", "-b", "side"]);
    srv.write_repo_file("main", "README.md", "side line\n")
        .expect("write side readme");
    git_ok(&["commit", "-am", "side commit"]);
    let side_sha = git_ok(&["rev-parse", "HEAD"]);
    git_ok(&["checkout", &default_branch]);
    srv.write_repo_file("main", "README.md", "main line\n")
        .expect("write main readme");
    git_ok(&["commit", "-am", "main commit"]);

    let (merged_ok, _) = run_git(&["merge", "--no-commit", "side"]);
    assert!(!merged_ok, "expected merge conflict");
    let before_merge_count = git_ok(&["rev-list", "--first-parent", "--count", "HEAD"])
        .parse::<u64>()
        .expect("first-parent count");
    assert!(!git_ok(&["ls-files", "-u"]).is_empty());

    let (status, rejected) = srv
        .request(
            Method::POST,
            &format!("/api/sessions/{sub_sid}/git/commit"),
            Some(json!({ "message": "commit unmerged", "stageAll": true })),
        )
        .await
        .expect("unmerged commit request");
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["error"]["code"], "git_unresolved_conflict");
    assert!(!git_ok(&["ls-files", "-u"]).is_empty());
    assert_eq!(
        git_ok(&["rev-list", "--first-parent", "--count", "HEAD"])
            .parse::<u64>()
            .expect("first-parent count"),
        before_merge_count
    );

    srv.write_repo_file("main", "README.md", "resolved line\n")
        .expect("write resolved readme");
    let (status, committed) = srv
        .request(
            Method::POST,
            &format!("/api/sessions/{root_sid}/git/commit"),
            Some(json!({ "message": "resolved merge", "stageAll": true })),
        )
        .await
        .expect("resolved merge commit");
    assert_eq!(status, StatusCode::OK, "{committed}");
    assert_eq!(committed["ok"], true, "{committed}");
    assert!(git_ok(&["ls-files", "-u"]).is_empty());
    assert_eq!(git_ok(&["rev-parse", "HEAD^2"]), side_sha);
    assert_eq!(
        git_ok(&["rev-list", "--first-parent", "--count", "HEAD"])
            .parse::<u64>()
            .expect("first-parent count"),
        before_merge_count + 1
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn real_server_guards_merge_default_binary_merge_text_and_multi_blob_drain() {
    let srv = OutOfProcessSandbox::start(SandboxLaunchConfig {
        label: "merge-attr-drain-e2e".into(),
        paths: RunnerPaths {
            server_bin: env!("CARGO_BIN_EXE_af-desk-server").into(),
            migrations_dir: af_desk_db::test_support::migrations_dir(),
            ..Default::default()
        },
        git_repos: vec![GitRepoFixture {
            name: "main".into(),
            init_git: true,
            initial_files: [("seed.txt".to_string(), "seed\n".to_string())].into(),
            ..Default::default()
        }],
        ..Default::default()
    })
    .await
    .expect("start af-desk-server");

    let repo = &srv.repos["main"];
    let run_git = |args: &[&str]| {
        let out = git_std_command()
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("git");
        (out.status.success(), out)
    };
    let git_ok = |args: &[&str]| -> String {
        let (ok, out) = run_git(args);
        assert!(
            ok,
            "git {args:?} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    let default_branch = git_ok(&["rev-parse", "--abbrev-ref", "HEAD"]);
    let (status, created) = srv
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({ "role": "worker", "cwd": repo })),
        )
        .await
        .expect("create session");
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["session"]["id"].as_str().expect("sid");

    git_ok(&["config", "merge.default", "binary"]);
    git_ok(&["checkout", "-b", "side-default-bin"]);
    srv.write_repo_file("main", "seed.txt", "side change\n")
        .expect("write side seed");
    git_ok(&["commit", "-am", "side default bin"]);
    git_ok(&["checkout", &default_branch]);
    srv.write_repo_file("main", "seed.txt", "main change\n")
        .expect("write main seed");
    git_ok(&["commit", "-am", "main default bin"]);

    let (merged_ok, _) = run_git(&["merge", "--no-commit", "side-default-bin"]);
    assert!(!merged_ok, "expected conflict under merge.default=binary");
    assert!(!git_ok(&["ls-files", "-u"]).is_empty());
    let worktree_seed = std::fs::read_to_string(repo.join("seed.txt")).expect("read seed");
    assert!(!worktree_seed.contains("<<<<<<< "), "{worktree_seed}");
    let before_count = git_ok(&["rev-list", "--first-parent", "--count", "HEAD"])
        .parse::<u64>()
        .expect("first-parent count");

    let (status, rejected) = srv
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/git/commit"),
            Some(json!({ "message": "commit merge.default=binary", "stageAll": true })),
        )
        .await
        .expect("commit under merge.default=binary");
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["error"]["code"], "git_unresolved_conflict");
    assert!(!git_ok(&["ls-files", "-u"]).is_empty());
    assert_eq!(
        git_ok(&["rev-list", "--first-parent", "--count", "HEAD"])
            .parse::<u64>()
            .expect("first-parent count"),
        before_count
    );

    git_ok(&["merge", "--abort"]);

    srv.write_repo_file("main", ".gitattributes", "*.txt merge=text\n")
        .expect("write gitattributes");
    srv.write_repo_file("main", "note.txt", "base note\n")
        .expect("write note base");
    git_ok(&["add", ".gitattributes", "note.txt"]);
    git_ok(&["commit", "-m", "add merge=text rule"]);

    git_ok(&["checkout", "-b", "side-merge-text"]);
    srv.write_repo_file("main", "note.txt", "side note\n")
        .expect("write side note");
    git_ok(&["commit", "-am", "side merge=text"]);
    let side_text_sha = git_ok(&["rev-parse", "HEAD"]);
    git_ok(&["checkout", &default_branch]);
    srv.write_repo_file("main", "note.txt", "main note\n")
        .expect("write main note");
    git_ok(&["commit", "-am", "main merge=text"]);

    let (merged_ok, _) = run_git(&["merge", "--no-commit", "side-merge-text"]);
    assert!(!merged_ok, "expected conflict for merge=text");
    assert!(!git_ok(&["ls-files", "-u"]).is_empty());
    let before_text_merge = git_ok(&["rev-list", "--first-parent", "--count", "HEAD"])
        .parse::<u64>()
        .expect("first-parent count");
    srv.write_repo_file("main", "note.txt", "resolved text merge\n")
        .expect("write resolved note");

    let (status, committed) = srv
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/git/commit"),
            Some(json!({ "message": "resolved merge=text", "stageAll": true })),
        )
        .await
        .expect("commit resolved merge=text");
    assert_eq!(status, StatusCode::OK, "{committed}");
    assert_eq!(committed["ok"], true, "{committed}");
    assert!(git_ok(&["ls-files", "-u"]).is_empty());
    assert_eq!(git_ok(&["rev-parse", "HEAD^2"]), side_text_sha);
    assert_eq!(
        git_ok(&["rev-list", "--first-parent", "--count", "HEAD"])
            .parse::<u64>()
            .expect("first-parent count"),
        before_text_merge + 1
    );

    git_ok(&["config", "--unset", "merge.default"]);
    std::fs::remove_file(repo.join(".gitattributes")).expect("remove gitattributes");
    let make_large_text = |tag: &str| {
        let mut buf = format!("<<<<<<< HEAD\n{tag}-left\n=======\n{tag}-right\n>>>>>>> side\n");
        buf.push_str(&"x".repeat(24 * 1024));
        buf.push('\n');
        buf
    };
    let make_large_bin = |tag: &str| {
        let mut buf = format!("{tag}\0").into_bytes();
        buf.resize(24 * 1024, b'z');
        buf
    };
    let make_clean_large_text = |tag: &str| {
        let mut buf = format!("{tag}\n");
        buf.push_str(&"y".repeat(24 * 1024));
        buf.push('\n');
        buf
    };

    std::fs::write(repo.join("first.txt"), make_clean_large_text("seed-first"))
        .expect("write seed first");
    std::fs::write(
        repo.join("second.txt"),
        make_clean_large_text("seed-second"),
    )
    .expect("write seed second");
    git_ok(&["add", "-A"]);
    git_ok(&["commit", "-m", "seed large files"]);

    git_ok(&["checkout", "-b", "side-multi-blob"]);
    std::fs::write(repo.join("first.txt"), make_large_text("side-first"))
        .expect("write side first");
    std::fs::write(repo.join("second.txt"), make_large_bin("side-second"))
        .expect("write side second");
    git_ok(&["add", "first.txt", "second.txt"]);
    git_ok(&["commit", "-m", "side large blobs"]);

    git_ok(&["checkout", &default_branch]);
    std::fs::write(repo.join("first.txt"), make_large_text("main-first"))
        .expect("write main first");
    std::fs::write(
        repo.join("second.txt"),
        make_clean_large_text("main-second"),
    )
    .expect("write main second");
    git_ok(&["add", "first.txt", "second.txt"]);
    git_ok(&["commit", "-m", "main large blobs"]);

    let (merged_ok, _) = run_git(&["merge", "--no-commit", "side-multi-blob"]);
    assert!(!merged_ok, "expected multi-blob merge conflict");
    assert!(!git_ok(&["ls-files", "-u"]).is_empty());
    srv.write_repo_file("main", "first.txt", "resolved first\n")
        .expect("resolve first");
    srv.write_repo_file("main", "second.txt", "resolved second\n")
        .expect("resolve second");

    let (status, rejected) = srv
        .request(
            Method::POST,
            &format!("/api/sessions/{sid}/git/commit"),
            Some(json!({ "message": "multi-blob drain check", "stageAll": true })),
        )
        .await
        .expect("multi-blob drain commit");
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["error"]["code"], "git_unresolved_conflict");
    let err_msg = rejected["error"]["message"].as_str().unwrap_or("");
    assert!(err_msg.contains("second.txt"), "{err_msg}");
    assert!(!err_msg.contains("first.txt"), "{err_msg}");

    srv.shutdown().await;
}
