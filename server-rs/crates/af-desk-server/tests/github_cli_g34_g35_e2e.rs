#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::{DeskDb, InboxItemRecord};
use af_desk_server::batch2_state::Batch2State;
use af_desk_server::factory::github_gh::GhCli;
use af_desk_server::factory::ports::RepoRef;
use af_desk_server::features::af_cli::pr_observer::PrObserver;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::watch;

#[path = "support/af_gc_run.rs"]
mod af_gc_run;

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-gh-g34-g35-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_fake_gh(dir: &Path, name: &str, script: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, script).expect("write fake gh");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake gh");
    path
}

fn spawn_test_server(root: &Path, gh_bin: &Path, token: &str) -> (u16, PathBuf, ChildGuard) {
    spawn_test_server_with_env(root, gh_bin, token, &[])
}

fn spawn_test_server_with_env(
    root: &Path,
    gh_bin: &Path,
    token: &str,
    extra_env: &[(&str, &str)],
) -> (u16, PathBuf, ChildGuard) {
    spawn_test_server_at(root, gh_bin, token, extra_env, 0)
}

fn spawn_test_server_at(
    root: &Path,
    gh_bin: &Path,
    token: &str,
    extra_env: &[(&str, &str)],
    port: u16,
) -> (u16, PathBuf, ChildGuard) {
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    fs::create_dir_all(&home_dir).expect("home dir");
    let tok_file = root.join("install-token");
    fs::write(&tok_file, format!("{token}\n")).expect("token file");
    fs::set_permissions(&tok_file, fs::Permissions::from_mode(0o600)).expect("chmod token");
    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        &port.to_string(),
        "--token-file",
        tok_file.to_str().expect("tok utf8"),
        "--lock-home",
        lock_dir.to_str().expect("lock utf8"),
        "--data-dir",
        data_dir.to_str().expect("data utf8"),
        "--migrations-dir",
        migrations_dir.to_str().expect("mig utf8"),
    ])
    .env("AFDESK_TEST_GH_BIN", gh_bin)
    .env("AFDESK_TOKEN", token)
    .env("AFDESK_VAULT_KEY", "test-vault-secret-not-for-gh")
    .env("AFDESK_HOME", root)
    .env("AF_DESK_HOME", root)
    .env("HOME", &home_dir)
    .env_remove("AF_BIN")
    .env_remove("AGENT_FLOW_STATE_ROOT")
    .env_remove("AFDESK_B_OFF")
    .envs(extra_env.iter().copied())
    .stdout(Stdio::piped())
    .stderr(Stdio::inherit());
    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("capture stdout");
    let guard = ChildGuard(Some(child));
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "server exited before ready");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready");
    let port = ready["port"].as_u64().expect("port") as u16;
    (port, data_dir, guard)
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
        .map(|v| serde_json::to_vec(&v).expect("serialize"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build req");
    let resp = sender.send_request(req).await.expect("send req");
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

const LIVE_HEAD_SHA: &str = "deadbeef11112222333344445555666677778888";

#[tokio::test]
async fn g34_g35_github_connection_sync_issue_create_and_pr_merge_e2e() {
    let root = unique_temp_dir("full");
    let log_file = root.join("gh-calls.log");
    let fake_gh = write_fake_gh(
        &root,
        "fake-gh",
        &format!(
            r#"#!/bin/sh
if [ -n "${{AFDESK_TOKEN:-}}" ] || [ -n "${{AFDESK_VAULT_KEY:-}}" ]; then
  echo "leaked server secret env" >&2
  exit 99
fi
echo "$@" >> "{}"
case "$1 $2" in
  "api repos/acme/demo/pulls/7")
    printf '{{"changed_files":4,"head":{{"sha":"{sha}"}}}}\n'
    exit 0
    ;;
  "api repos/acme/demo/pulls/7/files?per_page=100&page=1")
    printf '[{{"filename":"src/lib.rs","status":"modified","additions":1,"deletions":1,"patch":"@@ -1 +1 @@\\n-old\\n+new"}},{{"filename":"new.txt","status":"added","additions":1,"deletions":0,"patch":"@@ -0,0 +1 @@\\n+hi"}},{{"filename":"moved.rs","previous_filename":"old.rs","status":"renamed","additions":0,"deletions":0}},{{"filename":"gone.txt","status":"removed","additions":0,"deletions":1,"patch":"@@ -1 +0,0 @@\\n-bye"}}]\n'
    exit 0
    ;;
  "api user")
    printf '{{"login":"octocat","name":"The Octocat","avatar_url":"https://avatars.githubusercontent.com/u/1","html_url":"https://github.com/octocat"}}\n'
    exit 0
    ;;
  "issue list")
    printf '[{{"number":11,"title":"Real synced issue","state":"OPEN","url":"https://github.com/acme/demo/issues/11","labels":[{{"name":"bug"}}],"author":{{"login":"octocat"}},"body":"Details","comments":[{{"id":"c1"}}],"createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-02T00:00:00Z","closedAt":null,"stateReason":null}}]\n'
    exit 0
    ;;
  "issue view")
    printf '{{"number":11,"title":"Real synced issue","state":"OPEN","url":"https://github.com/acme/demo/issues/11","labels":[{{"name":"bug"}}],"author":{{"login":"octocat"}},"body":"Details","comments":[{{"databaseId":9001,"author":{{"login":"octocat"}},"body":"Triage note","createdAt":"2026-12-02T01:00:00Z","url":"https://github.com/acme/demo/issues/11#issuecomment-9001"}}],"createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-02T00:00:00Z","closedAt":null,"stateReason":null}}\n'
    exit 0
    ;;
  "pr list")
    printf '[{{"number":7,"title":"Fix pipeline","state":"OPEN","isDraft":false,"url":"https://github.com/acme/demo/pull/7","headRefName":"feat/fix-7","baseRefName":"main","headRefOid":"{sha}","statusCheckRollup":[{{"name":"ci","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://ci.example/1"}}],"author":{{"login":"octocat"}},"reviewDecision":"APPROVED","mergeable":"MERGEABLE","createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-03T00:00:00Z","mergedAt":null,"closedAt":null}}]\n'
    exit 0
    ;;
  "pr view")
    if [ "$3" = "7" ]; then
      printf '{{"number":7,"title":"Fix pipeline","state":"OPEN","isDraft":false,"url":"https://github.com/acme/demo/pull/7","headRefName":"feat/fix-7","baseRefName":"main","headRefOid":"{sha}","statusCheckRollup":[{{"name":"ci","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://ci.example/1"}}],"author":{{"login":"octocat"}},"reviewDecision":"APPROVED","mergeable":"MERGEABLE","mergeStateStatus":"CLEAN","body":"Live PR body","additions":12,"deletions":3,"changedFiles":1,"files":[{{"path":"src/lib.rs","status":"MODIFIED","additions":12,"deletions":3}}],"reviews":[{{"id":"rev-1","author":{{"login":"reviewer"}},"authorAssociation":"MEMBER","state":"APPROVED","body":"LGTM","submittedAt":"2026-12-03T01:00:00Z","url":"https://github.com/acme/demo/pull/7#pullrequestreview-1"}}],"commits":[{{"oid":"{sha}","messageHeadline":"fix pipeline"}}],"createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-03T00:00:00Z","mergedAt":null,"closedAt":null}}\n'
      exit 0
    fi
    ;;
  "issue create")
    case "$*" in
      *MISSING_REPO_TRIGGER*)
        echo "HTTP 404: Not Found (repository)" >&2
        exit 1
        ;;
    esac
    printf 'https://github.com/acme/demo/issues/42\n'
    exit 0
    ;;
  "pr merge")
    if [ "$3" = "7" ]; then
      case "$*" in
        *--match-head-commit*)
          case "$*" in
            *"--match-head-commit {sha}"*) ;;
            *)
              echo "Head branch was modified. Review and try the merge again." >&2
              exit 1
              ;;
          esac
          ;;
      esac
      printf 'Merged pull request #7\n'
      exit 0
    fi
    echo "merge conflict" >&2
    exit 1
    ;;
esac
echo "unexpected args: $@" >&2
exit 1
"#,
            log_file.display(),
            sha = LIVE_HEAD_SHA
        ),
    );

    let token = "test-gh-token-0123456789abcdef0123456789";
    let (port, data_dir, _guard) = spawn_test_server(&root, &fake_gh, token);

    let (st, conn) = http_req(port, token, Method::GET, "/api/github/connection", None).await;
    assert_eq!(st, StatusCode::OK, "{conn}");
    assert_eq!(conn["connected"], true);
    assert_eq!(conn["source"], "gh");
    assert_eq!(conn["login"], "octocat");
    assert_eq!(conn["account"]["login"], "octocat");

    let repo_dir = root.join("repo-demo");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo dir");
    fs::write(
        repo_dir.join(".git/config"),
        "[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = git@github.com:acme/demo.git\n",
    )
    .expect("write demo git config");
    let other_repo_dir = root.join("repo-other");
    fs::create_dir_all(other_repo_dir.join(".git")).expect("other repo dir");
    fs::write(
        other_repo_dir.join(".git/config"),
        "[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = https://github.com/acme/other.git\n",
    )
    .expect("write other git config");
    let no_repo_dir = root.join("repo-local-only");
    fs::create_dir_all(&no_repo_dir).expect("local repo dir");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let (proj, _) = db
        .create_project(&json!({
            "name": "Demo Repo",
            "path": repo_dir.to_str().expect("utf8")
        }))
        .expect("create demo proj");
    let (local_proj, _) = db
        .create_project(&json!({
            "name": "Local Only",
            "path": no_repo_dir.to_str().expect("utf8")
        }))
        .expect("create local proj");
    let (second_proj, _) = db
        .create_project(&json!({
            "name": "Second Repo",
            "path": other_repo_dir.to_str().expect("utf8")
        }))
        .expect("create second proj");
    let (sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "title": "Fix pipeline",
                "provider": "claude",
                "branch": "feat/fix-7"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET branch = 'feat/fix-7' WHERE id = ?1",
            [&sess.id],
        )?;
        Ok(())
    })
    .expect("attach branch to session");
    drop(db);

    let (st, no_repo_issue) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/github/issues", local_proj.id),
        Some(json!({ "title": "Should fail closed" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{no_repo_issue}");
    assert_eq!(no_repo_issue["error"]["code"], "github_repo_not_configured");
    let (st, local_issues) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/github/issues", local_proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{local_issues}");
    assert_eq!(local_issues["connection"]["connected"], true);
    assert!(local_issues["sync"].is_null());
    assert_eq!(local_issues["issues"].as_array().map(Vec::len), Some(0));

    let (st, sync_resp) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/github/sync", proj.id),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sync_resp}");
    assert_eq!(sync_resp["ok"], true);
    assert_eq!(sync_resp["projectId"], proj.id);
    assert!(sync_resp["lastSyncAt"].is_string(), "{sync_resp}");
    assert!(sync_resp["lastError"].is_null(), "{sync_resp}");
    assert!(sync_resp["intervalMs"].as_i64().is_some_and(|v| v > 0));
    assert!(sync_resp["nextSyncAt"].is_string(), "{sync_resp}");
    assert_eq!(sync_resp["repo"], "acme/demo");
    assert_eq!(sync_resp["syncedIssues"], 1);
    assert_eq!(sync_resp["syncedPrs"], 1);

    let (st, issues_list) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/github/issues?state=open", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{issues_list}");
    assert_eq!(issues_list["connection"]["connected"], true);
    assert_eq!(issues_list["sync"]["projectId"], proj.id);
    assert!(issues_list["sync"]["lastSyncAt"].is_string());
    assert_eq!(issues_list["issues"][0]["number"], 11);

    let (st, prs_list) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/github/prs?state=open", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{prs_list}");
    assert_eq!(prs_list["connection"]["connected"], true);
    assert_eq!(prs_list["sync"]["projectId"], proj.id);
    let expected_pr_id = format!("{}:7", proj.id);
    assert_eq!(prs_list["prs"][0]["id"], expected_pr_id);
    assert_eq!(prs_list["prs"][0]["headSha"], LIVE_HEAD_SHA);
    assert_eq!(prs_list["prs"][0]["checks"]["state"], "success");
    assert_eq!(prs_list["prs"][0]["checks"]["total"], 1);
    assert_eq!(prs_list["prs"][0]["checks"]["passed"], 1);
    assert_eq!(prs_list["prs"][0]["reviewDecision"], "approved");
    assert_eq!(prs_list["prs"][0]["mergeable"], "mergeable");

    let (st, single_issue) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/github/issues/11", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{single_issue}");
    assert!(single_issue.get("issue").is_none(), "{single_issue}");
    assert_eq!(single_issue["number"], 11);
    assert_eq!(
        single_issue["url"],
        "https://github.com/acme/demo/issues/11"
    );
    assert_eq!(single_issue["recentComments"][0]["id"], 9001);
    assert_eq!(single_issue["recentComments"][0]["body"], "Triage note");

    let (st, sess_gh) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/sessions/{}/github", sess.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sess_gh}");
    assert!(sess_gh.get("prs").is_none(), "{sess_gh}");
    assert!(sess_gh.get("issues").is_none(), "{sess_gh}");
    assert_eq!(sess_gh["connection"]["connected"], true);
    assert!(sess_gh["issue"].is_null());
    assert_eq!(sess_gh["pr"]["id"], expected_pr_id);
    assert_eq!(sess_gh["pr"]["number"], 7);
    assert_eq!(sess_gh["pr"]["headSha"], LIVE_HEAD_SHA);

    let (st, created_issue) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/github/issues", proj.id),
        Some(json!({
            "title": "Create via real gh CLI",
            "body": "Body text",
            "labels": ["enhancement"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_issue}");
    assert_eq!(created_issue["number"], 42);
    assert_eq!(
        created_issue["url"],
        "https://github.com/acme/demo/issues/42"
    );
    assert!(
        !created_issue["url"]
            .as_str()
            .unwrap_or("")
            .contains("github.com/local/")
    );

    let (st, missing_issue) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/github/issues", proj.id),
        Some(json!({ "title": "MISSING_REPO_TRIGGER" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_issue}");
    assert_eq!(missing_issue["error"]["code"], "github_not_found");

    let (st, zero_issue) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/github/issues/0", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{zero_issue}");
    assert_eq!(zero_issue["error"]["code"], "invalid_request");

    let (st, pr_view) = http_req(port, token, Method::GET, "/api/prs/7", None).await;
    assert_eq!(st, StatusCode::OK, "{pr_view}");
    assert!(pr_view.get("pr").is_none(), "{pr_view}");
    assert_eq!(pr_view["id"], expected_pr_id);
    assert_eq!(pr_view["number"], 7);
    assert_eq!(pr_view["state"], "open");
    assert_eq!(pr_view["headSha"], LIVE_HEAD_SHA);
    assert_eq!(pr_view["checks"]["state"], "success");
    assert_eq!(pr_view["body"], "Live PR body");
    assert_eq!(pr_view["additions"], 12);
    assert_eq!(pr_view["deletions"], 3);
    assert_eq!(pr_view["changedFiles"], 1);
    assert_eq!(pr_view["mergeState"], "clean");
    assert_eq!(pr_view["files"][0]["path"], "src/lib.rs");
    assert_eq!(pr_view["linkedIssues"], json!([]));

    let (st, diff) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/prs/{}:7/diff", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{diff}");
    assert_eq!(diff["headSha"], LIVE_HEAD_SHA);
    assert_eq!(diff["changedFiles"], 4);
    assert_eq!(
        diff["files"],
        json!([
            { "path": "src/lib.rs", "status": "modified", "additions": 1, "deletions": 1,
              "patch": "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n" },
            { "path": "new.txt", "status": "added", "additions": 1, "deletions": 0,
              "patch": "diff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+hi\n" },
            { "path": "moved.rs", "previousPath": "old.rs", "status": "renamed", "additions": 0,
              "deletions": 0, "patch": null },
            { "path": "gone.txt", "status": "removed", "additions": 0, "deletions": 1,
              "patch": "diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\n--- a/gone.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n" }
        ])
    );

    let (st, missing) = http_req(port, token, Method::GET, "/api/prs/999/diff", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing}");

    let (st, canonical_pr_view) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/prs/{}:7", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{canonical_pr_view}");
    assert_eq!(canonical_pr_view["projectId"], proj.id);
    assert_eq!(canonical_pr_view["id"], expected_pr_id);

    let (st, encoded_pr_view) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/prs/{}%3A7", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{encoded_pr_view}");
    assert_eq!(encoded_pr_view["projectId"], proj.id);
    assert_eq!(encoded_pr_view["id"], expected_pr_id);

    let (st, invalid_pct_pr) = http_req(port, token, Method::GET, "/api/prs/bad%ZZ", None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{invalid_pct_pr}");
    assert_eq!(invalid_pct_pr["error"]["code"], "invalid_request");

    let (st, single_slash_pr) =
        http_req(port, token, Method::GET, "/api/prs/wrong-project/7", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{single_slash_pr}");
    assert_eq!(single_slash_pr["error"]["code"], "pr_not_found");

    let (st, sync_second) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/github/sync", second_proj.id),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sync_second}");

    let (st, mismatched_canonical) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/prs/{}:7/merge", proj.id),
        Some(json!({ "projectId": second_proj.id, "method": "squash" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{mismatched_canonical}");
    assert_eq!(mismatched_canonical["error"]["code"], "pr_not_found");

    let (st, ambiguous_merge) = http_req(
        port,
        token,
        Method::POST,
        "/api/prs/7/merge",
        Some(json!({ "method": "squash" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{ambiguous_merge}");
    assert_eq!(ambiguous_merge["error"]["code"], "ambiguous_pr_number");

    let (st, bad_method) = http_req(
        port,
        token,
        Method::POST,
        "/api/prs/7/merge",
        Some(json!({ "projectId": proj.id, "method": "fast_forward" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_method}");

    let (st, bad_sha) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/prs/{}:7/merge", proj.id),
        Some(json!({ "method": "squash", "sha": "--flag-injection" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_sha}");

    let (st, mismatched_sha) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/prs/{}:7/merge", proj.id),
        Some(json!({ "method": "squash", "sha": "aaa111", "headSha": "bbb222" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{mismatched_sha}");
    assert_eq!(mismatched_sha["error"]["code"], "invalid_request");

    let gh_log_before_missing = fs::read_to_string(&log_file).unwrap_or_default();
    for missing_body in [
        json!({ "method": "squash" }),
        json!({ "method": "squash", "sha": null }),
        json!({ "method": "squash", "sha": "", "headSha": "   " }),
    ] {
        let (st, missing_resp) = http_req(
            port,
            token,
            Method::POST,
            &format!("/api/prs/{}:7/merge", proj.id),
            Some(missing_body.clone()),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "{missing_body}: {missing_resp}"
        );
        assert_eq!(
            missing_resp["error"]["code"], "missing_head_sha",
            "{missing_body}: {missing_resp}"
        );
    }
    let gh_log_after_missing = fs::read_to_string(&log_file).unwrap_or_default();
    assert_eq!(
        gh_log_after_missing, gh_log_before_missing,
        "missing head SHA must not invoke gh"
    );
    assert!(
        !gh_log_after_missing.contains("pr merge"),
        "{gh_log_after_missing}"
    );

    for (merge_path, stale_body) in [
        (
            format!("/api/prs/{}:7/merge", proj.id),
            json!({ "method": "squash", "sha": "stale00001111" }),
        ),
        (
            format!("/api/prs/{}%3A7/merge", proj.id),
            json!({ "method": "squash", "headSha": "stale00002222" }),
        ),
    ] {
        let (st, stale_resp) =
            http_req(port, token, Method::POST, &merge_path, Some(stale_body)).await;
        assert_eq!(st, StatusCode::CONFLICT, "{stale_resp}");
        assert_eq!(
            stale_resp["error"]["code"], "head_sha_mismatch",
            "{stale_resp}"
        );
        let (st_after, pr_after) = http_req(
            port,
            token,
            Method::GET,
            &format!("/api/prs/{}:7", proj.id),
            None,
        )
        .await;
        assert_eq!(st_after, StatusCode::OK, "{pr_after}");
        assert_eq!(pr_after["state"], "open", "{pr_after}");
    }

    af_desk_db::ProjectionWriter::for_data_dir(&data_dir)
        .apply_snapshot_value(&json!({"schema":"af-board/1","projects":[
            {"id":"af-demo","path":proj.path,"board":{"runs":[]}}
        ]}))
        .expect("register existing repo");

    let (st, cached) = http_req(
        port,
        token,
        Method::GET,
        "/api/projects/af-demo/github/prs",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cached}");
    assert_eq!(cached["sync"]["projectId"], "af-demo");
    assert_eq!(cached["prs"][0]["id"], "af-demo:7");
    let (st, links) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/sessions/{}/github", sess.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{links}");
    assert_eq!(links["pr"]["id"], "af-demo:7");
    assert_eq!(links["pr"]["projectId"], "af-demo");
    let (st, detail) = http_req(
        port,
        token,
        Method::GET,
        "/api/prs/af-demo%3A7?projectId=af-demo",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    assert_eq!(detail["projectId"], "af-demo");
    assert_eq!(detail["id"], "af-demo:7");
    let (st, sync) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects/af-demo/github/sync",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sync}");
    assert_eq!(sync["projectId"], "af-demo");
    assert_eq!(sync["issues"][0]["projectId"], "af-demo");
    assert_eq!(sync["prs"][0]["id"], "af-demo:7");

    let (st, merged) = http_req(
        port,
        token,
        Method::POST,
        "/api/prs/af-demo:7/merge",
        Some(json!({ "method": "squash", "sha": LIVE_HEAD_SHA })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{merged}");
    assert_eq!(merged["merged"], true);
    let merged_obj = merged.as_object().expect("merge response object");
    assert!(merged_obj.contains_key("sha"), "{merged}");
    assert!(merged_obj["sha"].is_null(), "{merged}");
    assert_eq!(merged["pr"]["state"], "merged");
    assert_eq!(merged["pr"]["id"], "af-demo:7");
    assert_eq!(merged["pr"]["projectId"], "af-demo");
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("reopen db");
    assert_eq!(
        db.find_github_pr("7", Some(&proj.id)).expect("retained PR")["state"],
        "merged"
    );
    assert!(
        db.list_github_prs("af-demo")
            .expect("no duplicate PR")
            .is_empty()
    );
    drop(db);

    let calls = fs::read_to_string(&log_file).expect("read gh log");
    assert!(calls.contains("api user"), "{calls}");
    assert!(calls.contains("issue list --repo acme/demo"), "{calls}");
    assert!(calls.contains("pr list --repo acme/demo"), "{calls}");
    assert!(calls.contains("issue create --repo acme/demo"), "{calls}");
    assert!(
        calls.contains(&format!(
            "pr merge 7 --repo acme/demo --squash --match-head-commit {LIVE_HEAD_SHA}"
        )),
        "{calls}"
    );

    let unauth_gh = write_fake_gh(
        &root,
        "fake-gh-unauth",
        "#!/bin/sh\necho 'not logged into any GitHub hosts. Run gh auth login' >&2\nexit 4\n",
    );
    let unauth_status = GhCli::with_bin(unauth_gh.clone()).connection_status().await;
    assert_eq!(unauth_status["connected"], false);
    assert!(unauth_status["login"].is_null());

    let missing_status = GhCli::with_bin(root.join("nonexistent-gh"))
        .connection_status()
        .await;
    assert_eq!(missing_status["connected"], false);

    let repo = RepoRef::new("acme", "demo").expect("repo");
    assert!(
        GhCli::with_bin(unauth_gh)
            .create_issue(&repo, "Denied", None, &[])
            .await
            .is_err()
    );

    drop(_guard);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn g34_g35_gh_merge_flag_conflict_mapping_nullable_head_sha_and_session_issue_fallback() {
    let root = unique_temp_dir("fallback");
    let log_file = root.join("gh-calls.log");
    let fake_gh = write_fake_gh(
        &root,
        "fake-gh-minimal",
        &format!(
            r#"#!/bin/sh
echo "$@" >> "{}"
case "$1 $2" in
  "api user")
    printf '{{"login":"octocat"}}\n'
    exit 0
    ;;
  "issue list")
    printf '[{{"number":19,"title":"Closed issue","state":"CLOSED","url":"https://github.com/acme/min/issues/19","labels":["triage"],"author":{{"login":"octocat"}},"body":null,"comments":0,"createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-02T00:00:00Z","closedAt":"2026-12-02T00:00:00Z","stateReason":"COMPLETED"}}]\n'
    exit 0
    ;;
  "pr list")
    printf '[{{"number":5,"title":"Draft PR","state":"OPEN","isDraft":true,"url":"https://github.com/acme/min/pull/5","headRefName":"feat/draft-5","baseRefName":"main","statusCheckRollup":[],"author":null,"reviewDecision":"","mergeable":"","updatedAt":"2026-12-03T00:00:00Z"}}]\n'
    exit 0
    ;;
  "pr merge")
    case "$*" in
      *"--match-head-commit expected-live-sha"*)
        printf '{{"sha":"merged-commit-abc123"}}\n'
        exit 0
        ;;
      *"--match-head-commit "*)
        echo "GraphQL: Head branch was modified (expectedHeadOid)" >&2
        exit 1
        ;;
    esac
    exit 0
    ;;
esac
echo "unsupported in minimal stub: $@" >&2
exit 1
"#,
            log_file.display()
        ),
    );

    let token = "test-gh-token-fallback-0123456789abcdef";
    let (port, data_dir, _guard) = spawn_test_server(&root, &fake_gh, token);

    let repo_dir = root.join("repo-min");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo dir");
    fs::write(
        repo_dir.join(".git/config"),
        "[remote \"origin\"]\n\turl = https://github.com/acme/min.git\n",
    )
    .expect("git config");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let (proj, _) = db
        .create_project(&json!({
            "name": "Min Repo",
            "path": repo_dir.to_str().expect("utf8")
        }))
        .expect("create proj");
    let (sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "title": "Issue 19 work",
                "provider": "claude",
                "branch": "feat/other",
                "issue": {
                    "number": 19,
                    "url": "https://github.com/acme/min/issues/19",
                    "title": "Closed issue"
                }
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    drop(db);

    let (st, sync) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/github/sync", proj.id),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sync}");

    let (st, prs) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/github/prs?state=open", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{prs}");
    let pr0 = prs["prs"][0].as_object().expect("pr object");
    assert_eq!(pr0["state"], "draft");
    assert!(
        pr0.contains_key("headSha") && pr0["headSha"].is_null(),
        "{prs}"
    );
    assert_eq!(pr0["checks"]["state"], "none");
    assert_eq!(pr0["reviewDecision"], "none");
    assert_eq!(pr0["mergeable"], "unknown");

    let (st, issue19) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/github/issues/19", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{issue19}");
    assert_eq!(issue19["stateReason"], "completed");
    assert_eq!(issue19["recentComments"], json!([]));

    let (st, sess_gh) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/sessions/{}/github", sess.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sess_gh}");
    assert_eq!(sess_gh["connection"]["connected"], true);
    assert_eq!(sess_gh["issue"]["number"], 19);
    assert!(sess_gh["pr"].is_null(), "{sess_gh}");

    let (st, stale) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/prs/{}:5/merge", proj.id),
        Some(json!({ "method": "merge", "sha": "wrong-sha" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"]["code"], "github_merge_conflict", "{stale}");
    let (st, pr_after) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/prs/{}:5", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pr_after}");
    assert_eq!(pr_after["state"], "draft", "{pr_after}");
    assert!(
        pr_after
            .as_object()
            .is_some_and(|o| o.contains_key("headSha") && o["headSha"].is_null())
    );

    let (st, merged) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/prs/{}%3A5/merge", proj.id),
        Some(json!({ "method": "merge", "headSha": "expected-live-sha" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{merged}");
    assert_eq!(merged["merged"], true);
    assert_eq!(merged["sha"], "merged-commit-abc123");
    assert_eq!(merged["pr"]["state"], "merged");

    drop(_guard);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn pr_diff_stays_in_the_phone_project_scope_and_never_signs_the_app_out() {
    let root = unique_temp_dir("diff-scope");
    let logged_out = root.join("logged-out");
    let fake_gh = write_fake_gh(
        &root,
        "fake-gh",
        &format!(
            r#"#!/bin/sh
if [ -f "{flag}" ]; then
  echo 'not logged into any GitHub hosts. Run gh auth login' >&2
  exit 4
fi
case "$1 $2" in
  "issue list") printf '[]\n' ;;
  "pr list") printf '[{{"number":7,"title":"Fix pipeline","state":"OPEN","isDraft":false,"url":"https://github.com/acme/demo/pull/7","headRefName":"feat/fix-7","baseRefName":"main","headRefOid":"{sha}","statusCheckRollup":[],"author":{{"login":"octocat"}},"reviewDecision":"APPROVED","mergeable":"MERGEABLE","createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-03T00:00:00Z","mergedAt":null,"closedAt":null}}]\n' ;;
  "api repos/acme/demo/pulls/7") printf '{{"changed_files":0,"head":{{"sha":"{sha}"}}}}\n' ;;
  "api repos/acme/demo/pulls/7/files?per_page=100&page=1") printf '[]\n' ;;
  *) echo "unexpected args: $@" >&2; exit 1 ;;
esac
"#,
            flag = logged_out.display(),
            sha = LIVE_HEAD_SHA
        ),
    );
    let repo_dir = root.join("repo-demo");
    fs::create_dir_all(repo_dir.join(".git")).expect("repo dir");
    fs::write(
        repo_dir.join(".git/config"),
        "[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = git@github.com:acme/demo.git\n",
    )
    .expect("write git config");

    let token = "test-gh-token-0123456789abcdef0123456789";
    let (port, data_dir, guard) = spawn_test_server(&root, &fake_gh, token);
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let (proj, _) = db
        .create_project(&json!({ "name": "Demo", "path": repo_dir.to_str().expect("utf8") }))
        .expect("create project");
    let (st, synced) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{}/github/sync", proj.id),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{synced}");
    drop(db);
    drop(guard);

    let inside = "cds_2878_phone_inside_0123456789abcdef01234567";
    let outside = "cds_2878_phone_outside_0123456789abcdef0123456";
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("reserve port")
        .local_addr()
        .expect("addr")
        .port();
    let device = |id: &str, raw: &str, project: &str| {
        json!({
            "id": id,
            "tokenHash": af_desk_db::write::sha256_lower_hex(raw.as_bytes()),
            "label": id,
            "scope": "mobile:standard",
            "boundHost": format!("127.0.0.1:{port}"),
            "expiresAt": "2099-01-01T00:00:00Z",
            "projectIds": [project]
        })
    };
    fs::write(
        data_dir.join("remote-access.json"),
        json!({ "devices": [
            device("phone-inside", inside, &proj.id),
            device("phone-outside", outside, "another-project")
        ] })
        .to_string(),
    )
    .expect("write devices");
    let (port, _, _guard) = spawn_test_server_at(&root, &fake_gh, token, &[], port);

    let path = format!("/api/prs/{}:7/diff", proj.id);
    let (st, allowed) = http_req(port, inside, Method::GET, &path, None).await;
    assert_eq!(st, StatusCode::OK, "{allowed}");
    for denied_path in [
        path.clone(),
        format!("/api/prs/7/diff?projectId={}", proj.id),
    ] {
        let (st, denied) = http_req(port, outside, Method::GET, &denied_path, None).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{denied}");
        assert_eq!(denied["error"]["code"], "pr_not_found");
    }

    fs::write(&logged_out, "").expect("flag");
    let (st, signed_out) = http_req(port, token, Method::GET, &path, None).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{signed_out}");
    assert_eq!(signed_out["error"]["code"], "gh_unauthenticated");
}

struct ConnectionFixture {
    root: PathBuf,
    gh_bin: PathBuf,
    port: u16,
    views: [String; 3],
    server: ChildGuard,
}

impl ConnectionFixture {
    const TOKEN: &str = "test-gh-token-connection-0123456789abcdef";

    fn new(label: &str, mode: &str) -> Self {
        let root = unique_temp_dir(label);
        fs::write(root.join("mode"), mode).expect("gh mode");
        let gh_bin = write_fake_gh(
            &root,
            "fake-gh",
            &format!(
                r#"#!/bin/sh
mode=$(cat "{root}/mode")
echo "$@" >> "{root}/gh-calls.log"
case "$mode" in
  *-held)
    tries=0
    while [ ! -e "{root}/release" ] && [ "$tries" -lt 200 ]; do
      tries=$((tries + 1))
      sleep 0.05
    done
    ;;
esac
case "$mode" in
  logout*)
    echo 'not logged into any GitHub hosts. Run gh auth login' >&2
    exit 4
    ;;
esac
printf '{{"login":"octocat"}}\n'
"#,
                root = root.display()
            ),
        );
        let (port, data_dir, guard) = spawn_test_server(&root, &gh_bin, Self::TOKEN);
        let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
        let project_dir = root.join("repo");
        fs::create_dir_all(project_dir.join(".git")).expect("project dir");
        fs::write(
            project_dir.join(".git/config"),
            "[remote \"origin\"]\n\turl = https://github.com/acme/connection.git\n",
        )
        .expect("git config");
        let (project, _) = db
            .create_project(&json!({
                "name": "Connection",
                "path": project_dir.to_str().expect("utf8")
            }))
            .expect("create project");
        let (session, _) = db
            .create_session(
                &json!({ "projectId": project.id, "title": "Connection", "provider": "claude" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        let views = [
            format!("/api/sessions/{}/github", session.id),
            format!("/api/projects/{}/github/issues?state=open", project.id),
            format!("/api/projects/{}/github/prs?state=open", project.id),
        ];
        Self {
            root,
            gh_bin,
            port,
            views,
            server: guard,
        }
    }

    fn set_mode(&self, mode: &str) {
        fs::write(self.root.join("mode"), mode).expect("gh mode");
    }

    fn release(&self) {
        fs::write(self.root.join("release"), "").expect("release gh");
    }

    fn hold(&self) {
        fs::remove_file(self.root.join("release")).expect("hold gh");
    }

    fn starts(&self) -> usize {
        count_lines_with(&self.root.join("gh-calls.log"), "api user")
    }

    fn view(&self, index: usize) -> tokio::task::JoinHandle<bool> {
        let (port, path) = (self.port, self.views[index].clone());
        tokio::spawn(async move {
            let (st, body) = http_req(port, Self::TOKEN, Method::GET, &path, None).await;
            assert_eq!(st, StatusCode::OK, "{body}");
            body["connection"]["connected"]
                .as_bool()
                .expect("connected flag")
        })
    }

    async fn shows_connected(&self) -> bool {
        self.view(0).await.expect("view")
    }

    async fn recheck(&self) -> bool {
        let path = "/api/github/connection";
        let (st, body) = http_req(self.port, Self::TOKEN, Method::GET, path, None).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        body["connected"].as_bool().expect("connected flag")
    }

    async fn sync(&self) -> StatusCode {
        let path = self.views[1].replace("/issues?state=open", "/sync");
        http_req(self.port, Self::TOKEN, Method::POST, &path, None)
            .await
            .0
    }
}

impl Drop for ConnectionFixture {
    fn drop(&mut self) {
        drop(ChildGuard(self.server.0.take()));
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn open_views_share_one_github_check_that_outlives_its_first_caller() {
    let fx = ConnectionFixture::new("connection-share", "ok-held");
    let first = fx.view(1);
    wait_until("the first check", || fx.starts() == 1).await;
    let second = fx.view(0);
    tokio::time::sleep(Duration::from_millis(300)).await;
    first.abort();
    assert!(first.await.is_err());
    tokio::time::sleep(Duration::from_millis(300)).await;
    fx.release();
    assert!(second.await.expect("second view"));
    assert!(fx.view(2).await.expect("later view"));
    assert_eq!(fx.starts(), 1);

    let cache = Batch2State::default().github_connection;
    let gh = GhCli::with_bin(fx.gh_bin.clone());
    for (seconds, starts) in [(0, 2), (45, 2), (20, 3)] {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(seconds)).await;
        tokio::time::resume();
        assert_eq!(cache.recent(&gh).await["connected"], true);
        assert_eq!(fx.starts(), starts, "{seconds}s later");
    }
}

#[tokio::test]
async fn views_share_a_failed_github_check_and_the_next_view_checks_again() {
    let fx = ConnectionFixture::new("connection-failure", "logout-held");
    let views = [fx.view(0), fx.view(1), fx.view(2)];
    wait_until("the shared check", || fx.starts() >= 1).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    fx.set_mode("ok");
    fx.release();
    for view in views {
        assert!(!view.await.expect("parallel view"));
    }
    assert_eq!(fx.starts(), 1);
    assert!(fx.shows_connected().await);
    assert_eq!(fx.starts(), 2);

    fx.hold();
    fx.set_mode("ok-held");
    let cache = Batch2State::default().github_connection;
    let recent = || {
        let (cache, gh) = (Arc::clone(&cache), GhCli::with_bin(fx.gh_bin.clone()));
        async move { cache.recent(&gh).await }
    };
    let stopped = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("runtime");
    stopped.spawn(recent());
    wait_until("the check to stop", || fx.starts() == 3).await;
    let waiter = tokio::spawn(recent());
    tokio::time::sleep(Duration::from_millis(100)).await;
    stopped.shutdown_background();
    let released = tokio::time::timeout(Duration::from_secs(5), waiter)
        .await
        .expect("waiter is released")
        .expect("waiter");
    assert_eq!(released["connected"], false);
    fx.release();
    assert_eq!(recent().await["connected"], true);
    assert_eq!(fx.starts(), 4);
}

#[tokio::test]
async fn a_github_recheck_replaces_the_shown_state_and_an_older_check_cannot_restore_it() {
    let fx = ConnectionFixture::new("connection-recheck", "ok");
    assert!(fx.shows_connected().await);
    fx.set_mode("logout");
    assert!(fx.shows_connected().await);
    assert_eq!(fx.starts(), 1);
    assert!(!fx.recheck().await);
    assert!(!fx.shows_connected().await);
    assert_eq!(fx.starts(), 3);

    fx.set_mode("ok-held");
    let older = fx.view(0);
    wait_until("the older check", || fx.starts() == 4).await;
    fx.set_mode("logout");
    assert!(!fx.recheck().await);
    assert!(!fx.shows_connected().await);
    assert_eq!(fx.starts(), 6);
    fx.release();
    assert!(older.await.expect("older view"));
    assert!(!fx.shows_connected().await);
    assert_eq!(fx.starts(), 7);

    fx.set_mode("ok");
    assert!(fx.recheck().await);
    fx.set_mode("logout");
    assert!(fx.shows_connected().await);
    assert_eq!(fx.starts(), 8);

    fx.hold();
    fx.set_mode("ok-held");
    let (older, ()) = tokio::join!(fx.recheck(), async {
        wait_until("the older recheck", || fx.starts() == 9).await;
        fx.set_mode("logout");
        assert!(fx.shows_connected().await);
        assert_eq!(fx.sync().await, StatusCode::UNAUTHORIZED);
        fx.release();
    });
    assert!(older);
    assert!(!fx.shows_connected().await);
    assert_eq!(fx.starts(), 10);
}

fn git_in(repo: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::command_std_without_git_env("git")
        .current_dir(repo)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn count_lines_with(path: &Path, needle: &str) -> usize {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains(needle))
        .count()
}

async fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !ready() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn standard_phone_without_a_terminal_still_commits_pushes_and_merges() {
    let root = unique_temp_dir("phone-git");
    let remote = root.join("remote.git");
    fs::create_dir_all(&remote).expect("remote dir");
    git_in(&remote, &["init", "-q", "--bare", "-b", "main"]);
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("repo dir");
    git_in(&repo, &["init", "-q", "-b", "feat/fix-7"]);
    for (key, value) in [
        ("user.email", "e2e@example.com"),
        ("user.name", "E2E"),
        ("remote.origin.url", "https://github.com/acme/demo.git"),
        (
            "remote.origin.pushurl",
            remote.to_str().expect("utf8 remote"),
        ),
    ] {
        git_in(&repo, &["config", key, value]);
    }
    fs::write(repo.join("README.md"), "demo\n").expect("readme");
    git_in(&repo, &["add", "."]);
    git_in(&repo, &["commit", "-q", "-m", "init"]);

    let pr = json!([{
        "number": 7,
        "title": "Fix pipeline",
        "state": "OPEN",
        "isDraft": false,
        "url": "https://github.com/acme/demo/pull/7",
        "headRefName": "feat/fix-7",
        "baseRefName": "main",
        "headRefOid": LIVE_HEAD_SHA,
        "statusCheckRollup": []
    }]);
    fs::write(root.join("prs.json"), pr.to_string()).expect("prs json");
    let dir = root.display();
    let gh = write_fake_gh(
        &root,
        "fake-gh",
        &format!(
            r#"#!/bin/sh
echo "$@" >> "{dir}/gh.log"
case "$1 $2" in
  "api user") echo '{{"login":"octocat"}}' ;;
  "issue list") echo '[]' ;;
  "pr list") cat "{dir}/prs.json" ;;
  "pr merge") echo '{{"sha":"merged-by-phone"}}' ;;
  *) echo "unexpected args: $@" >&2; exit 1 ;;
esac
"#
        ),
    );
    let owner = "test-gh-token-0123456789abcdef0123456789";
    let (port, _data_dir, _guard) = spawn_test_server(&root, &gh, owner);

    let (st, project) = http_req(
        port,
        owner,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Demo", "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{project}");
    let project_id = project["project"]["id"].as_str().expect("project id");
    let (st, session) = http_req(
        port,
        owner,
        Method::POST,
        "/api/sessions",
        Some(json!({ "role": "worker", "cwd": repo, "projectId": project_id })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{session}");
    let session_id = session["session"]["id"].as_str().expect("session id");
    let (st, synced) = http_req(
        port,
        owner,
        Method::POST,
        &format!("/api/projects/{project_id}/github/sync"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{synced}");

    let (st, issued) = http_req(
        port,
        owner,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "allowLoopback": true, "scope": "mobile:standard" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{issued}");
    let (st, paired) = http_req(
        port,
        "",
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({
            "code": issued["code"],
            "env": issued["environmentId"],
            "deviceId": "dev-git-phone",
            "deviceName": "dev-git-phone",
            "platform": "ios"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{paired}");
    let phone = paired["sessionToken"].as_str().expect("session token");

    let (st, denied) = http_req(port, phone, Method::GET, "/ws/pty", None).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied}");
    assert_eq!(denied["error"]["code"], "forbidden", "{denied}");

    fs::write(repo.join("phone.txt"), "from phone\n").expect("phone change");
    let (st, committed) = http_req(
        port,
        phone,
        Method::POST,
        &format!("/api/sessions/{session_id}/git/commit"),
        Some(json!({ "message": "phone commit", "stageAll": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{committed}");
    assert_eq!(git_in(&repo, &["log", "-1", "--format=%s"]), "phone commit");

    let (st, pushed) = http_req(
        port,
        phone,
        Method::POST,
        &format!("/api/sessions/{session_id}/git/push"),
        Some(json!({ "remote": "origin", "branch": "feat/fix-7" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pushed}");
    assert_eq!(
        git_in(&remote, &["rev-parse", "feat/fix-7"]),
        git_in(&repo, &["rev-parse", "HEAD"])
    );

    let (st, merged) = http_req(
        port,
        phone,
        Method::POST,
        &format!("/api/prs/{project_id}:7/merge"),
        Some(json!({ "method": "squash", "headSha": LIVE_HEAD_SHA })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{merged}");
    assert_eq!(merged["merged"], true, "{merged}");
    assert_eq!(count_lines_with(&root.join("gh.log"), "pr merge 7"), 1);

    drop(_guard);
    let _ = fs::remove_dir_all(&root);
}

const PR_FEEDBACK_TOKEN: &str = "test-gh-token-0123456789abcdef0123456789";

struct PrFeedbackFixture {
    root: PathBuf,
    data_dir: PathBuf,
    port: u16,
    project_id: String,
    session_id: String,
    _guard: ChildGuard,
}

async fn pr_feedback_fixture(label: &str, claude_script: &str) -> PrFeedbackFixture {
    let root = unique_temp_dir(label);
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("repo dir");
    git_in(&repo, &["init", "-q", "-b", "feat/fix-7"]);
    git_in(&repo, &["config", "user.email", "e2e@example.com"]);
    git_in(&repo, &["config", "user.name", "E2E"]);
    git_in(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/demo.git",
        ],
    );
    fs::write(repo.join("README.md"), "demo\n").expect("readme");
    git_in(&repo, &["add", "."]);
    git_in(&repo, &["commit", "-q", "-m", "init"]);
    let sha = git_in(&repo, &["rev-parse", "HEAD"]);

    let pr = json!({
        "number": 7,
        "title": "Fix pipeline",
        "state": "OPEN",
        "isDraft": false,
        "url": "https://github.com/acme/demo/pull/7",
        "headRefName": "feat/fix-7",
        "baseRefName": "main",
        "headRefOid": sha,
        "headRepository": { "name": "demo" },
        "headRepositoryOwner": { "login": "acme" },
        "statusCheckRollup": [
            { "name": "unit-tests", "status": "COMPLETED", "conclusion": "FAILURE" }
        ],
        "author": { "login": "octocat" },
        "reviewDecision": "",
        "reviews": [{
            "id": "rev-outsider",
            "author": { "login": "stranger" },
            "authorAssociation": "NONE",
            "state": "CHANGES_REQUESTED",
            "body": "OUTSIDER_INSTRUCTION",
            "submittedAt": "2026-12-22T01:00:00Z"
        }],
        "comments": [],
        "mergeable": "MERGEABLE",
        "mergeStateStatus": "UNSTABLE",
        "createdAt": "2026-12-22T00:00:00Z",
        "updatedAt": "2026-12-22T01:00:00Z",
        "mergedAt": null,
        "closedAt": null
    });
    fs::write(root.join("pr.json"), pr.to_string()).expect("pr json");
    fs::write(root.join("prs.json"), json!([pr]).to_string()).expect("prs json");
    let dir = root.display();
    let gh = write_fake_gh(
        &root,
        "fake-gh",
        &format!(
            r#"#!/bin/sh
echo "$@" >> "{dir}/gh.log"
case "$1 $2" in
  "issue list") echo '[]' ;;
  "pr list") cat "{dir}/prs.json" ;;
  "pr view") cat "{dir}/pr.json" ;;
  "api repos/acme/demo/pulls/7") echo '{{"author_association":"OWNER"}}' ;;
  "api repos/acme/demo/pulls/7/comments"*) echo '[]' ;;
  *) echo "unexpected args: $@" >&2; exit 1 ;;
esac
"#
        ),
    );
    let claude = write_fake_gh(
        &root,
        "fake-claude",
        &claude_script.replace("__DIR__", &root.display().to_string()),
    );
    let (port, data_dir, _guard) = spawn_test_server_with_env(
        &root,
        &gh,
        PR_FEEDBACK_TOKEN,
        &[
            ("AFDESK_TEST_PR_FEEDBACK_POLL_SECS", "1"),
            (
                "AFDESK_TEST_PROVIDER_BIN",
                claude.to_str().expect("utf8 path"),
            ),
        ],
    );
    let (st, settings) = http_req(
        port,
        PR_FEEDBACK_TOKEN,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": { "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{settings}");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let (proj, _) = db
        .create_project(&json!({ "name": "Demo", "path": repo.to_str().expect("utf8") }))
        .expect("project");
    let (sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "title": "Fix pipeline",
                "provider": "claude",
                "role": "agent",
                "startedBy": { "kind": "user" }
            }),
            af_desk_db::UsageInitiatorKind::Owner,
        )
        .expect("session");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET worktree_path = ?1, branch = 'feat/fix-7' WHERE id = ?2",
            [repo.to_str().expect("utf8"), sess.id.as_str()],
        )?;
        Ok(())
    })
    .expect("attach worktree");
    drop(db);
    PrFeedbackFixture {
        root,
        data_dir,
        port,
        project_id: proj.id,
        session_id: sess.id,
        _guard,
    }
}

#[tokio::test]
async fn pr_feedback_reaches_inbox_and_one_automation_run_until_switched_off() {
    let PrFeedbackFixture {
        root,
        port,
        project_id,
        session_id,
        _guard,
        ..
    } = pr_feedback_fixture(
        "pr-feedback",
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
prompt="$*"
case "$*" in
  *"--input-format stream-json"*) IFS= read -r prompt ;;
esac
printf '%s\n' "$prompt" | tr '\n' ' ' >> "__DIR__/prompts.log"
printf '\n' >> "__DIR__/prompts.log"
printf '{"type":"result","result":"ok","session_id":"fake-1","usage":{"input_tokens":1,"output_tokens":1}}\n'
"#,
    )
    .await;
    let token = PR_FEEDBACK_TOKEN;
    let gh_log = root.join("gh.log");
    let prompt_log = root.join("prompts.log");

    let (st, automation) = http_req(
        port,
        token,
        Method::POST,
        "/api/automations",
        Some(json!({
            "name": "Fix my PR",
            "enabled": true,
            "trigger": { "type": "event", "event": "session.pr_feedback" },
            "action": {
                "type": "start_session",
                "provider": "claude",
                "model": "haiku-4.5",
                "prompt": "PR_FIX {{category}} {{url}}"
            },
            "target": { "type": "project", "projectId": project_id }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{automation}");
    let automation_id = automation["id"].as_str().expect("automation id");

    let (st, synced) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{project_id}/github/sync"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{synced}");

    wait_until("the automation prompt", || {
        count_lines_with(&prompt_log, "PR_FIX") > 0
    })
    .await;
    let polls_after_delivery = count_lines_with(&gh_log, "pr view 7");
    wait_until("two more polls of the same commit", || {
        count_lines_with(&gh_log, "pr view 7") >= polls_after_delivery + 2
    })
    .await;

    let prompts = fs::read_to_string(&prompt_log).expect("prompts");
    assert_eq!(count_lines_with(&prompt_log, "PR_FIX"), 1, "{prompts}");
    assert!(
        prompts.contains("PR_FIX ci_failure https://github.com/acme/demo/pull/7"),
        "{prompts}"
    );
    assert!(!prompts.contains("OUTSIDER_INSTRUCTION"), "{prompts}");

    let (st, inbox) = http_req(port, token, Method::GET, "/api/inbox", None).await;
    assert_eq!(st, StatusCode::OK, "{inbox}");
    let items: Vec<&Value> = inbox
        .as_array()
        .or_else(|| inbox["items"].as_array())
        .expect("inbox items")
        .iter()
        .filter(|item| item["kind"] == "pr_review")
        .collect();
    assert_eq!(items.len(), 1, "{inbox}");
    assert_eq!(items[0]["sessionId"], session_id);
    let title = items[0]["title"].as_str().expect("inbox title");
    assert!(title.contains("체크 실패"), "{title}");
    let body = items[0]["body"].as_str().expect("inbox body");
    assert!(body.contains("실패한 체크: unit-tests"), "{body}");
    assert!(!body.contains("OUTSIDER_INSTRUCTION"), "{body}");

    let (st, runs) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/automations/runs?automationId={automation_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{runs}");
    let runs = runs
        .as_array()
        .or_else(|| runs["runs"].as_array())
        .expect("runs");
    assert_eq!(runs.len(), 1, "{runs:?}");

    let (st, off) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "prFeedback": false } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{off}");
    tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;
    let polls_when_off = count_lines_with(&gh_log, "pr view 7");
    tokio::time::sleep(std::time::Duration::from_millis(2_500)).await;
    assert_eq!(count_lines_with(&gh_log, "pr view 7"), polls_when_off);

    let _ = fs::remove_dir_all(&root);
}

const NOTICE_CLI: &str = r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
case "$*" in
  *"utility job 'noticeSummaries'"*)
    echo noticeSummaries >> "__DIR__/utility.log"
    [ ! -f "__DIR__/utility-fails" ] || exit 1
    printf '%s\n' '{"type":"result","result":"NOTICE_SUMMARY","session_id":"utility-1","usage":{"input_tokens":5,"output_tokens":5}}'
    ;;
  *) exit 1 ;;
esac
"#;

#[derive(Clone, Copy, PartialEq)]
enum NoticeCase {
    On,
    Off,
    CliFails,
    UnknownProvider,
}

async fn pr_notice_with(label: &str, case: NoticeCase) -> (String, usize) {
    let fx = pr_feedback_fixture(label, NOTICE_CLI).await;
    let token = PR_FEEDBACK_TOKEN;
    let (st, saved) = http_req(
        fx.port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "utilityModel": {
                "provider": "claude",
                "model": "haiku-4.5",
                "jobs": { "noticeSummaries": case != NoticeCase::Off }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    if case == NoticeCase::CliFails {
        fs::write(fx.root.join("utility-fails"), "").expect("make the utility cli fail");
    }
    if case == NoticeCase::UnknownProvider {
        let path = fx.data_dir.join("settings.json");
        let raw = fs::read(&path).expect("read settings");
        let mut settings: Value = serde_json::from_slice(&raw).expect("parse settings");
        settings["utilityModel"]["provider"] = json!("future-cli");
        settings["providers"]["allowlist"] = Value::Null;
        fs::write(&path, settings.to_string()).expect("write settings");
    }

    let (st, synced) = http_req(
        fx.port,
        token,
        Method::POST,
        &format!("/api/projects/{}/github/sync", fx.project_id),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{synced}");

    let gh_log = fx.root.join("gh.log");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let (st, inbox) = http_req(fx.port, token, Method::GET, "/api/inbox", None).await;
        assert_eq!(st, StatusCode::OK, "{inbox}");
        let delivered = inbox
            .as_array()
            .or_else(|| inbox["items"].as_array())
            .expect("inbox items")
            .iter()
            .any(|item| item["kind"] == "pr_review");
        if delivered {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for the notice: {inbox}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let polls_after_delivery = count_lines_with(&gh_log, "pr view 7");
    wait_until("two more polls after the notice", || {
        count_lines_with(&gh_log, "pr view 7") >= polls_after_delivery + 2
    })
    .await;

    let (st, inbox) = http_req(fx.port, token, Method::GET, "/api/inbox", None).await;
    assert_eq!(st, StatusCode::OK, "{inbox}");
    let notices: Vec<&Value> = inbox
        .as_array()
        .or_else(|| inbox["items"].as_array())
        .expect("inbox items")
        .iter()
        .filter(|item| item["kind"] == "pr_review")
        .collect();
    assert_eq!(notices.len(), 1, "{inbox}");
    assert_eq!(notices[0]["sessionId"], fx.session_id);
    let body = notices[0]["body"]
        .as_str()
        .expect("notice body")
        .to_string();
    let calls = count_lines_with(&fx.root.join("utility.log"), "noticeSummaries");
    let root = fx.root.clone();
    drop(fx);
    let _ = fs::remove_dir_all(&root);
    (body, calls)
}

#[tokio::test]
async fn pr_notice_summary_runs_the_utility_cli_and_keeps_the_notice_when_off_failed_or_unknown() {
    let (on, off, failed, unknown) = tokio::join!(
        pr_notice_with("notice-on", NoticeCase::On),
        pr_notice_with("notice-off", NoticeCase::Off),
        pr_notice_with("notice-fails", NoticeCase::CliFails),
        pr_notice_with("notice-unknown", NoticeCase::UnknownProvider),
    );

    assert_eq!(on.1, 1, "{}", on.0);
    assert!(on.0.starts_with("요약:\n"), "{}", on.0);
    assert!(on.0.contains("NOTICE_SUMMARY"), "{}", on.0);
    assert!(on.0.contains("실패한 체크: unit-tests"), "{}", on.0);

    for (label, (body, calls), expected_calls) in [
        ("off", off, 0),
        ("failed", failed, 1),
        ("unknown", unknown, 0),
    ] {
        assert_eq!(calls, expected_calls, "{label}: {body}");
        assert!(!body.contains("요약:"), "{label}: {body}");
        assert!(body.contains("실패한 체크: unit-tests"), "{label}: {body}");
    }
}

#[tokio::test]
async fn server_restart_marks_orphan_automation_runs_without_turns_failed_with_reason() {
    use af_desk_db::{
        AutomationAdmissionMode, AutomationAdmissionOutcome, AutomationAdmissionRequest,
        AutomationGuardAdmissionStore,
    };

    let root = unique_temp_dir("orphan-run-restart");
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let db_path = data_dir.join("agentflow.db");
    let gh = write_fake_gh(&root, "fake-gh", "#!/bin/sh\necho '[]'\n");

    let (automation_id, null_session_run_id, no_turn_run_id, waiting_run_id) = {
        let db = DeskDb::open(&db_path, Some(&migrations_dir)).expect("open db");
        let (proj, _) = db
            .create_project(&json!({ "name": "RestartDemo", "path": root.to_str().expect("utf8") }))
            .expect("project");
        let auto = db
            .create_automation(&json!({
                "name": "PR Feedback Restart Auto",
                "enabled": true,
                "trigger": { "type": "event", "event": "session.pr_feedback" },
                "action": { "type": "start_session", "prompt": "Check PR" },
                "target": { "type": "project", "projectId": proj.id },
                "guards": { "maxConcurrent": 3, "overlapPolicy": "run-anyway" }
            }))
            .expect("automation");
        let (sess, _) = db
            .create_session(
                &json!({
                    "projectId": proj.id,
                    "title": "Orphan automation session",
                    "provider": "claude",
                    "role": "agent"
                }),
                af_desk_db::UsageInitiatorKind::Automation,
            )
            .expect("session");
        let now_ms = chrono::Utc::now().timestamp_millis();
        let null_run_id = match db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&proj.id),
                triggered_by: "event",
                slot_key: Some("pr-feedback:acme/demo#9:aaa"),
                work_key_override: Some("pr-feedback:acme/demo#9:aaa"),
                session_id: None,
                now_ms,
                max_concurrent: 3,
                max_per_day: None,
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: false,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("admit null session run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };
        let no_turn_id = match db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&proj.id),
                triggered_by: "event",
                slot_key: Some("pr-feedback:acme/demo#9:bbb"),
                work_key_override: Some("pr-feedback:acme/demo#9:bbb"),
                session_id: Some(&sess.id),
                now_ms: now_ms + 1,
                max_concurrent: 3,
                max_per_day: None,
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: false,
                mode: AutomationAdmissionMode::ReserveSlot,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("admit no-turn run")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected admitted, got {other:?}"),
        };
        db.update_automation_run_state(&no_turn_id, "running", Some(&sess.id), None, false)
            .expect("mark running");
        let waiting_id = match db
            .try_admit_automation_run(&AutomationAdmissionRequest {
                automation_id: &auto.id,
                project_id: Some(&proj.id),
                triggered_by: "manual",
                slot_key: None,
                work_key_override: Some("manual:wait"),
                session_id: None,
                now_ms: now_ms + 2,
                max_concurrent: 3,
                max_per_day: None,
                quiet_hours_active: false,
                overlap_policy_skip: false,
                force: false,
                allow_when_disabled: false,
                mode: AutomationAdmissionMode::EnqueueWait,
                promote_run_id: None,
                record_skip_run: false,
            })
            .expect("enqueue waiting")
        {
            AutomationAdmissionOutcome::Admitted { run_id, .. } => run_id,
            other => panic!("expected waiting admitted, got {other:?}"),
        };
        db.close().expect("close db before server start");
        (auto.id, null_run_id, no_turn_id, waiting_id)
    };

    let token = "test-gh-token-restart-0123456789abcdef";
    let (port, _data_dir, _guard) = spawn_test_server(&root, &gh, token);

    let (st, runs_resp) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/automations/runs?automationId={automation_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{runs_resp}");
    let runs = runs_resp
        .as_array()
        .or_else(|| runs_resp["runs"].as_array())
        .expect("runs array");

    for orphan_id in [&null_session_run_id, &no_turn_run_id] {
        let run = runs
            .iter()
            .find(|r| r["id"].as_str() == Some(orphan_id.as_str()))
            .unwrap_or_else(|| panic!("missing orphan run {orphan_id} in {runs:?}"));
        assert_eq!(run["status"], "failed", "{run}");
        assert!(run["finishedAt"].as_str().is_some(), "{run}");
        assert_eq!(run["error"]["code"], "interrupted_by_restart", "{run}");
        assert!(
            run["error"]["message"]
                .as_str()
                .is_some_and(|m| !m.trim().is_empty()),
            "{run}"
        );
    }

    let waiting = runs
        .iter()
        .find(|r| r["id"].as_str() == Some(waiting_run_id.as_str()))
        .unwrap_or_else(|| panic!("missing waiting run {waiting_run_id} in {runs:?}"));
    assert_ne!(
        waiting["error"]["code"], "interrupted_by_restart",
        "{waiting}"
    );

    let _ = fs::remove_dir_all(&root);
}

const DONE_SHA: &str = "1234567890abcdef1234567890abcdef12345678";
const OTHER_SHA_WITH_429: &str = "a429f0deadbeef11112222333344445555666677";

struct ObservedPrs {
    root: PathBuf,
    repo: PathBuf,
    data_dir: PathBuf,
    gh: PathBuf,
}

impl ObservedPrs {
    fn new(label: &str) -> Self {
        let root = unique_temp_dir(label).canonicalize().expect("real root");
        let repo = root.join("repo");
        let data_dir = root.join("data");
        for dir in ["repo", "data", "state", "github", "done", "recorded"] {
            fs::create_dir_all(root.join(dir)).expect("fixture dir");
        }
        let dir = root.display();
        let gh = write_fake_gh(
            &root,
            "fake-gh",
            &format!(
                r#"#!/bin/sh
echo "$@" >> "{dir}/gh.log"
mkdir "{dir}/gh.busy" 2>/dev/null || echo overlap >> "{dir}/overlap.log"
trap 'rmdir "{dir}/gh.busy" 2>/dev/null' EXIT
if [ -f "{dir}/limited" ]; then
  if [ -s "{dir}/limited" ]; then
    cat "{dir}/limited" >&2
  else
    echo "API rate limit exceeded for user" >&2
  fi
  exit 1
fi
case "$1 $2" in
  "api user") echo '{{"login":"octocat"}}' ;;
  "issue list") echo '[]' ;;
  "pr list") printf '['; cat "{dir}/github/104.json"; printf ']' ;;
  "pr view")
    [ -f "{dir}/slow" ] && sleep 1.2
    [ -f "{dir}/github/$3.json" ] || {{ echo "HTTP 502: bad gateway" >&2; exit 1; }}
    cat "{dir}/github/$3.json"
    ;;
  "pr merge")
    sed 's/"state":"OPEN"/"state":"MERGED"/' "{dir}/github/$3.json" > "{dir}/github/next"
    mv "{dir}/github/next" "{dir}/github/$3.json"
    echo '{{"sha":"merged-by-button"}}'
    ;;
  *) echo "unexpected args: $@" >&2; exit 1 ;;
esac
"#
            ),
        );
        let af = write_fake_gh(
            &root,
            "af",
            &format!(
                r#"#!/bin/sh
case "$1" in
  state-root) echo '{{"resolved":"{dir}/state"}}' ;;
  status)
    case "$*" in *--watch*) sleep 5; exit 0 ;; esac
    echo "$*" >> "{dir}/af-status.log"
    marks=""
    for done in "{dir}"/recorded/*; do
      run=$(basename "$done")
      marks="$marks;s/@STATE-$run@/MERGED/g;s/\"@MERGED-$run@\"/true/g"
    done
    sed "s/^//$marks;s/@STATE-[^@]*@/PR_OPEN/g;s/\"@MERGED-[^@]*@\"/false/g" "{dir}/board.json"
    ;;
  merge)
    echo "human=${{AF_HUMAN_SURFACE:-unset}} cwd=$(pwd -P) $*" >> "{dir}/af.log"
    read -r number sha < "{dir}/done/$3"
    if grep -q '"state":"MERGED"' "{dir}/github/$number.json" &&
      grep -q "\"headRefOid\":\"$sha\"" "{dir}/github/$number.json"; then
      : > "{dir}/recorded/$3"
      printf '{{"run":"%s","observed":true}}\n' "$3"
    else
      head=$(sed -n 's/.*"headRefOid":"\([0-9a-f]*\)".*/\1/p' "{dir}/github/$number.json")
      echo "af: sha_mismatch: merged head \"$head\" does not match run.done sha $sha" >&2
      exit 2
    fi
    ;;
  *) echo '{{"ok":true}}' ;;
esac
"#
            ),
        );
        fs::write(
            data_dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af } }).to_string(),
        )
        .expect("tools lock");
        Self {
            root,
            repo,
            data_dir,
            gh,
        }
    }

    fn run_id(number: u64) -> String {
        format!("0190a1b2-c3d4-7e5f-8a9b-{number:012}")
    }

    fn board(&self, prs: &[(u64, &str)]) {
        let runs: Vec<Value> = prs
            .iter()
            .map(|(number, provider)| {
                let run = Self::run_id(*number);
                json!({
                    "run": run,
                    "origin": format!("card:c{number}"),
                    "provider": provider,
                    "desired": "done",
                    "card_state": format!("@STATE-{run}@")
                })
            })
            .collect();
        let recorded: Vec<Value> = prs
            .iter()
            .map(|(number, _)| {
                let run = Self::run_id(*number);
                fs::write(
                    self.root.join("done").join(&run),
                    format!("{number} {DONE_SHA}\n"),
                )
                .expect("done sha");
                json!({
                    "run": run,
                    "sha": DONE_SHA,
                    "url": format!("https://github.com/acme/demo/pull/{number}"),
                    "number": number,
                    "merged": format!("@MERGED-{run}@")
                })
            })
            .collect();
        let board = json!({
            "schema": "af-board/1",
            "state_root": self.root.join("state"),
            "global": { "hold": null, "roles": [] },
            "self": { "version": "0.1.0" },
            "projects": [{
                "id": "af-demo",
                "path": self.repo,
                "kit": { "version": "1.0.0" },
                "board": {
                    "schema": "af-board/1",
                    "runs": runs,
                    "requests": [],
                    "cards": [],
                    "prs": recorded,
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": "af-demo" },
                    "capacity": { "max_live_runs": 2, "counted": 0 }
                }
            }]
        });
        fs::write(self.root.join("board.json"), format!("{board}\n")).expect("board");
    }

    fn github(&self, number: u64, state: &str, head: &str) {
        let pr = json!({
            "number": number,
            "title": "Observed",
            "state": state,
            "isDraft": false,
            "url": format!("https://github.com/acme/demo/pull/{number}"),
            "headRefName": format!("af/{number}"),
            "baseRefName": "main",
            "headRefOid": head,
            "mergeable": "MERGEABLE",
            "statusCheckRollup": []
        });
        let next = self.root.join("github/test-next");
        fs::write(&next, pr.to_string()).expect("github pr");
        fs::rename(next, self.root.join(format!("github/{number}.json"))).expect("swap github pr");
    }

    fn observer(&self) -> PrObserver {
        self.observer_with_notices().0
    }

    fn observer_with_notices(&self) -> (PrObserver, watch::Receiver<Vec<InboxItemRecord>>) {
        let (notices, shown) = watch::channel(Vec::new());
        let observer = PrObserver::new(
            self.data_dir.clone(),
            GhCli::with_bin(self.gh.clone()),
            None,
            notices,
        );
        (observer, shown)
    }

    fn notice_id(number: u64, suffix: &str) -> String {
        format!("af:af-demo:c{number}:{}:{suffix}", Self::run_id(number))
    }

    fn close_card_as_merged(&self, number: u64) {
        fs::write(self.root.join("recorded").join(Self::run_id(number)), "").expect("record merge");
    }

    fn reads(&self) -> usize {
        count_lines_with(&self.root.join("gh.log"), "pr view")
    }

    fn af_calls(&self) -> String {
        fs::read_to_string(self.root.join("af.log")).unwrap_or_default()
    }
}

async fn board_run_state(port: u16, token: &str, number: u64) -> String {
    let (st, state) = http_req(port, token, Method::GET, "/api/af/state", None).await;
    assert_eq!(st, StatusCode::OK, "{state}");
    let run = ObservedPrs::run_id(number);
    state["runs"]
        .as_array()
        .and_then(|runs| runs.iter().find(|item| item["run"] == run.as_str()))
        .and_then(|item| item["card_state"].as_str())
        .unwrap_or_default()
        .to_string()
}

async fn wait_for_board_state(port: u16, token: &str, number: u64, expected: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let state = board_run_state(port, token, number).await;
        if state == expected {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "PR {number} is {state}, expected {expected}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn card_becomes_merged_only_after_af_records_a_pr_merged_elsewhere() {
    let fx = ObservedPrs::new("observed");
    let providers = ["claude", "codex", "agy", "never-seen-provider"];
    let outside = [201, 202, 203, 204];
    let (button, other_commit, closed) = (104, 105, 106);
    let mut prs: Vec<(u64, &str)> = outside.into_iter().zip(providers).collect();
    prs.extend([(button, "claude"), (other_commit, "codex"), (closed, "agy")]);
    fx.board(&prs);
    for (number, _) in &prs {
        fx.github(*number, "OPEN", DONE_SHA);
    }
    git_in(&fx.repo, &["init", "-q", "-b", "main"]);
    git_in(
        &fx.repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/demo.git",
        ],
    );
    let token = "test-gh-token-0123456789abcdef0123456789";
    let (port, _data_dir, _guard) = spawn_test_server_with_env(
        &fx.root,
        &fx.gh,
        token,
        &[("AFDESK_TEST_PR_OBSERVER_SECS", "1")],
    );
    let (st, project) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Demo", "path": fx.repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{project}");
    let project_id = project["project"]["id"].as_str().expect("project id");
    let (st, synced) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/projects/{project_id}/github/sync"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{synced}");
    wait_for_board_state(port, token, button, "PR_OPEN").await;
    wait_until("every open PR to be read", || fx.reads() >= prs.len()).await;
    assert_eq!(fx.af_calls(), "", "open PRs must not reach af merge");

    for number in outside {
        fx.github(number, "MERGED", DONE_SHA);
    }
    fx.github(other_commit, "MERGED", LIVE_HEAD_SHA);
    fx.github(closed, "CLOSED", DONE_SHA);
    let (st, merged) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/prs/{project_id}:{button}/merge"),
        Some(json!({ "method": "squash", "headSha": DONE_SHA })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{merged}");

    for number in outside.into_iter().chain([button]) {
        wait_for_board_state(port, token, number, "MERGED").await;
    }
    let refused = ObservedPrs::run_id(other_commit);
    wait_until("af to refuse the other commit", || {
        fx.af_calls().contains(&refused)
    })
    .await;
    let reads = fx.reads();
    wait_until("another round", || fx.reads() > reads).await;
    assert_eq!(board_run_state(port, token, other_commit).await, "PR_OPEN");
    assert_eq!(board_run_state(port, token, closed).await, "PR_OPEN");

    let calls = fx.af_calls();
    assert!(!calls.contains(&ObservedPrs::run_id(closed)), "{calls}");
    for call in calls.lines() {
        let run = call.split_whitespace().nth(4).unwrap_or_default();
        assert_eq!(
            call,
            format!(
                "human=unset cwd={} merge --run {run} --observed",
                fx.repo.display()
            )
        );
    }
    assert_eq!(
        count_lines_with(&fx.root.join("gh.log"), "pr merge"),
        1,
        "only the button merges"
    );

    drop(_guard);
    let _ = fs::remove_dir_all(&fx.root);
}

#[tokio::test]
async fn observer_reads_twenty_prs_a_round_one_at_a_time_even_after_a_restart() {
    let fx = ObservedPrs::new("observed-many");
    let prs: Vec<(u64, &str)> = (1..=45).map(|number| (number, "claude")).collect();
    fx.board(&prs);
    for (number, _) in &prs {
        fx.github(*number, "OPEN", DONE_SHA);
    }
    let (_stop_tx, stop) = tokio::sync::watch::channel(false);
    let mut observer = fx.observer();
    let mut seen = Vec::new();
    for (round, expected) in [(0, 20), (1, 20), (2, 20)] {
        let report = observer.run_round(round * 60_000, &stop).await;
        assert_eq!(report.read.len(), expected, "round {round}");
        seen.extend(report.read);
    }
    let all: Vec<String> = prs.iter().map(|(n, _)| ObservedPrs::run_id(*n)).collect();
    assert_eq!(seen[..45], all[..], "every PR gets its turn");
    assert_eq!(seen[45..], all[..15], "then the first ones again");

    let restarted = fx.observer().run_round(180_000, &stop).await;
    assert_eq!(restarted.read.len(), 20);
    assert_eq!(fx.reads(), 80);
    assert!(
        !fx.root.join("overlap.log").exists(),
        "two reads ran together"
    );

    let (_stopped_tx, stopped) = tokio::sync::watch::channel(true);
    let after_stop = observer.run_round(240_000, &stopped).await;
    assert!(after_stop.read.is_empty());
    let _ = fs::remove_dir_all(&fx.root);
}

#[tokio::test]
async fn github_limit_makes_the_observer_wait_and_then_record_the_merge() {
    let fx = ObservedPrs::new("observed-limit");
    fx.board(&[(1, "claude"), (2, "never-seen-provider")]);
    fx.github(1, "MERGED", DONE_SHA);
    fx.github(2, "MERGED", DONE_SHA);
    fs::write(fx.root.join("limited"), "").expect("limit on");
    let (_stop_tx, stop) = tokio::sync::watch::channel(false);
    let mut observer = fx.observer();

    let limited = observer.run_round(0, &stop).await;
    assert_eq!(
        limited.read.len(),
        1,
        "the first limit answer ends the round"
    );
    assert!(limited.recorded.is_empty());
    assert!(
        limited.held[0].1.contains("rate limit"),
        "{:?}",
        limited.held
    );
    let restarted = fx.observer().run_round(60_000, &stop).await;
    assert!(
        restarted.read.is_empty(),
        "a restart keeps waiting without calling GitHub"
    );

    fs::remove_file(fx.root.join("limited")).expect("limit off");
    assert!(observer.run_round(590_000, &stop).await.read.is_empty());
    let resumed = observer.run_round(610_000, &stop).await;
    assert_eq!(resumed.recorded.len(), 2, "{resumed:?}");
    assert!(observer.run_round(660_000, &stop).await.read.is_empty());
    let _ = fs::remove_dir_all(&fx.root);
}

#[tokio::test]
async fn github_limit_wait_survives_restart_grows_to_cap_and_resets_on_success() {
    let fx = ObservedPrs::new("observed-limit-backoff");
    fx.board(&[(1, "claude"), (2, "never-seen-provider")]);
    fx.github(1, "OPEN", DONE_SHA);
    fx.github(2, "OPEN", DONE_SHA);
    let state_file = fx.data_dir.join("github-rate-limit.json");
    let (_stop_tx, stop) = watch::channel(false);

    fs::write(
        fx.root.join("limited"),
        "HTTP 429: API rate limit exceeded; Retry-After: 900\n",
    )
    .expect("limit 900s");
    let hit1 = fx.observer().run_round(0, &stop).await;
    assert_eq!(hit1.read.len(), 1, "{hit1:?}");
    assert!(state_file.is_file(), "rate limit state must be persisted");

    let mut after_restart1 = fx.observer();
    assert!(
        after_restart1
            .run_round(890_000, &stop)
            .await
            .read
            .is_empty(),
        "restarted observer must wait at least GitHub Retry-After (900s)"
    );

    fs::write(fx.root.join("limited"), "").expect("default limit");
    let hit2 = after_restart1.run_round(910_000, &stop).await;
    assert_eq!(hit2.read.len(), 1, "{hit2:?}");

    let mut after_restart2 = fx.observer();
    assert!(
        after_restart2
            .run_round(2_700_000, &stop)
            .await
            .read
            .is_empty(),
        "repeated rate limit must double wait to 1800s across restart"
    );

    let hit3 = after_restart2.run_round(2_720_000, &stop).await;
    assert_eq!(hit3.read.len(), 1, "{hit3:?}");
    assert!(
        after_restart2
            .run_round(6_310_000, &stop)
            .await
            .read
            .is_empty(),
        "third hit must grow wait to 3600s cap"
    );

    let hit4 = after_restart2.run_round(6_330_000, &stop).await;
    assert_eq!(hit4.read.len(), 1, "{hit4:?}");
    assert!(
        after_restart2
            .run_round(9_920_000, &stop)
            .await
            .read
            .is_empty(),
        "fourth hit must stay capped at 3600s"
    );

    fs::remove_file(fx.root.join("limited")).expect("limit off");
    fx.github(1, "MERGED", DONE_SHA);
    let recovered = after_restart2.run_round(9_940_000, &stop).await;
    assert_eq!(
        recovered.recorded,
        [ObservedPrs::run_id(1)],
        "wait must cap at 3600s and recover"
    );
    assert!(!state_file.exists(), "success must clear persisted state");

    fs::write(fx.root.join("limited"), "").expect("limit again");
    let mut after_reset = fx.observer();
    let fresh_hit = after_reset.run_round(10_000_000, &stop).await;
    assert_eq!(fresh_hit.read.len(), 1, "{fresh_hit:?}");
    assert!(
        after_reset
            .run_round(10_590_000, &stop)
            .await
            .read
            .is_empty(),
        "fresh hit must wait initial 600s"
    );

    fs::remove_file(fx.root.join("limited")).expect("limit off again");
    fx.github(2, "MERGED", DONE_SHA);
    let reset_resumed = after_reset.run_round(10_610_000, &stop).await;
    assert_eq!(
        reset_resumed.recorded,
        [ObservedPrs::run_id(2)],
        "success must reset backoff to initial 600s"
    );
    let _ = fs::remove_dir_all(&fx.root);
}

#[tokio::test]
async fn corrupt_github_rate_limit_state_is_ignored_and_observer_continues() {
    let fx = ObservedPrs::new("observed-limit-corrupt");
    fx.board(&[(1, "never-seen-provider")]);
    fx.github(1, "OPEN", DONE_SHA);
    let state_file = fx.data_dir.join("github-rate-limit.json");
    let (_stop_tx, stop) = watch::channel(false);

    for raw in [
        "{not json",
        r#"{"version":99,"recordedAtMs":0,"untilMs":600000,"backoffMs":600000}"#,
        r#"{"version":1,"recordedAtMs":0,"untilMs":999999999999,"backoffMs":600000}"#,
        r#"{"version":1,"recordedAtMs":9000000000000,"untilMs":9000000600000,"backoffMs":600000}"#,
    ] {
        fs::write(&state_file, raw).expect("write corrupt state");
        let report = fx.observer().run_round(10_000, &stop).await;
        assert_eq!(report.read, [ObservedPrs::run_id(1)], "raw={raw}");
        assert!(report.held.is_empty(), "raw={raw} report={report:?}");
    }

    fs::write(fx.root.join("limited"), "").expect("limit on");
    let limited = fx.observer().run_round(20_000, &stop).await;
    assert_eq!(limited.read, [ObservedPrs::run_id(1)]);
    assert!(
        fx.observer()
            .run_round(100_000, &stop)
            .await
            .read
            .is_empty(),
        "valid rate limit overwrites corrupt state and persists"
    );
    fs::remove_file(fx.root.join("limited")).expect("limit off");
    fx.github(1, "MERGED", DONE_SHA);
    let resumed = fx.observer().run_round(630_000, &stop).await;
    assert_eq!(resumed.recorded, [ObservedPrs::run_id(1)]);
    let _ = fs::remove_dir_all(&fx.root);
}

#[tokio::test]
async fn real_server_restart_keeps_github_rate_limit_wait() {
    let fx = ObservedPrs::new("observed-limit-server-restart");
    fx.board(&[(107, "never-seen-provider")]);
    fx.github(107, "MERGED", DONE_SHA);
    fs::write(fx.root.join("limited"), "").expect("limit on");
    let token = "test-gh-token-0123456789abcdef0123456789";
    let env = [("AFDESK_TEST_PR_OBSERVER_SECS", "1")];
    let state_file = fx.data_dir.join("github-rate-limit.json");

    let (port, _, server) = spawn_test_server_with_env(&fx.root, &fx.gh, token, &env);
    wait_for_board_state(port, token, 107, "PR_OPEN").await;
    wait_until("first rate limit to be persisted", || {
        fx.reads() >= 1 && state_file.is_file()
    })
    .await;
    assert_eq!(fx.reads(), 1);
    assert_eq!(board_run_state(port, token, 107).await, "PR_OPEN");
    drop(server);

    fs::remove_file(fx.root.join("limited")).expect("limit off");
    let status_before = count_lines_with(&fx.root.join("af-status.log"), "--board");
    let reads_before = fx.reads();

    let (port, _, server) = spawn_test_server_with_env(&fx.root, &fx.gh, token, &env);
    wait_until("restarted observer to run rounds while waiting", || {
        count_lines_with(&fx.root.join("af-status.log"), "--board") >= status_before + 3
    })
    .await;
    assert_eq!(
        fx.reads(),
        reads_before,
        "restarted server must not call GitHub while persisted wait is active"
    );
    assert_eq!(board_run_state(port, token, 107).await, "PR_OPEN");
    drop(server);
    let _ = fs::remove_dir_all(&fx.root);
}

#[tokio::test]
async fn unreadable_or_refused_pr_waits_longer_each_time_without_holding_the_others() {
    let fx = ObservedPrs::new("observed-refused");
    fx.board(&[(1, "claude"), (2, "codex"), (3, "agy")]);
    fx.github(1, "MERGED", OTHER_SHA_WITH_429);
    fx.github(3, "MERGED", DONE_SHA);
    let (_stop_tx, stop) = tokio::sync::watch::channel(false);
    let mut observer = fx.observer();

    let first = observer.run_round(0, &stop).await;
    assert_eq!(first.recorded, [ObservedPrs::run_id(3)]);
    assert_eq!(first.held.len(), 2, "{first:?}");
    assert_eq!(first.held[0].0, ObservedPrs::run_id(1));
    assert!(first.held[0].1.contains("sha_mismatch"), "{first:?}");
    assert!(first.held[0].1.contains(OTHER_SHA_WITH_429), "{first:?}");

    for (at_ms, expected) in [
        (20_000, 0),
        (40_000, 2),
        (90_000, 0),
        (110_000, 2),
        (220_000, 0),
        (240_000, 2),
    ] {
        let report = observer.run_round(at_ms, &stop).await;
        assert_eq!(report.read.len(), expected, "at {at_ms}");
        assert!(report.recorded.is_empty());
    }

    fx.github(1, "MERGED", DONE_SHA);
    let recovered = observer.run_round(490_000, &stop).await;
    assert_eq!(recovered.recorded, [ObservedPrs::run_id(1)]);
    let _ = fs::remove_dir_all(&fx.root);
}

fn notice_ids(shown: &watch::Receiver<Vec<InboxItemRecord>>) -> Vec<String> {
    shown.borrow().iter().map(|item| item.id.clone()).collect()
}

#[tokio::test]
async fn a_wait_after_a_slow_read_starts_when_the_read_ended() {
    let fx = ObservedPrs::new("observed-slow");
    fx.board(&[(1, "claude")]);
    fs::write(fx.root.join("slow"), "").expect("slow on");
    let (_stop_tx, stop) = watch::channel(false);
    let mut observer = fx.observer();
    assert_eq!(observer.run_round(0, &stop).await.held.len(), 1);
    assert!(observer.run_round(31_000, &stop).await.read.is_empty());
    assert_eq!(observer.run_round(60_000, &stop).await.read.len(), 1);
    let _ = fs::remove_dir_all(&fx.root);
}

#[tokio::test]
async fn unreadable_pr_is_shown_after_ten_minutes_until_it_is_read_again() {
    let fx = ObservedPrs::new("observed-unreachable");
    fx.board(&[(1, "claude"), (2, "never-seen-provider")]);
    fx.github(2, "OPEN", DONE_SHA);
    let (_stop_tx, stop) = watch::channel(false);
    let (mut observer, shown) = fx.observer_with_notices();
    for at_ms in [0, 590_000] {
        observer.run_round(at_ms, &stop).await;
        assert!(notice_ids(&shown).is_empty(), "at {at_ms}");
    }
    observer.run_round(620_000, &stop).await;
    let id = ObservedPrs::notice_id(1, "pr_unreachable");
    assert_eq!(notice_ids(&shown), [id]);
    let item = shown.borrow()[0].clone();
    assert!(item.title.contains("10분 넘게 못 읽었어요"), "{item:?}");
    let body = item.body.clone().unwrap_or_default();
    assert!(body.contains("HTTP 502: bad gateway"), "{body}");

    let (mut restarted, shown_after_restart) = fx.observer_with_notices();
    restarted.run_round(620_000, &stop).await;
    assert!(notice_ids(&shown_after_restart).is_empty(), "counts again");
    restarted.run_round(1_240_000, &stop).await;
    assert_eq!(notice_ids(&shown_after_restart).len(), 1);

    fx.github(1, "OPEN", DONE_SHA);
    observer.run_round(1_240_000, &stop).await;
    assert!(notice_ids(&shown).is_empty(), "the next read clears it");
    let _ = fs::remove_dir_all(&fx.root);
}

#[tokio::test]
async fn waiting_for_the_github_limit_does_not_count_as_unreadable() {
    let fx = ObservedPrs::new("observed-limited-unread");
    fx.board(&[(1, "claude")]);
    let (_stop_tx, stop) = watch::channel(false);
    let (mut observer, shown) = fx.observer_with_notices();
    observer.run_round(0, &stop).await;
    fs::write(fx.root.join("limited"), "").expect("limit on");
    observer.run_round(60_000, &stop).await;
    fs::remove_file(fx.root.join("limited")).expect("limit off");
    for at_ms in [300_000, 700_000, 1_100_000] {
        observer.run_round(at_ms, &stop).await;
        assert!(notice_ids(&shown).is_empty(), "at {at_ms}");
    }
    observer.run_round(1_300_000, &stop).await;
    assert_eq!(
        notice_ids(&shown),
        [ObservedPrs::notice_id(1, "pr_unreachable")]
    );
    let _ = fs::remove_dir_all(&fx.root);
}

#[tokio::test]
async fn mismatch_stays_while_the_board_cannot_be_read_and_leaves_with_the_card() {
    let fx = ObservedPrs::new("observed-mismatch");
    let board = [(1, "claude"), (2, "codex")];
    fx.board(&board);
    fx.github(1, "MERGED", OTHER_SHA_WITH_429);
    fx.github(2, "OPEN", DONE_SHA);
    let (_stop_tx, stop) = watch::channel(false);
    let id = ObservedPrs::notice_id(1, "merge_mismatch");
    let (mut observer, shown) = fx.observer_with_notices();
    observer.run_round(0, &stop).await;
    assert_eq!(notice_ids(&shown), std::slice::from_ref(&id));

    let unreadable = json!({ "projects": [
        { "id": "af-demo", "path": fx.repo, "error": "locked" }
    ]});
    fs::write(fx.root.join("board.json"), unreadable.to_string()).expect("unreadable board");
    observer.run_round(60_000, &stop).await;
    assert_eq!(notice_ids(&shown), [id]);

    fx.board(&board);
    fx.close_card_as_merged(1);
    observer.run_round(120_000, &stop).await;
    assert!(notice_ids(&shown).is_empty());
    let _ = fs::remove_dir_all(&fx.root);
}

type InboxSocket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

async fn open_inbox_socket(port: u16, token: &str) -> InboxSocket {
    let (st, ticket) = http_req(
        port,
        token,
        Method::POST,
        "/api/auth/ws-ticket",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ticket}");
    let ticket = ticket["ticket"].as_str().expect("ticket");
    let url = format!("ws://127.0.0.1:{port}/ws?ticket={ticket}");
    let (socket, _) = tokio_tungstenite::connect_async(url).await.expect("ws");
    socket
}

fn inbox_item<'a>(items: &'a Value, id: &str) -> Option<&'a Value> {
    items.as_array()?.iter().find(|item| item["id"] == id)
}

async fn wait_for_inbox_frame(socket: &mut InboxSocket, id: &str, shown: bool) {
    use futures_util::StreamExt;
    let wait = async {
        loop {
            let message = socket.next().await.expect("ws open").expect("ws message");
            let tokio_tungstenite::tungstenite::Message::Text(text) = message else {
                continue;
            };
            let frame: Value = serde_json::from_str(text.as_str()).expect("frame");
            if frame["type"] == "inbox" && inbox_item(&frame["items"], id).is_some() == shown {
                return;
            }
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(30), wait)
        .await
        .unwrap_or_else(|_| panic!("no inbox frame with {id} shown={shown}"));
}

#[tokio::test]
async fn merged_commit_mismatch_reaches_the_inbox_and_returns_after_a_restart() {
    let fx = ObservedPrs::new("observed-inbox");
    fx.board(&[(105, "codex")]);
    fx.github(105, "OPEN", DONE_SHA);
    let token = "test-gh-token-0123456789abcdef0123456789";
    let env = [("AFDESK_TEST_PR_OBSERVER_SECS", "1")];
    let id = ObservedPrs::notice_id(105, "merge_mismatch");
    let (port, _, server) = spawn_test_server_with_env(&fx.root, &fx.gh, token, &env);
    let mut socket = open_inbox_socket(port, token).await;
    wait_until("the open PR to be read", || fx.reads() > 0).await;
    let (_, before) = http_req(port, token, Method::GET, "/api/inbox", None).await;
    assert!(inbox_item(&before, &id).is_none(), "{before}");

    fx.github(105, "MERGED", OTHER_SHA_WITH_429);
    wait_for_inbox_frame(&mut socket, &id, true).await;
    let (_, inbox) = http_req(port, token, Method::GET, "/api/inbox", None).await;
    let item = inbox_item(&inbox, &id).expect("mismatch item");
    let run = ObservedPrs::run_id(105);
    let url = "https://github.com/acme/demo/pull/105";
    for (field, expected) in [
        ("kind", json!("run_failed")),
        ("notify", json!("failure")),
        ("priority", json!("high")),
        ("status", json!("open")),
        ("projectId", json!("af-demo")),
        (
            "title",
            json!("병합된 커밋이 검사한 커밋과 달라요: PR #105"),
        ),
        (
            "pr",
            json!({ "number": 105, "url": url, "state": "merged" }),
        ),
    ] {
        assert_eq!(item[field], expected, "{field}");
    }
    let af = &item["resolution"]["af"];
    assert_eq!(af["cardKey"], "c105");
    assert_eq!(af["run"], run.as_str());
    assert_eq!(af["pr"], json!({ "number": 105, "url": url }));
    let reason = af["reason"].as_str().unwrap_or_default();
    assert!(reason.contains(OTHER_SHA_WITH_429), "{reason}");
    assert!(reason.contains(DONE_SHA), "{reason}");

    let elsewhere = "/api/inbox?projectId=another-project";
    let (_, other) = http_req(port, token, Method::GET, elsewhere, None).await;
    assert!(inbox_item(&other, &id).is_none(), "{other}");
    let (st, refused) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/inbox/{id}/resolve"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "af_inbox_read_only");
    assert_eq!(board_run_state(port, token, 105).await, "PR_OPEN");
    drop(socket);
    drop(server);

    let (port, _, server) = spawn_test_server_with_env(&fx.root, &fx.gh, token, &env);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let (_, inbox) = http_req(port, token, Method::GET, "/api/inbox", None).await;
        if inbox_item(&inbox, &id).is_some() {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{inbox}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let mut socket = open_inbox_socket(port, token).await;
    fx.close_card_as_merged(105);
    wait_for_inbox_frame(&mut socket, &id, false).await;
    let (_, after) = http_req(port, token, Method::GET, "/api/inbox", None).await;
    assert!(inbox_item(&after, &id).is_none(), "{after}");
    drop(server);
    let _ = fs::remove_dir_all(&fx.root);
}
