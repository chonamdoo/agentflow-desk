use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use af_desk_db::factory::FactoryItemStateRow;
use af_desk_db::models::ProjectRecord;
use af_factory_core::{
    ChangedFile, Deployment, FactoryLimits, GatePolicy, HumanReason, ItemEvent, MergeCommitFacts,
    MergeEvidence, PostMergeRecord, PullRequestFacts, RevertCheck, RevertComparison, RevertFacts,
    RevertPrRecord, SignalSource, TreeListing, build_protected_path_policy,
    check_revert_conditions, compare_revert, judge_ci, judge_deployments, newest_deployment,
};

use super::post_merge_watch::{CI_RUN_LIMIT, belongs_to_repository, skip_stale};
use super::{
    FactorySupervisor, GhRepoState, PassReport, PassWorkCtx, parse_factory_limits,
    resolve_project_repo,
};
use crate::factory::ports::{PortError, PrMergeable, PrSnapshot, PrState, RepoRef};
use crate::factory::revert_port::{Commit, DraftRevert, PrLink, PullRequest};
use crate::factory::vision::resolve_project_effective_limits;
use crate::http_primitives::run_db;

const MAX_TITLE_CHARS: usize = 200;

#[derive(Default)]
struct MergeReading {
    pull_request: Option<PullRequest>,
    files: Option<Vec<ChangedFile>>,
    messages: Option<Vec<String>>,
    commit: Option<Commit>,
    commit_files: Option<Vec<ChangedFile>>,
}

impl MergeReading {
    fn evidence(&self) -> MergeEvidence<'_> {
        MergeEvidence {
            pull_request: self.pull_request.as_ref().map(|pr| PullRequestFacts {
                title: &pr.title,
                body: &pr.body,
                changed_files: pr.changed_files,
                commits: pr.commits,
            }),
            pull_request_files: self.files.as_deref(),
            pull_request_commit_messages: self.messages.as_deref(),
            merge_commit: self.commit.as_ref().map(|commit| MergeCommitFacts {
                message: &commit.message,
                parents: commit.parents.len(),
            }),
            merge_commit_files: self.commit_files.as_deref(),
        }
    }

    fn first_parent(&self) -> Option<String> {
        self.commit
            .as_ref()
            .and_then(|commit| commit.parents.first().cloned())
    }

    fn may_be_a_squash(&self) -> bool {
        self.commit
            .as_ref()
            .is_some_and(|commit| commit.parents.len() == 1)
            && self.pull_request.as_ref().is_some_and(|pr| pr.commits > 1)
    }
}

struct Comparison {
    check: RevertCheck,
    shas: Option<(String, String)>,
}

impl Comparison {
    const UNREAD: Self = Self {
        check: RevertCheck::Pending,
        shas: None,
    };
}

#[derive(Clone, Copy)]
struct Merge<'a> {
    repo: &'a RepoRef,
    pr: u64,
    sha: &'a str,
}

fn marker(item_id: &str) -> String {
    format!("<!-- afdesk-revert:{item_id} -->")
}

fn draft_revert(item_id: &str, merge: Merge<'_>, title: &str) -> DraftRevert {
    let title: String = title.chars().take(MAX_TITLE_CHARS).collect();
    let body = [
        format!("Reverts {}#{}", merge.repo.slug(), merge.pr),
        format!(
            "병합 커밋 {} 뒤에 실패가 확인돼서 Desk가 만든 되돌리기 초안이에요. 내용을 확인한 뒤 사람이 초안을 풀고 병합하세요.",
            merge.sha
        ),
        marker(item_id),
    ]
    .join("\n\n");
    DraftRevert {
        pr: merge.pr,
        title: format!("Revert \"{title}\""),
        body,
    }
}

fn contains_any(message: &str, needles: &[&str]) -> bool {
    let message = message.to_ascii_lowercase();
    needles.iter().any(|needle| message.contains(needle))
}

fn gh_problem(err: &PortError) -> Option<HumanReason> {
    match err {
        PortError::GhNotFound | PortError::SpawnFailed(_) => Some(HumanReason::GhUnavailable),
        PortError::GhUnauthenticated(..) => Some(HumanReason::GhPermission),
        PortError::CommandFailed { message, .. } => {
            if contains_any(message, &["unknown command", "unknown flag"]) {
                Some(HumanReason::GhUnavailable)
            } else if !contains_any(message, &["rate limit"])
                && contains_any(
                    message,
                    &["http 403", "forbidden", "permission", "not accessible"],
                )
            {
                Some(HumanReason::GhPermission)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn creation_refusal(err: &PortError) -> Option<HumanReason> {
    gh_problem(err).or_else(|| match err {
        PortError::InvalidInput(_) | PortError::NotFound(_) => Some(HumanReason::CreateFailed),
        PortError::CommandFailed { message, .. } => {
            if contains_any(message, &["conflict"]) {
                Some(HumanReason::Conflict)
            } else if contains_any(message, &["has not been merged"]) {
                Some(HumanReason::CreateFailed)
            } else {
                None
            }
        }
        _ => None,
    })
}

fn protected_policy(project: &ProjectRecord, limits: &FactoryLimits) -> Option<GatePolicy> {
    let root = Path::new(&project.path);
    let resolved = resolve_project_effective_limits(root, &project.vision_path, limits).ok()?;
    (resolved.vision_exists && resolved.vision_non_empty).then(|| {
        build_protected_path_policy(Some(&resolved.vision_path), &resolved.effective_limits)
    })
}

impl FactorySupervisor {
    pub(super) async fn read_deployments(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        repo: &RepoRef,
        sha: &str,
        environments: &[String],
    ) -> Result<Option<Vec<Deployment>>, String> {
        if environments.is_empty() {
            return Ok(None);
        }
        let port = self.ports.github.deployments();
        let listed = self.read_github(ctx, port.deployments(repo, sha)).await?;
        let Ok(mut deployments) = listed else {
            return Ok(None);
        };
        let newest: BTreeSet<u64> = environments
            .iter()
            .filter_map(|environment| newest_deployment(environment, &deployments))
            .map(|deployment| deployment.id)
            .collect();
        for deployment in &mut deployments {
            if newest.contains(&deployment.id) {
                let statuses = port.deployment_statuses(repo, deployment.id);
                deployment.statuses = self.read_github(ctx, statuses).await?.ok();
            }
        }
        Ok(Some(deployments))
    }

    pub(super) async fn environments_have_no_deployment(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        repo: &RepoRef,
        environments: &[String],
    ) -> Result<bool, String> {
        let port = self.ports.github.deployments();
        for environment in environments {
            let found = port.environment_has_deployment(repo, environment);
            if !matches!(self.read_github(ctx, found).await?, Ok(false)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) async fn advance_failed_watch(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        record: PostMergeRecord,
        merge_sha: &str,
    ) -> Result<Option<PassReport>, String> {
        let resumed = record.resumed_after_failure(ctx.resume.seq);
        let decided = record.human_reason.is_some();
        let may_have_revert = record.revert.is_some() || record.has_unlinked_call();
        let repo = match ctx.gh_repo {
            GhRepoState::Ready(repo)
                if belongs_to_repository(&row.state, record.pr.as_ref(), repo) =>
            {
                Some(repo)
            }
            _ => None,
        };
        let Some(repo) = repo else {
            if resumed && (decided || !may_have_revert) {
                self.apply_row_event(ctx, row, ItemEvent::WatchingCompleted)
                    .await?;
            } else if !decided {
                self.ask_human(ctx, row, HumanReason::RepoChanged).await?;
            }
            return Ok(None);
        };
        let merge = Merge {
            repo,
            pr: record.pr.as_ref().map_or(0, |pr| pr.number),
            sha: merge_sha,
        };
        if let Some(revert) = &record.revert {
            return self
                .follow_revert(ctx, row, &record, revert, merge, resumed)
                .await;
        }
        if record.has_unlinked_call() {
            if decided && !resumed {
                return Ok(None);
            }
            return self.look_for_called_revert(ctx, row, merge, decided).await;
        }
        if resumed {
            self.apply_row_event(ctx, row, ItemEvent::WatchingCompleted)
                .await?;
            return Ok(None);
        }
        if decided || !self.watches_after_merge(ctx.limits) {
            return Ok(None);
        }
        self.start_revert(ctx, row, &record, merge).await
    }

    async fn ask_human(
        &self,
        ctx: &PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        reason: HumanReason,
    ) -> Result<(), String> {
        self.save_watch_event(ctx, row, ItemEvent::WatchNeedsHuman { reason })
            .await
    }

    async fn link_revert(
        &self,
        ctx: &PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        link: PrLink,
    ) -> Result<(), String> {
        let linked = ItemEvent::RevertLinked {
            number: link.number,
            url: link.url,
        };
        self.save_watch_event(ctx, row, linked).await
    }

    async fn read_next<T>(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        failed: &mut bool,
        call: impl Future<Output = Result<T, PortError>> + Send,
    ) -> Result<Option<T>, String> {
        if *failed {
            return Ok(None);
        }
        let read = self.read_github(ctx, call).await?.ok();
        *failed = read.is_none();
        Ok(read)
    }

    async fn start_revert(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        record: &PostMergeRecord,
        merge: Merge<'_>,
    ) -> Result<Option<PassReport>, String> {
        let checked = self.check_conditions(ctx, record, merge).await?;
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(Some(report));
        }
        if let Err(reason) = checked {
            self.ask_human(ctx, row, reason).await?;
            return Ok(None);
        }
        if record.creation.is_none()
            && !self
                .apply_row_event(ctx, row, ItemEvent::RevertIntended)
                .await?
        {
            return Ok(None);
        }

        let marker = marker(&row.id);
        let search = self
            .ports
            .github
            .reverts()
            .find_by_marker(merge.repo, &marker, merge.pr);
        let found = self.read_github(ctx, search).await?;
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(Some(report));
        }
        match found {
            Ok(Some(link)) => {
                self.link_revert(ctx, row, link).await?;
                return Ok(None);
            }
            Ok(None) => {}
            Err(err) => {
                let reason = gh_problem(&err).unwrap_or(HumanReason::CreateFailed);
                self.ask_human(ctx, row, reason).await?;
                return Ok(None);
            }
        }

        let checked = self.check_conditions(ctx, record, merge).await?;
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(Some(report));
        }
        let title = match checked {
            Ok(title) => title,
            Err(reason) => {
                self.ask_human(ctx, row, reason).await?;
                return Ok(None);
            }
        };
        let (project_id, item_id, rev) = (row.project_id.clone(), row.id.clone(), row.rev);
        let (resume_seq, at) = (ctx.resume.seq, ctx.now_rfc3339.to_string());
        let called = run_db(&self.db, move |db| {
            db.record_revert_call(&project_id, &item_id, rev, resume_seq, &at)
        })
        .await;
        let Some(Some(called)) = skip_stale(called)? else {
            return Ok(None);
        };
        *row = called;

        let draft = draft_revert(&row.id, merge, &title);
        let create = self
            .ports
            .github
            .reverts()
            .create_draft_revert(merge.repo, &draft);
        match self.read_github(ctx, create).await? {
            Ok(link) => self.link_revert(ctx, row, link).await?,
            Err(err) => {
                if let Some(reason) = creation_refusal(&err) {
                    self.save_watch_event(ctx, row, ItemEvent::RevertNotCreated { reason })
                        .await?;
                }
            }
        }
        Ok(None)
    }

    async fn look_for_called_revert(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        merge: Merge<'_>,
        last: bool,
    ) -> Result<Option<PassReport>, String> {
        let marker = marker(&row.id);
        let search = self
            .ports
            .github
            .reverts()
            .find_by_marker(merge.repo, &marker, merge.pr);
        let found = self.read_github(ctx, search).await?;
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(Some(report));
        }
        match found {
            Ok(Some(link)) => self.link_revert(ctx, row, link).await?,
            Ok(None) if last => {
                self.apply_row_event(ctx, row, ItemEvent::WatchingCompleted)
                    .await?;
            }
            Err(_) if last => {}
            Ok(None) | Err(_) => {
                self.save_watch_event(ctx, row, ItemEvent::RevertLookupMissed)
                    .await?;
            }
        }
        Ok(None)
    }

    async fn read_merge(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        failed: &mut bool,
        merge: Merge<'_>,
        known: Option<PullRequest>,
    ) -> Result<MergeReading, String> {
        let reverts = self.ports.github.reverts();
        let (repo, pr) = (merge.repo, merge.pr);
        let mut reading = MergeReading {
            commit: self
                .read_next(ctx, failed, reverts.commit(repo, merge.sha))
                .await?,
            ..MergeReading::default()
        };
        reading.pull_request = match known {
            Some(pull_request) => Some(pull_request),
            None => {
                self.read_next(ctx, failed, reverts.pull_request(repo, pr))
                    .await?
            }
        };
        reading.files = self
            .read_next(ctx, failed, reverts.pull_request_files(repo, pr))
            .await?;
        reading.messages = self
            .read_next(ctx, failed, reverts.pull_request_messages(repo, pr))
            .await?;
        if reading.may_be_a_squash() {
            reading.commit_files = self
                .read_next(ctx, failed, reverts.commit_files(repo, merge.sha))
                .await?;
        }
        Ok(reading)
    }

    async fn check_conditions(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        record: &PostMergeRecord,
        merge: Merge<'_>,
    ) -> Result<Result<String, HumanReason>, String> {
        let pid = ctx.project_id.to_string();
        let project = run_db(&self.db, move |db| db.get_project(&pid))
            .await
            .map_err(|err| err.to_string())?;
        let same_repository = resolve_project_repo(&project)
            .is_some_and(|repo| repo.slug().eq_ignore_ascii_case(&merge.repo.slug()));
        if !same_repository {
            return Ok(Err(HumanReason::RepoChanged));
        }
        let limits = parse_factory_limits(project.factory_limits.as_ref());
        let migration_paths = limits.post_merge_watch.migration_paths.as_deref();
        let failed_signals = record.outcome.failed_signals.as_slice();
        let reverts = self.ports.github.reverts();

        let reading = self.read_merge(ctx, &mut false, merge, None).await?;
        let parent = reading.first_parent();
        let previous_runs = match &parent {
            Some(parent) if failed_signals.contains(&SignalSource::Ci) => {
                let runs = self
                    .ports
                    .github
                    .commit_runs(merge.repo, parent, CI_RUN_LIMIT);
                self.read_github(ctx, runs).await?.ok()
            }
            _ => None,
        };
        let environments = limits.post_merge_watch.environments.as_slice();
        let previous_deployments = match &parent {
            Some(parent) if failed_signals.contains(&SignalSource::Deployment) => {
                self.read_deployments(ctx, merge.repo, parent, environments)
                    .await?
            }
            _ => None,
        };
        let base_tip = match &reading.pull_request {
            Some(pr) => {
                let tip = reverts.branch_tip(merge.repo, &pr.base_branch);
                self.read_github(ctx, tip).await?.ok()
            }
            None => None,
        };
        let merge_tree = match migration_paths {
            None => {
                let tree = reverts.tree(merge.repo, merge.sha);
                self.read_github(ctx, tree).await?.ok()
            }
            Some(_) => None,
        };
        let policy = protected_policy(&project, &limits);
        let facts = RevertFacts {
            same_repository,
            failed_signals,
            previous_ci: judge_ci(previous_runs.as_deref(), CI_RUN_LIMIT),
            previous_deployment: judge_deployments(environments, previous_deployments.as_deref()),
            merge_sha: merge.sha,
            base_tip_sha: base_tip.as_deref(),
            evidence: reading.evidence(),
            merge_tree: merge_tree.as_ref(),
            migration_paths,
            protected_policy: policy.as_ref(),
        };
        let allowed = check_revert_conditions(&facts);
        Ok(allowed.map(|()| reading.pull_request.map(|pr| pr.title).unwrap_or_default()))
    }

    async fn follow_revert(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        row: &mut FactoryItemStateRow,
        record: &PostMergeRecord,
        revert: &RevertPrRecord,
        merge: Merge<'_>,
        resumed: bool,
    ) -> Result<Option<PassReport>, String> {
        let decided = record.human_reason.is_some();
        let status = self.ports.github.pr_status(merge.repo, revert.number);
        let seen = self.read_github(ctx, status).await?.ok();
        let Comparison { check, shas } = match &seen {
            None if decided => return Ok(None),
            Some(seen) if seen.state == PrState::Open => {
                match self
                    .compare_open_revert(ctx, record, revert, seen, merge)
                    .await?
                {
                    Some(result) => result,
                    None => return Ok(None),
                }
            }
            _ => Comparison::UNREAD,
        };
        if let Some(report) = self.mid_pass_stop(ctx).await? {
            return Ok(Some(report));
        }
        match seen.map(|seen| seen.state) {
            Some(PrState::Merged) => {
                let reverted = ItemEvent::RevertedObserved {
                    revert_pr: revert.number,
                };
                self.apply_row_event(ctx, row, reverted).await?;
            }
            Some(PrState::Closed) if !decided => {
                self.ask_human(ctx, row, HumanReason::RevertClosed).await?;
            }
            Some(PrState::Closed) if resumed => {
                self.apply_row_event(ctx, row, ItemEvent::WatchingCompleted)
                    .await?;
            }
            Some(PrState::Closed) => {}
            Some(PrState::Open) | None => {
                let (base_sha, head_sha) = shas.unzip();
                let unchanged = !decided
                    && revert.check == check
                    && revert.base_sha == base_sha
                    && revert.head_sha == head_sha;
                if !unchanged {
                    let compared = ItemEvent::RevertCompared {
                        check,
                        base_sha,
                        head_sha,
                    };
                    self.save_watch_event(ctx, row, compared).await?;
                }
            }
        }
        Ok(None)
    }

    async fn compare_open_revert(
        &self,
        ctx: &mut PassWorkCtx<'_>,
        record: &PostMergeRecord,
        revert: &RevertPrRecord,
        seen: &PrSnapshot,
        merge: Merge<'_>,
    ) -> Result<Option<Comparison>, String> {
        let reverts = self.ports.github.reverts();
        let repo = merge.repo;
        let mut failed = false;
        let original = self
            .read_next(ctx, &mut failed, reverts.pull_request(repo, merge.pr))
            .await?;
        let tip = match (&original, &seen.base) {
            (Some(original), Some((branch, _))) if *branch == original.base_branch => {
                self.read_next(ctx, &mut failed, reverts.branch_tip(repo, branch))
                    .await?
            }
            _ => None,
        };
        let Some(tip) = tip else {
            return Ok(Some(Comparison::UNREAD));
        };
        if record.human_reason.is_none()
            && revert.base_sha.as_ref() == Some(&tip)
            && revert.head_sha.as_ref() == Some(&seen.head_sha)
        {
            return Ok(None);
        }

        let mergeable = match seen.mergeable {
            PrMergeable::Mergeable => Some("MERGEABLE"),
            PrMergeable::Conflicting => Some("CONFLICTING"),
            PrMergeable::Unknown => None,
        };
        let mut reading = MergeReading::default();
        let mut trees: BTreeMap<String, TreeListing> = BTreeMap::new();
        if seen.mergeable == PrMergeable::Mergeable {
            reading = self.read_merge(ctx, &mut failed, merge, original).await?;
            let shas = [
                Some(merge.sha.to_string()),
                reading.first_parent(),
                Some(tip.clone()),
                Some(seen.head_sha.clone()),
            ];
            for sha in shas.into_iter().flatten() {
                if trees.contains_key(&sha) {
                    continue;
                }
                let tree = self
                    .read_next(ctx, &mut failed, reverts.tree(repo, &sha))
                    .await?;
                if let Some(tree) = tree {
                    trees.insert(sha, tree);
                }
            }
        }
        let first_parent = reading.first_parent();
        let check = compare_revert(&RevertComparison {
            mergeable,
            evidence: reading.evidence(),
            merge: trees.get(merge.sha),
            first_parent: first_parent.as_ref().and_then(|sha| trees.get(sha)),
            base_tip: trees.get(&tip),
            head: trees.get(&seen.head_sha),
        });
        let settled = check != RevertCheck::Pending || (mergeable.is_some() && !failed);
        Ok(Some(Comparison {
            check,
            shas: settled.then(|| (tip, seen.head_sha.clone())),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(message: &str) -> PortError {
        PortError::CommandFailed {
            code: Some(1),
            message: message.to_string(),
        }
    }

    #[test]
    fn regression_revert_refusals_are_told_apart_and_unknown_results_stay_unknown() {
        let cases = [
            (PortError::GhNotFound, Some(HumanReason::GhUnavailable)),
            (
                PortError::SpawnFailed("gh".into()),
                Some(HumanReason::GhUnavailable),
            ),
            (
                failed("unknown command \"revert\" for \"gh pr\""),
                Some(HumanReason::GhUnavailable),
            ),
            (
                failed("unknown flag: --draft"),
                Some(HumanReason::GhUnavailable),
            ),
            (
                PortError::GhUnauthenticated(Some(4), "gh auth login".into()),
                Some(HumanReason::GhPermission),
            ),
            (
                failed(
                    "GraphQL: me does not have the correct permissions to execute `RevertPullRequest`",
                ),
                Some(HumanReason::GhPermission),
            ),
            (
                failed("HTTP 403: Resource not accessible by personal access token"),
                Some(HumanReason::GhPermission),
            ),
            (
                failed("GraphQL: This pull request cannot be reverted because of a merge conflict"),
                Some(HumanReason::Conflict),
            ),
            (
                failed("Pull request #7 can't be reverted because it has not been merged"),
                Some(HumanReason::CreateFailed),
            ),
            (
                PortError::NotFound("no PR".into()),
                Some(HumanReason::CreateFailed),
            ),
            (
                failed("HTTP 403: You have exceeded a secondary rate limit"),
                None,
            ),
            (failed("GraphQL: Something went wrong"), None),
            (failed("HTTP 502: Bad Gateway"), None),
            (PortError::TimedOut("gh pr".into()), None),
            (PortError::Io("pipe".into()), None),
            (PortError::ParseError("PR address".into()), None),
        ];
        for (err, expected) in cases {
            assert_eq!(creation_refusal(&err), expected, "{err}");
        }
    }

    #[test]
    fn regression_revert_draft_names_the_pull_request_and_carries_the_marker() {
        let repo = RepoRef::parse("acme/shop").expect("repo");
        let sha = "1".repeat(40);
        let merge = Merge {
            repo: &repo,
            pr: 7,
            sha: &sha,
        };
        let draft = draft_revert("item-7", merge, "Fix cart");
        assert_eq!(draft.pr, 7);
        assert_eq!(draft.title, "Revert \"Fix cart\"");
        let lines: Vec<&str> = draft.body.lines().collect();
        assert_eq!(lines.first(), Some(&"Reverts acme/shop#7"));
        assert_eq!(lines.last(), Some(&"<!-- afdesk-revert:item-7 -->"));
        assert!(draft.body.contains(&sha));
        let long = draft_revert("item-7", merge, &"가".repeat(300));
        assert_eq!(long.title.chars().count(), MAX_TITLE_CHARS + 9);
    }
}
