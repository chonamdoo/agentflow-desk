use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io;
use std::path::Path;
use std::sync::Arc;

use af_desk_db::DeskDb;
use af_desk_db::worktree_claims::{WorktreePublication, WorktreeRetirementClaim};
use tokio::time::Instant;

use super::{
    WorktreeRemovalOutcome, git_stdout_with_stdin, kept_while_git_runs, outcome_from_claim_error,
};
use crate::factory::github_gh::{GhCli, PullRequestHead};
pub use crate::factory::loop_task::{parse_github_remote_url, resolve_project_repo};
use crate::factory::ports::{PortError, RepoRef};
use crate::http_primitives::run_db;

const COMMITS_PER_GIT_CALL: usize = 500;
const HEAD_HISTORY_ONLY_MESSAGE: &str =
    "The worktree has commits that exist only in its own HEAD history, so it was kept";

struct HeadPosition {
    commit: String,
    branch: Option<String>,
}

struct HeadHistory {
    commits: BTreeSet<String>,
    created_from: Option<String>,
}

#[derive(Default)]
struct BranchRefs {
    local: Vec<LocalBranch>,
    remote: Vec<(String, String)>,
}

struct LocalBranch {
    name: String,
    commit: String,
    upstream: Option<(String, String)>,
}

#[derive(Default)]
struct Remotes {
    names: Vec<String>,
    without_github: BTreeSet<String>,
    repositories: BTreeMap<String, RepoRef>,
}

fn unpublished(reason: &str) -> WorktreeRemovalOutcome {
    WorktreeRemovalOutcome::kept_with_reason("unsafe_worktree", reason)
}

fn unconfirmed(what: &str) -> WorktreeRemovalOutcome {
    WorktreeRemovalOutcome::kept_with_reason(
        "inspection_failed",
        format!("Could not confirm {what}, so the worktree was kept"),
    )
}

async fn git_text_with_stdin(
    worktree: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
    what: &str,
) -> Result<String, WorktreeRemovalOutcome> {
    let still_running = |err: io::Error| kept_while_git_runs(worktree, &err);
    git_stdout_with_stdin(worktree, args, stdin)
        .await
        .map_err(still_running)?
        .and_then(|raw| String::from_utf8(raw).ok())
        .ok_or_else(|| unconfirmed(what))
}

async fn git_text(
    worktree: &Path,
    args: &[&str],
    what: &str,
) -> Result<String, WorktreeRemovalOutcome> {
    git_text_with_stdin(worktree, args, None, what).await
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|line| !line.trim().is_empty())
}

async fn read_head(worktree: &Path) -> Result<HeadPosition, WorktreeRemovalOutcome> {
    let what = "the current commit";
    let commit = git_text(worktree, &["rev-parse", "--verify", "HEAD^{commit}"], what).await?;
    let branch = git_text(worktree, &["branch", "--show-current"], what).await?;
    Ok(HeadPosition {
        commit: commit.trim().to_string(),
        branch: Some(branch.trim().to_string()).filter(|name| !name.is_empty()),
    })
}

async fn read_history(worktree: &Path) -> Result<HeadHistory, WorktreeRemovalOutcome> {
    let log = git_text(
        worktree,
        &[
            "log",
            "-g",
            "--no-show-signature",
            "--format=%H%x09%gs",
            "HEAD",
            "--",
        ],
        "the commits that this worktree visited",
    )
    .await?;
    let entries: Vec<(&str, &str)> = lines(&log)
        .map(|line| line.split_once('\t').unwrap_or((line, "unknown")))
        .collect();
    Ok(HeadHistory {
        commits: entries
            .iter()
            .map(|(commit, _)| commit.to_string())
            .collect(),
        created_from: entries
            .last()
            .filter(|(_, action)| action.trim().is_empty())
            .map(|(commit, _)| commit.to_string()),
    })
}

async fn read_branches(worktree: &Path) -> Result<BranchRefs, WorktreeRemovalOutcome> {
    let listed = git_text(
        worktree,
        &[
            "for-each-ref",
            "--format=%(objectname)%09%(refname)%09%(upstream:remotename)%09%(upstream:remoteref)",
            "refs/heads",
            "refs/remotes",
        ],
        "the branches of this repository",
    )
    .await?;
    let mut refs = BranchRefs::default();
    for line in lines(&listed) {
        let mut fields = line.split('\t');
        let (Some(commit), Some(name)) = (fields.next(), fields.next()) else {
            return Err(unconfirmed("the branches of this repository"));
        };
        if let Some(name) = name.strip_prefix("refs/remotes/") {
            refs.remote.push((name.to_string(), commit.to_string()));
        } else if let Some(name) = name.strip_prefix("refs/heads/") {
            let upstream = match (fields.next(), fields.next()) {
                (Some(remote), Some(target)) => target
                    .strip_prefix("refs/heads/")
                    .map(|branch| (remote.to_string(), branch.to_string())),
                _ => None,
            };
            refs.local.push(LocalBranch {
                name: name.to_string(),
                commit: commit.to_string(),
                upstream,
            });
        }
    }
    Ok(refs)
}

async fn read_remotes(worktree: &Path) -> Result<Remotes, WorktreeRemovalOutcome> {
    let what = "the remotes of this repository";
    let mut remotes = Remotes::default();
    let config = git_text(worktree, &["config", "--null", "--list"], what).await?;
    let mut configured: BTreeMap<&str, String> = BTreeMap::new();
    for (key, url) in config
        .split('\0')
        .filter_map(|entry| entry.split_once('\n'))
    {
        let name = key.strip_prefix("remote.").and_then(|rest| {
            rest.strip_suffix(".url")
                .or_else(|| rest.strip_suffix(".pushurl"))
        });
        if let Some(name) = name {
            let urls = configured.entry(name).or_default();
            urls.push_str(url);
            urls.push('\n');
        }
    }
    for (name, mut urls) in configured {
        for args in [
            &["remote", "get-url", "--all", name][..],
            &["remote", "get-url", "--push", "--all", name][..],
        ] {
            urls.push_str(&git_text(worktree, args, what).await?);
        }
        let mut has_github = false;
        for repo in lines(&urls).filter_map(|url| parse_github_remote_url(url.trim())) {
            has_github = true;
            remotes.add_repository(repo);
        }
        if !has_github {
            remotes.without_github.insert(name.to_string());
        }
        remotes.names.push(name.to_string());
    }
    Ok(remotes)
}

impl Remotes {
    fn add_repository(&mut self, repo: RepoRef) {
        self.repositories
            .entry(repo.slug().to_ascii_lowercase())
            .or_insert(repo);
    }

    fn split_tracking_name<'a>(&'a self, tracking: &'a str) -> Option<(&'a str, &'a str)> {
        self.names
            .iter()
            .filter_map(|remote| {
                let branch = tracking.strip_prefix(remote.as_str())?.strip_prefix('/')?;
                Some((remote.as_str(), branch))
            })
            .max_by_key(|(remote, _)| remote.len())
            .filter(|(_, branch)| *branch != "HEAD")
    }
}

struct OwnWork {
    commits: BTreeSet<String>,
    visited: BTreeSet<String>,
    created_from: Option<String>,
    pull_names: Vec<(String, String)>,
    head_branches: BTreeSet<String>,
    base_branches: BTreeSet<String>,
    may_have_pull_request: bool,
    has_unknown_host: bool,
}

impl OwnWork {
    fn collect(
        head: &HeadPosition,
        history: &HeadHistory,
        refs: &BranchRefs,
        remotes: &Remotes,
        recorded: &WorktreePublication,
    ) -> Self {
        let base_branches: BTreeSet<String> = recorded
            .base_branch
            .iter()
            .flat_map(|base| {
                let without_remote = remotes.split_tracking_name(base).map(|(_, branch)| branch);
                [Some(base.as_str()), without_remote]
            })
            .flatten()
            .filter(|base| head.branch.as_deref() != Some(*base))
            .map(ToString::to_string)
            .collect();
        let mut visited = history.commits.clone();
        visited.insert(head.commit.clone());
        if let Some(start) = &history.created_from {
            visited.remove(start);
        }
        let left_at_visited_commit = refs
            .local
            .iter()
            .filter(|branch| visited.contains(&branch.commit))
            .map(|branch| &branch.name);
        let local_branches: BTreeSet<String> = recorded
            .branches
            .iter()
            .chain(left_at_visited_commit)
            .filter(|name| !base_branches.contains(*name))
            .chain(&head.branch)
            .cloned()
            .collect();
        let own_refs = || {
            refs.local
                .iter()
                .filter(|branch| local_branches.contains(&branch.name))
        };
        let is_own_target = |(_, branch): &(&str, &str)| !base_branches.contains(*branch);
        let upstreams: Vec<(&str, &str)> = own_refs()
            .filter_map(|branch| branch.upstream.as_ref())
            .map(|(remote, branch)| (remote.as_str(), branch.as_str()))
            .filter(is_own_target)
            .collect();
        let pushed: Vec<(&str, &str)> = refs
            .remote
            .iter()
            .filter_map(|(name, commit)| Some((remotes.split_tracking_name(name)?, commit)))
            .filter(|((_, branch), commit)| {
                visited.contains(*commit) || local_branches.contains(*branch)
            })
            .map(|(target, _)| target)
            .filter(is_own_target)
            .collect();
        let has_unknown_host = upstreams
            .iter()
            .chain(&pushed)
            .any(|(remote, _)| remotes.without_github.contains(*remote));
        let may_have_pull_request =
            !(visited.is_empty() && upstreams.is_empty() && pushed.is_empty());
        let names = |targets: &[(&str, &str)]| -> Vec<String> {
            targets
                .iter()
                .map(|(_, branch)| branch.to_string())
                .collect()
        };
        let pull_names = own_refs()
            .flat_map(|branch| {
                let upstream = branch
                    .upstream
                    .as_ref()
                    .map(|(_, target)| target)
                    .filter(|target| !base_branches.contains(*target));
                std::iter::once(&branch.name)
                    .chain(upstream)
                    .map(|name| (branch.commit.clone(), name.clone()))
            })
            .collect();
        let mut head_branches = local_branches.clone();
        head_branches.extend(names(&upstreams));
        head_branches.extend(names(&pushed));
        let mut commits: BTreeSet<String> =
            own_refs().map(|branch| branch.commit.clone()).collect();
        commits.extend(visited.iter().cloned());
        commits.insert(head.commit.clone());
        Self {
            commits,
            visited,
            created_from: history.created_from.clone(),
            pull_names,
            head_branches,
            base_branches,
            may_have_pull_request,
            has_unknown_host,
        }
    }

    fn holds(&self, pull: &PullRequestHead) -> bool {
        self.head_branches.contains(&pull.branch)
            || (self.visited.contains(&pull.commit) && !self.base_branches.contains(&pull.branch))
    }
}

async fn open_pull_request(
    github: &GhCli,
    remotes: &Remotes,
    work: &OwnWork,
    linked: &HashSet<(String, u64)>,
) -> Result<Option<String>, PortError> {
    for (key, repo) in &remotes.repositories {
        for pull in github.pull_request_heads(repo, None).await? {
            if linked.contains(&(key.clone(), pull.number)) || work.holds(&pull) {
                return Ok(Some(format!("{}#{}", repo.slug(), pull.number)));
            }
        }
    }
    Ok(None)
}

async fn ended_pull_request_commits(
    github: &GhCli,
    remotes: &Remotes,
    branches: &BTreeSet<&str>,
) -> Result<Vec<String>, PortError> {
    let mut commits = Vec::new();
    for repo in remotes.repositories.values() {
        for branch in branches {
            let pulls = github.pull_request_heads(repo, Some(branch)).await?;
            commits.extend(
                pulls
                    .into_iter()
                    .filter(|pull| !pull.is_open)
                    .map(|pull| pull.commit),
            );
        }
    }
    Ok(commits)
}

async fn before<T>(
    deadline: Instant,
    lookup: impl Future<Output = Result<T, PortError>>,
) -> Result<T, WorktreeRemovalOutcome> {
    match tokio::time::timeout_at(deadline, lookup).await {
        Ok(Ok(found)) => Ok(found),
        Ok(Err(err)) => Err(unconfirmed(&format!("the pull request state ({err})"))),
        Err(_) => Err(unconfirmed("the pull request state in time")),
    }
}

async fn commits_without_a_ref(
    worktree: &Path,
    commits: &BTreeSet<String>,
) -> Result<HashSet<String>, WorktreeRemovalOutcome> {
    let mut found = HashSet::new();
    let commits: Vec<&str> = commits.iter().map(String::as_str).collect();
    for part in commits.chunks(COMMITS_PER_GIT_CALL) {
        let mut args = vec!["rev-list", "--ignore-missing"];
        args.extend(part);
        args.extend(["--not", "--exclude=HEAD", "--all", "--"]);
        let listed = git_text(worktree, &args, "which commits are on a branch").await?;
        found.extend(lines(&listed).map(ToString::to_string));
    }
    Ok(found)
}

async fn unpushed_commits(
    worktree: &Path,
    work: &OwnWork,
    has_remotes: bool,
    ended: &[String],
) -> Result<HashSet<String>, WorktreeRemovalOutcome> {
    let local_bases = work
        .base_branches
        .iter()
        .filter(|_| !has_remotes)
        .map(|base| format!("^refs/heads/{base}"));
    let excluded: Vec<String> = work
        .created_from
        .iter()
        .chain(ended)
        .map(|commit| format!("^{commit}"))
        .chain(local_bases)
        .collect();
    let without_a_ref = commits_without_a_ref(worktree, &work.commits).await?;
    let on_a_ref: Vec<&str> = work
        .commits
        .iter()
        .filter(|commit| !without_a_ref.contains(*commit))
        .map(String::as_str)
        .collect();
    let mut unpushed = HashSet::new();
    for part in on_a_ref.chunks(COMMITS_PER_GIT_CALL) {
        let mut args = vec!["rev-list", "--ignore-missing"];
        args.extend(part);
        args.extend(excluded.iter().map(String::as_str));
        args.extend(["--not", "--remotes", "--"]);
        let found = git_text(worktree, &args, "whether every commit was pushed").await?;
        unpushed.extend(lines(&found).map(ToString::to_string));
    }
    Ok(unpushed)
}

async fn has_commits_only_in_history(
    worktree: &Path,
    history: &HeadHistory,
) -> Result<bool, WorktreeRemovalOutcome> {
    let without_a_ref = commits_without_a_ref(worktree, &history.commits).await?;
    if without_a_ref.is_empty() {
        return Ok(false);
    }
    let what = "whether every visited commit is still on a branch";
    let branch_log = git_text(
        worktree,
        &[
            "log",
            "-g",
            "--no-show-signature",
            "--format=%H",
            "--branches",
            "--",
        ],
        what,
    )
    .await?;
    let kept_by_branches: BTreeSet<&str> = lines(&branch_log).collect();
    let pending: Vec<&str> = history
        .commits
        .iter()
        .filter(|commit| {
            without_a_ref.contains(*commit) && !kept_by_branches.contains(commit.as_str())
        })
        .map(String::as_str)
        .collect();
    if pending.is_empty() {
        return Ok(false);
    }
    if kept_by_branches.is_empty() {
        return Ok(true);
    }
    let mut input = String::new();
    for &commit in &pending {
        input.push_str(commit);
        input.push('\n');
    }
    input.push_str("--not\n");
    for &commit in &kept_by_branches {
        input.push_str(commit);
        input.push('\n');
    }
    let unpreserved = git_text_with_stdin(
        worktree,
        &[
            "rev-list",
            "--ignore-missing",
            "--max-count=1",
            "--stdin",
            "--",
        ],
        Some(input.as_bytes()),
        what,
    )
    .await?;
    Ok(lines(&unpreserved).next().is_some())
}

pub(crate) async fn has_history_only_commits(worktree: &Path) -> Option<bool> {
    let history = read_history(worktree).await.ok()?;
    has_commits_only_in_history(worktree, &history).await.ok()
}

pub(super) async fn ensure_history_preserved(
    worktree: &Path,
) -> Result<(), WorktreeRemovalOutcome> {
    let history = read_history(worktree).await?;
    if has_commits_only_in_history(worktree, &history).await? {
        return Err(unpublished(HEAD_HISTORY_ONLY_MESSAGE));
    }
    Ok(())
}

pub(super) async fn ensure_published(
    db: &Arc<DeskDb>,
    claim: &Arc<WorktreeRetirementClaim>,
    worktree: &Path,
    github: &GhCli,
) -> Result<(), WorktreeRemovalOutcome> {
    let held = Arc::clone(claim);
    let (recorded, project_repo) = run_db(db, move |db| {
        let recorded = db.worktree_publication(&held)?;
        let project = db.get_project(&held.project_id)?;
        Ok((recorded, resolve_project_repo(&project)))
    })
    .await
    .map_err(outcome_from_claim_error)?;

    let head = read_head(worktree).await?;
    let history = read_history(worktree).await?;
    let refs = read_branches(worktree).await?;
    let mut remotes = read_remotes(worktree).await?;
    if let Some(repo) = project_repo {
        remotes.add_repository(repo);
    }
    let mut linked = HashSet::new();
    for (slug, number) in &recorded.pull_requests {
        let repo = RepoRef::parse(slug)
            .map_err(|_| unconfirmed("the repository of a linked pull request"))?;
        linked.insert((repo.slug().to_ascii_lowercase(), *number));
        remotes.add_repository(repo);
    }

    let work = OwnWork::collect(&head, &history, &refs, &remotes, &recorded);
    let deadline = Instant::now() + github.timeout();
    if (work.may_have_pull_request || !linked.is_empty())
        && let Some(pull) = before(
            deadline,
            open_pull_request(github, &remotes, &work, &linked),
        )
        .await?
    {
        return Err(unpublished(&format!(
            "Pull request {pull} is still open, so the worktree was kept"
        )));
    }
    if work.has_unknown_host {
        return Err(unconfirmed(
            "the pull request state on a remote that is not GitHub",
        ));
    }
    let has_remotes = !remotes.names.is_empty();
    let unpushed = unpushed_commits(worktree, &work, has_remotes, &[]).await?;
    if !unpushed.is_empty() {
        let branches: BTreeSet<&str> = work
            .pull_names
            .iter()
            .filter(|(tip, _)| unpushed.contains(tip))
            .map(|(_, name)| name.as_str())
            .collect();
        let ended = before(
            deadline,
            ended_pull_request_commits(github, &remotes, &branches),
        )
        .await?;
        if !unpushed_commits(worktree, &work, has_remotes, &ended)
            .await?
            .is_empty()
        {
            return Err(unpublished(
                "The worktree has commits that were not pushed, so it was kept",
            ));
        }
    }

    let latest = read_history(worktree).await?;
    let current = read_head(worktree).await?;
    if current.commit != head.commit
        || current.branch != head.branch
        || latest.commits != history.commits
    {
        return Err(unconfirmed(
            "the worktree because its commits changed during the check",
        ));
    }
    if has_commits_only_in_history(worktree, &latest).await? {
        return Err(unpublished(HEAD_HISTORY_ONLY_MESSAGE));
    }
    Ok(())
}
