#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use af_desk_db::doctor_probe::{DbProbeReport, probe_readonly};
use af_desk_server::config::{
    AFDESK_HOME_ENV_VAR, CODEDEN_HOME_ENV_VAR, resolve_user_home_resolution, trim_ecma_whitespace,
};
use af_desk_server::disk_guard::{DiskGuard, MIN_FREE_DISK_BYTES};
use af_desk_server::lock::is_pid_alive;
use af_redact::redact_sensitive_text;
use af_skill_bundle::registry::reviewed_releases;
use bytes::Bytes;
use http::Request;
use http_body_util::{BodyExt, Empty};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const SCHEMA_VERSION: &str = "desk-doctor/1";
const DEFAULT_TIMEOUT_MS: u64 = 800;
const MIN_TIMEOUT_MS: u64 = 50;
const MAX_TIMEOUT_MS: u64 = 30_000;
const WARN_FREE_DISK_BYTES: u64 = MIN_FREE_DISK_BYTES * 2;
const MAX_LOCK_FILE_BYTES: u64 = 64;
const MAX_HEALTH_BODY_BYTES: usize = 64 * 1024;
const PROVIDER_CLIS: [&str; 3] = ["claude", "codex", "agy"];
const INFRA_CLIS: [&str; 1] = ["tailscale"];
const AGENTFLOW_DB_FILENAME: &str = "agentflow.db";
const DESK_LOCK_FILENAME: &str = "desk.server.lock";
const INSTALL_TOKEN_FILENAME: &str = "install-token";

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
            "{\"schemaVersion\":\"desk-doctor/1\",\"overallStatus\":\"fail\"}".to_string()
        })
    } else {
        render_korean_summary(&report)
    };
    let _ = writeln!(io::stdout(), "{output}");
    ExitCode::from(report.exit_code)
}

fn usage_text() -> &'static str {
    "사용법: desk-doctor [--home <경로>] [--url <루프백_URL> | --port <포트>] [--timeout-ms <밀리초>] [--migrations-dir <경로>] [--json] [--strict] [--help]"
}

fn parse_args(args: &[String]) -> Result<CliOptions, String> {
    let mut home: Option<PathBuf> = None;
    let mut migrations_dir: Option<PathBuf> = None;
    let mut raw_url: Option<String> = None;
    let mut raw_port: Option<u16> = None;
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
            "--home" => {
                let value = take_flag_value(args, &mut idx, "--home")?;
                home = Some(PathBuf::from(value));
            }
            "--migrations-dir" => {
                let value = take_flag_value(args, &mut idx, "--migrations-dir")?;
                migrations_dir = Some(PathBuf::from(value));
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

    let url = if let Some(candidate) = raw_url {
        Some(parse_loopback_url(&candidate).ok_or_else(|| {
            format!(
                "--url은 http 루프백 주소(127.0.0.1, localhost, [::1])만 허용합니다: {candidate}"
            )
        })?)
    } else if let Some(port) = raw_port {
        parse_loopback_url(&format!("http://127.0.0.1:{port}"))
    } else {
        None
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
    let home = resolve_home_dir(opts.home.as_deref());
    let db_path = home.join(AGENTFLOW_DB_FILENAME);

    let data_dir_check = check_data_dir(&home);
    let db_report = probe_readonly(&db_path, opts.migrations_dir.as_deref());
    let db_check = evaluate_db_probe(&db_report);
    let disk_check = check_disk_headroom(&home);
    let skills_check = check_bundled_skills(&home);
    let cli_check = check_provider_clis();
    let health_check = match &opts.url {
        Some(target) => check_server_health(target, Duration::from_millis(opts.timeout_ms)).await,
        None => DoctorCheck {
            id: "server_health",
            status: CheckStatus::Skip,
            summary: "서버 주소를 지정하지 않아 실시간 상태 확인을 건너뛰었습니다.".to_string(),
            detail: json!({ "skipped": true }),
            remediation: None,
        },
    };

    let checks = vec![
        data_dir_check,
        db_check,
        disk_check,
        skills_check,
        cli_check,
        health_check,
    ];

    let overall_status = compute_overall_status(&checks);
    let exit_code = compute_exit_code(overall_status, opts.strict);
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    DoctorReport {
        schema_version: SCHEMA_VERSION,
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
    } else if checks.iter().any(|c| c.status == CheckStatus::Warn) {
        OverallStatus::Warn
    } else {
        OverallStatus::Ok
    }
}

fn compute_exit_code(overall: OverallStatus, strict: bool) -> u8 {
    match overall {
        OverallStatus::Fail => 1,
        OverallStatus::Warn if strict => 1,
        OverallStatus::Ok | OverallStatus::Warn => 0,
    }
}

fn check_data_dir(home: &Path) -> DoctorCheck {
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
                    "Desk 서버를 한 번 시작해 데이터 폴더를 초기화하거나 --home 경로를 확인하세요."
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

    let lock_state = inspect_lock_readonly(&home.join(DESK_LOCK_FILENAME));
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

fn inspect_lock_readonly(lock_path: &Path) -> LockInspection {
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
            let alive = is_pid_alive(pid);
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
                "데이터 폴더 경로(--home)를 확인하거나 Desk 서버를 시작해 데이터베이스를 생성하세요."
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
                "Desk 서버를 정상 기동해 스키마 마이그레이션을 적용하세요.".to_string(),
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
            remediation: Some("Desk 서버를 재시작해 최신 스키마를 반영하세요.".to_string()),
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

fn check_disk_headroom(home: &Path) -> DoctorCheck {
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
    let sync_state_exists = fs::symlink_metadata(home.join("skills-sync-state.json"))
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

fn check_provider_clis() -> DoctorCheck {
    let path_var = env::var_os("PATH");
    let mut availability: BTreeMap<&str, bool> = BTreeMap::new();
    let mut provider_found = 0usize;

    for bin in PROVIDER_CLIS {
        let present = find_executable_in_path(bin, path_var.as_deref());
        if present {
            provider_found += 1;
        }
        availability.insert(bin, present);
    }
    for bin in INFRA_CLIS {
        let present = find_executable_in_path(bin, path_var.as_deref());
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
        "PATH에서 프로바이더 CLI(claude, codex, agy)를 찾지 못했습니다.".to_string()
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

fn find_executable_in_path(binary_name: &str, path_var: Option<&std::ffi::OsStr>) -> bool {
    let Some(path_val) = path_var else {
        return false;
    };
    for dir in env::split_paths(path_val) {
        let candidate = dir.join(binary_name);
        if is_executable_file(&candidate) {
            return true;
        }
    }
    false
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
    match tokio::time::timeout(timeout, probe_health_http(target)).await {
        Ok(Ok(parsed)) => evaluate_health_payload(target, parsed),
        Ok(Err(err)) => DoctorCheck {
            id: "server_health",
            status: CheckStatus::Fail,
            summary: format!("서버 상태 확인({})에 실패했습니다.", target.origin),
            detail: json!({
                "url": format!("{}/api/health", target.origin),
                "error": redact_sensitive_text(&err),
            }),
            remediation: Some("Desk 서버가 지정한 포트에서 실행 중인지 확인하세요.".to_string()),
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

async fn probe_health_http(target: &LoopbackTarget) -> Result<HealthHttpOutcome, String> {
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
        .uri("/api/health")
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
    let collected = resp
        .into_body()
        .collect()
        .await
        .map_err(|err| format!("body read failed: {err}"))?
        .to_bytes();
    if collected.len() > MAX_HEALTH_BODY_BYTES {
        return Err("health response body exceeds limit".to_string());
    }
    let body: Value =
        serde_json::from_slice(&collected).map_err(|err| format!("invalid health json: {err}"))?;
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
            status: CheckStatus::Warn,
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
    lines.push(format!(
        "Desk 진단 결과: {overall_label} ({}ms)",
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
}
