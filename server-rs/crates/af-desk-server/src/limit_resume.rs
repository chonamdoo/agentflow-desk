use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use af_desk_db::limit_resume::{
    AppendLimitResumeTurnInput, LimitNotificationCompletion, LimitNotificationReservation,
    LimitPolicyAccess, LimitResumeCheck, LimitResumeMode, LimitResumeReason,
    LimitResumeReservation,
};
use af_desk_db::settings::EffectiveSessionsLimitPolicy;
use af_desk_db::team_budget::{TEAM_BUDGET_SPENT, TEAM_SLOT_FULL, TeamSlot};
use af_desk_db::{DbError, DeskDb, SessionRecord};
use af_protocol::host_mode::HostMode;
use af_protocol::policy::{AutonomyLevel, PolicyDenyReason, StopInput};
use chrono::Utc;
use tokio::sync::watch;

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::orchestration::pm_runtime::{WorkSessionSlot, admit_work_session_for};
use crate::policy_shadow::{TurnProvenance, narrower_autonomy};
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
const RESTART_WAITS: [Duration; 4] = [
    START_GAP,
    Duration::from_secs(15),
    Duration::from_secs(30),
    MAX_WAIT,
];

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

pub enum RestartStep {
    Nothing,
    Started,
    Settled,
    HandedOver(String, String),
    Later(String, String),
}

pub type RestartStepFuture<'a> = Pin<Box<dyn Future<Output = RestartStep> + Send + 'a>>;

pub trait RestartLine: Send + Sync {
    fn continue_next<'a>(
        &'a self,
        runtime: &'a LimitResumeRuntime,
        skipped: Vec<(String, String)>,
    ) -> RestartStepFuture<'a>;
}

pub enum WorkPlace {
    Chat,
    Stopped,
    Full,
    TeamsFull,
    Admitted(WorkSessionSlot),
}

enum NextDueItem {
    Resume(Box<LimitResumeReservation>),
    Notification(Box<LimitNotificationReservation>),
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

pub fn spawn_limit_resume_loop(
    runtime: LimitResumeRuntime,
    restart_line: Arc<dyn RestartLine>,
    mut shutdown: watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let mut queue = LimitResumeQueue {
            restart_line: Some(restart_line),
            ..LimitResumeQueue::default()
        };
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
    restart_checks: HashMap<(String, String), usize>,
    restart_line: Option<Arc<dyn RestartLine>>,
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
        if let Some(line) = self.restart_line.clone() {
            match line.continue_next(runtime, skipped.clone()).await {
                RestartStep::Nothing => {
                    if skipped.is_empty() {
                        self.restart_checks.clear();
                    }
                }
                RestartStep::Started => {
                    return Pause {
                        wait: gap_or(runtime, START_GAP),
                        ends_on_notify: false,
                    };
                }
                RestartStep::Settled => return Pause::at_most(Duration::ZERO),
                RestartStep::HandedOver(session_id, turn_id) => {
                    self.waiting_for_slot.insert(
                        (session_id, turn_id),
                        Instant::now() + gap_or(runtime, MAX_WAIT),
                    );
                    return Pause {
                        wait: gap_or(runtime, START_GAP),
                        ends_on_notify: false,
                    };
                }
                RestartStep::Later(session_id, turn_id) => {
                    let cut = (session_id, turn_id);
                    let checks = self.restart_checks.entry(cut.clone()).or_default();
                    let wait = RESTART_WAITS[(*checks).min(RESTART_WAITS.len() - 1)];
                    *checks += 1;
                    self.waiting_for_slot
                        .insert(cut, Instant::now() + gap_or(runtime, wait));
                    return Pause::at_most(Duration::ZERO);
                }
            }
        }
        let Ok(next_item) = run_db(&runtime.db, move |db| {
            let next_res = db.next_limit_resume_except(&skipped)?;
            let next_notif = db.next_limit_notification_except(&[])?;
            Ok(match (next_res, next_notif) {
                (Some(res), Some(notif)) => {
                    if notif.notify_at <= res.resume_at {
                        Some(NextDueItem::Notification(Box::new(notif)))
                    } else {
                        Some(NextDueItem::Resume(Box::new(res)))
                    }
                }
                (Some(res), None) => Some(NextDueItem::Resume(Box::new(res))),
                (None, Some(notif)) => Some(NextDueItem::Notification(Box::new(notif))),
                (None, None) => None,
            })
        })
        .await
        else {
            return Pause::at_most(until_retry);
        };
        let Some(item) = next_item else {
            return Pause::at_most(until_retry);
        };
        let due_at = match &item {
            NextDueItem::Resume(reservation) => reservation.resume_at,
            NextDueItem::Notification(notification) => notification.notify_at,
        };
        let remaining = due_at
            .signed_duration_since(Utc::now())
            .to_std()
            .unwrap_or(Duration::ZERO);
        if !remaining.is_zero() {
            return Pause::at_most(remaining.min(until_retry));
        }
        match item {
            NextDueItem::Notification(notification) => {
                match deliver_notification(runtime, &notification).await {
                    Attempt::Settled | Attempt::Started => Pause::at_most(Duration::ZERO),
                    Attempt::Held | Attempt::Full => Pause::at_most(MAX_WAIT),
                }
            }
            NextDueItem::Resume(reservation) => match resume(runtime, &reservation).await {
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
            },
        }
    }
}

fn gap_or(runtime: &LimitResumeRuntime, default: Duration) -> Duration {
    resolve_session_auto_retry_delays_override(&runtime.state)
        .and_then(|delays| delays.first().copied())
        .unwrap_or(default)
}

pub async fn find_work_place(
    runtime: &LimitResumeRuntime,
    session_id: &str,
    pm_enabled: bool,
) -> Result<WorkPlace, DbError> {
    let lookup = session_id.to_string();
    let (task, team_slot) = run_db(&runtime.db, move |db| {
        Ok((
            db.pm_work_task_for_session(&lookup)?,
            db.team_slot(&lookup)?,
        ))
    })
    .await?;
    if team_slot == TeamSlot::Full {
        return Ok(WorkPlace::TeamsFull);
    }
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

async fn wait_for_team_slot(runtime: &LimitResumeRuntime, reservation: &LimitResumeReservation) {
    crate::held_queue::tell_waiting_for_team_slot(
        &runtime.db,
        &runtime.realtime,
        &reservation.session_id,
        &reservation.failed_turn_id,
    )
    .await;
}

async fn deliver_notification(
    runtime: &LimitResumeRuntime,
    notification: &LimitNotificationReservation,
) -> Attempt {
    let policy_guard = runtime.state.env.limit_resume_policy_lock.lock().await;
    let session_lock = runtime.state.session_lock(&notification.session_id);
    let session_guard = session_lock.lock().await;
    if runtime.state.current_host_mode() != HostMode::Normal {
        drop(session_guard);
        drop(policy_guard);
        return Attempt::Held;
    }
    let sid = notification.session_id.clone();
    let tid = notification.failed_turn_id.clone();
    let data_dir = runtime.data_dir.clone();
    let completion = run_db(&runtime.db, move |db| {
        let access = crate::session_extensions::limit_policy_access(db, &data_dir);
        db.complete_limit_notification(&sid, &tid, Utc::now(), access, next_turn_account)
    })
    .await;
    let attempt = match completion {
        Ok(LimitNotificationCompletion::Notified { .. }) => {
            drop(session_guard);
            drop(policy_guard);
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            return Attempt::Settled;
        }
        Ok(LimitNotificationCompletion::AlreadyNotified { .. }) => Attempt::Settled,
        Ok(LimitNotificationCompletion::Refused(reason)) => {
            let sid_c = notification.session_id.clone();
            let tid_c = notification.failed_turn_id.clone();
            let closed = run_db(&runtime.db, move |db| {
                db.close_limit_notification(&sid_c, &tid_c, reason)
            })
            .await;
            drop(session_guard);
            drop(policy_guard);
            if closed.is_err() {
                return Attempt::Held;
            }
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            return Attempt::Settled;
        }
        Ok(LimitNotificationCompletion::Gone) => {
            let sid_d = notification.session_id.clone();
            let tid_d = notification.failed_turn_id.clone();
            let discarded = run_db(&runtime.db, move |db| {
                db.discard_limit_notification(&sid_d, &tid_d)
            })
            .await;
            if discarded.is_ok() {
                Attempt::Settled
            } else {
                Attempt::Held
            }
        }
        Ok(LimitNotificationCompletion::Held) | Err(_) => Attempt::Held,
    };
    drop(session_guard);
    drop(policy_guard);
    attempt
}

async fn resume(runtime: &LimitResumeRuntime, reservation: &LimitResumeReservation) -> Attempt {
    let policy_guard = runtime.state.env.limit_resume_policy_lock.lock().await;
    let session_lock = runtime.state.session_lock(&reservation.session_id);
    let session_guard = session_lock.lock().await;
    let (sid, tid) = (
        reservation.session_id.clone(),
        reservation.failed_turn_id.clone(),
    );
    let data_dir = runtime.data_dir.clone();
    let check = run_db(&runtime.db, move |db| {
        let mode = match crate::session_extensions::effective_sessions_limit_policy(db, &data_dir) {
            EffectiveSessionsLimitPolicy::Active {
                limit_resume_mode, ..
            } => crate::session_extensions::to_db_limit_resume_mode(limit_resume_mode),
            EffectiveSessionsLimitPolicy::Withheld(_) => return Ok(None),
        };
        let checked =
            db.check_limit_resume_for_mode(&sid, &tid, Utc::now(), mode, next_turn_account)?;
        Ok(Some((mode, checked)))
    })
    .await;
    let (db_mode, session) = match check {
        Ok(Some((mode, LimitResumeCheck::Ready(session)))) => (mode, session),
        Ok(Some((_, LimitResumeCheck::Refused(LimitResumeReason::PolicyDenied)))) => {
            return close_for_spent_team(runtime, reservation).await;
        }
        Ok(Some((_, LimitResumeCheck::Refused(reason)))) => {
            let res = close(runtime, reservation, reason).await;
            drop(session_guard);
            drop(policy_guard);
            return res;
        }
        Ok(Some((_, LimitResumeCheck::Gone))) => {
            let res = discard(runtime, reservation).await;
            drop(session_guard);
            drop(policy_guard);
            return res;
        }
        Ok(None) | Err(_) => {
            drop(session_guard);
            drop(policy_guard);
            return Attempt::Held;
        }
    };
    let provenance =
        TurnProvenance::decode(&reservation.provenance).unwrap_or_else(TurnProvenance::narrowest);
    let (provider, pm_enabled) = match authorize(runtime, reservation, db_mode, provenance).await {
        Ok(Ok(authorized)) => authorized,
        Ok(Err(ResumeDenial::HostHeld)) | Err(_) => {
            drop(session_guard);
            drop(policy_guard);
            return Attempt::Held;
        }
        Ok(Err(ResumeDenial::Refused(reason))) => {
            let res = close(runtime, reservation, reason).await;
            drop(session_guard);
            drop(policy_guard);
            return res;
        }
    };
    let is_updating = !session.is_af_bound()
        && runtime
            .state
            .env
            .provider_update
            .is_provider_id_updating(&provider);
    let spent_sid = reservation.session_id.clone();
    match run_db(&runtime.db, move |db| db.is_team_spent(&spent_sid)).await {
        Ok(false) => {}
        Ok(true) => {
            let res = close_for_spent_team(runtime, reservation).await;
            drop(session_guard);
            drop(policy_guard);
            return res;
        }
        Err(_) => {
            drop(session_guard);
            drop(policy_guard);
            return Attempt::Held;
        }
    }
    let (sid, tid) = (
        reservation.session_id.clone(),
        reservation.failed_turn_id.clone(),
    );
    let slot = match find_work_place(runtime, &reservation.session_id, pm_enabled).await {
        Ok(WorkPlace::Chat) => None,
        Ok(WorkPlace::Admitted(slot)) => Some(slot),
        Ok(WorkPlace::Stopped) => {
            let res = close(runtime, reservation, LimitResumeReason::Stopped).await;
            drop(session_guard);
            drop(policy_guard);
            return res;
        }
        Ok(WorkPlace::TeamsFull) => {
            wait_for_team_slot(runtime, reservation).await;
            drop(session_guard);
            drop(policy_guard);
            return Attempt::Full;
        }
        Ok(WorkPlace::Full) => {
            drop(session_guard);
            drop(policy_guard);
            return Attempt::Full;
        }
        Err(_) => {
            drop(session_guard);
            drop(policy_guard);
            return Attempt::Held;
        }
    };
    let admitted = run_db(&runtime.db, move |db| {
        let turn = db.append_limit_resume_turn_with_access(AppendLimitResumeTurnInput {
            session_id: &sid,
            failed_turn_id: &tid,
            prompt: RESUME_PROMPT,
            now: Utc::now(),
            policy: LimitPolicyAccess::Mode(db_mode),
            account_of: next_turn_account,
        })?;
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
            drop(session_guard);
            drop(policy_guard);
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            return Attempt::Settled;
        }
        Err(DbError::Conflict {
            code: "limit_resume_gone",
            ..
        }) => {
            drop(session_guard);
            drop(policy_guard);
            return Attempt::Settled;
        }
        Err(DbError::Conflict {
            code: TEAM_SLOT_FULL,
            ..
        }) => {
            wait_for_team_slot(runtime, reservation).await;
            drop(session_guard);
            drop(policy_guard);
            return Attempt::Full;
        }
        Err(DbError::Conflict {
            code: TEAM_BUDGET_SPENT,
            ..
        }) => {
            let res = close_for_spent_team(runtime, reservation).await;
            drop(session_guard);
            drop(policy_guard);
            return res;
        }
        Err(DbError::Conflict {
            code: "limit_resume_policy_unavailable",
            ..
        }) => {
            drop(session_guard);
            drop(policy_guard);
            return Attempt::Held;
        }
        Err(
            DbError::Conflict { .. }
            | DbError::NotFound { .. }
            | DbError::InvalidInput { .. }
            | DbError::Forbidden { .. },
        ) => {
            let res = close(runtime, reservation, LimitResumeReason::PolicyDenied).await;
            drop(session_guard);
            drop(policy_guard);
            return res;
        }
        Err(_) => {
            drop(session_guard);
            drop(policy_guard);
            return Attempt::Held;
        }
    };
    drop(session_guard);
    drop(policy_guard);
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

async fn close_for_spent_team(
    runtime: &LimitResumeRuntime,
    reservation: &LimitResumeReservation,
) -> Attempt {
    let reservation = reservation.clone();
    match run_db(&runtime.db, move |db| {
        db.close_limit_resume_for_spent_team(&reservation)
    })
    .await
    {
        Ok(true) => {
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            Attempt::Settled
        }
        Ok(false) | Err(_) => Attempt::Held,
    }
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

pub enum LimitResumePolicyCheckError {
    SettingsUnreadable,
    HeadroomConfirmed,
    PolicyDenied(PolicyDenyReason),
    Db(DbError),
}

pub fn authorize_session_for_limit_resume_on_db(
    db: &DeskDb,
    data_dir: &Path,
    host_mode: HostMode,
    session_id: &str,
    reserved_epoch: Option<i64>,
    provenance: TurnProvenance,
) -> Result<String, LimitResumePolicyCheckError> {
    let session = db
        .get_session(session_id)
        .map_err(LimitResumePolicyCheckError::Db)?;
    if session_has_headroom_selection_confirmed(session.start_meta.as_ref()) {
        return Err(LimitResumePolicyCheckError::HeadroomConfirmed);
    }
    let (is_estop, _, epoch) = db
        .get_estop_state()
        .map_err(LimitResumePolicyCheckError::Db)?;
    let epoch_moved =
        reserved_epoch.is_some_and(|reserved| !session.is_af_bound() && epoch != reserved);
    authorize_turn_on_db(
        (db, data_dir),
        host_mode,
        &session,
        provenance,
        is_estop || epoch_moved,
        None,
    )
}

pub fn authorize_unattended_turn_on_db(
    db: &DeskDb,
    data_dir: &Path,
    host_mode: HostMode,
    session: &SessionRecord,
    provenance: TurnProvenance,
    autonomy_cap: AutonomyLevel,
) -> Result<String, LimitResumePolicyCheckError> {
    authorize_turn_on_db(
        (db, data_dir),
        host_mode,
        session,
        provenance,
        false,
        Some(autonomy_cap),
    )
}

fn authorize_turn_on_db(
    (db, data_dir): (&DeskDb, &Path),
    host_mode: HostMode,
    session: &SessionRecord,
    provenance: TurnProvenance,
    is_stopped: bool,
    autonomy_cap: Option<AutonomyLevel>,
) -> Result<String, LimitResumePolicyCheckError> {
    let settings = db
        .provider_settings_for_limit_resume_check(data_dir)
        .map_err(|_| LimitResumePolicyCheckError::SettingsUnreadable)?;
    let raw = resolve_raw_session_autonomy_on_db(db, &settings, session);
    let mut autonomy = crate::policy_shadow::build_session_autonomy_input(
        db,
        &settings,
        session,
        &raw,
        session.model.as_deref(),
        Some(provenance),
    );
    if let Some(cap) = autonomy_cap {
        autonomy.requested = narrower_autonomy(autonomy.requested, cap);
    }
    let write_targets =
        crate::policy_shadow::resolve_session_write_targets_on_db(db, session, &autonomy);
    let (scope_paused, project_paused) =
        crate::policy_shadow::resolve_unattended_automation_retry_stop_flags_with_settings(
            db, &settings, session, provenance,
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
    )
    .map_err(LimitResumePolicyCheckError::Db)?;
    let enforced = crate::policy_shadow::enforce_provider_policy_from_settings(
        &settings,
        crate::policy_shadow::ProviderPolicyStopParams {
            stop: StopInput {
                host_mode,
                estop: is_stopped,
                scope_paused,
                project_paused,
            },
            data_dir,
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
    )
    .map_err(LimitResumePolicyCheckError::PolicyDenied)?;
    if enforced.resolved_model.provider.is_empty() {
        return Err(LimitResumePolicyCheckError::PolicyDenied(
            PolicyDenyReason::ProviderDisabled,
        ));
    }
    Ok(enforced.resolved_model.provider)
}

async fn authorize(
    runtime: &LimitResumeRuntime,
    reservation: &LimitResumeReservation,
    db_mode: LimitResumeMode,
    provenance: TurnProvenance,
) -> Result<Result<(String, bool), ResumeDenial>, DbError> {
    let host_mode = runtime.state.current_host_mode();
    let data_dir = runtime.data_dir.clone();
    let session_id = reservation.session_id.clone();
    let reserved_epoch = reservation.estop_epoch;
    let single_exec_grant = reservation.single_exec_grant;
    run_db(&runtime.db, move |db| {
        let mode_allowed = match db_mode {
            LimitResumeMode::AutoResume => true,
            LimitResumeMode::Notify => single_exec_grant,
            LimitResumeMode::Manual => false,
        };
        if !mode_allowed {
            return Ok(Err(ResumeDenial::Refused(LimitResumeReason::SettingOff)));
        }
        match authorize_session_for_limit_resume_on_db(
            db,
            &data_dir,
            host_mode,
            &session_id,
            Some(reserved_epoch),
            provenance,
        ) {
            Ok(provider) => Ok(Ok((
                provider,
                crate::capability::pm_work_tasks_enabled_for_data_dir(Some(&data_dir)),
            ))),
            Err(LimitResumePolicyCheckError::SettingsUnreadable) => Ok(Err(ResumeDenial::HostHeld)),
            Err(LimitResumePolicyCheckError::HeadroomConfirmed) => {
                Ok(Err(ResumeDenial::Refused(LimitResumeReason::PolicyDenied)))
            }
            Err(LimitResumePolicyCheckError::PolicyDenied(reason)) => Ok(Err(reason.into())),
            Err(LimitResumePolicyCheckError::Db(err)) => Err(err),
        }
    })
    .await
}
