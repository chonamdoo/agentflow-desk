#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::factory::loop_task::{
    DEFAULT_INTAKE_INTERVAL_SECS, DEFAULT_VIEWER_LOGIN_TTL_SECS, FactoryLoopConfig, FactoryPorts,
    PassTrigger,
};
use af_desk_server::factory::parse_admit_work_key;
use af_desk_server::factory::ports::{
    AfCallRecord, BoardRunDesired, BoardRunEntry, BoardSnapshot, DoneSha, FakeAf, FakeClock,
    FakeGithub, FakeInbox, IssueSnapshot, IssueState, PublishOutcome, RepoRef, RunId,
};
use af_desk_server::server::{RunningServer, spawn_server_with_factory_ports};
use af_factory_core::{ItemStage, PrRef, StageData, TrustKind, WaitingKind};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("af-factory-admit-{label}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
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
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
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

fn test_config(root: &Path, token: &str) -> Config {
    let lock_home = root.join("home");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "admit-inst".to_string(),
        headless_host: false,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
        attach_port: None,
    }
}

async fn setup_autonomous_project(
    srv: &RunningServer,
    token: &str,
    repo: &Path,
    github: Option<(&str, &str)>,
) -> String {
    let port = srv.port();
    let project_payload = match github {
        Some((owner, name)) => json!({
            "name": "Admit Factory Proj",
            "path": repo,
            "kind": "github",
            "github": {
                "owner": owner,
                "repo": name,
                "remoteUrl": format!("https://github.com/{owner}/{name}.git"),
                "defaultBranch": "main"
            }
        }),
        None => json!({
            "name": "Admit Local Proj",
            "path": repo
        }),
    };
    let (st, created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(project_payload),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let pid = created["project"]["id"].as_str().expect("pid").to_string();

    let (st, _) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({ "vision": "# Goals\n- Ship admitted work safely" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, sf) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({
            "mode": "software_factory",
            "limits": { "dailyBudgetUsd": 20.0 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sf}");
    pid
}

#[tokio::test]
async fn manual_admit_persists_item_state_and_executes_via_factory_supervisor() {
    let root = unique_temp_dir("exec");
    let gh_repo_dir = root.join("repo-gh");
    let local_repo_dir = root.join("repo-local");
    fs::create_dir_all(gh_repo_dir.join(".git")).expect("mkdir gh git");
    fs::create_dir_all(local_repo_dir.join(".git")).expect("mkdir local git");
    let token = "admit-exec-token-0123456789abcdef";

    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af = Arc::new(FakeAf::new());
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let inbox = Arc::new(FakeInbox::new());

    let srv = spawn_server_with_factory_ports(
        test_config(&root, token),
        FactoryPorts {
            github: gh.clone(),
            af: af.clone(),
            clock: clock.clone(),
            inbox: inbox.clone(),
        },
        FactoryLoopConfig {
            pass_interval: Duration::from_secs(60),
            intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
            viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
            spawn_background_tasks: false,
        },
    )
    .await
    .expect("spawn server");

    let pid = setup_autonomous_project(&srv, token, &gh_repo_dir, Some(("acme", "demo"))).await;

    let (st, admitted) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/admit"),
        Some(json!({
            "workKey": "issue:42",
            "stage": "queued",
            "title": "Fix timeout race"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{admitted}");
    assert_eq!(admitted["stage"], "queued");
    assert_eq!(admitted["rev"], 1);
    assert_eq!(admitted["workKey"], "issue:acme/demo#42");
    assert_eq!(admitted["item"]["trust"], "admitted");
    assert_eq!(admitted["item"]["title"], "Fix timeout race");
    let item_id = admitted["id"].as_str().expect("item id").to_string();

    let state_rows = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .list_factory_item_states(&pid)
        .expect("list_factory_item_states");
    assert_eq!(state_rows.len(), 1, "admitted row must decode as ItemState");
    let row = &state_rows[0];
    assert_eq!(row.id, item_id);
    assert_eq!(row.rev, 1);
    assert_eq!(row.work_key, "issue:acme/demo#42");
    assert_eq!(row.state.issue.repo, "acme/demo");
    assert_eq!(row.state.issue.number, 42);
    assert_eq!(row.state.issue.title, "Fix timeout race");
    assert_eq!(row.state.trust, Some(TrustKind::Admitted));
    let expected_req_id = match &row.state.data {
        StageData::Queued {
            request_id,
            resume_required,
        } => {
            assert!(!resume_required);
            assert!(!request_id.is_empty());
            request_id.clone()
        }
        other => panic!("expected StageData::Queued, got {other:?}"),
    };

    let events = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .list_factory_item_events(&pid, &item_id)
        .expect("events");
    let event_types: Vec<&str> = events
        .iter()
        .filter_map(|(_, ev, _)| ev["type"].as_str())
        .collect();
    assert_eq!(event_types, vec!["admitted"]);

    let sup = srv.factory_supervisor().expect("factory supervisor");
    let report = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("supervisor pass");
    assert_eq!(report.builds_started, 1, "{report:?}");

    let start_call = af
        .calls()
        .into_iter()
        .find_map(|c| match c {
            AfCallRecord::Start {
                project_id,
                request,
            } if project_id == pid => Some(*request),
            _ => None,
        })
        .expect("af.start must be invoked for manually admitted item");
    assert_eq!(start_call.origin, "issue:42");
    assert_eq!(start_call.request_id, expected_req_id);
    assert_eq!(start_call.title, "Fix timeout race");

    let (st, snap) = http_req(
        srv.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_item = snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["id"] == item_id)
        .expect("admitted item in factory snapshot");
    assert_eq!(snap_item["stage"], "building");
    let run_id = snap_item["item"]["data"]["run"]
        .as_str()
        .expect("run id attached")
        .to_string();

    let done_sha = "1111111111111111111111111111111111111111".to_string();
    af.set_board(
        &pid,
        Ok(BoardSnapshot {
            runs: vec![BoardRunEntry {
                provider: None,
                run: RunId::new(run_id.clone()),
                origin: Some("issue:42".to_string()),
                request_id: Some(expected_req_id.clone()),
                desired: BoardRunDesired::Done,
                waiting: WaitingKind::None,
                card_state: "READY_TO_MERGE".to_string(),
                done_sha: DoneSha::known(done_sha.clone()),
            }],
            ..BoardSnapshot::default()
        }),
    );
    af.set_publish(
        &RunId::new(&run_id),
        Ok(PublishOutcome::Opened {
            pr: PrRef {
                number: 77,
                url: "https://github.com/acme/demo/pull/77".to_string(),
                head_sha: done_sha.clone(),
            },
        }),
    );

    let report2 = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("second pass");
    assert_eq!(report2.runs_completed, 1, "{report2:?}");
    assert_eq!(report2.published_prs, 1, "{report2:?}");
    let after_done = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .get_factory_item_state(&pid, &item_id)
        .expect("get state")
        .expect("state row");
    assert_eq!(after_done.state.stage(), ItemStage::Verifying);

    gh.clear_calls();
    let local_pid = setup_autonomous_project(&srv, token, &local_repo_dir, None).await;
    let (st, local_admitted) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{local_pid}/factory/admit"),
        Some(json!({
            "workKey": "task:cleanup-cache",
            "stage": "queued",
            "title": "Clean stale cache"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{local_admitted}");
    assert_eq!(local_admitted["workKey"], "task:cleanup-cache");
    let local_rows = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .list_factory_item_states(&local_pid)
        .expect("local list_factory_item_states");
    assert_eq!(local_rows.len(), 1);
    assert_eq!(local_rows[0].state.issue.repo, "local");

    let local_report = sup
        .run_pass(&local_pid, PassTrigger::Tick)
        .await
        .expect("local pass");
    assert_eq!(local_report.builds_started, 1, "{local_report:?}");
    assert!(
        gh.calls().is_empty(),
        "local manual task should not call GitHub"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn manual_admit_enforces_duplicate_work_key_and_ignored_promotion() {
    let root = unique_temp_dir("dup-key");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    let token = "admit-dup-token-0123456789abcdef";

    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af = Arc::new(FakeAf::new());
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let inbox = Arc::new(FakeInbox::new());

    let srv = spawn_server_with_factory_ports(
        test_config(&root, token),
        FactoryPorts {
            github: gh.clone(),
            af: af.clone(),
            clock: clock.clone(),
            inbox: inbox.clone(),
        },
        FactoryLoopConfig {
            pass_interval: Duration::from_secs(60),
            intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
            viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
            spawn_background_tasks: false,
        },
    )
    .await
    .expect("spawn server");

    let pid = setup_autonomous_project(&srv, token, &repo, None).await;
    let path = format!("/api/projects/{pid}/factory/admit");

    let (st, first) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({
            "id": "item-a",
            "workKey": "issue:7",
            "stage": "queued",
            "title": "Issue seven"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{first}");

    let (st, dup_other_id) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({
            "id": "item-b",
            "workKey": "issue:7",
            "stage": "queued",
            "title": "Dup seven"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup_other_id}");
    assert_eq!(
        dup_other_id["error"]["code"],
        "factory_item_work_key_exists"
    );

    let (st, dup_no_id) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({
            "workKey": "issue:7",
            "stage": "queued"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup_no_id}");
    assert_eq!(dup_no_id["error"]["code"], "factory_item_work_key_exists");

    let (st, dup_same_id) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({
            "id": "item-a",
            "workKey": "issue:7",
            "stage": "queued"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup_same_id}");
    assert_eq!(dup_same_id["error"]["code"], "invalid_factory_transition");

    let (st, t1) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({
            "id": "item-t1",
            "workKey": "task:dedup",
            "title": "Task one"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{t1}");

    let (st, t2) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({
            "id": "item-t2",
            "workKey": "task:dedup",
            "title": "Task two"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{t2}");
    assert_eq!(t2["error"]["code"], "factory_item_work_key_exists");

    let (st, w1) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({ "id": "item-w1", "workKey": "work", "title": "Work one" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{w1}");
    let (st, w2) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({ "id": "item-w2", "workKey": "work", "title": "Work two" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{w2}");

    let server_state = srv.state();
    let db = server_state.db.as_ref().expect("db");
    db.upsert_factory_item(
        &pid,
        Some("legacy-raw"),
        "queued",
        "legacy-1",
        &json!({ "title": "Legacy raw row" }),
    )
    .expect("seed legacy raw row");

    let (st, legacy_collision) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({
            "id": "legacy-raw",
            "workKey": "issue:99",
            "title": "Collision with legacy id"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{legacy_collision}");
    assert_eq!(legacy_collision["error"]["code"], "factory_item_exists");

    let states = db
        .list_factory_item_states(&pid)
        .expect("list_factory_item_states");
    let state_ids: Vec<&str> = states.iter().map(|r| r.id.as_str()).collect();
    assert!(state_ids.contains(&"item-a"), "{state_ids:?}");
    assert!(!state_ids.contains(&"item-b"), "{state_ids:?}");
    assert!(state_ids.contains(&"item-t1"), "{state_ids:?}");
    assert!(state_ids.contains(&"item-w1"), "{state_ids:?}");
    assert!(state_ids.contains(&"item-w2"), "{state_ids:?}");
    let w1_origin = states
        .iter()
        .find(|r| r.id == "item-w1")
        .expect("w1")
        .state
        .origin();
    let w2_origin = states
        .iter()
        .find(|r| r.id == "item-w2")
        .expect("w2")
        .state
        .origin();
    assert_ne!(w1_origin, w2_origin);

    let gh_repo = root.join("repo-ignored");
    fs::create_dir_all(gh_repo.join(".git")).expect("mkdir git");
    let repo_ref = RepoRef::parse("acme/demo").expect("repo ref");
    gh.upsert_issue(
        &repo_ref,
        IssueSnapshot {
            number: 108,
            title: "External PR request".to_string(),
            body: "Untrusted author body".to_string(),
            author: "outsider".to_string(),
            labels: vec!["bug".to_string()],
            state: IssueState::Open,
            created_at: 1_764_892_810,
            updated_at: 1_764_892_810,
            url: "https://github.com/acme/demo/issues/108".to_string(),
        },
    );
    let gh_pid = setup_autonomous_project(&srv, token, &gh_repo, Some(("acme", "demo"))).await;
    let sup = srv.factory_supervisor().expect("sup");
    let intake = sup
        .run_pass(&gh_pid, PassTrigger::Tick)
        .await
        .expect("intake pass");
    assert_eq!(intake.intaken_ignored, 1);

    let (st, promoted) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{gh_pid}/factory/admit"),
        Some(json!({ "workKey": "issue:108" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{promoted}");
    assert_eq!(promoted["stage"], "queued");
    assert_eq!(promoted["item"]["trust"], "admitted");
    assert_eq!(promoted["rev"], 2);

    let exec_pass = sup
        .run_pass(&gh_pid, PassTrigger::Tick)
        .await
        .expect("exec pass");
    assert_eq!(exec_pass.builds_started, 1);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn manual_admit_validates_inputs_fail_closed() {
    let root = unique_temp_dir("validate");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    let token = "admit-validate-token-0123456789ab";

    let srv = spawn_server_with_factory_ports(
        test_config(&root, token),
        FactoryPorts {
            github: Arc::new(FakeGithub::new("maintainer")),
            af: Arc::new(FakeAf::new()),
            clock: Arc::new(FakeClock::new(1_764_892_800)),
            inbox: Arc::new(FakeInbox::new()),
        },
        FactoryLoopConfig {
            pass_interval: Duration::from_secs(60),
            intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
            viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
            spawn_background_tasks: false,
        },
    )
    .await
    .expect("spawn server");

    let pid = setup_autonomous_project(&srv, token, &repo, Some(("acme", "demo"))).await;
    let path = format!("/api/projects/{pid}/factory/admit");

    for bad_stage in [
        json!("building"),
        json!("merged"),
        json!("held"),
        json!(""),
        json!(123),
    ] {
        let (st, err) = http_req(
            srv.port(),
            token,
            Method::POST,
            &path,
            Some(json!({ "workKey": "issue:11", "stage": bad_stage })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "stage={bad_stage} resp={err}");
        assert_eq!(err["error"]["code"], "invalid_stage", "stage={bad_stage}");
    }

    for bad_title in [json!(""), json!("   "), json!(42)] {
        let (st, err) = http_req(
            srv.port(),
            token,
            Method::POST,
            &path,
            Some(json!({ "workKey": "issue:12", "title": bad_title })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "title={bad_title} resp={err}");
        assert_eq!(err["error"]["code"], "invalid_title", "title={bad_title}");
    }

    let (st, missing_key) = http_req(srv.port(), token, Method::POST, &path, Some(json!({}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{missing_key}");
    assert_eq!(missing_key["error"]["code"], "missing_work_key");

    for bad_key in [
        json!(""),
        json!("   "),
        json!("issue:"),
        json!("issue:0"),
        json!("issue:abc"),
        json!("issue:acme/demo#0"),
        json!(99),
    ] {
        let (st, err) = http_req(
            srv.port(),
            token,
            Method::POST,
            &path,
            Some(json!({ "workKey": bad_key })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "key={bad_key} resp={err}");
        assert_eq!(err["error"]["code"], "invalid_work_key", "key={bad_key}");
    }

    let (st, unknown_id) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({ "itemId": "does-not-exist" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{unknown_id}");
    assert_eq!(unknown_id["error"]["code"], "item_not_found");

    let (st, bad_wt) = http_req(
        srv.port(),
        token,
        Method::POST,
        &path,
        Some(json!({ "workKey": "issue:15", "workType": "nonsense" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_wt}");
    assert_eq!(bad_wt["error"]["code"], "invalid_work_type");

    let (st, non_obj) = http_req(srv.port(), token, Method::POST, &path, Some(json!([]))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{non_obj}");
    assert_eq!(non_obj["error"]["code"], "invalid_request");

    let states = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .list_factory_item_states(&pid)
        .expect("states");
    assert!(
        states.is_empty(),
        "no invalid request may persist a factory item"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn manual_admit_wakes_background_supervisor_over_real_http() {
    let root = unique_temp_dir("bg-wake");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    let token = "admit-bg-wake-token-0123456789ab";

    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af = Arc::new(FakeAf::new());
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let inbox = Arc::new(FakeInbox::new());

    let srv = spawn_server_with_factory_ports(
        test_config(&root, token),
        FactoryPorts {
            github: gh.clone(),
            af: af.clone(),
            clock: clock.clone(),
            inbox: inbox.clone(),
        },
        FactoryLoopConfig {
            pass_interval: Duration::from_secs(60),
            intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
            viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
            spawn_background_tasks: true,
        },
    )
    .await
    .expect("spawn server");

    let pid = setup_autonomous_project(&srv, token, &repo, Some(("acme", "demo"))).await;

    let (st, admitted) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/admit"),
        Some(json!({
            "workKey": "issue:55",
            "stage": "queued",
            "title": "Background wake test"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{admitted}");
    let item_id = admitted["id"].as_str().expect("item id").to_string();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut observed_building = false;
    let mut observed_start_call = false;
    while tokio::time::Instant::now() < deadline {
        let (st, snap) = http_req(
            srv.port(),
            token,
            Method::GET,
            &format!("/api/projects/{pid}/factory"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        if let Some(found) = snap["items"]
            .as_array()
            .and_then(|arr| arr.iter().find(|i| i["id"] == item_id))
            && found["stage"] == "building"
        {
            observed_building = true;
        }
        observed_start_call = af.calls().iter().any(|c| {
            matches!(
                c,
                AfCallRecord::Start {
                    project_id,
                    request,
                } if project_id == &pid
                    && request.origin == "issue:55"
                    && request.title == "Background wake test"
            )
        });
        if observed_building && observed_start_call {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        observed_building,
        "background FactorySupervisor must wake on POST /factory/admit and start building"
    );
    assert!(
        observed_start_call,
        "expected FakeAf::start for issue:55, calls={:?}",
        af.calls()
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn parse_admit_work_key_handles_multibyte_utf8_and_canonicalizes_repo_slugs() {
    let project_repo = RepoRef::parse("acme/demo").expect("repo ref");

    for raw in ["task:한글", "fix:한글", "할 일 추가", "#버그수정"] {
        let parsed = parse_admit_work_key(raw, Some(&project_repo), "item-utf8-1")
            .expect("multibyte workKey must not panic or fail");
        assert_eq!(parsed.canonical_work_key, raw);
        assert_eq!(parsed.repo, "local");
        assert!(!parsed.is_issue);
    }

    let bad_utf8_issue = parse_admit_work_key("issue:한글", Some(&project_repo), "item-utf8-2")
        .expect_err("issue:한글 must fail closed");
    assert_eq!(bad_utf8_issue.0, "invalid_work_key");

    let upper_issue = parse_admit_work_key("ISSUE:42", Some(&project_repo), "item-42")
        .expect("case-insensitive ISSUE: prefix");
    assert_eq!(upper_issue.canonical_work_key, "issue:acme/demo#42");
    assert_eq!(upper_issue.repo, "acme/demo");
    assert_eq!(upper_issue.number, 42);
    assert!(upper_issue.is_issue);

    let mixed_case_repo =
        parse_admit_work_key("issue:Acme/Demo#108", Some(&project_repo), "item-108")
            .expect("matching repo casing must canonicalize to project repo");
    assert_eq!(mixed_case_repo.canonical_work_key, "issue:acme/demo#108");
    assert_eq!(mixed_case_repo.repo, "acme/demo");
    assert_eq!(mixed_case_repo.number, 108);
    assert!(mixed_case_repo.is_issue);

    let foreign_repo =
        parse_admit_work_key("issue:other/repo#42", Some(&project_repo), "item-foreign")
            .expect_err("mismatched repo slug must be rejected when project_repo is configured");
    assert_eq!(foreign_repo.0, "invalid_work_key");

    let local_mixed_case = parse_admit_work_key("issue:Acme/Demo#108", None, "item-local-108")
        .expect("repo slug without project_repo must lowercase");
    assert_eq!(local_mixed_case.canonical_work_key, "issue:acme/demo#108");
    assert_eq!(local_mixed_case.repo, "acme/demo");
    assert!(local_mixed_case.is_issue);
}

#[tokio::test]
async fn manual_admit_handles_utf8_work_keys_and_repo_slug_collisions_over_http() {
    let root = unique_temp_dir("utf8-repo-slug");
    let gh_repo_dir = root.join("repo-gh");
    let local_repo_dir = root.join("repo-local");
    fs::create_dir_all(gh_repo_dir.join(".git")).expect("mkdir gh git");
    fs::create_dir_all(local_repo_dir.join(".git")).expect("mkdir local git");
    let token = "admit-utf8-slug-token-0123456789";

    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af = Arc::new(FakeAf::new());
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let inbox = Arc::new(FakeInbox::new());

    let srv = spawn_server_with_factory_ports(
        test_config(&root, token),
        FactoryPorts {
            github: gh.clone(),
            af: af.clone(),
            clock: clock.clone(),
            inbox: inbox.clone(),
        },
        FactoryLoopConfig {
            pass_interval: Duration::from_secs(60),
            intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
            viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
            spawn_background_tasks: false,
        },
    )
    .await
    .expect("spawn server");

    let gh_pid = setup_autonomous_project(&srv, token, &gh_repo_dir, Some(("acme", "demo"))).await;
    let gh_path = format!("/api/projects/{gh_pid}/factory/admit");

    for raw_key in ["task:한글", "fix:한글", "할 일 추가", "#버그수정"] {
        let (st, created) = http_req(
            srv.port(),
            token,
            Method::POST,
            &gh_path,
            Some(json!({ "workKey": raw_key, "stage": "queued" })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "workKey={raw_key} resp={created}");
        assert_eq!(created["workKey"], raw_key);
        assert_eq!(created["stage"], "queued");
    }

    let (st, utf8_bad_issue) = http_req(
        srv.port(),
        token,
        Method::POST,
        &gh_path,
        Some(json!({ "workKey": "issue:한글" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{utf8_bad_issue}");
    assert_eq!(utf8_bad_issue["error"]["code"], "invalid_work_key");

    let (st, foreign_resp) = http_req(
        srv.port(),
        token,
        Method::POST,
        &gh_path,
        Some(json!({ "workKey": "issue:other/repo#42" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{foreign_resp}");
    assert_eq!(foreign_resp["error"]["code"], "invalid_work_key");

    let (st, created_mixed) = http_req(
        srv.port(),
        token,
        Method::POST,
        &gh_path,
        Some(json!({ "workKey": "issue:Acme/Demo#201", "title": "Mixed case admit" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_mixed}");
    assert_eq!(created_mixed["workKey"], "issue:acme/demo#201");

    let (st, dup_lower) = http_req(
        srv.port(),
        token,
        Method::POST,
        &gh_path,
        Some(json!({ "workKey": "issue:acme/demo#201" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup_lower}");
    assert_eq!(dup_lower["error"]["code"], "factory_item_work_key_exists");

    let (st, dup_upper) = http_req(
        srv.port(),
        token,
        Method::POST,
        &gh_path,
        Some(json!({ "workKey": "issue:ACME/DEMO#201" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup_upper}");
    assert_eq!(dup_upper["error"]["code"], "factory_item_work_key_exists");

    let repo_ref = RepoRef::parse("acme/demo").expect("repo ref");
    gh.upsert_issue(
        &repo_ref,
        IssueSnapshot {
            number: 108,
            title: "Ignored issue mixed case".to_string(),
            body: "Untrusted body".to_string(),
            author: "outsider".to_string(),
            labels: vec!["bug".to_string()],
            state: IssueState::Open,
            created_at: 1_764_892_810,
            updated_at: 1_764_892_810,
            url: "https://github.com/acme/demo/issues/108".to_string(),
        },
    );
    let sup = srv.factory_supervisor().expect("sup");
    let intake = sup
        .run_pass(&gh_pid, PassTrigger::Tick)
        .await
        .expect("intake pass");
    assert_eq!(intake.intaken_ignored, 1);

    let (st, promoted) = http_req(
        srv.port(),
        token,
        Method::POST,
        &gh_path,
        Some(json!({ "workKey": "issue:Acme/Demo#108" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{promoted}");
    assert_eq!(promoted["stage"], "queued");
    assert_eq!(promoted["workKey"], "issue:acme/demo#108");
    assert_eq!(promoted["item"]["trust"], "admitted");

    let local_pid = setup_autonomous_project(&srv, token, &local_repo_dir, None).await;
    let local_path = format!("/api/projects/{local_pid}/factory/admit");

    let (st, local_created) = http_req(
        srv.port(),
        token,
        Method::POST,
        &local_path,
        Some(json!({ "workKey": "issue:Acme/Demo#301" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{local_created}");
    assert_eq!(local_created["workKey"], "issue:acme/demo#301");

    let (st, local_dup) = http_req(
        srv.port(),
        token,
        Method::POST,
        &local_path,
        Some(json!({ "workKey": "issue:acme/demo#301" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{local_dup}");
    assert_eq!(local_dup["error"]["code"], "factory_item_work_key_exists");

    let (st, origin_collision) = http_req(
        srv.port(),
        token,
        Method::POST,
        &local_path,
        Some(json!({ "workKey": "issue:other/repo#301" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{origin_collision}");
    assert_eq!(
        origin_collision["error"]["code"],
        "factory_item_origin_exists"
    );

    let (st, bare_issue) = http_req(
        srv.port(),
        token,
        Method::POST,
        &local_path,
        Some(json!({ "workKey": "issue:42" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bare_issue}");
    assert_eq!(bare_issue["workKey"], "issue:42");

    let (st, bare_origin_collision) = http_req(
        srv.port(),
        token,
        Method::POST,
        &local_path,
        Some(json!({ "workKey": "issue:acme/demo#42" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{bare_origin_collision}");
    assert_eq!(
        bare_origin_collision["error"]["code"],
        "factory_item_origin_exists"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

fn start_requests(af: &FakeAf, pid: &str) -> Vec<af_desk_server::factory::ports::StartRequest> {
    af.calls()
        .into_iter()
        .filter_map(|c| match c {
            AfCallRecord::Start {
                project_id,
                request,
            } if project_id == pid => Some(*request),
            _ => None,
        })
        .collect()
}

async fn spawn_admit_server(
    root: &Path,
    token: &str,
) -> (RunningServer, Arc<FakeAf>, Arc<FakeGithub>) {
    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af = Arc::new(FakeAf::new());
    let srv = spawn_server_with_factory_ports(
        test_config(root, token),
        FactoryPorts {
            github: gh.clone(),
            af: af.clone(),
            clock: Arc::new(FakeClock::new(1_764_892_800)),
            inbox: Arc::new(FakeInbox::new()),
        },
        FactoryLoopConfig {
            pass_interval: Duration::from_secs(60),
            intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
            viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
            spawn_background_tasks: false,
        },
    )
    .await
    .expect("spawn server");
    (srv, af, gh)
}

async fn set_mode(srv: &RunningServer, token: &str, pid: &str, mode: &str) {
    let body = if mode == "manual" {
        json!({ "mode": "manual" })
    } else {
        json!({ "mode": mode, "limits": { "dailyBudgetUsd": 20.0 } })
    };
    let (st, resp) = http_req(
        srv.port(),
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resp}");
}

#[tokio::test]
async fn manual_admit_is_consumed_once_across_stop_manual_and_auto_modes_with_protected_paths() {
    let root = unique_temp_dir("once-protected");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    let token = "admit-once-token-0123456789abcdef";
    let (srv, af, _gh) = spawn_admit_server(&root, token).await;
    let pid = setup_autonomous_project(&srv, token, &repo, Some(("acme", "demo"))).await;
    let admit_path = format!("/api/projects/{pid}/factory/admit");
    let sup = srv.factory_supervisor().expect("factory supervisor");

    let (st, vision) = http_req(
        srv.port(),
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/vision"),
        Some(json!({
            "vision": "# Goals\n- Ship admitted work safely\n\n# Protected Paths\n- billing/**\n- `auth/**`\n"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{vision}");

    let (st, killed) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/kill-switch"),
        Some(json!({ "active": true, "mode": "now" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{killed}");
    let (st, stopped_admit) = http_req(
        srv.port(),
        token,
        Method::POST,
        &admit_path,
        Some(json!({ "workKey": "issue:51", "stage": "queued", "title": "Stop mode admit" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stopped_admit}");
    assert_eq!(stopped_admit["error"]["code"], "project_kill_switch_active");
    assert!(
        srv.state()
            .db
            .as_ref()
            .expect("db")
            .list_factory_item_states(&pid)
            .expect("list")
            .is_empty(),
        "stopped factory must not persist a manual admission"
    );
    let (st, resumed) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/resume"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{resumed}");

    set_mode(&srv, token, &pid, "manual").await;
    let (st, admitted) = http_req(
        srv.port(),
        token,
        Method::POST,
        &admit_path,
        Some(json!({ "workKey": "issue:51", "stage": "queued", "title": "Manual mode admit" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{admitted}");
    let item_id = admitted["id"].as_str().expect("item id").to_string();

    let manual_pass = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("manual pass");
    assert_eq!(manual_pass.builds_started, 0, "{manual_pass:?}");
    assert!(start_requests(&af, &pid).is_empty());

    let (st, dup) = http_req(
        srv.port(),
        token,
        Method::POST,
        &admit_path,
        Some(json!({ "workKey": "issue:51", "stage": "queued" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup}");
    assert_eq!(dup["error"]["code"], "factory_item_work_key_exists");

    set_mode(&srv, token, &pid, "software_factory").await;
    let auto_pass = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("auto pass");
    assert_eq!(auto_pass.builds_started, 1, "{auto_pass:?}");
    let starts = start_requests(&af, &pid);
    assert_eq!(starts.len(), 1, "{starts:?}");
    let start = &starts[0];
    assert_eq!(start.origin, "issue:51");
    assert_eq!(
        start.protected_paths,
        vec![
            ".agent-flow/**",
            ".github/**",
            "LICENSE*",
            ".agent-flow/VISION.md",
            "billing/**",
            "auth/**",
        ]
    );

    let row = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .get_factory_item_state(&pid, &item_id)
        .expect("get state")
        .expect("state row");
    assert_eq!(row.state.stage(), ItemStage::Building);
    let run_id = match &row.state.data {
        StageData::Building { run: Some(run), .. } => run.as_str().to_string(),
        other => panic!("expected attached building run, got {other:?}"),
    };
    af.set_board(
        &pid,
        Ok(BoardSnapshot {
            runs: vec![BoardRunEntry {
                provider: None,
                run: RunId::new(run_id),
                origin: Some("issue:51".to_string()),
                request_id: Some(start.request_id.clone()),
                desired: BoardRunDesired::Live,
                waiting: WaitingKind::None,
                card_state: "IMPLEMENTING".to_string(),
                done_sha: DoneSha::Unknown,
            }],
            ..BoardSnapshot::default()
        }),
    );

    let (st, dup_after_start) = http_req(
        srv.port(),
        token,
        Method::POST,
        &admit_path,
        Some(json!({ "id": item_id, "stage": "queued" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup_after_start}");
    assert_eq!(
        dup_after_start["error"]["code"],
        "invalid_factory_transition"
    );

    set_mode(&srv, token, &pid, "manual").await;
    let _ = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("manual again");
    set_mode(&srv, token, &pid, "software_factory").await;
    for _ in 0..2 {
        let _ = sup
            .run_pass(&pid, PassTrigger::Tick)
            .await
            .expect("repeat pass");
    }
    assert_eq!(
        start_requests(&af, &pid).len(),
        1,
        "manual admission must be consumed exactly once across mode changes"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn invalid_vision_protected_rule_blocks_start_until_fixed_then_starts_once() {
    let root = unique_temp_dir("invalid-protected");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    let token = "admit-invalid-token-0123456789abcd";
    let (srv, af, _gh) = spawn_admit_server(&root, token).await;
    let pid = setup_autonomous_project(&srv, token, &repo, None).await;
    let sup = srv.factory_supervisor().expect("factory supervisor");

    let (st, admitted) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/admit"),
        Some(json!({ "workKey": "task:protected-check", "stage": "queued", "title": "Guarded task" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{admitted}");

    let vision_file = repo.join(".agent-flow/VISION.md");
    fs::write(
        &vision_file,
        "# Goals\n- x\n\n# Protected Paths\n- ../escape/**\n",
    )
    .expect("write invalid vision");
    let blocked = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("blocked pass");
    assert_eq!(blocked.builds_started, 0, "{blocked:?}");
    assert!(
        start_requests(&af, &pid).is_empty(),
        "invalid protected rules must fail closed before af start"
    );
    let still_queued = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .list_factory_item_states(&pid)
        .expect("list");
    assert_eq!(still_queued.len(), 1);
    assert_eq!(still_queued[0].state.stage(), ItemStage::Queued);

    fs::write(
        &vision_file,
        "# Goals\n- x\n\n# Protected Paths\n- secrets/**\n",
    )
    .expect("write fixed vision");
    let fixed = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("fixed pass");
    assert_eq!(fixed.builds_started, 1, "{fixed:?}");
    let starts = start_requests(&af, &pid);
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert!(
        starts[0]
            .protected_paths
            .contains(&"secrets/**".to_string())
    );
    assert!(!starts[0].protected_paths.iter().any(|p| p.contains("..")));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
