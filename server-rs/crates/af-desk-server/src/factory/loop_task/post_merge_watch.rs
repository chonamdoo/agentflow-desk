use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, MutexGuard, PoisonError};

use af_desk_db::DbError;
use af_desk_db::factory::FactoryItemStateRow;
use af_desk_db::post_merge_watch::PostMergeFailure;
use af_factory_core::{
    FactoryLimits, HEALTH_MIN_INTERVAL_SECONDS, HumanReason, InboxKind, InboxPriority, ItemEvent,
    ItemState, PauseReason, PostMergeRecord, PrRef, RevertCheck, SignalReading, SignalReadings,
    SignalSource, SignalVerdict, StageData, Timestamp, WatchOutcome, WatchResult,
    commit_has_no_deployment, decide_watch, desired_inbox, judge_ci, judge_deployments,
    next as next_factory_item_state,
};

use super::{
    FactorySupervisor, GhRepoState, PassReport, PassWorkCtx, build_inbox_notice,
    parse_github_remote_url, record_error, with_inbox_input,
};
use crate::capability::{Reason, State};
use crate::event_hub::sync_db_events_and_notify;
use crate::factory::health_port::HealthPort;
use crate::factory::ports::{InboxNotice, PortError, RepoRef};
use crate::mcp_schema_compat::is_class_b_off;
use crate::routes_batch1::run_db;

pub const UNSHIP_TRIGGER: &str = "Remove the polling in factory/loop_task/post_merge_watch.rs (read_signals, check_health, ask_health and claim_health, with their calls to GithubPort::commit_runs and HealthPort), the deploymentRecord reading (af_factory_core::commit_has_no_deployment, environments_have_no_deployment in factory/loop_task/post_merge_revert.rs and DeploymentPort::environment_has_deployment), factory/health_port.rs, the health_port and health_answers fields of FactorySupervisor and the factory.regression_watch capability gate when the af core reports post-merge CI, deployment and health results as events. Keep the state transitions, the pause, the inbox notice, the manual resume, the conditions and the single draft in factory/loop_task/post_merge_revert.rs, its read_deployments with factory/deployment_port.rs and factory/github_gh/deployments.rs, the healthUrl check factory::health_address, and the observation of a revert pull request that already exists. Behavior after removal must equal AFDESK_B_OFF=1: no new watch starts, a running watch closes as unknown without reading, no revert pull request is created, an existing one is still observed, and a confirmed failure stays paused until a person resumes the factory.";

const BUILT_STATE: State = State::Unavailable(Reason::Disabled);
pub(super) const CI_RUN_LIMIT: usize = 100;
const LATEST_DEADLINE: Timestamp = 253_402_300_799;
const NEVER_READ: SignalReading = SignalReading {
    verdict: SignalVerdict::Unknown,
    read_at: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HealthAnswer {
    Pending,
    Got(Option<u16>),
}

fn claim_health(
    answers: &mut HashMap<String, (Timestamp, HealthAnswer)>,
    url: &str,
    now: Timestamp,
) -> Option<(Timestamp, HealthAnswer)> {
    let recent = answers
        .get(url)
        .copied()
        .filter(|(at, _)| (0..HEALTH_MIN_INTERVAL_SECONDS).contains(&now.saturating_sub(*at)));
    if recent.is_none() {
        answers.insert(url.to_string(), (now, HealthAnswer::Pending));
    }
    recent
}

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

pub(super) fn belongs_to_repository(item: &ItemState, pr: Option<&PrRef>, repo: &RepoRef) -> bool {
    let slug = if item.issue.repo == "local" {
        pr.and_then(|pr| pr.url.split_once("/pull/"))
            .and_then(|(url, _)| parse_github_remote_url(url))
            .map(|origin| origin.slug())
    } else {
        Some(item.issue.repo.clone())
    };
    slug.is_some_and(|slug| slug.eq_ignore_ascii_case(&repo.slug()))
}

fn watched_repo<'a>(
    gh_repo: &GhRepoState<'a>,
    item: &ItemState,
    record: &PostMergeRecord,
) -> Option<&'a RepoRef> {
    match *gh_repo {
        GhRepoState::Ready(repo) if belongs_to_repository(item, record.pr.as_ref(), repo) => {
            Some(repo)
        }
        _ => None,
    }
}

pub(super) fn notice_pr(record: &PostMergeRecord) -> Option<(u64, &str, &'static str)> {
    let state = if record.human_reason == Some(HumanReason::RevertClosed) {
        "closed"
    } else {
        "open"
    };
    record
        .revert
        .as_ref()
        .map(|revert| (revert.number, revert.url.as_str(), state))
        .or(record
            .pr
            .as_ref()
            .map(|pr| (pr.number, pr.url.as_str(), "merged")))
}

fn human_reason_text(reason: HumanReason) -> &'static str {
    match reason {
        HumanReason::RepoChanged => {
            "프로젝트의 GitHub 저장소가 바뀌어서 이 병합은 더 확인하지 않아요."
        }
        HumanReason::PreviousNotGreen => {
            "되돌리기 PR을 만들지 않았어요. 이 병합 바로 전 커밋이 통과였는지 확인되지 않았어요."
        }
        HumanReason::LaterMerge => {
            "되돌리기 PR을 만들지 않았어요. 이 병합 뒤에 다른 커밋이 들어왔거나, 없다고 확인하지 못했어요."
        }
        HumanReason::MigrationChanged => {
            "되돌리기 PR을 만들지 않았어요. DB 마이그레이션을 바꿨거나, 안 바꿨다고 확인하지 못했어요."
        }
        HumanReason::ProtectedPath => {
            "되돌리기 PR을 만들지 않았어요. 보호 경로를 바꿨거나, 안 바꿨다고 확인하지 못했어요."
        }
        HumanReason::IsRevert => {
            "되돌리기 PR을 만들지 않았어요. 이 병합이 이미 되돌리기이거나, 아니라고 확인하지 못했어요."
        }
        HumanReason::MultiCommitRebase => {
            "되돌리기 PR을 만들지 않았어요. 여러 커밋을 옮긴 rebase 병합일 수 있어요."
        }
        HumanReason::GhUnavailable => {
            "되돌리기 PR을 만들지 못했어요. GitHub CLI(gh)가 없거나 되돌리기 명령을 지원하지 않아요."
        }
        HumanReason::GhPermission => {
            "되돌리기 PR을 만들지 못했어요. gh 로그인과 저장소 쓰기 권한을 확인하세요."
        }
        HumanReason::Conflict => "되돌리기 PR을 만들지 못했어요. 되돌리면 충돌이 나요.",
        HumanReason::CreateFailed => {
            "되돌리기 PR이 만들어졌는지 확인하지 못했어요. GitHub에서 직접 확인하세요."
        }
        HumanReason::RevertClosed => "되돌리기 PR이 닫혔어요. 다시 열면 이어서 확인해요.",
    }
}

fn revert_check_text(check: RevertCheck) -> &'static str {
    match check {
        RevertCheck::Exact => {
            "이 병합을 그대로 되돌리는 내용이에요. 확인한 뒤 초안을 풀고 병합하세요."
        }
        RevertCheck::Pending => {
            "이 병합만 되돌리는지 아직 확인하지 못했어요. 병합하기 전에 직접 비교하세요."
        }
        RevertCheck::Different => {
            "이 병합만 되돌리는 내용과 달라요. 병합하기 전에 직접 비교하세요."
        }
        RevertCheck::Conflict => "기본 브랜치와 충돌해요. 병합하기 전에 직접 고치세요.",
    }
}

pub(super) fn post_merge_notice_text(
    item: &ItemState,
    record: &PostMergeRecord,
) -> (String, String) {
    let label = match record.outcome.source() {
        _ if record.is_revert_ready() => "되돌리기 준비됨",
        Some(SignalSource::Deployment) => "배포 실패",
        Some(SignalSource::Health) => "서비스 응답 오류",
        Some(SignalSource::Ci) | None => "병합 뒤 CI 실패",
    };
    let title = format!("{label}: #{} {}", item.issue.number, item.issue.title);
    let mut lines = Vec::new();
    if let Some(revert) = &record.revert {
        lines.push(
            "병합 뒤 실패가 확인돼서 공장을 멈췄어요. 되돌리기 PR을 병합해도 공장은 저절로 다시 시작하지 않아요."
                .to_string(),
        );
        lines.push(format!("되돌리기 PR #{}: {}", revert.number, revert.url));
        if record.human_reason.is_none() {
            lines.push(revert_check_text(revert.check).to_string());
        }
    } else {
        lines.push(
            "새 작업을 시작하지 않고 멈췄어요. 원인을 확인한 뒤 공장을 재개하세요.".to_string(),
        );
    }
    if let Some(reason) = record.human_reason {
        lines.push(human_reason_text(reason).to_string());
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

    fn health_port(&self) -> Arc<dyn HealthPort> {
        self.health_port
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_health_port(&self, port: Arc<dyn HealthPort>) {
        *self
            .health_port
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = port;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_post_merge_watch_open(&self, open: bool) {
        self.post_merge_watch_open.store(open, Ordering::Release);
    }

    pub(super) fn watches_after_merge(&self, limits: &FactoryLimits) -> bool {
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
            let Some(mut record) = row.state.post_merge.clone() else {
                let started = ItemEvent::WatchStarted {
                    until: watch_deadline(since, ctx.limits),
                    pr: None,
                };
                self.apply_row_event(ctx, row, started).await?;
                continue;
            };
            if record.outcome.result == WatchResult::Watching {
                if let Some(checked) = self.check_health(ctx, &row.state, &record).await? {
                    if let Some(report) = self.mid_pass_stop(ctx).await? {
                        return Ok(Some(report));
                    }
                    if !self.apply_row_event(ctx, row, checked).await? {
                        continue;
                    }
                    record.health = row
                        .state
                        .post_merge
                        .as_ref()
                        .and_then(|saved| saved.health.clone());
                }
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
            } else if record.outcome.result != WatchResult::Failed {
                self.apply_row_event(ctx, row, ItemEvent::WatchingCompleted)
                    .await?;
            } else if let Some(report) = self
                .advance_failed_watch(ctx, row, record, &merge_sha)
                .await?
            {
                return Ok(Some(report));
            }
        }
        Ok(None)
    }

    pub(super) async fn read_github<T>(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        call: impl Future<Output = Result<T, PortError>> + Send,
    ) -> Result<Result<T, PortError>, String> {
        ctx.progress.gh_calls_attempted = true;
        let read = self.await_cancellable(ctx.entry, call).await?;
        if let Err(err) = &read {
            if matches!(
                err,
                PortError::GhUnauthenticated(..) | PortError::GhNotFound
            ) {
                self.clear_viewer_login_cache();
            }
            record_error(ctx.last_error, err.to_string());
        }
        Ok(read)
    }

    async fn check_health(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        item: &ItemState,
        record: &PostMergeRecord,
    ) -> Result<Option<ItemEvent>, String> {
        let now = self.clock_now();
        let due = record
            .health
            .as_ref()
            .is_none_or(|health| health.is_due(now));
        let limits = ctx.limits;
        let Some(url) = limits.post_merge_watch.health_url.as_ref().filter(|_| {
            due && self.watches_after_merge(limits)
                && watched_repo(&ctx.gh_repo, item, record).is_some()
        }) else {
            return Ok(None);
        };
        let answered = self.ask_health(ctx, url, now).await?;
        Ok(answered
            .filter(|(_, at)| {
                *at >= record.since
                    && record
                        .health
                        .as_ref()
                        .is_none_or(|health| health.is_due(*at))
            })
            .map(|(status, at)| ItemEvent::HealthChecked {
                url: url.clone(),
                status,
                at,
            }))
    }

    async fn ask_health(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        url: &str,
        now: Timestamp,
    ) -> Result<Option<(Option<u16>, Timestamp)>, String> {
        let recent = claim_health(&mut self.health_answers(), url, now);
        if let Some((at, answer)) = recent {
            return Ok(match answer {
                HealthAnswer::Got(status) => Some((status, at)),
                HealthAnswer::Pending => None,
            });
        }
        let port = self.health_port();
        let answer = self.await_cancellable(ctx.entry, port.status(url)).await?;
        let status = answer
            .map_err(|message| record_error(ctx.last_error, message))
            .ok();
        self.health_answers()
            .insert(url.to_string(), (now, HealthAnswer::Got(status)));
        Ok(Some((status, now)))
    }

    fn health_answers(&self) -> MutexGuard<'_, HashMap<String, (Timestamp, HealthAnswer)>> {
        self.health_answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn forget_health_answers(&self) {
        self.health_answers().clear();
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
                no_deployment_record: false,
            });
        }
        let read_at = Some(ctx.now);
        let limits = ctx.limits;
        let watch = &limits.post_merge_watch;
        let repo = watched_repo(&ctx.gh_repo, &row.state, record);
        let (runs, deployments) = match repo {
            Some(repo) => {
                let runs = self.ports.github.commit_runs(repo, merge_sha, CI_RUN_LIMIT);
                let runs = self.read_github(ctx, runs).await?.ok();
                let deployments = self
                    .read_deployments(ctx, repo, merge_sha, &watch.environments)
                    .await?;
                (runs, deployments)
            }
            None => (None, None),
        };
        let readings = SignalReadings {
            ci: SignalReading {
                verdict: judge_ci(runs.as_deref(), CI_RUN_LIMIT),
                read_at,
            },
            deployment: (!watch.environments.is_empty()).then(|| SignalReading {
                verdict: judge_deployments(&watch.environments, deployments.as_deref()),
                read_at,
            }),
            health: watch.health_url.as_ref().map(|url| match repo {
                Some(_) => record
                    .health
                    .as_ref()
                    .filter(|health| health.url == *url)
                    .map_or(NEVER_READ, |health| health.reading(record.until)),
                None => SignalReading {
                    verdict: SignalVerdict::Unknown,
                    read_at,
                },
            }),
        };
        let mut outcome = decide_watch(&readings, record.until);
        outcome.no_deployment_record = match repo {
            Some(repo)
                if outcome.result != WatchResult::Watching
                    && commit_has_no_deployment(&watch.environments, deployments.as_deref()) =>
            {
                self.environments_have_no_deployment(ctx, repo, &watch.environments)
                    .await?
            }
            _ => false,
        };
        Ok(outcome)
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
        let item = ItemState {
            post_merge: Some(failed),
            ..row.state.clone()
        };
        let notice = watch_notice(row, &item);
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

    pub(super) async fn save_watch_event(
        &self,
        ctx: &PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        event: ItemEvent,
    ) -> Result<(), String> {
        let Ok(next) = next_factory_item_state(&row.state, event.clone()) else {
            return Ok(());
        };
        let notice = watch_notice(row, &next);
        let (rev, at) = (row.rev, ctx.now_rfc3339.to_string());
        let saved = run_db(&self.db, move |db| {
            with_inbox_input(&notice, |input| {
                db.record_post_merge_event(rev, &event, input, &at)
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

fn watch_notice(row: &FactoryItemStateRow, item: &ItemState) -> InboxNotice {
    let (kind, priority) = desired_inbox(item).unwrap_or((
        InboxKind::LoopPaused {
            reason: PauseReason::Regression,
        },
        InboxPriority::High,
    ));
    build_inbox_notice(&row.project_id, item, &row.id, kind, priority)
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
    fn one_address_is_claimed_by_one_asker_for_a_minute() {
        let url = "https://shop.example.com/health";
        let mut answers = HashMap::new();
        assert_eq!(claim_health(&mut answers, url, 100), None);
        assert_eq!(
            claim_health(&mut answers, url, 105),
            Some((100, HealthAnswer::Pending))
        );
        assert_eq!(
            claim_health(&mut answers, "https://status.example.com/ready", 105),
            None
        );
        answers.insert(url.to_string(), (100, HealthAnswer::Got(Some(200))));
        assert_eq!(
            claim_health(&mut answers, url, 159),
            Some((100, HealthAnswer::Got(Some(200))))
        );
        assert_eq!(claim_health(&mut answers, url, 160), None);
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
