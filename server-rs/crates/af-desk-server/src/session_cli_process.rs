use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::Duration;

use af_desk_db::af_attach_worker_sessions::AttachWorkerSupervisor;
use af_desk_db::session_cli_processes::{
    FamilyTie, LeftProcess, ProcessGuide, RecordSessionCliProcessInput, SessionCliProcessRecord,
    left_process_guide, left_processes,
};
use af_desk_db::{DbError, DeskDb};
use af_qa_node::process_identity::{
    RestartReapOutcome, VerifiedCliProcessIdentity, capture_verified_cli_process_identity,
    current_boot_id, probe_verified_cli_process_state, reap_verified_cli_process_group_async,
};
use serde_json::{Value, json};
use tokio::sync::{OwnedMutexGuard, watch};

use crate::cli_turn_types::{CliTurnError, pgid_reap_grace_duration};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::process_group::{ProcessRow, list_processes, signal_process};
use crate::providers::drivers::{
    CliProcessRecorder, CliProcessTrackFuture, TrackedCliProcessGuard,
};
use crate::session_state::SessionRuntimeState;

const RESTART_REAP_GRACE: Duration = Duration::from_secs(2);
const CLEAR_REAP_POLL_INTERVAL: Duration = Duration::from_millis(25);
const CLEAR_REAP_POLL_WINDOW: Duration = Duration::from_millis(250);
const BOOT_WAIT_INTERVAL: Duration = Duration::from_secs(1);
const FAMILY_READ_DELAY: Duration = Duration::from_millis(300);
const FAMILY_READ_TRIES: usize = 3;
const FAMILY_POLL_INTERVAL: Duration = Duration::from_millis(50);
const FAMILY_KILLED_WAIT: Duration = Duration::from_millis(500);

type TurnKey = (String, String);

static TURN_LOCKS: LazyLock<Mutex<HashMap<TurnKey, Weak<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Mutex::default);

async fn lock_turn(session_id: &str, turn_id: &str) -> OwnedMutexGuard<()> {
    let key = (session_id.to_string(), turn_id.to_string());
    let lock = {
        let mut locks = TURN_LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
        locks.retain(|_, lock| lock.strong_count() > 0);
        match locks.get(&key).and_then(Weak::upgrade) {
            Some(lock) => lock,
            None => {
                let lock = Arc::default();
                locks.insert(key, Arc::downgrade(&lock));
                lock
            }
        }
    };
    lock.lock_owned().await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Touch {
    Look,
    End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopState {
    Stopped,
    Stopping(Vec<LeftProcess>),
}

impl StopState {
    pub fn of(rows: &[SessionCliProcessRecord]) -> Self {
        if rows.is_empty() {
            Self::Stopped
        } else {
            Self::Stopping(left_processes(rows))
        }
    }

    pub fn is_stopping(&self) -> bool {
        matches!(self, Self::Stopping(_))
    }

    pub fn describe(&self, body: &mut Value) {
        if let Self::Stopping(left) = self {
            body["stopping"] = Value::Bool(true);
            if !left.is_empty() {
                body["leftProcesses"] = json!(left);
                body["howToEnd"] = json!(left_process_guide(ProcessGuide::StopLeft, left));
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct FamilyWatch {
    db: Arc<DeskDb>,
    session_id: String,
    turn_id: String,
    is_waiting: Arc<AtomicBool>,
    has_ended: Arc<watch::Sender<bool>>,
}

impl FamilyWatch {
    pub(crate) fn new(db: &Arc<DeskDb>, session_id: &str, turn_id: &str) -> Self {
        Self {
            db: Arc::clone(db),
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
            is_waiting: Arc::default(),
            has_ended: Arc::new(watch::Sender::new(false)),
        }
    }

    pub(crate) fn end(&self) {
        self.has_ended.send_replace(true);
    }

    pub(crate) fn nudge(&self) {
        let mut has_ended = self.has_ended.subscribe();
        if *has_ended.borrow() || self.is_waiting.swap(true, Ordering::AcqRel) {
            return;
        }
        let watch = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = has_ended.wait_for(|ended| *ended) => return,
                () = tokio::time::sleep(FAMILY_READ_DELAY) => {}
            }
            watch.is_waiting.store(false, Ordering::Release);
            let _turn = lock_turn(&watch.session_id, &watch.turn_id).await;
            if !*has_ended.borrow() {
                read_locked_family(&watch.db, &watch.session_id, &watch.turn_id).await;
            }
        });
    }
}

async fn turn_rows(
    db: &Arc<DeskDb>,
    session_id: &str,
    turn_id: &str,
) -> Result<Vec<SessionCliProcessRecord>, DbError> {
    let sid = session_id.to_string();
    let mut rows = run_db(db, move |d| d.list_session_cli_processes(Some(&sid))).await?;
    rows.retain(|row| row.turn_id == turn_id);
    Ok(rows)
}

async fn read_locked_family(db: &Arc<DeskDb>, session_id: &str, turn_id: &str) {
    match turn_rows(db, session_id, turn_id).await {
        Ok(mut rows) => {
            for row in &mut rows {
                read_family(db, row).await;
            }
        }
        Err(err) => eprintln!("session_cli_process family read warning: {err}"),
    }
}

async fn listed_processes() -> Option<Vec<ProcessRow>> {
    for _ in 0..FAMILY_READ_TRIES {
        if let Some(listed) = list_processes().await {
            return Some(listed);
        }
        tokio::time::sleep(FAMILY_POLL_INTERVAL).await;
    }
    None
}

async fn read_family(db: &Arc<DeskDb>, row: &mut SessionCliProcessRecord) -> bool {
    let Some(listed) = listed_processes().await else {
        return false;
    };
    let family = crate::cli_family::read(row, &listed);
    if family != row.family {
        row.family = family;
        let saved = row.clone();
        let stored = run_db(db, move |d| {
            d.save_session_cli_family(
                &saved.session_id,
                &saved.turn_id,
                saved.cli_pid,
                &saved.family,
            )
        })
        .await;
        if let Err(err) = stored {
            eprintln!("session_cli_process family save warning: {err}");
        }
    }
    true
}

async fn end_family(db: &Arc<DeskDb>, row: &mut SessionCliProcessRecord) -> bool {
    let kill_at = tokio::time::Instant::now() + pgid_reap_grace_duration();
    let mut give_up_at = None;
    let mut told = BTreeSet::new();
    loop {
        if !read_family(db, row).await {
            return false;
        }
        let proven: Vec<u32> = row
            .family
            .iter()
            .filter(|process| process.tie == FamilyTie::Descendant)
            .map(|process| process.pid)
            .collect();
        let now = tokio::time::Instant::now();
        if proven.is_empty() || give_up_at.is_some_and(|at| now >= at) {
            return true;
        }
        let (signal, targets) = if now >= kill_at {
            give_up_at.get_or_insert(now + FAMILY_KILLED_WAIT);
            ("KILL", proven)
        } else {
            let fresh = proven.into_iter().filter(|pid| told.insert(*pid));
            ("TERM", fresh.collect::<Vec<_>>())
        };
        if !targets.is_empty() {
            let _ = tokio::task::spawn_blocking(move || {
                for pid in targets {
                    let _ = signal_process(pid, signal);
                }
            })
            .await;
        }
        tokio::time::sleep(FAMILY_POLL_INTERVAL).await;
    }
}

pub(crate) async fn end_cut_turn(db: &Arc<DeskDb>, session_id: &str, turn_id: &str) {
    match turn_rows(db, session_id, turn_id).await {
        Ok(rows) => {
            for row in &rows {
                reconcile_single_record(db, row, Touch::End).await;
            }
        }
        Err(err) => eprintln!("session_cli_process stop warning: {err}"),
    }
}

async fn stopping_rows(
    db: &Arc<DeskDb>,
    session_id: &str,
) -> Result<Vec<SessionCliProcessRecord>, DbError> {
    let sid = session_id.to_string();
    run_db(db, move |d| d.list_stopping_cli_processes(&sid)).await
}

async fn settle_stopping(
    db: &Arc<DeskDb>,
    session_id: &str,
    touch: Touch,
) -> Result<StopState, DbError> {
    for row in &stopping_rows(db, session_id).await? {
        reconcile_single_record(db, row, touch).await;
    }
    Ok(StopState::of(&stopping_rows(db, session_id).await?))
}

pub async fn check_stop(db: &Arc<DeskDb>, session_id: &str) -> Result<StopState, DbError> {
    settle_stopping(db, session_id, Touch::Look).await
}

pub async fn finish_stop(db: &Arc<DeskDb>, session_id: &str) -> Result<StopState, DbError> {
    settle_stopping(db, session_id, Touch::End).await
}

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
        is_stopping: Arc::default(),
    }))
}

#[derive(Clone)]
struct SessionCliProcessRecorder {
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    session_id: String,
    turn_id: String,
    is_stopping: Arc<AtomicBool>,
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

    fn begin_stop(&self) -> CliProcessTrackFuture<()> {
        let recorder = self.clone();
        Box::pin(async move {
            let stop = tokio::spawn(async move {
                let is_first = !recorder.is_stopping.swap(true, Ordering::AcqRel);
                let _turn = lock_turn(&recorder.session_id, &recorder.turn_id).await;
                if is_first {
                    read_locked_family(&recorder.db, &recorder.session_id, &recorder.turn_id).await;
                }
            });
            if let Err(err) = stop.await {
                eprintln!("session_cli_process stop task failed: {err}");
            }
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
                    crate::session_runner::turn_db_failed();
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
        Box::pin(async move {
            let clear = tokio::spawn(clear_spawned_cli_process_if_gone_inner(*self));
            clear.await.unwrap_or_else(|err| {
                eprintln!("session_cli_process clear task failed: {err}");
                false
            })
        })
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

async fn probed(ident: &VerifiedCliProcessIdentity) -> RestartReapOutcome {
    let ident = ident.clone();
    tokio::task::spawn_blocking(move || probe_verified_cli_process_state(&ident))
        .await
        .unwrap_or(RestartReapOutcome::UnprovableAlive)
}

async fn end_recorded_cli(rec: &RecordedCliProcess) -> bool {
    let tracker = &rec.tracker;
    end_cut_turn(&tracker.db, &tracker.session_id, &tracker.turn_id).await;
    turn_rows(&tracker.db, &tracker.session_id, &tracker.turn_id)
        .await
        .is_ok_and(|rows| rows.is_empty())
}

async fn clear_spawned_cli_process_if_gone_inner(rec: RecordedCliProcess) -> bool {
    if rec.tracker.is_stopping.load(Ordering::Acquire) {
        return end_recorded_cli(&rec).await;
    }
    let ident = rec.ident.clone();
    let mut outcome = probed(&ident).await;
    if outcome == RestartReapOutcome::UnprovableAlive {
        let deadline = tokio::time::Instant::now() + CLEAR_REAP_POLL_WINDOW;
        while outcome == RestartReapOutcome::UnprovableAlive {
            let now = tokio::time::Instant::now();
            if now >= deadline {
                break;
            }
            tokio::time::sleep(CLEAR_REAP_POLL_INTERVAL.min(deadline - now)).await;
            outcome = probed(&ident).await;
        }
    }
    let sid = rec.tracker.session_id.clone();
    let tid = rec.tracker.turn_id.clone();
    let pid = ident.pid;
    let _turn = lock_turn(&sid, &tid).await;
    if rec.tracker.is_stopping.load(Ordering::Acquire) {
        drop(_turn);
        return end_recorded_cli(&rec).await;
    }
    if outcome != RestartReapOutcome::UnprovableAlive {
        let _ = run_db(&rec.tracker.db, move |d| {
            d.clear_session_cli_process(&sid, &tid, Some(pid))
        })
        .await;
        true
    } else {
        if let Ok(rows) = turn_rows(&rec.tracker.db, &sid, &tid).await {
            for mut row in rows {
                row.family.clear();
                read_family(&rec.tracker.db, &mut row).await;
            }
        }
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

fn has_same_boot(row: &SessionCliProcessRecord) -> Option<bool> {
    let recorded = row
        .cli_boot_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())?;
    Some(current_boot_id()? == recorded)
}

async fn reconcile_single_record(
    db: &Arc<DeskDb>,
    row: &SessionCliProcessRecord,
    touch: Touch,
) -> StopState {
    let sid = row.session_id.clone();
    let tid = row.turn_id.clone();
    let _turn = lock_turn(&sid, &tid).await;
    let mut row = match turn_rows(db, &sid, &tid).await {
        Ok(rows) => match rows.into_iter().next() {
            Some(current) if current.cli_pid == row.cli_pid => current,
            Some(replaced) => return StopState::of(&[replaced]),
            None => return StopState::Stopped,
        },
        Err(err) => {
            eprintln!("session_cli_process reload warning: {err}");
            return StopState::of(std::slice::from_ref(row));
        }
    };
    let Some(ident) = record_to_identity(&row) else {
        let _ = run_db(db, move |d| d.clear_session_cli_process(&sid, &tid, None)).await;
        return StopState::Stopped;
    };
    let pid = ident.pid;
    let same_boot = has_same_boot(&row);
    let mut was_read = true;
    if same_boot != Some(false) {
        was_read = read_family(db, &mut row).await;
    }
    let mut outcome = match touch {
        Touch::End => reap_verified_cli_process_group_async(&ident, RESTART_REAP_GRACE).await,
        Touch::Look => probed(&ident).await,
    };
    if same_boot != Some(false) {
        let was_read_after = match touch {
            Touch::End if same_boot == Some(true) => end_family(db, &mut row).await,
            Touch::End | Touch::Look => read_family(db, &mut row).await,
        };
        was_read = was_read && was_read_after;
    }
    let has_family = same_boot != Some(false) && (!was_read || !row.family.is_empty());
    if touch == Touch::End && outcome == RestartReapOutcome::UnprovableAlive && !has_family {
        outcome = probed(&ident).await;
    }
    if outcome == RestartReapOutcome::UnprovableAlive || has_family {
        let _ = run_db(db, move |d| {
            d.mark_session_cli_process_unverified(&sid, &tid, pid)
        })
        .await;
        return StopState::of(std::slice::from_ref(&row));
    }
    let _ = run_db(db, move |d| {
        d.clear_session_cli_process(&sid, &tid, Some(pid))
    })
    .await;
    StopState::Stopped
}

async fn reconcile_boot_records(db: &Arc<DeskDb>, rows: Vec<SessionCliProcessRecord>) {
    let mut set = tokio::task::JoinSet::new();
    for row in rows {
        let db = Arc::clone(db);
        set.spawn(async move {
            reconcile_single_record(&db, &row, Touch::End).await;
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
    let sid = session_id.to_string();
    let rows = run_db(db, move |d| d.list_session_cli_processes(Some(&sid))).await?;
    let mut clear = true;
    for row in &rows {
        if row.unverified_at.is_some()
            && reconcile_single_record(db, row, Touch::Look)
                .await
                .is_stopping()
        {
            clear = false;
        }
    }
    Ok(clear)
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
            && reconcile_single_record(db, row, Touch::Look)
                .await
                .is_stopping()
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

pub async fn block_before_turn(
    db: &Arc<DeskDb>,
    session_id: &str,
    current_turn_id: &str,
) -> Option<String> {
    let blocked = |left: &[LeftProcess]| left_process_guide(ProcessGuide::BlockedTurn, left);
    let sid = session_id.to_string();
    let rows = match run_db(db, move |d| d.list_session_cli_processes(Some(&sid))).await {
        Ok(rows) => rows,
        Err(err) => {
            eprintln!("session_cli_process pre-turn check warning: {err}");
            return Some(blocked(&[]));
        }
    };
    for row in &rows {
        let touch = if row.unverified_at.is_none() && row.turn_id != current_turn_id {
            Touch::End
        } else {
            Touch::Look
        };
        if let StopState::Stopping(left) = reconcile_single_record(db, row, touch).await {
            return Some(blocked(&left));
        }
    }
    None
}
