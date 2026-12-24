#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::time::{Duration, Instant};

use af_desk_db::doctor_probe::{DbProbeReport, probe_readonly};
use af_desk_server::config::{
    AFDESK_HOME_ENV_VAR, CODEDEN_HOME_ENV_VAR, resolve_user_home_resolution, trim_ecma_whitespace,
};
use af_desk_server::disk_guard::{DiskGuard, MIN_FREE_DISK_BYTES};
use af_desk_server::lock::interpret_kill_probe;
use af_desk_server::providers::SupportedProvider;
use af_desk_server::publish_credential::strip_publish_credential_env;
use af_desk_server::tailscale_serve::TAILSCALE_DESIRED_FILE;
use af_redact::redact_sensitive_text;
use af_skill_bundle::registry::reviewed_releases;
#[cfg(feature = "skills-sync")]
use af_skills_sync::paths::CONFIG_FILE as SKILLS_SYNC_CONFIG_FILE;
use bytes::Bytes;
use http::Request;
use http_body_util::{BodyExt, Empty};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::process::Command as TokioCommand;

const SCHEMA_VERSION: &str = "desk-doctor/1";
const DEFAULT_SERVER_PORT: u16 = 4317;
const DEFAULT_TIMEOUT_MS: u64 = 800;
const MIN_TIMEOUT_MS: u64 = 50;
const MAX_TIMEOUT_MS: u64 = 30_000;
const WARN_FREE_DISK_BYTES: u64 = MIN_FREE_DISK_BYTES * 2;
const MAX_LOCK_FILE_BYTES: u64 = 64;
const MAX_HEALTH_BODY_BYTES: usize = 64 * 1024;
const MAX_JSON_FILE_BYTES: u64 = 256 * 1024;
const INFRA_CLIS: [&str; 1] = ["tailscale"];
const AGENTFLOW_DB_FILENAME: &str = "agentflow.db";
const DESK_LOCK_FILENAME: &str = "desk.server.lock";
const INSTALL_TOKEN_FILENAME: &str = "install-token";
const SKILLS_SYNC_STATE_FILE: &str = "skills-sync-state.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum CheckStatus {
    Ok,
    Warn,
    Fail,
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum OverallStatus {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DoctorCheck {
    id: &'static str,
    status: CheckStatus,
    summary: String,
    detail: Value,
    remediation: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DoctorReport {
    schema_version: &'static str,
    drivable: bool,
    overall_status: OverallStatus,
    exit_code: u8,
    elapsed_ms: u64,
    home: String,
    url: Option<String>,
    checks: Vec<DoctorCheck>,
}

#[derive(Debug, Clone)]
struct LoopbackTarget {
    host_header: String,
    connect_addr: String,
    origin: String,
}

#[derive(Debug, Clone)]
struct CliOptions {
    home: Option<PathBuf>,
    migrations_dir: Option<PathBuf>,
    url: Option<LoopbackTarget>,
    json: bool,
    strict: bool,
    timeout_ms: u64,
    show_help: bool,
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let opts = match parse_args(&args) {
        Ok(opts) => opts,
        Err(msg) => {
            let _ = writeln!(io::stderr(), "인자 오류: {msg}");
            let _ = writeln!(io::stderr(), "{}", usage_text());
            return ExitCode::from(2);
        }
    };

    if opts.show_help {
        let _ = writeln!(io::stdout(), "{}", usage_text());
        return ExitCode::SUCCESS;
    }

    let report = run_doctor(&opts).await;
    let output = if opts.json {
        serde_json::to_string_pretty(&report).unwrap_or_else(|_| {
            "{\"schemaVersion\":\"desk-doctor/1\",\"drivable\":false,\"overallStatus\":\"fail\"}"
                .to_string()
        })
    } else {
        render_korean_summary(&report)
    };
    let _ = writeln!(io::stdout(), "{output}");
    ExitCode::from(report.exit_code)
}

fn usage_text() -> &'static str {
    "사용법: desk-doctor [--home <경로>] [--url <루프백_URL> | --port <포트> | --no-server] [--timeout-ms <밀리초>] [--migrations-dir <경로>] [--json] [--strict] [--help]"
}

fn parse_args(args: &[String]) -> Result<CliOptions, String> {
    let mut home: Option<PathBuf> = None;
    let mut migrations_dir: Option<PathBuf> = None;
    let mut raw_url: Option<String> = None;
    let mut raw_port: Option<u16> = None;
    let mut no_server = false;
    let mut json = false;
    let mut strict = false;
    let mut timeout_ms = DEFAULT_TIMEOUT_MS;
    let mut show_help = false;

    let mut idx = 0usize;
    while idx < args.len() {
        match args[idx].as_str() {
            "-h" | "--help" => {
                show_help = true;
            }
            "--json" => {
                json = true;
            }
            "--strict" => {
                strict = true;
            }
            "--no-server" => {
                no_server = true;
            }
            "--home" => {
                let value = take_flag_value(args, &mut idx, "--home")?;
                home = Some(PathBuf::from(value));
            }
            "--migrations-dir" => {
                let value = take_flag_value(args, &mut idx, "--migrations-dir")?;
                let path = PathBuf::from(value);
                if !path.is_dir() {
                    return Err(format!(
                        "--migrations-dir 경로가 존재하지 않거나 폴더가 아닙니다: {}",
                        path.display()
                    ));
                }
                migrations_dir = Some(path);
            }
            "--url" => {
                let value = take_flag_value(args, &mut idx, "--url")?;
                raw_url = Some(value);
            }
            "--port" => {
                let value = take_flag_value(args, &mut idx, "--port")?;
                let parsed = value
                    .parse::<u16>()
                    .map_err(|_| format!("--port 값이 올바르지 않습니다: {value}"))?;
                if parsed == 0 {
                    return Err("--port 값은 1 이상이어야 합니다.".to_string());
                }
                raw_port = Some(parsed);
            }
            "--timeout-ms" => {
                let value = take_flag_value(args, &mut idx, "--timeout-ms")?;
                let parsed = value
                    .parse::<u64>()
                    .map_err(|_| format!("--timeout-ms 값이 올바르지 않습니다: {value}"))?;
                if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&parsed) {
                    return Err(format!(
                        "--timeout-ms 값은 {MIN_TIMEOUT_MS}..={MAX_TIMEOUT_MS} 범위여야 합니다."
                    ));
                }
                timeout_ms = parsed;
            }
            other => {
                return Err(format!("알 수 없는 옵션입니다: {other}"));
            }
        }
        idx += 1;
    }

    if raw_url.is_some() && raw_port.is_some() {
        return Err("--url과 --port는 함께 지정할 수 없습니다.".to_string());
    }
    if no_server && (raw_url.is_some() || raw_port.is_some()) {
        return Err("--no-server는 --url 또는 --port와 함께 지정할 수 없습니다.".to_string());
    }

    let url = if no_server {
        None
    } else if let Some(candidate) = raw_url {
        Some(parse_loopback_url(&candidate).ok_or_else(|| {
            format!(
                "--url은 http 루프백 주소(127.0.0.1, localhost, [::1])만 허용합니다: {candidate}"
            )
        })?)
    } else {
        let port = raw_port.unwrap_or(DEFAULT_SERVER_PORT);
        parse_loopback_url(&format!("http://127.0.0.1:{port}"))
    };

    Ok(CliOptions {
        home,
        migrations_dir,
        url,
        json,
        strict,
        timeout_ms,
        show_help,
    })
}

fn take_flag_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    let next = *idx + 1;
    let Some(value) = args.get(next) else {
        return Err(format!("{flag} 옵션에 값이 필요합니다."));
    };
    if value.trim().is_empty() {
        return Err(format!("{flag} 옵션의 값이 비어 있습니다."));
    }
    *idx = next;
    Ok(value.clone())
}

fn parse_loopback_url(raw: &str) -> Option<LoopbackTarget> {
    let parsed = url::Url::parse(raw.trim()).ok()?;
    if parsed.scheme() != "http" {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host_str = parsed.host_str()?.to_ascii_lowercase();
    let (connect_host, host_display) = match host_str.as_str() {
        "127.0.0.1" => ("127.0.0.1", "127.0.0.1"),
        "localhost" => ("127.0.0.1", "localhost"),
        "::1" | "[::1]" => ("::1", "[::1]"),
        _ => return None,
    };
    let port = parsed.port_or_known_default()?;
    let connect_addr = if connect_host == "::1" {
        format!("[::1]:{port}")
    } else {
        format!("{connect_host}:{port}")
    };
    Some(LoopbackTarget {
        host_header: format!("{host_display}:{port}"),
        connect_addr,
        origin: format!("http://{host_display}:{port}"),
    })
}

fn resolve_home_dir(explicit: Option<&Path>) -> PathBuf {
    if let Some(dir) = explicit
        && !dir.as_os_str().is_empty()
    {
        return dir.to_path_buf();
    }
    for env_key in [AFDESK_HOME_ENV_VAR, CODEDEN_HOME_ENV_VAR] {
        if let Ok(val) = env::var(env_key) {
            let trimmed = trim_ecma_whitespace(&val);
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    let res = resolve_user_home_resolution();
    if let Some(user_home) = res.dirs.first() {
        return user_home.join(".agentflow-desk");
    }
    PathBuf::from(".agentflow-desk")
}

async fn run_doctor(opts: &CliOptions) -> DoctorReport {
    let started = Instant::now();
    let timeout = Duration::from_millis(opts.timeout_ms);
    let home = resolve_home_dir(opts.home.as_deref());
    let db_path = home.join(AGENTFLOW_DB_FILENAME);

    let db_report = probe_readonly(&db_path, opts.migrations_dir.as_deref());
    let db_check = evaluate_db_probe(&db_report);
    let disk_check = check_disk_headroom(&home, db_report.storage.free_disk_bytes);
    let skills_check = check_bundled_skills(&home);
    let skills_sync_check = check_skills_sync(&home);
    let cli_check = check_provider_clis();

    let (data_dir_check, af_check, tailscale_check, cdp_check, health_check) = tokio::join!(
        check_data_dir(&home, timeout),
        check_af_cli(timeout),
        check_tailscale_serve(&home, timeout),
        check_qa_browser_cdp(timeout),
        async {
            match &opts.url {
                Some(target) => check_server_health(target, timeout).await,
                None => DoctorCheck {
                    id: "server_health",
                    status: CheckStatus::Skip,
                    summary: "--no-server 옵션으로 실시간 서버 상태 확인을 건너뛰었습니다."
                        .to_string(),
                    detail: json!({ "skipped": true }),
                    remediation: Some(
                        "서버 가동 여부를 검증하려면 --no-server 없이 다시 실행하세요.".to_string(),
                    ),
                },
            }
        }
    );

    let checks = vec![
        data_dir_check,
        db_check,
        disk_check,
        skills_check,
        skills_sync_check,
        cli_check,
        af_check,
        tailscale_check,
        cdp_check,
        health_check,
    ];

    let overall_status = compute_overall_status(&checks);
    let drivable = compute_drivable(&checks);
    let exit_code = compute_exit_code(overall_status, opts.strict);
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    DoctorReport {
        schema_version: SCHEMA_VERSION,
        drivable,
        overall_status,
        exit_code,
        elapsed_ms,
        home: redact_sensitive_text(&home.display().to_string()),
        url: opts.url.as_ref().map(|t| t.origin.clone()),
        checks,
    }
}

fn compute_overall_status(checks: &[DoctorCheck]) -> OverallStatus {
    if checks.iter().any(|c| c.status == CheckStatus::Fail) {
        OverallStatus::Fail
    } else if checks
        .iter()
        .any(|c| matches!(c.status, CheckStatus::Warn | CheckStatus::Skip))
    {
        OverallStatus::Warn
    } else {
        OverallStatus::Ok
    }
}

fn compute_drivable(checks: &[DoctorCheck]) -> bool {
    let has_fail = checks.iter().any(|c| c.status == CheckStatus::Fail);
    let server_ok = checks
        .iter()
        .find(|c| c.id == "server_health")
        .is_some_and(|c| c.status == CheckStatus::Ok);
    !has_fail && server_ok
}

fn compute_exit_code(overall: OverallStatus, strict: bool) -> u8 {
    match overall {
        OverallStatus::Fail => 1,
        OverallStatus::Warn if strict => 1,
        OverallStatus::Ok | OverallStatus::Warn => 0,
    }
}

async fn check_data_dir(home: &Path, timeout: Duration) -> DoctorCheck {
    let dir_meta = match fs::symlink_metadata(home) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return DoctorCheck {
                id: "data_dir",
                status: CheckStatus::Fail,
                summary: "데이터 폴더가 아직 존재하지 않습니다.".to_string(),
                detail: json!({
                    "exists": false,
                    "isDir": false,
                }),
                remediation: Some(
                    "Nara 서버를 한 번 시작해 데이터 폴더를 초기화하거나 --home 경로를 확인하세요."
                        .to_string(),
                ),
            };
        }
        Err(err) => {
            return DoctorCheck {
                id: "data_dir",
                status: CheckStatus::Fail,
                summary: "데이터 폴더 정보를 읽지 못했습니다.".to_string(),
                detail: json!({
                    "error": redact_sensitive_text(&err.to_string()),
                }),
                remediation: Some("폴더 접근 권한을 확인하세요.".to_string()),
            };
        }
    };

    if !dir_meta.is_dir() {
        return DoctorCheck {
            id: "data_dir",
            status: CheckStatus::Fail,
            summary: "지정한 데이터 경로가 폴더가 아닙니다.".to_string(),
            detail: json!({
                "exists": true,
                "isDir": false,
            }),
            remediation: Some("--home에 올바른 데이터 폴더 경로를 지정하세요.".to_string()),
        };
    }

    let lock_state = inspect_lock_readonly(&home.join(DESK_LOCK_FILENAME), timeout).await;
    let token_meta = inspect_secret_metadata_only(&home.join(INSTALL_TOKEN_FILENAME));

    let mut warnings: Vec<String> = Vec::new();
    let mut remediations: Vec<String> = Vec::new();

    if lock_state.stale {
        warnings.push(format!(
            "서버 잠금 파일(PID {})이 종료된 프로세스를 가리키고 있습니다",
            lock_state.pid.unwrap_or(0)
        ));
        remediations.push(
            "서버가 실행 중이 아닌지 확인한 뒤 오래된 desk.server.lock 파일을 정리하세요."
                .to_string(),
        );
    }

    if token_meta.permissive_mode {
        warnings.push("설치 토큰 파일 권한이 지나치게 열려 있습니다".to_string());
        remediations.push(format!(
            "chmod 600 {}",
            redact_sensitive_text(&home.join(INSTALL_TOKEN_FILENAME).display().to_string())
        ));
    }

    let status = if warnings.is_empty() {
        CheckStatus::Ok
    } else {
        CheckStatus::Warn
    };

    let summary = if warnings.is_empty() {
        match (lock_state.exists, lock_state.alive, lock_state.pid) {
            (true, true, Some(pid)) => {
                format!("데이터 폴더가 정상이며 서버 잠금(PID {pid})이 활성 상태입니다.")
            }
            _ => "데이터 폴더와 잠금 상태가 정상입니다.".to_string(),
        }
    } else {
        format!("{}.", warnings.join("; "))
    };

    DoctorCheck {
        id: "data_dir",
        status,
        summary,
        detail: json!({
            "exists": true,
            "isDir": true,
            "lockFileExists": lock_state.exists,
            "lockPid": lock_state.pid,
            "lockPidAlive": lock_state.alive,
            "staleLock": lock_state.stale,
            "installFilePresent": token_meta.exists,
            "installFileModeOctal": token_meta.mode_octal,
            "installFilePermissive": token_meta.permissive_mode,
        }),
        remediation: if remediations.is_empty() {
            None
        } else {
            Some(remediations.join(" / "))
        },
    }
}

struct LockInspection {
    exists: bool,
    pid: Option<u32>,
    alive: bool,
    stale: bool,
}

async fn inspect_lock_readonly(lock_path: &Path, timeout: Duration) -> LockInspection {
    let meta = match fs::symlink_metadata(lock_path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => meta,
        _ => {
            return LockInspection {
                exists: false,
                pid: None,
                alive: false,
                stale: false,
            };
        }
    };

    if meta.len() > MAX_LOCK_FILE_BYTES {
        return LockInspection {
            exists: true,
            pid: None,
            alive: false,
            stale: true,
        };
    }

    let mut raw = String::new();
    let Ok(file) = fs::File::open(lock_path) else {
        return LockInspection {
            exists: true,
            pid: None,
            alive: false,
            stale: false,
        };
    };
    if file
        .take(MAX_LOCK_FILE_BYTES)
        .read_to_string(&mut raw)
        .is_err()
    {
        return LockInspection {
            exists: true,
            pid: None,
            alive: false,
            stale: false,
        };
    }

    let pid = parse_lock_pid(&raw);
    match pid {
        Some(pid) => {
            let alive = is_pid_alive_bounded(pid, timeout).await;
            LockInspection {
                exists: true,
                pid: Some(pid),
                alive,
                stale: !alive,
            }
        }
        None => LockInspection {
            exists: true,
            pid: None,
            alive: false,
            stale: true,
        },
    }
}

#[cfg(unix)]
async fn is_pid_alive_bounded(pid: u32, timeout: Duration) -> bool {
    let pid_arg = pid.to_string();
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        let mut cmd = TokioCommand::new(kill_bin);
        cmd.args(["-0", &pid_arg])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        match tokio::time::timeout(timeout, cmd.output()).await {
            Ok(Ok(out)) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                return interpret_kill_probe(out.status.success(), &stderr);
            }
            Ok(Err(err)) if err.kind() == io::ErrorKind::NotFound => continue,
            _ => return true,
        }
    }
    true
}

#[cfg(not(unix))]
async fn is_pid_alive_bounded(pid: u32, _timeout: Duration) -> bool {
    af_desk_server::lock::is_pid_alive(pid)
}

fn parse_lock_pid(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('0')
        || !trimmed.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let pid = trimmed.parse::<u32>().ok()?;
    if pid == 0 || pid > i32::MAX as u32 {
        return None;
    }
    Some(pid)
}

struct SecretFileMetadata {
    exists: bool,
    mode_octal: Option<String>,
    permissive_mode: bool,
}

fn inspect_secret_metadata_only(path: &Path) -> SecretFileMetadata {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return SecretFileMetadata {
            exists: false,
            mode_octal: None,
            permissive_mode: false,
        };
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        SecretFileMetadata {
            exists: true,
            mode_octal: Some(format!("{mode:04o}")),
            permissive_mode: (mode & 0o077) != 0,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        SecretFileMetadata {
            exists: true,
            mode_octal: None,
            permissive_mode: false,
        }
    }
}

fn evaluate_db_probe(report: &DbProbeReport) -> DoctorCheck {
    let detail = serde_json::to_value(report).unwrap_or_else(|_| json!({}));

    if !report.exists {
        return DoctorCheck {
            id: "db_readonly",
            status: CheckStatus::Fail,
            summary: "데이터베이스 파일(agentflow.db)을 찾지 못했습니다.".to_string(),
            detail,
            remediation: Some(
                "데이터 폴더 경로(--home)를 확인하거나 Nara 서버를 시작해 데이터베이스를 생성하세요."
                    .to_string(),
            ),
        };
    }

    if !report.readable || !report.quick_check_ok || report.error.is_some() {
        return DoctorCheck {
            id: "db_readonly",
            status: CheckStatus::Fail,
            summary: "데이터베이스 무결성 검사에 실패했거나 읽기 전용으로 열 수 없습니다."
                .to_string(),
            detail,
            remediation: Some(
                "데이터베이스 백업에서 복구하거나 sqlite3로 손상 여부를 점검하세요.".to_string(),
            ),
        };
    }

    if !report.migrations_table_present {
        return DoctorCheck {
            id: "db_readonly",
            status: CheckStatus::Fail,
            summary: "데이터베이스에 스키마 마이그레이션 이력이 없습니다.".to_string(),
            detail,
            remediation: Some(
                "Nara 서버를 정상 기동해 스키마 마이그레이션을 적용하세요.".to_string(),
            ),
        };
    }

    if report.expected_migrations.is_none() {
        return DoctorCheck {
            id: "db_readonly",
            status: CheckStatus::Warn,
            summary: "마이그레이션 폴더를 찾지 못해 스키마 최신 여부를 대조하지 못했습니다."
                .to_string(),
            detail,
            remediation: Some(
                "--migrations-dir 또는 AFDESK_MIGRATIONS_DIR로 마이그레이션 폴더를 지정하세요."
                    .to_string(),
            ),
        };
    }

    if !report.unknown_migrations.is_empty() {
        return DoctorCheck {
            id: "db_readonly",
            status: CheckStatus::Fail,
            summary: format!(
                "이 버전이 모르는 스키마 마이그레이션이 있어 Nara 서버가 시작을 거부합니다: {}",
                report.unknown_migrations.join(", ")
            ),
            detail,
            remediation: Some(
                "데이터베이스를 만든 더 새 버전의 Nara를 다시 설치하거나 이 버전에서 만든 백업을 복원하세요."
                    .to_string(),
            ),
        };
    }

    if !report.missing_migrations.is_empty() {
        return DoctorCheck {
            id: "db_readonly",
            status: CheckStatus::Warn,
            summary: format!(
                "미적용 스키마 마이그레이션 {}건이 있습니다.",
                report.missing_migrations.len()
            ),
            detail,
            remediation: Some("Nara 서버를 재시작해 최신 스키마를 반영하세요.".to_string()),
        };
    }

    if report.tables.open_bot_messages > 0 {
        return DoctorCheck {
            id: "db_readonly",
            status: CheckStatus::Warn,
            summary: format!(
                "데이터베이스 무결성은 정상이지만 완료되지 않은 봇 응답 {}건이 남아 있습니다.",
                report.tables.open_bot_messages
            ),
            detail,
            remediation: Some(
                "진행 중인 봇 작업이 없다면 서버 재시작 복구 경로를 확인하세요.".to_string(),
            ),
        };
    }

    DoctorCheck {
        id: "db_readonly",
        status: CheckStatus::Ok,
        summary: format!(
            "데이터베이스 무결성과 스키마가 정상입니다 (마이그레이션 {}건, 봇 {}개, 대화 {}개).",
            report.applied_migrations, report.tables.bots, report.tables.conversations
        ),
        detail,
        remediation: None,
    }
}

fn check_disk_headroom(home: &Path, cached_free_bytes: Option<u64>) -> DoctorCheck {
    if let Some(available) = cached_free_bytes {
        return evaluate_disk_bytes(available);
    }
    let guard = DiskGuard::new();
    match guard.available_bytes(home) {
        Ok(available) => evaluate_disk_bytes(available),
        Err(err) => DoctorCheck {
            id: "disk_headroom",
            status: CheckStatus::Warn,
            summary: "디스크 여유 공간을 확인하지 못했습니다.".to_string(),
            detail: json!({
                "minRequiredBytes": MIN_FREE_DISK_BYTES,
                "error": redact_sensitive_text(&err),
            }),
            remediation: Some("df -h 명령으로 디스크 여유 공간을 직접 확인하세요.".to_string()),
        },
    }
}

fn evaluate_disk_bytes(available_bytes: u64) -> DoctorCheck {
    let avail_mib = available_bytes / (1024 * 1024);
    let min_mib = MIN_FREE_DISK_BYTES / (1024 * 1024);
    let detail = json!({
        "availableBytes": available_bytes,
        "availableMiB": avail_mib,
        "minRequiredBytes": MIN_FREE_DISK_BYTES,
        "minRequiredMiB": min_mib,
    });

    if available_bytes < MIN_FREE_DISK_BYTES {
        DoctorCheck {
            id: "disk_headroom",
            status: CheckStatus::Fail,
            summary: format!(
                "디스크 여유 공간이 부족합니다 (현재 {avail_mib} MiB, 최소 {min_mib} MiB 필요)."
            ),
            detail,
            remediation: Some(
                "불필요한 로그·캐시·오래된 산출물을 정리해 2 GiB 이상 확보하세요.".to_string(),
            ),
        }
    } else if available_bytes < WARN_FREE_DISK_BYTES {
        DoctorCheck {
            id: "disk_headroom",
            status: CheckStatus::Warn,
            summary: format!("디스크 여유 공간이 다소 적습니다 (현재 {avail_mib} MiB)."),
            detail,
            remediation: Some(
                "안정적인 실행을 위해 여유 공간을 4 GiB 이상 유지하세요.".to_string(),
            ),
        }
    } else {
        DoctorCheck {
            id: "disk_headroom",
            status: CheckStatus::Ok,
            summary: format!("디스크 여유 공간이 충분합니다 (현재 {avail_mib} MiB)."),
            detail,
            remediation: None,
        }
    }
}

fn check_bundled_skills(home: &Path) -> DoctorCheck {
    let sync_state_exists = fs::symlink_metadata(home.join(SKILLS_SYNC_STATE_FILE))
        .map(|m| m.is_file())
        .unwrap_or(false);

    match reviewed_releases() {
        Ok(releases) if !releases.is_empty() => DoctorCheck {
            id: "bundled_skills",
            status: CheckStatus::Ok,
            summary: format!(
                "내장 스킬 {}건의 서명·무결성 검증이 정상입니다.",
                releases.len()
            ),
            detail: json!({
                "verifiedCount": releases.len(),
                "syncStatePresent": sync_state_exists,
            }),
            remediation: None,
        },
        Ok(_) => DoctorCheck {
            id: "bundled_skills",
            status: CheckStatus::Fail,
            summary: "내장 스킬 번들이 비어 있습니다.".to_string(),
            detail: json!({
                "verifiedCount": 0,
                "syncStatePresent": sync_state_exists,
            }),
            remediation: Some("바이너리를 다시 빌드해 내장 스킬 번들을 포함하세요.".to_string()),
        },
        Err(err) => DoctorCheck {
            id: "bundled_skills",
            status: CheckStatus::Fail,
            summary: "내장 스킬 번들 검증에 실패했습니다.".to_string(),
            detail: json!({
                "error": redact_sensitive_text(&err.to_string()),
                "syncStatePresent": sync_state_exists,
            }),
            remediation: Some(
                "skills/skills.lock.json과 번들 무결성을 확인한 뒤 다시 빌드하세요.".to_string(),
            ),
        },
    }
}

fn read_small_json_readonly(path: &Path) -> Option<Result<Value, String>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => meta,
        _ => return None,
    };
    if meta.len() > MAX_JSON_FILE_BYTES {
        return Some(Err("json file exceeds size limit".to_string()));
    }
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) => return Some(Err(redact_sensitive_text(&err.to_string()))),
    };
    match serde_json::from_str::<Value>(&raw) {
        Ok(val) => Some(Ok(val)),
        Err(err) => Some(Err(redact_sensitive_text(&err.to_string()))),
    }
}

#[cfg(feature = "skills-sync")]
fn check_skills_sync(home: &Path) -> DoctorCheck {
    let config_path = home.join(SKILLS_SYNC_CONFIG_FILE);
    let state_path = home.join(SKILLS_SYNC_STATE_FILE);

    let config_res = read_small_json_readonly(&config_path);
    let state_res = read_small_json_readonly(&state_path);

    let mut parse_errors: Vec<String> = Vec::new();
    let config_present = config_res.is_some();
    let state_present = state_res.is_some();

    if let Some(Err(err)) = &config_res {
        parse_errors.push(format!("{SKILLS_SYNC_CONFIG_FILE}: {err}"));
    }
    if let Some(Err(err)) = &state_res {
        parse_errors.push(format!("{SKILLS_SYNC_STATE_FILE}: {err}"));
    }

    let tracked_entries = state_res
        .as_ref()
        .and_then(|res| res.as_ref().ok())
        .and_then(|val| val.get("entries").or_else(|| val.get("targets")))
        .and_then(|v| {
            v.as_object()
                .map(|m| m.len())
                .or_else(|| v.as_array().map(Vec::len))
        });

    if !parse_errors.is_empty() {
        return DoctorCheck {
            id: "skills_sync",
            status: CheckStatus::Warn,
            summary: "스킬 동기화 설정·상태 파일 형식이 손상되었습니다.".to_string(),
            detail: json!({
                "configPresent": config_present,
                "statePresent": state_present,
                "errors": parse_errors,
            }),
            remediation: Some(
                "skills-sync 설정과 상태 파일의 JSON 구문을 점검한 뒤 동기화를 다시 실행하세요."
                    .to_string(),
            ),
        };
    }

    let summary = if state_present {
        "스킬 동기화 상태 파일이 정상입니다.".to_string()
    } else if config_present {
        "스킬 동기화 설정이 존재하며 상태 파일은 아직 생성되지 않았습니다.".to_string()
    } else {
        "스킬 동기화 설정이 비활성 상태이며 내장 번들 기준으로 정상입니다.".to_string()
    };

    DoctorCheck {
        id: "skills_sync",
        status: CheckStatus::Ok,
        summary,
        detail: json!({
            "configPresent": config_present,
            "statePresent": state_present,
            "trackedEntries": tracked_entries,
        }),
        remediation: None,
    }
}

#[cfg(not(feature = "skills-sync"))]
fn check_skills_sync(_home: &Path) -> DoctorCheck {
    DoctorCheck {
        id: "skills_sync",
        status: CheckStatus::Ok,
        summary:
            "스킬 동기화 기능이 기본 빌드에서 비활성화되어 있으며 내장 번들 기준으로 정상입니다."
                .to_string(),
        detail: json!({
            "featureEnabled": false,
        }),
        remediation: None,
    }
}

fn check_provider_clis() -> DoctorCheck {
    let path_var = env::var_os("PATH");
    let mut availability: BTreeMap<&str, bool> = BTreeMap::new();
    let mut provider_found = 0usize;

    for bin in SupportedProvider::ALL.map(|provider| provider.descriptor().binary_name) {
        let present = find_executable_in_path(bin, path_var.as_deref()).is_some();
        if present {
            provider_found += 1;
        }
        availability.insert(bin, present);
    }
    for bin in INFRA_CLIS {
        let present = find_executable_in_path(bin, path_var.as_deref()).is_some();
        availability.insert(bin, present);
    }

    let status = if provider_found > 0 {
        CheckStatus::Ok
    } else {
        CheckStatus::Warn
    };

    let summary = if provider_found > 0 {
        format!(
            "PATH에서 프로바이더 CLI {provider_found}종을 확인했습니다 (실행·인증 파일 읽기 없음)."
        )
    } else {
        let names = SupportedProvider::ALL.map(|provider| provider.descriptor().binary_name);
        format!(
            "PATH에서 프로바이더 CLI({})를 찾지 못했습니다.",
            names.join(", ")
        )
    };

    let remediation = if provider_found > 0 {
        None
    } else {
        Some("사용할 프로바이더 CLI를 설치하고 PATH에 등록하세요.".to_string())
    };

    DoctorCheck {
        id: "provider_clis",
        status,
        summary,
        detail: json!({
            "binaries": availability,
            "providerFoundCount": provider_found,
        }),
        remediation,
    }
}

async fn check_af_cli(timeout: Duration) -> DoctorCheck {
    let path_var = env::var_os("PATH");
    let af_bin = env::var_os("AF_BIN")
        .filter(|val| !val.is_empty())
        .map(PathBuf::from)
        .filter(|path| is_executable_file(path))
        .or_else(|| find_executable_in_path("af", path_var.as_deref()));

    let Some(bin_path) = af_bin else {
        return DoctorCheck {
            id: "af_cli",
            status: CheckStatus::Warn,
            summary: "PATH에서 af CLI를 찾지 못했습니다.".to_string(),
            detail: json!({
                "present": false,
            }),
            remediation: Some("af CLI를 설치하거나 AF_BIN 환경 변수를 설정하세요.".to_string()),
        };
    };

    let mut cmd = TokioCommand::new(&bin_path);
    strip_publish_credential_env(&mut cmd);
    cmd.args(["doctor", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => DoctorCheck {
            id: "af_cli",
            status: CheckStatus::Ok,
            summary: "af doctor 읽기 전용 점검이 정상입니다.".to_string(),
            detail: json!({
                "present": true,
                "exitCode": 0,
            }),
            remediation: None,
        },
        Ok(Ok(out)) => {
            let exit_code = out.status.code().unwrap_or(1);
            let snippet = redact_sensitive_text(
                String::from_utf8_lossy(&out.stderr)
                    .lines()
                    .next()
                    .unwrap_or(""),
            );
            DoctorCheck {
                id: "af_cli",
                status: CheckStatus::Warn,
                summary: format!("af doctor 점검이 비정상 종료했습니다 (종료 코드 {exit_code})."),
                detail: json!({
                    "present": true,
                    "exitCode": exit_code,
                    "stderrSummary": snippet,
                }),
                remediation: Some("af doctor 명령을 직접 실행해 원인을 확인하세요.".to_string()),
            }
        }
        Ok(Err(err)) => DoctorCheck {
            id: "af_cli",
            status: CheckStatus::Warn,
            summary: "af CLI 실행에 실패했습니다.".to_string(),
            detail: json!({
                "present": true,
                "error": redact_sensitive_text(&err.to_string()),
            }),
            remediation: Some("af 바이너리 권한과 설치 상태를 확인하세요.".to_string()),
        },
        Err(_) => DoctorCheck {
            id: "af_cli",
            status: CheckStatus::Warn,
            summary: format!(
                "af doctor 점검이 제한 시간({}ms)을 초과했습니다.",
                timeout.as_millis()
            ),
            detail: json!({
                "present": true,
                "timeoutMs": timeout.as_millis(),
            }),
            remediation: Some("af doctor 응답 지연 원인을 확인하세요.".to_string()),
        },
    }
}

async fn check_tailscale_serve(home: &Path, timeout: Duration) -> DoctorCheck {
    let desired_path = home.join(TAILSCALE_DESIRED_FILE);
    let desired_enabled = read_small_json_readonly(&desired_path)
        .and_then(|res| res.ok())
        .and_then(|val| val.get("enabled").and_then(Value::as_bool))
        .unwrap_or(false);

    let path_var = env::var_os("PATH");
    let Some(ts_bin) = find_executable_in_path("tailscale", path_var.as_deref()) else {
        if desired_enabled {
            return DoctorCheck {
                id: "tailscale_serve",
                status: CheckStatus::Warn,
                summary: "Tailscale Serve 사용 설정이 켜져 있으나 tailscale CLI를 찾지 못했습니다."
                    .to_string(),
                detail: json!({
                    "present": false,
                    "desiredEnabled": true,
                }),
                remediation: Some(
                    "Tailscale CLI를 설치하거나 원격 접속 설정을 점검하세요.".to_string(),
                ),
            };
        }
        return DoctorCheck {
            id: "tailscale_serve",
            status: CheckStatus::Ok,
            summary: "Tailscale CLI가 없으며 Serve 사용 설정도 비활성 상태입니다.".to_string(),
            detail: json!({
                "present": false,
                "desiredEnabled": false,
            }),
            remediation: None,
        };
    };

    let mut cmd = TokioCommand::new(&ts_bin);
    strip_publish_credential_env(&mut cmd);
    cmd.args(["serve", "status", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    match tokio::time::timeout(timeout, cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => {
            let live_active = serde_json::from_slice::<Value>(&out.stdout)
                .ok()
                .and_then(|v| v.as_object().map(|m| !m.is_empty()))
                .unwrap_or(false);
            if desired_enabled && !live_active {
                return DoctorCheck {
                    id: "tailscale_serve",
                    status: CheckStatus::Warn,
                    summary: "Tailscale Serve 설정은 켜져 있으나 활성 라우트가 없습니다."
                        .to_string(),
                    detail: json!({
                        "present": true,
                        "desiredEnabled": true,
                        "liveActive": false,
                    }),
                    remediation: Some(
                        "tailscale serve status로 현재 라우트를 확인하고 필요 시 재활성화하세요."
                            .to_string(),
                    ),
                };
            }
            DoctorCheck {
                id: "tailscale_serve",
                status: CheckStatus::Ok,
                summary: "Tailscale Serve 상태 확인이 정상입니다.".to_string(),
                detail: json!({
                    "present": true,
                    "desiredEnabled": desired_enabled,
                    "liveActive": live_active,
                }),
                remediation: None,
            }
        }
        Ok(Ok(out)) => {
            let exit_code = out.status.code().unwrap_or(1);
            if desired_enabled {
                DoctorCheck {
                    id: "tailscale_serve",
                    status: CheckStatus::Warn,
                    summary: format!(
                        "Tailscale Serve 상태 조회에 실패했습니다 (종료 코드 {exit_code})."
                    ),
                    detail: json!({
                        "present": true,
                        "desiredEnabled": true,
                        "exitCode": exit_code,
                    }),
                    remediation: Some("tailscale status로 연결 상태를 확인하세요.".to_string()),
                }
            } else {
                DoctorCheck {
                    id: "tailscale_serve",
                    status: CheckStatus::Ok,
                    summary: "Tailscale Serve 설정이 비활성 상태입니다.".to_string(),
                    detail: json!({
                        "present": true,
                        "desiredEnabled": false,
                        "exitCode": exit_code,
                    }),
                    remediation: None,
                }
            }
        }
        Ok(Err(err)) => DoctorCheck {
            id: "tailscale_serve",
            status: CheckStatus::Warn,
            summary: "Tailscale CLI 상태 조회를 실행하지 못했습니다.".to_string(),
            detail: json!({
                "present": true,
                "desiredEnabled": desired_enabled,
                "error": redact_sensitive_text(&err.to_string()),
            }),
            remediation: Some("Tailscale 설치 상태를 확인하세요.".to_string()),
        },
        Err(_) => DoctorCheck {
            id: "tailscale_serve",
            status: CheckStatus::Warn,
            summary: format!(
                "Tailscale Serve 상태 조회가 제한 시간({}ms)을 초과했습니다.",
                timeout.as_millis()
            ),
            detail: json!({
                "present": true,
                "desiredEnabled": desired_enabled,
                "timeoutMs": timeout.as_millis(),
            }),
            remediation: Some("Tailscale 데몬 응답 상태를 확인하세요.".to_string()),
        },
    }
}

async fn check_qa_browser_cdp(timeout: Duration) -> DoctorCheck {
    let browser_present = detect_browser_binary_readonly();
    let configured_cdp = env::var("AFDESK_QA_CDP_URL")
        .or_else(|_| env::var("CHROME_CDP_URL"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let Some(raw_url) = configured_cdp {
        let Some(target) = parse_loopback_url(&raw_url) else {
            return DoctorCheck {
                id: "qa_browser_cdp",
                status: CheckStatus::Warn,
                summary: "QA 브라우저 CDP 주소가 루프백 형식이 아닙니다.".to_string(),
                detail: json!({
                    "browserBinaryPresent": browser_present,
                    "cdpConfigured": true,
                    "cdpReachable": false,
                }),
                remediation: Some(
                    "AFDESK_QA_CDP_URL에 http://127.0.0.1:<포트> 형식의 루프백 주소를 지정하세요."
                        .to_string(),
                ),
            };
        };

        return match tokio::time::timeout(timeout, probe_loopback_json(&target, "/json/version"))
            .await
        {
            Ok(Ok(outcome)) if outcome.status_code == 200 => DoctorCheck {
                id: "qa_browser_cdp",
                status: CheckStatus::Ok,
                summary: format!("QA 브라우저 CDP({})가 정상 응답합니다.", target.origin),
                detail: json!({
                    "browserBinaryPresent": browser_present,
                    "cdpConfigured": true,
                    "cdpReachable": true,
                    "cdpOrigin": target.origin,
                }),
                remediation: None,
            },
            Ok(Ok(outcome)) => DoctorCheck {
                id: "qa_browser_cdp",
                status: CheckStatus::Warn,
                summary: format!(
                    "QA 브라우저 CDP({}) 응답이 비정상입니다 (HTTP {}).",
                    target.origin, outcome.status_code
                ),
                detail: json!({
                    "browserBinaryPresent": browser_present,
                    "cdpConfigured": true,
                    "cdpReachable": false,
                    "httpStatus": outcome.status_code,
                }),
                remediation: Some("QA 브라우저 디버깅 포트가 열려 있는지 확인하세요.".to_string()),
            },
            Ok(Err(err)) => DoctorCheck {
                id: "qa_browser_cdp",
                status: CheckStatus::Warn,
                summary: format!("QA 브라우저 CDP({})에 연결하지 못했습니다.", target.origin),
                detail: json!({
                    "browserBinaryPresent": browser_present,
                    "cdpConfigured": true,
                    "cdpReachable": false,
                    "error": redact_sensitive_text(&err),
                }),
                remediation: Some("QA 브라우저 CDP 디버깅 세션을 확인하세요.".to_string()),
            },
            Err(_) => DoctorCheck {
                id: "qa_browser_cdp",
                status: CheckStatus::Warn,
                summary: format!(
                    "QA 브라우저 CDP({}) 응답이 제한 시간({}ms)을 초과했습니다.",
                    target.origin,
                    timeout.as_millis()
                ),
                detail: json!({
                    "browserBinaryPresent": browser_present,
                    "cdpConfigured": true,
                    "cdpReachable": false,
                    "timeoutMs": timeout.as_millis(),
                }),
                remediation: Some("QA 브라우저 프로세스 상태를 확인하세요.".to_string()),
            },
        };
    }

    if browser_present {
        DoctorCheck {
            id: "qa_browser_cdp",
            status: CheckStatus::Ok,
            summary: "QA용 Chromium 계열 브라우저 실행 파일을 확인했습니다.".to_string(),
            detail: json!({
                "browserBinaryPresent": true,
                "cdpConfigured": false,
                "cdpReachable": false,
            }),
            remediation: None,
        }
    } else {
        DoctorCheck {
            id: "qa_browser_cdp",
            status: CheckStatus::Warn,
            summary: "QA용 Chromium 계열 브라우저를 찾지 못했습니다.".to_string(),
            detail: json!({
                "browserBinaryPresent": false,
                "cdpConfigured": false,
                "cdpReachable": false,
            }),
            remediation: Some(
                "웹 QA 브라우저 기능을 쓰려면 Chrome 또는 Chromium을 설치하세요.".to_string(),
            ),
        }
    }
}

fn detect_browser_binary_readonly() -> bool {
    if let Ok(explicit) = env::var("AFDESK_QA_BROWSER_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() && is_executable_file(Path::new(trimmed)) {
            return true;
        }
    }
    let path_var = env::var_os("PATH");
    for name in [
        "google-chrome",
        "chromium",
        "chromium-browser",
        "brave-browser",
    ] {
        if find_executable_in_path(name, path_var.as_deref()).is_some() {
            return true;
        }
    }
    for fixed in [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
    ] {
        if is_executable_file(Path::new(fixed)) {
            return true;
        }
    }
    false
}

fn find_executable_in_path(
    binary_name: &str,
    path_var: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let path_val = path_var?;
    for dir in env::split_paths(path_val) {
        let candidate = dir.join(binary_name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

async fn check_server_health(target: &LoopbackTarget, timeout: Duration) -> DoctorCheck {
    match tokio::time::timeout(timeout, probe_loopback_json(target, "/api/health")).await {
        Ok(Ok(parsed)) => evaluate_health_payload(target, parsed),
        Ok(Err(err)) => DoctorCheck {
            id: "server_health",
            status: CheckStatus::Fail,
            summary: format!("서버 상태 확인({})에 실패했습니다.", target.origin),
            detail: json!({
                "url": format!("{}/api/health", target.origin),
                "error": redact_sensitive_text(&err),
            }),
            remediation: Some(
                "Nara 서버가 지정한 포트에서 실행 중인지 확인하거나 오프라인 점검 시 --no-server를 사용하세요."
                    .to_string(),
            ),
        },
        Err(_) => DoctorCheck {
            id: "server_health",
            status: CheckStatus::Fail,
            summary: format!(
                "서버 상태 확인({})이 제한 시간({}ms)을 초과했습니다.",
                target.origin,
                timeout.as_millis()
            ),
            detail: json!({
                "url": format!("{}/api/health", target.origin),
                "timeoutMs": timeout.as_millis(),
            }),
            remediation: Some(
                "서버 응답 지연 원인을 확인하거나 --timeout-ms를 늘려 점검하세요.".to_string(),
            ),
        },
    }
}

struct HealthHttpOutcome {
    status_code: u16,
    body: Value,
}

async fn probe_loopback_json(
    target: &LoopbackTarget,
    path: &str,
) -> Result<HealthHttpOutcome, String> {
    let stream = TcpStream::connect(&target.connect_addr)
        .await
        .map_err(|err| format!("connect failed: {err}"))?;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = http1::handshake(io)
        .await
        .map_err(|err| format!("http handshake failed: {err}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let req = Request::builder()
        .method("GET")
        .uri(path)
        .header("host", &target.host_header)
        .header("accept", "application/json")
        .header("connection", "close")
        .body(Empty::<Bytes>::new())
        .map_err(|err| format!("request build failed: {err}"))?;

    let resp = sender
        .send_request(req)
        .await
        .map_err(|err| format!("http request failed: {err}"))?;
    let status_code = resp.status().as_u16();
    let mut body_stream = resp.into_body();
    let mut buf: Vec<u8> = Vec::new();
    while let Some(frame_res) = body_stream.frame().await {
        let frame = frame_res.map_err(|err| format!("body read failed: {err}"))?;
        if let Some(chunk) = frame.data_ref() {
            if buf.len().saturating_add(chunk.len()) > MAX_HEALTH_BODY_BYTES {
                return Err("response body exceeds limit".to_string());
            }
            buf.extend_from_slice(chunk);
        }
    }
    let body: Value =
        serde_json::from_slice(&buf).map_err(|err| format!("invalid json response: {err}"))?;
    Ok(HealthHttpOutcome { status_code, body })
}

fn evaluate_health_payload(target: &LoopbackTarget, outcome: HealthHttpOutcome) -> DoctorCheck {
    let ok = outcome
        .body
        .get("ok")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let version = outcome
        .body
        .get("version")
        .and_then(Value::as_str)
        .map(redact_sensitive_text);
    let instance_id = outcome
        .body
        .get("instance_id")
        .or_else(|| outcome.body.get("instanceId"))
        .and_then(Value::as_str)
        .map(redact_sensitive_text);
    let host_mode = outcome
        .body
        .get("host_mode")
        .or_else(|| outcome.body.get("hostMode"))
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let detail = json!({
        "url": format!("{}/api/health", target.origin),
        "httpStatus": outcome.status_code,
        "ok": ok,
        "version": version,
        "instanceId": instance_id,
        "hostMode": host_mode,
    });

    if outcome.status_code != 200 || !ok {
        return DoctorCheck {
            id: "server_health",
            status: CheckStatus::Fail,
            summary: format!(
                "서버 상태 응답이 비정상입니다 (HTTP {}).",
                outcome.status_code
            ),
            detail,
            remediation: Some("서버 로그를 확인한 뒤 상태를 점검하세요.".to_string()),
        };
    }

    match host_mode.as_deref() {
        Some("boot-hold") => DoctorCheck {
            id: "server_health",
            status: CheckStatus::Fail,
            summary: "서버가 대기 모드(boot-hold)로 실행 중이어서 새 작업을 시작할 수 없습니다."
                .to_string(),
            detail,
            remediation: Some(
                "af-desk-host host resume 명령으로 정상 모드로 전환하세요.".to_string(),
            ),
        },
        Some("quarantine") | Some("adopting") => DoctorCheck {
            id: "server_health",
            status: CheckStatus::Fail,
            summary: format!(
                "서버가 제한 모드({}) 상태입니다.",
                host_mode.as_deref().unwrap_or("unknown")
            ),
            detail,
            remediation: Some(
                "af-desk-host host status로 호스트 복구 상태를 확인하세요.".to_string(),
            ),
        },
        _ => DoctorCheck {
            id: "server_health",
            status: CheckStatus::Ok,
            summary: format!(
                "서버가 정상 응답합니다 ({}, 버전 {}).",
                target.origin,
                version.as_deref().unwrap_or("알 수 없음")
            ),
            detail,
            remediation: None,
        },
    }
}

fn render_korean_summary(report: &DoctorReport) -> String {
    let mut lines = Vec::new();
    let overall_label = match report.overall_status {
        OverallStatus::Ok => "정상",
        OverallStatus::Warn => "주의",
        OverallStatus::Fail => "실패",
    };
    let drivable_label = if report.drivable { "가능" } else { "불가" };
    lines.push(format!(
        "Nara 진단 결과: {overall_label} · 실행 가능: {drivable_label} ({}ms)",
        report.elapsed_ms
    ));
    lines.push(format!("데이터 폴더: {}", report.home));
    if let Some(url) = &report.url {
        lines.push(format!("대상 서버: {url}"));
    }
    for check in &report.checks {
        let badge = match check.status {
            CheckStatus::Ok => "정상",
            CheckStatus::Warn => "주의",
            CheckStatus::Fail => "실패",
            CheckStatus::Skip => "건너뜀",
        };
        lines.push(format!("- [{badge}] {}: {}", check.id, check.summary));
        if let Some(remediation) = &check.remediation {
            lines.push(format!("  조치: {remediation}"));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_headroom_enforces_2gib_threshold() {
        let low = evaluate_disk_bytes(MIN_FREE_DISK_BYTES - 1);
        assert_eq!(low.status, CheckStatus::Fail);
        assert!(low.remediation.is_some());

        let warn = evaluate_disk_bytes(MIN_FREE_DISK_BYTES);
        assert_eq!(warn.status, CheckStatus::Warn);

        let ok = evaluate_disk_bytes(WARN_FREE_DISK_BYTES);
        assert_eq!(ok.status, CheckStatus::Ok);
        assert!(ok.remediation.is_none());
    }

    #[test]
    fn parse_loopback_url_rejects_remote_hosts() {
        assert!(parse_loopback_url("http://127.0.0.1:4317").is_some());
        assert!(parse_loopback_url("http://localhost:4317").is_some());
        assert!(parse_loopback_url("http://[::1]:4317").is_some());
        assert!(parse_loopback_url("https://127.0.0.1:4317").is_none());
        assert!(parse_loopback_url("http://10.0.0.5:4317").is_none());
        assert!(parse_loopback_url("http://example.com:4317").is_none());
        assert!(parse_loopback_url("http://user:pass@127.0.0.1:4317").is_none());
    }

    #[test]
    fn default_args_target_loopback_4317_and_skip_marks_warn() {
        let opts = parse_args(&[]).expect("default args");
        assert_eq!(
            opts.url.as_ref().map(|u| u.origin.as_str()),
            Some("http://127.0.0.1:4317")
        );

        let skip_only = vec![DoctorCheck {
            id: "server_health",
            status: CheckStatus::Skip,
            summary: "skip".to_string(),
            detail: json!({}),
            remediation: None,
        }];
        assert_eq!(compute_overall_status(&skip_only), OverallStatus::Warn);
        assert!(!compute_drivable(&skip_only));
    }
}
