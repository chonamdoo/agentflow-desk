#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use af_desk_db::DeskDb;
use af_desk_db::test_support::{
    FUTURE_MIGRATION, db_file_bytes, migrations_dir, newer_migrations_dir, seed_crashed_newer_db,
};
use af_desk_db::write_bots::AppendMemoryNoteInput;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::host_adopt::{AdoptGlobalHold, HostAdoptError, HostAdoptErrorCode};
use af_desk_server::host_cli::{CliDeps, HostctlAction, execute};
use af_desk_server::routes_wave0::HostResumeResponse;
use af_desk_server::server::spawn_server;
use bytes::Bytes;
use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::process::Command;
use tokio::sync::oneshot;

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "af-desk-host-cli-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn s(v: &str) -> String {
    v.to_string()
}

fn p(path: &Path) -> String {
    path.display().to_string()
}

fn write_mode(mode_file: &Path, mode: &str) {
    fs::write(mode_file, format!("{mode}\n")).expect("write mode file");
}

fn seed_adoptable_home(home: &Path) -> (String, String) {
    fs::create_dir_all(home.join("runner")).expect("create runner dir");
    let old_install = "old-install-token-cd6-000000000000000000000000000000000000000000";
    let old_runner = "old-runner-token-cd6-1111111111111111111111111111111111111111111";
    let tok_path = home.join("install-token");
    fs::write(&tok_path, format!("{old_install}\n")).expect("write install-token");
    fs::set_permissions(&tok_path, fs::Permissions::from_mode(0o600)).expect("chmod");
    fs::write(
        home.join("runner").join("runner.json"),
        json!({
            "pid": 999_999,
            "port": 4999,
            "token": old_runner,
            "version": "0.7.10",
            "protocolVersion": 1,
            "runnerId": "old-runner",
            "startedAt": "2026-11-26T00:00:00.000Z",
            "providers": [],
        })
        .to_string(),
    )
    .expect("write runner.json");
    let exp = (Utc::now() + ChronoDuration::days(10)).to_rfc3339_opts(SecondsFormat::Millis, true);
    fs::write(
        home.join("remote-access.json"),
        json!({
            "enabled": true,
            "port": 4317,
            "hasPassword": false,
            "devices": [{
                "id": "dev-1",
                "label": "Desktop Attach",
                "tokenHash": "a".repeat(64),
                "scope": "desktop:attach",
                "boundHost": "127.0.0.1:4327",
                "expiresAt": exp,
            }],
        })
        .to_string(),
    )
    .expect("write remote-access.json");
    (old_install.to_string(), old_runner.to_string())
}

struct MockServer {
    port: u16,
    stop: Option<oneshot::Sender<()>>,
}

impl MockServer {
    async fn start<F>(handler: F) -> Self
    where
        F: Fn(Method, String, Option<String>, Vec<u8>) -> (StatusCode, Value)
            + Send
            + Sync
            + 'static,
    {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind mock");
        let port = listener.local_addr().expect("mock addr").port();
        let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        let h = Arc::clone(&handler);
                        tokio::spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req: Request<Incoming>| {
                                let h = Arc::clone(&h);
                                async move {
                                    let method = req.method().clone();
                                    let path = req.uri().path().to_string();
                                    let auth = req
                                        .headers()
                                        .get("authorization")
                                        .and_then(|v| v.to_str().ok())
                                        .map(ToString::to_string);
                                    let body = req
                                        .into_body()
                                        .collect()
                                        .await
                                        .map(|c| c.to_bytes().to_vec())
                                        .unwrap_or_default();
                                    let (status, payload) = h(method, path, auth, body);
                                    let encoded = serde_json::to_vec(&payload).unwrap_or_default();
                                    Ok::<_, std::convert::Infallible>(
                                        Response::builder()
                                            .status(status)
                                            .header("content-type", "application/json")
                                            .body(Full::new(Bytes::from(encoded)))
                                            .expect("response"),
                                    )
                                }
                            });
                            let _ = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await;
                        });
                    }
                }
            }
        });

        Self {
            port,
            stop: Some(stop_tx),
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
    }
}

#[tokio::test]
async fn host_status_reads_mode_file_and_fails_closed_when_missing() {
    let dir = TempDir::new("status-file");
    let home = dir.path.join("home");
    let mode_file = dir.path.join("mode");
    write_mode(&mode_file, "quarantine");

    let deps = CliDeps {
        skip_server_discovery: true,
        ..Default::default()
    };

    let out = execute(
        &[
            s("host"),
            s("status"),
            s("--json"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
        ],
        &deps,
    )
    .await;
    assert_eq!(out.exit_code, 0, "stderr={}", out.stderr);
    let parsed: Value = serde_json::from_str(&out.stdout).expect("parse status json");
    assert_eq!(parsed["mode"], "quarantine");
    assert_eq!(parsed["canResume"], false);
    assert_eq!(parsed["serverRunning"], false);
    assert_eq!(parsed["headlessHost"], true);

    write_mode(&mode_file, "boot-hold");
    let human = execute(
        &[
            s("host"),
            s("status"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
        ],
        &deps,
    )
    .await;
    assert_eq!(human.exit_code, 0);
    assert!(human.stdout.contains("boot-hold"));
    assert!(human.stdout.contains("Can resume:"));

    let missing_mode = dir.path.join("does-not-exist");
    let missing_out = execute(
        &[
            s("host"),
            s("status"),
            s("--json"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&missing_mode),
        ],
        &deps,
    )
    .await;
    assert_eq!(missing_out.exit_code, 0);
    let missing_parsed: Value = serde_json::from_str(&missing_out.stdout).expect("parse missing");
    assert_eq!(missing_parsed["mode"], "quarantine");
    assert_eq!(missing_parsed["canResume"], false);
}

#[tokio::test]
async fn host_status_and_resume_against_live_rust_server_in_boot_hold() {
    let dir = TempDir::new("live-server");
    let home = dir.path.join("home");
    let lock_home = dir.path.join("lock");
    let mode_file = dir.path.join("mode");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&lock_home).expect("lock_home");
    write_mode(&mode_file, "boot-hold");

    let token = "secret-install-token-live-cli-0123456789abcdef0123456789abcdef";
    let tok_path = home.join("install-token");
    fs::write(&tok_path, format!("{token}\n")).expect("write token");
    fs::set_permissions(&tok_path, fs::Permissions::from_mode(0o600)).expect("chmod");

    let resume_called = Arc::new(Mutex::new(0usize));
    let resume_called_clone = Arc::clone(&resume_called);
    let mode_file_for_handler = mode_file.clone();
    let resume_handler: af_desk_server::routes_wave0::ResumeHandler = Arc::new(move || {
        let called = Arc::clone(&resume_called_clone);
        let mf = mode_file_for_handler.clone();
        Box::pin(async move {
            *called.lock().expect("lock") += 1;
            let _ = fs::write(&mf, "normal\n");
            Ok(HostResumeResponse {
                ok: true,
                mode: HostMode::Normal,
                restarting: true,
            })
        })
    });

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(home.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.7.10-test".to_string(),
        instance_id: "inst-cli-live".to_string(),
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::BootHold,
        resume_cmd: None,
        attach_port: None,
    };
    let server = spawn_server(cfg, Some(resume_handler))
        .await
        .expect("spawn server");

    let status_out = execute(
        &[
            s("host"),
            s("status"),
            s("--json"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
        ],
        &CliDeps::default(),
    )
    .await;
    assert_eq!(status_out.exit_code, 0, "stderr={}", status_out.stderr);
    let parsed: Value = serde_json::from_str(&status_out.stdout).expect("parse status");
    assert_eq!(parsed["mode"], "boot-hold");
    assert_eq!(parsed["canResume"], true);
    assert_eq!(parsed["serverRunning"], true);
    assert_eq!(parsed["instanceId"], "inst-cli-live");
    assert!(!status_out.stdout.contains(token));
    assert!(!status_out.stderr.contains(token));

    let resume_out = execute(
        &[
            s("host"),
            s("resume"),
            s("--json"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
        ],
        &CliDeps::default(),
    )
    .await;
    assert_eq!(resume_out.exit_code, 0, "stderr={}", resume_out.stderr);
    let resume_parsed: Value = serde_json::from_str(&resume_out.stdout).expect("parse resume");
    assert_eq!(resume_parsed["ok"], true);
    assert_eq!(resume_parsed["mode"], "normal");
    assert_eq!(resume_parsed["restarting"], true);
    assert_eq!(*resume_called.lock().expect("lock"), 1);
    assert!(!resume_out.stdout.contains(token));
    assert!(!resume_out.stderr.contains(token));

    server.shutdown().await;
}

#[tokio::test]
async fn host_resume_refused_in_quarantine_adopting_and_normal_without_calling_hostctl() {
    let dir = TempDir::new("resume-refused");
    let home = dir.path.join("home");
    let mode_file = dir.path.join("mode");

    for blocked in ["quarantine", "adopting", "normal"] {
        write_mode(&mode_file, blocked);
        let calls = Arc::new(Mutex::new(Vec::<HostctlAction>::new()));
        let calls_ref = Arc::clone(&calls);
        let deps = CliDeps {
            skip_server_discovery: true,
            run_hostctl: Some(Arc::new(move |action| {
                calls_ref.lock().expect("lock").push(action);
                Ok(())
            })),
            ..Default::default()
        };

        let out = execute(
            &[
                s("host"),
                s("resume"),
                s("--home"),
                p(&home),
                s("--mode-file"),
                p(&mode_file),
            ],
            &deps,
        )
        .await;
        assert_ne!(out.exit_code, 0, "must refuse resume in {blocked}");
        assert!(out.stderr.contains(blocked));
        assert!(out.stderr.contains("boot-hold"));
        assert!(calls.lock().expect("lock").is_empty());
    }

    write_mode(&mode_file, "boot-hold");
    let calls = Arc::new(Mutex::new(Vec::<HostctlAction>::new()));
    let calls_ref = Arc::clone(&calls);
    let mf = mode_file.clone();
    let deps = CliDeps {
        skip_server_discovery: true,
        run_hostctl: Some(Arc::new(move |action| {
            calls_ref.lock().expect("lock").push(action.clone());
            if action == HostctlAction::Resume {
                write_mode(&mf, "normal");
            }
            Ok(())
        })),
        ..Default::default()
    };
    let ok_out = execute(
        &[
            s("host"),
            s("resume"),
            s("--json"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
        ],
        &deps,
    )
    .await;
    assert_eq!(ok_out.exit_code, 0, "stderr={}", ok_out.stderr);
    assert_eq!(*calls.lock().expect("lock"), vec![HostctlAction::Resume]);
    assert_eq!(
        fs::read_to_string(&mode_file).expect("read").trim(),
        "normal"
    );
}

#[tokio::test]
async fn host_adopt_refuses_when_server_running_or_lock_held() {
    let dir = TempDir::new("adopt-running");
    let home = dir.path.join("home");
    let lock_home = dir.path.join("lock-home");
    let mode_file = dir.path.join("mode");
    seed_adoptable_home(&home);
    fs::create_dir_all(&lock_home).expect("create lock_home");
    write_mode(&mode_file, "adopting");

    fs::write(
        lock_home.join("desk.server.lock"),
        format!("{}\n", std::process::id()),
    )
    .expect("write live lock in separate lock_home");

    let calls = Arc::new(Mutex::new(Vec::<HostctlAction>::new()));
    let calls_ref = Arc::clone(&calls);
    let deps = CliDeps {
        skip_server_discovery: true,
        run_hostctl: Some(Arc::new(move |action| {
            calls_ref.lock().expect("lock").push(action);
            Ok(())
        })),
        read_global_hold: Some(Box::new(|_| {
            Box::pin(async {
                Ok(Some(AdoptGlobalHold {
                    mode: Some("pause".to_string()),
                    drained: Some(true),
                }))
            })
        })),
        ..Default::default()
    };

    let out = execute(
        &[
            s("host"),
            s("adopt"),
            s("--commit"),
            s("--home"),
            p(&home),
            s("--lock-home"),
            p(&lock_home),
            s("--mode-file"),
            p(&mode_file),
        ],
        &deps,
    )
    .await;
    assert_ne!(out.exit_code, 0);
    assert!(out.stderr.to_ascii_lowercase().contains("lock"));
    assert!(calls.lock().expect("lock").is_empty());
    assert_eq!(
        fs::read_to_string(&mode_file).expect("read").trim(),
        "adopting"
    );
}

#[tokio::test]
async fn host_adopt_two_phase_flow_ends_in_boot_hold_never_normal() {
    let dir = TempDir::new("adopt-two-phase");
    let home = dir.path.join("home");
    let mode_file = dir.path.join("mode");
    let (old_install, old_runner) = seed_adoptable_home(&home);
    write_mode(&mode_file, "quarantine");

    let calls = Arc::new(Mutex::new(Vec::<HostctlAction>::new()));
    let calls_ref = Arc::clone(&calls);
    let mf = mode_file.clone();
    let base_deps = || CliDeps {
        skip_server_discovery: true,
        run_hostctl: Some({
            let c = Arc::clone(&calls_ref);
            let m = mf.clone();
            Arc::new(move |action| {
                c.lock().expect("lock").push(action.clone());
                match action {
                    HostctlAction::AdoptBegin { .. } => write_mode(&m, "adopting"),
                    HostctlAction::AdoptCommit => write_mode(&m, "boot-hold"),
                    HostctlAction::Resume => write_mode(&m, "normal"),
                }
                Ok(())
            })
        }),
        ..Default::default()
    };

    let missing_retire = execute(
        &[
            s("host"),
            s("adopt"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
        ],
        &base_deps(),
    )
    .await;
    assert_eq!(missing_retire.exit_code, 2);
    assert!(missing_retire.stderr.contains("--original-retired"));

    let stage_out = execute(
        &[
            s("host"),
            s("adopt"),
            s("--original-retired"),
            s("i-0retired999"),
            s("--json"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
        ],
        &base_deps(),
    )
    .await;
    assert_eq!(stage_out.exit_code, 0, "stderr={}", stage_out.stderr);
    assert_eq!(
        fs::read_to_string(&mode_file).expect("read").trim(),
        "adopting"
    );
    let stage_json: Value = serde_json::from_str(&stage_out.stdout).expect("parse stage json");
    assert_eq!(stage_json["mode"], "adopting");
    assert_eq!(stage_json["originalRetired"], "i-0retired999");

    let mut enospc_deps = base_deps();
    enospc_deps.read_global_hold = Some(Box::new(|_| {
        Box::pin(async {
            Ok(Some(AdoptGlobalHold {
                mode: Some("pause".to_string()),
                drained: Some(true),
            }))
        })
    }));
    enospc_deps.adopt_host = Some(Box::new(|_| {
        Err(HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            "ENOSPC: no space left on device",
        ))
    }));
    let enospc_out = execute(
        &[
            s("host"),
            s("adopt"),
            s("--commit"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
        ],
        &enospc_deps,
    )
    .await;
    assert_eq!(enospc_out.exit_code, 1);
    assert!(enospc_out.stderr.contains("ENOSPC"));
    assert_eq!(
        fs::read_to_string(&mode_file).expect("read").trim(),
        "adopting"
    );

    let mut commit_deps = base_deps();
    commit_deps.read_global_hold = Some(Box::new(|_| {
        Box::pin(async {
            Ok(Some(AdoptGlobalHold {
                mode: Some("pause".to_string()),
                drained: Some(true),
            }))
        })
    }));
    let commit_out = execute(
        &[
            s("host"),
            s("adopt"),
            s("--commit"),
            s("--json"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
        ],
        &commit_deps,
    )
    .await;
    assert_eq!(commit_out.exit_code, 0, "stderr={}", commit_out.stderr);
    assert_eq!(
        fs::read_to_string(&mode_file).expect("read").trim(),
        "boot-hold"
    );
    let commit_json: Value = serde_json::from_str(&commit_out.stdout).expect("parse commit json");
    assert_eq!(commit_json["ok"], true);
    assert_eq!(commit_json["mode"], "boot-hold");
    assert_eq!(commit_json["installTokenReissued"], true);
    assert_eq!(commit_json["runnerTokenReissued"], true);
    assert_eq!(commit_json["sessionsWiped"], 1);

    let new_install = fs::read_to_string(home.join("install-token"))
        .expect("read new install token")
        .trim()
        .to_string();
    let runner: Value = serde_json::from_str(
        &fs::read_to_string(home.join("runner").join("runner.json")).expect("read runner"),
    )
    .expect("parse runner");
    assert_ne!(new_install, old_install);
    assert_ne!(runner["token"].as_str(), Some(old_runner.as_str()));
    assert!(!commit_out.stdout.contains(&new_install));
    assert!(!commit_out.stdout.contains(&old_install));
    assert!(!commit_out.stderr.contains(&new_install));
    assert!(!commit_out.stderr.contains(&old_install));
}

#[tokio::test]
async fn host_status_and_resume_fail_closed_on_server_auth_or_protocol_errors() {
    let dir = TempDir::new("fail-closed-probe");
    let home = dir.path.join("home");
    let mode_file = dir.path.join("mode");
    fs::create_dir_all(&home).expect("home");
    write_mode(&mode_file, "boot-hold");
    let token = "secret-install-token-probe-fail-closed-0123456789abcdef0123456789";
    let tok_path = home.join("install-token");
    fs::write(&tok_path, format!("{token}\n")).expect("write token");

    let resume_hits = Arc::new(Mutex::new(0usize));
    let resume_hits_ref = Arc::clone(&resume_hits);
    let mock = MockServer::start(move |method, path, _, _| {
        if method == Method::GET && path == "/api/host/status" {
            return (
                StatusCode::UNAUTHORIZED,
                json!({"error": {"code": "unauthorized", "message": "Invalid token"}}),
            );
        }
        if method == Method::POST && path == "/api/host/resume" {
            *resume_hits_ref.lock().expect("lock") += 1;
            return (
                StatusCode::OK,
                json!({"ok": true, "mode": "normal", "restarting": true}),
            );
        }
        (StatusCode::NOT_FOUND, json!({"error": "not_found"}))
    })
    .await;

    let url = format!("http://127.0.0.1:{}", mock.port);

    let status_out = execute(
        &[
            s("host"),
            s("status"),
            s("--json"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
            s("--url"),
            url.clone(),
        ],
        &CliDeps::default(),
    )
    .await;
    assert_eq!(
        status_out.exit_code, 1,
        "must not falsely report serverRunning=false on 401"
    );
    assert!(status_out.stdout.is_empty());
    assert!(status_out.stderr.contains("401"));
    assert!(!status_out.stderr.contains(token));

    let resume_out = execute(
        &[
            s("host"),
            s("resume"),
            s("--home"),
            p(&home),
            s("--mode-file"),
            p(&mode_file),
            s("--url"),
            url,
        ],
        &CliDeps::default(),
    )
    .await;
    assert_eq!(
        resume_out.exit_code, 1,
        "must fail closed when status verification fails"
    );
    assert_eq!(
        *resume_hits.lock().expect("lock"),
        0,
        "must never POST /api/host/resume on failed status probe"
    );
    assert!(!resume_out.stderr.contains(token));
}

#[tokio::test]
async fn session_issue_matches_contract_and_never_leaks_install_token() {
    let dir = TempDir::new("session-issue");
    let home = dir.path.join("home");
    fs::create_dir_all(&home).expect("create home");
    let install_token = "install-secret-token-never-print-9876543210fedcba9876543210fedcba";
    let tok_path = home.join("install-token");
    fs::write(&tok_path, format!("{install_token}\n")).expect("write token");
    fs::set_permissions(&tok_path, fs::Permissions::from_mode(0o600)).expect("chmod");

    let seen_auth = Arc::new(Mutex::new(String::new()));
    let seen_body = Arc::new(Mutex::new(Value::Null));
    let seen_auth_ref = Arc::clone(&seen_auth);
    let seen_body_ref = Arc::clone(&seen_body);

    let mock = MockServer::start(move |method, path, auth, body| {
        if method == Method::POST && path == "/api/auth/device/issue" {
            *seen_auth_ref.lock().expect("lock") = auth.unwrap_or_default();
            *seen_body_ref.lock().expect("lock") =
                serde_json::from_slice(&body).unwrap_or(Value::Null);
            return (
                StatusCode::OK,
                json!({
                    "code": "afd_test_one_time_code_xyz",
                    "instanceId": "inst-cd6-attach",
                    "version": "0.7.10",
                    "expiresAt": "2026-12-01T23:30:00.000Z",
                }),
            );
        }
        (StatusCode::NOT_FOUND, json!({"error": "not_found"}))
    })
    .await;

    let out = execute(
        &[
            s("session"),
            s("issue"),
            s("--scope"),
            s("desktop:attach"),
            s("--json"),
            s("--home"),
            p(&home),
            s("--port"),
            mock.port.to_string(),
        ],
        &CliDeps::default(),
    )
    .await;
    assert_eq!(out.exit_code, 0, "stderr={}", out.stderr);
    assert_eq!(
        *seen_auth.lock().expect("lock"),
        format!("Bearer {install_token}")
    );
    assert_eq!(
        *seen_body.lock().expect("lock"),
        json!({ "scope": "desktop:attach" })
    );
    assert!(!out.stdout.contains(install_token));
    assert!(!out.stderr.contains(install_token));

    let parsed: Value = serde_json::from_str(&out.stdout).expect("parse issue output");
    assert_eq!(
        parsed,
        json!({
            "code": "afd_test_one_time_code_xyz",
            "instanceId": "inst-cd6-attach",
            "version": "0.7.10",
            "expiresAt": "2026-12-01T23:30:00.000Z",
        })
    );

    let extra_tok_path = dir.path.join("alt-token");
    fs::write(&extra_tok_path, format!("{install_token}\n")).expect("write alt token");
    let human = execute(
        &[
            s("session"),
            s("issue"),
            s("--token-file"),
            p(&extra_tok_path),
            s("--home"),
            p(&dir.path.join("empty-home")),
            s("--port"),
            mock.port.to_string(),
        ],
        &CliDeps::default(),
    )
    .await;
    assert_eq!(human.exit_code, 0, "stderr={}", human.stderr);
    assert_eq!(
        *seen_body.lock().expect("lock"),
        json!({ "scope": "desktop:attach" })
    );
    assert!(human.stdout.contains("afd_test_one_time_code_xyz"));
    assert!(human.stdout.contains("inst-cd6-attach"));
    assert!(human.stdout.contains("0.7.10"));
    assert!(!human.stdout.contains(install_token));
    assert!(!human.stderr.contains(install_token));
}

#[tokio::test]
async fn session_issue_guards_secret_scrubbing_payload_leak_loopback_scope_and_strict_flags() {
    let dir = TempDir::new("session-guards");
    let home = dir.path.join("home");
    fs::create_dir_all(&home).expect("home");
    let install_token = "install-secret-token-echoed-in-error-00112233445566778899aabbccdd";
    fs::write(home.join("install-token"), format!("{install_token}\n")).expect("write token");

    for disallowed in [
        vec![
            s("session"),
            s("issue"),
            s("--token"),
            s("should-not-accept-argv-secret"),
        ],
        vec![s("session"), s("issue"), s("--label"), s("MacBook")],
        vec![s("session"), s("issue"), s("--ttl"), s("90")],
    ] {
        let rejected = execute(&disallowed, &CliDeps::default()).await;
        assert_eq!(rejected.exit_code, 2, "args={disallowed:?}");
        assert!(rejected.stderr.contains("Unknown flag"));
    }

    let bad_url = execute(
        &[
            s("session"),
            s("issue"),
            s("--url"),
            s("https://evil.example.com:4317"),
            s("--home"),
            p(&home),
        ],
        &CliDeps::default(),
    )
    .await;
    assert_eq!(bad_url.exit_code, 2);
    assert!(bad_url.stderr.to_ascii_lowercase().contains("loopback"));
    assert!(!bad_url.stderr.contains(install_token));

    let bad_scope = execute(
        &[
            s("session"),
            s("issue"),
            s("--scope"),
            s("mobile:standard"),
            s("--home"),
            p(&home),
        ],
        &CliDeps::default(),
    )
    .await;
    assert_eq!(bad_scope.exit_code, 2);
    assert!(bad_scope.stderr.contains("desktop:attach"));

    let tok_for_err = install_token.to_string();
    let err_mock = MockServer::start(move |_, _, _, _| {
        (
            StatusCode::UNAUTHORIZED,
            json!({"error": {"code": "unauthorized", "message": format!("Rejected {tok_for_err}")}}),
        )
    })
    .await;
    let err_out = execute(
        &[
            s("session"),
            s("issue"),
            s("--home"),
            p(&home),
            s("--port"),
            err_mock.port.to_string(),
        ],
        &CliDeps::default(),
    )
    .await;
    assert_eq!(err_out.exit_code, 1);
    assert!(!err_out.stdout.contains(install_token));
    assert!(!err_out.stderr.contains(install_token));
    assert!(err_out.stderr.contains("[REDACTED]"));

    let tok_for_leak = install_token.to_string();
    let leak_mock = MockServer::start(move |_, _, _, _| {
        (
            StatusCode::OK,
            json!({
                "code": tok_for_leak,
                "instanceId": "inst-bad",
                "version": "0.7.10",
                "expiresAt": "2026-12-01T23:30:00.000Z",
            }),
        )
    })
    .await;
    let leak_out = execute(
        &[
            s("session"),
            s("issue"),
            s("--json"),
            s("--home"),
            p(&home),
            s("--port"),
            leak_mock.port.to_string(),
        ],
        &CliDeps::default(),
    )
    .await;
    assert_eq!(leak_out.exit_code, 1);
    assert!(leak_out.stdout.is_empty());
    assert!(!leak_out.stderr.contains(install_token));
    assert!(leak_out.stderr.contains("install token"));
}

#[tokio::test]
async fn af_desk_host_binary_end_to_end() {
    let dir = TempDir::new("bin-e2e");
    let home = dir.path.join("home");
    let mode_file = dir.path.join("mode");
    fs::create_dir_all(&home).expect("home");
    write_mode(&mode_file, "quarantine");

    let bin = env!("CARGO_BIN_EXE_af-desk-host");

    let status_res = Command::new(bin)
        .args([
            "host",
            "status",
            "--json",
            "--home",
            &p(&home),
            "--mode-file",
            &p(&mode_file),
        ])
        .output()
        .await
        .expect("run af-desk-host host status");
    assert!(status_res.status.success());
    let status_json: Value = serde_json::from_slice(&status_res.stdout).expect("parse bin status");
    assert_eq!(status_json["mode"], "quarantine");
    assert_eq!(status_json["canResume"], false);

    let resume_res = Command::new(bin)
        .args([
            "host",
            "resume",
            "--home",
            &p(&home),
            "--mode-file",
            &p(&mode_file),
        ])
        .output()
        .await
        .expect("run af-desk-host host resume");
    assert!(!resume_res.status.success());
    let resume_err = String::from_utf8_lossy(&resume_res.stderr);
    assert!(resume_err.contains("quarantine"));

    let install_token = "binary-e2e-install-token-secret-0123456789abcdef0123456789abcdef";
    let seen_req = Arc::new(Mutex::new(Value::Null));
    let seen_req_ref = Arc::clone(&seen_req);
    let mock = MockServer::start(move |method, path, _, body| {
        if method == Method::POST && path == "/api/auth/device/issue" {
            *seen_req_ref.lock().expect("lock") =
                serde_json::from_slice(&body).unwrap_or(Value::Null);
            return (
                StatusCode::OK,
                json!({
                    "code": "afd_bin_code_42",
                    "instanceId": "inst-bin-e2e",
                    "version": "0.7.10",
                    "expiresAt": "2026-12-01T23:55:00.000Z",
                }),
            );
        }
        (StatusCode::NOT_FOUND, json!({"error": "not_found"}))
    })
    .await;

    let issue_res = Command::new(bin)
        .env("AFDESK_TOKEN", install_token)
        .args([
            "session",
            "issue",
            "--scope",
            "desktop:attach",
            "--json",
            "--home",
            &p(&home),
            "--port",
            &mock.port.to_string(),
        ])
        .output()
        .await
        .expect("run af-desk-host session issue");
    assert!(
        issue_res.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&issue_res.stderr)
    );
    assert_eq!(
        *seen_req.lock().expect("lock"),
        json!({ "scope": "desktop:attach" })
    );
    let stdout = String::from_utf8_lossy(&issue_res.stdout);
    let stderr = String::from_utf8_lossy(&issue_res.stderr);
    assert!(!stdout.contains(install_token));
    assert!(!stderr.contains(install_token));
    let issue_json: Value = serde_json::from_str(&stdout).expect("parse issue json");
    assert_eq!(issue_json["code"], "afd_bin_code_42");
    assert_eq!(issue_json["instanceId"], "inst-bin-e2e");
    assert_eq!(issue_json["version"], "0.7.10");
}

async fn check_db(home: &Path, extra: &[String]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_af-desk-host"))
        .args(["host", "check-db", "--home", &p(home)])
        .args(extra)
        .output()
        .await
        .expect("run af-desk-host host check-db")
}

#[tokio::test]
async fn check_db_refuses_a_database_that_a_newer_release_changed_and_leaves_it_alone() {
    let dir = TempDir::new("check-db");
    let home = dir.path.join("home");
    fs::create_dir_all(&home).expect("home");
    let db_path = home.join("agentflow.db");
    let known = [s("--migrations-dir"), p(&migrations_dir())];

    let missing_db = check_db(&home, &known).await;
    assert_eq!(missing_db.status.code(), Some(1));
    assert!(!db_path.exists(), "a check must not create the database");

    let newer = seed_crashed_newer_db(&dir.path, &db_path);
    let before = db_file_bytes(&db_path);
    let refused = check_db(&home, &known).await;
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(
        refused.status.code(),
        Some(i32::from(af_protocol::host_mode::EXIT_UNKNOWN_MIGRATIONS)),
        "{stderr}"
    );
    assert!(stderr.contains(FUTURE_MIGRATION), "{stderr}");
    assert!(
        before == db_file_bytes(&db_path),
        "the refused database changed"
    );

    let accepted = check_db(&home, &[s("--migrations-dir"), p(&newer)]).await;
    assert_eq!(
        accepted.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&accepted.stderr)
    );

    let missing_dir = check_db(
        &home,
        &[s("--migrations-dir"), p(&dir.path.join("no-such-folder"))],
    )
    .await;
    assert_eq!(missing_dir.status.code(), Some(1));

    let no_flag = check_db(&home, &[]).await;
    assert_eq!(no_flag.status.code(), Some(2));
}

async fn release_tool(args: &[&str]) -> String {
    let tool = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../deploy/vm/afdesk-release.py");
    let done = Command::new("python3")
        .arg("-I")
        .arg(&tool)
        .args(args)
        .output()
        .await
        .expect("run afdesk-release.py");
    assert!(
        done.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
    String::from_utf8_lossy(&done.stdout).trim().to_string()
}

fn append_note(db: &DeskDb, note_id: &str) {
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-release",
        note_id,
        title: note_id,
        body: note_id,
        pinned: false,
        priority: 5,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append note");
}

#[tokio::test]
async fn restoring_the_deploy_backup_over_a_newer_schema_keeps_forgotten_notes_forgotten() {
    let dir = TempDir::new("restore-newer-schema");
    let home = dir.path.join("home");
    fs::create_dir_all(home.join("backups")).expect("backups");
    let db_path = home.join("agentflow.db");
    let backup = home.join("backups").join("predeploy.db");

    let old = DeskDb::open(&db_path, Some(&migrations_dir())).expect("old release opens");
    old.upsert_provider_binding(
        "bind-release",
        &json!({"harness": "codex", "model": "gpt-5", "authMode": "host_cli_login"}),
    )
    .expect("binding");
    old.create_bot(&json!({
        "botId": "bot-release",
        "slug": "bot-release",
        "displayName": "Release",
        "kind": "assistant",
        "role": "Helper",
        "bindingId": "bind-release"
    }))
    .expect("bot");
    append_note(&old, "note-forgotten-later");
    append_note(&old, "note-kept");
    old.close().expect("stop old release");
    drop(old);

    let before = release_tool(&["db-fingerprint", "--db", &p(&db_path)]).await;
    release_tool(&["db-backup", "--db", &p(&db_path), "--to", &p(&backup)]).await;

    let newer_dir = newer_migrations_dir(&dir.path);
    let newer = DeskDb::open(&db_path, Some(&newer_dir)).expect("new release opens");
    newer
        .with_conn(|conn| {
            conn.execute_batch("ALTER TABLE bot_memory_tombstones ADD COLUMN future_reason TEXT;")?;
            Ok(())
        })
        .expect("new release changes the tombstone table");
    newer
        .forget_bot_memory_note("bot-release", "note-forgotten-later", 1)
        .expect("forget after the deploy");
    newer.close().expect("stop new release");
    drop(newer);
    let changed = release_tool(&["db-fingerprint", "--db", &p(&db_path)]).await;
    assert_ne!(before, changed);

    let restored = Command::new(env!("CARGO_BIN_EXE_af-desk-host"))
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .args([
            "host",
            "restore",
            "--backup",
            &p(&backup),
            "--home",
            &p(&home),
            "--json",
        ])
        .output()
        .await
        .expect("run af-desk-host host restore");
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );
    let after = release_tool(&["db-fingerprint", "--db", &p(&db_path)]).await;
    assert_eq!(before, after, "the restored schema must equal the backup");

    let old = DeskDb::open(&db_path, Some(&migrations_dir())).expect("old release reopens");
    let notes = old
        .list_bot_memory_notes("bot-release", true)
        .expect("list notes");
    let ids: Vec<&str> = notes.iter().filter_map(|n| n["noteId"].as_str()).collect();
    assert_eq!(ids, ["note-kept"]);
}

async fn prepare_legacy_rollback(home: &Path, extra: &[String]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_af-desk-host"))
        .args(["host", "prepare-legacy-rollback", "--home", &p(home)])
        .args(extra)
        .output()
        .await
        .expect("run af-desk-host host prepare-legacy-rollback")
}

#[tokio::test]
async fn prepare_legacy_rollback_cli_converts_verifies_preserves_schema_and_fails_closed() {
    let help = Command::new(env!("CARGO_BIN_EXE_af-desk-host"))
        .args(["host", "help"])
        .output()
        .await
        .expect("run af-desk-host host help");
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("prepare-legacy-rollback"));

    let dir = TempDir::new("prepare-legacy-rollback");
    let home = dir.path.join("home");
    fs::create_dir_all(&home).expect("home");
    let db_path = home.join("agentflow.db");

    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
    db.ensure_limit_resume_install_origin(
        af_desk_db::settings::LimitResumeInstallOrigin::VerifiedNewInstall,
    )
    .expect("seed new install origin");
    fs::write(
        home.join("settings.json"),
        json!({
            "version": 1,
            "sessions": {
                "autoRetry": true,
                "limitResumeMode": "notify"
            }
        })
        .to_string(),
    )
    .expect("seed settings");
    db.close().expect("close db");
    drop(db);

    let fp_before = release_tool(&["db-fingerprint", "--db", &p(&db_path)]).await;

    let mutual = prepare_legacy_rollback(&home, &[s("--inspect"), s("--verify-only")]).await;
    assert_eq!(mutual.status.code(), Some(2));

    let inspected = prepare_legacy_rollback(&home, &[s("--inspect"), s("--json")]).await;
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    let plan: Value = serde_json::from_slice(&inspected.stdout).expect("parse plan");
    assert_eq!(plan["origin"], "new_install");
    assert_eq!(plan["preRollbackAutoRetry"], true);
    assert_eq!(plan["preRollbackLimitResumeMode"], "notify");
    assert_eq!(plan["combinedLegacyAutoRetry"], false);

    let prepared = prepare_legacy_rollback(&home, &[s("--json")]).await;
    assert!(
        prepared.status.success(),
        "{}",
        String::from_utf8_lossy(&prepared.stderr)
    );
    let report: Value = serde_json::from_slice(&prepared.stdout).expect("parse report");
    assert_eq!(report["ok"], true);
    assert_eq!(report["verified"], true);
    assert_eq!(report["record"]["combinedLegacyAutoRetry"], false);

    let fp_after = release_tool(&["db-fingerprint", "--db", &p(&db_path)]).await;
    assert_eq!(fp_before, fp_after);

    let disk_settings: Value =
        serde_json::from_slice(&fs::read(home.join("settings.json")).expect("read settings"))
            .expect("parse settings");
    assert_eq!(disk_settings["version"], 1);
    assert_eq!(disk_settings["sessions"]["autoRetry"], false);
    assert!(disk_settings["sessions"].get("limitResumeMode").is_none());

    let verified = prepare_legacy_rollback(&home, &[s("--verify-only"), s("--json")]).await;
    assert!(
        verified.status.success(),
        "{}",
        String::from_utf8_lossy(&verified.stderr)
    );

    let replay = prepare_legacy_rollback(&home, &[s("--json")]).await;
    assert!(replay.status.success());

    fs::write(
        home.join("settings.json"),
        json!({
            "version": 1,
            "sessions": {
                "autoRetry": true
            }
        })
        .to_string(),
    )
    .expect("tamper settings");
    let tampered = prepare_legacy_rollback(&home, &[s("--verify-only"), s("--json")]).await;
    assert_eq!(tampered.status.code(), Some(1));

    let corrupt_home = dir.path.join("corrupt-home");
    fs::create_dir_all(&corrupt_home).expect("corrupt home");
    let corrupt_db = DeskDb::open(&corrupt_home.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open corrupt db");
    corrupt_db
        .ensure_limit_resume_install_origin(
            af_desk_db::settings::LimitResumeInstallOrigin::VerifiedExistingInstall,
        )
        .expect("seed existing origin");
    corrupt_db.close().expect("close corrupt db");
    drop(corrupt_db);
    let bad_raw = r#"{"version":1,"sessions":{"autoRetry":"bad"}}"#;
    fs::write(corrupt_home.join("settings.json"), bad_raw).expect("write corrupt settings");
    let failed = prepare_legacy_rollback(&corrupt_home, &[s("--json")]).await;
    assert_eq!(failed.status.code(), Some(1));
    assert_eq!(
        fs::read_to_string(corrupt_home.join("settings.json")).expect("read corrupt settings"),
        bad_raw
    );

    let unknown_home = dir.path.join("unknown-home");
    fs::create_dir_all(&unknown_home).expect("unknown home");
    let unknown_db = DeskDb::open(&unknown_home.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open unknown db");
    unknown_db
        .with_conn(|conn| {
            conn.execute(
                "DELETE FROM desk_flags WHERE key = ?1",
                [af_desk_db::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
            )?;
            Ok(())
        })
        .expect("clear install origin");
    unknown_db.close().expect("close unknown db");
    drop(unknown_db);
    let unknown_failed = prepare_legacy_rollback(&unknown_home, &[s("--json")]).await;
    assert_eq!(unknown_failed.status.code(), Some(1));

    fs::write(
        home.join("desk.server.lock"),
        format!("{}\n", std::process::id()),
    )
    .expect("write live lock");
    let locked = prepare_legacy_rollback(&home, &[s("--verify-only")]).await;
    assert_eq!(locked.status.code(), Some(1));
}

async fn confirm_install_origin(home: &Path, extra: &[String]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_af-desk-host"))
        .args(["host", "confirm-install-origin", "--home", &p(home)])
        .args(extra)
        .output()
        .await
        .expect("run af-desk-host host confirm-install-origin")
}

#[tokio::test]
async fn confirm_install_origin_cli_inspects_recovers_and_fails_closed() {
    let dir = TempDir::new("confirm-install-origin");
    let home = dir.path.join("home");
    fs::create_dir_all(&home).expect("home");
    let db_path = home.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags(key, value, updated_at) VALUES (?1, 'corrupt', 1)
             ON CONFLICT(key) DO UPDATE SET value = 'corrupt'",
            [af_desk_db::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
        )?;
        Ok(())
    })
    .expect("corrupt marker");
    db.close().expect("close db");
    drop(db);
    fs::write(
        home.join("settings.json"),
        json!({
            "version": 1,
            "locale": "en",
            "sessions": { "autoRetry": true }
        })
        .to_string(),
    )
    .expect("write settings");

    let missing_flag = confirm_install_origin(&home, &[]).await;
    assert_eq!(missing_flag.status.code(), Some(2));
    let both_flags = confirm_install_origin(&home, &[s("--inspect"), s("--confirm")]).await;
    assert_eq!(both_flags.status.code(), Some(2));

    let inspected = confirm_install_origin(&home, &[s("--inspect"), s("--json")]).await;
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    let insp_val: Value = serde_json::from_slice(&inspected.stdout).expect("parse inspect");
    assert_eq!(insp_val["origin"], "unknown");
    assert_eq!(insp_val["markerState"], "corrupt");
    assert_eq!(insp_val["allowlistKeyAbsent"], true);
    assert_eq!(insp_val["canConfirm"], true);

    fs::write(
        home.join("desk.server.lock"),
        format!("{}\n", std::process::id()),
    )
    .expect("write live lock");
    let locked = confirm_install_origin(&home, &[s("--confirm"), s("--json")]).await;
    assert_eq!(locked.status.code(), Some(1));
    fs::remove_file(home.join("desk.server.lock")).expect("remove lock");

    let confirmed = confirm_install_origin(&home, &[s("--confirm"), s("--json")]).await;
    assert!(
        confirmed.status.success(),
        "{}",
        String::from_utf8_lossy(&confirmed.stderr)
    );
    let report: Value = serde_json::from_slice(&confirmed.stdout).expect("parse report");
    assert_eq!(report["origin"], "owner_confirmed");
    assert_eq!(report["previousMarkerState"], "corrupt");
    assert_eq!(report["savedLimitResumeMode"], "manual");
    assert_eq!(report["seededAllowlist"], true);

    let disk: Value =
        serde_json::from_slice(&fs::read(home.join("settings.json")).expect("read settings"))
            .expect("parse settings");
    assert_eq!(disk["locale"], "en");
    assert_eq!(disk["sessions"]["limitResumeMode"], "manual");
    assert!(disk["providers"]["allowlist"].is_array());

    let replay = confirm_install_origin(&home, &[s("--confirm"), s("--json")]).await;
    assert_eq!(replay.status.code(), Some(1));
}
