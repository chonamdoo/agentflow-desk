use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use af_redact::redact_sensitive_text;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use af_desk_db_core::DbError;

pub type FindMigrationsDirFn = fn(Option<&Path>) -> Result<PathBuf, DbError>;
pub type UnknownMigrationsFn = fn(&Connection, &Path) -> Result<Vec<String>, DbError>;

const DF_TIMEOUT: Duration = Duration::from_millis(500);
const DF_POLL_INTERVAL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorTableCounts {
    pub bots: u64,
    pub conversations: u64,
    pub open_bot_messages: u64,
    pub rooms: u64,
    pub usage_ledger_rows: u64,
    pub active_qa_nodes: u64,
    pub active_qa_leases: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorObservedTableCounts {
    pub bots: Option<u64>,
    pub conversations: Option<u64>,
    pub open_bot_messages: Option<u64>,
    pub rooms: Option<u64>,
    pub usage_ledger_rows: Option<u64>,
    pub active_qa_nodes: Option<u64>,
    pub active_qa_leases: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorStorageStats {
    pub db_bytes: u64,
    #[serde(default)]
    pub db_bytes_observed: Option<u64>,
    pub wal_bytes: u64,
    #[serde(default)]
    pub wal_bytes_observed: Option<u64>,
    pub shm_bytes: u64,
    #[serde(default)]
    pub shm_bytes_observed: Option<u64>,
    pub wal_exists: bool,
    pub shm_exists: bool,
    pub free_disk_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorMetadataSnapshot {
    pub automation_projects_updated_at: Option<String>,
    pub automation_schedules_updated_at: Option<String>,
    pub oldest_blob_pin_created_at: Option<i64>,
    pub latest_bot_conversation_created_at: Option<i64>,
    pub titled_bot_conversations: Option<u64>,
    pub latest_genui_block_updated_at: Option<i64>,
    pub latest_github_sync_updated_at: Option<String>,
    pub latest_history_purge_finished_ms: Option<i64>,
    pub oldest_projection_mark_updated_at: Option<i64>,
    pub latest_runner_state_updated_at: Option<String>,
    pub latest_runner_checkpoint_updated_at: Option<String>,
    pub max_runner_digest_event_seq: Option<i64>,
    pub oldest_runner_digest_recorded_at: Option<String>,
    pub latest_session_event_head_updated_at: Option<i64>,
    pub oldest_temp_blob_created_at: Option<i64>,
    pub oldest_unsettled_chain_pass_created_at: Option<i64>,
    pub latest_settled_chain_pass_at: Option<i64>,
    pub rooms_pending_lease_retry: Option<u64>,
    pub total_room_lease_retry_count: Option<u64>,
    pub rooms_with_recent_route_timestamps: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbProbeReport {
    pub db_path: String,
    pub exists: bool,
    pub readable: bool,
    pub opened_immutable: bool,
    pub quick_check_ok: bool,
    pub quick_check_detail: Option<String>,
    pub schema_version: i64,
    #[serde(default)]
    pub observed_schema_version: Option<i64>,
    pub migrations_table_present: bool,
    pub applied_migrations: usize,
    #[serde(default)]
    pub observed_applied_migrations: Option<usize>,
    pub expected_migrations: Option<usize>,
    pub missing_migrations: Vec<String>,
    #[serde(default)]
    pub unknown_migrations: Vec<String>,
    pub latest_migration: Option<String>,
    pub tables: DoctorTableCounts,
    #[serde(default)]
    pub tables_observed: Option<DoctorObservedTableCounts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<DoctorMetadataSnapshot>,
    pub storage: DoctorStorageStats,
    pub error: Option<String>,
}

pub fn probe_readonly_with(
    db_path: &Path,
    migrations_dir: Option<&Path>,
    find_migrations_dir: FindMigrationsDirFn,
    unknown_migrations: UnknownMigrationsFn,
) -> DbProbeReport {
    let storage = collect_storage_stats(db_path);
    let mut report = DbProbeReport {
        db_path: redact_sensitive_text(&db_path.display().to_string()),
        exists: false,
        readable: false,
        opened_immutable: false,
        quick_check_ok: false,
        quick_check_detail: None,
        schema_version: 0,
        observed_schema_version: None,
        migrations_table_present: false,
        applied_migrations: 0,
        observed_applied_migrations: None,
        expected_migrations: None,
        missing_migrations: Vec::new(),
        unknown_migrations: Vec::new(),
        latest_migration: None,
        tables: DoctorTableCounts::default(),
        tables_observed: None,
        metadata: None,
        storage,
        error: None,
    };

    if let Some(explicit_dir) = migrations_dir
        && !explicit_dir.is_dir()
    {
        report.error = Some(redact_sensitive_text(&format!(
            "explicit migrations directory does not exist: {}",
            explicit_dir.display()
        )));
        return report;
    }

    let meta = match fs::symlink_metadata(db_path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            report.error = Some("database file not found".to_string());
            return report;
        }
        Err(err) => {
            report.error = Some(redact_sensitive_text(&format!(
                "database metadata error: {err}"
            )));
            return report;
        }
    };

    if meta.file_type().is_symlink() {
        report.exists = true;
        report.error = Some("database path is a symlink".to_string());
        return report;
    }
    if !meta.is_file() {
        report.exists = true;
        report.error = Some("database path is not a regular file".to_string());
        return report;
    }

    report.exists = true;

    let (conn, opened_immutable) = match open_strictly_readonly(db_path) {
        Ok(pair) => pair,
        Err(err) => {
            report.error = Some(redact_sensitive_text(&format!(
                "failed to open database read-only: {err}"
            )));
            return report;
        }
    };

    report.opened_immutable = opened_immutable;

    if let Err(err) = conn.execute_batch("PRAGMA query_only = ON; PRAGMA busy_timeout = 500;") {
        report.error = Some(redact_sensitive_text(&format!(
            "failed to enforce read-only pragmas: {err}"
        )));
        return report;
    }

    match run_quick_check(&conn) {
        Ok((ok, detail)) => {
            report.readable = true;
            report.quick_check_ok = ok;
            report.quick_check_detail = detail;
            if !ok {
                report.error = Some("sqlite quick_check failed".to_string());
                return report;
            }
        }
        Err(err) => {
            report.error = Some(redact_sensitive_text(&format!(
                "sqlite quick_check error: {err}"
            )));
            return report;
        }
    }

    let observed_schema_version = conn
        .query_row("PRAGMA user_version;", [], |row| row.get::<_, i64>(0))
        .ok();
    report.observed_schema_version = observed_schema_version;
    report.schema_version = observed_schema_version.unwrap_or(0);

    let resolved_migrations_dir = match migrations_dir {
        Some(dir) => Some(dir.to_path_buf()),
        None => find_migrations_dir(None).ok(),
    };

    if let Err(err) =
        collect_migration_status(&conn, resolved_migrations_dir.as_deref(), &mut report)
    {
        report.error = Some(redact_sensitive_text(&format!(
            "migration inspection error: {err}"
        )));
        return report;
    }

    if report.migrations_table_present
        && let Some(dir) = resolved_migrations_dir.as_deref()
    {
        match unknown_migrations(&conn, dir) {
            Ok(names) => report.unknown_migrations = names,
            Err(err) => {
                report.error = Some(redact_sensitive_text(&format!(
                    "migration inspection error: {err}"
                )));
                return report;
            }
        }
    }

    match collect_table_counts(&conn, &mut report.tables) {
        Ok(observed) => {
            report.tables_observed = Some(observed);
        }
        Err(err) => {
            report.error = Some(redact_sensitive_text(&format!(
                "table count inspection error: {err}"
            )));
            return report;
        }
    }

    report.metadata = Some(collect_metadata_snapshot(&conn));

    report
}

fn open_strictly_readonly(db_path: &Path) -> Result<(Connection, bool), rusqlite::Error> {
    let (wal_exists, wal_bytes) = file_size_readonly(&sidecar_path(db_path, "-wal"));
    let (shm_exists, _) = file_size_readonly(&sidecar_path(db_path, "-shm"));

    if wal_exists && wal_bytes > 0 && shm_exists {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if let Ok(conn) = Connection::open_with_flags(db_path, flags) {
            return Ok((conn, false));
        }
    }

    let uri = build_readonly_immutable_uri(db_path);
    let uri_flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_URI;
    Connection::open_with_flags(&uri, uri_flags).map(|conn| (conn, true))
}

fn build_readonly_immutable_uri(db_path: &Path) -> String {
    let abs = if db_path.is_absolute() {
        db_path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(db_path))
            .unwrap_or_else(|_| db_path.to_path_buf())
    };
    let raw = abs.to_string_lossy();
    let mut encoded = String::with_capacity(raw.len() + 32);
    encoded.push_str("file:");
    for ch in raw.chars() {
        match ch {
            '%' => encoded.push_str("%25"),
            '?' => encoded.push_str("%3F"),
            '#' => encoded.push_str("%23"),
            '\\' if cfg!(windows) => encoded.push('/'),
            other => encoded.push(other),
        }
    }
    encoded.push_str("?mode=ro&immutable=1");
    encoded
}

fn run_quick_check(conn: &Connection) -> Result<(bool, Option<String>), rusqlite::Error> {
    let mut stmt = conn.prepare("PRAGMA quick_check(1);")?;
    let mut rows = stmt.query([])?;
    let mut results = Vec::new();
    while let Some(row) = rows.next()? {
        let text: String = row.get(0)?;
        results.push(text);
    }
    if results.len() == 1 && results[0].eq_ignore_ascii_case("ok") {
        Ok((true, Some("ok".to_string())))
    } else if results.is_empty() {
        Ok((false, Some("empty quick_check output".to_string())))
    } else {
        Ok((false, Some(redact_sensitive_text(&results.join("; ")))))
    }
}

fn collect_migration_status(
    conn: &Connection,
    migrations_dir: Option<&Path>,
    report: &mut DbProbeReport,
) -> Result<(), rusqlite::Error> {
    let has_mig_table = has_table(conn, "__drizzle_migrations")?;
    report.migrations_table_present = has_mig_table;

    let mut applied_hashes = HashSet::new();
    let mut applied_names = HashSet::new();

    if has_mig_table {
        let cols = table_columns(conn, "__drizzle_migrations")?;
        let has_name_col = cols.contains("name");
        let query = if has_name_col {
            "SELECT hash, name FROM __drizzle_migrations ORDER BY id ASC"
        } else {
            "SELECT hash, NULL FROM __drizzle_migrations ORDER BY id ASC"
        };
        let mut stmt = conn.prepare(query)?;
        let mut rows = stmt.query([])?;
        let mut count = 0usize;
        let mut latest_name: Option<String> = None;
        while let Some(row) = rows.next()? {
            count += 1;
            if let Ok(hash) = row.get::<_, String>(0) {
                applied_hashes.insert(hash);
            }
            if let Ok(Some(name)) = row.get::<_, Option<String>>(1) {
                if !name.is_empty() {
                    latest_name = Some(name.clone());
                }
                applied_names.insert(name);
            }
        }
        report.applied_migrations = count;
        report.observed_applied_migrations = Some(count);
        report.latest_migration = latest_name;
    }

    if let Some(dir) = migrations_dir
        && let Ok(expected) = list_expected_migrations(dir)
    {
        report.expected_migrations = Some(expected.len());
        let mut missing = Vec::new();
        for (name, hash) in expected {
            if !applied_names.contains(&name) && !applied_hashes.contains(&hash) {
                missing.push(name);
            }
        }
        report.missing_migrations = missing;
    }

    Ok(())
}

fn list_expected_migrations(dir: &Path) -> Result<Vec<(String, String)>, std::io::Error> {
    let mut folders = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name == "meta" {
            continue;
        }
        let sql_path = path.join("migration.sql");
        if sql_path.is_file() {
            folders.push((name.to_string(), sql_path));
        }
    }
    folders.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = Vec::with_capacity(folders.len());
    for (name, sql_path) in folders {
        let sql_bytes = fs::read(&sql_path)?;
        let mut hasher = Sha256::new();
        hasher.update(&sql_bytes);
        let hash = format!("{:x}", hasher.finalize());
        out.push((name, hash));
    }
    Ok(out)
}

fn collect_table_counts(
    conn: &Connection,
    counts: &mut DoctorTableCounts,
) -> Result<DoctorObservedTableCounts, rusqlite::Error> {
    let bots = count_if_table_exists_opt(conn, "bots", "SELECT COUNT(*) FROM bots")?;
    let conversations = count_if_table_exists_opt(
        conn,
        "bot_conversations",
        "SELECT COUNT(*) FROM bot_conversations",
    )?;
    let open_bot_messages = if has_table(conn, "bot_chat_messages")?
        && table_columns(conn, "bot_chat_messages")?.contains("phase")
    {
        Some(query_count(
            conn,
            "SELECT COUNT(*) FROM bot_chat_messages WHERE phase NOT IN ('done', 'failed')",
        )?)
    } else {
        None
    };
    let rooms = count_if_table_exists_opt(conn, "p4_rooms", "SELECT COUNT(*) FROM p4_rooms")?;
    let usage_ledger_rows =
        count_if_table_exists_opt(conn, "usage_ledger", "SELECT COUNT(*) FROM usage_ledger")?;
    let active_qa_nodes = count_if_table_exists_opt(
        conn,
        "qa_nodes",
        "SELECT COUNT(*) FROM qa_nodes WHERE state = 'active'",
    )?;
    let active_qa_leases = count_if_table_exists_opt(
        conn,
        "qa_job_leases",
        "SELECT COUNT(*) FROM qa_job_leases WHERE state = 'active'",
    )?;
    counts.bots = bots.unwrap_or(0);
    counts.conversations = conversations.unwrap_or(0);
    counts.open_bot_messages = open_bot_messages.unwrap_or(0);
    counts.rooms = rooms.unwrap_or(0);
    counts.usage_ledger_rows = usage_ledger_rows.unwrap_or(0);
    counts.active_qa_nodes = active_qa_nodes.unwrap_or(0);
    counts.active_qa_leases = active_qa_leases.unwrap_or(0);
    Ok(DoctorObservedTableCounts {
        bots,
        conversations,
        open_bot_messages,
        rooms,
        usage_ledger_rows,
        active_qa_nodes,
        active_qa_leases,
    })
}

fn collect_metadata_snapshot(conn: &Connection) -> DoctorMetadataSnapshot {
    DoctorMetadataSnapshot {
        automation_projects_updated_at: query_opt_string_if_col(
            conn,
            "automation_projects",
            "updated_at",
            "SELECT MAX(updated_at) FROM automation_projects",
        ),
        automation_schedules_updated_at: query_opt_string_if_col(
            conn,
            "automation_schedules",
            "updated_at",
            "SELECT MAX(updated_at) FROM automation_schedules",
        ),
        oldest_blob_pin_created_at: query_opt_i64_if_col(
            conn,
            "blob_pin",
            "created_at",
            "SELECT MIN(created_at) FROM blob_pin",
        ),
        latest_bot_conversation_created_at: query_opt_i64_if_col(
            conn,
            "bot_conversations",
            "created_at",
            "SELECT MAX(created_at) FROM bot_conversations",
        ),
        titled_bot_conversations: query_opt_u64_if_col(
            conn,
            "bot_conversations",
            "title",
            "SELECT COUNT(*) FROM bot_conversations WHERE title IS NOT NULL AND trim(title) != ''",
        ),
        latest_genui_block_updated_at: query_opt_i64_if_col(
            conn,
            "bot_genui_blocks",
            "updated_at",
            "SELECT MAX(updated_at) FROM bot_genui_blocks",
        ),
        latest_github_sync_updated_at: query_opt_string_if_col(
            conn,
            "github_sync_state",
            "updated_at",
            "SELECT MAX(updated_at) FROM github_sync_state",
        ),
        latest_history_purge_finished_ms: query_opt_i64_if_col(
            conn,
            "history_purge",
            "finished_ms",
            "SELECT MAX(finished_ms) FROM history_purge WHERE done = 1",
        ),
        oldest_projection_mark_updated_at: query_opt_i64_if_col(
            conn,
            "projection_mark",
            "updated_at",
            "SELECT MIN(updated_at) FROM projection_mark",
        ),
        latest_runner_state_updated_at: query_opt_string_if_col(
            conn,
            "runner_state",
            "updated_at",
            "SELECT MAX(updated_at) FROM runner_state",
        ),
        latest_runner_checkpoint_updated_at: query_opt_string_if_col(
            conn,
            "runner_stream_checkpoints",
            "updated_at",
            "SELECT MAX(updated_at) FROM runner_stream_checkpoints",
        ),
        max_runner_digest_event_seq: query_opt_i64_if_col(
            conn,
            "runner_stream_digests",
            "event_seq",
            "SELECT MAX(event_seq) FROM runner_stream_digests",
        ),
        oldest_runner_digest_recorded_at: query_opt_string_if_col(
            conn,
            "runner_stream_digests",
            "recorded_at",
            "SELECT MIN(recorded_at) FROM runner_stream_digests",
        ),
        latest_session_event_head_updated_at: query_opt_i64_if_col(
            conn,
            "session_event_head",
            "updated_at",
            "SELECT MAX(updated_at) FROM session_event_head",
        ),
        oldest_temp_blob_created_at: query_opt_i64_if_col(
            conn,
            "temp_blob",
            "created_at",
            "SELECT MIN(created_at) FROM temp_blob",
        ),
        oldest_unsettled_chain_pass_created_at: query_opt_i64_if_col(
            conn,
            "chain_pass",
            "created_at",
            "SELECT MIN(created_at) FROM chain_pass WHERE actual IS NULL",
        ),
        latest_settled_chain_pass_at: query_opt_i64_if_col(
            conn,
            "chain_pass",
            "settled_at",
            "SELECT MAX(settled_at) FROM chain_pass WHERE actual IS NOT NULL",
        ),
        rooms_pending_lease_retry: query_opt_u64_if_col(
            conn,
            "p4_rooms",
            "pending_is_lease_retry",
            "SELECT COUNT(*) FROM p4_rooms WHERE pending_is_lease_retry != 0",
        ),
        total_room_lease_retry_count: query_opt_u64_if_col(
            conn,
            "p4_rooms",
            "lease_retry_count",
            "SELECT COALESCE(SUM(lease_retry_count), 0) FROM p4_rooms",
        ),
        rooms_with_recent_route_timestamps: query_opt_u64_if_col(
            conn,
            "p4_rooms",
            "recent_route_timestamps_json",
            "SELECT COUNT(*) FROM p4_rooms WHERE trim(recent_route_timestamps_json) NOT IN ('', '[]')",
        ),
    }
}

fn has_table_column(conn: &Connection, table: &str, column: &str) -> bool {
    has_table(conn, table).unwrap_or(false)
        && table_columns(conn, table)
            .map(|cols| cols.contains(column))
            .unwrap_or(false)
}

fn query_opt_i64_if_col(conn: &Connection, table: &str, column: &str, sql: &str) -> Option<i64> {
    if !has_table_column(conn, table, column) {
        return None;
    }
    conn.query_row(sql, [], |row| row.get::<_, Option<i64>>(0))
        .optional()
        .ok()
        .flatten()
        .flatten()
}

fn query_opt_string_if_col(
    conn: &Connection,
    table: &str,
    column: &str,
    sql: &str,
) -> Option<String> {
    if !has_table_column(conn, table, column) {
        return None;
    }
    conn.query_row(sql, [], |row| row.get::<_, Option<String>>(0))
        .optional()
        .ok()
        .flatten()
        .flatten()
}

fn query_opt_u64_if_col(conn: &Connection, table: &str, column: &str, sql: &str) -> Option<u64> {
    if !has_table_column(conn, table, column) {
        return None;
    }
    query_count(conn, sql).ok()
}

fn count_if_table_exists_opt(
    conn: &Connection,
    table: &str,
    sql: &str,
) -> Result<Option<u64>, rusqlite::Error> {
    if !has_table(conn, table)? {
        return Ok(None);
    }
    query_count(conn, sql).map(Some)
}

fn query_count(conn: &Connection, sql: &str) -> Result<u64, rusqlite::Error> {
    let raw: i64 = conn.query_row(sql, [], |row| row.get(0))?;
    Ok(u64::try_from(raw.max(0)).unwrap_or(0))
}

fn has_table(conn: &Connection, name: &str) -> Result<bool, rusqlite::Error> {
    let hit: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 LIMIT 1",
            [name],
            |row| row.get(0),
        )
        .optional()?;
    Ok(hit.is_some())
}

fn table_columns(conn: &Connection, table: &str) -> Result<HashSet<String>, rusqlite::Error> {
    let mut stmt = conn.prepare(&format!(
        "PRAGMA table_info(\"{}\")",
        table.replace('"', "")
    ))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    let mut cols = HashSet::new();
    for row in rows {
        cols.insert(row?);
    }
    Ok(cols)
}

fn sidecar_path(db_path: &Path, suffix: &str) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn file_size_readonly(path: &Path) -> (bool, u64) {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => (true, meta.len()),
        _ => (false, 0),
    }
}

fn collect_storage_stats(db_path: &Path) -> DoctorStorageStats {
    let (db_exists, db_bytes) = file_size_readonly(db_path);
    let (wal_exists, wal_bytes) = file_size_readonly(&sidecar_path(db_path, "-wal"));
    let (shm_exists, shm_bytes) = file_size_readonly(&sidecar_path(db_path, "-shm"));
    let free_disk_bytes = probe_free_disk_bytes(db_path);
    DoctorStorageStats {
        db_bytes,
        db_bytes_observed: db_exists.then_some(db_bytes),
        wal_bytes,
        wal_bytes_observed: wal_exists.then_some(wal_bytes),
        shm_bytes,
        shm_bytes_observed: shm_exists.then_some(shm_bytes),
        wal_exists,
        shm_exists,
        free_disk_bytes,
    }
}

fn probe_free_disk_bytes(path: &Path) -> Option<u64> {
    let target = existing_ancestor(path)?;
    let mut child = Command::new("df")
        .arg("-Pk")
        .arg("--")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + DF_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                thread::sleep(DF_POLL_INTERVAL);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let mut stdout_buf = String::new();
    let stdout_pipe = child.stdout.take()?;
    let _ = stdout_pipe.take(16 * 1024).read_to_string(&mut stdout_buf);
    let data_line = stdout_buf
        .lines()
        .skip(1)
        .find(|line| !line.trim().is_empty())?;
    let cols: Vec<&str> = data_line.split_whitespace().collect();
    let avail_kib = cols.get(3)?.parse::<u64>().ok()?;
    Some(avail_kib.saturating_mul(1024))
}

fn existing_ancestor(path: &Path) -> Option<&Path> {
    let mut current = Some(path);
    while let Some(candidate) = current {
        if candidate.exists() {
            return Some(candidate);
        }
        current = candidate.parent();
    }
    None
}
