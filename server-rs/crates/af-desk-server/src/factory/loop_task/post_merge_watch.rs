use std::sync::atomic::Ordering;

use af_desk_db::DbError;
use af_desk_db::factory::FactoryItemStateRow;
use af_desk_db::post_merge_watch::PostMergeFailure;
use af_factory_core::{
    FactoryLimits, HumanReason, InboxKind, InboxPriority, ItemEvent, ItemState, PauseReason,
    PostMergeRecord, PrRef, SignalReading, SignalReadings, SignalSource, SignalVerdict, StageData,
    Timestamp, WatchOutcome, WatchResult, decide_watch, judge_ci,
};

use super::{
    FactorySupervisor, GhRepoState, PassReport, PassWorkCtx, build_inbox_notice,
    parse_github_remote_url, record_error, with_inbox_input,
};
use crate::capability::{Reason, State};
use crate::event_hub::sync_db_events_and_notify;
use crate::factory::ports::{InboxNotice, PortError, RepoRef};
use crate::mcp_schema_compat::is_class_b_off;
use crate::routes_batch1::run_db;

pub const UNSHIP_TRIGGER: &str = "Remove the polling in factory/loop_task/post_merge_watch.rs (read_signals and its call to GithubPort::commit_runs) and the factory.regression_watch capability gate when the af core reports post-merge CI, deployment and health results as events. Keep the state transitions, the pause, the inbox notice and the manual resume in af-factory-core and af-desk-db. Behavior after removal must equal AFDESK_B_OFF=1: no new watch starts, a running watch closes as unknown without reading, and a confirmed failure stays paused until a person resumes the factory.";

const BUILT_STATE: State = State::Unavailable(Reason::Disabled);
const CI_RUN_LIMIT: usize = 100;
const LATEST_DEADLINE: Timestamp = 253_402_300_799;

fn state_for(built: State, class_b_off: bool) -> State {
    if class_b_off {
        State::Unavailable(Reason::Disabled)
    } else {
        built
    }
}

pub(crate) fn capability_state() -> State {
    state_for(BUILT_STATE, is_class_b_off())
}

fn watch_deadline(since: Timestamp, limits: &FactoryLimits) -> Timestamp {
    let seconds = i64::try_from(limits.main_ci_watch_seconds).unwrap_or(i64::MAX);
    since.saturating_add(seconds).min(LATEST_DEADLINE)
}

fn belongs_to_repository(item: &ItemState, pr: Option<&PrRef>, repo: &RepoRef) -> bool {
    let slug = if item.issue.repo == "local" {
        pr.and_then(|pr| pr.url.split_once("/pull/"))
            .and_then(|(url, _)| parse_github_remote_url(url))
            .map(|origin| origin.slug())
    } else {
        Some(item.issue.repo.clone())
    };
    slug.is_some_and(|slug| slug.eq_ignore_ascii_case(&repo.slug()))
}

pub(super) fn post_merge_notice_text(
    item: &ItemState,
    record: &PostMergeRecord,
) -> (String, String) {
    let label = match record.outcome.source() {
        Some(SignalSource::Deployment) => "배포 실패",
        Some(SignalSource::Health) => "서비스 응답 오류",
        Some(SignalSource::Ci) | None => "병합 뒤 CI 실패",
    };
    let title = format!("{label}: #{} {}", item.issue.number, item.issue.title);
    let mut lines =
        vec!["새 작업을 시작하지 않고 멈췄어요. 원인을 확인한 뒤 공장을 재개하세요.".to_string()];
    if record.human_reason == Some(HumanReason::RepoChanged) {
        lines.push("프로젝트의 GitHub 저장소가 바뀌어서 이 병합은 더 확인하지 않아요.".to_string());
    }
    if let StageData::Watching { merge_sha, .. } = &item.data {
        lines.push(format!("병합 커밋: {merge_sha}"));
    }
    if let Some(pr) = record.pr.as_ref() {
        lines.push(format!("PR #{}: {}", pr.number, pr.url));
    }
    (title, lines.join("\n"))
}

impl FactorySupervisor {
    pub(crate) fn post_merge_watch_unavailable(&self) -> Option<Reason> {
        (!self.post_merge_watch_open.load(Ordering::Acquire)).then_some(Reason::Disabled)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_post_merge_watch_open(&self, open: bool) {
        self.post_merge_watch_open.store(open, Ordering::Release);
    }

    fn watches_after_merge(&self, limits: &FactoryLimits) -> bool {
        limits.post_merge_watch.enabled && self.post_merge_watch_unavailable().is_none()
    }

    pub(super) async fn observe_merge(
        &self,
        row: &FactoryItemStateRow,
        limits: &FactoryLimits,
        sha: String,
        now: Timestamp,
        at: &str,
    ) -> Result<Option<FactoryItemStateRow>, String> {
        let watch_main_ci = self.watches_after_merge(limits);
        let merged = ItemEvent::MergedObserved {
            sha,
            watch_main_ci,
            at: now,
        };
        if !watch_main_ci {
            return self
                .apply_event_or_skip(&row.project_id, &row.id, row.rev, merged, at)
                .await;
        }
        let started = ItemEvent::WatchStarted {
            until: watch_deadline(now, limits),
            pr: row.state.attached_pr().cloned(),
        };
        let (project_id, item_id, rev) = (row.project_id.clone(), row.id.clone(), row.rev);
        let at = at.to_string();
        skip_stale(
            run_db(&self.db, move |db| {
                db.apply_item_events(&project_id, &item_id, rev, &merged, &started, &at)
            })
            .await,
        )
    }

    pub(super) async fn process_post_merge_watches(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        items: &mut [FactoryItemStateRow],
    ) -> Result<Option<PassReport>, String> {
        for row in items {
            let StageData::Watching { merge_sha, since } = &row.state.data else {
                continue;
            };
            let (merge_sha, since) = (merge_sha.clone(), *since);
            if let Some(report) = self.mid_pass_stop(ctx).await? {
                return Ok(Some(report));
            }
            let Some(record) = row.state.post_merge.clone() else {
                let started = ItemEvent::WatchStarted {
                    until: watch_deadline(since, ctx.limits),
                    pr: None,
                };
                self.apply_row_event(ctx, row, started).await?;
                continue;
            };
            if record.outcome.result == WatchResult::Watching {
                let outcome = self.read_signals(ctx, row, &record, &merge_sha).await?;
                if outcome.result == WatchResult::Watching {
                    continue;
                }
                if let Some(report) = self.mid_pass_stop(ctx).await? {
                    return Ok(Some(report));
                }
                if outcome.result == WatchResult::Failed {
                    self.confirm_failure(ctx, row, record, outcome).await?;
                } else {
                    let decided = ItemEvent::WatchDecided {
                        outcome,
                        resume_seq: ctx.resume.seq,
                    };
                    self.apply_row_event(ctx, row, decided).await?;
                }
            } else if record.outcome.result != WatchResult::Failed
                || record.resumed_after_failure(ctx.resume.seq)
            {
                self.apply_row_event(ctx, row, ItemEvent::WatchingCompleted)
                    .await?;
            } else if record.human_reason.is_none()
                && !matches!(ctx.gh_repo, GhRepoState::Ready(repo)
                    if belongs_to_repository(&row.state, record.pr.as_ref(), repo))
            {
                self.record_repo_changed(ctx, row, record).await?;
            }
        }
        Ok(None)
    }

    async fn read_signals(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &FactoryItemStateRow,
        record: &PostMergeRecord,
        merge_sha: &str,
    ) -> Result<WatchOutcome, String> {
        if !self.watches_after_merge(ctx.limits) {
            return Ok(WatchOutcome {
                result: WatchResult::Unknown,
                failed_signals: Vec::new(),
            });
        }
        let read_at = Some(ctx.now);
        let unread = SignalReading {
            verdict: SignalVerdict::Unknown,
            read_at,
        };
        let runs = match ctx.gh_repo {
            GhRepoState::Ready(repo)
                if belongs_to_repository(&row.state, record.pr.as_ref(), repo) =>
            {
                ctx.progress.gh_calls_attempted = true;
                let read = self
                    .await_cancellable(
                        ctx.entry,
                        self.ports.github.commit_runs(repo, merge_sha, CI_RUN_LIMIT),
                    )
                    .await?;
                if matches!(
                    read,
                    Err(PortError::GhUnauthenticated(..) | PortError::GhNotFound)
                ) {
                    self.clear_viewer_login_cache();
                }
                read.map_err(|err| record_error(ctx.last_error, err.to_string()))
                    .ok()
            }
            _ => None,
        };
        let watch = &ctx.limits.post_merge_watch;
        let readings = SignalReadings {
            ci: SignalReading {
                verdict: judge_ci(runs.as_deref(), CI_RUN_LIMIT),
                read_at,
            },
            deployment: (!watch.environments.is_empty()).then_some(unread),
            health: watch.health_url.is_some().then_some(unread),
        };
        Ok(decide_watch(&readings, record.until))
    }

    async fn confirm_failure(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        record: PostMergeRecord,
        outcome: WatchOutcome,
    ) -> Result<(), String> {
        let failed = PostMergeRecord {
            outcome: outcome.clone(),
            ..record
        };
        let notice = regression_notice(row, failed);
        let (rev, at) = (row.rev, ctx.now_rfc3339.to_string());
        let saved = run_db(&self.db, move |db| {
            with_inbox_input(&notice, |input| {
                db.record_post_merge_failure(rev, &outcome, input, &at)
            })
        })
        .await;
        let Some(Some(PostMergeFailure {
            row: saved,
            resume_seq,
        })) = skip_stale(saved)?
        else {
            return Ok(());
        };
        *row = saved;
        if resume_seq > ctx.resume.seq {
            *ctx.loop_state = ctx.loop_state.apply_resume();
            ctx.resume.seq = resume_seq;
        }
        ctx.loop_state.paused_reason = Some(PauseReason::Regression);
        ctx.progress.inbox_raised = ctx.progress.inbox_raised.saturating_add(1);
        sync_db_events_and_notify(&self.db, &self.realtime).await;
        Ok(())
    }

    async fn record_repo_changed(
        &self,
        ctx: &PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        record: PostMergeRecord,
    ) -> Result<(), String> {
        let reason = HumanReason::RepoChanged;
        let flagged = PostMergeRecord {
            human_reason: Some(reason),
            ..record
        };
        let notice = regression_notice(row, flagged);
        let (rev, at) = (row.rev, ctx.now_rfc3339.to_string());
        let saved = run_db(&self.db, move |db| {
            with_inbox_input(&notice, |input| {
                db.record_post_merge_human_reason(rev, reason, input, &at)
            })
        })
        .await;
        if let Some(saved) = skip_stale(saved)? {
            *row = saved;
            sync_db_events_and_notify(&self.db, &self.realtime).await;
        }
        Ok(())
    }
}

fn regression_notice(row: &FactoryItemStateRow, record: PostMergeRecord) -> InboxNotice {
    let item = ItemState {
        post_merge: Some(record),
        ..row.state.clone()
    };
    build_inbox_notice(
        &row.project_id,
        &item,
        &row.id,
        InboxKind::LoopPaused {
            reason: PauseReason::Regression,
        },
        InboxPriority::High,
    )
}

pub(super) fn skip_stale<T>(result: Result<T, DbError>) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(DbError::Conflict {
            code: "factory_item_rev_mismatch" | "invalid_factory_transition",
            ..
        }) => Ok(None),
        Err(err) => Err(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_b_off_closes_an_open_watch() {
        let disabled = State::Unavailable(Reason::Disabled);
        assert_eq!(state_for(State::Available, false), State::Available);
        assert_eq!(state_for(State::Available, true), disabled);
        assert_eq!(state_for(disabled, false), disabled);
        assert!(UNSHIP_TRIGGER.contains("AFDESK_B_OFF=1"));
    }

    #[test]
    fn the_deadline_never_overflows_or_leaves_the_calendar() {
        let limits = |main_ci_watch_seconds| FactoryLimits {
            main_ci_watch_seconds,
            ..FactoryLimits::default()
        };
        assert_eq!(watch_deadline(1_000, &limits(60)), 1_060);
        assert_eq!(watch_deadline(1_000, &limits(0)), 1_000);
        assert_eq!(watch_deadline(1_000, &limits(u64::MAX)), LATEST_DEADLINE);
    }
}
