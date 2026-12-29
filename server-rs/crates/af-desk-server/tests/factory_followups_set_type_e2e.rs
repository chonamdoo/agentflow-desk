#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "factory-followups-set-type-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

#[path = "support/spot_check_cli.rs"]
mod spot_check_cli;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn unique_temp_dir(label: &str) -> (PathBuf, TempDirGuard) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-factory-fup-{label}-{}-{}-{nanos}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    (dir.clone(), TempDirGuard(dir))
}

fn write_fake_gh(dir: &Path, log_file: &Path) -> PathBuf {
    let path = dir.join("fake-gh");
    let script = format!(
        r#"#!/bin/sh
echo "$@" >> "{}"
case "$1 $2" in
  "api repos/acme/demo/labels/codeden-follow-up")
    echo '{{"name":"codeden-follow-up"}}'
    exit 0
    ;;
  "api repos/"*"/issues?state=all"*)
    echo '[]'
    exit 0
    ;;
  "issue create")
    case "$*" in
      *"FAIL_GH_TRIGGER"*)
        echo "HTTP 429: API rate limit exceeded" >&2
        exit 1
        ;;
      *"PARSE_ERR_TRIGGER"*)
        printf 'created without url\n'
        exit 0
        ;;
      *"Spot-check follow-up"*)
        while [ -f "$0.hold" ]; do sleep 0.02; done
        printf 'https://github.com/acme/demo/issues/402\n'
        exit 0
        ;;
    esac
    printf 'https://github.com/acme/demo/issues/401\n'
    exit 0
    ;;
esac
echo "unexpected args: $@" >&2
exit 1
"#,
        log_file.display()
    );
    fs::write(&path, script).expect("write fake gh");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake gh");
    path
}

fn spawn_test_server(root: &Path, gh_bin: &Path) -> (u16, PathBuf, ChildGuard) {
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    fs::create_dir_all(&home_dir).expect("home dir");
    let tok_file = root.join("install-token");
    fs::write(&tok_file, format!("{TOKEN}\n")).expect("token file");
    fs::set_permissions(&tok_file, fs::Permissions::from_mode(0o600)).expect("chmod token");
    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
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
    .env("AGENT_FLOW_STATE_ROOT", root.join("af-state"))
    .env("AFDESK_FACTORY_PASS_MS", "3600000")
    .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
    .env("AFDESK_TOKEN", TOKEN)
    .env("AFDESK_VAULT_KEY", "test-vault-secret-not-for-gh")
    .env("AFDESK_HOME", root)
    .env("AF_DESK_HOME", root)
    .env("HOME", &home_dir)
    .stdout(Stdio::piped())
    .stderr(Stdio::inherit());
    if root.join("fake-af.sh").is_file() {
        cmd.env("AF_BIN", root.join("fake-af.sh"));
    }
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
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

fn setup_repo_dir(root: &Path, name: &str, remote_slug: Option<&str>) -> PathBuf {
    let dir = root.join(name);
    if let Some(slug) = remote_slug {
        fs::create_dir_all(dir.join(".git")).expect("mkdir .git");
        fs::write(
            dir.join(".git/config"),
            format!("[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = git@github.com:{slug}.git\n"),
        )
        .expect("write git config");
    } else {
        fs::create_dir_all(&dir).expect("mkdir local dir");
    }
    dir
}

#[tokio::test]
async fn set_type_updates_unstarted_items_and_rejects_started_or_invalid() {
    let (root, _dir_guard) = unique_temp_dir("set-type");
    let log_file = root.join("gh.log");
    let fake_gh = write_fake_gh(&root, &log_file);
    let (port, data_dir, _srv) = spawn_test_server(&root, &fake_gh);

    let (st, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["factory.set_type"]["state"],
        "available"
    );
    assert_eq!(
        snap["capabilities"]["items"]["factory.follow_ups"]["state"],
        "available"
    );

    let repo_dir = setup_repo_dir(&root, "repo-demo", Some("acme/demo"));
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let (proj, _) = db
        .create_project(&json!({
            "name": "Demo",
            "path": repo_dir.to_str().expect("utf8")
        }))
        .expect("create project");

    db.upsert_factory_item(
        &proj.id,
        Some("cand-1"),
        "candidate",
        "issue:acme/demo#10",
        &json!({ "id": "cand-1", "title": "Update docs", "type": "bug" }),
    )
    .expect("seed candidate");
    db.upsert_factory_item(
        &proj.id,
        Some("back-1"),
        "backlog",
        "issue:acme/demo#11",
        &json!({ "id": "back-1", "title": "Add button", "type": "bug" }),
    )
    .expect("seed backlog");
    db.upsert_factory_item(
        &proj.id,
        Some("build-1"),
        "building",
        "issue:acme/demo#12",
        &json!({ "id": "build-1", "title": "In flight", "type": "bug" }),
    )
    .expect("seed building");

    let (st, updated) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{}/factory/set-type", proj.id),
        Some(json!({ "itemId": "cand-1", "type": "docs", "reason": "docs-only update" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["stage"], "candidate");
    assert_eq!(updated["item"]["type"], "docs");
    assert_eq!(updated["item"]["work_type"], "docs");
    assert_eq!(updated["item"]["classification"]["type"], "docs");
    assert_eq!(updated["item"]["classification"]["by"], "user");
    assert_eq!(
        updated["item"]["classification"]["rationale"],
        "docs-only update"
    );

    let (st, persisted) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{}/factory/items/cand-1", proj.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{persisted}");
    assert_eq!(persisted["item"]["type"], "docs");

    let (st, back_res) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{}/factory/set-type", proj.id),
        Some(json!({ "itemId": "back-1", "type": "feature" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{back_res}");
    assert_eq!(back_res["item"]["type"], "feature");

    let (st, started_err) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{}/factory/set-type", proj.id),
        Some(json!({ "itemId": "build-1", "type": "docs" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{started_err}");
    assert_eq!(started_err["error"]["code"], "item_already_started");

    let (st, bad_type) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{}/factory/set-type", proj.id),
        Some(json!({ "itemId": "cand-1", "type": "epic" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_type}");
    assert_eq!(bad_type["error"]["code"], "invalid_work_type");

    let (st, missing_item) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{}/factory/set-type", proj.id),
        Some(json!({ "itemId": "does-not-exist", "type": "docs" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_item}");
    assert_eq!(missing_item["error"]["code"], "item_not_found");

    let too_long = "a".repeat(501);
    let (st, long_err) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{}/factory/set-type", proj.id),
        Some(json!({ "itemId": "cand-1", "type": "docs", "reason": too_long })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{long_err}");
    assert_eq!(long_err["error"]["code"], "invalid_request");
}

#[tokio::test]
async fn public_sample_recovers_the_existing_issue_after_server_restart() {
    for file_with_verdict in [true, false] {
        let (root, _guard) = unique_temp_dir("public-reconcile");
        let issue_at = (chrono::Utc::now() + chrono::Duration::seconds(30)).to_rfc3339();
        let (af, pr, _, af_home, gh) =
            spot_check_cli::ready_cli_files(&root, "contributor", &issue_at);
        fs::copy(
            af_home.join("tools.lock.json"),
            root.join("tools.lock.json"),
        )
        .unwrap();
        let (port, _, server) = spawn_test_server(&root, &gh);
        let (code, project) = http_req(port, Method::POST, "/api/projects", Some(json!({"name":"Regression","kind":"github","github":{"owner":"acme","repo":"demo","remoteUrl":"https://github.com/acme/demo.git","defaultBranch":"main"},"path":root.join("repo")}))).await;
        assert_eq!(code, StatusCode::CREATED, "{project}");
        let id = project["project"]["id"].as_str().unwrap();
        let prefix = format!("/api/projects/{id}");
        let factory = format!("{prefix}/factory");
        let tick = format!("{factory}/tick");
        for (method, url, body) in [
            (
                Method::PATCH,
                "/api/settings".to_owned(),
                json!({"factory":{"enabled":true}}),
            ),
            (
                Method::PUT,
                format!("{prefix}/vision"),
                json!({"vision":"# Goals\n- Check public filing"}),
            ),
            (
                Method::PUT,
                format!("{prefix}/autonomy"),
                json!({"mode":"dark_factory","limits":{"dailyBudgetUsd":10}}),
            ),
            (Method::POST, tick.clone(), json!({})),
        ] {
            let (code, ack) = http_req(port, method, &url, Some(body)).await;
            assert_eq!(code, StatusCode::OK, "{url}: {ack}");
        }
        let (_, list) = http_req(port, Method::GET, &factory, None).await;
        assert_eq!(list["items"][0]["stage"], "ignored");
        let iid = list["items"][0]["id"].as_str().unwrap();
        let detail = format!("{factory}/items/{iid}");
        let check = format!("{detail}/spot-check");
        let file = format!("{check}/file-issue");
        for (path, body) in [
            (format!("{factory}/admit"), json!({"itemId":iid})),
            (tick.clone(), json!({})),
        ] {
            assert_eq!(
                http_req(port, Method::POST, &path, Some(body)).await.0,
                StatusCode::OK
            );
        }
        fs::write(af, "done").unwrap();
        assert_eq!(
            http_req(port, Method::POST, &tick, Some(json!({}))).await.0,
            StatusCode::OK
        );
        fs::write(pr, "merged").unwrap();
        assert_eq!(
            http_req(port, Method::POST, &tick, Some(json!({}))).await.0,
            StatusCode::OK
        );
        let (_, merged) = http_req(port, Method::GET, &detail, None).await;
        assert_eq!(merged["item"]["spotCheck"]["state"], "pending");
        fs::write(gh.with_extension("sh.missing-label"), "").unwrap();
        let (status, recorded) = http_req(
            port,
            Method::POST,
            &check,
            Some(json!({"verdict":"problem","note":"inspect merge","fileIssue":file_with_verdict})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{recorded}");
        assert_eq!(recorded["item"]["spotCheck"]["state"], "problem");
        assert_eq!(recorded["issueError"].is_string(), file_with_verdict);
        if !file_with_verdict {
            let (status, ack) = http_req(port, Method::POST, &file, Some(json!({}))).await;
            assert_eq!(status, StatusCode::OK, "{ack}");
            assert!(ack["issueError"].is_string());
        }
        assert!(!gh.with_extension("sh.creates").exists());
        fs::remove_file(gh.with_extension("sh.missing-label")).unwrap();
        fs::write(gh.with_extension("sh.auth-required"), "").unwrap();
        let (status, ack) = http_req(port, Method::POST, &file, Some(json!({}))).await;
        assert_eq!(status, StatusCode::OK, "{ack}");
        assert!(
            ack["issueError"]
                .as_str()
                .unwrap()
                .contains("authentication")
        );
        assert!(ack["item"]["spotCheck"]["issue"].is_null());
        fs::remove_file(gh.with_extension("sh.auth-required")).unwrap();
        let (status, ack) = http_req(port, Method::POST, &file, Some(json!({}))).await;
        assert_eq!(status, StatusCode::OK, "{ack}");
        assert!(
            ack["issueError"]
                .as_str()
                .unwrap()
                .contains("not confirmed")
        );
        let marker = fs::read_to_string(gh.with_extension("sh.marker")).unwrap();
        let marker = marker.trim_end();
        let digest = marker
            .strip_prefix("<!-- afdesk-spot-check:")
            .and_then(|s| s.strip_suffix(" -->"))
            .unwrap();
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|c| c.is_ascii_hexdigit()));
        drop(server);
        let (port, _, _restarted) = spawn_test_server(&root, &gh);
        let candidate = |n, body: &str| json!({"number":n,"html_url":format!("https://github.com/acme/demo/issues/{n}"),"body":body,"created_at":issue_at});
        for (results, expected) in [
            (
                json!([candidate(10, &format!("prefix {marker}"))]),
                "spot_check_publication_missing",
            ),
            (
                json!([candidate(10, marker), candidate(11, marker)]),
                "spot_check_publication_ambiguous",
            ),
        ] {
            fs::write(gh.with_extension("sh.results"), results.to_string()).unwrap();
            let (status, ack) = http_req(port, Method::POST, &file, Some(json!({}))).await;
            assert_eq!(status, StatusCode::CONFLICT, "{ack}");
            assert_eq!(ack["error"]["code"], expected);
        }
        fs::write(
            gh.with_extension("sh.results"),
            json!([candidate(11, &format!("different title\n\n{marker}")), {"created_at":"2000-01-01T00:00:00Z","body":marker}]).to_string(),
        )
        .unwrap();
        let (status, ack) = http_req(port, Method::POST, &file, Some(json!({}))).await;
        assert_eq!(status, StatusCode::OK, "{ack}");
        assert_eq!(ack["item"]["spotCheck"]["issue"]["number"], 11);
        assert_eq!(
            http_req(port, Method::POST, &file, Some(json!({}))).await.0,
            StatusCode::CONFLICT
        );
        let (_, list) = http_req(port, Method::GET, &factory, None).await;
        let (_, persisted) = http_req(port, Method::GET, &detail, None).await;
        assert_eq!(
            persisted["item"]["spotCheck"],
            list["items"][0]["item"]["spotCheck"]
        );
        assert_eq!(persisted["item"]["spotCheck"], ack["item"]["spotCheck"]);
        assert_eq!(
            fs::read_to_string(gh.with_extension("sh.creates"))
                .unwrap()
                .lines()
                .count(),
            1
        );
    }
}

fn pending_sample() -> Value {
    json!({
        "state": "pending",
        "reason": "large_change",
        "sampledAt": "2026-12-08T00:00:00Z"
    })
}

#[tokio::test]
async fn spot_check_bom_only_note_saves_and_publishes_zero_across_save_and_file_paths() {
    let (root, _dir_guard) = unique_temp_dir("spot-bom");
    let log = root.join("gh.log");
    let gh = write_fake_gh(&root, &log);
    let (port, data_dir, _server) = spawn_test_server(&root, &gh);
    let repo = setup_repo_dir(&root, "demo", Some("acme/demo"));
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).unwrap();
    let (project, _) = db
        .create_project(&json!({ "name": "BOM guard", "path": repo }))
        .unwrap();
    let sample = pending_sample();
    db.upsert_factory_item(
        &project.id,
        Some("bom-sample"),
        "merged",
        "issue:bom-1",
        &json!({ "id": "bom-sample", "spotCheck": sample }),
    )
    .unwrap();
    db.upsert_factory_item(
        &project.id,
        Some("legacy-bom"),
        "merged",
        "issue:bom-2",
        &json!({
            "id": "legacy-bom",
            "spotCheck": {
                "state": "problem",
                "reason": "sampled",
                "sampledAt": "2026-12-08T00:00:00Z",
                "note": "\u{FEFF}",
                "issue": null
            }
        }),
    )
    .unwrap();
    drop(db);

    let detail = format!("/api/projects/{}/factory/items/bom-sample", project.id);
    let check = format!("{detail}/spot-check");
    let (st, before) = http_req(port, Method::GET, &detail, None).await;
    assert_eq!(st, StatusCode::OK);

    for body in [
        json!({ "verdict": "problem", "note": "\u{FEFF}" }),
        json!({ "verdict": "problem", "note": "\u{FEFF}", "fileIssue": true }),
        json!({ "verdict": "problem", "note": "\u{FEFF}", "fileIssue": false }),
        json!({ "verdict": "problem", "note": "\u{FEFF} \t\n\u{00A0}\u{200B}\u{3000}\u{FEFF}", "fileIssue": true }),
        json!({ "state": "problem", "note": "\u{FEFF}" }),
        json!({ "outcome": "problem", "note": "\u{FEFF}" }),
    ] {
        let (st, err) = http_req(port, Method::POST, &check, Some(body)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_request");
        let (st, after) = http_req(port, Method::GET, &detail, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(after["item"], before["item"]);
        assert_eq!(after["updatedAt"], before["updatedAt"]);
    }

    let legacy_file = format!(
        "/api/projects/{}/factory/items/legacy-bom/spot-check/file-issue",
        project.id
    );
    let (st, err) = http_req(port, Method::POST, &legacy_file, Some(json!({}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
    assert_eq!(err["error"]["code"], "invalid_request");
    assert!(!log.exists(), "BOM-only inputs must publish 0 issues");

    let (st, ok) = http_req(
        port,
        Method::POST,
        &check,
        Some(json!({
            "verdict": "problem",
            "note": "\u{FEFF}  retry fails  \u{200B}\u{FEFF}",
            "fileIssue": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok}");
    assert_eq!(ok["spotCheck"]["state"], "problem");
    assert_eq!(ok["spotCheck"]["note"], "retry fails");
    assert!(!log.exists());
}

#[tokio::test]
async fn spot_check_verdict_survives_restart_and_files_only_once() {
    let (root, _dir_guard) = unique_temp_dir("spot-check");
    let log = root.join("gh.log");
    let gh = write_fake_gh(&root, &log);
    let (port, data_dir, server) = spawn_test_server(&root, &gh);
    let repo = setup_repo_dir(&root, "demo", Some("acme/demo"));
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).unwrap();
    let (project, _) = db
        .create_project(&json!({ "name": "Spot checks", "path": repo }))
        .unwrap();
    for (id, stage) in [("broken", "building"), ("clean", "building")] {
        db.upsert_factory_item(
            &project.id,
            Some(id),
            stage,
            &format!("issue:{id}"),
            &json!({ "id": id, "stage": stage, "spotCheck": pending_sample() }),
        )
        .unwrap();
    }
    drop(db);

    let factory = format!("/api/projects/{}/factory", project.id);
    let detail = format!("{factory}/items/broken");
    let check = format!("{detail}/spot-check");
    let file = format!("{check}/file-issue");
    let report = json!({ "verdict": "problem", "note": "  retry fails  ", "fileIssue": false });
    let (st, recorded) = http_req(port, Method::POST, &check, Some(report.clone())).await;
    assert_eq!(st, StatusCode::OK, "{recorded}");
    let spot = &recorded["spotCheck"];
    assert_eq!(spot["state"], "problem");
    assert_eq!(spot["note"], "retry fails");
    assert!(spot["checkedAt"].is_string());
    assert_eq!(recorded["item"]["spotCheck"], *spot);
    assert!(spot["issue"].is_null());

    let (st, clean) = http_req(
        port,
        Method::POST,
        &format!("{factory}/items/clean/spot-check"),
        Some(json!({ "verdict": "looks_good" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{clean}");
    assert_eq!(clean["spotCheck"]["state"], "looks_good");

    drop(server);
    let (port, _, server) = spawn_test_server(&root, &gh);
    for body in [report, json!({ "state": "looks_good" })] {
        let (st, err) = http_req(port, Method::POST, &check, Some(body)).await;
        assert_eq!(st, StatusCode::CONFLICT, "{err}");
        assert_eq!(err["error"]["code"], "spot_check_not_pending");
    }
    let (st, item) = http_req(port, Method::GET, &detail, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(item["stage"], "building");
    assert_eq!(item["item"]["spotCheck"], *spot);
    let (st, list) = http_req(port, Method::GET, &factory, None).await;
    assert_eq!(st, StatusCode::OK);
    let row = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "broken")
        .unwrap();
    assert_eq!(row["item"]["spotCheck"], *spot);
    let (st, score) = http_req(port, Method::GET, &format!("{factory}/scorecard"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(score["spotChecked"], 2);
    assert_eq!(score["spotProblems"], 1);
    assert!(!log.exists());

    let (st, filed) = http_req(port, Method::POST, &file, Some(json!({}))).await;
    assert_eq!(st, StatusCode::OK, "{filed}");
    assert_eq!(filed["item"]["spotCheck"]["issue"]["number"], 402);
    drop(server);
    let (port, _, _server) = spawn_test_server(&root, &gh);
    let (st, err) = http_req(port, Method::POST, &file, Some(json!({}))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "spot_check_issue_filed");
    let (_, item) = http_req(port, Method::GET, &detail, None).await;
    assert_eq!(item["item"]["spotCheck"]["state"], "problem");
    assert_eq!(item["item"]["spotCheck"]["issue"]["number"], 402);
    let calls = fs::read_to_string(log).unwrap();
    assert_eq!(calls.matches("issue create ").count(), 1);
    assert!(calls.contains("retry fails"));
}

#[tokio::test]
async fn spot_check_concurrent_auto_manual_and_crash_restart_never_duplicate() {
    let (root, _dir_guard) = unique_temp_dir("spot-race-restart");
    let log = root.join("gh.log");
    let gh = write_fake_gh(&root, &log);
    let (port, data_dir, server) = spawn_test_server(&root, &gh);
    let repo = setup_repo_dir(&root, "demo", Some("acme/demo"));
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).unwrap();
    let (project, _) = db
        .create_project(&json!({ "name": "Concurrent filing", "path": repo }))
        .unwrap();
    for id in ["auto", "manual", "crash-mid-flight"] {
        db.upsert_factory_item(
            &project.id,
            Some(id),
            "merged",
            &format!("issue:{id}"),
            &json!({ "id": id, "spotCheck": pending_sample() }),
        )
        .unwrap();
    }
    drop(db);

    for (id, automatic, expected_calls) in [("auto", true, 1), ("manual", false, 2)] {
        let check = format!("/api/projects/{}/factory/items/{id}/spot-check", project.id);
        let file = format!("{check}/file-issue");
        let report = json!({ "verdict": "problem", "note": id, "fileIssue": automatic });
        let (path, body) = if automatic {
            (check.clone(), report.clone())
        } else {
            let (st, result) = http_req(port, Method::POST, &check, Some(report.clone())).await;
            assert_eq!(st, StatusCode::OK, "{result}");
            (file.clone(), json!({}))
        };
        let hold = gh.with_extension("hold");
        fs::write(&hold, b"").unwrap();
        let first =
            tokio::spawn(async move { http_req(port, Method::POST, &path, Some(body)).await });
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !fs::read_to_string(&log)
                .is_ok_and(|calls| calls.matches("issue create ").count() >= expected_calls)
            {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("first issue create started");
        let second = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            http_req(port, Method::POST, &file, Some(json!({}))),
        )
        .await;
        let dup_auto = if automatic {
            Some(
                tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    http_req(port, Method::POST, &check, Some(report)),
                )
                .await,
            )
        } else {
            None
        };
        fs::remove_file(hold).unwrap();
        let (st, filed) = first.await.unwrap();
        assert_eq!(st, StatusCode::OK, "{filed}");
        assert_eq!(filed["spotCheck"]["issue"]["number"], 402);
        let (st, err) = second.expect("concurrent manual filing must not hang");
        assert_eq!(st, StatusCode::CONFLICT, "{err}");
        assert_eq!(err["error"]["code"], "spot_check_issue_filed");
        if let Some(res) = dup_auto {
            let (st, err) = res.expect("concurrent auto filing must not hang or reach gh");
            assert_eq!(st, StatusCode::CONFLICT, "{err}");
            assert_eq!(err["error"]["code"], "spot_check_not_pending");
        }
        let calls = fs::read_to_string(&log).unwrap();
        assert_eq!(calls.matches("issue create ").count(), expected_calls);
    }

    let crash_detail = format!(
        "/api/projects/{}/factory/items/crash-mid-flight",
        project.id
    );
    let crash_check = format!("{crash_detail}/spot-check");
    let crash_file = format!("{crash_check}/file-issue");
    let hold = gh.with_extension("hold");
    fs::write(&hold, b"").unwrap();
    let crash_check_req = crash_check.clone();
    let inflight = tokio::spawn(async move {
        http_req(
            port,
            Method::POST,
            &crash_check_req,
            Some(json!({ "verdict": "problem", "note": "mid-flight crash", "fileIssue": true })),
        )
        .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !fs::read_to_string(&log)
            .is_ok_and(|calls| calls.matches("issue create ").count() >= 3)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("mid-flight gh started");
    drop(server);
    let _ = fs::remove_file(&hold);
    let _ = inflight.await;

    let (port, _, _restarted) = spawn_test_server(&root, &gh);
    let (st, item_after_crash) = http_req(port, Method::GET, &crash_detail, None).await;
    assert_eq!(st, StatusCode::OK, "{item_after_crash}");
    assert_eq!(item_after_crash["item"]["spotCheck"]["state"], "problem");
    assert!(item_after_crash["item"]["spotCheck"]["issue"].is_null());

    let (st, err) = http_req(port, Method::POST, &crash_file, Some(json!({}))).await;
    assert_eq!(st, StatusCode::CONFLICT, "{err}");
    assert_eq!(err["error"]["code"], "spot_check_publication_missing");
    let calls = fs::read_to_string(&log).unwrap();
    assert_eq!(calls.matches("issue create ").count(), 3);
}

#[tokio::test]
async fn spot_check_handles_definite_vs_ambiguous_gh_failures_across_restart() {
    let (root, _dir_guard) = unique_temp_dir("spot-provider");
    let log = root.join("gh.log");
    let gh = write_fake_gh(&root, &log);
    let (port, data_dir, server) = spawn_test_server(&root, &gh);
    let repo = setup_repo_dir(&root, "demo", Some("acme/demo"));
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).unwrap();
    let (project, _) = db
        .create_project(&json!({ "name": "Follow-ups", "path": repo }))
        .unwrap();
    for (id, body) in [
        ("default", json!({ "verdict": "problem", "note": "retry" })),
        (
            "offline",
            json!({ "verdict": "problem", "note": "FAIL_GH_TRIGGER", "fileIssue": true }),
        ),
        (
            "ambiguous",
            json!({ "verdict": "problem", "note": "PARSE_ERR_TRIGGER", "fileIssue": true }),
        ),
    ] {
        db.upsert_factory_item(
            &project.id,
            Some(id),
            "merged",
            &format!("issue:{id}"),
            &json!({ "id": id, "spotCheck": pending_sample() }),
        )
        .unwrap();
        let detail = format!("/api/projects/{}/factory/items/{id}", project.id);
        let check = format!("{detail}/spot-check");
        let (st, result) = http_req(port, Method::POST, &check, Some(body.clone())).await;
        assert_eq!(st, StatusCode::OK, "{result}");
        assert_eq!(result["spotCheck"]["state"], "problem");
        if id == "offline" {
            assert!(
                result["issueError"]
                    .as_str()
                    .unwrap()
                    .contains("rate limit")
            );
            assert!(result["spotCheck"]["issue"].is_null());
        } else if id == "ambiguous" {
            assert!(result["issueError"].as_str().is_some());
            assert!(result["spotCheck"]["issue"].is_null());
        } else {
            assert!(result["issueError"].is_null());
            assert_eq!(result["spotCheck"]["issue"]["number"], 402);
        }
        let (st, _) = http_req(port, Method::POST, &check, Some(body)).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, item) = http_req(port, Method::GET, &detail, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(item["item"]["spotCheck"], result["spotCheck"]);
    }
    drop(db);
    drop(server);

    let (port, _, _restarted) = spawn_test_server(&root, &gh);
    let (st, retry_ambig) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/ambiguous/spot-check/file-issue",
            project.id
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{retry_ambig}");
    assert_eq!(
        retry_ambig["error"]["code"],
        "spot_check_publication_missing"
    );

    let (st, retry_offline) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/offline/spot-check/file-issue",
            project.id
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{retry_offline}");
    assert!(
        retry_offline["issueError"]
            .as_str()
            .unwrap()
            .contains("rate limit")
    );
    let calls = fs::read_to_string(log).unwrap();
    assert_eq!(calls.matches("issue create ").count(), 4);
}

#[tokio::test]
async fn spot_check_rejects_invalid_requests_and_missing_samples_without_writing() {
    fn response_without_durations(response: &Value) -> Value {
        let mut normalized = response.clone();
        if let Some(obj) = normalized.as_object_mut() {
            obj.remove("stageDurations");
            obj.remove("totalDurationMs");
        }
        normalized
    }

    fn assert_seeded_item_fields(actual: &Value, seeded: &Value, label: &str) {
        assert_eq!(actual.get("id"), seeded.get("id"), "{label}: id");
        assert_eq!(
            actual.get("spotCheck"),
            seeded.get("spotCheck"),
            "{label}: spotCheck"
        );
        assert_eq!(
            actual.get("postMerge"),
            Some(&Value::Null),
            "{label}: postMerge"
        );
    }

    fn assert_response_unchanged(before: &Value, after: &Value, label: &str) {
        assert_eq!(
            response_without_durations(after),
            response_without_durations(before),
            "{label}: response changed"
        );
        assert!(
            before["updatedAt"].is_string(),
            "{label}: updatedAt missing"
        );
        assert_eq!(
            after["updatedAt"], before["updatedAt"],
            "{label}: updatedAt"
        );
    }

    let (root, _dir_guard) = unique_temp_dir("spot-validation");
    let log = root.join("gh.log");
    let gh = write_fake_gh(&root, &log);
    let (port, data_dir, _server) = spawn_test_server(&root, &gh);
    let repo = setup_repo_dir(&root, "demo", Some("acme/demo"));
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).unwrap();
    let (project, _) = db
        .create_project(&json!({ "name": "Validation", "path": repo }))
        .unwrap();
    let sample = pending_sample();
    let seeded_sample = json!({ "id": "sample", "spotCheck": sample });
    db.upsert_factory_item(
        &project.id,
        Some("sample"),
        "merged",
        "issue:1",
        &seeded_sample,
    )
    .unwrap();
    let detail = format!("/api/projects/{}/factory/items/sample", project.id);
    let check = format!("{detail}/spot-check");
    let (st, before) = http_req(port, Method::GET, &detail, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_seeded_item_fields(&before["item"], &seeded_sample, "sample");
    for body in [
        json!({}),
        json!({ "note": "missing decision" }),
        json!({ "verdict": null }),
        json!({ "state": false }),
        json!({ "state": "problem" }),
        json!({ "state": "problem", "note": null }),
        json!({ "state": "problem", "note": " \t " }),
        json!({ "outcome": "problem" }),
        json!({ "outcome": "problem", "note": null }),
        json!({ "outcome": "problem", "note": "  " }),
        json!({ "verdict": "pending" }),
        json!({ "verdict": "problem" }),
        json!({ "verdict": "problem", "note": "  " }),
        json!({ "verdict": "problem", "note": 42 }),
        json!({ "verdict": "problem", "note": "x", "fileIssue": "false" }),
        json!({ "verdict": "problem", "note": "x", "state": "looks_good" }),
        json!({ "verdict": "looks_good", "outcome": "problem" }),
        json!({ "state": "problem", "outcome": "looks_good" }),
        json!({ "verdict": "looks_good", "fileIssue": true }),
        json!({ "verdict": "looks_good", "note": "x".repeat(4001) }),
        json!({ "verdict": "looks_good", "veridct": "problem" }),
    ] {
        let (st, err) = http_req(port, Method::POST, &check, Some(body)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_request");
        let (st, after) = http_req(port, Method::GET, &detail, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_response_unchanged(&before, &after, "sample");
    }

    let mut filed = pending_sample();
    filed["issue"] = json!({ "number": 42 });
    let mut bad_time = pending_sample();
    bad_time["sampledAt"] = json!("invalid");
    let mut bad_reason = pending_sample();
    bad_reason["reason"] = json!("unknown");
    let no_time = json!({ "state": "pending", "reason": "sampled" });
    let no_reason = json!({ "state": "pending", "sampledAt": "2026-12-08T00:00:00Z" });
    let legacy = json!({ "state": "problem", "note": "old report" });
    for (id, mut item) in [
        ("absent", json!({})),
        ("null", json!({ "spotCheck": null })),
        ("incomplete", json!({ "spotCheck": { "state": "pending" } })),
        ("no-time", json!({ "spotCheck": no_time })),
        ("no-reason", json!({ "spotCheck": no_reason })),
        ("bad-time", json!({ "spotCheck": bad_time })),
        ("bad-reason", json!({ "spotCheck": bad_reason })),
        ("filed", json!({ "spotCheck": filed })),
        ("legacy", json!({ "spotCheck": legacy })),
    ] {
        item["id"] = json!(id);
        db.upsert_factory_item(
            &project.id,
            Some(id),
            "merged",
            &format!("issue:{id}"),
            &item,
        )
        .unwrap();
        let detail = format!("/api/projects/{}/factory/items/{id}", project.id);
        let (st, before) = http_req(port, Method::GET, &detail, None).await;
        assert_eq!(st, StatusCode::OK);
        assert_seeded_item_fields(&before["item"], &item, id);
        for body in [
            json!({ "state": "looks_good", "note": null }),
            json!({ "verdict": "problem", "note": "retry failed" }),
        ] {
            let (st, err) = http_req(
                port,
                Method::POST,
                &format!("{detail}/spot-check"),
                Some(body),
            )
            .await;
            assert_eq!(st, StatusCode::CONFLICT, "{id}: {err}");
            assert_eq!(err["error"]["code"], "spot_check_not_pending");
            let (st, after) = http_req(port, Method::GET, &detail, None).await;
            assert_eq!(st, StatusCode::OK);
            assert_response_unchanged(&before, &after, id);
        }
    }
    assert!(!log.exists());
}

#[tokio::test]
async fn follow_ups_file_dismiss_and_spot_check_file_issue_e2e() {
    let (root, _dir_guard) = unique_temp_dir("follow-ups");
    let log_file = root.join("gh.log");
    let fake_gh = write_fake_gh(&root, &log_file);
    let (port, data_dir, _srv) = spawn_test_server(&root, &fake_gh);

    let repo_dir = setup_repo_dir(&root, "repo-demo", Some("acme/demo"));
    let local_dir = setup_repo_dir(&root, "repo-local", None);
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let (proj, _) = db
        .create_project(&json!({
            "name": "Demo",
            "path": repo_dir.to_str().expect("utf8")
        }))
        .expect("create project");
    let (local_proj, _) = db
        .create_project(&json!({
            "name": "Local",
            "path": local_dir.to_str().expect("utf8")
        }))
        .expect("create local project");

    db.upsert_factory_item(
        &proj.id,
        Some("merged-1"),
        "merged",
        "issue:acme/demo#50",
        &json!({
            "id": "merged-1",
            "title": "Harden retry path",
            "pr": { "number": 77, "url": "https://github.com/acme/demo/pull/77" },
            "followUps": [
                {
                    "title": "Add jitter to retry backoff",
                    "severity": "medium",
                    "area": "server",
                    "issue": null,
                    "heldAt": "2026-12-08T00:00:00Z"
                },
                {
                    "title": "Rename helper variable",
                    "severity": "low",
                    "area": "web",
                    "issue": null,
                    "heldAt": "2026-12-08T00:00:00Z"
                },
                {
                    "title": "FAIL_GH_TRIGGER transient error",
                    "severity": "high",
                    "issue": null
                }
            ],
            "spotCheck": {
                "state": "problem",
                "reason": "sampled",
                "sampledAt": "2026-12-08T00:00:00Z",
                "note": "Missing bounds check on retry",
                "issue": null,
                "checkedAt": "2026-12-08T00:05:00Z"
            }
        }),
    )
    .expect("seed merged-1");

    db.upsert_factory_item(
        &proj.id,
        Some("merged-ok"),
        "merged",
        "issue:acme/demo#51",
        &json!({
            "id": "merged-ok",
            "title": "Clean PR",
            "spotCheck": {
                "state": "looks_good",
                "note": "LGTM",
                "checkedAt": "2026-12-08T00:05:00Z"
            }
        }),
    )
    .expect("seed merged-ok");

    db.upsert_factory_item(
        &proj.id,
        Some("spot-gh-fail"),
        "merged",
        "issue:acme/demo#52",
        &json!({
            "id": "spot-gh-fail",
            "title": "Transient GH fail PR",
            "spotCheck": {
                "state": "problem",
                "reason": "sampled",
                "sampledAt": "2026-12-08T00:00:00Z",
                "note": "FAIL_GH_TRIGGER note",
                "issue": null
            }
        }),
    )
    .expect("seed spot-gh-fail");

    db.upsert_factory_item(
        &local_proj.id,
        Some("local-1"),
        "merged",
        "issue:local#1",
        &json!({
            "id": "local-1",
            "followUps": [{ "title": "Local item", "issue": null }]
        }),
    )
    .expect("seed local-1");

    let (st, filed) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/merged-1/follow-ups/file",
            proj.id
        ),
        Some(json!({ "index": 0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{filed}");
    assert_eq!(filed["item"]["followUps"][0]["issue"]["number"], 401);
    assert_eq!(
        filed["item"]["followUps"][0]["issue"]["url"],
        "https://github.com/acme/demo/issues/401"
    );
    assert!(filed["item"]["followUps"][0]["filedAt"].is_string());

    let (st, filed_again) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/merged-1/follow-ups/file",
            proj.id
        ),
        Some(json!({ "index": 0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{filed_again}");
    assert_eq!(filed_again["item"]["followUps"][0]["issue"]["number"], 401);

    let (st, dismiss_filed_err) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/merged-1/follow-ups/dismiss",
            proj.id
        ),
        Some(json!({ "index": 0 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dismiss_filed_err}");
    assert_eq!(dismiss_filed_err["error"]["code"], "follow_up_filed");

    let (st, dismissed) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/merged-1/follow-ups/dismiss",
            proj.id
        ),
        Some(json!({ "index": 1 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{dismissed}");
    assert_eq!(
        dismissed["item"]["followUps"][1]["dropped"]["reason"],
        "dismissed"
    );

    let (st, oob_err) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/merged-1/follow-ups/file",
            proj.id
        ),
        Some(json!({ "index": 9 })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{oob_err}");
    assert_eq!(oob_err["error"]["code"], "follow_up_not_found");

    let (st, fup_gh_err) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/merged-1/follow-ups/file",
            proj.id
        ),
        Some(json!({ "index": 2 })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{fup_gh_err}");
    assert_eq!(fup_gh_err["error"]["code"], "github_cli_failed");

    let (st, no_repo_err) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/local-1/follow-ups/file",
            local_proj.id
        ),
        Some(json!({ "index": 0 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{no_repo_err}");
    assert_eq!(no_repo_err["error"]["code"], "github_repo_not_configured");

    let (st, not_prob) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/merged-ok/spot-check/file-issue",
            proj.id
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{not_prob}");
    assert_eq!(not_prob["error"]["code"], "spot_check_not_problem");

    let (st, spot_fail) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/spot-gh-fail/spot-check/file-issue",
            proj.id
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{spot_fail}");
    assert!(
        spot_fail["issueError"]
            .as_str()
            .is_some_and(|s| s.contains("rate limit")),
        "{spot_fail}"
    );
    assert_eq!(spot_fail["item"]["spotCheck"]["state"], "problem");
    assert!(spot_fail["item"]["spotCheck"]["issue"].is_null());

    let (st, spot_ok) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/merged-1/spot-check/file-issue",
            proj.id
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{spot_ok}");
    assert_eq!(spot_ok["issueError"], Value::Null);
    assert_eq!(spot_ok["item"]["spotCheck"]["issue"]["number"], 402);
    assert_eq!(
        spot_ok["item"]["spotCheck"]["issue"]["url"],
        "https://github.com/acme/demo/issues/402"
    );

    let (st, spot_dup) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/merged-1/spot-check/file-issue",
            proj.id
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{spot_dup}");
    assert_eq!(spot_dup["error"]["code"], "spot_check_issue_filed");

    let gh_log = fs::read_to_string(&log_file).expect("read gh log");
    let calls: Vec<&str> = gh_log
        .lines()
        .filter(|line| line.starts_with("issue create "))
        .collect();
    assert_eq!(calls.len(), 4, "expected exactly 4 gh calls: {gh_log}");
    assert_eq!(
        gh_log.matches("--label codeden-follow-up").count(),
        4,
        "expected codeden-follow-up label on all 4 gh calls: {gh_log}"
    );
}

#[tokio::test]
async fn archived_project_rejects_factory_writes_with_project_archived() {
    let (root, _dir_guard) = unique_temp_dir("archived-writes");
    let log_file = root.join("gh.log");
    let fake_gh = write_fake_gh(&root, &log_file);
    let (port, data_dir, _srv) = spawn_test_server(&root, &fake_gh);
    let repo = setup_repo_dir(&root, "repo-archived", Some("acme/demo"));
    fs::create_dir_all(repo.join(".agent-flow")).expect("mkdir .agent-flow");
    fs::write(repo.join(".agent-flow/VISION.md"), "# Original Vision\n").expect("seed vision");

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Archived Factory", "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, settings_resp) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{settings_resp}");

    let (st, admitted) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/factory/admit"),
        Some(json!({ "workKey": "issue:1", "title": "Active item" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{admitted}");
    let item_id = admitted["id"].as_str().expect("item id").to_string();

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    db.archive_project(&pid).expect("archive project");

    let cases: Vec<(Method, String, Option<Value>)> = vec![
        (
            Method::PUT,
            format!("/api/projects/{pid}/autonomy"),
            Some(json!({ "mode": "software_factory", "limits": { "dailyBudgetUsd": 5 } })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/resume"),
            None,
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/tick"),
            None,
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/scout"),
            None,
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/admit"),
            Some(json!({ "workKey": "issue:2", "title": "Blocked item" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/retry"),
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/dismiss"),
            Some(json!({ "reason": "nope" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/spec"),
            Some(json!({ "decision": "approve" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/spot-check"),
            Some(json!({ "verdict": "looks_good" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/follow-ups/file"),
            Some(json!({ "index": 0 })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/follow-ups/dismiss"),
            Some(json!({ "index": 0 })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/items/{item_id}/spot-check/file-issue"),
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/set-type"),
            Some(json!({ "itemId": item_id, "type": "bug" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/factory/digest"),
            Some(json!({})),
        ),
        (
            Method::DELETE,
            format!("/api/projects/{pid}/factory/lessons/lesson-1"),
            None,
        ),
        (
            Method::PUT,
            format!("/api/projects/{pid}/vision"),
            Some(json!({ "vision": "# Blocked Update\n", "path": "VISION.md" })),
        ),
        (
            Method::PUT,
            format!("/api/projects/{pid}/vision"),
            Some(json!({ "vision": "# Blocked Overwrite\n" })),
        ),
    ];

    for (method, path, body) in cases {
        let (status, resp) = http_req(port, method.clone(), &path, body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{method} {path}: {resp}");
        assert_eq!(
            resp["error"]["code"], "project_archived",
            "{method} {path}: {resp}"
        );
    }

    let (stop_st, stop_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/kill-switch"),
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(stop_st, StatusCode::OK, "{stop_resp}");

    let unstop_err = db
        .set_project_kill_switch(&pid, false)
        .expect_err("re-enable kill switch on archived project");
    assert!(matches!(
        unstop_err,
        af_desk_db::DbError::Conflict {
            code: "project_archived",
            ..
        }
    ));

    let (st, factory_state) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{factory_state}");
    let items = factory_state["items"].as_array().expect("items array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], item_id);
    assert_eq!(items[0]["stage"], "queued");
    assert_eq!(
        fs::read_to_string(repo.join(".agent-flow/VISION.md")).expect("vision untouched"),
        "# Original Vision\n"
    );
    assert!(!repo.join("VISION.md").exists());
    for dir in [repo.as_path(), repo.join(".agent-flow").as_path()] {
        let temps: Vec<_> = fs::read_dir(dir)
            .expect("read repo dir")
            .filter_map(Result::ok)
            .filter(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                name.starts_with(".vision.tmp-") || name.starts_with(".vision.backup-")
            })
            .collect();
        assert!(
            temps.is_empty(),
            "temp file leaked in {}: {temps:?}",
            dir.display()
        );
    }
}

#[tokio::test]
async fn follow_up_issue_created_during_archive_still_records() {
    let (root, _dir_guard) = unique_temp_dir("followup-inflight-archive");
    let log_file = root.join("gh.log");
    let gh_entered = root.join("gh.entered");
    let gh_release = root.join("gh.release");
    let status = std::process::Command::new("mkfifo")
        .arg(&gh_release)
        .status()
        .expect("mkfifo");
    assert!(status.success(), "mkfifo failed");

    let fake_gh = root.join("fake-gh-race");
    let script = format!(
        r#"#!/bin/sh
echo "$@" >> "{}"
case "$1 $2" in
  "issue create")
    printf '1\n' > "{}"
    read _ < "{}"
    printf 'https://github.com/acme/demo/issues/409\n'
    exit 0
    ;;
esac
echo "unexpected args: $@" >&2
exit 1
"#,
        log_file.display(),
        gh_entered.display(),
        gh_release.display(),
    );
    fs::write(&fake_gh, script).expect("write fake gh");
    fs::set_permissions(&fake_gh, fs::Permissions::from_mode(0o755)).expect("chmod fake gh");

    let (port, data_dir, _srv) = spawn_test_server(&root, &fake_gh);
    let repo = setup_repo_dir(&root, "repo-fup-race", Some("acme/demo"));
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let (proj, _) = db
        .create_project(&json!({
            "name": "Race Demo",
            "path": repo.to_str().expect("utf8")
        }))
        .expect("create project");
    db.upsert_factory_item(
        &proj.id,
        Some("merged-race"),
        "merged",
        "issue:77",
        &json!({
            "title": "Merged race item",
            "followUps": [
                { "title": "In-flight follow-up", "body": "created before archive" },
                { "title": "Second follow-up", "body": "blocked after archive" }
            ]
        }),
    )
    .expect("upsert item");

    let path = format!(
        "/api/projects/{}/factory/items/merged-race/follow-ups/file",
        proj.id
    );
    let filing = tokio::spawn({
        let path = path.clone();
        async move { http_req(port, Method::POST, &path, Some(json!({ "index": 0 }))).await }
    });

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while !gh_entered.exists() {
        assert!(!filing.is_finished(), "filing exited before gh call");
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for gh issue create"
        );
        tokio::task::yield_now().await;
    }

    db.archive_project(&proj.id).expect("archive mid-flight");

    tokio::fs::write(&gh_release, "go\n")
        .await
        .expect("release fake gh");
    let (st, filed_resp) = filing.await.expect("join filing");
    assert_eq!(st, StatusCode::OK, "{filed_resp}");
    assert_eq!(filed_resp["item"]["followUps"][0]["issue"]["number"], 409);
    assert_eq!(
        filed_resp["item"]["followUps"][0]["issue"]["url"],
        "https://github.com/acme/demo/issues/409"
    );

    let (st_new, blocked_resp) =
        http_req(port, Method::POST, &path, Some(json!({ "index": 1 }))).await;
    assert_eq!(st_new, StatusCode::CONFLICT, "{blocked_resp}");
    assert_eq!(blocked_resp["error"]["code"], "project_archived");

    let gh_log = fs::read_to_string(&log_file).expect("read gh log");
    assert_eq!(
        gh_log
            .lines()
            .filter(|line| line.starts_with("issue create "))
            .count(),
        1,
        "only the in-flight gh issue create should run: {gh_log}"
    );
}

#[tokio::test]
async fn vision_put_emits_single_project_updated_event_only_on_success() {
    let (root, _dir_guard) = unique_temp_dir("vision-realtime");
    let log_file = root.join("gh.log");
    let fake_gh = write_fake_gh(&root, &log_file);
    let (port, data_dir, _srv) = spawn_test_server(&root, &fake_gh);
    let repo = setup_repo_dir(&root, "repo-vision-ev", Some("acme/demo"));
    fs::create_dir_all(repo.join(".agent-flow")).expect("mkdir .agent-flow");
    fs::write(repo.join(".agent-flow/VISION.md"), "# Seed\n").expect("seed vision");

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Vision Events", "path": repo.to_str().expect("utf8") })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let pid = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, initial) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/vision"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{initial}");
    let rev0 = initial["rev"].as_str().expect("initial rev").to_string();

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let seq_before_content = db.head_seq().expect("head seq");

    let (st, saved_content) = http_req(
        port,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "vision": "# Updated Content\n", "expectedRev": rev0 })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved_content}");
    assert_eq!(
        fs::read_to_string(repo.join(".agent-flow/VISION.md")).expect("read updated vision"),
        "# Updated Content\n"
    );
    let content_events = db
        .list_events_in_range(seq_before_content, i64::MAX, 50)
        .expect("list content events");
    let content_proj_updates: Vec<_> = content_events
        .iter()
        .filter(|e| e.event_type == "project.updated")
        .collect();
    assert_eq!(content_proj_updates.len(), 1, "{content_events:?}");
    assert_eq!(content_proj_updates[0].payload["project"]["id"], pid);
    let rev1 = saved_content["rev"].as_str().expect("rev1").to_string();

    let seq_before_path = db.head_seq().expect("head seq before path");
    let (st, saved_path) = http_req(
        port,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({
            "vision": "# Moved Vision\n",
            "path": "VISION.md",
            "expectedRev": rev1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved_path}");
    let path_events = db
        .list_events_in_range(seq_before_path, i64::MAX, 50)
        .expect("list path events");
    let path_proj_updates: Vec<_> = path_events
        .iter()
        .filter(|e| e.event_type == "project.updated")
        .collect();
    assert_eq!(path_proj_updates.len(), 1, "{path_events:?}");
    assert_eq!(path_proj_updates[0].payload["project"]["id"], pid);
    assert_eq!(
        path_proj_updates[0].payload["project"]["visionPath"],
        "VISION.md"
    );

    let seq_before_conflict = db.head_seq().expect("head seq before conflict");
    let (st, conflict) = http_req(
        port,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "vision": "# Stale\n", "expectedRev": rev0 })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["error"]["code"], "vision_conflict");
    let conflict_events = db
        .list_events_in_range(seq_before_conflict, i64::MAX, 50)
        .expect("list conflict events");
    assert!(conflict_events.is_empty(), "{conflict_events:?}");

    db.archive_project(&pid).expect("archive project");
    let seq_before_archived = db.head_seq().expect("head seq before archived");
    let (st, archived_err) = http_req(
        port,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "vision": "# Blocked\n" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{archived_err}");
    assert_eq!(archived_err["error"]["code"], "project_archived");
    let archived_events = db
        .list_events_in_range(seq_before_archived, i64::MAX, 50)
        .expect("list archived events");
    assert!(archived_events.is_empty(), "{archived_events:?}");
}
