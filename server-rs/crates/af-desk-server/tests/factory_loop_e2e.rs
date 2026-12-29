#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::factory::FactoryItemStateRow;
use af_desk_server::boot_hold::StartupStep;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::factory::af_port::AfInvokerPort;
use af_desk_server::factory::deployment_port::DeploymentPort;
use af_desk_server::factory::github_gh::GhCli;
use af_desk_server::factory::loop_task::{
    DEFAULT_INTAKE_INTERVAL_SECS, DEFAULT_VIEWER_LOGIN_TTL_SECS, DbInboxPort, FactoryLoopConfig,
    FactoryPorts, FactorySupervisor, FactoryWorkerStatus, PassReport, PassTrigger,
};
use af_desk_server::factory::ports::{
    AfCallRecord, AfPort, BoardCapacity, BoardPrEntry, BoardRunDesired, BoardRunEntry,
    BoardSnapshot, CostSnapshot, DoneSha, FakeAf, FakeClock, FakeGithub, FakeInbox, GithubCall,
    GithubPort, InboxPort, IssueSnapshot, IssueState, PortError, PortFuture, PrMergeable,
    PrSnapshot, PrState, PublishOutcome, RepoRef, RunId, StartOutcome, StartRequest,
};
use af_desk_server::factory::revert_port::RevertPort;
use af_desk_server::features::af_cli::attach::{AfAttachConfig, AfAttachSupervisor};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::drivers::TestProviderExecEnv;
use af_desk_server::routes_wave0::HostRuntimeState;
use af_desk_server::server::{
    RunningServer, spawn_server, spawn_server_with_factory_ports,
    spawn_server_with_factory_ports_and_db_inbox,
};
use af_factory_core::{
    AbortCause, CiCheckConclusion, CiCheckRun, CiSnapshot, DiffIntegrity, FactoryLimits,
    GateReport, HeldPreviousStage, HeldReason, InboxKind, ItemEvent, ItemStage, ItemState,
    LoopPhase, PrRef, StageData, StopReason, Timestamp, TrustKind, VerifySubstage, WaitingKind,
    WorkType, WorkflowRun,
};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::watch;

const MERGE_SHA: &str = "cccccccccccccccccccccccccccccccccccccccc";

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
        enable_ssh_attach: false,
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
            "github": {
                "owner": "acme",
                "repo": "demo",
                "remoteUrl": "https://github.com/acme/demo.git",
                "defaultBranch": "main"
            }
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
    assert_eq!(report.builds_started, 1);
    assert_eq!(report.worker, FactoryWorkerStatus::attached());

    let (st, state) = http_req(
        srv.port(),
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(state["worker"]["attached"], true);
    assert_eq!(state["worker"]["reason"], "");

    let items = state["items"].as_array().expect("items");
    assert_eq!(items.len(), 3);

    let i101 = items
        .iter()
        .find(|i| i["workKey"] == "issue:acme/demo#101")
        .expect("issue 101");
    assert_eq!(i101["stage"], "building");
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
    assert_eq!(
        af.calls()
            .iter()
            .filter(|c| matches!(
                c,
                af_desk_server::factory::ports::AfCallRecord::Start { .. }
            ))
            .count(),
        1
    );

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
    assert_eq!(
        af.calls()
            .iter()
            .filter(|c| matches!(
                c,
                af_desk_server::factory::ports::AfCallRecord::Start { .. }
            ))
            .count(),
        1
    );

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
    assert_eq!(items[0]["stage"], "building");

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
    assert_eq!(pass2.worker, FactoryWorkerStatus::attached());
    assert_eq!(pass2.intaken_queued, 1);
    assert_eq!(pass2.builds_started, 1);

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
        json!({ "attached": true, "reason": "" })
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

    let mut closed_502 = issue(502, "maintainer", "Fix issue #502", base_ts + 502);
    closed_502.state = IssueState::Closed;
    closed_502.updated_at = base_ts + 90_000;
    gh.upsert_issue(&repo_ref, closed_502);
    clock.advance(90_000);

    let p2 = sup
        .run_pass(&pid, PassTrigger::Scheduled)
        .await
        .expect("pass 2");
    assert!(p2.rolled_new_day);
    assert_eq!(p2.cleanup_events, 1);
    assert_eq!(p2.intaken_queued, 1);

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
    let i502 = items
        .iter()
        .find(|i| i["workKey"] == "issue:acme/demo#502")
        .expect("502");
    assert_eq!(i502["stage"], "rejected");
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
    assert!(tick["worker"]["attached"].is_boolean());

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
        if has_issue && state["worker"] == json!({ "attached": true, "reason": "" }) {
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
    assert_eq!(final_worker, json!({ "attached": true, "reason": "" }));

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

fn s6_loop_cfg() -> FactoryLoopConfig {
    FactoryLoopConfig {
        pass_interval: Duration::from_secs(60),
        intake_interval_secs: DEFAULT_INTAKE_INTERVAL_SECS,
        viewer_login_ttl_secs: DEFAULT_VIEWER_LOGIN_TTL_SECS,
        spawn_background_tasks: false,
    }
}

struct BuildEnvOpts<'a> {
    label: &'a str,
    root: PathBuf,
    gh_port: Arc<dyn GithubPort>,
    gh_fake: Arc<FakeGithub>,
    af_fake: Arc<FakeAf>,
    ports: FactoryPorts,
    clock: Arc<FakeClock>,
    limits: Value,
    use_db_inbox: bool,
}

struct BuildEnv {
    root: PathBuf,
    srv: RunningServer,
    pid: String,
    token: String,
    gh: Arc<FakeGithub>,
    af: Arc<FakeAf>,
    clock: Arc<FakeClock>,
    repo: RepoRef,
}

impl BuildEnv {
    async fn new(label: &str, limits: Value) -> Self {
        let af = Arc::new(FakeAf::new());
        Self::with_af(label, af.clone(), af, limits).await
    }

    async fn with_af(
        label: &str,
        af_port: Arc<dyn af_desk_server::factory::ports::AfPort>,
        af_fake: Arc<FakeAf>,
        limits: Value,
    ) -> Self {
        let root = unique_temp_dir(label);
        let gh = Arc::new(FakeGithub::new("maintainer"));
        let clock = Arc::new(FakeClock::new(1_764_892_800));
        let ports = FactoryPorts {
            github: gh.clone(),
            af: af_port,
            clock: clock.clone(),
            inbox: Arc::new(FakeInbox::new()),
        };
        let opts = BuildEnvOpts {
            label,
            root,
            gh_port: gh.clone(),
            gh_fake: gh,
            af_fake,
            ports,
            clock,
            limits,
            use_db_inbox: false,
        };
        Self::with_opts(opts).await
    }

    async fn new_with_db_inbox(label: &str, limits: Value) -> Self {
        let root = unique_temp_dir(label);
        let gh = Arc::new(FakeGithub::new("maintainer"));
        let af = Arc::new(FakeAf::new());
        let clock = Arc::new(FakeClock::new(1_764_892_800));
        let ports = FactoryPorts {
            github: gh.clone(),
            af: af.clone(),
            clock: clock.clone(),
            inbox: Arc::new(FakeInbox::new()),
        };
        let opts = BuildEnvOpts {
            label,
            root,
            gh_port: gh.clone(),
            gh_fake: gh,
            af_fake: af,
            ports,
            clock,
            limits,
            use_db_inbox: true,
        };
        Self::with_opts(opts).await
    }

    async fn with_opts(opts: BuildEnvOpts<'_>) -> Self {
        let repo_dir = opts.root.join("repo");
        fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
        let token = format!("factory-s6-{}-token-0123456789", opts.label);
        let srv = if opts.use_db_inbox {
            spawn_server_with_factory_ports_and_db_inbox(
                test_config(&opts.root, &token, HostMode::Normal),
                opts.gh_port,
                opts.ports.af,
                opts.ports.clock,
                s6_loop_cfg(),
            )
            .await
            .expect("spawn db inbox")
        } else {
            spawn_server_with_factory_ports(
                test_config(&opts.root, &token, HostMode::Normal),
                opts.ports,
                s6_loop_cfg(),
            )
            .await
            .expect("spawn")
        };
        let pid = setup_factory_project(&srv, &token, &repo_dir, opts.limits).await;
        Self {
            root: opts.root,
            srv,
            pid,
            token,
            gh: opts.gh_fake,
            af: opts.af_fake,
            clock: opts.clock,
            repo: RepoRef::parse("acme/demo").expect("repo"),
        }
    }

    fn db(&self) -> Arc<DeskDb> {
        self.srv.state().db.clone().expect("db")
    }

    async fn pass(&self) -> PassReport {
        self.srv
            .factory_supervisor()
            .expect("sup")
            .run_pass(&self.pid, PassTrigger::Tick)
            .await
            .expect("pass")
    }

    async fn boot_hold_pass(&self) -> PassReport {
        self.fresh_supervisor_pass(HostMode::BootHold).await
    }

    async fn fresh_supervisor_pass(&self, host_mode: HostMode) -> PassReport {
        self.restarted_pass(host_mode, Arc::new(FakeInbox::new()), false)
            .await
    }

    async fn restarted_pass(
        &self,
        host_mode: HostMode,
        inbox: Arc<dyn InboxPort>,
        watch_open: bool,
    ) -> PassReport {
        let (_tx, rx) = watch::channel(false);
        let ports = FactoryPorts {
            github: self.gh.clone(),
            af: self.af.clone(),
            clock: self.clock.clone(),
            inbox,
        };
        let mode = HostRuntimeState::new(host_mode).mode_handle();
        let sup = FactorySupervisor::new(
            self.db(),
            self.root.join("data"),
            mode,
            Arc::new(Batch4State::default()),
            ports,
            s6_loop_cfg(),
            rx,
        );
        sup.set_post_merge_watch_open(watch_open);
        sup.run_pass(&self.pid, PassTrigger::Tick)
            .await
            .expect("fresh supervisor pass")
    }

    async fn post_ok(&self, path: &str, body: Value) -> Value {
        let (st, v) = http_req(self.srv.port(), &self.token, Method::POST, path, Some(body)).await;
        assert_eq!(st, StatusCode::OK, "POST {path} -> {v}");
        v
    }

    fn set_runs(&self, runs: Vec<BoardRunEntry>) {
        self.set_board(runs, vec![]);
    }

    fn set_board(&self, runs: Vec<BoardRunEntry>, prs: Vec<BoardPrEntry>) {
        self.af.set_board(
            &self.pid,
            Ok(BoardSnapshot {
                runs,
                prs,
                ..BoardSnapshot::default()
            }),
        );
    }

    fn set_cap(&self, max_live_runs: u64, counted: u64) {
        self.af.set_board(
            &self.pid,
            Ok(BoardSnapshot {
                capacity: Some(BoardCapacity {
                    max_live_runs,
                    counted,
                }),
                ..BoardSnapshot::default()
            }),
        );
    }

    fn starts(&self) -> Vec<StartRequest> {
        self.af
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                AfCallRecord::Start { request, .. } => Some(*request),
                _ => None,
            })
            .collect()
    }

    fn publishes(&self) -> Vec<RunId> {
        self.af
            .calls()
            .into_iter()
            .filter_map(|c| match c {
                AfCallRecord::Publish { run, .. } => Some(run),
                _ => None,
            })
            .collect()
    }

    fn seed_build(&self, num: u64, req: &str, run: Option<&str>) {
        self.seed(
            num,
            StageData::Building {
                request_id: req.to_string(),
                run: run.map(ToString::to_string),
            },
            req,
        );
    }

    fn seed_pub(&self, num: u64, run: &str, sha: &str) {
        self.seed(
            num,
            StageData::Verifying {
                substage: VerifySubstage::Publish,
                run: run.to_string(),
                done_sha: sha.to_string(),
                pr: None,
                gates: None,
                ci_wait_since: None,
            },
            &format!("req-{num}"),
        );
    }

    fn seed(&self, num: u64, data: StageData, req: &str) {
        let snap = issue(num, "maintainer", &format!("Seeded #{num}"), 1_764_892_810);
        let state = ItemState {
            id: format!("item-{num}"),
            issue: snap.to_issue_ref(&self.repo),
            work_type: Some(WorkType::Bug),
            trust: Some(TrustKind::Trusted),
            last_request_id: Some(req.to_string()),
            protected_touched: false,
            retry_count: 0,
            fix_attempts: 0,
            revise_feedback: None,
            previous_prs: Vec::new(),
            previous_runs: Vec::new(),
            spec_approval: None,
            provider: None,
            post_merge: None,
            data,
        };
        let ev = ItemEvent::IssueSeen {
            trusted: true,
            work_type: WorkType::Bug,
            request_id: Some(req.to_string()),
        };
        self.db()
            .insert_factory_item_from_issue(&self.pid, &state, &ev, "2025-12-05T00:00:00Z")
            .expect("seed");
    }

    fn item(&self, num: u64) -> FactoryItemStateRow {
        let key = format!("issue:acme/demo#{num}");
        self.db()
            .find_factory_item_state_by_work_key(&self.pid, &key)
            .expect("q")
            .expect("exists")
    }

    fn event_types(&self, item_id: &str) -> Vec<String> {
        self.db()
            .list_factory_item_events(&self.pid, item_id)
            .expect("events")
            .into_iter()
            .filter_map(|(_, ev, _)| ev["type"].as_str().map(ToString::to_string))
            .collect()
    }

    async fn finish(self) {
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn board_run(run: &str, num: u64, desired: BoardRunDesired) -> BoardRunEntry {
    let card = match desired {
        BoardRunDesired::Done => "DONE",
        _ => "IDLE",
    };
    BoardRunEntry {
        provider: None,
        run: RunId::new(run),
        origin: Some(format!("issue:{num}")),
        request_id: None,
        desired,
        waiting: WaitingKind::None,
        card_state: card.to_string(),
        done_sha: DoneSha::Unknown,
    }
}

fn live_run(run: &str, num: u64, req: Option<&str>, waiting: WaitingKind) -> BoardRunEntry {
    BoardRunEntry {
        provider: None,
        run: RunId::new(run),
        origin: Some(format!("issue:{num}")),
        request_id: req.map(ToString::to_string),
        desired: BoardRunDesired::Live,
        waiting,
        card_state: "IDLE".to_string(),
        done_sha: DoneSha::Unknown,
    }
}

fn done_run(run: &str, num: u64, done_sha: DoneSha) -> BoardRunEntry {
    BoardRunEntry {
        provider: None,
        run: RunId::new(run),
        origin: Some(format!("issue:{num}")),
        request_id: None,
        desired: BoardRunDesired::Done,
        waiting: WaitingKind::None,
        card_state: "DONE".to_string(),
        done_sha,
    }
}

fn b_pr(run: &str, number: u64, sha: &str) -> BoardPrEntry {
    BoardPrEntry {
        run: RunId::new(run),
        sha: sha.to_string(),
        url: format!("https://github.com/acme/demo/pull/{number}"),
        number,
        merged: false,
    }
}

fn pr_ref(number: u64, sha: &str) -> PrRef {
    PrRef {
        number,
        url: format!("https://github.com/acme/demo/pull/{number}"),
        head_sha: sha.to_string(),
    }
}

#[tokio::test]
async fn build_t1_trusted_issue_starts_verifies_run_done_and_publishes_pr() {
    let (af_off, events_off) = run_build_t1(false).await;
    let (af_on, events_on) = run_build_t1(true).await;
    assert!(!events_off.is_empty());
    assert_eq!(af_on, af_off);
    assert_eq!(events_on, events_off);
}

async fn run_build_t1(completion_checks: bool) -> (Vec<String>, Vec<String>) {
    let root = unique_temp_dir("build-t1");
    let home = root.join("home");
    fs::create_dir_all(&home).expect("mkdir home");
    let (st_file, log_file) = (root.join("mode.txt"), root.join("af.log"));
    let (sha, host_id) = ("a".repeat(40), "0194f3a8-0000-7000-8000-0000000000ab");
    fs::write(&st_file, "empty").expect("state");
    let af_bin = root.join("fake-af-s6.sh");
    let script = format!(
        "#!/bin/sh\nset -eu\n\
         line=$(printf '%s ' \"$@\" | tr '\\n' ' ')\n\
         printf '%s|%s\\n' \"${{AF_HUMAN_SURFACE-unset}}\" \"$line\" >> '{log}'\n\
         case \"$1\" in\n\
           host) printf '{host_id}\\n' ;;\n\
           status)\n\
             if [ \"${{2-}}\" = \"--board\" ]; then\n\
               m=$(cat '{st}')\n\
               if [ \"$m\" = \"live\" ]; then\n\
                 printf '{{\"schema\":\"af-board/1\",\"runs\":[{{\"run\":\"run-s6-701\",\"origin\":\"issue:701\",\"desired\":\"live\",\"waiting\":{{\"kind\":\"none\"}},\"card_state\":\"IDLE\"}}],\"requests\":[],\"prs\":[]}}\\n'\n\
               elif [ \"$m\" = \"done\" ]; then\n\
                 printf '{{\"schema\":\"af-board/1\",\"runs\":[{{\"run\":\"run-s6-701\",\"origin\":\"issue:701\",\"desired\":\"done\",\"waiting\":{{\"kind\":\"none\"}},\"card_state\":\"DONE\"}}],\"requests\":[],\"prs\":[]}}\\n'\n\
               else\n\
                 printf '{{\"schema\":\"af-board/1\",\"runs\":[],\"requests\":[],\"prs\":[]}}\\n'\n\
               fi\n\
             else\n\
               printf '{{\"summary\":{{\"schema\":1,\"run\":\"run-s6-701\",\"outcome\":\"done\",\"sha\":\"{sha}\"}}}}\\n'\n\
             fi ;;\n\
           start) printf 'live' > '{st}'; printf '{{\"run\":\"run-s6-701\"}}\\n' ;;\n\
           publish) printf '{{\"url\":\"https://github.com/acme/demo/pull/77\",\"number\":77,\"sha\":\"{sha}\"}}\\n' ;;\n\
           cost) printf '{{\"format\":\"af-cost/1\",\"currency\":\"USD\",\"by\":\"run\",\"summary\":{{\"calls\":0,\"usd\":0.0,\"known_usd\":0.0,\"usd_missing\":0}},\"calls\":[],\"groups\":[]}}\\n' ;;\n\
           *) exit 99 ;;\n\
         esac\n",
        log = log_file.display(),
        st = st_file.display(),
    );
    fs::write(&af_bin, script).expect("write af");
    fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod");
    let lock = json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } });
    fs::write(home.join("tools.lock.json"), lock.to_string()).expect("lock");

    let af_port = Arc::new(AfInvokerPort::new(home).with_state_root(root.join("af-state")));
    let env = BuildEnv::with_af(
        "build-t1-env",
        af_port,
        Arc::new(FakeAf::new()),
        json!({ "dailyBudgetUsd": 20.0 }),
    )
    .await;
    let config_dir = env.root.join("repo").join(".codeden");
    fs::create_dir_all(&config_dir).expect("config dir");
    let config = json!({ "checks": ["true"] }).to_string();
    fs::write(config_dir.join("project.json"), config).expect("project config");
    if completion_checks {
        env.srv.set_test_completion_checks_enabled(true);
        let (port, path) = (
            env.srv.port(),
            format!("/api/projects/{}/completion-checks", env.pid),
        );
        let (_, seen) = http_req(port, &env.token, Method::GET, &path, None).await;
        let approval = json!({ "enabled": true, "approvedHash": seen["current"]["hash"] });
        let (st, saved) = http_req(port, &env.token, Method::PUT, &path, Some(approval)).await;
        assert_eq!(st, StatusCode::OK, "{saved}");
    }
    env.gh.upsert_issue(
        &env.repo,
        issue(701, "maintainer", "Fix flaky build", 1_764_892_810),
    );

    let p1 = env.pass().await;
    assert_eq!((p1.builds_started, p1.published_prs), (1, 0));
    let req_id = env.item(701).state.last_request_id.clone().expect("req");
    assert_eq!(env.item(701).state.live_build_run(), Some("run-s6-701"));

    let p2 = env.pass().await;
    assert_eq!((p2.runs_completed, p2.published_prs), (0, 0));

    fs::write(&st_file, "done").expect("flip done");
    let p3 = env.pass().await;
    assert_eq!((p3.runs_completed, p3.published_prs), (1, 1));
    assert!(matches!(
        env.item(701).state.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            pr: Some(PrRef { number: 77, .. }),
            ..
        }
    ));

    let raw = fs::read_to_string(&log_file).expect("log");
    let lines: Vec<&str> = raw.lines().collect();
    for line in &lines {
        let (surface, cmd) = line.split_once('|').expect("fmt");
        assert_eq!(surface, "unset");
        let verb = cmd.split_whitespace().next().expect("verb");
        assert!(matches!(
            verb,
            "host" | "status" | "start" | "publish" | "abort" | "cost"
        ));
    }
    let start = lines.iter().find(|l| l.contains("|start ")).expect("start");
    assert!(
        start.contains("--origin issue:701")
            && start.contains(&format!("--request-id {req_id}"))
            && start.contains(&format!("--host {host_id}"))
    );
    let s_idx = lines
        .iter()
        .position(|l| l.contains("|status --run run-s6-701 --summary"))
        .expect("summary");
    let p_idx = lines
        .iter()
        .position(|l| l.contains("|publish "))
        .expect("pub");
    assert!(s_idx < p_idx);

    let chains: i64 = env
        .db()
        .with_conn(|conn| {
            let sql = "SELECT COUNT(*) FROM completion_check_chains";
            Ok(conn.query_row(sql, [], |row| row.get(0))?)
        })
        .expect("chains");
    assert_eq!(chains, 0);
    let af_calls = lines.iter().map(|l| l.replace(&req_id, "<req>")).collect();
    let events = env.event_types(&env.item(701).id);

    env.finish().await;
    let _ = fs::remove_dir_all(&root);
    (af_calls, events)
}

#[tokio::test]
async fn build_i3_unverified_or_live_run_never_advances_or_publishes() {
    let env = BuildEnv::new("build-i3", json!({ "dailyBudgetUsd": 20.0 })).await;
    env.gh.upsert_issue(
        &env.repo,
        issue(702, "maintainer", "Run done gate", 1_764_892_810),
    );
    assert_eq!(env.pass().await.builds_started, 1);
    let run = env
        .item(702)
        .state
        .live_build_run()
        .expect("run")
        .to_string();
    let run_id = RunId::new(&run);

    let has_pub = |af: &FakeAf| {
        af.calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Publish { .. }))
    };
    env.set_runs(vec![board_run(&run, 702, BoardRunDesired::Live)]);
    assert_eq!(env.pass().await.runs_completed, 0);
    assert!(!has_pub(&env.af));

    env.set_runs(vec![board_run(&run, 702, BoardRunDesired::Done)]);
    env.af.set_run_done_sha(&run_id, Ok(DoneSha::Unknown));
    assert_eq!(env.pass().await.runs_completed, 0);
    assert!(!has_pub(&env.af));

    env.af
        .set_run_done_sha(&run_id, Err(PortError::ParseError("bad".to_string())));
    assert_eq!(env.pass().await.runs_completed, 0);
    assert_eq!(env.item(702).state.stage(), ItemStage::Building);
    assert!(!has_pub(&env.af));

    let sha = "b".repeat(40);
    env.af.set_run_done_sha(&run_id, Ok(DoneSha::known(&sha)));
    let pr = PrRef {
        number: 78,
        url: "https://github.com/acme/demo/pull/78".to_string(),
        head_sha: sha,
    };
    env.af
        .set_publish(&run_id, Ok(PublishOutcome::Opened { pr }));
    let p = env.pass().await;
    assert_eq!((p.runs_completed, p.published_prs), (1, 1));
    assert!(has_pub(&env.af));
    assert_eq!(env.item(702).state.stage(), ItemStage::Verifying);
    env.finish().await;
}

#[tokio::test]
async fn build_i6_m07_gate_precedence_and_kill_switch_abort_resume() {
    let env = BuildEnv::new(
        "build-i6",
        json!({ "dailyBudgetUsd": 20.0, "maxConcurrentBuilds": 2 }),
    )
    .await;
    let sha = "f".repeat(40);
    env.seed(
        730,
        StageData::Building {
            request_id: "req-730".to_string(),
            run: Some("run-live".to_string()),
        },
        "req-730",
    );
    let prev = HeldPreviousStage::Building {
        request_id: "req-731".to_string(),
        run: Some("run-held".to_string()),
        run_confirmed_absent: false,
    };
    env.seed(
        731,
        StageData::Held {
            reason: HeldReason::IssueClosed,
            previous: Box::new(prev),
        },
        "req-731",
    );
    env.seed(
        732,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            run: "run-pr".to_string(),
            done_sha: sha.clone(),
            pr: Some(PrRef {
                number: 95,
                url: "https://github.com/acme/demo/pull/95".to_string(),
                head_sha: sha,
            }),
            gates: None,
            ci_wait_since: None,
        },
        "req-732",
    );
    env.set_runs(vec![
        board_run("run-live", 730, BoardRunDesired::Live),
        board_run("run-held", 731, BoardRunDesired::Live),
    ]);

    let ks_rev = env
        .post_ok("/api/factory/kill-switch", json!({ "active": true }))
        .await["revision"]
        .as_u64()
        .expect("rev");
    env.post_ok("/api/bots/estop", json!({ "enabled": true }))
        .await;
    assert_eq!(env.pass().await.stop_reason, Some(StopReason::Estop));
    assert!(env.af.calls().is_empty());
    assert_eq!(
        env.boot_hold_pass().await.stop_reason,
        Some(StopReason::BootHold)
    );
    assert!(env.af.calls().is_empty());

    env.post_ok("/api/bots/estop", json!({ "enabled": false }))
        .await;
    let r_ks = env.pass().await;
    assert_eq!(
        (r_ks.stop_reason, r_ks.aborted_runs),
        (Some(StopReason::GlobalKillSwitch), 2)
    );
    let aborts: Vec<(String, AbortCause)> = env
        .af
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            AfCallRecord::Abort { run, cause, .. } => Some((run.0, cause)),
            _ => None,
        })
        .collect();
    assert_eq!(
        aborts,
        vec![
            ("run-live".to_string(), AbortCause::User),
            ("run-held".to_string(), AbortCause::User),
        ]
    );
    assert!(matches!(
        env.item(730).state.data,
        StageData::Queued {
            resume_required: true,
            ..
        }
    ));
    assert!(
        matches!(env.item(731).state.data, StageData::Held { reason: HeldReason::IssueClosed, ref previous } if matches!(previous.as_ref(), HeldPreviousStage::Building { run: None, run_confirmed_absent: true, .. }))
    );
    assert_eq!(env.item(732).state.stage(), ItemStage::Verifying);

    env.post_ok(
        "/api/factory/kill-switch",
        json!({ "active": false, "expectedRevision": ks_rev }),
    )
    .await;
    env.af.clear_calls();
    env.set_runs(vec![]);
    assert_eq!(env.pass().await.builds_started, 0);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Start { .. }))
    );

    env.post_ok(
        &format!("/api/projects/{}/factory/resume", env.pid),
        json!({}),
    )
    .await;
    assert_eq!(env.pass().await.builds_started, 1);
    let starts: Vec<String> = env
        .af
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            AfCallRecord::Start { request, .. } => Some(request.request_id),
            _ => None,
        })
        .collect();
    assert_eq!(starts.len(), 1);
    assert_ne!(starts[0], "req-730");
    env.finish().await;
}

#[tokio::test]
async fn build_t6_crash_recovery_all_four_points_single_run_single_pr() {
    let lim = json!({ "dailyBudgetUsd": 20.0, "maxConcurrentBuilds": 4, "maxOpenPrs": 4 });
    let env = BuildEnv::new("build-t6", lim).await;
    env.gh.upsert_issue(
        &env.repo,
        issue(703, "maintainer", "Crash point a", 1_764_892_810),
    );
    env.af.enqueue_start(Err(PortError::TimedOut(
        "crash before start accepted".to_string(),
    )));

    let p1 = env.pass().await;
    assert_eq!(p1.builds_started, 0);
    let row_a = env.item(703);
    let StageData::Building {
        request_id: req_a,
        run: None,
    } = row_a.state.data
    else {
        panic!("expected Building(run: None), got {:?}", row_a.state.data);
    };
    assert_eq!(
        env.event_types(&row_a.id),
        vec!["issue_seen", "provider_selected", "start_initiated"]
    );
    assert_eq!(
        (env.starts().len(), env.starts()[0].request_id.as_str()),
        (1, req_a.as_str())
    );
    env.af.clear_calls();

    let (sha_c, sha_d) = ("c".repeat(40), "d".repeat(40));
    env.seed_build(704, "req-t6b", None);
    env.seed_pub(705, "run-t6c", &sha_c);
    env.seed_pub(706, "run-t6d", &sha_d);

    let mut run_b = live_run("run-t6b", 704, Some("req-t6b"), WaitingKind::None);
    run_b.origin = None;
    env.set_board(
        vec![
            run_b,
            done_run("run-t6c", 705, DoneSha::known(&sha_c)),
            done_run("run-t6d", 706, DoneSha::known(&sha_d)),
        ],
        vec![b_pr("run-t6d", 88, &sha_d)],
    );
    env.af.set_publish(
        &RunId::new("run-t6c"),
        Ok(PublishOutcome::Opened {
            pr: pr_ref(87, &sha_c),
        }),
    );

    let rep = env.pass().await;
    assert_eq!(
        (rep.builds_started, rep.published_prs, rep.runs_adopted),
        (1, 1, 2)
    );
    assert_eq!(
        (env.starts().len(), env.starts()[0].request_id.as_str()),
        (1, req_a.as_str())
    );
    assert_eq!(
        env.event_types(&row_a.id),
        vec![
            "issue_seen",
            "provider_selected",
            "start_initiated",
            "start_accepted"
        ]
    );
    assert_eq!(env.publishes(), vec![RunId::new("run-t6c")]);
    assert!(env.item(703).state.live_build_run().is_some());
    assert_eq!(env.item(704).state.live_build_run(), Some("run-t6b"));
    assert_eq!(
        env.item(705).state.attached_pr().map(|p| p.number),
        Some(87)
    );
    assert_eq!(
        env.item(706).state.attached_pr().map(|p| p.number),
        Some(88)
    );
    env.finish().await;
}

#[tokio::test]
async fn build_t6b_wiped_factory_tables_adopt_board_run_by_origin_with_zero_af_start() {
    let lim = json!({ "dailyBudgetUsd": 20.0, "maxConcurrentBuilds": 2, "maxOpenPrs": 2 });
    let env = BuildEnv::new("build-t6b", lim).await;
    for (n, title) in [(710, "Wipe live"), (711, "Wipe done")] {
        let mut s = issue(
            n,
            "maintainer",
            title,
            1_764_892_800 + i64::try_from(n).expect("n"),
        );
        s.labels.push("af-factory".to_string());
        env.gh.upsert_issue(&env.repo, s);
    }
    let p1 = env.pass().await;
    assert_eq!(p1.builds_started, 2);
    let sql = "DELETE FROM factory_review_gate_reports; DELETE FROM factory_item_events; DELETE FROM factory_items; DELETE FROM factory_loops;";
    env.db()
        .with_conn(|c| c.execute_batch(sql).map_err(Into::into))
        .expect("wipe");
    env.af.clear_calls();
    let sha = "e".repeat(40);
    env.set_board(
        vec![
            live_run("run-live-710", 710, None, WaitingKind::None),
            done_run("run-done-711", 711, DoneSha::known(&sha)),
        ],
        vec![b_pr("run-done-711", 91, &sha)],
    );

    let rep = env.pass().await;
    assert_eq!(
        (
            rep.builds_started,
            rep.published_prs,
            rep.runs_adopted,
            rep.runs_completed
        ),
        (0, 0, 3, 1)
    );
    assert!(env.starts().is_empty() && env.publishes().is_empty());
    assert_eq!(env.item(710).state.live_build_run(), Some("run-live-710"));
    assert_eq!(
        env.item(711).state.attached_pr().map(|p| p.number),
        Some(91)
    );
    env.finish().await;
}

#[tokio::test]
async fn build_t12_transient_refusal_and_board_capacity_keep_queued_reusing_request_id() {
    let env = BuildEnv::new(
        "build-t12",
        json!({ "dailyBudgetUsd": 20.0, "maxConcurrentBuilds": 2 }),
    )
    .await;
    env.gh.upsert_issue(
        &env.repo,
        issue(712, "maintainer", "Transient", 1_764_892_810),
    );
    env.af.enqueue_start(Ok(StartOutcome::Transient {
        code: "at_capacity".to_string(),
    }));

    assert_eq!(env.pass().await.builds_started, 0);
    let q = env.item(712);
    assert_eq!(q.state.stage(), ItemStage::Queued);
    assert_eq!(
        env.event_types(&q.id),
        vec![
            "issue_seen",
            "provider_selected",
            "start_initiated",
            "start_deferred"
        ]
    );
    let req1 = q.state.last_request_id.clone().expect("req1");
    let (_, st) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory", env.pid),
        None,
    )
    .await;
    assert_eq!(st["loop"]["loop"]["consecutiveFailures"], 0);

    assert_eq!(env.pass().await.builds_started, 1);
    let starts = env.starts();
    assert_eq!(
        (
            starts.len(),
            starts[0].request_id.as_str(),
            starts[1].request_id.as_str()
        ),
        (2, req1.as_str(), req1.as_str())
    );

    env.gh
        .upsert_issue(&env.repo, issue(713, "maintainer", "Cap", 1_764_892_820));
    env.set_cap(1, 1);
    assert_eq!(env.pass().await.builds_started, 0);
    assert_eq!(env.item(713).state.stage(), ItemStage::Queued);
    assert_eq!(env.starts().len(), 2);

    env.set_cap(0, 5);
    assert_eq!(env.pass().await.builds_started, 1);
    assert_eq!(env.item(713).state.stage(), ItemStage::Building);
    assert_eq!(env.starts().len(), 3);
    assert_eq!(env.starts()[2].origin, "issue:713");
    env.finish().await;
}

#[tokio::test]
async fn build_t13_human_aborted_run_never_auto_retries_until_explicit_retry() {
    let env = BuildEnv::new("build-t13", json!({ "dailyBudgetUsd": 20.0 })).await;
    env.gh
        .upsert_issue(&env.repo, issue(720, "maintainer", "Abort", 1_764_892_810));
    assert_eq!(env.pass().await.builds_started, 1);
    let row1 = env.item(720);
    let req1 = row1.state.last_request_id.clone().expect("req1");
    let run1 = row1.state.live_build_run().expect("run1").to_string();

    let mut aborted = live_run(&run1, 720, Some(&req1), WaitingKind::None);
    aborted.desired = BoardRunDesired::Aborted;
    aborted.card_state = "ABORTED".to_string();
    env.set_board(vec![aborted], vec![]);
    assert_eq!(env.pass().await.cleanup_events, 1);
    assert!(matches!(
        env.item(720).state.data,
        StageData::Failed {
            aborted_by_human: true,
            ..
        }
    ));
    env.af.clear_calls();
    assert_eq!(env.pass().await.builds_started, 0);
    assert!(env.starts().is_empty());

    env.post_ok(
        &format!("/api/projects/{}/factory/items/{}/retry", env.pid, row1.id),
        json!({}),
    )
    .await;
    assert_eq!(env.pass().await.builds_started, 1);
    assert_eq!(env.starts().len(), 1);
    assert_ne!(env.starts()[0].request_id, req1);
    env.finish().await;
}

#[tokio::test]
async fn build_publish_three_failures_held_and_needs_human_transitions() {
    let env = BuildEnv::new("build-pub-nh", json!({ "dailyBudgetUsd": 20.0 })).await;
    let sha = "9".repeat(40);
    env.seed_build(740, "req-740", Some("run-nh"));
    env.seed_pub(741, "run-pf", &sha);
    env.af.set_publish(
        &RunId::new("run-pf"),
        Err(PortError::CommandFailed {
            code: Some(1),
            message: "transient".to_string(),
        }),
    );

    env.set_board(
        vec![
            live_run("run-nh", 740, Some("req-740"), WaitingKind::Human),
            done_run("run-pf", 741, DoneSha::known(&sha)),
        ],
        vec![],
    );
    let _ = env.pass().await;
    assert!(matches!(
        env.item(740).state.data,
        StageData::Held {
            reason: HeldReason::NeedsHuman,
            ..
        }
    ));
    assert_eq!(env.item(741).state.stage(), ItemStage::Verifying);

    env.set_board(
        vec![
            live_run("run-nh", 740, Some("req-740"), WaitingKind::None),
            done_run("run-pf", 741, DoneSha::known(&sha)),
        ],
        vec![],
    );
    let _ = env.pass().await;
    assert_eq!(
        (env.item(740).state.stage(), env.item(741).state.stage()),
        (ItemStage::Building, ItemStage::Verifying)
    );

    let _ = env.pass().await;
    assert!(matches!(
        env.item(741).state.data,
        StageData::Held {
            reason: HeldReason::PublishFailed,
            ..
        }
    ));
    assert_eq!(env.publishes().len(), 3);

    let _ = env.pass().await;
    assert_eq!(env.publishes().len(), 3);
    env.finish().await;
}

fn single_file_patch(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,2 @@\n+pub fn touched() {{}}\n+pub fn line_two() {{}}\n"
    )
}

fn seed_gates_item(env: &BuildEnv, num: u64, sha: &str) {
    env.seed(
        num,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            run: format!("run-{num}"),
            done_sha: sha.to_string(),
            pr: Some(pr_ref(num, sha)),
            gates: None,
            ci_wait_since: None,
        },
        &format!("req-{num}"),
    );
}

fn assert_held_protected(row: &FactoryItemStateRow, expected_path: &str) {
    assert!(
        matches!(
            &row.state.data,
            StageData::Held {
                reason: HeldReason::ProtectedPath,
                previous,
            } if matches!(
                previous.as_ref(),
                HeldPreviousStage::Verifying { gates: Some(report), .. }
                    if !report.passed && report.protected_paths == vec![expected_path.to_string()]
            )
        ),
        "expected {expected_path} held as ProtectedPath, got {:?}",
        row.state.data
    );
    assert!(row.state.protected_touched);
}

fn assert_gates_passed(row: &FactoryItemStateRow) {
    assert!(
        matches!(
            &row.state.data,
            StageData::Verifying {
                substage: VerifySubstage::Ci,
                gates: Some(report),
                ..
            } if report.passed && report.protected_paths.is_empty()
        ),
        "expected gates pass into VerifySubstage::Ci, got {:?}",
        row.state.data
    );
    assert!(!row.state.protected_touched);
}

async fn put_vision(env: &BuildEnv, vision: &str) -> (StatusCode, Value) {
    http_req(
        env.srv.port(),
        &env.token,
        Method::PUT,
        &format!("/api/projects/{}/vision", env.pid),
        Some(json!({ "vision": vision })),
    )
    .await
}

fn assert_held_protected_reason(row: &FactoryItemStateRow) {
    assert!(matches!(
        &row.state.data,
        StageData::Held {
            reason: HeldReason::ProtectedPath,
            ..
        }
    ));
    assert!(row.state.protected_touched);
}

fn seed_diff(env: &BuildEnv, num: u64, ch: &str, path: &str) {
    let sha = ch.repeat(40);
    seed_gates_item(env, num, &sha);
    env.af
        .set_diff(&env.pid, "main", &sha, Ok(single_file_patch(path)));
}

fn assert_no_diff_calls(env: &BuildEnv) {
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Diff { .. }))
    );
}

#[tokio::test]
async fn vision_protected_paths_korean_and_english_headings_block_matching_diffs() {
    let env = BuildEnv::new("vision-prot-ko", json!({ "dailyBudgetUsd": 20.0 })).await;
    let ko = "# 목표\n- 안전한 자동 개발\n\n# 수정 금지 경로\n- auth/**\n";
    assert_eq!(put_vision(&env, ko).await.0, StatusCode::OK);
    seed_diff(&env, 801, "1", "auth/login.rs");
    seed_diff(&env, 802, "2", "src/ok.rs");
    let _ = env.pass().await;
    assert_held_protected(&env.item(801), "auth/login.rs");
    assert_gates_passed(&env.item(802));

    let en_vision = "# Goals\n- Safe automation\n\n# Protected Paths\n- `billing/**`\n";
    assert_eq!(put_vision(&env, en_vision).await.0, StatusCode::OK);
    seed_diff(&env, 803, "3", "billing/invoice.rs");
    let _ = env.pass().await;
    assert_held_protected(&env.item(803), "billing/invoice.rs");
    env.finish().await;
}

#[tokio::test]
async fn vision_protected_paths_merge_with_defaults_and_limits_without_dropping_any() {
    let env = BuildEnv::new(
        "vision-prot-merge",
        json!({ "dailyBudgetUsd": 20.0, "protectedPaths": ["infra/prod/**"] }),
    )
    .await;
    let ko = "# 목표\n- 병합 검증\n\n## 수정 금지 경로\n- `auth/**`\n";
    assert_eq!(put_vision(&env, ko).await.0, StatusCode::OK);

    let cases: [(u64, &str, &str, bool); 4] = [
        (811, "a", ".github/workflows/ci.yml", true),
        (812, "b", "infra/prod/deploy.yaml", true),
        (813, "c", "auth/login.rs", true),
        (814, "d", "src/ok.rs", false),
    ];
    for (num, ch, path, _) in cases {
        seed_diff(&env, num, ch, path);
    }

    let _ = env.pass().await;
    for (num, _, path, should_block) in cases {
        if should_block {
            assert_held_protected(&env.item(num), path);
        } else {
            assert_gates_passed(&env.item(num));
        }
    }
    env.finish().await;
}

#[cfg(unix)]
#[tokio::test]
async fn vision_protected_paths_symlink_and_malformed_rules_fail_closed() {
    use std::os::unix::fs::symlink;

    let env = BuildEnv::new("vision-prot-sec", json!({ "dailyBudgetUsd": 20.0 })).await;

    let (st_bad, bad_body) = put_vision(&env, "# Protected Paths\n- [unclosed\n").await;
    assert_eq!(st_bad, StatusCode::BAD_REQUEST, "{bad_body}");
    assert_eq!(bad_body["error"]["code"], "invalid_vision_protected_paths");

    let repo_dir = env.root.join("repo");
    let outside_dir = unique_temp_dir("vision-prot-outside");
    let secret_file = outside_dir.join("outside.md");
    fs::write(&secret_file, "# Protected Paths\n- decoy/**\n").expect("write secret");
    fs::remove_file(repo_dir.join(".agent-flow/VISION.md")).expect("remove vision");
    symlink(&secret_file, repo_dir.join(".agent-flow/VISION.md")).expect("symlink vision");

    seed_diff(&env, 821, "4", "src/ok.rs");
    let _ = env.pass().await;
    assert_held_protected_reason(&env.item(821));
    assert_no_diff_calls(&env);

    fs::remove_file(repo_dir.join(".agent-flow/VISION.md")).expect("unlink symlink");
    fs::write(
        repo_dir.join(".agent-flow/VISION.md"),
        "# 수정 금지 경로\n- ../escape/**\n",
    )
    .expect("write malformed");
    seed_diff(&env, 822, "5", "src/ok.rs");
    let _ = env.pass().await;
    assert_held_protected_reason(&env.item(822));

    env.finish().await;
    let _ = fs::remove_dir_all(&outside_dir);
}

#[tokio::test]
async fn vision_missing_or_empty_at_gates_and_empty_put_while_autonomous_fail_closed() {
    let env = BuildEnv::new("vision-missing-empty", json!({ "dailyBudgetUsd": 20.0 })).await;
    let (st_empty, empty_body) = put_vision(&env, "  \n\t ").await;
    assert_eq!(st_empty, StatusCode::CONFLICT);
    assert_eq!(empty_body["error"]["code"], "vision_required");

    let vision_file = env.root.join("repo/.agent-flow/VISION.md");
    fs::write(&vision_file, "   \n\t ").expect("write whitespace vision");
    seed_diff(&env, 841, "6", "src/ok.rs");
    let _ = env.pass().await;
    assert_held_protected_reason(&env.item(841));

    fs::remove_file(&vision_file).expect("delete vision");
    seed_diff(&env, 842, "7", "src/ok.rs");
    let _ = env.pass().await;
    assert_held_protected_reason(&env.item(842));
    assert_no_diff_calls(&env);
    env.finish().await;
}

#[tokio::test]
async fn vision_protected_paths_real_git_diff_and_http_vision_put_e2e() {
    let root = unique_temp_dir("vision-real-git");
    let home = root.join("af-home");
    fs::create_dir_all(&home).expect("mkdir home");
    let af_bin = root.join("fake-af.sh");
    let script = "#!/bin/sh\nif [ \"$1\" = \"status\" ] && [ \"$2\" = \"--board\" ]; then\n  echo '{\"schema\":\"af-board/1\",\"control\":{\"hold\":null},\"runs\":[],\"requests\":[],\"prs\":[]}'\n  exit 0\nfi\nexit 1\n";
    fs::write(&af_bin, script).expect("write fake af");
    fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod");
    let lock = json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } });
    fs::write(home.join("tools.lock.json"), lock.to_string()).expect("lock");

    let af_port = Arc::new(AfInvokerPort::new(home).with_state_root(root.join("af-state")));
    let env = BuildEnv::with_af(
        "vision-real-git-env",
        af_port,
        Arc::new(FakeAf::new()),
        json!({ "dailyBudgetUsd": 20.0 }),
    )
    .await;

    let repo_dir = env.root.join("repo");
    fs::remove_dir_all(repo_dir.join(".git")).expect("remove placeholder .git");
    let git = |args: &[&str]| -> String {
        let out = af_desk_server::git_env::git_std_command()
            .arg("-C")
            .arg(&repo_dir)
            .args(args)
            .output()
            .expect("git");
        assert!(out.status.success(), "git {:?} failed", args);
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let commit_file = |rel: &str, body: &str, msg: &str| {
        let p = repo_dir.join(rel);
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(&p, body).expect("write");
        git(&["add", rel]);
        git(&["commit", "-m", msg]);
    };
    git(&["init", "-b", "main"]);
    git(&["config", "user.name", "Factory Test"]);
    git(&["config", "user.email", "factory-test@example.invalid"]);
    commit_file("src/lib.rs", "pub fn init() {}\n", "initial");

    git(&["checkout", "-b", "feat-auth-touch"]);
    commit_file("auth/login.rs", "pub fn login() {}\n", "touch auth");
    let auth_sha = git(&["rev-parse", "HEAD"]);

    git(&["checkout", "main"]);
    git(&["checkout", "-b", "feat-ok-touch"]);
    commit_file("src/ok.rs", "pub fn ok() {}\n", "touch ok");
    let ok_sha = git(&["rev-parse", "HEAD"]);
    git(&["checkout", "main"]);

    let ko = "# 목표\n- 실전 git diff 검증\n\n# 수정 금지 경로\n- auth/**\n";
    let (st, put_body) = put_vision(&env, ko).await;
    assert_eq!(st, StatusCode::OK, "{put_body}");
    assert_eq!(put_body["path"], ".agent-flow/VISION.md");

    seed_gates_item(&env, 831, &auth_sha);
    seed_gates_item(&env, 832, &ok_sha);

    let _ = env.pass().await;
    assert_held_protected(&env.item(831), "auth/login.rs");
    assert_gates_passed(&env.item(832));

    let (st_fac, fac_body) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory", env.pid),
        None,
    )
    .await;
    assert_eq!(st_fac, StatusCode::OK, "{fac_body}");
    let held_items = fac_body["held"].as_array().expect("held array");
    assert_eq!(held_items.len(), 1);
    assert_eq!(held_items[0]["id"], "item-831");
    assert_eq!(held_items[0]["item"]["data"]["reason"], "protected_path");

    env.finish().await;
    let _ = fs::remove_dir_all(&root);
}

fn green_ci() -> CiSnapshot {
    CiSnapshot {
        checks: vec![CiCheckRun {
            name: "ci".to_string(),
            conclusion: CiCheckConclusion::Success,
        }],
    }
}

fn open_pr_snapshot(num: u64, sha: &str, checks: CiSnapshot) -> PrSnapshot {
    PrSnapshot {
        base: None,
        number: num,
        url: format!("https://github.com/acme/demo/pull/{num}"),
        state: PrState::Open,
        head_sha: sha.to_string(),
        merge_sha: None,
        mergeable: PrMergeable::Mergeable,
        checks,
    }
}

fn multi_line_patch(path: &str, added_lines: usize) -> String {
    let mut out = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{added_lines} @@\n"
    );
    for idx in 0..added_lines {
        out.push_str(&format!("+pub fn f_{idx}() {{}}\n"));
    }
    out
}

async fn get_inbox(env: &BuildEnv, status: &str) -> Vec<Value> {
    let (st, body) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/inbox?status={status}&projectId={}", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "GET /api/inbox -> {body}");
    body.as_array().expect("inbox items").clone()
}

#[path = "support/regression_deploy.rs"]
mod regression_deploy;
#[path = "support/regression_revert.rs"]
mod regression_revert;
#[path = "support/regression_watch.rs"]
mod regression_watch;
#[path = "support/spot_check_cli.rs"]
mod spot_check_cli;
async fn ready_cli_env(label: &str, author: &str) -> (BuildEnv, PathBuf, PathBuf, String) {
    let root = unique_temp_dir(label);
    let (af_stage_file, gh_pr_file, feat_sha, af_home, gh_bin) =
        spot_check_cli::ready_cli_files(&root, author, "2026-12-06T00:00:00Z");

    let gh_port: Arc<dyn GithubPort> = Arc::new(GhCli::with_bin(gh_bin));
    let af_port: Arc<dyn AfPort> =
        Arc::new(AfInvokerPort::new(af_home).with_state_root(root.join("af-state")));
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let ports = FactoryPorts {
        github: gh_port.clone(),
        af: af_port,
        clock: clock.clone(),
        inbox: Arc::new(FakeInbox::new()),
    };
    let env = BuildEnv::with_opts(BuildEnvOpts {
        label,
        root,
        gh_port,
        gh_fake: Arc::new(FakeGithub::new("maintainer")),
        af_fake: Arc::new(FakeAf::new()),
        ports,
        clock,
        limits: json!({ "dailyBudgetUsd": 20.0 }),
        use_db_inbox: true,
    })
    .await;

    (env, af_stage_file, gh_pr_file, feat_sha)
}

#[tokio::test]
async fn ready_t1_trusted_issue_full_flow_manifest_ci_ready_inbox_and_merge() {
    let (env, af_stage_file, gh_pr_file, feat_sha) = ready_cli_env("ready-t1", "maintainer").await;
    let mode = format!("/api/projects/{}/autonomy", env.pid);
    assert_eq!(
        http_req(
            env.srv.port(),
            &env.token,
            Method::PUT,
            &mode,
            Some(json!({"mode":"software_factory","tuning":{"spotCheckPercent":100}}))
        )
        .await
        .0,
        StatusCode::OK
    );
    let p1 = env.pass().await;
    assert_eq!(p1.intaken_queued, 1);
    assert_eq!(p1.builds_started, 1);
    assert_eq!(env.item(101).state.stage(), ItemStage::Building);

    fs::write(&af_stage_file, "done").expect("set done");
    let p2 = env.pass().await;
    assert_eq!(p2.runs_completed, 1);
    assert_eq!(p2.published_prs, 1);
    assert!(matches!(
        env.item(101).state.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            ..
        }
    ));

    let p3 = env.pass().await;
    assert_eq!(p3.gates_evaluated, 1);
    assert_gates_passed(&env.item(101));
    let item_id = env.item(101).id;
    let reports = env
        .db()
        .list_factory_review_gate_reports(&env.pid, &item_id)
        .expect("reports");
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0]["headSha"], feat_sha);
    assert_eq!(reports[0]["report"]["gateReport"]["passed"], true);
    assert!(reports[0]["report"]["manifest"].is_object());
    assert!(
        !reports[0]["manifestSha256"]
            .as_str()
            .expect("sha")
            .is_empty()
    );

    fs::write(&gh_pr_file, "open_green").expect("set green");
    let p4 = env.pass().await;
    assert_eq!(p4.ready_items, 1);
    assert_eq!(p4.inbox_raised, 1);
    assert_eq!(env.item(101).state.stage(), ItemStage::Ready);

    let open_inbox = get_inbox(&env, "open").await;
    assert_eq!(open_inbox.len(), 1);
    assert_eq!(open_inbox[0]["kind"], "pr_review");
    assert_eq!(open_inbox[0]["notify"], "needs_you");
    assert_eq!(open_inbox[0]["projectId"], env.pid);
    assert_eq!(open_inbox[0]["itemId"], item_id);
    assert_eq!(open_inbox[0]["attempts"], 1);
    assert!(open_inbox[0]["issue"].is_null());
    assert_eq!(
        open_inbox[0]["pr"],
        json!({
            "number": 101,
            "url": "https://github.com/acme/demo/pull/101",
            "state": "open",
            "title": "#101 Fix S7 gate wiring",
        })
    );
    assert_eq!(
        open_inbox[0]["resolution"]["factoryInboxKind"],
        json!({ "kind": "ready_to_merge" })
    );
    assert!(
        open_inbox[0]["title"]
            .as_str()
            .expect("title")
            .contains("병합 대기")
    );

    let p4_repeat = env.pass().await;
    assert_eq!(p4_repeat.inbox_raised, 0);
    let open_inbox_repeat = get_inbox(&env, "open").await;
    assert_eq!(open_inbox_repeat.len(), 1);
    assert_eq!(open_inbox_repeat[0]["attempts"], 1);
    assert_eq!(open_inbox_repeat[0]["pr"], open_inbox[0]["pr"]);

    fs::write(&gh_pr_file, "merged").expect("set merged");
    let p5 = env.pass().await;
    assert_eq!(p5.cleanup_events, 1);
    assert_eq!(p5.inbox_resolved, 1);
    assert_ne!(feat_sha, MERGE_SHA);
    assert_eq!(
        env.item(101).state.data,
        StageData::Merged {
            merge_sha: MERGE_SHA.to_string()
        }
    );
    let (_, merged) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{item_id}", env.pid),
        None,
    )
    .await;
    assert!(
        merged["item"].get("spotCheck").is_none(),
        "ordinary manual merge was sampled: {merged}"
    );
    assert!(get_inbox(&env, "open").await.is_empty());
    let resolved_inbox = get_inbox(&env, "resolved").await;
    assert_eq!(resolved_inbox.len(), 1);
    assert_eq!(resolved_inbox[0]["itemId"], item_id);

    env.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn merged_large_change_sampling_matrix() {
    async fn run_case(label: &'static str, mode: &'static str, percent: Value, expected: bool) {
        let (env, af, pr, _) = ready_cli_env(label, "maintainer").await;
        let port = env.srv.port();
        let token = &env.token;
        let autonomy = format!("/api/projects/{}/autonomy", env.pid);
        for bad in [json!("invalid"), json!(9), json!({"spotCheckPercent":101})] {
            assert_eq!(
                http_req(
                    port,
                    token,
                    Method::PUT,
                    &autonomy,
                    Some(json!({"mode":mode,"tuning":bad}))
                )
                .await
                .0,
                StatusCode::BAD_REQUEST,
                "case {label} bad={bad}"
            );
        }
        let tuning = if percent.is_null() {
            let (status, ack) = http_req(
                port,
                token,
                Method::PUT,
                &autonomy,
                Some(json!({
                    "mode": mode,
                    "tuning": { "spotCheckPercent": if expected { 0 } else { 100 } },
                    "limits": { "dailyBudgetUsd": 20 }
                })),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "case {label}: {ack}");
            Value::Null
        } else {
            json!({"spotCheckPercent":percent})
        };
        let (status, ack) = http_req(
            port,
            token,
            Method::PUT,
            &autonomy,
            Some(json!({
                "mode": mode,
                "tuning": tuning,
                "limits": { "dailyBudgetUsd": 20, "maxReviewableLines": 1 }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "case {label}: {ack}");
        let factory = format!("/api/projects/{}/factory", env.pid);
        let tick = format!("{factory}/tick");
        env.post_ok(&tick, json!({})).await;
        fs::write(af, "done").unwrap();
        env.post_ok(&tick, json!({})).await;
        env.post_ok(&tick, json!({})).await;
        let (_, state) = http_req(port, token, Method::GET, &factory, None).await;
        assert_eq!(state["items"][0]["stage"], "held", "case {label}: {state}");
        fs::write(pr, "merged").unwrap();
        env.post_ok(&tick, json!({})).await;
        let (_, state) = http_req(port, token, Method::GET, &factory, None).await;
        let row = &state["items"][0];
        assert_eq!(row["stage"], "merged", "case {label}: {row}");
        if expected {
            assert_eq!(
                row["item"]["spotCheck"]["reason"], "large_change",
                "case {label}: {row}"
            );
            assert_eq!(
                row["item"]["spotCheck"]["state"], "pending",
                "case {label}: {row}"
            );
        } else {
            assert!(
                row["item"].get("spotCheck").is_none(),
                "case {label}: {row}"
            );
        }
        env.finish().await;
    }

    let cases = [
        ("large-p-d-n", "dark_factory", Value::Null, true),
        ("large-p-d-0", "dark_factory", json!(0), false),
        ("large-p-s-n", "software_factory", Value::Null, false),
        ("large-p-s-10", "software_factory", json!(10), true),
    ];
    let handles: Vec<(&'static str, tokio::task::JoinHandle<()>)> = cases
        .into_iter()
        .map(|(label, mode, percent, expected)| {
            (
                label,
                tokio::spawn(run_case(label, mode, percent, expected)),
            )
        })
        .collect();
    let mut failures = Vec::new();
    for (label, handle) in handles {
        if let Err(err) = handle.await {
            failures.push(format!("{label}: {err}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test]
async fn admitted_merge_spot_check_through_public_api() {
    let (env, af_stage, gh_pr, _) = ready_cli_env("public-spot", "contributor").await;
    let port = env.srv.port();
    let token = &env.token;
    let factory = format!("/api/projects/{}/factory", env.pid);
    let tick = format!("{factory}/tick");
    let autonomy = format!("/api/projects/{}/autonomy", env.pid);
    let (status, response) = http_req(
        port,
        token,
        Method::PUT,
        &autonomy,
        Some(json!({"mode":"software_factory","tuning":{"spotCheckPercent":10}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    env.post_ok(&tick, json!({})).await;
    let (status, list) = http_req(port, token, Method::GET, &factory, None).await;
    assert_eq!(status, StatusCode::OK);
    let ignored = &list["items"][0];
    assert_eq!(ignored["stage"], "ignored");
    let id = ignored["id"].as_str().unwrap();
    let detail = format!("{factory}/items/{id}");
    env.post_ok(&format!("{factory}/admit"), json!({"itemId":id}))
        .await;
    env.post_ok(&tick, json!({})).await;
    fs::write(af_stage, "done").unwrap();
    env.post_ok(&tick, json!({})).await;
    let (_, before) = http_req(port, token, Method::GET, &detail, None).await;
    assert_eq!(before["stage"], "verifying");
    assert!(before["item"]["spotCheck"].is_null());
    fs::write(gh_pr, "merged").unwrap();
    env.post_ok(&tick, json!({})).await;
    let (status, merged) = http_req(port, token, Method::GET, &detail, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(merged["stage"], "merged");
    let sample = &merged["item"]["spotCheck"];
    assert_eq!(sample["state"], "pending");
    assert_eq!(sample["reason"], "untrusted_author");
    assert!(chrono::DateTime::parse_from_rfc3339(sample["sampledAt"].as_str().unwrap()).is_ok());
    assert_eq!(sample["pr"]["number"], 101);
    assert_eq!(sample["pr"]["url"], "https://github.com/acme/demo/pull/101");

    let check = format!("{detail}/spot-check");
    let (status, _) = http_req(
        port,
        token,
        Method::POST,
        &check,
        Some(json!({"verdict":"problem","note":"\u{feff}","fileIssue":false})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, unchanged) = http_req(port, token, Method::GET, &detail, None).await;
    assert_eq!(unchanged["item"]["spotCheck"], *sample);
    let decision = env
        .post_ok(
            &check,
            json!({"verdict":"problem","note":"public regression","fileIssue":false}),
        )
        .await;
    assert_eq!(decision["spotCheck"]["sampledAt"], sample["sampledAt"]);
    assert_eq!(decision["spotCheck"]["state"], "problem");
    let (_, list) = http_req(port, token, Method::GET, &factory, None).await;
    assert_eq!(list["items"][0]["item"]["spotCheck"], decision["spotCheck"]);
    let (status, _) = http_req(
        port,
        token,
        Method::POST,
        &check,
        Some(json!({"verdict":"looks_good"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    env.finish().await;
}

#[tokio::test]
async fn ready_t9_diff_size_protected_paths_and_incomplete_diff_hold_with_inbox() {
    let env = BuildEnv::new_with_db_inbox("ready-t9", json!({ "dailyBudgetUsd": 20.0 })).await;
    assert_eq!(
        put_vision(
            &env,
            "# Goals\n- Gate verification\n\n# Protected Paths\n- secrets/**\n"
        )
        .await
        .0,
        StatusCode::OK
    );

    let over_lines_sha = "1".repeat(40);
    seed_gates_item(&env, 911, &over_lines_sha);
    env.af.set_diff(
        &env.pid,
        "main",
        &over_lines_sha,
        Ok(multi_line_patch(
            "src/big.rs",
            usize::try_from(FactoryLimits::default().max_reviewable_lines + 1).expect("usize"),
        )),
    );

    let over_files_sha = "2".repeat(40);
    seed_gates_item(&env, 912, &over_files_sha);
    let mut many_files = String::new();
    for idx in 0..=FactoryLimits::default().max_reviewable_files {
        many_files.push_str(&single_file_patch(&format!("src/m_{idx}.rs")));
    }
    env.af
        .set_diff(&env.pid, "main", &over_files_sha, Ok(many_files));

    let lockfile_ok_sha = "3".repeat(40);
    seed_gates_item(&env, 913, &lockfile_ok_sha);
    let lock_plus_small = format!(
        "{}{}",
        multi_line_patch("Cargo.lock", 1200),
        single_file_patch("src/small.rs")
    );
    env.af
        .set_diff(&env.pid, "main", &lockfile_ok_sha, Ok(lock_plus_small));
    env.gh.upsert_pr(
        &env.repo,
        open_pr_snapshot(913, &lockfile_ok_sha, green_ci()),
    );

    let prot_and_big_sha = "4".repeat(40);
    seed_gates_item(&env, 914, &prot_and_big_sha);
    let prot_plus_big = format!(
        "{}{}",
        single_file_patch(".github/workflows/ci.yml"),
        multi_line_patch("src/huge.rs", 1200)
    );
    env.af
        .set_diff(&env.pid, "main", &prot_and_big_sha, Ok(prot_plus_big));

    let vision_prot_sha = "5".repeat(40);
    seed_gates_item(&env, 915, &vision_prot_sha);
    env.af.set_diff(
        &env.pid,
        "main",
        &vision_prot_sha,
        Ok(single_file_patch("secrets/api.key")),
    );

    let trunc_sha = "6".repeat(40);
    seed_gates_item(&env, 916, &trunc_sha);
    let truncated_patch = "diff --git a/src/cut.rs b/src/cut.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/cut.rs\n@@ -0,0 +1,5 @@\n+pub fn only_one() {}\n";
    env.af.set_diff(
        &env.pid,
        "main",
        &trunc_sha,
        Ok(truncated_patch.to_string()),
    );

    let p1 = env.pass().await;
    assert_eq!(p1.gates_evaluated, 6);

    assert!(matches!(
        env.item(911).state.data,
        StageData::Held {
            reason: HeldReason::TooLarge,
            ..
        }
    ));
    assert!(matches!(
        env.item(912).state.data,
        StageData::Held {
            reason: HeldReason::TooLarge,
            ..
        }
    ));
    assert_gates_passed(&env.item(913));
    assert_held_protected(&env.item(914), ".github/workflows/ci.yml");
    assert_held_protected(&env.item(915), "secrets/api.key");
    assert!(matches!(
        env.item(916).state.data,
        StageData::Held {
            reason: HeldReason::DiffIncomplete,
            ..
        }
    ));

    let p2 = env.pass().await;
    assert_eq!(p2.ready_items, 1);
    assert_eq!(env.item(913).state.stage(), ItemStage::Ready);

    let open_inbox = get_inbox(&env, "open").await;
    assert_eq!(open_inbox.len(), 6);
    assert!(open_inbox.iter().any(|it| {
        it["itemId"] == "item-913"
            && it["kind"] == "pr_review"
            && it["projectId"] == env.pid
            && it["issue"].is_null()
            && it["attempts"] == 1
            && it["pr"]
                == json!({
                    "number": 913,
                    "url": "https://github.com/acme/demo/pull/913",
                    "state": "open",
                    "title": "#913 Seeded #913",
                })
            && it["title"].as_str().unwrap_or("").contains("병합 대기")
    }));
    for (num, held_id) in [
        (911_u64, "item-911"),
        (912, "item-912"),
        (914, "item-914"),
        (915, "item-915"),
        (916, "item-916"),
    ] {
        assert!(
            open_inbox.iter().any(|it| it["itemId"] == held_id
                && it["kind"] == "conflict"
                && it["projectId"] == env.pid
                && it["issue"].is_null()
                && it["attempts"] == 1
                && it["pr"]
                    == json!({
                        "number": num,
                        "url": format!("https://github.com/acme/demo/pull/{num}"),
                        "state": "open",
                        "title": format!("#{num} Seeded #{num}"),
                    })
                && it["resolution"]["factoryInboxKind"].is_object()),
            "missing conflict inbox for {held_id}"
        );
    }
    let p3 = env.pass().await;
    assert_eq!(p3.gates_evaluated, 0);
    assert_eq!(p3.inbox_raised, 0);
    let open_repeat = get_inbox(&env, "open").await;
    assert_eq!(open_repeat.len(), 6);
    assert!(open_repeat.iter().all(|it| it["attempts"] == 1));
    let prot_reports = env
        .db()
        .list_factory_review_gate_reports(&env.pid, "item-914")
        .expect("reports 914");
    assert_eq!(prot_reports.len(), 1);
    assert_eq!(prot_reports[0]["report"]["gateReport"]["passed"], false);
    assert!(prot_reports[0]["report"]["manifest"].is_object());

    env.finish().await;
}

#[tokio::test]
async fn ready_t10_head_drift_returns_to_verifying_gates_and_resolves_ready_inbox() {
    let env = BuildEnv::new_with_db_inbox("ready-t10", json!({ "dailyBudgetUsd": 20.0 })).await;
    let sha_old = "a".repeat(40);
    let sha_new = "b".repeat(40);
    let sha_ci_old = "c".repeat(40);
    let sha_ci_new = "d".repeat(40);

    env.seed(
        921,
        StageData::Ready {
            run: "run-921".to_string(),
            done_sha: sha_old.clone(),
            pr: pr_ref(921, &sha_old),
            head_sha: sha_old.clone(),
        },
        "req-921",
    );
    env.gh
        .upsert_pr(&env.repo, open_pr_snapshot(921, &sha_old, green_ci()));

    env.seed(
        922,
        StageData::Verifying {
            substage: VerifySubstage::Ci,
            run: "run-922".to_string(),
            done_sha: sha_ci_old.clone(),
            pr: Some(pr_ref(922, &sha_ci_old)),
            gates: Some(af_factory_core::GateReport {
                passed: true,
                head_sha: sha_ci_old.clone(),
                reviewable_lines: 2,
                reviewable_files: 1,
                protected_paths: vec![],
                diff_integrity: DiffIntegrity::Complete,
                failure_reason: None,
                comment_policy_violations: 0,
                comment_policy_summary: Vec::new(),
            }),
            ci_wait_since: Some(1_764_892_800),
        },
        "req-922",
    );
    env.gh.upsert_pr(
        &env.repo,
        open_pr_snapshot(922, &sha_ci_old, CiSnapshot::default()),
    );

    let p1 = env.pass().await;
    assert_eq!(p1.inbox_raised, 1);
    let open_before = get_inbox(&env, "open").await;
    assert_eq!(open_before.len(), 1);
    assert_eq!(open_before[0]["itemId"], "item-921");
    assert_eq!(
        env.db()
            .get_open_factory_inbox_kind(&env.pid, "item-921")
            .expect("kind"),
        Some(InboxKind::ReadyToMerge)
    );

    env.gh
        .upsert_pr(&env.repo, open_pr_snapshot(921, &sha_new, green_ci()));
    env.gh
        .upsert_pr(&env.repo, open_pr_snapshot(922, &sha_ci_new, green_ci()));
    env.af.set_diff(
        &env.pid,
        "main",
        &sha_new,
        Ok(single_file_patch("src/rebased_921.rs")),
    );
    env.af.set_diff(
        &env.pid,
        "main",
        &sha_ci_new,
        Ok(single_file_patch("src/rebased_922.rs")),
    );

    let p2 = env.pass().await;
    assert_eq!(p2.head_moves, 2);
    assert_eq!(p2.inbox_resolved, 1);
    assert!(matches!(
        &env.item(921).state.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            pr: Some(pr),
            gates: None,
            ..
        } if pr.head_sha == sha_new
    ));
    assert!(matches!(
        &env.item(922).state.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            pr: Some(pr),
            gates: None,
            ..
        } if pr.head_sha == sha_ci_new
    ));
    assert!(get_inbox(&env, "open").await.is_empty());
    assert_eq!(
        env.db()
            .get_open_factory_inbox_kind(&env.pid, "item-921")
            .expect("resolved"),
        None
    );

    let p3 = env.pass().await;
    assert_eq!(p3.gates_evaluated, 2);
    assert_gates_passed(&env.item(921));
    assert_gates_passed(&env.item(922));
    assert_eq!(
        env.db()
            .list_factory_review_gate_reports(&env.pid, "item-921")
            .expect("reports 921")
            .len(),
        1
    );

    let p4 = env.pass().await;
    assert_eq!(p4.ready_items, 2);
    assert_eq!(p4.inbox_raised, 2);
    assert_eq!(env.item(921).state.stage(), ItemStage::Ready);
    assert_eq!(env.item(922).state.stage(), ItemStage::Ready);
    let open_after = get_inbox(&env, "open").await;
    assert_eq!(open_after.len(), 2);
    let row_921 = open_after
        .iter()
        .find(|it| it["itemId"] == "item-921")
        .expect("re-opened 921");
    assert_eq!(row_921["attempts"], 2);
    assert!(
        row_921["title"]
            .as_str()
            .unwrap_or("")
            .contains("병합 대기")
    );

    env.finish().await;
}

#[tokio::test]
async fn ready_verifying_pr_merged_transitions_to_merged_without_leaking_open_pr_slot() {
    let env = BuildEnv::new_with_db_inbox(
        "ready-verifying-merged",
        json!({ "dailyBudgetUsd": 20.0, "maxOpenPrs": 1, "maxConcurrentBuilds": 1 }),
    )
    .await;
    let sha_gates = "e".repeat(40);
    let sha_ci = "f".repeat(40);
    seed_gates_item(&env, 931, &sha_gates);
    env.gh.upsert_issue(
        &env.repo,
        issue(931, "maintainer", "Gates open", 1_764_892_810),
    );
    env.gh.upsert_pr(
        &env.repo,
        PrSnapshot {
            base: None,
            number: 931,
            url: "https://github.com/acme/demo/pull/931".to_string(),
            state: PrState::Merged,
            head_sha: sha_gates,
            merge_sha: Some(MERGE_SHA.to_string()),
            mergeable: PrMergeable::Mergeable,
            checks: green_ci(),
        },
    );

    let p1 = env.pass().await;
    assert_eq!(p1.cleanup_events, 1);
    assert_eq!(env.item(931).state.stage(), ItemStage::Merged);

    env.seed(
        932,
        StageData::Verifying {
            substage: VerifySubstage::Ci,
            run: "run-932".to_string(),
            done_sha: sha_ci.clone(),
            pr: Some(pr_ref(932, &sha_ci)),
            gates: Some(af_factory_core::GateReport {
                passed: true,
                head_sha: sha_ci.clone(),
                reviewable_lines: 2,
                reviewable_files: 1,
                protected_paths: vec![],
                diff_integrity: DiffIntegrity::Complete,
                failure_reason: None,
                comment_policy_violations: 0,
                comment_policy_summary: Vec::new(),
            }),
            ci_wait_since: Some(1_764_892_800),
        },
        "req-932",
    );
    env.gh.upsert_issue(
        &env.repo,
        issue(932, "maintainer", "CI open", 1_764_892_815),
    );
    env.gh.upsert_pr(
        &env.repo,
        PrSnapshot {
            base: None,
            number: 932,
            url: "https://github.com/acme/demo/pull/932".to_string(),
            state: PrState::Merged,
            head_sha: sha_ci,
            merge_sha: Some(MERGE_SHA.to_string()),
            mergeable: PrMergeable::Mergeable,
            checks: green_ci(),
        },
    );
    env.gh.upsert_issue(
        &env.repo,
        issue(933, "maintainer", "Queued next", 1_764_892_820),
    );
    env.set_runs(vec![]);

    let p2 = env.pass().await;
    assert_eq!(p2.cleanup_events, 1);
    assert_eq!(p2.builds_started, 1);
    assert_eq!(env.item(932).state.stage(), ItemStage::Merged);
    assert_eq!(env.item(933).state.stage(), ItemStage::Building);

    env.finish().await;
}

#[tokio::test]
async fn merge_commit_is_recorded_instead_of_pr_head_and_waits_until_github_reports_it() {
    let env = BuildEnv::new_with_db_inbox(
        "merge-commit",
        json!({ "dailyBudgetUsd": 20.0, "maxOpenPrs": 1, "maxConcurrentBuilds": 1 }),
    )
    .await;
    let head = "e".repeat(40);
    seed_gates_item(&env, 941, &head);
    env.gh.upsert_issue(
        &env.repo,
        issue(941, "maintainer", "Squash merged", 1_764_892_810),
    );
    let mut pr = open_pr_snapshot(941, &head, green_ci());
    pr.state = PrState::Merged;
    pr.mergeable = PrMergeable::Unknown;
    env.gh.upsert_pr(&env.repo, pr.clone());

    let waiting = env.pass().await;
    assert_eq!(waiting.cleanup_events, 0);
    assert_eq!(waiting.gates_evaluated, 0);
    assert_eq!(waiting.inbox_raised, 0);
    assert_eq!(env.item(941).state.stage(), ItemStage::Verifying);
    assert_eq!(
        factory_status(&env).await["loop"]["loop"]["lastError"],
        "merge commit for PR #941 is not available yet"
    );

    pr.merge_sha = Some(MERGE_SHA.to_string());
    env.gh.upsert_pr(&env.repo, pr);
    let merged = env.pass().await;
    assert_eq!(merged.cleanup_events, 1);
    assert_eq!(
        env.item(941).state.data,
        StageData::Merged {
            merge_sha: MERGE_SHA.to_string()
        }
    );

    let settled = env.pass().await;
    assert_eq!(settled.cleanup_events, 0);
    assert_eq!(merged_event_count(&env, 941), 1);
    env.finish().await;
}

fn merged_event_count(env: &BuildEnv, num: u64) -> usize {
    env.event_types(&format!("item-{num}"))
        .iter()
        .filter(|kind| *kind == "merged_observed")
        .count()
}

fn merged_pr_snapshot(num: u64, head: &str, merge_sha: Option<&str>) -> PrSnapshot {
    PrSnapshot {
        state: PrState::Merged,
        merge_sha: merge_sha.map(ToString::to_string),
        mergeable: PrMergeable::Unknown,
        ..open_pr_snapshot(num, head, green_ci())
    }
}

#[tokio::test]
async fn merge_commit_wait_recovers_after_gh_failure_and_restart_without_blocking_next_build() {
    let env = BuildEnv::new_with_db_inbox(
        "merge-commit-recovery",
        json!({ "dailyBudgetUsd": 20.0, "maxOpenPrs": 1, "maxConcurrentBuilds": 1 }),
    )
    .await;
    let head = "e".repeat(40);
    seed_gates_item(&env, 942, &head);
    env.gh.upsert_issue(
        &env.repo,
        issue(943, "maintainer", "Queued next", 1_764_892_820),
    );
    env.set_board(
        vec![],
        vec![BoardPrEntry {
            merged: true,
            ..b_pr("run-942", 942, &head)
        }],
    );
    env.gh.set_pr_status_error(Some(PortError::CommandFailed {
        code: Some(1),
        message: "gh pr view failed".to_string(),
    }));
    let before = env.item(942);

    let failed = env.pass().await;
    assert_eq!(failed.builds_started, 1);
    assert_eq!(env.item(943).state.stage(), ItemStage::Building);
    assert_eq!(env.item(942).rev, before.rev);
    assert_eq!(env.item(942).state, before.state);
    assert_no_diff_calls(&env);
    assert!(
        factory_status(&env).await["loop"]["loop"]["lastError"]
            .as_str()
            .is_some_and(|err| err.contains("gh pr view failed"))
    );

    env.gh.set_pr_status_error(None);
    env.gh
        .upsert_pr(&env.repo, merged_pr_snapshot(942, &head, None));
    env.fresh_supervisor_pass(HostMode::Normal).await;
    assert_eq!(env.item(942).rev, before.rev);
    assert_eq!(env.item(942).state, before.state);

    env.gh
        .upsert_pr(&env.repo, merged_pr_snapshot(942, &head, Some(MERGE_SHA)));
    env.fresh_supervisor_pass(HostMode::Normal).await;
    env.fresh_supervisor_pass(HostMode::Normal).await;
    assert_eq!(
        env.item(942).state.data,
        StageData::Merged {
            merge_sha: MERGE_SHA.to_string()
        }
    );
    assert_eq!(merged_event_count(&env, 942), 1);
    env.finish().await;
}

#[tokio::test]
async fn merge_commit_wait_ignores_item_budget_while_open_pr_is_still_held() {
    let env = BuildEnv::new_with_db_inbox(
        "merge-commit-budget",
        json!({ "dailyBudgetUsd": 50.0, "itemBudgetUsd": 4.0, "maxOpenPrs": 3 }),
    )
    .await;
    let merged_head = "e".repeat(40);
    let open_head = "f".repeat(40);
    seed_gates_item(&env, 944, &merged_head);
    seed_gates_item(&env, 945, &open_head);
    env.gh
        .upsert_pr(&env.repo, merged_pr_snapshot(944, &merged_head, None));
    env.gh
        .upsert_pr(&env.repo, open_pr_snapshot(945, &open_head, green_ci()));
    let by_run = std::collections::BTreeMap::from([
        ("run-944".to_string(), 4.5),
        ("run-945".to_string(), 4.5),
    ]);
    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(1_764_892_800, 9.0, by_run)),
    );
    let before = env.item(944);

    env.pass().await;
    assert_eq!(env.item(944).rev, before.rev);
    assert_eq!(env.item(944).state, before.state);
    assert!(matches!(
        env.item(945).state.data,
        StageData::Held {
            reason: HeldReason::ItemBudget,
            ..
        }
    ));
    env.finish().await;
}

struct EstopDuringGithubRead {
    inner: Arc<FakeGithub>,
    db: std::sync::Mutex<Option<Arc<DeskDb>>>,
}

impl EstopDuringGithubRead {
    async fn env(label: &str) -> (BuildEnv, Arc<Self>) {
        let gh = Arc::new(FakeGithub::new("maintainer"));
        let port = Arc::new(Self {
            inner: gh.clone(),
            db: std::sync::Mutex::new(None),
        });
        let af = Arc::new(FakeAf::new());
        let clock = Arc::new(FakeClock::new(1_764_892_800));
        let env = BuildEnv::with_opts(BuildEnvOpts {
            label,
            root: unique_temp_dir(label),
            gh_port: port.clone(),
            gh_fake: gh,
            af_fake: af.clone(),
            ports: FactoryPorts {
                github: port.clone(),
                af,
                clock: clock.clone(),
                inbox: Arc::new(FakeInbox::new()),
            },
            clock,
            limits: json!({ "dailyBudgetUsd": 20.0 }),
            use_db_inbox: true,
        })
        .await;
        (env, port)
    }

    fn arm(&self, env: &BuildEnv) {
        *self.db.lock().expect("arm") = Some(env.db());
    }

    fn stop_if_armed(&self) {
        if let Some(db) = self.db.lock().expect("armed").take() {
            db.set_estop(true).expect("estop");
        }
    }
}

impl GithubPort for EstopDuringGithubRead {
    fn viewer_login(&self) -> PortFuture<'_, Result<String, PortError>> {
        self.inner.viewer_login()
    }

    fn list_issues<'a>(
        &'a self,
        repo: &'a RepoRef,
        since: Timestamp,
    ) -> PortFuture<'a, Result<Vec<IssueSnapshot>, PortError>> {
        self.stop_if_armed();
        self.inner.list_issues(repo, since)
    }

    fn issue<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<IssueSnapshot, PortError>> {
        self.inner.issue(repo, number)
    }

    fn pr_status<'a>(
        &'a self,
        repo: &'a RepoRef,
        number: u64,
    ) -> PortFuture<'a, Result<PrSnapshot, PortError>> {
        self.inner.pr_status(repo, number)
    }

    fn commit_runs<'a>(
        &'a self,
        repo: &'a RepoRef,
        sha: &'a str,
        limit: usize,
    ) -> PortFuture<'a, Result<Vec<WorkflowRun>, PortError>> {
        self.stop_if_armed();
        self.inner.commit_runs(repo, sha, limit)
    }

    fn deployments(&self) -> &dyn DeploymentPort {
        self.inner.deployments()
    }

    fn reverts(&self) -> &dyn RevertPort {
        self.inner.reverts()
    }
}

#[tokio::test]
async fn merge_commit_wait_stops_on_estop_and_records_once_after_release() {
    let (env, port) = EstopDuringGithubRead::env("merge-commit-estop").await;
    let head = "e".repeat(40);
    seed_gates_item(&env, 946, &head);
    env.gh
        .upsert_pr(&env.repo, merged_pr_snapshot(946, &head, None));
    let before = env.item(946);
    assert_eq!(env.pass().await.stop_reason, None);

    env.gh
        .upsert_pr(&env.repo, merged_pr_snapshot(946, &head, Some(MERGE_SHA)));
    env.db().set_estop(true).expect("estop");
    env.gh.clear_calls();
    assert_eq!(env.pass().await.stop_reason, Some(StopReason::Estop));
    assert!(env.gh.calls().is_empty());
    assert_eq!(env.item(946).rev, before.rev);

    env.db().set_estop(false).expect("release");
    port.arm(&env);
    assert_eq!(env.pass().await.stop_reason, Some(StopReason::Estop));
    assert!(
        env.gh
            .calls()
            .iter()
            .any(|call| matches!(call, GithubCall::PrStatus { .. }))
    );
    assert_eq!(env.item(946).rev, before.rev);
    assert_eq!(env.item(946).state, before.state);

    env.db().set_estop(false).expect("release");
    env.pass().await;
    env.pass().await;
    assert_eq!(env.item(946).state.stage(), ItemStage::Merged);
    assert_eq!(merged_event_count(&env, 946), 1);
    env.finish().await;
}

#[tokio::test]
async fn merge_commit_checks_then_estop_keeps_gates_from_starting() {
    let (env, port) = EstopDuringGithubRead::env("merge-commit-gates-estop").await;
    env.db()
        .update_project(&env.pid, &json!({ "factoryLimits": {} }))
        .expect("drop budget");
    let head = "e".repeat(40);
    seed_gates_item(&env, 947, &head);
    env.af.set_diff(
        &env.pid,
        "main",
        &head,
        Ok(single_file_patch("src/open.rs")),
    );
    env.gh
        .upsert_pr(&env.repo, open_pr_snapshot(947, &head, green_ci()));
    let before = env.item(947);

    port.arm(&env);
    let stopped = env.pass().await;
    assert_eq!(stopped.stop_reason, Some(StopReason::Estop));
    assert_eq!(stopped.gates_evaluated, 0);
    assert_no_diff_calls(&env);
    assert_eq!(env.item(947).rev, before.rev);

    env.db().set_estop(false).expect("release");
    assert_eq!(env.pass().await.gates_evaluated, 1);
    assert_gates_passed(&env.item(947));
    env.finish().await;
}

#[tokio::test]
async fn ready_t11_missing_local_head_holds_diff_incomplete_and_real_head_raises_typed_pr_inbox() {
    let root = unique_temp_dir("ready-t11");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let git = |args: &[&str]| -> String {
        let out = af_desk_server::git_env::git_std_command()
            .arg("-C")
            .arg(&repo_dir)
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let commit_file = |rel: &str, body: &str, msg: &str| {
        let p = repo_dir.join(rel);
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(&p, body).expect("write");
        git(&["add", rel]);
        git(&["commit", "-m", msg]);
    };
    git(&["init", "-b", "main"]);
    git(&["config", "user.name", "Factory T11"]);
    git(&["config", "user.email", "t11@example.invalid"]);
    commit_file("src/lib.rs", "pub fn base() {}\n", "init");
    git(&[
        "remote",
        "add",
        "origin",
        "https://invalid.invalid/no-fetch.git",
    ]);
    git(&["checkout", "-b", "feat-t11"]);
    commit_file("src/ok.rs", "pub fn ok() -> i32 { 7 }\n", "ok");
    let existing_sha = git(&["rev-parse", "HEAD"]);
    git(&["checkout", "main"]);

    let af_home = root.join("af-home");
    fs::create_dir_all(&af_home).expect("af home");
    let af_bin = root.join("fake-af.sh");
    let af_script = r#"#!/bin/sh
case "$1" in
  host)
    printf '0190a1b2-c3d4-7e5f-8a9b-0000000000ab\n'
    ;;
  status)
    if [ "${2-}" = "--board" ]; then
      printf '{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}\n'
    else
      exit 1
    fi
    ;;
  *)
    exit 99
    ;;
esac
"#;
    fs::write(&af_bin, af_script).expect("write af");
    fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod af");
    fs::write(
        af_home.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
    )
    .expect("tools lock");

    let gh_fake = Arc::new(FakeGithub::new("maintainer"));
    let af_port: Arc<dyn AfPort> =
        Arc::new(AfInvokerPort::new(af_home).with_state_root(root.join("af-state")));
    let clock = Arc::new(FakeClock::new(1_764_892_800));
    let ports = FactoryPorts {
        github: gh_fake.clone(),
        af: af_port,
        clock: clock.clone(),
        inbox: Arc::new(FakeInbox::new()),
    };
    let env = BuildEnv::with_opts(BuildEnvOpts {
        label: "ready-t11",
        root: root.clone(),
        gh_port: gh_fake.clone(),
        gh_fake,
        af_fake: Arc::new(FakeAf::new()),
        ports,
        clock,
        limits: json!({ "dailyBudgetUsd": 20.0 }),
        use_db_inbox: true,
    })
    .await;

    let missing_sha = "deadbeef".repeat(5);
    seed_gates_item(&env, 941, &missing_sha);
    env.gh
        .upsert_pr(&env.repo, open_pr_snapshot(941, &missing_sha, green_ci()));

    let p1 = env.pass().await;
    assert_eq!(p1.gates_evaluated, 1);
    assert_eq!(p1.inbox_raised, 1);
    assert!(matches!(
        env.item(941).state.data,
        StageData::Held {
            reason: HeldReason::DiffIncomplete,
            ..
        }
    ));
    let reports_941 = env
        .db()
        .list_factory_review_gate_reports(&env.pid, "item-941")
        .expect("reports 941");
    assert_eq!(reports_941.len(), 1);
    assert_eq!(reports_941[0]["headSha"], missing_sha);
    assert_eq!(reports_941[0]["report"]["gateReport"]["passed"], false);
    assert_eq!(
        reports_941[0]["report"]["gateReport"]["diff_integrity"],
        "truncated"
    );
    assert_eq!(
        reports_941[0]["report"]["gateReport"]["failure_reason"],
        "diff_incomplete"
    );

    let open_1 = get_inbox(&env, "open").await;
    assert_eq!(open_1.len(), 1);
    assert_eq!(open_1[0]["itemId"], "item-941");
    assert_eq!(open_1[0]["kind"], "conflict");
    assert_eq!(open_1[0]["projectId"], env.pid);
    assert!(open_1[0]["issue"].is_null());
    assert_eq!(open_1[0]["attempts"], 1);
    assert_eq!(
        open_1[0]["pr"],
        json!({
            "number": 941,
            "url": "https://github.com/acme/demo/pull/941",
            "state": "open",
            "title": "#941 Seeded #941",
        })
    );
    assert_eq!(
        open_1[0]["resolution"]["factoryInboxKind"],
        json!({ "kind": "held", "reason": "diff_incomplete" })
    );
    let body_941 = open_1[0]["body"].as_str().expect("body");
    assert!(body_941.contains("로컬") && body_941.contains("fetch"));
    assert!(body_941.contains("PR #941"));

    let p2 = env.pass().await;
    assert_eq!(p2.gates_evaluated, 0);
    assert_eq!(p2.inbox_raised, 0);
    let open_2 = get_inbox(&env, "open").await;
    assert_eq!(open_2.len(), 1);
    assert_eq!(open_2[0]["attempts"], 1);

    seed_gates_item(&env, 942, &existing_sha);
    env.gh
        .upsert_pr(&env.repo, open_pr_snapshot(942, &existing_sha, green_ci()));

    let p3 = env.pass().await;
    assert_eq!(p3.gates_evaluated, 1);
    assert_gates_passed(&env.item(942));

    let p4 = env.pass().await;
    assert_eq!(p4.ready_items, 1);
    assert_eq!(p4.inbox_raised, 1);
    assert_eq!(env.item(942).state.stage(), ItemStage::Ready);

    let open_3 = get_inbox(&env, "open").await;
    assert_eq!(open_3.len(), 2);
    let row_942 = open_3
        .iter()
        .find(|it| it["itemId"] == "item-942")
        .expect("942 inbox");
    assert_eq!(row_942["kind"], "pr_review");
    assert_eq!(row_942["projectId"], env.pid);
    assert!(row_942["issue"].is_null());
    assert_eq!(row_942["attempts"], 1);
    assert_eq!(
        row_942["pr"],
        json!({
            "number": 942,
            "url": "https://github.com/acme/demo/pull/942",
            "state": "open",
            "title": "#942 Seeded #942",
        })
    );

    let p5 = env.pass().await;
    assert_eq!(p5.inbox_raised, 0);
    let open_4 = get_inbox(&env, "open").await;
    assert_eq!(open_4.len(), 2);
    let row_942_repeat = open_4
        .iter()
        .find(|it| it["itemId"] == "item-942")
        .expect("942 repeat");
    assert_eq!(row_942_repeat["attempts"], 1);

    env.finish().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn comment_policy_held_blocks_ready_raises_typed_conflict_and_recovers_on_head_moved() {
    let env =
        BuildEnv::new_with_db_inbox("comment-policy-t9b", json!({ "dailyBudgetUsd": 20.0 })).await;
    let (st, patched) = http_req(
        env.srv.port(),
        &env.token,
        Method::PATCH,
        &format!("/api/projects/{}", env.pid),
        Some(json!({ "noCommentPolicy": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "patch noCommentPolicy -> {patched}");
    assert_eq!(patched["noCommentPolicy"], true);

    let bad_sha = "c".repeat(40);
    let clean_sha = "d".repeat(40);
    seed_gates_item(&env, 951, &bad_sha);
    env.gh
        .upsert_pr(&env.repo, open_pr_snapshot(951, &bad_sha, green_ci()));
    env.af.set_diff(
        &env.pid,
        "main",
        &bad_sha,
        Ok(
            "diff --git a/src/policy.rs b/src/policy.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/policy.rs\n@@ -0,0 +1,3 @@\n+pub fn run() -> i32 {\n+    // forbidden comment\n+    1\n+}\n"
                .to_string(),
        ),
    );

    let p1 = env.pass().await;
    assert_eq!(p1.gates_evaluated, 1);
    assert_eq!(p1.inbox_raised, 1);
    assert!(matches!(
        env.item(951).state.data,
        StageData::Held {
            reason: HeldReason::CommentPolicy,
            ..
        }
    ));
    assert!(
        !env.af.calls().iter().any(|c| matches!(
            c,
            AfCallRecord::Abort { .. } | AfCallRecord::Start { .. } | AfCallRecord::Publish { .. }
        )),
        "comment_policy hold must not issue af write calls"
    );

    let reports = env
        .db()
        .list_factory_review_gate_reports(&env.pid, "item-951")
        .expect("reports");
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0]["report"]["gateReport"]["passed"], false);
    assert_eq!(
        reports[0]["report"]["gateReport"]["failure_reason"],
        "comment_policy"
    );
    assert_eq!(
        reports[0]["report"]["gateReport"]["comment_policy_violations"],
        1
    );
    assert_eq!(
        reports[0]["report"]["gateReport"]["comment_policy_summary"],
        json!(["src/policy.rs:2 (explanatory_comment)"])
    );

    let (st_f, factory_state) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory", env.pid),
        None,
    )
    .await;
    assert_eq!(st_f, StatusCode::OK);
    assert_eq!(factory_state["loop"]["loop"]["consecutiveFailures"], 0);

    let open_1 = get_inbox(&env, "open").await;
    assert_eq!(open_1.len(), 1);
    assert_eq!(open_1[0]["kind"], "conflict");
    assert_eq!(open_1[0]["priority"], "normal");
    assert_eq!(
        open_1[0]["resolution"]["factoryInboxKind"],
        json!({ "kind": "held", "reason": "comment_policy" })
    );
    assert_eq!(
        open_1[0]["pr"],
        json!({
            "number": 951,
            "url": "https://github.com/acme/demo/pull/951",
            "state": "open",
            "title": "#951 Seeded #951",
        })
    );
    let title_1 = open_1[0]["title"].as_str().expect("title");
    let body_1 = open_1[0]["body"].as_str().expect("body");
    assert!(title_1.contains("주석 금지 위반"), "title={title_1}");
    assert!(
        body_1.contains("src/policy.rs:2 (explanatory_comment)"),
        "body={body_1}"
    );

    let p2 = env.pass().await;
    assert_eq!(p2.gates_evaluated, 0);
    assert_eq!(p2.inbox_raised, 0);

    env.gh
        .upsert_pr(&env.repo, open_pr_snapshot(951, &clean_sha, green_ci()));
    env.af.set_diff(
        &env.pid,
        "main",
        &clean_sha,
        Ok(
            "diff --git a/src/policy.rs b/src/policy.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/policy.rs\n@@ -0,0 +1,3 @@\n+pub fn run() -> i32 {\n+    1\n+}\n"
                .to_string(),
        ),
    );

    let p3 = env.pass().await;
    assert_eq!(p3.head_moves, 1);
    assert_eq!(p3.inbox_resolved, 1);
    assert!(matches!(
        &env.item(951).state.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            pr: Some(pr),
            ..
        } if pr.head_sha == clean_sha
    ));

    let p4 = env.pass().await;
    assert_eq!(p4.gates_evaluated, 1);
    assert_gates_passed(&env.item(951));

    let p5 = env.pass().await;
    assert_eq!(p5.ready_items, 1);
    assert_eq!(p5.inbox_raised, 1);
    assert_eq!(env.item(951).state.stage(), ItemStage::Ready);

    let open_2 = get_inbox(&env, "open").await;
    assert_eq!(open_2.len(), 1);
    assert_eq!(open_2[0]["kind"], "pr_review");
    assert_eq!(
        open_2[0]["resolution"]["factoryInboxKind"],
        json!({ "kind": "ready_to_merge" })
    );
    assert_eq!(open_2[0]["pr"]["number"], 951);

    env.finish().await;
}

#[tokio::test]
async fn comment_policy_off_and_allowed_comments_pass_and_priority_orders_higher_gates_first() {
    let env_off =
        BuildEnv::new_with_db_inbox("comment-policy-off", json!({ "dailyBudgetUsd": 20.0 })).await;
    let off_sha = "1".repeat(40);
    seed_gates_item(&env_off, 961, &off_sha);
    env_off
        .gh
        .upsert_pr(&env_off.repo, open_pr_snapshot(961, &off_sha, green_ci()));
    env_off.af.set_diff(
        &env_off.pid,
        "main",
        &off_sha,
        Ok(
            "diff --git a/src/off.rs b/src/off.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/off.rs\n@@ -0,0 +1,3 @@\n+pub fn off() -> i32 {\n+    // allowed when policy disabled\n+    2\n+}\n"
                .to_string(),
        ),
    );
    let p_off_1 = env_off.pass().await;
    assert_eq!(p_off_1.gates_evaluated, 1);
    assert_gates_passed(&env_off.item(961));
    let p_off_2 = env_off.pass().await;
    assert_eq!(p_off_2.ready_items, 1);
    assert_eq!(env_off.item(961).state.stage(), ItemStage::Ready);
    env_off.finish().await;

    let env_on = BuildEnv::new_with_db_inbox(
        "comment-policy-prio",
        json!({ "dailyBudgetUsd": 20.0, "maxReviewableLines": 5 }),
    )
    .await;
    let (st, _) = http_req(
        env_on.srv.port(),
        &env_on.token,
        Method::PATCH,
        &format!("/api/projects/{}", env_on.pid),
        Some(json!({ "noCommentPolicy": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let allowed_sha = "2".repeat(40);
    seed_gates_item(&env_on, 962, &allowed_sha);
    env_on.gh.upsert_pr(
        &env_on.repo,
        open_pr_snapshot(962, &allowed_sha, green_ci()),
    );
    env_on.af.set_diff(
        &env_on.pid,
        "main",
        &allowed_sha,
        Ok(
            "diff --git a/src/doc_ok.rs b/src/doc_ok.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/doc_ok.rs\n@@ -0,0 +1,2 @@\n+/// Public API\n+pub fn ok() {}\n"
                .to_string(),
        ),
    );

    let large_and_comment_sha = "3".repeat(40);
    seed_gates_item(&env_on, 963, &large_and_comment_sha);
    env_on.gh.upsert_pr(
        &env_on.repo,
        open_pr_snapshot(963, &large_and_comment_sha, green_ci()),
    );
    env_on.af.set_diff(
        &env_on.pid,
        "main",
        &large_and_comment_sha,
        Ok(
            "diff --git a/src/big.rs b/src/big.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/big.rs\n@@ -0,0 +1,6 @@\n+pub fn big() {\n+    // forbidden comment\n+    let _a = 1;\n+    let _b = 2;\n+    let _c = 3;\n+}\n"
                .to_string(),
        ),
    );

    let prot_and_comment_sha = "4".repeat(40);
    seed_gates_item(&env_on, 964, &prot_and_comment_sha);
    env_on.gh.upsert_pr(
        &env_on.repo,
        open_pr_snapshot(964, &prot_and_comment_sha, green_ci()),
    );
    env_on.af.set_diff(
        &env_on.pid,
        "main",
        &prot_and_comment_sha,
        Ok(
            "diff --git a/.github/workflows/ci.yml b/.github/workflows/ci.yml\nnew file mode 100644\n--- /dev/null\n+++ b/.github/workflows/ci.yml\n@@ -0,0 +1,2 @@\n+# comment\n+name: ci\ndiff --git a/src/prot_comment.rs b/src/prot_comment.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/prot_comment.rs\n@@ -0,0 +1,2 @@\n+// forbidden comment alongside protected path\n+pub fn prot() {}\n"
                .to_string(),
        ),
    );

    let p1 = env_on.pass().await;
    assert_eq!(p1.gates_evaluated, 3);
    assert_gates_passed(&env_on.item(962));
    assert!(matches!(
        env_on.item(963).state.data,
        StageData::Held {
            reason: HeldReason::TooLarge,
            ..
        }
    ));
    assert!(matches!(
        env_on.item(964).state.data,
        StageData::Held {
            reason: HeldReason::ProtectedPath,
            ..
        }
    ));
    for (item_id, expected_reason) in [("item-963", "too_large"), ("item-964", "protected_path")] {
        let reports = env_on
            .db()
            .list_factory_review_gate_reports(&env_on.pid, item_id)
            .expect("priority gate reports");
        assert_eq!(reports.len(), 1, "expected 1 report for {item_id}");
        let gate_report = &reports[0]["report"]["gateReport"];
        assert_eq!(gate_report["failure_reason"], expected_reason);
        assert!(
            gate_report["comment_policy_violations"]
                .as_u64()
                .is_some_and(|n| n >= 1),
            "expected comment_policy_violations >= 1 for {item_id}: {gate_report}"
        );
        assert!(
            !gate_report["comment_policy_summary"]
                .as_array()
                .expect("summary array")
                .is_empty(),
            "expected non-empty comment_policy_summary for {item_id}: {gate_report}"
        );
    }
    let p2 = env_on.pass().await;
    assert_eq!(p2.ready_items, 1);
    assert_eq!(env_on.item(962).state.stage(), ItemStage::Ready);
    env_on.finish().await;
}

#[tokio::test]
async fn safety_t4_daily_budget_pauses_new_starts_lets_inflight_finish_and_clears_across_midnight()
{
    let root = unique_temp_dir("safety-t4");
    let repo_dir = root.join("repo");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir git");
    let af_home = root.join("af-home");
    fs::create_dir_all(&af_home).expect("af home");
    let cost_mode_file = root.join("cost-mode");
    let cost_log_file = root.join("cost-calls.log");
    fs::write(&cost_mode_file, "exceeded").expect("write cost mode");
    let af_bin = root.join("fake-af-t4.sh");
    let sha = "e".repeat(40);
    let af_script = format!(
        r#"#!/bin/sh
case "$1" in
  host)
    printf '0190a1b2-c3d4-7e5f-8a9b-0000000000f4\n'
    ;;
  status)
    if [ "${{2-}}" = "--board" ]; then
      printf '{{"schema":"af-board/1","runs":[{{"run":"run-inflight-801","origin":"issue:801","request_id":"req-801","desired":"done","waiting":{{"kind":"none"}},"card_state":"READY_TO_MERGE"}}],"requests":[],"prs":[]}}\n'
    else
      printf '{{"summary":{{"schema":1,"run":"run-inflight-801","outcome":"done","run_done_event_sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","sha":"{sha}"}}}}\n'
    fi
    ;;
  cost)
    printf '%s\n' "$*" >> "{cost_log}"
    MODE=$(cat "{cost_mode}")
    if [ "$MODE" = "exceeded" ]; then
      printf '{{"format":"af-cost/1","currency":"USD","by":"run","summary":{{"calls":2,"usd":12.5,"known_usd":12.5,"usd_missing":0}},"calls":[],"groups":[{{"key":"run-inflight-801","calls":2,"usd":12.5,"known_usd":12.5,"usd_missing":0}}]}}\n'
    elif [ "$MODE" = "unknown" ]; then
      printf '{{"format":"af-cost/1","currency":"USD","by":"run","summary":{{"calls":1,"usd":null,"known_usd":5.0,"usd_missing":1}},"calls":[],"groups":[]}}\n'
    else
      printf '{{"format":"af-cost/1","currency":"USD","by":"run","summary":{{"calls":0,"usd":-0.0,"known_usd":-0.0,"usd_missing":0}},"calls":[],"groups":[]}}\n'
    fi
    ;;
  publish)
    printf '{{"url":"https://github.com/acme/demo/pull/801","number":801,"sha":"{sha}"}}\n'
    ;;
  start)
    printf '{{"run":"run-started-802"}}\n'
    ;;
  *)
    exit 99
    ;;
esac
"#,
        cost_mode = cost_mode_file.display(),
        cost_log = cost_log_file.display(),
        sha = sha
    );
    fs::write(&af_bin, af_script).expect("write af");
    fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod af");
    fs::write(
        af_home.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
    )
    .expect("tools lock");

    let gh = Arc::new(FakeGithub::new("maintainer"));
    let af_port: Arc<dyn AfPort> =
        Arc::new(AfInvokerPort::new(af_home).with_state_root(root.join("af-state")));
    let clock = Arc::new(FakeClock::with_utc_offset(1_764_946_500, 9 * 3600));
    let ports = FactoryPorts {
        github: gh.clone(),
        af: af_port,
        clock: clock.clone(),
        inbox: Arc::new(FakeInbox::new()),
    };
    let env = BuildEnv::with_opts(BuildEnvOpts {
        label: "safety-t4-env",
        root: root.clone(),
        gh_port: gh.clone(),
        gh_fake: gh,
        af_fake: Arc::new(FakeAf::new()),
        ports,
        clock: clock.clone(),
        limits: json!({ "dailyBudgetUsd": 10.0, "maxConcurrentBuilds": 1 }),
        use_db_inbox: false,
    })
    .await;

    env.seed(
        801,
        StageData::Building {
            request_id: "req-801".to_string(),
            run: Some("run-inflight-801".to_string()),
        },
        "req-801",
    );
    env.seed(
        802,
        StageData::Queued {
            request_id: "req-802".to_string(),
            resume_required: false,
        },
        "req-802",
    );
    env.gh.upsert_issue(
        &env.repo,
        issue(803, "maintainer", "Wait until midnight", 1_764_946_510),
    );

    let p1 = env.pass().await;
    assert_eq!(p1.phase, LoopPhase::Paused);
    assert_eq!(p1.builds_started, 0);
    assert_eq!(p1.intaken_queued, 0);
    assert_eq!(p1.runs_completed, 1);
    assert_eq!(p1.published_prs, 1);
    assert_eq!(env.item(802).state.stage(), ItemStage::Queued);
    assert!(
        env.db()
            .find_factory_item_state_by_work_key(&env.pid, "issue:acme/demo#803")
            .expect("lookup 803")
            .is_none()
    );
    let st1 = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("state1");
    assert_eq!(st1["loop"]["state"], "paused");
    assert_eq!(st1["loop"]["loop"]["pausedReason"], "daily_budget");
    assert_eq!(st1["loop"]["loop"]["spendToday"], 12.5);
    assert_eq!(st1["loop"]["loop"]["currentDay"], "2025-12-05");

    clock.advance(120);
    let p2 = env.pass().await;
    assert_eq!(p2.phase, LoopPhase::Paused);
    assert_eq!(p2.builds_started, 0);
    assert!(!p2.rolled_new_day);

    fs::write(&cost_mode_file, "unknown").expect("set unknown cost");
    clock.advance(600);
    let p3 = env.pass().await;
    assert!(p3.rolled_new_day);
    assert_eq!(p3.intaken_queued, 1);
    assert_eq!(p3.builds_started, 0);
    let st3 = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("state3");
    assert_eq!(st3["loop"]["loop"]["currentDay"], "2025-12-06");
    assert_eq!(st3["loop"]["loop"]["spendToday"], 0.0);
    assert_eq!(st3["loop"]["loop"]["pausedReason"], Value::Null);
    assert_eq!(env.item(802).state.stage(), ItemStage::Queued);
    assert_eq!(env.item(803).state.stage(), ItemStage::Queued);

    fs::write(&cost_mode_file, "zero").expect("set zero cost");
    let p4 = env.pass().await;
    assert_eq!(p4.builds_started, 1);
    assert_eq!(env.item(802).state.stage(), ItemStage::Building);
    assert_eq!(env.item(803).state.stage(), ItemStage::Queued);

    let cost_log = fs::read_to_string(&cost_log_file).expect("read cost log");
    let cost_lines: Vec<&str> = cost_log.lines().collect();
    assert!(
        cost_lines.contains(&"cost --since 2025-12-04T15:00:00Z --by run"),
        "expected KST 2025-12-05 midnight --since in cost calls: {cost_lines:?}"
    );
    assert!(
        cost_lines.contains(&"cost --since 2025-12-05T15:00:00Z --by run"),
        "expected KST 2025-12-06 midnight --since in cost calls: {cost_lines:?}"
    );

    env.finish().await;
}

#[tokio::test]
async fn safety_item_budget_holds_without_aborting_and_raises_high_priority_inbox() {
    let env = BuildEnv::new_with_db_inbox(
        "safety-item-budget",
        json!({
            "dailyBudgetUsd": 50.0,
            "itemBudgetUsd": 4.0,
            "maxConcurrentBuilds": 3,
            "maxOpenPrs": 3
        }),
    )
    .await;
    env.seed(
        811,
        StageData::Building {
            request_id: "req-811".to_string(),
            run: Some("run-811".to_string()),
        },
        "req-811",
    );
    env.seed(
        812,
        StageData::Building {
            request_id: "req-812".to_string(),
            run: Some("run-812".to_string()),
        },
        "req-812",
    );
    let sha_812 = "d".repeat(40);
    env.set_runs(vec![
        board_run("run-811", 811, BoardRunDesired::Done),
        board_run("run-812", 812, BoardRunDesired::Done),
    ]);
    env.af
        .set_run_done_sha(&RunId::new("run-812"), Ok(DoneSha::known(&sha_812)));
    env.af.set_publish(
        &RunId::new("run-812"),
        Ok(PublishOutcome::Opened {
            pr: PrRef {
                number: 812,
                url: "https://github.com/acme/demo/pull/812".to_string(),
                head_sha: sha_812,
            },
        }),
    );

    let mut by_run = std::collections::BTreeMap::new();
    by_run.insert("run-811".to_string(), 4.5);
    by_run.insert("run-812".to_string(), 1.5);
    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(1_764_892_800, 6.0, by_run)),
    );

    let p1 = env.pass().await;
    assert_eq!(p1.runs_completed, 1);
    assert_eq!(p1.published_prs, 1);
    assert_eq!(p1.aborted_runs, 0);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Abort { .. })),
        "H6 (ga) forbids af abort on item budget exceeded"
    );
    assert!(matches!(
        env.item(811).state.data,
        StageData::Held {
            reason: HeldReason::ItemBudget,
            ..
        }
    ));
    assert!(matches!(
        env.item(812).state.data,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            ..
        }
    ));

    let inbox_rows = get_inbox(&env, "open").await;
    let notice = inbox_rows
        .iter()
        .find(|row| row["itemId"] == "item-811")
        .expect("high priority item_budget inbox notice");
    assert_eq!(notice["kind"], "conflict");
    assert_eq!(notice["priority"], "high");

    let st = env.db().get_factory_project_state(&env.pid).expect("state");
    assert_eq!(st["loop"]["loop"]["consecutiveFailures"], 0);
    assert_eq!(st["loop"]["loop"]["pausedReason"], Value::Null);
    assert_eq!(st["loop"]["loop"]["spendToday"], 6.0);

    env.seed(
        813,
        StageData::Building {
            request_id: "req-813".to_string(),
            run: Some("run-813".to_string()),
        },
        "req-813",
    );
    env.seed(
        814,
        StageData::Building {
            request_id: "req-814".to_string(),
            run: Some("run-814".to_string()),
        },
        "req-814",
    );
    env.set_runs(vec![
        board_run("run-812", 812, BoardRunDesired::Live),
        board_run("run-813", 813, BoardRunDesired::Live),
        board_run("run-814", 814, BoardRunDesired::Live),
    ]);
    let mut partial_floor = std::collections::BTreeMap::new();
    partial_floor.insert("run-813".to_string(), 4.25);
    env.af.set_cost(
        &env.pid,
        Ok(af_desk_server::factory::ports::CostSnapshot {
            since: 1_764_892_800,
            total: af_desk_server::factory::ports::CostAmount::Unknown {
                reason: "usd_missing".to_string(),
            },
            total_known_floor_usd: Some(4.25),
            by_run_usd: std::collections::BTreeMap::new(),
            by_run_known_floor_usd: partial_floor,
        }),
    );
    env.af.set_run_cost(
        &RunId::new("run-814"),
        Ok(CostSnapshot::known(
            0,
            4.5,
            [("run-814".to_string(), 4.5)].into_iter().collect(),
        )),
    );
    env.af.clear_calls();
    let _p2 = env.pass().await;
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Abort { .. })),
        "H6 (ga) forbids af abort on partial-missing or cross-midnight item budget exceeded"
    );
    assert!(matches!(
        env.item(813).state.data,
        StageData::Held {
            reason: HeldReason::ItemBudget,
            ..
        }
    ));
    assert!(matches!(
        env.item(814).state.data,
        StageData::Held {
            reason: HeldReason::ItemBudget,
            ..
        }
    ));
    assert!(env.af.calls().iter().any(|c| matches!(
        c,
        AfCallRecord::CostRun { run, .. } if run.0 == "run-814"
    )));
    env.finish().await;
}

#[tokio::test]
async fn safety_t2_and_t14_consecutive_failures_pause_exclude_non_failures_and_resume() {
    let env = BuildEnv::new_with_db_inbox(
        "safety-t2-t14",
        json!({
            "dailyBudgetUsd": 50.0,
            "consecutiveFailureLimit": 3,
            "maxConcurrentBuilds": 3,
            "maxOpenPrs": 4
        }),
    )
    .await;

    env.seed(
        821,
        StageData::Building {
            request_id: "req-821".to_string(),
            run: Some("run-821".to_string()),
        },
        "req-821",
    );
    env.set_runs(vec![BoardRunEntry {
        provider: None,
        run: RunId::new("run-821"),
        origin: Some("issue:821".to_string()),
        request_id: Some("req-821".to_string()),
        desired: BoardRunDesired::Aborted,
        waiting: af_factory_core::WaitingKind::None,
        card_state: "FAILED".to_string(),
        done_sha: DoneSha::Unknown,
    }]);

    let p1 = env.pass().await;
    assert_eq!(p1.phase, LoopPhase::Idle);
    assert!(matches!(env.item(821).state.data, StageData::Failed { .. }));
    let st1 = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("state1");
    assert_eq!(st1["loop"]["loop"]["consecutiveFailures"], 1);
    assert_eq!(st1["loop"]["loop"]["pausedReason"], Value::Null);

    env.af.clear_calls();
    env.set_runs(vec![]);
    let p_no_retry = env.pass().await;
    assert_eq!(p_no_retry.builds_started, 0);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Start { .. })),
        "T2 must never auto-retry a failed run"
    );

    env.seed(
        822,
        StageData::Queued {
            request_id: "req-822".to_string(),
            resume_required: false,
        },
        "req-822",
    );
    env.af.enqueue_start(Ok(StartOutcome::Transient {
        code: "at_capacity".to_string(),
    }));
    let p_transient = env.pass().await;
    assert_eq!(p_transient.builds_started, 0);
    assert_eq!(env.item(822).state.stage(), ItemStage::Queued);
    let st_t = env.db().get_factory_project_state(&env.pid).expect("st_t");
    assert_eq!(st_t["loop"]["loop"]["consecutiveFailures"], 1);

    env.db()
        .update_project(&env.pid, &json!({ "noCommentPolicy": true }))
        .expect("enable noCommentPolicy");
    let sha_cp = "c".repeat(40);
    env.seed(
        823,
        StageData::Verifying {
            substage: VerifySubstage::Gates,
            run: "run-823".to_string(),
            done_sha: sha_cp.clone(),
            pr: Some(PrRef {
                number: 823,
                url: "https://github.com/acme/demo/pull/823".to_string(),
                head_sha: sha_cp.clone(),
            }),
            gates: None,
            ci_wait_since: None,
        },
        "req-823",
    );
    env.gh.upsert_pr(
        &env.repo,
        open_pr_snapshot(823, &sha_cp, CiSnapshot::default()),
    );
    env.af.set_diff(
        &env.pid,
        "main",
        &sha_cp,
        Ok("diff --git a/src/lib.rs b/src/lib.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/lib.rs\n@@ -0,0 +1,2 @@\n+// forbidden\n+pub fn cp() {}\n".to_string()),
    );
    env.af.enqueue_start(Ok(StartOutcome::Refused {
        code: "dirty_leader".to_string(),
    }));
    let _ = env.pass().await;
    assert!(matches!(
        env.item(823).state.data,
        StageData::Held {
            reason: HeldReason::CommentPolicy,
            ..
        }
    ));
    assert!(matches!(env.item(822).state.data, StageData::Failed { .. }));
    let st2 = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("state2");
    assert_eq!(st2["loop"]["loop"]["consecutiveFailures"], 2);
    assert_eq!(st2["loop"]["loop"]["pausedReason"], Value::Null);

    let sha_red = "b".repeat(40);
    let gate_ok = GateReport {
        passed: true,
        head_sha: sha_red.clone(),
        reviewable_lines: 5,
        reviewable_files: 1,
        protected_paths: Vec::new(),
        diff_integrity: DiffIntegrity::Complete,
        failure_reason: None,
        comment_policy_violations: 0,
        comment_policy_summary: Vec::new(),
    };
    env.seed(
        824,
        StageData::Verifying {
            substage: VerifySubstage::Ci,
            run: "run-824".to_string(),
            done_sha: sha_red.clone(),
            pr: Some(PrRef {
                number: 824,
                url: "https://github.com/acme/demo/pull/824".to_string(),
                head_sha: sha_red.clone(),
            }),
            gates: Some(gate_ok),
            ci_wait_since: Some(1_764_892_700),
        },
        "req-824",
    );
    env.gh.upsert_pr(
        &env.repo,
        open_pr_snapshot(
            824,
            &sha_red,
            CiSnapshot {
                checks: vec![CiCheckRun {
                    name: "ci".to_string(),
                    conclusion: CiCheckConclusion::Failure,
                }],
            },
        ),
    );
    env.seed(
        825,
        StageData::Queued {
            request_id: "req-825".to_string(),
            resume_required: false,
        },
        "req-825",
    );

    let p3 = env.pass().await;
    assert_eq!(p3.phase, LoopPhase::Paused);
    assert_eq!(p3.builds_started, 0);
    assert!(matches!(
        env.item(824).state.data,
        StageData::Held {
            reason: HeldReason::CiRed,
            ..
        }
    ));
    let st3 = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("state3");
    assert_eq!(st3["loop"]["state"], "paused");
    assert_eq!(st3["loop"]["loop"]["pausedReason"], "failures");
    assert_eq!(st3["loop"]["loop"]["consecutiveFailures"], 3);

    env.af.clear_calls();
    env.gh.upsert_issue(
        &env.repo,
        issue(
            826,
            "maintainer",
            "Blocked during failures pause",
            1_764_900_000,
        ),
    );
    env.clock.advance(86_400);
    let p_new_day = env.pass().await;
    assert_eq!(p_new_day.phase, LoopPhase::Paused);
    assert_eq!(p_new_day.intaken_queued, 0);
    assert_eq!(p_new_day.builds_started, 0);
    let st_day = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("st_day");
    assert_eq!(st_day["loop"]["loop"]["pausedReason"], "failures");
    assert_eq!(st_day["loop"]["loop"]["consecutiveFailures"], 3);

    env.post_ok(
        &format!("/api/projects/{}/factory/resume", env.pid),
        json!({}),
    )
    .await;
    let p_resumed = env.pass().await;
    assert_eq!(p_resumed.builds_started, 2);
    assert_eq!(p_resumed.intaken_queued, 1);
    assert_eq!(env.item(825).state.stage(), ItemStage::Building);
    assert_eq!(env.item(826).state.stage(), ItemStage::Building);
    let st_resumed = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("st_resumed");
    assert_eq!(st_resumed["loop"]["loop"]["consecutiveFailures"], 0);
    assert_eq!(st_resumed["loop"]["loop"]["pausedReason"], Value::Null);
    env.finish().await;
}

#[tokio::test]
async fn safety_t5_kill_switch_abort_pass_blocks_start_and_publish_until_resume() {
    let env = BuildEnv::new(
        "safety-t5",
        json!({ "dailyBudgetUsd": 30.0, "maxConcurrentBuilds": 3, "maxOpenPrs": 3 }),
    )
    .await;

    env.seed(
        831,
        StageData::Building {
            request_id: "req-831".to_string(),
            run: Some("run-831".to_string()),
        },
        "req-831",
    );
    env.seed(
        832,
        StageData::Held {
            reason: HeldReason::NeedsHuman,
            previous: Box::new(HeldPreviousStage::Building {
                request_id: "req-832".to_string(),
                run: Some("run-832".to_string()),
                run_confirmed_absent: false,
            }),
        },
        "req-832",
    );
    env.seed(
        833,
        StageData::Held {
            reason: HeldReason::ItemBudget,
            previous: Box::new(HeldPreviousStage::Building {
                request_id: "req-833".to_string(),
                run: Some("run-833".to_string()),
                run_confirmed_absent: false,
            }),
        },
        "req-833",
    );
    let sha_834 = "f".repeat(40);
    env.seed(
        834,
        StageData::Verifying {
            substage: VerifySubstage::Publish,
            run: "run-834".to_string(),
            done_sha: sha_834,
            pr: None,
            gates: None,
            ci_wait_since: None,
        },
        "req-834",
    );
    env.seed(
        835,
        StageData::Queued {
            request_id: "req-835".to_string(),
            resume_required: false,
        },
        "req-835",
    );
    env.set_runs(vec![
        board_run("run-831", 831, BoardRunDesired::Live),
        board_run("run-832", 832, BoardRunDesired::Live),
        board_run("run-833", 833, BoardRunDesired::Live),
        board_run("run-834", 834, BoardRunDesired::Done),
    ]);

    env.post_ok(
        &format!("/api/projects/{}/kill-switch", env.pid),
        json!({ "active": true }),
    )
    .await;

    let p_ks = env.pass().await;
    assert_eq!(p_ks.phase, LoopPhase::Stopped);
    assert_eq!(p_ks.stop_reason, Some(StopReason::ProjectKillSwitch));
    assert_eq!(p_ks.aborted_runs, 3);
    assert_eq!(p_ks.builds_started, 0);
    assert_eq!(p_ks.published_prs, 0);

    let calls = env.af.calls();
    assert!(
        !calls
            .iter()
            .any(|c| matches!(c, AfCallRecord::Start { .. }))
    );
    assert!(
        !calls
            .iter()
            .any(|c| matches!(c, AfCallRecord::Publish { .. }))
    );
    let aborts: Vec<(String, AbortCause)> = calls
        .into_iter()
        .filter_map(|c| match c {
            AfCallRecord::Abort { run, cause, .. } => Some((run.0, cause)),
            _ => None,
        })
        .collect();
    assert_eq!(
        aborts,
        vec![
            ("run-831".to_string(), AbortCause::User),
            ("run-832".to_string(), AbortCause::User),
            ("run-833".to_string(), AbortCause::User),
        ]
    );
    assert!(matches!(
        env.item(831).state.data,
        StageData::Queued {
            resume_required: true,
            ..
        }
    ));
    assert!(matches!(
        env.item(832).state.data,
        StageData::Queued {
            resume_required: true,
            ..
        }
    ));
    assert!(matches!(
        env.item(833).state.data,
        StageData::Held {
            reason: HeldReason::ItemBudget,
            ref previous,
        } if matches!(
            previous.as_ref(),
            HeldPreviousStage::Building {
                run: None,
                run_confirmed_absent: true,
                ..
            }
        )
    ));
    assert_eq!(env.item(835).state.stage(), ItemStage::Queued);

    env.af.clear_calls();
    env.set_runs(vec![board_run("run-834", 834, BoardRunDesired::Done)]);
    let p_still_stopped = env.pass().await;
    assert_eq!(
        p_still_stopped.stop_reason,
        Some(StopReason::ProjectKillSwitch)
    );
    assert_eq!(p_still_stopped.aborted_runs, 0);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Start { .. } | AfCallRecord::Publish { .. }))
    );

    let ks_rev = env
        .post_ok("/api/factory/kill-switch", json!({ "active": true }))
        .await["revision"]
        .as_u64()
        .expect("rev");
    env.post_ok(
        "/api/factory/kill-switch",
        json!({ "active": false, "expectedRevision": ks_rev }),
    )
    .await;
    env.post_ok(
        &format!("/api/projects/{}/factory/resume", env.pid),
        json!({}),
    )
    .await;
    assert!(matches!(
        env.item(831).state.data,
        StageData::Queued {
            resume_required: false,
            ..
        }
    ));
    assert!(matches!(
        env.item(832).state.data,
        StageData::Queued {
            resume_required: false,
            ..
        }
    ));

    env.af.set_publish(
        &RunId::new("run-834"),
        Ok(PublishOutcome::Opened {
            pr: PrRef {
                number: 834,
                url: "https://github.com/acme/demo/pull/834".to_string(),
                head_sha: "f".repeat(40),
            },
        }),
    );
    let p_resumed = env.pass().await;
    assert_eq!(p_resumed.published_prs, 1);
    assert_eq!(p_resumed.builds_started, 3);
    env.finish().await;
}

#[tokio::test]
async fn safety_cross_midnight_item_budget_uses_lifetime_without_double_counting_daily() {
    let env = BuildEnv::new_with_db_inbox(
        "safety-cross-midnight-lifetime",
        json!({
            "dailyBudgetUsd": 3.5,
            "itemBudgetUsd": 4.0,
            "maxConcurrentBuilds": 2,
            "maxOpenPrs": 2
        }),
    )
    .await;
    env.seed(
        841,
        StageData::Building {
            request_id: "req-841".to_string(),
            run: Some("run-841".to_string()),
        },
        "req-841",
    );
    env.set_runs(vec![board_run("run-841", 841, BoardRunDesired::Live)]);
    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(
            1_764_892_800,
            2.0,
            [("run-841".to_string(), 2.0)].into_iter().collect(),
        )),
    );
    env.af.set_run_cost(
        &RunId::new("run-841"),
        Ok(CostSnapshot::known(
            0,
            5.0,
            [("run-841".to_string(), 5.0)].into_iter().collect(),
        )),
    );

    let pass = env.pass().await;
    assert_eq!(pass.aborted_runs, 0);
    assert_eq!(pass.phase, LoopPhase::Idle);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Abort { .. })),
        "H6 (ga) forbids af abort on cross-midnight item budget exceeded"
    );
    assert!(env.af.calls().iter().any(|c| matches!(
        c,
        AfCallRecord::CostRun { run, .. } if run.0 == "run-841"
    )));
    assert!(matches!(
        env.item(841).state.data,
        StageData::Held {
            reason: HeldReason::ItemBudget,
            ..
        }
    ));
    let events = env
        .db()
        .list_factory_item_events(&env.pid, "item-841")
        .expect("item 841 events");
    let budget_event = events
        .iter()
        .rev()
        .find(|(_, ev, _)| ev["type"] == "item_budget_exceeded")
        .expect("item_budget_exceeded event");
    assert_eq!(budget_event.1["spent_usd"], 5.0);

    let st = env.db().get_factory_project_state(&env.pid).expect("state");
    assert_eq!(st["loop"]["state"], "idle");
    assert_eq!(st["loop"]["loop"]["spendToday"], 2.0);
    assert_eq!(st["loop"]["loop"]["pausedReason"], Value::Null);
    env.finish().await;
}

#[tokio::test]
async fn safety_partial_or_error_cost_run_preserves_known_lower_bound_hold() {
    let env = BuildEnv::new_with_db_inbox(
        "safety-partial-error-cost-run",
        json!({
            "dailyBudgetUsd": 50.0,
            "itemBudgetUsd": 4.0,
            "maxConcurrentBuilds": 4,
            "maxOpenPrs": 4
        }),
    )
    .await;
    for num in [851_u64, 852, 853] {
        env.seed(
            num,
            StageData::Building {
                request_id: format!("req-{num}"),
                run: Some(format!("run-{num}")),
            },
            &format!("req-{num}"),
        );
    }
    env.set_runs(vec![
        board_run("run-851", 851, BoardRunDesired::Live),
        board_run("run-852", 852, BoardRunDesired::Live),
        board_run("run-853", 853, BoardRunDesired::Live),
    ]);
    let mut today_by_run = std::collections::BTreeMap::new();
    today_by_run.insert("run-851".to_string(), 2.0);
    today_by_run.insert("run-852".to_string(), 4.5);
    today_by_run.insert("run-853".to_string(), 4.6);
    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(1_764_892_800, 11.1, today_by_run)),
    );

    let mut run851_floor = std::collections::BTreeMap::new();
    run851_floor.insert("run-851".to_string(), 5.0);
    env.af.set_run_cost(
        &RunId::new("run-851"),
        Ok(af_desk_server::factory::ports::CostSnapshot {
            since: 0,
            total: af_desk_server::factory::ports::CostAmount::Unknown {
                reason: "usd_missing".to_string(),
            },
            total_known_floor_usd: Some(5.0),
            by_run_usd: std::collections::BTreeMap::new(),
            by_run_known_floor_usd: run851_floor,
        }),
    );
    env.af.set_run_cost(
        &RunId::new("run-852"),
        Err(af_desk_server::factory::ports::PortError::CommandFailed {
            code: Some(2),
            message: "cost_run unavailable".to_string(),
        }),
    );
    env.af.set_run_cost(
        &RunId::new("run-853"),
        Ok(CostSnapshot::unknown(0, "partial")),
    );

    let pass = env.pass().await;
    assert_eq!(pass.aborted_runs, 0);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Abort { .. })),
        "H6 (ga) forbids af abort when item budget hold uses lower bound"
    );
    for (num, expected_spent) in [(851_u64, 5.0_f64), (852, 4.5), (853, 4.6)] {
        assert!(matches!(
            env.item(num).state.data,
            StageData::Held {
                reason: HeldReason::ItemBudget,
                ..
            }
        ));
        let events = env
            .db()
            .list_factory_item_events(&env.pid, &format!("item-{num}"))
            .expect("item events");
        let budget_event = events
            .iter()
            .rev()
            .find(|(_, ev, _)| ev["type"] == "item_budget_exceeded")
            .expect("item_budget_exceeded event");
        assert_eq!(budget_event.1["spent_usd"], expected_spent);
    }
    env.finish().await;
}

#[tokio::test]
async fn safety_idle_and_paused_ticks_refresh_spend_today_and_update_daily_budget_pause() {
    let env = BuildEnv::new_with_db_inbox(
        "safety-idle-paused-daily-budget",
        json!({
            "dailyBudgetUsd": 10.0,
            "maxConcurrentBuilds": 1,
            "maxOpenPrs": 2
        }),
    )
    .await;

    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(
            1_764_892_800,
            12.5,
            std::collections::BTreeMap::new(),
        )),
    );
    let p_idle_exceeded = env
        .srv
        .factory_supervisor()
        .expect("sup")
        .run_pass(&env.pid, PassTrigger::Scheduled)
        .await
        .expect("scheduled idle pass");
    assert_eq!(p_idle_exceeded.phase, LoopPhase::Paused);
    assert_eq!(p_idle_exceeded.builds_started, 0);
    let st_idle = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("st_idle");
    assert_eq!(st_idle["loop"]["state"], "paused");
    assert_eq!(st_idle["loop"]["loop"]["pausedReason"], "daily_budget");
    assert_eq!(st_idle["loop"]["loop"]["spendToday"], 12.5);

    env.seed(
        861,
        StageData::Queued {
            request_id: "req-861".to_string(),
            resume_required: false,
        },
        "req-861",
    );
    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(
            1_764_892_800,
            14.0,
            std::collections::BTreeMap::new(),
        )),
    );
    let p_paused_refresh = env.pass().await;
    assert_eq!(p_paused_refresh.phase, LoopPhase::Paused);
    assert_eq!(p_paused_refresh.builds_started, 0);
    assert_eq!(env.item(861).state.stage(), ItemStage::Queued);
    let st_paused = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("st_paused");
    assert_eq!(st_paused["loop"]["state"], "paused");
    assert_eq!(st_paused["loop"]["loop"]["pausedReason"], "daily_budget");
    assert_eq!(st_paused["loop"]["loop"]["spendToday"], 14.0);

    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::unknown(1_764_892_800, "usd_missing")),
    );
    let p_unknown = env.pass().await;
    assert_eq!(p_unknown.phase, LoopPhase::Paused);
    assert_eq!(p_unknown.builds_started, 0);
    let st_unknown = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("st_unknown");
    assert_eq!(st_unknown["loop"]["state"], "paused");
    assert_eq!(st_unknown["loop"]["loop"]["pausedReason"], "daily_budget");
    assert_eq!(st_unknown["loop"]["loop"]["spendToday"], 14.0);
    assert_eq!(
        st_unknown["loop"]["loop"]["lastError"],
        "cost_unknown: usd_missing"
    );

    env.af.set_cost(
        &env.pid,
        Err(PortError::CommandFailed {
            code: Some(2),
            message: "cost failed".to_string(),
        }),
    );
    let p_err = env.pass().await;
    assert_eq!(p_err.phase, LoopPhase::Paused);
    assert_eq!(p_err.builds_started, 0);
    let st_err = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("st_err");
    assert_eq!(st_err["loop"]["loop"]["pausedReason"], "daily_budget");
    assert_eq!(st_err["loop"]["loop"]["spendToday"], 14.0);

    let (st_put, _) = http_req(
        env.srv.port(),
        &env.token,
        Method::PUT,
        &format!("/api/projects/{}/autonomy", env.pid),
        Some(json!({
            "mode": "software_factory",
            "limits": { "dailyBudgetUsd": 25.0, "maxConcurrentBuilds": 1, "maxOpenPrs": 2 }
        })),
    )
    .await;
    assert_eq!(st_put, StatusCode::OK);
    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(
            1_764_892_800,
            14.0,
            std::collections::BTreeMap::new(),
        )),
    );
    let p_cleared = env.pass().await;
    assert_eq!(p_cleared.phase, LoopPhase::Building);
    assert_eq!(p_cleared.builds_started, 1);
    assert_eq!(env.item(861).state.stage(), ItemStage::Building);
    let st_cleared = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("st_cleared");
    assert_eq!(st_cleared["loop"]["state"], "building");
    assert_eq!(st_cleared["loop"]["loop"]["pausedReason"], Value::Null);
    assert_eq!(st_cleared["loop"]["loop"]["spendToday"], 14.0);
    assert_eq!(st_cleared["loop"]["loop"]["lastError"], Value::Null);

    env.db()
        .upsert_factory_loop_state(
            &env.pid,
            "paused",
            &json!({
                "pausedReason": "failures",
                "consecutiveFailures": 3,
                "spendToday": 14.0,
                "currentDay": "2025-12-05"
            }),
        )
        .expect("seed failures pause");
    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(
            1_764_892_800,
            15.0,
            std::collections::BTreeMap::new(),
        )),
    );
    let p_failures_kept = env.pass().await;
    assert_eq!(p_failures_kept.phase, LoopPhase::Paused);
    assert_eq!(p_failures_kept.builds_started, 0);
    let st_failures = env
        .db()
        .get_factory_project_state(&env.pid)
        .expect("st_failures");
    assert_eq!(st_failures["loop"]["loop"]["pausedReason"], "failures");
    assert_eq!(st_failures["loop"]["loop"]["spendToday"], 15.0);

    env.db()
        .set_project_factory_mode_at(
            &env.pid,
            "software_factory",
            Some(&json!({})),
            1_764_892_800,
        )
        .expect("clear daily budget");
    env.af.clear_calls();
    let p_no_budget = env.pass().await;
    assert_eq!(p_no_budget.phase, LoopPhase::Paused);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::CostSince { .. })),
        "unconfigured dailyBudgetUsd without itemBudgetUsd must not spawn cost_since"
    );

    env.finish().await;
}

#[tokio::test]
async fn retry_mode_semantics_and_structured_409_conflicts() {
    let env = BuildEnv::new("retry-modes-409", json!({ "dailyBudgetUsd": 25.0 })).await;

    let pr_ready = pr_ref(901, "sha-901");
    env.seed(
        901,
        StageData::Ready {
            run: "run-901".to_string(),
            done_sha: "sha-901".to_string(),
            pr: pr_ready.clone(),
            head_sha: "sha-901".to_string(),
        },
        "req-901",
    );
    let ready_row = env.item(901);

    let (st, bad_mode) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/{}/retry",
            env.pid, ready_row.id
        ),
        Some(json!({ "mode": "bogus" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_mode["error"]["code"], "invalid_retry_mode");

    let (st, rereviewed_ready) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/{}/retry",
            env.pid, ready_row.id
        ),
        Some(json!({ "mode": "rereview" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rereviewed_ready}");
    assert_eq!(rereviewed_ready["stage"], "verifying");
    assert_eq!(rereviewed_ready["item"]["data"]["substage"], "gates");
    assert_eq!(rereviewed_ready["item"]["data"]["pr"]["number"], 901);
    assert_eq!(rereviewed_ready["item"]["retry_count"], 1);

    let (st, rebuilt_verifying) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/{}/retry",
            env.pid, ready_row.id
        ),
        Some(json!({ "mode": "rebuild" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rebuilt_verifying}");
    assert_eq!(rebuilt_verifying["stage"], "queued");
    assert_eq!(rebuilt_verifying["item"]["retry_count"], 2);
    assert_ne!(rebuilt_verifying["item"]["last_request_id"], "req-901");

    let (st, queued_conflict) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/{}/retry",
            env.pid, ready_row.id
        ),
        Some(json!({ "mode": "rebuild" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        queued_conflict["error"]["code"],
        "invalid_factory_transition"
    );

    env.seed(
        902,
        StageData::Held {
            reason: HeldReason::CiRed,
            previous: Box::new(HeldPreviousStage::Verifying {
                substage: VerifySubstage::Ci,
                run: "run-902".to_string(),
                done_sha: "sha-902".to_string(),
                pr: Some(pr_ref(902, "sha-902")),
                gates: None,
                ci_wait_since: Some(1_764_892_800),
            }),
        },
        "req-902",
    );
    let held_pr_row = env.item(902);
    let (st, omitted_default_rereview) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/{}/retry",
            env.pid, held_pr_row.id
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{omitted_default_rereview}");
    assert_eq!(omitted_default_rereview["stage"], "verifying");
    assert_eq!(
        omitted_default_rereview["item"]["data"]["substage"],
        "gates"
    );

    env.seed(
        903,
        StageData::Failed {
            code: "review_limit".to_string(),
            aborted_by_human: false,
        },
        "req-903",
    );
    let failed_row = env.item(903);
    let (st, no_pr_err) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/{}/retry",
            env.pid, failed_row.id
        ),
        Some(json!({ "mode": "rereview" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(no_pr_err["error"]["code"], "no_open_pr");

    let (st, failed_default_rebuild) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/{}/retry",
            env.pid, failed_row.id
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{failed_default_rebuild}");
    assert_eq!(failed_default_rebuild["stage"], "queued");

    env.seed_build(904, "req-904", Some("run-904"));
    let building_row = env.item(904);
    let (st, live_run_err) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/{}/retry",
            env.pid, building_row.id
        ),
        Some(json!({ "mode": "rebuild" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(live_run_err["error"]["code"], "live_run_active");

    env.seed(
        905,
        StageData::Held {
            reason: HeldReason::IssueClosed,
            previous: Box::new(HeldPreviousStage::Building {
                request_id: "req-905".to_string(),
                run: None,
                run_confirmed_absent: false,
            }),
        },
        "req-905",
    );
    let unconfirmed_row = env.item(905);
    let (st, unconfirmed_err) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/{}/retry",
            env.pid, unconfirmed_row.id
        ),
        Some(json!({ "mode": "rebuild" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(unconfirmed_err["error"]["code"], "unconfirmed_build_run");

    env.seed(
        906,
        StageData::Merged {
            merge_sha: "merge-906".to_string(),
        },
        "req-906",
    );
    let merged_row = env.item(906);
    let (st, terminal_err) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/{}/retry",
            env.pid, merged_row.id
        ),
        Some(json!({ "mode": "rebuild" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(terminal_err["error"]["code"], "terminal_factory_item");

    env.db()
        .upsert_factory_item(
            &env.pid,
            Some("legacy-closed-pr"),
            "failed",
            "legacy-closed-pr",
            &json!({
                "id": "legacy-closed-pr",
                "workKey": "legacy-closed-pr",
                "stage": "failed",
                "pr": { "number": 907, "state": "closed", "merged": false }
            }),
        )
        .expect("seed legacy item with closed pr");
    let (st, legacy_closed_rereview) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/legacy-closed-pr/retry",
            env.pid
        ),
        Some(json!({ "mode": "rereview" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(legacy_closed_rereview["error"]["code"], "no_open_pr");

    let (st, legacy_closed_default) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!(
            "/api/projects/{}/factory/items/legacy-closed-pr/retry",
            env.pid
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_closed_default}");
    assert_eq!(legacy_closed_default["stage"], "queued");
    assert_eq!(legacy_closed_default["item"]["retryMode"], "rebuild");

    env.finish().await;
}

#[tokio::test]
async fn scout_and_tick_routes_execute_real_intake_and_report_accurate_counts() {
    let env = BuildEnv::new(
        "scout-tick-real",
        json!({ "dailyBudgetUsd": 40.0, "maxConcurrentBuilds": 1 }),
    )
    .await;

    let (st, scout_denied) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/scout", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(scout_denied["error"]["code"], "not_dark_factory_mode");

    let (st, _) = http_req(
        env.srv.port(),
        &env.token,
        Method::PUT,
        &format!("/api/projects/{}/autonomy", env.pid),
        Some(json!({
            "mode": "dark_factory",
            "limits": { "dailyBudgetUsd": 40.0, "maxConcurrentBuilds": 1 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    env.gh.upsert_issue(
        &env.repo,
        issue(801, "maintainer", "Scout trusted one", 1_764_892_810),
    );
    env.gh.upsert_issue(
        &env.repo,
        issue(802, "maintainer", "Scout trusted two", 1_764_892_820),
    );
    env.gh.upsert_issue(
        &env.repo,
        issue(803, "stranger", "Scout untrusted three", 1_764_892_830),
    );

    let (st, scout_resp) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/scout", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{scout_resp}");
    assert_eq!(scout_resp["action"], "scout");
    assert_eq!(scout_resp["executed"], true);
    assert_eq!(scout_resp["intakenQueued"], 2);
    assert_eq!(scout_resp["intakenIgnored"], 1);
    assert_eq!(scout_resp["buildsStarted"], 1);
    assert_eq!(scout_resp["queuedCount"], 1);
    assert_eq!(scout_resp["executedCount"], 4);
    assert_eq!(scout_resp["reason"], "");
    assert_eq!(scout_resp["loop"]["executed"], true);
    assert_eq!(scout_resp["loop"]["queuedCount"], 1);
    assert_eq!(scout_resp["loop"]["executedCount"], 4);
    assert_eq!(scout_resp["loop"]["intakenQueued"], 2);
    assert_eq!(scout_resp["loop"]["intakenIgnored"], 1);

    let (st, state_after_scout) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let scout_items = state_after_scout["items"].as_array().expect("items");
    assert_eq!(scout_items.len(), 3);
    assert_eq!(
        scout_items
            .iter()
            .filter(|i| i["stage"] == "queued")
            .count(),
        1
    );
    assert_eq!(
        scout_items
            .iter()
            .filter(|i| i["stage"] == "building")
            .count(),
        1
    );
    assert_eq!(
        scout_items
            .iter()
            .filter(|i| i["stage"] == "ignored")
            .count(),
        1
    );

    let (st, scout_noop) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/scout", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{scout_noop}");
    assert_eq!(scout_noop["executed"], false);
    assert_eq!(scout_noop["executedCount"], 0);
    assert_eq!(scout_noop["queuedCount"], 1);
    assert_eq!(scout_noop["intakenQueued"], 0);
    assert_eq!(scout_noop["buildsStarted"], 0);

    let item_801 = env.item(801);
    let run_801 = match &item_801.state.data {
        StageData::Building { run: Some(r), .. } => r.clone(),
        other => panic!("expected building run for 801, got {other:?}"),
    };
    env.af.set_run_done_sha(
        &RunId::new(&run_801),
        Ok(DoneSha::known("0123456789abcdef0123456789abcdef01234567")),
    );
    env.af.set_board(
        &env.pid,
        Ok(BoardSnapshot {
            runs: vec![BoardRunEntry {
                provider: None,
                run: RunId::new(&run_801),
                origin: Some("issue:acme/demo#801".to_string()),
                request_id: item_801.state.last_request_id.clone(),
                desired: BoardRunDesired::Done,
                waiting: WaitingKind::None,
                card_state: "DONE".to_string(),
                done_sha: DoneSha::known("0123456789abcdef0123456789abcdef01234567"),
            }],
            requests: Vec::new(),
            prs: Vec::new(),
            on_hold: false,
            capacity: None,
        }),
    );

    let (st, tick_resp) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_resp}");
    assert_eq!(tick_resp["action"], "tick");
    assert_eq!(tick_resp["executed"], true);
    assert_eq!(tick_resp["queuedCount"], 0);
    assert_eq!(tick_resp["buildsStarted"], 1);
    assert!(
        tick_resp["executedCount"].as_u64().is_some_and(|n| n >= 2),
        "expected executedCount >= 2, got {tick_resp}"
    );
    assert_eq!(tick_resp["loop"]["executed"], true);
    assert_eq!(tick_resp["loop"]["queuedCount"], 0);

    let item_802 = env.item(802);
    let run_802 = match &item_802.state.data {
        StageData::Building { run: Some(r), .. } => r.clone(),
        other => panic!("expected building run for 802, got {other:?}"),
    };
    env.af.set_board(
        &env.pid,
        Ok(BoardSnapshot {
            runs: vec![BoardRunEntry {
                provider: None,
                run: RunId::new(&run_802),
                origin: Some("issue:acme/demo#802".to_string()),
                request_id: item_802.state.last_request_id.clone(),
                desired: BoardRunDesired::Live,
                waiting: WaitingKind::None,
                card_state: "IDLE".to_string(),
                done_sha: DoneSha::Unknown,
            }],
            requests: Vec::new(),
            prs: Vec::new(),
            on_hold: false,
            capacity: None,
        }),
    );

    let (st, tick_idle) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_idle}");
    assert_eq!(tick_idle["executed"], false);
    assert_eq!(tick_idle["executedCount"], 0);
    assert_eq!(tick_idle["queuedCount"], 0);

    env.finish().await;
}

#[tokio::test]
async fn g72_spec_approval_producer_and_consumer_gate_builds_and_reconcile_inbox() {
    let env = BuildEnv::new_with_db_inbox(
        "g72-spec-approval",
        json!({
            "maxConcurrentBuilds": 1,
            "maxOpenPrs": 2,
            "dailyBudgetUsd": 50.0,
            "specApproval": true
        }),
    )
    .await;

    let (st, admitted) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/admit", env.pid),
        Some(json!({
            "workKey": "issue:acme/demo#972",
            "title": "Add spec approval gate"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{admitted}");
    let item_id = admitted["id"].as_str().expect("item id").to_string();

    let (st, tick1) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick1}");
    assert_eq!(tick1["executed"], true);
    assert_eq!(tick1["buildsStarted"], 0);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Start { .. })),
        "specApproval=true must block af start before approval"
    );

    let (st, item_after_tick1) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{item_id}", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(item_after_tick1["stage"], "building");
    assert_eq!(item_after_tick1["item"]["specApproval"]["state"], "pending");
    let v1_requested_at = item_after_tick1["item"]["specApproval"]["requestedAt"]
        .as_str()
        .expect("v1 requestedAt")
        .to_string();

    let open_inbox = get_inbox(&env, "open").await;
    assert_eq!(open_inbox.len(), 1);
    assert_eq!(open_inbox[0]["kind"], "spec_approval");

    let (st, tick_still_pending) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_still_pending}");
    assert_eq!(tick_still_pending["buildsStarted"], 0);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Start { .. }))
    );

    let (st, bad_ver) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{item_id}/spec", env.pid),
        Some(json!({
            "decision": "approve",
            "version": "not-a-timestamp"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_ver}");
    assert_eq!(bad_ver["error"]["code"], "invalid_request");

    let (st, empty_fb) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{item_id}/spec", env.pid),
        Some(json!({
            "decision": "request_changes",
            "feedback": "   ",
            "version": v1_requested_at
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{empty_fb}");
    assert_eq!(empty_fb["error"]["code"], "invalid_request");

    let (st, long_fb) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{item_id}/spec", env.pid),
        Some(json!({
            "decision": "request_changes",
            "feedback": format!("{} ", "x".repeat(4_000)),
            "version": v1_requested_at
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{long_fb}");
    assert_eq!(long_fb["error"]["code"], "invalid_request");

    let (st, req_changes) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{item_id}/spec", env.pid),
        Some(json!({
            "decision": "changes_requested",
            "feedback": "add rollback steps",
            "version": v1_requested_at
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{req_changes}");
    assert_eq!(
        req_changes["item"]["specApproval"]["state"],
        "changes_requested"
    );
    assert_eq!(req_changes["item"]["specApproval"]["rounds"], 1);
    assert_eq!(
        req_changes["item"]["specApproval"]["feedback"],
        "add rollback steps"
    );
    assert!(req_changes["item"]["specApproval"].get("sentAt").is_none());

    let (st, conflict_again) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{item_id}/spec", env.pid),
        Some(json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict_again}");
    assert_eq!(conflict_again["error"]["code"], "spec_not_pending");

    let (st, tick_changes) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_changes}");
    assert_eq!(tick_changes["executed"], true);
    assert_eq!(tick_changes["buildsStarted"], 0);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Start { .. }))
    );

    let (st, item_after_reask) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{item_id}", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{item_after_reask}");
    assert_eq!(item_after_reask["stage"], "building");
    assert_eq!(item_after_reask["item"]["specApproval"]["state"], "pending");
    assert_eq!(item_after_reask["item"]["specApproval"]["rounds"], 1);
    assert_eq!(
        item_after_reask["item"]["specApproval"]["feedback"],
        "add rollback steps"
    );
    let v2_requested_at = item_after_reask["item"]["specApproval"]["requestedAt"]
        .as_str()
        .expect("v2 requestedAt")
        .to_string();
    assert_ne!(
        v2_requested_at, v1_requested_at,
        "re-asked spec must advance requestedAt version"
    );
    assert!(
        item_after_reask["item"]["specApproval"]["sentAt"]
            .as_str()
            .is_some(),
        "re-asked spec must record sentAt"
    );
    let reask_inbox = get_inbox(&env, "open").await;
    assert_eq!(reask_inbox.len(), 1, "{reask_inbox:?}");
    assert_eq!(reask_inbox[0]["kind"], "spec_approval");
    let reask_body = reask_inbox[0]["body"].as_str().expect("reask inbox body");
    assert!(
        reask_body.contains("add rollback steps"),
        "re-opened inbox item must include revision feedback: {:?}",
        reask_inbox[0]
    );
    let inbox_id = reask_inbox[0]["id"].as_str().expect("inbox id").to_string();
    let summarized_body = format!("요약 문장\n\n{reask_body}");
    env.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE inbox_items SET body = ?2 WHERE id = ?1",
                [&inbox_id, &summarized_body],
            )?;
            Ok(())
        })
        .expect("inject utility summary");
    let (st, tick_same_round) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_same_round}");
    let kept_inbox = get_inbox(&env, "open").await;
    assert_eq!(
        kept_inbox[0]["body"].as_str(),
        Some(summarized_body.as_str())
    );

    let (st, stale_approve) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{item_id}/spec", env.pid),
        Some(json!({
            "decision": "approve",
            "version": v1_requested_at
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_approve}");
    assert_eq!(stale_approve["error"]["code"], "spec_changed");

    let (st, stale_changes) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{item_id}/spec", env.pid),
        Some(json!({
            "decision": "request_changes",
            "feedback": "stale overwrite",
            "version": v1_requested_at
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_changes}");
    assert_eq!(stale_changes["error"]["code"], "spec_changed");

    let (st, still_v2) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{item_id}", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{still_v2}");
    assert_eq!(still_v2["item"]["specApproval"]["state"], "pending");
    assert_eq!(
        still_v2["item"]["specApproval"]["requestedAt"],
        v2_requested_at
    );
    assert_eq!(
        still_v2["item"]["specApproval"]["feedback"],
        "add rollback steps"
    );

    let (st, req_changes_r2) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{item_id}/spec", env.pid),
        Some(json!({
            "decision": "request_changes",
            "feedback": "split the PR token sk-1234567890abcdef1234567890",
            "version": v2_requested_at
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{req_changes_r2}");
    let expected_redacted_r2 = af_redact::redact_sensitive_text_untruncated(
        "split the PR token sk-1234567890abcdef1234567890",
    );
    assert_eq!(req_changes_r2["item"]["specApproval"]["rounds"], 2);
    assert_eq!(
        req_changes_r2["item"]["specApproval"]["feedback"],
        expected_redacted_r2
    );
    assert!(!expected_redacted_r2.contains("sk-1234567890abcdef1234567890"));

    let (st, tick_r2) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_r2}");
    assert_eq!(tick_r2["buildsStarted"], 0);
    let (st, item_v3) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{item_id}", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{item_v3}");
    let v3_requested_at = item_v3["item"]["specApproval"]["requestedAt"]
        .as_str()
        .expect("v3 requestedAt")
        .to_string();
    assert_ne!(v3_requested_at, v2_requested_at);
    let r2_inbox = get_inbox(&env, "open").await;
    assert!(
        r2_inbox[0]["body"]
            .as_str()
            .is_some_and(|b| b.contains(&expected_redacted_r2)
                && !b.contains("sk-1234567890abcdef1234567890")),
        "r2 inbox must show redacted feedback: {:?}",
        r2_inbox[0]
    );

    let (st, approved) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{item_id}/spec", env.pid),
        Some(json!({
            "decision": "approve",
            "version": v3_requested_at
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    assert_eq!(approved["item"]["specApproval"]["state"], "approved");
    assert!(approved["item"]["specApproval"].get("sentAt").is_none());

    let (st, tick3) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick3}");
    assert_eq!(tick3["buildsStarted"], 1);
    let started_req = env
        .af
        .calls()
        .into_iter()
        .find_map(|c| match c {
            AfCallRecord::Start { request, .. } => Some(request),
            _ => None,
        })
        .expect("approved spec must start af build on next pass");
    assert_eq!(
        started_req.spec_feedback.as_deref(),
        Some(format!("1. add rollback steps\n2. {expected_redacted_r2}").as_str())
    );
    let (st, started_item) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{item_id}", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{started_item}");
    assert!(
        started_item["item"]["specApproval"]["sentAt"]
            .as_str()
            .is_some(),
        "approved spec must record sentAt once af start is accepted"
    );
    assert!(get_inbox(&env, "open").await.is_empty());

    env.finish().await;
}

#[tokio::test]
async fn spec_approval_edge_guards_legacy_updated_at_board_down_and_auto_approve() {
    let env = BuildEnv::new_with_db_inbox(
        "spec-approval-edges",
        json!({
            "maxConcurrentBuilds": 2,
            "maxOpenPrs": 2,
            "dailyBudgetUsd": 50.0,
            "specApproval": true
        }),
    )
    .await;

    let legacy_id = "legacy-spec-1".to_string();
    let legacy_v1 = "2026-12-20T10:00:00Z".to_string();
    let legacy_json = json!({
        "title": "Legacy spec item",
        "stage": "building",
        "trust": "trusted",
        "specApproval": {
            "state": "pending",
            "requestedAt": legacy_v1,
            "feedback": "prior raw sk-1234567890abcdef1234567890",
            "rounds": 0
        }
    })
    .to_string();
    let unsafe_no_trust_id = "legacy-no-trust".to_string();
    let unsafe_no_trust_json = json!({
        "title": "Legacy without trust",
        "stage": "building",
        "specApproval": {
            "state": "pending",
            "requestedAt": legacy_v1,
            "rounds": 0
        }
    })
    .to_string();
    let unsafe_data_run_id = "legacy-data-run".to_string();
    let unsafe_data_run_json = json!({
        "title": "Legacy with data.run",
        "stage": "building",
        "trust": "trusted",
        "run": null,
        "data": { "run": "run-982" },
        "specApproval": {
            "state": "pending",
            "requestedAt": legacy_v1,
            "rounds": 0
        }
    })
    .to_string();
    let unsafe_bad_key_id = "legacy-bad-key".to_string();
    let unsafe_bad_key_json = json!({
        "title": "Legacy bad work key",
        "stage": "building",
        "trust": "trusted",
        "specApproval": {
            "state": "pending",
            "requestedAt": legacy_v1,
            "rounds": 0
        }
    })
    .to_string();
    env.db()
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at) \
                 VALUES (?1, ?2, 'building', 'issue:acme/demo#980', ?3, 1, '2026-12-20T09:59:00Z', ?4)",
                [&legacy_id, &env.pid, &legacy_json, &legacy_v1],
            )?;
            conn.execute(
                "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at) \
                 VALUES (?1, ?2, 'building', 'issue:acme/demo#982', ?3, 1, '2026-12-20T09:59:00Z', ?4)",
                [&unsafe_no_trust_id, &env.pid, &unsafe_no_trust_json, &legacy_v1],
            )?;
            conn.execute(
                "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at) \
                 VALUES (?1, ?2, 'building', 'issue:acme/demo#983', ?3, 1, '2026-12-20T09:59:00Z', ?4)",
                [&unsafe_data_run_id, &env.pid, &unsafe_data_run_json, &legacy_v1],
            )?;
            conn.execute(
                "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at) \
                 VALUES (?1, ?2, 'building', 'custom:abc', ?3, 1, '2026-12-20T09:59:00Z', ?4)",
                [&unsafe_bad_key_id, &env.pid, &unsafe_bad_key_json, &legacy_v1],
            )?;
            Ok(())
        })
        .expect("seed legacy rows");

    for (unsafe_id, check_data_run) in [
        (&unsafe_no_trust_id, false),
        (&unsafe_data_run_id, true),
        (&unsafe_bad_key_id, false),
    ] {
        let (st, resp) = http_req(
            env.srv.port(),
            &env.token,
            Method::POST,
            &format!("/api/projects/{}/factory/items/{unsafe_id}/spec", env.pid),
            Some(json!({
                "decision": "request_changes",
                "feedback": "keep non-converted",
                "version": legacy_v1
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{unsafe_id}: {resp}");
        assert_eq!(resp["rev"], 2, "{unsafe_id}: {resp}");
        assert!(
            env.db()
                .get_factory_item_state(&env.pid, unsafe_id)
                .expect("read state")
                .is_none(),
            "{unsafe_id} must stay non-converted"
        );
        if check_data_run {
            assert_eq!(resp["item"]["data"]["run"], "run-982", "{resp}");
        }
    }

    let (st, stale_legacy) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{legacy_id}/spec", env.pid),
        Some(json!({
            "decision": "approve",
            "version": "2026-12-20T09:00:00Z"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_legacy}");
    assert_eq!(stale_legacy["error"]["code"], "spec_changed");

    let (st, legacy_changes) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{legacy_id}/spec", env.pid),
        Some(json!({
            "decision": "request_changes",
            "feedback": "legacy feedback",
            "version": legacy_v1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_changes}");
    assert_eq!(
        legacy_changes["item"]["specApproval"]["state"],
        "changes_requested"
    );
    assert!(
        env.db()
            .get_factory_item_state(&env.pid, &legacy_id)
            .expect("read upgraded state")
            .is_some(),
        "legacy row without run must upgrade to ItemState"
    );

    env.set_runs(vec![board_run(
        "run-existing-980",
        980,
        BoardRunDesired::Done,
    )]);
    let (st, tick_no_adopt) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_no_adopt}");
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Publish { .. })),
        "changes_requested must never adopt existing board run or publish"
    );
    let (st, legacy_reasked) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{legacy_id}", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_reasked}");
    assert_eq!(legacy_reasked["item"]["specApproval"]["state"], "pending");
    assert!(
        legacy_reasked["item"]["data"]["run"].is_null(),
        "run must remain null: {legacy_reasked}"
    );
    let legacy_v2 = legacy_reasked["item"]["specApproval"]["requestedAt"]
        .as_str()
        .expect("legacy v2")
        .to_string();
    env.set_runs(vec![]);

    let typed_updated_at = "2026-12-21T12:00:00Z".to_string();
    let typed_id = "typed-no-req-at".to_string();
    let typed_state = json!({
        "id": typed_id,
        "issue": {
            "repo": "acme/demo",
            "number": 981,
            "title": "Typed without requestedAt",
            "author": "alice",
            "labels": [],
            "created_at": 1000
        },
        "work_type": "feature",
        "trust": "trusted",
        "last_request_id": "req-981",
        "protected_touched": false,
        "retry_count": 0,
        "specApproval": {
            "state": "pending",
            "rounds": 0
        },
        "data": {
            "stage": "building",
            "request_id": "req-981",
            "run": null
        }
    })
    .to_string();
    env.db()
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at) \
                 VALUES (?1, ?2, 'building', 'issue:acme/demo#981', ?3, 1, '2026-12-21T11:59:00Z', ?4)",
                [&typed_id, &env.pid, &typed_state, &typed_updated_at],
            )?;
            Ok(())
        })
        .expect("seed typed row without requestedAt");

    let (st, typed_stale) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{typed_id}/spec", env.pid),
        Some(json!({
            "decision": "approve",
            "version": "2026-12-21T11:00:00Z"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{typed_stale}");
    assert_eq!(typed_stale["error"]["code"], "spec_changed");

    let (st, typed_changes) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{typed_id}/spec", env.pid),
        Some(json!({
            "decision": "request_changes",
            "feedback": "keep telemetry",
            "version": typed_updated_at
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{typed_changes}");
    assert_eq!(
        typed_changes["item"]["specApproval"]["state"],
        "changes_requested"
    );
    assert_eq!(
        typed_changes["item"]["specApproval"]["requestedAt"],
        typed_updated_at
    );

    let (st, legacy_c2) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{legacy_id}/spec", env.pid),
        Some(json!({
            "decision": "request_changes",
            "feedback": "reask during board outage",
            "version": legacy_v2
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_c2}");

    env.af.set_board(
        &env.pid,
        Err(PortError::CommandFailed {
            code: Some(1),
            message: "board unavailable".to_string(),
        }),
    );
    let (st, tick_no_board) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_no_board}");
    assert_eq!(tick_no_board["buildsStarted"], 0);
    let (st, legacy_after_outage) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{legacy_id}", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{legacy_after_outage}");
    assert_eq!(
        legacy_after_outage["item"]["specApproval"]["state"],
        "pending"
    );
    assert!(
        legacy_after_outage["item"]["specApproval"]["sentAt"]
            .as_str()
            .is_some()
    );

    let (st, typed_c2) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{typed_id}", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{typed_c2}");
    let typed_v2 = typed_c2["item"]["specApproval"]["requestedAt"]
        .as_str()
        .expect("typed v2")
        .to_string();
    let (st, _) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/items/{typed_id}/spec", env.pid),
        Some(json!({
            "decision": "request_changes",
            "feedback": "keep telemetry v2",
            "version": typed_v2
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = http_req(
        env.srv.port(),
        &env.token,
        Method::PUT,
        &format!("/api/projects/{}/autonomy", env.pid),
        Some(json!({
            "mode": "software_factory",
            "limits": {
                "maxConcurrentBuilds": 2,
                "maxOpenPrs": 2,
                "dailyBudgetUsd": 50.0,
                "specApproval": false
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    env.set_runs(vec![]);
    let (st, tick_auto) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/tick", env.pid),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tick_auto}");
    assert_eq!(tick_auto["buildsStarted"], 2);
    let (st, typed_after_auto) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{typed_id}", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{typed_after_auto}");
    assert_eq!(
        typed_after_auto["item"]["specApproval"]["state"],
        "approved"
    );
    assert_eq!(typed_after_auto["item"]["specApproval"]["by"], "auto");
    let typed_start = env
        .af
        .calls()
        .into_iter()
        .find_map(|c| match c {
            AfCallRecord::Start { request, .. } if request.origin == "issue:981" => Some(request),
            _ => None,
        })
        .expect("auto-approved changes_requested item must start");
    assert_eq!(
        typed_start.spec_feedback.as_deref(),
        Some("1. keep telemetry\n2. keep telemetry v2")
    );
    let legacy_fb_history = env
        .db()
        .list_factory_item_spec_feedback(&env.pid, &legacy_id)
        .expect("legacy feedback history");
    assert_eq!(legacy_fb_history.len(), 3, "{legacy_fb_history:?}");
    assert!(legacy_fb_history[0].contains("[REDACTED"));
    assert!(!legacy_fb_history[0].contains("sk-1234567890abcdef1234567890"));
    assert_eq!(legacy_fb_history[1], "legacy feedback");
    assert_eq!(legacy_fb_history[2], "reask during board outage");

    env.finish().await;
}

async fn factory_status(env: &BuildEnv) -> Value {
    let (st, body) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory", env.pid),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "GET factory -> {body}");
    body
}

#[tokio::test]
async fn start_throttle_reports_unverified_cost_only_and_clears_otherwise() {
    let env = BuildEnv::new("start-throttle", json!({ "dailyBudgetUsd": 20.0 })).await;
    env.gh.upsert_issue(
        &env.repo,
        issue(731, "maintainer", "Throttle", 1_764_892_810),
    );

    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::unknown(1_764_892_800, "usd_missing")),
    );
    assert_eq!(env.pass().await.builds_started, 0);
    assert!(env.starts().is_empty());
    let unknown = factory_status(&env).await;
    assert_eq!(
        unknown["startThrottle"],
        json!({ "reason": "cost_unknown", "detail": "usd_missing" })
    );
    assert_eq!(
        unknown["loop"]["loop"]["startThrottle"],
        unknown["startThrottle"]
    );

    env.af.set_cost(
        &env.pid,
        Err(PortError::CommandFailed {
            code: Some(1),
            message: "cost ledger unreadable".to_string(),
        }),
    );
    assert_eq!(env.pass().await.builds_started, 0);
    assert!(env.starts().is_empty());
    let failed = factory_status(&env).await;
    assert_eq!(failed["startThrottle"]["reason"], "cost_read_failed");
    assert!(
        failed["startThrottle"]["detail"]
            .as_str()
            .is_some_and(|d| d.contains("cost ledger unreadable")),
        "{}",
        failed["startThrottle"]
    );

    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(
            1_764_892_800,
            1.0,
            std::collections::BTreeMap::new(),
        )),
    );
    env.set_cap(1, 1);
    assert_eq!(env.pass().await.builds_started, 0);
    assert!(env.starts().is_empty());
    assert_eq!(env.item(731).state.stage(), ItemStage::Queued);
    let capped = factory_status(&env).await;
    assert_eq!(capped["startThrottle"], Value::Null);
    assert_eq!(capped["loop"]["loop"]["startThrottle"], Value::Null);

    env.set_cap(0, 5);
    assert_eq!(env.pass().await.builds_started, 1);
    assert_eq!(env.starts().len(), 1);
    assert_eq!(factory_status(&env).await["startThrottle"], Value::Null);
    env.finish().await;
}

async fn held_notice_body(env: &BuildEnv, num: u64) -> String {
    let sha = format!("{num:040}");
    seed_gates_item(env, num, &sha);
    let path = format!("secrets/{}api.key", "segment/".repeat(30));
    env.af
        .set_diff(&env.pid, "main", &sha, Ok(single_file_patch(&path)));
    let pass = env.pass().await;
    assert_eq!(pass.inbox_raised, 1);
    let item_id = format!("item-{num}");
    let body = get_inbox(env, "open")
        .await
        .into_iter()
        .find(|item| item["itemId"] == item_id.as_str())
        .and_then(|item| item["body"].as_str().map(ToString::to_string))
        .expect("held notice body");
    assert!(body.contains(&path), "{body}");
    body
}

async fn save_notice_settings(env: &BuildEnv, enabled: bool) {
    let (st, saved) = http_req(
        env.srv.port(),
        &env.token,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": { "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] },
            "utilityModel": {
                "provider": "claude",
                "model": "haiku-4.5",
                "jobs": { "noticeSummaries": enabled }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
}

#[tokio::test]
async fn factory_notice_summary_runs_the_utility_cli_and_falls_back() {
    let env = BuildEnv::new_with_db_inbox("notice-cli", json!({ "dailyBudgetUsd": 20.0 })).await;
    let (st, _) = put_vision(
        &env,
        "# Goals\n- Notice summaries\n\n# Protected Paths\n- secrets/**\n",
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let bin_dir = env.root.join("bin");
    let home_dir = env.root.join("cli-home");
    fs::create_dir_all(&bin_dir).expect("bin dir");
    fs::create_dir_all(&home_dir).expect("cli home");
    let root = env.root.display();
    let cli = bin_dir.join(SupportedProvider::Claude.descriptor().binary_name);
    fs::write(
        &cli,
        format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
case "$*" in
  *"utility job 'noticeSummaries'"*)
    echo noticeSummaries >> "{root}/utility.log"
    [ ! -f "{root}/utility-fails" ] || exit 1
    printf '%s\n' '{{"type":"result","result":"NOTICE_SUMMARY","session_id":"utility-1","usage":{{"input_tokens":5,"output_tokens":5}}}}'
    ;;
  *) exit 1 ;;
esac
"#
        ),
    )
    .expect("write utility cli");
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod utility cli");
    env.srv
        .set_test_provider_exec_env(Some(TestProviderExecEnv {
            bin_dir: bin_dir.clone(),
            home_dir: home_dir.clone(),
            child_env: BTreeMap::from([
                ("PATH".to_string(), bin_dir.display().to_string()),
                ("HOME".to_string(), home_dir.display().to_string()),
            ]),
            stripped_env_prefixes: vec!["ANTHROPIC_".to_string(), "CLAUDE_".to_string()],
        }));
    let calls = || {
        fs::read_to_string(env.root.join("utility.log"))
            .unwrap_or_default()
            .lines()
            .count()
    };

    save_notice_settings(&env, false).await;
    let off = held_notice_body(&env, 951).await;
    assert!(off.starts_with("보호 경로: "), "{off}");
    assert_eq!(calls(), 0);

    let settings_path = env.root.join("data").join("settings.json");
    save_notice_settings(&env, true).await;
    let raw = fs::read(&settings_path).expect("read settings");
    let mut settings: Value = serde_json::from_slice(&raw).expect("parse settings");
    settings["utilityModel"]["provider"] = json!("future-cli");
    settings["providers"]["allowlist"] = Value::Null;
    fs::write(&settings_path, settings.to_string()).expect("write settings");
    let unknown = held_notice_body(&env, 952).await;
    assert!(unknown.starts_with("보호 경로: "), "{unknown}");
    assert_eq!(calls(), 0);

    save_notice_settings(&env, true).await;
    fs::write(env.root.join("utility-fails"), "").expect("make the utility cli fail");
    let failed = held_notice_body(&env, 953).await;
    assert!(failed.starts_with("보호 경로: "), "{failed}");
    assert_eq!(calls(), 1);

    fs::remove_file(env.root.join("utility-fails")).expect("let the utility cli work");
    let on = held_notice_body(&env, 954).await;
    assert!(on.starts_with("NOTICE_SUMMARY\n\n보호 경로: "), "{on}");
    assert_eq!(calls(), 2);
    env.finish().await;
}

const UNSEEN_PROVIDER: &str = "provider-from-the-future";

fn set_default_provider(env: &BuildEnv, provider: Option<&str>) {
    env.db()
        .update_project(&env.pid, &json!({ "defaultProvider": provider }))
        .expect("set project default provider");
}

fn seed_legacy_default_provider(env: &BuildEnv, provider: &str) {
    let before = env
        .db()
        .get_project(&env.pid)
        .expect("read project before rejected default provider")
        .default_provider;
    let err = env
        .db()
        .update_project(&env.pid, &json!({ "defaultProvider": provider }))
        .expect_err("unregistered defaultProvider must be rejected");
    assert!(
        matches!(
            err,
            af_desk_db::DbError::InvalidInput {
                code: "unknown_provider",
                ..
            }
        ),
        "unexpected error for {provider}: {err:?}"
    );
    let after = env
        .db()
        .get_project(&env.pid)
        .expect("read project after rejected default provider")
        .default_provider;
    assert_eq!(after, before);
    env.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE projects SET default_provider = ?1 WHERE id = ?2",
                af_desk_db::rusqlite::params![provider, &env.pid],
            )?;
            Ok(())
        })
        .expect("seed legacy unregistered default provider");
}

fn set_provider_settings(env: &BuildEnv, patch: Value) {
    env.db()
        .patch_settings_json(&env.root.join("data"), &json!({ "providers": patch }))
        .expect("set provider settings");
}

fn coding_providers() -> Vec<&'static str> {
    SupportedProvider::ALL
        .into_iter()
        .filter(|p| p.descriptor().capabilities.af_coding_delegation)
        .map(|p| p.id())
        .collect()
}

fn other_providers() -> Vec<&'static str> {
    SupportedProvider::ALL
        .into_iter()
        .filter(|p| !p.descriptor().capabilities.af_coding_delegation)
        .map(|p| p.id())
        .collect()
}

fn recorded_run(run: &str, num: u64, req: &str, provider: Option<&str>) -> BoardRunEntry {
    BoardRunEntry {
        provider: provider.map(ToString::to_string),
        ..live_run(run, num, Some(req), WaitingKind::None)
    }
}

#[tokio::test]
async fn factory_unsupported_provider_starts_nothing() {
    let env = BuildEnv::new_with_db_inbox(
        "worker-refusal",
        json!({ "dailyBudgetUsd": 20.0, "maxConcurrentBuilds": 8, "maxOpenPrs": 8 }),
    )
    .await;
    env.gh
        .upsert_issue(&env.repo, issue(740, "maintainer", "First", 1_764_892_810));

    let mut refused: Vec<(&str, &str)> = other_providers()
        .into_iter()
        .map(|id| (id, "unsupported_af_coding_provider"))
        .collect();
    assert!(!refused.is_empty());
    refused.push((UNSEEN_PROVIDER, "unknown_provider"));
    for (provider, code) in refused {
        if code == "unknown_provider" {
            seed_legacy_default_provider(&env, provider);
        } else {
            set_default_provider(&env, Some(provider));
        }
        assert_eq!(env.pass().await.builds_started, 0);
        assert!(env.starts().is_empty(), "{provider} must not start");
        let row = env.item(740);
        assert_eq!(row.state.stage(), ItemStage::Queued);
        assert_eq!(row.state.provider, None);
        let status = factory_status(&env).await;
        let refusal = &status["workerRefusal"];
        assert_eq!(refusal["provider"], provider, "{status}");
        assert_eq!(refusal["code"], code);
        assert_eq!(status["startThrottle"], Value::Null);
        assert_eq!(status["loop"]["loop"]["consecutiveFailures"], 0);
        let open = get_inbox(&env, "open").await;
        assert_eq!(open.len(), 1, "{open:?}");
        assert_eq!(open[0]["kind"], "message");
        let title = open[0]["title"].as_str().expect("title");
        assert!(title.contains(refusal["message"].as_str().expect("message")));
    }

    let mut started = Vec::new();
    for (offset, provider) in (0_u64..).zip(coding_providers()) {
        set_default_provider(&env, Some(provider));
        let number = 740 + offset;
        env.gh.upsert_issue(
            &env.repo,
            issue(number, "maintainer", "Supported", 1_764_892_810),
        );
        assert_eq!(env.pass().await.builds_started, 1, "{provider}");
        assert_eq!(env.item(number).state.provider.as_deref(), Some(provider));
        started.push(provider.to_string());
        let status = factory_status(&env).await;
        assert_eq!(status["workerRefusal"], Value::Null);
    }
    let sent: Vec<String> = env.starts().into_iter().map(|s| s.provider).collect();
    assert_eq!(sent, started);
    assert!(get_inbox(&env, "open").await.is_empty());
    env.finish().await;
}

#[tokio::test]
async fn factory_retry_keeps_selected_provider() {
    let providers = coding_providers();
    for (first, changed) in [(providers[0], providers[1]), (providers[1], providers[0])] {
        let env = BuildEnv::new("worker-retry", json!({ "dailyBudgetUsd": 20.0 })).await;
        set_default_provider(&env, Some(first));
        env.gh
            .upsert_issue(&env.repo, issue(741, "maintainer", "Retry", 1_764_892_810));
        env.af
            .enqueue_start(Err(PortError::TimedOut("lost answer".to_string())));
        assert_eq!(env.pass().await.builds_started, 0);

        set_default_provider(&env, Some(changed));
        assert_eq!(env.pass().await.builds_started, 1);
        let row = env.item(741);
        let run = row.state.live_build_run().expect("run").to_string();
        let req = row.state.last_request_id.clone().expect("request");

        let mut aborted = recorded_run(&run, 741, &req, Some(first));
        aborted.desired = BoardRunDesired::Aborted;
        aborted.card_state = "ABORTED".to_string();
        env.set_runs(vec![aborted]);
        env.pass().await;
        env.post_ok(
            &format!("/api/projects/{}/factory/items/{}/retry", env.pid, row.id),
            json!({}),
        )
        .await;
        assert_eq!(env.pass().await.builds_started, 1);

        let starts = env.starts();
        assert_eq!(starts.len(), 3);
        assert_eq!(starts[0].request_id, starts[1].request_id);
        assert_ne!(starts[1].request_id, starts[2].request_id);
        assert!(starts.iter().all(|s| s.provider == first), "{starts:?}");
        env.finish().await;
    }
}

#[tokio::test]
async fn unstarted_build_returns_to_the_queue_when_its_provider_is_refused() {
    let env = BuildEnv::new("worker-unstarted", json!({ "dailyBudgetUsd": 20.0 })).await;
    let provider = coding_providers()[0];
    set_default_provider(&env, Some(provider));
    env.gh
        .upsert_issue(&env.repo, issue(742, "maintainer", "Off", 1_764_892_810));
    env.af
        .enqueue_start(Err(PortError::TimedOut("lost answer".to_string())));
    env.pass().await;
    let req = env.item(742).state.last_request_id;
    set_provider_settings(&env, json!({ "disabled": [provider] }));
    env.af.clear_calls();

    assert_eq!(env.pass().await.builds_started, 0);
    assert!(env.starts().is_empty());
    assert_eq!(env.item(742).state.stage(), ItemStage::Queued);
    let status = factory_status(&env).await;
    assert_eq!(status["workerRefusal"]["code"], "provider_disabled");
    assert_eq!(status["loop"]["loop"]["consecutiveFailures"], 0);

    set_provider_settings(&env, json!({ "disabled": [] }));
    assert_eq!(env.pass().await.builds_started, 1);
    assert_eq!(env.starts().len(), 1);
    assert_eq!(Some(env.starts()[0].request_id.clone()), req);
    env.finish().await;
}

#[tokio::test]
async fn unrecorded_run_keeps_running_with_notice() {
    let env =
        BuildEnv::new_with_db_inbox("worker-unrecorded", json!({ "dailyBudgetUsd": 20.0 })).await;
    env.seed_build(743, "req-743", Some("run-743"));
    env.set_runs(vec![recorded_run("run-743", 743, "req-743", None)]);

    env.pass().await;
    assert_eq!(env.item(743).state.live_build_run(), Some("run-743"));
    assert_eq!(env.item(743).state.provider, None);
    assert!(
        !env.af
            .calls()
            .iter()
            .any(|c| matches!(c, AfCallRecord::Abort { .. } | AfCallRecord::Start { .. }))
    );
    let open = get_inbox(&env, "open").await;
    assert_eq!(open.len(), 1, "{open:?}");
    let worker = SupportedProvider::unrecorded_worker().expect("fallback worker");
    let title = open[0]["title"].as_str().expect("title");
    assert!(title.contains(worker.descriptor().display_name), "{title}");
    assert!(title.contains("#743"), "{title}");

    env.af
        .set_board(&env.pid, Err(PortError::TimedOut("board".to_string())));
    env.pass().await;
    assert_eq!(get_inbox(&env, "open").await.len(), 1);

    env.set_runs(vec![recorded_run("run-743", 743, "req-743", None)]);
    let key = format!("unrecorded:{}", env.item(743).id);
    let blocked = json!({ "workerNotices": { key: "blocked before the restart" } });
    let db = env.db();
    let state = db
        .get_factory_loop_row(&env.pid)
        .expect("loop row")
        .expect("saved loop")
        .state;
    db.merge_factory_loop_state_checking_resume(&env.pid, 0, &state, &blocked, &state, &blocked)
        .expect("seed the notice state");
    let (_stop, stop_rx) = watch::channel(false);
    env.srv
        .factory_supervisor()
        .expect("supervisor")
        .set_attach_supervisor(Some(AfAttachSupervisor::new(
            env.root.join("attach-home"),
            HostRuntimeState::new(HostMode::Normal).mode_handle(),
            None,
            stop_rx,
            AfAttachConfig::default(),
        )));
    env.pass().await;
    let saved = db
        .get_factory_loop_row(&env.pid)
        .expect("loop row")
        .expect("saved loop");
    assert_eq!(saved.loop_data["workerNotices"], blocked["workerNotices"]);

    let recorded = coding_providers()
        .into_iter()
        .find(|id| *id != worker.id())
        .expect("another coding provider");
    env.set_runs(vec![recorded_run(
        "run-743",
        743,
        "req-743",
        Some(recorded),
    )]);
    env.pass().await;
    assert_eq!(env.item(743).state.provider.as_deref(), Some(recorded));
    assert_eq!(env.item(743).state.live_build_run(), Some("run-743"));
    assert!(get_inbox(&env, "open").await.is_empty());
    env.finish().await;
}

#[tokio::test]
async fn null_project_default_uses_global() {
    for provider in coding_providers() {
        let env = BuildEnv::new("worker-global", json!({ "dailyBudgetUsd": 20.0 })).await;
        set_default_provider(&env, None);
        set_provider_settings(&env, json!({ "default": provider }));
        env.gh
            .upsert_issue(&env.repo, issue(744, "maintainer", "Global", 1_764_892_810));
        assert_eq!(env.pass().await.builds_started, 1);
        let starts = env.starts();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].provider, provider);
        env.finish().await;
    }
}

#[tokio::test]
async fn worker_refusal_inbox_deduped() {
    let env = BuildEnv::new_with_db_inbox(
        "worker-inbox",
        json!({ "dailyBudgetUsd": 20.0, "maxConcurrentBuilds": 4 }),
    )
    .await;
    seed_legacy_default_provider(&env, UNSEEN_PROVIDER);
    for number in [745, 746] {
        env.gh.upsert_issue(
            &env.repo,
            issue(number, "maintainer", "Waiting", 1_764_892_810),
        );
    }
    env.pass().await;
    env.pass().await;
    let open = get_inbox(&env, "open").await;
    assert_eq!(open.len(), 1, "{open:?}");
    let first_id = open[0]["id"].as_str().expect("id").to_string();

    let dismissed = env
        .post_ok("/api/inbox/dismiss", json!({ "ids": [first_id.clone()] }))
        .await;
    assert_eq!(dismissed["updated"], 1, "{dismissed}");
    env.pass().await;
    assert!(get_inbox(&env, "open").await.is_empty());

    seed_legacy_default_provider(&env, "another-unseen-provider");
    env.pass().await;
    let open = get_inbox(&env, "open").await;
    assert_eq!(open.len(), 1, "{open:?}");
    assert_ne!(open[0]["id"], first_id.as_str());

    env.gh
        .set_viewer_login(Err(PortError::GhUnauthenticated(None, "out".to_string())));
    env.clock.advance(DEFAULT_VIEWER_LOGIN_TTL_SECS + 1);
    set_default_provider(&env, Some(coding_providers()[0]));
    assert_eq!(
        env.pass().await.worker,
        FactoryWorkerStatus::gh_unauthenticated()
    );
    assert!(get_inbox(&env, "open").await.is_empty());
    assert_eq!(factory_status(&env).await["workerRefusal"], Value::Null);
    env.gh.set_viewer_login(Ok("maintainer".to_string()));
    seed_legacy_default_provider(&env, "third-unseen-provider");
    env.pass().await;
    assert_eq!(get_inbox(&env, "open").await.len(), 1);

    let (st, _) = http_req(
        env.srv.port(),
        &env.token,
        Method::PUT,
        &format!("/api/projects/{}/autonomy", env.pid),
        Some(json!({ "mode": "manual" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(get_inbox(&env, "open").await.is_empty());
    assert_eq!(factory_status(&env).await["workerRefusal"], Value::Null);
    env.finish().await;
}

#[tokio::test]
async fn paused_factory_keeps_the_pause_reason_and_does_not_judge_the_worker() {
    let env = BuildEnv::new("worker-paused", json!({ "dailyBudgetUsd": 20.0 })).await;
    seed_legacy_default_provider(&env, UNSEEN_PROVIDER);
    env.gh
        .upsert_issue(&env.repo, issue(747, "maintainer", "Paused", 1_764_892_810));
    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(
            1_764_892_800,
            21.0,
            std::collections::BTreeMap::new(),
        )),
    );
    env.pass().await;
    let paused = factory_status(&env).await;
    assert_eq!(paused["loop"]["loop"]["pausedReason"], "daily_budget");
    assert_eq!(paused["workerRefusal"], Value::Null);
    assert!(env.starts().is_empty());
    env.finish().await;
}

#[tokio::test]
async fn paused_factory_clears_a_refusal_that_no_longer_applies() {
    let env =
        BuildEnv::new_with_db_inbox("worker-paused-clear", json!({ "dailyBudgetUsd": 20.0 })).await;
    seed_legacy_default_provider(&env, UNSEEN_PROVIDER);
    env.gh
        .upsert_issue(&env.repo, issue(748, "maintainer", "Paused", 1_764_892_810));
    env.pass().await;
    assert_eq!(
        factory_status(&env).await["workerRefusal"]["code"],
        "unknown_provider"
    );

    env.af.set_cost(
        &env.pid,
        Ok(CostSnapshot::known(
            1_764_892_800,
            21.0,
            std::collections::BTreeMap::new(),
        )),
    );
    env.pass().await;
    let paused = factory_status(&env).await;
    assert_eq!(paused["loop"]["loop"]["pausedReason"], "daily_budget");
    assert_eq!(paused["workerRefusal"]["code"], "unknown_provider");

    set_default_provider(&env, Some(coding_providers()[0]));
    env.pass().await;
    let cleared = factory_status(&env).await;
    assert_eq!(cleared["loop"]["loop"]["pausedReason"], "daily_budget");
    assert_eq!(cleared["workerRefusal"], Value::Null);
    let open = get_inbox(&env, "open").await;
    assert!(
        open.iter().all(|entry| !entry["title"]
            .as_str()
            .is_some_and(|title| title.contains(UNSEEN_PROVIDER))),
        "{open:?}"
    );
    assert!(env.starts().is_empty());
    env.finish().await;
}

#[tokio::test]
async fn an_item_waiting_for_plan_approval_is_not_refused_yet() {
    let env = BuildEnv::new(
        "worker-spec-wait",
        json!({ "dailyBudgetUsd": 20.0, "specApproval": true }),
    )
    .await;
    seed_legacy_default_provider(&env, UNSEEN_PROVIDER);
    env.gh
        .upsert_issue(&env.repo, issue(749, "maintainer", "Plan", 1_764_892_810));
    env.pass().await;
    assert_eq!(factory_status(&env).await["workerRefusal"], Value::Null);
    env.pass().await;
    assert_eq!(factory_status(&env).await["workerRefusal"], Value::Null);
    assert!(env.starts().is_empty());
    env.finish().await;
}

#[tokio::test]
async fn max_fix_attempts_config_validation_and_item_api_fields() {
    let env = BuildEnv::new("max-fix-attempts-api", json!({ "dailyBudgetUsd": 20.0 })).await;

    for bad_limits in [
        json!({ "dailyBudgetUsd": 20.0, "maxFixAttempts": 3 }),
        json!({ "dailyBudgetUsd": 20.0, "maxFixAttempts": -1 }),
    ] {
        let (st, err) = http_req(
            env.srv.port(),
            &env.token,
            Method::PUT,
            &format!("/api/projects/{}/autonomy", env.pid),
            Some(json!({ "mode": "software_factory", "limits": bad_limits })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_request");

        let (st, err) = http_req(
            env.srv.port(),
            &env.token,
            Method::PATCH,
            &format!("/api/projects/{}", env.pid),
            Some(json!({ "factoryLimits": bad_limits })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_request");
    }

    let (st, ok_zero) = http_req(
        env.srv.port(),
        &env.token,
        Method::PUT,
        &format!("/api/projects/{}/autonomy", env.pid),
        Some(json!({
            "mode": "software_factory",
            "limits": { "dailyBudgetUsd": 20.0, "maxFixAttempts": 0 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok_zero}");

    let (st, ok_two) = http_req(
        env.srv.port(),
        &env.token,
        Method::PUT,
        &format!("/api/projects/{}/autonomy", env.pid),
        Some(json!({
            "mode": "software_factory",
            "limits": { "dailyBudgetUsd": 20.0, "maxFixAttempts": 2 }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ok_two}");

    env.seed_build(951, "req-951", Some("run-951"));
    let row = env.item(951);
    let (st, detail) = http_req(
        env.srv.port(),
        &env.token,
        Method::GET,
        &format!("/api/projects/{}/factory/items/{}", env.pid, row.id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    assert_eq!(detail["item"]["fixAttempts"], 0);
    assert_eq!(detail["item"]["attempts"], 0);
    assert_eq!(detail["item"]["maxFixAttempts"], 2);
    assert_eq!(detail["item"]["work_type"], "bug");
    assert_eq!(detail["item"]["workType"], "bug");
    assert_eq!(detail["item"]["step"], "building");

    env.db()
        .set_project_factory_mode(
            &env.pid,
            "software_factory",
            Some(&json!({
                "dailyBudgetUsd": 20.0,
                "maxFixAttempts": 9
            })),
        )
        .expect("seed legacy maxFixAttempts > 2");
    let (st, mode_only) = http_req(
        env.srv.port(),
        &env.token,
        Method::PUT,
        &format!("/api/projects/{}/autonomy", env.pid),
        Some(json!({ "mode": "software_factory" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{mode_only}");

    let (st, admitted) = http_req(
        env.srv.port(),
        &env.token,
        Method::POST,
        &format!("/api/projects/{}/factory/admit", env.pid),
        Some(json!({
            "workKey": "issue:acme/demo#952",
            "title": "Admitted meta",
            "workType": "docs"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{admitted}");
    assert_eq!(admitted["item"]["fixAttempts"], 0);
    assert_eq!(admitted["item"]["attempts"], 0);
    assert_eq!(admitted["item"]["maxFixAttempts"], 2);
    assert_eq!(admitted["item"]["workType"], "docs");
    assert_eq!(admitted["item"]["step"], "queued");

    env.finish().await;
}
