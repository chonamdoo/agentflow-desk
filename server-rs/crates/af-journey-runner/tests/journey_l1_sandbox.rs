#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use af_journey_runner::fake_cli::{FakeProviderSpec, SUPPORTED_PROVIDERS};
use af_journey_runner::sandbox::{OutOfProcessSandbox, RunnerPaths, SandboxLaunchConfig};
use http::{Method, StatusCode};
use serde_json::json;

fn ensure_paths() -> RunnerPaths {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("root");
    let runner_bin = PathBuf::from(env!("CARGO_BIN_EXE_af-journey-runner"));
    let server_bin = BIN
        .get_or_init(|| {
            if let Some(bin) = af_journey_runner::sandbox::resolve_server_bin_from_env()
                .expect("validate server bin env")
            {
                return bin;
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
        ui_cache_dir: None,
        fixtures_dir: None,
    }
}

#[test]
fn cli_self_test_subcommand_exits_zero() {
    let p = ensure_paths();
    let srv = p.server_bin.display().to_string();
    let mig = p.migrations_dir.display().to_string();
    let args = ["self-test", "--server-bin", &srv, "--migrations-dir", &mig];
    let out = Command::new(&p.runner_bin)
        .args(args)
        .output()
        .expect("cli");
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains(r#""selfTests":"pass""#));

    for bad in [
        &["self-test", "--server-bin"][..],
        &["self-test", "unexpected-arg"][..],
    ] {
        let bad_out = Command::new(&p.runner_bin)
            .args(bad)
            .output()
            .expect("bad cli");
        assert_eq!(bad_out.status.code(), Some(2));
    }
}

#[cfg(unix)]
#[test]
fn cli_run_executes_every_class_a_self_test_and_fails_closed() {
    use std::os::unix::fs::PermissionsExt;

    let p = ensure_paths();
    let dir = std::env::temp_dir().join(format!("af-run-self-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let journeys = dir.join("journeys");
    std::fs::create_dir_all(&journeys).expect("mkdir");

    let run_with = |name: &str, broken_label: Option<&str>| {
        let log = dir.join(format!("{name}.log"));
        let wrapper = dir.join(name);
        let broken = broken_label.map_or_else(String::new, |label| {
            format!("case \"$*\" in *af-j-l1-{label}-*) exit 1 ;; esac\n")
        });
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n{broken}exec '{}' \"$@\"\n",
            log.display(),
            p.server_bin.display()
        );
        std::fs::write(&wrapper, script).expect("write wrapper");
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755))
            .expect("chmod wrapper");
        let out = Command::new(&p.runner_bin)
            .args(["run", "--tier", "fake", "--dir"])
            .arg(&journeys)
            .arg("--server-bin")
            .arg(&wrapper)
            .arg("--migrations-dir")
            .arg(&p.migrations_dir)
            .output()
            .expect("spawn runner");
        (out, std::fs::read_to_string(&log).unwrap_or_default())
    };

    let labels = [
        "unstubbed-claude",
        "unstubbed-codex",
        "unstubbed-agy",
        "fail",
        "env-sanitized",
        "loopback",
    ];
    let (out, started) = run_with("all-pass", None);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr={stderr}");
    assert!(stderr.contains("no matching journeys"), "stderr={stderr}");
    for label in labels {
        let marker = format!("af-j-l1-{label}-");
        assert!(
            started.contains(&marker),
            "{label} never started: {started}"
        );
    }
    assert_eq!(started.lines().count(), labels.len(), "{started}");

    for label in ["fail", "env-sanitized", "loopback"] {
        let (out, _) = run_with(label, Some(label));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{label}: stderr={stderr}");
        assert!(
            stderr.contains("server start failed"),
            "{label}: stderr={stderr}"
        );
        assert!(
            !stderr.contains("no matching journeys"),
            "{label}: stderr={stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn same_build_rejects_crossed_sandbox_observations() {
    async fn start() -> OutOfProcessSandbox {
        let providers = SUPPORTED_PROVIDERS
            .iter()
            .map(|p| (p.to_string(), FakeProviderSpec::default()))
            .collect();
        OutOfProcessSandbox::start(SandboxLaunchConfig::minimal(
            "target-identity",
            &ensure_paths(),
            providers,
        ))
        .await
        .expect("environment: launch sandbox")
    }

    async fn seed(sb: &OutOfProcessSandbox, id: &str) {
        let body = json!({
            "botId":id,"slug":id,"displayName":id,"role":"assistant",
            "agentHarness":"claude","model":"claude-sonnet-4-6","instructionsMd":"Test target"
        });
        let (status, _) = sb
            .request(Method::POST, "/api/bots", Some(body))
            .await
            .expect("environment: create bot");
        assert_eq!(
            status,
            StatusCode::CREATED,
            "environment: seed POST /api/bots returned unexpected HTTP status"
        );
    }

    async fn read(sb: &OutOfProcessSandbox) -> Vec<String> {
        let (status, body) = sb
            .request(Method::GET, "/api/bots", None)
            .await
            .expect("environment: read roster");
        assert_eq!(status, StatusCode::OK, "GET /api/bots");
        body["bots"]
            .as_array()
            .expect("roster")
            .iter()
            .map(|bot| bot["botId"].as_str().expect("bot id").to_owned())
            .collect()
    }

    let digest = || {
        af_journey_runner::state_model::file_sha256_hex(&ensure_paths().server_bin)
            .expect("environment: hash server binary")
    };
    let sha = digest();
    let mut a = start().await;
    let mut b = start().await;
    assert_eq!(sha, digest());
    let roots = [a.root.clone(), b.root.clone()];
    assert_ne!(a.port, b.port);
    assert_ne!(a.db_path(), b.db_path());
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let ids = [format!("alpha-{nonce}"), format!("beta-{nonce}")];
    seed(&a, &ids[0]).await;
    seed(&b, &ids[1]).await;
    let left = read(&a).await;
    let right = read(&b).await;
    assert_eq!(left.len(), right.len());
    let matches = |roster: &[String], index: usize| {
        roster
            .iter()
            .filter(|id| ids.contains(id))
            .eq([&ids[index]])
    };
    assert!(matches(&left, 0) && matches(&right, 1));
    assert!(!matches(&left, 1) && !matches(&right, 0));
    a.stop_server().await;
    drop(a);
    assert!(!roots[0].exists());
    assert!(matches(&read(&b).await, 1));
    b.stop_server().await;
    drop(b);
    assert!(!roots[1].exists());
    eprintln!(
        "same build {sha}: AA BB matched, AB BA rejected despite equal counts, B survived A shutdown"
    );
}
