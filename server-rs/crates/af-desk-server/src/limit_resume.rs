use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::limit_resume::{
    LimitResumeCheck, LimitResumeReason, LimitResumeRequest, LimitResumeReservation,
    LimitResumeTarget,
};
use af_desk_db::{DbError, DeskDb, read_sessions_settings, read_settings_json};
use af_protocol::policy::{PolicyDenyReason, StopInput};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;
use tokio::sync::watch;

use crate::account_failover::extract_reset_hint;
use crate::automation_engine::AutomationRuntime;
use crate::event_hub::sync_db_events_and_notify;
use crate::orchestration::pm_runtime::{DeskPmBackend, WorkSessionSlot};
use crate::orchestration::role_wake::TurnWake;
use crate::policy_shadow::TurnProvenance;
use crate::provider_headroom::session_has_headroom_selection_confirmed;
use crate::provider_update::{
    PROVIDER_UPDATE_IN_PROGRESS_CODE, PROVIDER_UPDATE_IN_PROGRESS_MESSAGE,
};
use crate::routes_batch1::run_db;
use crate::session_runner::{
    SpawnTurnParams, next_turn_account, resolve_raw_session_autonomy_on_db,
    resolve_session_auto_retry_delays_override, spawn_session_turn_with_provenance,
};

const RESUME_PROMPT: &str =
    "Previous turn stopped (usage limit reached); continue where you left off.";
const RESET_MARGIN: TimeDelta = TimeDelta::minutes(1);
const MAX_RESET_AGE: TimeDelta = TimeDelta::seconds(5);
const MAX_RESET_AHEAD: TimeDelta = TimeDelta::days(8);
const START_GAP: Duration = Duration::from_secs(5);
const MAX_WAIT: Duration = Duration::from_secs(60);

pub(crate) struct PendingLimitResume {
    pub data_dir: PathBuf,
    pub is_excluded: bool,
    pub resets_at: Option<String>,
    pub target: LimitResumeTarget,
    pub provenance: TurnProvenance,
    pub turn_wake: Option<TurnWake>,
    pub test_delays: Option<Vec<Duration>>,
}

impl PendingLimitResume {
    pub(crate) fn into_request(self) -> LimitResumeRequest {
        LimitResumeRequest {
            resume_at: self.resume_at(Utc::now()),
            provenance: self.provenance.encode(),
            turn_wake: self.turn_wake.as_ref().and_then(TurnWake::encode),
            target: self.target,
        }
    }

    fn resume_at(&self, now: DateTime<Utc>) -> Result<DateTime<Utc>, LimitResumeReason> {
        if !is_auto_retry_on(&self.data_dir) {
            return Err(LimitResumeReason::SettingOff);
        }
        if self.is_excluded {
            return Err(LimitResumeReason::PolicyDenied);
        }
        let reset = self
            .resets_at
            .as_deref()
            .and_then(|raw| DateTime::parse_from_rfc3339(raw.trim()).ok())
            .map(|at| at.with_timezone(&Utc))
            .filter(|at| *at >= now - MAX_RESET_AGE && *at <= now + MAX_RESET_AHEAD)
            .ok_or(LimitResumeReason::ResetUnknown)?;
        match &self.test_delays {
            None => Ok((reset + RESET_MARGIN).max(now)),
            Some(delays) => delays
                .first()
                .and_then(|delay| TimeDelta::from_std(*delay).ok())
                .map(|delay| now + delay)
                .ok_or(LimitResumeReason::SettingOff),
        }
    }
}

pub(crate) fn known_reset(resets_at: Option<&str>, message: &str) -> Option<String> {
    extract_reset_hint(resets_at, message)
        .filter(|reset| DateTime::parse_from_rfc3339(reset).is_ok())
}

pub(crate) fn view(db: &DeskDb, data_dir: &Path, session_id: &str) -> Result<Value, DbError> {
    db.limit_resume_view(session_id, is_auto_retry_on(data_dir), next_turn_account)
}

fn is_auto_retry_on(data_dir: &Path) -> bool {
    read_sessions_settings(&read_settings_json(data_dir)).auto_retry
}

enum Attempt {
    Started,
    Settled,
    Held,
    Full,
}

enum WorkPlace {
    Chat,
    Stopped,
    Full,
    Admitted(WorkSessionSlot),
}

pub(crate) struct Pause {
    wait: Duration,
    ends_on_notify: bool,
}

impl Pause {
    const fn at_most(wait: Duration) -> Self {
        Self {
            wait,
            ends_on_notify: true,
        }
    }
}

pub(crate) fn spawn_limit_resume_loop(
    runtime: AutomationRuntime,
    mut shutdown: watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let mut queue = LimitResumeQueue::default();
        while !*shutdown.borrow() {
            let pause = queue.run_next(&runtime).await;
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() {
                        break;
                    }
                }
                () = runtime.state.limit_resume_notify.notified(), if pause.ends_on_notify => {}
                () = tokio::time::sleep(pause.wait) => {}
            }
        }
    });
}

#[derive(Default)]
pub(crate) struct LimitResumeQueue {
    waiting_for_slot: HashMap<(String, String), Instant>,
}

impl LimitResumeQueue {
    pub(crate) async fn run_next(&mut self, runtime: &AutomationRuntime) -> Pause {
        let now = Instant::now();
        self.waiting_for_slot.retain(|_, retry_at| *retry_at > now);
        let skipped: Vec<(String, String)> = self.waiting_for_slot.keys().cloned().collect();
        let until_retry = self
            .waiting_for_slot
            .values()
            .map(|retry_at| retry_at.duration_since(now))
            .fold(MAX_WAIT, Duration::min);
        let Ok(Some(reservation)) =
            run_db(&runtime.db, move |db| db.next_limit_resume_except(&skipped)).await
        else {
            return Pause::at_most(until_retry);
        };
        let remaining = reservation
            .resume_at
            .signed_duration_since(Utc::now())
            .to_std()
            .unwrap_or(Duration::ZERO);
        if !remaining.is_zero() {
            return Pause::at_most(remaining.min(until_retry));
        }
        match resume(runtime, &reservation).await {
            Attempt::Started => Pause {
                wait: gap_or(runtime, START_GAP),
                ends_on_notify: false,
            },
            Attempt::Settled => Pause::at_most(Duration::ZERO),
            Attempt::Held => Pause::at_most(MAX_WAIT),
            Attempt::Full => {
                self.waiting_for_slot.insert(
                    (reservation.session_id, reservation.failed_turn_id),
                    Instant::now() + gap_or(runtime, MAX_WAIT),
                );
                Pause::at_most(Duration::ZERO)
            }
        }
    }
}

fn gap_or(runtime: &AutomationRuntime, default: Duration) -> Duration {
    resolve_session_auto_retry_delays_override(&runtime.state)
        .and_then(|delays| delays.first().copied())
        .unwrap_or(default)
}

async fn find_work_place(
    runtime: &AutomationRuntime,
    session_id: &str,
) -> Result<WorkPlace, DbError> {
    let lookup = session_id.to_string();
    let task = run_db(&runtime.db, move |db| db.pm_work_task_for_session(&lookup)).await?;
    let Some(task) = task else {
        return Ok(WorkPlace::Chat);
    };
    if !crate::capability::pm_work_tasks_enabled_for_data_dir(Some(&runtime.data_dir)) {
        return Ok(WorkPlace::Stopped);
    }
    let backend = DeskPmBackend::new(
        Arc::clone(&runtime.db),
        Arc::clone(&runtime.state),
        Arc::clone(&runtime.realtime),
        runtime.data_dir.clone(),
        task.slice.project_id.clone(),
        None,
    );
    Ok(backend
        .admit_work_session(&task.slice)
        .await
        .map_or(WorkPlace::Full, WorkPlace::Admitted))
}

async fn resume(runtime: &AutomationRuntime, reservation: &LimitResumeReservation) -> Attempt {
    let session_lock = runtime.state.session_lock(&reservation.session_id);
    let _guard = session_lock.lock().await;
    let (sid, tid) = (
        reservation.session_id.clone(),
        reservation.failed_turn_id.clone(),
    );
    let check = run_db(&runtime.db, move |db| {
        db.check_limit_resume(&sid, &tid, Utc::now(), next_turn_account)
    })
    .await;
    let session = match check {
        Ok(LimitResumeCheck::Ready(session)) => session,
        Ok(LimitResumeCheck::Refused(reason)) => return close(runtime, reservation, reason).await,
        Ok(LimitResumeCheck::Gone) => return discard(runtime, reservation).await,
        Err(_) => return Attempt::Held,
    };
    let provenance =
        TurnProvenance::decode(&reservation.provenance).unwrap_or_else(TurnProvenance::narrowest);
    let provider = match authorize(runtime, reservation, provenance).await {
        Ok(Ok(provider)) => provider,
        Ok(Err(ResumeDenial::HostHeld)) | Err(_) => return Attempt::Held,
        Ok(Err(ResumeDenial::Refused(reason))) => return close(runtime, reservation, reason).await,
    };
    let is_updating = !session.is_af_bound()
        && runtime
            .state
            .provider_update
            .is_provider_id_updating(&provider);
    let (sid, tid) = (
        reservation.session_id.clone(),
        reservation.failed_turn_id.clone(),
    );
    let slot = match find_work_place(runtime, &reservation.session_id).await {
        Ok(WorkPlace::Chat) => None,
        Ok(WorkPlace::Admitted(slot)) => Some(slot),
        Ok(WorkPlace::Stopped) => {
            return close(runtime, reservation, LimitResumeReason::Stopped).await;
        }
        Ok(WorkPlace::Full) => return Attempt::Full,
        Err(_) => return Attempt::Held,
    };
    let admitted = run_db(&runtime.db, move |db| {
        let turn = db.append_limit_resume_turn(&sid, &tid, RESUME_PROMPT)?;
        let thread_id = turn["threadId"].as_str().unwrap_or(&sid).to_string();
        let turn_id = turn["turnId"].as_str().unwrap_or_default().to_string();
        if is_updating {
            db.fail_session_turn(
                &sid,
                &thread_id,
                &turn_id,
                PROVIDER_UPDATE_IN_PROGRESS_CODE,
                PROVIDER_UPDATE_IN_PROGRESS_MESSAGE,
                None,
            )?;
            return Ok(None);
        }
        Ok(Some((db.get_session(&sid)?, thread_id, turn_id)))
    })
    .await;
    if let Some(slot) = slot {
        slot.release().await;
    }
    let (session, thread_id, turn_id) = match admitted {
        Ok(Some(admitted)) => admitted,
        Ok(None) => {
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            return Attempt::Settled;
        }
        Err(DbError::Conflict {
            code: "limit_resume_gone",
            ..
        }) => return Attempt::Settled,
        Err(
            DbError::Conflict { .. }
            | DbError::NotFound { .. }
            | DbError::InvalidInput { .. }
            | DbError::Forbidden { .. },
        ) => return close(runtime, reservation, LimitResumeReason::PolicyDenied).await,
        Err(_) => return Attempt::Held,
    };
    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
    spawn_session_turn_with_provenance(
        SpawnTurnParams {
            db: Arc::clone(&runtime.db),
            state: Arc::clone(&runtime.state),
            realtime: Arc::clone(&runtime.realtime),
            data_dir: runtime.data_dir.clone(),
            session,
            thread_id,
            turn_id,
            prompt: RESUME_PROMPT.to_string(),
            attachments: Vec::new(),
            is_queued_recovery: false,
            turn_wake: reservation.turn_wake.as_deref().and_then(TurnWake::decode),
        },
        provenance,
    );
    Attempt::Started
}

async fn close(
    runtime: &AutomationRuntime,
    reservation: &LimitResumeReservation,
    reason: LimitResumeReason,
) -> Attempt {
    let (sid, tid) = (
        reservation.session_id.clone(),
        reservation.failed_turn_id.clone(),
    );
    let closed = run_db(&runtime.db, move |db| {
        db.close_limit_resume(&sid, &tid, reason)
    })
    .await;
    if closed.is_err() {
        return Attempt::Held;
    }
    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
    Attempt::Settled
}

async fn discard(runtime: &AutomationRuntime, reservation: &LimitResumeReservation) -> Attempt {
    let (sid, tid) = (
        reservation.session_id.clone(),
        reservation.failed_turn_id.clone(),
    );
    match run_db(&runtime.db, move |db| db.discard_limit_resume(&sid, &tid)).await {
        Ok(()) => Attempt::Settled,
        Err(_) => Attempt::Held,
    }
}

enum ResumeDenial {
    HostHeld,
    Refused(LimitResumeReason),
}

impl From<PolicyDenyReason> for ResumeDenial {
    fn from(reason: PolicyDenyReason) -> Self {
        match reason {
            PolicyDenyReason::HostBootHold => Self::HostHeld,
            PolicyDenyReason::EstopActive
            | PolicyDenyReason::ScopePaused
            | PolicyDenyReason::ProjectPaused => Self::Refused(LimitResumeReason::Stopped),
            _ => Self::Refused(LimitResumeReason::PolicyDenied),
        }
    }
}

async fn authorize(
    runtime: &AutomationRuntime,
    reservation: &LimitResumeReservation,
    provenance: TurnProvenance,
) -> Result<Result<String, ResumeDenial>, DbError> {
    let host_mode = runtime.state.current_host_mode();
    let data_dir = runtime.data_dir.clone();
    let session_id = reservation.session_id.clone();
    let reserved_epoch = reservation.estop_epoch;
    run_db(&runtime.db, move |db| {
        let settings = read_settings_json(&data_dir);
        if !read_sessions_settings(&settings).auto_retry {
            return Ok(Err(ResumeDenial::Refused(LimitResumeReason::SettingOff)));
        }
        let session = db.get_session(&session_id)?;
        if session_has_headroom_selection_confirmed(session.start_meta.as_ref()) {
            return Ok(Err(ResumeDenial::Refused(LimitResumeReason::PolicyDenied)));
        }
        let raw = resolve_raw_session_autonomy_on_db(db, &settings, &session);
        let autonomy = crate::policy_shadow::build_session_autonomy_input(
            db,
            &settings,
            &session,
            &raw,
            session.model.as_deref(),
            Some(provenance),
        );
        let write_targets =
            crate::policy_shadow::resolve_session_write_targets_on_db(db, &session, &autonomy);
        let (is_estop, _, epoch) = db.get_estop_state()?;
        let (scope_paused, project_paused) =
            crate::policy_shadow::resolve_unattended_automation_retry_stop_flags(
                db, &data_dir, &session, provenance,
            );
        crate::policy_shadow::seed_provider_policy_logged(db, &data_dir, "usage_limit_retry");
        let requested_account = crate::policy_shadow::precheck_account(
            db,
            &session.provider,
            session.account_id.as_deref(),
        );
        let account_ready = crate::policy_shadow::is_requested_account_ready_on_db(
            db,
            &session.provider,
            requested_account,
        )?;
        let enforced = crate::policy_shadow::enforce_provider_policy_with_stop(
            crate::policy_shadow::ProviderPolicyStopParams {
                stop: StopInput {
                    host_mode,
                    estop: is_estop || (!session.is_af_bound() && epoch != reserved_epoch),
                    scope_paused,
                    project_paused,
                },
                data_dir: &data_dir,
                provider_contract: crate::policy_shadow::provider_contract_input_on_db(
                    db,
                    &session.provider,
                    session.account_id.as_deref(),
                ),
                requested_provider: &session.provider,
                requested_model: session.model.as_deref(),
                requested_account,
                account_ready,
                backup_accounts: Vec::new(),
                write_targets,
                autonomy,
            },
        );
        Ok(match enforced {
            Ok(enforced) if enforced.resolved_model.provider.is_empty() => {
                Err(ResumeDenial::Refused(LimitResumeReason::PolicyDenied))
            }
            Ok(enforced) => Ok(enforced.resolved_model.provider),
            Err(reason) => Err(reason.into()),
        })
    })
    .await
}
