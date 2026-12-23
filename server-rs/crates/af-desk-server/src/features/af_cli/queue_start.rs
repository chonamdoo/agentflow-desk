use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use af_desk_db::DeskDb;
use af_desk_db::pm_swarm::SliceState;
use serde_json::Value;
use tokio::sync::{Notify, watch};

use super::cli::{AfCallKind, AfInvokeOptions, invoke_af_with_options};
use crate::config::HostMode;
use crate::policy_shadow::{
    AfStartPolicyParams, enforce_af_start_policy, extract_explicit_flag_value,
    extract_explicit_worker_model,
};
use crate::publish_credential::PublishCredentialHandle;
use crate::routes_wave0::HostModeHandle;

const FACTORY_ORIGIN_PREFIX: &str = "issue:";

static STARTS_IN_FLIGHT: LazyLock<Mutex<BTreeSet<String>>> = LazyLock::new(Mutex::default);

/// Marks one `af start` of this process as running until it is dropped.
pub struct StartInFlight(String);

impl Drop for StartInFlight {
    fn drop(&mut self) {
        STARTS_IN_FLIGHT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

/// Records an `af start` call by its request id so the queue does not call the same request at the same time.
pub fn track_start(argv: &[String]) -> Option<StartInFlight> {
    if argv.first().map(String::as_str) != Some("start") {
        return None;
    }
    let request_id = extract_explicit_flag_value(argv, "--request-id")?.to_string();
    STARTS_IN_FLIGHT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(request_id.clone())
        .then(|| StartInFlight(request_id))
}

fn is_in_flight(request_id: &str) -> bool {
    STARTS_IN_FLIGHT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(request_id)
}

/// One queued request exactly as the control ledger recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedStart {
    pub request_id: String,
    pub origin: Option<String>,
    pub start_args: Vec<String>,
}

impl QueuedStart {
    fn argv(&self, host_id: &str) -> Vec<String> {
        let mut argv = vec![
            "start".to_string(),
            "--request-id".to_string(),
            self.request_id.clone(),
        ];
        if let Some(origin) = &self.origin {
            argv.extend(["--origin".to_string(), origin.clone()]);
        }
        argv.extend(["--host".to_string(), host_id.to_string()]);
        argv.extend(self.start_args.iter().cloned());
        argv
    }
}

/// Queued requests of one project, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectQueue {
    pub path: PathBuf,
    pub starts: Vec<QueuedStart>,
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

fn is_full(board: &Value) -> bool {
    let capacity = &board["capacity"];
    match (
        capacity["max_live_runs"].as_u64(),
        capacity["counted"].as_u64(),
    ) {
        (Some(max), Some(counted)) => max > 0 && counted >= max,
        _ => false,
    }
}

fn queued_start(request: &Value, host_id: &str) -> Option<QueuedStart> {
    let origin = text(request, "origin");
    if text(request, "state") != Some("queued")
        || text(request, "refused").is_some()
        || text(request, "host") != Some(host_id)
        || origin.is_some_and(|origin| origin.starts_with(FACTORY_ORIGIN_PREFIX))
    {
        return None;
    }
    let start_args = request
        .get("start_args")?
        .as_array()?
        .iter()
        .map(|arg| arg.as_str().map(ToString::to_string))
        .collect::<Option<Vec<_>>>()
        .filter(|args| !args.is_empty())?;
    Some(QueuedStart {
        request_id: text(request, "request_id")?.to_string(),
        origin: origin.map(ToString::to_string),
        start_args,
    })
}

/// Picks the queued requests that this host may call again; the factory retries its own `issue:` requests.
pub fn plan_queued_starts(all_board: &str, host_id: &str) -> Vec<ProjectQueue> {
    let Ok(root) = serde_json::from_str::<Value>(all_board.trim()) else {
        return Vec::new();
    };
    root["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|project| {
            let board = project
                .get("board")
                .filter(|board| board.is_object())
                .unwrap_or(project);
            if !board["control"]["hold"].is_null() || is_full(board) {
                return None;
            }
            let path = text(project, "path").or_else(|| text(&board["project"], "path"))?;
            let starts: Vec<_> = board["requests"]
                .as_array()?
                .iter()
                .filter_map(|request| queued_start(request, host_id))
                .collect();
            (!starts.is_empty()).then(|| ProjectQueue {
                path: PathBuf::from(path),
                starts,
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartOutcome {
    Started,
    NextRound,
    Declined,
}

fn classify_outcome(code: Option<i32>, timed_out: bool, stdout: &str) -> StartOutcome {
    if timed_out {
        return StartOutcome::NextRound;
    }
    if code == Some(0) {
        return StartOutcome::Started;
    }
    let refused = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .find_map(|line| text(&line, "refused").map(ToString::to_string));
    match refused.as_deref() {
        Some("at_capacity" | "busy" | "on_hold") => StartOutcome::NextRound,
        _ if code != Some(2) => StartOutcome::NextRound,
        _ => StartOutcome::Declined,
    }
}

/// Everything one pass over the queue needs, taken from the attach tick that read the board.
pub struct QueueRound {
    pub all_board: String,
    pub host_id: String,
    pub home_dir: PathBuf,
    pub db: Option<Arc<DeskDb>>,
    pub host_mode: HostModeHandle,
    pub publish_credential: Option<Arc<PublishCredentialHandle>>,
    pub stops: [watch::Receiver<bool>; 2],
    pub wake: Arc<Notify>,
}

impl QueueRound {
    fn is_stopping(&self) -> bool {
        self.host_mode.current_mode() != HostMode::Normal
            || self.stops.iter().any(|stop| *stop.borrow())
    }

    async fn is_permitted(&self, project: &ProjectQueue, start: &QueuedStart) -> bool {
        let Some(db) = self.db.clone() else {
            return true;
        };
        let home_dir = self.home_dir.clone();
        let host_mode = self.host_mode.current_mode();
        let path = project.path.clone();
        let start = start.clone();
        tokio::task::spawn_blocking(move || {
            let policy = enforce_af_start_policy(AfStartPolicyParams {
                db: &db,
                data_dir: &home_dir,
                host_mode,
                scope_paused: false,
                project_paused: false,
                explicit_provider: extract_explicit_flag_value(&start.start_args, "--provider"),
                explicit_model: extract_explicit_worker_model(&start.start_args).as_deref(),
                write_target: Some(&path),
            });
            policy.is_ok() && pm_slice_is_current(&db, start.origin.as_deref())
        })
        .await
        .unwrap_or(false)
    }

    async fn call(&self, project: &ProjectQueue, start: &QueuedStart) -> StartOutcome {
        let argv = start.argv(&self.host_id);
        let result = invoke_af_with_options(AfInvokeOptions {
            home_dir: &self.home_dir,
            cwd: &project.path,
            argv: &argv,
            kind: AfCallKind::Write,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: self.publish_credential.as_deref(),
        })
        .await;
        match result {
            Ok(out) => classify_outcome(out.code, out.timed_out, &out.stdout),
            Err(_) => StartOutcome::NextRound,
        }
    }

    async fn run_project(&self, project: &ProjectQueue) {
        for start in &project.starts {
            if self.is_stopping() || is_in_flight(&start.request_id) {
                return;
            }
            if !self.is_permitted(project, start).await {
                continue;
            }
            match self.call(project, start).await {
                StartOutcome::Started => self.wake.notify_one(),
                StartOutcome::NextRound => return,
                StartOutcome::Declined => {}
            }
        }
    }
}

fn pm_slice_is_current(db: &DeskDb, origin: Option<&str>) -> bool {
    let Some(slice_id) = origin.and_then(|origin| origin.strip_prefix("card:")) else {
        return true;
    };
    match db.get_pm_swarm_slice(slice_id) {
        Ok(None) => true,
        Ok(Some(slice)) => {
            slice.state != SliceState::Withdrawn
                && db.recheck_estop_epoch(slice.authorized_estop_epoch).is_ok()
        }
        Err(_) => false,
    }
}

/// Calls queued `af start` requests again when a slot frees; it keeps no list of its own.
#[derive(Default)]
pub struct QueueStarter {
    running: Arc<tokio::sync::Mutex<()>>,
}

impl QueueStarter {
    /// Starts one pass in the background unless the previous pass is still running.
    pub fn spawn_round(&self, round: QueueRound) {
        let queues = plan_queued_starts(&round.all_board, &round.host_id);
        if queues.is_empty() {
            return;
        }
        let Ok(running) = Arc::clone(&self.running).try_lock_owned() else {
            return;
        };
        tokio::spawn(async move {
            for project in &queues {
                round.run_project(project).await;
            }
            drop(running);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::SupportedProvider;
    use serde_json::json;

    const HOST: &str = "host-1";

    fn request(id: &str, changes: &[(&str, Value)]) -> Value {
        let mut request = json!({
            "request_id": id,
            "origin": format!("card:{id}"),
            "run": format!("run-{id}"),
            "host": HOST,
            "start_args": ["--provider", "claude", "task"],
            "exec_args": [],
            "state": "queued",
            "refused": null,
        });
        for (key, value) in changes {
            request[*key] = value.clone();
        }
        request
    }

    fn planned(board: Value) -> Vec<String> {
        let all = json!({"projects": [{"id": "p", "path": "/repo", "board": board}]});
        plan_queued_starts(&all.to_string(), HOST)
            .into_iter()
            .flat_map(|queue| queue.starts)
            .map(|start| start.request_id)
            .collect()
    }

    #[test]
    fn only_queued_requests_of_this_host_are_called_again_in_ledger_order() {
        let requests = json!([
            request("b", &[]),
            request("cancelled", &[("state", json!("cancelled"))]),
            request("refused", &[("refused", json!("dirty_leader"))]),
            request("other-host", &[("host", json!("host-2"))]),
            request("no-host", &[("host", Value::Null)]),
            request("factory", &[("origin", json!("issue:7"))]),
            request("no-args", &[("start_args", json!([]))]),
            request("bad-args", &[("start_args", json!(["task", 1]))]),
            request("a", &[("origin", json!(""))]),
        ]);
        assert_eq!(planned(json!({"requests": requests.clone()})), ["b", "a"]);
        for (board, count) in [
            (json!({"control": {"hold": {"gen": 1}}}), 0),
            (json!({"capacity": {"max_live_runs": 2, "counted": 2}}), 0),
            (json!({"capacity": {"max_live_runs": 2, "counted": 1}}), 2),
            (json!({"capacity": {"max_live_runs": 0, "counted": 9}}), 2),
        ] {
            let mut board = board;
            board["requests"] = requests.clone();
            assert_eq!(planned(board).len(), count);
        }
        assert!(plan_queued_starts("not json", HOST).is_empty());
        assert!(plan_queued_starts(r#"{"projects":[{"id":"p","error":"x"}]}"#, HOST).is_empty());
    }

    #[test]
    fn every_provider_is_called_again_with_the_recorded_arguments() {
        let providers = SupportedProvider::ALL
            .iter()
            .map(|provider| provider.id())
            .chain(["never-seen-provider"]);
        for provider in providers {
            let args = [
                "--provider",
                provider,
                "--model",
                "worker=local-model",
                "--exec-arg",
                "",
                "the task",
            ];
            let all = json!({"projects": [{"path": "/repo", "board": {
                "requests": [request("q", &[("start_args", json!(args))])]
            }}]});
            let queues = plan_queued_starts(&all.to_string(), HOST);
            let mut expected = vec![
                "start",
                "--request-id",
                "q",
                "--origin",
                "card:q",
                "--host",
                HOST,
            ];
            expected.extend(args);
            assert_eq!(queues[0].starts[0].argv(HOST), expected);
        }
    }

    #[test]
    fn capacity_busy_hold_and_unclear_ends_wait_for_the_next_round() {
        use StartOutcome::{Declined, NextRound, Started};
        for (code, timed_out, stdout, expected) in [
            (Some(0), false, "{\"run\":\"r\"}", Started),
            (Some(2), false, "{\"refused\":\"at_capacity\"}", NextRound),
            (Some(2), false, "{\"refused\":\"on_hold\"}", NextRound),
            (Some(3), false, "{\"refused\":\"busy\"}", NextRound),
            (Some(3), false, "", NextRound),
            (Some(1), false, "", NextRound),
            (None, true, "", NextRound),
            (
                Some(2),
                false,
                "note\n{\"refused\":\"conflict_state\"}",
                Declined,
            ),
        ] {
            assert_eq!(classify_outcome(code, timed_out, stdout), expected);
        }
    }

    #[test]
    fn a_start_that_is_still_running_here_is_known_until_it_ends() {
        let argv: Vec<String> = ["start", "--request-id", "in-flight-test", "task"]
            .map(String::from)
            .to_vec();
        let first = track_start(&argv);
        assert!(first.is_some());
        assert!(track_start(&argv).is_none());
        assert!(is_in_flight("in-flight-test"));
        drop(first);
        assert!(!is_in_flight("in-flight-test"));
        assert!(track_start(&["status".to_string()]).is_none());
    }
}
