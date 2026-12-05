#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::boot_hold::StartupStep;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::factory::loop_task::{
    DEFAULT_INTAKE_INTERVAL_SECS, DEFAULT_VIEWER_LOGIN_TTL_SECS, FactoryLoopConfig, FactoryPorts,
    FactorySupervisor, FactoryWorkerStatus, PassTrigger,
};
use af_desk_server::factory::ports::{
    FakeAf, FakeClock, FakeGithub, FakeInbox, GithubCall, IssueSnapshot, IssueState, RepoRef,
};
use af_desk_server::routes_wave0::HostRuntimeState;
use af_desk_server::server::{RunningServer, spawn_server, spawn_server_with_factory_ports};
use af_factory_core::{LoopPhase, StopReason, Timestamp};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::watch;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("af-factory-loop-e2e-{label}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn test_config(root: &Path, token: &str, host_mode: HostMode) -> Config {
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
        instance_id: "factory-e2e".to_string(),
        headless_host: host_mode == HostMode::BootHold,
        host_mode,
        resume_cmd: None,
        attach_port: None,
    }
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

fn issue(number: u64, author: &str, title: &str, created_at: Timestamp) -> IssueSnapshot {
    IssueSnapshot {
        number,
        title: title.to_string(),
        body: format!("Issue body for #{number}"),
        author: author.to_string(),
        labels: vec!["bug".to_string()],
        state: IssueState::Open,
        created_at,
        updated_at: created_at,
        url: format!("https://github.com/acme/demo/issues/{number}"),
    }
}

async fn setup_factory_project(
    srv: &RunningServer,
    token: &str,
    repo: &Path,
    limits: Value,
) -> String {
    let port = srv.port();
    let (st, created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Demo Factory",
            "path": repo,
            "kind": "github",
            "github": { "owner": "acme", "repo": "demo" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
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
        Some(json!({ "vision": "# Goals\n- Safe intake only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, sf) = http_req(
        port,
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "software_factory", "limits": limits })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sf["mode"], "software_factory");
    pid
}

#[tokio::test]
async fn intake_t7_untrusted_author_ignored_until_admitted_and_trusted_queued() {
    let root = unique_temp_dir("t7");
    let repo_dir = root.join("repo");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let token = "factory-e2e-t7-token-0123456789ab";

    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af = Arc::new(FakeAf::new());
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let inbox = Arc::new(FakeInbox::new());
    let repo_ref = RepoRef::parse("acme/demo").expect("repo ref");

    gh.upsert_issue(
        &repo_ref,
        issue(101, "maintainer", "Fix parser crash", 1_764_892_810),
    );
    gh.upsert_issue(
        &repo_ref,
        issue(102, "teammate", "Add retry metric", 1_764_892_820),
    );
    gh.upsert_issue(
        &repo_ref,
        issue(103, "stranger", "External request", 1_764_892_830),
    );

    let srv = spawn_server_with_factory_ports(
        test_config(&root, token, HostMode::Normal),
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

    let pid = setup_factory_project(
        &srv,
        token,
        &repo_dir,
        json!({ "dailyBudgetUsd": 20.0, "trustedAuthors": ["teammate"] }),
    )
    .await;

    let sup = srv.factory_supervisor().expect("factory supervisor");
    let report = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("intake pass");
    assert_eq!(report.intaken_queued, 2);
    assert_eq!(report.intaken_ignored, 1);
    assert_eq!(report.worker, FactoryWorkerStatus::build_disabled());
    assert!(af.calls().is_empty());

    let (st, state) = http_req(
        srv.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(state["worker"]["attached"], false);
    assert_eq!(state["worker"]["reason"], "build_disabled");

    let items = state["items"].as_array().expect("items");
    assert_eq!(items.len(), 3);

    let i101 = items
        .iter()
        .find(|i| i["workKey"] == "issue:acme/demo#101")
        .expect("issue 101");
    assert_eq!(i101["stage"], "queued");
    assert_eq!(i101["item"]["trust"], "trusted");
    assert_eq!(i101["item"]["title"], "Fix parser crash");

    let i102 = items
        .iter()
        .find(|i| i["workKey"] == "issue:acme/demo#102")
        .expect("issue 102");
    assert_eq!(i102["stage"], "queued");
    assert_eq!(i102["item"]["trust"], "trusted");

    let i103 = items
        .iter()
        .find(|i| i["workKey"] == "issue:acme/demo#103")
        .expect("issue 103");
    assert_eq!(i103["stage"], "ignored");
    assert_eq!(i103["item"]["trust"], Value::Null);
    let ignored_id = i103["id"].as_str().expect("ignored id").to_string();

    let (st, admitted) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/admit"),
        Some(json!({ "itemId": ignored_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(admitted["stage"], "queued");
    assert_eq!(admitted["item"]["trust"], "admitted");
    assert_eq!(admitted["rev"], 2);

    let (st, repeat_admit) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/admit"),
        Some(json!({ "itemId": ignored_id })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(repeat_admit["error"]["code"], "invalid_factory_transition");

    let (st, after_admit) = http_req(
        srv.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let updated_103 = after_admit["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["workKey"] == "issue:acme/demo#103")
        .expect("updated 103");
    assert_eq!(updated_103["stage"], "queued");
    assert_eq!(updated_103["item"]["trust"], "admitted");
    assert!(af.calls().is_empty());

    let db_events = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .list_factory_item_events(&pid, &ignored_id)
        .expect("events");
    let event_types: Vec<&str> = db_events
        .iter()
        .filter_map(|(_, ev, _)| ev["type"].as_str())
        .collect();
    assert_eq!(event_types, vec!["issue_seen", "admitted"]);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn intake_t8_duplicate_issue_and_title_edit_keeps_single_item() {
    let root = unique_temp_dir("t8");
    let repo_dir = root.join("repo");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let token = "factory-e2e-t8-token-0123456789ab";

    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af = Arc::new(FakeAf::new());
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let inbox = Arc::new(FakeInbox::new());
    let repo_ref = RepoRef::parse("acme/demo").expect("repo ref");

    gh.upsert_issue(
        &repo_ref,
        issue(201, "maintainer", "Original bug title", 1_764_892_810),
    );

    let srv = spawn_server_with_factory_ports(
        test_config(&root, token, HostMode::Normal),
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

    let pid =
        setup_factory_project(&srv, token, &repo_dir, json!({ "dailyBudgetUsd": 20.0 })).await;
    let sup = srv.factory_supervisor().expect("supervisor");

    let pass1 = sup.run_pass(&pid, PassTrigger::Tick).await.expect("pass 1");
    assert_eq!(pass1.intaken_queued, 1);
    assert_eq!(pass1.duplicates_skipped, 0);

    let mut edited = issue(201, "maintainer", "Edited bug title v2", 1_764_892_810);
    edited.updated_at = 1_764_893_150;
    gh.upsert_issue(&repo_ref, edited);
    clock.advance(400);

    let pass2 = sup
        .run_pass(&pid, PassTrigger::Scheduled)
        .await
        .expect("pass 2");
    assert_eq!(pass2.intaken_queued, 0);
    assert_eq!(pass2.intaken_ignored, 0);
    assert_eq!(pass2.duplicates_skipped, 1);
    assert!(af.calls().is_empty());

    let (st, state) = http_req(
        srv.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let items = state["items"].as_array().expect("items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["workKey"], "issue:acme/demo#201");
    assert_eq!(items[0]["stage"], "queued");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn intake_t11_boot_hold_and_estop_stop_at_gatekeeper_with_zero_port_calls() {
    let root = unique_temp_dir("t11");
    let repo_dir = root.join("repo");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let token = "factory-e2e-t11-token-0123456789a";

    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af = Arc::new(FakeAf::new());
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let inbox = Arc::new(FakeInbox::new());
    let repo_ref = RepoRef::parse("acme/demo").expect("repo ref");
    gh.upsert_issue(
        &repo_ref,
        issue(
            301,
            "maintainer",
            "Should not intake under gate",
            1_764_892_810,
        ),
    );

    let normal_srv = spawn_server_with_factory_ports(
        test_config(&root, token, HostMode::Normal),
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
    .expect("spawn normal server");
    assert!(
        normal_srv
            .executed_startup_steps()
            .contains(&StartupStep::SpawnFactoryLoop)
    );

    let pid = setup_factory_project(
        &normal_srv,
        token,
        &repo_dir,
        json!({ "dailyBudgetUsd": 20.0 }),
    )
    .await;

    let (st, estop_resp) = http_req(
        normal_srv.port(),
        token,
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(estop_resp["estop"], true);

    let sup = normal_srv.factory_supervisor().expect("supervisor");
    let estop_pass = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("estop pass");
    assert_eq!(estop_pass.phase, LoopPhase::Stopped);
    assert_eq!(estop_pass.stop_reason, Some(StopReason::Estop));
    assert!(gh.calls().is_empty());
    assert!(af.calls().is_empty());

    let (st, state) = http_req(
        normal_srv.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(state["loop"]["state"], "stopped");
    assert_eq!(state["loop"]["loop"]["reason"], "estop");
    assert!(state["items"].as_array().expect("items").is_empty());

    let (st, _) = http_req(
        normal_srv.port(),
        token,
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    normal_srv.shutdown().await;

    let hold_srv = spawn_server(test_config(&root, token, HostMode::BootHold), None)
        .await
        .expect("spawn boot-hold server");
    assert!(
        !hold_srv
            .executed_startup_steps()
            .contains(&StartupStep::SpawnFactoryLoop)
    );
    assert!(hold_srv.factory_supervisor().is_none());

    let (st, hold_state) = http_req(
        hold_srv.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        hold_state["worker"],
        json!({ "attached": false, "reason": "no_autonomous_worker_attached" })
    );
    hold_srv.shutdown().await;

    let db = Arc::new(
        DeskDb::open(
            &root.join("data/agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("reopen db"),
    );
    let host_state = HostRuntimeState::new(HostMode::BootHold);
    let realtime = Arc::new(Batch4State::default());
    let (_tx, rx) = watch::channel(false);
    let hold_sup = FactorySupervisor::new(
        db,
        root.join("data"),
        host_state.mode_handle(),
        realtime,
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
        rx,
    );
    let bh_pass = hold_sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("boot-hold pass");
    assert_eq!(bh_pass.phase, LoopPhase::Stopped);
    assert_eq!(bh_pass.stop_reason, Some(StopReason::BootHold));
    assert!(gh.calls().is_empty());
    assert!(af.calls().is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn intake_h5_gh_unauthenticated_reports_worker_reason_without_intake() {
    let root = unique_temp_dir("h5");
    let repo_dir = root.join("repo");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let token = "factory-e2e-h5-token-0123456789ab";

    let gh = Arc::new(FakeGithub::unauthenticated(
        "not logged into any GitHub hosts. Run gh auth login",
    ));
    let af = Arc::new(FakeAf::new());
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let inbox = Arc::new(FakeInbox::new());
    let repo_ref = RepoRef::parse("acme/demo").expect("repo ref");
    gh.upsert_issue(
        &repo_ref,
        issue(401, "maintainer", "Blocked until gh auth", 1_764_892_810),
    );

    let srv = spawn_server_with_factory_ports(
        test_config(&root, token, HostMode::Normal),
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

    let pid =
        setup_factory_project(&srv, token, &repo_dir, json!({ "dailyBudgetUsd": 20.0 })).await;
    let sup = srv.factory_supervisor().expect("supervisor");

    let pass1 = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("unauth pass");
    assert_eq!(pass1.worker, FactoryWorkerStatus::gh_unauthenticated());
    assert_eq!(pass1.intaken_queued, 0);
    assert_eq!(gh.calls(), vec![GithubCall::ViewerLogin]);
    assert!(af.calls().is_empty());

    let (st, unauth_state) = http_req(
        srv.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        unauth_state["worker"],
        json!({ "attached": false, "reason": "gh_unauthenticated" })
    );
    assert!(unauth_state["items"].as_array().expect("items").is_empty());

    let (st, tick_resp) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/tick"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(tick_resp["worker"]["reason"], "gh_unauthenticated");

    gh.set_viewer_login(Ok("maintainer".to_string()));
    let pass2 = sup
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("auth recovered pass");
    assert_eq!(pass2.worker, FactoryWorkerStatus::build_disabled());
    assert_eq!(pass2.intaken_queued, 1);
    assert!(af.calls().is_empty());

    let (st, recovered_state) = http_req(
        srv.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        recovered_state["worker"],
        json!({ "attached": false, "reason": "build_disabled" })
    );
    assert_eq!(recovered_state["items"].as_array().expect("items").len(), 1);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn intake_steps_3_4_8_10_batch_limit_new_day_digest_and_closed_issue_cleanup() {
    let root = unique_temp_dir("steps-3-4-8-10");
    let repo_dir = root.join("repo");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let token = "factory-e2e-steps-token-012345678";

    let base_ts = 1_764_892_800;
    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af = Arc::new(FakeAf::new());
    let clock = Arc::new(FakeClock::new(base_ts));
    let inbox = Arc::new(FakeInbox::new());
    let repo_ref = RepoRef::parse("acme/demo").expect("repo ref");

    for num in 501..=504 {
        gh.upsert_issue(
            &repo_ref,
            issue(
                num,
                "maintainer",
                &format!("Fix issue #{num}"),
                base_ts + i64::try_from(num).expect("num"),
            ),
        );
    }

    let srv = spawn_server_with_factory_ports(
        test_config(&root, token, HostMode::Normal),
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

    let pid =
        setup_factory_project(&srv, token, &repo_dir, json!({ "dailyBudgetUsd": 20.0 })).await;
    let sup = srv.factory_supervisor().expect("supervisor");
    let mut events_rx = srv.subscribe_realtime_events();

    let p1 = sup.run_pass(&pid, PassTrigger::Tick).await.expect("pass 1");
    assert_eq!(p1.intaken_queued, 3);
    assert!(!p1.rolled_new_day);

    let mut saw_loop_updated = false;
    while let Ok(ev) = events_rx.try_recv() {
        if ev.event_type == "factory.loop.updated" {
            saw_loop_updated = true;
        }
    }
    assert!(saw_loop_updated);

    let mut closed_501 = issue(501, "maintainer", "Fix issue #501", base_ts + 501);
    closed_501.state = IssueState::Closed;
    closed_501.updated_at = base_ts + 90_000;
    gh.upsert_issue(&repo_ref, closed_501);
    clock.advance(90_000);

    let p2 = sup
        .run_pass(&pid, PassTrigger::Scheduled)
        .await
        .expect("pass 2");
    assert!(p2.rolled_new_day);
    assert_eq!(p2.cleanup_events, 1);
    assert_eq!(p2.intaken_queued, 1);
    assert!(af.calls().is_empty());

    let (st, state) = http_req(
        srv.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let items = state["items"].as_array().expect("items");
    assert_eq!(items.len(), 4);
    let i501 = items
        .iter()
        .find(|i| i["workKey"] == "issue:acme/demo#501")
        .expect("501");
    assert_eq!(i501["stage"], "rejected");
    assert_eq!(state["digests"].as_array().expect("digests").len(), 1);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn intake_tick_route_wakes_background_supervisor_task() {
    let root = unique_temp_dir("tick-wake");
    let repo_dir = root.join("repo");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let token = "factory-e2e-wake-token-0123456789";

    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af = Arc::new(FakeAf::new());
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let inbox = Arc::new(FakeInbox::new());
    let repo_ref = RepoRef::parse("acme/demo").expect("repo ref");
    gh.upsert_issue(
        &repo_ref,
        issue(601, "maintainer", "Wake intake issue", 1_764_892_810),
    );

    let srv = spawn_server_with_factory_ports(
        test_config(&root, token, HostMode::Normal),
        FactoryPorts {
            github: gh.clone(),
            af: af.clone(),
            clock: clock.clone(),
            inbox: inbox.clone(),
        },
        FactoryLoopConfig {
            pass_interval: Duration::from_secs(300),
            intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
            viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
            spawn_background_tasks: true,
        },
    )
    .await
    .expect("spawn server");

    let pid =
        setup_factory_project(&srv, token, &repo_dir, json!({ "dailyBudgetUsd": 20.0 })).await;

    let (st, tick) = http_req(
        srv.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/tick"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(tick["worker"]["attached"], false);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut found = false;
    let mut final_worker = Value::Null;
    while tokio::time::Instant::now() < deadline {
        let (st, state) = http_req(
            srv.port(),
            token,
            Method::GET,
            &format!("/api/projects/{pid}/factory"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let has_issue = state["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|i| i["workKey"] == "issue:acme/demo#601"));
        if has_issue && state["worker"] == json!({ "attached": false, "reason": "build_disabled" })
        {
            final_worker = state["worker"].clone();
            found = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        found,
        "background supervisor task must intake issue #601 after tick"
    );
    assert_eq!(
        final_worker,
        json!({ "attached": false, "reason": "build_disabled" })
    );
    assert!(af.calls().is_empty());

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn intake_restart_tick_preserves_gh_unauthenticated_and_manual_delete_stops_tasks() {
    let root = unique_temp_dir("restart-lifecycle");
    let repo_dir = root.join("repo");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let token = "factory-e2e-restart-token-0123456";

    let gh1 = Arc::new(FakeGithub::unauthenticated("not logged in"));
    let af1 = Arc::new(FakeAf::new());
    let clock1 = Arc::new(FakeClock::new(1_764_892_800));
    let inbox1 = Arc::new(FakeInbox::new());

    let srv1 = spawn_server_with_factory_ports(
        test_config(&root, token, HostMode::Normal),
        FactoryPorts {
            github: gh1.clone(),
            af: af1.clone(),
            clock: clock1.clone(),
            inbox: inbox1.clone(),
        },
        FactoryLoopConfig {
            pass_interval: Duration::from_secs(60),
            intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
            viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
            spawn_background_tasks: false,
        },
    )
    .await
    .expect("spawn srv1");

    let pid =
        setup_factory_project(&srv1, token, &repo_dir, json!({ "dailyBudgetUsd": 20.0 })).await;
    let sup1 = srv1.factory_supervisor().expect("sup1");
    let pass1 = sup1
        .run_pass(&pid, PassTrigger::Tick)
        .await
        .expect("unauth pass");
    assert_eq!(pass1.worker, FactoryWorkerStatus::gh_unauthenticated());
    srv1.shutdown().await;

    let gh2 = Arc::new(FakeGithub::unauthenticated("still not logged in"));
    let af2 = Arc::new(FakeAf::new());
    let clock2 = Arc::new(FakeClock::new(1_764_892_900));
    let inbox2 = Arc::new(FakeInbox::new());
    let srv2 = spawn_server_with_factory_ports(
        test_config(&root, token, HostMode::Normal),
        FactoryPorts {
            github: gh2.clone(),
            af: af2.clone(),
            clock: clock2.clone(),
            inbox: inbox2.clone(),
        },
        FactoryLoopConfig {
            pass_interval: Duration::from_secs(60),
            intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
            viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
            spawn_background_tasks: false,
        },
    )
    .await
    .expect("spawn srv2");
    let sup2 = srv2.factory_supervisor().expect("sup2");
    assert!(!sup2.has_project_task(&pid));
    assert_eq!(
        sup2.worker_status_for_project(&pid),
        FactoryWorkerStatus::detached()
    );

    let (st, tick_before_pass) = http_req(
        srv2.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/tick"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        tick_before_pass["worker"],
        json!({ "attached": false, "reason": "gh_unauthenticated" })
    );

    let (st, state_after_tick) = http_req(
        srv2.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        state_after_tick["worker"],
        json!({ "attached": false, "reason": "gh_unauthenticated" })
    );

    let (st, _) = http_req(
        srv2.port(),
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "manual" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!sup2.has_project_task(&pid));
    assert_eq!(sup2.active_project_task_count(), 0);

    let (st, manual_tick_err) = http_req(
        srv2.port(),
        token,
        Method::POST,
        &format!("/api/projects/{pid}/factory/tick"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(manual_tick_err["error"]["code"], "factory_loop_not_active");
    assert!(!sup2.has_project_task(&pid));
    assert_eq!(sup2.active_project_task_count(), 0);

    let (st, _) = http_req(
        srv2.port(),
        token,
        Method::PUT,
        &format!("/api/projects/{pid}/autonomy"),
        Some(json!({ "mode": "software_factory" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(sup2.has_project_task(&pid));

    let (st, del) = http_req(
        srv2.port(),
        token,
        Method::DELETE,
        &format!("/api/projects/{pid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del["ok"], true);
    assert!(!sup2.has_project_task(&pid));
    assert_eq!(sup2.active_project_task_count(), 0);

    srv2.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
