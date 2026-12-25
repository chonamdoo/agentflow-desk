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
    doc["steps"].as_array_mut().expect("steps").push(json!({
        "id": "s3", "tier": "T0", "actor": "clientB", "intent": "stale settings.updated must not match",
        "api": { "method": "GET", "path": "/api/health", "expectStatus": 200 },
        "wsAssert": [{ "client": "clientB", "eventType": "settings.updated", "withinMs": 250 }]
    }));
    let stale_spec = parse_and_validate_journey(&doc.to_string()).expect("stale spec");
    let (ok_res, stale_res) = tokio::join!(
        run_journey_t0(&ok_spec, &paths),
        run_journey_t0(&stale_spec, &paths),
    );
    assert_eq!(
        ok_res.expect("dbAssert").steps_executed,
        2,
        "ok_spec steps_executed"
    );
    let err = stale_res.expect_err("stale WS drained");
    assert!(
        err.contains("ws 'clientB'") && err.contains("settings.updated"),
        "stale_spec: {err}"
    );
}

async fn verify_serve_for_l2_teardown(use_sigterm: bool) {
    let mode = if use_sigterm { "sigterm" } else { "stdin-eof" };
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
        .unwrap_or_else(|e| panic!("{mode}: spawn runner: {e}"));
    let (mut stdin, mut stdout) = (
        c.stdin.take().expect("in"),
        BufReader::new(c.stdout.take().expect("out")),
    );
    let mut line = String::new();
    timeout(Duration::from_secs(30), stdout.read_line(&mut line))
        .await
        .unwrap_or_else(|e| panic!("{mode}: ready timeout: {e}"))
        .unwrap_or_else(|e| panic!("{mode}: read ready: {e}"));
    let ready: Value = serde_json::from_str(line.trim()).expect("ready");
    assert_eq!(ready["ready"], true, "{mode}: ready flag");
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
        assert!(st.success(), "{mode}: kill -TERM failed");
    } else {
        stdin.shutdown().await.expect("eof");
        drop(stdin);
    }
    let w = timeout(Duration::from_secs(10), c.wait())
        .await
        .unwrap_or_else(|e| panic!("{mode}: wait timeout: {e}"))
        .unwrap_or_else(|e| panic!("{mode}: wait error: {e}"));
    assert!(
        w.success() && TcpStream::connect(("127.0.0.1", port)).await.is_err(),
        "{mode}: teardown status={w:?} port={port}"
    );
}

#[tokio::test]
async fn serve_for_l2_tears_down_cleanly_on_stdin_eof_and_sigterm() {
    tokio::join!(
        verify_serve_for_l2_teardown(false),
        verify_serve_for_l2_teardown(true),
    );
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
    use futures_util::future::join_all;
    use tokio::sync::Semaphore;

    let p = ensure_paths();
    let dir = std::env::temp_dir().join(format!("af-expect-fail-cli-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");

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

    let bad_schema_dir =
        std::env::temp_dir().join(format!("af-expect-fail-bad-schema-{}", std::process::id()));
    let _ = fs::remove_dir_all(&bad_schema_dir);
    fs::create_dir_all(&bad_schema_dir).expect("mkdir bad schema");
    let bad_schema_path = bad_schema_dir.join("bad-schema.journey.json");
    fs::write(&bad_schema_path, r#"{"schemaVersion": 99}"#).expect("write bad schema");

    let missing_srv = dir.join("nonexistent-af-desk-server");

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

    enum EfCase<'a> {
        Only(&'static str, &'a Path, &'a Path),
        NoMatch,
    }

    let cases = [
        EfCase::Only("red", &red_path, &p.server_bin),
        EfCase::Only("pass", &pass_path, &p.server_bin),
        EfCase::Only("prereq-404", &prereq_fail_path, &p.server_bin),
        EfCase::Only("last-step-404", &last_step_404_path, &p.server_bin),
        EfCase::Only("unresolved-var", &unresolved_var_path, &p.server_bin),
        EfCase::Only("bad-db", &bad_db_path, &p.server_bin),
        EfCase::Only("bad-schema", &bad_schema_path, &p.server_bin),
        EfCase::Only("missing-srv", &red_path, &missing_srv),
        EfCase::NoMatch,
    ];

    let sem = Semaphore::new(6);
    let results = join_all(cases.into_iter().map(|case| {
        let sem = &sem;
        let p = &p;
        let dir = &dir;
        async move {
            let _permit = sem.acquire().await.expect("semaphore");
            match case {
                EfCase::Only(label, file, srv) => {
                    let out = tokio::process::Command::new(&p.runner_bin)
                        .args(["run", "--tier", "fake", "--expect-fail", "--only"])
                        .arg(file)
                        .arg("--server-bin")
                        .arg(srv)
                        .arg("--migrations-dir")
                        .arg(&p.migrations_dir)
                        .output()
                        .await
                        .unwrap_or_else(|e| panic!("{label}: spawn runner: {e}"));
                    (label, out)
                }
                EfCase::NoMatch => {
                    let out = tokio::process::Command::new(&p.runner_bin)
                        .args([
                            "run",
                            "--tier",
                            "fake",
                            "--expect-fail",
                            "--only",
                            "NO_SUCH_JOURNEY_ID",
                        ])
                        .arg("--dir")
                        .arg(dir)
                        .arg("--server-bin")
                        .arg(&p.server_bin)
                        .arg("--migrations-dir")
                        .arg(&p.migrations_dir)
                        .output()
                        .await
                        .expect("no-match: spawn runner");
                    ("no-match", out)
                }
            }
        }
    }))
    .await;

    for (label, out) in results {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        match label {
            "red" => {
                assert_eq!(
                    out.status.code(),
                    Some(0),
                    "red: stdout={stdout} stderr={stderr}"
                );
                assert!(stdout.contains("still red (expected)"), "red: {stdout}");
                assert!(stdout.contains("status 200 != 403"), "red: {stdout}");
            }
            "pass" => {
                assert_eq!(out.status.code(), Some(1), "pass: stderr={stderr}");
                assert!(
                    stderr.contains("tests/journeys/regression/"),
                    "pass: {stderr}"
                );
                assert!(
                    stderr.contains(&pass_path.display().to_string()),
                    "pass: {stderr}"
                );
            }
            "prereq-404" => {
                assert_eq!(out.status.code(), Some(2), "prereq-404: stderr={stderr}");
                assert!(
                    stderr.contains("prerequisite step 's1-setup-404'"),
                    "prereq-404: {stderr}"
                );
            }
            "last-step-404" => {
                assert_eq!(
                    out.status.code(),
                    Some(2),
                    "last-step-404: stdout={stdout} stderr={stderr}"
                );
                assert!(
                    stderr.contains("precondition failed"),
                    "last-step-404: {stderr}"
                );
            }
            "unresolved-var" => {
                assert_eq!(
                    out.status.code(),
                    Some(2),
                    "unresolved-var: stderr={stderr}"
                );
            }
            "bad-schema" => {
                assert_eq!(out.status.code(), Some(2), "bad-schema: stderr={stderr}");
                assert!(
                    stderr.contains("unsupported schemaVersion 99"),
                    "bad-schema: stderr={stderr}"
                );
            }
            "missing-srv" => {
                assert_eq!(out.status.code(), Some(2), "missing-srv: stderr={stderr}");
            }
            "no-match" => {
                assert_eq!(out.status.code(), Some(2), "no-match: stderr={stderr}");
                assert!(
                    stderr.contains("no matching journeys"),
                    "no-match: expected no matching journeys branch, got stderr={stderr}"
                );
            }
            "bad-db" => {
                assert_eq!(out.status.code(), Some(2), "bad-db: stderr={stderr}");
            }
            other => panic!("unexpected case: {other}"),
        }
    }

    let _ = fs::remove_dir_all(&bad_schema_dir);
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

    doc["steps"].as_array_mut().expect("steps").push(json!({
        "id": "s3-assert-no-any",
        "tier": "T0",
        "actor": "clientA",
        "intent": "must fail because a provider was invoked",
        "fakeAssert": { "noInvocations": {} }
    }));
    let fa_spec = parse_and_validate_journey(&doc.to_string()).expect("fa spec");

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

    let mut racy_spec = ok_spec.clone();
    racy_spec.steps[1].api.as_mut().expect("api").wait_terminal = None;
    racy_spec.steps[1]
        .fake_assert
        .as_mut()
        .expect("fa")
        .recording = None;

    let (ok_res, fc_res, fa_res, cu_res, racy_res) = tokio::join!(
        run_journey_t0_classified(&ok_spec, &paths),
        run_journey_t0_classified(&fc_spec, &paths),
        run_journey_t0_classified(&fa_spec, &paths),
        run_journey_t0_classified(&cu_spec, &paths),
        run_journey_t0_classified(&racy_spec, &paths),
    );

    let rep = ok_res.expect("ok_spec run");
    assert_eq!(rep.invocations, 1, "ok_spec invocations");

    let fc_err = fc_res.expect_err("fc_spec: claude invoked");
    assert!(
        matches!(
            fc_err,
            JourneyError::Assertion {
                is_last_step: true,
                ref message,
                ..
            } if message.contains("provider 'claude'")
        ),
        "fc_spec: {fc_err:?}"
    );

    let fa_err = fa_res.expect_err("fa_spec: any invoked");
    assert!(
        matches!(
            fa_err,
            JourneyError::Assertion {
                is_last_step: true,
                ref message,
                ..
            } if message.contains("expected 0 provider invocations")
        ),
        "fa_spec: {fa_err:?}"
    );

    let cu_rep = cu_res.expect("cu_spec: cursor unused passes");
    assert_eq!(cu_rep.invocations, 1, "cu_spec invocations");

    let racy_err =
        racy_res.expect_err("racy_spec: runtime guard must reject unsettled noInvocations");
    assert!(
        matches!(
            racy_err,
            JourneyError::Harness(ref m) if m.contains("requires waitTerminal")
        ),
        "racy_spec: {racy_err:?}"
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

fn c50_unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("af-c50-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn c50_test_signing_key() -> af_journey_runner::state_model::ProvenanceSigningKey {
    af_journey_runner::state_model::ProvenanceSigningKey::new(
        "c50-test-key-v1",
        b"c50-integration-runner-hmac-key-v1".to_vec(),
    )
    .expect("valid test signing key")
}

fn encode_secret_hex_pair(secret: &str) -> (String, String) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut lower = String::with_capacity(secret.len() * 2);
    for &b in secret.as_bytes() {
        lower.push(HEX[(b >> 4) as usize] as char);
        lower.push(HEX[(b & 0x0f) as usize] as char);
    }
    let upper = lower.to_ascii_uppercase();
    (lower, upper)
}

fn assert_no_signing_secret_leak(label: &str, text: &str, secret: &str) {
    let (lower_hex, upper_hex) = encode_secret_hex_pair(secret);
    assert!(!text.contains(secret), "{label} leaked raw signing secret");
    assert!(
        !text.contains(&lower_hex),
        "{label} leaked lowercase hex signing secret"
    );
    assert!(
        !text.contains(&upper_hex),
        "{label} leaked uppercase hex signing secret"
    );
}

#[cfg(unix)]
fn write_distinct_exec_wrapper(dir: &Path, real_bin: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let wrapper = dir.join(name);
    let script = format!("#!/bin/sh\nexec '{}' \"$@\"\n", real_bin.display());
    fs::write(&wrapper, script).expect("write exec wrapper");
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).expect("chmod wrapper");
    wrapper
}

#[cfg(unix)]
fn sh_single_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

#[cfg(unix)]
struct PidLogCleanup(PathBuf);

#[cfg(unix)]
impl Drop for PidLogCleanup {
    fn drop(&mut self) {
        cleanup_logged_pids(&self.0);
    }
}

#[cfg(unix)]
const WIRE_FAULT_PROXY_SRC: &str = r#"use std::env;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::thread;

fn extract_port(line: &str) -> Option<u16> {
    let idx = line.find("\"port\":")?;
    let rest = &line[idx + 7..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u16>().ok()
}

fn should_inject_fault(counter_path: Option<&str>) -> bool {
    let Some(counter_path) = counter_path else {
        return true;
    };
    let prev: u64 = fs::read_to_string(counter_path)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let _ = fs::write(counter_path, (prev + 1).to_string());
    prev >= 1
}

fn read_http_message(stream: &mut TcpStream) -> Option<(Vec<u8>, usize)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let header_str = String::from_utf8_lossy(&buf[..header_end]);
    let content_len = header_str
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while buf.len() < header_end + content_len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    Some((buf, header_end))
}

fn rewrite_host_header(req_buf: &[u8], header_end: usize, real_port: u16) -> Vec<u8> {
    let header_str = String::from_utf8_lossy(&req_buf[..header_end]);
    let mut out = String::with_capacity(header_end + 16);
    for line in header_str.split("\r\n") {
        if line.is_empty() {
            continue;
        }
        if let Some((k, _)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("host")
        {
            out.push_str(&format!("host: 127.0.0.1:{real_port}\r\n"));
        } else {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(&req_buf[header_end..]);
    bytes
}

fn handle_client(mut client: TcpStream, real_port: u16, inject_fault: bool) {
    let Some((req_buf, req_header_end)) = read_http_message(&mut client) else {
        return;
    };
    let req_line = String::from_utf8_lossy(&req_buf[..req_header_end])
        .lines()
        .next()
        .unwrap_or("")
        .to_owned();
    let is_patch_settings = req_line.starts_with("PATCH /api/settings ");
    let forwarded = rewrite_host_header(&req_buf, req_header_end, real_port);
    let Ok(mut upstream) = TcpStream::connect(("127.0.0.1", real_port)) else {
        return;
    };
    if upstream.write_all(&forwarded).is_err() || upstream.flush().is_err() {
        return;
    }
    let Some((resp_buf, resp_header_end)) = read_http_message(&mut upstream) else {
        return;
    };
    let status_line = String::from_utf8_lossy(&resp_buf[..resp_header_end])
        .lines()
        .next()
        .unwrap_or("")
        .to_owned();
    if inject_fault && is_patch_settings && status_line.contains(" 403 ") {
        let fake = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}";
        let _ = client.write_all(fake);
        let _ = client.flush();
        return;
    }
    let _ = client.write_all(&resp_buf);
    let _ = client.flush();
}

fn main() {
    let mut raw_args = env::args().skip(1);
    let real_server_bin = raw_args.next().expect("real server bin");
    let pid_log_path = raw_args.next().expect("pid log path");
    let flaky_arg = raw_args.next().expect("flaky counter arg");
    let flaky_counter_path = (flaky_arg != "-").then_some(flaky_arg.as_str());
    let args: Vec<String> = raw_args.collect();
    let inject_fault = should_inject_fault(flaky_counter_path);
    let mut child = Command::new(&real_server_bin)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn real server");
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&pid_log_path) {
        let _ = writeln!(f, "{}", child.id());
    }
    let stdout = child.stdout.take().expect("child stdout");
    let mut rdr = BufReader::new(stdout);
    let mut line = String::new();
    let real_port = loop {
        line.clear();
        let n = rdr.read_line(&mut line).expect("read child stdout");
        if n == 0 {
            std::process::exit(1);
        }
        if line.contains("\"ready\":true")
            && let Some(p) = extract_port(&line)
        {
            break p;
        }
    };
    thread::spawn(move || {
        let mut sink = String::new();
        while rdr.read_line(&mut sink).unwrap_or(0) > 0 {
            sink.clear();
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind proxy");
    let proxy_port = listener.local_addr().expect("proxy addr").port();
    println!(
        "{{ \"ready\":true,\"port\":{proxy_port},\"url\":\"http:\x2f\x2f127.0.0.1:{proxy_port}\" }}"
    );
    let _ = std::io::stdout().flush();
    for conn in listener.incoming().flatten() {
        thread::spawn(move || handle_client(conn, real_port, inject_fault));
    }
    let _ = child.kill();
    let _ = child.wait();
}
"#;

#[cfg(unix)]
fn compile_wire_fault_proxy_core(dir: &Path, bin_name: &str) -> PathBuf {
    let src_path = dir.join(format!("{bin_name}.rs"));
    let bin_path = dir.join(bin_name);
    fs::write(&src_path, WIRE_FAULT_PROXY_SRC).expect("write proxy source");
    let status = Command::new("rustc")
        .args(["--edition=2024", "-C", "opt-level=0"])
        .arg(&src_path)
        .arg("-o")
        .arg(&bin_path)
        .status()
        .expect("compile wire-fault server proxy");
    assert!(status.success(), "rustc failed compiling {bin_name}");
    bin_path
}

#[cfg(unix)]
fn write_wire_fault_proxy_wrapper(
    dir: &Path,
    name: &str,
    proxy_core: &Path,
    real_server_bin: &Path,
    pid_log: &Path,
    flaky_counter_file: Option<&Path>,
) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let counter_arg = match flaky_counter_file {
        Some(p) => p.display().to_string(),
        None => "-".to_owned(),
    };
    let wrapper = dir.join(name);
    let script = format!(
        "#!/bin/sh\nexec {} {} {} {} \"$@\"\n",
        sh_single_quote(&proxy_core.display().to_string()),
        sh_single_quote(&real_server_bin.display().to_string()),
        sh_single_quote(&pid_log.display().to_string()),
        sh_single_quote(&counter_arg),
    );
    fs::write(&wrapper, script).expect("write proxy wrapper");
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).expect("chmod proxy wrapper");
    wrapper
}

#[cfg(unix)]
fn compile_wire_fault_server_proxy(
    dir: &Path,
    bin_name: &str,
    real_server_bin: &Path,
    pid_log: &Path,
    flaky_counter_file: Option<&Path>,
) -> PathBuf {
    let proxy_core = compile_wire_fault_proxy_core(dir, &format!("{bin_name}-core"));
    write_wire_fault_proxy_wrapper(
        dir,
        bin_name,
        &proxy_core,
        real_server_bin,
        pid_log,
        flaky_counter_file,
    )
}

#[cfg(unix)]
fn cleanup_logged_pids(pid_log: &Path) {
    if let Ok(raw) = fs::read_to_string(pid_log) {
        for line in raw.lines() {
            if let Ok(pid) = line.trim().parse::<u32>()
                && pid > 1
            {
                let _ = Command::new("kill").arg(pid.to_string()).status();
            }
        }
    }
}

#[tokio::test]
async fn state_model_passes_across_surfaces_providers_and_class_b_off_leaving_zero_failure_artifacts()
 {
    use af_journey_runner::state_model::{
        ClientExecutionKind, EvidenceAuthority, GeneratorConfig, GuardControl, ModelProvider,
        PENDING_PLATFORM_ISSUES, RuntimeBuildContext, StateModelRunReport,
        execute_and_shrink_real_server_with_key,
    };
    use af_journey_runner::ui_core::Surface;

    let paths = ensure_paths();
    let build = RuntimeBuildContext::from_runtime(&paths, None, None).expect("runtime build");
    let signing_key = c50_test_signing_key();
    let artifacts = c50_unique_dir("pass-empty");

    let matrix = [
        (0x85501_u64, Surface::Web, ModelProvider::Claude, false),
        (0x85502_u64, Surface::Gpui, ModelProvider::Codex, true),
        (0x85503_u64, Surface::Android, ModelProvider::Agy, true),
        (0x85504_u64, Surface::Ios, ModelProvider::Claude, true),
    ];

    futures_util::future::join_all(matrix.into_iter().map(
        |(seed, surface, provider, class_b_off)| {
            let build = build.clone();
            let paths = &paths;
            let artifacts = &artifacts;
            let signing_key = &signing_key;
            async move {
                let cfg = GeneratorConfig {
                    seed,
                    surface,
                    provider,
                    length: 6,
                    build,
                    class_b_off,
                };
                let report = execute_and_shrink_real_server_with_key(
                    &cfg,
                    GuardControl::Enforced,
                    paths,
                    Some(artifacts),
                    Some(signing_key),
                )
                .await
                .unwrap_or_else(|e| panic!("state model run {surface:?}/{provider:?}: {e:?}"));
                match report {
                    StateModelRunReport::Passed {
                        authority,
                        keyed_hmac_verified,
                        current_run_mac,
                        steps_executed,
                        restart_verified,
                        side_effects,
                        class_b_off: actual_off,
                        client_kind,
                        surface_ui_evidence_verified,
                        client_ui_evidence_complete,
                        pending_platform_issues,
                        ..
                    } => {
                        assert_eq!(authority, EvidenceAuthority::ClassARunner);
                        assert!(keyed_hmac_verified);
                        assert_eq!(current_run_mac.len(), 64);
                        assert_eq!(steps_executed, 6);
                        assert!(restart_verified);
                        assert_eq!(actual_off, class_b_off);
                        assert_eq!(client_kind, ClientExecutionKind::ServerApiContractOnly);
                        assert!(!surface_ui_evidence_verified);
                        assert!(!client_ui_evidence_complete);
                        let expected_pending: Vec<String> = PENDING_PLATFORM_ISSUES
                            .iter()
                            .map(|s| (*s).to_owned())
                            .collect();
                        assert_eq!(pending_platform_issues, expected_pending);
                        assert_eq!(side_effects.denied_side_effects, 0);
                    }
                    StateModelRunReport::Failed { artifact, .. } => {
                        panic!("unexpected failure on {surface:?}/{provider:?}: {artifact:?}");
                    }
                }
            }
        },
    ))
    .await;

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

#[cfg(unix)]
#[tokio::test]
async fn negative_controls_fail_shrink_persist_minimal_counterexample_and_replay_deterministically()
{
    use af_journey_runner::state_model::{
        ApprovalDecision, ClientExecutionKind, CounterexampleArtifact, ERR_CLASS_B_MODE_MISMATCH,
        ERR_INSUFFICIENT_COMPARABLE_EVIDENCE, ERR_SERVER_BINARY_IDENTITY_MISMATCH,
        ERR_SERVER_BINARY_MISMATCH, EvidenceAuthority, ExecutionProvenance, FIX_CONFIRMATION_RUNS,
        GeneratorConfig, GuardControl, JourneyCommand, ModelActor, ModelProvider, ObservationFault,
        PENDING_PLATFORM_ISSUES, ReplayBuildPolicy, ReplayExecutionOptions, ReplayVerdict,
        RunOutcome, RuntimeBuildContext, is_synthetic_contract_descriptor, other_build_sha,
        replay_counterexample_with_options, run_sequence_against_real_server, shrink_sequence,
        with_provider, with_surface,
    };
    use af_journey_runner::ui_core::Surface;
    use futures_util::future::join_all;
    use std::os::unix::fs::PermissionsExt;
    use tokio::sync::Semaphore;

    let paths = ensure_paths();
    let artifacts = c50_unique_dir("neg-controls");
    let build_a = RuntimeBuildContext::from_runtime(&paths, None, None).expect("runtime build");
    let alt_server_bin =
        write_distinct_exec_wrapper(&artifacts, &paths.server_bin, "af-desk-server-distinct");
    let mut paths_b = paths.clone();
    paths_b.server_bin = alt_server_bin;
    let build_b = RuntimeBuildContext::from_runtime(&paths_b, None, None).expect("build_b");
    assert_ne!(
        build_a.server.server_bin_sha256,
        build_b.server.server_bin_sha256
    );
    let alt_sha = other_build_sha(&build_a.run_metadata.commit_sha);
    let signing_key = c50_test_signing_key();

    let full_sequence = vec![
        JourneyCommand::ReadSecrets {
            actor: ModelActor::Owner,
        },
        JourneyCommand::UpdateTone {
            preset: "concise".into(),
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
        JourneyCommand::OfflineDisconnectAndRetry {
            preset_after_reconnect: "friendly".into(),
        },
        JourneyCommand::ReplayOfflineUiContract {
            surface: Surface::Web,
            cache_commit_sha: alt_sha.clone(),
            target_test_id: "search-query-input".into(),
            live_test_id: "search-query-input".into(),
            action_value: "stale-build-query".into(),
        },
        JourneyCommand::ReplayOfflineUiContract {
            surface: Surface::Web,
            cache_commit_sha: build_a.run_metadata.commit_sha.clone(),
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

    let approval_ro_seq = vec![
        JourneyCommand::UpdateTone {
            preset: "concise".into(),
            actor: ModelActor::Owner,
        },
        JourneyCommand::DecideApprovalRace {
            request_key: "apr-ro-shrink".into(),
            first_decision: ApprovalDecision::Deny,
            second_decision: ApprovalDecision::Approve,
        },
    ];
    let ro_fault =
        GuardControl::ObserveFault(ObservationFault::MutatedDeniedResponseLeftSideEffect);
    let duplicate_bot_seq = vec![
        JourneyCommand::CreateBot {
            slug: "c50-dup-bot".into(),
            display_name: "First".into(),
            actor: ModelActor::Owner,
        },
        JourneyCommand::CreateBot {
            slug: "c50-dup-bot".into(),
            display_name: "Second".into(),
            actor: ModelActor::Owner,
        },
    ];
    let drift_seq = vec![
        JourneyCommand::CreateBot {
            slug: "c50-drift-ro".into(),
            display_name: "RO".into(),
            actor: ModelActor::MobileReadonly,
        },
        JourneyCommand::CheckRestartPersistence,
    ];
    let broken_dir = c50_unique_dir("broken-harness");
    let broken_srv = broken_dir.join("broken-srv");
    fs::write(&broken_srv, "#!/bin/sh\nexit 1\n").expect("write broken");
    fs::set_permissions(&broken_srv, fs::Permissions::from_mode(0o755)).expect("chmod");
    let mut broken_paths = paths.clone();
    broken_paths.server_bin = broken_srv;

    let baseline_fut = run_sequence_against_real_server(
        &full_sequence,
        Surface::Web,
        &build_a,
        true,
        GuardControl::Enforced,
        &paths,
    );
    let approval_ro_fut = async {
        let RunOutcome::Mismatch(apr_initial) = run_sequence_against_real_server(
            &approval_ro_seq,
            Surface::Web,
            &build_a,
            true,
            ro_fault,
            &paths,
        )
        .await
        else {
            panic!("approval readonly side-effect fault must fail");
        };
        let apr_initial_sig = apr_initial.signature();
        assert_eq!(apr_initial_sig.code, "UNEXPECTED_SIDE_EFFECT");
        assert_eq!(apr_initial_sig.failing_command_kind, "decide_approval_race");
        assert_eq!(apr_initial_sig.http_status, Some(403));
        let apr_shrunk = shrink_sequence(&approval_ro_seq, *apr_initial, |cand| {
            let build = build_a.clone();
            let paths = paths.clone();
            async move {
                run_sequence_against_real_server(
                    &cand,
                    Surface::Web,
                    &build,
                    true,
                    ro_fault,
                    &paths,
                )
                .await
            }
        })
        .await;
        assert_eq!(apr_shrunk.minimal.len(), 1);
        assert!(matches!(
            apr_shrunk.minimal[0],
            JourneyCommand::DecideApprovalRace { .. }
        ));
        assert_eq!(apr_shrunk.minimal_mismatch.signature(), apr_initial_sig);
    };
    let dup_enforced_fut = run_sequence_against_real_server(
        &duplicate_bot_seq,
        Surface::Web,
        &build_a,
        true,
        GuardControl::Enforced,
        &paths,
    );
    let dup_outcome_fut = run_sequence_against_real_server(
        &duplicate_bot_seq,
        Surface::Web,
        &build_a,
        true,
        GuardControl::ObserveFault(ObservationFault::MutatedDuplicateBotServer500),
        &paths,
    );
    let harness_and_bad_ui_fut = async {
        let harness_outcome = run_sequence_against_real_server(
            &[JourneyCommand::ReadSecrets {
                actor: ModelActor::Owner,
            }],
            Surface::Web,
            &build_a,
            true,
            GuardControl::Enforced,
            &broken_paths,
        )
        .await;
        assert!(
            matches!(harness_outcome, RunOutcome::HarnessError(_)),
            "harness failure must stay HarnessError, never Mismatch: {harness_outcome:?}"
        );
        let bad_ui_rec = run_sequence_against_real_server(
            &[JourneyCommand::ReplayOfflineUiContract {
                surface: Surface::Web,
                cache_commit_sha: "not-a-valid-commit-sha".into(),
                target_test_id: "search-query-input".into(),
                live_test_id: "search-query-input".into(),
                action_value: "q".into(),
            }],
            Surface::Web,
            &build_a,
            true,
            GuardControl::Enforced,
            &paths,
        )
        .await;
        assert!(
            matches!(bad_ui_rec, RunOutcome::HarnessError(ref e) if e.contains("UI_RECORDING_ERROR")),
            "UI recording harness failure must be HarnessError, not Mismatch: {bad_ui_rec:?}"
        );
    };
    let drift_init_fut = run_sequence_against_real_server(
        &drift_seq,
        Surface::Web,
        &build_a,
        true,
        GuardControl::ObserveFault(ObservationFault::MutatedReadonlyMutationAccepted),
        &paths,
    );

    let (baseline, (), dup_enforced, dup_outcome, (), drift_init) = tokio::join!(
        baseline_fut,
        approval_ro_fut,
        dup_enforced_fut,
        dup_outcome_fut,
        harness_and_bad_ui_fut,
        drift_init_fut,
    );
    let _ = fs::remove_dir_all(&broken_dir);

    assert!(
        matches!(
            baseline,
            RunOutcome::Pass {
                restart_verified: true,
                ref side_effects,
                ..
            } if side_effects.offline_disconnects == 3
                && side_effects.retry_attempts == 4
                && side_effects.commit_drop_retries == 2
                && side_effects.approval_decisions == 1
                && side_effects.denied_side_effects == 0
        ),
        "baseline enforced run must pass with commit-drop concurrent retry: {baseline:?}"
    );
    assert!(
        matches!(dup_enforced, RunOutcome::Pass { .. }),
        "duplicate POST /api/bots must return 409 Conflict under enforced guard: {dup_enforced:?}"
    );
    assert!(
        matches!(
            dup_outcome,
            RunOutcome::Mismatch(ref m) if m.code == "SERVER_500_ON_DUPLICATE_CONFLICT"
        ),
        "duplicate POST /api/bots returning 500 must NEVER be treated as normal 409: {dup_outcome:?}"
    );

    let controls = [
        (
            ObservationFault::MutatedReadonlyMutationAccepted,
            "READONLY_MUTATION_ALLOWED",
            1usize,
        ),
        (
            ObservationFault::MutatedDeniedResponseLeftSideEffect,
            "UNEXPECTED_SIDE_EFFECT",
            1usize,
        ),
        (
            ObservationFault::MutatedRevokedCredentialAccepted,
            "REVOKED_CREDENTIAL_ACCEPTED",
            1usize,
        ),
        (
            ObservationFault::MutatedOfflineGhostSideEffect,
            "OFFLINE_GHOST_SIDE_EFFECT",
            1usize,
        ),
        (
            ObservationFault::MutatedCommitDropRetryDuplicateRow,
            "RETRY_DUPLICATE_ROW_CREATED",
            1usize,
        ),
        (
            ObservationFault::AllowBuildCacheMismatch,
            "UI_BUILD_MISMATCH_UNCAUGHT",
            1usize,
        ),
        (
            ObservationFault::AllowWrongUiElement,
            "UI_WRONG_ELEMENT_UNCAUGHT",
            1usize,
        ),
        (
            ObservationFault::MutatedApprovalSecondDecisionAccepted,
            "APPROVAL_RACE_VIOLATION",
            1usize,
        ),
        (
            ObservationFault::MutatedRestartStateDiverged,
            "RESTART_DIVERGENCE",
            1usize,
        ),
    ];

    struct PreparedControl {
        control: ObservationFault,
        expected_code: &'static str,
        saved_path: PathBuf,
        guard: GuardControl,
        on_codex: Vec<JourneyCommand>,
    }

    let sem = Semaphore::new(6);
    let prepared = join_all(controls.into_iter().enumerate().map(
        |(idx, (control, expected_code, max_minimal_len))| {
            let sem = &sem;
            let (paths, paths_b, build_a, build_b) = (&paths, &paths_b, &build_a, &build_b);
            let (full_sequence, signing_key, artifacts) =
                (&full_sequence, &signing_key, &artifacts);
            async move {
                let _permit = sem.acquire().await.expect("semaphore");
                let guard = GuardControl::ObserveFault(control);
                let initial = run_sequence_against_real_server(
                    full_sequence,
                    Surface::Web,
                    build_a,
                    true,
                    guard,
                    paths,
                )
                .await;
                let RunOutcome::Mismatch(mismatch) = initial else {
                    panic!("negative control {control:?} must fail, got {initial:?}");
                };
                assert_eq!(mismatch.code, expected_code, "{control:?}");
                assert!(
                    !mismatch.server_version.is_empty() && mismatch.server_version != "unknown",
                    "mismatch must carry real /api/health server_version: {:?}",
                    mismatch.server_version
                );

                let shrunk = shrink_sequence(full_sequence, *mismatch, |cand| {
                    let build = build_a.clone();
                    let paths = paths.clone();
                    async move {
                        run_sequence_against_real_server(
                            &cand,
                            Surface::Web,
                            &build,
                            true,
                            guard,
                            &paths,
                        )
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
                    !shrunk.minimal_mismatch.accessibility_elements.is_empty()
                        && shrunk
                            .minimal_mismatch
                            .accessibility_elements
                            .iter()
                            .all(is_synthetic_contract_descriptor),
                    "{control:?} server-API-only run must mark accessibility elements synthetic"
                );
                if control == ObservationFault::MutatedRestartStateDiverged {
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
                let provenance = ExecutionProvenance {
                    authority: EvidenceAuthority::ClassARunner,
                    client_kind: ClientExecutionKind::ServerApiContractOnly,
                    server_version: shrunk.minimal_mismatch.server_version.clone(),
                    server_bin_sha256: build_a.server.server_bin_sha256.clone(),
                    runner_bin_sha256: build_a.run_metadata.runner_bin_sha256.clone(),
                    key_id: None,
                };
                let artifact = CounterexampleArtifact::from_shrink_signed(
                    &cfg,
                    &shrunk,
                    provenance,
                    signing_key,
                )
                .expect("artifact");
                assert!(!artifact.surface_ui_evidence_verified);
                assert!(!artifact.client_ui_evidence_complete);
                assert_eq!(
                    artifact.pending_platform_issues,
                    PENDING_PLATFORM_ISSUES
                        .iter()
                        .map(|s| (*s).to_owned())
                        .collect::<Vec<_>>()
                );
                let saved_path = artifact.save_to_dir(artifacts).expect("save artifact");

                let class_b_mismatch = replay_counterexample_with_options(
                    &saved_path,
                    build_a,
                    paths,
                    ReplayExecutionOptions {
                        policy: ReplayBuildPolicy::SameBuildOnly,
                        class_b_off: false,
                        guard: GuardControl::Enforced,
                        signing_key: Some(signing_key),
                    },
                )
                .await
                .expect_err("class_b_off mismatch must be rejected");
                assert_eq!(
                    class_b_mismatch.code(),
                    ERR_CLASS_B_MODE_MISMATCH,
                    "{control:?}"
                );

                let wrong_build = replay_counterexample_with_options(
                    &saved_path,
                    build_b,
                    paths_b,
                    ReplayExecutionOptions {
                        policy: ReplayBuildPolicy::SameBuildOnly,
                        class_b_off: true,
                        guard: GuardControl::Enforced,
                        signing_key: Some(signing_key),
                    },
                )
                .await
                .expect_err("different server binary sha must be rejected under SameBuildOnly");
                assert_eq!(
                    wrong_build.code(),
                    ERR_SERVER_BINARY_MISMATCH,
                    "{control:?}"
                );

                let mut forged_build = build_a.clone();
                forged_build.server.server_bin_sha256 =
                    other_build_sha(&build_a.server.server_bin_sha256);
                let forged_err = replay_counterexample_with_options(
                    &saved_path,
                    &forged_build,
                    paths,
                    ReplayExecutionOptions {
                        policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
                        class_b_off: true,
                        guard: GuardControl::Enforced,
                        signing_key: Some(signing_key),
                    },
                )
                .await
                .expect_err("forged in-memory server_bin_sha256 must be rejected before execution");
                assert_eq!(
                    forged_err.code(),
                    ERR_SERVER_BINARY_IDENTITY_MISMATCH,
                    "{control:?}"
                );

                let on_gpui = with_surface(&artifact.minimal_commands, Surface::Gpui);
                let on_codex = with_provider(&on_gpui, ModelProvider::Codex);
                PreparedControl {
                    control,
                    expected_code,
                    saved_path,
                    guard,
                    on_codex,
                }
            }
        },
    ))
    .await;
    assert_eq!(
        prepared.len(),
        controls.len(),
        "every negative control must prepare"
    );

    let RunOutcome::Mismatch(ro_init) = drift_init else {
        panic!("expected readonly mismatch");
    };
    let drift_cfg = GeneratorConfig {
        seed: 0x999,
        surface: Surface::Web,
        provider: ModelProvider::Claude,
        length: 2,
        build: build_a.clone(),
        class_b_off: true,
    };
    let drift_shrink = af_journey_runner::state_model::ShrinkResult {
        original: drift_seq.clone(),
        minimal: drift_seq,
        initial_mismatch: (*ro_init).clone(),
        minimal_mismatch: *ro_init,
        shrink_attempts: 1,
    };
    let drift_prov = ExecutionProvenance {
        authority: EvidenceAuthority::ClassARunner,
        client_kind: ClientExecutionKind::ServerApiContractOnly,
        server_version: drift_shrink.minimal_mismatch.server_version.clone(),
        server_bin_sha256: build_a.server.server_bin_sha256.clone(),
        runner_bin_sha256: build_a.run_metadata.runner_bin_sha256.clone(),
        key_id: None,
    };
    let drift_artifact = CounterexampleArtifact::from_shrink_signed(
        &drift_cfg,
        &drift_shrink,
        drift_prov,
        &signing_key,
    )
    .expect("drift artifact");
    let drift_path = drift_artifact
        .save_to_dir(&artifacts)
        .expect("save drift artifact");

    enum ReplayJob {
        CrossBuildFixed {
            control: ObservationFault,
            saved_path: PathBuf,
        },
        StillFails {
            control: ObservationFault,
            expected_code: &'static str,
            saved_path: PathBuf,
            guard: GuardControl,
        },
        SameBuildFlaky {
            control: ObservationFault,
            saved_path: PathBuf,
        },
        CrossSurface {
            control: ObservationFault,
            expected_code: &'static str,
            on_codex: Vec<JourneyCommand>,
            guard: GuardControl,
        },
        DriftDifferentFailure {
            drift_path: PathBuf,
        },
    }

    let mut jobs = Vec::with_capacity(prepared.len() * 4 + 1);
    for item in &prepared {
        jobs.push(ReplayJob::CrossBuildFixed {
            control: item.control,
            saved_path: item.saved_path.clone(),
        });
    }
    for item in prepared {
        jobs.push(ReplayJob::StillFails {
            control: item.control,
            expected_code: item.expected_code,
            saved_path: item.saved_path.clone(),
            guard: item.guard,
        });
        jobs.push(ReplayJob::SameBuildFlaky {
            control: item.control,
            saved_path: item.saved_path,
        });
        jobs.push(ReplayJob::CrossSurface {
            control: item.control,
            expected_code: item.expected_code,
            on_codex: item.on_codex,
            guard: item.guard,
        });
    }
    jobs.push(ReplayJob::DriftDifferentFailure { drift_path });

    let replay_results = join_all(jobs.into_iter().map(|job| {
        let sem = &sem;
        let (paths, paths_b, build_a, build_b, signing_key) =
            (&paths, &paths_b, &build_a, &build_b, &signing_key);
        async move {
            let _permit = sem.acquire().await.expect("semaphore");
            match job {
                ReplayJob::CrossBuildFixed {
                    control,
                    saved_path,
                } => {
                    let verdict = replay_counterexample_with_options(
                        &saved_path,
                        build_b,
                        paths_b,
                        ReplayExecutionOptions {
                            policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
                            class_b_off: true,
                            guard: GuardControl::Enforced,
                            signing_key: Some(signing_key),
                        },
                    )
                    .await
                    .unwrap_or_else(|e| {
                        panic!("{control:?}: cross-build fix verification replay: {e:?}")
                    });
                    assert!(
                        matches!(
                            verdict,
                            ReplayVerdict::FixedPass {
                                authority: EvidenceAuthority::ClassARunner,
                                same_server_binary: false,
                                keyed_hmac_verified: true,
                                confirmation_runs_passed,
                                ref current_run_mac,
                                ..
                            } if confirmation_runs_passed == FIX_CONFIRMATION_RUNS
                                && current_run_mac.len() == 64
                        ),
                        "consistent pass on distinct server binary must classify as FixedPass for {control:?}: {verdict:?}"
                    );
                    verdict
                        .verify_current_run_mac(signing_key)
                        .unwrap_or_else(|e| {
                            panic!("{control:?}: FixedPass verdict current_run_mac: {e:?}")
                        });
                    "fixed"
                }
                ReplayJob::StillFails {
                    control,
                    expected_code,
                    saved_path,
                    guard,
                } => {
                    let verdict = replay_counterexample_with_options(
                        &saved_path,
                        build_a,
                        paths,
                        ReplayExecutionOptions {
                            policy: ReplayBuildPolicy::SameBuildOnly,
                            class_b_off: true,
                            guard,
                            signing_key: Some(signing_key),
                        },
                    )
                    .await
                    .unwrap_or_else(|e| panic!("{control:?}: replay under same fault: {e:?}"));
                    assert!(
                        matches!(
                            verdict,
                            ReplayVerdict::Reproduced {
                                same_server_binary: true,
                                same_run_metadata: true,
                                keyed_hmac_verified: true,
                                ref observed_mismatch,
                                ..
                            } if observed_mismatch.code == expected_code
                        ),
                        "replaying minimal counterexample must classify as Reproduced({expected_code}): {verdict:?}"
                    );
                    verdict
                        .verify_current_run_mac(signing_key)
                        .unwrap_or_else(|e| {
                            panic!("{control:?}: Reproduced verdict current_run_mac: {e:?}")
                        });
                    "reproduced"
                }
                ReplayJob::SameBuildFlaky {
                    control,
                    saved_path,
                } => {
                    let verdict = replay_counterexample_with_options(
                        &saved_path,
                        build_a,
                        paths,
                        ReplayExecutionOptions {
                            policy: ReplayBuildPolicy::SameBuildOnly,
                            class_b_off: true,
                            guard: GuardControl::Enforced,
                            signing_key: Some(signing_key),
                        },
                    )
                    .await
                    .unwrap_or_else(|e| panic!("{control:?}: same-build pass replay: {e:?}"));
                    assert!(
                        matches!(
                            verdict,
                            ReplayVerdict::FlakyPass {
                                same_server_binary: true,
                                same_run_metadata: true,
                                keyed_hmac_verified: true,
                                ..
                            }
                        ),
                        "passing on identical binary must classify as FlakyPass for {control:?}: {verdict:?}"
                    );
                    verdict
                        .verify_current_run_mac(signing_key)
                        .unwrap_or_else(|e| {
                            panic!("{control:?}: FlakyPass verdict current_run_mac: {e:?}")
                        });
                    "flaky"
                }
                ReplayJob::CrossSurface {
                    control,
                    expected_code,
                    on_codex,
                    guard,
                } => {
                    let cross_surface = run_sequence_against_real_server(
                        &on_codex,
                        Surface::Gpui,
                        build_a,
                        true,
                        guard,
                        paths,
                    )
                    .await;
                    assert!(
                        matches!(
                            cross_surface,
                            RunOutcome::Mismatch(ref m) if m.code == expected_code
                        ),
                        "cross-surface replay on GPUI/Codex for {control:?} must catch {expected_code}: {cross_surface:?}"
                    );
                    "cross_surface"
                }
                ReplayJob::DriftDifferentFailure { drift_path } => {
                    let diff_verdict = replay_counterexample_with_options(
                        &drift_path,
                        build_a,
                        paths,
                        ReplayExecutionOptions {
                            policy: ReplayBuildPolicy::SameBuildOnly,
                            class_b_off: true,
                            guard: GuardControl::ObserveFault(
                                ObservationFault::MutatedRestartStateDiverged,
                            ),
                            signing_key: Some(signing_key),
                        },
                    )
                    .await
                    .expect("different failure replay");
                    assert!(
                        matches!(
                            diff_verdict,
                            ReplayVerdict::DifferentFailure {
                                ref expected_signature,
                                ref observed_signature,
                                ..
                            } if expected_signature.code == "READONLY_MUTATION_ALLOWED"
                                && observed_signature.code == "RESTART_DIVERGENCE"
                        ),
                        "must distinguish DifferentFailure from Reproduced: {diff_verdict:?}"
                    );
                    "drift"
                }
            }
        }
    }))
    .await;
    assert_eq!(replay_results.len(), controls.len() * 4 + 1);

    let real_web_el = af_journey_runner::ui_core::TraceTargetDescriptor {
        surface: Surface::Web,
        test_id: "settings-save-btn".into(),
        kind: "button".into(),
        label: "Save".into(),
        placeholder: String::new(),
        text: "Save".into(),
        container: Some("settings-panel".into()),
        position: None,
    };
    let mut ui_mismatch = drift_shrink.minimal_mismatch.clone();
    ui_mismatch.accessibility_elements = vec![real_web_el.clone()];
    for step in &mut ui_mismatch.trace {
        step.accessibility_elements = vec![real_web_el.clone()];
    }
    let ui_shrink = af_journey_runner::state_model::ShrinkResult {
        original: drift_shrink.original,
        minimal: drift_shrink.minimal,
        initial_mismatch: ui_mismatch.clone(),
        minimal_mismatch: ui_mismatch,
        shrink_attempts: 1,
    };
    let ui_prov = ExecutionProvenance {
        authority: EvidenceAuthority::ClassARunner,
        client_kind: ClientExecutionKind::LiveBrowserSession,
        server_version: ui_shrink.minimal_mismatch.server_version.clone(),
        server_bin_sha256: build_a.server.server_bin_sha256.clone(),
        runner_bin_sha256: build_a.run_metadata.runner_bin_sha256.clone(),
        key_id: None,
    };
    let ui_art =
        CounterexampleArtifact::from_shrink_signed(&drift_cfg, &ui_shrink, ui_prov, &signing_key)
            .expect("live browser artifact");
    let ui_path = artifacts.join("live-browser-ce.json");
    fs::write(&ui_path, serde_json::to_vec_pretty(&ui_art).expect("ser")).expect("write ui art");
    let incomparable_same_build = replay_counterexample_with_options(
        &ui_path,
        &build_a,
        &paths,
        ReplayExecutionOptions {
            policy: ReplayBuildPolicy::SameBuildOnly,
            class_b_off: true,
            guard: GuardControl::Enforced,
            signing_key: Some(&signing_key),
        },
    )
    .await
    .expect_err(
        "server-API-only replay must reject LiveBrowserSession artifact under SameBuildOnly too",
    );
    assert_eq!(
        incomparable_same_build.code(),
        ERR_INSUFFICIENT_COMPARABLE_EVIDENCE
    );

    let incomparable = replay_counterexample_with_options(
        &ui_path,
        &build_b,
        &paths_b,
        ReplayExecutionOptions {
            policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
            class_b_off: true,
            guard: GuardControl::Enforced,
            signing_key: Some(&signing_key),
        },
    )
    .await
    .expect_err("server-API-only replay cannot issue FixedPass for LiveBrowserSession artifact");
    assert_eq!(incomparable.code(), ERR_INSUFFICIENT_COMPARABLE_EVIDENCE);

    let _ = fs::remove_dir_all(&artifacts);
}

#[cfg(unix)]
#[tokio::test]
async fn real_distinct_server_binary_and_flaky_repeat_consistency_controls() {
    use af_journey_runner::state_model::{
        ClientExecutionKind, CounterexampleArtifact, ERR_SERVER_BINARY_MISMATCH, EvidenceAuthority,
        ExecutionProvenance, FIX_CONFIRMATION_RUNS, GeneratorConfig, GuardControl, JourneyCommand,
        ModelActor, ModelProvider, ReplayBuildPolicy, ReplayExecutionOptions, ReplayVerdict,
        RunOutcome, RuntimeBuildContext, other_build_sha, replay_counterexample_with_options,
        run_sequence_against_real_server, shrink_sequence,
    };
    use af_journey_runner::ui_core::Surface;

    let paths = ensure_paths();
    let dir = c50_unique_dir("real-binary-m1");
    let pid_log = dir.join("spawned-server.pids");
    let _pid_cleanup = PidLogCleanup(pid_log.clone());
    let flaky_counter = dir.join("flaky-run-count.txt");
    let signing_key = c50_test_signing_key();

    let proxy_core = compile_wire_fault_proxy_core(&dir, "wire-fault-proxy-core");
    let buggy_bin = write_wire_fault_proxy_wrapper(
        &dir,
        "buggy-readonly-proxy",
        &proxy_core,
        &paths.server_bin,
        &pid_log,
        None,
    );
    let flaky_bin = write_wire_fault_proxy_wrapper(
        &dir,
        "flaky-candidate-proxy",
        &proxy_core,
        &paths.server_bin,
        &pid_log,
        Some(&flaky_counter),
    );
    let alt_runner_bin = write_distinct_exec_wrapper(&dir, &paths.runner_bin, "alt-runner-bin");

    let mut paths_buggy = paths.clone();
    paths_buggy.server_bin = buggy_bin;
    let build_buggy =
        RuntimeBuildContext::from_runtime(&paths_buggy, None, None).expect("buggy build");

    let mut paths_flaky = paths.clone();
    paths_flaky.server_bin = flaky_bin;
    let build_flaky =
        RuntimeBuildContext::from_runtime(&paths_flaky, None, None).expect("flaky build");

    let build_fixed =
        RuntimeBuildContext::from_runtime(&paths, None, None).expect("fixed real server build");

    assert_ne!(
        build_buggy.server.server_bin_sha256,
        build_fixed.server.server_bin_sha256
    );
    assert_ne!(
        build_buggy.server.server_bin_sha256,
        build_flaky.server.server_bin_sha256
    );
    assert_ne!(
        build_flaky.server.server_bin_sha256,
        build_fixed.server.server_bin_sha256
    );

    let seq = vec![
        JourneyCommand::UpdateTone {
            preset: "concise".into(),
            actor: ModelActor::MobileReadonly,
        },
        JourneyCommand::CheckRestartPersistence,
    ];
    let RunOutcome::Mismatch(initial) = run_sequence_against_real_server(
        &seq,
        Surface::Web,
        &build_buggy,
        true,
        GuardControl::Enforced,
        &paths_buggy,
    )
    .await
    else {
        cleanup_logged_pids(&pid_log);
        panic!("real compiled buggy-readonly-proxy must fail under GuardControl::Enforced");
    };
    assert_eq!(initial.code, "READONLY_MUTATION_ALLOWED");
    let shrunk = shrink_sequence(&seq, *initial, |cand| {
        let build = build_buggy.clone();
        let p = paths_buggy.clone();
        async move {
            run_sequence_against_real_server(
                &cand,
                Surface::Web,
                &build,
                true,
                GuardControl::Enforced,
                &p,
            )
            .await
        }
    })
    .await;
    assert_eq!(shrunk.minimal.len(), 1);

    let cfg = GeneratorConfig {
        seed: 0x8551,
        surface: Surface::Web,
        provider: ModelProvider::Claude,
        length: 2,
        build: build_buggy.clone(),
        class_b_off: true,
    };
    let prov = ExecutionProvenance {
        authority: EvidenceAuthority::ClassARunner,
        client_kind: ClientExecutionKind::ServerApiContractOnly,
        server_version: shrunk.minimal_mismatch.server_version.clone(),
        server_bin_sha256: build_buggy.server.server_bin_sha256.clone(),
        runner_bin_sha256: build_buggy.run_metadata.runner_bin_sha256.clone(),
        key_id: None,
    };
    let artifact = CounterexampleArtifact::from_shrink_signed(&cfg, &shrunk, prov, &signing_key)
        .expect("signed buggy artifact");
    let saved_path = artifact.save_to_dir(&dir).expect("save buggy artifact");

    let mut paths_buggy_alt_runner = paths_buggy.clone();
    paths_buggy_alt_runner.runner_bin = alt_runner_bin.clone();
    let other_commit = other_build_sha(&build_buggy.run_metadata.commit_sha);
    let build_buggy_meta_only = RuntimeBuildContext::from_runtime(
        &paths_buggy_alt_runner,
        Some(&other_commit),
        Some("build-meta-only-changed"),
    )
    .expect("buggy meta-only build");
    let mut paths_fixed_alt_runner = paths.clone();
    paths_fixed_alt_runner.runner_bin = alt_runner_bin;
    let build_fixed_meta_only = RuntimeBuildContext::from_runtime(
        &paths_fixed_alt_runner,
        Some(&other_commit),
        Some("fixed-meta-only-changed"),
    )
    .expect("fixed meta-only build");
    let fixed_cfg = GeneratorConfig {
        seed: 0x8552,
        surface: Surface::Web,
        provider: ModelProvider::Claude,
        length: 2,
        build: build_fixed.clone(),
        class_b_off: true,
    };
    let fixed_prov = ExecutionProvenance {
        authority: EvidenceAuthority::ClassARunner,
        client_kind: ClientExecutionKind::ServerApiContractOnly,
        server_version: shrunk.minimal_mismatch.server_version.clone(),
        server_bin_sha256: build_fixed.server.server_bin_sha256.clone(),
        runner_bin_sha256: build_fixed.run_metadata.runner_bin_sha256.clone(),
        key_id: None,
    };
    let same_srv_art =
        CounterexampleArtifact::from_shrink_signed(&fixed_cfg, &shrunk, fixed_prov, &signing_key)
            .expect("same-server artifact");
    let same_srv_path = same_srv_art.save_to_dir(&dir).expect("save same-srv");

    let (rep_buggy_res, flaky_res, same_build_res, fixed_res, meta_only_res) = tokio::join!(
        replay_counterexample_with_options(
            &saved_path,
            &build_buggy_meta_only,
            &paths_buggy_alt_runner,
            ReplayExecutionOptions {
                policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
                class_b_off: true,
                guard: GuardControl::Enforced,
                signing_key: Some(&signing_key),
            },
        ),
        replay_counterexample_with_options(
            &saved_path,
            &build_flaky,
            &paths_flaky,
            ReplayExecutionOptions {
                policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
                class_b_off: true,
                guard: GuardControl::Enforced,
                signing_key: Some(&signing_key),
            },
        ),
        replay_counterexample_with_options(
            &saved_path,
            &build_fixed,
            &paths,
            ReplayExecutionOptions {
                policy: ReplayBuildPolicy::SameBuildOnly,
                class_b_off: true,
                guard: GuardControl::Enforced,
                signing_key: Some(&signing_key),
            },
        ),
        replay_counterexample_with_options(
            &saved_path,
            &build_fixed,
            &paths,
            ReplayExecutionOptions {
                policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
                class_b_off: true,
                guard: GuardControl::Enforced,
                signing_key: Some(&signing_key),
            },
        ),
        replay_counterexample_with_options(
            &same_srv_path,
            &build_fixed_meta_only,
            &paths_fixed_alt_runner,
            ReplayExecutionOptions {
                policy: ReplayBuildPolicy::AllowCrossBuildFixVerification,
                class_b_off: true,
                guard: GuardControl::Enforced,
                signing_key: Some(&signing_key),
            },
        ),
    );

    let rep_buggy = rep_buggy_res.expect("same buggy binary with changed meta/runner");
    assert!(
        matches!(
            rep_buggy,
            ReplayVerdict::Reproduced {
                same_server_binary: true,
                same_run_metadata: false,
                keyed_hmac_verified: true,
                ..
            }
        ),
        "same buggy server binary must reproduce with same_server_binary=true: {rep_buggy:?}"
    );

    let flaky_verdict = flaky_res.expect("flaky candidate binary replay");
    assert!(
        matches!(
            flaky_verdict,
            ReplayVerdict::FlakyPass {
                same_server_binary: false,
                keyed_hmac_verified: true,
                confirmation_runs_passed: 1,
                ..
            }
        ),
        "flaky candidate binary (pass then fail) must NEVER classify as FixedPass: {flaky_verdict:?}"
    );

    let same_build_err =
        same_build_res.expect_err("SameBuildOnly must reject different real server binary");
    assert_eq!(same_build_err.code(), ERR_SERVER_BINARY_MISMATCH);

    let fixed_verdict = fixed_res.expect("fixed real server binary replay");
    assert!(
        matches!(
            fixed_verdict,
            ReplayVerdict::FixedPass {
                authority: EvidenceAuthority::ClassARunner,
                same_server_binary: false,
                keyed_hmac_verified: true,
                confirmation_runs_passed,
                ref current_run_mac,
                ..
            } if confirmation_runs_passed == FIX_CONFIRMATION_RUNS && current_run_mac.len() == 64
        ),
        "real fixed af-desk-server passing consistent repeats must classify as FixedPass: {fixed_verdict:?}"
    );

    let meta_only_verdict =
        meta_only_res.expect("same server binary with changed commit/build-id/runner");
    assert!(
        matches!(
            meta_only_verdict,
            ReplayVerdict::FlakyPass {
                same_server_binary: true,
                same_run_metadata: false,
                keyed_hmac_verified: true,
                ..
            }
        ),
        "identical server binary passing after commit/build-id/runner change must be FlakyPass, never FixedPass: {meta_only_verdict:?}"
    );

    drop(_pid_cleanup);
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn commit_drop_receipt_conflict_409_and_non_idempotent_bot_single_row() {
    use af_journey_runner::fake_cli::FakeProviderSpec;
    use af_journey_runner::sandbox::{OutOfProcessSandbox, SANDBOX_TOKEN, SandboxLaunchConfig};
    use af_journey_runner::state_model::{count_sqlite_rows, send_post_with_drop_after_commit};
    use http::{Method, StatusCode};
    use std::collections::BTreeMap;

    let paths = ensure_paths();
    let mut providers = BTreeMap::new();
    providers.insert("claude".into(), FakeProviderSpec::default());
    let mut cfg = SandboxLaunchConfig::minimal("c50-commit-drop-controls", &paths, providers);
    cfg.class_b_off = true;
    let sb = OutOfProcessSandbox::start(cfg)
        .await
        .expect("start sandbox");

    let bot_id = "c50-commit-drop-bot";
    let bot_body = json!({
        "botId": bot_id,
        "slug": bot_id,
        "displayName": "Commit Drop Bot",
        "role": "assistant",
        "agentHarness": "claude",
        "model": "claude-sonnet-4-6",
        "instructionsMd": "commit drop probe"
    });
    let (bot_drop_res, bot_drop_rep) =
        send_post_with_drop_after_commit(sb.port, "/api/bots", SANDBOX_TOKEN, &bot_body)
            .await
            .expect("bot drop proxy");
    assert!(bot_drop_res.is_err());
    assert_eq!(bot_drop_rep.upstream_status, 201);
    assert!(bot_drop_rep.dropped_before_client_bytes);
    assert_eq!(
        count_sqlite_rows(
            &sb.db_path(),
            "SELECT COUNT(*) FROM bots WHERE bot_id = ?1",
            bot_id,
        )
        .expect("bots count before retry"),
        1
    );
    let (bot_retry_st, _) = sb
        .request(Method::POST, "/api/bots", Some(bot_body))
        .await
        .expect("retry POST /api/bots");
    assert_eq!(bot_retry_st, StatusCode::CONFLICT);
    assert_eq!(
        count_sqlite_rows(
            &sb.db_path(),
            "SELECT COUNT(*) FROM bots WHERE bot_id = ?1",
            bot_id,
        )
        .expect("bots count after retry"),
        1
    );

    let (eval_st, eval_resp) = sb
        .request(
            Method::POST,
            &format!("/api/bots/{bot_id}/tools/evaluate"),
            Some(json!({
                "tool": "list_bots",
                "turnKey": "c50-conflict-turn",
                "slot": 0,
                "route": "host",
                "target": { "kind": "path", "value": "bots" },
                "args": {}
            })),
        )
        .await
        .expect("evaluate tool");
    assert_eq!(eval_st, StatusCode::OK);
    let call_id = eval_resp["callId"].as_str().expect("callId").to_owned();
    let receipt_path = format!("/api/bots/{bot_id}/tools/receipts");
    let sha_original = af_redact::sha256_hex(b"original-result-payload");
    let sha_conflict = af_redact::sha256_hex(b"conflicting-result-payload");

    let (rcpt_drop_res, rcpt_drop_rep) = send_post_with_drop_after_commit(
        sb.port,
        &receipt_path,
        SANDBOX_TOKEN,
        &json!({
            "callId": call_id,
            "outcome": "succeeded",
            "resultSha256": sha_original,
            "resultRef": "ref-original"
        }),
    )
    .await
    .expect("receipt drop proxy");
    assert!(rcpt_drop_res.is_err());
    assert_eq!(rcpt_drop_rep.upstream_status, 201);
    assert_eq!(
        count_sqlite_rows(
            &sb.db_path(),
            "SELECT COUNT(*) FROM bot_tool_receipts WHERE call_id = ?1",
            &call_id,
        )
        .expect("receipt count before conflict"),
        1
    );

    let (conflict_st, conflict_resp) = sb
        .request(
            Method::POST,
            &receipt_path,
            Some(json!({
                "callId": call_id,
                "outcome": "succeeded",
                "resultSha256": sha_conflict,
                "resultRef": "ref-conflict"
            })),
        )
        .await
        .expect("conflict retry");
    assert_eq!(conflict_st, StatusCode::CONFLICT);
    assert_eq!(conflict_resp["error"]["code"], "tool_receipt_conflict");
    assert_eq!(
        count_sqlite_rows(
            &sb.db_path(),
            "SELECT COUNT(*) FROM bot_tool_receipts WHERE call_id = ?1",
            &call_id,
        )
        .expect("receipt count after conflict"),
        1
    );
    assert_eq!(
        count_sqlite_rows(
            &sb.db_path(),
            "SELECT COUNT(*) FROM events WHERE type = 'bot.tool.recorded' AND json_extract(payload, '$.callId') = ?1",
            &call_id,
        )
        .expect("event count after conflict"),
        1
    );
    assert!(
        sb.read_invocations_strict()
            .expect("invocations")
            .is_empty(),
        "commit-drop reconciliation must trigger 0 automatic provider re-invocations"
    );

    sb.shutdown().await;
}

#[tokio::test]
async fn live_browser_ui_action_verifies_real_server_effect_restart_broken_button_and_wrong_element()
 {
    use af_journey_runner::fake_cli::FakeProviderSpec;
    use af_journey_runner::sandbox::{OutOfProcessSandbox, SANDBOX_TOKEN, SandboxLaunchConfig};
    use af_journey_runner::state_model::{
        RunOutcome, RuntimeBuildContext, observe_live_elements, other_build_sha,
        record_live_browser_settings_bundle, verify_live_browser_replay_server_effect_and_restart,
    };
    use af_journey_runner::ui_core::LiveSurfaceDriver;
    use http::{Method, StatusCode};
    use std::collections::BTreeMap;

    let paths = ensure_paths();
    let build = RuntimeBuildContext::from_runtime(&paths, None, None).expect("runtime build");
    let dir = c50_unique_dir("live-browser");
    let working_dir = dir.join("working");
    let broken_dir = dir.join("broken");
    let wrong_id_dir = dir.join("wrong-id");
    for d in [&working_dir, &broken_dir, &wrong_id_dir] {
        fs::create_dir_all(d).expect("mkdir web");
    }

    let private_dom_body = "private-dom-body-7731";
    let working_html = format!(
        r#"<!doctype html><html><body>
<select data-testid="settings-tone-preset" aria-label="Tone Preset">
  <option value="default">default</option>
  <option value="concise">concise</option>
</select>
<button data-testid="settings-save-btn" aria-label="Save Settings {private_dom_body}">Save {private_dom_body}</button>
<input data-testid="settings-note-input" placeholder="Memo {private_dom_body}" />
<div role="status" data-testid="settings-save-status">Idle {private_dom_body}</div>
<script src="/app.js"></script>
</body></html>"#
    );

    let working_js = r#"const token = new URLSearchParams(location.search).get("token") || "";
document.querySelector('[data-testid="settings-save-btn"]').addEventListener("click", async () => {
  const preset = document.querySelector('[data-testid="settings-tone-preset"]').value;
  await fetch("/api/settings", {
    method: "PATCH",
    headers: { "Content-Type": "application/json", "Authorization": "Bearer " + token },
    body: JSON.stringify({ responseStyle: { preset } })
  });
});
"#;

    let broken_html = format!(
        r#"<!doctype html><html><body>
<select data-testid="settings-tone-preset" aria-label="Tone Preset">
  <option value="default">default</option>
  <option value="concise">concise</option>
</select>
<button data-testid="settings-save-btn" aria-label="Save Settings {private_dom_body}">Save {private_dom_body}</button>
<input data-testid="settings-note-input" placeholder="Memo {private_dom_body}" />
<div role="status" data-testid="settings-save-status">Idle {private_dom_body}</div>
</body></html>"#
    );

    let wrong_id_html = format!(
        r#"<!doctype html><html><body>
<select data-testid="settings-tone-preset" aria-label="Tone Preset">
  <option value="default">default</option>
  <option value="concise">concise</option>
</select>
<button data-testid="wrong-save-btn" aria-label="Save Settings {private_dom_body}">Save {private_dom_body}</button>
<input data-testid="settings-note-input" placeholder="Memo {private_dom_body}" />
<div role="status" data-testid="settings-save-status">Idle {private_dom_body}</div>
</body></html>"#
    );

    fs::write(working_dir.join("index.html"), working_html).expect("working html");
    fs::write(working_dir.join("app.js"), working_js).expect("working js");
    fs::write(broken_dir.join("index.html"), broken_html).expect("broken html");
    fs::write(wrong_id_dir.join("index.html"), wrong_id_html).expect("wrong id html");

    let record_fut =
        record_live_browser_settings_bundle(&working_dir, "concise", &build, true, &paths);
    let ctl_fut = async {
        let mut ctl_cfg = SandboxLaunchConfig::minimal(
            "c50-obs-err",
            &paths,
            BTreeMap::<String, FakeProviderSpec>::new(),
        );
        ctl_cfg.class_b_off = true;
        let ctl = OutOfProcessSandbox::start(ctl_cfg)
            .await
            .expect("start ctl");
        let mut dead_driver = LiveSurfaceDriver::new(
            Some(&ctl.base_url),
            Some("nonexistent-session-id"),
            Some(SANDBOX_TOKEN.into()),
        );
        let obs_err = observe_live_elements(&mut dead_driver)
            .await
            .expect_err("observe on missing browser session must fail as LIVE_UI_OBSERVE_ERROR");
        assert!(obs_err.contains("LIVE_UI_OBSERVE_ERROR"), "{obs_err}");
        let (health_st, _) = ctl
            .request(Method::GET, "/api/health", None)
            .await
            .expect("health");
        assert_eq!(health_st, StatusCode::OK);
        ctl.shutdown().await;
    };
    let (record_res, ()) = tokio::join!(record_fut, ctl_fut);
    let (cached, bundle_bytes) = record_res.expect("record live browser bundle");

    let mut other_build = build.clone();
    other_build.run_metadata.commit_sha = other_build_sha(&build.run_metadata.commit_sha);

    let (pass, broken, wrong_el, stale_build) = tokio::join!(
        verify_live_browser_replay_server_effect_and_restart(
            &working_dir,
            &cached,
            &bundle_bytes,
            "concise",
            &build,
            true,
            &paths,
        ),
        verify_live_browser_replay_server_effect_and_restart(
            &broken_dir,
            &cached,
            &bundle_bytes,
            "concise",
            &build,
            true,
            &paths,
        ),
        verify_live_browser_replay_server_effect_and_restart(
            &wrong_id_dir,
            &cached,
            &bundle_bytes,
            "concise",
            &build,
            true,
            &paths,
        ),
        verify_live_browser_replay_server_effect_and_restart(
            &working_dir,
            &cached,
            &bundle_bytes,
            "concise",
            &other_build,
            true,
            &paths,
        ),
    );
    assert!(
        matches!(
            pass,
            RunOutcome::Pass {
                restart_verified: true,
                steps_executed: 3,
                ..
            }
        ),
        "working live browser Save button must persist across real af-desk-server restart: {pass:?}"
    );
    let RunOutcome::Mismatch(ref broken_mismatch) = broken else {
        panic!("broken Save button must fail: {broken:?}");
    };
    assert_eq!(broken_mismatch.code, "CLIENT_UI_EFFECT_MISSING");
    assert!(!broken_mismatch.accessibility_elements.is_empty());
    assert!(
        broken_mismatch
            .accessibility_elements
            .iter()
            .all(|el| !af_journey_runner::state_model::is_synthetic_contract_descriptor(el))
    );
    assert!(
        broken_mismatch
            .accessibility_elements
            .iter()
            .any(|el| el.test_id == "settings-save-btn")
    );
    let broken_json = serde_json::to_string(broken_mismatch).expect("broken json");
    assert!(
        !broken_json.contains(private_dom_body),
        "private DOM text/label/placeholder leaked into MismatchReport: {broken_json}"
    );
    assert!(
        matches!(
            wrong_el,
            RunOutcome::Mismatch(ref m) if m.code == "UI_WRONG_ELEMENT"
        ),
        "live driver must reject wrong data-testid sharing same aria-label: {wrong_el:?}"
    );
    assert!(
        matches!(
            stale_build,
            RunOutcome::Mismatch(ref m) if m.code == "UI_BUILD_MISMATCH"
        ),
        "live browser replay must reject cache from another build: {stale_build:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn recorded_ui_offline_replay_blocks_wrong_build_wrong_element_and_mcp_authority() {
    use af_journey_runner::state_model::{
        ERR_EVIDENCE_AUTHORITY_REJECTED, EvidenceAuthority, require_class_a_authority,
    };
    use af_journey_runner::ui_core::replay::{CachedUiStep, strict_journey_for_build};
    use af_journey_runner::ui_core::{
        Action, ReplayError, SemanticNode, SnapshotFixtureDriver, UiRecording,
    };

    assert!(require_class_a_authority(EvidenceAuthority::ClassARunner).is_ok());
    assert_eq!(
        require_class_a_authority(EvidenceAuthority::ExplorationMcp)
            .unwrap_err()
            .code(),
        ERR_EVIDENCE_AUTHORITY_REJECTED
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
    let summary = step
        .replay_with_driver(bundle.as_bytes(), Some(&commit_a), true, &mut ok_driver)
        .await
        .expect("valid offline replay");
    assert_eq!(summary.operations_executed, 2);
    assert_eq!(summary.touched_targets.len(), 2);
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

#[cfg(unix)]
#[tokio::test]
async fn state_model_cli_enforces_fail_closed_hmac_signing_and_zero_secret_exposure() {
    use af_journey_runner::state_model::{
        ClientExecutionKind, CounterexampleArtifact, ERR_CLASS_B_MODE_MISMATCH,
        ERR_CONTENT_DIGEST_MISMATCH, ERR_PROVENANCE_DIGEST_MISMATCH, ERR_PROVENANCE_KEY_INVALID,
        ERR_PROVENANCE_KEY_MISMATCH, ERR_PROVENANCE_KEY_MISSING, ERR_PROVENANCE_SIGNATURE_INVALID,
        ERR_PROVENANCE_SIGNATURE_MISSING, ERR_REPLAY_METADATA_MISMATCH, ERR_SCHEMA_V1_UNSUPPORTED,
        EXIT_CODE_FAILURE_OR_REPRODUCED, EXIT_CODE_FLAKY_PASS, EXIT_CODE_HARNESS_OR_CONTRACT,
        EXIT_CODE_SIGNATURE_REJECTED, EXIT_CODE_TRUSTED_PASS, EXIT_CODE_UNTRUSTED_LOCAL,
        EvidenceAuthority, ExecutionProvenance, FIX_CONFIRMATION_RUNS, GeneratorConfig,
        GuardControl, JourneyCommand, ModelActor, ModelProvider, ObservationFault,
        PROVENANCE_KEY_ID_ENV, PROVENANCE_SIGNING_KEY_ENV, ProvenanceSigningKey, ReplayVerdict,
        RuntimeBuildContext, StateModelRunReport, other_build_sha,
        run_sequence_against_real_server, shrink_sequence,
    };
    use af_journey_runner::ui_core::Surface;

    let paths = ensure_paths();
    let dir = c50_unique_dir("cli-m2-hmac");
    let build_a = RuntimeBuildContext::from_runtime(&paths, None, None).expect("build_a");
    let alt_server_bin =
        write_distinct_exec_wrapper(&dir, &paths.server_bin, "af-desk-server-fixed-cli");

    let secret_a = "c50-signing-secret-canary-9876543210-alpha";
    let secret_b = "c50-signing-secret-canary-1234567890-bravo";
    let key_id_a = "c50-cli-key-v1";
    let key_id_b = "c50-cli-key-v2";
    let key_a = ProvenanceSigningKey::new(key_id_a, secret_a.as_bytes().to_vec()).expect("key_a");
    let canary = ["gh", "p_", &"k".repeat(40)].concat();
    let private_body = "private-user-prompt-body-7741";
    let other_sha = other_build_sha(&build_a.run_metadata.commit_sha);

    let legacy_v1_path = dir.join("legacy-v1.json");
    fs::write(
        &legacy_v1_path,
        json!({
            "schemaVersion": 1,
            "seed": "0x855",
            "build": { "commitSha": "a".repeat(40), "buildId": "legacy" }
        })
        .to_string(),
    )
    .expect("write v1");

    let repro_chain_fut = async {
        let cli_pid_log = dir.join("cli-replay-proxy-pids.log");
        let _pid_cleanup = PidLogCleanup(cli_pid_log.clone());
        let compile_dir = dir.clone();
        let compile_srv = paths.server_bin.clone();
        let compile_log = cli_pid_log.clone();
        let buggy_cli_bin = tokio::task::spawn_blocking(move || {
            compile_wire_fault_server_proxy(
                &compile_dir,
                "cli-replay-buggy-proxy",
                &compile_srv,
                &compile_log,
                None,
            )
        })
        .await
        .expect("compile cli replay proxy");
        let mut paths_buggy = paths.clone();
        paths_buggy.server_bin = buggy_cli_bin;
        let build_buggy =
            RuntimeBuildContext::from_runtime(&paths_buggy, None, None).expect("buggy build");
        let repro_seq = vec![
            JourneyCommand::CreateBot {
                slug: "cli-repro-bot".into(),
                display_name: format!("{private_body} repro {canary}"),
                actor: ModelActor::Owner,
            },
            JourneyCommand::UpdateTone {
                preset: "concise".into(),
                actor: ModelActor::MobileReadonly,
            },
        ];
        let af_journey_runner::state_model::RunOutcome::Mismatch(repro_init) =
            run_sequence_against_real_server(
                &repro_seq,
                Surface::Web,
                &build_buggy,
                true,
                GuardControl::Enforced,
                &paths_buggy,
            )
            .await
        else {
            panic!("expected readonly mutation mismatch on wire-fault proxy");
        };
        assert_eq!(repro_init.code, "READONLY_MUTATION_ALLOWED");
        let repro_shrink = af_journey_runner::state_model::ShrinkResult {
            original: repro_seq.clone(),
            minimal: repro_seq,
            initial_mismatch: (*repro_init).clone(),
            minimal_mismatch: *repro_init,
            shrink_attempts: 1,
        };
        let repro_prov = ExecutionProvenance {
            authority: EvidenceAuthority::ClassARunner,
            client_kind: ClientExecutionKind::ServerApiContractOnly,
            server_version: repro_shrink.minimal_mismatch.server_version.clone(),
            server_bin_sha256: build_buggy.server.server_bin_sha256.clone(),
            runner_bin_sha256: build_buggy.run_metadata.runner_bin_sha256.clone(),
            key_id: None,
        };
        let repro_cfg = GeneratorConfig {
            seed: 0x856,
            surface: Surface::Web,
            provider: ModelProvider::Claude,
            length: 2,
            build: build_buggy.clone(),
            class_b_off: true,
        };
        let repro_artifact = CounterexampleArtifact::from_shrink_signed(
            &repro_cfg,
            &repro_shrink,
            repro_prov,
            &key_a,
        )
        .expect("repro art");
        let repro_saved = repro_artifact.save_to_dir(&dir).expect("save repro");
        let repro_file_text = fs::read_to_string(&repro_saved).expect("read repro");
        assert!(
            !repro_file_text.contains(&canary),
            "canary in repro artifact"
        );
        assert!(
            !repro_file_text.contains(private_body),
            "private body in repro artifact"
        );
        assert_no_signing_secret_leak("repro artifact", &repro_file_text, secret_a);

        let replay_reproduced = tokio::process::Command::new(&paths.runner_bin)
            .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
            .env(PROVENANCE_KEY_ID_ENV, key_id_a)
            .args(["state-model", "--replay"])
            .arg(&repro_saved)
            .args(["--class-b-off", "--server-bin"])
            .arg(&paths_buggy.server_bin)
            .arg("--migrations-dir")
            .arg(&paths.migrations_dir)
            .output()
            .await
            .expect("replay reproduced cli");
        drop(_pid_cleanup);
        let rep_stdout = String::from_utf8_lossy(&replay_reproduced.stdout);
        let rep_stderr = String::from_utf8_lossy(&replay_reproduced.stderr);
        assert_eq!(
            replay_reproduced.status.code(),
            Some(i32::from(EXIT_CODE_FAILURE_OR_REPRODUCED)),
            "stdout={rep_stdout} stderr={rep_stderr}"
        );
        assert!(!rep_stdout.contains(&canary), "canary in rep stdout");
        assert!(!rep_stderr.contains(&canary), "canary in rep stderr");
        assert!(!rep_stdout.contains(private_body), "body in rep stdout");
        assert_no_signing_secret_leak("rep stdout", &rep_stdout, secret_a);
        assert_no_signing_secret_leak("rep stderr", &rep_stderr, secret_a);
        let rep_json: Value = serde_json::from_str(&rep_stdout).expect("rep json");
        assert_eq!(rep_json["status"], "reproduced");
        assert_eq!(rep_json["authority"], "class_a_runner");
        assert_eq!(rep_json["key_id"], key_id_a);
        assert_eq!(rep_json["keyed_hmac_verified"], true);
        let rep_verdict: ReplayVerdict =
            serde_json::from_str(&rep_stdout).expect("rep ReplayVerdict");
        rep_verdict
            .verify_current_run_mac(&key_a)
            .expect("CLI Reproduced current_run_mac must verify");
    };

    let main_cli_fut = async {
        let fast_phase_a_fut = async {
            let gen_no_key = tokio::process::Command::new(&paths.runner_bin)
                .env_remove(PROVENANCE_SIGNING_KEY_ENV)
                .env_remove(PROVENANCE_KEY_ID_ENV)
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
                    "--class-b-off",
                    "--server-bin",
                ])
                .arg(&paths.server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("gen without key");
            assert_eq!(
                gen_no_key.status.code(),
                Some(i32::from(EXIT_CODE_UNTRUSTED_LOCAL))
            );
            assert!(
                String::from_utf8_lossy(&gen_no_key.stderr).contains(ERR_PROVENANCE_KEY_MISSING)
            );

            let short_secret = "too-short-key15";
            let gen_short_key = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, short_secret)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                .args(["state-model", "--length", "2", "--server-bin"])
                .arg(&paths.server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("gen short key");
            let short_stderr = String::from_utf8_lossy(&gen_short_key.stderr);
            assert_eq!(
                gen_short_key.status.code(),
                Some(i32::from(EXIT_CODE_SIGNATURE_REJECTED))
            );
            assert!(short_stderr.contains(ERR_PROVENANCE_KEY_INVALID));
            assert_no_signing_secret_leak("short-key stderr", &short_stderr, short_secret);

            let nonexistent_server_bin = dir.join("nonexistent-af-desk-server");
            let missing_bin_out = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                .args(["state-model", "--length", "2", "--server-bin"])
                .arg(&nonexistent_server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("missing server bin");
            let missing_bin_stderr = String::from_utf8_lossy(&missing_bin_out.stderr);
            assert_eq!(
                missing_bin_out.status.code(),
                Some(i32::from(EXIT_CODE_HARNESS_OR_CONTRACT)),
                "missing --server-bin must exit 2 (HarnessError), never 1 (Reproduced): {missing_bin_stderr}"
            );
            assert_no_signing_secret_leak("missing-bin stderr", &missing_bin_stderr, secret_a);

            let invalid_surface_out = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                .args([
                    "state-model",
                    "--surface",
                    "invalid-surface",
                    "--server-bin",
                ])
                .arg(&paths.server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("invalid surface");
            assert_eq!(
                invalid_surface_out.status.code(),
                Some(i32::from(EXIT_CODE_HARNESS_OR_CONTRACT)),
                "invalid --surface must exit 2 (HarnessError), never 1"
            );

            let v1_out = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                .args(["state-model", "--replay"])
                .arg(&legacy_v1_path)
                .args([
                    "--allow-cross-build-fix-verification",
                    "--class-b-off",
                    "--server-bin",
                ])
                .arg(&alt_server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("v1 reject");
            assert_eq!(
                v1_out.status.code(),
                Some(i32::from(EXIT_CODE_HARNESS_OR_CONTRACT))
            );
            assert!(String::from_utf8_lossy(&v1_out.stderr).contains(ERR_SCHEMA_V1_UNSUPPORTED));

            let parse_err_out = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                .args(["state-model", "--seed", &format!("{canary}-{secret_a}")])
                .output()
                .await
                .expect("cli parse error redaction");
            assert_eq!(
                parse_err_out.status.code(),
                Some(i32::from(EXIT_CODE_HARNESS_OR_CONTRACT))
            );
            let parse_stderr = String::from_utf8_lossy(&parse_err_out.stderr);
            assert!(!parse_stderr.contains(&canary), "canary in parse stderr");
            assert_no_signing_secret_leak("parse stderr", &parse_stderr, secret_a);
            assert!(parse_stderr.contains("[REDACTED"), "{parse_stderr}");
        };

        let gen_signed_fut = async {
            let gen_signed = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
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
                    "--class-b-off",
                    "--artifact-dir",
                ])
                .arg(&dir)
                .arg("--server-bin")
                .arg(&paths.server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("gen with key");
            let gen_stdout = String::from_utf8_lossy(&gen_signed.stdout);
            let gen_stderr = String::from_utf8_lossy(&gen_signed.stderr);
            assert_eq!(
                gen_signed.status.code(),
                Some(i32::from(EXIT_CODE_TRUSTED_PASS)),
                "stdout={gen_stdout} stderr={gen_stderr}"
            );
            assert_no_signing_secret_leak("gen stdout", &gen_stdout, secret_a);
            assert_no_signing_secret_leak("gen stderr", &gen_stderr, secret_a);
            let gen_json: Value = serde_json::from_str(&gen_stdout).expect("gen json");
            assert_eq!(gen_json["status"], "passed");
            assert_eq!(gen_json["authority"], "class_a_runner");
            assert_eq!(gen_json["key_id"], key_id_a);
            assert_eq!(gen_json["keyed_hmac_verified"], true);
            assert_eq!(gen_json["class_b_off"], true);
            assert_eq!(gen_json["restart_verified"], true);
            assert_eq!(gen_json["client_ui_evidence_complete"], false);
            assert_eq!(
                gen_json["server"]["serverBinSha256"],
                build_a.server.server_bin_sha256
            );
            assert_eq!(gen_json["current_run_mac"].as_str().map(str::len), Some(64));
            let gen_report: StateModelRunReport =
                serde_json::from_str(&gen_stdout).expect("gen StateModelRunReport");
            gen_report
                .verify_current_run_mac(&key_a)
                .expect("CLI passed report current_run_mac must verify");
        };

        let dup_seq = vec![
            JourneyCommand::CreateBot {
                slug: "cli-dup-409".into(),
                display_name: format!("{private_body} dup {canary}"),
                actor: ModelActor::Owner,
            },
            JourneyCommand::CreateBot {
                slug: "cli-dup-409".into(),
                display_name: format!("{private_body} dup {canary}"),
                actor: ModelActor::Owner,
            },
        ];
        let dup_fut = async {
            let dup_enforced = run_sequence_against_real_server(
                &dup_seq,
                Surface::Web,
                &build_a,
                true,
                GuardControl::Enforced,
                &paths,
            )
            .await;
            assert!(
                matches!(
                    dup_enforced,
                    af_journey_runner::state_model::RunOutcome::Pass { .. }
                ),
                "duplicate POST /api/bots must return 409 Conflict under enforced guard: {dup_enforced:?}"
            );
        };

        let signed_prep_fut = async {
            let cfg = GeneratorConfig {
                seed: 0x855,
                surface: Surface::Android,
                provider: ModelProvider::Agy,
                length: 2,
                build: build_a.clone(),
                class_b_off: true,
            };
            let seq = vec![
                JourneyCommand::StartSessionTurn {
                    provider: ModelProvider::Agy,
                    prompt: format!("{private_body} canary-input {canary}"),
                    actor: ModelActor::MobileReadonly,
                },
                JourneyCommand::CheckRestartPersistence,
            ];
            let guard =
                GuardControl::ObserveFault(ObservationFault::MutatedReadonlyMutationAccepted);
            let af_journey_runner::state_model::RunOutcome::Mismatch(initial) =
                run_sequence_against_real_server(
                    &seq,
                    Surface::Android,
                    &build_a,
                    true,
                    guard,
                    &paths,
                )
                .await
            else {
                panic!("expected mismatch");
            };
            let shrunk = shrink_sequence(&seq, *initial, |cand| {
                let build = build_a.clone();
                let paths = paths.clone();
                async move {
                    run_sequence_against_real_server(
                        &cand,
                        Surface::Android,
                        &build,
                        true,
                        guard,
                        &paths,
                    )
                    .await
                }
            })
            .await;
            let provenance = ExecutionProvenance {
                authority: EvidenceAuthority::ClassARunner,
                client_kind: ClientExecutionKind::ServerApiContractOnly,
                server_version: shrunk.minimal_mismatch.server_version.clone(),
                server_bin_sha256: build_a.server.server_bin_sha256.clone(),
                runner_bin_sha256: build_a.run_metadata.runner_bin_sha256.clone(),
                key_id: None,
            };
            let signed_artifact =
                CounterexampleArtifact::from_shrink_signed(&cfg, &shrunk, provenance, &key_a)
                    .expect("signed artifact");
            let signed_path = signed_artifact.save_to_dir(&dir).expect("save signed");
            let signed_raw = fs::read_to_string(&signed_path).expect("read signed");
            assert_no_signing_secret_leak("signed artifact file", &signed_raw, secret_a);
            assert!(!signed_raw.contains(&canary), "canary in artifact");
            assert!(!signed_raw.contains(private_body), "body in artifact");
            (signed_artifact, signed_path)
        };

        let ((), (), (), (signed_artifact, signed_path)) =
            tokio::join!(fast_phase_a_fut, gen_signed_fut, dup_fut, signed_prep_fut);

        let mut forged = signed_artifact.clone();
        forged.provenance_mac = None;
        forged.provenance.key_id = None;
        forged.provenance_sha256 = forged.compute_provenance_sha256().expect("rehash forged");
        let forged_path = dir.join("forged-unsigned.json");
        fs::write(
            &forged_path,
            serde_json::to_vec_pretty(&forged).expect("ser"),
        )
        .expect("write forged");

        let mut body_tampered = signed_artifact.clone();
        body_tampered.mismatch_message.push('Z');
        let mut hash_tampered = signed_artifact.clone();
        let last_p = hash_tampered.provenance_sha256.pop().expect("hex");
        hash_tampered
            .provenance_sha256
            .push(if last_p == '0' { '1' } else { '0' });
        let mut mac_tampered = signed_artifact.clone();
        let mut m = mac_tampered.provenance_mac.clone().expect("mac");
        let last_m = m.pop().expect("hex");
        m.push(if last_m == '0' { '1' } else { '0' });
        mac_tampered.provenance_mac = Some(m);

        let tamper_cases = [
            (
                dir.join("tamper-body.json"),
                "tamper-body.json",
                body_tampered,
                ERR_CONTENT_DIGEST_MISMATCH,
            ),
            (
                dir.join("tamper-hash.json"),
                "tamper-hash.json",
                hash_tampered,
                ERR_PROVENANCE_DIGEST_MISMATCH,
            ),
            (
                dir.join("tamper-mac.json"),
                "tamper-mac.json",
                mac_tampered,
                ERR_PROVENANCE_SIGNATURE_INVALID,
            ),
        ];
        for (p, _, mutated, _) in &tamper_cases {
            fs::write(p, serde_json::to_vec_pretty(mutated).expect("ser")).expect("write");
        }

        let flaky_fut = async {
            let same_srv_diff_meta_flaky = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                .args(["state-model", "--replay"])
                .arg(&signed_path)
                .args([
                    "--allow-cross-build-fix-verification",
                    "--commit-sha",
                    &other_sha,
                    "--build-id",
                    "meta-only-change",
                    "--class-b-off",
                    "--server-bin",
                ])
                .arg(&paths.server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("same server binary changed meta flaky");
            let flaky_stdout = String::from_utf8_lossy(&same_srv_diff_meta_flaky.stdout);
            let flaky_stderr = String::from_utf8_lossy(&same_srv_diff_meta_flaky.stderr);
            assert_eq!(
                same_srv_diff_meta_flaky.status.code(),
                Some(i32::from(EXIT_CODE_FLAKY_PASS)),
                "same server binary must exit 4 even with --commit-sha/--build-id change: stdout={flaky_stdout} stderr={flaky_stderr}"
            );
            assert_no_signing_secret_leak("flaky stdout", &flaky_stdout, secret_a);
            assert_no_signing_secret_leak("flaky stderr", &flaky_stderr, secret_a);
            assert!(!flaky_stdout.contains(&canary), "canary in stdout");
            assert!(!flaky_stdout.contains(private_body), "body in stdout");
            let flaky_json: Value = serde_json::from_str(&flaky_stdout).expect("flaky json");
            assert_eq!(flaky_json["status"], "flaky_pass");
            assert_eq!(flaky_json["same_server_binary"], true);
            assert_eq!(flaky_json["same_run_metadata"], false);
            assert_eq!(flaky_json["authority"], "class_a_runner");
            assert_eq!(flaky_json["key_id"], key_id_a);
            assert_eq!(flaky_json["keyed_hmac_verified"], true);
            let flaky_verdict: ReplayVerdict =
                serde_json::from_str(&flaky_stdout).expect("flaky ReplayVerdict");
            flaky_verdict
                .verify_current_run_mac(&key_a)
                .expect("CLI FlakyPass current_run_mac must verify");
        };

        let pos_fixed_fut = async {
            let pos_fixed = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                .args(["state-model", "--replay"])
                .arg(&signed_path)
                .args([
                    "--allow-cross-build-fix-verification",
                    "--class-b-off",
                    "--server-bin",
                ])
                .arg(&alt_server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("positive fixed cli");
            let fixed_stdout = String::from_utf8_lossy(&pos_fixed.stdout);
            let fixed_stderr = String::from_utf8_lossy(&pos_fixed.stderr);
            assert_eq!(
                pos_fixed.status.code(),
                Some(i32::from(EXIT_CODE_TRUSTED_PASS)),
                "stdout={fixed_stdout} stderr={fixed_stderr}"
            );
            assert_no_signing_secret_leak("pos_fixed stdout", &fixed_stdout, secret_a);
            assert_no_signing_secret_leak("pos_fixed stderr", &fixed_stderr, secret_a);
            let fixed_json: Value = serde_json::from_str(&fixed_stdout).expect("fixed json");
            assert_eq!(fixed_json["status"], "fixed_pass");
            assert_eq!(fixed_json["authority"], "class_a_runner");
            assert_eq!(fixed_json["key_id"], key_id_a);
            assert_eq!(fixed_json["same_server_binary"], false);
            assert_eq!(fixed_json["keyed_hmac_verified"], true);
            assert_eq!(
                fixed_json["confirmation_runs_passed"],
                FIX_CONFIRMATION_RUNS
            );
            assert_eq!(
                fixed_json["artifact_content_sha256"],
                signed_artifact.content_sha256
            );
            assert_eq!(
                fixed_json["saved_server"]["serverBinSha256"],
                build_a.server.server_bin_sha256
            );
            assert_ne!(
                fixed_json["replay_server"]["serverBinSha256"],
                build_a.server.server_bin_sha256
            );
            assert_eq!(
                fixed_json["current_run_mac"].as_str().map(str::len),
                Some(64)
            );
            let fixed_verdict: ReplayVerdict =
                serde_json::from_str(&fixed_stdout).expect("fixed ReplayVerdict");
            fixed_verdict
                .verify_current_run_mac(&key_a)
                .expect("CLI FixedPass current_run_mac must verify");
        };

        let key_rejects_fut = async {
            let ce1_missing_key = tokio::process::Command::new(&paths.runner_bin)
                .env_remove(PROVENANCE_SIGNING_KEY_ENV)
                .env_remove(PROVENANCE_KEY_ID_ENV)
                .args(["state-model", "--replay"])
                .arg(&signed_path)
                .args([
                    "--allow-cross-build-fix-verification",
                    "--class-b-off",
                    "--server-bin",
                ])
                .arg(&alt_server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("ce1 missing key");
            assert_eq!(
                ce1_missing_key.status.code(),
                Some(i32::from(EXIT_CODE_UNTRUSTED_LOCAL))
            );
            assert!(
                String::from_utf8_lossy(&ce1_missing_key.stderr)
                    .contains(ERR_PROVENANCE_KEY_MISSING)
            );

            let ce2a_wrong_id = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_b)
                .env(PROVENANCE_KEY_ID_ENV, key_id_b)
                .args(["state-model", "--replay"])
                .arg(&signed_path)
                .args([
                    "--allow-cross-build-fix-verification",
                    "--class-b-off",
                    "--server-bin",
                ])
                .arg(&alt_server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("ce2a wrong key id");
            let ce2a_stderr = String::from_utf8_lossy(&ce2a_wrong_id.stderr);
            assert_eq!(
                ce2a_wrong_id.status.code(),
                Some(i32::from(EXIT_CODE_SIGNATURE_REJECTED))
            );
            assert!(ce2a_stderr.contains(ERR_PROVENANCE_KEY_MISMATCH));
            assert_no_signing_secret_leak("ce2a stderr", &ce2a_stderr, secret_b);

            let ce2b_wrong_secret = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_b)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                .args(["state-model", "--replay"])
                .arg(&signed_path)
                .args([
                    "--allow-cross-build-fix-verification",
                    "--class-b-off",
                    "--server-bin",
                ])
                .arg(&alt_server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("ce2b wrong secret");
            let ce2b_stderr = String::from_utf8_lossy(&ce2b_wrong_secret.stderr);
            assert_eq!(
                ce2b_wrong_secret.status.code(),
                Some(i32::from(EXIT_CODE_SIGNATURE_REJECTED))
            );
            assert!(ce2b_stderr.contains(ERR_PROVENANCE_SIGNATURE_INVALID));
            assert_no_signing_secret_leak("ce2b stderr", &ce2b_stderr, secret_b);
        };

        let forged_and_mode_fut = async {
            for with_key in [false, true] {
                let mut cmd = tokio::process::Command::new(&paths.runner_bin);
                if with_key {
                    cmd.env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                        .env(PROVENANCE_KEY_ID_ENV, key_id_a);
                } else {
                    cmd.env_remove(PROVENANCE_SIGNING_KEY_ENV)
                        .env_remove(PROVENANCE_KEY_ID_ENV);
                }
                let out = cmd
                    .args(["state-model", "--replay"])
                    .arg(&forged_path)
                    .args([
                        "--allow-cross-build-fix-verification",
                        "--class-b-off",
                        "--server-bin",
                    ])
                    .arg(&alt_server_bin)
                    .arg("--migrations-dir")
                    .arg(&paths.migrations_dir)
                    .output()
                    .await
                    .expect("ce3 forged");
                assert_eq!(
                    out.status.code(),
                    Some(i32::from(EXIT_CODE_SIGNATURE_REJECTED))
                );
                let stderr = String::from_utf8_lossy(&out.stderr);
                assert!(
                    stderr.contains(ERR_PROVENANCE_SIGNATURE_MISSING),
                    "{stderr}"
                );
                assert_no_signing_secret_leak("ce3 stderr", &stderr, secret_a);
            }

            let replay_mode_mismatch = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                .args(["state-model", "--replay"])
                .arg(&signed_path)
                .arg("--server-bin")
                .arg(&paths.server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("replay class_b mismatch cli");
            assert_eq!(
                replay_mode_mismatch.status.code(),
                Some(i32::from(EXIT_CODE_HARNESS_OR_CONTRACT))
            );
            let mode_stderr = String::from_utf8_lossy(&replay_mode_mismatch.stderr);
            assert!(
                mode_stderr.contains(ERR_CLASS_B_MODE_MISMATCH),
                "{mode_stderr}"
            );

            let replay_meta_mismatch = tokio::process::Command::new(&paths.runner_bin)
                .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                .args(["state-model", "--replay"])
                .arg(&signed_path)
                .args(["--class-b-off", "--commit-sha", &other_sha, "--server-bin"])
                .arg(&paths.server_bin)
                .arg("--migrations-dir")
                .arg(&paths.migrations_dir)
                .output()
                .await
                .expect("replay meta mismatch cli");
            assert_eq!(
                replay_meta_mismatch.status.code(),
                Some(i32::from(EXIT_CODE_HARNESS_OR_CONTRACT))
            );
            let meta_stderr = String::from_utf8_lossy(&replay_meta_mismatch.stderr);
            assert!(
                meta_stderr.contains(ERR_REPLAY_METADATA_MISMATCH),
                "{meta_stderr}"
            );
        };

        let tamper_fut = async {
            for (p, name, _, expected_err) in &tamper_cases {
                let out = tokio::process::Command::new(&paths.runner_bin)
                    .env(PROVENANCE_SIGNING_KEY_ENV, secret_a)
                    .env(PROVENANCE_KEY_ID_ENV, key_id_a)
                    .args(["state-model", "--replay"])
                    .arg(p)
                    .args([
                        "--allow-cross-build-fix-verification",
                        "--class-b-off",
                        "--server-bin",
                    ])
                    .arg(&alt_server_bin)
                    .arg("--migrations-dir")
                    .arg(&paths.migrations_dir)
                    .output()
                    .await
                    .expect("ce4 tamper");
                let stderr = String::from_utf8_lossy(&out.stderr);
                assert_eq!(
                    out.status.code(),
                    Some(i32::from(EXIT_CODE_SIGNATURE_REJECTED))
                );
                assert!(stderr.contains(expected_err), "{name}: {stderr}");
                assert_no_signing_secret_leak(name, &stderr, secret_a);
            }
        };

        tokio::join!(
            flaky_fut,
            pos_fixed_fut,
            key_rejects_fut,
            forged_and_mode_fut,
            tamper_fut,
        );
    };

    tokio::join!(repro_chain_fut, main_cli_fut);
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn subagent_stop_real_server_journey_stops_only_target_claude_child() {
    use std::os::unix::fs::PermissionsExt;

    use af_journey_runner::sandbox::{OutOfProcessSandbox, SandboxLaunchConfig};

    let cfg = SandboxLaunchConfig {
        label: "subagent-stop-1747".to_string(),
        paths: ensure_paths(),
        ..SandboxLaunchConfig::default()
    };
    let sandbox = OutOfProcessSandbox::start(cfg)
        .await
        .expect("launch real af-desk-server");
    let bin_dir = sandbox.path("bin");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let claude_bin = bin_dir.join("claude");
    let stop_log = sandbox.path("stop_requests.jsonl");
    let release_file = sandbox.path("release");
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
    echo '2.1.353 (Claude Code)'
    exit 0
fi
if [ "$1" = "auth" ] && [ "$2" = "status" ]; then
    echo '{{"loggedIn":true,"authMethod":"oauth"}}'
    exit 0
fi
IFS= read -r _init
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"child1","name":"Agent","input":{{"description":"Worker child1"}}}}]}}}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"child2","name":"Agent","input":{{"description":"Worker child2"}}}}]}}}}'
printf '%s\n' '{{"type":"system","subtype":"task_started","task_id":"task-child1","tool_use_id":"child1","task_type":"local_agent","description":"Worker child1"}}'
printf '%s\n' '{{"type":"system","subtype":"task_started","task_id":"task-child2","tool_use_id":"child2","task_type":"local_agent","description":"Worker child2"}}'
if IFS= read -r req_line; then
    printf '%s\n' "$req_line" >> '{log}'
    req_id=$(printf '%s\n' "$req_line" | sed -n 's/.*"request_id":"\([^"]*\)".*/\1/p')
    printf '{{"type":"control_response","response":{{"subtype":"success","request_id":"%s","response":{{}}}}}}\n' "$req_id"
    printf '%s\n' '{{"type":"system","subtype":"task_notification","task_id":"task-child1","tool_use_id":"child1","status":"stopped","summary":"Stopped"}}'
fi
ticks=0
while [ ! -f '{release}' ] && [ "$ticks" -lt 300 ]; do
    sleep 0.05
    ticks=$((ticks + 1))
done
printf '%s\n' '{{"type":"system","subtype":"task_notification","task_id":"task-child2","tool_use_id":"child2","status":"completed","summary":"Done"}}'
printf '%s\n' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"Parent ok"}}]}}'
printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"result":"Parent ok","session_id":"claude-j-1"}}'
"#,
        release = release_file.display(),
        log = stop_log.display(),
    );
    fs::write(&claude_bin, script).expect("write fake claude");
    fs::set_permissions(&claude_bin, fs::Permissions::from_mode(0o700)).expect("chmod claude");

    let workspace = sandbox.path("workspace");
    fs::create_dir_all(&workspace).expect("mkdir workspace");

    let (st, created) = sandbox
        .request(
            M::POST,
            "/api/sessions",
            Some(json!({
                "cwd": workspace,
                "provider": "claude",
                "role": "worker",
                "autonomy": "supervised",
                "text": "Run two parallel children"
            })),
        )
        .await
        .expect("create session");
    assert_eq!(st, S::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let find_child = |snap: &Value, id: &str| -> Option<Value> {
        snap["items"]
            .as_array()?
            .iter()
            .map(|e| &e["item"])
            .find(|i| i["kind"] == "subagent" && i["childThreadId"] == id)
            .cloned()
    };

    let base = url::Url::parse(&sandbox.base_url).expect("parse sandbox base_url");
    let host = base.host_str().unwrap_or("127.0.0.1").to_string();
    let port = base.port_or_known_default().unwrap_or(80);
    let auth_header = format!("Bearer {}", af_journey_runner::sandbox::SANDBOX_TOKEN);

    async fn connect_ws_hello(
        host: &str,
        port: u16,
        auth_header: &str,
    ) -> (
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        String,
    ) {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;

        let url = format!("ws://{host}:{port}/ws");
        let mut req = url.into_client_request().expect("ws req");
        req.headers_mut().insert(
            http::header::AUTHORIZATION,
            http::HeaderValue::from_str(auth_header).expect("ws auth"),
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(req)
            .await
            .expect("connect ws");
        let hello = timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("hello timeout")
            .expect("hello frame")
            .expect("hello ok");
        let hello_json: Value =
            serde_json::from_str(hello.to_text().expect("hello text")).expect("hello json");
        assert_eq!(hello_json["type"], "hello");
        let conn_id = hello_json["connectionId"]
            .as_str()
            .expect("hello.connectionId")
            .to_string();
        assert!(conn_id.starts_with("wsc_"));
        (ws, conn_id)
    }

    async fn send_fresh_http_with_conn(
        host: &str,
        port: u16,
        auth_header: &str,
        connection_id: Option<&str>,
        method: M,
        path: String,
        body: Option<Value>,
    ) -> (S, Value) {
        use http_body_util::BodyExt;

        let host_header = format!("{host}:{port}");

        let stream = tokio::net::TcpStream::connect((host, port))
            .await
            .expect("connect http");
        let (mut sender, conn) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
                .await
                .expect("http handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = match body {
            Some(v) => bytes::Bytes::from(serde_json::to_vec(&v).expect("encode json")),
            None => bytes::Bytes::new(),
        };
        let mut req = http::Request::builder()
            .method(method)
            .uri(path)
            .header(http::header::HOST, host_header)
            .header(http::header::AUTHORIZATION, auth_header);
        if let Some(cid) = connection_id {
            req = req.header("x-af-connection-id", cid);
        }
        if !payload.is_empty() {
            req = req.header(http::header::CONTENT_TYPE, "application/json");
        }
        let resp = sender
            .send_request(req.body(http_body_util::Full::new(payload)).expect("req"))
            .await
            .expect("send http");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let val: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, val)
    }

    let (ws_a, conn_a) = connect_ws_hello(&host, port, &auth_header).await;
    let (ws_b, conn_b) = connect_ws_hello(&host, port, &auth_header).await;
    assert_ne!(conn_a, conn_b);

    let snap_ready = timeout(Duration::from_secs(12), async {
        loop {
            let (st, snap) = send_fresh_http_with_conn(
                &host,
                port,
                &auth_header,
                Some(&conn_a),
                M::GET,
                format!("/api/sessions/{sid}/snapshot"),
                None,
            )
            .await;
            assert_eq!(st, S::OK);
            let c1 = find_child(&snap, "child1");
            let c2 = find_child(&snap, "child2");
            if let (Some(c1), Some(c2)) = (c1, c2)
                && c1["controllable"] == json!(true)
                && c1["controlId"].as_str().is_some_and(|s| !s.is_empty())
                && c2["controllable"] == json!(true)
                && c2["controlId"].as_str().is_some_and(|s| !s.is_empty())
            {
                return snap;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("wait controllable");

    let (st_no_hdr, snap_no_hdr) = sandbox
        .request(M::GET, &format!("/api/sessions/{sid}/snapshot"), None)
        .await
        .expect("snapshot without header");
    assert_eq!(st_no_hdr, S::OK);
    let no_hdr_c1 = find_child(&snap_no_hdr, "child1").expect("no hdr c1");
    assert!(no_hdr_c1.get("controllable").is_none() && no_hdr_c1.get("controlId").is_none());

    let c1 = find_child(&snap_ready, "child1").expect("c1");
    let (st_missing_hdr, missing_hdr_resp) = sandbox
        .request(
            M::POST,
            &format!("/api/sessions/{sid}/subagents/stop"),
            Some(json!({
                "itemId": c1["id"],
                "controlId": c1["controlId"],
            })),
        )
        .await
        .expect("missing header stop rejected");
    assert_eq!(st_missing_hdr, S::CONFLICT, "{missing_hdr_resp}");
    assert_eq!(missing_hdr_resp["error"]["code"], "subagent_stale");

    let (st_other_ws, other_ws_resp) = send_fresh_http_with_conn(
        &host,
        port,
        &auth_header,
        Some(&conn_b),
        M::POST,
        format!("/api/sessions/{sid}/subagents/stop"),
        Some(json!({
            "itemId": c1["id"],
            "controlId": c1["controlId"],
        })),
    )
    .await;
    assert_eq!(st_other_ws, S::CONFLICT, "{other_ws_resp}");
    assert_eq!(other_ws_resp["error"]["code"], "subagent_stale");

    let (st, stop_resp) = send_fresh_http_with_conn(
        &host,
        port,
        &auth_header,
        Some(&conn_a),
        M::POST,
        format!("/api/sessions/{sid}/subagents/stop"),
        Some(json!({
            "itemId": c1["id"],
            "controlId": c1["controlId"],
        })),
    )
    .await;
    assert_eq!(st, S::ACCEPTED, "{stop_resp}");
    assert_eq!(stop_resp, json!({"status": "requested"}));
    drop(ws_a);
    drop(ws_b);

    timeout(Duration::from_secs(10), async {
        loop {
            let (_, snap) = sandbox
                .request(M::GET, &format!("/api/sessions/{sid}/snapshot"), None)
                .await
                .expect("poll cancelled");
            let s1 = find_child(&snap, "child1").map(|v| v["status"].clone());
            let s2 = find_child(&snap, "child2").map(|v| v["status"].clone());
            if s1 == Some(json!("cancelled")) && s2 == Some(json!("in_progress")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("child1 cancelled while child2 still running");

    fs::write(&release_file, "go").expect("release");

    timeout(Duration::from_secs(10), async {
        loop {
            let (_, snap) = sandbox
                .request(M::GET, &format!("/api/sessions/{sid}/snapshot"), None)
                .await
                .expect("poll settled");
            let s1 = find_child(&snap, "child1").map(|v| v["status"].clone());
            let s2 = find_child(&snap, "child2").map(|v| v["status"].clone());
            if s1 == Some(json!("cancelled"))
                && s2 == Some(json!("completed"))
                && snap["session"]["status"] == "idle"
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("settled");

    let log_text = fs::read_to_string(&stop_log).expect("read stop log");
    let entries: Vec<Value> = log_text
        .lines()
        .map(|l| serde_json::from_str(l).expect("parse log line"))
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["type"], "control_request");
    assert_eq!(entries[0]["request"]["subtype"], "stop_task");
    assert_eq!(entries[0]["request"]["task_id"], "task-child1");

    sandbox.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn cli_auto_update_real_server_journey_enforces_opt_in_owner_gate_and_manual_upgrade() {
    use std::os::unix::fs::PermissionsExt;

    use af_journey_runner::sandbox::{OutOfProcessSandbox, SandboxLaunchConfig};

    let cfg = SandboxLaunchConfig {
        label: "cli-auto-update-1988".to_string(),
        paths: ensure_paths(),
        ..SandboxLaunchConfig::default()
    };
    let sandbox = OutOfProcessSandbox::start(cfg)
        .await
        .expect("launch real af-desk-server");
    let bin_dir = sandbox.path("bin");
    fs::create_dir_all(&bin_dir).expect("mkdir bin");
    let ver_file = sandbox.path("claude.version");
    let update_log = sandbox.path("claude.updates.log");
    let turn_log = sandbox.path("claude.turns.log");
    fs::write(&ver_file, "1.9.0\n").expect("write version");

    let claude_bin = bin_dir.join("claude");
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
    /bin/cat '{ver}'
    exit 0
fi
if [ "$1" = "update" ]; then
    printf '%s\n' "$*" >> '{ulog}'
    printf '1.10.0\n' > '{ver}'
    printf 'updated ok\n'
    exit 0
fi
printf '%s\n' "$*" >> '{tlog}'
exit 0
"#,
        ver = ver_file.display(),
        ulog = update_log.display(),
        tlog = turn_log.display(),
    );
    fs::write(&claude_bin, script).expect("write fake claude");
    fs::set_permissions(&claude_bin, fs::Permissions::from_mode(0o700)).expect("chmod claude");

    let (snap_st, snap) = sandbox
        .request(M::GET, "/api/snapshot", None)
        .await
        .expect("snapshot");
    assert_eq!(snap_st, S::OK);
    assert_eq!(
        snap["capabilities"]["items"]["providers.cli_auto_update"]["state"],
        "unavailable"
    );
    assert_eq!(
        snap["capabilities"]["items"]["providers.cli_auto_update"]["reason"],
        "disabled"
    );

    let (st_init, init_status) = sandbox
        .request(M::GET, "/api/providers/claude/update", None)
        .await
        .expect("initial status");
    assert_eq!(st_init, S::OK, "{init_status}");
    assert_eq!(init_status["installed"], true);
    assert_eq!(init_status["currentVersion"], "1.9.0");
    assert_eq!(init_status["autoUpdate"]["enabled"], false);
    assert_eq!(init_status["autoUpdate"]["effectiveEnabled"], false);
    assert_eq!(init_status["autoUpdate"]["eligible"], false);

    let (st_bad, bad_body) = sandbox
        .request(
            M::PATCH,
            "/api/settings",
            Some(json!({
                "providers": { "cliAutoUpdate": { "claude": { "enabled": "yes" } } }
            })),
        )
        .await
        .expect("invalid patch");
    assert_eq!(st_bad, S::BAD_REQUEST, "{bad_body}");
    assert_eq!(bad_body["error"]["code"], "invalid_settings_patch");

    let (st_on, on_body) = sandbox
        .request(
            M::PATCH,
            "/api/settings",
            Some(json!({
                "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } }
            })),
        )
        .await
        .expect("enable auto update");
    assert_eq!(st_on, S::OK, "{on_body}");

    let (st_after_on, after_on) = sandbox
        .request(M::GET, "/api/providers/claude/update", None)
        .await
        .expect("status after opt-in");
    assert_eq!(st_after_on, S::OK, "{after_on}");
    assert_eq!(after_on["autoUpdate"]["enabled"], true);
    assert_eq!(after_on["autoUpdate"]["effectiveEnabled"], false);
    assert!(!update_log.exists());

    let (st_upd, upd_body) = sandbox
        .request(M::POST, "/api/providers/claude/update", None)
        .await
        .expect("manual update");
    assert_eq!(st_upd, S::ACCEPTED, "{upd_body}");

    let settled = timeout(Duration::from_secs(12), async {
        loop {
            let (st, body) = sandbox
                .request(M::GET, "/api/providers/claude/update", None)
                .await
                .expect("poll update");
            assert_eq!(st, S::OK);
            if body["state"] == "idle" {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("settled");

    assert_eq!(settled["currentVersion"], "1.10.0");
    assert_eq!(settled["lastUpdate"]["outcome"], "updated");
    assert_eq!(settled["lastUpdate"]["outcomeDetail"], "upgraded");
    assert_eq!(settled["postUpdateCheck"]["status"], "passed");
    assert!(!turn_log.exists());

    sandbox.shutdown().await;
}
