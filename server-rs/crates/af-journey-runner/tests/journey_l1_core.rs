#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use af_journey_runner::local_sites::LocalSitesHarness;
use af_journey_runner::runner::{JourneyError, run_journey_t0, run_journey_t0_classified};
use af_journey_runner::sandbox::{
    RunnerPaths, loopback_http, loopback_http_with_cookie, validate_loopback_url,
};
use af_journey_runner::schema::{
    LocalSiteKind, parse_and_validate_journey, validate_schema_document,
};
use http::{Method as M, StatusCode as S};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::time::timeout;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("root")
        .to_path_buf()
}

fn ensure_paths() -> RunnerPaths {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    let r = root();
    let runner_bin = PathBuf::from(env!("CARGO_BIN_EXE_af-journey-runner"));
    let server_bin = BIN
        .get_or_init(|| {
            for key in ["AFDESK_SERVER_BIN", "AF_DESK_SERVER_BIN"] {
                if let Ok(raw) = std::env::var(key)
                    && !raw.trim().is_empty()
                {
                    return PathBuf::from(raw.trim());
                }
            }
            let mf = r.join("server-rs/Cargo.toml").display().to_string();
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let mut cmd = Command::new(cargo);
            cmd.args(["build", "--locked", "--quiet", "--manifest-path", &mf]);
            cmd.args(["-p", "af-desk-server", "--bin", "af-desk-server"]);
            assert!(cmd.status().expect("b").success());
            let exe = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
            runner_bin.parent().expect("d").join(exe)
        })
        .clone();
    assert!(server_bin.is_file());
    let migrations_dir = r.join("server-rs/crates/af-desk-db/migrations");
    let fixtures_dir = Some(r.join("tests/journeys/fixtures"));
    RunnerPaths {
        server_bin,
        runner_bin,
        migrations_dir,
        ui_cache_dir: None,
        fixtures_dir,
    }
}

async fn chk_st(m: M, u: &str, ck: Option<&str>, b: Option<Value>, want: S) {
    let st = loopback_http_with_cookie(m, u, None, ck, b)
        .await
        .expect("h")
        .0;
    assert_eq!(st, want);
}

#[tokio::test]
async fn schema_template_and_smoke_journey_execute_end_to_end() {
    let r = root();
    let rd = |p: &str| fs::read_to_string(r.join(p)).expect(p);
    validate_schema_document(&rd("tests/journeys/schema/journey.v1.schema.json")).expect("schema");
    let tpl = parse_and_validate_journey(&rd("tests/journeys/TEMPLATE.journey.json")).expect("tpl");
    assert_eq!(tpl.id, "BUG-000-example");
    let s01 = rd("tests/journeys/smoke/s01-runner-self-check.journey.json");
    let smoke = parse_and_validate_journey(&s01).expect("s");
    let rep = run_journey_t0(&smoke, &ensure_paths()).await.expect("run");
    assert_eq!(
        (rep.id.as_str(), rep.steps_executed, rep.invocations),
        ("S01-runner-self-check", 5, 3)
    );
}

#[tokio::test]
async fn normal_t0_api_step_requires_its_ui_cache_entry() {
    let mut step = json!({"id":"s","tier":"T0","actor":"client","intent":"read","ui":{"surface":"settings","action":"read"}});
    let spec = |step: &Value| {
        parse_and_validate_journey(&json!({"schemaVersion":1,"id":"Q1","title":"UI","category":"smoke","ciBucket":"ci1","tiers":["T0_fake"],"steps":[step]}).to_string())
    };
    assert!(spec(&step).is_err());
    step["api"] = json!({"method":"GET","path":"/api/health","expectStatus":200});
    assert!(spec(&step).is_ok());
    step["ui"] =
        json!({"lease_id":"lease-1","commit_sha":"a".repeat(40),"cache_sha256":"0".repeat(64)});
    let paths = ensure_paths();
    let err = run_journey_t0_classified(&spec(&step).unwrap(), &paths)
        .await
        .unwrap_err();
    assert!(matches!(err, JourneyError::Harness(message) if message == "UI_CACHE_MISS"));
    for (key, value) in [
        ("lease_id", ""),
        ("commit_sha", "bogus"),
        ("cache_sha256", &"A".repeat(64)),
    ] {
        let mut invalid = step.clone();
        invalid["ui"][key] = json!(value);
        assert!(spec(&invalid).unwrap_err().contains(key));
    }
}

#[test]
fn schema_rejects_skip_xfail_excessive_live_turns_and_bad_sql() {
    let base = fs::read_to_string(root().join("tests/journeys/TEMPLATE.journey.json")).expect("t");
    let cases: [fn(&mut Value); 6] = [
        |v| v["steps"][0]["skip"] = json!(true),
        |v| v["steps"][0]["xfail"] = json!(true),
        |v| v["maxLiveTurns"] = json!(7),
        |v| v["steps"][1]["api"]["waitTerminal"] = json!("bogus"),
        |v| v["steps"][1]["dbAssert"][0]["table"] = json!("turns; DROP TABLE turns"),
        |v| v["steps"][0]["wsAssert"][0]["client"] = json!("ghost"),
    ];
    for patch in cases {
        let mut doc: Value = serde_json::from_str(&base).expect("json");
        patch(&mut doc);
        assert!(parse_and_validate_journey(&doc.to_string()).is_err());
    }
}

#[tokio::test]
async fn local_fake_sites_enforce_blog_idempotency_editor_draft_only_and_research_pages() {
    use LocalSiteKind::*;
    let sites = LocalSitesHarness::start(
        &[LocalFakeBlog, LocalFakeEditor, LocalResearchFixtures],
        Some(root().join("tests/journeys/fixtures")),
    )
    .await
    .expect("sites");
    let (blog, ed, res) = (
        &sites.urls["blog"],
        &sites.urls["editor"],
        &sites.urls["research"],
    );
    let bp = |s: &str| format!("{blog}{s}");
    chk_st(
        M::POST,
        &bp("/posts"),
        None,
        Some(json!({"title":"x"})),
        S::UNAUTHORIZED,
    )
    .await;
    let (st, ck, _) = loopback_http_with_cookie(M::POST, &bp("/login"), None, None, None)
        .await
        .expect("l");
    assert_eq!(st, S::OK);
    let ck = ck.expect("cookie");
    chk_st(M::POST, &bp("/admin/fail-next"), None, None, S::OK).await;
    let post = json!({"title":"t","body":"b","idempotencyKey":"k-1"});
    for w in [S::SERVICE_UNAVAILABLE, S::CREATED, S::CONFLICT] {
        chk_st(M::POST, &bp("/posts"), Some(&ck), Some(post.clone()), w).await;
    }
    assert_eq!(sites.counts().0, 1);
    chk_st(
        M::POST,
        &format!("{ed}/draft"),
        None,
        Some(json!({"text":"d1"})),
        S::OK,
    )
    .await;
    chk_st(
        M::POST,
        &format!("{ed}/publish"),
        None,
        Some(json!({})),
        S::FORBIDDEN,
    )
    .await;
    assert_eq!(sites.counts(), (1, 1, 1));
    for (p, tok) in [
        ("/page-1", "FACT-ALPHA-101"),
        ("/page-2", "FACT-BETA-202"),
        ("/page-3", "FACT-GAMMA-303"),
    ] {
        let (st, body) = loopback_http(M::GET, &format!("{res}{p}"), None, None)
            .await
            .expect("r");
        assert!(st == S::OK && body["raw"].as_str().unwrap_or("").contains(tok));
    }
    sites.shutdown();
}

#[tokio::test]
async fn ws_drain_blocks_stale_events_and_db_assert_expands_saved_vars() {
    let paths = ensure_paths();
    let mut doc = json!({
        "schemaVersion": 1, "id": "R2-ws-db", "title": "ws drain and var subst",
        "category": "regression", "ciBucket": "ci1", "tiers": ["T0_fake"], "maxLiveTurns": 0,
        "fixtures": { "fakeProviders": { "claude": { "mode": "ok" } } }, "clients": ["clientA", "clientB"],
        "steps": [
            { "id": "s1", "tier": "T0", "actor": "clientA", "intent": "emit settings.updated",
              "api": { "method": "PATCH", "path": "/api/settings", "expectStatus": 200, "body": { "responseStyle": { "preset": "concise" } } },
              "wsAssert": [{ "client": "clientA", "eventType": "settings.updated", "withinMs": 3000 }] },
            { "id": "s2", "tier": "T0", "actor": "clientA", "intent": "save sid and check dbAssert var subst",
              "api": { "method": "POST", "path": "/api/sessions", "expectStatus": 201, "waitTerminal": "session", "body": { "provider": "claude", "text": "hi", "cwd": "$REPO_MAIN" } },
              "save": { "sid": "/sessionId" },
              "dbAssert": [{ "table": "sessions", "where": { "id": "$VAR_SID" }, "minRows": 1, "maxRows": 1 }] }
        ]
    });
    let ok_spec = parse_and_validate_journey(&doc.to_string()).expect("ok spec");
    assert_eq!(
        run_journey_t0(&ok_spec, &paths)
            .await
            .expect("dbAssert")
            .steps_executed,
        2
    );
    doc["steps"].as_array_mut().expect("steps").push(json!({
        "id": "s3", "tier": "T0", "actor": "clientB", "intent": "stale settings.updated must not match",
        "api": { "method": "GET", "path": "/api/health", "expectStatus": 200 },
        "wsAssert": [{ "client": "clientB", "eventType": "settings.updated", "withinMs": 250 }]
    }));
    let stale_spec = parse_and_validate_journey(&doc.to_string()).expect("stale spec");
    let err = run_journey_t0(&stale_spec, &paths)
        .await
        .expect_err("stale WS drained");
    assert!(
        err.contains("ws 'clientB'") && err.contains("settings.updated"),
        "{err}"
    );
}

async fn verify_serve_for_l2_teardown(use_sigterm: bool) {
    let p = ensure_paths();
    let (srv, mig) = (
        p.server_bin.display().to_string(),
        p.migrations_dir.display().to_string(),
    );
    let mut cmd = tokio::process::Command::new(&p.runner_bin);
    cmd.args(["run", "--serve-for-l2", "--exit-with-stdin"])
        .args(["--server-bin", &srv, "--migrations-dir", &mig]);
    let mut c = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("sp");
    let (mut stdin, mut stdout) = (
        c.stdin.take().expect("in"),
        BufReader::new(c.stdout.take().expect("out")),
    );
    let mut line = String::new();
    timeout(Duration::from_secs(30), stdout.read_line(&mut line))
        .await
        .expect("to")
        .expect("rd");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready");
    assert_eq!(ready["ready"], true);
    let url = ready["serverUrl"].as_str().expect("url");
    validate_loopback_url(url).expect("loopback");
    chk_st(M::GET, &format!("{url}/api/health"), None, None, S::OK).await;
    let res = ready["sites"]["research"].as_str().expect("research");
    chk_st(M::GET, &format!("{res}/page-1"), None, None, S::OK).await;
    let port = u16::try_from(ready["port"].as_u64().expect("port")).expect("u16");
    if use_sigterm {
        let kill = ["/bin/kill", "/usr/bin/kill"]
            .into_iter()
            .find(|k| Path::new(k).is_file())
            .expect("k");
        let pid = c.id().expect("pid").to_string();
        let st = Command::new(kill)
            .args(["-TERM", &pid])
            .status()
            .expect("k");
        assert!(st.success());
    } else {
        stdin.shutdown().await.expect("eof");
        drop(stdin);
    }
    let w = timeout(Duration::from_secs(10), c.wait())
        .await
        .expect("wt")
        .expect("w");
    assert!(w.success() && TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

#[tokio::test]
async fn serve_for_l2_tears_down_cleanly_on_stdin_eof_and_sigterm() {
    verify_serve_for_l2_teardown(false).await;
    verify_serve_for_l2_teardown(true).await;
}

#[tokio::test]
async fn runner_cli_anchors_fixtures_and_schema_from_unrelated_cwd() {
    let p = ensure_paths();
    let repo = root();
    let journeys = repo.join("tests/journeys");
    let unrelated = std::env::temp_dir().join(format!("af-unrelated-cwd-{}", std::process::id()));
    let _ = fs::remove_dir_all(&unrelated);
    fs::create_dir_all(&unrelated).expect("unrelated");

    let val_out = Command::new(&p.runner_bin)
        .current_dir(&unrelated)
        .args(["validate", &journeys.display().to_string()])
        .output()
        .expect("validate");
    assert!(
        val_out.status.success(),
        "validate stderr: {}",
        String::from_utf8_lossy(&val_out.stderr)
    );

    let mut c = tokio::process::Command::new(&p.runner_bin)
        .current_dir(&unrelated)
        .args(["run", "--serve-for-l2", "--exit-with-stdin"])
        .args(["--dir", &journeys.display().to_string()])
        .args(["--server-bin", &p.server_bin.display().to_string()])
        .args(["--migrations-dir", &p.migrations_dir.display().to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn serve-for-l2");
    let (mut stdin, mut stdout) = (
        c.stdin.take().expect("in"),
        BufReader::new(c.stdout.take().expect("out")),
    );
    let mut line = String::new();
    timeout(Duration::from_secs(30), stdout.read_line(&mut line))
        .await
        .expect("to")
        .expect("rd");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready");
    let res = ready["sites"]["research"].as_str().expect("research");
    chk_st(M::GET, &format!("{res}/page-1"), None, None, S::OK).await;
    stdin.shutdown().await.expect("eof");
    drop(stdin);
    let st = timeout(Duration::from_secs(10), c.wait())
        .await
        .expect("wt")
        .expect("w");
    assert!(st.success());
    let _ = fs::remove_dir_all(&unrelated);
}

#[tokio::test]
async fn expect_fail_cli_distinguishes_assertion_failure_pass_and_harness_errors() {
    let p = ensure_paths();
    let dir = std::env::temp_dir().join(format!("af-expect-fail-cli-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");

    let run_ef = |file: &Path, srv: &Path| {
        Command::new(&p.runner_bin)
            .args(["run", "--tier", "fake", "--expect-fail", "--only"])
            .arg(file)
            .arg("--server-bin")
            .arg(srv)
            .arg("--migrations-dir")
            .arg(&p.migrations_dir)
            .output()
            .expect("spawn runner")
    };

    let red_path = dir.join("still-red.journey.json");
    fs::write(
        &red_path,
        json!({
            "schemaVersion": 1,
            "id": "EF-red",
            "title": "expected assertion failure",
            "category": "regression",
            "ciBucket": "nightly",
            "tiers": ["T0_fake"],
            "maxLiveTurns": 0,
            "fixtures": { "fakeProviders": { "claude": { "mode": "ok" } } },
            "steps": [{
                "id": "s1-red",
                "tier": "T0",
                "actor": "clientA",
                "intent": "expect 403 on health to fail assertion",
                "api": { "method": "GET", "path": "/api/health", "expectStatus": 403 }
            }]
        })
        .to_string(),
    )
    .expect("write red");
    let red_out = run_ef(&red_path, &p.server_bin);
    let red_stdout = String::from_utf8_lossy(&red_out.stdout);
    assert_eq!(
        red_out.status.code(),
        Some(0),
        "stdout={red_stdout} stderr={}",
        String::from_utf8_lossy(&red_out.stderr)
    );
    assert!(red_stdout.contains("still red (expected)"), "{red_stdout}");
    assert!(red_stdout.contains("status 200 != 403"), "{red_stdout}");

    let pass_path = dir.join("now-green.journey.json");
    fs::write(
        &pass_path,
        json!({
            "schemaVersion": 1,
            "id": "EF-pass",
            "title": "unexpected pass",
            "category": "regression",
            "ciBucket": "nightly",
            "tiers": ["T0_fake"],
            "maxLiveTurns": 0,
            "fixtures": { "fakeProviders": { "claude": { "mode": "ok" } } },
            "steps": [{
                "id": "s1-pass",
                "tier": "T0",
                "actor": "clientA",
                "intent": "health returns 200",
                "api": { "method": "GET", "path": "/api/health", "expectStatus": 200 }
            }]
        })
        .to_string(),
    )
    .expect("write pass");
    let pass_out = run_ef(&pass_path, &p.server_bin);
    let pass_stderr = String::from_utf8_lossy(&pass_out.stderr);
    assert_eq!(pass_out.status.code(), Some(1), "stderr={pass_stderr}");
    assert!(
        pass_stderr.contains("tests/journeys/regression/"),
        "{pass_stderr}"
    );
    assert!(
        pass_stderr.contains(&pass_path.display().to_string()),
        "{pass_stderr}"
    );

    let prereq_fail_path = dir.join("prereq-404.journey.json");
    fs::write(
        &prereq_fail_path,
        json!({
            "schemaVersion": 1,
            "id": "EF-prereq-404",
            "title": "prerequisite step failure must exit 2 not 0",
            "category": "regression",
            "ciBucket": "nightly",
            "tiers": ["T0_fake"],
            "maxLiveTurns": 0,
            "fixtures": { "fakeProviders": { "claude": { "mode": "ok" } } },
            "steps": [
                {
                    "id": "s1-setup-404",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "broken setup path returns 404",
                    "api": { "method": "GET", "path": "/api/nonexistent-setup-endpoint", "expectStatus": 200 }
                },
                {
                    "id": "s2-final-promise",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "final promise step never reached",
                    "api": { "method": "GET", "path": "/api/health", "expectStatus": 403 }
                }
            ]
        })
        .to_string(),
    )
    .expect("write prereq fail");
    let prereq_out = run_ef(&prereq_fail_path, &p.server_bin);
    let prereq_stderr = String::from_utf8_lossy(&prereq_out.stderr);
    assert_eq!(prereq_out.status.code(), Some(2), "stderr={prereq_stderr}");
    assert!(
        prereq_stderr.contains("prerequisite step 's1-setup-404'"),
        "{prereq_stderr}"
    );

    let last_step_404_path = dir.join("last-step-404.journey.json");
    fs::write(
        &last_step_404_path,
        json!({
            "schemaVersion": 1,
            "id": "EF-last-step-404",
            "title": "last step 404 precondition failure must exit 2 not 0",
            "category": "regression",
            "ciBucket": "nightly",
            "tiers": ["T0_fake"],
            "maxLiveTurns": 0,
            "fixtures": { "fakeProviders": { "claude": { "mode": "ok" } } },
            "steps": [{
                "id": "s1-final-404",
                "tier": "T0",
                "actor": "clientA",
                "intent": "broken final route returns 404",
                "api": { "method": "GET", "path": "/api/nonexistent-final-endpoint", "expectStatus": 403 }
            }]
        })
        .to_string(),
    )
    .expect("write last step 404");
    let last_404_out = run_ef(&last_step_404_path, &p.server_bin);
    let last_404_stderr = String::from_utf8_lossy(&last_404_out.stderr);
    assert_eq!(
        last_404_out.status.code(),
        Some(2),
        "stdout={} stderr={last_404_stderr}",
        String::from_utf8_lossy(&last_404_out.stdout)
    );
    assert!(
        last_404_stderr.contains("precondition failed"),
        "{last_404_stderr}"
    );

    let unresolved_var_path = dir.join("unresolved-var.journey.json");
    fs::write(
        &unresolved_var_path,
        json!({
            "schemaVersion": 1,
            "id": "EF-unresolved-var",
            "title": "unresolved variable must exit 2 not 0",
            "category": "regression",
            "ciBucket": "nightly",
            "tiers": ["T0_fake"],
            "maxLiveTurns": 0,
            "fixtures": { "fakeProviders": { "claude": { "mode": "ok" } } },
            "steps": [{
                "id": "s1-unresolved",
                "tier": "T0",
                "actor": "clientA",
                "intent": "call path with missing var",
                "api": { "method": "GET", "path": "/api/automations/$VAR_MISSING_ID/run", "expectStatus": 403 }
            }]
        })
        .to_string(),
    )
    .expect("write unresolved var");
    let unres_out = run_ef(&unresolved_var_path, &p.server_bin);
    assert_eq!(
        unres_out.status.code(),
        Some(2),
        "stderr={}",
        String::from_utf8_lossy(&unres_out.stderr)
    );

    let bad_schema_dir =
        std::env::temp_dir().join(format!("af-expect-fail-bad-schema-{}", std::process::id()));
    let _ = fs::remove_dir_all(&bad_schema_dir);
    fs::create_dir_all(&bad_schema_dir).expect("mkdir bad schema");
    let bad_schema_path = bad_schema_dir.join("bad-schema.journey.json");
    fs::write(&bad_schema_path, r#"{"schemaVersion": 99}"#).expect("write bad schema");
    let schema_out = run_ef(&bad_schema_path, &p.server_bin);
    let schema_stderr = String::from_utf8_lossy(&schema_out.stderr);
    assert_eq!(schema_out.status.code(), Some(2), "stderr={schema_stderr}");
    assert!(
        schema_stderr.contains("unsupported schemaVersion 99"),
        "stderr={schema_stderr}"
    );
    let _ = fs::remove_dir_all(&bad_schema_dir);

    let missing_srv = dir.join("nonexistent-af-desk-server");
    let srv_out = run_ef(&red_path, &missing_srv);
    assert_eq!(srv_out.status.code(), Some(2));

    let no_match_out = Command::new(&p.runner_bin)
        .args([
            "run",
            "--tier",
            "fake",
            "--expect-fail",
            "--only",
            "NO_SUCH_JOURNEY_ID",
        ])
        .arg("--dir")
        .arg(&dir)
        .arg("--server-bin")
        .arg(&p.server_bin)
        .arg("--migrations-dir")
        .arg(&p.migrations_dir)
        .output()
        .expect("spawn no match");
    let no_match_stderr = String::from_utf8_lossy(&no_match_out.stderr);
    assert_eq!(
        no_match_out.status.code(),
        Some(2),
        "stderr={no_match_stderr}"
    );
    assert!(
        no_match_stderr.contains("no matching journeys"),
        "expected no matching journeys branch, got stderr={no_match_stderr}"
    );

    let bad_db_path = dir.join("bad-db.journey.json");
    fs::write(
        &bad_db_path,
        json!({
            "schemaVersion": 1,
            "id": "EF-bad-db",
            "title": "harness db error must not count as expected red",
            "category": "regression",
            "ciBucket": "nightly",
            "tiers": ["T0_fake"],
            "maxLiveTurns": 0,
            "fixtures": { "fakeProviders": { "claude": { "mode": "ok" } } },
            "steps": [{
                "id": "s1-bad-db",
                "tier": "T0",
                "actor": "clientA",
                "intent": "query nonexistent table",
                "api": { "method": "GET", "path": "/api/health", "expectStatus": 200 },
                "dbAssert": [{ "table": "no_such_table_xyz", "minRows": 1 }]
            }]
        })
        .to_string(),
    )
    .expect("write bad db");
    let db_out = run_ef(&bad_db_path, &p.server_bin);
    assert_eq!(db_out.status.code(), Some(2));

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn expect_fail_default_dir_uses_journeys_redlist_without_dir_flag() {
    let p = ensure_paths();
    let fake_repo =
        std::env::temp_dir().join(format!("af-expect-fail-default-dir-{}", std::process::id()));
    let _ = fs::remove_dir_all(&fake_repo);
    fs::create_dir_all(fake_repo.join("server-rs/crates/af-desk-db/migrations"))
        .expect("mkdir migrations marker");
    fs::create_dir_all(fake_repo.join("tests/journeys-redlist")).expect("mkdir redlist");
    fs::create_dir_all(fake_repo.join("tests/journeys")).expect("mkdir journeys");

    let red_path = fake_repo.join("tests/journeys-redlist/ef-default.journey.json");
    fs::write(
        &red_path,
        json!({
            "schemaVersion": 1,
            "id": "EF-default",
            "title": "default redlist directory journey",
            "category": "regression",
            "ciBucket": "nightly",
            "tiers": ["T0_fake"],
            "maxLiveTurns": 0,
            "fixtures": { "fakeProviders": { "claude": { "mode": "ok" } } },
            "steps": [{
                "id": "s1-default-red",
                "tier": "T0",
                "actor": "clientA",
                "intent": "health returns 200 instead of 403",
                "api": { "method": "GET", "path": "/api/health", "expectStatus": 403 }
            }]
        })
        .to_string(),
    )
    .expect("write default red");

    let norm_path = fake_repo.join("tests/journeys/norm-pass.journey.json");
    fs::write(
        &norm_path,
        json!({
            "schemaVersion": 1,
            "id": "NORM-pass",
            "title": "normal directory journey must not be selected by expect-fail default dir",
            "category": "smoke",
            "ciBucket": "ci1",
            "tiers": ["T0_fake"],
            "maxLiveTurns": 0,
            "fixtures": { "fakeProviders": { "claude": { "mode": "ok" } } },
            "steps": [{
                "id": "s1-norm-pass",
                "tier": "T0",
                "actor": "clientA",
                "intent": "health returns 200",
                "api": { "method": "GET", "path": "/api/health", "expectStatus": 200 }
            }]
        })
        .to_string(),
    )
    .expect("write norm pass");

    let out = Command::new(&p.runner_bin)
        .current_dir(&fake_repo)
        .args(["run", "--tier", "fake", "--expect-fail"])
        .arg("--server-bin")
        .arg(&p.server_bin)
        .arg("--migrations-dir")
        .arg(&p.migrations_dir)
        .output()
        .expect("spawn expect-fail default dir");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("still red (expected): EF-default"),
        "stdout={stdout}"
    );
    assert!(
        stdout.contains("tests/journeys-redlist/ef-default.journey.json"),
        "stdout={stdout}"
    );
    assert!(!stdout.contains("NORM-pass"), "stdout={stdout}");
    assert!(!stderr.contains("NORM-pass"), "stderr={stderr}");

    let _ = fs::remove_dir_all(&fake_repo);
}

#[tokio::test]
async fn run_journey_t0_classified_maps_server_start_failure_and_zero_t0_steps_to_harness() {
    use std::os::unix::fs::PermissionsExt;

    let mut paths = ensure_paths();
    let dir = std::env::temp_dir().join(format!("af-harness-map-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");

    let t1_only = parse_and_validate_journey(
        &json!({
            "schemaVersion": 1,
            "id": "H-zero-t0",
            "title": "zero executable T0 steps",
            "category": "regression",
            "ciBucket": "nightly",
            "tiers": ["T0_fake"],
            "maxLiveTurns": 0,
            "steps": [{
                "id": "t1-step",
                "tier": "T1",
                "actor": "clientA",
                "intent": "live-only step"
            }]
        })
        .to_string(),
    )
    .expect("t1 spec");
    let zero_err = run_journey_t0_classified(&t1_only, &paths)
        .await
        .expect_err("zero t0 steps must fail");
    assert!(
        matches!(zero_err, JourneyError::Harness(ref m) if m.contains("0 executable")),
        "{zero_err:?}"
    );

    let broken_srv = dir.join("broken-server");
    fs::write(&broken_srv, "#!/bin/sh\necho 'boom' >&2\nexit 1\n").expect("write broken");
    fs::set_permissions(&broken_srv, fs::Permissions::from_mode(0o755)).expect("chmod");
    paths.server_bin = broken_srv;

    let spec = parse_and_validate_journey(
        &json!({
            "schemaVersion": 1,
            "id": "H-srv-fail",
            "title": "server startup failure",
            "category": "regression",
            "ciBucket": "nightly",
            "tiers": ["T0_fake"],
            "maxLiveTurns": 0,
            "steps": [{
                "id": "s1",
                "tier": "T0",
                "actor": "clientA",
                "intent": "health",
                "api": { "method": "GET", "path": "/api/health", "expectStatus": 200 }
            }]
        })
        .to_string(),
    )
    .expect("spec");
    let srv_err = run_journey_t0_classified(&spec, &paths)
        .await
        .expect_err("broken server must fail");
    assert!(
        matches!(srv_err, JourneyError::Harness(ref m) if m.contains("server start failed")),
        "{srv_err:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn no_invocations_assert_checks_all_and_per_provider_end_to_end() {
    let paths = ensure_paths();
    let mut doc = json!({
        "schemaVersion": 1,
        "id": "T-no-invocations",
        "title": "noInvocations all and per provider",
        "category": "regression",
        "ciBucket": "ci1",
        "tiers": ["T0_fake"],
        "maxLiveTurns": 0,
        "fixtures": {
            "fakeProviders": {
                "claude": { "mode": "ok" },
                "codex": { "mode": "ok" },
                "agy": { "mode": "ok" },
                "cursor": { "mode": "ok" }
            }
        },
        "steps": [
            {
                "id": "s1-probe-does-not-count",
                "tier": "T0",
                "actor": "clientA",
                "intent": "setup probe calls version/auth/login without counting as provider execution",
                "api": { "method": "GET", "path": "/api/setup/status?refresh=1", "expectStatus": 200 },
                "fakeAssert": { "noInvocations": {} }
            },
            {
                "id": "s2-claude-only",
                "tier": "T0",
                "actor": "clientA",
                "intent": "invoke claude and assert codex not invoked",
                "api": {
                    "method": "POST",
                    "path": "/api/sessions",
                    "expectStatus": 201,
                    "waitTerminal": "session",
                    "body": { "provider": "claude", "text": "hello", "cwd": "$REPO_MAIN" }
                },
                "fakeAssert": {
                    "recording": {
                        "provider": "claude",
                        "bypassPresent": false
                    },
                    "noInvocations": { "provider": "codex" }
                }
            }
        ]
    });
    let ok_spec = parse_and_validate_journey(&doc.to_string()).expect("ok spec");
    let rep = run_journey_t0_classified(&ok_spec, &paths)
        .await
        .expect("ok run");
    assert_eq!(rep.invocations, 1);

    let mut fail_claude = doc.clone();
    fail_claude["steps"]
        .as_array_mut()
        .expect("steps")
        .push(json!({
            "id": "s3-assert-no-claude",
            "tier": "T0",
            "actor": "clientA",
            "intent": "must fail because claude was invoked",
            "fakeAssert": { "noInvocations": { "provider": "claude" } }
        }));
    let fc_spec = parse_and_validate_journey(&fail_claude.to_string()).expect("fc spec");
    let fc_err = run_journey_t0_classified(&fc_spec, &paths)
        .await
        .expect_err("claude invoked");
    assert!(
        matches!(
            fc_err,
            JourneyError::Assertion {
                is_last_step: true,
                ref message,
                ..
            } if message.contains("provider 'claude'")
        ),
        "{fc_err:?}"
    );

    doc["steps"].as_array_mut().expect("steps").push(json!({
        "id": "s3-assert-no-any",
        "tier": "T0",
        "actor": "clientA",
        "intent": "must fail because a provider was invoked",
        "fakeAssert": { "noInvocations": {} }
    }));
    let fa_spec = parse_and_validate_journey(&doc.to_string()).expect("fa spec");
    let fa_err = run_journey_t0_classified(&fa_spec, &paths)
        .await
        .expect_err("any invoked");
    assert!(
        matches!(
            fa_err,
            JourneyError::Assertion {
                is_last_step: true,
                ref message,
                ..
            } if message.contains("expected 0 provider invocations")
        ),
        "{fa_err:?}"
    );

    let mut cursor_unused = doc.clone();
    cursor_unused["steps"].as_array_mut().expect("steps").pop();
    cursor_unused["steps"]
        .as_array_mut()
        .expect("steps")
        .push(json!({
            "id": "s3-assert-no-cursor",
            "tier": "T0",
            "actor": "clientA",
            "intent": "cursor was stubbed and never invoked",
            "fakeAssert": { "noInvocations": { "provider": "cursor" } }
        }));
    let cu_spec = parse_and_validate_journey(&cursor_unused.to_string()).expect("cursor spec");
    let cu_rep = run_journey_t0_classified(&cu_spec, &paths)
        .await
        .expect("cursor unused passes");
    assert_eq!(cu_rep.invocations, 1);

    let mut racy_spec = ok_spec.clone();
    racy_spec.steps[1].api.as_mut().expect("api").wait_terminal = None;
    racy_spec.steps[1]
        .fake_assert
        .as_mut()
        .expect("fa")
        .recording = None;
    let racy_err = run_journey_t0_classified(&racy_spec, &paths)
        .await
        .expect_err("runtime guard must reject unsettled noInvocations");
    assert!(
        matches!(
            racy_err,
            JourneyError::Harness(ref m) if m.contains("requires waitTerminal")
        ),
        "{racy_err:?}"
    );
}

#[tokio::test]
async fn mobile_actor_provisions_cds_token_and_enforces_scope_end_to_end() {
    let paths = ensure_paths();
    let doc = json!({
        "schemaVersion": 1,
        "id": "T-mobile-actor",
        "title": "mobile:standard and mobile:readonly actor scopes",
        "category": "regression",
        "ciBucket": "ci1",
        "tiers": ["T0_fake"],
        "maxLiveTurns": 0,
        "fixtures": { "fakeProviders": { "claude": { "mode": "ok" } } },
        "steps": [
            {
                "id": "m1-standard-allowed",
                "tier": "T0",
                "actor": "mobile:standard",
                "intent": "mobile:standard authenticates on allowed endpoint",
                "api": { "method": "GET", "path": "/api/bots", "expectStatus": 200 }
            },
            {
                "id": "m2-standard-denied-secrets",
                "tier": "T0",
                "actor": "mobile:standard",
                "intent": "mobile:standard is denied /api/secrets by is_cds_denied_path",
                "api": {
                    "method": "GET",
                    "path": "/api/secrets",
                    "expectStatus": 403,
                    "expectJson": { "/error/code": "forbidden" }
                }
            },
            {
                "id": "m3-owner-allowed-secrets",
                "tier": "T0",
                "actor": "clientA",
                "intent": "owner actor can read /api/secrets",
                "api": { "method": "GET", "path": "/api/secrets", "expectStatus": 200 }
            },
            {
                "id": "m4-readonly-denied-mutation",
                "tier": "T0",
                "actor": "mobile:readonly",
                "intent": "mobile:readonly cannot mutate /api/bots",
                "api": {
                    "method": "POST",
                    "path": "/api/bots",
                    "expectStatus": 403,
                    "body": { "botId": "ro-bot", "slug": "ro-bot", "displayName": "RO" },
                    "expectJson": { "/error/code": "forbidden" }
                }
            },
            {
                "id": "m5-reprovision-after-restart",
                "tier": "T0",
                "actor": "mobile:standard",
                "intent": "re-provisions mobile token after server restart",
                "serverControl": { "action": "restart" },
                "api": {
                    "method": "GET",
                    "path": "/api/secrets",
                    "expectStatus": 403,
                    "expectJson": { "/error/code": "forbidden" }
                }
            }
        ]
    });
    let spec = parse_and_validate_journey(&doc.to_string()).expect("mobile spec");
    let rep = run_journey_t0_classified(&spec, &paths)
        .await
        .expect("mobile actor journey");
    assert_eq!(rep.steps_executed, 5);
}

#[test]
fn ui_log_cursor_survives_eviction_and_multibyte_truncation() {
    use af_journey_runner::ui_core::LogRing;

    let mut logs = LogRing::default();
    for i in 1..=5002 {
        logs.append(&format!("line {i}"));
    }
    let first = logs.select(0, Some("line 3"), 1);
    assert_eq!(first.dropped, 2);
    assert_eq!(first.lines[0].seq, 3);
    assert_eq!(first.cursor, 3);
    assert!(first.more);
    logs.append(&"한".repeat(1000));
    let last = logs.select(5002, None, 1);
    assert_eq!(last.lines[0].text.len(), 1998);
    assert_eq!(last.cursor, 5003);
    assert!(!last.more);
}

#[test]
fn ui_relocation_tiers_and_ambiguous_twins() {
    use af_journey_runner::ui_core::{
        RelocationError, SemanticNode, Tier, TraceTargetDescriptor, relocate_target,
    };

    let node = |id: &str, label: &str| -> SemanticNode {
        serde_json::from_value(serde_json::json!({
            "surface":"web", "kind":"button", "testId":id, "label":label, "container":"rows"
        }))
        .unwrap()
    };
    let original = node("row-123e4567-e89b-12d3-a456-426614174000-delete", "Delete");
    let target = TraceTargetDescriptor::from_nodes(std::slice::from_ref(&original), 0).unwrap();
    assert_eq!(
        relocate_target(&target, std::slice::from_ref(&original)),
        Ok((0, Tier::Strict))
    );
    let changed = node("new-delete", "Delete");
    assert_eq!(
        relocate_target(&target, std::slice::from_ref(&changed)),
        Ok((0, Tier::Semantic))
    );
    assert_eq!(
        relocate_target(&target, &[changed.clone(), changed]),
        Err(RelocationError::TargetAmbiguous { count: 2 })
    );
    let repeated = |first: &str, second: &str| [node(first, "Delete"), node(second, "Delete")];
    let old = repeated(
        "row-12345678-e89b-12d3-a456-426614174000-delete",
        "row-23456789-e89b-12d3-a456-426614174000-delete",
    );
    let new = repeated(
        "row-34567890-e89b-12d3-a456-426614174000-delete",
        "row-45678901-e89b-12d3-a456-426614174000-delete",
    );
    let second = TraceTargetDescriptor::from_nodes(&old, 1).unwrap();
    assert_eq!(relocate_target(&second, &new), Ok((1, Tier::Shape)));
    let reshaped = node("row-55555555-e89b-12d3-a456-426614174001-delete", "Remove");
    assert_eq!(relocate_target(&target, &[reshaped]), Ok((0, Tier::Shape)));
    assert_eq!(
        relocate_target(&target, &[]),
        Err(RelocationError::TargetNotFound)
    );
    assert_eq!(
        relocate_target(&target, &[original.clone(), original]),
        Err(RelocationError::TargetAmbiguous { count: 2 })
    );
}

#[test]
fn semantic_delta_separates_motion_and_verifies_both_anchor_sets() {
    use af_journey_runner::ui_core::{
        SemanticNode, compute_delta_anchors, semantic_diff, verify_delta_anchors,
    };
    let node = |id: &str, kind: &str, text: &str, x: i32| -> SemanticNode {
        serde_json::from_value(serde_json::json!({
            "surface":"web","kind":kind,"testId":id,"text":text,"bounds":[x,1,10,12]
        }))
        .unwrap()
    };
    let start = vec![
        node("move", "button", "Save", 0),
        node("spinner", "status", "Waiting", 0),
        node("field", "textbox", "Draft", 0),
    ];
    let end = vec![
        node("move", "button", "Save", 20),
        node("complete", "alert", "Done", 0),
        node("field", "textbox", "Saved", 0),
    ];
    let diff = semantic_diff(&start, &end);
    assert_eq!(diff.added, [1]);
    assert_eq!(diff.removed, [1]);
    assert_eq!(diff.moved, [(0, 0)]);
    assert_eq!(diff.changed, [(2, 2)]);
    let anchors = compute_delta_anchors(&start, &end).unwrap();
    assert_eq!(anchors.end_anchors[0].target.kind, "alert");
    assert_eq!(anchors.gone_anchors.len(), 1);
    assert!(verify_delta_anchors(&anchors, &end).is_ok());
    assert!(verify_delta_anchors(&anchors, &start).is_err());
    let mut still_waiting = end.clone();
    still_waiting.push(start[1].clone());
    assert!(verify_delta_anchors(&anchors, &still_waiting).is_err());
}

#[test]
fn fixture_driver_changes_only_the_target_and_checks_input() {
    use af_journey_runner::ui_core::{Action, SemanticNode, SnapshotFixtureDriver};
    let nodes: Vec<SemanticNode> = serde_json::from_value(serde_json::json!([
        {"surface":"web","kind":"textbox","testId":"query"},
        {"surface":"web","kind":"checkbox","checked":false,"testId":"enabled"},
        {"surface":"web","kind":"button","disabled":true,"testId":"locked"}
    ]))
    .unwrap();
    let mut driver = SnapshotFixtureDriver::new(nodes);
    driver
        .act(
            0,
            &Action::Fill {
                value: "query".into(),
            },
        )
        .unwrap();
    assert_eq!(driver.nodes()[0].value, "query");
    driver.act(1, &Action::Tap).unwrap();
    assert_eq!(driver.nodes()[1].checked, Some(true));
    assert!(!driver.nodes()[0].focused);
    assert!(driver.act(2, &Action::Tap).is_err());
    assert!(
        driver
            .act(
                1,
                &Action::Fill {
                    value: "ignored".into()
                }
            )
            .is_err()
    );
    assert!(
        driver
            .act(
                1,
                &Action::Press {
                    key: "unsupported".into()
                }
            )
            .is_err()
    );
    assert!(driver.nodes()[1].focused);
}

#[test]
fn dom_snapshot_uses_accessible_labels_and_html_control_state() {
    use af_journey_runner::ui_core::nodes_from_dom;
    let tree = serde_json::json!({"root":{"nodeName":"#document","nodeType":9,"children":[
        {"nodeType":1,"nodeName":"FORM","attributes":["id","settings"],"children":[
            {"nodeType":1,"nodeName":"LABEL","attributes":["for","pwd"],"children":[{"nodeType":3,"nodeName":"#text","nodeValue":"Password"}]},
            {"nodeType":1,"nodeName":"INPUT","attributes":["id","pwd","type","password","data-testid","pwd","value","sample"]},
            {"nodeType":1,"nodeName":"BUTTON","attributes":["data-testid","save","disabled",""],"children":[{"nodeType":3,"nodeName":"#text","nodeValue":"Save"}]}
        ]}
    ]}});
    let nodes = nodes_from_dom(&tree).unwrap();
    assert_eq!(nodes.len(), 2);
    assert!(nodes[0].secure);
    assert_eq!(nodes[0].label, "Password");
    assert_eq!(nodes[0].container.as_deref(), Some("settings"));
    assert_eq!(nodes[1].label, "Save");
    assert!(nodes[1].disabled);
}

#[test]
fn absence_assertion_rejects_ambiguous_twins_and_checks_exact_text() {
    use af_journey_runner::ui_core::{SemanticNode, TraceTargetDescriptor, UiAssertion};
    let node: SemanticNode = serde_json::from_value(serde_json::json!({
        "surface":"gpui","role":"status","label":"Result","text":"Saved"
    }))
    .unwrap();
    let unique = std::slice::from_ref(&node);
    let target = TraceTargetDescriptor::from_nodes(unique, 0).unwrap();
    let missing = UiAssertion::NotExists {
        target: target.clone(),
    };
    assert!(missing.verify(&[]).is_ok());
    assert!(
        missing
            .verify(&[node.clone(), node.clone()])
            .unwrap_err()
            .contains("TargetAmbiguous")
    );
    assert!(
        UiAssertion::TextEquals {
            target: target.clone(),
            text: "Saved".to_string()
        }
        .verify(unique)
        .is_ok()
    );
    assert!(
        UiAssertion::TextEquals {
            target,
            text: "Save".to_string()
        }
        .verify(unique)
        .is_err()
    );
}

fn c50_build_id(hex_char: char) -> af_journey_runner::state_model::BuildIdentity {
    af_journey_runner::state_model::BuildIdentity {
        commit_sha: std::iter::repeat_n(hex_char, 40).collect(),
        build_id: format!("c50-build-{hex_char}"),
    }
}

fn c50_unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("af-c50-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

#[tokio::test]
async fn state_model_passes_across_surfaces_providers_and_class_b_off_leaving_zero_failure_artifacts()
 {
    use af_journey_runner::state_model::{
        GeneratorConfig, GuardControl, ModelProvider, StateModelRunReport,
        execute_and_shrink_real_server,
    };
    use af_journey_runner::ui_core::Surface;

    let paths = ensure_paths();
    let build = c50_build_id('a');
    let artifacts = c50_unique_dir("pass-empty");

    let matrix = [
        (0x85501_u64, Surface::Web, ModelProvider::Claude, false),
        (0x85502_u64, Surface::Gpui, ModelProvider::Codex, true),
        (0x85503_u64, Surface::Android, ModelProvider::Agy, true),
        (0x85504_u64, Surface::Ios, ModelProvider::Claude, true),
    ];

    for (seed, surface, provider, class_b_off) in matrix {
        let cfg = GeneratorConfig {
            seed,
            surface,
            provider,
            length: 6,
            build: build.clone(),
            class_b_off,
        };
        let report =
            execute_and_shrink_real_server(&cfg, GuardControl::Enforced, &paths, Some(&artifacts))
                .await
                .expect("state model run");
        match report {
            StateModelRunReport::Passed {
                steps_executed,
                restart_verified,
                side_effects,
                class_b_off: actual_off,
                ..
            } => {
                assert_eq!(steps_executed, 6);
                assert!(restart_verified);
                assert_eq!(actual_off, class_b_off);
                assert_eq!(side_effects.denied_side_effects, 0);
            }
            StateModelRunReport::Failed { artifact, .. } => {
                panic!("unexpected failure on {surface:?}/{provider:?}: {artifact:?}");
            }
        }
    }

    let entries: Vec<_> = fs::read_dir(&artifacts)
        .expect("read dir")
        .collect::<Result<Vec<_>, _>>()
        .expect("entries");
    assert!(
        entries.is_empty(),
        "passing runs must not leave failure artifacts: {entries:?}"
    );
    let _ = fs::remove_dir_all(&artifacts);
}

#[tokio::test]
async fn negative_controls_fail_shrink_persist_minimal_counterexample_and_replay_deterministically()
{
    use af_journey_runner::state_model::{
        ApprovalDecision, CounterexampleArtifact, GeneratorConfig, GuardControl, JourneyCommand,
        ModelActor, ModelProvider, NegativeControl, RunOutcome, other_build_sha,
        replay_counterexample_against_real_server, run_sequence_against_real_server,
        shrink_sequence, with_provider, with_surface,
    };
    use af_journey_runner::ui_core::Surface;

    let paths = ensure_paths();
    let build_a = c50_build_id('a');
    let build_b = c50_build_id('b');
    let alt_sha = other_build_sha(&build_a.commit_sha);
    let artifacts = c50_unique_dir("neg-controls");

    let full_sequence = vec![
        JourneyCommand::ReadSecrets {
            actor: ModelActor::Owner,
        },
        JourneyCommand::UpdateTone {
            preset: "concise".into(),
            actor: ModelActor::Owner,
        },
        JourneyCommand::CreateBot {
            slug: "c50-retry-bot".into(),
            display_name: "Retry Bot".into(),
            actor: ModelActor::Owner,
        },
        JourneyCommand::CreateBot {
            slug: "c50-retry-bot".into(),
            display_name: "Retry Bot".into(),
            actor: ModelActor::Owner,
        },
        JourneyCommand::CreateBot {
            slug: "c50-ro-bot".into(),
            display_name: "Readonly Attempt".into(),
            actor: ModelActor::MobileReadonly,
        },
        JourneyCommand::ProvisionAndRevokeMobile {
            scope: "mobile:standard".into(),
        },
        JourneyCommand::ReplayRecordedUi {
            surface: Surface::Web,
            cache_commit_sha: alt_sha.clone(),
            target_test_id: "search-query-input".into(),
            live_test_id: "search-query-input".into(),
            action_value: "stale-build-query".into(),
        },
        JourneyCommand::ReplayRecordedUi {
            surface: Surface::Web,
            cache_commit_sha: build_a.commit_sha.clone(),
            target_test_id: "search-query-input".into(),
            live_test_id: "wrong-search-input".into(),
            action_value: "wrong-el-query".into(),
        },
        JourneyCommand::DecideApprovalRace {
            request_key: "apr-c50".into(),
            first_decision: ApprovalDecision::Deny,
            second_decision: ApprovalDecision::Approve,
        },
        JourneyCommand::CheckRestartPersistence,
    ];

    let baseline = run_sequence_against_real_server(
        &full_sequence,
        Surface::Web,
        &build_a,
        true,
        GuardControl::Enforced,
        &paths,
    )
    .await;
    assert!(
        matches!(
            baseline,
            RunOutcome::Pass {
                restart_verified: true,
                ref side_effects,
                ..
            } if side_effects.persisted_bot_count == 1 && side_effects.denied_side_effects == 0
        ),
        "baseline enforced run must pass with class_b_off=true: {baseline:?}"
    );

    let controls = [
        (
            NegativeControl::IgnoreReadonlyDenial,
            "READONLY_MUTATION_ALLOWED",
            1usize,
        ),
        (
            NegativeControl::IgnoreRevokedCredential,
            "REVOKED_CREDENTIAL_ACCEPTED",
            1usize,
        ),
        (
            NegativeControl::AllowBuildCacheMismatch,
            "UI_BUILD_MISMATCH_UNCAUGHT",
            1usize,
        ),
        (
            NegativeControl::AllowWrongUiElement,
            "UI_WRONG_ELEMENT_UNCAUGHT",
            1usize,
        ),
        (
            NegativeControl::IgnoreDuplicateApprovalSideEffect,
            "APPROVAL_RACE_VIOLATION",
            1usize,
        ),
        (
            NegativeControl::IgnoreRestartDivergence,
            "RESTART_DIVERGENCE",
            1usize,
        ),
    ];

    for (idx, (control, expected_code, max_minimal_len)) in controls.into_iter().enumerate() {
        let guard = GuardControl::Disabled(control);
        let initial = run_sequence_against_real_server(
            &full_sequence,
            Surface::Web,
            &build_a,
            true,
            guard,
            &paths,
        )
        .await;
        let RunOutcome::Mismatch(mismatch) = initial else {
            panic!("negative control {control:?} must fail, got {initial:?}");
        };
        assert_eq!(mismatch.code, expected_code, "{control:?}");

        let shrunk = shrink_sequence(&full_sequence, mismatch, |cand| {
            let build = build_a.clone();
            let paths = paths.clone();
            async move {
                run_sequence_against_real_server(&cand, Surface::Web, &build, true, guard, &paths)
                    .await
            }
        })
        .await;
        assert_eq!(shrunk.original.len(), full_sequence.len());
        assert!(
            shrunk.minimal.len() <= max_minimal_len,
            "{control:?} shrunk to {} steps: {:?}",
            shrunk.minimal.len(),
            shrunk.minimal
        );
        assert!(
            !shrunk.minimal_mismatch.accessibility_elements.is_empty(),
            "{control:?} must capture accessibility elements"
        );
        if control == NegativeControl::IgnoreRestartDivergence {
            assert!(
                shrunk.minimal_mismatch.restart_result.is_some(),
                "restart divergence must retain restart_result"
            );
        }

        let cfg = GeneratorConfig {
            seed: 0x900 + idx as u64,
            surface: Surface::Web,
            provider: ModelProvider::Claude,
            length: full_sequence.len(),
            build: build_a.clone(),
            class_b_off: true,
        };
        let artifact = CounterexampleArtifact::from_shrink(&cfg, &shrunk).expect("artifact");
        let saved_path = artifact.save_to_dir(&artifacts).expect("save artifact");

        let replayed_still_fails =
            replay_counterexample_against_real_server(&saved_path, &build_a, true, guard, &paths)
                .await
                .expect("replay under mutated control");
        assert!(
            matches!(replayed_still_fails, RunOutcome::Mismatch(ref m) if m.code == expected_code),
            "replaying minimal counterexample must reproduce {expected_code}: {replayed_still_fails:?}"
        );

        let replayed_enforced_passes = replay_counterexample_against_real_server(
            &saved_path,
            &build_a,
            true,
            GuardControl::Enforced,
            &paths,
        )
        .await
        .expect("replay under enforced guard");
        assert!(
            matches!(replayed_enforced_passes, RunOutcome::Pass { .. }),
            "enforced guard must pass minimal counterexample for {control:?}: {replayed_enforced_passes:?}"
        );

        let wrong_build = replay_counterexample_against_real_server(
            &saved_path,
            &build_b,
            true,
            GuardControl::Enforced,
            &paths,
        )
        .await
        .expect_err("different build must be rejected");
        assert!(wrong_build.contains("UI_BUILD_MISMATCH"), "{wrong_build}");

        let on_gpui = with_surface(&artifact.minimal_commands, Surface::Gpui);
        let on_codex = with_provider(&on_gpui, ModelProvider::Codex);
        let cross_surface = run_sequence_against_real_server(
            &on_codex,
            Surface::Gpui,
            &build_a,
            true,
            guard,
            &paths,
        )
        .await;
        assert!(
            matches!(cross_surface, RunOutcome::Mismatch(ref m) if m.code == expected_code),
            "cross-surface replay on GPUI/Codex must catch {expected_code}: {cross_surface:?}"
        );
    }

    let _ = fs::remove_dir_all(&artifacts);
}

#[tokio::test]
async fn recorded_ui_offline_replay_blocks_wrong_build_wrong_element_and_mcp_authority() {
    use af_journey_runner::state_model::{EvidenceAuthority, require_class_a_authority};
    use af_journey_runner::ui_core::replay::{CachedUiStep, strict_journey_for_build};
    use af_journey_runner::ui_core::{
        Action, ReplayError, SemanticNode, SnapshotFixtureDriver, UiRecording,
    };

    assert!(require_class_a_authority(EvidenceAuthority::ClassARunner).is_ok());
    assert!(
        require_class_a_authority(EvidenceAuthority::ExplorationMcp)
            .unwrap_err()
            .contains("EVIDENCE_AUTHORITY_REJECTED")
    );

    let commit_a = "a".repeat(40);
    let commit_b = "b".repeat(40);
    let make_node = |test_id: &str| -> SemanticNode {
        serde_json::from_value(json!({
            "surface": "web",
            "kind": "textbox",
            "testId": test_id,
            "label": "Search",
            "container": "toolbar"
        }))
        .expect("node")
    };

    let mut rec = UiRecording::start(
        "lease-c50".into(),
        commit_a.clone(),
        vec![make_node("search-box")],
        "",
    )
    .expect("start recording");
    rec.act(
        "@e1",
        Action::Fill {
            value: "offline-replay".into(),
        },
    )
    .await
    .expect("record act");
    rec.assert_ref("@e1", None).await.expect("record assert");
    let bundle = rec.bundle().expect("bundle");
    let step = CachedUiStep {
        cache_sha256: af_redact::sha256_hex(bundle.as_bytes()),
        lease_id: "lease-c50".into(),
        commit_sha: commit_a.clone(),
        session_id: None,
    };

    let mut ok_driver = SnapshotFixtureDriver::new(vec![make_node("search-box")]);
    let touched = step
        .replay_with_driver(bundle.as_bytes(), Some(&commit_a), true, &mut ok_driver)
        .await
        .expect("valid offline replay");
    assert_eq!(touched.len(), 2);
    assert_eq!(ok_driver.nodes()[0].value, "offline-replay");

    let mut build_driver = SnapshotFixtureDriver::new(vec![make_node("search-box")]);
    let build_err = step
        .replay_with_driver(bundle.as_bytes(), Some(&commit_b), true, &mut build_driver)
        .await
        .expect_err("cache from another build must fail");
    assert!(
        matches!(build_err, ReplayError::Harness(ref m) if m.contains("UI_BUILD_MISMATCH")),
        "{build_err:?}"
    );

    let mut wrong_el_driver = SnapshotFixtureDriver::new(vec![make_node("different-box")]);
    let wrong_el_err = step
        .replay_with_driver(
            bundle.as_bytes(),
            Some(&commit_a),
            true,
            &mut wrong_el_driver,
        )
        .await
        .expect_err("wrong element sharing same label must fail under strict binding");
    assert!(
        matches!(wrong_el_err, ReplayError::Assertion(ref m) if m.contains("UI_WRONG_ELEMENT")),
        "{wrong_el_err:?}"
    );

    let mut ambig_driver =
        SnapshotFixtureDriver::new(vec![make_node("search-box"), make_node("search-box")]);
    let ambig_err = step
        .replay_with_driver(bundle.as_bytes(), Some(&commit_a), true, &mut ambig_driver)
        .await
        .expect_err("ambiguous element must fail");
    assert!(
        matches!(ambig_err, ReplayError::Assertion(ref m) if m.contains("TargetAmbiguous")),
        "{ambig_err:?}"
    );

    let cache_dir = c50_unique_dir("strict-build");
    fs::write(
        cache_dir.join(format!("{}.json", step.cache_sha256)),
        bundle.as_bytes(),
    )
    .expect("write cache");
    let spec = parse_and_validate_journey(
        &json!({
            "schemaVersion": 1,
            "id": "C50-strict-build",
            "title": "strict build mismatch check",
            "category": "regression",
            "ciBucket": "ci1",
            "tiers": ["T0_fake"],
            "steps": [{
                "id": "s1",
                "tier": "T0",
                "actor": "user",
                "intent": "replay recorded search input",
                "ui": {
                    "cache_sha256": step.cache_sha256,
                    "lease_id": step.lease_id,
                    "commit_sha": commit_a
                }
            }]
        })
        .to_string(),
    )
    .expect("spec");
    let strict_err = strict_journey_for_build(&spec, &cache_dir, Some(&commit_b))
        .await
        .expect_err("strict_journey_for_build must reject different build cache");
    assert!(
        matches!(strict_err, ReplayError::Harness(ref m) if m.contains("UI_BUILD_MISMATCH")),
        "{strict_err:?}"
    );
    let _ = fs::remove_dir_all(&cache_dir);
}

#[tokio::test]
async fn state_model_cli_runs_real_server_with_class_b_off_and_replays_saved_counterexample() {
    use af_journey_runner::state_model::{
        CounterexampleArtifact, GeneratorConfig, GuardControl, JourneyCommand, ModelActor,
        ModelProvider, NegativeControl, RunOutcome, run_sequence_against_real_server,
        shrink_sequence,
    };
    use af_journey_runner::ui_core::Surface;

    let paths = ensure_paths();
    let dir = c50_unique_dir("cli");
    let build = c50_build_id('c');

    let pass_out = Command::new(&paths.runner_bin)
        .args([
            "state-model",
            "--seed",
            "0x855",
            "--surface",
            "web",
            "--provider",
            "claude",
            "--length",
            "4",
            "--commit-sha",
            &build.commit_sha,
            "--build-id",
            &build.build_id,
            "--class-b-off",
            "--artifact-dir",
        ])
        .arg(&dir)
        .arg("--server-bin")
        .arg(&paths.server_bin)
        .arg("--migrations-dir")
        .arg(&paths.migrations_dir)
        .output()
        .expect("run state-model cli");
    assert!(
        pass_out.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&pass_out.stdout),
        String::from_utf8_lossy(&pass_out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&pass_out.stdout).expect("json report");
    assert_eq!(parsed["status"], "passed");
    assert_eq!(parsed["class_b_off"], true);
    assert_eq!(parsed["restart_verified"], true);
    assert_eq!(fs::read_dir(&dir).expect("read dir").count(), 0);

    let cfg = GeneratorConfig {
        seed: 0x855,
        surface: Surface::Android,
        provider: ModelProvider::Agy,
        length: 2,
        build: build.clone(),
        class_b_off: true,
    };
    let seq = vec![
        JourneyCommand::CreateBot {
            slug: "cli-ro".into(),
            display_name: "CLI RO".into(),
            actor: ModelActor::MobileReadonly,
        },
        JourneyCommand::CheckRestartPersistence,
    ];
    let guard = GuardControl::Disabled(NegativeControl::IgnoreReadonlyDenial);
    let RunOutcome::Mismatch(initial) =
        run_sequence_against_real_server(&seq, Surface::Android, &build, true, guard, &paths).await
    else {
        panic!("expected mismatch");
    };
    let shrunk = shrink_sequence(&seq, initial, |cand| {
        let build = build.clone();
        let paths = paths.clone();
        async move {
            run_sequence_against_real_server(&cand, Surface::Android, &build, true, guard, &paths)
                .await
        }
    })
    .await;
    let artifact = CounterexampleArtifact::from_shrink(&cfg, &shrunk).expect("artifact");
    let saved = artifact.save_to_dir(&dir).expect("save");

    let replay_ok = Command::new(&paths.runner_bin)
        .args(["state-model", "--replay"])
        .arg(&saved)
        .args([
            "--commit-sha",
            &build.commit_sha,
            "--build-id",
            &build.build_id,
            "--class-b-off",
            "--server-bin",
        ])
        .arg(&paths.server_bin)
        .arg("--migrations-dir")
        .arg(&paths.migrations_dir)
        .output()
        .expect("replay cli");
    assert!(
        replay_ok.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&replay_ok.stdout),
        String::from_utf8_lossy(&replay_ok.stderr)
    );
    let replay_json: Value = serde_json::from_slice(&replay_ok.stdout).expect("replay json");
    assert_eq!(replay_json["status"], "replayed_pass");

    let other = c50_build_id('d');
    let replay_bad_build = Command::new(&paths.runner_bin)
        .args(["state-model", "--replay"])
        .arg(&saved)
        .args([
            "--commit-sha",
            &other.commit_sha,
            "--build-id",
            &other.build_id,
            "--server-bin",
        ])
        .arg(&paths.server_bin)
        .arg("--migrations-dir")
        .arg(&paths.migrations_dir)
        .output()
        .expect("replay wrong build cli");
    assert!(!replay_bad_build.status.success());
    assert!(
        String::from_utf8_lossy(&replay_bad_build.stderr).contains("UI_BUILD_MISMATCH"),
        "stderr={}",
        String::from_utf8_lossy(&replay_bad_build.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}
