use std::path::Path;
use std::sync::{Arc, Mutex};

use af_desk_db::DbError;
use af_desk_db::personal_host::{
    BeginScheduledReadRunInput, ResumeAfterRestoreInput, UpsertScheduledReadInput,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::auth::IngressMode;
use crate::config::HostMode;
use crate::disk_guard::DiskGuard;
use crate::features::browser_live::LiveBrowserManager;
use crate::routes_batch1::run_db;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::vault::{KeystoreProbeStatus, ServerVault};

pub(crate) const STATUS: &str = "/api/personal-connections/host/status";
pub(crate) const CLAIM: &str = "/api/personal-connections/host/claim";
pub(crate) const RECONCILE: &str = "/api/personal-connections/host/reconcile";
pub(crate) const RESUME_AFTER_RESTORE: &str = "/api/personal-connections/host/resume-after-restore";
pub(crate) const SCHEDULES: &str = "/api/personal-connections/host/schedules";
pub(crate) const SCHEDULES_RUN: &str = "/api/personal-connections/host/schedules/run";

const READER_UNAVAILABLE: &str = "scheduled_read_reader_unavailable";

const MIN_STORAGE_FREE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_BODY: usize = 64 * 1024;

pub(crate) fn matches(method: &Method, path: &str) -> bool {
    (*method == Method::GET && path == STATUS)
        || (*method == Method::POST
            && matches!(
                path,
                CLAIM | RECONCILE | RESUME_AFTER_RESTORE | SCHEDULES | SCHEDULES_RUN
            ))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostBoundaryOverrides {
    pub network_unreachable: bool,
    pub free_space_bytes_override: Option<u64>,
    pub bind_host_override: Option<String>,
}

#[derive(Default)]
pub struct PersonalHostRuntime {
    overrides: Mutex<HostBoundaryOverrides>,
    startup_report: Mutex<Option<HostBoundaryReport>>,
}

impl PersonalHostRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_overrides(&self, overrides: HostBoundaryOverrides) {
        let mut guard = self.overrides.lock().unwrap_or_else(|e| e.into_inner());
        *guard = overrides;
    }

    pub fn overrides(&self) -> HostBoundaryOverrides {
        self.overrides
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn record_startup_report(&self, report: HostBoundaryReport) {
        let mut guard = self
            .startup_report
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard = Some(report);
    }

    pub fn startup_report(&self) -> Option<HostBoundaryReport> {
        self.startup_report
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoundaryCheck {
    pub available: bool,
    pub reason_code: Option<String>,
    pub affected_features: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureBoundaryState {
    pub available: bool,
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostBoundaries {
    pub chrome: BoundaryCheck,
    pub keystore: BoundaryCheck,
    pub network: BoundaryCheck,
    pub storage: BoundaryCheck,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostFeatureStates {
    pub connector_read: FeatureBoundaryState,
    pub web_read: FeatureBoundaryState,
    pub web_handoff: FeatureBoundaryState,
    pub persisted_credentials: FeatureBoundaryState,
    pub scheduled_reads: FeatureBoundaryState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostBoundaryReport {
    pub boundaries: HostBoundaries,
    pub features: HostFeatureStates,
}

fn is_loopback_bind_host(host: &str) -> bool {
    let trimmed = host.trim();
    matches!(trimmed, "127.0.0.1" | "::1" | "[::1]" | "localhost")
}

fn check_storage_boundary(
    data_dir: Option<&Path>,
    disk_guard: Option<&DiskGuard>,
    free_space_override: Option<u64>,
) -> BoundaryCheck {
    let affected = vec!["personal_assist.scheduled_reads".to_string()];
    let Some(dir) = data_dir else {
        return BoundaryCheck {
            available: false,
            reason_code: Some("storage_unwritable".to_string()),
            affected_features: affected,
        };
    };
    let Ok(meta) = std::fs::metadata(dir) else {
        return BoundaryCheck {
            available: false,
            reason_code: Some("storage_unwritable".to_string()),
            affected_features: affected,
        };
    };
    if !meta.is_dir() || meta.permissions().readonly() {
        return BoundaryCheck {
            available: false,
            reason_code: Some("storage_unwritable".to_string()),
            affected_features: affected,
        };
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (meta.permissions().mode() & 0o002) != 0 {
            return BoundaryCheck {
                available: false,
                reason_code: Some("storage_permissions_unsafe".to_string()),
                affected_features: affected,
            };
        }
    }
    let free_bytes = match free_space_override {
        Some(bytes) => Some(bytes),
        None => disk_guard.and_then(|g| g.available_bytes(dir).ok()),
    };
    if let Some(bytes) = free_bytes
        && bytes < MIN_STORAGE_FREE_BYTES
    {
        return BoundaryCheck {
            available: false,
            reason_code: Some("storage_low_space".to_string()),
            affected_features: affected,
        };
    }
    BoundaryCheck {
        available: true,
        reason_code: None,
        affected_features: Vec::new(),
    }
}

pub fn inspect_host_boundaries(
    configured_host: &str,
    data_dir: Option<&Path>,
    disk_guard: Option<&DiskGuard>,
    live_browser: Option<&Arc<LiveBrowserManager>>,
    vault: Option<&Arc<ServerVault>>,
    overrides: &HostBoundaryOverrides,
) -> HostBoundaryReport {
    let chrome = if live_browser.is_some_and(|m| m.has_browser_binary()) {
        BoundaryCheck {
            available: true,
            reason_code: None,
            affected_features: Vec::new(),
        }
    } else {
        BoundaryCheck {
            available: false,
            reason_code: Some("chrome_missing".to_string()),
            affected_features: vec![
                "personal_assist.web_read".to_string(),
                "personal_assist.web_handoff".to_string(),
            ],
        }
    };

    let keystore = match vault.map(|v| v.probe_os_keystore()) {
        Some(KeystoreProbeStatus::Available) => BoundaryCheck {
            available: true,
            reason_code: None,
            affected_features: Vec::new(),
        },
        Some(KeystoreProbeStatus::Locked) => BoundaryCheck {
            available: false,
            reason_code: Some("keystore_locked".to_string()),
            affected_features: vec![
                "personal_assist.persisted_credentials".to_string(),
                "personal_assist.scheduled_reads".to_string(),
            ],
        },
        Some(KeystoreProbeStatus::PlaintextEnvFallbackForbidden) => BoundaryCheck {
            available: false,
            reason_code: Some("plaintext_env_fallback_forbidden".to_string()),
            affected_features: vec![
                "personal_assist.persisted_credentials".to_string(),
                "personal_assist.scheduled_reads".to_string(),
            ],
        },
        Some(KeystoreProbeStatus::Unavailable) | None => BoundaryCheck {
            available: false,
            reason_code: Some("keystore_unavailable".to_string()),
            affected_features: vec![
                "personal_assist.persisted_credentials".to_string(),
                "personal_assist.scheduled_reads".to_string(),
            ],
        },
    };

    let effective_host = overrides
        .bind_host_override
        .as_deref()
        .unwrap_or(configured_host);
    let network = if !is_loopback_bind_host(effective_host) {
        BoundaryCheck {
            available: false,
            reason_code: Some("unsafe_bind_scope".to_string()),
            affected_features: vec![
                "personal_assist.connector_read".to_string(),
                "personal_assist.scheduled_reads".to_string(),
            ],
        }
    } else if overrides.network_unreachable {
        BoundaryCheck {
            available: false,
            reason_code: Some("network_unreachable".to_string()),
            affected_features: vec![
                "personal_assist.connector_read".to_string(),
                "personal_assist.scheduled_reads".to_string(),
            ],
        }
    } else {
        BoundaryCheck {
            available: true,
            reason_code: None,
            affected_features: Vec::new(),
        }
    };

    let storage = check_storage_boundary(data_dir, disk_guard, overrides.free_space_bytes_override);

    let scheduled_reason = if !network.available {
        network.reason_code.clone()
    } else if !storage.available {
        storage.reason_code.clone()
    } else if !keystore.available {
        keystore.reason_code.clone()
    } else {
        None
    };

    let features = HostFeatureStates {
        connector_read: FeatureBoundaryState {
            available: network.available,
            reason_code: network.reason_code.clone(),
        },
        web_read: FeatureBoundaryState {
            available: chrome.available,
            reason_code: chrome.reason_code.clone(),
        },
        web_handoff: FeatureBoundaryState {
            available: chrome.available,
            reason_code: chrome.reason_code.clone(),
        },
        persisted_credentials: FeatureBoundaryState {
            available: keystore.available,
            reason_code: keystore.reason_code.clone(),
        },
        scheduled_reads: FeatureBoundaryState {
            available: scheduled_reason.is_none(),
            reason_code: scheduled_reason,
        },
    };

    HostBoundaryReport {
        boundaries: HostBoundaries {
            chrome,
            keystore,
            network,
            storage,
        },
        features,
    }
}

fn is_local_owner(ctx: &Batch3Context<'_>) -> bool {
    matches!(ctx.ingress_mode, IngressMode::Local)
        && crate::personal_access::is_install_owner(&ctx.as_batch2())
}

fn db_err_reply(ctx: &Batch3Context<'_>, err: DbError) -> Response<Full<Bytes>> {
    let (status, code, msg) = match err {
        DbError::InvalidInput { code, message } => {
            (StatusCode::UNPROCESSABLE_ENTITY, code, message)
        }
        DbError::Forbidden { code, message } => (StatusCode::FORBIDDEN, code, message),
        DbError::NotFound { code, message } => (StatusCode::NOT_FOUND, code, message),
        DbError::Conflict { code, message } => (StatusCode::CONFLICT, code, message),
        other => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            other.to_string(),
        ),
    };
    json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ClaimHostBody {
    host_id: String,
    host_kind: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ResumeAfterRestoreBody {
    host_id: String,
    host_kind: String,
    confirm_owner: bool,
    resume_job_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct UpsertScheduleBody {
    job_id: String,
    bot_id: String,
    workflow_id: String,
    connection_id: String,
    operation: String,
    interval_secs: i64,
    #[serde(default = "default_missed_run_policy")]
    missed_run_policy: String,
    #[serde(default = "default_true")]
    enabled: bool,
}

fn default_missed_run_policy() -> String {
    "skip".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RunScheduleBody {
    job_id: String,
    slot_key: String,
    host_id: String,
    host_epoch: i64,
    #[cfg(any(test, feature = "test-support"))]
    #[serde(default)]
    hold_in_flight: bool,
}

pub(crate) fn compute_boundaries(ctx: &Batch3Context<'_>) -> HostBoundaryReport {
    let overrides = ctx.state.personal_host.overrides();
    let live_browser = ctx.state.live_browser();
    let vault = ctx.state.vault();
    let configured_host = ctx.state.configured_bind_host();
    inspect_host_boundaries(
        &configured_host,
        Some(ctx.data_dir),
        Some(ctx.state.disk_guard.as_ref()),
        live_browser.as_ref(),
        vault.as_ref(),
        &overrides,
    )
}

pub(crate) async fn try_handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if !matches(method, path) {
        return None;
    }
    if !is_local_owner(ctx) {
        return Some(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Local install owner required",
        ));
    }
    if ctx.raw_query.is_some() {
        return Some(ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Query parameters are not supported",
        ));
    }
    match (method, path) {
        (&Method::GET, STATUS) => Some(handle_status(ctx).await),
        (&Method::POST, CLAIM) => Some(handle_claim(ctx).await),
        (&Method::POST, RECONCILE) => Some(handle_reconcile(ctx).await),
        (&Method::POST, RESUME_AFTER_RESTORE) => Some(handle_resume_after_restore(ctx).await),
        (&Method::POST, SCHEDULES) => Some(handle_upsert_schedule(ctx).await),
        (&Method::POST, SCHEDULES_RUN) => Some(handle_run_schedule(ctx).await),
        _ => None,
    }
}

async fn handle_status(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !ctx.body.is_empty() {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "No body expected",
        );
    }
    let report = compute_boundaries(ctx);
    let startup_report = ctx.state.personal_host.startup_report();
    let host_mode = ctx.state.host_mode();
    let res = run_db(ctx.db, |db| {
        let Some((owner, _)) = db.personal_install_owner(true)? else {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Local install owner required".into(),
            });
        };
        db.get_personal_host_state(&owner)
    })
    .await;
    match res {
        Ok(snapshot) => json_response_opts(
            StatusCode::OK,
            &json!({
                "hostMode": host_mode,
                "lease": snapshot.lease,
                "reconcile": {
                    "inFlightRuns": snapshot.in_flight_runs,
                    "uncertainEffects": snapshot.uncertain_effects,
                    "requiresReconcile": snapshot.in_flight_runs > 0 || snapshot.uncertain_effects > 0,
                },
                "boundaries": report.boundaries,
                "startupBoundaries": startup_report.map(|r| r.boundaries),
                "features": report.features,
                "scheduledJobs": snapshot.jobs,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_err_reply(ctx, err),
    }
}

async fn handle_claim(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if ctx.body.len() > MAX_BODY {
        return ctx.err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "Request body too large",
        );
    }
    let Ok(body) = serde_json::from_slice::<ClaimHostBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Expected hostId and hostKind ('mac' or 'dedicated_vm')",
        );
    };
    let res = run_db(ctx.db, move |db| {
        let Some((owner, _)) = db.personal_install_owner(true)? else {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Local install owner required".into(),
            });
        };
        db.claim_personal_host(&owner, &body.host_id, &body.host_kind)
    })
    .await;
    match res {
        Ok(lease) => json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "lease": lease }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_err_reply(ctx, err),
    }
}

async fn handle_reconcile(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let res = run_db(ctx.db, |db| {
        let Some((owner, _)) = db.personal_install_owner(true)? else {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Local install owner required".into(),
            });
        };
        db.reconcile_personal_host_inflight(&owner)
    })
    .await;
    match res {
        Ok(report) => json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "reconcile": report }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_err_reply(ctx, err),
    }
}

async fn handle_resume_after_restore(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if ctx.body.len() > MAX_BODY {
        return ctx.err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "Request body too large",
        );
    }
    let Ok(body) = serde_json::from_slice::<ResumeAfterRestoreBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Expected hostId, hostKind, confirmOwner, and resumeJobIds",
        );
    };
    let res = run_db(ctx.db, move |db| {
        let Some((owner, _)) = db.personal_install_owner(true)? else {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Local install owner required".into(),
            });
        };
        db.resume_personal_host_after_restore(ResumeAfterRestoreInput {
            owner,
            host_id: body.host_id,
            host_kind: body.host_kind,
            confirm_owner: body.confirm_owner,
            resume_job_ids: body.resume_job_ids,
        })
    })
    .await;
    match res {
        Ok(report) => json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "resume": report }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_err_reply(ctx, err),
    }
}

async fn handle_upsert_schedule(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if ctx.body.len() > MAX_BODY {
        return ctx.err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "Request body too large",
        );
    }
    let Ok(body) = serde_json::from_slice::<UpsertScheduleBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Invalid scheduled read definition",
        );
    };
    let res = run_db(ctx.db, move |db| {
        let Some((owner, _)) = db.personal_install_owner(true)? else {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Local install owner required".into(),
            });
        };
        db.upsert_personal_scheduled_read(UpsertScheduledReadInput {
            owner,
            job_id: body.job_id,
            bot_id: body.bot_id,
            workflow_id: body.workflow_id,
            connection_id: body.connection_id,
            operation: body.operation,
            interval_secs: body.interval_secs,
            missed_run_policy: body.missed_run_policy,
            enabled: body.enabled,
        })
    })
    .await;
    match res {
        Ok(job) => json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "job": job }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_err_reply(ctx, err),
    }
}

async fn handle_run_schedule(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if ctx.body.len() > MAX_BODY {
        return ctx.err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
            "Request body too large",
        );
    }
    if ctx.state.host_mode() != HostMode::Normal {
        return crate::boot_hold::boot_hold_response(ctx.csp_host, ctx.skip_csp);
    }
    let Ok(body) = serde_json::from_slice::<RunScheduleBody>(ctx.body) else {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_input",
            "Expected jobId, slotKey, hostId, and hostEpoch",
        );
    };
    let report = compute_boundaries(ctx);
    if !report.features.scheduled_reads.available {
        let code = report
            .features
            .scheduled_reads
            .reason_code
            .as_deref()
            .unwrap_or("source_unavailable");
        return json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            code,
            "Scheduled read blocked by host protection boundary",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let job_id = body.job_id.clone();
    let slot_key = body.slot_key.clone();
    let host_id = body.host_id.clone();
    let host_epoch = body.host_epoch;
    #[cfg(any(test, feature = "test-support"))]
    let hold_in_flight = body.hold_in_flight;
    #[cfg(not(any(test, feature = "test-support")))]
    let hold_in_flight = false;
    let chrome_available = report.boundaries.chrome.available;

    let res = run_db(ctx.db, move |db| {
        let Some((owner, _)) = db.personal_install_owner(false)? else {
            return Err(DbError::Forbidden {
                code: "owner_required",
                message: "Local install owner required".into(),
            });
        };
        let (job, mut run) = db.begin_personal_scheduled_read_run(BeginScheduledReadRunInput {
            owner,
            job_id: job_id.clone(),
            slot_key: slot_key.clone(),
            host_id: host_id.clone(),
            host_epoch,
            chrome_available,
        })?;
        if !hold_in_flight {
            db.finish_personal_scheduled_read_run(
                &job_id,
                &slot_key,
                &host_id,
                host_epoch,
                if std::env::var_os("AF_REVERT").is_some_and(|v| v.to_str() == Some("2669")) {
                    "completed"
                } else {
                    "failed"
                },
                if std::env::var_os("AF_REVERT").is_some_and(|v| v.to_str() == Some("2669")) {
                    None
                } else {
                    Some(READER_UNAVAILABLE)
                },
            )?;
            run.status =
                if std::env::var_os("AF_REVERT").is_some_and(|v| v.to_str() == Some("2669")) {
                    "completed"
                } else {
                    "failed"
                }
                .to_string();
        }
        Ok((job, run))
    })
    .await;

    match res {
        Ok((_, run)) if run.status == "failed" => json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            READER_UNAVAILABLE,
            "Nothing was read: this server has no reader for scheduled reads",
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Ok((job, run)) => json_response_opts(
            if std::env::var_os("AF_REVERT").is_some_and(|v| v.to_str() == Some("2669"))
                && run.status == "completed"
            {
                StatusCode::OK
            } else {
                StatusCode::ACCEPTED
            },
            &json!({
                "ok": true,
                "status": run.status,
                "jobId": job.job_id,
                "operation": job.operation,
                "run": run,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(DbError::Conflict {
            code: "chrome_missing",
            message,
        }) => json_error_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            "chrome_missing",
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_err_reply(ctx, err),
    }
}
