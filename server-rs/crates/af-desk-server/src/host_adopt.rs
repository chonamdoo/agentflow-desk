use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use af_desk_db::DbError;
use af_desk_db::rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use af_desk_db::storage_maintenance::{
    MemoryRestoreSnapshot, MemoryTombstoneSanitizationReport, StagedMemoryProjectionCleanup,
    VerifiedOfflineServerLock, apply_migrations_to_staged_db_path,
    read_live_memory_restore_snapshot, reconcile_staged_memory_tombstones,
    restore_offline_verified_backup_staged,
};
use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::config::{HostMode, LOCK_HOME_ENV_VAR, paths_refer_to_same_dir, trim_ecma_whitespace};
use crate::lock::DeskServerLock;

const BOT_RUNTIME_STATE_FILENAME: &str = "bot-runtime-state.json";
const AGENTFLOW_DB_FILENAME: &str = "agentflow.db";
const INSTALL_TOKEN_FILENAME: &str = "install-token";
const REMOTE_ACCESS_FILENAME: &str = "remote-access.json";
const SERVER_JSON_FILENAME: &str = "server.json";
const SQLITE_HEADER_MAGIC: &[u8; 16] = b"SQLite format 3\0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostAdoptErrorCode {
    ServerLockHeld,
    GlobalHoldNotDrained,
    AdoptStagingFailed,
    AdoptVerificationFailed,
}

impl HostAdoptErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ServerLockHeld => "server_lock_held",
            Self::GlobalHoldNotDrained => "global_hold_not_drained",
            Self::AdoptStagingFailed => "adopt_staging_failed",
            Self::AdoptVerificationFailed => "adopt_verification_failed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct HostAdoptError {
    pub code: HostAdoptErrorCode,
    pub message: String,
}

impl HostAdoptError {
    pub fn new(code: HostAdoptErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for HostAdoptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for HostAdoptError {}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptGlobalHold {
    pub mode: Option<String>,
    pub drained: Option<bool>,
}

pub type ModeWriter = Box<dyn FnOnce(HostMode) -> Result<(), String> + Send>;
pub type StageCommitHook = Box<dyn FnOnce(&Path) -> Result<(), String> + Send>;

pub struct AdoptRestoredHostOptions {
    pub home_dir: PathBuf,
    pub lock_home: Option<PathBuf>,
    pub global_hold: Option<AdoptGlobalHold>,
    pub mode_file: Option<PathBuf>,
    pub migrations_dir: Option<PathBuf>,
    pub write_mode: Option<ModeWriter>,
    pub min_policy_epochs: BTreeMap<String, i64>,
    pub min_estop_active: bool,
    pub min_estop_epoch: i64,
    pub now_ms: Option<i64>,
    pub on_before_stage_commit: Option<StageCommitHook>,
}

impl AdoptRestoredHostOptions {
    pub fn new(home_dir: PathBuf, global_hold: Option<AdoptGlobalHold>) -> Self {
        Self {
            home_dir,
            lock_home: None,
            global_hold,
            mode_file: None,
            migrations_dir: None,
            write_mode: None,
            min_policy_epochs: BTreeMap::new(),
            min_estop_active: false,
            min_estop_epoch: 0,
            now_ms: None,
            on_before_stage_commit: None,
        }
    }
}

pub struct OfflineBackupRestoreOptions {
    pub home_dir: PathBuf,
    pub lock_home: Option<PathBuf>,
    pub backup_path: PathBuf,
    pub migrations_dir: Option<PathBuf>,
    pub now_ms: Option<i64>,
}

impl OfflineBackupRestoreOptions {
    pub fn new(home_dir: PathBuf, backup_path: PathBuf) -> Self {
        Self {
            home_dir,
            lock_home: None,
            backup_path,
            migrations_dir: None,
            now_ms: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineBackupRestoreResult {
    pub ok: bool,
    pub restored: bool,
    pub db_path: PathBuf,
    pub backup_path: PathBuf,
    pub sqlite_sanitization: SqliteRestoreSanitizationReport,
    pub memory_tombstone_sanitization: MemoryTombstoneSanitizationReport,
    pub estop_active: bool,
    pub estop_epoch: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SqliteRestoreSanitizationReport {
    pub sanitized_desk_db: bool,
    pub bumped_bot_epochs: BTreeMap<String, i64>,
    pub bumped_room_epochs: BTreeMap<String, i64>,
    pub voided_approvals: u64,
    pub voided_tickets: u64,
    pub uncertain_vault_uses: u64,
    pub paused_routines: u64,
    pub estopped_runs: u64,
    pub uncertain_run_steps: u64,
    pub cancelled_delegations: u64,
    pub estopped_rooms: u64,
    pub halted_room_chains: u64,
    pub saturated_guard_ledgers: u64,
    #[serde(default)]
    pub revoked_restored_mcp_tokens: u64,
    #[serde(default)]
    pub archived_restored_provider_accounts: u64,
    #[serde(default)]
    pub carried_forward_key_generations: u64,
    #[serde(default)]
    pub reset_restored_key_registrations: u64,
    #[serde(default)]
    pub revoked_personal_web_sessions: u64,
    #[serde(default)]
    pub voided_personal_action_approvals: u64,
    #[serde(default)]
    pub uncertain_personal_actions: u64,
    #[serde(default)]
    pub revoked_personal_connections: u64,
    #[serde(default)]
    pub personal_restore_paused: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QaAdoptSanitizationReport {
    pub unknown_attempts: u64,
    pub cleared_leases: u64,
    pub voided_requests: u64,
    pub revoked_nodes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdoptRestoredHostResult {
    pub ok: bool,
    pub mode: HostMode,
    pub db_path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sqlite_sanitization: Option<SqliteRestoreSanitizationReport>,
    pub qa_sanitization: QaAdoptSanitizationReport,
    pub install_token_reissued: bool,
    pub runner_token_reissued: bool,
    pub sessions_wiped: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_access_reset_backup: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSafetyBot {
    pub bot_id: String,
    pub policy_epoch: i64,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSafetyRecord {
    pub status: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSafetySnapshot {
    #[serde(default)]
    pub bots: Vec<RestoreSafetyBot>,
    #[serde(default)]
    pub approvals: Vec<RestoreSafetyRecord>,
    #[serde(default)]
    pub tickets: Vec<RestoreSafetyRecord>,
    #[serde(default)]
    pub vault_uses: Vec<RestoreSafetyRecord>,
    #[serde(default)]
    pub routines: Vec<RestoreSafetyRecord>,
}

pub fn apply_post_restore_safety_state(
    snapshot: RestoreSafetySnapshot,
    live_policy_epochs: &BTreeMap<String, i64>,
) -> Result<RestoreSafetySnapshot, HostAdoptError> {
    for (bot_id, epoch) in live_policy_epochs {
        if *epoch < 0 {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Invalid policy epoch for {bot_id}: {epoch}"),
            ));
        }
    }

    let bots = snapshot
        .bots
        .into_iter()
        .map(|mut bot| {
            let live_epoch = live_policy_epochs.get(&bot.bot_id).copied().unwrap_or(0);
            bot.policy_epoch = bot.policy_epoch.max(live_epoch) + 1;
            bot
        })
        .collect();

    let approvals = snapshot
        .approvals
        .into_iter()
        .map(|mut rec| {
            if rec.status == "pending" {
                rec.status = "void".to_string();
            }
            rec
        })
        .collect();

    let tickets = snapshot
        .tickets
        .into_iter()
        .map(|mut rec| {
            if rec.status == "pending" {
                rec.status = "void".to_string();
            }
            rec
        })
        .collect();

    let vault_uses = snapshot
        .vault_uses
        .into_iter()
        .map(|mut rec| {
            if rec.status == "pending" || rec.status == "claimed" {
                rec.status = "uncertain".to_string();
            }
            rec
        })
        .collect();

    let routines = snapshot
        .routines
        .into_iter()
        .map(|mut rec| {
            rec.status = "paused".to_string();
            rec
        })
        .collect();

    Ok(RestoreSafetySnapshot {
        bots,
        approvals,
        tickets,
        vault_uses,
        routines,
    })
}

pub fn assert_global_hold_drained(hold: Option<&AdoptGlobalHold>) -> Result<(), HostAdoptError> {
    match hold {
        Some(h) if h.mode.as_deref() == Some("pause") && h.drained == Some(true) => Ok(()),
        other => {
            let mode = other.and_then(|h| h.mode.as_deref()).unwrap_or("null");
            let drained = other
                .and_then(|h| h.drained)
                .map(|b| b.to_string())
                .unwrap_or_else(|| "null".to_string());
            Err(HostAdoptError::new(
                HostAdoptErrorCode::GlobalHoldNotDrained,
                format!(
                    "Refusing host adopt: global hold must be {{ mode: \"pause\", drained: true }} (got mode={mode}, drained={drained})"
                ),
            ))
        }
    }
}

struct StageDirGuard {
    path: PathBuf,
}

impl StageDirGuard {
    pub fn create(parent: &Path) -> Result<Self, HostAdoptError> {
        let name = format!(".af-adopt-stage-{}-{}", std::process::id(), Uuid::new_v4());
        let path = parent.join(name);
        fs::create_dir(&path).map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to create adopt staging directory: {err}"),
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(err) = fs::set_permissions(&path, fs::Permissions::from_mode(0o700)) {
                let _ = fs::remove_dir_all(&path);
                return Err(HostAdoptError::new(
                    HostAdoptErrorCode::AdoptStagingFailed,
                    format!(
                        "Failed to set permissions on adopt staging directory '{}': {err}",
                        path.display()
                    ),
                ));
            }
        }
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for StageDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Default)]
pub(crate) struct DbSafetySnapshot {
    pub(crate) epochs: BTreeMap<String, i64>,
    pub(crate) estop_active: bool,
    pub(crate) estop_epoch: i64,
}

fn absolutize_dir(path: &Path) -> PathBuf {
    if path.is_relative() {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    } else {
        path.to_path_buf()
    }
}

pub fn resolve_adopt_lock_home(explicit: Option<&Path>, home_dir: &Path) -> PathBuf {
    if let Some(dir) = explicit
        && !dir.as_os_str().is_empty()
    {
        return absolutize_dir(dir);
    }
    if let Ok(env_lock) = std::env::var(LOCK_HOME_ENV_VAR) {
        let trimmed = trim_ecma_whitespace(&env_lock);
        if !trimmed.is_empty() {
            return absolutize_dir(Path::new(trimmed));
        }
    }
    absolutize_dir(home_dir)
}

fn acquire_adopt_locks(
    abs_lock_home: &Path,
    abs_home: &Path,
) -> Result<Vec<DeskServerLock>, HostAdoptError> {
    let mut locks = Vec::with_capacity(2);
    let primary = DeskServerLock::acquire(abs_lock_home)
        .map_err(|err| HostAdoptError::new(HostAdoptErrorCode::ServerLockHeld, err.to_string()))?;
    locks.push(primary);
    if !paths_refer_to_same_dir(abs_lock_home, abs_home) {
        let secondary = DeskServerLock::acquire(abs_home).map_err(|err| {
            HostAdoptError::new(HostAdoptErrorCode::ServerLockHeld, err.to_string())
        })?;
        locks.push(secondary);
    }
    Ok(locks)
}

pub fn adopt_restored_host(
    opts: AdoptRestoredHostOptions,
) -> Result<AdoptRestoredHostResult, HostAdoptError> {
    assert_global_hold_drained(opts.global_hold.as_ref())?;

    let abs_home = absolutize_dir(&opts.home_dir);
    let abs_lock_home = resolve_adopt_lock_home(opts.lock_home.as_deref(), &abs_home);

    fs::create_dir_all(&abs_home).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!(
                "Failed to prepare home directory '{}': {err}",
                abs_home.display()
            ),
        )
    })?;
    if !paths_refer_to_same_dir(&abs_lock_home, &abs_home) {
        fs::create_dir_all(&abs_lock_home).map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!(
                    "Failed to prepare lock home directory '{}': {err}",
                    abs_lock_home.display()
                ),
            )
        })?;
    }

    let _locks = acquire_adopt_locks(&abs_lock_home, &abs_home)?;

    let now_dt = opts
        .now_ms
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .unwrap_or_else(Utc::now);
    let now_ms = now_dt.timestamp_millis();
    let now_iso = now_dt.to_rfc3339_opts(SecondsFormat::Millis, true);

    let stage_dir = StageDirGuard::create(&abs_home)?;

    let db_path = abs_home.join(AGENTFLOW_DB_FILENAME);
    let runtime_state_path = abs_home.join(BOT_RUNTIME_STATE_FILENAME);
    let token_path = abs_home.join(INSTALL_TOKEN_FILENAME);
    let runner_lock_path = abs_home.join("runner").join("runner.json");
    let remote_access_path = abs_home.join(REMOTE_ACCESS_FILENAME);
    let server_json_path = abs_home.join(SERVER_JSON_FILENAME);

    let pre_state = if db_path.is_file() {
        read_db_safety_snapshot(&db_path)?
    } else {
        DbSafetySnapshot::default()
    };
    let pre_memory_snapshot = if db_path.is_file() {
        read_live_memory_restore_snapshot(&db_path).map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to read live memory tombstone snapshot: {err}"),
            )
        })?
    } else {
        MemoryRestoreSnapshot::default()
    };

    let merged_epochs = merge_epoch_maps(&pre_state.epochs, &opts.min_policy_epochs)?;
    let merged_estop_active = pre_state.estop_active || opts.min_estop_active;
    let merged_estop_epoch = pre_state.estop_epoch.max(opts.min_estop_epoch.max(0));

    let staged_runtime_state_path = if runtime_state_path.is_file() {
        let raw = fs::read_to_string(&runtime_state_path).map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to read {BOT_RUNTIME_STATE_FILENAME}: {err}"),
            )
        })?;
        let parsed: RestoreSafetySnapshot = serde_json::from_str(&raw).map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Invalid {BOT_RUNTIME_STATE_FILENAME}: {err}"),
            )
        })?;
        let sanitized = apply_post_restore_safety_state(parsed, &merged_epochs)?;
        let encoded = format!(
            "{}\n",
            serde_json::to_string_pretty(&sanitized).map_err(|err| {
                HostAdoptError::new(
                    HostAdoptErrorCode::AdoptStagingFailed,
                    format!("Failed to encode sanitized runtime state: {err}"),
                )
            })?
        );
        let staged_path = stage_dir.path().join(BOT_RUNTIME_STATE_FILENAME);
        atomic_write_file_durable(&staged_path, encoded.as_bytes(), 0o600)?;
        Some(staged_path)
    } else {
        None
    };

    let mut sqlite_sanitization = None;
    let mut qa_sanitization = QaAdoptSanitizationReport::default();
    let staged_db_path = if db_path.is_file() {
        let staged_path = stage_dir.path().join(AGENTFLOW_DB_FILENAME);
        create_sqlite_online_snapshot(&db_path, &staged_path)?;
        let has_drizzle_or_memory_tables = {
            let ro = Connection::open_with_flags(&staged_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(sqlite_stage_err)?;
            let tables = list_sqlite_tables(&ro)?;
            tables.contains("__drizzle_migrations") || tables.contains("bot_memory_tombstones")
        };
        if has_drizzle_or_memory_tables {
            apply_migrations_to_staged_db_path(&staged_path, opts.migrations_dir.as_deref())
                .map_err(|err| {
                    HostAdoptError::new(
                        HostAdoptErrorCode::AdoptStagingFailed,
                        format!("Failed to apply official Drizzle migrations during adopt: {err}"),
                    )
                })?;
        }
        sqlite_sanitization = Some(sanitize_and_verify_restored_desk_db(
            &staged_path,
            &merged_epochs,
            merged_estop_active,
            merged_estop_epoch,
            now_ms,
        )?);
        if let Some(report) = sqlite_sanitization.as_mut() {
            sanitize_restored_credentials(&staged_path, None, now_ms, report)?;
        }
        if has_drizzle_or_memory_tables || !pre_memory_snapshot.tombstones.is_empty() {
            reconcile_staged_memory_tombstones(&staged_path, &pre_memory_snapshot).map_err(
                |err| {
                    HostAdoptError::new(
                        HostAdoptErrorCode::AdoptVerificationFailed,
                        format!("Failed to reconcile memory tombstones during adopt: {err}"),
                    )
                },
            )?;
        }
        qa_sanitization = sanitize_and_verify_qa_tables(&staged_path, &now_iso)?;
        fsync_file(&staged_path)?;
        Some(staged_path)
    } else {
        None
    };

    if let Some(hook) = opts.on_before_stage_commit {
        let target = staged_db_path
            .as_deref()
            .unwrap_or_else(|| stage_dir.path());
        hook(target)
            .map_err(|msg| HostAdoptError::new(HostAdoptErrorCode::AdoptStagingFailed, msg))?;
    }

    let mut staged_memory_projections =
        StagedMemoryProjectionCleanup::stage(&abs_home, &Uuid::new_v4().to_string()).map_err(
            |err| {
                HostAdoptError::new(
                    HostAdoptErrorCode::AdoptStagingFailed,
                    format!("Failed to stage projected MEMORY.md cleanup: {err}"),
                )
            },
        )?;

    if let Some(staged_path) = staged_db_path {
        if let Err(err) = checkpoint_and_clear_source_db_sidecars(&db_path) {
            staged_memory_projections.rollback();
            return Err(err);
        }
        let fallback_path = abs_home.join(format!(
            "{AGENTFLOW_DB_FILENAME}.adopt-{}.bak",
            Uuid::new_v4()
        ));
        if let Err(err) = fs::copy(&db_path, &fallback_path)
            .map_err(|io| {
                HostAdoptError::new(
                    HostAdoptErrorCode::AdoptStagingFailed,
                    format!("Failed to snapshot original database before adopt swap: {io}"),
                )
            })
            .and_then(|_| fsync_file(&fallback_path))
        {
            staged_memory_projections.rollback();
            let _ = fs::remove_file(&fallback_path);
            return Err(err);
        }
        if let Err(err) = fs::rename(&staged_path, &db_path) {
            staged_memory_projections.rollback();
            let _ = fs::remove_file(&fallback_path);
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to commit staged database: {err}"),
            ));
        }
        if let Err(err) =
            remove_sqlite_sidecars_strict(&db_path).and_then(|()| fsync_directory(&abs_home))
        {
            if fs::rename(&fallback_path, &db_path).is_ok() {
                let _ = fsync_directory(&abs_home);
                staged_memory_projections.rollback();
            } else {
                staged_memory_projections.commit();
            }
            return Err(err);
        }
        staged_memory_projections.commit();
        let _ = fs::remove_file(&fallback_path);
    } else {
        staged_memory_projections.commit();
    }

    if let Some(staged_runtime) = staged_runtime_state_path {
        fs::rename(&staged_runtime, &runtime_state_path).map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to commit staged runtime state: {err}"),
            )
        })?;
        fsync_directory(&abs_home)?;
    }

    purge_personal_web_sessions_dir(&abs_home)?;

    let fresh_install_token = generate_secure_token()?;
    atomic_write_file_durable(
        &token_path,
        format!("{fresh_install_token}\n").as_bytes(),
        0o600,
    )?;
    reissue_runner_lock_token(&runner_lock_path, &now_iso)?;

    let (sessions_wiped, remote_access_reset_backup) =
        wipe_remote_access_sessions(&remote_access_path, now_dt)?;
    let _ = fs::remove_file(&server_json_path);

    if let Some(write_mode) = opts.write_mode {
        write_mode(HostMode::BootHold)
            .map_err(|msg| HostAdoptError::new(HostAdoptErrorCode::AdoptStagingFailed, msg))?;
    } else if let Some(mode_file) = opts.mode_file {
        atomic_write_file_durable(&mode_file, b"boot-hold\n", 0o644)?;
    }

    Ok(AdoptRestoredHostResult {
        ok: true,
        mode: HostMode::BootHold,
        db_path,
        sqlite_sanitization,
        qa_sanitization,
        install_token_reissued: true,
        runner_token_reissued: true,
        sessions_wiped,
        remote_access_reset_backup,
    })
}

fn purge_personal_web_sessions_dir(abs_home: &Path) -> Result<(), HostAdoptError> {
    let personal_web_sessions_dir = abs_home.join("personal-web-sessions");
    if !personal_web_sessions_dir.exists() {
        return Ok(());
    }
    fs::remove_dir_all(&personal_web_sessions_dir).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!(
                "Failed to remove personal-web-sessions directory '{}': {err}",
                personal_web_sessions_dir.display()
            ),
        )
    })?;
    fsync_directory(abs_home)
}

pub fn restore_backup_offline(
    opts: OfflineBackupRestoreOptions,
) -> Result<OfflineBackupRestoreResult, HostAdoptError> {
    let abs_home = absolutize_dir(&opts.home_dir);
    let abs_lock_home = resolve_adopt_lock_home(opts.lock_home.as_deref(), &abs_home);
    let abs_backup = absolutize_dir(&opts.backup_path);

    fs::create_dir_all(&abs_home).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!(
                "Failed to prepare home directory '{}': {err}",
                abs_home.display()
            ),
        )
    })?;
    if !paths_refer_to_same_dir(&abs_lock_home, &abs_home) {
        fs::create_dir_all(&abs_lock_home).map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!(
                    "Failed to prepare lock home directory '{}': {err}",
                    abs_lock_home.display()
                ),
            )
        })?;
    }

    let locks = acquire_adopt_locks(&abs_lock_home, &abs_home)?;
    let mut verified_locks = Vec::with_capacity(locks.len());
    for lock in &locks {
        let verified = VerifiedOfflineServerLock::verify_owned_lock_file(lock.lock_path())
            .map_err(|err| {
                HostAdoptError::new(HostAdoptErrorCode::ServerLockHeld, err.to_string())
            })?;
        verified_locks.push(verified);
    }
    let primary_verified = verified_locks.first().ok_or_else(|| {
        HostAdoptError::new(
            HostAdoptErrorCode::ServerLockHeld,
            "Failed to acquire desk.server.lock for offline restore",
        )
    })?;

    let now_ms = opts.now_ms.unwrap_or_else(|| Utc::now().timestamp_millis());
    let db_path = abs_home.join(AGENTFLOW_DB_FILENAME);

    let (sqlite_sanitization, memory_tombstone_sanitization) =
        restore_offline_verified_backup_staged(
            primary_verified,
            &db_path,
            &abs_backup,
            opts.migrations_dir.as_deref(),
            |live_db, staged_db| {
                let to_db_err = |err: HostAdoptError| match err.code {
                    HostAdoptErrorCode::AdoptVerificationFailed => DbError::Conflict {
                        code: "backup_verification_failed",
                        message: err.message,
                    },
                    _ => DbError::InvalidInput {
                        code: "backup_restore_failed",
                        message: err.message,
                    },
                };
                let (live_snapshot, live_credentials) = if live_db.is_file() {
                    let safety =
                        read_db_safety_snapshot(live_db).map_err(|err| DbError::Conflict {
                            code: "backup_restore_failed",
                            message: err.message,
                        })?;
                    let credentials = read_live_credential_snapshot(live_db).map_err(|err| {
                        DbError::Conflict {
                            code: "backup_restore_failed",
                            message: err.message,
                        }
                    })?;
                    (safety, Some(credentials))
                } else {
                    (DbSafetySnapshot::default(), None)
                };
                let mut report = sanitize_and_verify_restored_desk_db(
                    staged_db,
                    &live_snapshot.epochs,
                    live_snapshot.estop_active,
                    live_snapshot.estop_epoch,
                    now_ms,
                )
                .map_err(to_db_err)?;
                sanitize_restored_credentials(
                    staged_db,
                    live_credentials.as_ref(),
                    now_ms,
                    &mut report,
                )
                .map_err(to_db_err)?;
                Ok(report)
            },
        )
        .map_err(|err| match err {
            DbError::Conflict {
                code: "server_lock_required",
                message,
            } => HostAdoptError::new(HostAdoptErrorCode::ServerLockHeld, message),
            DbError::Conflict {
                code: "backup_verification_failed",
                message,
            } => HostAdoptError::new(HostAdoptErrorCode::AdoptVerificationFailed, message),
            other => HostAdoptError::new(HostAdoptErrorCode::AdoptStagingFailed, other.to_string()),
        })?;

    for lock in &verified_locks {
        lock.verify_still_owned().map_err(|err| {
            HostAdoptError::new(HostAdoptErrorCode::ServerLockHeld, err.to_string())
        })?;
    }

    purge_personal_web_sessions_dir(&abs_home)?;

    let post_state = read_db_safety_snapshot(&db_path)?;
    Ok(OfflineBackupRestoreResult {
        ok: true,
        restored: true,
        db_path,
        backup_path: abs_backup,
        sqlite_sanitization,
        memory_tombstone_sanitization,
        estop_active: post_state.estop_active,
        estop_epoch: post_state.estop_epoch,
    })
}

fn merge_epoch_maps(
    base: &BTreeMap<String, i64>,
    extra: &BTreeMap<String, i64>,
) -> Result<BTreeMap<String, i64>, HostAdoptError> {
    let mut merged = base.clone();
    for (bot_id, value) in extra {
        if *value < 0 {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Invalid minPolicyEpochs value for {bot_id}: {value}"),
            ));
        }
        let next = merged.get(bot_id).copied().unwrap_or(0).max(*value);
        merged.insert(bot_id.clone(), next);
    }
    Ok(merged)
}

fn generate_secure_token() -> Result<String, HostAdoptError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to generate secure token: {err}"),
        )
    })?;
    Ok(encode_hex(&bytes))
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn fsync_file(path: &Path) -> Result<(), HostAdoptError> {
    let file = File::open(path).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to open '{}' for fsync: {err}", path.display()),
        )
    })?;
    file.sync_all().map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to fsync '{}': {err}", path.display()),
        )
    })
}

fn fsync_directory(dir: &Path) -> Result<(), HostAdoptError> {
    let file = File::open(dir).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!(
                "Failed to open directory '{}' for fsync: {err}",
                dir.display()
            ),
        )
    })?;
    if let Err(err) = file.sync_all() {
        let ignore = matches!(
            err.raw_os_error(),
            Some(libc::EINVAL | libc::EBADF | libc::EISDIR)
        );
        if !ignore {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to fsync directory '{}': {err}", dir.display()),
            ));
        }
    }
    Ok(())
}

pub fn atomic_write_file_durable(
    target_path: &Path,
    content: &[u8],
    mode: u32,
) -> Result<(), HostAdoptError> {
    let dir = target_path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to create directory '{}': {err}", dir.display()),
        )
    })?;
    let file_name = target_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp_path = dir.join(format!(
        "{file_name}.adopt-{}-{}.tmp",
        std::process::id(),
        Uuid::new_v4()
    ));

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    let _ = mode;

    let mut file = options.open(&tmp_path).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to create temp file '{}': {err}", tmp_path.display()),
        )
    })?;

    if let Err(err) = file.write_all(content).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp_path);
        return Err(HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to write temp file '{}': {err}", tmp_path.display()),
        ));
    }
    drop(file);

    if let Err(err) = fs::rename(&tmp_path, target_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to commit '{}': {err}", target_path.display()),
        ));
    }
    fsync_directory(dir)
}

fn remove_sqlite_sidecars_strict(db_path: &Path) -> Result<(), HostAdoptError> {
    let base = db_path.as_os_str().to_string_lossy();
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = PathBuf::from(format!("{base}{suffix}"));
        if let Err(err) = fs::remove_file(&sidecar)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!(
                    "Failed to remove SQLite sidecar '{}': {err}",
                    sidecar.display()
                ),
            ));
        }
    }
    Ok(())
}

fn checkpoint_and_clear_source_db_sidecars(db_path: &Path) -> Result<(), HostAdoptError> {
    if db_path.is_file() {
        let conn = Connection::open(db_path).map_err(sqlite_stage_err)?;
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000;
             PRAGMA wal_checkpoint(TRUNCATE);
             PRAGMA journal_mode = DELETE;",
        )
        .map_err(sqlite_stage_err)?;
    }
    remove_sqlite_sidecars_strict(db_path)
}

fn remove_sqlite_sidecars(db_path: &Path) {
    let _ = remove_sqlite_sidecars_strict(db_path);
}

fn verify_sqlite_header(path: &Path) -> Result<(), HostAdoptError> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to open database '{}': {err}", path.display()),
        )
    })?;
    let meta = file.metadata().map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to stat database '{}': {err}", path.display()),
        )
    })?;
    if !meta.is_file() || meta.len() < SQLITE_HEADER_MAGIC.len() as u64 {
        return Err(HostAdoptError::new(
            HostAdoptErrorCode::AdoptVerificationFailed,
            "Restored database is not a valid SQLite file",
        ));
    }
    let mut header = [0u8; 16];
    file.read_exact(&mut header).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to read SQLite header: {err}"),
        )
    })?;
    if &header != SQLITE_HEADER_MAGIC {
        return Err(HostAdoptError::new(
            HostAdoptErrorCode::AdoptVerificationFailed,
            "Restored database header does not match SQLite format",
        ));
    }
    Ok(())
}

fn create_sqlite_online_snapshot(source_db: &Path, target_db: &Path) -> Result<(), HostAdoptError> {
    let conn = Connection::open_with_flags(source_db, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(
        |err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to open source database: {err}"),
            )
        },
    )?;
    conn.execute_batch("PRAGMA busy_timeout = 5000;")
        .map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to configure source database: {err}"),
            )
        })?;
    let escaped = target_db.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{escaped}';"))
        .map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to snapshot database into staging: {err}"),
            )
        })
}

fn list_sqlite_tables(conn: &Connection) -> Result<HashSet<String>, HostAdoptError> {
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .map_err(sqlite_stage_err)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sqlite_stage_err)?;
    let mut tables = HashSet::new();
    for row in rows {
        tables.insert(row.map_err(sqlite_stage_err)?);
    }
    Ok(tables)
}

fn list_sqlite_columns(conn: &Connection, table: &str) -> Result<HashSet<String>, HostAdoptError> {
    let safe_table = table.replace('"', "");
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info(\"{safe_table}\")"))
        .map_err(sqlite_stage_err)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(sqlite_stage_err)?;
    let mut cols = HashSet::new();
    for row in rows {
        cols.insert(row.map_err(sqlite_stage_err)?);
    }
    Ok(cols)
}

fn require_sqlite_columns(
    conn: &Connection,
    table: &str,
    required: &[&str],
) -> Result<HashSet<String>, HostAdoptError> {
    let cols = list_sqlite_columns(conn, table)?;
    for col in required {
        if !cols.contains(*col) {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptVerificationFailed,
                format!(
                    "Post-restore sanitization failed closed: table {table} missing required column {col}"
                ),
            ));
        }
    }
    Ok(cols)
}

fn assert_quick_check_ok(conn: &Connection) -> Result<(), HostAdoptError> {
    let mut stmt = conn
        .prepare("PRAGMA quick_check")
        .map_err(sqlite_verify_err)?;
    let rows: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sqlite_verify_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sqlite_verify_err)?;
    if rows.len() != 1 || rows[0] != "ok" {
        return Err(HostAdoptError::new(
            HostAdoptErrorCode::AdoptVerificationFailed,
            "Restored database failed SQLite PRAGMA quick_check",
        ));
    }
    Ok(())
}

fn is_estop_flag_value(raw: Option<&str>) -> bool {
    matches!(raw, Some("1" | "true" | "on"))
}

pub(crate) fn read_db_safety_snapshot(db_path: &Path) -> Result<DbSafetySnapshot, HostAdoptError> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sqlite_stage_err)?;
    conn.execute_batch("PRAGMA busy_timeout = 5000;")
        .map_err(sqlite_stage_err)?;
    let tables = list_sqlite_tables(&conn)?;
    let mut snapshot = DbSafetySnapshot::default();

    if tables.contains("bots") {
        let mut stmt = conn
            .prepare("SELECT bot_id, policy_epoch FROM bots")
            .map_err(sqlite_stage_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(sqlite_stage_err)?;
        for row in rows {
            let (bot_id, epoch) = row.map_err(sqlite_stage_err)?;
            if epoch >= 0 {
                let next = snapshot
                    .epochs
                    .get(&bot_id)
                    .copied()
                    .unwrap_or(0)
                    .max(epoch);
                snapshot.epochs.insert(bot_id, next);
            }
        }
    }

    if tables.contains("desk_flags") {
        let estop: Option<String> = conn
            .query_row(
                "SELECT value FROM desk_flags WHERE key = 'estop'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(sqlite_stage_err)?;
        if is_estop_flag_value(estop.as_deref()) {
            snapshot.estop_active = true;
        }
        let epoch_raw: Option<String> = conn
            .query_row(
                "SELECT value FROM desk_flags WHERE key = 'estop_epoch'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(sqlite_stage_err)?;
        if let Some(parsed) = epoch_raw.and_then(|s| s.parse::<i64>().ok())
            && parsed >= 0
        {
            snapshot.estop_epoch = snapshot.estop_epoch.max(parsed);
        }
    }

    Ok(snapshot)
}

#[derive(Debug, Default)]
pub(crate) struct LiveCredentialSnapshot {
    active_account_ids: HashSet<String>,
    key_generations: BTreeMap<String, (i64, Option<String>)>,
    has_any_account_history: bool,
    revoked_personal_connections: BTreeMap<String, i64>,
}

const PROVIDER_ACCOUNT_KEY_GENERATIONS_DDL: &str =
    "CREATE TABLE `provider_account_key_generations` (
\t`account_id` text PRIMARY KEY,
\t`generation` integer NOT NULL,
\t`registration_id` text,
\tCONSTRAINT `provider_account_key_generations_positive_chk` CHECK(`generation` >= 1)
);";

const KEY_GENERATION_COLUMNS: [&str; 3] = ["account_id", "generation", "registration_id"];

pub(crate) fn read_live_credential_snapshot(
    db_path: &Path,
) -> Result<LiveCredentialSnapshot, HostAdoptError> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sqlite_stage_err)?;
    conn.execute_batch("PRAGMA busy_timeout = 5000;")
        .map_err(sqlite_stage_err)?;
    let tables = list_sqlite_tables(&conn)?;
    let mut snapshot = LiveCredentialSnapshot::default();

    if tables.contains("provider_accounts") {
        require_sqlite_columns(&conn, "provider_accounts", &["id", "archived_at"])?;
        let mut stmt = conn
            .prepare("SELECT id, archived_at IS NULL FROM provider_accounts")
            .map_err(sqlite_stage_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?))
            })
            .map_err(sqlite_stage_err)?;
        for row in rows {
            let (account_id, active) = row.map_err(sqlite_stage_err)?;
            snapshot.has_any_account_history = true;
            if active {
                snapshot.active_account_ids.insert(account_id);
            }
        }
    }

    if tables.contains("provider_account_key_generations") {
        require_sqlite_columns(
            &conn,
            "provider_account_key_generations",
            &KEY_GENERATION_COLUMNS,
        )?;
        let mut stmt = conn
            .prepare(
                "SELECT account_id, generation, registration_id FROM provider_account_key_generations",
            )
            .map_err(sqlite_stage_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(sqlite_stage_err)?;
        for row in rows {
            let (account_id, generation, registration_id) = row.map_err(sqlite_stage_err)?;
            snapshot.has_any_account_history = true;
            snapshot
                .key_generations
                .insert(account_id, (generation, registration_id));
        }
    }

    if tables.contains("personal_connections") {
        let mut stmt = conn
            .prepare("SELECT id, version FROM personal_connections WHERE status <> 'active'")
            .map_err(sqlite_stage_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(sqlite_stage_err)?;
        for row in rows {
            let (conn_id, version) = row.map_err(sqlite_stage_err)?;
            snapshot
                .revoked_personal_connections
                .entry(conn_id)
                .and_modify(|v| *v = (*v).max(version))
                .or_insert(version);
        }
    }

    Ok(snapshot)
}

fn live_with_account_history(
    live: Option<&LiveCredentialSnapshot>,
) -> Option<&LiveCredentialSnapshot> {
    live.filter(|snapshot| snapshot.has_any_account_history)
}

fn read_staged_key_generations(conn: &Connection) -> Result<BTreeMap<String, i64>, HostAdoptError> {
    let mut stmt = conn
        .prepare("SELECT account_id, generation FROM provider_account_key_generations")
        .map_err(sqlite_stage_err)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(sqlite_stage_err)?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (account_id, generation) = row.map_err(sqlite_stage_err)?;
        out.insert(account_id, generation);
    }
    Ok(out)
}

fn read_staged_account_ids(
    conn: &Connection,
    active_only: bool,
) -> Result<BTreeSet<String>, HostAdoptError> {
    let sql = if active_only {
        "SELECT id FROM provider_accounts WHERE archived_at IS NULL"
    } else {
        "SELECT id FROM provider_accounts"
    };
    let mut stmt = conn.prepare(sql).map_err(sqlite_stage_err)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sqlite_stage_err)?;
    let mut ids = BTreeSet::new();
    for row in rows {
        ids.insert(row.map_err(sqlite_stage_err)?);
    }
    Ok(ids)
}

fn ensure_staged_key_generations_table(
    conn: &Connection,
    tables: &mut HashSet<String>,
) -> Result<(), HostAdoptError> {
    if !tables.contains("provider_account_key_generations") {
        conn.execute_batch(PROVIDER_ACCOUNT_KEY_GENERATIONS_DDL)
            .map_err(sqlite_stage_err)?;
        tables.insert("provider_account_key_generations".to_string());
    }
    require_sqlite_columns(
        conn,
        "provider_account_key_generations",
        &KEY_GENERATION_COLUMNS,
    )?;
    Ok(())
}

fn bump_staged_key_generation(conn: &Connection, account_id: &str) -> Result<i64, HostAdoptError> {
    conn.execute(
        "INSERT INTO provider_account_key_generations (account_id, generation, registration_id)
         VALUES (?1, 1, NULL)
         ON CONFLICT(account_id) DO UPDATE SET
             generation = provider_account_key_generations.generation + 1,
             registration_id = NULL",
        params![account_id],
    )
    .map_err(sqlite_stage_err)?;
    conn.query_row(
        "SELECT generation FROM provider_account_key_generations WHERE account_id = ?1",
        params![account_id],
        |r| r.get(0),
    )
    .map_err(sqlite_stage_err)
}

#[derive(Debug, Default)]
struct StagedCredentialExpectations {
    archived_ids: BTreeSet<String>,
    generation_floors: BTreeMap<String, i64>,
    unbound_ids: BTreeSet<String>,
}

fn carry_forward_staged_credentials(
    conn: &Connection,
    tables: &mut HashSet<String>,
    live: Option<&LiveCredentialSnapshot>,
    now_iso: &str,
    report: &mut SqliteRestoreSanitizationReport,
) -> Result<StagedCredentialExpectations, HostAdoptError> {
    let mut expected = StagedCredentialExpectations::default();

    if tables.contains("mcp_tokens") {
        require_sqlite_columns(conn, "mcp_tokens", &["token_hash", "revoked_at"])?;
        let changed = conn
            .execute(
                "UPDATE mcp_tokens SET revoked_at = ?1 WHERE revoked_at IS NULL",
                params![now_iso],
            )
            .map_err(sqlite_stage_err)?;
        report.revoked_restored_mcp_tokens += changed as u64;
    }

    if let Some(live_ref) = live
        && tables.contains("personal_connections")
        && !live_ref.revoked_personal_connections.is_empty()
    {
        for (conn_id, live_version) in &live_ref.revoked_personal_connections {
            let changed = conn
                .execute(
                    "UPDATE personal_connections
                     SET status = 'removed',
                         account = NULL,
                         connector = NULL,
                         version = MAX(version, ?1) + 1
                     WHERE id = ?2 AND status = 'active'",
                    params![live_version, conn_id],
                )
                .map_err(sqlite_stage_err)?;
            if changed > 0 {
                report.revoked_personal_connections += changed as u64;
                if tables.contains("personal_read_permissions") {
                    conn.execute(
                        "DELETE FROM personal_read_permissions WHERE connection_id = ?1",
                        params![conn_id],
                    )
                    .map_err(sqlite_stage_err)?;
                }
                if tables.contains("personal_action_permissions") {
                    conn.execute(
                        "DELETE FROM personal_action_permissions WHERE connection_id = ?1",
                        params![conn_id],
                    )
                    .map_err(sqlite_stage_err)?;
                }
            }
        }
    }

    let has_accounts = tables.contains("provider_accounts");
    if has_accounts {
        require_sqlite_columns(
            conn,
            "provider_accounts",
            &["id", "enabled", "updated_at", "archived_at"],
        )?;
    }

    let Some(live) = live_with_account_history(live) else {
        let mut account_ids = if has_accounts {
            read_staged_account_ids(conn, false)?
        } else {
            BTreeSet::new()
        };
        if tables.contains("provider_account_key_generations") {
            require_sqlite_columns(
                conn,
                "provider_account_key_generations",
                &KEY_GENERATION_COLUMNS,
            )?;
            account_ids.extend(read_staged_key_generations(conn)?.into_keys());
        }
        if account_ids.is_empty() {
            return Ok(expected);
        }
        ensure_staged_key_generations_table(conn, tables)?;
        for account_id in account_ids {
            let generation = bump_staged_key_generation(conn, &account_id)?;
            report.reset_restored_key_registrations += 1;
            expected
                .generation_floors
                .insert(account_id.clone(), generation);
            expected.unbound_ids.insert(account_id);
        }
        return Ok(expected);
    };

    let stale_ids: Vec<String> = if has_accounts {
        read_staged_account_ids(conn, true)?
            .into_iter()
            .filter(|id| !live.active_account_ids.contains(id))
            .collect()
    } else {
        Vec::new()
    };

    if live.key_generations.is_empty() && stale_ids.is_empty() {
        return Ok(expected);
    }
    ensure_staged_key_generations_table(conn, tables)?;

    let staged = read_staged_key_generations(conn)?;
    for (account_id, (generation, registration_id)) in &live.key_generations {
        if staged
            .get(account_id)
            .is_none_or(|staged_gen| *staged_gen < *generation)
        {
            conn.execute(
                "INSERT INTO provider_account_key_generations (account_id, generation, registration_id)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(account_id) DO UPDATE SET
                     generation = excluded.generation,
                     registration_id = excluded.registration_id",
                params![account_id, generation, registration_id],
            )
            .map_err(sqlite_stage_err)?;
            report.carried_forward_key_generations += 1;
        }
        expected
            .generation_floors
            .insert(account_id.clone(), *generation);
    }

    for account_id in stale_ids {
        conn.execute(
            "UPDATE provider_accounts SET archived_at = ?1, enabled = 0, updated_at = ?1
             WHERE id = ?2",
            params![now_iso, account_id],
        )
        .map_err(sqlite_stage_err)?;
        let generation = bump_staged_key_generation(conn, &account_id)?;
        expected
            .generation_floors
            .insert(account_id.clone(), generation);
        expected.unbound_ids.insert(account_id.clone());
        expected.archived_ids.insert(account_id);
        report.archived_restored_provider_accounts += 1;
    }

    Ok(expected)
}

fn credential_verify_failed(message: String) -> HostAdoptError {
    HostAdoptError::new(
        HostAdoptErrorCode::AdoptVerificationFailed,
        format!("Post-restore verification failed closed: {message}"),
    )
}

fn verify_staged_credentials_read_only(
    conn: &Connection,
    tables: &HashSet<String>,
    live: Option<&LiveCredentialSnapshot>,
    expected: &StagedCredentialExpectations,
) -> Result<(), HostAdoptError> {
    assert_zero_rows(
        conn,
        tables,
        "mcp_tokens",
        "SELECT COUNT(*) FROM mcp_tokens WHERE revoked_at IS NULL",
        "Post-restore verification failed closed: restored MCP token remains active",
    )?;

    if let Some(live_ref) = live
        && tables.contains("personal_connections")
        && !live_ref.revoked_personal_connections.is_empty()
    {
        for conn_id in live_ref.revoked_personal_connections.keys() {
            let still_active: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM personal_connections
                     WHERE id = ?1 AND status = 'active'",
                    params![conn_id],
                    |r| r.get(0),
                )
                .map_err(sqlite_verify_err)?;
            if still_active != 0 {
                return Err(credential_verify_failed(format!(
                    "revoked personal connection {conn_id} was resurrected"
                )));
            }
        }
    }

    let has_accounts = tables.contains("provider_accounts");
    let has_generations = tables.contains("provider_account_key_generations");
    let needs_generations = !expected.generation_floors.is_empty()
        || !expected.unbound_ids.is_empty()
        || (has_accounts
            && live_with_account_history(live).is_none()
            && !read_staged_account_ids(conn, false)
                .map_err(|err| credential_verify_failed(err.message))?
                .is_empty());
    if needs_generations && !has_generations {
        return Err(credential_verify_failed(
            "provider_account_key_generations is missing while restored credentials need a key generation floor".to_string(),
        ));
    }
    if has_generations {
        require_sqlite_columns(
            conn,
            "provider_account_key_generations",
            &KEY_GENERATION_COLUMNS,
        )
        .map_err(|err| credential_verify_failed(err.message))?;
    }

    for account_id in &expected.archived_ids {
        let still_usable: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM provider_accounts
                 WHERE id = ?1 AND (archived_at IS NULL OR enabled != 0)",
                params![account_id],
                |r| r.get(0),
            )
            .map_err(sqlite_verify_err)?;
        if still_usable != 0 {
            return Err(credential_verify_failed(format!(
                "revoked provider account {account_id} remains usable"
            )));
        }
    }

    match live_with_account_history(live) {
        Some(live) => {
            if has_accounts {
                let active = read_staged_account_ids(conn, true)
                    .map_err(|err| credential_verify_failed(err.message))?;
                if let Some(extra) = active
                    .iter()
                    .find(|id| !live.active_account_ids.contains(*id))
                {
                    return Err(credential_verify_failed(format!(
                        "restored provider account {extra} is active but absent from the live host"
                    )));
                }
            }
        }
        None => {
            if has_accounts {
                let all = read_staged_account_ids(conn, false)
                    .map_err(|err| credential_verify_failed(err.message))?;
                if let Some(missing) = all.iter().find(|id| !expected.unbound_ids.contains(*id)) {
                    return Err(credential_verify_failed(format!(
                        "restored provider account {missing} kept its backup key binding on a fresh host"
                    )));
                }
            }
        }
    }

    if has_generations {
        for account_id in &expected.unbound_ids {
            let bound: Option<Option<String>> = conn
                .query_row(
                    "SELECT registration_id FROM provider_account_key_generations
                     WHERE account_id = ?1",
                    params![account_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(sqlite_verify_err)?;
            match bound {
                Some(None) => {}
                Some(Some(_)) => {
                    return Err(credential_verify_failed(format!(
                        "revoked provider account {account_id} keeps a key registration"
                    )));
                }
                None => {
                    return Err(credential_verify_failed(format!(
                        "revoked provider account {account_id} has no bumped key generation"
                    )));
                }
            }
        }
        let staged = read_staged_key_generations(conn)
            .map_err(|err| credential_verify_failed(err.message))?;
        for (account_id, floor) in &expected.generation_floors {
            if staged.get(account_id).is_none_or(|g| *g < *floor) {
                return Err(credential_verify_failed(format!(
                    "key generation for {account_id} regressed below floor {floor}"
                )));
            }
        }
    }
    Ok(())
}

pub(crate) fn sanitize_restored_credentials(
    staged_db_path: &Path,
    live: Option<&LiveCredentialSnapshot>,
    now_ms: i64,
    report: &mut SqliteRestoreSanitizationReport,
) -> Result<(), HostAdoptError> {
    let now_iso = DateTime::<Utc>::from_timestamp_millis(now_ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    let expected = {
        let conn = Connection::open(staged_db_path).map_err(sqlite_stage_err)?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA journal_mode = DELETE;",
        )
        .map_err(sqlite_stage_err)?;
        let mut tables = list_sqlite_tables(&conn)?;
        let mut staged_report = report.clone();
        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(sqlite_stage_err)?;
        match carry_forward_staged_credentials(
            &conn,
            &mut tables,
            live,
            &now_iso,
            &mut staged_report,
        ) {
            Ok(out) => {
                conn.execute_batch("COMMIT;").map_err(sqlite_stage_err)?;
                *report = staged_report;
                out
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err);
            }
        }
    };

    remove_sqlite_sidecars(staged_db_path);

    let verify_conn = Connection::open_with_flags(staged_db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sqlite_verify_err)?;
    verify_conn
        .execute_batch("PRAGMA busy_timeout = 5000;")
        .map_err(sqlite_verify_err)?;
    let tables = list_sqlite_tables(&verify_conn)?;
    verify_staged_credentials_read_only(&verify_conn, &tables, live, &expected)
}

fn restore_saturation_day_keys(now_ms: i64) -> [String; 3] {
    let now = DateTime::<Utc>::from_timestamp_millis(now_ms).unwrap_or_else(Utc::now);
    let yesterday = now - ChronoDuration::days(1);
    let tomorrow = now + ChronoDuration::days(1);
    [
        yesterday.format("%Y-%m-%d").to_string(),
        now.format("%Y-%m-%d").to_string(),
        tomorrow.format("%Y-%m-%d").to_string(),
    ]
}

struct SanitizationContext<'a> {
    now_ms: i64,
    saturation_days: [String; 3],
    live_epochs: &'a BTreeMap<String, i64>,
    live_estop_active: bool,
    live_estop_epoch: i64,
    unified_next_epochs: BTreeMap<String, i64>,
    expected_room_epochs: BTreeMap<String, i64>,
    expected_estop_active: bool,
    expected_estop_epoch: i64,
    reset_effect_ids: Vec<String>,
    reset_occurrence_ids: Vec<String>,
    reset_delivery_ids: Vec<String>,
    report: SqliteRestoreSanitizationReport,
}

pub fn sanitize_and_verify_restored_desk_db(
    staged_db_path: &Path,
    live_epochs: &BTreeMap<String, i64>,
    live_estop_active: bool,
    live_estop_epoch: i64,
    now_ms: i64,
) -> Result<SqliteRestoreSanitizationReport, HostAdoptError> {
    verify_sqlite_header(staged_db_path)?;

    let mut ctx = SanitizationContext {
        now_ms,
        saturation_days: restore_saturation_day_keys(now_ms),
        live_epochs,
        live_estop_active,
        live_estop_epoch,
        unified_next_epochs: BTreeMap::new(),
        expected_room_epochs: BTreeMap::new(),
        expected_estop_active: live_estop_active,
        expected_estop_epoch: live_estop_epoch + 1,
        reset_effect_ids: Vec::new(),
        reset_occurrence_ids: Vec::new(),
        reset_delivery_ids: Vec::new(),
        report: SqliteRestoreSanitizationReport {
            sanitized_desk_db: true,
            ..Default::default()
        },
    };

    {
        let conn = Connection::open(staged_db_path).map_err(sqlite_stage_err)?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA journal_mode = DELETE;",
        )
        .map_err(sqlite_stage_err)?;
        assert_quick_check_ok(&conn)?;
        let tables = list_sqlite_tables(&conn)?;

        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(sqlite_stage_err)?;
        let tx_res = (|| -> Result<(), HostAdoptError> {
            sanitize_core_tables(&conn, &tables, &mut ctx)?;
            sanitize_p45_tables(&conn, &tables, &mut ctx)?;
            Ok(())
        })();
        match tx_res {
            Ok(()) => {
                conn.execute_batch("COMMIT;").map_err(sqlite_stage_err)?;
                let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err);
            }
        }
    }

    remove_sqlite_sidecars(staged_db_path);

    let verify_conn = Connection::open_with_flags(staged_db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sqlite_verify_err)?;
    verify_conn
        .execute_batch("PRAGMA busy_timeout = 5000;")
        .map_err(sqlite_verify_err)?;
    assert_quick_check_ok(&verify_conn)?;
    let verify_tables = list_sqlite_tables(&verify_conn)?;
    verify_core_tables_read_only(&verify_conn, &verify_tables, &ctx)?;
    verify_p45_tables_read_only(&verify_conn, &verify_tables, &ctx)?;

    Ok(ctx.report)
}

fn sanitize_core_tables(
    conn: &Connection,
    tables: &HashSet<String>,
    ctx: &mut SanitizationContext<'_>,
) -> Result<(), HostAdoptError> {
    let mut bot_ids_in_bots = BTreeSet::new();
    let mut bot_ids_in_ticket_epochs = BTreeSet::new();
    let mut observed_epochs: BTreeMap<String, i64> = BTreeMap::new();

    if tables.contains("bots") {
        require_sqlite_columns(conn, "bots", &["bot_id", "policy_epoch"])?;
        let mut stmt = conn
            .prepare("SELECT bot_id, policy_epoch FROM bots")
            .map_err(sqlite_stage_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(sqlite_stage_err)?;
        for row in rows {
            let (bot_id, epoch) = row.map_err(sqlite_stage_err)?;
            if epoch < 0 {
                return Err(HostAdoptError::new(
                    HostAdoptErrorCode::AdoptVerificationFailed,
                    format!("Invalid bots.policy_epoch for {bot_id}"),
                ));
            }
            bot_ids_in_bots.insert(bot_id.clone());
            let next = observed_epochs
                .get(&bot_id)
                .copied()
                .unwrap_or(0)
                .max(epoch);
            observed_epochs.insert(bot_id, next);
        }
    }

    if tables.contains("action_ticket_bot_epochs") {
        require_sqlite_columns(
            conn,
            "action_ticket_bot_epochs",
            &["bot_id", "policy_epoch"],
        )?;
        let mut stmt = conn
            .prepare("SELECT bot_id, policy_epoch FROM action_ticket_bot_epochs")
            .map_err(sqlite_stage_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(sqlite_stage_err)?;
        for row in rows {
            let (bot_id, epoch) = row.map_err(sqlite_stage_err)?;
            if epoch < 0 {
                return Err(HostAdoptError::new(
                    HostAdoptErrorCode::AdoptVerificationFailed,
                    format!("Invalid action_ticket_bot_epochs.policy_epoch for {bot_id}"),
                ));
            }
            bot_ids_in_ticket_epochs.insert(bot_id.clone());
            let next = observed_epochs
                .get(&bot_id)
                .copied()
                .unwrap_or(0)
                .max(epoch);
            observed_epochs.insert(bot_id, next);
        }
    }

    for (bot_id, max_backup_epoch) in observed_epochs {
        let live_epoch = ctx.live_epochs.get(&bot_id).copied().unwrap_or(0);
        let next_epoch = max_backup_epoch.max(live_epoch) + 1;
        ctx.unified_next_epochs.insert(bot_id.clone(), next_epoch);
        ctx.report.bumped_bot_epochs.insert(bot_id, next_epoch);
    }

    if tables.contains("bots") && !bot_ids_in_bots.is_empty() {
        let bot_cols = list_sqlite_columns(conn, "bots")?;
        if bot_cols.contains("updated_at") {
            let mut stmt = conn
                .prepare("UPDATE bots SET policy_epoch = ?1, updated_at = ?2 WHERE bot_id = ?3")
                .map_err(sqlite_stage_err)?;
            for bot_id in &bot_ids_in_bots {
                if let Some(&next_epoch) = ctx.unified_next_epochs.get(bot_id) {
                    stmt.execute(params![next_epoch, ctx.now_ms, bot_id])
                        .map_err(sqlite_stage_err)?;
                }
            }
        } else {
            let mut stmt = conn
                .prepare("UPDATE bots SET policy_epoch = ?1 WHERE bot_id = ?2")
                .map_err(sqlite_stage_err)?;
            for bot_id in &bot_ids_in_bots {
                if let Some(&next_epoch) = ctx.unified_next_epochs.get(bot_id) {
                    stmt.execute(params![next_epoch, bot_id])
                        .map_err(sqlite_stage_err)?;
                }
            }
        }
    }

    if tables.contains("action_ticket_bot_epochs") && !bot_ids_in_ticket_epochs.is_empty() {
        let mut stmt = conn
            .prepare("UPDATE action_ticket_bot_epochs SET policy_epoch = ?1 WHERE bot_id = ?2")
            .map_err(sqlite_stage_err)?;
        for bot_id in &bot_ids_in_ticket_epochs {
            if let Some(&next_epoch) = ctx.unified_next_epochs.get(bot_id) {
                stmt.execute(params![next_epoch, bot_id])
                    .map_err(sqlite_stage_err)?;
            }
        }
    }

    if tables.contains("bot_guard_ledger") {
        require_sqlite_columns(
            conn,
            "bot_guard_ledger",
            &["bot_id", "guard", "day_key", "used"],
        )?;
        if tables.contains("bot_guards") {
            require_sqlite_columns(
                conn,
                "bot_guards",
                &["bot_id", "guard", "mode", "daily_cap"],
            )?;
            let changed = conn
                .execute(
                    "UPDATE bot_guard_ledger
                     SET used = MAX(
                       used,
                       COALESCE(
                         (SELECT daily_cap FROM bot_guards
                          WHERE bot_guards.bot_id = bot_guard_ledger.bot_id
                            AND bot_guards.guard = bot_guard_ledger.guard
                            AND bot_guards.daily_cap IS NOT NULL),
                         2147483647
                       )
                     )",
                    [],
                )
                .map_err(sqlite_stage_err)?;
            ctx.report.saturated_guard_ledgers += changed as u64;

            let guards: Vec<(String, String, i64)> = {
                let mut stmt = conn
                    .prepare(
                        "SELECT bot_id, guard, daily_cap FROM bot_guards
                         WHERE mode = 'daily_allowance' AND daily_cap IS NOT NULL",
                    )
                    .map_err(sqlite_stage_err)?;
                let rows = stmt
                    .query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)?,
                        ))
                    })
                    .map_err(sqlite_stage_err)?;
                rows.collect::<Result<Vec<_>, _>>()
                    .map_err(sqlite_stage_err)?
            };
            let mut upsert = conn
                .prepare(
                    "INSERT INTO bot_guard_ledger (bot_id, guard, day_key, used)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(bot_id, guard, day_key)
                     DO UPDATE SET used = MAX(used, excluded.used)",
                )
                .map_err(sqlite_stage_err)?;
            for (bot_id, guard, cap) in guards {
                for day_key in &ctx.saturation_days {
                    let up = upsert
                        .execute(params![bot_id, guard, day_key, cap])
                        .map_err(sqlite_stage_err)?;
                    ctx.report.saturated_guard_ledgers += up as u64;
                }
            }
        } else {
            let changed = conn
                .execute(
                    "UPDATE bot_guard_ledger SET used = MAX(used, 2147483647)",
                    [],
                )
                .map_err(sqlite_stage_err)?;
            ctx.report.saturated_guard_ledgers += changed as u64;
        }
    }

    if tables.contains("bot_approvals") {
        require_sqlite_columns(conn, "bot_approvals", &["status"])?;
        let changed = conn
            .execute(
                "UPDATE bot_approvals SET status = 'void' WHERE status IN ('pending', 'approved')",
                [],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.voided_approvals += changed as u64;
    }

    if tables.contains("bot_deliverables") {
        require_sqlite_columns(
            conn,
            "bot_deliverables",
            &["receipt_state", "external_effect_ref"],
        )?;
        conn.execute(
            "UPDATE bot_deliverables SET receipt_state = 'INVALID'
             WHERE substr(external_effect_ref, 1, 10) = 'doc_draft:'
               AND receipt_state IN ('DRAFT', 'VALIDATED')",
            [],
        )
        .map_err(sqlite_stage_err)?;
    }

    if tables.contains("p4_room_approvals") {
        require_sqlite_columns(conn, "p4_room_approvals", &["status"])?;
        let changed = conn
            .execute(
                "UPDATE p4_room_approvals SET status = 'void' WHERE status = 'approved'",
                [],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.voided_approvals += changed as u64;
    }

    if tables.contains("af_delegation_approvals") {
        require_sqlite_columns(conn, "af_delegation_approvals", &["consumed_at"])?;
        let changed = conn
            .execute(
                "DELETE FROM af_delegation_approvals WHERE consumed_at IS NULL",
                [],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.voided_approvals += changed as u64;
    }

    if tables.contains("af_delegations") {
        require_sqlite_columns(conn, "af_delegations", &["status"])?;
        let changed = conn
            .execute(
                "UPDATE af_delegations SET status = 'CANCELLED'
                 WHERE status NOT IN ('DONE_VERIFIED', 'FAILED', 'CANCELLED')",
                [],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.cancelled_delegations += changed as u64;
    }

    if tables.contains("p4_rooms") {
        require_sqlite_columns(
            conn,
            "p4_rooms",
            &[
                "room_id",
                "state",
                "policy_epoch",
                "turn_owner",
                "turn_deadline",
                "active_chain_id",
                "active_turn_body",
                "active_turn_envelope_xml",
                "pending_bot_id",
                "pending_from_bot_id",
                "pending_delivery_body",
                "pending_delivery_envelope_xml",
                "pending_pipeline_targets_json",
                "pending_pipeline_index",
                "ingress_queue_json",
            ],
        )?;
        let rooms: Vec<(String, i64)> = {
            let mut stmt = conn
                .prepare("SELECT room_id, policy_epoch FROM p4_rooms")
                .map_err(sqlite_stage_err)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })
                .map_err(sqlite_stage_err)?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(sqlite_stage_err)?
        };
        let mut update_room = conn
            .prepare(
                "UPDATE p4_rooms
                 SET state = 'ESTOPPED',
                     policy_epoch = ?1,
                     turn_owner = NULL,
                     turn_deadline = NULL,
                     active_chain_id = NULL,
                     active_turn_body = NULL,
                     active_turn_envelope_xml = NULL,
                     pending_bot_id = NULL,
                     pending_from_bot_id = NULL,
                     pending_delivery_body = NULL,
                     pending_delivery_envelope_xml = NULL,
                     pending_pipeline_targets_json = '[]',
                     pending_pipeline_index = 0,
                     ingress_queue_json = '[]'
                 WHERE room_id = ?2",
            )
            .map_err(sqlite_stage_err)?;
        for (room_id, epoch) in rooms {
            if epoch < 1 {
                return Err(HostAdoptError::new(
                    HostAdoptErrorCode::AdoptVerificationFailed,
                    format!("Invalid p4_rooms.policy_epoch for {room_id}"),
                ));
            }
            let next_epoch = epoch + 1;
            ctx.expected_room_epochs.insert(room_id.clone(), next_epoch);
            ctx.report
                .bumped_room_epochs
                .insert(room_id.clone(), next_epoch);
            let changed = update_room
                .execute(params![next_epoch, room_id])
                .map_err(sqlite_stage_err)?;
            ctx.report.estopped_rooms += changed as u64;
        }
    }

    if tables.contains("p4_room_chains") {
        require_sqlite_columns(conn, "p4_room_chains", &["status"])?;
        let changed = conn
            .execute(
                "UPDATE p4_room_chains SET status = 'halted' WHERE status = 'open'",
                [],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.halted_room_chains += changed as u64;
    }

    if tables.contains("action_ticket_approvals") {
        require_sqlite_columns(conn, "action_ticket_approvals", &["status"])?;
        let changed = conn
            .execute(
                "UPDATE action_ticket_approvals SET status = 'void' WHERE status = 'pending'",
                [],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.voided_approvals += changed as u64;
    }

    if tables.contains("action_tickets") {
        require_sqlite_columns(conn, "action_tickets", &["status"])?;
        let changed = conn
            .execute(
                "UPDATE action_tickets SET status = 'void' WHERE status = 'pending'",
                [],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.voided_tickets += changed as u64;
    }

    if tables.contains("bot_runs") {
        require_sqlite_columns(conn, "bot_runs", &["state"])?;
        let backup_estop_active = if tables.contains("desk_flags") {
            let estop_val = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = 'estop'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(sqlite_stage_err)?;
            is_estop_flag_value(estop_val.as_deref())
        } else {
            false
        };
        let effective_estop = ctx.live_estop_active || backup_estop_active;
        let target_state = if effective_estop {
            "ESTOPPED"
        } else {
            "NEEDS_YOU"
        };
        let changed = conn
            .execute(
                "UPDATE bot_runs SET state = ?1
                 WHERE state NOT IN ('DONE','NEEDS_YOU','FAILED','CANCELLED','ESTOPPED','QUIET_SKIP')",
                params![target_state],
            )
            .map_err(sqlite_stage_err)?;
        if effective_estop {
            ctx.report.estopped_runs += changed as u64;
        }
    }

    if tables.contains("bot_run_steps") {
        let step_cols = require_sqlite_columns(conn, "bot_run_steps", &["state"])?;
        if step_cols.contains("side_effect") {
            let changed = conn
                .execute(
                    "UPDATE bot_run_steps SET state = 'uncertain'
                     WHERE state = 'executing' AND side_effect = 1",
                    [],
                )
                .map_err(sqlite_stage_err)?;
            ctx.report.uncertain_run_steps += changed as u64;
            conn.execute(
                "UPDATE bot_run_steps SET state = 'failed'
                 WHERE state = 'executing' AND side_effect = 0",
                [],
            )
            .map_err(sqlite_stage_err)?;
        } else {
            let changed = conn
                .execute(
                    "UPDATE bot_run_steps SET state = 'uncertain' WHERE state = 'executing'",
                    [],
                )
                .map_err(sqlite_stage_err)?;
            ctx.report.uncertain_run_steps += changed as u64;
        }
    }

    for use_table in ["vault_uses", "credential_uses"] {
        if tables.contains(use_table) {
            require_sqlite_columns(conn, use_table, &["status"])?;
            let changed = conn
                .execute(
                    &format!(
                        "UPDATE \"{use_table}\" SET status = 'uncertain' WHERE status IN ('pending', 'claimed')"
                    ),
                    [],
                )
                .map_err(sqlite_stage_err)?;
            ctx.report.uncertain_vault_uses += changed as u64;
        }
    }

    if tables.contains("trigger_routine_state") {
        require_sqlite_columns(conn, "trigger_routine_state", &["state"])?;
        let changed = conn
            .execute(
                "UPDATE trigger_routine_state SET state = 'paused' WHERE state != 'paused'",
                [],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.paused_routines += changed as u64;
    }

    if tables.contains("session_schedules") {
        let changed = conn
            .execute(
                "UPDATE session_schedules \
                 SET state = 'paused', pause_reason = 'host_restored', \
                     revision = lower(hex(randomblob(16))) \
                 WHERE state != 'paused'",
                [],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.paused_routines += changed as u64;
    }

    for routine_table in ["bot_routines", "routines", "automations"] {
        if !tables.contains(routine_table) {
            continue;
        }
        let cols = list_sqlite_columns(conn, routine_table)?;
        if !cols.contains("status") && !cols.contains("enabled") && !cols.contains("state") {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptVerificationFailed,
                format!(
                    "Post-restore sanitization failed closed: table {routine_table} lacks status/enabled/state column"
                ),
            ));
        }
        if cols.contains("status") {
            let changed = conn
                .execute(
                    &format!(
                        "UPDATE \"{routine_table}\" SET status = 'paused' WHERE status != 'paused'"
                    ),
                    [],
                )
                .map_err(sqlite_stage_err)?;
            ctx.report.paused_routines += changed as u64;
        }
        if cols.contains("state") {
            let changed = conn
                .execute(
                    &format!(
                        "UPDATE \"{routine_table}\" SET state = 'paused' WHERE state != 'paused'"
                    ),
                    [],
                )
                .map_err(sqlite_stage_err)?;
            ctx.report.paused_routines += changed as u64;
        }
        if cols.contains("enabled") {
            let changed = conn
                .execute(
                    &format!("UPDATE \"{routine_table}\" SET enabled = 0 WHERE enabled != 0"),
                    [],
                )
                .map_err(sqlite_stage_err)?;
            ctx.report.paused_routines += changed as u64;
        }
    }

    Ok(())
}

fn sanitize_p45_tables(
    conn: &Connection,
    tables: &HashSet<String>,
    ctx: &mut SanitizationContext<'_>,
) -> Result<(), HostAdoptError> {
    if tables.contains("workflow_handoffs") {
        conn.execute(
            "UPDATE workflow_handoffs SET state = 'expired', updated_at = ?1
             WHERE state IN ('queued', 'dispatched')",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("workflow_runs") {
        conn.execute(
            "UPDATE workflow_runs SET status = 'NEEDS_YOU', updated_at = ?1
             WHERE status IN ('PENDING', 'RUNNING', 'WAITING_HANDOFF')",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("bot_pages") {
        conn.execute(
            "UPDATE bot_pages
             SET visibility = 'private',
                 approved_version = NULL,
                 share_approval_id = NULL,
                 share_approval_digest = NULL,
                 updated_at = ?1
             WHERE visibility != 'private'",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("bot_worktrees") {
        conn.execute(
            "UPDATE bot_worktrees SET status = 'RESTORE_QUARANTINE', updated_at = ?1
             WHERE status IN ('PREPARING', 'ACTIVE', 'RELEASING')",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("direct_api_budgets") {
        let updated_at = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ctx.now_ms)
            .unwrap_or_else(chrono::Utc::now)
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        conn.execute(
            "UPDATE direct_api_budgets SET active = 0, updated_at = ?1 WHERE active != 0",
            params![updated_at],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("bot_external_effects") {
        let mut stmt = conn
            .prepare(
                "SELECT effect_id FROM bot_external_effects
                 WHERE state IN ('reserved', 'submitted')
                    OR (state = 'released' AND (pending_cost_micros != 0 OR confirmed_cost_micros != 0))",
            )
            .map_err(sqlite_stage_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite_stage_err)?;
        for row in rows {
            ctx.reset_effect_ids.push(row.map_err(sqlite_stage_err)?);
        }
        conn.execute(
            "UPDATE bot_external_effects
             SET state = 'released', pending_cost_micros = 0, confirmed_cost_micros = 0, updated_at = ?1
             WHERE state = 'reserved'
                OR (state = 'released' AND (pending_cost_micros != 0 OR confirmed_cost_micros != 0))",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
        conn.execute(
            "UPDATE bot_external_effects SET state = 'uncertain', updated_at = ?1
             WHERE state = 'submitted'",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("bot_occurrences") {
        let mut stmt = conn
            .prepare(
                "SELECT occurrence_id FROM bot_occurrences
                 WHERE state IN ('pending', 'claimed')",
            )
            .map_err(sqlite_stage_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite_stage_err)?;
        for row in rows {
            ctx.reset_occurrence_ids
                .push(row.map_err(sqlite_stage_err)?);
        }
        conn.execute(
            "UPDATE bot_occurrences SET state = 'failed', updated_at = ?1
             WHERE state IN ('pending', 'claimed')",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("bot_outbox_deliveries") {
        let mut stmt = conn
            .prepare(
                "SELECT delivery_id FROM bot_outbox_deliveries
                 WHERE state IN ('pending', 'claimed')
                    OR (state = 'failed' AND (consumer_lease_owner IS NOT NULL OR lease_until IS NOT NULL))",
            )
            .map_err(sqlite_stage_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(sqlite_stage_err)?;
        for row in rows {
            ctx.reset_delivery_ids.push(row.map_err(sqlite_stage_err)?);
        }
        conn.execute(
            "UPDATE bot_outbox_deliveries
             SET consumer_lease_owner = NULL, lease_until = NULL, state = 'failed', updated_at = ?1
             WHERE state IN ('pending', 'claimed')
                OR (state = 'failed' AND (consumer_lease_owner IS NOT NULL OR lease_until IS NOT NULL))",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("bot_watch_cursors") {
        let cols = list_sqlite_columns(conn, "bot_watch_cursors")?;
        if cols.contains("watch_disabled") {
            conn.execute(
                "UPDATE bot_watch_cursors SET watch_disabled = 1, updated_at = ?1",
                params![ctx.now_ms],
            )
            .map_err(sqlite_stage_err)?;
        }
    }
    if tables.contains("p45_install_intents") {
        conn.execute(
            "UPDATE p45_install_intents SET state = 'rejected', updated_at = ?1
             WHERE state = 'previewed'",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("bot_worktree_followups") {
        conn.execute(
            "UPDATE bot_worktree_followups SET status = 'cancelled'
             WHERE status IN ('queued', 'dispatching')",
            [],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("bot_skill_script_approvals") {
        conn.execute("DELETE FROM bot_skill_script_approvals", [])
            .map_err(sqlite_stage_err)?;
    }
    if tables.contains("owner_install_approvals") {
        let changed = conn
            .execute(
                "UPDATE owner_install_approvals SET status = 'void'
                 WHERE status IN ('pending', 'approved')",
                [],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.voided_approvals += changed as u64;
    }
    if tables.contains("bot_mcp_tasks") {
        conn.execute(
            "UPDATE bot_mcp_tasks SET send_intent_state = 'reconcile_required', updated_at = ?1
             WHERE terminal_at IS NULL",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("external_connectors") {
        conn.execute(
            "UPDATE external_connectors SET state = 'paused', updated_at = ?1
             WHERE state IN ('connected', 'reconnecting')",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }
    if tables.contains("outbound_send_approvals") {
        conn.execute(
            "UPDATE outbound_send_approvals SET status = 'void' WHERE status = 'pending'",
            [],
        )
        .map_err(sqlite_stage_err)?;
    }

    if tables.contains("desk_flags") {
        let flag_cols = require_sqlite_columns(conn, "desk_flags", &["key", "value"])?;
        let backup_estop: Option<String> = conn
            .query_row(
                "SELECT value FROM desk_flags WHERE key = 'estop'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(sqlite_stage_err)?;
        let backup_epoch_raw: Option<String> = conn
            .query_row(
                "SELECT value FROM desk_flags WHERE key = 'estop_epoch'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(sqlite_stage_err)?;
        let backup_estop_epoch = backup_epoch_raw
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|v| *v >= 0)
            .unwrap_or(0);
        let merged_estop_active =
            ctx.live_estop_active || is_estop_flag_value(backup_estop.as_deref());
        let next_estop_epoch = ctx.live_estop_epoch.max(backup_estop_epoch) + 1;
        ctx.expected_estop_active = merged_estop_active;
        ctx.expected_estop_epoch = next_estop_epoch;

        let generation_id = Uuid::new_v4().to_string();
        let next_epoch_str = next_estop_epoch.to_string();
        if flag_cols.contains("updated_at") {
            let mut upsert = conn
                .prepare(
                    "INSERT INTO desk_flags (key, value, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                )
                .map_err(sqlite_stage_err)?;
            upsert
                .execute(params!["post_restore_sanitized", "1", ctx.now_ms])
                .map_err(sqlite_stage_err)?;
            upsert
                .execute(params!["post_restore_personal_paused", "1", ctx.now_ms])
                .map_err(sqlite_stage_err)?;
            ctx.report.personal_restore_paused = true;
            upsert
                .execute(params![
                    "post_restore_generation",
                    generation_id,
                    ctx.now_ms
                ])
                .map_err(sqlite_stage_err)?;
            upsert
                .execute(params!["estop_epoch", next_epoch_str, ctx.now_ms])
                .map_err(sqlite_stage_err)?;
            if merged_estop_active {
                upsert
                    .execute(params!["estop", "1", ctx.now_ms])
                    .map_err(sqlite_stage_err)?;
            }
        } else {
            let mut upsert = conn
                .prepare(
                    "INSERT INTO desk_flags (key, value)
                     VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                )
                .map_err(sqlite_stage_err)?;
            upsert
                .execute(params!["post_restore_sanitized", "1"])
                .map_err(sqlite_stage_err)?;
            upsert
                .execute(params!["post_restore_personal_paused", "1"])
                .map_err(sqlite_stage_err)?;
            ctx.report.personal_restore_paused = true;
            upsert
                .execute(params!["post_restore_generation", generation_id])
                .map_err(sqlite_stage_err)?;
            upsert
                .execute(params!["estop_epoch", next_epoch_str])
                .map_err(sqlite_stage_err)?;
            if merged_estop_active {
                upsert
                    .execute(params!["estop", "1"])
                    .map_err(sqlite_stage_err)?;
            }
        }
    }

    if tables.contains("completion_check_chains") {
        conn.execute(
            "UPDATE completion_check_chains
             SET check_pgid = NULL,
                 check_boot_id = NULL,
                 check_leader_lstart = NULL,
                 check_restore_generation = NULL,
                 check_unverified_since = NULL",
            [],
        )
        .map_err(sqlite_stage_err)?;
    }

    if tables.contains("session_cli_processes") {
        conn.execute("DELETE FROM session_cli_processes", [])
            .map_err(sqlite_stage_err)?;
    }

    if tables.contains("af_attach_worker_sessions") {
        conn.execute("DELETE FROM af_attach_worker_sessions", [])
            .map_err(sqlite_stage_err)?;
    }

    if tables.contains("personal_web_sessions") {
        let changed = conn
            .execute(
                "UPDATE personal_web_sessions
                 SET status = 'revoked', revoked_at_ms = ?1, version = version + 1
                 WHERE status = 'active'",
                params![ctx.now_ms],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.revoked_personal_web_sessions += changed as u64;
    }

    if tables.contains("personal_action_approvals") {
        let voided = conn
            .execute(
                "UPDATE personal_action_approvals
                 SET state = 'revoked',
                     outcome_code = 'restore_voided',
                     payload_json = NULL,
                     updated_at = ?1
                 WHERE state IN ('proposed', 'pending_approval')",
                params![ctx.now_ms],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.voided_personal_action_approvals += voided as u64;

        let uncertain = conn
            .execute(
                "UPDATE personal_action_approvals
                 SET state = 'outcome_uncertain',
                     outcome_code = 'restore_uncertain',
                     updated_at = ?1
                 WHERE state = 'claimed'",
                params![ctx.now_ms],
            )
            .map_err(sqlite_stage_err)?;
        ctx.report.uncertain_personal_actions += uncertain as u64;
    }

    if tables.contains("personal_workflow_server") {
        let boot_id = format!("restore-{}", Uuid::new_v4());
        conn.execute(
            "INSERT INTO personal_workflow_server(singleton, boot) VALUES (1, ?1)
             ON CONFLICT(singleton) DO UPDATE SET boot = excluded.boot",
            params![boot_id],
        )
        .map_err(sqlite_stage_err)?;
    }

    if tables.contains("personal_scheduled_read_runs") {
        conn.execute(
            "UPDATE personal_scheduled_read_runs
             SET status = 'cancelled', completed_at_ms = ?1, error_code = 'restore_paused'
             WHERE status = 'running'",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }

    if tables.contains("personal_scheduled_reads") {
        conn.execute(
            "UPDATE personal_scheduled_reads
             SET paused_reason = 'restore_paused', updated_at_ms = ?1",
            params![ctx.now_ms],
        )
        .map_err(sqlite_stage_err)?;
    }

    if tables.contains("personal_host_lease") {
        let updated = conn
            .execute(
                "UPDATE personal_host_lease
                 SET active_host_id = NULL,
                     host_kind = NULL,
                     host_epoch = host_epoch + 1,
                     restore_paused = 1,
                     updated_at_ms = ?1
                 WHERE singleton = 1",
                params![ctx.now_ms],
            )
            .map_err(sqlite_stage_err)?;
        if updated == 0 && tables.contains("personal_assist_install_owner") {
            let owner_row: Option<(String, String)> = conn
                .query_row(
                    "SELECT account_id, binding_id FROM personal_assist_install_owner WHERE singleton = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(sqlite_stage_err)?;
            if let Some((owner, binding)) = owner_row {
                conn.execute(
                    "INSERT INTO personal_host_lease(
                        singleton, owner, owner_binding, active_host_id, host_kind,
                        host_epoch, restore_paused, updated_at_ms
                     ) VALUES (1, ?1, ?2, NULL, NULL, 1, 1, ?3)",
                    params![owner, binding, ctx.now_ms],
                )
                .map_err(sqlite_stage_err)?;
                ctx.report.personal_restore_paused = true;
            }
        } else {
            ctx.report.personal_restore_paused = true;
        }
    }

    Ok(())
}

fn assert_zero_rows(
    conn: &Connection,
    tables: &HashSet<String>,
    table: &str,
    sql: &str,
    error_message: &str,
) -> Result<(), HostAdoptError> {
    if !tables.contains(table) {
        return Ok(());
    }
    let count: i64 = conn
        .query_row(sql, [], |r| r.get(0))
        .map_err(sqlite_verify_err)?;
    if count != 0 {
        return Err(HostAdoptError::new(
            HostAdoptErrorCode::AdoptVerificationFailed,
            format!("{error_message} (violations={count})"),
        ));
    }
    Ok(())
}

fn verify_core_tables_read_only(
    conn: &Connection,
    tables: &HashSet<String>,
    ctx: &SanitizationContext<'_>,
) -> Result<(), HostAdoptError> {
    if tables.contains("bots") && !ctx.unified_next_epochs.is_empty() {
        let mut stmt = conn
            .prepare("SELECT bot_id, policy_epoch FROM bots")
            .map_err(sqlite_verify_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(sqlite_verify_err)?;
        for row in rows {
            let (bot_id, epoch) = row.map_err(sqlite_verify_err)?;
            if let Some(&expected) = ctx.unified_next_epochs.get(&bot_id)
                && epoch != expected
            {
                return Err(HostAdoptError::new(
                    HostAdoptErrorCode::AdoptVerificationFailed,
                    format!(
                        "Post-restore verification failed: bots.policy_epoch mismatch for {bot_id}"
                    ),
                ));
            }
        }
    }

    if tables.contains("action_ticket_bot_epochs") && !ctx.unified_next_epochs.is_empty() {
        let mut stmt = conn
            .prepare("SELECT bot_id, policy_epoch FROM action_ticket_bot_epochs")
            .map_err(sqlite_verify_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(sqlite_verify_err)?;
        for row in rows {
            let (bot_id, epoch) = row.map_err(sqlite_verify_err)?;
            if let Some(&expected) = ctx.unified_next_epochs.get(&bot_id)
                && epoch != expected
            {
                return Err(HostAdoptError::new(
                    HostAdoptErrorCode::AdoptVerificationFailed,
                    format!(
                        "Post-restore verification failed: action_ticket_bot_epochs mismatch for {bot_id}"
                    ),
                ));
            }
        }
    }

    if tables.contains("bot_guard_ledger") && tables.contains("bot_guards") {
        let guards: Vec<(String, String, i64)> = {
            let mut stmt = conn
                .prepare(
                    "SELECT bot_id, guard, daily_cap FROM bot_guards
                     WHERE mode = 'daily_allowance' AND daily_cap IS NOT NULL",
                )
                .map_err(sqlite_verify_err)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })
                .map_err(sqlite_verify_err)?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(sqlite_verify_err)?
        };
        let mut check = conn
            .prepare("SELECT used FROM bot_guard_ledger WHERE bot_id = ?1 AND guard = ?2 AND day_key = ?3")
            .map_err(sqlite_verify_err)?;
        for (bot_id, guard, cap) in guards {
            for day_key in &ctx.saturation_days {
                let used: Option<i64> = check
                    .query_row(params![bot_id, guard, day_key], |r| r.get(0))
                    .optional()
                    .map_err(sqlite_verify_err)?;
                if used.is_none_or(|v| v < cap) {
                    return Err(HostAdoptError::new(
                        HostAdoptErrorCode::AdoptVerificationFailed,
                        format!(
                            "Post-restore verification failed: bot_guard_ledger not saturated for {bot_id}/{guard}/{day_key}"
                        ),
                    ));
                }
            }
        }
    }

    assert_zero_rows(
        conn,
        tables,
        "bot_approvals",
        "SELECT COUNT(*) FROM bot_approvals WHERE status IN ('pending', 'approved')",
        "Post-restore verification failed: open bot_approvals remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "p4_room_approvals",
        "SELECT COUNT(*) FROM p4_room_approvals WHERE status = 'approved'",
        "Post-restore verification failed: open p4_room_approvals remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "af_delegation_approvals",
        "SELECT COUNT(*) FROM af_delegation_approvals WHERE consumed_at IS NULL",
        "Post-restore verification failed: unconsumed af_delegation_approvals remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "af_delegations",
        "SELECT COUNT(*) FROM af_delegations WHERE status NOT IN ('DONE_VERIFIED', 'FAILED', 'CANCELLED')",
        "Post-restore verification failed: non-terminal af_delegations remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "p4_rooms",
        "SELECT COUNT(*) FROM p4_rooms
         WHERE state != 'ESTOPPED'
            OR turn_owner IS NOT NULL
            OR turn_deadline IS NOT NULL
            OR active_chain_id IS NOT NULL
            OR active_turn_body IS NOT NULL
            OR active_turn_envelope_xml IS NOT NULL
            OR pending_bot_id IS NOT NULL
            OR pending_from_bot_id IS NOT NULL
            OR pending_delivery_body IS NOT NULL
            OR pending_delivery_envelope_xml IS NOT NULL
            OR pending_pipeline_targets_json != '[]'
            OR pending_pipeline_index != 0
            OR ingress_queue_json != '[]'",
        "Post-restore verification failed: active or pending p4_rooms remain",
    )?;
    if tables.contains("p4_rooms") && !ctx.expected_room_epochs.is_empty() {
        let mut stmt = conn
            .prepare("SELECT room_id, policy_epoch FROM p4_rooms")
            .map_err(sqlite_verify_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(sqlite_verify_err)?;
        for row in rows {
            let (room_id, epoch) = row.map_err(sqlite_verify_err)?;
            if let Some(&expected) = ctx.expected_room_epochs.get(&room_id)
                && epoch != expected
            {
                return Err(HostAdoptError::new(
                    HostAdoptErrorCode::AdoptVerificationFailed,
                    format!(
                        "Post-restore verification failed: p4_rooms.policy_epoch mismatch for {room_id}"
                    ),
                ));
            }
        }
    }
    assert_zero_rows(
        conn,
        tables,
        "p4_room_chains",
        "SELECT COUNT(*) FROM p4_room_chains WHERE status = 'open'",
        "Post-restore verification failed: open p4_room_chains remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "action_ticket_approvals",
        "SELECT COUNT(*) FROM action_ticket_approvals WHERE status = 'pending'",
        "Post-restore verification failed: open action_ticket_approvals remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "action_tickets",
        "SELECT COUNT(*) FROM action_tickets WHERE status = 'pending'",
        "Post-restore verification failed: open action_tickets remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "bot_runs",
        "SELECT COUNT(*) FROM bot_runs WHERE state NOT IN ('DONE','NEEDS_YOU','FAILED','CANCELLED','ESTOPPED','QUIET_SKIP')",
        "Post-restore verification failed: non-terminal bot_runs remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "bot_run_steps",
        "SELECT COUNT(*) FROM bot_run_steps WHERE state = 'executing'",
        "Post-restore verification failed: executing bot_run_steps remain",
    )?;
    for use_table in ["vault_uses", "credential_uses"] {
        assert_zero_rows(
            conn,
            tables,
            use_table,
            &format!("SELECT COUNT(*) FROM \"{use_table}\" WHERE status IN ('pending', 'claimed')"),
            &format!("Post-restore verification failed: in-flight {use_table} remain"),
        )?;
    }
    assert_zero_rows(
        conn,
        tables,
        "trigger_routine_state",
        "SELECT COUNT(*) FROM trigger_routine_state WHERE state != 'paused'",
        "Post-restore verification failed: unpaused trigger_routine_state remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "session_schedules",
        "SELECT COUNT(*) FROM session_schedules WHERE state != 'paused'",
        "Post-restore verification failed: active session_schedules remain",
    )?;
    for routine_table in ["bot_routines", "routines", "automations"] {
        if !tables.contains(routine_table) {
            continue;
        }
        let cols = list_sqlite_columns(conn, routine_table)?;
        if cols.contains("status") {
            assert_zero_rows(
                conn,
                tables,
                routine_table,
                &format!("SELECT COUNT(*) FROM \"{routine_table}\" WHERE status != 'paused'"),
                &format!(
                    "Post-restore verification failed: unpaused rows remain in {routine_table}"
                ),
            )?;
        }
        if cols.contains("state") {
            assert_zero_rows(
                conn,
                tables,
                routine_table,
                &format!("SELECT COUNT(*) FROM \"{routine_table}\" WHERE state != 'paused'"),
                &format!(
                    "Post-restore verification failed: unpaused state rows remain in {routine_table}"
                ),
            )?;
        }
        if cols.contains("enabled") {
            assert_zero_rows(
                conn,
                tables,
                routine_table,
                &format!("SELECT COUNT(*) FROM \"{routine_table}\" WHERE enabled != 0"),
                &format!(
                    "Post-restore verification failed: enabled rows remain in {routine_table}"
                ),
            )?;
        }
    }
    Ok(())
}

fn verify_p45_tables_read_only(
    conn: &Connection,
    tables: &HashSet<String>,
    ctx: &SanitizationContext<'_>,
) -> Result<(), HostAdoptError> {
    assert_zero_rows(
        conn,
        tables,
        "workflow_handoffs",
        "SELECT COUNT(*) FROM workflow_handoffs WHERE state IN ('queued', 'dispatched')",
        "Post-restore verification failed: active workflow_handoffs remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "bot_pages",
        "SELECT COUNT(*) FROM bot_pages WHERE visibility != 'private'",
        "Post-restore verification failed: non-private bot_pages remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "bot_worktrees",
        "SELECT COUNT(*) FROM bot_worktrees WHERE status IN ('PREPARING', 'ACTIVE', 'RELEASING')",
        "Post-restore verification failed: unquarantined bot_worktrees remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "bot_external_effects",
        "SELECT COUNT(*) FROM bot_external_effects
         WHERE state IN ('reserved', 'submitted')
            OR (state = 'released' AND (pending_cost_micros != 0 OR confirmed_cost_micros != 0))
            OR updated_at IS NULL
            OR updated_at < 0",
        "Post-restore verification failed: reserved, submitted, leaked-cost, or invalid-timestamp bot_external_effects remain",
    )?;
    if tables.contains("bot_external_effects") && !ctx.reset_effect_ids.is_empty() {
        let mut check = conn
            .prepare("SELECT updated_at FROM bot_external_effects WHERE effect_id = ?1")
            .map_err(sqlite_verify_err)?;
        let mut violations = 0u64;
        for effect_id in &ctx.reset_effect_ids {
            let updated_at: Option<i64> = check
                .query_row(params![effect_id], |r| r.get(0))
                .optional()
                .map_err(sqlite_verify_err)?;
            if updated_at != Some(ctx.now_ms) {
                violations += 1;
            }
        }
        if violations != 0 {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptVerificationFailed,
                format!(
                    "Post-restore verification failed: reset bot_external_effects updated_at mismatch (violations={violations})"
                ),
            ));
        }
    }
    assert_zero_rows(
        conn,
        tables,
        "bot_skill_script_approvals",
        "SELECT COUNT(*) FROM bot_skill_script_approvals",
        "Post-restore verification failed: bot_skill_script_approvals remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "owner_install_approvals",
        "SELECT COUNT(*) FROM owner_install_approvals WHERE status IN ('pending', 'approved')",
        "Post-restore verification failed: open owner_install_approvals remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "workflow_runs",
        "SELECT COUNT(*) FROM workflow_runs WHERE status IN ('PENDING', 'RUNNING', 'WAITING_HANDOFF')",
        "Post-restore verification failed: active workflow_runs remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "bot_occurrences",
        "SELECT COUNT(*) FROM bot_occurrences
         WHERE state IN ('pending', 'claimed')
            OR updated_at IS NULL
            OR updated_at < 0",
        "Post-restore verification failed: active or invalid-timestamp bot_occurrences remain",
    )?;
    if tables.contains("bot_occurrences") && !ctx.reset_occurrence_ids.is_empty() {
        let mut check = conn
            .prepare("SELECT updated_at FROM bot_occurrences WHERE occurrence_id = ?1")
            .map_err(sqlite_verify_err)?;
        let mut violations = 0u64;
        for occurrence_id in &ctx.reset_occurrence_ids {
            let updated_at: Option<i64> = check
                .query_row(params![occurrence_id], |r| r.get(0))
                .optional()
                .map_err(sqlite_verify_err)?;
            if updated_at != Some(ctx.now_ms) {
                violations += 1;
            }
        }
        if violations != 0 {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptVerificationFailed,
                format!(
                    "Post-restore verification failed: reset bot_occurrences updated_at mismatch (violations={violations})"
                ),
            ));
        }
    }
    assert_zero_rows(
        conn,
        tables,
        "bot_outbox_deliveries",
        "SELECT COUNT(*) FROM bot_outbox_deliveries
         WHERE state IN ('pending', 'claimed')
            OR (state = 'failed' AND (consumer_lease_owner IS NOT NULL OR lease_until IS NOT NULL))
            OR updated_at IS NULL
            OR updated_at < 0",
        "Post-restore verification failed: active, leased, or invalid-timestamp bot_outbox_deliveries remain",
    )?;
    if tables.contains("bot_outbox_deliveries") && !ctx.reset_delivery_ids.is_empty() {
        let mut check = conn
            .prepare("SELECT updated_at FROM bot_outbox_deliveries WHERE delivery_id = ?1")
            .map_err(sqlite_verify_err)?;
        let mut violations = 0u64;
        for delivery_id in &ctx.reset_delivery_ids {
            let updated_at: Option<i64> = check
                .query_row(params![delivery_id], |r| r.get(0))
                .optional()
                .map_err(sqlite_verify_err)?;
            if updated_at != Some(ctx.now_ms) {
                violations += 1;
            }
        }
        if violations != 0 {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptVerificationFailed,
                format!(
                    "Post-restore verification failed: reset bot_outbox_deliveries updated_at mismatch (violations={violations})"
                ),
            ));
        }
    }
    assert_zero_rows(
        conn,
        tables,
        "p45_install_intents",
        "SELECT COUNT(*) FROM p45_install_intents WHERE state = 'previewed'",
        "Post-restore verification failed: previewed p45_install_intents remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "bot_worktree_followups",
        "SELECT COUNT(*) FROM bot_worktree_followups WHERE status IN ('queued', 'dispatching')",
        "Post-restore verification failed: active bot_worktree_followups remain",
    )?;
    if tables.contains("bot_watch_cursors") {
        let cols = list_sqlite_columns(conn, "bot_watch_cursors")?;
        if cols.contains("watch_disabled") {
            assert_zero_rows(
                conn,
                tables,
                "bot_watch_cursors",
                "SELECT COUNT(*) FROM bot_watch_cursors WHERE watch_disabled != 1",
                "Post-restore verification failed: enabled bot_watch_cursors remain",
            )?;
        }
    }
    assert_zero_rows(
        conn,
        tables,
        "bot_mcp_tasks",
        "SELECT COUNT(*) FROM bot_mcp_tasks
         WHERE (terminal_at IS NULL AND (send_intent_state IS NULL OR send_intent_state != 'reconcile_required'))
            OR updated_at IS NULL
            OR updated_at < 0",
        "Post-restore verification failed: unreconciled or invalid-timestamp bot_mcp_tasks remain",
    )?;
    if tables.contains("bot_mcp_tasks") {
        let violations: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM bot_mcp_tasks
                 WHERE terminal_at IS NULL AND updated_at != ?1",
                params![ctx.now_ms],
                |r| r.get(0),
            )
            .map_err(sqlite_verify_err)?;
        if violations != 0 {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptVerificationFailed,
                format!(
                    "Post-restore verification failed: reset bot_mcp_tasks updated_at mismatch (violations={violations})"
                ),
            ));
        }
    }
    assert_zero_rows(
        conn,
        tables,
        "session_cli_processes",
        "SELECT COUNT(*) FROM session_cli_processes",
        "Post-restore verification failed: session_cli_processes rows remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "af_attach_worker_sessions",
        "SELECT COUNT(*) FROM af_attach_worker_sessions",
        "Post-restore verification failed: af_attach_worker_sessions rows remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "personal_web_sessions",
        "SELECT COUNT(*) FROM personal_web_sessions WHERE status = 'active'",
        "Post-restore verification failed: active personal_web_sessions remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "personal_action_approvals",
        "SELECT COUNT(*) FROM personal_action_approvals WHERE state IN ('proposed', 'pending_approval', 'claimed')",
        "Post-restore verification failed: active personal_action_approvals remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "personal_scheduled_read_runs",
        "SELECT COUNT(*) FROM personal_scheduled_read_runs WHERE status = 'running'",
        "Post-restore verification failed: running personal_scheduled_read_runs remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "personal_scheduled_reads",
        "SELECT COUNT(*) FROM personal_scheduled_reads WHERE paused_reason IS NULL",
        "Post-restore verification failed: unpaused personal_scheduled_reads remain",
    )?;
    assert_zero_rows(
        conn,
        tables,
        "personal_host_lease",
        "SELECT COUNT(*) FROM personal_host_lease WHERE restore_paused = 0 OR active_host_id IS NOT NULL",
        "Post-restore verification failed: personal_host_lease not restore_paused",
    )?;

    if tables.contains("desk_flags") {
        let sanitized: Option<String> = conn
            .query_row(
                "SELECT value FROM desk_flags WHERE key = 'post_restore_sanitized'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(sqlite_verify_err)?;
        if sanitized.as_deref() != Some("1") {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptVerificationFailed,
                "Post-restore verification failed: post_restore_sanitized flag not set",
            ));
        }
        let personal_paused: Option<String> = conn
            .query_row(
                "SELECT value FROM desk_flags WHERE key = 'post_restore_personal_paused'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(sqlite_verify_err)?;
        if personal_paused.as_deref() != Some("1") {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptVerificationFailed,
                "Post-restore verification failed: post_restore_personal_paused flag not set",
            ));
        }
        let epoch: Option<String> = conn
            .query_row(
                "SELECT value FROM desk_flags WHERE key = 'estop_epoch'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(sqlite_verify_err)?;
        if epoch.as_deref() != Some(ctx.expected_estop_epoch.to_string().as_str()) {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptVerificationFailed,
                "Post-restore verification failed: estop_epoch mismatch",
            ));
        }
        if ctx.expected_estop_active {
            let estop: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = 'estop'",
                    [],
                    |r| r.get(0),
                )
                .optional()
                .map_err(sqlite_verify_err)?;
            if estop.as_deref() != Some("1") {
                return Err(HostAdoptError::new(
                    HostAdoptErrorCode::AdoptVerificationFailed,
                    "Post-restore verification failed: live estop flag not preserved",
                ));
            }
        }
    }

    Ok(())
}

fn sanitize_and_verify_qa_tables(
    staged_db_path: &Path,
    now_iso: &str,
) -> Result<QaAdoptSanitizationReport, HostAdoptError> {
    let mut report = QaAdoptSanitizationReport::default();

    {
        let conn = Connection::open(staged_db_path).map_err(sqlite_stage_err)?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA journal_mode = DELETE;",
        )
        .map_err(sqlite_stage_err)?;
        let tables = list_sqlite_tables(&conn)?;

        conn.execute_batch("BEGIN IMMEDIATE;")
            .map_err(sqlite_stage_err)?;
        let tx_res = (|| -> Result<(), HostAdoptError> {
            if tables.contains("qa_requests") {
                let qa_req_cols = list_sqlite_columns(&conn, "qa_requests")?;
                let void_sql = if qa_req_cols.contains("approved_by_kind") {
                    "UPDATE qa_requests
                     SET state = 'closed', approved_by = NULL, approved_by_kind = NULL, approved_at = NULL, updated_at = ?1
                     WHERE state = 'draft'"
                } else {
                    "UPDATE qa_requests
                     SET state = 'closed', approved_by = NULL, approved_at = NULL, updated_at = ?1
                     WHERE state = 'draft'"
                };
                let draft_voided = conn
                    .execute(void_sql, params![now_iso])
                    .map_err(sqlite_stage_err)?;
                report.voided_requests += draft_voided as u64;

                if tables.contains("qa_attempts") {
                    let open_approved_voided = conn
                        .execute(
                            "UPDATE qa_requests
                             SET state = 'closed', updated_at = ?1
                             WHERE state = 'approved'
                               AND (
                                 EXISTS (
                                   SELECT 1 FROM qa_attempts
                                   WHERE qa_attempts.request_id = qa_requests.request_id
                                     AND qa_attempts.state IN ('queued', 'leased', 'running')
                                 )
                                 OR NOT EXISTS (
                                   SELECT 1 FROM qa_attempts
                                   WHERE qa_attempts.request_id = qa_requests.request_id
                                 )
                               )",
                            params![now_iso],
                        )
                        .map_err(sqlite_stage_err)?;
                    report.voided_requests += open_approved_voided as u64;
                }
            }

            if tables.contains("qa_attempts") {
                let attempts_updated = conn
                    .execute(
                        "UPDATE qa_attempts
                         SET state = 'unknown',
                             verdict = 'unknown',
                             code = COALESCE(code, 'adopt_sanitized'),
                             lease_id = NULL,
                             leased_by_node_id = NULL,
                             lease_granted_at = NULL,
                             lease_expires_mono_ms = NULL,
                             updated_at = ?1
                         WHERE state IN ('queued', 'leased', 'running')",
                        params![now_iso],
                    )
                    .map_err(sqlite_stage_err)?;
                report.unknown_attempts = attempts_updated as u64;

                let leases_cleared = conn
                    .execute(
                        "UPDATE qa_attempts
                         SET lease_id = NULL,
                             leased_by_node_id = NULL,
                             lease_granted_at = NULL,
                             lease_expires_mono_ms = NULL,
                             updated_at = ?1
                         WHERE lease_id IS NOT NULL
                            OR leased_by_node_id IS NOT NULL
                            OR lease_granted_at IS NOT NULL
                            OR lease_expires_mono_ms IS NOT NULL",
                        params![now_iso],
                    )
                    .map_err(sqlite_stage_err)?;
                report.cleared_leases = report.unknown_attempts + leases_cleared as u64;
            }

            if tables.contains("qa_job_leases") {
                let active_leases_released = conn
                    .execute(
                        "UPDATE qa_job_leases
                         SET state = 'released', released_at = COALESCE(released_at, ?1)
                         WHERE state = 'active'",
                        params![now_iso],
                    )
                    .map_err(sqlite_stage_err)?;
                report.cleared_leases += active_leases_released as u64;
            }

            if tables.contains("qa_nodes") {
                let nodes_updated = conn
                    .execute(
                        "UPDATE qa_nodes SET state = 'revoked', updated_at = ?1 WHERE state != 'revoked'",
                        params![now_iso],
                    )
                    .map_err(sqlite_stage_err)?;
                report.revoked_nodes = nodes_updated as u64;
            }

            Ok(())
        })();

        match tx_res {
            Ok(()) => conn.execute_batch("COMMIT;").map_err(sqlite_stage_err)?,
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err);
            }
        }
    }

    let verify_conn = Connection::open_with_flags(staged_db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sqlite_verify_err)?;
    verify_conn
        .execute_batch("PRAGMA busy_timeout = 5000;")
        .map_err(sqlite_verify_err)?;
    assert_quick_check_ok(&verify_conn)?;
    let tables = list_sqlite_tables(&verify_conn)?;

    assert_zero_rows(
        &verify_conn,
        &tables,
        "qa_attempts",
        "SELECT COUNT(*) FROM qa_attempts WHERE state IN ('queued', 'leased', 'running')",
        "QA adopt verification failed: unfinished qa_attempts remain",
    )?;
    assert_zero_rows(
        &verify_conn,
        &tables,
        "qa_attempts",
        "SELECT COUNT(*) FROM qa_attempts WHERE lease_id IS NOT NULL OR leased_by_node_id IS NOT NULL OR lease_granted_at IS NOT NULL OR lease_expires_mono_ms IS NOT NULL",
        "QA adopt verification failed: active qa_attempts leases remain",
    )?;
    assert_zero_rows(
        &verify_conn,
        &tables,
        "qa_job_leases",
        "SELECT COUNT(*) FROM qa_job_leases WHERE state = 'active'",
        "QA adopt verification failed: active qa_job_leases remain",
    )?;
    assert_zero_rows(
        &verify_conn,
        &tables,
        "qa_requests",
        "SELECT COUNT(*) FROM qa_requests WHERE state = 'draft'",
        "QA adopt verification failed: draft qa_requests remain",
    )?;
    assert_zero_rows(
        &verify_conn,
        &tables,
        "qa_nodes",
        "SELECT COUNT(*) FROM qa_nodes WHERE state != 'revoked'",
        "QA adopt verification failed: active qa_nodes remain",
    )?;

    Ok(report)
}

fn reissue_runner_lock_token(runner_lock_path: &Path, now_iso: &str) -> Result<(), HostAdoptError> {
    let fresh_token = generate_secure_token()?;
    let fresh_runner_id = Uuid::new_v4().to_string();

    let mut payload = match fs::read_to_string(runner_lock_path) {
        Ok(raw) => {
            let parsed: Value = serde_json::from_str(&raw).map_err(|err| {
                HostAdoptError::new(
                    HostAdoptErrorCode::AdoptStagingFailed,
                    format!(
                        "Failed to parse runner lock '{}': {err}",
                        runner_lock_path.display()
                    ),
                )
            })?;
            parsed.as_object().cloned().ok_or_else(|| {
                HostAdoptError::new(
                    HostAdoptErrorCode::AdoptStagingFailed,
                    format!(
                        "Runner lock '{}' must contain a JSON object",
                        runner_lock_path.display()
                    ),
                )
            })?
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(err) => {
            return Err(HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!(
                    "Failed to read runner lock '{}': {err}",
                    runner_lock_path.display()
                ),
            ));
        }
    };

    payload.insert("token".to_string(), json!(fresh_token));
    payload.insert("runnerId".to_string(), json!(fresh_runner_id));
    payload.insert("startedAt".to_string(), json!(now_iso));

    let encoded = format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(payload)).map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to serialize runner lock: {err}"),
            )
        })?
    );
    atomic_write_file_durable(runner_lock_path, encoded.as_bytes(), 0o600)
}

fn count_live_session_entries(items: &[Value], now: DateTime<Utc>) -> usize {
    items
        .iter()
        .filter(|item| {
            let Some(exp_str) = item.get("expiresAt").and_then(Value::as_str) else {
                return true;
            };
            DateTime::parse_from_rfc3339(exp_str)
                .map(|dt| dt.with_timezone(&Utc) > now)
                .unwrap_or(true)
        })
        .count()
}

fn backup_corrupt_file(path: &Path, raw: &[u8], now_ms: i64) -> Result<PathBuf, HostAdoptError> {
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(REMOTE_ACCESS_FILENAME);
    let backup_path = path.with_file_name(format!("{file_name}.corrupt-{now_ms}.bak"));
    atomic_write_file_durable(&backup_path, raw, 0o600)?;
    Ok(backup_path)
}

fn wipe_remote_access_sessions(
    remote_access_path: &Path,
    now: DateTime<Utc>,
) -> Result<(usize, Option<PathBuf>), HostAdoptError> {
    if !remote_access_path.is_file() {
        return Ok((0, None));
    }

    let raw_bytes = fs::read(remote_access_path).map_err(|err| {
        HostAdoptError::new(
            HostAdoptErrorCode::AdoptStagingFailed,
            format!("Failed to read {REMOTE_ACCESS_FILENAME}: {err}"),
        )
    })?;

    let parsed_obj = std::str::from_utf8(&raw_bytes)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|val| val.as_object().cloned());

    let (mut obj, reset_backup) = match parsed_obj {
        Some(obj) => (obj, None),
        None => {
            let backup_path =
                backup_corrupt_file(remote_access_path, &raw_bytes, now.timestamp_millis())?;
            let mut fresh = serde_json::Map::new();
            fresh.insert("enabled".to_string(), json!(false));
            fresh.insert("hasPassword".to_string(), json!(false));
            fresh.insert("devices".to_string(), Value::Array(Vec::new()));
            fresh.insert("sessions".to_string(), Value::Array(Vec::new()));
            (fresh, Some(backup_path))
        }
    };

    let mut wiped = 0usize;
    for key in ["devices", "sessions"] {
        if let Some(arr) = obj.get(key).and_then(Value::as_array) {
            wiped += count_live_session_entries(arr, now);
            obj.insert(key.to_string(), Value::Array(Vec::new()));
        }
    }

    let encoded = format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(obj)).map_err(|err| {
            HostAdoptError::new(
                HostAdoptErrorCode::AdoptStagingFailed,
                format!("Failed to encode {REMOTE_ACCESS_FILENAME}: {err}"),
            )
        })?
    );
    atomic_write_file_durable(remote_access_path, encoded.as_bytes(), 0o600)?;
    Ok((wiped, reset_backup))
}

fn sqlite_stage_err(err: af_desk_db::rusqlite::Error) -> HostAdoptError {
    HostAdoptError::new(HostAdoptErrorCode::AdoptStagingFailed, err.to_string())
}

fn sqlite_verify_err(err: af_desk_db::rusqlite::Error) -> HostAdoptError {
    HostAdoptError::new(HostAdoptErrorCode::AdoptVerificationFailed, err.to_string())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use std::collections::BTreeMap;

    use af_desk_db::DeskDb;
    use af_desk_db::rusqlite::{Connection, OptionalExtension, params};
    use af_desk_db::write_bots::AppendMemoryNoteInput;
    use serde_json::json;

    use super::{
        AdoptGlobalHold, AdoptRestoredHostOptions, HostAdoptErrorCode, LiveCredentialSnapshot,
        OfflineBackupRestoreOptions, PROVIDER_ACCOUNT_KEY_GENERATIONS_DDL,
        SqliteRestoreSanitizationReport, StagedCredentialExpectations, adopt_restored_host,
        list_sqlite_tables, restore_backup_offline, sanitize_restored_credentials,
        verify_staged_credentials_read_only,
    };

    fn migrations_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../af-desk-db/migrations")
    }

    fn temp_home(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-817-adopt-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir temp home");
        dir
    }

    #[test]
    fn adopt_restored_host_purges_tombstoned_notes_and_fails_closed_on_readonly_memory_md() {
        let home = temp_home("memory-tombstone");
        let db_path = home.join("agentflow.db");
        {
            let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
            db.upsert_provider_binding(
                "bind-adopt",
                &json!({
                    "harness": "codex",
                    "model": "gpt-5",
                    "authMode": "host_cli_login"
                }),
            )
            .expect("upsert binding");
            db.create_bot(&json!({
                "botId": "bot-adopt",
                "slug": "bot-adopt",
                "displayName": "Adopt Bot",
                "kind": "assistant",
                "role": "Helper",
                "bindingId": "bind-adopt"
            }))
            .expect("create bot");
            db.append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-adopt",
                note_id: "adopt-revoked",
                title: "Adopt Revoked",
                body: "QAXREVOKED_ADOPT",
                pinned: false,
                priority: 5,
                expires_at: None,
                scope_ref: None,
            })
            .expect("append revoked");
            db.append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-adopt",
                note_id: "adopt-normal",
                title: "Adopt Normal",
                body: "QAXNORMAL_ADOPT",
                pinned: false,
                priority: 1,
                expires_at: None,
                scope_ref: None,
            })
            .expect("append normal");
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO bot_memory_tombstones (bot_id, note_id, rev, forgotten_at) \
                     VALUES ('bot-adopt', 'adopt-revoked', 2, 1000)",
                    params![],
                )?;
                Ok(())
            })
            .expect("seed tombstone overlapping note");
            db.close().expect("close db");
        }

        let bot_dir = home.join("bots").join("bot-adopt");
        fs::create_dir_all(&bot_dir).expect("mkdir bot dir");
        let memory_md = bot_dir.join("MEMORY.md");
        fs::write(&memory_md, "QAXREVOKED_ADOPT stale file").expect("write MEMORY.md");

        let hold = Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        });

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bot_dir, fs::Permissions::from_mode(0o555))
                .expect("chmod readonly");
            let err =
                adopt_restored_host(AdoptRestoredHostOptions::new(home.clone(), hold.clone()))
                    .expect_err("readonly MEMORY.md dir must fail closed");
            assert_eq!(err.code, HostAdoptErrorCode::AdoptStagingFailed);
            fs::set_permissions(&bot_dir, fs::Permissions::from_mode(0o755))
                .expect("restore permissions");
            assert!(memory_md.exists());
        }

        let res = adopt_restored_host(AdoptRestoredHostOptions::new(home.clone(), hold))
            .expect("adopt succeeds when writable");
        assert!(res.ok);
        assert!(!memory_md.exists());

        let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen after adopt");
        let notes = reopened
            .list_bot_memory_notes("bot-adopt", true)
            .expect("list after adopt");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["noteId"], "adopt-normal");
        reopened
            .with_conn(|conn| {
                let raw_revoked: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM p4_bot_memory_notes WHERE note_id = 'adopt-revoked'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(raw_revoked, 0);
                Ok(())
            })
            .expect("verify physical removal");

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn adopt_restored_host_migrates_pre_tombstone_floor_db_and_boots_cleanly_on_next_open() {
        let home = temp_home("pre-migration-adopt");
        let db_path = home.join("agentflow.db");
        {
            let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
            db.upsert_provider_binding(
                "bind-pre",
                &json!({
                    "harness": "codex",
                    "model": "gpt-5",
                    "authMode": "host_cli_login"
                }),
            )
            .expect("upsert binding");
            db.create_bot(&json!({
                "botId": "bot-pre",
                "slug": "bot-pre",
                "displayName": "Pre Migration Bot",
                "kind": "assistant",
                "role": "Helper",
                "bindingId": "bind-pre"
            }))
            .expect("create bot");
            db.append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-pre",
                note_id: "pre-revoked",
                title: "Pre Revoked",
                body: "QAXREVOKED_PRE_MIGRATION",
                pinned: false,
                priority: 5,
                expires_at: None,
                scope_ref: None,
            })
            .expect("append revoked");
            db.append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-pre",
                note_id: "pre-normal",
                title: "Pre Normal",
                body: "QAXNORMAL_PRE_MIGRATION",
                pinned: false,
                priority: 1,
                expires_at: None,
                scope_ref: None,
            })
            .expect("append normal");
            db.with_conn(|conn| {
                conn.execute_batch(
                    "PRAGMA foreign_keys = OFF;
                     INSERT INTO bot_memory_tombstones (bot_id, note_id, rev, forgotten_at)
                     VALUES ('bot-pre', 'pre-revoked', 2, 1000);
                     CREATE TABLE __legacy_bot_memory_tombstones (
                         bot_id text NOT NULL,
                         note_id text NOT NULL,
                         rev integer NOT NULL,
                         forgotten_at integer NOT NULL,
                         CONSTRAINT bot_memory_tombstones_pk PRIMARY KEY(bot_id, note_id),
                         CONSTRAINT fk_bot_memory_tombstones_bot_id_bots_bot_id_fk FOREIGN KEY (bot_id) REFERENCES bots(bot_id),
                         CONSTRAINT bot_memory_tombstones_rev_chk CHECK(rev >= 1),
                         CONSTRAINT bot_memory_tombstones_forgotten_at_chk CHECK(forgotten_at >= 0)
                     );
                     INSERT INTO __legacy_bot_memory_tombstones
                     SELECT bot_id, note_id, rev, forgotten_at FROM bot_memory_tombstones;
                     DROP TABLE bot_memory_tombstones;
                     ALTER TABLE __legacy_bot_memory_tombstones RENAME TO bot_memory_tombstones;
                     DROP TABLE IF EXISTS bot_memory_generation_floors;
                     DROP TABLE IF EXISTS bot_conversation_resume_floors;
                     DELETE FROM __drizzle_migrations WHERE name = '20261213010000_bot_memory_tombstones_detached';
                     PRAGMA foreign_keys = ON;",
                )?;
                Ok(())
            })
            .expect("downgrade db to pre-migration schema");
            db.close().expect("close pre-migration db");
        }

        let hold = Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        });
        let mut opts = AdoptRestoredHostOptions::new(home.clone(), hold);
        opts.migrations_dir = Some(migrations_dir());
        let res = adopt_restored_host(opts).expect("adopt pre-migration db must succeed");
        assert!(res.ok);

        let reopened = DeskDb::open(&db_path, Some(&migrations_dir()))
            .expect("second DeskDb::open after pre-migration adopt must boot cleanly");
        let notes = reopened
            .list_bot_memory_notes("bot-pre", true)
            .expect("list notes after second boot");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["noteId"], "pre-normal");

        reopened
            .with_conn(|conn| {
                let mig_applied: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM __drizzle_migrations WHERE name = '20261213010000_bot_memory_tombstones_detached'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(mig_applied, 1);
                let raw_revoked: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM p4_bot_memory_notes WHERE note_id = 'pre-revoked'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(raw_revoked, 0);
                let floor_gen: i64 = conn.query_row(
                    "SELECT min_generation FROM bot_memory_generation_floors WHERE bot_id = 'bot-pre'",
                    [],
                    |r| r.get(0),
                )?;
                assert!(floor_gen >= 1);
                Ok(())
            })
            .expect("verify drizzle migration recorded and tombstone purged");

        let _ = fs::remove_dir_all(&home);
    }

    fn key_generation_row(conn: &Connection, account_id: &str) -> Option<(i64, Option<String>)> {
        conn.query_row(
            "SELECT generation, registration_id FROM provider_account_key_generations WHERE account_id = ?1",
            params![account_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .expect("read key generation row")
    }

    #[test]
    fn adopt_restored_host_revokes_mcp_tokens_and_resets_key_registrations() {
        let home = temp_home("credential-adopt");
        let db_path = home.join("agentflow.db");
        let account_id = {
            let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");
            let account = db
                .create_provider_account_with_key(
                    &json!({
                        "providerKind": "claude",
                        "label": "adopt-keyed",
                        "authMode": "subscription_cli"
                    }),
                    "reg-adopt-1",
                )
                .expect("create keyed account");
            db.issue_mcp_token("adopt-token-active", "agent", "adopt-s1", None)
                .expect("issue token");
            db.close().expect("close db");
            account["id"].as_str().expect("account id").to_string()
        };
        let before = {
            let conn = Connection::open(&db_path).expect("open raw db");
            key_generation_row(&conn, &account_id).expect("seeded generation row")
        };
        assert_eq!(before.1.as_deref(), Some("reg-adopt-1"));

        let hold = Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        });
        let mut opts = AdoptRestoredHostOptions::new(home.clone(), hold);
        opts.migrations_dir = Some(migrations_dir());
        let res = adopt_restored_host(opts).expect("adopt succeeds");
        let report = res.sqlite_sanitization.expect("sqlite report");
        assert!(report.revoked_restored_mcp_tokens >= 1);
        assert_eq!(report.reset_restored_key_registrations, 1);
        assert_eq!(report.archived_restored_provider_accounts, 0);

        let reopened = DeskDb::open(&db_path, Some(&migrations_dir())).expect("reopen");
        assert_eq!(
            reopened
                .verify_mcp_token("adopt-token-active")
                .expect("verify token"),
            None
        );
        assert!(
            !reopened
                .provider_account_key_registrations()
                .expect("registrations")
                .contains_key(&account_id)
        );
        let account = reopened
            .get_provider_account(&account_id)
            .expect("account kept");
        assert!(account["archivedAt"].is_null(), "{account}");
        reopened.close().expect("close reopened");
        let conn = Connection::open(&db_path).expect("open raw db after adopt");
        let after = key_generation_row(&conn, &account_id).expect("generation row");
        assert_eq!(after.0, before.0 + 1);
        assert_eq!(after.1, None);
        drop(conn);

        let _ = fs::remove_dir_all(&home);
    }

    fn legacy_staged_db(home: &std::path::Path) -> PathBuf {
        let path = home.join("legacy-staged.db");
        let conn = Connection::open(&path).expect("open legacy staged");
        conn.execute_batch(
            "CREATE TABLE provider_accounts (
                 id text PRIMARY KEY,
                 enabled integer NOT NULL,
                 updated_at text NOT NULL,
                 archived_at text
             );
             CREATE TABLE mcp_tokens (token_hash text PRIMARY KEY, revoked_at text);
             INSERT INTO provider_accounts VALUES ('acct-kept', 1, 't0', NULL);
             INSERT INTO provider_accounts VALUES ('acct-revoked', 1, 't0', NULL);
             INSERT INTO mcp_tokens VALUES ('h1', NULL);",
        )
        .expect("seed legacy staged db");
        path
    }

    #[test]
    fn sanitize_restored_credentials_creates_missing_generation_table_and_keeps_live_floor() {
        let home = temp_home("legacy-generations");
        let staged = legacy_staged_db(&home);
        let live = LiveCredentialSnapshot {
            active_account_ids: ["acct-kept".to_string()].into_iter().collect(),
            key_generations: [
                ("acct-kept".to_string(), (4, Some("reg-live".to_string()))),
                ("acct-revoked".to_string(), (7, None)),
            ]
            .into_iter()
            .collect(),
            has_any_account_history: true,
            revoked_personal_connections: BTreeMap::new(),
        };
        let mut report = SqliteRestoreSanitizationReport::default();
        sanitize_restored_credentials(&staged, Some(&live), 1_000, &mut report)
            .expect("legacy staged db sanitizes");
        assert_eq!(report.archived_restored_provider_accounts, 1);
        assert_eq!(report.carried_forward_key_generations, 2);
        assert_eq!(report.revoked_restored_mcp_tokens, 1);

        let conn = Connection::open(&staged).expect("reopen staged");
        let ddl: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'provider_account_key_generations'",
                [],
                |r| r.get(0),
            )
            .expect("created table ddl");
        assert_eq!(
            ddl,
            PROVIDER_ACCOUNT_KEY_GENERATIONS_DDL.trim_end_matches(';')
        );
        assert_eq!(
            key_generation_row(&conn, "acct-kept"),
            Some((4, Some("reg-live".to_string())))
        );
        assert_eq!(key_generation_row(&conn, "acct-revoked"), Some((8, None)));
        let revoked: (i64, Option<String>) = conn
            .query_row(
                "SELECT enabled, archived_at FROM provider_accounts WHERE id = 'acct-revoked'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("revoked account row");
        assert_eq!(revoked.0, 0);
        assert!(revoked.1.is_some());
        drop(conn);

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn sanitize_restored_credentials_unbinds_all_accounts_on_fresh_or_empty_live_host() {
        for (label, live) in [
            ("fresh-none", None),
            ("fresh-empty", Some(LiveCredentialSnapshot::default())),
        ] {
            let home = temp_home(label);
            let staged = legacy_staged_db(&home);
            {
                let conn = Connection::open(&staged).expect("open staged");
                conn.execute_batch(PROVIDER_ACCOUNT_KEY_GENERATIONS_DDL)
                    .expect("create generations");
                conn.execute(
                    "INSERT INTO provider_account_key_generations VALUES ('acct-kept', 3, 'reg-backup')",
                    params![],
                )
                .expect("seed backup registration");
            }
            let mut report = SqliteRestoreSanitizationReport::default();
            sanitize_restored_credentials(&staged, live.as_ref(), 1_000, &mut report)
                .expect("fresh host sanitizes");
            assert_eq!(report.reset_restored_key_registrations, 2, "{label}");
            assert_eq!(report.archived_restored_provider_accounts, 0, "{label}");

            let conn = Connection::open(&staged).expect("reopen staged");
            assert_eq!(key_generation_row(&conn, "acct-kept"), Some((4, None)));
            assert_eq!(key_generation_row(&conn, "acct-revoked"), Some((1, None)));
            let active: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM provider_accounts WHERE archived_at IS NULL",
                    [],
                    |r| r.get(0),
                )
                .expect("active count");
            assert_eq!(active, 2, "{label}");
            drop(conn);
            let _ = fs::remove_dir_all(&home);
        }
    }

    #[test]
    fn verify_staged_credentials_rejects_active_account_absent_from_live_host() {
        let home = temp_home("verify-subset");
        let staged = legacy_staged_db(&home);
        let live = LiveCredentialSnapshot {
            active_account_ids: ["acct-kept".to_string()].into_iter().collect(),
            key_generations: BTreeMap::new(),
            has_any_account_history: true,
            revoked_personal_connections: BTreeMap::new(),
        };
        let conn = Connection::open(&staged).expect("open staged");
        conn.execute("UPDATE mcp_tokens SET revoked_at = 't1'", params![])
            .expect("revoke tokens");
        let tables = list_sqlite_tables(&conn).expect("tables");
        let err = verify_staged_credentials_read_only(
            &conn,
            &tables,
            Some(&live),
            &StagedCredentialExpectations::default(),
        )
        .expect_err("extra active account must fail closed");
        assert_eq!(err.code, HostAdoptErrorCode::AdoptVerificationFailed);
        let err = verify_staged_credentials_read_only(
            &conn,
            &tables,
            None,
            &StagedCredentialExpectations::default(),
        )
        .expect_err("fresh host without generation table must fail closed");
        assert_eq!(err.code, HostAdoptErrorCode::AdoptVerificationFailed);
        drop(conn);
        let _ = fs::remove_dir_all(&home);
    }

    struct RemoveOnDrop(PathBuf);

    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sanitize_and_verify_restored_desk_db_clears_completion_check_process_identity() {
        let home = RemoveOnDrop(temp_home("cc-ident"));
        let staged = home.0.join("agentflow.db");
        let db =
            af_desk_db::DeskDb::open(&staged, Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db");
        let chain = db
            .create_completion_check_chain(af_desk_db::CreateCompletionCheckChainInput {
                project_id: "p1",
                session_id: "s1",
                origin_turn_id: "t1",
                origin_thread_id: "th1",
                commands_hash: &"a".repeat(64),
                code_fingerprint: Some("fp"),
                origin_elevation_grant: "owner",
                origin_autonomy: "full",
                initial_close: None,
            })
            .expect("create chain")
            .expect("chain");
        db.try_start_completion_check(&chain.id, None)
            .expect("start check");
        db.set_completion_check_identity(
            &chain.id,
            &af_desk_db::StoredCheckProcessIdentity {
                pgid: 99999,
                boot_id: "boot-old".to_string(),
                leader_lstart: "Mon Jan 1 00:00:00 2026".to_string(),
                restore_generation: String::new(),
            },
        )
        .expect("set identity");
        db.mark_completion_check_unverified(&chain.id, Some("2026-01-01T00:00:00Z"))
            .expect("mark unverified");
        drop(db);

        let now_ms = chrono::Utc::now().timestamp_millis();
        crate::host_adopt::sanitize_and_verify_restored_desk_db(
            &staged,
            &BTreeMap::new(),
            false,
            1,
            now_ms,
        )
        .expect("sanitize");

        let conn = Connection::open(&staged).expect("reopen");
        type CheckProcessIdentityRow = (
            Option<i64>,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let row: CheckProcessIdentityRow = conn
            .query_row(
                "SELECT check_pgid, check_boot_id, check_leader_lstart, \
                        check_restore_generation, check_unverified_since \
                 FROM completion_check_chains WHERE id = ?1",
                [&chain.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .expect("query identity");
        assert_eq!(row, (None, None, None, None, None));
    }

    fn copy_pre_limit_notifications_migrations(dest: &std::path::Path) {
        for entry in fs::read_dir(migrations_dir()).expect("read migrations dir") {
            let entry = entry.expect("migration entry");
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name == "meta" || name >= "20261231090000_session_limit_notifications" {
                continue;
            }
            let sql_path = path.join("migration.sql");
            if !sql_path.is_file() {
                continue;
            }
            let target_dir = dest.join(name);
            fs::create_dir_all(&target_dir).expect("mkdir migration");
            fs::copy(&sql_path, target_dir.join("migration.sql")).expect("copy migration sql");
        }
    }

    #[test]
    fn restore_and_adopt_preserve_pre_upgrade_install_origin_without_guessing_lost_marker() {
        let root = temp_home("limit-origin-restore-adopt");
        let pre_mig = root.join("pre-migrations");
        copy_pre_limit_notifications_migrations(&pre_mig);

        let backup_path = root.join("pre-upgrade-backup.db");
        {
            let pre_db = DeskDb::open(&backup_path, Some(&pre_mig)).expect("seed pre-upgrade db");
            pre_db.close().expect("close pre-upgrade db");
        }
        Connection::open(&backup_path)
            .expect("open backup for delete mode")
            .execute_batch("PRAGMA journal_mode = DELETE;")
            .expect("switch backup journal mode");

        let restore_home = root.join("restore-home");
        fs::create_dir_all(&restore_home).expect("mkdir restore home");
        let mut restore_opts =
            OfflineBackupRestoreOptions::new(restore_home.clone(), backup_path.clone());
        restore_opts.migrations_dir = Some(migrations_dir());
        let restored = restore_backup_offline(restore_opts).expect("offline restore succeeds");
        assert!(restored.ok);

        let restored_db = DeskDb::open(&restore_home.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open restored db");
        assert_eq!(
            restored_db
                .read_limit_resume_install_origin()
                .expect("restored origin"),
            af_desk_db::settings::LimitResumeInstallOrigin::VerifiedExistingInstall
        );
        let restored_policy = restored_db.resolve_effective_sessions_limit_policy(&restore_home);
        assert!(restored_policy.allows_auto_resume());
        let patched = restored_db
            .patch_settings_json_for_server_with_reply_style(
                &restore_home,
                &json!({ "theme": "dark" }),
                af_desk_db::settings::SettingsWriter::LocalOwner,
                false,
            )
            .expect("settings save must not fail with install_origin_unknown");
        assert_eq!(patched["sessions"]["limitResumeMode"], json!("auto_resume"));
        restored_db.close().expect("close restored db");
        drop(restored_db);

        let adopt_home = root.join("adopt-home");
        fs::create_dir_all(&adopt_home).expect("mkdir adopt home");
        fs::copy(&backup_path, adopt_home.join("agentflow.db")).expect("copy pre-upgrade db");
        let hold = Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        });
        let mut adopt_opts = AdoptRestoredHostOptions::new(adopt_home.clone(), hold.clone());
        adopt_opts.migrations_dir = Some(migrations_dir());
        let adopted = adopt_restored_host(adopt_opts).expect("adopt pre-upgrade db succeeds");
        assert!(adopted.ok);

        let adopted_db = DeskDb::open(&adopt_home.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open adopted db");
        assert_eq!(
            adopted_db
                .read_limit_resume_install_origin()
                .expect("adopted origin"),
            af_desk_db::settings::LimitResumeInstallOrigin::VerifiedExistingInstall
        );
        let adopted_policy = adopted_db.resolve_effective_sessions_limit_policy(&adopt_home);
        assert!(adopted_policy.allows_auto_resume());
        adopted_db.close().expect("close adopted db");
        drop(adopted_db);

        let lost_backup_path = root.join("migrated-lost-marker-backup.db");
        {
            let db = DeskDb::open(&lost_backup_path, Some(&migrations_dir()))
                .expect("seed migrated backup");
            db.with_conn(|conn| {
                conn.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [af_desk_db::settings::LIMIT_RESUME_INSTALL_ORIGIN_KEY],
                )?;
                Ok(())
            })
            .expect("delete origin marker");
            db.close().expect("close migrated backup");
        }
        Connection::open(&lost_backup_path)
            .expect("open lost backup for delete mode")
            .execute_batch("PRAGMA journal_mode = DELETE;")
            .expect("switch lost backup journal mode");

        let lost_restore_home = root.join("lost-restore-home");
        fs::create_dir_all(&lost_restore_home).expect("mkdir lost restore home");
        let mut lost_restore_opts =
            OfflineBackupRestoreOptions::new(lost_restore_home.clone(), lost_backup_path.clone());
        lost_restore_opts.migrations_dir = Some(migrations_dir());
        restore_backup_offline(lost_restore_opts).expect("restore lost-marker backup");
        let lost_restored_db = DeskDb::open(
            &lost_restore_home.join("agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open lost restored db");
        assert_eq!(
            lost_restored_db
                .read_limit_resume_install_origin()
                .expect("lost restored origin"),
            af_desk_db::settings::LimitResumeInstallOrigin::Unknown
        );
        let lost_restored_policy =
            lost_restored_db.resolve_effective_sessions_limit_policy(&lost_restore_home);
        assert!(!lost_restored_policy.allows_auto_resume());
        lost_restored_db.close().expect("close lost restored db");
        drop(lost_restored_db);

        let lost_adopt_home = root.join("lost-adopt-home");
        fs::create_dir_all(&lost_adopt_home).expect("mkdir lost adopt home");
        fs::copy(&lost_backup_path, lost_adopt_home.join("agentflow.db"))
            .expect("copy lost-marker db");
        let mut lost_adopt_opts = AdoptRestoredHostOptions::new(lost_adopt_home.clone(), hold);
        lost_adopt_opts.migrations_dir = Some(migrations_dir());
        adopt_restored_host(lost_adopt_opts).expect("adopt lost-marker db");
        let lost_adopted_db = DeskDb::open(
            &lost_adopt_home.join("agentflow.db"),
            Some(&migrations_dir()),
        )
        .expect("open lost adopted db");
        assert_eq!(
            lost_adopted_db
                .read_limit_resume_install_origin()
                .expect("lost adopted origin"),
            af_desk_db::settings::LimitResumeInstallOrigin::Unknown
        );
        let lost_adopted_policy =
            lost_adopted_db.resolve_effective_sessions_limit_policy(&lost_adopt_home);
        assert!(!lost_adopted_policy.allows_auto_resume());
        lost_adopted_db.close().expect("close lost adopted db");
        drop(lost_adopted_db);

        let _ = fs::remove_dir_all(&root);
    }
}
