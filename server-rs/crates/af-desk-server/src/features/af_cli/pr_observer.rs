use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use af_desk_db::InboxItemRecord;
use af_desk_db::write::{now_iso, now_millis};
use af_redact::redact_sensitive_text_untruncated;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

use crate::config::HostMode;
use crate::factory::github_gh::GhCli;
use crate::factory::ports::{GithubPort, PortError, PrState, RepoRef};
use crate::features::af_cli::attach::epoch_ms_to_rfc3339;
use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, AfInvokeResult, invoke_af_with_options,
};
use crate::features::af_cli::projector::AfProjector;
use crate::publish_credential::PublishCredentialHandle;
use crate::routes_wave0::HostModeHandle;
use crate::session_pr_feedback::{
    PrFeedbackFetchError, PrFeedbackPollerState, global_pr_feedback_poller_state, map_gh_error,
};

/// Condition under which this module is removed.
pub const UNSHIP_TRIGGER: &str = "Remove pr_observer.rs, its line in af_cli/mod.rs, its spawn in server.rs and pr_notices in server.rs and attach_inbox.rs when the af core records pull requests merged elsewhere without being called.";

const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
const TEST_INTERVAL_ENV: &str = "AFDESK_TEST_PR_OBSERVER_SECS";
const OBSERVE_INTERVAL_SECS: u64 = 60;
const MAX_READS_PER_ROUND: usize = 20;
const MAX_REASON_CHARS: usize = 300;
const UNREACHABLE_AFTER_MS: i64 = 600_000;
const AF_REFUSED: i32 = 2;
const AF_SHA_MISMATCH: &str = "sha_mismatch";

#[derive(Clone)]
struct OpenPr {
    project: String,
    card: String,
    repo: RepoRef,
    number: u64,
    project_path: PathBuf,
}

#[derive(Default)]
struct Board {
    open: BTreeMap<String, OpenPr>,
    unreadable_projects: BTreeSet<String>,
}

impl Board {
    fn still_has(&self, run: &str, pr: &OpenPr) -> bool {
        match self.open.get(run) {
            Some(open) => open.number == pr.number && open.repo.slug() == pr.repo.slug(),
            None => self.unreadable_projects.contains(&pr.project),
        }
    }
}

struct Problem {
    pr: OpenPr,
    since_ms: i64,
    reason: String,
}

struct Unread {
    problem: Problem,
    failing_ms: i64,
    counted_until_ms: i64,
}

enum Held {
    Refused(String),
    Unread(PrFeedbackFetchError),
}

struct RoundClock {
    started_at_ms: i64,
    started: Instant,
}

impl RoundClock {
    fn now_ms(&self) -> i64 {
        let elapsed = i64::try_from(self.started.elapsed().as_millis()).unwrap_or(i64::MAX);
        self.started_at_ms.saturating_add(elapsed)
    }
}

/// What one round read from GitHub and what `af` answered.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ObserveReport {
    /// Runs whose pull request was read, in order.
    pub read: Vec<String>,
    /// Runs whose merge `af` recorded.
    pub recorded: Vec<String>,
    /// Runs that stay `PR_OPEN` because GitHub could not be read or `af` refused, with the reason.
    pub held: Vec<(String, String)>,
}

/// Reads the pull request of every `PR_OPEN` run, lets `af merge --observed` record the merged ones
/// and publishes the inbox items of those that stay open for a reason a person has to see.
pub struct PrObserver {
    home_dir: PathBuf,
    gh: GhCli,
    publish_credential: Option<Arc<PublishCredentialHandle>>,
    waits: PrFeedbackPollerState,
    last_read: Option<String>,
    mismatched: BTreeMap<String, Problem>,
    unread: BTreeMap<String, Unread>,
    notices: watch::Sender<Vec<InboxItemRecord>>,
}

impl PrObserver {
    pub fn new(
        home_dir: PathBuf,
        gh: GhCli,
        publish_credential: Option<Arc<PublishCredentialHandle>>,
        notices: watch::Sender<Vec<InboxItemRecord>>,
    ) -> Self {
        Self {
            home_dir,
            gh,
            publish_credential,
            waits: PrFeedbackPollerState::default(),
            last_read: None,
            mismatched: BTreeMap::new(),
            unread: BTreeMap::new(),
            notices,
        }
    }

    /// Reads the due pull requests one at a time, continuing after the last one of the previous round.
    pub async fn run_round(&mut self, now_ms: i64, stop: &watch::Receiver<bool>) -> ObserveReport {
        let clock = RoundClock {
            started_at_ms: now_ms,
            started: Instant::now(),
        };
        let argv = ["status", "--all", "--board"];
        let board = match self.call_af(&self.home_dir, &argv, AfCallKind::Read).await {
            Ok(out) if out.code == Some(0) && !out.timed_out => out.stdout,
            _ => return ObserveReport::default(),
        };
        let Some(board) = read_board(&board) else {
            return ObserveReport::default();
        };
        self.follow_board(&board, clock.now_ms());
        let report = self.read_due(&board, &clock, stop).await;
        self.publish_notices();
        report
    }

    async fn read_due(
        &mut self,
        board: &Board,
        clock: &RoundClock,
        stop: &watch::Receiver<bool>,
    ) -> ObserveReport {
        let mut report = ObserveReport::default();
        let (next, wrapped): (Vec<_>, Vec<_>) = board
            .open
            .iter()
            .partition(|(run, _)| self.last_read.as_ref().is_none_or(|last| *run > last));
        for (run, pr) in next.into_iter().chain(wrapped) {
            let now_ms = clock.now_ms();
            if report.read.len() == MAX_READS_PER_ROUND
                || *stop.borrow()
                || self.waits.is_globally_rate_limited(now_ms)
            {
                break;
            }
            let repo = pr.repo.slug();
            let number = i64::try_from(pr.number).unwrap_or(i64::MAX);
            if !self.waits.is_due(&repo, number, now_ms) {
                continue;
            }
            self.last_read = Some(run.clone());
            report.read.push(run.clone());
            let outcome = self.observe(run, pr).await;
            let now_ms = clock.now_ms();
            let reason = match outcome {
                Ok(recorded) => {
                    self.waits.record_success(&repo, number);
                    self.unread.remove(run);
                    self.mismatched.remove(run);
                    if recorded {
                        report.recorded.push(run.clone());
                    }
                    continue;
                }
                Err(Held::Refused(message)) => {
                    self.waits.record_transient_failure(&repo, number, now_ms);
                    self.unread.remove(run);
                    let reason = bounded_reason(&message);
                    if reason.contains(AF_SHA_MISMATCH) {
                        self.mismatched
                            .entry(run.clone())
                            .or_insert_with(|| Problem::new(pr, now_ms))
                            .reason
                            .clone_from(&reason);
                    }
                    reason
                }
                Err(Held::Unread(PrFeedbackFetchError::RateLimited {
                    retry_after_secs,
                    message,
                })) => {
                    self.waits
                        .record_rate_limit(&repo, number, retry_after_secs, now_ms);
                    bounded_reason(&message)
                }
                Err(Held::Unread(
                    PrFeedbackFetchError::Transient(message)
                    | PrFeedbackFetchError::NotFound(message)
                    | PrFeedbackFetchError::Permanent(message),
                )) => {
                    self.waits.record_transient_failure(&repo, number, now_ms);
                    let reason = bounded_reason(&message);
                    self.unread
                        .entry(run.clone())
                        .or_insert_with(|| Unread {
                            problem: Problem::new(pr, now_ms),
                            failing_ms: 0,
                            counted_until_ms: now_ms,
                        })
                        .problem
                        .reason
                        .clone_from(&reason);
                    reason
                }
            };
            report.held.push((run.clone(), reason));
        }
        report
    }

    fn follow_board(&mut self, board: &Board, now_ms: i64) {
        let limited_until_ms = self.waits.global_rate_limited_until_ms().min(now_ms);
        self.mismatched
            .retain(|run, problem| board.still_has(run, &problem.pr));
        self.unread
            .retain(|run, unread| board.still_has(run, &unread.problem.pr));
        for unread in self.unread.values_mut() {
            let counted_from_ms = unread.counted_until_ms.max(limited_until_ms);
            unread.failing_ms = unread
                .failing_ms
                .saturating_add(now_ms.saturating_sub(counted_from_ms).max(0));
            unread.counted_until_ms = now_ms;
        }
    }

    fn publish_notices(&self) {
        let mismatched = self
            .mismatched
            .iter()
            .map(|(run, problem)| problem.mismatch_notice(run));
        let unreachable = self
            .unread
            .iter()
            .filter(|(_, unread)| unread.failing_ms >= UNREACHABLE_AFTER_MS)
            .map(|(run, unread)| unread.problem.unreachable_notice(run));
        let notices: Vec<InboxItemRecord> = mismatched.chain(unreachable).collect();
        self.notices.send_if_modified(|current| {
            let changed = json!(current) != json!(notices);
            if changed {
                *current = notices;
            }
            changed
        });
    }

    async fn observe(&self, run: &str, pr: &OpenPr) -> Result<bool, Held> {
        let snapshot = self
            .gh
            .pr_status(&pr.repo, pr.number)
            .await
            .map_err(|err| Held::Unread(map_gh_error(err)))?;
        if snapshot.state != PrState::Merged {
            return Ok(false);
        }
        let argv = ["merge", "--run", run, "--observed"];
        let out = self
            .call_af(&pr.project_path, &argv, AfCallKind::Write)
            .await
            .map_err(|message| Held::Unread(PrFeedbackFetchError::Transient(message)))?;
        if out.code == Some(0) && !out.timed_out {
            return Ok(true);
        }
        let message = first_line(&out).to_string();
        if out.code == Some(AF_REFUSED) && !out.timed_out {
            return Err(Held::Refused(message));
        }
        Err(Held::Unread(map_gh_error(PortError::CommandFailed {
            code: out.code,
            message,
        })))
    }

    async fn call_af(
        &self,
        cwd: &Path,
        args: &[&str],
        kind: AfCallKind,
    ) -> Result<AfInvokeResult, String> {
        let argv: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
        invoke_af_with_options(AfInvokeOptions {
            home_dir: &self.home_dir,
            cwd,
            argv: &argv,
            kind,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: self.publish_credential.as_deref(),
        })
        .await
        .map_err(|err| format!("{}: {}", err.code, err.message))
    }

    fn share_rate_limit(&mut self) {
        let shared: &Mutex<PrFeedbackPollerState> = global_pr_feedback_poller_state();
        let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
        self.waits
            .merge_global_rate_limit(shared.global_rate_limited_until_ms());
        shared.merge_global_rate_limit(self.waits.global_rate_limited_until_ms());
    }
}

/// Observes once per interval until shutdown and refreshes the board projection after `af` recorded a merge.
pub fn spawn_pr_observer(
    mut observer: PrObserver,
    projector: Arc<AfProjector>,
    host_mode: HostModeHandle,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let env = |name: &str| std::env::var(name).ok();
    let Some(period) = observe_interval(
        env(CLASS_B_OFF_ENV).as_deref(),
        env(TEST_INTERVAL_ENV).as_deref(),
    ) else {
        return;
    };
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            tokio::select! {
                _ = ticker.tick() => {}
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                    continue;
                }
            }
            if host_mode.current_mode() != HostMode::Normal {
                continue;
            }
            observer.share_rate_limit();
            let report = observer.run_round(now_millis(), &shutdown_rx).await;
            observer.share_rate_limit();
            for (run, reason) in &report.held {
                eprintln!("af pr observer: run {run} stays PR_OPEN: {reason}");
            }
            if !report.recorded.is_empty() {
                projector.notify_refresh();
            }
        }
    });
}

fn observe_interval(class_b_off: Option<&str>, test_secs: Option<&str>) -> Option<Duration> {
    if class_b_off.map(str::trim) == Some("1") {
        return None;
    }
    let secs = test_secs
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|secs| *secs > 0)
        .unwrap_or(OBSERVE_INTERVAL_SECS);
    Some(Duration::from_secs(secs))
}

impl Problem {
    pub fn new(pr: &OpenPr, since_ms: i64) -> Self {
        Self {
            pr: pr.clone(),
            since_ms,
            reason: String::new(),
        }
    }

    fn mismatch_notice(&self, run: &str) -> InboxItemRecord {
        let number = self.pr.number;
        self.notice(
            run,
            "merge_mismatch",
            "merged",
            format!("병합된 커밋이 검사한 커밋과 달라요: PR #{number}"),
            format!(
                "GitHub에서 병합된 커밋이 검사를 통과한 커밋과 달라서 병합으로 적지 않았어요. GitHub에서 바뀐 내용을 확인해 주세요. af 응답: {}",
                self.reason
            ),
        )
    }

    fn unreachable_notice(&self, run: &str) -> InboxItemRecord {
        let number = self.pr.number;
        self.notice(
            run,
            "pr_unreachable",
            "open",
            format!("PR 상태를 10분 넘게 못 읽었어요: PR #{number}"),
            format!(
                "이 PR이 병합됐는지 알 수 없어요. 다시 읽히면 이 항목은 저절로 사라져요. 마지막 오류: {}",
                self.reason
            ),
        )
    }

    fn notice(
        &self,
        run: &str,
        suffix: &str,
        pr_state: &str,
        title: String,
        body: String,
    ) -> InboxItemRecord {
        let OpenPr {
            project,
            card,
            repo,
            number,
            ..
        } = &self.pr;
        let url = format!("https://github.com/{}/pull/{number}", repo.slug());
        let since = u64::try_from(self.since_ms)
            .ok()
            .and_then(epoch_ms_to_rfc3339)
            .unwrap_or_else(now_iso);
        InboxItemRecord {
            id: format!("af:{project}:{card}:{run}:{suffix}"),
            kind: "run_failed".to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            notify: "failure".to_string(),
            title,
            body: Some(body),
            project_id: Some(project.clone()),
            session_id: None,
            thread_id: None,
            item_id: None,
            request_id: None,
            issue: None,
            pr: Some(json!({ "number": number, "url": &url, "state": pr_state })),
            automation_run_id: None,
            attempts: 1,
            created_at: since.clone(),
            updated_at: since,
            resolved_at: None,
            resolution: Some(json!({ "af": {
                "project": project,
                "cardKey": card,
                "run": run,
                "pr": { "number": number, "url": &url },
                "reason": &self.reason,
            }})),
            questions: None,
        }
    }
}

fn first_line(out: &AfInvokeResult) -> &str {
    [&out.stderr, &out.stdout]
        .into_iter()
        .flat_map(|text| text.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("af merge --observed failed without a message")
}

fn bounded_reason(message: &str) -> String {
    redact_sensitive_text_untruncated(message)
        .chars()
        .take(MAX_REASON_CHARS)
        .collect()
}

fn read_board(raw: &str) -> Option<Board> {
    let snapshot: Value = serde_json::from_str(raw.trim()).ok()?;
    let mut read = Board::default();
    for project in snapshot.get("projects")?.as_array()? {
        let (Some(id), Some(path)) = (
            project.get("id").and_then(Value::as_str),
            project.get("path").and_then(Value::as_str),
        ) else {
            continue;
        };
        let board = project.get("board").unwrap_or(project);
        if board.get("runs").is_none_or(|runs| !runs.is_array()) {
            read.unreadable_projects.insert(id.to_string());
            continue;
        }
        for run in entries(board, "runs") {
            if run.get("card_state").and_then(Value::as_str) != Some("PR_OPEN") {
                continue;
            }
            let recorded = entries(board, "prs").iter().find(|pr| {
                pr.get("run") == run.get("run") && pr.get("merged") == Some(&Value::Bool(false))
            });
            let target = recorded
                .and_then(|pr| pr.get("url"))
                .and_then(Value::as_str)
                .and_then(parse_pr_url);
            if let (Some(run), Some((repo, number))) =
                (run.get("run").and_then(Value::as_str), target)
            {
                read.open.insert(
                    run.to_string(),
                    OpenPr {
                        project: id.to_string(),
                        card: card_key(board, run),
                        repo,
                        number,
                        project_path: PathBuf::from(path),
                    },
                );
            }
        }
    }
    Some(read)
}

fn card_key(board: &Value, run: &str) -> String {
    let of_run = |item: &&Value| item.get("run").and_then(Value::as_str) == Some(run);
    let card = entries(board, "cards")
        .iter()
        .find(of_run)
        .and_then(|card| card.get("key"))
        .and_then(Value::as_str);
    let origin = entries(board, "runs")
        .iter()
        .find(of_run)
        .and_then(|item| item.get("origin"))
        .and_then(Value::as_str)
        .and_then(|origin| origin.strip_prefix("card:"));
    card.or(origin).unwrap_or(run).to_string()
}

fn entries<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn parse_pr_url(url: &str) -> Option<(RepoRef, u64)> {
    let mut parts = url
        .trim()
        .strip_prefix("https://github.com/")?
        .trim_end_matches('/')
        .split('/');
    let repo = RepoRef::new(parts.next()?, parts.next()?).ok()?;
    if parts.next()? != "pull" {
        return None;
    }
    let number = parts.next()?.parse::<u64>().ok().filter(|n| *n > 0)?;
    parts.next().is_none().then_some((repo, number))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_prs_keeps_only_unmerged_pr_open_runs_with_a_readable_address() {
        let run = |id: &str, state: &str| json!({ "run": id, "card_state": state, "origin": format!("card:origin-{id}") });
        let pr = |id: &str, url: &str, merged: bool| json!({ "run": id, "sha": "s", "url": url, "merged": merged });
        let board = json!({ "schema": "af-board/1", "projects": [
            { "id": "p1", "path": "/repo", "board": {
                "runs": [
                    run("open", "PR_OPEN"), run("merged", "MERGED"), run("working", "WORKING"),
                    run("no-pr", "PR_OPEN"), run("elsewhere", "PR_OPEN"), run("stale", "PR_OPEN"),
                    run("no-card", "PR_OPEN")
                ],
                "cards": [{ "key": "c1", "run": "open", "card_state": "PR_OPEN" }],
                "prs": [
                    pr("open", "https://github.com/acme/demo/pull/7", false),
                    pr("merged", "https://github.com/acme/demo/pull/8", true),
                    pr("working", "https://github.com/acme/demo/pull/9", false),
                    pr("elsewhere", "https://example.invalid/pr/42", false),
                    pr("stale", "https://github.com/acme/demo/pull/10", true),
                    pr("no-card", "https://github.com/acme/demo/pull/11", false)
                ]
            }},
            { "id": "unreadable", "path": "/broken", "error": "x" }
        ]});
        let board = read_board(&board.to_string()).expect("board");
        let open = &board.open;
        assert_eq!(open.keys().collect::<Vec<_>>(), ["no-card", "open"]);
        assert_eq!(open["open"].project, "p1");
        assert_eq!(open["open"].card, "c1");
        assert_eq!(open["no-card"].card, "origin-no-card");
        assert_eq!(open["open"].repo.slug(), "acme/demo");
        assert_eq!(open["open"].number, 7);
        assert_eq!(open["open"].project_path, Path::new("/repo"));
        assert!(board.unreadable_projects.contains("unreadable"));
        assert!(read_board("not json").is_none());
        assert!(read_board("{}").is_none());
    }

    #[test]
    fn pr_url_must_name_one_github_pull_request() {
        assert!(parse_pr_url("https://github.com/acme/demo/pull/7/").is_some());
        for url in [
            "http://github.com/acme/demo/pull/7",
            "https://github.com.evil.example/acme/demo/pull/7",
            "https://github.com/acme/demo/issues/7",
            "https://github.com/acme/demo/pull/0",
            "https://github.com/acme/demo/pull/7/files",
            "https://github.com/--repo/demo/pull/7",
        ] {
            assert!(parse_pr_url(url).is_none(), "{url}");
        }
    }

    #[test]
    fn observer_waits_a_minute_and_class_b_off_stops_it() {
        assert_eq!(observe_interval(None, None), Some(Duration::from_secs(60)));
        assert_eq!(
            observe_interval(None, Some("0")),
            Some(Duration::from_secs(60))
        );
        assert_eq!(
            observe_interval(Some("0"), Some("1")),
            Some(Duration::from_secs(1))
        );
        assert_eq!(observe_interval(Some("1"), Some("1")), None);
        assert!(UNSHIP_TRIGGER.contains("pr_observer.rs"));
    }
}
