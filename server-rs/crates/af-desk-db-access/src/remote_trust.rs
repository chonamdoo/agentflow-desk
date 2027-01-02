use std::collections::BTreeSet;

use af_protocol::hybrid_worker::{
    CloudWebTaskLease, FixedCloudExecutor, FixedMacExecutor, HybridWorkerError,
    OwnerApprovedCloudPlan, OwnerApprovedPlan, WorkerTaskLease, validate_evidence_budgets,
};
use af_protocol::remote::{
    ApprovedDeviceRecord, KeyProtectionLevel, REMOTE_MAX_PROJECT_IDS, REMOTE_MAX_SCOPE_LEN,
    REMOTE_P256_PUBKEY_LEN, REMOTE_P256_SIG_LEN, REMOTE_RESUMPTION_TICKET_TTL_SECS,
    REMOTE_SCOPE_MOBILE_READONLY, REMOTE_TICKET_ID_LEN, REMOTE_X25519_KEY_LEN, RemoteRole,
    validate_remote_identifier,
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use af_desk_db_core::{
    DbError, append_event_on_conn, ct_eq_hex_64, estop_epoch_on_conn, is_estop_on_conn,
    is_valid_sha256_hex, sha256_lower_hex, with_write_tx,
};

const REMOTE_SCOPE_MOBILE_STANDARD: &str = "mobile:standard";
const REMOTE_SCOPE_DESKTOP_ATTACH: &str = "desktop:attach";
const REMOTE_SCOPE_QA_NODE: &str = "qa:node";
const REMOTE_SCOPE_WORKER_BUILD: &str = "worker:build";
const REMOTE_SCOPE_CLOUD_WEB_CHECK: &str = "cloud:web_check";
const REMOTE_SCOPE_OWNER: &str = "owner";
const MAX_TICKET_TTL_MS: u64 = REMOTE_RESUMPTION_TICKET_TTL_SECS * 1_000;
const P256_SIG_HEX_LEN: usize = REMOTE_P256_SIG_LEN * 2;

pub const REMOTE_EVENT_WORK_LEASE_RESULT: &str = "remote.work_lease.result";
pub const REMOTE_EVENT_WORK_LEASE_EXPIRED: &str = "remote.work_lease.expired";
pub const REMOTE_EVENT_WORK_LEASE_UNKNOWN: &str = "remote.work_lease.unknown";

pub fn ensure_schema(conn: &Connection) -> Result<(), DbError> {
    with_write_tx(conn, |tx| {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS remote_host_identity_state (
                host_id TEXT PRIMARY KEY NOT NULL,
                host_key_epoch INTEGER NOT NULL CHECK (host_key_epoch >= 1),
                host_identity_pubkey_hex TEXT CHECK (
                    host_identity_pubkey_hex IS NULL
                    OR (length(host_identity_pubkey_hex) = 130 AND host_identity_pubkey_hex NOT GLOB '*[^0-9a-f]*')
                ),
                host_noise_pubkey_hex TEXT CHECK (
                    host_noise_pubkey_hex IS NULL
                    OR (length(host_noise_pubkey_hex) = 64 AND host_noise_pubkey_hex NOT GLOB '*[^0-9a-f]*')
                ),
                revocation_seq INTEGER NOT NULL DEFAULT 0 CHECK (revocation_seq >= 0),
                restore_invalidated_at_ms INTEGER,
                updated_at_ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS remote_device_permissions (
                host_id TEXT NOT NULL,
                device_id TEXT NOT NULL,
                device_key_epoch INTEGER NOT NULL CHECK (device_key_epoch >= 1),
                permission_epoch INTEGER NOT NULL DEFAULT 1 CHECK (permission_epoch >= 1),
                device_identity_pubkey_hex TEXT NOT NULL CHECK (
                    length(device_identity_pubkey_hex) = 130
                    AND device_identity_pubkey_hex NOT GLOB '*[^0-9a-f]*'
                ),
                device_noise_pubkey_hex TEXT NOT NULL CHECK (
                    length(device_noise_pubkey_hex) = 64
                    AND device_noise_pubkey_hex NOT GLOB '*[^0-9a-f]*'
                ),
                key_protection_level TEXT NOT NULL CHECK (
                    key_protection_level IN (
                        'hardware_secure_enclave',
                        'hardware_strongbox_tee',
                        'web_non_extractable_subtle'
                    )
                ),
                permission_scope TEXT NOT NULL,
                can_approve_enrollments INTEGER NOT NULL DEFAULT 0 CHECK (can_approve_enrollments IN (0, 1)),
                allowed_project_ids_json TEXT NOT NULL DEFAULT '[]' CHECK (
                    json_valid(allowed_project_ids_json) AND json_type(allowed_project_ids_json) = 'array'
                ),
                project_scope_restricted INTEGER NOT NULL DEFAULT 1 CHECK (project_scope_restricted IN (0, 1)),
                approved_by TEXT NOT NULL,
                approved_at_ms INTEGER NOT NULL,
                expires_at_ms INTEGER CHECK (expires_at_ms IS NULL OR expires_at_ms > approved_at_ms),
                revoked_at_ms INTEGER,
                updated_at_ms INTEGER NOT NULL,
                PRIMARY KEY (host_id, device_id),
                FOREIGN KEY (host_id) REFERENCES remote_host_identity_state(host_id) ON DELETE RESTRICT
            );
            CREATE UNIQUE INDEX IF NOT EXISTS idx_remote_device_permissions_identity_key
                ON remote_device_permissions(host_id, device_identity_pubkey_hex);
            CREATE UNIQUE INDEX IF NOT EXISTS idx_remote_device_permissions_noise_key
                ON remote_device_permissions(host_id, device_noise_pubkey_hex);
            CREATE TABLE IF NOT EXISTS remote_device_permission_history (
                history_id INTEGER PRIMARY KEY AUTOINCREMENT,
                host_id TEXT NOT NULL,
                device_id TEXT NOT NULL,
                event_kind TEXT NOT NULL CHECK (
                    event_kind IN ('approved', 'scope_updated', 'enrollment_authority_changed', 'revoked', 'expired')
                ),
                device_key_epoch INTEGER NOT NULL CHECK (device_key_epoch >= 1),
                permission_epoch INTEGER NOT NULL CHECK (permission_epoch >= 1),
                revocation_seq INTEGER CHECK (revocation_seq IS NULL OR revocation_seq >= 1),
                permission_scope TEXT NOT NULL,
                allowed_project_ids_json TEXT NOT NULL CHECK (
                    json_valid(allowed_project_ids_json) AND json_type(allowed_project_ids_json) = 'array'
                ),
                project_scope_restricted INTEGER NOT NULL CHECK (project_scope_restricted IN (0, 1)),
                actor TEXT NOT NULL,
                occurred_at_ms INTEGER NOT NULL,
                FOREIGN KEY (host_id, device_id) REFERENCES remote_device_permissions(host_id, device_id) ON DELETE RESTRICT
            );
            CREATE INDEX IF NOT EXISTS idx_remote_device_permission_history_device
                ON remote_device_permission_history(host_id, device_id, history_id);
            CREATE TABLE IF NOT EXISTS remote_resumption_tickets (
                host_id TEXT NOT NULL,
                ticket_id_sha256 TEXT NOT NULL CHECK (
                    length(ticket_id_sha256) = 64 AND ticket_id_sha256 NOT GLOB '*[^0-9a-f]*'
                ),
                host_key_epoch INTEGER NOT NULL CHECK (host_key_epoch >= 1),
                device_id TEXT NOT NULL,
                device_key_epoch INTEGER NOT NULL CHECK (device_key_epoch >= 1),
                permission_epoch INTEGER NOT NULL CHECK (permission_epoch >= 1),
                role TEXT NOT NULL CHECK (
                    role IN (
                        'mobile_readonly',
                        'mobile_standard',
                        'desktop_attach',
                        'qa_node',
                        'worker_build',
                        'cloud_web_check'
                    )
                ),
                issued_at_ms INTEGER NOT NULL,
                expires_at_ms INTEGER NOT NULL CHECK (expires_at_ms > issued_at_ms),
                state TEXT NOT NULL CHECK (state IN ('issued', 'consumed', 'revoked')),
                consumed_at_ms INTEGER,
                revoked_at_ms INTEGER,
                updated_at_ms INTEGER NOT NULL,
                PRIMARY KEY (host_id, ticket_id_sha256),
                FOREIGN KEY (host_id, device_id) REFERENCES remote_device_permissions(host_id, device_id) ON DELETE RESTRICT
            );
            CREATE INDEX IF NOT EXISTS idx_remote_resumption_tickets_device_state
                ON remote_resumption_tickets(host_id, device_id, state);
            CREATE TABLE IF NOT EXISTS remote_approved_plans (
                host_id TEXT NOT NULL,
                plan_id TEXT NOT NULL,
                project_id TEXT NOT NULL,
                plan_sha TEXT NOT NULL CHECK (length(plan_sha) = 64 AND plan_sha NOT GLOB '*[^0-9a-f]*'),
                estop_epoch INTEGER NOT NULL CHECK (estop_epoch >= 0),
                allowed_executors_json TEXT NOT NULL CHECK (
                    json_valid(allowed_executors_json) AND json_type(allowed_executors_json) = 'array'
                ),
                allowed_commit_sha TEXT NOT NULL CHECK (
                    length(allowed_commit_sha) = 40 AND allowed_commit_sha NOT GLOB '*[^0-9a-f]*'
                ),
                owner_device_id TEXT NOT NULL,
                owner_key_epoch INTEGER NOT NULL CHECK (owner_key_epoch >= 1),
                issued_at_ms INTEGER NOT NULL,
                expires_at_ms INTEGER NOT NULL CHECK (expires_at_ms > issued_at_ms),
                signature_hex TEXT NOT NULL CHECK (
                    length(signature_hex) = 128 AND signature_hex NOT GLOB '*[^0-9a-f]*'
                ),
                status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'revoked', 'expired')),
                revoked_at_ms INTEGER,
                created_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL,
                PRIMARY KEY (host_id, plan_id),
                FOREIGN KEY (host_id) REFERENCES remote_host_identity_state(host_id) ON DELETE RESTRICT
            );
            CREATE INDEX IF NOT EXISTS idx_remote_approved_plans_project_status
                ON remote_approved_plans(host_id, project_id, status);
            CREATE TABLE IF NOT EXISTS remote_work_leases (
                lease_id TEXT NOT NULL,
                host_id TEXT NOT NULL,
                coordinator_host_id TEXT NOT NULL,
                coordinator_key_epoch INTEGER NOT NULL CHECK (coordinator_key_epoch >= 1),
                target_node_id TEXT NOT NULL,
                request_id TEXT NOT NULL,
                platform TEXT NOT NULL,
                attempt INTEGER NOT NULL CHECK (attempt >= 1),
                plan_id TEXT NOT NULL,
                plan_sha TEXT NOT NULL CHECK (length(plan_sha) = 64 AND plan_sha NOT GLOB '*[^0-9a-f]*'),
                slice_id TEXT NOT NULL,
                executor TEXT NOT NULL,
                commit_sha TEXT NOT NULL CHECK (
                    length(commit_sha) = 40 AND commit_sha NOT GLOB '*[^0-9a-f]*'
                ),
                bundle_sha256 TEXT NOT NULL CHECK (
                    length(bundle_sha256) = 64 AND bundle_sha256 NOT GLOB '*[^0-9a-f]*'
                ),
                bundle_max_bytes INTEGER NOT NULL CHECK (bundle_max_bytes >= 1),
                pm_host_signature_hex TEXT NOT NULL CHECK (
                    length(pm_host_signature_hex) = 128 AND pm_host_signature_hex NOT GLOB '*[^0-9a-f]*'
                ),
                session_id TEXT NOT NULL,
                issued_at_ms INTEGER NOT NULL,
                expires_at_ms INTEGER NOT NULL CHECK (expires_at_ms > issued_at_ms),
                state TEXT NOT NULL CHECK (
                    state IN ('leased', 'running', 'reported', 'queued', 'unknown', 'cancelled')
                ),
                stop_requested INTEGER NOT NULL DEFAULT 0 CHECK (stop_requested IN (0, 1)),
                result_response_id TEXT,
                result_sha256 TEXT CHECK (
                    result_sha256 IS NULL
                    OR (length(result_sha256) = 64 AND result_sha256 NOT GLOB '*[^0-9a-f]*')
                ),
                result_passed INTEGER CHECK (result_passed IS NULL OR result_passed IN (0, 1)),
                result_recorded_at_ms INTEGER,
                terminal_reason TEXT,
                is_af_run_done INTEGER NOT NULL DEFAULT 0 CHECK (is_af_run_done = 0),
                owned_paths_json TEXT NOT NULL DEFAULT '[]' CHECK (
                    json_valid(owned_paths_json) AND json_type(owned_paths_json) = 'array'
                ),
                created_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL,
                PRIMARY KEY (host_id, lease_id),
                FOREIGN KEY (host_id, plan_id) REFERENCES remote_approved_plans(host_id, plan_id) ON DELETE RESTRICT,
                FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE RESTRICT
            );
            CREATE UNIQUE INDEX IF NOT EXISTS idx_remote_work_leases_active_slot
                ON remote_work_leases(host_id, request_id, platform, attempt)
                WHERE state IN ('leased', 'running');
            CREATE UNIQUE INDEX IF NOT EXISTS idx_remote_work_leases_active_slice
                ON remote_work_leases(host_id, plan_id, slice_id)
                WHERE state IN ('leased', 'running');
            CREATE INDEX IF NOT EXISTS idx_remote_work_leases_expiry
                ON remote_work_leases(host_id, state, expires_at_ms);
            CREATE INDEX IF NOT EXISTS idx_remote_work_leases_target_node
                ON remote_work_leases(host_id, target_node_id, state);
            CREATE TABLE IF NOT EXISTS remote_work_lease_evidence (
                host_id TEXT NOT NULL,
                lease_id TEXT NOT NULL,
                upload_id TEXT NOT NULL,
                coordinator_host_id TEXT NOT NULL,
                auth_session_id TEXT NOT NULL,
                node_id TEXT NOT NULL,
                artifact_rel_path TEXT NOT NULL,
                file_bytes INTEGER NOT NULL CHECK (file_bytes >= 1),
                file_sha256 TEXT NOT NULL CHECK (
                    length(file_sha256) = 64 AND file_sha256 NOT GLOB '*[^0-9a-f]*'
                ),
                chunk_count INTEGER NOT NULL CHECK (chunk_count >= 1),
                commit_sha TEXT NOT NULL CHECK (
                    length(commit_sha) = 40 AND commit_sha NOT GLOB '*[^0-9a-f]*'
                ),
                bundle_sha256 TEXT NOT NULL CHECK (
                    length(bundle_sha256) = 64 AND bundle_sha256 NOT GLOB '*[^0-9a-f]*'
                ),
                recorded_at_ms INTEGER NOT NULL,
                PRIMARY KEY (host_id, lease_id, upload_id),
                UNIQUE (host_id, lease_id, artifact_rel_path),
                FOREIGN KEY (host_id, lease_id) REFERENCES remote_work_leases(host_id, lease_id) ON DELETE RESTRICT
            );
            CREATE TABLE IF NOT EXISTS remote_work_lease_responses (
                host_id TEXT NOT NULL,
                lease_id TEXT NOT NULL,
                response_id TEXT NOT NULL,
                result_sha256 TEXT NOT NULL CHECK (
                    length(result_sha256) = 64 AND result_sha256 NOT GLOB '*[^0-9a-f]*'
                ),
                passed INTEGER NOT NULL CHECK (passed IN (0, 1)),
                disposition TEXT NOT NULL CHECK (
                    disposition IN ('accepted', 'duplicate', 'rejected_stale', 'rejected_conflict')
                ),
                recorded_at_ms INTEGER NOT NULL,
                PRIMARY KEY (host_id, lease_id, response_id),
                FOREIGN KEY (host_id, lease_id) REFERENCES remote_work_leases(host_id, lease_id) ON DELETE RESTRICT
            );
            CREATE TABLE IF NOT EXISTS remote_work_lease_history (
                history_id INTEGER PRIMARY KEY AUTOINCREMENT,
                lease_id TEXT NOT NULL,
                host_id TEXT NOT NULL,
                from_state TEXT,
                to_state TEXT NOT NULL CHECK (
                    to_state IN ('leased', 'running', 'reported', 'queued', 'unknown', 'cancelled')
                ),
                reason_code TEXT NOT NULL,
                actor TEXT NOT NULL,
                response_id TEXT,
                result_sha256 TEXT,
                occurred_at_ms INTEGER NOT NULL,
                FOREIGN KEY (host_id, lease_id) REFERENCES remote_work_leases(host_id, lease_id) ON DELETE RESTRICT
            );
            CREATE INDEX IF NOT EXISTS idx_remote_work_lease_history_lease
                ON remote_work_lease_history(host_id, lease_id, history_id);",
        )?;
        let has_owned_paths: bool = {
            let mut stmt = tx.prepare("PRAGMA table_info('remote_work_leases')")?;
            let cols = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            cols.iter().any(|c| c == "owned_paths_json")
        };
        if !has_owned_paths {
            tx.execute_batch(
                "ALTER TABLE remote_work_leases ADD COLUMN owned_paths_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(owned_paths_json) AND json_type(owned_paths_json) = 'array');",
            )?;
        }
        let tickets_ddl: Option<String> = tx
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'remote_resumption_tickets'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if tickets_ddl.is_some_and(|ddl| !ddl.contains("'cloud_web_check'")) {
            tx.execute_batch(
                "CREATE TABLE remote_resumption_tickets_new (
                    host_id TEXT NOT NULL,
                    ticket_id_sha256 TEXT NOT NULL CHECK (
                        length(ticket_id_sha256) = 64 AND ticket_id_sha256 NOT GLOB '*[^0-9a-f]*'
                    ),
                    host_key_epoch INTEGER NOT NULL CHECK (host_key_epoch >= 1),
                    device_id TEXT NOT NULL,
                    device_key_epoch INTEGER NOT NULL CHECK (device_key_epoch >= 1),
                    permission_epoch INTEGER NOT NULL CHECK (permission_epoch >= 1),
                    role TEXT NOT NULL CHECK (
                        role IN (
                            'mobile_readonly',
                            'mobile_standard',
                            'desktop_attach',
                            'qa_node',
                            'worker_build',
                            'cloud_web_check'
                        )
                    ),
                    issued_at_ms INTEGER NOT NULL,
                    expires_at_ms INTEGER NOT NULL CHECK (expires_at_ms > issued_at_ms),
                    state TEXT NOT NULL CHECK (state IN ('issued', 'consumed', 'revoked')),
                    consumed_at_ms INTEGER,
                    revoked_at_ms INTEGER,
                    updated_at_ms INTEGER NOT NULL,
                    PRIMARY KEY (host_id, ticket_id_sha256),
                    FOREIGN KEY (host_id, device_id) REFERENCES remote_device_permissions(host_id, device_id) ON DELETE RESTRICT
                );
                INSERT INTO remote_resumption_tickets_new(
                    host_id, ticket_id_sha256, host_key_epoch, device_id, device_key_epoch,
                    permission_epoch, role, issued_at_ms, expires_at_ms, state,
                    consumed_at_ms, revoked_at_ms, updated_at_ms
                )
                SELECT
                    host_id, ticket_id_sha256, host_key_epoch, device_id, device_key_epoch,
                    permission_epoch, role, issued_at_ms, expires_at_ms, state,
                    consumed_at_ms, revoked_at_ms, updated_at_ms
                FROM remote_resumption_tickets;
                DROP TABLE remote_resumption_tickets;
                ALTER TABLE remote_resumption_tickets_new RENAME TO remote_resumption_tickets;
                CREATE INDEX IF NOT EXISTS idx_remote_resumption_tickets_device_state
                    ON remote_resumption_tickets(host_id, device_id, state);",
            )?;
        }
        Ok(())
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RemoteLeaseExecutor {
    Mac(FixedMacExecutor),
    Cloud(FixedCloudExecutor),
}

impl RemoteLeaseExecutor {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mac(exec) => exec.as_str(),
            Self::Cloud(exec) => exec.as_str(),
        }
    }

    pub const fn as_mac(self) -> Option<FixedMacExecutor> {
        match self {
            Self::Mac(exec) => Some(exec),
            Self::Cloud(_) => None,
        }
    }

    pub const fn as_cloud(self) -> Option<FixedCloudExecutor> {
        match self {
            Self::Mac(_) => None,
            Self::Cloud(exec) => Some(exec),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWorkLeaseEvidenceRow {
    pub host_id: String,
    pub lease_id: String,
    pub upload_id: String,
    pub coordinator_host_id: String,
    pub auth_session_id: String,
    pub node_id: String,
    pub artifact_rel_path: String,
    pub file_bytes: u64,
    pub file_sha256: String,
    pub chunk_count: u32,
    pub commit_sha: String,
    pub bundle_sha256: String,
    pub recorded_at_ms: u64,
}

#[derive(Debug, Clone)]
pub struct RecordRemoteWorkLeaseEvidenceInput<'a> {
    pub host_id: &'a str,
    pub lease_id: &'a str,
    pub upload_id: &'a str,
    pub coordinator_host_id: &'a str,
    pub auth_session_id: &'a str,
    pub node_id: &'a str,
    pub node_key_epoch: u64,
    pub artifact_rel_path: &'a str,
    pub file_bytes: u64,
    pub file_sha256: &'a str,
    pub chunk_count: u32,
    pub commit_sha: &'a str,
    pub bundle_sha256: &'a str,
    pub reservation_job_used_bytes: u64,
    pub reservation_total_used_bytes: u64,
    pub available_free_bytes: u64,
    pub recorded_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteWorkEvidenceUsage {
    pub job_used_bytes: u64,
    pub total_active_used_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteHostIdentityRow {
    pub host_id: String,
    pub host_key_epoch: u64,
    pub host_identity_pubkey_hex: Option<String>,
    pub host_noise_pubkey_hex: Option<String>,
    pub revocation_seq: u64,
    pub restore_invalidated_at_ms: Option<u64>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDevicePermissionRow {
    pub host_id: String,
    pub device_id: String,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub device_identity_pubkey_hex: String,
    pub device_noise_pubkey_hex: String,
    pub key_protection_level: String,
    pub permission_scope: String,
    pub can_approve_enrollments: bool,
    pub allowed_project_ids: Vec<String>,
    pub project_scope_restricted: bool,
    pub approved_by: String,
    pub approved_at_ms: u64,
    pub expires_at_ms: Option<u64>,
    pub revoked_at_ms: Option<u64>,
    pub updated_at_ms: u64,
}

impl RemoteDevicePermissionRow {
    pub fn to_approved_device_record(&self) -> Result<ApprovedDeviceRecord, DbError> {
        let mut identity = [0u8; REMOTE_P256_PUBKEY_LEN];
        decode_lower_hex_exact(&self.device_identity_pubkey_hex, &mut identity)
            .map_err(|_| invalid_input("invalid_identity_pubkey", "Invalid device identity key"))?;
        let mut noise = [0u8; REMOTE_X25519_KEY_LEN];
        decode_lower_hex_exact(&self.device_noise_pubkey_hex, &mut noise)
            .map_err(|_| invalid_input("invalid_noise_pubkey", "Invalid device noise key"))?;
        let protection = parse_key_protection_level(&self.key_protection_level)?;
        let record = ApprovedDeviceRecord {
            device_id: self.device_id.clone(),
            device_key_epoch: self.device_key_epoch,
            device_identity_pubkey: af_protocol::RedactedArray(identity),
            device_noise_pubkey: af_protocol::RedactedArray(noise),
            key_protection_level: protection,
            permission_scope: self.permission_scope.clone(),
            can_approve_enrollments: self.can_approve_enrollments,
            allowed_project_ids: self.allowed_project_ids.clone(),
            project_scope_restricted: self.project_scope_restricted,
            approved_by: self.approved_by.clone(),
            approved_at_ms: self.approved_at_ms,
            expires_at_ms: self.expires_at_ms,
            revoked_at_ms: self.revoked_at_ms,
        };
        record
            .validate()
            .map_err(|err| invalid_input("invalid_device_record", err.to_string()))?;
        Ok(record)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDevicePermissionHistoryRow {
    pub history_id: i64,
    pub host_id: String,
    pub device_id: String,
    pub event_kind: String,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub revocation_seq: Option<u64>,
    pub permission_scope: String,
    pub allowed_project_ids: Vec<String>,
    pub project_scope_restricted: bool,
    pub actor: String,
    pub occurred_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDeviceRevocationReport {
    pub device_id: String,
    pub new_device_key_epoch: u64,
    pub revocation_seq: u64,
    pub revoked_at_ms: u64,
    pub invalidated_tickets: usize,
    pub requeued_leases: usize,
    pub unknown_leases: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteResumptionTicketRow {
    pub host_id: String,
    pub ticket_id_sha256: String,
    pub host_key_epoch: u64,
    pub device_id: String,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub role: String,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub state: String,
    pub consumed_at_ms: Option<u64>,
    pub revoked_at_ms: Option<u64>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone)]
pub struct RecordRemoteResumptionTicketInput<'a> {
    pub host_id: &'a str,
    pub ticket_id: &'a [u8; REMOTE_TICKET_ID_LEN],
    pub host_key_epoch: u64,
    pub device_id: &'a str,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub role: RemoteRole,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone)]
pub struct ConsumeRemoteResumptionTicketInput<'a> {
    pub host_id: &'a str,
    pub ticket_id: &'a [u8; REMOTE_TICKET_ID_LEN],
    pub host_key_epoch: u64,
    pub device_id: &'a str,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub role: RemoteRole,
    pub now_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteApprovedPlanRow {
    pub host_id: String,
    pub plan_id: String,
    pub project_id: String,
    pub plan_sha: String,
    pub estop_epoch: u64,
    pub allowed_executors: Vec<RemoteLeaseExecutor>,
    pub allowed_commit_sha: String,
    pub owner_device_id: String,
    pub owner_key_epoch: u64,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub signature_hex: String,
    pub status: String,
    pub revoked_at_ms: Option<u64>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

impl RemoteApprovedPlanRow {
    pub fn to_owner_approved_plan(&self) -> Result<OwnerApprovedPlan, DbError> {
        let mut sig = [0u8; REMOTE_P256_SIG_LEN];
        decode_lower_hex_exact(&self.signature_hex, &mut sig)
            .map_err(|_| invalid_input("invalid_plan_signature", "Invalid plan signature"))?;
        let mut mac_executors = Vec::with_capacity(self.allowed_executors.len());
        for exec in &self.allowed_executors {
            mac_executors.push(exec.as_mac().ok_or_else(|| {
                forbidden(
                    "executor_lane_mismatch",
                    "Cloud executor plan cannot be used as a Mac plan",
                )
            })?);
        }
        Ok(OwnerApprovedPlan {
            plan_id: self.plan_id.clone(),
            project_id: self.project_id.clone(),
            plan_sha: self.plan_sha.clone(),
            estop_epoch: self.estop_epoch,
            allowed_executors: mac_executors,
            allowed_commit_sha: self.allowed_commit_sha.clone(),
            owner_device_id: self.owner_device_id.clone(),
            owner_key_epoch: self.owner_key_epoch,
            issued_at_ms: self.issued_at_ms,
            expires_at_ms: self.expires_at_ms,
            signature: af_protocol::RedactedBytes(sig.to_vec()),
        })
    }

    pub fn to_owner_approved_cloud_plan(&self) -> Result<OwnerApprovedCloudPlan, DbError> {
        let mut sig = [0u8; REMOTE_P256_SIG_LEN];
        decode_lower_hex_exact(&self.signature_hex, &mut sig)
            .map_err(|_| invalid_input("invalid_plan_signature", "Invalid plan signature"))?;
        let mut cloud_executors = Vec::with_capacity(self.allowed_executors.len());
        for exec in &self.allowed_executors {
            cloud_executors.push(exec.as_cloud().ok_or_else(|| {
                forbidden(
                    "executor_lane_mismatch",
                    "Mac executor plan cannot be used as a cloud web plan",
                )
            })?);
        }
        Ok(OwnerApprovedCloudPlan {
            plan_id: self.plan_id.clone(),
            project_id: self.project_id.clone(),
            plan_sha: self.plan_sha.clone(),
            estop_epoch: self.estop_epoch,
            allowed_executors: cloud_executors,
            allowed_commit_sha: self.allowed_commit_sha.clone(),
            owner_device_id: self.owner_device_id.clone(),
            owner_key_epoch: self.owner_key_epoch,
            issued_at_ms: self.issued_at_ms,
            expires_at_ms: self.expires_at_ms,
            signature: af_protocol::RedactedBytes(sig.to_vec()),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWorkLeaseRow {
    pub lease_id: String,
    pub host_id: String,
    pub coordinator_host_id: String,
    pub coordinator_key_epoch: u64,
    pub target_node_id: String,
    pub request_id: String,
    pub platform: String,
    pub attempt: i64,
    pub plan_id: String,
    pub plan_sha: String,
    pub slice_id: String,
    pub executor: RemoteLeaseExecutor,
    pub commit_sha: String,
    pub bundle_sha256: String,
    pub bundle_max_bytes: u64,
    pub pm_host_signature_hex: String,
    pub session_id: String,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub state: String,
    pub stop_requested: bool,
    pub result_response_id: Option<String>,
    pub result_sha256: Option<String>,
    pub result_passed: Option<bool>,
    pub result_recorded_at_ms: Option<u64>,
    pub terminal_reason: Option<String>,
    pub is_af_run_done: bool,
    pub owned_paths: Vec<String>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

impl RemoteWorkLeaseRow {
    pub fn to_worker_task_lease(&self) -> Result<WorkerTaskLease, DbError> {
        let mut sig = [0u8; REMOTE_P256_SIG_LEN];
        decode_lower_hex_exact(&self.pm_host_signature_hex, &mut sig)
            .map_err(|_| invalid_input("invalid_lease_signature", "Invalid lease signature"))?;
        let executor = self.executor.as_mac().ok_or_else(|| {
            forbidden(
                "executor_lane_mismatch",
                "Cloud web lease cannot be decoded as a Mac worker lease",
            )
        })?;
        Ok(WorkerTaskLease {
            lease_id: self.lease_id.clone(),
            coordinator_host_id: self.coordinator_host_id.clone(),
            coordinator_key_epoch: self.coordinator_key_epoch,
            target_node_id: self.target_node_id.clone(),
            request_id: self.request_id.clone(),
            platform: self.platform.clone(),
            attempt: self.attempt,
            plan_id: self.plan_id.clone(),
            plan_sha: self.plan_sha.clone(),
            slice_id: self.slice_id.clone(),
            executor,
            commit_sha: self.commit_sha.clone(),
            bundle_sha256: self.bundle_sha256.clone(),
            bundle_max_bytes: self.bundle_max_bytes,
            issued_at_ms: self.issued_at_ms,
            expires_at_ms: self.expires_at_ms,
            pm_host_signature: af_protocol::RedactedBytes(sig.to_vec()),
        })
    }

    pub fn to_cloud_web_task_lease(&self) -> Result<CloudWebTaskLease, DbError> {
        let mut sig = [0u8; REMOTE_P256_SIG_LEN];
        decode_lower_hex_exact(&self.pm_host_signature_hex, &mut sig)
            .map_err(|_| invalid_input("invalid_lease_signature", "Invalid lease signature"))?;
        let executor = self.executor.as_cloud().ok_or_else(|| {
            forbidden(
                "executor_lane_mismatch",
                "Mac worker lease cannot be decoded as a cloud web lease",
            )
        })?;
        Ok(CloudWebTaskLease {
            lease_id: self.lease_id.clone(),
            coordinator_host_id: self.coordinator_host_id.clone(),
            coordinator_key_epoch: self.coordinator_key_epoch,
            target_node_id: self.target_node_id.clone(),
            request_id: self.request_id.clone(),
            platform: self.platform.clone(),
            attempt: self.attempt,
            plan_id: self.plan_id.clone(),
            plan_sha: self.plan_sha.clone(),
            slice_id: self.slice_id.clone(),
            executor,
            commit_sha: self.commit_sha.clone(),
            bundle_sha256: self.bundle_sha256.clone(),
            bundle_max_bytes: self.bundle_max_bytes,
            issued_at_ms: self.issued_at_ms,
            expires_at_ms: self.expires_at_ms,
            pm_host_signature: af_protocol::RedactedBytes(sig.to_vec()),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWorkLeaseHistoryRow {
    pub history_id: i64,
    pub lease_id: String,
    pub host_id: String,
    pub from_state: Option<String>,
    pub to_state: String,
    pub reason_code: String,
    pub actor: String,
    pub response_id: Option<String>,
    pub result_sha256: Option<String>,
    pub occurred_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWorkLeaseResponseRow {
    pub host_id: String,
    pub lease_id: String,
    pub response_id: String,
    pub result_sha256: String,
    pub passed: bool,
    pub disposition: String,
    pub recorded_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteLeaseResultDisposition {
    Accepted,
    Duplicate,
}

#[derive(Debug, Clone)]
pub struct SubmitRemoteWorkLeaseResultInput<'a> {
    pub host_id: &'a str,
    pub lease_id: &'a str,
    pub expected_session_id: &'a str,
    pub node_id: &'a str,
    pub node_key_epoch: u64,
    pub response_id: &'a str,
    pub result_sha256: &'a str,
    pub passed: bool,
    pub is_af_run_done: bool,
    pub now_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmitRemoteWorkLeaseResultOutcome {
    pub lease: RemoteWorkLeaseRow,
    pub disposition: RemoteLeaseResultDisposition,
    pub event_seq: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SweepExpiredRemoteWorkLeasesReport {
    pub requeued: usize,
    pub cancelled: usize,
    pub marked_unknown: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWorkLeaseCounts {
    pub total: usize,
    pub active: usize,
    pub queued: usize,
    pub unknown: usize,
}

#[derive(Debug, Clone)]
pub struct UpdateRemoteDevicePermissionsInput<'a> {
    pub host_id: &'a str,
    pub device_id: &'a str,
    pub permission_scope: &'a str,
    pub allowed_project_ids: &'a [String],
    pub project_scope_restricted: bool,
    pub can_approve_enrollments: bool,
    pub actor: &'a str,
    pub now_ms: u64,
}

pub fn ticket_id_sha256_hex(ticket_id: &[u8; REMOTE_TICKET_ID_LEN]) -> String {
    sha256_lower_hex(ticket_id)
}

fn invalid_input(code: &'static str, message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: message.into(),
    }
}

fn conflict(code: &'static str, message: impl Into<String>) -> DbError {
    DbError::Conflict {
        code,
        message: message.into(),
    }
}

fn forbidden(code: &'static str, message: impl Into<String>) -> DbError {
    DbError::Forbidden {
        code,
        message: message.into(),
    }
}

fn not_found(code: &'static str, message: impl Into<String>) -> DbError {
    DbError::NotFound {
        code,
        message: message.into(),
    }
}

fn gone(code: &'static str, message: impl Into<String>) -> DbError {
    DbError::Gone {
        code,
        message: message.into(),
    }
}

fn map_hybrid_err(err: HybridWorkerError) -> DbError {
    match err {
        HybridWorkerError::QaRunDoneForbidden => {
            forbidden("qa_run_done_forbidden", err.to_string())
        }
        HybridWorkerError::EstopEpochMismatch { .. }
        | HybridWorkerError::PlanProjectMismatch
        | HybridWorkerError::PlanIdMismatch
        | HybridWorkerError::PlanShaMismatch
        | HybridWorkerError::CommitShaMismatch
        | HybridWorkerError::LeaseExceedsPlanExpiry { .. }
        | HybridWorkerError::ExecutorNotApprovedForPlan(_)
        | HybridWorkerError::ExecutorNotAllowedForRole { .. } => {
            forbidden("plan_scope_mismatch", err.to_string())
        }
        HybridWorkerError::Expired { .. } => gone("expired", err.to_string()),
        _ => invalid_input("invalid_hybrid_contract", err.to_string()),
    }
}

fn to_i64(value: u64, field: &'static str) -> Result<i64, DbError> {
    i64::try_from(value)
        .map_err(|_| invalid_input("integer_overflow", format!("{field} out of range")))
}

fn from_i64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn encode_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_lower_hex_exact(raw: &str, out: &mut [u8]) -> Result<(), ()> {
    if raw.len() != out.len() * 2 {
        return Err(());
    }
    let bytes = raw.as_bytes();
    for (idx, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[idx * 2]).ok_or(())?;
        let lo = hex_nibble(bytes[idx * 2 + 1]).ok_or(())?;
        *slot = (hi << 4) | lo;
    }
    Ok(())
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn key_protection_level_str(level: KeyProtectionLevel) -> Result<&'static str, DbError> {
    match level {
        KeyProtectionLevel::HardwareSecureEnclave => Ok("hardware_secure_enclave"),
        KeyProtectionLevel::HardwareStrongBoxTee => Ok("hardware_strongbox_tee"),
        KeyProtectionLevel::WebNonExtractableSubtle => Ok("web_non_extractable_subtle"),
        KeyProtectionLevel::UnprotectedSoftware => Err(forbidden(
            "unprotected_key_rejected",
            "Unprotected software keys are rejected",
        )),
    }
}

fn parse_key_protection_level(raw: &str) -> Result<KeyProtectionLevel, DbError> {
    match raw {
        "hardware_secure_enclave" => Ok(KeyProtectionLevel::HardwareSecureEnclave),
        "hardware_strongbox_tee" => Ok(KeyProtectionLevel::HardwareStrongBoxTee),
        "web_non_extractable_subtle" => Ok(KeyProtectionLevel::WebNonExtractableSubtle),
        _ => Err(invalid_input(
            "invalid_key_protection_level",
            format!("Unknown key protection level: {raw}"),
        )),
    }
}

fn remote_role_str(role: RemoteRole) -> &'static str {
    match role {
        RemoteRole::MobileReadonly => "mobile_readonly",
        RemoteRole::MobileStandard => "mobile_standard",
        RemoteRole::DesktopAttach => "desktop_attach",
        RemoteRole::QaNode => "qa_node",
        RemoteRole::WorkerBuild => "worker_build",
        RemoteRole::CloudWebCheck => "cloud_web_check",
    }
}

fn is_forbidden_remote_scope(scope: &str) -> bool {
    matches!(
        scope,
        REMOTE_SCOPE_OWNER | "install_token" | "local_loopback" | "localhost"
    ) || scope.starts_with("local:")
        || scope.starts_with("install:")
}

fn is_allowed_remote_scope(scope: &str) -> bool {
    matches!(
        scope,
        REMOTE_SCOPE_MOBILE_READONLY
            | REMOTE_SCOPE_MOBILE_STANDARD
            | REMOTE_SCOPE_DESKTOP_ATTACH
            | REMOTE_SCOPE_QA_NODE
            | REMOTE_SCOPE_WORKER_BUILD
            | REMOTE_SCOPE_CLOUD_WEB_CHECK
    )
}

fn validate_scope(
    scope: &str,
    protection: KeyProtectionLevel,
    can_enroll: bool,
) -> Result<(), DbError> {
    if scope.is_empty()
        || scope.len() > REMOTE_MAX_SCOPE_LEN
        || !scope.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b':' | b'-' | b'_')
        })
    {
        return Err(invalid_input(
            "invalid_permission_scope",
            "Invalid remote permission scope",
        ));
    }
    if is_forbidden_remote_scope(scope) {
        return Err(forbidden(
            "forbidden_remote_scope",
            "Forbidden remote permission scope",
        ));
    }
    if !is_allowed_remote_scope(scope) {
        return Err(invalid_input(
            "invalid_permission_scope",
            "Unknown remote permission scope",
        ));
    }
    if protection == KeyProtectionLevel::WebNonExtractableSubtle
        && (scope != REMOTE_SCOPE_MOBILE_READONLY || can_enroll)
    {
        return Err(forbidden(
            "web_scope_restricted",
            "Web non-extractable keys are limited to mobile:readonly without enrollment authority",
        ));
    }
    Ok(())
}

fn validate_project_ids(project_ids: &[String]) -> Result<Vec<String>, DbError> {
    if project_ids.len() > REMOTE_MAX_PROJECT_IDS {
        return Err(invalid_input(
            "too_many_projects",
            "Too many allowed project IDs",
        ));
    }
    let mut set = BTreeSet::new();
    for project_id in project_ids {
        validate_remote_identifier(project_id, "allowedProjectIds")
            .map_err(|_| invalid_input("invalid_project_id", "Invalid project ID"))?;
        set.insert(project_id.clone());
    }
    Ok(set.into_iter().collect())
}

fn validate_id(raw: &str, field: &'static str) -> Result<(), DbError> {
    validate_remote_identifier(raw, field)
        .map_err(|_| invalid_input("invalid_identifier", format!("Invalid identifier: {field}")))
}

fn validate_sha256_lower(raw: &str, field: &'static str) -> Result<(), DbError> {
    if !is_valid_sha256_hex(raw) || raw.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err(invalid_input(
            "invalid_digest",
            format!("Invalid lowercase sha256: {field}"),
        ));
    }
    Ok(())
}

fn validate_executor_allowed_for_scope(
    scope: &str,
    executor: FixedMacExecutor,
) -> Result<(), DbError> {
    match scope {
        REMOTE_SCOPE_QA_NODE if executor.is_qa_executor() => Ok(()),
        REMOTE_SCOPE_WORKER_BUILD if executor.is_worker_build_or_test_executor() => Ok(()),
        REMOTE_SCOPE_QA_NODE | REMOTE_SCOPE_WORKER_BUILD => Err(forbidden(
            "executor_not_allowed_for_scope",
            format!(
                "Executor {} is not permitted for scope {scope}",
                executor.as_str()
            ),
        )),
        REMOTE_SCOPE_CLOUD_WEB_CHECK
        | REMOTE_SCOPE_MOBILE_READONLY
        | REMOTE_SCOPE_MOBILE_STANDARD
        | REMOTE_SCOPE_DESKTOP_ATTACH
        | _ => Err(forbidden(
            "node_scope_not_executable",
            format!("Device scope {scope} cannot execute remote Mac work leases"),
        )),
    }
}

fn validate_cloud_executor_allowed_for_scope(
    scope: &str,
    executor: FixedCloudExecutor,
) -> Result<(), DbError> {
    match (scope, executor) {
        (REMOTE_SCOPE_CLOUD_WEB_CHECK, FixedCloudExecutor::CloudWebE2e) => Ok(()),
        _ => Err(forbidden(
            "executor_not_allowed_for_scope",
            format!(
                "Cloud executor {} is not permitted for scope {scope}",
                executor.as_str()
            ),
        )),
    }
}

fn validate_lease_executor_allowed_for_scope(
    scope: &str,
    executor: RemoteLeaseExecutor,
) -> Result<(), DbError> {
    match executor {
        RemoteLeaseExecutor::Mac(exec) => validate_executor_allowed_for_scope(scope, exec),
        RemoteLeaseExecutor::Cloud(exec) => validate_cloud_executor_allowed_for_scope(scope, exec),
    }
}

fn parse_executor_str(raw: &str) -> Result<RemoteLeaseExecutor, DbError> {
    if let Some(exec) = FixedMacExecutor::ALL
        .iter()
        .copied()
        .find(|e| e.as_str() == raw)
    {
        return Ok(RemoteLeaseExecutor::Mac(exec));
    }
    if let Some(exec) = FixedCloudExecutor::ALL
        .iter()
        .copied()
        .find(|e| e.as_str() == raw)
    {
        return Ok(RemoteLeaseExecutor::Cloud(exec));
    }
    Err(invalid_input(
        "invalid_executor",
        format!("Unknown executor: {raw}"),
    ))
}

fn parse_json_strings(raw: &str) -> Vec<String> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn parse_json_executors(raw: &str) -> Result<Vec<RemoteLeaseExecutor>, DbError> {
    let names: Vec<String> = serde_json::from_str(raw)?;
    names.into_iter().map(|n| parse_executor_str(&n)).collect()
}

fn map_host_row(row: &Row<'_>) -> rusqlite::Result<RemoteHostIdentityRow> {
    Ok(RemoteHostIdentityRow {
        host_id: row.get(0)?,
        host_key_epoch: from_i64(row.get(1)?),
        host_identity_pubkey_hex: row.get(2)?,
        host_noise_pubkey_hex: row.get(3)?,
        revocation_seq: from_i64(row.get(4)?),
        restore_invalidated_at_ms: row.get::<_, Option<i64>>(5)?.map(from_i64),
        updated_at_ms: from_i64(row.get(6)?),
    })
}

fn map_device_row(row: &Row<'_>) -> rusqlite::Result<RemoteDevicePermissionRow> {
    let allowed_json: String = row.get(9)?;
    Ok(RemoteDevicePermissionRow {
        host_id: row.get(0)?,
        device_id: row.get(1)?,
        device_key_epoch: from_i64(row.get(2)?),
        permission_epoch: from_i64(row.get(3)?),
        device_identity_pubkey_hex: row.get(4)?,
        device_noise_pubkey_hex: row.get(5)?,
        key_protection_level: row.get(6)?,
        permission_scope: row.get(7)?,
        can_approve_enrollments: row.get::<_, i64>(8)? != 0,
        allowed_project_ids: parse_json_strings(&allowed_json),
        project_scope_restricted: row.get::<_, i64>(10)? != 0,
        approved_by: row.get(11)?,
        approved_at_ms: from_i64(row.get(12)?),
        expires_at_ms: row.get::<_, Option<i64>>(13)?.map(from_i64),
        revoked_at_ms: row.get::<_, Option<i64>>(14)?.map(from_i64),
        updated_at_ms: from_i64(row.get(15)?),
    })
}

fn map_device_history_row(row: &Row<'_>) -> rusqlite::Result<RemoteDevicePermissionHistoryRow> {
    let allowed_json: String = row.get(8)?;
    Ok(RemoteDevicePermissionHistoryRow {
        history_id: row.get(0)?,
        host_id: row.get(1)?,
        device_id: row.get(2)?,
        event_kind: row.get(3)?,
        device_key_epoch: from_i64(row.get(4)?),
        permission_epoch: from_i64(row.get(5)?),
        revocation_seq: row.get::<_, Option<i64>>(6)?.map(from_i64),
        permission_scope: row.get(7)?,
        allowed_project_ids: parse_json_strings(&allowed_json),
        project_scope_restricted: row.get::<_, i64>(9)? != 0,
        actor: row.get(10)?,
        occurred_at_ms: from_i64(row.get(11)?),
    })
}

fn map_ticket_row(row: &Row<'_>) -> rusqlite::Result<RemoteResumptionTicketRow> {
    Ok(RemoteResumptionTicketRow {
        host_id: row.get(0)?,
        ticket_id_sha256: row.get(1)?,
        host_key_epoch: from_i64(row.get(2)?),
        device_id: row.get(3)?,
        device_key_epoch: from_i64(row.get(4)?),
        permission_epoch: from_i64(row.get(5)?),
        role: row.get(6)?,
        issued_at_ms: from_i64(row.get(7)?),
        expires_at_ms: from_i64(row.get(8)?),
        state: row.get(9)?,
        consumed_at_ms: row.get::<_, Option<i64>>(10)?.map(from_i64),
        revoked_at_ms: row.get::<_, Option<i64>>(11)?.map(from_i64),
        updated_at_ms: from_i64(row.get(12)?),
    })
}

fn map_plan_row(row: &Row<'_>) -> Result<RemoteApprovedPlanRow, DbError> {
    let executors_json: String = row.get(5)?;
    Ok(RemoteApprovedPlanRow {
        host_id: row.get(0)?,
        plan_id: row.get(1)?,
        project_id: row.get(2)?,
        plan_sha: row.get(3)?,
        estop_epoch: from_i64(row.get(4)?),
        allowed_executors: parse_json_executors(&executors_json)?,
        allowed_commit_sha: row.get(6)?,
        owner_device_id: row.get(7)?,
        owner_key_epoch: from_i64(row.get(8)?),
        issued_at_ms: from_i64(row.get(9)?),
        expires_at_ms: from_i64(row.get(10)?),
        signature_hex: row.get(11)?,
        status: row.get(12)?,
        revoked_at_ms: row.get::<_, Option<i64>>(13)?.map(from_i64),
        created_at_ms: from_i64(row.get(14)?),
        updated_at_ms: from_i64(row.get(15)?),
    })
}

fn map_lease_row(row: &Row<'_>) -> Result<RemoteWorkLeaseRow, DbError> {
    let executor_raw: String = row.get(11)?;
    let owned_paths_raw: String = row.get(27)?;
    Ok(RemoteWorkLeaseRow {
        lease_id: row.get(0)?,
        host_id: row.get(1)?,
        coordinator_host_id: row.get(2)?,
        coordinator_key_epoch: from_i64(row.get(3)?),
        target_node_id: row.get(4)?,
        request_id: row.get(5)?,
        platform: row.get(6)?,
        attempt: row.get(7)?,
        plan_id: row.get(8)?,
        plan_sha: row.get(9)?,
        slice_id: row.get(10)?,
        executor: parse_executor_str(&executor_raw)?,
        commit_sha: row.get(12)?,
        bundle_sha256: row.get(13)?,
        bundle_max_bytes: from_i64(row.get(14)?),
        pm_host_signature_hex: row.get(15)?,
        session_id: row.get(16)?,
        issued_at_ms: from_i64(row.get(17)?),
        expires_at_ms: from_i64(row.get(18)?),
        state: row.get(19)?,
        stop_requested: row.get::<_, i64>(20)? != 0,
        result_response_id: row.get(21)?,
        result_sha256: row.get(22)?,
        result_passed: row.get::<_, Option<i64>>(23)?.map(|v| v != 0),
        result_recorded_at_ms: row.get::<_, Option<i64>>(24)?.map(from_i64),
        terminal_reason: row.get(25)?,
        is_af_run_done: row.get::<_, i64>(26)? != 0,
        owned_paths: parse_json_strings(&owned_paths_raw),
        created_at_ms: from_i64(row.get(28)?),
        updated_at_ms: from_i64(row.get(29)?),
    })
}

fn map_lease_evidence_row(row: &Row<'_>) -> rusqlite::Result<RemoteWorkLeaseEvidenceRow> {
    Ok(RemoteWorkLeaseEvidenceRow {
        host_id: row.get(0)?,
        lease_id: row.get(1)?,
        upload_id: row.get(2)?,
        coordinator_host_id: row.get(3)?,
        auth_session_id: row.get(4)?,
        node_id: row.get(5)?,
        artifact_rel_path: row.get(6)?,
        file_bytes: from_i64(row.get(7)?),
        file_sha256: row.get(8)?,
        chunk_count: u32::try_from(row.get::<_, i64>(9)?).unwrap_or(1),
        commit_sha: row.get(10)?,
        bundle_sha256: row.get(11)?,
        recorded_at_ms: from_i64(row.get(12)?),
    })
}

fn map_lease_history_row(row: &Row<'_>) -> rusqlite::Result<RemoteWorkLeaseHistoryRow> {
    Ok(RemoteWorkLeaseHistoryRow {
        history_id: row.get(0)?,
        lease_id: row.get(1)?,
        host_id: row.get(2)?,
        from_state: row.get(3)?,
        to_state: row.get(4)?,
        reason_code: row.get(5)?,
        actor: row.get(6)?,
        response_id: row.get(7)?,
        result_sha256: row.get(8)?,
        occurred_at_ms: from_i64(row.get(9)?),
    })
}

fn map_lease_response_row(row: &Row<'_>) -> rusqlite::Result<RemoteWorkLeaseResponseRow> {
    Ok(RemoteWorkLeaseResponseRow {
        host_id: row.get(0)?,
        lease_id: row.get(1)?,
        response_id: row.get(2)?,
        result_sha256: row.get(3)?,
        passed: row.get::<_, i64>(4)? != 0,
        disposition: row.get(5)?,
        recorded_at_ms: from_i64(row.get(6)?),
    })
}

const HOST_SELECT: &str = "SELECT host_id, host_key_epoch, host_identity_pubkey_hex,
    host_noise_pubkey_hex, revocation_seq, restore_invalidated_at_ms, updated_at_ms
    FROM remote_host_identity_state";

const DEVICE_SELECT: &str = "SELECT host_id, device_id, device_key_epoch, permission_epoch,
    device_identity_pubkey_hex, device_noise_pubkey_hex, key_protection_level, permission_scope,
    can_approve_enrollments, allowed_project_ids_json, project_scope_restricted, approved_by,
    approved_at_ms, expires_at_ms, revoked_at_ms, updated_at_ms
    FROM remote_device_permissions";

const TICKET_SELECT: &str = "SELECT host_id, ticket_id_sha256, host_key_epoch, device_id,
    device_key_epoch, permission_epoch, role, issued_at_ms, expires_at_ms, state,
    consumed_at_ms, revoked_at_ms, updated_at_ms
    FROM remote_resumption_tickets";

const PLAN_SELECT: &str = "SELECT host_id, plan_id, project_id, plan_sha, estop_epoch,
    allowed_executors_json, allowed_commit_sha, owner_device_id, owner_key_epoch, issued_at_ms,
    expires_at_ms, signature_hex, status, revoked_at_ms, created_at_ms, updated_at_ms
    FROM remote_approved_plans";

const LEASE_SELECT: &str = "SELECT lease_id, host_id, coordinator_host_id, coordinator_key_epoch,
    target_node_id, request_id, platform, attempt, plan_id, plan_sha, slice_id, executor,
    commit_sha, bundle_sha256, bundle_max_bytes, pm_host_signature_hex, session_id, issued_at_ms,
    expires_at_ms, state, stop_requested, result_response_id, result_sha256, result_passed,
    result_recorded_at_ms, terminal_reason, is_af_run_done, owned_paths_json, created_at_ms,
    updated_at_ms
    FROM remote_work_leases";

fn get_host_on_conn(
    conn: &Connection,
    host_id: &str,
) -> Result<Option<RemoteHostIdentityRow>, DbError> {
    conn.query_row(
        &format!("{HOST_SELECT} WHERE host_id = ?1 LIMIT 1"),
        [host_id],
        map_host_row,
    )
    .optional()
    .map_err(DbError::from)
}

fn get_device_on_conn(
    conn: &Connection,
    host_id: &str,
    device_id: &str,
) -> Result<Option<RemoteDevicePermissionRow>, DbError> {
    conn.query_row(
        &format!("{DEVICE_SELECT} WHERE host_id = ?1 AND device_id = ?2 LIMIT 1"),
        params![host_id, device_id],
        map_device_row,
    )
    .optional()
    .map_err(DbError::from)
}

fn get_plan_on_conn(
    conn: &Connection,
    host_id: &str,
    plan_id: &str,
) -> Result<Option<RemoteApprovedPlanRow>, DbError> {
    let raw = conn
        .query_row(
            &format!("{PLAN_SELECT} WHERE host_id = ?1 AND plan_id = ?2 LIMIT 1"),
            params![host_id, plan_id],
            |r| Ok(map_plan_row(r)),
        )
        .optional()?;
    raw.transpose()
}

fn get_lease_on_conn(
    conn: &Connection,
    host_id: &str,
    lease_id: &str,
) -> Result<Option<RemoteWorkLeaseRow>, DbError> {
    let raw = conn
        .query_row(
            &format!("{LEASE_SELECT} WHERE host_id = ?1 AND lease_id = ?2 LIMIT 1"),
            params![host_id, lease_id],
            |r| Ok(map_lease_row(r)),
        )
        .optional()?;
    raw.transpose()
}

#[derive(Clone, Copy)]
struct DeviceHistoryEntry<'a> {
    host_id: &'a str,
    device_id: &'a str,
    event_kind: &'a str,
    device_key_epoch: u64,
    permission_epoch: u64,
    revocation_seq: Option<u64>,
    permission_scope: &'a str,
    allowed_project_ids_json: &'a str,
    project_scope_restricted: bool,
    actor: &'a str,
    occurred_at_ms: u64,
}

fn insert_device_history_on_conn(
    conn: &Connection,
    entry: DeviceHistoryEntry<'_>,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO remote_device_permission_history(
            host_id, device_id, event_kind, device_key_epoch, permission_epoch, revocation_seq,
            permission_scope, allowed_project_ids_json, project_scope_restricted, actor, occurred_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            entry.host_id,
            entry.device_id,
            entry.event_kind,
            to_i64(entry.device_key_epoch, "deviceKeyEpoch")?,
            to_i64(entry.permission_epoch, "permissionEpoch")?,
            entry.revocation_seq.map(|v| to_i64(v, "revocationSeq")).transpose()?,
            entry.permission_scope,
            entry.allowed_project_ids_json,
            i64::from(entry.project_scope_restricted),
            entry.actor,
            to_i64(entry.occurred_at_ms, "occurredAtMs")?,
        ],
    )?;
    Ok(())
}

#[derive(Clone, Copy)]
struct LeaseHistoryEntry<'a> {
    lease_id: &'a str,
    host_id: &'a str,
    from_state: Option<&'a str>,
    to_state: &'a str,
    reason_code: &'a str,
    actor: &'a str,
    response_id: Option<&'a str>,
    result_sha256: Option<&'a str>,
    occurred_at_ms: u64,
}

fn insert_lease_history_on_conn(
    conn: &Connection,
    entry: LeaseHistoryEntry<'_>,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO remote_work_lease_history(
            lease_id, host_id, from_state, to_state, reason_code, actor, response_id, result_sha256, occurred_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            entry.lease_id,
            entry.host_id,
            entry.from_state,
            entry.to_state,
            entry.reason_code,
            entry.actor,
            entry.response_id,
            entry.result_sha256,
            to_i64(entry.occurred_at_ms, "occurredAtMs")?,
        ],
    )?;
    Ok(())
}

fn revoke_device_tickets_on_conn(
    conn: &Connection,
    host_id: &str,
    device_id: &str,
    now_ms: u64,
) -> Result<usize, DbError> {
    let now_i = to_i64(now_ms, "nowMs")?;
    let changed = conn.execute(
        "UPDATE remote_resumption_tickets
         SET state = 'revoked', revoked_at_ms = COALESCE(revoked_at_ms, ?1), updated_at_ms = ?1
         WHERE host_id = ?2 AND device_id = ?3 AND state = 'issued'",
        params![now_i, host_id, device_id],
    )?;
    Ok(changed)
}

fn emit_lease_event_on_conn(
    conn: &Connection,
    lease: &RemoteWorkLeaseRow,
    event_type: &str,
    status: &str,
    reason_code: &str,
    passed: Option<bool>,
    result_sha256: Option<&str>,
) -> Result<i64, DbError> {
    let mut payload = json!({
        "hostId": lease.host_id,
        "leaseId": lease.lease_id,
        "targetNodeId": lease.target_node_id,
        "requestId": lease.request_id,
        "platform": lease.platform,
        "attempt": lease.attempt,
        "planId": lease.plan_id,
        "sliceId": lease.slice_id,
        "executor": lease.executor.as_str(),
        "status": status,
        "reasonCode": reason_code,
        "isAfRunDone": false,
    });
    if let (Some(map), Some(p)) = (payload.as_object_mut(), passed) {
        map.insert("passed".to_owned(), json!(p));
    }
    if let (Some(map), Some(sha)) = (payload.as_object_mut(), result_sha256) {
        map.insert("resultSha256".to_owned(), json!(sha));
    }
    append_event_on_conn(conn, Some(lease.session_id.as_str()), event_type, &payload)
}

fn is_owner_approval_scope(scope: &str) -> bool {
    matches!(
        scope,
        REMOTE_SCOPE_DESKTOP_ATTACH | REMOTE_SCOPE_MOBILE_STANDARD
    )
}

fn verify_session_for_project_on_conn(
    conn: &Connection,
    session_id: &str,
    expected_project_id: &str,
) -> Result<(), DbError> {
    let row: Option<Option<String>> = conn
        .query_row(
            "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
            [session_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(project_id) = row else {
        return Err(not_found("session_not_found", "Origin session not found"));
    };
    if project_id.as_deref() != Some(expected_project_id) {
        return Err(forbidden(
            "session_project_mismatch",
            "Origin session does not belong to plan project",
        ));
    }
    Ok(())
}

fn verify_owner_device_for_plan_on_conn(
    conn: &Connection,
    host: &RemoteHostIdentityRow,
    owner_device_id: &str,
    owner_key_epoch: u64,
    project_id: &str,
    now_ms: u64,
) -> Result<RemoteDevicePermissionRow, DbError> {
    let owner_device = get_device_on_conn(conn, &host.host_id, owner_device_id)?
        .ok_or_else(|| not_found("owner_device_not_found", "Plan owner device not registered"))?;
    verify_device_active_row(&owner_device, owner_key_epoch, None, now_ms)?;
    if !is_owner_approval_scope(&owner_device.permission_scope) {
        return Err(forbidden(
            "owner_scope_not_allowed",
            "Plan owner device scope cannot approve work plans",
        ));
    }
    if owner_device.project_scope_restricted
        && !owner_device
            .allowed_project_ids
            .iter()
            .any(|p| p == project_id)
    {
        return Err(forbidden(
            "owner_project_scope_denied",
            "Plan owner device is not authorized for this project",
        ));
    }
    if let Some(host_pub) = host.host_identity_pubkey_hex.as_deref()
        && ct_eq_hex_64_or_len(host_pub, &owner_device.device_identity_pubkey_hex)
    {
        return Err(forbidden(
            "owner_equals_host_forbidden",
            "Plan owner device key cannot match PM host identity key",
        ));
    }
    Ok(owner_device)
}

enum LeaseAuthorityRef<'a> {
    Mac(&'a WorkerTaskLease),
    Cloud(&'a CloudWebTaskLease),
}

impl<'a> LeaseAuthorityRef<'a> {
    fn coordinator_key_epoch(&self) -> u64 {
        match self {
            Self::Mac(l) => l.coordinator_key_epoch,
            Self::Cloud(l) => l.coordinator_key_epoch,
        }
    }

    fn plan_id(&self) -> &str {
        match self {
            Self::Mac(l) => &l.plan_id,
            Self::Cloud(l) => &l.plan_id,
        }
    }

    fn target_node_id(&self) -> &str {
        match self {
            Self::Mac(l) => &l.target_node_id,
            Self::Cloud(l) => &l.target_node_id,
        }
    }

    fn executor(&self) -> RemoteLeaseExecutor {
        match self {
            Self::Mac(l) => RemoteLeaseExecutor::Mac(l.executor),
            Self::Cloud(l) => RemoteLeaseExecutor::Cloud(l.executor),
        }
    }
}

fn verify_lease_authority_any_on_conn(
    conn: &Connection,
    host_id: &str,
    lease: LeaseAuthorityRef<'_>,
    expected_project_id: &str,
    session_id: &str,
    expected_node_key_epoch: Option<u64>,
    now_ms: u64,
) -> Result<(RemoteApprovedPlanRow, RemoteDevicePermissionRow), DbError> {
    let host = get_host_on_conn(conn, host_id)?
        .ok_or_else(|| not_found("host_not_found", "Host identity not initialized"))?;
    if host.host_key_epoch != lease.coordinator_key_epoch() {
        return Err(forbidden(
            "host_key_epoch_mismatch",
            "Lease coordinatorKeyEpoch does not match current host epoch",
        ));
    }
    if is_estop_on_conn(conn)? {
        return Err(forbidden(
            "estop_active",
            "Remote work lease operation rejected while estop is active",
        ));
    }
    let current_estop = current_estop_epoch_u64(conn)?;
    let plan_row = get_plan_on_conn(conn, host_id, lease.plan_id())?
        .ok_or_else(|| not_found("plan_not_found", "Approved plan not found"))?;
    if plan_row.status != "active" || plan_row.revoked_at_ms.is_some() {
        return Err(forbidden("plan_revoked", "Approved plan is not active"));
    }
    if now_ms >= plan_row.expires_at_ms {
        return Err(gone("plan_expired", "Approved plan has expired"));
    }
    if plan_row.project_id != expected_project_id {
        return Err(forbidden(
            "plan_scope_mismatch",
            "Plan projectId does not match expected",
        ));
    }
    verify_session_for_project_on_conn(conn, session_id, expected_project_id)?;
    let _owner_device = verify_owner_device_for_plan_on_conn(
        conn,
        &host,
        &plan_row.owner_device_id,
        plan_row.owner_key_epoch,
        &plan_row.project_id,
        now_ms,
    )?;
    if plan_row.owner_device_id == lease.target_node_id() {
        return Err(forbidden(
            "self_approval_forbidden",
            "Target worker node cannot approve its own work plan",
        ));
    }
    match lease {
        LeaseAuthorityRef::Mac(mac_lease) => {
            let plan = plan_row.to_owner_approved_plan()?;
            plan.enforce_lease_within_plan(mac_lease, expected_project_id, current_estop, now_ms)
                .map_err(map_hybrid_err)?;
        }
        LeaseAuthorityRef::Cloud(cloud_lease) => {
            let plan = plan_row.to_owner_approved_cloud_plan()?;
            plan.enforce_lease_within_plan(cloud_lease, expected_project_id, current_estop, now_ms)
                .map_err(map_hybrid_err)?;
        }
    }
    let target_node = get_device_on_conn(conn, host_id, lease.target_node_id())?
        .ok_or_else(|| not_found("target_node_not_found", "Target worker node not registered"))?;
    let required_epoch = expected_node_key_epoch.unwrap_or(target_node.device_key_epoch);
    verify_device_active_row(&target_node, required_epoch, None, now_ms)?;
    validate_lease_executor_allowed_for_scope(&target_node.permission_scope, lease.executor())?;
    if target_node.project_scope_restricted
        && !target_node
            .allowed_project_ids
            .iter()
            .any(|p| p == expected_project_id)
    {
        return Err(forbidden(
            "project_scope_denied",
            "Target worker node is not authorized for this project",
        ));
    }
    Ok((plan_row, target_node))
}

fn verify_row_lease_authority_on_conn(
    conn: &Connection,
    host_id: &str,
    lease: &RemoteWorkLeaseRow,
    expected_project_id: &str,
    session_id: &str,
    expected_node_key_epoch: Option<u64>,
    now_ms: u64,
) -> Result<(RemoteApprovedPlanRow, RemoteDevicePermissionRow), DbError> {
    match lease.executor {
        RemoteLeaseExecutor::Mac(_) => {
            let mac_lease = lease.to_worker_task_lease()?;
            verify_lease_authority_any_on_conn(
                conn,
                host_id,
                LeaseAuthorityRef::Mac(&mac_lease),
                expected_project_id,
                session_id,
                expected_node_key_epoch,
                now_ms,
            )
        }
        RemoteLeaseExecutor::Cloud(_) => {
            let cloud_lease = lease.to_cloud_web_task_lease()?;
            verify_lease_authority_any_on_conn(
                conn,
                host_id,
                LeaseAuthorityRef::Cloud(&cloud_lease),
                expected_project_id,
                session_id,
                expected_node_key_epoch,
                now_ms,
            )
        }
    }
}

fn invalidate_active_lease_on_conn(
    conn: &Connection,
    lease: &RemoteWorkLeaseRow,
    reason_code: &str,
    actor: &str,
    now_ms: u64,
) -> Result<&'static str, DbError> {
    let now_i = to_i64(now_ms, "nowMs")?;
    if lease.state == "leased" {
        let changed = conn.execute(
            "UPDATE remote_work_leases
             SET state = 'cancelled', terminal_reason = ?1, updated_at_ms = ?2
             WHERE host_id = ?3 AND lease_id = ?4 AND state = 'leased'",
            params![reason_code, now_i, lease.host_id, lease.lease_id],
        )?;
        if changed != 1 {
            return Err(conflict("stale_lease", "Lease state changed concurrently"));
        }
        insert_lease_history_on_conn(
            conn,
            LeaseHistoryEntry {
                lease_id: &lease.lease_id,
                host_id: &lease.host_id,
                from_state: Some("leased"),
                to_state: "cancelled",
                reason_code,
                actor,
                response_id: None,
                result_sha256: None,
                occurred_at_ms: now_ms,
            },
        )?;
        Ok("cancelled")
    } else if lease.state == "running" {
        let changed = conn.execute(
            "UPDATE remote_work_leases
             SET state = 'unknown', terminal_reason = ?1, updated_at_ms = ?2
             WHERE host_id = ?3 AND lease_id = ?4 AND state = 'running'",
            params![reason_code, now_i, lease.host_id, lease.lease_id],
        )?;
        if changed != 1 {
            return Err(conflict("stale_lease", "Lease state changed concurrently"));
        }
        insert_lease_history_on_conn(
            conn,
            LeaseHistoryEntry {
                lease_id: &lease.lease_id,
                host_id: &lease.host_id,
                from_state: Some("running"),
                to_state: "unknown",
                reason_code,
                actor,
                response_id: None,
                result_sha256: None,
                occurred_at_ms: now_ms,
            },
        )?;
        emit_lease_event_on_conn(
            conn,
            lease,
            REMOTE_EVENT_WORK_LEASE_UNKNOWN,
            "unknown",
            reason_code,
            None,
            None,
        )?;
        Ok("unknown")
    } else {
        Ok("unchanged")
    }
}

#[derive(Clone, Copy)]
struct LeaseResponseInsert<'a> {
    host_id: &'a str,
    lease_id: &'a str,
    response_id: &'a str,
    result_sha256: &'a str,
    passed: bool,
    disposition: &'a str,
    recorded_at_ms: i64,
}

fn insert_lease_response_ignore_on_conn(
    conn: &Connection,
    row: LeaseResponseInsert<'_>,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR IGNORE INTO remote_work_lease_responses(
            host_id, lease_id, response_id, result_sha256, passed, disposition, recorded_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            row.host_id,
            row.lease_id,
            row.response_id,
            row.result_sha256,
            i64::from(row.passed),
            row.disposition,
            row.recorded_at_ms,
        ],
    )?;
    Ok(())
}

fn record_plan_fields_on_tx(
    tx: &Connection,
    host_id: &str,
    plan_id: &str,
    project_id: &str,
    plan_sha: &str,
    estop_epoch: u64,
    allowed_executors: Vec<RemoteLeaseExecutor>,
    allowed_commit_sha: &str,
    owner_device_id: &str,
    owner_key_epoch: u64,
    issued_at_ms: u64,
    expires_at_ms: u64,
    signature_bytes: &[u8],
    now_ms: u64,
) -> Result<RemoteApprovedPlanRow, DbError> {
    let executors: Vec<&str> = allowed_executors.iter().map(|e| e.as_str()).collect();
    let executors_json = serde_json::to_string(&executors)?;
    let signature_hex = encode_lower_hex(signature_bytes);
    if signature_hex.len() != P256_SIG_HEX_LEN {
        return Err(invalid_input(
            "invalid_plan_signature",
            "Invalid plan signature length",
        ));
    }
    let estop_epoch_i = to_i64(estop_epoch, "estopEpoch")?;
    let owner_epoch_i = to_i64(owner_key_epoch, "ownerKeyEpoch")?;
    let issued_i = to_i64(issued_at_ms, "issuedAtMs")?;
    let expires_i = to_i64(expires_at_ms, "expiresAtMs")?;
    let now_i = to_i64(now_ms, "nowMs")?;
    let host = get_host_on_conn(tx, host_id)?
        .ok_or_else(|| not_found("host_not_found", "Host identity not initialized"))?;
    if is_estop_on_conn(tx)? {
        return Err(forbidden(
            "estop_active",
            "Cannot record approved plan while estop is active",
        ));
    }
    let current_estop = current_estop_epoch_u64(tx)?;
    if estop_epoch != current_estop {
        return Err(forbidden(
            "estop_epoch_mismatch",
            format!("Plan estopEpoch {estop_epoch} does not match current {current_estop}"),
        ));
    }
    let _owner_device = verify_owner_device_for_plan_on_conn(
        tx,
        &host,
        owner_device_id,
        owner_key_epoch,
        project_id,
        now_ms,
    )?;
    if let Some(existing) = get_plan_on_conn(tx, host_id, plan_id)? {
        if existing.project_id == project_id
            && existing.plan_sha == plan_sha
            && existing.estop_epoch == estop_epoch
            && existing.allowed_executors == allowed_executors
            && existing.allowed_commit_sha == allowed_commit_sha
            && existing.owner_device_id == owner_device_id
            && existing.owner_key_epoch == owner_key_epoch
            && existing.issued_at_ms == issued_at_ms
            && existing.expires_at_ms == expires_at_ms
            && existing.signature_hex == signature_hex
        {
            return Ok(existing);
        }
        return Err(conflict(
            "plan_id_conflict",
            "Approved plan ID already exists with different contents",
        ));
    }
    tx.execute(
        "INSERT INTO remote_approved_plans(
            host_id, plan_id, project_id, plan_sha, estop_epoch, allowed_executors_json,
            allowed_commit_sha, owner_device_id, owner_key_epoch, issued_at_ms,
            expires_at_ms, signature_hex, status, revoked_at_ms, created_at_ms, updated_at_ms
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'active', NULL, ?13, ?13)",
        params![
            host_id,
            plan_id,
            project_id,
            plan_sha,
            estop_epoch_i,
            executors_json,
            allowed_commit_sha,
            owner_device_id,
            owner_epoch_i,
            issued_i,
            expires_i,
            signature_hex,
            now_i,
        ],
    )?;
    get_plan_on_conn(tx, host_id, plan_id)?
        .ok_or_else(|| not_found("plan_not_found", "Approved plan row missing after insert"))
}

fn record_plan_on_tx(
    tx: &Connection,
    host_id: &str,
    plan: &OwnerApprovedPlan,
    now_ms: u64,
) -> Result<RemoteApprovedPlanRow, DbError> {
    let allowed_executors: Vec<RemoteLeaseExecutor> = plan
        .allowed_executors
        .iter()
        .copied()
        .map(RemoteLeaseExecutor::Mac)
        .collect();
    record_plan_fields_on_tx(
        tx,
        host_id,
        &plan.plan_id,
        &plan.project_id,
        &plan.plan_sha,
        plan.estop_epoch,
        allowed_executors,
        &plan.allowed_commit_sha,
        &plan.owner_device_id,
        plan.owner_key_epoch,
        plan.issued_at_ms,
        plan.expires_at_ms,
        plan.signature.as_slice(),
        now_ms,
    )
}

fn record_cloud_plan_on_tx(
    tx: &Connection,
    host_id: &str,
    plan: &OwnerApprovedCloudPlan,
    now_ms: u64,
) -> Result<RemoteApprovedPlanRow, DbError> {
    let allowed_executors: Vec<RemoteLeaseExecutor> = plan
        .allowed_executors
        .iter()
        .copied()
        .map(RemoteLeaseExecutor::Cloud)
        .collect();
    record_plan_fields_on_tx(
        tx,
        host_id,
        &plan.plan_id,
        &plan.project_id,
        &plan.plan_sha,
        plan.estop_epoch,
        allowed_executors,
        &plan.allowed_commit_sha,
        &plan.owner_device_id,
        plan.owner_key_epoch,
        plan.issued_at_ms,
        plan.expires_at_ms,
        plan.signature.as_slice(),
        now_ms,
    )
}

fn issue_lease_any_on_tx(
    tx: &Connection,
    host_id: &str,
    lease_ref: LeaseAuthorityRef<'_>,
    expected_project_id: &str,
    session_id: &str,
    owned_paths: &[String],
    now_ms: u64,
) -> Result<RemoteWorkLeaseRow, DbError> {
    let (
        lease_id,
        coord_host_id,
        coord_epoch,
        target_node_id,
        request_id,
        platform,
        attempt,
        plan_id,
        plan_sha,
        slice_id,
        executor,
        commit_sha,
        bundle_sha256,
        bundle_max_bytes,
        issued_at_ms,
        expires_at_ms,
        sig_bytes,
    ) = match lease_ref {
        LeaseAuthorityRef::Mac(l) => (
            l.lease_id.as_str(),
            l.coordinator_host_id.as_str(),
            l.coordinator_key_epoch,
            l.target_node_id.as_str(),
            l.request_id.as_str(),
            l.platform.as_str(),
            l.attempt,
            l.plan_id.as_str(),
            l.plan_sha.as_str(),
            l.slice_id.as_str(),
            RemoteLeaseExecutor::Mac(l.executor),
            l.commit_sha.as_str(),
            l.bundle_sha256.as_str(),
            l.bundle_max_bytes,
            l.issued_at_ms,
            l.expires_at_ms,
            l.pm_host_signature.as_slice(),
        ),
        LeaseAuthorityRef::Cloud(l) => (
            l.lease_id.as_str(),
            l.coordinator_host_id.as_str(),
            l.coordinator_key_epoch,
            l.target_node_id.as_str(),
            l.request_id.as_str(),
            l.platform.as_str(),
            l.attempt,
            l.plan_id.as_str(),
            l.plan_sha.as_str(),
            l.slice_id.as_str(),
            RemoteLeaseExecutor::Cloud(l.executor),
            l.commit_sha.as_str(),
            l.bundle_sha256.as_str(),
            l.bundle_max_bytes,
            l.issued_at_ms,
            l.expires_at_ms,
            l.pm_host_signature.as_slice(),
        ),
    };
    let sig_hex = encode_lower_hex(sig_bytes);
    if sig_hex.len() != P256_SIG_HEX_LEN {
        return Err(invalid_input(
            "invalid_lease_signature",
            "Invalid lease signature length",
        ));
    }
    let coord_epoch_i = to_i64(coord_epoch, "coordinatorKeyEpoch")?;
    let bundle_max_i = to_i64(bundle_max_bytes, "bundleMaxBytes")?;
    let issued_i = to_i64(issued_at_ms, "issuedAtMs")?;
    let expires_i = to_i64(expires_at_ms, "expiresAtMs")?;
    let now_i = to_i64(now_ms, "nowMs")?;
    let owned_paths_json = serde_json::to_string(owned_paths)?;
    let (_plan_row, _target_node) = verify_lease_authority_any_on_conn(
        tx,
        host_id,
        lease_ref,
        expected_project_id,
        session_id,
        None,
        now_ms,
    )?;
    if let Some(existing) = get_lease_on_conn(tx, host_id, lease_id)? {
        if existing.coordinator_host_id == coord_host_id
            && existing.coordinator_key_epoch == coord_epoch
            && existing.target_node_id == target_node_id
            && existing.request_id == request_id
            && existing.platform == platform
            && existing.attempt == attempt
            && existing.plan_id == plan_id
            && existing.plan_sha == plan_sha
            && existing.slice_id == slice_id
            && existing.executor == executor
            && existing.commit_sha == commit_sha
            && existing.bundle_sha256 == bundle_sha256
            && existing.bundle_max_bytes == bundle_max_bytes
            && existing.pm_host_signature_hex == sig_hex
            && existing.issued_at_ms == issued_at_ms
            && existing.expires_at_ms == expires_at_ms
            && existing.session_id == session_id
            && existing.owned_paths == owned_paths
        {
            return Ok(existing);
        }
        return Err(conflict(
            "lease_id_conflict",
            "Lease ID already exists with different parameters",
        ));
    }
    let slot_conflict: Option<String> = tx
        .query_row(
            "SELECT state FROM remote_work_leases
             WHERE host_id = ?1 AND request_id = ?2 AND platform = ?3 AND attempt = ?4
               AND state IN ('leased', 'running', 'unknown', 'reported', 'cancelled')
             LIMIT 1",
            params![host_id, request_id, platform, attempt],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(state) = slot_conflict {
        return Err(conflict(
            "lease_slot_unavailable",
            format!(
                "Work slot already has lease in state {state}; automatic re-execution is blocked"
            ),
        ));
    }
    let mut slice_stmt = tx.prepare(
        "SELECT state, attempt, result_passed, stop_requested FROM remote_work_leases
         WHERE host_id = ?1 AND plan_id = ?2 AND slice_id = ?3
           AND state IN ('leased', 'running', 'unknown', 'reported', 'cancelled')",
    )?;
    let prior_slices: Vec<(String, i64, Option<i64>, i64)> = slice_stmt
        .query_map(params![host_id, plan_id, slice_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(slice_stmt);
    if !prior_slices.is_empty() {
        let mut max_prev_attempt = 0i64;
        for (state, prev_attempt, passed, stop_requested) in prior_slices {
            if stop_requested != 0 {
                return Err(conflict(
                    "lease_slice_stopped",
                    "Plan slice was previously stopped; automatic re-execution is blocked",
                ));
            }
            if state != "reported" || passed != Some(0) {
                return Err(conflict(
                    "lease_slice_unavailable",
                    format!(
                        "Plan slice already has lease in state {state}; automatic re-execution is blocked"
                    ),
                ));
            }
            if prev_attempt > max_prev_attempt {
                max_prev_attempt = prev_attempt;
            }
        }
        let expected_attempt = max_prev_attempt
            .checked_add(1)
            .ok_or_else(|| conflict("counter_exhausted", "Attempt counter overflow"))?;
        if attempt != expected_attempt {
            return Err(conflict(
                "lease_attempt_sequence_invalid",
                format!("Retry after failure must use attempt {expected_attempt}, got {attempt}"),
            ));
        }
    }
    tx.execute(
        "INSERT INTO remote_work_leases(
            lease_id, host_id, coordinator_host_id, coordinator_key_epoch, target_node_id,
            request_id, platform, attempt, plan_id, plan_sha, slice_id, executor,
            commit_sha, bundle_sha256, bundle_max_bytes, pm_host_signature_hex, session_id,
            issued_at_ms, expires_at_ms, state, stop_requested, result_response_id,
            result_sha256, result_passed, result_recorded_at_ms, terminal_reason,
            is_af_run_done, owned_paths_json, created_at_ms, updated_at_ms
         ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
            ?18, ?19, 'leased', 0, NULL, NULL, NULL, NULL, NULL, 0, ?20, ?21, ?21
         )",
        params![
            lease_id,
            host_id,
            coord_host_id,
            coord_epoch_i,
            target_node_id,
            request_id,
            platform,
            attempt,
            plan_id,
            plan_sha,
            slice_id,
            executor.as_str(),
            commit_sha,
            bundle_sha256,
            bundle_max_i,
            sig_hex,
            session_id,
            issued_i,
            expires_i,
            owned_paths_json,
            now_i,
        ],
    )?;
    insert_lease_history_on_conn(
        tx,
        LeaseHistoryEntry {
            lease_id,
            host_id,
            from_state: None,
            to_state: "leased",
            reason_code: "lease_issued",
            actor: host_id,
            response_id: None,
            result_sha256: None,
            occurred_at_ms: now_ms,
        },
    )?;
    get_lease_on_conn(tx, host_id, lease_id)?
        .ok_or_else(|| not_found("lease_not_found", "Work lease row missing after insert"))
}

fn issue_lease_on_tx(
    tx: &Connection,
    host_id: &str,
    lease: &WorkerTaskLease,
    expected_project_id: &str,
    session_id: &str,
    now_ms: u64,
) -> Result<RemoteWorkLeaseRow, DbError> {
    issue_lease_any_on_tx(
        tx,
        host_id,
        LeaseAuthorityRef::Mac(lease),
        expected_project_id,
        session_id,
        &[],
        now_ms,
    )
}

fn verify_device_active_row(
    row: &RemoteDevicePermissionRow,
    expected_device_key_epoch: u64,
    expected_permission_epoch: Option<u64>,
    now_ms: u64,
) -> Result<(), DbError> {
    if row.revoked_at_ms.is_some() {
        return Err(forbidden(
            "device_revoked",
            "Remote device has been revoked",
        ));
    }
    if let Some(exp) = row.expires_at_ms
        && now_ms >= exp
    {
        return Err(gone("device_expired", "Remote device approval has expired"));
    }
    if row.device_key_epoch != expected_device_key_epoch {
        return Err(forbidden(
            "device_epoch_mismatch",
            "Remote device key epoch does not match current epoch",
        ));
    }
    if let Some(expected_perm) = expected_permission_epoch
        && row.permission_epoch != expected_perm
    {
        return Err(forbidden(
            "permission_epoch_mismatch",
            "Remote device permission epoch does not match current epoch",
        ));
    }
    Ok(())
}

fn transition_expired_lease_on_conn(
    conn: &Connection,
    lease: &RemoteWorkLeaseRow,
    reason_code: &str,
    actor: &str,
    now_ms: u64,
) -> Result<&'static str, DbError> {
    let now_i = to_i64(now_ms, "nowMs")?;
    if lease.state == "leased" {
        let next_state = if lease.stop_requested {
            "cancelled"
        } else {
            "queued"
        };
        let changed = conn.execute(
            "UPDATE remote_work_leases
             SET state = ?1, terminal_reason = ?2, updated_at_ms = ?3
             WHERE host_id = ?4 AND lease_id = ?5 AND state = 'leased'",
            params![
                next_state,
                reason_code,
                now_i,
                lease.host_id,
                lease.lease_id
            ],
        )?;
        if changed != 1 {
            return Err(conflict("stale_lease", "Lease state changed concurrently"));
        }
        insert_lease_history_on_conn(
            conn,
            LeaseHistoryEntry {
                lease_id: &lease.lease_id,
                host_id: &lease.host_id,
                from_state: Some("leased"),
                to_state: next_state,
                reason_code,
                actor,
                response_id: None,
                result_sha256: None,
                occurred_at_ms: now_ms,
            },
        )?;
        Ok(next_state)
    } else if lease.state == "running" {
        let changed = conn.execute(
            "UPDATE remote_work_leases
             SET state = 'unknown', terminal_reason = ?1, updated_at_ms = ?2
             WHERE host_id = ?3 AND lease_id = ?4 AND state = 'running'",
            params![reason_code, now_i, lease.host_id, lease.lease_id],
        )?;
        if changed != 1 {
            return Err(conflict("stale_lease", "Lease state changed concurrently"));
        }
        insert_lease_history_on_conn(
            conn,
            LeaseHistoryEntry {
                lease_id: &lease.lease_id,
                host_id: &lease.host_id,
                from_state: Some("running"),
                to_state: "unknown",
                reason_code,
                actor,
                response_id: None,
                result_sha256: None,
                occurred_at_ms: now_ms,
            },
        )?;
        let event_type = if reason_code == "device_revoked" {
            REMOTE_EVENT_WORK_LEASE_UNKNOWN
        } else {
            REMOTE_EVENT_WORK_LEASE_EXPIRED
        };
        emit_lease_event_on_conn(conn, lease, event_type, "unknown", reason_code, None, None)?;
        Ok("unknown")
    } else {
        Err(conflict("stale_lease", "Lease is not active"))
    }
}

fn current_estop_epoch_u64(conn: &Connection) -> Result<u64, DbError> {
    let raw = estop_epoch_on_conn(conn)?;
    u64::try_from(raw.max(0))
        .map_err(|_| invalid_input("invalid_estop_epoch", "Invalid estop epoch"))
}

fn validate_optional_host_pubkeys(
    identity: Option<&[u8; REMOTE_P256_PUBKEY_LEN]>,
    noise: Option<&[u8; REMOTE_X25519_KEY_LEN]>,
) -> Result<(Option<String>, Option<String>), DbError> {
    let identity_hex = match identity {
        Some(bytes) => {
            if bytes[0] != 0x04 {
                return Err(invalid_input(
                    "invalid_host_identity_key",
                    "Expected uncompressed P-256 public key",
                ));
            }
            Some(encode_lower_hex(bytes))
        }
        None => None,
    };
    let noise_hex = match noise {
        Some(bytes) => {
            if bytes.iter().all(|&b| b == 0) {
                return Err(invalid_input(
                    "invalid_host_noise_key",
                    "Host noise public key cannot be zero",
                ));
            }
            Some(encode_lower_hex(bytes))
        }
        None => None,
    };
    Ok((identity_hex, noise_hex))
}

impl crate::AccessDb<'_> {
    pub fn ensure_remote_host_identity(
        &self,
        host_id: &str,
        host_key_epoch: u64,
        host_identity_pubkey: Option<&[u8; REMOTE_P256_PUBKEY_LEN]>,
        host_noise_pubkey: Option<&[u8; REMOTE_X25519_KEY_LEN]>,
        now_ms: u64,
    ) -> Result<RemoteHostIdentityRow, DbError> {
        validate_id(host_id, "hostId")?;
        if host_key_epoch < 1 {
            return Err(invalid_input(
                "invalid_host_key_epoch",
                "hostKeyEpoch must be >= 1",
            ));
        }
        let (identity_hex, noise_hex) =
            validate_optional_host_pubkeys(host_identity_pubkey, host_noise_pubkey)?;
        let now_i = to_i64(now_ms, "nowMs")?;
        let epoch_i = to_i64(host_key_epoch, "hostKeyEpoch")?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if let Some(existing) = get_host_on_conn(tx, host_id)? {
                    if existing.host_key_epoch != host_key_epoch {
                        return Err(conflict(
                            "host_key_epoch_mismatch",
                            "Existing host key epoch does not match",
                        ));
                    }
                    if let (Some(stored), Some(incoming)) = (
                        existing.host_identity_pubkey_hex.as_deref(),
                        identity_hex.as_deref(),
                    ) && !ct_eq_hex_64_or_len(stored, incoming)
                    {
                        return Err(conflict(
                            "host_identity_key_mismatch",
                            "Existing host identity public key does not match",
                        ));
                    }
                    if let (Some(stored), Some(incoming)) = (
                        existing.host_noise_pubkey_hex.as_deref(),
                        noise_hex.as_deref(),
                    ) && !ct_eq_hex_64(stored, incoming)
                    {
                        return Err(conflict(
                            "host_noise_key_mismatch",
                            "Existing host noise public key does not match",
                        ));
                    }
                    if (existing.host_identity_pubkey_hex.is_none() && identity_hex.is_some())
                        || (existing.host_noise_pubkey_hex.is_none() && noise_hex.is_some())
                    {
                        tx.execute(
                            "UPDATE remote_host_identity_state
                             SET host_identity_pubkey_hex = COALESCE(host_identity_pubkey_hex, ?1),
                                 host_noise_pubkey_hex = COALESCE(host_noise_pubkey_hex, ?2),
                                 updated_at_ms = ?3
                             WHERE host_id = ?4",
                            params![identity_hex, noise_hex, now_i, host_id],
                        )?;
                    }
                    return get_host_on_conn(tx, host_id)?
                        .ok_or_else(|| not_found("host_not_found", "Host identity row missing"));
                }
                tx.execute(
                    "INSERT INTO remote_host_identity_state(
                        host_id, host_key_epoch, host_identity_pubkey_hex, host_noise_pubkey_hex,
                        revocation_seq, restore_invalidated_at_ms, updated_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, 0, NULL, ?5)",
                    params![host_id, epoch_i, identity_hex, noise_hex, now_i],
                )?;
                get_host_on_conn(tx, host_id)?
                    .ok_or_else(|| not_found("host_not_found", "Host identity row missing"))
            })
        })
    }

    pub fn get_remote_host_identity(
        &self,
        host_id: &str,
    ) -> Result<Option<RemoteHostIdentityRow>, DbError> {
        validate_id(host_id, "hostId")?;
        let conn = self.read_conn()?;
        get_host_on_conn(&conn, host_id)
    }

    pub fn get_remote_estop_epoch(&self) -> Result<u64, DbError> {
        let conn = self.read_conn()?;
        current_estop_epoch_u64(&conn)
    }

    pub fn advance_remote_host_key_epoch(
        &self,
        host_id: &str,
        new_epoch: u64,
        new_identity_pubkey: Option<&[u8; REMOTE_P256_PUBKEY_LEN]>,
        new_noise_pubkey: Option<&[u8; REMOTE_X25519_KEY_LEN]>,
        restore_invalidated: bool,
        now_ms: u64,
    ) -> Result<(RemoteHostIdentityRow, usize), DbError> {
        validate_id(host_id, "hostId")?;
        let (identity_hex, noise_hex) =
            validate_optional_host_pubkeys(new_identity_pubkey, new_noise_pubkey)?;
        let now_i = to_i64(now_ms, "nowMs")?;
        let next_epoch_i = to_i64(new_epoch, "newHostKeyEpoch")?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = get_host_on_conn(tx, host_id)?
                    .ok_or_else(|| not_found("host_not_found", "Host identity not initialized"))?;
                if new_epoch <= existing.host_key_epoch {
                    return Err(conflict(
                        "host_epoch_downgrade",
                        "New host key epoch must be strictly greater than current epoch",
                    ));
                }
                let restore_ts = if restore_invalidated {
                    Some(now_i)
                } else {
                    existing
                        .restore_invalidated_at_ms
                        .map(|v| to_i64(v, "restoreInvalidatedAtMs"))
                        .transpose()?
                };
                tx.execute(
                    "UPDATE remote_host_identity_state
                     SET host_key_epoch = ?1,
                         host_identity_pubkey_hex = COALESCE(?2, host_identity_pubkey_hex),
                         host_noise_pubkey_hex = COALESCE(?3, host_noise_pubkey_hex),
                         restore_invalidated_at_ms = ?4,
                         updated_at_ms = ?5
                     WHERE host_id = ?6",
                    params![next_epoch_i, identity_hex, noise_hex, restore_ts, now_i, host_id],
                )?;
                let invalidated = tx.execute(
                    "UPDATE remote_resumption_tickets
                     SET state = 'revoked', revoked_at_ms = COALESCE(revoked_at_ms, ?1), updated_at_ms = ?1
                     WHERE host_id = ?2 AND state = 'issued'",
                    params![now_i, host_id],
                )?;
                let mut stmt = tx.prepare(&format!(
                    "{LEASE_SELECT} WHERE host_id = ?1 AND state IN ('leased', 'running')"
                ))?;
                let active_leases: Vec<RemoteWorkLeaseRow> = stmt
                    .query_map([host_id], |r| Ok(map_lease_row(r)))?
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let lease_reason = if restore_invalidated {
                    "host_restored"
                } else {
                    "host_key_rotated"
                };
                for lease in active_leases {
                    invalidate_active_lease_on_conn(tx, &lease, lease_reason, host_id, now_ms)?;
                }
                let row = get_host_on_conn(tx, host_id)?
                    .ok_or_else(|| not_found("host_not_found", "Host identity row missing"))?;
                Ok((row, invalidated))
            })
        })
    }

    pub fn upsert_approved_remote_device(
        &self,
        host_id: &str,
        record: &ApprovedDeviceRecord,
        now_ms: u64,
    ) -> Result<RemoteDevicePermissionRow, DbError> {
        validate_id(host_id, "hostId")?;
        let protection_str = key_protection_level_str(record.key_protection_level)?;
        record
            .validate()
            .map_err(|err| invalid_input("invalid_device_record", err.to_string()))?;
        validate_scope(
            &record.permission_scope,
            record.key_protection_level,
            record.can_approve_enrollments,
        )?;
        let normalized_projects = validate_project_ids(&record.allowed_project_ids)?;
        let projects_json = serde_json::to_string(&normalized_projects)?;
        let identity_hex = encode_lower_hex(record.device_identity_pubkey.as_bytes());
        let noise_hex = encode_lower_hex(record.device_noise_pubkey.as_bytes());
        let now_i = to_i64(now_ms, "nowMs")?;
        let epoch_i = to_i64(record.device_key_epoch, "deviceKeyEpoch")?;
        let approved_i = to_i64(record.approved_at_ms, "approvedAtMs")?;
        let expires_i = record
            .expires_at_ms
            .map(|v| to_i64(v, "expiresAtMs"))
            .transpose()?;
        let revoked_i = record
            .revoked_at_ms
            .map(|v| to_i64(v, "revokedAtMs"))
            .transpose()?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let host = get_host_on_conn(tx, host_id)?
                    .ok_or_else(|| not_found("host_not_found", "Host identity not initialized"))?;
                if let Some(host_pub) = host.host_identity_pubkey_hex.as_deref()
                    && ct_eq_hex_64_or_len(host_pub, &identity_hex)
                {
                    return Err(forbidden(
                        "device_equals_host_forbidden",
                        "Remote device identity public key cannot match host identity key",
                    ));
                }
                if let Some(existing) = get_device_on_conn(tx, host_id, &record.device_id)? {
                    if existing.device_key_epoch == record.device_key_epoch
                        && ct_eq_hex_64_or_len(&existing.device_identity_pubkey_hex, &identity_hex)
                        && ct_eq_hex_64(&existing.device_noise_pubkey_hex, &noise_hex)
                        && existing.key_protection_level == protection_str
                        && existing.permission_scope == record.permission_scope
                        && existing.can_approve_enrollments == record.can_approve_enrollments
                        && existing.allowed_project_ids == normalized_projects
                        && existing.project_scope_restricted == record.project_scope_restricted
                        && existing.expires_at_ms == record.expires_at_ms
                        && existing.revoked_at_ms == record.revoked_at_ms
                    {
                        return Ok(existing);
                    }
                    return Err(conflict(
                        "device_already_registered",
                        "Remote device already exists with different binding or epoch",
                    ));
                }
                if record.revoked_at_ms.is_none()
                    && let Some(exp) = record.expires_at_ms
                    && now_ms >= exp
                {
                    return Err(gone("device_expired", "Cannot approve an already expired device"));
                }
                let duplicate_identity: Option<String> = tx
                    .query_row(
                        "SELECT device_id FROM remote_device_permissions
                         WHERE host_id = ?1 AND device_identity_pubkey_hex = ?2 LIMIT 1",
                        params![host_id, identity_hex],
                        |r| r.get(0),
                    )
                    .optional()?;
                if duplicate_identity.is_some() {
                    return Err(conflict(
                        "duplicate_identity_key",
                        "Device identity public key is already registered",
                    ));
                }
                let duplicate_noise: Option<String> = tx
                    .query_row(
                        "SELECT device_id FROM remote_device_permissions
                         WHERE host_id = ?1 AND device_noise_pubkey_hex = ?2 LIMIT 1",
                        params![host_id, noise_hex],
                        |r| r.get(0),
                    )
                    .optional()?;
                if duplicate_noise.is_some() {
                    return Err(conflict(
                        "duplicate_noise_key",
                        "Device noise public key is already registered",
                    ));
                }
                tx.execute(
                    "INSERT INTO remote_device_permissions(
                        host_id, device_id, device_key_epoch, permission_epoch,
                        device_identity_pubkey_hex, device_noise_pubkey_hex, key_protection_level,
                        permission_scope, can_approve_enrollments, allowed_project_ids_json,
                        project_scope_restricted, approved_by, approved_at_ms, expires_at_ms,
                        revoked_at_ms, updated_at_ms
                     ) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                    params![
                        host_id,
                        record.device_id,
                        epoch_i,
                        identity_hex,
                        noise_hex,
                        protection_str,
                        record.permission_scope,
                        i64::from(record.can_approve_enrollments),
                        projects_json,
                        i64::from(record.project_scope_restricted),
                        record.approved_by,
                        approved_i,
                        expires_i,
                        revoked_i,
                        now_i,
                    ],
                )?;
                let event_kind = if record.revoked_at_ms.is_some() {
                    "revoked"
                } else {
                    "approved"
                };
                insert_device_history_on_conn(
                    tx,
                    DeviceHistoryEntry {
                        host_id,
                        device_id: &record.device_id,
                        event_kind,
                        device_key_epoch: record.device_key_epoch,
                        permission_epoch: 1,
                        revocation_seq: None,
                        permission_scope: &record.permission_scope,
                        allowed_project_ids_json: &projects_json,
                        project_scope_restricted: record.project_scope_restricted,
                        actor: &record.approved_by,
                        occurred_at_ms: now_ms,
                    },
                )?;
                get_device_on_conn(tx, host_id, &record.device_id)?
                    .ok_or_else(|| not_found("device_not_found", "Device row missing after insert"))
            })
        })
    }

    pub fn update_remote_device_permissions(
        &self,
        input: UpdateRemoteDevicePermissionsInput<'_>,
    ) -> Result<(RemoteDevicePermissionRow, usize), DbError> {
        validate_id(input.host_id, "hostId")?;
        validate_id(input.device_id, "deviceId")?;
        validate_id(input.actor, "actor")?;
        let normalized_projects = validate_project_ids(input.allowed_project_ids)?;
        let projects_json = serde_json::to_string(&normalized_projects)?;
        let now_i = to_i64(input.now_ms, "nowMs")?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = get_device_on_conn(tx, input.host_id, input.device_id)?
                    .ok_or_else(|| not_found("device_not_found", "Remote device not found"))?;
                verify_device_active_row(&existing, existing.device_key_epoch, None, input.now_ms)?;
                let protection = parse_key_protection_level(&existing.key_protection_level)?;
                validate_scope(
                    input.permission_scope,
                    protection,
                    input.can_approve_enrollments,
                )?;
                let next_perm_epoch = existing
                    .permission_epoch
                    .checked_add(1)
                    .ok_or_else(|| conflict("counter_exhausted", "Permission epoch overflow"))?;
                let next_perm_i = to_i64(next_perm_epoch, "permissionEpoch")?;
                tx.execute(
                    "UPDATE remote_device_permissions
                     SET permission_epoch = ?1,
                         permission_scope = ?2,
                         allowed_project_ids_json = ?3,
                         project_scope_restricted = ?4,
                         can_approve_enrollments = ?5,
                         updated_at_ms = ?6
                     WHERE host_id = ?7 AND device_id = ?8",
                    params![
                        next_perm_i,
                        input.permission_scope,
                        projects_json,
                        i64::from(input.project_scope_restricted),
                        i64::from(input.can_approve_enrollments),
                        now_i,
                        input.host_id,
                        input.device_id,
                    ],
                )?;
                let invalidated = revoke_device_tickets_on_conn(
                    tx,
                    input.host_id,
                    input.device_id,
                    input.now_ms,
                )?;
                let event_kind = if existing.permission_scope == input.permission_scope
                    && existing.allowed_project_ids == normalized_projects
                    && existing.project_scope_restricted == input.project_scope_restricted
                    && existing.can_approve_enrollments != input.can_approve_enrollments
                {
                    "enrollment_authority_changed"
                } else {
                    "scope_updated"
                };
                insert_device_history_on_conn(
                    tx,
                    DeviceHistoryEntry {
                        host_id: input.host_id,
                        device_id: input.device_id,
                        event_kind,
                        device_key_epoch: existing.device_key_epoch,
                        permission_epoch: next_perm_epoch,
                        revocation_seq: None,
                        permission_scope: input.permission_scope,
                        allowed_project_ids_json: &projects_json,
                        project_scope_restricted: input.project_scope_restricted,
                        actor: input.actor,
                        occurred_at_ms: input.now_ms,
                    },
                )?;
                let mut stmt = tx.prepare(&format!(
                    "{LEASE_SELECT} WHERE host_id = ?1 AND state IN ('leased', 'running')"
                ))?;
                let active_leases: Vec<RemoteWorkLeaseRow> = stmt
                    .query_map([input.host_id], |r| Ok(map_lease_row(r)))?
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                for lease in active_leases {
                    let Some(plan_row) = get_plan_on_conn(tx, input.host_id, &lease.plan_id)?
                    else {
                        invalidate_active_lease_on_conn(
                            tx,
                            &lease,
                            "plan_revoked",
                            input.actor,
                            input.now_ms,
                        )?;
                        continue;
                    };
                    let target_affected = lease.target_node_id == input.device_id
                        && (validate_lease_executor_allowed_for_scope(
                            input.permission_scope,
                            lease.executor,
                        )
                        .is_err()
                            || (input.project_scope_restricted
                                && !normalized_projects
                                    .iter()
                                    .any(|p| p == &plan_row.project_id)));
                    let owner_affected = plan_row.owner_device_id == input.device_id
                        && (!is_owner_approval_scope(input.permission_scope)
                            || (input.project_scope_restricted
                                && !normalized_projects
                                    .iter()
                                    .any(|p| p == &plan_row.project_id)));
                    if target_affected || owner_affected {
                        invalidate_active_lease_on_conn(
                            tx,
                            &lease,
                            "permissions_changed",
                            input.actor,
                            input.now_ms,
                        )?;
                    }
                }
                let updated =
                    get_device_on_conn(tx, input.host_id, input.device_id)?.ok_or_else(|| {
                        not_found("device_not_found", "Device row missing after update")
                    })?;
                Ok((updated, invalidated))
            })
        })
    }

    pub fn revoke_remote_device(
        &self,
        host_id: &str,
        device_id: &str,
        actor: &str,
        revoked_at_ms: u64,
    ) -> Result<RemoteDeviceRevocationReport, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(device_id, "deviceId")?;
        validate_id(actor, "actor")?;
        let now_i = to_i64(revoked_at_ms, "revokedAtMs")?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let host = get_host_on_conn(tx, host_id)?
                    .ok_or_else(|| not_found("host_not_found", "Host identity not initialized"))?;
                let existing = get_device_on_conn(tx, host_id, device_id)?
                    .ok_or_else(|| not_found("device_not_found", "Remote device not found"))?;
                if let Some(prev_revoked_at) = existing.revoked_at_ms {
                    return Ok(RemoteDeviceRevocationReport {
                        device_id: device_id.to_owned(),
                        new_device_key_epoch: existing.device_key_epoch,
                        revocation_seq: host.revocation_seq,
                        revoked_at_ms: prev_revoked_at,
                        invalidated_tickets: 0,
                        requeued_leases: 0,
                        unknown_leases: 0,
                    });
                }
                let next_device_epoch = existing
                    .device_key_epoch
                    .checked_add(1)
                    .ok_or_else(|| conflict("counter_exhausted", "Device key epoch overflow"))?;
                let next_revocation_seq = host
                    .revocation_seq
                    .checked_add(1)
                    .ok_or_else(|| conflict("counter_exhausted", "Revocation sequence overflow"))?;
                let effective_revoked_at = revoked_at_ms;
                let revoked_i = to_i64(effective_revoked_at, "revokedAtMs")?;
                let next_epoch_i = to_i64(next_device_epoch, "deviceKeyEpoch")?;
                let next_seq_i = to_i64(next_revocation_seq, "revocationSeq")?;
                tx.execute(
                    "UPDATE remote_host_identity_state
                     SET revocation_seq = ?1, updated_at_ms = ?2
                     WHERE host_id = ?3",
                    params![next_seq_i, now_i, host_id],
                )?;
                tx.execute(
                    "UPDATE remote_device_permissions
                     SET device_key_epoch = ?1,
                         can_approve_enrollments = 0,
                         revoked_at_ms = ?2,
                         updated_at_ms = ?3
                     WHERE host_id = ?4 AND device_id = ?5",
                    params![next_epoch_i, revoked_i, now_i, host_id, device_id],
                )?;
                let invalidated_tickets =
                    revoke_device_tickets_on_conn(tx, host_id, device_id, revoked_at_ms)?;
                let projects_json = serde_json::to_string(&existing.allowed_project_ids)?;
                insert_device_history_on_conn(
                    tx,
                    DeviceHistoryEntry {
                        host_id,
                        device_id,
                        event_kind: "revoked",
                        device_key_epoch: next_device_epoch,
                        permission_epoch: existing.permission_epoch,
                        revocation_seq: Some(next_revocation_seq),
                        permission_scope: &existing.permission_scope,
                        allowed_project_ids_json: &projects_json,
                        project_scope_restricted: existing.project_scope_restricted,
                        actor,
                        occurred_at_ms: effective_revoked_at,
                    },
                )?;
                let mut stmt = tx.prepare(&format!(
                    "{LEASE_SELECT}
                     WHERE host_id = ?1
                       AND state IN ('leased', 'running')
                       AND (
                           target_node_id = ?2
                           OR plan_id IN (
                               SELECT plan_id FROM remote_approved_plans
                               WHERE host_id = ?1 AND owner_device_id = ?2
                           )
                       )"
                ))?;
                let active_leases: Vec<RemoteWorkLeaseRow> = stmt
                    .query_map(params![host_id, device_id], |r| Ok(map_lease_row(r)))?
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let mut requeued_leases = 0usize;
                let mut unknown_leases = 0usize;
                for lease in active_leases {
                    let reason = if lease.target_node_id == device_id {
                        "device_revoked"
                    } else {
                        "owner_device_revoked"
                    };
                    match invalidate_active_lease_on_conn(tx, &lease, reason, actor, revoked_at_ms)?
                    {
                        "cancelled" => requeued_leases = requeued_leases.saturating_add(1),
                        "unknown" => unknown_leases = unknown_leases.saturating_add(1),
                        _ => {}
                    }
                }
                Ok(RemoteDeviceRevocationReport {
                    device_id: device_id.to_owned(),
                    new_device_key_epoch: next_device_epoch,
                    revocation_seq: next_revocation_seq,
                    revoked_at_ms: effective_revoked_at,
                    invalidated_tickets,
                    requeued_leases,
                    unknown_leases,
                })
            })
        })
    }

    pub fn get_remote_device_permission(
        &self,
        host_id: &str,
        device_id: &str,
    ) -> Result<Option<RemoteDevicePermissionRow>, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(device_id, "deviceId")?;
        let conn = self.read_conn()?;
        get_device_on_conn(&conn, host_id, device_id)
    }

    pub fn list_remote_device_permissions(
        &self,
        host_id: &str,
    ) -> Result<Vec<RemoteDevicePermissionRow>, DbError> {
        validate_id(host_id, "hostId")?;
        let conn = self.read_conn()?;
        let mut stmt = conn.prepare(&format!(
            "{DEVICE_SELECT} WHERE host_id = ?1 ORDER BY device_id ASC"
        ))?;
        let rows = stmt
            .query_map([host_id], map_device_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_remote_device_permission_history(
        &self,
        host_id: &str,
        device_id: &str,
    ) -> Result<Vec<RemoteDevicePermissionHistoryRow>, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(device_id, "deviceId")?;
        let conn = self.read_conn()?;
        let mut stmt = conn.prepare(
            "SELECT history_id, host_id, device_id, event_kind, device_key_epoch, permission_epoch,
                    revocation_seq, permission_scope, allowed_project_ids_json, project_scope_restricted,
                    actor, occurred_at_ms
             FROM remote_device_permission_history
             WHERE host_id = ?1 AND device_id = ?2
             ORDER BY history_id ASC",
        )?;
        let rows = stmt
            .query_map(params![host_id, device_id], map_device_history_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn verify_remote_device_active(
        &self,
        host_id: &str,
        device_id: &str,
        device_key_epoch: u64,
        permission_epoch: Option<u64>,
        now_ms: u64,
    ) -> Result<RemoteDevicePermissionRow, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(device_id, "deviceId")?;
        let conn = self.read_conn()?;
        let row = get_device_on_conn(&conn, host_id, device_id)?
            .ok_or_else(|| not_found("device_not_found", "Remote device not found"))?;
        verify_device_active_row(&row, device_key_epoch, permission_epoch, now_ms)?;
        Ok(row)
    }

    pub fn record_remote_resumption_ticket_issued(
        &self,
        input: RecordRemoteResumptionTicketInput<'_>,
    ) -> Result<RemoteResumptionTicketRow, DbError> {
        validate_id(input.host_id, "hostId")?;
        validate_id(input.device_id, "deviceId")?;
        if input.expires_at_ms <= input.issued_at_ms {
            return Err(invalid_input(
                "invalid_ticket_window",
                "Ticket expiresAtMs must exceed issuedAtMs",
            ));
        }
        if input.expires_at_ms.saturating_sub(input.issued_at_ms) > MAX_TICKET_TTL_MS {
            return Err(invalid_input(
                "ticket_ttl_exceeded",
                "Resumption ticket TTL exceeds 60 seconds",
            ));
        }
        let hash = ticket_id_sha256_hex(input.ticket_id);
        let role_str = remote_role_str(input.role);
        let host_epoch_i = to_i64(input.host_key_epoch, "hostKeyEpoch")?;
        let dev_epoch_i = to_i64(input.device_key_epoch, "deviceKeyEpoch")?;
        let perm_epoch_i = to_i64(input.permission_epoch, "permissionEpoch")?;
        let issued_i = to_i64(input.issued_at_ms, "issuedAtMs")?;
        let expires_i = to_i64(input.expires_at_ms, "expiresAtMs")?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let host = get_host_on_conn(tx, input.host_id)?
                    .ok_or_else(|| not_found("host_not_found", "Host identity not initialized"))?;
                if host.host_key_epoch != input.host_key_epoch {
                    return Err(forbidden(
                        "host_key_epoch_mismatch",
                        "Ticket hostKeyEpoch does not match current host epoch",
                    ));
                }
                let device = get_device_on_conn(tx, input.host_id, input.device_id)?
                    .ok_or_else(|| not_found("device_not_found", "Remote device not found"))?;
                verify_device_active_row(
                    &device,
                    input.device_key_epoch,
                    Some(input.permission_epoch),
                    input.issued_at_ms,
                )?;
                let existing: Option<RemoteResumptionTicketRow> = tx
                    .query_row(
                        &format!(
                            "{TICKET_SELECT} WHERE host_id = ?1 AND ticket_id_sha256 = ?2 LIMIT 1"
                        ),
                        params![input.host_id, hash],
                        map_ticket_row,
                    )
                    .optional()?;
                if let Some(row) = existing {
                    return Err(conflict(
                        "ticket_id_exists",
                        format!(
                            "Resumption ticket hash already exists in state {}",
                            row.state
                        ),
                    ));
                }
                tx.execute(
                    "INSERT INTO remote_resumption_tickets(
                        host_id, ticket_id_sha256, host_key_epoch, device_id, device_key_epoch,
                        permission_epoch, role, issued_at_ms, expires_at_ms, state,
                        consumed_at_ms, revoked_at_ms, updated_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'issued', NULL, NULL, ?8)",
                    params![
                        input.host_id,
                        hash,
                        host_epoch_i,
                        input.device_id,
                        dev_epoch_i,
                        perm_epoch_i,
                        role_str,
                        issued_i,
                        expires_i,
                    ],
                )?;
                tx.query_row(
                    &format!(
                        "{TICKET_SELECT} WHERE host_id = ?1 AND ticket_id_sha256 = ?2 LIMIT 1"
                    ),
                    params![input.host_id, hash],
                    map_ticket_row,
                )
                .map_err(DbError::from)
            })
        })
    }

    pub fn consume_remote_resumption_ticket(
        &self,
        input: ConsumeRemoteResumptionTicketInput<'_>,
    ) -> Result<RemoteResumptionTicketRow, DbError> {
        validate_id(input.host_id, "hostId")?;
        validate_id(input.device_id, "deviceId")?;
        let hash = ticket_id_sha256_hex(input.ticket_id);
        let role_str = remote_role_str(input.role);
        let now_i = to_i64(input.now_ms, "nowMs")?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let host = get_host_on_conn(tx, input.host_id)?
                    .ok_or_else(|| not_found("host_not_found", "Host identity not initialized"))?;
                if host.host_key_epoch != input.host_key_epoch {
                    return Err(forbidden(
                        "host_key_epoch_mismatch",
                        "Ticket hostKeyEpoch does not match current host epoch",
                    ));
                }
                let device = get_device_on_conn(tx, input.host_id, input.device_id)?
                    .ok_or_else(|| not_found("device_not_found", "Remote device not found"))?;
                verify_device_active_row(
                    &device,
                    input.device_key_epoch,
                    Some(input.permission_epoch),
                    input.now_ms,
                )?;
                let ticket: RemoteResumptionTicketRow = tx
                    .query_row(
                        &format!(
                            "{TICKET_SELECT} WHERE host_id = ?1 AND ticket_id_sha256 = ?2 LIMIT 1"
                        ),
                        params![input.host_id, hash],
                        map_ticket_row,
                    )
                    .optional()?
                    .ok_or_else(|| {
                        not_found("ticket_not_found", "Resumption ticket not registered")
                    })?;
                if ticket.device_id != input.device_id {
                    return Err(forbidden(
                        "ticket_binding_mismatch",
                        "Resumption ticket binding does not match request",
                    ));
                }
                match ticket.state.as_str() {
                    "consumed" => {
                        return Err(conflict(
                            "ticket_replayed",
                            "Resumption ticket has already been consumed",
                        ));
                    }
                    "revoked" => {
                        return Err(forbidden(
                            "ticket_revoked",
                            "Resumption ticket has been revoked",
                        ));
                    }
                    "issued" => {}
                    _ => {
                        return Err(invalid_input(
                            "invalid_ticket_state",
                            "Invalid ticket state",
                        ));
                    }
                }
                if ticket.host_key_epoch != input.host_key_epoch
                    || ticket.device_key_epoch != input.device_key_epoch
                    || ticket.permission_epoch != input.permission_epoch
                    || ticket.role != role_str
                {
                    return Err(forbidden(
                        "ticket_binding_mismatch",
                        "Resumption ticket binding does not match request",
                    ));
                }
                if input.now_ms < ticket.issued_at_ms {
                    return Err(invalid_input(
                        "ticket_not_yet_valid",
                        "Resumption ticket is not yet valid",
                    ));
                }
                if input.now_ms >= ticket.expires_at_ms {
                    return Err(gone("ticket_expired", "Resumption ticket has expired"));
                }
                let changed = tx.execute(
                    "UPDATE remote_resumption_tickets
                     SET state = 'consumed', consumed_at_ms = ?1, updated_at_ms = ?1
                     WHERE host_id = ?2 AND ticket_id_sha256 = ?3 AND state = 'issued'",
                    params![now_i, input.host_id, hash],
                )?;
                if changed != 1 {
                    return Err(conflict(
                        "ticket_replayed",
                        "Resumption ticket was consumed concurrently",
                    ));
                }
                tx.query_row(
                    &format!(
                        "{TICKET_SELECT} WHERE host_id = ?1 AND ticket_id_sha256 = ?2 LIMIT 1"
                    ),
                    params![input.host_id, hash],
                    map_ticket_row,
                )
                .map_err(DbError::from)
            })
        })
    }

    pub fn get_remote_resumption_ticket(
        &self,
        host_id: &str,
        ticket_id: &[u8; REMOTE_TICKET_ID_LEN],
    ) -> Result<Option<RemoteResumptionTicketRow>, DbError> {
        validate_id(host_id, "hostId")?;
        let hash = ticket_id_sha256_hex(ticket_id);
        let conn = self.read_conn()?;
        conn.query_row(
            &format!("{TICKET_SELECT} WHERE host_id = ?1 AND ticket_id_sha256 = ?2 LIMIT 1"),
            params![host_id, hash],
            map_ticket_row,
        )
        .optional()
        .map_err(DbError::from)
    }

    pub fn list_revoked_remote_resumption_ticket_hashes(
        &self,
        host_id: &str,
        now_ms: u64,
    ) -> Result<Vec<(String, u64)>, DbError> {
        validate_id(host_id, "hostId")?;
        let now_i = to_i64(now_ms, "nowMs")?;
        let conn = self.read_conn()?;
        let mut stmt = conn.prepare(
            "SELECT ticket_id_sha256, expires_at_ms
             FROM remote_resumption_tickets
             WHERE host_id = ?1 AND state IN ('consumed', 'revoked') AND expires_at_ms > ?2
             ORDER BY expires_at_ms ASC",
        )?;
        let rows = stmt
            .query_map(params![host_id, now_i], |r| {
                Ok((r.get::<_, String>(0)?, from_i64(r.get(1)?)))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn record_remote_approved_plan(
        &self,
        host_id: &str,
        plan: &OwnerApprovedPlan,
        now_ms: u64,
    ) -> Result<RemoteApprovedPlanRow, DbError> {
        validate_id(host_id, "hostId")?;
        plan.validate(now_ms).map_err(map_hybrid_err)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| record_plan_on_tx(tx, host_id, plan, now_ms))
        })
    }

    pub fn record_remote_approved_plan_and_issue_lease_with_paths(
        &self,
        host_id: &str,
        plan: &OwnerApprovedPlan,
        lease: &WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<(RemoteApprovedPlanRow, RemoteWorkLeaseRow), DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(expected_project_id, "projectId")?;
        validate_id(session_id, "sessionId")?;
        plan.validate(now_ms).map_err(map_hybrid_err)?;
        lease.validate(now_ms).map_err(map_hybrid_err)?;
        if lease.coordinator_host_id != host_id {
            return Err(forbidden(
                "coordinator_host_mismatch",
                "Lease coordinatorHostId does not match canonical hostId",
            ));
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let plan_row = record_plan_on_tx(tx, host_id, plan, now_ms)?;
                let lease_row = issue_lease_any_on_tx(
                    tx,
                    host_id,
                    LeaseAuthorityRef::Mac(lease),
                    expected_project_id,
                    session_id,
                    owned_paths,
                    now_ms,
                )?;
                Ok((plan_row, lease_row))
            })
        })
    }

    pub fn issue_remote_work_lease_with_paths(
        &self,
        host_id: &str,
        lease: &WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<RemoteWorkLeaseRow, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(expected_project_id, "projectId")?;
        validate_id(session_id, "sessionId")?;
        lease.validate(now_ms).map_err(map_hybrid_err)?;
        if lease.coordinator_host_id != host_id {
            return Err(forbidden(
                "coordinator_host_mismatch",
                "Lease coordinatorHostId does not match canonical hostId",
            ));
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                issue_lease_any_on_tx(
                    tx,
                    host_id,
                    LeaseAuthorityRef::Mac(lease),
                    expected_project_id,
                    session_id,
                    owned_paths,
                    now_ms,
                )
            })
        })
    }

    pub fn record_remote_approved_cloud_plan(
        &self,
        host_id: &str,
        plan: &OwnerApprovedCloudPlan,
        now_ms: u64,
    ) -> Result<RemoteApprovedPlanRow, DbError> {
        validate_id(host_id, "hostId")?;
        plan.validate(now_ms).map_err(map_hybrid_err)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                record_cloud_plan_on_tx(tx, host_id, plan, now_ms)
            })
        })
    }

    pub fn record_remote_approved_cloud_plan_and_issue_lease(
        &self,
        host_id: &str,
        plan: &OwnerApprovedCloudPlan,
        lease: &CloudWebTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<(RemoteApprovedPlanRow, RemoteWorkLeaseRow), DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(expected_project_id, "projectId")?;
        validate_id(session_id, "sessionId")?;
        plan.validate(now_ms).map_err(map_hybrid_err)?;
        lease.validate(now_ms).map_err(map_hybrid_err)?;
        if lease.coordinator_host_id != host_id {
            return Err(forbidden(
                "coordinator_host_mismatch",
                "Lease coordinatorHostId does not match canonical hostId",
            ));
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let plan_row = record_cloud_plan_on_tx(tx, host_id, plan, now_ms)?;
                let lease_row = issue_lease_any_on_tx(
                    tx,
                    host_id,
                    LeaseAuthorityRef::Cloud(lease),
                    expected_project_id,
                    session_id,
                    owned_paths,
                    now_ms,
                )?;
                Ok((plan_row, lease_row))
            })
        })
    }

    pub fn issue_remote_cloud_work_lease(
        &self,
        host_id: &str,
        lease: &CloudWebTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<RemoteWorkLeaseRow, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(expected_project_id, "projectId")?;
        validate_id(session_id, "sessionId")?;
        lease.validate(now_ms).map_err(map_hybrid_err)?;
        if lease.coordinator_host_id != host_id {
            return Err(forbidden(
                "coordinator_host_mismatch",
                "Lease coordinatorHostId does not match canonical hostId",
            ));
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                issue_lease_any_on_tx(
                    tx,
                    host_id,
                    LeaseAuthorityRef::Cloud(lease),
                    expected_project_id,
                    session_id,
                    owned_paths,
                    now_ms,
                )
            })
        })
    }

    pub fn record_remote_work_lease_evidence(
        &self,
        input: RecordRemoteWorkLeaseEvidenceInput<'_>,
    ) -> Result<RemoteWorkLeaseEvidenceRow, DbError> {
        let recorded_at_ms = input.recorded_at_ms;
        self.record_remote_work_lease_evidence_with_clock(input, || recorded_at_ms)
    }

    pub fn record_remote_work_lease_evidence_with_clock(
        &self,
        input: RecordRemoteWorkLeaseEvidenceInput<'_>,
        now_fn: impl FnOnce() -> u64,
    ) -> Result<RemoteWorkLeaseEvidenceRow, DbError> {
        validate_id(input.host_id, "hostId")?;
        validate_id(input.lease_id, "leaseId")?;
        validate_id(input.upload_id, "uploadId")?;
        validate_id(input.node_id, "nodeId")?;
        validate_sha256_lower(input.file_sha256, "fileSha256")?;
        validate_sha256_lower(input.bundle_sha256, "bundleSha256")?;
        let file_bytes_i = to_i64(input.file_bytes, "fileBytes")?;
        let chunk_count_i = i64::from(input.chunk_count);
        let outcome: Result<RemoteWorkLeaseEvidenceRow, DbError> = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let now_ms = now_fn();
                let now_i = to_i64(now_ms, "nowMs")?;
                let device = get_device_on_conn(tx, input.host_id, input.node_id)?
                    .ok_or_else(|| not_found("device_not_found", "Worker node not found"))?;
                if device.revoked_at_ms.is_some() {
                    return Err(forbidden(
                        "device_revoked",
                        "Remote device has been revoked",
                    ));
                }
                if device.device_key_epoch != input.node_key_epoch {
                    return Err(forbidden(
                        "device_epoch_mismatch",
                        "Remote device key epoch does not match current epoch",
                    ));
                }
                let lease = get_lease_on_conn(tx, input.host_id, input.lease_id)?
                    .ok_or_else(|| not_found("lease_not_found", "Work lease not found"))?;
                if lease.target_node_id != input.node_id {
                    return Err(forbidden(
                        "lease_node_mismatch",
                        "Work lease is assigned to a different node",
                    ));
                }
                if lease.commit_sha != input.commit_sha {
                    return Err(forbidden(
                        "commit_sha_mismatch",
                        "Evidence commitSha does not match approved lease commitSha",
                    ));
                }
                if lease.bundle_sha256 != input.bundle_sha256 {
                    return Err(forbidden(
                        "bundle_sha_mismatch",
                        "Evidence bundleSha256 does not match approved lease bundleSha256",
                    ));
                }
                if !matches!(lease.state.as_str(), "leased" | "running") {
                    return Err(conflict(
                        "stale_lease",
                        format!("Cannot record evidence for lease in state {}", lease.state),
                    ));
                }
                if device.expires_at_ms.is_some_and(|exp| now_ms >= exp) {
                    let _ = invalidate_active_lease_on_conn(
                        tx,
                        &lease,
                        "device_expired",
                        input.node_id,
                        now_ms,
                    )?;
                    return Ok(Err(gone(
                        "device_expired",
                        "Remote device approval has expired",
                    )));
                }
                if lease.stop_requested {
                    let _ = invalidate_active_lease_on_conn(
                        tx,
                        &lease,
                        "stop_requested",
                        input.node_id,
                        now_ms,
                    )?;
                    return Ok(Err(conflict(
                        "stop_requested",
                        "Evidence rejected because stop was requested for this lease",
                    )));
                }
                if now_ms >= lease.expires_at_ms {
                    let _ = transition_expired_lease_on_conn(
                        tx,
                        &lease,
                        "lease_expired",
                        input.node_id,
                        now_ms,
                    )?;
                    return Ok(Err(conflict(
                        "lease_expired",
                        "Work lease expired before evidence upload",
                    )));
                }
                let plan_row = get_plan_on_conn(tx, input.host_id, &lease.plan_id)?
                    .ok_or_else(|| not_found("plan_not_found", "Approved plan not found"))?;
                if let Err(err) = verify_row_lease_authority_on_conn(
                    tx,
                    input.host_id,
                    &lease,
                    &plan_row.project_id,
                    &lease.session_id,
                    Some(input.node_key_epoch),
                    now_ms,
                ) {
                    let _ = invalidate_active_lease_on_conn(
                        tx,
                        &lease,
                        "authority_revoked",
                        input.node_id,
                        now_ms,
                    )?;
                    return Ok(Err(err));
                }
                if let Some(prev) = tx
                    .query_row(
                        "SELECT host_id, lease_id, upload_id, coordinator_host_id, auth_session_id,
                                node_id, artifact_rel_path, file_bytes, file_sha256, chunk_count,
                                commit_sha, bundle_sha256, recorded_at_ms
                         FROM remote_work_lease_evidence
                         WHERE host_id = ?1 AND lease_id = ?2 AND upload_id = ?3 LIMIT 1",
                        params![input.host_id, input.lease_id, input.upload_id],
                        map_lease_evidence_row,
                    )
                    .optional()?
                {
                    if prev.file_sha256 == input.file_sha256
                        && prev.artifact_rel_path == input.artifact_rel_path
                        && prev.file_bytes == input.file_bytes
                        && prev.node_id == input.node_id
                    {
                        return Ok(Ok(prev));
                    }
                    return Ok(Err(conflict(
                        "evidence_upload_conflict",
                        "Evidence uploadId already recorded with different metadata.",
                    )));
                }
                if let Some(prev) = tx
                    .query_row(
                        "SELECT host_id, lease_id, upload_id, coordinator_host_id, auth_session_id,
                                node_id, artifact_rel_path, file_bytes, file_sha256, chunk_count,
                                commit_sha, bundle_sha256, recorded_at_ms
                         FROM remote_work_lease_evidence
                         WHERE host_id = ?1 AND lease_id = ?2 AND artifact_rel_path = ?3 LIMIT 1",
                        params![input.host_id, input.lease_id, input.artifact_rel_path],
                        map_lease_evidence_row,
                    )
                    .optional()?
                {
                    if prev.file_sha256 == input.file_sha256
                        && prev.file_bytes == input.file_bytes
                        && prev.node_id == input.node_id
                    {
                        return Ok(Ok(prev));
                    }
                    return Ok(Err(conflict(
                        "artifact_conflict",
                        "Evidence path already recorded with a different digest.",
                    )));
                }
                let job_used: i64 = tx.query_row(
                    "SELECT COALESCE(SUM(file_bytes), 0) FROM remote_work_lease_evidence
                     WHERE host_id = ?1 AND lease_id = ?2",
                    params![input.host_id, input.lease_id],
                    |r| r.get(0),
                )?;
                let total_active: i64 = tx.query_row(
                    "SELECT COALESCE(SUM(e.file_bytes), 0)
                     FROM remote_work_lease_evidence e
                     INNER JOIN remote_work_leases l
                       ON l.host_id = e.host_id AND l.lease_id = e.lease_id
                     WHERE e.host_id = ?1
                       AND l.state IN ('leased', 'running')
                       AND l.expires_at_ms > ?2",
                    params![input.host_id, now_i],
                    |r| r.get(0),
                )?;
                if let Err(err) = validate_evidence_budgets(
                    input.file_bytes,
                    from_i64(job_used).max(input.reservation_job_used_bytes),
                    from_i64(total_active).max(input.reservation_total_used_bytes),
                    input.available_free_bytes,
                ) {
                    return Ok(Err(DbError::InsufficientStorage {
                        code: "evidence_budget_exceeded",
                        message: err.to_string(),
                    }));
                }
                tx.execute(
                    "INSERT INTO remote_work_lease_evidence(
                        host_id, lease_id, upload_id, coordinator_host_id, auth_session_id,
                        node_id, artifact_rel_path, file_bytes, file_sha256, chunk_count,
                        commit_sha, bundle_sha256, recorded_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        input.host_id,
                        input.lease_id,
                        input.upload_id,
                        input.coordinator_host_id,
                        input.auth_session_id,
                        input.node_id,
                        input.artifact_rel_path,
                        file_bytes_i,
                        input.file_sha256,
                        chunk_count_i,
                        input.commit_sha,
                        input.bundle_sha256,
                        now_i,
                    ],
                )?;
                let row = tx.query_row(
                    "SELECT host_id, lease_id, upload_id, coordinator_host_id, auth_session_id,
                            node_id, artifact_rel_path, file_bytes, file_sha256, chunk_count,
                            commit_sha, bundle_sha256, recorded_at_ms
                     FROM remote_work_lease_evidence
                     WHERE host_id = ?1 AND lease_id = ?2 AND upload_id = ?3 LIMIT 1",
                    params![input.host_id, input.lease_id, input.upload_id],
                    map_lease_evidence_row,
                )?;
                Ok(Ok(row))
            })
        })?;
        outcome
    }

    pub fn list_remote_work_lease_evidence(
        &self,
        host_id: &str,
        lease_id: &str,
    ) -> Result<Vec<RemoteWorkLeaseEvidenceRow>, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(lease_id, "leaseId")?;
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT host_id, lease_id, upload_id, coordinator_host_id, auth_session_id,
                        node_id, artifact_rel_path, file_bytes, file_sha256, chunk_count,
                        commit_sha, bundle_sha256, recorded_at_ms
                 FROM remote_work_lease_evidence
                 WHERE host_id = ?1 AND lease_id = ?2
                 ORDER BY recorded_at_ms ASC, upload_id ASC",
            )?;
            let rows = stmt
                .query_map(params![host_id, lease_id], map_lease_evidence_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn remote_work_evidence_usage_bytes(
        &self,
        host_id: &str,
        lease_id: &str,
        now_ms: u64,
    ) -> Result<RemoteWorkEvidenceUsage, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(lease_id, "leaseId")?;
        let now_i = to_i64(now_ms, "nowMs")?;
        self.with_conn(|conn| {
            let job_used: i64 = conn.query_row(
                "SELECT COALESCE(SUM(file_bytes), 0) FROM remote_work_lease_evidence
                 WHERE host_id = ?1 AND lease_id = ?2",
                params![host_id, lease_id],
                |r| r.get(0),
            )?;
            let total_active: i64 = conn.query_row(
                "SELECT COALESCE(SUM(e.file_bytes), 0)
                 FROM remote_work_lease_evidence e
                 INNER JOIN remote_work_leases l
                   ON l.host_id = e.host_id AND l.lease_id = e.lease_id
                 WHERE e.host_id = ?1
                   AND l.state IN ('leased', 'running')
                   AND l.expires_at_ms > ?2",
                params![host_id, now_i],
                |r| r.get(0),
            )?;
            Ok(RemoteWorkEvidenceUsage {
                job_used_bytes: from_i64(job_used),
                total_active_used_bytes: from_i64(total_active),
            })
        })
    }

    pub fn record_remote_approved_plan_and_issue_lease(
        &self,
        host_id: &str,
        plan: &OwnerApprovedPlan,
        lease: &WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        now_ms: u64,
    ) -> Result<(RemoteApprovedPlanRow, RemoteWorkLeaseRow), DbError> {
        self.record_remote_approved_plan_and_issue_lease_with_paths(
            host_id,
            plan,
            lease,
            expected_project_id,
            session_id,
            &[],
            now_ms,
        )
    }

    pub fn revoke_remote_approved_plan(
        &self,
        host_id: &str,
        plan_id: &str,
        now_ms: u64,
    ) -> Result<RemoteApprovedPlanRow, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(plan_id, "planId")?;
        let now_i = to_i64(now_ms, "nowMs")?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing = get_plan_on_conn(tx, host_id, plan_id)?
                    .ok_or_else(|| not_found("plan_not_found", "Approved plan not found"))?;
                if existing.status == "revoked" {
                    return Ok(existing);
                }
                tx.execute(
                    "UPDATE remote_approved_plans
                     SET status = 'revoked', revoked_at_ms = COALESCE(revoked_at_ms, ?1), updated_at_ms = ?1
                     WHERE host_id = ?2 AND plan_id = ?3",
                    params![now_i, host_id, plan_id],
                )?;
                let mut stmt = tx.prepare(&format!(
                    "{LEASE_SELECT} WHERE host_id = ?1 AND plan_id = ?2 AND state IN ('leased', 'running')"
                ))?;
                let active_leases: Vec<RemoteWorkLeaseRow> = stmt
                    .query_map(params![host_id, plan_id], |r| Ok(map_lease_row(r)))?
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                for lease in active_leases {
                    invalidate_active_lease_on_conn(tx, &lease, "plan_revoked", host_id, now_ms)?;
                }
                get_plan_on_conn(tx, host_id, plan_id)?
                    .ok_or_else(|| not_found("plan_not_found", "Approved plan row missing after revoke"))
            })
        })
    }

    pub fn get_remote_approved_plan(
        &self,
        host_id: &str,
        plan_id: &str,
    ) -> Result<Option<RemoteApprovedPlanRow>, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(plan_id, "planId")?;
        let conn = self.read_conn()?;
        get_plan_on_conn(&conn, host_id, plan_id)
    }

    pub fn list_remote_approved_plans(
        &self,
        host_id: &str,
    ) -> Result<Vec<RemoteApprovedPlanRow>, DbError> {
        validate_id(host_id, "hostId")?;
        let conn = self.read_conn()?;
        let mut stmt = conn.prepare(&format!(
            "{PLAN_SELECT} WHERE host_id = ?1 ORDER BY created_at_ms ASC, plan_id ASC"
        ))?;
        let rows = stmt
            .query_map([host_id], |r| Ok(map_plan_row(r)))?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn issue_remote_work_lease(
        &self,
        host_id: &str,
        lease: &WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        now_ms: u64,
    ) -> Result<RemoteWorkLeaseRow, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(expected_project_id, "projectId")?;
        validate_id(session_id, "sessionId")?;
        lease.validate(now_ms).map_err(map_hybrid_err)?;
        if lease.coordinator_host_id != host_id {
            return Err(forbidden(
                "coordinator_host_mismatch",
                "Lease coordinatorHostId does not match canonical hostId",
            ));
        }
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                issue_lease_on_tx(tx, host_id, lease, expected_project_id, session_id, now_ms)
            })
        })
    }

    pub fn start_remote_work_lease(
        &self,
        host_id: &str,
        lease_id: &str,
        node_id: &str,
        node_key_epoch: u64,
        now_ms: u64,
    ) -> Result<RemoteWorkLeaseRow, DbError> {
        self.start_remote_work_lease_with_clock(host_id, lease_id, node_id, node_key_epoch, || {
            now_ms
        })
    }

    pub fn start_remote_work_lease_with_clock(
        &self,
        host_id: &str,
        lease_id: &str,
        node_id: &str,
        node_key_epoch: u64,
        now_fn: impl FnOnce() -> u64,
    ) -> Result<RemoteWorkLeaseRow, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(lease_id, "leaseId")?;
        validate_id(node_id, "nodeId")?;
        let outcome: Result<RemoteWorkLeaseRow, DbError> = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let now_ms = now_fn();
                let now_i = to_i64(now_ms, "nowMs")?;
                let device = get_device_on_conn(tx, host_id, node_id)?
                    .ok_or_else(|| not_found("device_not_found", "Worker node not found"))?;
                if device.revoked_at_ms.is_some() {
                    return Err(forbidden(
                        "device_revoked",
                        "Remote device has been revoked",
                    ));
                }
                if device.device_key_epoch != node_key_epoch {
                    return Err(forbidden(
                        "device_epoch_mismatch",
                        "Remote device key epoch does not match current epoch",
                    ));
                }
                let lease = get_lease_on_conn(tx, host_id, lease_id)?
                    .ok_or_else(|| not_found("lease_not_found", "Work lease not found"))?;
                if lease.target_node_id != node_id {
                    return Err(forbidden(
                        "lease_node_mismatch",
                        "Work lease is assigned to a different node",
                    ));
                }
                if !matches!(lease.state.as_str(), "leased" | "running") {
                    return Err(conflict(
                        "stale_lease",
                        format!("Cannot start lease in state {}", lease.state),
                    ));
                }
                if device.expires_at_ms.is_some_and(|exp| now_ms >= exp) {
                    let _ = invalidate_active_lease_on_conn(
                        tx,
                        &lease,
                        "device_expired",
                        node_id,
                        now_ms,
                    )?;
                    return Ok(Err(gone(
                        "device_expired",
                        "Remote device approval has expired",
                    )));
                }
                if lease.stop_requested {
                    let _ = invalidate_active_lease_on_conn(
                        tx,
                        &lease,
                        "stop_requested",
                        node_id,
                        now_ms,
                    )?;
                    return Ok(Err(conflict(
                        "stop_requested",
                        "Work lease stop has been requested",
                    )));
                }
                if now_ms >= lease.expires_at_ms {
                    let _ = transition_expired_lease_on_conn(
                        tx,
                        &lease,
                        "lease_expired",
                        node_id,
                        now_ms,
                    )?;
                    let msg = if lease.state == "running" {
                        "Running work lease expired and moved to unknown"
                    } else {
                        "Pre-start work lease expired and returned to queued"
                    };
                    return Ok(Err(conflict("lease_expired", msg)));
                }
                let plan_row = get_plan_on_conn(tx, host_id, &lease.plan_id)?
                    .ok_or_else(|| not_found("plan_not_found", "Approved plan not found"))?;
                if let Err(err) = verify_row_lease_authority_on_conn(
                    tx,
                    host_id,
                    &lease,
                    &plan_row.project_id,
                    &lease.session_id,
                    Some(node_key_epoch),
                    now_ms,
                ) {
                    let _ = invalidate_active_lease_on_conn(
                        tx,
                        &lease,
                        "authority_revoked",
                        node_id,
                        now_ms,
                    )?;
                    return Ok(Err(err));
                }
                if lease.state == "running" {
                    return Ok(Ok(lease));
                }
                let changed = tx.execute(
                    "UPDATE remote_work_leases
                     SET state = 'running', updated_at_ms = ?1
                     WHERE host_id = ?2 AND lease_id = ?3 AND state = 'leased'",
                    params![now_i, host_id, lease_id],
                )?;
                if changed != 1 {
                    return Err(conflict("stale_lease", "Lease state changed concurrently"));
                }
                insert_lease_history_on_conn(
                    tx,
                    LeaseHistoryEntry {
                        lease_id,
                        host_id,
                        from_state: Some("leased"),
                        to_state: "running",
                        reason_code: "lease_started",
                        actor: node_id,
                        response_id: None,
                        result_sha256: None,
                        occurred_at_ms: now_ms,
                    },
                )?;
                let updated = get_lease_on_conn(tx, host_id, lease_id)?.ok_or_else(|| {
                    not_found("lease_not_found", "Work lease row missing after start")
                })?;
                Ok(Ok(updated))
            })
        })?;
        outcome
    }

    pub fn submit_remote_work_lease_result(
        &self,
        input: SubmitRemoteWorkLeaseResultInput<'_>,
    ) -> Result<SubmitRemoteWorkLeaseResultOutcome, DbError> {
        let now_ms = input.now_ms;
        self.submit_remote_work_lease_result_with_clock(input, || now_ms)
    }

    pub fn submit_remote_work_lease_result_with_clock(
        &self,
        input: SubmitRemoteWorkLeaseResultInput<'_>,
        now_fn: impl FnOnce() -> u64,
    ) -> Result<SubmitRemoteWorkLeaseResultOutcome, DbError> {
        validate_id(input.host_id, "hostId")?;
        validate_id(input.lease_id, "leaseId")?;
        validate_id(input.expected_session_id, "sessionId")?;
        validate_id(input.node_id, "nodeId")?;
        validate_id(input.response_id, "responseId")?;
        validate_sha256_lower(input.result_sha256, "resultSha256")?;
        if input.is_af_run_done {
            return Err(forbidden(
                "qa_run_done_forbidden",
                "Remote work lease result cannot assert run.done",
            ));
        }
        let passed_i = i64::from(input.passed);
        let outcome: Result<SubmitRemoteWorkLeaseResultOutcome, DbError> =
            self.with_conn(|conn| {
                with_write_tx(conn, |tx| {
                    let now_ms = now_fn();
                    let now_i = to_i64(now_ms, "nowMs")?;
                    let device = get_device_on_conn(tx, input.host_id, input.node_id)?
                        .ok_or_else(|| not_found("device_not_found", "Worker node not found"))?;
                    if device.revoked_at_ms.is_some() {
                        return Err(forbidden(
                            "device_revoked",
                            "Remote device has been revoked",
                        ));
                    }
                    if device.device_key_epoch != input.node_key_epoch {
                        return Err(forbidden(
                            "device_epoch_mismatch",
                            "Remote device key epoch does not match current epoch",
                        ));
                    }
                    let lease = get_lease_on_conn(tx, input.host_id, input.lease_id)?
                        .ok_or_else(|| not_found("lease_not_found", "Work lease not found"))?;
                    if lease.target_node_id != input.node_id {
                        return Err(forbidden(
                            "lease_node_mismatch",
                            "Work lease is assigned to a different node",
                        ));
                    }
                    if lease.session_id != input.expected_session_id {
                        return Err(forbidden(
                            "lease_session_mismatch",
                            "Work lease does not belong to the expected origin session",
                        ));
                    }
                    if device.expires_at_ms.is_some_and(|exp| now_ms >= exp) {
                        if matches!(lease.state.as_str(), "leased" | "running") {
                            let _ = invalidate_active_lease_on_conn(
                                tx,
                                &lease,
                                "device_expired",
                                input.node_id,
                                now_ms,
                            )?;
                            insert_lease_response_ignore_on_conn(
                                tx,
                                LeaseResponseInsert {
                                    host_id: input.host_id,
                                    lease_id: input.lease_id,
                                    response_id: input.response_id,
                                    result_sha256: input.result_sha256,
                                    passed: input.passed,
                                    disposition: "rejected_stale",
                                    recorded_at_ms: now_i,
                                },
                            )?;
                        }
                        return Ok(Err(gone(
                            "device_expired",
                            "Remote device approval has expired",
                        )));
                    }
                    if matches!(lease.state.as_str(), "leased" | "running") {
                        if lease.stop_requested {
                            let _ = invalidate_active_lease_on_conn(
                                tx,
                                &lease,
                                "stop_requested",
                                input.node_id,
                                now_ms,
                            )?;
                            insert_lease_response_ignore_on_conn(
                                tx,
                                LeaseResponseInsert {
                                    host_id: input.host_id,
                                    lease_id: input.lease_id,
                                    response_id: input.response_id,
                                    result_sha256: input.result_sha256,
                                    passed: input.passed,
                                    disposition: "rejected_stale",
                                    recorded_at_ms: now_i,
                                },
                            )?;
                            return Ok(Err(conflict(
                                "stop_requested",
                                "Result rejected because stop was requested for this lease",
                            )));
                        }
                        if now_ms >= lease.expires_at_ms {
                            let _ = transition_expired_lease_on_conn(
                                tx,
                                &lease,
                                "lease_expired",
                                input.node_id,
                                now_ms,
                            )?;
                            insert_lease_response_ignore_on_conn(
                                tx,
                                LeaseResponseInsert {
                                    host_id: input.host_id,
                                    lease_id: input.lease_id,
                                    response_id: input.response_id,
                                    result_sha256: input.result_sha256,
                                    passed: input.passed,
                                    disposition: "rejected_stale",
                                    recorded_at_ms: now_i,
                                },
                            )?;
                            return Ok(Err(conflict(
                                "lease_expired",
                                "Work lease expired before result submission",
                            )));
                        }
                        let plan_row = get_plan_on_conn(tx, input.host_id, &lease.plan_id)?
                            .ok_or_else(|| not_found("plan_not_found", "Approved plan not found"))?;
                        if let Err(err) = verify_row_lease_authority_on_conn(
                            tx,
                            input.host_id,
                            &lease,
                            &plan_row.project_id,
                            &lease.session_id,
                            Some(input.node_key_epoch),
                            now_ms,
                        ) {
                            let _ = invalidate_active_lease_on_conn(
                                tx,
                                &lease,
                                "authority_revoked",
                                input.node_id,
                                now_ms,
                            )?;
                            insert_lease_response_ignore_on_conn(
                                tx,
                                LeaseResponseInsert {
                                    host_id: input.host_id,
                                    lease_id: input.lease_id,
                                    response_id: input.response_id,
                                    result_sha256: input.result_sha256,
                                    passed: input.passed,
                                    disposition: "rejected_stale",
                                    recorded_at_ms: now_i,
                                },
                            )?;
                            return Ok(Err(err));
                        }
                    }
                    let existing_resp: Option<RemoteWorkLeaseResponseRow> = tx
                        .query_row(
                            "SELECT host_id, lease_id, response_id, result_sha256, passed, disposition, recorded_at_ms
                             FROM remote_work_lease_responses
                             WHERE host_id = ?1 AND lease_id = ?2 AND response_id = ?3 LIMIT 1",
                            params![input.host_id, input.lease_id, input.response_id],
                            map_lease_response_row,
                        )
                        .optional()?;
                    if let Some(prev) = existing_resp {
                        if ct_eq_hex_64(&prev.result_sha256, input.result_sha256)
                            && prev.passed == input.passed
                            && matches!(prev.disposition.as_str(), "accepted" | "duplicate")
                        {
                            return Ok(Ok(SubmitRemoteWorkLeaseResultOutcome {
                                lease,
                                disposition: RemoteLeaseResultDisposition::Duplicate,
                                event_seq: None,
                            }));
                        }
                        if matches!(prev.disposition.as_str(), "accepted" | "duplicate") {
                            return Ok(Err(conflict(
                                "response_id_conflict",
                                "Response ID was already recorded with a different result",
                            )));
                        }
                        return Ok(Err(conflict(
                            "stale_lease",
                            "Response ID was already rejected for this lease",
                        )));
                    }
                    if lease.state == "reported" {
                        let same_result = lease
                            .result_sha256
                            .as_deref()
                            .is_some_and(|sha| ct_eq_hex_64(sha, input.result_sha256))
                            && lease.result_passed == Some(input.passed);
                        if same_result {
                            tx.execute(
                                "INSERT INTO remote_work_lease_responses(
                                    host_id, lease_id, response_id, result_sha256, passed, disposition, recorded_at_ms
                                 ) VALUES (?1, ?2, ?3, ?4, ?5, 'duplicate', ?6)",
                                params![
                                    input.host_id,
                                    input.lease_id,
                                    input.response_id,
                                    input.result_sha256,
                                    passed_i,
                                    now_i,
                                ],
                            )?;
                            return Ok(Ok(SubmitRemoteWorkLeaseResultOutcome {
                                lease,
                                disposition: RemoteLeaseResultDisposition::Duplicate,
                                event_seq: None,
                            }));
                        }
                        tx.execute(
                            "INSERT INTO remote_work_lease_responses(
                                host_id, lease_id, response_id, result_sha256, passed, disposition, recorded_at_ms
                             ) VALUES (?1, ?2, ?3, ?4, ?5, 'rejected_conflict', ?6)",
                            params![
                                input.host_id,
                                input.lease_id,
                                input.response_id,
                                input.result_sha256,
                                passed_i,
                                now_i,
                            ],
                        )?;
                        return Ok(Err(conflict(
                            "lease_result_conflict",
                            "Work lease already reported a different result",
                        )));
                    }
                    if lease.state != "running" {
                        tx.execute(
                            "INSERT INTO remote_work_lease_responses(
                                host_id, lease_id, response_id, result_sha256, passed, disposition, recorded_at_ms
                             ) VALUES (?1, ?2, ?3, ?4, ?5, 'rejected_stale', ?6)",
                            params![
                                input.host_id,
                                input.lease_id,
                                input.response_id,
                                input.result_sha256,
                                passed_i,
                                now_i,
                            ],
                        )?;
                        return Ok(Err(conflict(
                            "stale_lease",
                            format!("Cannot submit result for lease in state {}", lease.state),
                        )));
                    }
                    let changed = tx.execute(
                        "UPDATE remote_work_leases
                         SET state = 'reported',
                             result_response_id = ?1,
                             result_sha256 = ?2,
                             result_passed = ?3,
                             result_recorded_at_ms = ?4,
                             terminal_reason = 'reported',
                             updated_at_ms = ?4
                         WHERE host_id = ?5 AND lease_id = ?6 AND state = 'running'",
                        params![
                            input.response_id,
                            input.result_sha256,
                            passed_i,
                            now_i,
                            input.host_id,
                            input.lease_id,
                        ],
                    )?;
                    if changed != 1 {
                        return Err(conflict("stale_lease", "Lease state changed concurrently"));
                    }
                    tx.execute(
                        "INSERT INTO remote_work_lease_responses(
                            host_id, lease_id, response_id, result_sha256, passed, disposition, recorded_at_ms
                         ) VALUES (?1, ?2, ?3, ?4, ?5, 'accepted', ?6)",
                        params![
                            input.host_id,
                            input.lease_id,
                            input.response_id,
                            input.result_sha256,
                            passed_i,
                            now_i,
                        ],
                    )?;
                    insert_lease_history_on_conn(
                        tx,
                        LeaseHistoryEntry {
                            lease_id: input.lease_id,
                            host_id: input.host_id,
                            from_state: Some("running"),
                            to_state: "reported",
                            reason_code: "result_accepted",
                            actor: input.node_id,
                            response_id: Some(input.response_id),
                            result_sha256: Some(input.result_sha256),
                            occurred_at_ms: now_ms,
                        },
                    )?;
                    let updated = get_lease_on_conn(tx, input.host_id, input.lease_id)?
                        .ok_or_else(|| not_found("lease_not_found", "Work lease row missing after report"))?;
                    let event_seq = emit_lease_event_on_conn(
                        tx,
                        &updated,
                        REMOTE_EVENT_WORK_LEASE_RESULT,
                        "reported",
                        "result_accepted",
                        Some(input.passed),
                        Some(input.result_sha256),
                    )?;
                    Ok(Ok(SubmitRemoteWorkLeaseResultOutcome {
                        lease: updated,
                        disposition: RemoteLeaseResultDisposition::Accepted,
                        event_seq: Some(event_seq),
                    }))
                })
            })?;
        outcome
    }

    pub fn request_remote_work_lease_stop(
        &self,
        host_id: &str,
        lease_id: &str,
        actor: &str,
        now_ms: u64,
    ) -> Result<RemoteWorkLeaseRow, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(lease_id, "leaseId")?;
        validate_id(actor, "actor")?;
        let now_i = to_i64(now_ms, "nowMs")?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let lease = get_lease_on_conn(tx, host_id, lease_id)?
                    .ok_or_else(|| not_found("lease_not_found", "Work lease not found"))?;
                if matches!(lease.state.as_str(), "leased" | "queued") {
                    let from_state = lease.state.as_str();
                    if from_state == "queued" {
                        let superseded: Option<i64> = tx
                            .query_row(
                                "SELECT 1
                                 FROM remote_work_leases l
                                 INNER JOIN remote_work_lease_history h_other
                                   ON h_other.host_id = l.host_id
                                  AND h_other.lease_id = l.lease_id
                                  AND h_other.reason_code = 'lease_issued'
                                 WHERE l.host_id = ?1
                                   AND l.plan_id = ?2
                                   AND l.slice_id = ?3
                                   AND l.lease_id != ?4
                                   AND h_other.history_id > (
                                       SELECT h_self.history_id
                                       FROM remote_work_lease_history h_self
                                       WHERE h_self.host_id = ?1
                                         AND h_self.lease_id = ?4
                                         AND h_self.reason_code = 'lease_issued'
                                       ORDER BY h_self.history_id DESC
                                       LIMIT 1
                                   )
                                 LIMIT 1",
                                params![host_id, lease.plan_id, lease.slice_id, lease_id],
                                |r| r.get(0),
                            )
                            .optional()?;
                        if superseded.is_some() {
                            return Err(conflict(
                                "stale_lease",
                                "Queued work lease was superseded by a newer lease for this slice",
                            ));
                        }
                    }
                    tx.execute(
                        "UPDATE remote_work_leases
                         SET stop_requested = 1, state = 'cancelled', terminal_reason = 'stop_requested', updated_at_ms = ?1
                         WHERE host_id = ?2 AND lease_id = ?3 AND state = ?4",
                        params![now_i, host_id, lease_id, from_state],
                    )?;
                    insert_lease_history_on_conn(
                        tx,
                        LeaseHistoryEntry {
                            lease_id,
                            host_id,
                            from_state: Some(from_state),
                            to_state: "cancelled",
                            reason_code: "stop_requested",
                            actor,
                            response_id: None,
                            result_sha256: None,
                            occurred_at_ms: now_ms,
                        },
                    )?;
                } else if lease.state == "running" {
                    tx.execute(
                        "UPDATE remote_work_leases
                         SET stop_requested = 1, updated_at_ms = ?1
                         WHERE host_id = ?2 AND lease_id = ?3 AND state = 'running'",
                        params![now_i, host_id, lease_id],
                    )?;
                    insert_lease_history_on_conn(
                        tx,
                        LeaseHistoryEntry {
                            lease_id,
                            host_id,
                            from_state: Some("running"),
                            to_state: "running",
                            reason_code: "stop_requested",
                            actor,
                            response_id: None,
                            result_sha256: None,
                            occurred_at_ms: now_ms,
                        },
                    )?;
                }
                get_lease_on_conn(tx, host_id, lease_id)?
                    .ok_or_else(|| not_found("lease_not_found", "Work lease row missing after stop"))
            })
        })
    }

    pub fn sweep_expired_remote_work_leases(
        &self,
        host_id: &str,
        now_ms: u64,
    ) -> Result<SweepExpiredRemoteWorkLeasesReport, DbError> {
        validate_id(host_id, "hostId")?;
        let now_i = to_i64(now_ms, "nowMs")?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut stmt = tx.prepare(&format!(
                    "{LEASE_SELECT} WHERE host_id = ?1 AND state IN ('leased', 'running') AND expires_at_ms <= ?2"
                ))?;
                let expired: Vec<RemoteWorkLeaseRow> = stmt
                    .query_map(params![host_id, now_i], |r| Ok(map_lease_row(r)))?
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);
                let mut requeued = 0usize;
                let mut cancelled = 0usize;
                let mut marked_unknown = 0usize;
                for lease in expired {
                    match transition_expired_lease_on_conn(
                        tx,
                        &lease,
                        "lease_expired",
                        "host_sweeper",
                        now_ms,
                    )? {
                        "queued" => requeued = requeued.saturating_add(1),
                        "cancelled" => cancelled = cancelled.saturating_add(1),
                        "unknown" => marked_unknown = marked_unknown.saturating_add(1),
                        _ => {}
                    }
                }
                Ok(SweepExpiredRemoteWorkLeasesReport {
                    requeued,
                    cancelled,
                    marked_unknown,
                })
            })
        })
    }

    pub fn get_remote_work_lease(
        &self,
        host_id: &str,
        lease_id: &str,
    ) -> Result<Option<RemoteWorkLeaseRow>, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(lease_id, "leaseId")?;
        let conn = self.read_conn()?;
        get_lease_on_conn(&conn, host_id, lease_id)
    }

    pub fn list_remote_work_leases(
        &self,
        host_id: &str,
        plan_id: Option<&str>,
    ) -> Result<Vec<RemoteWorkLeaseRow>, DbError> {
        validate_id(host_id, "hostId")?;
        if let Some(pid) = plan_id {
            validate_id(pid, "planId")?;
        }
        let conn = self.read_conn()?;
        let rows = if let Some(pid) = plan_id {
            let mut stmt = conn.prepare(&format!(
                "{LEASE_SELECT} WHERE host_id = ?1 AND plan_id = ?2 ORDER BY created_at_ms ASC, lease_id ASC"
            ))?;
            stmt.query_map(params![host_id, pid], |r| Ok(map_lease_row(r)))?
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .collect::<Result<Vec<_>, _>>()?
        } else {
            let mut stmt = conn.prepare(&format!(
                "{LEASE_SELECT} WHERE host_id = ?1 ORDER BY created_at_ms ASC, lease_id ASC"
            ))?;
            stmt.query_map([host_id], |r| Ok(map_lease_row(r)))?
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .collect::<Result<Vec<_>, _>>()?
        };
        Ok(rows)
    }

    pub fn count_remote_work_leases(
        &self,
        host_id: &str,
    ) -> Result<RemoteWorkLeaseCounts, DbError> {
        validate_id(host_id, "hostId")?;
        let conn = self.read_conn()?;
        let mut stmt = conn.prepare(
            "SELECT state, COUNT(*)
             FROM remote_work_leases
             WHERE host_id = ?1
             GROUP BY state",
        )?;
        let mut counts = RemoteWorkLeaseCounts::default();
        let rows = stmt.query_map([host_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for item in rows {
            let (state, raw_count) = item?;
            let count = usize::try_from(raw_count.max(0)).unwrap_or(0);
            counts.total = counts.total.saturating_add(count);
            match state.as_str() {
                "leased" | "running" => counts.active = counts.active.saturating_add(count),
                "queued" => counts.queued = counts.queued.saturating_add(count),
                "unknown" => counts.unknown = counts.unknown.saturating_add(count),
                _ => {}
            }
        }
        Ok(counts)
    }

    pub fn list_active_remote_work_leases(
        &self,
        host_id: &str,
    ) -> Result<Vec<RemoteWorkLeaseRow>, DbError> {
        validate_id(host_id, "hostId")?;
        let conn = self.read_conn()?;
        let mut stmt = conn.prepare(&format!(
            "{LEASE_SELECT} WHERE host_id = ?1 AND state IN ('leased', 'running') ORDER BY created_at_ms ASC, lease_id ASC"
        ))?;
        let rows = stmt
            .query_map([host_id], |r| Ok(map_lease_row(r)))?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_remote_work_leases_for_target_node(
        &self,
        host_id: &str,
        target_node_id: &str,
    ) -> Result<Vec<RemoteWorkLeaseRow>, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(target_node_id, "targetNodeId")?;
        let conn = self.read_conn()?;
        let mut stmt = conn.prepare(&format!(
            "{LEASE_SELECT} WHERE host_id = ?1 AND target_node_id = ?2 ORDER BY created_at_ms ASC, lease_id ASC"
        ))?;
        let rows = stmt
            .query_map(params![host_id, target_node_id], |r| Ok(map_lease_row(r)))?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_remote_work_lease_history(
        &self,
        host_id: &str,
        lease_id: &str,
    ) -> Result<Vec<RemoteWorkLeaseHistoryRow>, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(lease_id, "leaseId")?;
        let conn = self.read_conn()?;
        let mut stmt = conn.prepare(
            "SELECT history_id, lease_id, host_id, from_state, to_state, reason_code, actor,
                    response_id, result_sha256, occurred_at_ms
             FROM remote_work_lease_history
             WHERE host_id = ?1 AND lease_id = ?2
             ORDER BY history_id ASC",
        )?;
        let rows = stmt
            .query_map(params![host_id, lease_id], map_lease_history_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn list_remote_work_lease_responses(
        &self,
        host_id: &str,
        lease_id: &str,
    ) -> Result<Vec<RemoteWorkLeaseResponseRow>, DbError> {
        validate_id(host_id, "hostId")?;
        validate_id(lease_id, "leaseId")?;
        let conn = self.read_conn()?;
        let mut stmt = conn.prepare(
            "SELECT host_id, lease_id, response_id, result_sha256, passed, disposition, recorded_at_ms
             FROM remote_work_lease_responses
             WHERE host_id = ?1 AND lease_id = ?2
             ORDER BY recorded_at_ms ASC, response_id ASC",
        )?;
        let rows = stmt
            .query_map(params![host_id, lease_id], map_lease_response_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

fn ct_eq_hex_64_or_len(left: &str, right: &str) -> bool {
    if left.len() != right.len() {
        return false;
    }
    if left.len() == 64 {
        return ct_eq_hex_64(left, right);
    }
    let mut diff = 0u8;
    for (&a, &b) in left.as_bytes().iter().zip(right.as_bytes().iter()) {
        diff |= a ^ b;
    }
    diff == 0
}
