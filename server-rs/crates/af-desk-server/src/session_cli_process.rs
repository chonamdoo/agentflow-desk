use std::sync::Arc;
use std::time::Duration;

use af_desk_db::af_attach_worker_sessions::AttachWorkerSupervisor;
use af_desk_db::session_cli_processes::{RecordSessionCliProcessInput, SessionCliProcessRecord};
use af_desk_db::{DbError, DeskDb};
use af_qa_node::process_identity::{
    RestartReapOutcome, VerifiedCliProcessIdentity, capture_verified_cli_process_identity,
    probe_verified_cli_process_state, reap_verified_cli_process_group_async,
};

use crate::cli_turn_types::CliTurnError;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::providers::drivers::{
    CliProcessRecorder, CliProcessTrackFuture, TrackedCliProcessGuard,
};
use crate::session_state::SessionRuntimeState;

const RESTART_REAP_GRACE: Duration = Duration::from_secs(2);
const CLEAR_REAP_POLL_INTERVAL: Duration = Duration::from_millis(25);
const CLEAR_REAP_POLL_WINDOW: Duration = Duration::from_millis(250);
const BOOT_WAIT_INTERVAL: Duration = Duration::from_secs(1);

pub fn capture_attach_supervisor(pid: u32) -> Option<AttachWorkerSupervisor> {
    capture_verified_cli_process_identity(pid).map(|identity| AttachWorkerSupervisor {
        pid: i64::from(identity.pid),
        pgid: i64::from(identity.pgid),
        start_time: identity.start_time,
        boot_id: identity.boot_id,
    })
}

pub fn attach_supervisor_is_gone(supervisor: &AttachWorkerSupervisor) -> bool {
    let (Ok(pid), Ok(pgid)) = (
        u32::try_from(supervisor.pid),
        u32::try_from(supervisor.pgid),
    ) else {
        return false;
    };
    match probe_verified_cli_process_state(&VerifiedCliProcessIdentity {
        pid,
        pgid,
        start_time: supervisor.start_time.clone(),
        boot_id: supervisor.boot_id.clone(),
    }) {
        RestartReapOutcome::Reaped
        | RestartReapOutcome::AlreadyGone
        | RestartReapOutcome::ClearMismatch => true,
        RestartReapOutcome::UnprovableAlive => false,
    }
}

pub(crate) fn tracker(
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    session_id: String,
    turn_id: String,
) -> crate::providers::drivers::CliProcessTracker {
    crate::providers::drivers::CliProcessTracker::new(Arc::new(SessionCliProcessRecorder {
        db,
        realtime,
        session_id,
        turn_id,
    }))
}

#[derive(Clone)]
struct SessionCliProcessRecorder {
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    session_id: String,
    turn_id: String,
}

impl CliProcessRecorder for SessionCliProcessRecorder {
    fn record_spawned(
        &self,
        child_pid: u32,
    ) -> CliProcessTrackFuture<Result<Box<dyn TrackedCliProcessGuard>, CliTurnError>> {
        let recorder = self.clone();
        Box::pin(async move {
            record_spawned_cli_process_inner(recorder, child_pid)
                .await
                .map(|rec| Box::new(rec) as Box<dyn TrackedCliProcessGuard>)
        })
    }

    fn keep_unfinished_answer(&self, answer: String) -> CliProcessTrackFuture<()> {
        let recorder = self.clone();
        Box::pin(async move {
            let saved = run_db(&recorder.db, move |d| {
                d.record_unfinished_turn_answer(&recorder.session_id, &recorder.turn_id, &answer)
            })
            .await;
            match saved {
                Ok(_) => sync_db_events_and_notify(&recorder.db, &recorder.realtime).await,
                Err(err) => {
                    eprintln!("Failed to keep the answer of an unfinished turn: {err}");
                }
            }
        })
    }
}

struct RecordedCliProcess {
    tracker: SessionCliProcessRecorder,
    ident: VerifiedCliProcessIdentity,
}

impl TrackedCliProcessGuard for RecordedCliProcess {
    fn clear_if_gone(self: Box<Self>) -> CliProcessTrackFuture<bool> {
        Box::pin(clear_spawned_cli_process_if_gone_inner(*self))
    }
}

async fn record_spawned_cli_process_inner(
    tracker: SessionCliProcessRecorder,
    pid: u32,
) -> Result<RecordedCliProcess, CliTurnError> {
    let ident = tokio::task::spawn_blocking(move || capture_verified_cli_process_identity(pid))
        .await
        .map_err(|err| {
            CliTurnError::new(
                "cli_tracking_failed",
                format!("Failed to capture CLI process identity: {err}"),
            )
        })?
        .ok_or_else(|| {
            CliTurnError::new(
                "cli_tracking_failed",
                "Failed to capture CLI process identity.",
            )
        })?;
    let db = Arc::clone(&tracker.db);
    let sid = tracker.session_id.clone();
    let tid = tracker.turn_id.clone();
    let ident_for_db = ident.clone();
    run_db(&db, move |d| {
        d.record_session_cli_process(&RecordSessionCliProcessInput {
            session_id: &sid,
            turn_id: &tid,
            cli_pid: ident_for_db.pid,
            cli_pgid: ident_for_db.pgid,
            cli_start_time: ident_for_db.start_time.as_deref(),
            cli_boot_id: ident_for_db.boot_id.as_deref(),
        })
    })
    .await
    .map_err(|err| {
        eprintln!("session_cli_process record error: {err}");
        match err {
            DbError::Conflict { code, message } => CliTurnError::new(code, message),
            other => CliTurnError::new(
                "cli_tracking_failed",
                format!("Failed to record CLI process: {other}"),
            ),
        }
    })?;
    Ok(RecordedCliProcess { tracker, ident })
}

async fn clear_spawned_cli_process_if_gone_inner(rec: RecordedCliProcess) -> bool {
    let ident = rec.ident;
    let probe = |id: VerifiedCliProcessIdentity| async move {
        tokio::task::spawn_blocking(move || probe_verified_cli_process_state(&id))
            .await
            .unwrap_or(RestartReapOutcome::UnprovableAlive)
    };
    let mut outcome = probe(ident.clone()).await;
    if outcome == RestartReapOutcome::UnprovableAlive {
        let deadline = tokio::time::Instant::now() + CLEAR_REAP_POLL_WINDOW;
        while outcome == RestartReapOutcome::UnprovableAlive {
            let now = tokio::time::Instant::now();
            if now >= deadline {
                break;
            }
            tokio::time::sleep(CLEAR_REAP_POLL_INTERVAL.min(deadline - now)).await;
            outcome = probe(ident.clone()).await;
        }
    }
    let sid = rec.tracker.session_id;
    let tid = rec.tracker.turn_id;
    let pid = ident.pid;
    if outcome != RestartReapOutcome::UnprovableAlive {
        let _ = run_db(&rec.tracker.db, move |d| {
            d.clear_session_cli_process(&sid, &tid, Some(pid))
        })
        .await;
        true
    } else {
        let _ = run_db(&rec.tracker.db, move |d| {
            d.mark_session_cli_process_unverified(&sid, &tid, pid)
        })
        .await;
        false
    }
}

fn record_to_identity(row: &SessionCliProcessRecord) -> Option<VerifiedCliProcessIdentity> {
    let pid = u32::try_from(row.cli_pid).ok()?;
    let pgid = u32::try_from(row.cli_pgid).ok()?;
    Some(VerifiedCliProcessIdentity {
        pid,
        pgid,
        start_time: row.cli_start_time.clone(),
        boot_id: row.cli_boot_id.clone(),
    })
}

async fn reconcile_single_record(
    db: &Arc<DeskDb>,
    row: &SessionCliProcessRecord,
    allow_signal: bool,
) -> RestartReapOutcome {
    let sid = row.session_id.clone();
    let tid = row.turn_id.clone();
    let Some(ident) = record_to_identity(row) else {
        let _ = run_db(db, move |d| d.clear_session_cli_process(&sid, &tid, None)).await;
        return RestartReapOutcome::ClearMismatch;
    };
    let pid = ident.pid;
    let outcome = if allow_signal {
        reap_verified_cli_process_group_async(&ident, RESTART_REAP_GRACE).await
    } else {
        tokio::task::spawn_blocking(move || probe_verified_cli_process_state(&ident))
            .await
            .unwrap_or(RestartReapOutcome::UnprovableAlive)
    };
    match outcome {
        RestartReapOutcome::Reaped
        | RestartReapOutcome::AlreadyGone
        | RestartReapOutcome::ClearMismatch => {
            let _ = run_db(db, move |d| {
                d.clear_session_cli_process(&sid, &tid, Some(pid))
            })
            .await;
        }
        RestartReapOutcome::UnprovableAlive => {
            if row.unverified_at.is_none() {
                let _ = run_db(db, move |d| {
                    d.mark_session_cli_process_unverified(&sid, &tid, pid)
                })
                .await;
            }
        }
    }
    outcome
}

async fn reconcile_boot_records(db: &Arc<DeskDb>, rows: Vec<SessionCliProcessRecord>) {
    let mut set = tokio::task::JoinSet::new();
    for row in rows {
        let db = Arc::clone(db);
        set.spawn(async move {
            reconcile_single_record(&db, &row, true).await;
        });
    }
    while set.join_next().await.is_some() {}
}

pub async fn reconcile_orphaned_session_cli_processes_on_boot(db: &Arc<DeskDb>) {
    let rows = match run_db(db, |d| d.list_session_cli_processes(None)).await {
        Ok(rows) => rows,
        Err(err) => {
            eprintln!("session_cli_process boot reconcile warning: {err}");
            return;
        }
    };
    reconcile_boot_records(db, rows).await;
}

pub async fn spawn_boot_reconcile_when_normal(db: Arc<DeskDb>, state: Arc<SessionRuntimeState>) {
    let rows = match run_db(&db, |d| d.list_session_cli_processes(None)).await {
        Ok(rows) => rows,
        Err(err) => {
            eprintln!("session_cli_process boot reconcile warning: {err}");
            return;
        }
    };
    tokio::spawn(async move {
        while state.current_host_mode() != af_protocol::host_mode::HostMode::Normal {
            let Some(mut shutdown) = state.subscribe_shutdown() else {
                tokio::time::sleep(BOOT_WAIT_INTERVAL).await;
                continue;
            };
            if *shutdown.borrow() {
                return;
            }
            let keep_waiting = tokio::select! {
                _ = tokio::time::sleep(BOOT_WAIT_INTERVAL) => true,
                _ = shutdown.changed() => false,
            };
            if !keep_waiting {
                return;
            }
        }
        reconcile_boot_records(&db, rows).await;
        crate::cut_turn_usage::recover_cut_turns(&db, None).await;
    });
}

pub async fn try_refresh_unverified_for_session(
    db: &Arc<DeskDb>,
    session_id: &str,
) -> Result<bool, DbError> {
    settle_unverified_for_session(db, session_id, false).await
}

pub async fn try_refresh_unverified_for_session_turn_prefix(
    db: &Arc<DeskDb>,
    session_id: &str,
    turn_id_prefix: &str,
) -> Result<bool, DbError> {
    if turn_id_prefix.is_empty() {
        return Ok(false);
    }
    let prefix = format!("{turn_id_prefix}:");
    let sid = session_id.to_string();
    let rows = run_db(db, move |d| d.list_session_cli_processes(Some(&sid))).await?;
    let mut clear = true;
    for row in &rows {
        if row.turn_id.starts_with(&prefix)
            && reconcile_single_record(db, row, false).await == RestartReapOutcome::UnprovableAlive
        {
            clear = false;
        }
    }
    Ok(clear)
}

pub async fn end_unverified_for_session(
    db: &Arc<DeskDb>,
    session_id: &str,
) -> Result<bool, DbError> {
    settle_unverified_for_session(db, session_id, true).await
}

async fn settle_unverified_for_session(
    db: &Arc<DeskDb>,
    session_id: &str,
    allow_signal: bool,
) -> Result<bool, DbError> {
    let sid = session_id.to_string();
    let rows = run_db(db, move |d| d.list_session_cli_processes(Some(&sid))).await?;
    let mut clear = true;
    for row in &rows {
        if row.unverified_at.is_some()
            && reconcile_single_record(db, row, allow_signal).await
                == RestartReapOutcome::UnprovableAlive
        {
            clear = false;
        }
    }
    Ok(clear)
}

pub async fn refresh_unverified_for_session(db: &Arc<DeskDb>, session_id: &str) -> bool {
    try_refresh_unverified_for_session(db, session_id)
        .await
        .unwrap_or(false)
}

pub async fn ensure_session_cli_clear_before_turn(
    db: &Arc<DeskDb>,
    session_id: &str,
    current_turn_id: &str,
) -> bool {
    let sid = session_id.to_string();
    let rows = match run_db(db, move |d| d.list_session_cli_processes(Some(&sid))).await {
        Ok(rows) => rows,
        Err(err) => {
            eprintln!("session_cli_process pre-turn check warning: {err}");
            return false;
        }
    };
    for row in &rows {
        let allow_signal = row.unverified_at.is_none() && row.turn_id != current_turn_id;
        if reconcile_single_record(db, row, allow_signal).await
            == RestartReapOutcome::UnprovableAlive
        {
            return false;
        }
    }
    true
}
