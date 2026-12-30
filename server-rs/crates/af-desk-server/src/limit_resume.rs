use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::limit_resume::{LimitResumeCheck, LimitResumeReason, LimitResumeReservation};
use af_desk_db::settings::try_read_settings_json;
use af_desk_db::{DbError, DeskDb, read_sessions_settings};
use af_protocol::policy::{PolicyDenyReason, StopInput};
use chrono::Utc;
use tokio::sync::watch;

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::orchestration::pm_runtime::{WorkSessionSlot, admit_work_session_for};
use crate::policy_shadow::TurnProvenance;
use crate::provider_headroom::session_has_headroom_selection_confirmed;
use crate::provider_update::{
    PROVIDER_UPDATE_IN_PROGRESS_CODE, PROVIDER_UPDATE_IN_PROGRESS_MESSAGE,
};
pub use crate::session_extensions::{PendingLimitResume, known_reset};
use crate::session_runner::{
    SpawnTurnParams, next_turn_account, resolve_raw_session_autonomy_on_db,
    resolve_session_auto_retry_delays_override, spawn_session_turn_with_provenance,
};
use crate::session_state::SessionRuntimeState;
use crate::turn_wake::TurnWake;

pub const RESUME_PROMPT: &str =
    "Previous turn stopped (usage limit reached); continue where you left off.";
const START_GAP: Duration = Duration::from_secs(5);
const MAX_WAIT: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct LimitResumeRuntime {
    pub db: Arc<DeskDb>,
    pub state: Arc<SessionRuntimeState>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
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

pub struct Pause {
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

pub fn spawn_limit_resume_loop(runtime: LimitResumeRuntime, mut shutdown: watch::Receiver<bool>) {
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
pub struct LimitResumeQueue {
    waiting_for_slot: HashMap<(String, String), Instant>,
}

impl LimitResumeQueue {
    pub async fn run_next(&mut self, runtime: &LimitResumeRuntime) -> Pause {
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

fn gap_or(runtime: &LimitResumeRuntime, default: Duration) -> Duration {
    resolve_session_auto_retry_delays_override(&runtime.state)
        .and_then(|delays| delays.first().copied())
        .unwrap_or(default)
}

async fn find_work_place(
    runtime: &LimitResumeRuntime,
    session_id: &str,
    pm_enabled: bool,
) -> Result<WorkPlace, DbError> {
    let lookup = session_id.to_string();
    let task = run_db(&runtime.db, move |db| db.pm_work_task_for_session(&lookup)).await?;
    let Some(task) = task else {
        return Ok(WorkPlace::Chat);
    };
    if !pm_enabled {
        return Ok(WorkPlace::Stopped);
    }
    Ok(
        admit_work_session_for(&runtime.db, &runtime.state, &runtime.data_dir, &task.slice)
            .await
            .map_or(WorkPlace::Full, WorkPlace::Admitted),
    )
}

async fn resume(runtime: &LimitResumeRuntime, reservation: &LimitResumeReservation) -> Attempt {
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
    let (provider, pm_enabled) = match authorize(runtime, reservation, provenance).await {
        Ok(Ok(authorized)) => authorized,
        Ok(Err(ResumeDenial::HostHeld)) | Err(_) => return Attempt::Held,
        Ok(Err(ResumeDenial::Refused(reason))) => return close(runtime, reservation, reason).await,
    };
    let is_updating = !session.is_af_bound()
        && runtime
            .state
            .env
            .provider_update
            .is_provider_id_updating(&provider);
    let (sid, tid) = (
        reservation.session_id.clone(),
        reservation.failed_turn_id.clone(),
    );
    let slot = match find_work_place(runtime, &reservation.session_id, pm_enabled).await {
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
    runtime: &LimitResumeRuntime,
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

async fn discard(runtime: &LimitResumeRuntime, reservation: &LimitResumeReservation) -> Attempt {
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
    runtime: &LimitResumeRuntime,
    reservation: &LimitResumeReservation,
    provenance: TurnProvenance,
) -> Result<Result<(String, bool), ResumeDenial>, DbError> {
    let host_mode = runtime.state.current_host_mode();
    let data_dir = runtime.data_dir.clone();
    let session_id = reservation.session_id.clone();
    let reserved_epoch = reservation.estop_epoch;
    run_db(&runtime.db, move |db| {
        let Ok(settings) = try_read_settings_json(&data_dir) else {
            return Ok(Err(ResumeDenial::HostHeld));
        };
        if !read_sessions_settings(&settings).auto_retry {
            return Ok(Err(ResumeDenial::Refused(LimitResumeReason::SettingOff)));
        }
        let session = db.get_session(&session_id)?;
        if session_has_headroom_selection_confirmed(session.start_meta.as_ref()) {
            return Ok(Err(ResumeDenial::Refused(LimitResumeReason::PolicyDenied)));
        }
        let Some(seeded) =
            crate::policy_shadow::seed_provider_policy_logged(db, &data_dir, "usage_limit_retry")
        else {
            return Ok(Err(ResumeDenial::HostHeld));
        };
        let settings = af_desk_db::settings::project_settings_for_read(&seeded);
        if !read_sessions_settings(&settings).auto_retry {
            return Ok(Err(ResumeDenial::Refused(LimitResumeReason::SettingOff)));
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
            crate::policy_shadow::resolve_unattended_automation_retry_stop_flags_with_settings(
                db, &settings, &session, provenance,
            );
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
        let enforced = crate::policy_shadow::enforce_provider_policy_from_settings(
            &settings,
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
            Ok(enforced) => Ok((
                enforced.resolved_model.provider,
                crate::capability::pm_work_tasks_enabled(Some(&settings)),
            )),
            Err(reason) => Err(reason.into()),
        })
    })
    .await
}
