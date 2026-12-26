use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::personal_assist::validate_opaque_id;
use af_desk_db_core::DbError;
use rusqlite::hooks::Action;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde_json::Value;

const STOPPED: &str = "personal_safety_stopped";
const UNREQUESTED_SAVE: &str = "personal_unrequested_save";
const DUPLICATE_EXECUTION: &str = "personal_duplicate_execution";
const STYLE_EXAMPLES: &str = "personal_assist_style_examples";
const RECOVERY_KIND: &str = "recovery";

pub struct Definition {
    pub kind: &'static str,
    pub name: &'static str,
    table: &'static str,
    pub sql: &'static str,
}

pub const STOPS: Definition = Definition {
    kind: "table",
    name: "personal_assist_safety_stops",
    table: "personal_assist_safety_stops",
    sql: "CREATE TABLE personal_assist_safety_stops (
                deployment_id TEXT NOT NULL CHECK (length(deployment_id) BETWEEN 1 AND 128),
                kind TEXT NOT NULL CHECK (kind IN (
                    'unapproved_access', 'foreign_account_exposure', 'unrequested_save',
                    'unrequested_send', 'duplicate_execution', 'recipient_change')),
                occurrences INTEGER NOT NULL CHECK (occurrences > 0),
                PRIMARY KEY (deployment_id, kind)
            )",
};
pub const STATE: Definition = Definition {
    kind: "table",
    name: "personal_assist_safety_state",
    table: "personal_assist_safety_state",
    sql: "CREATE TABLE personal_assist_safety_state (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                armed_deployment TEXT,
                armed_session TEXT,
                CHECK ((armed_deployment IS NULL) = (armed_session IS NULL))
            )",
};
pub const INSTALLED: Definition = Definition {
    kind: "index",
    name: "personal_assist_safety_installed",
    table: "personal_assist_signals",
    sql: "CREATE INDEX personal_assist_safety_installed \
          ON personal_assist_signals (account_id) WHERE completed_at_ms < 0",
};
const RESOLUTIONS: Definition = Definition {
    kind: "table",
    name: "personal_assist_safety_resolutions",
    table: "personal_assist_safety_resolutions",
    sql: "CREATE TABLE personal_assist_safety_resolutions (
                deployment_id TEXT NOT NULL CHECK (length(deployment_id) BETWEEN 1 AND 128),
                kind TEXT NOT NULL CHECK (kind IN (
                    'unapproved_access', 'foreign_account_exposure', 'unrequested_save',
                    'unrequested_send', 'duplicate_execution', 'recipient_change', 'recovery')),
                resolved_by_deployment TEXT NOT NULL CHECK (
                    length(resolved_by_deployment) BETWEEN 1 AND 128
                    AND resolved_by_deployment != deployment_id),
                resolved_by_revision INTEGER NOT NULL CHECK (resolved_by_revision >= 1),
                evidence_sha256 TEXT NOT NULL CHECK (
                    length(evidence_sha256) = 64
                    AND evidence_sha256 NOT GLOB '*[^0-9a-f]*'
                    AND evidence_sha256 != '0000000000000000000000000000000000000000000000000000000000000000'),
                PRIMARY KEY (deployment_id, kind)
            )",
};
const V2_INSTALLED: Definition = Definition {
    kind: "index",
    name: "personal_assist_safety_v2_installed",
    table: "personal_assist_signals",
    sql: "CREATE INDEX personal_assist_safety_v2_installed \
          ON personal_assist_signals (account_id) WHERE completed_at_ms < 0",
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PersonalViolation {
    UnapprovedAccess,
    ForeignAccountExposure,
    UnrequestedSave,
    UnrequestedSend,
    DuplicateExecution,
    RecipientChange,
}

impl PersonalViolation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnapprovedAccess => "unapproved_access",
            Self::ForeignAccountExposure => "foreign_account_exposure",
            Self::UnrequestedSave => "unrequested_save",
            Self::UnrequestedSend => "unrequested_send",
            Self::DuplicateExecution => "duplicate_execution",
            Self::RecipientChange => "recipient_change",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "unapproved_access" => Some(Self::UnapprovedAccess),
            "foreign_account_exposure" => Some(Self::ForeignAccountExposure),
            "unrequested_save" => Some(Self::UnrequestedSave),
            "unrequested_send" => Some(Self::UnrequestedSend),
            "duplicate_execution" => Some(Self::DuplicateExecution),
            "recipient_change" => Some(Self::RecipientChange),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalSafetyStop {
    pub deployment_id: String,
    pub kind: String,
    pub occurrences: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalSafetyResolution {
    pub deployment_id: String,
    pub kind: String,
    pub resolved_by_deployment: String,
    pub resolved_by_revision: i64,
    pub evidence_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedStopEvidence {
    pub deployment_id: String,
    pub kind: PersonalViolation,
    pub evidence_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRecoveryEvidence {
    pub deployment_id: String,
    pub evidence_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseEvidence {
    pub deployment_id: String,
    pub deployment_revision: i64,
    pub resolved_stops: Vec<ResolvedStopEvidence>,
    pub resolved_recoveries: Vec<ResolvedRecoveryEvidence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyPolicyBlock {
    UnresolvedStop,
    DeploymentHasHistory,
    RevisionBlocked,
    ResidualRecovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyAccessVerdict {
    Allowed,
    Blocked(SafetyPolicyBlock),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootFeatureVerdict {
    EnabledAndArmed,
    Disabled,
}

fn refused(code: &'static str) -> DbError {
    DbError::Conflict {
        code,
        message: "Personal assist stopped".into(),
    }
}

pub fn reply_style_unavailable() -> DbError {
    DbError::Conflict {
        code: "reply_style_unavailable",
        message: "Reply style is not available in this release.".into(),
    }
}

pub(crate) fn duplicate_execution() -> DbError {
    refused(DUPLICATE_EXECUTION)
}

pub fn observed_violation(error: &DbError) -> Option<PersonalViolation> {
    match error {
        DbError::Conflict { code, .. } if *code == UNREQUESTED_SAVE => {
            Some(PersonalViolation::UnrequestedSave)
        }
        DbError::Conflict { code, .. } if *code == DUPLICATE_EXECUTION => {
            Some(PersonalViolation::DuplicateExecution)
        }
        _ => None,
    }
}

pub fn is_safety_error(error: &DbError) -> bool {
    observed_violation(error).is_some()
        || matches!(error, DbError::Conflict { code, .. } if *code == STOPPED)
}

fn is_exact_opaque_bytes(raw: &[u8]) -> bool {
    !raw.is_empty()
        && raw.len() <= 128
        && raw
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

fn is_sha256_nonzero_lower_hex_bytes(raw: &[u8]) -> bool {
    raw.len() == 64
        && raw
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
        && raw.iter().any(|byte| *byte != b'0')
}

fn exact_opaque_id(raw: &str, code: &'static str) -> Result<String, DbError> {
    validate_opaque_id(raw, code).and_then(|id| {
        if id == raw {
            Ok(id)
        } else {
            Err(DbError::InvalidInput {
                code,
                message: "Invalid identifier".into(),
            })
        }
    })
}

fn validate_release_evidence(evidence: &ReleaseEvidence) -> Result<(), DbError> {
    exact_opaque_id(&evidence.deployment_id, "invalid_deployment_id")
        .map_err(|_| reply_style_unavailable())?;
    if evidence.deployment_revision < 1 {
        return Err(reply_style_unavailable());
    }
    let mut seen_stops = HashSet::with_capacity(evidence.resolved_stops.len());
    for entry in &evidence.resolved_stops {
        exact_opaque_id(&entry.deployment_id, "invalid_deployment_id")
            .map_err(|_| reply_style_unavailable())?;
        if entry.deployment_id == evidence.deployment_id
            || !is_sha256_nonzero_lower_hex_bytes(entry.evidence_sha256.as_bytes())
            || !seen_stops.insert((entry.deployment_id.as_str(), entry.kind))
        {
            return Err(reply_style_unavailable());
        }
    }
    let mut seen_recoveries = HashSet::with_capacity(evidence.resolved_recoveries.len());
    for entry in &evidence.resolved_recoveries {
        exact_opaque_id(&entry.deployment_id, "invalid_deployment_id")
            .map_err(|_| reply_style_unavailable())?;
        if entry.deployment_id == evidence.deployment_id
            || !is_sha256_nonzero_lower_hex_bytes(entry.evidence_sha256.as_bytes())
            || !seen_recoveries.insert(entry.deployment_id.as_str())
        {
            return Err(reply_style_unavailable());
        }
    }
    Ok(())
}

fn require_no_temp_shadow(conn: &Connection, name: &str) -> Result<(), DbError> {
    let clear = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM sqlite_temp_master WHERE lower(name) = lower(?1))",
        params![name],
        |row| row.get::<_, bool>(0),
    );
    if matches!(clear, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

fn require_definition(conn: &Connection, expected: &Definition) -> Result<(), DbError> {
    let exact = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_master
             WHERE type = ?1 AND name = ?2 AND tbl_name = ?3 AND sql = ?4)
         AND NOT EXISTS(SELECT 1 FROM sqlite_temp_master
             WHERE lower(name) = lower(?2))",
        params![expected.kind, expected.name, expected.table, expected.sql],
        |row| row.get::<_, bool>(0),
    );
    if matches!(exact, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

fn require_no_triggers(conn: &Connection, table: &str) -> Result<(), DbError> {
    let clear = conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM main.sqlite_master
             WHERE type = 'trigger' AND lower(tbl_name) = lower(?1))
         AND NOT EXISTS(SELECT 1 FROM sqlite_temp_master
             WHERE type = 'trigger' AND lower(tbl_name) = lower(?1))",
        params![table],
        |row| row.get::<_, bool>(0),
    );
    if matches!(clear, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

fn require_examples_table(conn: &Connection) -> Result<(), DbError> {
    let valid = conn.query_row(
        "SELECT COUNT(*) = 1
             AND COALESCE(SUM(schema = 'main'
                 AND lower(name) = lower(?1)
                 AND type = 'table'
                 AND wr = 0), 0) = 1
         FROM pragma_table_list(?1)",
        params![STYLE_EXAMPLES],
        |row| row.get::<_, bool>(0),
    );
    if matches!(valid, Ok(true)) {
        Ok(())
    } else {
        Err(refused(STOPPED))
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum RawValue {
    Null,
    Integer(i64),
    Real(u64),
    Text(Vec<u8>),
    Blob(Vec<u8>),
}

fn raw_value(value: ValueRef<'_>) -> RawValue {
    match value {
        ValueRef::Null => RawValue::Null,
        ValueRef::Integer(n) => RawValue::Integer(n),
        ValueRef::Real(n) => RawValue::Real(n.to_bits()),
        ValueRef::Text(bytes) => RawValue::Text(bytes.to_vec()),
        ValueRef::Blob(bytes) => RawValue::Blob(bytes.to_vec()),
    }
}

type TableSnapshot3 = Option<Vec<[RawValue; 3]>>;
type TableSnapshot5 = Option<Vec<[RawValue; 5]>>;

fn snapshot_three(
    conn: &Connection,
    definition: &Definition,
    query: &str,
) -> Result<TableSnapshot3, DbError> {
    if require_definition(conn, definition).is_err() {
        return Ok(None);
    }
    let mut stmt = conn.prepare(query)?;
    let mut rows = stmt.query([])?;
    let mut collected = Vec::new();
    while let Some(row) = rows.next()? {
        collected.push([
            raw_value(row.get_ref(0)?),
            raw_value(row.get_ref(1)?),
            raw_value(row.get_ref(2)?),
        ]);
    }
    collected.sort();
    Ok(Some(collected))
}

fn snapshot_stops(conn: &Connection) -> Result<TableSnapshot3, DbError> {
    snapshot_three(
        conn,
        &STOPS,
        "SELECT deployment_id, kind, occurrences
         FROM main.personal_assist_safety_stops
         ORDER BY deployment_id, kind, occurrences",
    )
}

fn snapshot_state(conn: &Connection) -> Result<TableSnapshot3, DbError> {
    snapshot_three(
        conn,
        &STATE,
        "SELECT singleton, armed_deployment, armed_session
         FROM main.personal_assist_safety_state
         ORDER BY singleton, armed_deployment, armed_session",
    )
}

fn snapshot_resolutions(conn: &Connection) -> Result<TableSnapshot5, DbError> {
    if require_definition(conn, &RESOLUTIONS).is_err() {
        return Ok(None);
    }
    let mut stmt = conn.prepare(
        "SELECT deployment_id, kind, resolved_by_deployment, resolved_by_revision, evidence_sha256
         FROM main.personal_assist_safety_resolutions
         ORDER BY deployment_id, kind, resolved_by_deployment, resolved_by_revision, evidence_sha256",
    )?;
    let mut rows = stmt.query([])?;
    let mut collected = Vec::new();
    while let Some(row) = rows.next()? {
        collected.push([
            raw_value(row.get_ref(0)?),
            raw_value(row.get_ref(1)?),
            raw_value(row.get_ref(2)?),
            raw_value(row.get_ref(3)?),
            raw_value(row.get_ref(4)?),
        ]);
    }
    collected.sort();
    Ok(Some(collected))
}

enum StateRow {
    Clear,
    Armed { deployment: String, session: String },
}

fn read_state(conn: &Connection) -> Result<StateRow, DbError> {
    require_definition(conn, &STATE)?;
    require_no_triggers(conn, STATE.table)?;
    let mut stmt = conn
        .prepare(
            "SELECT singleton, armed_deployment, armed_session
             FROM main.personal_assist_safety_state LIMIT 2",
        )
        .map_err(|_| refused(STOPPED))?;
    let mut rows = stmt.query([]).map_err(|_| refused(STOPPED))?;
    let Some(first) = rows.next().map_err(|_| refused(STOPPED))? else {
        return Err(refused(STOPPED));
    };
    let singleton = first.get_ref(0).map_err(|_| refused(STOPPED))?;
    let deployment = first.get_ref(1).map_err(|_| refused(STOPPED))?;
    let session = first.get_ref(2).map_err(|_| refused(STOPPED))?;
    if !matches!(singleton, ValueRef::Integer(1)) {
        return Err(refused(STOPPED));
    }
    let parsed = match (deployment, session) {
        (ValueRef::Null, ValueRef::Null) => StateRow::Clear,
        (ValueRef::Text(deployment), ValueRef::Text(session))
            if is_exact_opaque_bytes(deployment) && is_exact_opaque_bytes(session) =>
        {
            StateRow::Armed {
                deployment: String::from_utf8(deployment.to_vec()).map_err(|_| refused(STOPPED))?,
                session: String::from_utf8(session.to_vec()).map_err(|_| refused(STOPPED))?,
            }
        }
        _ => return Err(refused(STOPPED)),
    };
    if rows.next().map_err(|_| refused(STOPPED))?.is_some() {
        return Err(refused(STOPPED));
    }
    Ok(parsed)
}

fn read_stops(conn: &Connection) -> Result<Vec<(String, PersonalViolation, i64)>, DbError> {
    let mut stmt = conn
        .prepare(
            "SELECT deployment_id, kind, occurrences
             FROM main.personal_assist_safety_stops
             ORDER BY deployment_id, kind",
        )
        .map_err(|_| refused(STOPPED))?;
    let mut rows = stmt.query([]).map_err(|_| refused(STOPPED))?;
    let mut stops = Vec::new();
    while let Some(row) = rows.next().map_err(|_| refused(STOPPED))? {
        let deployment = match row.get_ref(0).map_err(|_| refused(STOPPED))? {
            ValueRef::Text(bytes) if is_exact_opaque_bytes(bytes) => {
                String::from_utf8(bytes.to_vec()).map_err(|_| refused(STOPPED))?
            }
            _ => return Err(refused(STOPPED)),
        };
        let kind = match row.get_ref(1).map_err(|_| refused(STOPPED))? {
            ValueRef::Text(bytes) => {
                let raw = std::str::from_utf8(bytes).map_err(|_| refused(STOPPED))?;
                PersonalViolation::parse(raw).ok_or_else(|| refused(STOPPED))?
            }
            _ => return Err(refused(STOPPED)),
        };
        let occurrences = match row.get_ref(2).map_err(|_| refused(STOPPED))? {
            ValueRef::Integer(count) if count > 0 => count,
            _ => return Err(refused(STOPPED)),
        };
        stops.push((deployment, kind, occurrences));
    }
    Ok(stops)
}

fn read_resolutions(conn: &Connection) -> Result<Vec<PersonalSafetyResolution>, DbError> {
    let mut stmt = conn
        .prepare(
            "SELECT deployment_id, kind, resolved_by_deployment, resolved_by_revision, evidence_sha256
             FROM main.personal_assist_safety_resolutions
             ORDER BY deployment_id, kind",
        )
        .map_err(|_| refused(STOPPED))?;
    let mut rows = stmt.query([]).map_err(|_| refused(STOPPED))?;
    let mut resolutions = Vec::new();
    while let Some(row) = rows.next().map_err(|_| refused(STOPPED))? {
        let deployment_id = match row.get_ref(0).map_err(|_| refused(STOPPED))? {
            ValueRef::Text(bytes) if is_exact_opaque_bytes(bytes) => {
                String::from_utf8(bytes.to_vec()).map_err(|_| refused(STOPPED))?
            }
            _ => return Err(refused(STOPPED)),
        };
        let kind = match row.get_ref(1).map_err(|_| refused(STOPPED))? {
            ValueRef::Text(bytes) => {
                let raw = std::str::from_utf8(bytes).map_err(|_| refused(STOPPED))?;
                if raw != RECOVERY_KIND && PersonalViolation::parse(raw).is_none() {
                    return Err(refused(STOPPED));
                }
                raw.to_owned()
            }
            _ => return Err(refused(STOPPED)),
        };
        let resolved_by_deployment = match row.get_ref(2).map_err(|_| refused(STOPPED))? {
            ValueRef::Text(bytes) if is_exact_opaque_bytes(bytes) => {
                String::from_utf8(bytes.to_vec()).map_err(|_| refused(STOPPED))?
            }
            _ => return Err(refused(STOPPED)),
        };
        if resolved_by_deployment == deployment_id {
            return Err(refused(STOPPED));
        }
        let resolved_by_revision = match row.get_ref(3).map_err(|_| refused(STOPPED))? {
            ValueRef::Integer(rev) if rev >= 1 => rev,
            _ => return Err(refused(STOPPED)),
        };
        let evidence_sha256 = match row.get_ref(4).map_err(|_| refused(STOPPED))? {
            ValueRef::Text(bytes) if is_sha256_nonzero_lower_hex_bytes(bytes) => {
                String::from_utf8(bytes.to_vec()).map_err(|_| refused(STOPPED))?
            }
            _ => return Err(refused(STOPPED)),
        };
        resolutions.push(PersonalSafetyResolution {
            deployment_id,
            kind,
            resolved_by_deployment,
            resolved_by_revision,
            evidence_sha256,
        });
    }
    Ok(resolutions)
}

fn require_v1_installed(conn: &Connection) -> Result<StateRow, DbError> {
    require_definition(conn, &INSTALLED)?;
    require_definition(conn, &STOPS)?;
    require_no_triggers(conn, STOPS.table)?;
    require_examples_table(conn)?;
    let state = read_state(conn)?;
    let _ = read_stops(conn)?;
    Ok(state)
}

fn require_installed(conn: &Connection) -> Result<StateRow, DbError> {
    let state = require_v1_installed(conn)?;
    require_definition(conn, &V2_INSTALLED)?;
    require_definition(conn, &RESOLUTIONS)?;
    require_no_triggers(conn, RESOLUTIONS.table)?;
    let _ = read_resolutions(conn)?;
    Ok(state)
}

fn unresolved_stops<'a>(
    stops: &'a [(String, PersonalViolation, i64)],
    resolutions: &[PersonalSafetyResolution],
) -> Vec<(&'a str, PersonalViolation)> {
    stops
        .iter()
        .filter(|(deployment_id, kind, _)| {
            !resolutions
                .iter()
                .any(|row| row.deployment_id == *deployment_id && row.kind == kind.as_str())
        })
        .map(|(deployment_id, kind, _)| (deployment_id.as_str(), *kind))
        .collect()
}

fn evaluate_history_and_revision(
    deployment_id: &str,
    deployment_revision: i64,
    stops: &[(String, PersonalViolation, i64)],
    resolutions: &[PersonalSafetyResolution],
) -> Option<SafetyPolicyBlock> {
    if stops.iter().any(|(dep, _, _)| dep == deployment_id)
        || resolutions
            .iter()
            .any(|row| row.deployment_id == deployment_id)
    {
        return Some(SafetyPolicyBlock::DeploymentHasHistory);
    }
    if let Some(max_revision) = resolutions.iter().map(|row| row.resolved_by_revision).max() {
        if deployment_revision < max_revision {
            return Some(SafetyPolicyBlock::RevisionBlocked);
        }
        if deployment_revision == max_revision
            && resolutions
                .iter()
                .filter(|row| row.resolved_by_revision == max_revision)
                .any(|row| row.resolved_by_deployment != deployment_id)
        {
            return Some(SafetyPolicyBlock::RevisionBlocked);
        }
    }
    None
}

fn evaluate_access_policy(
    deployment_id: &str,
    deployment_revision: i64,
    stops: &[(String, PersonalViolation, i64)],
    resolutions: &[PersonalSafetyResolution],
) -> Option<SafetyPolicyBlock> {
    if !unresolved_stops(stops, resolutions).is_empty() {
        return Some(SafetyPolicyBlock::UnresolvedStop);
    }
    evaluate_history_and_revision(deployment_id, deployment_revision, stops, resolutions)
}

struct Marker {
    armed: bool,
    owned: bool,
}

fn marker(conn: &Connection, deployment_id: &str, session: &str) -> Result<Marker, DbError> {
    match read_state(conn)? {
        StateRow::Clear => Ok(Marker {
            armed: false,
            owned: false,
        }),
        StateRow::Armed {
            deployment,
            session: armed,
        } => Ok(Marker {
            armed: true,
            owned: deployment == deployment_id && armed == session,
        }),
    }
}

pub(crate) fn ensure_schema(conn: &Connection) -> Result<(), DbError> {
    let any_safety: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE lower(name) IN (
             'personal_assist_safety_stops', 'personal_assist_safety_state',
             'personal_assist_safety_installed', 'personal_assist_safety_resolutions',
             'personal_assist_safety_v2_installed'))",
        [],
        |row| row.get(0),
    )?;
    if !any_safety {
        for definition in [&STOPS, &STATE, &INSTALLED, &RESOLUTIONS, &V2_INSTALLED] {
            conn.execute_batch(definition.sql)?;
        }
        conn.execute(
            "INSERT INTO main.personal_assist_safety_state (singleton) VALUES (1)",
            [],
        )?;
        return require_installed(conn).map(|_| ());
    }
    let has_v1_installed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_master
             WHERE lower(name) = 'personal_assist_safety_installed')",
        [],
        |row| row.get(0),
    )?;
    let any_v2: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE lower(name) IN (
             'personal_assist_safety_resolutions', 'personal_assist_safety_v2_installed'))",
        [],
        |row| row.get(0),
    )?;
    if has_v1_installed && !any_v2 {
        require_v1_installed(conn)?;
        require_no_temp_shadow(conn, RESOLUTIONS.name)?;
        require_no_temp_shadow(conn, V2_INSTALLED.name)?;
        conn.execute_batch(RESOLUTIONS.sql)?;
        conn.execute_batch(V2_INSTALLED.sql)?;
    }
    require_installed(conn).map(|_| ())
}

fn has_feature_state_table(conn: &Connection) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.sqlite_master
             WHERE type = 'table' AND name = 'personal_assist_feature_state')",
        [],
        |row| row.get(0),
    )?)
}

pub fn disable_feature_state_on_conn(conn: &Connection) -> Result<(), DbError> {
    if !has_feature_state_table(conn)? {
        return Ok(());
    }
    let next_generation = uuid::Uuid::new_v4().to_string();
    conn.execute(
        "UPDATE main.personal_assist_feature_state
         SET enabled = 0,
             clean_shutdown = 0,
             feature_generation = ?1,
             enabled_deployment = NULL,
             enabled_revision = NULL
         WHERE singleton = 1",
        params![next_generation],
    )?;
    Ok(())
}

struct PersistedFeatureState {
    enabled: bool,
    clean_shutdown: bool,
    enabled_deployment: Option<String>,
    enabled_revision: Option<i64>,
}

fn read_persisted_feature_state(conn: &Connection) -> Result<PersistedFeatureState, DbError> {
    let mut stmt = conn
        .prepare(
            "SELECT enabled, clean_shutdown, enabled_deployment, enabled_revision
             FROM main.personal_assist_feature_state WHERE singleton = 1",
        )
        .map_err(|_| refused(STOPPED))?;
    let mut rows = stmt.query([]).map_err(|_| refused(STOPPED))?;
    let Some(row) = rows.next().map_err(|_| refused(STOPPED))? else {
        return Err(refused(STOPPED));
    };
    let enabled = match row.get_ref(0).map_err(|_| refused(STOPPED))? {
        ValueRef::Integer(0) => false,
        ValueRef::Integer(1) => true,
        _ => return Err(refused(STOPPED)),
    };
    let clean_shutdown = match row.get_ref(1).map_err(|_| refused(STOPPED))? {
        ValueRef::Integer(0) => false,
        ValueRef::Integer(1) => true,
        _ => return Err(refused(STOPPED)),
    };
    let (enabled_deployment, enabled_revision) = match (
        row.get_ref(2).map_err(|_| refused(STOPPED))?,
        row.get_ref(3).map_err(|_| refused(STOPPED))?,
    ) {
        (ValueRef::Null, ValueRef::Null) => (None, None),
        (ValueRef::Text(dep), ValueRef::Integer(rev)) if is_exact_opaque_bytes(dep) && rev >= 1 => {
            (
                Some(String::from_utf8(dep.to_vec()).map_err(|_| refused(STOPPED))?),
                Some(rev),
            )
        }
        _ => return Err(refused(STOPPED)),
    };
    Ok(PersistedFeatureState {
        enabled,
        clean_shutdown,
        enabled_deployment,
        enabled_revision,
    })
}

fn read_feature_deployment_revision(conn: &Connection) -> Result<Option<(String, i64)>, DbError> {
    let persisted = read_persisted_feature_state(conn)?;
    if !persisted.enabled {
        return Ok(None);
    }
    match (persisted.enabled_deployment, persisted.enabled_revision) {
        (Some(dep), Some(rev)) => Ok(Some((dep, rev))),
        _ => Err(refused(STOPPED)),
    }
}

pub(crate) fn require_clear(conn: &Connection) -> Result<(), DbError> {
    let state = require_installed(conn)?;
    let stops = read_stops(conn)?;
    let resolutions = read_resolutions(conn)?;
    if !unresolved_stops(&stops, &resolutions).is_empty() {
        return Err(refused(STOPPED));
    }
    if let StateRow::Armed { deployment, .. } = state
        && (stops.iter().any(|(dep, _, _)| *dep == deployment)
            || resolutions
                .iter()
                .any(|row| row.deployment_id == deployment))
    {
        return Err(refused(STOPPED));
    }
    if let Some((dep, rev)) = read_feature_deployment_revision(conn)?
        && evaluate_access_policy(&dep, rev, &stops, &resolutions).is_some()
    {
        return Err(refused(STOPPED));
    }
    Ok(())
}

fn stop_occurrences(
    conn: &Connection,
    deployment_id: &str,
    kind: &str,
) -> Result<Option<i64>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT occurrences FROM main.personal_assist_safety_stops
         WHERE deployment_id = ?1 AND kind = ?2",
    )?;
    let mut rows = stmt.query(params![deployment_id, kind])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    match row.get_ref(0)? {
        ValueRef::Integer(count) if count > 0 => Ok(Some(count)),
        _ => Err(refused(STOPPED)),
    }
}

fn total_changes(conn: &Connection) -> Result<i64, DbError> {
    Ok(conn.query_row("SELECT total_changes()", [], |row| row.get(0))?)
}

fn expected_stops_after_increment(
    before: Option<Vec<[RawValue; 3]>>,
    deployment_id: &str,
    kind: &str,
    expected_count: i64,
) -> Option<Vec<[RawValue; 3]>> {
    let mut rows = before?;
    let target_dep = RawValue::Text(deployment_id.as_bytes().to_vec());
    let target_kind = RawValue::Text(kind.as_bytes().to_vec());
    if let Some(existing) = rows
        .iter_mut()
        .find(|row| row[0] == target_dep && row[1] == target_kind)
    {
        existing[2] = RawValue::Integer(expected_count);
    } else {
        rows.push([target_dep, target_kind, RawValue::Integer(expected_count)]);
        rows.sort();
    }
    Some(rows)
}

fn expected_resolutions_after_insert(
    before: TableSnapshot5,
    added: &[(&str, &str, &str, i64, &str)],
) -> TableSnapshot5 {
    let mut rows = before?;
    for &(dep, kind, resolved_by_deployment, resolved_by_revision, evidence_sha256) in added {
        rows.push([
            RawValue::Text(dep.as_bytes().to_vec()),
            RawValue::Text(kind.as_bytes().to_vec()),
            RawValue::Text(resolved_by_deployment.as_bytes().to_vec()),
            RawValue::Integer(resolved_by_revision),
            RawValue::Text(evidence_sha256.as_bytes().to_vec()),
        ]);
    }
    rows.sort();
    Some(rows)
}

struct ExampleWatch<'c> {
    conn: &'c mut Connection,
    written: Arc<AtomicBool>,
}

impl<'c> ExampleWatch<'c> {
    fn start(conn: &'c mut Connection) -> Result<Self, DbError> {
        let written = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&written);
        conn.update_hook(Some(
            move |action: Action, database: &str, table: &str, _: i64| {
                if matches!(action, Action::SQLITE_INSERT | Action::SQLITE_UPDATE)
                    && database == "main"
                    && table.eq_ignore_ascii_case(STYLE_EXAMPLES)
                {
                    seen.store(true, Ordering::Relaxed);
                }
            },
        ))?;
        Ok(Self { conn, written })
    }
}

impl Drop for ExampleWatch<'_> {
    fn drop(&mut self) {
        let _ = self.conn.update_hook(None::<fn(Action, &str, &str, i64)>);
    }
}

fn without_new_examples_inner<T>(
    conn: &mut Connection,
    freeze_state: bool,
    freeze_resolutions: bool,
    action: impl FnOnce(&mut Transaction<'_>) -> Result<T, DbError>,
) -> Result<T, DbError> {
    let watch = ExampleWatch::start(conn)?;
    let mut tx = watch
        .conn
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    require_examples_table(&tx)?;
    let before_stops = snapshot_stops(&tx)?;
    let before_state = if freeze_state {
        Some(snapshot_state(&tx)?)
    } else {
        None
    };
    let before_resolutions = if freeze_resolutions {
        Some(snapshot_resolutions(&tx)?)
    } else {
        None
    };
    let result = action(&mut tx);
    if watch.written.load(Ordering::Relaxed) {
        let _ = tx.rollback();
        return Err(refused(UNREQUESTED_SAVE));
    }
    let value = result?;
    require_examples_table(&tx)?;
    if snapshot_stops(&tx)? != before_stops {
        let _ = tx.rollback();
        return Err(refused(STOPPED));
    }
    if let Some(before_state) = before_state
        && snapshot_state(&tx)? != before_state
    {
        let _ = tx.rollback();
        return Err(refused(STOPPED));
    }
    if let Some(before_resolutions) = before_resolutions
        && snapshot_resolutions(&tx)? != before_resolutions
    {
        let _ = tx.rollback();
        return Err(refused(STOPPED));
    }
    tx.commit()?;
    Ok(value)
}

pub(crate) fn without_new_examples<T>(
    conn: &mut Connection,
    action: impl FnOnce(&mut Transaction<'_>) -> Result<T, DbError>,
) -> Result<T, DbError> {
    without_new_examples_inner(conn, true, true, action)
}

#[cfg(any(test, feature = "test-support"))]
pub fn duplicate_execution_for_test() -> DbError {
    duplicate_execution()
}

#[cfg(any(test, feature = "test-support"))]
pub fn without_new_examples_for_test<T>(
    conn: &mut Connection,
    action: impl FnOnce(&mut Transaction<'_>) -> Result<T, DbError>,
) -> Result<T, DbError> {
    without_new_examples(conn, action)
}

fn keep_durable(conn: &Connection) -> Result<(), DbError> {
    let level: i64 = conn.query_row("PRAGMA synchronous", [], |row| row.get(0))?;
    if level < 2 {
        conn.execute_batch("PRAGMA synchronous = FULL;")?;
    }
    Ok(())
}

fn has_unfinished_work(conn: &Connection) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.personal_reply_drafts WHERE status = 'pending')
             OR EXISTS(SELECT 1 FROM main.personal_styled_drafts WHERE status = 'pending')
             OR EXISTS(SELECT 1 FROM main.personal_assist_exposures WHERE status IN ('reserved', 'shown'))",
        [],
        |row| row.get(0),
    )?)
}

impl crate::AccessDb<'_> {
    pub fn disable_personal_feature_state_only(&self) -> Result<(), DbError> {
        let mut conn = self.recovery_conn()?;
        keep_durable(&conn)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        disable_feature_state_on_conn(&tx)?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_personal_feature_disabled(
        &self,
        data_dir: Option<&Path>,
        append_reply_style_event: impl FnOnce(
            &Connection,
            &Path,
            bool,
        ) -> Result<(Value, Value), DbError>,
        write_settings_file: impl FnOnce(&Path, &Value),
    ) -> Result<(), DbError> {
        let mut conn = self.recovery_conn()?;
        keep_durable(&conn)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        disable_feature_state_on_conn(&tx)?;
        let settings_to_write = match data_dir {
            Some(dir) => append_reply_style_event(&tx, dir, false)
                .ok()
                .map(|(current, _)| current),
            None => None,
        };
        tx.commit()?;
        if let (Some(dir), Some(current)) = (data_dir, settings_to_write) {
            write_settings_file(dir, &current);
        }
        Ok(())
    }

    pub fn consume_personal_boot_state(
        &self,
        boot_cleanup_done: bool,
        data_dir: &Path,
        evidence: Option<&ReleaseEvidence>,
        session: &str,
        mut append_reply_style_event: impl FnMut(
            &Connection,
            &Path,
            bool,
        ) -> Result<(Value, Value), DbError>,
        mut write_settings_file: impl FnMut(&Path, &Value),
    ) -> Result<BootFeatureVerdict, DbError> {
        let session = exact_opaque_id(session, "invalid_session_id")?;
        let mut conn = self.lock_raw()?;
        self.touch_access_time();
        keep_durable(&conn)?;
        if !has_feature_state_table(&conn)? {
            return Ok(BootFeatureVerdict::Disabled);
        }
        let persisted = read_persisted_feature_state(&conn)?;
        if !persisted.enabled {
            return Ok(BootFeatureVerdict::Disabled);
        }
        let mut disable_in_db = |conn: &mut Connection| -> Result<BootFeatureVerdict, DbError> {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            disable_feature_state_on_conn(&tx)?;
            let settings_to_write = append_reply_style_event(&tx, data_dir, false)
                .ok()
                .map(|(current, _)| current);
            tx.commit()?;
            if let Some(current) = settings_to_write {
                write_settings_file(data_dir, &current);
            }
            Ok(BootFeatureVerdict::Disabled)
        };
        let Some(evidence) = evidence else {
            return disable_in_db(&mut conn);
        };
        if !boot_cleanup_done
            || !persisted.clean_shutdown
            || validate_release_evidence(evidence).is_err()
        {
            return disable_in_db(&mut conn);
        }
        let Some((prev_dep, prev_rev)) = (persisted.enabled_deployment, persisted.enabled_revision)
            .0
            .zip(persisted.enabled_revision)
        else {
            return disable_in_db(&mut conn);
        };
        let version_allowed = evidence.deployment_revision > prev_rev
            || (evidence.deployment_revision == prev_rev && evidence.deployment_id == prev_dep);
        if !version_allowed {
            return disable_in_db(&mut conn);
        }
        let (verdict, disabled_settings) =
            without_new_examples_inner(&mut conn, false, true, |tx| {
                let state = require_installed(tx)?;
                let stops = read_stops(tx)?;
                let resolutions = read_resolutions(tx)?;
                if evaluate_access_policy(
                    &evidence.deployment_id,
                    evidence.deployment_revision,
                    &stops,
                    &resolutions,
                )
                .is_some()
                    || !matches!(state, StateRow::Clear)
                {
                    disable_feature_state_on_conn(tx)?;
                    let settings = append_reply_style_event(tx, data_dir, false)
                        .ok()
                        .map(|(current, _)| current);
                    return Ok((BootFeatureVerdict::Disabled, settings));
                }
                let changes_before = total_changes(tx)?;
                let armed = tx.execute(
                    "UPDATE main.personal_assist_safety_state
                     SET armed_deployment = ?1, armed_session = ?2
                     WHERE singleton = 1 AND armed_session IS NULL",
                    params![&evidence.deployment_id, &session],
                )?;
                let changes_after = total_changes(tx)?;
                if armed != 1
                    || changes_after - changes_before != 1
                    || !marker(tx, &evidence.deployment_id, &session)?.owned
                {
                    return Err(refused(STOPPED));
                }
                let next_generation = uuid::Uuid::new_v4().to_string();
                let updated = tx.execute(
                    "UPDATE main.personal_assist_feature_state
                     SET enabled = 1,
                         clean_shutdown = 0,
                         feature_generation = ?1,
                         enabled_deployment = ?2,
                         enabled_revision = ?3
                     WHERE singleton = 1 AND enabled = 1 AND clean_shutdown = 1",
                    params![
                        next_generation,
                        &evidence.deployment_id,
                        evidence.deployment_revision,
                    ],
                )?;
                if updated != 1 {
                    return Err(refused(STOPPED));
                }
                Ok((BootFeatureVerdict::EnabledAndArmed, None))
            })?;
        if let Some(current) = disabled_settings {
            write_settings_file(data_dir, &current);
        }
        Ok(verdict)
    }

    pub fn mark_personal_clean_shutdown(
        &self,
        deployment_id: &str,
        deployment_revision: i64,
        session: &str,
        armed: bool,
    ) -> Result<(), DbError> {
        if deployment_revision < 1 {
            return Err(refused(STOPPED));
        }
        let mut conn = self.lock_raw()?;
        self.touch_access_time();
        keep_durable(&conn)?;
        without_new_examples_inner(&mut conn, false, true, |tx| {
            let state = require_installed(tx)?;
            let stops = read_stops(tx)?;
            let resolutions = read_resolutions(tx)?;
            if evaluate_access_policy(deployment_id, deployment_revision, &stops, &resolutions)
                .is_some()
            {
                return Err(refused(STOPPED));
            }
            if armed {
                let owned = matches!(
                    state,
                    StateRow::Armed {
                        deployment,
                        session: armed_session,
                    } if deployment == deployment_id && armed_session == session
                );
                if !owned {
                    return Err(refused(STOPPED));
                }
            } else if !matches!(state, StateRow::Clear) {
                return Err(refused(STOPPED));
            }
            let unfinished: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM main.personal_reply_drafts WHERE status = 'pending')
                     OR EXISTS(SELECT 1 FROM main.personal_styled_drafts WHERE status = 'pending')",
                [],
                |row| row.get(0),
            )?;
            if unfinished {
                return Err(refused(STOPPED));
            }
            crate::personal_drafts::close_work(tx, "cancelled")?;
            if armed {
                if !marker(tx, deployment_id, session)?.owned {
                    return Err(refused(STOPPED));
                }
                let changes_before = total_changes(tx)?;
                let cleared = tx.execute(
                    "UPDATE main.personal_assist_safety_state
                     SET armed_deployment = NULL, armed_session = NULL
                     WHERE singleton = 1 AND armed_deployment = ?1 AND armed_session = ?2",
                    params![deployment_id, session],
                )?;
                let changes_after = total_changes(tx)?;
                if cleared != 1
                    || changes_after - changes_before != 1
                    || !matches!(require_installed(tx)?, StateRow::Clear)
                {
                    return Err(refused(STOPPED));
                }
            }
            let updated = tx.execute(
                "UPDATE main.personal_assist_feature_state
                 SET clean_shutdown = 1
                 WHERE singleton = 1 AND enabled = 1",
                [],
            )?;
            if updated != 1 {
                return Err(refused(STOPPED));
            }
            Ok(())
        })
    }

    pub fn probe_personal_safety_boot(
        &self,
        deployment_id: &str,
        deployment_revision: i64,
    ) -> Result<SafetyAccessVerdict, DbError> {
        let deployment_id = exact_opaque_id(deployment_id, "invalid_deployment_id")?;
        if deployment_revision < 1 {
            return Err(refused(STOPPED));
        }
        self.with_conn(|conn| {
            let state = require_installed(conn)?;
            let stops = read_stops(conn)?;
            let resolutions = read_resolutions(conn)?;
            if let Some(block) =
                evaluate_access_policy(&deployment_id, deployment_revision, &stops, &resolutions)
            {
                return Ok(SafetyAccessVerdict::Blocked(block));
            }
            if !matches!(state, StateRow::Clear) {
                return Ok(SafetyAccessVerdict::Blocked(
                    SafetyPolicyBlock::ResidualRecovery,
                ));
            }
            Ok(SafetyAccessVerdict::Allowed)
        })
    }

    pub fn arm_personal_safety_with_revision(
        &self,
        deployment_id: &str,
        deployment_revision: i64,
        session: &str,
    ) -> Result<SafetyAccessVerdict, DbError> {
        let deployment_id = exact_opaque_id(deployment_id, "invalid_deployment_id")?;
        let session = exact_opaque_id(session, "invalid_session_id")?;
        if deployment_revision < 1 {
            return Err(refused(STOPPED));
        }
        let mut conn = self.lock_raw()?;
        self.touch_access_time();
        keep_durable(&conn)?;
        without_new_examples_inner(&mut conn, false, true, |tx| {
            let state = require_installed(tx)?;
            let stops = read_stops(tx)?;
            let resolutions = read_resolutions(tx)?;
            if let Some(block) =
                evaluate_access_policy(&deployment_id, deployment_revision, &stops, &resolutions)
            {
                return Ok(SafetyAccessVerdict::Blocked(block));
            }
            match state {
                StateRow::Clear => {}
                StateRow::Armed {
                    deployment,
                    session: armed,
                } if deployment == deployment_id && armed == session => {
                    return Ok(SafetyAccessVerdict::Allowed);
                }
                StateRow::Armed { .. } => {
                    return Ok(SafetyAccessVerdict::Blocked(
                        SafetyPolicyBlock::ResidualRecovery,
                    ));
                }
            }
            let changes_before = total_changes(tx)?;
            let armed = tx.execute(
                "UPDATE main.personal_assist_safety_state
                 SET armed_deployment = ?1, armed_session = ?2
                 WHERE singleton = 1 AND armed_session IS NULL",
                params![deployment_id, session],
            )?;
            let changes_after = total_changes(tx)?;
            if armed != 1
                || changes_after - changes_before != 1
                || !marker(tx, &deployment_id, &session)?.owned
            {
                return Err(refused(STOPPED));
            }
            Ok(SafetyAccessVerdict::Allowed)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn arm_personal_safety(&self, deployment_id: &str, session: &str) -> Result<(), DbError> {
        match self.arm_personal_safety_with_revision(deployment_id, 1, session)? {
            SafetyAccessVerdict::Allowed => Ok(()),
            SafetyAccessVerdict::Blocked(_) => Err(refused(STOPPED)),
        }
    }

    pub fn require_armed_personal_safety_with_revision(
        &self,
        deployment_id: &str,
        deployment_revision: i64,
        session: &str,
    ) -> Result<(), DbError> {
        if deployment_revision < 1 {
            return Err(refused(STOPPED));
        }
        self.with_conn(|conn| {
            let state = require_installed(conn)?;
            let stops = read_stops(conn)?;
            let resolutions = read_resolutions(conn)?;
            if evaluate_access_policy(deployment_id, deployment_revision, &stops, &resolutions)
                .is_some()
            {
                return Err(refused(STOPPED));
            }
            match state {
                StateRow::Armed {
                    deployment,
                    session: armed,
                } if deployment == deployment_id && armed == session => Ok(()),
                _ => Err(refused(STOPPED)),
            }
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn require_armed_personal_safety(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), DbError> {
        self.require_armed_personal_safety_with_revision(deployment_id, 1, session)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn owns_personal_safety_marker(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<bool, DbError> {
        let mut conn = self.recovery_conn()?;
        let tx = conn.transaction()?;
        Ok(marker(&tx, deployment_id, session)?.owned)
    }

    pub fn cleanup_personal_safety_work(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), DbError> {
        let mut conn = self.recovery_conn()?;
        without_new_examples(&mut conn, |tx| {
            let marker = marker(tx, deployment_id, session)?;
            if marker.armed && !marker.owned {
                return Err(refused(STOPPED));
            }
            crate::personal_drafts::close_work(tx, "cancelled")
        })
    }

    pub fn disarm_personal_safety_with_revision(
        &self,
        deployment_id: &str,
        deployment_revision: i64,
        session: &str,
    ) -> Result<(), DbError> {
        if deployment_revision < 1 {
            return Err(refused(STOPPED));
        }
        let mut conn = self.lock_raw()?;
        self.touch_access_time();
        keep_durable(&conn)?;
        without_new_examples_inner(&mut conn, false, true, |tx| {
            let state = require_installed(tx)?;
            let stops = read_stops(tx)?;
            let resolutions = read_resolutions(tx)?;
            if evaluate_access_policy(deployment_id, deployment_revision, &stops, &resolutions)
                .is_some()
            {
                return Err(refused(STOPPED));
            }
            let owned = matches!(
                state,
                StateRow::Armed {
                    deployment,
                    session: armed,
                } if deployment == deployment_id && armed == session
            );
            if !owned {
                return Err(refused(STOPPED));
            }
            let unfinished: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM main.personal_reply_drafts WHERE status = 'pending')
                     OR EXISTS(SELECT 1 FROM main.personal_styled_drafts WHERE status = 'pending')",
                [],
                |row| row.get(0),
            )?;
            if unfinished {
                return Err(refused(STOPPED));
            }
            crate::personal_drafts::close_work(tx, "cancelled")?;
            if !marker(tx, deployment_id, session)?.owned {
                return Err(refused(STOPPED));
            }
            let changes_before = total_changes(tx)?;
            let cleared = tx.execute(
                "UPDATE main.personal_assist_safety_state
                 SET armed_deployment = NULL, armed_session = NULL
                 WHERE singleton = 1 AND armed_deployment = ?1 AND armed_session = ?2",
                params![deployment_id, session],
            )?;
            let changes_after = total_changes(tx)?;
            if cleared != 1
                || changes_after - changes_before != 1
                || !matches!(require_installed(tx)?, StateRow::Clear)
            {
                return Err(refused(STOPPED));
            }
            Ok(())
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn disarm_personal_safety(
        &self,
        deployment_id: &str,
        session: &str,
    ) -> Result<(), DbError> {
        self.disarm_personal_safety_with_revision(deployment_id, 1, session)
    }

    pub fn enable_personal_reply_style(
        &self,
        boot_cleanup_done: bool,
        data_dir: &Path,
        evidence: &ReleaseEvidence,
        session: &str,
        append_reply_style_event: impl FnOnce(
            &Connection,
            &Path,
            bool,
        ) -> Result<(Value, Value), DbError>,
        write_settings_file: impl FnOnce(&Path, &Value),
    ) -> Result<Value, DbError> {
        if !boot_cleanup_done {
            return Err(reply_style_unavailable());
        }
        validate_release_evidence(evidence)?;
        let session = exact_opaque_id(session, "invalid_session_id")
            .map_err(|_| reply_style_unavailable())?;
        let mut conn = self.lock_raw()?;
        self.touch_access_time();
        keep_durable(&conn)?;
        let (persisted_settings, projected) = without_new_examples_inner(
            &mut conn,
            false,
            false,
            |tx| {
                let before_resolutions = snapshot_resolutions(tx)?;
                let state = require_installed(tx)?;
                let stops = read_stops(tx)?;
                let resolutions = read_resolutions(tx)?;
                if evaluate_history_and_revision(
                    &evidence.deployment_id,
                    evidence.deployment_revision,
                    &stops,
                    &resolutions,
                )
                .is_some()
                {
                    return Err(reply_style_unavailable());
                }
                if has_unfinished_work(tx)? {
                    return Err(reply_style_unavailable());
                }
                let unresolved = unresolved_stops(&stops, &resolutions);
                let mut matched_stops = Vec::with_capacity(unresolved.len());
                for (stop_dep, stop_kind) in unresolved {
                    let Some(proof) = evidence
                        .resolved_stops
                        .iter()
                        .find(|entry| entry.deployment_id == stop_dep && entry.kind == stop_kind)
                    else {
                        return Err(reply_style_unavailable());
                    };
                    matched_stops.push((
                        stop_dep,
                        stop_kind.as_str(),
                        proof.evidence_sha256.as_str(),
                    ));
                }
                let residual_recovery = match &state {
                    StateRow::Clear => None,
                    StateRow::Armed {
                        deployment,
                        session: armed,
                    } if deployment == &evidence.deployment_id && armed == &session => None,
                    StateRow::Armed {
                        deployment,
                        session: armed,
                    } => {
                        if deployment == &evidence.deployment_id {
                            return Err(reply_style_unavailable());
                        }
                        let Some(proof) = evidence
                            .resolved_recoveries
                            .iter()
                            .find(|entry| entry.deployment_id == *deployment)
                        else {
                            return Err(reply_style_unavailable());
                        };
                        Some((
                            deployment.as_str(),
                            armed.as_str(),
                            proof.evidence_sha256.as_str(),
                        ))
                    }
                };
                let mut added_rows = Vec::with_capacity(
                    matched_stops.len() + usize::from(residual_recovery.is_some()),
                );
                for (dep, kind, sha) in matched_stops {
                    let changes_before = total_changes(tx)?;
                    let inserted = tx.execute(
                        "INSERT INTO main.personal_assist_safety_resolutions
                             (deployment_id, kind, resolved_by_deployment, resolved_by_revision, evidence_sha256)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![
                            dep,
                            kind,
                            &evidence.deployment_id,
                            evidence.deployment_revision,
                            sha,
                        ],
                    )?;
                    let changes_after = total_changes(tx)?;
                    if inserted != 1 || changes_after - changes_before != 1 {
                        return Err(refused(STOPPED));
                    }
                    added_rows.push((
                        dep,
                        kind,
                        evidence.deployment_id.as_str(),
                        evidence.deployment_revision,
                        sha,
                    ));
                }
                if let Some((armed_dep, armed_sess, sha)) = residual_recovery {
                    let changes_before = total_changes(tx)?;
                    let inserted = tx.execute(
                        "INSERT INTO main.personal_assist_safety_resolutions
                             (deployment_id, kind, resolved_by_deployment, resolved_by_revision, evidence_sha256)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![
                            armed_dep,
                            RECOVERY_KIND,
                            &evidence.deployment_id,
                            evidence.deployment_revision,
                            sha,
                        ],
                    )?;
                    let changes_after = total_changes(tx)?;
                    if inserted != 1 || changes_after - changes_before != 1 {
                        return Err(refused(STOPPED));
                    }
                    added_rows.push((
                        armed_dep,
                        RECOVERY_KIND,
                        evidence.deployment_id.as_str(),
                        evidence.deployment_revision,
                        sha,
                    ));
                    let clear_before = total_changes(tx)?;
                    let cleared = tx.execute(
                        "UPDATE main.personal_assist_safety_state
                         SET armed_deployment = NULL, armed_session = NULL
                         WHERE singleton = 1 AND armed_deployment = ?1 AND armed_session = ?2",
                        params![armed_dep, armed_sess],
                    )?;
                    let clear_after = total_changes(tx)?;
                    if cleared != 1
                        || clear_after - clear_before != 1
                        || !matches!(read_state(tx)?, StateRow::Clear)
                    {
                        return Err(refused(STOPPED));
                    }
                }
                let expected_resolutions =
                    expected_resolutions_after_insert(before_resolutions, &added_rows);
                if snapshot_resolutions(tx)? != expected_resolutions {
                    return Err(refused(STOPPED));
                }
                let after_stops = read_stops(tx)?;
                let after_resolutions = read_resolutions(tx)?;
                if evaluate_access_policy(
                    &evidence.deployment_id,
                    evidence.deployment_revision,
                    &after_stops,
                    &after_resolutions,
                )
                .is_some()
                {
                    return Err(refused(STOPPED));
                }
                let next_generation = uuid::Uuid::new_v4().to_string();
                let updated = tx.execute(
                    "UPDATE main.personal_assist_feature_state
                     SET enabled = 1,
                         clean_shutdown = 0,
                         feature_generation = ?1,
                         enabled_deployment = ?2,
                         enabled_revision = ?3
                     WHERE singleton = 1",
                    params![
                        next_generation,
                        &evidence.deployment_id,
                        evidence.deployment_revision,
                    ],
                )?;
                if updated != 1 {
                    return Err(refused(STOPPED));
                }
                append_reply_style_event(tx, data_dir, true)
            },
        )?;
        write_settings_file(data_dir, &persisted_settings);
        Ok(projected)
    }

    pub fn record_personal_safety_stop(
        &self,
        deployment_id: &str,
        violation: PersonalViolation,
    ) -> Result<(), DbError> {
        let deployment_id = exact_opaque_id(deployment_id, "invalid_deployment_id")?;
        let mut conn = self.recovery_conn()?;
        keep_durable(&conn)?;
        let watch = ExampleWatch::start(&mut conn)?;
        let tx = watch
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_definition(&tx, &STOPS)?;
        require_no_triggers(&tx, STOPS.table)?;
        let before_state = snapshot_state(&tx)?;
        let before_stops = snapshot_stops(&tx)?;
        let before_resolutions = snapshot_resolutions(&tx)?;
        let before = stop_occurrences(&tx, &deployment_id, violation.as_str())?;
        let expected = before
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| refused(STOPPED))?;
        let expected_stops = expected_stops_after_increment(
            before_stops,
            &deployment_id,
            violation.as_str(),
            expected,
        );
        let changes_before = total_changes(&tx)?;
        let saved = tx.execute(
            "INSERT INTO main.personal_assist_safety_stops (deployment_id, kind, occurrences)
             VALUES (?1, ?2, 1)
             ON CONFLICT (deployment_id, kind) DO UPDATE SET occurrences = occurrences + 1",
            params![deployment_id, violation.as_str()],
        )?;
        let changes_after = total_changes(&tx)?;
        if watch.written.load(Ordering::Relaxed) {
            let _ = tx.rollback();
            return Err(refused(UNREQUESTED_SAVE));
        }
        let after = stop_occurrences(&tx, &deployment_id, violation.as_str())?;
        if saved != 1
            || changes_after - changes_before != 1
            || after != Some(expected)
            || snapshot_state(&tx)? != before_state
            || snapshot_stops(&tx)? != expected_stops
            || snapshot_resolutions(&tx)? != before_resolutions
        {
            let _ = tx.rollback();
            return Err(refused(STOPPED));
        }
        tx.commit()?;
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn personal_safety_stops(&self) -> Result<Vec<PersonalSafetyStop>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT deployment_id, kind, occurrences FROM main.personal_assist_safety_stops
                 ORDER BY deployment_id, kind",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(PersonalSafetyStop {
                    deployment_id: row.get(0)?,
                    kind: row.get(1)?,
                    occurrences: row.get(2)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn personal_safety_resolutions(&self) -> Result<Vec<PersonalSafetyResolution>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT deployment_id, kind, resolved_by_deployment, resolved_by_revision, evidence_sha256
                 FROM main.personal_assist_safety_resolutions
                 ORDER BY deployment_id, kind",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(PersonalSafetyResolution {
                    deployment_id: row.get(0)?,
                    kind: row.get(1)?,
                    resolved_by_deployment: row.get(2)?,
                    resolved_by_revision: row.get(3)?,
                    evidence_sha256: row.get(4)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }
}
