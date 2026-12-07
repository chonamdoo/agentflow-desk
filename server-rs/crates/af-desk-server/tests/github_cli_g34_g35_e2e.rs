#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::factory::github_gh::GhCli;
use af_desk_server::factory::ports::RepoRef;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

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
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        "0",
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
  "api user")
    printf '{{"login":"octocat","name":"The Octocat","avatar_url":"https://avatars.githubusercontent.com/u/1","html_url":"https://github.com/octocat"}}\n'
    exit 0
    ;;
  "issue list")
    printf '[{{"number":11,"title":"Real synced issue","state":"OPEN","url":"https://github.com/acme/demo/issues/11","labels":[{{"name":"bug"}}],"author":{{"login":"octocat"}},"body":"Details","comments":[{{"id":"c1"}}],"createdAt":"2026-12-01T00:00:00Z","updatedAt":"2026-12-02T00:00:00Z","closedAt":null,"stateReason":null}}]\n'
    exit 0
    ;;
  "pr list")
    printf '[{{"number":7,"title":"Fix pipeline","state":"OPEN","url":"https://github.com/acme/demo/pull/7","headRefName":"feat/fix-7","baseRefName":"main","statusCheckRollup":[{{"name":"ci","conclusion":"SUCCESS"}}],"author":{{"login":"octocat"}},"reviewDecision":"APPROVED","mergeable":"MERGEABLE","updatedAt":"2026-12-03T00:00:00Z"}}]\n'
    exit 0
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
            log_file.display()
        ),
    );

    let token = "test-gh-token-0123456789abcdef0123456789";
    let (port, data_dir, _guard) = spawn_test_server(&root, &fake_gh, token);

    let (st, conn) = http_req(port, token, Method::GET, "/api/github/connection", None).await;
    assert_eq!(st, StatusCode::OK, "{conn}");
    assert_eq!(conn["connected"], true);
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
        .create_session(&json!({
            "projectId": proj.id,
            "title": "Fix pipeline",
            "provider": "claude",
            "branch": "feat/fix-7"
        }))
        .expect("create session");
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
    assert_eq!(st, StatusCode::OK);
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
    assert_eq!(sync_resp["repo"], "acme/demo");
    assert_eq!(sync_resp["syncedIssues"], 1);
    assert_eq!(sync_resp["syncedPrs"], 1);

    let (st, single_issue) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{}/github/issues/11", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{single_issue}");
    assert_eq!(single_issue["issue"]["number"], 11);
    assert_eq!(
        single_issue["issue"]["url"],
        "https://github.com/acme/demo/issues/11"
    );

    let (st, sess_gh) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/sessions/{}/github", sess.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sess_gh}");
    assert_eq!(sess_gh["prs"][0]["number"], 7);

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
    assert_eq!(pr_view["pr"]["number"], 7);
    assert_eq!(pr_view["pr"]["state"], "open");

    let (st, canonical_pr_view) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/prs/{}:7", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{canonical_pr_view}");
    assert_eq!(canonical_pr_view["pr"]["projectId"], proj.id);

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

    let (st, merged) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/prs/{}:7/merge", proj.id),
        Some(json!({ "method": "squash" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{merged}");
    assert_eq!(merged["merged"], true);
    assert_eq!(merged["pr"]["state"], "merged");

    let calls = fs::read_to_string(&log_file).expect("read gh log");
    assert!(calls.contains("api user"), "{calls}");
    assert!(calls.contains("issue list --repo acme/demo"), "{calls}");
    assert!(calls.contains("pr list --repo acme/demo"), "{calls}");
    assert!(calls.contains("issue create --repo acme/demo"), "{calls}");
    assert!(
        calls.contains("pr merge 7 --repo acme/demo --squash"),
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
