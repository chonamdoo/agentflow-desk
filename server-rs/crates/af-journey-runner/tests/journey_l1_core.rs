#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use af_journey_runner::local_sites::LocalSitesHarness;
use af_journey_runner::runner::run_journey_t0;
use af_journey_runner::sandbox::{
    RunnerPaths, loopback_http, loopback_http_with_cookie, validate_loopback_url,
};
use af_journey_runner::schema::{
    LocalSiteKind, parse_and_validate_journey, validate_schema_document,
};
use http::{Method as M, StatusCode as S};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

fn root() -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"));
    p.ancestors().nth(3).expect("root").to_path_buf()
}

fn ensure_paths() -> RunnerPaths {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    let r = root();
    let runner_bin = PathBuf::from(env!("CARGO_BIN_EXE_af-journey-runner"));
    let server_bin = BIN
        .get_or_init(|| {
            if let Ok(raw) = std::env::var("AFDESK_SERVER_BIN")
                && !raw.trim().is_empty()
            {
                return PathBuf::from(raw.trim());
            }
            let mf = r.join("server-rs/Cargo.toml").display().to_string();
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let a = ["build", "--locked", "--quiet", "--manifest-path", &mf];
            let b = ["-p", "af-desk-server", "--bin", "af-desk-server"];
            assert!(
                Command::new(cargo)
                    .args(a)
                    .args(b)
                    .status()
                    .expect("b")
                    .success()
            );
            let exe = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
            runner_bin.parent().expect("d").join(exe)
        })
        .clone();
    assert!(server_bin.is_file());
    let migrations_dir = r.join("server-rs/crates/af-desk-db/migrations");
    RunnerPaths {
        server_bin,
        runner_bin,
        migrations_dir,
    }
}

async fn post_st(u: &str, ck: Option<&str>, b: Option<Value>) -> S {
    loopback_http_with_cookie(M::POST, u, None, ck, b)
        .await
        .expect("p")
        .0
}

async fn get_st(u: &str) -> S {
    loopback_http(M::GET, u, None, None).await.expect("g").0
}

#[tokio::test]
async fn schema_template_and_smoke_journey_execute_end_to_end() {
    let r = root();
    let rd = |p: &str| fs::read_to_string(r.join(p)).expect(p);
    validate_schema_document(&rd("tests/journeys/schema/journey.v1.schema.json")).expect("schema");
    let tpl = parse_and_validate_journey(&rd("tests/journeys/TEMPLATE.journey.json")).expect("tpl");
    assert_eq!(tpl.id, "BUG-000-example");
    let smoke = parse_and_validate_journey(&rd(
        "tests/journeys/smoke/s01-runner-self-check.journey.json",
    ))
    .expect("s");
    let rep = run_journey_t0(&smoke, &ensure_paths()).await.expect("run");
    assert_eq!(
        (rep.id.as_str(), rep.steps_executed, rep.invocations),
        ("S01-runner-self-check", 5, 3)
    );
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
    let kinds = [
        LocalSiteKind::LocalFakeBlog,
        LocalSiteKind::LocalFakeEditor,
        LocalSiteKind::LocalResearchFixtures,
    ];
    let sites = LocalSitesHarness::start(&kinds).await.expect("sites");
    let blog = sites.urls.get("blog").map(String::as_str).expect("blog");
    let bp = |s: &str| format!("{blog}{s}");
    assert_eq!(
        post_st(&bp("/posts"), None, Some(json!({"title":"x"}))).await,
        S::UNAUTHORIZED
    );
    let (st, ck, _) = loopback_http_with_cookie(M::POST, &bp("/login"), None, None, None)
        .await
        .expect("l");
    assert_eq!(st, S::OK);
    let ck = ck.expect("cookie");
    assert_eq!(post_st(&bp("/admin/fail-next"), None, None).await, S::OK);
    let post = json!({"title":"t","body":"b","idempotencyKey":"k-1"});
    for w in [S::SERVICE_UNAVAILABLE, S::CREATED, S::CONFLICT] {
        assert_eq!(
            post_st(&bp("/posts"), Some(&ck), Some(post.clone())).await,
            w
        );
    }
    assert_eq!(sites.counts().0, 1);
    let ed = sites
        .urls
        .get("editor")
        .map(String::as_str)
        .expect("editor");
    assert_eq!(
        post_st(&format!("{ed}/draft"), None, Some(json!({"text":"d1"}))).await,
        S::OK
    );
    assert_eq!(
        post_st(&format!("{ed}/publish"), None, Some(json!({}))).await,
        S::FORBIDDEN
    );
    assert_eq!(sites.counts(), (1, 1, 1));
    let res = sites
        .urls
        .get("research")
        .map(String::as_str)
        .expect("research");
    for (p, tok) in [
        ("/page-1", "FACT-ALPHA-101"),
        ("/page-2", "FACT-BETA-202"),
        ("/page-3", "FACT-GAMMA-303"),
    ] {
        let (st, body) = loopback_http(M::GET, &format!("{res}{p}"), None, None)
            .await
            .expect("r");
        assert_eq!(st, S::OK);
        assert!(body["raw"].as_str().unwrap_or("").contains(tok));
    }
    sites.shutdown();
}

#[tokio::test]
async fn serve_for_l2_emits_ready_json_and_exits_cleanly_on_stdin_eof() {
    let p = ensure_paths();
    let (srv, mig) = (
        p.server_bin.display().to_string(),
        p.migrations_dir.display().to_string(),
    );
    let a = [
        "run",
        "--serve-for-l2",
        "--exit-with-stdin",
        "--server-bin",
        &srv,
    ];
    let mut cmd = tokio::process::Command::new(&p.runner_bin);
    cmd.args(a).args(["--migrations-dir", &mig]);
    let mut c = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("sp");
    let mut stdin = c.stdin.take().expect("in");
    let mut stdout = BufReader::new(c.stdout.take().expect("out"));
    let mut line = String::new();
    let rd = tokio::time::timeout(Duration::from_secs(30), stdout.read_line(&mut line)).await;
    rd.expect("to").expect("rd");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready");
    assert_eq!(ready["ready"], true);
    let url = ready["serverUrl"].as_str().expect("url");
    validate_loopback_url(url).expect("loopback");
    assert_eq!(get_st(&format!("{url}/api/health")).await, S::OK);
    let res = ready["sites"]["research"].as_str().expect("research");
    assert_eq!(get_st(&format!("{res}/page-1")).await, S::OK);
    stdin.shutdown().await.expect("eof");
    drop(stdin);
    let w = tokio::time::timeout(Duration::from_secs(10), c.wait())
        .await
        .expect("wt")
        .expect("w");
    assert!(w.success());
}
