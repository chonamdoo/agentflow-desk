use std::path::PathBuf;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use af_desk_db::write_usage::move_running_usage_on_conn;
use af_desk_db::{DeskDb, TokenCells, UsageStage};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::{UsagePersistenceTarget, persist_usage_snapshot};
use crate::cli_turn_types::{
    CliTurnError, CliUsageSnapshot, ProviderCliOutput, TeamResults, UsageReport, UsageSnapshotSink,
};
use crate::cut_turn_usage::{OpenTurn, keep_open_turn};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::providers::TurnExecutionEvidenceSink;
use crate::providers::team_records::{
    RecordCursor, TEAM_POLL_INTERVAL, TeamRecordSpec, recorded_at,
};
use crate::providers::team_usage::{TeamShare, TeamUsage, TeamUsageSink, read_sink};

const CHECK_INTERVAL: Duration = Duration::from_millis(500);
const WRITE_STEP_TOKENS: i64 = 10_000;

pub(super) struct AttemptSinks {
    pub usage: UsageSnapshotSink,
    pub team: TeamUsageSink,
    pub evidence: TurnExecutionEvidenceSink,
}

pub(super) struct RunningUsageCfg {
    pub db: Arc<DeskDb>,
    pub realtime: Arc<Batch4State>,
    pub turn_id: String,
    pub target: UsagePersistenceTarget,
    pub sinks: AttemptSinks,
    pub spec: Option<TeamRecordSpec>,
    pub record_root: Option<PathBuf>,
    pub budget_spent: Option<oneshot::Sender<()>>,
}

pub(super) struct RunningUsage {
    stop: oneshot::Sender<()>,
    writer: tokio::task::JoinHandle<Writer>,
}

impl RunningUsage {
    pub fn start(cfg: RunningUsageCfg) -> Self {
        let (stop, mut stopped) = oneshot::channel();
        let started_at = Utc::now();
        let leader = LeaderRecord::resumed(&cfg);
        let writer = tokio::spawn(super::team_turn::track_turn_saves(async move {
            let mut writer = Writer {
                cfg,
                started_at,
                leader,
                next_leader_read: Instant::now(),
                written: 0,
                marked: None,
            };
            loop {
                writer.check().await;
                writer.stop_when_team_is_spent().await;
                let is_over = tokio::select! {
                    biased;
                    _ = &mut stopped => true,
                    _ = tokio::time::sleep(CHECK_INTERVAL) => false,
                };
                if is_over {
                    writer.mark_open_turn().await;
                    writer.next_leader_read = Instant::now();
                    writer.read_leader_record();
                    return writer;
                }
            }
        }));
        Self { stop, writer }
    }

    pub async fn finish(self) -> Option<AttemptUsage> {
        let _ = self.stop.send(());
        let writer = self
            .writer
            .await
            .inspect_err(|_| super::turn_db_failed())
            .ok()?;
        let leader = writer.leader_so_far();
        Some(AttemptUsage {
            leader,
            sinks: writer.cfg.sinks,
            share: writer.cfg.spec.map(|spec| spec.share),
            started_at: writer.started_at,
        })
    }
}

pub(super) struct AttemptUsage {
    leader: Option<CliUsageSnapshot>,
    sinks: AttemptSinks,
    share: Option<TeamShare>,
    started_at: DateTime<Utc>,
}

impl AttemptUsage {
    fn team(&self) -> TeamUsage {
        read_sink(&self.sinks.team)
    }

    pub fn settle(&self, outcome: &mut Result<ProviderCliOutput, CliTurnError>) {
        match outcome {
            Ok(output) => self.settle_finished(output),
            Err(error) => {
                let known = error.usage.take().map(|usage| *usage);
                error.usage = self.unfinished(known).map(Box::new);
            }
        }
    }

    pub fn settle_cancelled(&self) {
        let so_far = self.unfinished(None).map(|usage| CliUsageSnapshot {
            report: UsageReport::SoFar,
            ..usage
        });
        *self
            .sinks
            .usage
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = so_far;
    }

    fn settle_finished(&self, output: &mut ProviderCliOutput) {
        if let Some(share) = self.share
            && let Some(usage) = &mut output.usage
        {
            self.team().join_finished(share, self.started_at, usage);
        }
        let (Some(usage), TeamResults::Missing(precision)) =
            (&mut output.usage, output.team_results)
        else {
            return;
        };
        usage.precision = usage.precision.and(precision);
        output.team_results = TeamResults::Missing(usage.precision);
    }

    fn unfinished(&self, known: Option<CliUsageSnapshot>) -> Option<CliUsageSnapshot> {
        let mut usage = known.or_else(|| self.leader.clone())?;
        let team = self.team();
        if !team.is_empty() {
            usage.report = UsageReport::SoFar;
        }
        if let Some(share) = self.share {
            team.join_unfinished(share, self.started_at, &mut usage);
        }
        Some(usage)
    }
}

enum LeaderRecord {
    Unnamed,
    Named {
        thread: String,
        path: Option<PathBuf>,
        cursor: RecordCursor,
        total: Option<TokenCells>,
    },
}

impl LeaderRecord {
    fn named(thread: String) -> Self {
        Self::Named {
            thread,
            path: None,
            cursor: RecordCursor::default(),
            total: None,
        }
    }

    fn resumed(cfg: &RunningUsageCfg) -> Self {
        let resumed = || {
            let share = cfg.spec?.share;
            let thread = cfg
                .target
                .codex_thread_id
                .clone()
                .filter(|_| cfg.target.codex_is_resumed)?;
            let root = std::fs::canonicalize(cfg.record_root.as_ref()?).ok()?;
            let path = matches!(share, TeamShare::OwnThreads { .. })
                .then(|| (cfg.spec?.locate)(&root, None, &thread))
                .flatten()?;
            let cursor = RecordCursor::after_last_line(&root, &path).ok()?;
            Some(Self::Named {
                thread,
                path: Some(path),
                cursor,
                total: None,
            })
        };
        resumed().unwrap_or(Self::Unnamed)
    }

    fn is_about(&self, session: &str) -> bool {
        matches!(self, Self::Named { thread, .. } if thread == session)
    }
}

struct Writer {
    cfg: RunningUsageCfg,
    started_at: DateTime<Utc>,
    leader: LeaderRecord,
    next_leader_read: Instant,
    written: i64,
    marked: Option<String>,
}

impl Writer {
    async fn check(&mut self) {
        self.mark_open_turn().await;
        self.read_leader_record();
        let Some(mut usage) = self.leader_so_far() else {
            return;
        };
        if let Some(spec) = self.cfg.spec {
            read_sink(&self.cfg.sinks.team).join_unfinished(
                spec.share,
                self.started_at,
                &mut usage,
            );
        }
        let spent = usage.cells_with_team().weighted();
        if spent < self.written.saturating_add(WRITE_STEP_TOKENS)
            && !self.was_written_before_its_team().await
        {
            return;
        }
        self.written = spent;
        usage.reported_cost_usd = None;
        usage.session_cost_total = None;
        usage.rate_limits = Vec::new();
        let target = self.cfg.target.clone();
        persist_usage_snapshot(&self.cfg.db, target, Some(&usage), UsageStage::Running).await;
        self.announce().await;
    }

    async fn was_written_before_its_team(&self) -> bool {
        if self.written == 0 {
            return false;
        }
        let (session_id, turn_id) = (self.cfg.target.session_id.clone(), self.cfg.turn_id.clone());
        run_db(&self.cfg.db, move |d| {
            d.counts_tokens_before_its_team(&session_id, &turn_id)
        })
        .await
        .unwrap_or(false)
    }

    async fn stop_when_team_is_spent(&mut self) {
        if self.cfg.budget_spent.is_none() {
            return;
        }
        let (session_id, turn_id) = (self.cfg.target.session_id.clone(), self.cfg.turn_id.clone());
        let is_spent = run_db(&self.cfg.db, move |d| {
            d.is_turn_stopped_by_team_budget(&session_id, &turn_id)
        })
        .await
        .unwrap_or(false);
        if is_spent && let Some(tell) = self.cfg.budget_spent.take() {
            let _ = tell.send(());
        }
    }

    fn leader_so_far(&self) -> Option<CliUsageSnapshot> {
        let streamed = read_sink(&self.cfg.sinks.usage);
        let LeaderRecord::Named {
            thread,
            total: Some(total),
            ..
        } = &self.leader
        else {
            return streamed;
        };
        let mut usage = streamed.unwrap_or_default();
        if total.total() > usage.cells().total() {
            usage.set_cells(*total);
            usage.codex_thread_id = Some(thread.clone());
            usage.is_cumulative = true;
        }
        Some(usage)
    }

    fn read_leader_record(&mut self) {
        let (
            Some(TeamRecordSpec {
                share: TeamShare::OwnThreads { total, .. },
                locate,
                ..
            }),
            Some(root),
        ) = (self.cfg.spec, &self.cfg.record_root)
        else {
            return;
        };
        let Ok(root) = std::fs::canonicalize(root) else {
            return;
        };
        let named = self
            .cfg
            .sinks
            .evidence
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .provider_session
            .as_ref()
            .map(|session| session.id.clone());
        if let Some(named) = named.filter(|named| !self.leader.is_about(named)) {
            self.leader = LeaderRecord::named(named);
            self.next_leader_read = Instant::now();
        }
        let LeaderRecord::Named {
            thread,
            path,
            cursor,
            total: latest,
        } = &mut self.leader
        else {
            return;
        };
        if Instant::now() < self.next_leader_read {
            return;
        }
        self.next_leader_read = Instant::now() + TEAM_POLL_INTERVAL;
        if path.is_none() {
            let Some(found) = locate(&root, None, thread) else {
                return;
            };
            *path = Some(found);
        }
        if let Some(path) = path
            && let Ok(grown) = cursor.read_all_growth(&root, path)
        {
            *latest = grown
                .iter()
                .rev()
                .filter(|row| recorded_at(row).is_some_and(|at| at >= self.started_at))
                .find_map(total)
                .or(*latest);
        }
    }

    async fn mark_open_turn(&mut self) {
        let Some(session) = self
            .cfg
            .sinks
            .evidence
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .provider_session
            .clone()
        else {
            return;
        };
        if self.marked.as_ref() == Some(&session.id) {
            return;
        }
        let Some(root) = session.record_root.or_else(|| self.cfg.record_root.clone()) else {
            return;
        };
        self.marked = Some(session.id.clone());
        let target = &self.cfg.target;
        keep_open_turn(
            &self.cfg.db,
            &target.turn_id,
            OpenTurn {
                session_id: target.session_id.clone(),
                turn_id: self.cfg.turn_id.clone(),
                provider: target.provider.clone(),
                thread_id: target.thread_id.clone(),
                lead: session.id,
                root,
                account_id: target.account_id.clone(),
                model: target.model.clone(),
                started_at: self.started_at,
            },
        )
        .await;
    }

    async fn announce(&self) {
        let target = &self.cfg.target;
        let (session_id, turn_id, thread_id) = (
            target.session_id.clone(),
            target.turn_id.clone(),
            target.thread_id.clone(),
        );
        let told = run_db(&self.cfg.db, move |d| {
            let usage = d.with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                            reasoning_tokens
                     FROM usage_ledger WHERE session_id = ?1 AND turn_id = ?2",
                    [&session_id, &turn_id],
                    |r| {
                        Ok(json!({
                            "inputTokens": r.get::<_, i64>(0)?,
                            "outputTokens": r.get::<_, i64>(1)?,
                            "cachedInputTokens": r.get::<_, i64>(2)?,
                            "cacheWriteTokens": r.get::<_, i64>(3)?,
                            "reasoningTokens": r.get::<_, i64>(4)?,
                        }))
                    },
                )?)
            })?;
            let payload: Value = json!({
                "type": "usage.updated",
                "threadId": thread_id,
                "turnId": turn_id,
                "usage": usage,
            });
            d.append_event(Some(&session_id), "agent.usage.updated", &payload)?;
            Ok(())
        })
        .await;
        if told.is_ok() {
            sync_db_events_and_notify(&self.cfg.db, &self.cfg.realtime).await;
        }
    }
}

pub(super) async fn move_running_usage(
    db: &Arc<DeskDb>,
    session_id: &str,
    from_turn: &str,
    to_turn: &str,
) {
    let (session, from, to) = (
        session_id.to_string(),
        from_turn.to_string(),
        to_turn.to_string(),
    );
    let moved = run_db(db, move |d| {
        d.with_write_tx(|tx| move_running_usage_on_conn(tx, &session, &from, &to))
    })
    .await;
    if let Err(err) = moved {
        crate::session_runner::turn_db_failed();
        eprintln!("Failed to move a retried attempt's usage: {err}");
    }
}

pub fn stage_of_error(usage: Option<&CliUsageSnapshot>) -> UsageStage {
    match usage.map(|usage| usage.report) {
        Some(UsageReport::Final) => UsageStage::Confirmed,
        Some(UsageReport::SoFar) | None => UsageStage::Cut,
    }
}
