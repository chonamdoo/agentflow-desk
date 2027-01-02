use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use af_desk_db::rusqlite::backup::Backup;
use af_desk_db::rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use chrono::Utc;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::config::{
    AFDESK_HOME_ENV_VAR, CODEDEN_HOME_ENV_VAR, LOCK_HOME_ENV_VAR, resolve_user_home_resolution,
    trim_ecma_whitespace,
};
use crate::lock::DeskServerLock;
use crate::session_runner::{redact_tool_record_text, redact_tool_record_value};

const SUBCOMMAND: &str = "scrub-approval-secrets";
const AGENTFLOW_DB_FILENAME: &str = "agentflow.db";
const APPROVAL_EVENT_TYPES: &[&str] = &[
    "session.tool_approval.requested",
    "session.tool_approval.resolved",
    "session.needs_input",
];
const EXISTING_BACKUPS_WARNING: &str = "주의: 예전에 만든 DB 백업 파일과 --apply로 방금 만든 정리 전 백업 파일에는 토큰·비밀 원문이 남아 있을 수 있습니다. 이 명령은 기존 백업과 새 백업을 삭제하지 않습니다.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScrubMode {
    DryRun,
    Apply {
        backup_path: Option<PathBuf>,
        lock_home: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrubReportMode {
    DryRun,
    Apply,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Run(ScrubOptions),
    Help,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrubOptions {
    pub mode: ScrubMode,
    pub db_path: PathBuf,
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrubReport {
    pub mode: ScrubReportMode,
    pub db_path: String,
    pub backup_path: Option<String>,
    pub approvals_table_present: bool,
    pub approvals_scanned: usize,
    pub approvals_changed: usize,
    pub events_scanned: usize,
    pub events_changed: usize,
    pub events_skipped_invalid_json: usize,
    pub existing_backups_warning: &'static str,
}

#[derive(Debug)]
struct ApprovalRowUpdate {
    approval_id: String,
    new_tool_name: String,
    new_tool_input_json: String,
    new_security_warning: Option<String>,
}

#[derive(Debug)]
struct EventRowUpdate {
    seq: i64,
    new_payload: String,
}

enum EventScrubOutcome {
    Unchanged,
    Updated(String),
    SkippedInvalidJson,
}

pub fn cli_entry() -> Option<ExitCode> {
    let mut args = std::env::args();
    let _program = args.next();
    let first = args.next()?;
    if first != SUBCOMMAND {
        return None;
    }
    let rest: Vec<String> = args.collect();
    Some(run_cli(&rest))
}

fn run_cli(args: &[String]) -> ExitCode {
    let action = match parse_args(args) {
        Ok(action) => action,
        Err(err) => {
            let _ = writeln!(io::stderr(), "af-desk-server {SUBCOMMAND}: {err}");
            let _ = writeln!(io::stderr(), "{}", usage_text());
            return ExitCode::from(2);
        }
    };
    let opts = match action {
        CliAction::Help => {
            let _ = writeln!(io::stdout(), "{}", usage_text());
            return ExitCode::SUCCESS;
        }
        CliAction::Run(opts) => opts,
    };
    match execute_scrub(&opts) {
        Ok(report) => {
            if opts.json {
                match serde_json::to_string_pretty(&report) {
                    Ok(text) => {
                        let _ = writeln!(io::stdout(), "{text}");
                    }
                    Err(err) => {
                        let _ = writeln!(io::stderr(), "af-desk-server {SUBCOMMAND}: {err}");
                        return ExitCode::from(1);
                    }
                }
            } else {
                let _ = write!(io::stdout(), "{}", format_human_report(&report));
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            let _ = writeln!(io::stderr(), "af-desk-server {SUBCOMMAND}: {err}");
            ExitCode::from(1)
        }
    }
}

fn usage_text() -> String {
    format!(
        "사용법: af-desk-server {SUBCOMMAND} [--db <경로> | --home <폴더>] [--dry-run | --apply] [--backup <경로>] [--lock-home <폴더>] [--json]\n\
         \n\
         옵션:\n\
           --db <경로>          정리할 SQLite DB 파일 경로 (생략 시 AFDESK_HOME/agentflow.db)\n\
           --home <폴더>        데이터 폴더 경로 (<폴더>/agentflow.db 사용)\n\
           --dry-run            바뀔 건수만 미리 보기 (기본값, DB 수정 없음)\n\
           --apply              배타 잠금 확보·백업 후 단일 트랜잭션·체크포인트·VACUUM 적용\n\
           --backup <경로>      --apply 시 새 백업 파일 경로 (--apply 전용)\n\
           --lock-home <폴더>   --apply 시 별도 서버 잠금 폴더 (생략 시 AFDESK_LOCK_HOME 또는 DB 폴더)\n\
           --json               결과를 JSON으로 출력\n\
           -h, --help           도움말 출력"
    )
}

fn format_human_report(report: &ScrubReport) -> String {
    let mut out = String::new();
    match report.mode {
        ScrubReportMode::DryRun => {
            out.push_str("[미리 보기] DB는 수정하지 않았습니다.\n");
        }
        ScrubReportMode::Apply => {
            out.push_str("[적용 완료] 단일 트랜잭션·체크포인트·VACUUM으로 가리기를 마쳤습니다.\n");
        }
    }
    out.push_str(&format!("DB: {}\n", report.db_path));
    if let Some(backup) = &report.backup_path {
        out.push_str(&format!(
            "새 백업(정리 전 원문 스냅샷, 삭제하지 않음): {backup}\n"
        ));
    }
    out.push_str(&format!(
        "session_tool_approvals: 검사 {}건 / 변경{} {}건\n",
        report.approvals_scanned,
        if report.mode == ScrubReportMode::DryRun {
            " 예정"
        } else {
            ""
        },
        report.approvals_changed
    ));
    out.push_str(&format!(
        "events: 검사 {}건 / 변경{} {}건 / JSON 파싱 실패로 건너뜀 {}건\n",
        report.events_scanned,
        if report.mode == ScrubReportMode::DryRun {
            " 예정"
        } else {
            ""
        },
        report.events_changed,
        report.events_skipped_invalid_json
    ));
    let total = report.approvals_changed + report.events_changed;
    out.push_str(&format!(
        "합계: {} {}건\n",
        if report.mode == ScrubReportMode::DryRun {
            "변경 예정"
        } else {
            "변경 완료"
        },
        total
    ));
    if report.mode == ScrubReportMode::DryRun && total > 0 {
        out.push_str("실제 적용하려면 --apply 를 붙여 다시 실행하세요.\n");
    }
    out.push_str(report.existing_backups_warning);
    out.push('\n');
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParsedFlagMode {
    DryRun,
    Apply,
}

pub fn parse_args(args: &[String]) -> Result<CliAction, String> {
    let mut mode: Option<ParsedFlagMode> = None;
    let mut db_arg: Option<PathBuf> = None;
    let mut home_arg: Option<PathBuf> = None;
    let mut backup_path: Option<PathBuf> = None;
    let mut lock_home: Option<PathBuf> = None;
    let mut json = false;
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--dry-run" => {
                if mode == Some(ParsedFlagMode::Apply) {
                    return Err("--dry-run 과 --apply 는 함께 쓸 수 없습니다".to_string());
                }
                mode = Some(ParsedFlagMode::DryRun);
            }
            "--apply" => {
                if mode == Some(ParsedFlagMode::DryRun) {
                    return Err("--dry-run 과 --apply 는 함께 쓸 수 없습니다".to_string());
                }
                mode = Some(ParsedFlagMode::Apply);
            }
            "--json" => json = true,
            "--db" => {
                i += 1;
                let value = args
                    .get(i)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "--db 값이 필요합니다".to_string())?;
                db_arg = Some(PathBuf::from(value));
            }
            "--home" => {
                i += 1;
                let value = args
                    .get(i)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "--home 값이 필요합니다".to_string())?;
                home_arg = Some(PathBuf::from(value));
            }
            "--backup" => {
                i += 1;
                let value = args
                    .get(i)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "--backup 값이 필요합니다".to_string())?;
                backup_path = Some(PathBuf::from(value));
            }
            "--lock-home" => {
                i += 1;
                let value = args
                    .get(i)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| "--lock-home 값이 필요합니다".to_string())?;
                lock_home = Some(PathBuf::from(value));
            }
            other => {
                return Err(format!("알 수 없는 인자: {other}"));
            }
        }
        i += 1;
    }

    if db_arg.is_some() && home_arg.is_some() {
        return Err("--db 와 --home 은 함께 쓸 수 없습니다".to_string());
    }

    let resolved_mode = match mode.unwrap_or(ParsedFlagMode::DryRun) {
        ParsedFlagMode::DryRun => {
            if backup_path.is_some() {
                return Err("--backup 은 --apply 와 함께만 쓸 수 있습니다".to_string());
            }
            if lock_home.is_some() {
                return Err("--lock-home 은 --apply 와 함께만 쓸 수 있습니다".to_string());
            }
            ScrubMode::DryRun
        }
        ParsedFlagMode::Apply => ScrubMode::Apply {
            backup_path,
            lock_home,
        },
    };

    let db_path = if let Some(db) = db_arg {
        db
    } else if let Some(home) = home_arg {
        home.join(AGENTFLOW_DB_FILENAME)
    } else {
        resolve_default_home_dir().join(AGENTFLOW_DB_FILENAME)
    };

    Ok(CliAction::Run(ScrubOptions {
        mode: resolved_mode,
        db_path,
        json,
    }))
}

fn resolve_default_home_dir() -> PathBuf {
    for env_key in [AFDESK_HOME_ENV_VAR, CODEDEN_HOME_ENV_VAR] {
        if let Ok(val) = std::env::var(env_key) {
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

fn resolve_effective_lock_home(explicit: Option<&Path>, db_home: &Path) -> PathBuf {
    if let Some(path) = explicit
        && !path.as_os_str().is_empty()
    {
        return path.to_path_buf();
    }
    if let Ok(val) = std::env::var(LOCK_HOME_ENV_VAR) {
        let trimmed = trim_ecma_whitespace(&val);
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    db_home.to_path_buf()
}

fn paths_refer_to_same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}

fn acquire_offline_scrub_locks(
    lock_home: &Path,
    db_home: &Path,
) -> Result<Vec<DeskServerLock>, String> {
    let mut locks = Vec::with_capacity(2);
    let primary = DeskServerLock::acquire(lock_home)
        .map_err(|err| format!("서버 잠금 확보 실패 ({}): {err}", lock_home.display()))?;
    locks.push(primary);
    if !paths_refer_to_same_dir(lock_home, db_home) {
        let secondary = DeskServerLock::acquire(db_home)
            .map_err(|err| format!("서버 잠금 확보 실패 ({}): {err}", db_home.display()))?;
        locks.push(secondary);
    }
    Ok(locks)
}

pub fn execute_scrub(opts: &ScrubOptions) -> Result<ScrubReport, String> {
    let mut noop = |_updated_count: usize| Ok(());
    execute_scrub_with_hook(opts, &mut noop)
}

fn execute_scrub_with_hook(
    opts: &ScrubOptions,
    on_row_updated: &mut dyn FnMut(usize) -> Result<(), String>,
) -> Result<ScrubReport, String> {
    let meta = fs::symlink_metadata(&opts.db_path).map_err(|err| {
        format!(
            "DB 파일을 확인할 수 없습니다 ({}): {err}",
            opts.db_path.display()
        )
    })?;
    if !meta.file_type().is_file() {
        return Err(format!(
            "DB 경로가 일반 파일이 아닙니다: {}",
            opts.db_path.display()
        ));
    }

    match &opts.mode {
        ScrubMode::DryRun => {
            let conn = Connection::open_with_flags(&opts.db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|err| format!("DB 열기 실패 ({}): {err}", opts.db_path.display()))?;
            conn.busy_timeout(Duration::from_secs(5))
                .map_err(|err| format!("busy_timeout 설정 실패: {err}"))?;
            let plan = collect_plan(&conn)?;
            Ok(ScrubReport {
                mode: ScrubReportMode::DryRun,
                db_path: opts.db_path.display().to_string(),
                backup_path: None,
                approvals_table_present: plan.approvals_table_present,
                approvals_scanned: plan.approvals_scanned,
                approvals_changed: plan.approval_updates.len(),
                events_scanned: plan.events_scanned,
                events_changed: plan.event_updates.len(),
                events_skipped_invalid_json: plan.events_skipped_invalid_json,
                existing_backups_warning: EXISTING_BACKUPS_WARNING,
            })
        }
        ScrubMode::Apply {
            backup_path,
            lock_home,
        } => {
            let db_home = opts
                .db_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let effective_lock_home = resolve_effective_lock_home(lock_home.as_deref(), db_home);
            let _locks = acquire_offline_scrub_locks(&effective_lock_home, db_home)?;

            let mut conn =
                Connection::open_with_flags(&opts.db_path, OpenFlags::SQLITE_OPEN_READ_WRITE)
                    .map_err(|err| format!("DB 열기 실패 ({}): {err}", opts.db_path.display()))?;
            conn.busy_timeout(Duration::from_secs(5))
                .map_err(|err| format!("busy_timeout 설정 실패: {err}"))?;

            let backup_dest = match backup_path {
                Some(path) => path.clone(),
                None => default_backup_path(&opts.db_path)?,
            };
            create_sqlite_backup(&conn, &backup_dest)?;

            let plan = apply_scrub_transaction(&mut conn, on_row_updated)
                .map_err(|err| format!("{err} (정리 전 백업 보존됨: {})", backup_dest.display()))?;
            purge_sqlite_residual_bytes(&conn)
                .map_err(|err| format!("{err} (정리 전 백업 보존됨: {})", backup_dest.display()))?;

            Ok(ScrubReport {
                mode: ScrubReportMode::Apply,
                db_path: opts.db_path.display().to_string(),
                backup_path: Some(backup_dest.display().to_string()),
                approvals_table_present: plan.approvals_table_present,
                approvals_scanned: plan.approvals_scanned,
                approvals_changed: plan.approval_updates.len(),
                events_scanned: plan.events_scanned,
                events_changed: plan.event_updates.len(),
                events_skipped_invalid_json: plan.events_skipped_invalid_json,
                existing_backups_warning: EXISTING_BACKUPS_WARNING,
            })
        }
    }
}

fn apply_scrub_transaction(
    conn: &mut Connection,
    on_row_updated: &mut dyn FnMut(usize) -> Result<(), String>,
) -> Result<ScrubPlan, String> {
    conn.execute_batch("PRAGMA secure_delete = ON;")
        .map_err(|err| format!("secure_delete 설정 실패: {err}"))?;
    let secure_delete: i64 = conn
        .query_row("PRAGMA secure_delete", [], |row| row.get(0))
        .map_err(|err| format!("secure_delete 확인 실패: {err}"))?;
    if secure_delete == 0 {
        return Err("PRAGMA secure_delete=ON 적용이 확인되지 않았습니다.".to_string());
    }

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|err| format!("트랜잭션 시작 실패: {err}"))?;
    let plan = collect_plan(&tx)?;
    let mut updated = 0usize;
    let has_security_warning_col = plan.has_security_warning_column;
    for item in &plan.approval_updates {
        if has_security_warning_col {
            tx.execute(
                "UPDATE session_tool_approvals SET tool_name = ?1, tool_input_json = ?2, security_warning = ?3 WHERE approval_id = ?4",
                params![
                    item.new_tool_name,
                    item.new_tool_input_json,
                    item.new_security_warning,
                    item.approval_id
                ],
            )
            .map_err(|err| format!("session_tool_approvals 갱신 실패: {err}"))?;
        } else {
            tx.execute(
                "UPDATE session_tool_approvals SET tool_name = ?1, tool_input_json = ?2 WHERE approval_id = ?3",
                params![item.new_tool_name, item.new_tool_input_json, item.approval_id],
            )
            .map_err(|err| format!("session_tool_approvals 갱신 실패: {err}"))?;
        }
        updated += 1;
        on_row_updated(updated)?;
    }
    for item in &plan.event_updates {
        tx.execute(
            "UPDATE events SET payload = ?1 WHERE seq = ?2",
            params![item.new_payload, item.seq],
        )
        .map_err(|err| format!("events 갱신 실패: {err}"))?;
        updated += 1;
        on_row_updated(updated)?;
    }
    tx.commit()
        .map_err(|err| format!("트랜잭션 커밋 실패: {err}"))?;
    Ok(plan)
}

fn verify_wal_checkpoint_truncate(conn: &Connection) -> Result<(), String> {
    let (busy, log, checkpointed): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|err| format!("WAL 체크포인트 실패: {err}"))?;
    if busy != 0 || log != checkpointed {
        return Err(format!(
            "WAL 체크포인트가 완료되지 않았습니다 (busy={busy}, log={log}, checkpointed={checkpointed})."
        ));
    }
    Ok(())
}

fn purge_sqlite_residual_bytes(conn: &Connection) -> Result<(), String> {
    verify_wal_checkpoint_truncate(conn)?;
    conn.execute_batch("VACUUM;")
        .map_err(|err| format!("VACUUM 실패: {err}"))?;
    verify_wal_checkpoint_truncate(conn)?;
    Ok(())
}

struct ScrubPlan {
    approvals_table_present: bool,
    has_security_warning_column: bool,
    approvals_scanned: usize,
    approval_updates: Vec<ApprovalRowUpdate>,
    events_scanned: usize,
    event_updates: Vec<EventRowUpdate>,
    events_skipped_invalid_json: usize,
}

fn table_has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info(`{table}`)"))
        .map_err(|err| format!("테이블 컬럼 확인 실패 ({table}): {err}"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|err| format!("테이블 컬럼 읽기 실패 ({table}): {err}"))?;
    for row in rows {
        if row.map_err(|err| format!("테이블 컬럼 항목 실패 ({table}): {err}"))? == column
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn table_exists(conn: &Connection, table: &str) -> Result<bool, String> {
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            params![table],
            |row| row.get(0),
        )
        .map_err(|err| format!("테이블 확인 실패 ({table}): {err}"))?;
    Ok(exists)
}

fn collect_plan(conn: &Connection) -> Result<ScrubPlan, String> {
    let approvals_table_present = table_exists(conn, "session_tool_approvals")?;
    let events_table_present = table_exists(conn, "events")?;
    if !approvals_table_present && !events_table_present {
        return Err(
            "session_tool_approvals 및 events 테이블이 모두 없습니다. 올바른 DB인지 확인하세요."
                .to_string(),
        );
    }

    let mut approvals_scanned = 0usize;
    let mut approval_updates = Vec::new();
    let has_security_warning_column = if approvals_table_present {
        table_has_column(conn, "session_tool_approvals", "security_warning")?
    } else {
        false
    };
    if approvals_table_present {
        let sql = if has_security_warning_column {
            "SELECT approval_id, tool_name, tool_input_json, security_warning FROM session_tool_approvals ORDER BY approval_id"
        } else {
            "SELECT approval_id, tool_name, tool_input_json, NULL FROM session_tool_approvals ORDER BY approval_id"
        };
        let mut stmt = conn
            .prepare(sql)
            .map_err(|err| format!("session_tool_approvals 조회 준비 실패: {err}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(|err| format!("session_tool_approvals 조회 실패: {err}"))?;
        for row in rows {
            let (approval_id, tool_name, tool_input_json, security_warning) =
                row.map_err(|err| format!("session_tool_approvals 행 읽기 실패: {err}"))?;
            approvals_scanned += 1;
            let new_tool_name = redact_tool_record_text(&tool_name);
            let new_tool_input_json = scrub_json_string(&tool_input_json)?;
            let new_security_warning = security_warning.as_deref().map(redact_tool_record_text);
            if new_tool_name != tool_name
                || new_tool_input_json != tool_input_json
                || new_security_warning != security_warning
            {
                approval_updates.push(ApprovalRowUpdate {
                    approval_id,
                    new_tool_name,
                    new_tool_input_json,
                    new_security_warning,
                });
            }
        }
    }

    let mut events_scanned = 0usize;
    let mut event_updates = Vec::new();
    let mut events_skipped_invalid_json = 0usize;
    if events_table_present {
        let mut stmt = conn
            .prepare("SELECT seq, payload FROM events WHERE type IN (?1, ?2, ?3) ORDER BY seq")
            .map_err(|err| format!("events 조회 준비 실패: {err}"))?;
        let rows = stmt
            .query_map(
                params![
                    APPROVAL_EVENT_TYPES[0],
                    APPROVAL_EVENT_TYPES[1],
                    APPROVAL_EVENT_TYPES[2],
                ],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .map_err(|err| format!("events 조회 실패: {err}"))?;
        for row in rows {
            let (seq, payload) = row.map_err(|err| format!("events 행 읽기 실패: {err}"))?;
            events_scanned += 1;
            match scrub_event_payload(&payload)? {
                EventScrubOutcome::Unchanged => {}
                EventScrubOutcome::Updated(new_payload) => {
                    event_updates.push(EventRowUpdate { seq, new_payload });
                }
                EventScrubOutcome::SkippedInvalidJson => {
                    events_skipped_invalid_json += 1;
                }
            }
        }
    }

    Ok(ScrubPlan {
        approvals_table_present,
        has_security_warning_column,
        approvals_scanned,
        approval_updates,
        events_scanned,
        event_updates,
        events_skipped_invalid_json,
    })
}

fn scrub_json_string(raw: &str) -> Result<String, String> {
    match serde_json::from_str::<Value>(raw) {
        Ok(original) => {
            let redacted = redact_tool_record_value(&original);
            if redacted == original {
                Ok(raw.to_string())
            } else {
                serde_json::to_string(&redacted).map_err(|err| format!("JSON 직렬화 실패: {err}"))
            }
        }
        Err(_) => Ok(redact_tool_record_text(raw)),
    }
}

fn scrub_event_payload(raw: &str) -> Result<EventScrubOutcome, String> {
    let Ok(mut value) = serde_json::from_str::<Value>(raw) else {
        return Ok(EventScrubOutcome::SkippedInvalidJson);
    };
    let Some(obj) = value.as_object_mut() else {
        return Ok(EventScrubOutcome::SkippedInvalidJson);
    };
    let mut changed = false;

    for key in [
        "toolName",
        "tool_name",
        "securityWarning",
        "security_warning",
    ] {
        if let Some(Value::String(text)) = obj.get_mut(key) {
            let redacted = redact_tool_record_text(text);
            if redacted != *text {
                *text = redacted;
                changed = true;
            }
        }
    }
    if let Some(slot) = obj.get_mut("toolInput") {
        let redacted = redact_tool_record_value(slot);
        if redacted != *slot {
            *slot = redacted;
            changed = true;
        }
    }
    if let Some(slot) = obj.get_mut("tool_input_json") {
        match slot {
            Value::String(text) => {
                let redacted = scrub_json_string(text)?;
                if redacted != *text {
                    *text = redacted;
                    changed = true;
                }
            }
            other => {
                let redacted = redact_tool_record_value(other);
                if redacted != *other {
                    *other = redacted;
                    changed = true;
                }
            }
        }
    }

    if !changed {
        return Ok(EventScrubOutcome::Unchanged);
    }
    serde_json::to_string(&value)
        .map(EventScrubOutcome::Updated)
        .map_err(|err| format!("이벤트 JSON 직렬화 실패: {err}"))
}

fn default_backup_path(db_path: &Path) -> Result<PathBuf, String> {
    let file_name = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("백업 이름을 만들 수 없는 DB 경로: {}", db_path.display()))?;
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ");
    let short_id = &Uuid::new_v4().simple().to_string()[..8];
    let backup_name = format!("{file_name}.scrub-{stamp}-{short_id}.bak");
    Ok(db_path.with_file_name(backup_name))
}

fn create_sqlite_backup(src_conn: &Connection, backup_path: &Path) -> Result<(), String> {
    if let Some(parent) = backup_path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        return Err(format!(
            "백업 대상 폴더가 존재하지 않습니다: {}",
            parent.display()
        ));
    }

    let file = open_new_private_file(backup_path)?;
    drop(file);

    let backup_result = (|| -> Result<(), String> {
        let mut dst_conn =
            Connection::open_with_flags(backup_path, OpenFlags::SQLITE_OPEN_READ_WRITE)
                .map_err(|err| format!("백업 DB 열기 실패 ({}): {err}", backup_path.display()))?;
        let backup = Backup::new(src_conn, &mut dst_conn)
            .map_err(|err| format!("SQLite 백업 초기화 실패: {err}"))?;
        backup
            .run_to_completion(256, Duration::from_millis(5), None)
            .map_err(|err| format!("SQLite 백업 실행 실패: {err}"))?;
        drop(backup);
        dst_conn
            .close()
            .map_err(|(_, err)| format!("백업 DB 닫기 실패: {err}"))?;
        fsync_path(backup_path)?;
        if let Some(parent) = backup_path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = fsync_path(parent);
        }
        Ok(())
    })();

    if let Err(err) = backup_result {
        let _ = fs::remove_file(backup_path);
        return Err(err);
    }
    Ok(())
}

fn open_new_private_file(path: &Path) -> Result<File, String> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
        .map_err(|err| format!("백업 파일 생성 실패 ({}): {err}", path.display()))
}

fn fsync_path(path: &Path) -> Result<(), String> {
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|err| format!("백업 파일 동기화 실패 ({}): {err}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TEST_TOKEN: &str = "ghp_1234567890abcdef1234567890abcdef1234";
    const TEST_BEARER: &str = "sk-testsecretvalue9876543210abcdef";
    const TEST_NESTED_SECRET: &str = "plain-secret-key-value-123";
    const TEST_FREEPAGE_SECRET: &str = "deleted-freepage-secret-9876543210";
    const TEST_ACTION_HASH: &str =
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const CLEAN_ACTION_HASH: &str =
        "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!("af-scrub-{label}-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).expect("mkdir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    fn seed_test_db(db_path: &Path) {
        let conn = Connection::open(db_path).expect("open seed db");
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
            PRAGMA secure_delete = OFF;
            CREATE TABLE session_tool_approvals (
                approval_id TEXT PRIMARY KEY NOT NULL,
                session_id TEXT NOT NULL,
                turn_id TEXT NOT NULL,
                provider TEXT NOT NULL,
                request_id TEXT NOT NULL,
                tool_name TEXT NOT NULL,
                tool_input_json TEXT NOT NULL,
                risk_level TEXT NOT NULL,
                action_hash TEXT NOT NULL,
                status TEXT DEFAULT 'pending' NOT NULL,
                decision TEXT,
                decision_reason TEXT,
                decided_by TEXT,
                created_at TEXT NOT NULL,
                expires_at TEXT NOT NULL,
                decided_at TEXT,
                consumed_at TEXT,
                CONSTRAINT session_tool_approvals_hash_len_chk CHECK(length(action_hash) = 64),
                CONSTRAINT session_tool_approvals_input_json_chk CHECK(json_valid(tool_input_json))
            );
            CREATE TABLE events (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT,
                type TEXT NOT NULL,
                payload TEXT NOT NULL,
                ts TEXT NOT NULL
            );",
        )
        .expect("create tables");

        let dirty_input = json!({
            "command": format!("curl -H 'Authorization: Bearer {TEST_BEARER}' https://example.com"),
            "token": TEST_TOKEN,
            "nested": { "api_key": TEST_NESTED_SECRET }
        });
        let clean_input = "{\"command\": \"ls -la\", \"count\": 2}";
        let already_redacted_input = json!({
            "token": "[REDACTED sha256:abcdef012345]",
            "command": "echo [REDACTED sha256:123456abcdef]"
        });

        conn.execute(
            "INSERT INTO session_tool_approvals (
                approval_id, session_id, turn_id, provider, request_id, tool_name,
                tool_input_json, risk_level, action_hash, status, created_at, expires_at
            ) VALUES (?1, 's1', 't1', 'claude', 'r1', ?2, ?3, 'high', ?4, 'approved', '2027-01-01T00:00:00Z', '2027-01-01T00:05:00Z')",
            params![
                "a-dirty",
                format!("Bash --token {TEST_TOKEN}"),
                dirty_input.to_string(),
                TEST_ACTION_HASH
            ],
        )
        .expect("insert dirty approval");
        conn.execute(
            "INSERT INTO session_tool_approvals (
                approval_id, session_id, turn_id, provider, request_id, tool_name,
                tool_input_json, risk_level, action_hash, status, created_at, expires_at
            ) VALUES (?1, 's1', 't1', 'claude', 'r2', 'Read', ?2, 'low', ?3, 'approved', '2027-01-01T00:00:00Z', '2027-01-01T00:05:00Z')",
            params!["a-clean", clean_input, CLEAN_ACTION_HASH],
        )
        .expect("insert clean approval");
        conn.execute(
            "INSERT INTO session_tool_approvals (
                approval_id, session_id, turn_id, provider, request_id, tool_name,
                tool_input_json, risk_level, action_hash, status, created_at, expires_at
            ) VALUES (?1, 's1', 't1', 'claude', 'r3', 'Read', ?2, 'low', ?3, 'approved', '2027-01-01T00:00:00Z', '2027-01-01T00:05:00Z')",
            params![
                "a-already",
                already_redacted_input.to_string(),
                CLEAN_ACTION_HASH
            ],
        )
        .expect("insert already-redacted approval");

        let requested_dirty = json!({
            "approvalId": "a-dirty",
            "toolName": format!("Bash --token {TEST_TOKEN}"),
            "toolInput": dirty_input,
            "actionHash": TEST_ACTION_HASH,
            "unrelatedNote": "keep-unrelated-note"
        });
        let resolved_dirty = json!({
            "approvalId": "a-dirty",
            "toolName": format!("Bash --token {TEST_TOKEN}"),
            "actionHash": TEST_ACTION_HASH
        });
        let needs_input_dirty = json!({
            "approvalId": "a-dirty",
            "toolName": format!("Bash --token {TEST_TOKEN}")
        });
        let unrelated_event = json!({
            "note": "keep-other-event"
        });

        for (event_type, payload) in [
            (
                "session.tool_approval.requested",
                requested_dirty.to_string(),
            ),
            ("session.tool_approval.resolved", resolved_dirty.to_string()),
            ("session.needs_input", needs_input_dirty.to_string()),
            (
                "session.tool_approval.requested",
                json!({
                    "approvalId": "a-already",
                    "toolName": "Read",
                    "toolInput": already_redacted_input,
                    "actionHash": CLEAN_ACTION_HASH
                })
                .to_string(),
            ),
            ("session.needs_input", "not-valid-json".to_string()),
            ("session.other", unrelated_event.to_string()),
        ] {
            conn.execute(
                "INSERT INTO events (session_id, type, payload, ts) VALUES ('s1', ?1, ?2, '2027-01-01T00:00:00Z')",
                params![event_type, payload],
            )
            .expect("insert event");
        }
        let freepage_pad = format!("{}-{TEST_FREEPAGE_SECRET}", "z".repeat(5000));
        conn.execute(
            "INSERT INTO events (session_id, type, payload, ts) VALUES ('s1', 'session.old', ?1, '2027-01-01T00:00:00Z')",
            params![freepage_pad],
        )
        .expect("insert freepage secret");
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .expect("checkpoint freepage");
        conn.execute("DELETE FROM events WHERE type = 'session.old'", [])
            .expect("delete freepage secret");
        conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))
            .expect("passive checkpoint");
    }

    #[test]
    fn dry_run_apply_idempotency_backup_and_raw_bytes_purge_preserve_rows_and_hashes() {
        let dir = TempDir::new("apply");
        let db_path = dir.0.join("agentflow.db");
        let backup_path = dir.0.join("manual-backup.db");
        seed_test_db(&db_path);

        let dry = execute_scrub(&ScrubOptions {
            mode: ScrubMode::DryRun,
            db_path: db_path.clone(),
            json: false,
        })
        .expect("dry run");
        assert_eq!(dry.approvals_scanned, 3);
        assert_eq!(dry.approvals_changed, 1);
        assert_eq!(dry.events_scanned, 5);
        assert_eq!(dry.events_changed, 3);
        assert_eq!(dry.events_skipped_invalid_json, 1);
        assert!(dry.backup_path.is_none());

        let wal_path = PathBuf::from(format!("{}-wal", db_path.display()));
        let pre_db_bytes = fs::read(&db_path).expect("read pre db bytes");
        let pre_wal_bytes = fs::read(&wal_path).unwrap_or_default();
        for secret in [
            TEST_TOKEN,
            TEST_BEARER,
            TEST_NESTED_SECRET,
            TEST_FREEPAGE_SECRET,
        ] {
            assert!(
                contains_bytes(&pre_db_bytes, secret.as_bytes())
                    || contains_bytes(&pre_wal_bytes, secret.as_bytes()),
                "precondition: expected raw secret before scrub: {secret}"
            );
        }

        let applied = execute_scrub(&ScrubOptions {
            mode: ScrubMode::Apply {
                backup_path: Some(backup_path.clone()),
                lock_home: None,
            },
            db_path: db_path.clone(),
            json: false,
        })
        .expect("apply");
        assert_eq!(applied.approvals_changed, dry.approvals_changed);
        assert_eq!(applied.events_changed, dry.events_changed);
        assert_eq!(
            applied.events_skipped_invalid_json,
            dry.events_skipped_invalid_json
        );
        assert_eq!(
            applied.backup_path.as_deref(),
            Some(backup_path.to_string_lossy().as_ref())
        );

        let backup_conn = Connection::open(&backup_path).expect("open backup");
        let backup_raw: String = backup_conn
            .query_row(
                "SELECT tool_input_json FROM session_tool_approvals WHERE approval_id = 'a-dirty'",
                [],
                |r| r.get(0),
            )
            .expect("select backup");
        assert!(backup_raw.contains(TEST_TOKEN));

        let db_bytes = fs::read(&db_path).expect("read db bytes");
        let wal_bytes = fs::read(&wal_path).unwrap_or_default();
        for secret in [
            TEST_TOKEN,
            TEST_BEARER,
            TEST_NESTED_SECRET,
            TEST_FREEPAGE_SECRET,
        ] {
            assert!(
                !contains_bytes(&db_bytes, secret.as_bytes()),
                "raw secret remained in .db file: {secret}"
            );
            assert!(
                !contains_bytes(&wal_bytes, secret.as_bytes()),
                "raw secret remained in -wal file: {secret}"
            );
        }

        let conn = Connection::open(&db_path).expect("open scrubbed");
        let approval_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM session_tool_approvals", [], |r| {
                r.get(0)
            })
            .expect("count approvals");
        assert_eq!(approval_count, 3);
        let event_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))
            .expect("count events");
        assert_eq!(event_count, 6);

        let (tool_name, tool_input_json, action_hash): (String, String, String) = conn
            .query_row(
                "SELECT tool_name, tool_input_json, action_hash FROM session_tool_approvals WHERE approval_id = 'a-dirty'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("select scrubbed dirty row");
        assert!(!tool_name.contains(TEST_TOKEN));
        assert!(!tool_input_json.contains(TEST_TOKEN));
        assert!(!tool_input_json.contains(TEST_BEARER));
        assert!(!tool_input_json.contains(TEST_NESTED_SECRET));
        assert_eq!(action_hash, TEST_ACTION_HASH);

        let clean_raw: String = conn
            .query_row(
                "SELECT tool_input_json FROM session_tool_approvals WHERE approval_id = 'a-clean'",
                [],
                |r| r.get(0),
            )
            .expect("select clean row");
        assert_eq!(clean_raw, "{\"command\": \"ls -la\", \"count\": 2}");

        let req_payload: String = conn
            .query_row(
                "SELECT payload FROM events WHERE type = 'session.tool_approval.requested' ORDER BY seq LIMIT 1",
                [],
                |r| r.get(0),
            )
            .expect("select requested event");
        let req_val: Value = serde_json::from_str(&req_payload).expect("parse requested");
        assert_eq!(req_val["actionHash"].as_str(), Some(TEST_ACTION_HASH));
        assert_eq!(
            req_val["unrelatedNote"].as_str(),
            Some("keep-unrelated-note")
        );

        let second_dry = execute_scrub(&ScrubOptions {
            mode: ScrubMode::DryRun,
            db_path: db_path.clone(),
            json: false,
        })
        .expect("second dry run");
        assert_eq!(second_dry.approvals_changed, 0);
        assert_eq!(second_dry.events_changed, 0);

        let second_apply = execute_scrub(&ScrubOptions {
            mode: ScrubMode::Apply {
                backup_path: Some(dir.0.join("manual-backup-2.db")),
                lock_home: None,
            },
            db_path,
            json: false,
        })
        .expect("second apply");
        assert_eq!(second_apply.approvals_changed, 0);
        assert_eq!(second_apply.events_changed, 0);

        let human = format_human_report(&applied);
        assert!(human.contains("기존 백업과 새 백업을 삭제하지 않습니다"));
        assert!(human.contains("정리 전 원문 스냅샷"));
        assert!(human.contains("JSON 파싱 실패로 건너뜀 1건"));
        assert!(!human.contains(TEST_TOKEN));
        assert!(!human.contains(TEST_BEARER));
    }

    #[test]
    fn mid_transaction_failure_rolls_back_and_reports_backup_path() {
        let dir = TempDir::new("rollback");
        let db_path = dir.0.join("agentflow.db");
        let backup_path = dir.0.join("rollback-backup.db");
        seed_test_db(&db_path);

        let mut fail_on_second = |count: usize| -> Result<(), String> {
            if count == 2 {
                Err("injected_failure".to_string())
            } else {
                Ok(())
            }
        };
        let err = execute_scrub_with_hook(
            &ScrubOptions {
                mode: ScrubMode::Apply {
                    backup_path: Some(backup_path.clone()),
                    lock_home: None,
                },
                db_path: db_path.clone(),
                json: false,
            },
            &mut fail_on_second,
        )
        .expect_err("must fail");
        assert!(err.contains("injected_failure"));
        assert!(err.contains(&backup_path.display().to_string()));

        let conn = Connection::open(&db_path).expect("open after rollback");
        let (tool_name, tool_input_json, action_hash): (String, String, String) = conn
            .query_row(
                "SELECT tool_name, tool_input_json, action_hash FROM session_tool_approvals WHERE approval_id = 'a-dirty'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("select after rollback");
        assert!(tool_name.contains(TEST_TOKEN));
        assert!(tool_input_json.contains(TEST_TOKEN));
        assert!(tool_input_json.contains(TEST_BEARER));
        assert_eq!(action_hash, TEST_ACTION_HASH);

        let event_payload: String = conn
            .query_row(
                "SELECT payload FROM events WHERE type = 'session.tool_approval.requested' ORDER BY seq LIMIT 1",
                [],
                |r| r.get(0),
            )
            .expect("select event after rollback");
        assert!(event_payload.contains(TEST_TOKEN));
    }

    #[test]
    fn parse_args_and_exclusive_locks_reject_unsafe_invocations() {
        assert!(parse_args(&["--dry-run".to_string(), "--apply".to_string()]).is_err());
        assert!(parse_args(&["--backup".to_string(), "b.db".to_string()]).is_err());
        assert!(parse_args(&["--lock-home".to_string(), "lk".to_string()]).is_err());

        let parsed = parse_args(&["--db".to_string(), "test.db".to_string()]).expect("default");
        assert_eq!(
            parsed,
            CliAction::Run(ScrubOptions {
                mode: ScrubMode::DryRun,
                db_path: PathBuf::from("test.db"),
                json: false,
            })
        );

        let dir = TempDir::new("lock");
        let lock_dir = TempDir::new("separate-lock");
        let db_path = dir.0.join("agentflow.db");
        seed_test_db(&db_path);

        let held_separate = DeskServerLock::acquire(&lock_dir.0).expect("hold separate lock");
        let err_separate = execute_scrub(&ScrubOptions {
            mode: ScrubMode::Apply {
                backup_path: Some(dir.0.join("b1.db")),
                lock_home: Some(lock_dir.0.clone()),
            },
            db_path: db_path.clone(),
            json: false,
        })
        .expect_err("separate live lock must block apply");
        assert!(err_separate.contains("서버 잠금 확보 실패"));
        drop(held_separate);

        fs::write(dir.0.join("desk.server.lock"), "not-a-pid\n").expect("corrupt lock");
        let err_corrupt = execute_scrub(&ScrubOptions {
            mode: ScrubMode::Apply {
                backup_path: Some(dir.0.join("b2.db")),
                lock_home: None,
            },
            db_path: db_path.clone(),
            json: false,
        })
        .expect_err("corrupt lock must fail closed");
        assert!(err_corrupt.contains("서버 잠금 확보 실패"));
        let _ = fs::remove_file(dir.0.join("desk.server.lock"));

        #[cfg(unix)]
        {
            let target = dir.0.join("target.txt");
            fs::write(&target, "123\n").expect("target");
            std::os::unix::fs::symlink(&target, dir.0.join("desk.server.lock"))
                .expect("symlink lock");
            let err_link = execute_scrub(&ScrubOptions {
                mode: ScrubMode::Apply {
                    backup_path: Some(dir.0.join("b3.db")),
                    lock_home: None,
                },
                db_path,
                json: false,
            })
            .expect_err("symlink lock must fail closed");
            assert!(err_link.contains("서버 잠금 확보 실패"));
        }
    }
}
