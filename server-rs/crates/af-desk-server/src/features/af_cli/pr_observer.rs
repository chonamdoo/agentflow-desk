use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use af_desk_db::write::now_millis;
use af_redact::redact_sensitive_text_untruncated;
use serde_json::Value;
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

use crate::config::HostMode;
use crate::factory::github_gh::GhCli;
use crate::factory::ports::{GithubPort, PortError, PrState, RepoRef};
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
pub const UNSHIP_TRIGGER: &str = "Remove pr_observer.rs, its line in af_cli/mod.rs and its spawn in server.rs when the af core records pull requests merged elsewhere without being called.";

const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
const TEST_INTERVAL_ENV: &str = "AFDESK_TEST_PR_OBSERVER_SECS";
const OBSERVE_INTERVAL_SECS: u64 = 60;
const MAX_READS_PER_ROUND: usize = 20;
const MAX_REASON_CHARS: usize = 300;

struct OpenPr {
    repo: RepoRef,
    number: u64,
    project_path: PathBuf,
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

/// Reads the pull request of every `PR_OPEN` run and lets `af merge --observed` record the merged ones.
pub struct PrObserver {
    home_dir: PathBuf,
    gh: GhCli,
    publish_credential: Option<Arc<PublishCredentialHandle>>,
    waits: PrFeedbackPollerState,
    last_read: Option<String>,
}

impl PrObserver {
    pub fn new(
        home_dir: PathBuf,
        gh: GhCli,
        publish_credential: Option<Arc<PublishCredentialHandle>>,
    ) -> Self {
        Self {
            home_dir,
            gh,
            publish_credential,
            waits: PrFeedbackPollerState::default(),
            last_read: None,
        }
    }

    /// Reads the due pull requests one at a time, continuing after the last one of the previous round.
    pub async fn run_round(&mut self, now_ms: i64, stop: &watch::Receiver<bool>) -> ObserveReport {
        let mut report = ObserveReport::default();
        if self.waits.is_globally_rate_limited(now_ms) {
            return report;
        }
        let argv = ["status", "--all", "--board"];
        let board = match self.call_af(&self.home_dir, &argv, AfCallKind::Read).await {
            Ok(out) if out.code == Some(0) && !out.timed_out => out.stdout,
            _ => return report,
        };
        let open = open_prs(&board);
        let (next, wrapped): (Vec<_>, Vec<_>) = open
            .iter()
            .partition(|(run, _)| self.last_read.as_ref().is_none_or(|last| *run > last));
        for (run, pr) in next.into_iter().chain(wrapped) {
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
            let reason = match self.observe(run, pr).await {
                Ok(recorded) => {
                    self.waits.record_success(&repo, number);
                    if recorded {
                        report.recorded.push(run.clone());
                    }
                    continue;
                }
                Err(PrFeedbackFetchError::RateLimited {
                    retry_after_secs,
                    message,
                }) => {
                    self.waits
                        .record_rate_limit(&repo, number, retry_after_secs, now_ms);
                    message
                }
                Err(
                    PrFeedbackFetchError::Transient(message)
                    | PrFeedbackFetchError::NotFound(message)
                    | PrFeedbackFetchError::Permanent(message),
                ) => {
                    self.waits.record_transient_failure(&repo, number, now_ms);
                    message
                }
            };
            report.held.push((run.clone(), reason));
        }
        report
    }

    async fn observe(&self, run: &str, pr: &OpenPr) -> Result<bool, PrFeedbackFetchError> {
        let snapshot = self
            .gh
            .pr_status(&pr.repo, pr.number)
            .await
            .map_err(map_gh_error)?;
        if snapshot.state != PrState::Merged {
            return Ok(false);
        }
        let argv = ["merge", "--run", run, "--observed"];
        let out = self
            .call_af(&pr.project_path, &argv, AfCallKind::Write)
            .await
            .map_err(PrFeedbackFetchError::Transient)?;
        if out.code == Some(0) && !out.timed_out {
            return Ok(true);
        }
        Err(map_gh_error(PortError::CommandFailed {
            code: out.code,
            message: refusal_reason(&out),
        }))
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

fn refusal_reason(out: &AfInvokeResult) -> String {
    let line = [&out.stderr, &out.stdout]
        .into_iter()
        .flat_map(|text| text.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("af merge --observed failed without a message");
    redact_sensitive_text_untruncated(line)
        .chars()
        .take(MAX_REASON_CHARS)
        .collect()
}

fn open_prs(raw: &str) -> BTreeMap<String, OpenPr> {
    let board: Value = serde_json::from_str(raw.trim()).unwrap_or_default();
    let mut open = BTreeMap::new();
    for project in entries(&board, "projects") {
        let Some(path) = project.get("path").and_then(Value::as_str) else {
            continue;
        };
        let board = project.get("board").unwrap_or(project);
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
                open.insert(
                    run.to_string(),
                    OpenPr {
                        repo,
                        number,
                        project_path: PathBuf::from(path),
                    },
                );
            }
        }
    }
    open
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
    use serde_json::json;

    use super::*;

    #[test]
    fn open_prs_keeps_only_unmerged_pr_open_runs_with_a_readable_address() {
        let run = |id: &str, state: &str| json!({ "run": id, "card_state": state });
        let pr = |id: &str, url: &str, merged: bool| json!({ "run": id, "sha": "s", "url": url, "merged": merged });
        let board = json!({ "schema": "af-board/1", "projects": [
            { "id": "p1", "path": "/repo", "board": {
                "runs": [
                    run("open", "PR_OPEN"), run("merged", "MERGED"), run("working", "WORKING"),
                    run("no-pr", "PR_OPEN"), run("elsewhere", "PR_OPEN"), run("stale", "PR_OPEN")
                ],
                "prs": [
                    pr("open", "https://github.com/acme/demo/pull/7", false),
                    pr("merged", "https://github.com/acme/demo/pull/8", true),
                    pr("working", "https://github.com/acme/demo/pull/9", false),
                    pr("elsewhere", "https://example.invalid/pr/42", false),
                    pr("stale", "https://github.com/acme/demo/pull/10", true)
                ]
            }},
            { "id": "unreadable", "path": "/broken", "error": "x" }
        ]});
        let open = open_prs(&board.to_string());
        assert_eq!(open.keys().collect::<Vec<_>>(), ["open"]);
        assert_eq!(open["open"].repo.slug(), "acme/demo");
        assert_eq!(open["open"].number, 7);
        assert_eq!(open["open"].project_path, Path::new("/repo"));
        assert!(open_prs("not json").is_empty());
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
