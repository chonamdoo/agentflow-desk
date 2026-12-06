#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use af_journey_runner::fake_cli::{
    FakeCliStateConfig, FakeProviderSpec, SUPPORTED_PROVIDERS, update_af_board_state,
};
use af_journey_runner::sandbox::{OutOfProcessSandbox, RunnerPaths, SandboxLaunchConfig};
use af_journey_runner::schema::GitRepoFixture;
use http::{Method, StatusCode};
use serde_json::{Value, json};

fn ensure_paths() -> RunnerPaths {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("root");
    let runner_bin = PathBuf::from(env!("CARGO_BIN_EXE_af-journey-runner"));
    let server_bin = BIN
        .get_or_init(|| {
            if let Ok(raw) = std::env::var("AFDESK_SERVER_BIN")
                && !raw.trim().is_empty()
            {
                return PathBuf::from(raw.trim());
            }
            let mf = root.join("server-rs/Cargo.toml").display().to_string();
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let st = Command::new(cargo)
                .args(["build", "--locked", "--quiet", "--manifest-path", &mf])
                .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
                .status()
                .expect("cargo build");
            assert!(st.success());
            let name = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
            runner_bin.parent().expect("dir").join(name)
        })
        .clone();
    assert!(server_bin.is_file());
    let migrations_dir = root.join("server-rs/crates/af-desk-db/migrations");
    RunnerPaths {
        server_bin,
        runner_bin,
        migrations_dir,
        fixtures_dir: None,
    }
}

fn run_fake_af_cost_stdout(runner_bin: &Path, state_dir: &Path, extra_args: &[&str]) -> Value {
    let mut args = vec![
        "fake-af".to_string(),
        "--state-dir".to_string(),
        state_dir.display().to_string(),
        "--".to_string(),
        "cost".to_string(),
    ];
    args.extend(extra_args.iter().map(|s| (*s).to_string()));
    let out = Command::new(runner_bin)
        .args(&args)
        .output()
        .expect("run fake-af cost");
    assert!(
        out.status.success(),
        "fake-af cost failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse fake-af cost json")
}

#[test]
fn fake_af_cost_cli_emits_known_and_unknown_af_cost_v1() {
    let paths = ensure_paths();
    let root = std::env::temp_dir().join(format!("af-j09-cost-cli-{}", std::process::id()));
    let state_dir = root.join("fake");
    fs::create_dir_all(&state_dir).expect("mkdir state_dir");
    let cfg = FakeCliStateConfig {
        sandbox_root: root.display().to_string(),
        providers: BTreeMap::new(),
        audit_env: false,
    };
    fs::write(
        state_dir.join("state.json"),
        serde_json::to_vec(&cfg).expect("serialize state"),
    )
    .expect("write state.json");

    let default_json = run_fake_af_cost_stdout(
        &paths.runner_bin,
        &state_dir,
        &["--since", "2026-01-01T00:00:00Z", "--by", "run"],
    );
    assert_eq!(default_json["format"], "af-cost/1");
    assert_eq!(default_json["currency"], "USD");
    assert_eq!(default_json["by"], "run");
    assert_eq!(default_json["summary"]["calls"], 0);
    assert_eq!(default_json["summary"]["usd"], 0.0);
    assert_eq!(default_json["summary"]["known_usd"], 0.0);
    assert_eq!(default_json["summary"]["usd_missing"], 0);
    assert_eq!(default_json["calls"], json!([]));
    assert_eq!(default_json["groups"], json!([]));

    update_af_board_state(&state_dir, |board| {
        board.cost_usd = Some(3.25);
    })
    .expect("set cost_usd");
    let run_json = run_fake_af_cost_stdout(
        &paths.runner_bin,
        &state_dir,
        &["--run", "run-abc", "--by", "run"],
    );
    assert_eq!(run_json["summary"]["calls"], 1);
    assert_eq!(run_json["summary"]["usd"], 3.25);
    assert_eq!(run_json["summary"]["known_usd"], 3.25);
    assert_eq!(run_json["summary"]["usd_missing"], 0);
    assert_eq!(
        run_json["groups"],
        json!([{"key": "run-abc", "usd": 3.25, "known_usd": 3.25, "usd_missing": 0}])
    );

    update_af_board_state(&state_dir, |board| {
        board.cost_unknown = true;
    })
    .expect("set cost_unknown");
    let unknown_json = run_fake_af_cost_stdout(
        &paths.runner_bin,
        &state_dir,
        &["--since", "2026-01-01T00:00:00Z", "--by", "run"],
    );
    assert_eq!(unknown_json["format"], "af-cost/1");
    assert_eq!(unknown_json["currency"], "USD");
    assert_eq!(unknown_json["by"], "run");
    assert_eq!(unknown_json["summary"]["calls"], 1);
    assert!(unknown_json["summary"]["usd"].is_null());
    assert_eq!(unknown_json["summary"]["known_usd"], 0.0);
    assert_eq!(unknown_json["summary"]["usd_missing"], 1);
    assert_eq!(
        unknown_json["calls"],
        json!([{"run": "run-unknown", "usd": Value::Null}])
    );
    assert_eq!(unknown_json["groups"], json!([]));

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn factory_tick_throttles_cost_unknown_and_allows_start_when_cost_known() {
    let paths = ensure_paths();
    let mut providers = BTreeMap::new();
    for p in SUPPORTED_PROVIDERS {
        providers.insert(p.to_string(), FakeProviderSpec::default());
    }
    let mut cfg = SandboxLaunchConfig::minimal("j09-fake-cost", &paths, providers);
    cfg.fake_af = true;
    cfg.fake_gh = true;
    cfg.git_repos = vec![GitRepoFixture {
        name: "main".into(),
        init_git: true,
        initial_files: BTreeMap::from([
            ("README.md".into(), "# j9 cost test\n".into()),
            ("src/lib.rs".into(), "pub fn ok() -> bool { true }\n".into()),
            (
                "VISION.md".into(),
                "# Goals\n- Safe factory\n\n# Protected Paths\n- secrets/**\n".into(),
            ),
        ]),
    }];
    cfg.fake_gh_issues = vec![json!({
        "number": 101,
        "title": "Fix parser crash",
        "body": "Fix bug #101",
        "author": { "login": "af-factory" },
        "labels": [{ "name": "af-factory" }, { "name": "bug" }],
        "state": "OPEN",
        "createdAt": "2025-12-05T00:00:00Z",
        "updatedAt": "2025-12-05T00:00:00Z",
        "url": "https://github.com/acme/demo/issues/101"
    })];

    let sb = OutOfProcessSandbox::start(cfg)
        .await
        .expect("start sandbox");
    let repo_main = sb.path("repos/main").display().to_string();
    let (st, proj) = sb
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "J9 Cost Gate",
                "path": repo_main,
                "kind": "github",
                "github": { "owner": "acme", "repo": "demo" }
            })),
        )
        .await
        .expect("create project");
    assert_eq!(st, StatusCode::CREATED);
    let pid = proj["id"]
        .as_str()
        .or_else(|| proj["project"]["id"].as_str())
        .expect("project id")
        .to_string();

    let (st, _) = sb
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "factory": { "enabled": true } })),
        )
        .await
        .expect("enable factory");
    assert_eq!(st, StatusCode::OK);

    update_af_board_state(&sb.path("fake"), |board| {
        board.cost_unknown = true;
    })
    .expect("enable cost_unknown");

    let (st, autonomy_resp) = sb
        .request(
            Method::PUT,
            &format!("/api/projects/{pid}/autonomy"),
            Some(json!({
                "mode": "software_factory",
                "limits": { "dailyBudgetUsd": 20.0, "maxConcurrentBuilds": 2, "maxOpenPrs": 4 }
            })),
        )
        .await
        .expect("enable software_factory");
    assert_eq!(st, StatusCode::OK);
    let autonomy_at = autonomy_resp["updatedAt"].as_str().unwrap_or("");
    let unknown_snap = sb
        .wait_for_factory_tick(&pid, autonomy_at)
        .await
        .expect("initial autonomy tick while cost_unknown");
    assert_eq!(
        unknown_snap["loop"]["loop"]["lastError"],
        "cost_unknown: usd_missing"
    );
    let unknown_items = unknown_snap["items"].as_array().expect("items array");
    let issue_101_unknown = unknown_items
        .iter()
        .find(|it| it["workKey"] == "issue:acme/demo#101")
        .expect("issue 101 present");
    assert_eq!(issue_101_unknown["stage"], "queued");
    let af_recs_unknown = sb.read_af_invocations().expect("read af invocations");
    assert!(
        !af_recs_unknown.iter().any(|r| r.command == "start"),
        "af start must remain throttled when cost_unknown=true"
    );

    update_af_board_state(&sb.path("fake"), |board| {
        board.cost_unknown = false;
    })
    .expect("disable cost_unknown");

    let (st, tick_resp) = sb
        .request(
            Method::POST,
            &format!("/api/projects/{pid}/factory/tick"),
            Some(json!({})),
        )
        .await
        .expect("tick with known cost");
    assert_eq!(st, StatusCode::OK);
    let tick_at = tick_resp["updatedAt"].as_str().unwrap_or("");
    let known_snap = sb
        .wait_for_factory_tick(&pid, tick_at)
        .await
        .expect("wait known tick");
    assert!(
        known_snap["loop"]["loop"]["lastError"].is_null(),
        "unexpected lastError: {}",
        known_snap["loop"]["loop"]["lastError"]
    );
    let known_items = known_snap["items"].as_array().expect("items array");
    let issue_101_known = known_items
        .iter()
        .find(|it| it["workKey"] == "issue:acme/demo#101")
        .expect("issue 101 present after known tick");
    assert_eq!(issue_101_known["stage"], "building");
    let af_recs_known = sb.read_af_invocations().expect("read af invocations");
    assert!(
        af_recs_known.iter().any(|r| r.command == "start"),
        "af start must proceed when fake-af cost returns known af-cost/1"
    );

    sb.shutdown().await;
}
