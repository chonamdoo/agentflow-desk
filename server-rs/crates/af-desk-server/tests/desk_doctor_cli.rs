#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::migrate::find_migrations_dir;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

struct TempDirGuard {
    path: PathBuf,
    locked_files: Vec<PathBuf>,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-desk-doctor-cli-{label}-{nanos}-{}",
            Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self {
            path: dir,
            locked_files: Vec::new(),
        }
    }

    fn track_locked_file(&mut self, path: PathBuf) {
        self.locked_files.push(path);
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o755));
            for file in &self.locked_files {
                let _ = fs::set_permissions(file, fs::Permissions::from_mode(0o644));
            }
        }
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn doctor_bin() -> &'static str {
    env!("CARGO_BIN_EXE_desk-doctor")
}

fn migrations_dir() -> PathBuf {
    find_migrations_dir(None).expect("locate drizzle migrations dir")
}

fn sha256_file(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file");
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    format!("{:x}", hasher.finalize())
}

fn sorted_entries(dir: &Path) -> Vec<String> {
    let mut entries: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    entries.sort();
    entries
}

fn create_valid_db(home: &Path) -> PathBuf {
    let db_path = home.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open valid db");
    db.close().expect("close db");
    db_path
}

fn write_executable_script(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
    }
}

fn create_fake_tools_dir(parent: &Path, claude_marker: &Path, af_argv_log: &Path) -> PathBuf {
    let bin_dir = parent.join("fake-bin");
    fs::create_dir_all(&bin_dir).expect("create fake bin dir");

    write_executable_script(
        &bin_dir.join("claude"),
        &format!(
            "#!/bin/sh\necho executed > \"{}\"\nexit 0\n",
            claude_marker.display()
        ),
    );
    write_executable_script(
        &bin_dir.join("af"),
        &format!(
            "#!/bin/sh\necho \"$*\" > \"{}\"\necho '{{\"ok\":true}}'\nexit 0\n",
            af_argv_log.display()
        ),
    );
    write_executable_script(&bin_dir.join("chromium"), "#!/bin/sh\nexit 0\n");
    bin_dir
}

fn find_check<'a>(report: &'a Value, id: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .expect("checks array")
        .iter()
        .find(|item| item["id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("missing check {id}"))
}

async fn spawn_mock_http_server(
    status_line: &'static str,
    body: String,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let handle = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).await;
            let response = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
    });
    (format!("http://127.0.0.1:{}", addr.port()), handle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn healthy_drivable_home_exits_0_redacts_secrets_and_never_mutates_readonly_home() {
    let mut home_guard = TempDirGuard::new("healthy-home");
    let tools_guard = TempDirGuard::new("healthy-tools");
    let db_path = create_valid_db(&home_guard.path);

    let token_path = home_guard.path.join("install-token");
    fs::write(
        &token_path,
        "sk-ant-api03-SUPERSECRETTOKEN998877665544332211\n",
    )
    .expect("write token file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600))
            .expect("chmod 0600 token");
    }

    let claude_marker = tools_guard.path.join("claude-was-executed");
    let af_argv_log = tools_guard.path.join("af-argv.txt");
    let fake_bin_dir = create_fake_tools_dir(&tools_guard.path, &claude_marker, &af_argv_log);

    let (ok_url, ok_handle) = spawn_mock_http_server(
        "200 OK",
        r#"{"ok":true,"version":"0.7.10","instance_id":"inst-ok","host_mode":"normal","uptime_sec":5.0}"#
            .to_string(),
    )
    .await;

    let (cdp_url, cdp_handle) = spawn_mock_http_server(
        "200 OK",
        r#"{"Browser":"HeadlessChrome/131.0","Protocol-Version":"1.3"}"#.to_string(),
    )
    .await;

    let before_size = fs::metadata(&db_path).expect("meta").len();
    let before_mtime = fs::metadata(&db_path)
        .expect("meta")
        .modified()
        .expect("mtime");
    let before_sha = sha256_file(&db_path);
    let before_entries = sorted_entries(&home_guard.path);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        home_guard.track_locked_file(db_path.clone());
        home_guard.track_locked_file(token_path.clone());
        fs::set_permissions(&db_path, fs::Permissions::from_mode(0o444)).expect("chmod 0444 db");
        fs::set_permissions(&home_guard.path, fs::Permissions::from_mode(0o555))
            .expect("chmod 0555 home");
    }

    let path_env = format!("{}:/bin:/usr/bin", fake_bin_dir.display());
    let output = Command::new(doctor_bin())
        .args([
            "--home",
            home_guard.path.to_str().expect("home str"),
            "--migrations-dir",
            migrations_dir().to_str().expect("mig str"),
            "--url",
            &ok_url,
            "--json",
        ])
        .env("PATH", path_env)
        .env("AFDESK_QA_CDP_URL", &cdp_url)
        .env_remove("AF_BIN")
        .output()
        .expect("run desk-doctor");
    let _ = ok_handle.await;
    let _ = cdp_handle.await;

    assert_eq!(
        output.status.code(),
        Some(0),
        "stderr={} stdout={}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );

    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    assert!(af_redact::inspect_text_clean(&stdout).is_ok());
    assert!(!stdout.contains("SUPERSECRETTOKEN"));
    assert!(!claude_marker.exists());
    assert_eq!(
        fs::read_to_string(&af_argv_log)
            .expect("read af argv")
            .trim(),
        "doctor --json"
    );

    let parsed: Value = serde_json::from_str(&stdout).expect("parse json report");
    assert_eq!(parsed["schemaVersion"].as_str(), Some("desk-doctor/1"));
    assert_eq!(parsed["drivable"].as_bool(), Some(true));
    assert_eq!(parsed["overallStatus"].as_str(), Some("ok"));
    assert_eq!(parsed["exitCode"].as_u64(), Some(0));
    assert_eq!(
        find_check(&parsed, "data_dir")["status"].as_str(),
        Some("ok")
    );
    assert_eq!(
        find_check(&parsed, "db_readonly")["status"].as_str(),
        Some("ok")
    );
    assert_eq!(
        find_check(&parsed, "bundled_skills")["status"].as_str(),
        Some("ok")
    );
    assert_eq!(
        find_check(&parsed, "skills_sync")["status"].as_str(),
        Some("ok")
    );
    assert_eq!(find_check(&parsed, "af_cli")["status"].as_str(), Some("ok"));
    assert_eq!(
        find_check(&parsed, "tailscale_serve")["status"].as_str(),
        Some("ok")
    );
    assert_eq!(
        find_check(&parsed, "qa_browser_cdp")["status"].as_str(),
        Some("ok")
    );
    assert_eq!(
        find_check(&parsed, "qa_browser_cdp")["detail"]["cdpReachable"].as_bool(),
        Some(true)
    );
    assert_eq!(
        find_check(&parsed, "server_health")["status"].as_str(),
        Some("ok")
    );

    assert_eq!(
        fs::metadata(&db_path).expect("meta after").len(),
        before_size
    );
    assert_eq!(
        fs::metadata(&db_path)
            .expect("meta after")
            .modified()
            .expect("mtime after"),
        before_mtime
    );
    assert_eq!(sha256_file(&db_path), before_sha);
    assert_eq!(sorted_entries(&home_guard.path), before_entries);
}

#[test]
fn no_server_flag_marks_skip_as_warn_and_not_drivable() {
    let home_guard = TempDirGuard::new("no-server-home");
    let tools_guard = TempDirGuard::new("no-server-tools");
    let _ = create_valid_db(&home_guard.path);

    let claude_marker = tools_guard.path.join("claude-never");
    let af_argv_log = tools_guard.path.join("af-argv");
    let fake_bin = create_fake_tools_dir(&tools_guard.path, &claude_marker, &af_argv_log);
    let path_env = format!("{}:/bin:/usr/bin", fake_bin.display());

    let normal = Command::new(doctor_bin())
        .args([
            "--home",
            home_guard.path.to_str().expect("home"),
            "--migrations-dir",
            migrations_dir().to_str().expect("mig"),
            "--no-server",
            "--json",
        ])
        .env("PATH", &path_env)
        .env_remove("AF_BIN")
        .env_remove("AFDESK_QA_CDP_URL")
        .env_remove("CHROME_CDP_URL")
        .output()
        .expect("run no-server");
    assert_eq!(normal.status.code(), Some(0));
    let parsed: Value = serde_json::from_slice(&normal.stdout).expect("parse json");
    assert_eq!(parsed["drivable"].as_bool(), Some(false));
    assert_eq!(parsed["overallStatus"].as_str(), Some("warn"));
    assert_eq!(
        find_check(&parsed, "server_health")["status"].as_str(),
        Some("skip")
    );

    let strict = Command::new(doctor_bin())
        .args([
            "--home",
            home_guard.path.to_str().expect("home"),
            "--migrations-dir",
            migrations_dir().to_str().expect("mig"),
            "--no-server",
            "--strict",
            "--json",
        ])
        .env("PATH", &path_env)
        .env_remove("AF_BIN")
        .env_remove("AFDESK_QA_CDP_URL")
        .env_remove("CHROME_CDP_URL")
        .output()
        .expect("run no-server strict");
    assert_eq!(strict.status.code(), Some(1));
}

#[test]
fn missing_home_and_db_reports_fail_exit_1_without_creating_directory() {
    let guard = TempDirGuard::new("missing-home");
    let absent_home = guard.path.join("does-not-exist");

    let output = Command::new(doctor_bin())
        .args([
            "--home",
            absent_home.to_str().expect("home str"),
            "--no-server",
            "--json",
        ])
        .output()
        .expect("run desk-doctor");

    assert_eq!(output.status.code(), Some(1));
    assert!(!absent_home.exists());

    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    assert!(af_redact::inspect_text_clean(&stdout).is_ok());

    let parsed: Value = serde_json::from_str(&stdout).expect("parse json");
    assert_eq!(parsed["drivable"].as_bool(), Some(false));
    assert_eq!(parsed["overallStatus"].as_str(), Some("fail"));
    assert_eq!(parsed["exitCode"].as_u64(), Some(1));
    assert_eq!(
        find_check(&parsed, "data_dir")["status"].as_str(),
        Some("fail")
    );
    assert_eq!(
        find_check(&parsed, "db_readonly")["status"].as_str(),
        Some("fail")
    );
}

#[test]
fn corrupt_db_reports_fail_in_json_and_korean_summary() {
    let guard = TempDirGuard::new("corrupt-db");
    fs::write(guard.path.join("agentflow.db"), b"not-a-sqlite-file").expect("write corrupt");

    let json_output = Command::new(doctor_bin())
        .args([
            "--home",
            guard.path.to_str().expect("home str"),
            "--no-server",
            "--json",
        ])
        .output()
        .expect("run json");
    assert_eq!(json_output.status.code(), Some(1));
    let json_stdout = String::from_utf8(json_output.stdout).expect("utf8");
    assert!(af_redact::inspect_text_clean(&json_stdout).is_ok());
    let parsed: Value = serde_json::from_str(&json_stdout).expect("parse json");
    assert_eq!(parsed["drivable"].as_bool(), Some(false));
    assert_eq!(parsed["overallStatus"].as_str(), Some("fail"));
    assert_eq!(
        find_check(&parsed, "db_readonly")["status"].as_str(),
        Some("fail")
    );

    let text_output = Command::new(doctor_bin())
        .args([
            "--home",
            guard.path.to_str().expect("home str"),
            "--no-server",
        ])
        .output()
        .expect("run text");
    assert_eq!(text_output.status.code(), Some(1));
    let text_stdout = String::from_utf8(text_output.stdout).expect("utf8");
    assert!(text_stdout.contains("Nara 진단 결과: 실패"));
    assert!(text_stdout.contains("실행 가능: 불가"));
    assert!(text_stdout.contains("조치:"));
}

#[test]
fn unknown_migration_fails_the_db_check_and_names_the_recovery() {
    use af_desk_db::test_support::{FUTURE_MIGRATION, future_rows, seed_crashed_newer_db};

    let guard = TempDirGuard::new("unknown-migration");
    let db_path = guard.path.join("agentflow.db");
    let newer = seed_crashed_newer_db(&guard.path, &db_path);
    assert_eq!(future_rows(&db_path, &newer), 3);
    for (migrations, fails) in [(migrations_dir(), true), (newer, false)] {
        let output = Command::new(doctor_bin())
            .arg("--home")
            .arg(&guard.path)
            .arg("--migrations-dir")
            .arg(&migrations)
            .args(["--no-server", "--json"])
            .output()
            .expect("run desk-doctor");
        let report: Value = serde_json::from_slice(&output.stdout).expect("parse json");
        let check = find_check(&report, "db_readonly");
        assert_eq!(check["status"] == "fail", fails, "{check}");
        let summary = check["summary"].as_str().expect("summary");
        assert_eq!(summary.contains(FUTURE_MIGRATION), fails, "{summary}");
        let remediation = check["remediation"].as_str().unwrap_or_default();
        assert_eq!(
            remediation.contains("백업을 복원하세요"),
            fails,
            "{remediation}"
        );
    }
}

#[test]
fn stale_lock_and_permissive_token_warn_and_strict_exits_1() {
    let guard = TempDirGuard::new("warn-strict");
    let tools_guard = TempDirGuard::new("warn-tools");
    let _ = create_valid_db(&guard.path);

    fs::write(guard.path.join("desk.server.lock"), "999999\n").expect("write stale lock");
    let token_path = guard.path.join("install-token");
    fs::write(
        &token_path,
        "ghp_1234567890abcdefghijklmnopqrstuvwxyzABCD\n",
    )
    .expect("write token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o644))
            .expect("chmod 0644 token");
    }

    let marker = tools_guard.path.join("never-run");
    let af_log = tools_guard.path.join("af-log");
    let fake_bin = create_fake_tools_dir(&tools_guard.path, &marker, &af_log);
    let path_env = format!("{}:/bin:/usr/bin", fake_bin.display());

    let normal = Command::new(doctor_bin())
        .args([
            "--home",
            guard.path.to_str().expect("home str"),
            "--migrations-dir",
            migrations_dir().to_str().expect("mig str"),
            "--no-server",
            "--json",
        ])
        .env("PATH", &path_env)
        .env_remove("AF_BIN")
        .output()
        .expect("run normal");
    assert_eq!(normal.status.code(), Some(0));
    let normal_stdout = String::from_utf8(normal.stdout).expect("utf8");
    assert!(af_redact::inspect_text_clean(&normal_stdout).is_ok());
    let parsed: Value = serde_json::from_str(&normal_stdout).expect("parse json");
    assert_eq!(parsed["overallStatus"].as_str(), Some("warn"));
    assert_eq!(
        find_check(&parsed, "data_dir")["status"].as_str(),
        Some("warn")
    );

    let strict = Command::new(doctor_bin())
        .args([
            "--home",
            guard.path.to_str().expect("home str"),
            "--migrations-dir",
            migrations_dir().to_str().expect("mig str"),
            "--no-server",
            "--json",
            "--strict",
        ])
        .env("PATH", &path_env)
        .env_remove("AF_BIN")
        .output()
        .expect("run strict");
    assert_eq!(strict.status.code(), Some(1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn boot_hold_and_unreachable_exit_1_without_strict_and_drivable_false() {
    let guard = TempDirGuard::new("health-probe");
    let tools_guard = TempDirGuard::new("health-tools");
    let _ = create_valid_db(&guard.path);
    let marker = tools_guard.path.join("never-run");
    let af_log = tools_guard.path.join("af-log");
    let fake_bin = create_fake_tools_dir(&tools_guard.path, &marker, &af_log);
    let path_env = format!("{}:/bin:/usr/bin", fake_bin.display());

    let (hold_url, hold_handle) = spawn_mock_http_server(
        "200 OK",
        r#"{"ok":true,"version":"0.7.10","instance_id":"inst-hold","host_mode":"boot-hold","uptime_sec":1.0}"#
            .to_string(),
    )
    .await;

    let hold_out = Command::new(doctor_bin())
        .args([
            "--home",
            guard.path.to_str().expect("home"),
            "--migrations-dir",
            migrations_dir().to_str().expect("mig"),
            "--url",
            &hold_url,
            "--json",
        ])
        .env("PATH", &path_env)
        .env_remove("AF_BIN")
        .output()
        .expect("run hold health");
    let _ = hold_handle.await;
    assert_eq!(hold_out.status.code(), Some(1));
    let hold_json: Value = serde_json::from_slice(&hold_out.stdout).expect("hold json");
    assert_eq!(hold_json["drivable"].as_bool(), Some(false));
    assert_eq!(
        find_check(&hold_json, "server_health")["status"].as_str(),
        Some("fail")
    );

    let dead_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let dead_port = dead_listener.local_addr().expect("addr").port();
    drop(dead_listener);
    let started = Instant::now();
    let dead_out = Command::new(doctor_bin())
        .args([
            "--home",
            guard.path.to_str().expect("home"),
            "--migrations-dir",
            migrations_dir().to_str().expect("mig"),
            "--port",
            &dead_port.to_string(),
            "--timeout-ms",
            "250",
            "--json",
        ])
        .env("PATH", &path_env)
        .env_remove("AF_BIN")
        .output()
        .expect("run dead health");
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(dead_out.status.code(), Some(1));
    let dead_json: Value = serde_json::from_slice(&dead_out.stdout).expect("dead json");
    assert_eq!(dead_json["drivable"].as_bool(), Some(false));
    assert_eq!(
        find_check(&dead_json, "server_health")["status"].as_str(),
        Some("fail")
    );
}

#[test]
fn stalled_af_subprocess_is_bounded_by_timeout_ms() {
    let home_guard = TempDirGuard::new("slow-af-home");
    let tools_guard = TempDirGuard::new("slow-af-tools");
    let _ = create_valid_db(&home_guard.path);

    let bin_dir = tools_guard.path.join("slow-bin");
    fs::create_dir_all(&bin_dir).expect("create slow bin dir");
    write_executable_script(&bin_dir.join("af"), "#!/bin/sh\nsleep 10\n");
    write_executable_script(&bin_dir.join("claude"), "#!/bin/sh\nexit 0\n");

    let path_env = format!("{}:/bin:/usr/bin", bin_dir.display());
    let started = Instant::now();
    let output = Command::new(doctor_bin())
        .args([
            "--home",
            home_guard.path.to_str().expect("home"),
            "--migrations-dir",
            migrations_dir().to_str().expect("mig"),
            "--no-server",
            "--timeout-ms",
            "200",
            "--json",
        ])
        .env("PATH", path_env)
        .env_remove("AF_BIN")
        .output()
        .expect("run slow af");

    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(output.status.code(), Some(0));
    let parsed: Value = serde_json::from_slice(&output.stdout).expect("parse json");
    assert_eq!(
        find_check(&parsed, "af_cli")["status"].as_str(),
        Some("warn")
    );
}

#[test]
fn invalid_cli_usage_and_non_loopback_url_exit_2() {
    for bad_args in [
        vec!["--unknown-flag"],
        vec!["--url", "https://example.com"],
        vec!["--url", "http://10.0.0.1:4317"],
        vec!["--port", "0"],
        vec!["--port", "not-a-port"],
        vec!["--timeout-ms", "10"],
        vec!["--home"],
        vec!["--no-server", "--port", "4317"],
        vec!["--migrations-dir", "/path/that/definitely/does/not/exist"],
    ] {
        let output = Command::new(doctor_bin())
            .args(&bad_args)
            .output()
            .expect("run desk-doctor with bad args");
        assert_eq!(
            output.status.code(),
            Some(2),
            "expected exit 2 for {bad_args:?}"
        );
    }
}
