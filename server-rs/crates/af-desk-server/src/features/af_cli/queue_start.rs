use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::pm_swarm::{PmSwarmSlice, SliceState};
use serde_json::Value;
use tokio::sync::{Notify, watch};

use super::cli::{AfCallKind, AfInvokeOptions, AfInvokeResult, invoke_af_with_options};
use super::delegation::parse_af_start_output;
use super::worker_autonomy::lowered_start_args;
use crate::config::HostMode;
use crate::factory::af_port::classify_start_result;
use crate::factory::ports::StartOutcome as FactoryStartOutcome;
use crate::orchestration::fleet_runtime::OrchestrationRuntime;
use crate::orchestration::pm_runtime::admit_queued_slice;
use crate::policy_shadow::{
    AfStartPolicyParams, enforce_af_start_policy, extract_explicit_flag_value,
};
use crate::publish_credential::PublishCredentialHandle;
use crate::routes_wave0::HostModeHandle;

const SELF_MANAGED_ORIGIN_PREFIXES: [&str; 2] = ["issue:", "bot:"];

static STARTS_IN_FLIGHT: LazyLock<Mutex<BTreeMap<String, usize>>> = LazyLock::new(Mutex::default);

/// Marks one `af start` of this process as running until it is dropped.
pub struct StartInFlight(String);

impl Drop for StartInFlight {
    fn drop(&mut self) {
        let mut starts = STARTS_IN_FLIGHT
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(calls) = starts.get_mut(&self.0) {
            *calls -= 1;
            if *calls == 0 {
                starts.remove(&self.0);
            }
        }
    }
}

/// Records an `af start` call by its request id so the queue does not call the same request at the same time.
pub fn track_start(argv: &[String]) -> Option<StartInFlight> {
    if argv.first().map(String::as_str) != Some("start") {
        return None;
    }
    let request_id = extract_explicit_flag_value(argv, "--request-id")?.to_string();
    *STARTS_IN_FLIGHT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(request_id.clone())
        .or_default() += 1;
    Some(StartInFlight(request_id))
}

fn is_in_flight(request_id: &str) -> bool {
    STARTS_IN_FLIGHT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(request_id)
}

fn claim_start(request_id: &str) -> Option<StartInFlight> {
    let mut starts = STARTS_IN_FLIGHT
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if starts.contains_key(request_id) {
        return None;
    }
    starts.insert(request_id.to_string(), 1);
    Some(StartInFlight(request_id.to_string()))
}

fn new_request_id() -> Option<String> {
    let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let millis = u64::try_from(since_epoch.as_millis()).ok()?;
    let [a, b, c, d, e, f, g, h, i, j, ..] = uuid::Uuid::new_v4().into_bytes();
    let id = uuid::Builder::from_unix_timestamp_millis(millis, &[a, b, c, d, e, f, g, h, i, j]);
    Some(id.into_uuid().to_string())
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

fn recorded_providers(start_args: &[String]) -> Vec<Option<String>> {
    let explicit = extract_explicit_flag_value(start_args, "--provider").map(str::to_string);
    let mut providers = vec![explicit];
    let mut args = start_args.iter();
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (arg.as_str(), None),
        };
        if !matches!(flag, "--exec-arg" | "--model" | "--stage-model") {
            continue;
        }
        let value = inline.or_else(|| args.next().map(String::as_str));
        if flag == "--exec-arg" {
            continue;
        }
        let model = value.map(|value| value.rsplit_once('=').map_or(value, |(_, model)| model));
        if let Some((provider, _)) = model.and_then(|model| model.split_once(':')) {
            providers.push(Some(provider.to_string()));
        }
    }
    providers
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
        || origin.is_some_and(|origin| {
            SELF_MANAGED_ORIGIN_PREFIXES
                .iter()
                .any(|prefix| origin.starts_with(prefix))
        })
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

/// Picks the queued requests that this host may call again; the factory retries its own `issue:` requests and a delegation (`bot:`) already ended when its start was refused.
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum StartOutcome {
    Started(Option<String>),
    Unclear,
    NextRound,
    Declined,
}

fn classify_outcome(out: &AfInvokeResult) -> StartOutcome {
    if out.timed_out {
        return StartOutcome::Unclear;
    }
    if out.code == Some(0) {
        return StartOutcome::Started(
            parse_af_start_output(&out.stdout).map(|start| start.af_run_id),
        );
    }
    match classify_start_result(out, None) {
        Ok(FactoryStartOutcome::Refused { .. }) if out.code == Some(2) => StartOutcome::Declined,
        _ => StartOutcome::NextRound,
    }
}

enum Lowering {
    Unneeded,
    Replaced(QueuedStart),
    Skip,
    NoSlot,
}

enum StartPermission {
    Blocked,
    Open,
    PmSlice(Box<PmSwarmSlice>),
}

/// Everything one pass over the queue needs, taken from the attach tick that read the board.
pub struct QueueRound {
    pub all_board: String,
    pub host_id: String,
    pub home_dir: PathBuf,
    pub db: Option<Arc<DeskDb>>,
    pub orchestration: Option<OrchestrationRuntime>,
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

    async fn permission(&self, project: &ProjectQueue, start: &QueuedStart) -> StartPermission {
        let Some(db) = self.db.clone() else {
            return StartPermission::Open;
        };
        let home_dir = self.home_dir.clone();
        let host_mode = self.host_mode.current_mode();
        let path = project.path.clone();
        let start = start.clone();
        tokio::task::spawn_blocking(move || {
            let is_refused = recorded_providers(&start.start_args)
                .iter()
                .any(|provider| {
                    enforce_af_start_policy(AfStartPolicyParams {
                        db: &db,
                        data_dir: &home_dir,
                        host_mode,
                        scope_paused: false,
                        project_paused: false,
                        explicit_provider: provider.as_deref(),
                        explicit_model: None,
                        write_target: Some(&path),
                    })
                    .is_err()
                });
            if is_refused {
                return StartPermission::Blocked;
            }
            pm_slice_permission(&db, start.origin.as_deref())
        })
        .await
        .unwrap_or(StartPermission::Blocked)
    }

    async fn record_run(&self, slice_id: String, run_id: String) {
        let Some(db) = self.db.clone() else {
            return;
        };
        let recorded =
            tokio::task::spawn_blocking(move || db.record_pm_swarm_slice_run(&slice_id, &run_id))
                .await;
        if let Ok(Err(err)) = recorded {
            eprintln!("af_queue: the run of a PM slice was not recorded: {err}");
        }
    }

    async fn af(
        &self,
        project: &ProjectQueue,
        kind: AfCallKind,
        argv: &[String],
    ) -> Option<AfInvokeResult> {
        invoke_af_with_options(AfInvokeOptions {
            home_dir: &self.home_dir,
            cwd: &project.path,
            argv,
            kind,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: self.publish_credential.as_deref(),
        })
        .await
        .ok()
    }

    async fn call(&self, project: &ProjectQueue, start: &QueuedStart) -> StartOutcome {
        let argv = start.argv(&self.host_id);
        self.af(project, AfCallKind::Write, &argv)
            .await
            .map_or(StartOutcome::NextRound, |out| classify_outcome(&out))
    }

    async fn lower_permission(
        &self,
        project: &ProjectQueue,
        start: &QueuedStart,
        attended: bool,
    ) -> Lowering {
        let Some(start_args) =
            lowered_start_args(&self.home_dir, &start.start_args, attended).await
        else {
            return Lowering::Unneeded;
        };
        let (Some(_claim), Some(request_id)) = (claim_start(&start.request_id), new_request_id())
        else {
            return Lowering::Skip;
        };
        let status = ["status".to_string(), "--board".to_string()];
        let Some(board) = self
            .af(project, AfCallKind::Read, &status)
            .await
            .filter(|out| !out.timed_out && out.code == Some(0))
            .and_then(|out| serde_json::from_str::<Value>(out.stdout.trim()).ok())
        else {
            return Lowering::Skip;
        };
        if !board["control"]["hold"].is_null() || is_full(&board) {
            return Lowering::NoSlot;
        }
        let still_queued = board["requests"].as_array().is_some_and(|requests| {
            requests
                .iter()
                .any(|request| queued_start(request, &self.host_id).as_ref() == Some(start))
        });
        if !still_queued {
            return Lowering::Skip;
        }
        let abort = [
            "abort".to_string(),
            "--request".to_string(),
            start.request_id.clone(),
        ];
        match self.af(project, AfCallKind::Write, &abort).await {
            Some(out) if !out.timed_out && matches!(out.code, Some(0 | 4)) => {
                Lowering::Replaced(QueuedStart {
                    request_id,
                    origin: start.origin.clone(),
                    start_args,
                })
            }
            _ => Lowering::Skip,
        }
    }

    async fn run_project(&self, project: &ProjectQueue) {
        for start in &project.starts {
            if self.is_stopping() || is_in_flight(&start.request_id) {
                return;
            }
            let slice = match self.permission(project, start).await {
                StartPermission::Blocked => continue,
                StartPermission::Open => None,
                StartPermission::PmSlice(slice) => {
                    let (Some(rt), Some(db)) = (&self.orchestration, &self.db) else {
                        continue;
                    };
                    let Some(slot) = admit_queued_slice(rt, db, &self.home_dir, &slice).await
                    else {
                        continue;
                    };
                    Some((slot, slice.slice_id))
                }
            };
            let attended = self.db.is_some() && slice.is_none();
            let replaced = match self.lower_permission(project, start, attended).await {
                Lowering::Unneeded => None,
                Lowering::Replaced(replaced) => Some(replaced),
                not_started => {
                    if let Some((slot, _)) = &slice {
                        slot.close_call();
                    }
                    if matches!(not_started, Lowering::NoSlot) {
                        return;
                    }
                    continue;
                }
            };
            if let (Some((slot, _)), Some(replaced)) = (&slice, &replaced) {
                slot.link(&replaced.request_id);
            }
            let outcome = self.call(project, replaced.as_ref().unwrap_or(start)).await;
            if let Some((slot, _)) = &slice {
                slot.close_call();
            }
            match outcome {
                StartOutcome::Started(run_id) => {
                    if let Some((slot, slice_id)) = slice {
                        slot.settle(run_id.as_deref());
                        if let Some(run_id) = run_id {
                            self.record_run(slice_id, run_id).await;
                        }
                    }
                    self.wake.notify_one();
                }
                StartOutcome::Unclear => {
                    if let Some((slot, _)) = slice {
                        slot.settle(None);
                    }
                    return;
                }
                StartOutcome::NextRound => return,
                StartOutcome::Declined => {}
            }
        }
    }
}

fn pm_slice_permission(db: &DeskDb, origin: Option<&str>) -> StartPermission {
    let Some(slice_id) = origin.and_then(|origin| origin.strip_prefix("card:")) else {
        return StartPermission::Open;
    };
    match db.get_pm_swarm_slice(slice_id) {
        Ok(None) => StartPermission::Open,
        Ok(Some(slice))
            if slice.state != SliceState::Withdrawn
                && db.recheck_estop_epoch(slice.authorized_estop_epoch).is_ok() =>
        {
            StartPermission::PmSlice(Box::new(slice))
        }
        _ => StartPermission::Blocked,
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

    /// Waits until the pass that is running, if any, has ended.
    pub async fn wait_until_idle(&self) {
        drop(self.running.lock().await);
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use af_desk_db::pm_swarm::{NewPmSwarmSlice, SliceMode, SliceProvenance};

    use super::*;
    use crate::orchestration::fair_limits::{FairLimitsConfig, InFlightReservation};
    use crate::orchestration::fleet_projector::{
        FleetProjectorConfig, ProjectBoardSnapshot, ProjectPollResult,
    };
    use crate::orchestration::wake_coalesce::WakeCoalesceConfig;
    use crate::providers::SupportedProvider;
    use crate::routes_wave0::HostRuntimeState;
    use serde_json::json;

    const HOST: &str = "host-1";

    struct TimedOutStart {
        called_as: String,
        held: Vec<InFlightReservation>,
    }

    fn fake_af(root: &Path, board: &Value) {
        let at = |name: &str| root.join(name).display().to_string();
        std::fs::write(root.join("board.json"), board.to_string()).expect("board");
        let script = format!(
            "#!/bin/sh\ncase \"$1\" in\n\
             status) cat '{board}' ;;\n\
             abort) exit 0 ;;\n\
             start) printf '%s\\n' \"$@\" > '{started}.new' && mv '{started}.new' '{started}'; exec sleep 30 ;;\n\
             *) exit 1 ;;\n\
             esac\n",
            board = at("board.json"),
            started = at("started"),
        );
        let af = root.join("af");
        std::fs::write(&af, script).expect("af");
        std::fs::set_permissions(&af, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let lock = json!({"schema": 1, "af": {"path": af}});
        std::fs::write(root.join("tools.lock.json"), lock.to_string()).expect("lock");
    }

    async fn pm_start_that_times_out(slice_id: &str, start_args: &[&str]) -> TimedOutStart {
        let root = std::env::temp_dir().join(format!("af-queue-timeout-{}", uuid::Uuid::new_v4()));
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).expect("repo");
        let queued = request(slice_id, &[("start_args", json!(start_args))]);
        fake_af(&root, &json!({"requests": [queued]}));
        let settings = json!({"autonomy": {"ownerCap": "full", "unattendedCap": "supervised"}});
        std::fs::write(root.join("settings.json"), settings.to_string()).expect("settings");

        let db = Arc::new(DeskDb::open_in_memory(None).expect("db"));
        db.create_pm_swarm_slice(NewPmSwarmSlice {
            slice_id: slice_id.to_string(),
            project_id: "p1".to_string(),
            mode: SliceMode::Plan,
            provenance: SliceProvenance::User,
            declared_owned_paths_json: "[\"src/a.rs\"]".to_string(),
            plan_id: None,
            plan_sha: None,
            authorized_estop_epoch: 0,
            request_id: format!("request-{slice_id}"),
            pinned_provider: "claude".to_string(),
            pinned_model: "any-model".to_string(),
            pinned_effort: None,
        })
        .expect("slice");
        let rt = OrchestrationRuntime::new(
            FairLimitsConfig::default(),
            WakeCoalesceConfig::default(),
            FleetProjectorConfig::default(),
        );
        rt.fleet.with_projector(|projector| {
            projector.register_project("p1".to_string(), Instant::now());
            projector.apply_poll_result(
                "p1",
                ProjectPollResult::Ok(ProjectBoardSnapshot {
                    project_id: "p1".to_string(),
                    live_runs: 0,
                    queued_runs: 0,
                    live_run_refs: Vec::new(),
                    exceptions: Vec::new(),
                }),
                Instant::now(),
            );
        });
        let round = QueueRound {
            all_board: String::new(),
            host_id: HOST.to_string(),
            home_dir: root.clone(),
            db: Some(db),
            orchestration: Some(rt.clone()),
            host_mode: HostRuntimeState::new(HostMode::Normal).mode_handle(),
            publish_credential: None,
            stops: [watch::channel(false).1, watch::channel(false).1],
            wake: Arc::default(),
        };
        let project = ProjectQueue {
            path: repo,
            starts: vec![queued_start(&queued, HOST).expect("queued")],
        };

        let running = tokio::spawn(async move { round.run_project(&project).await });
        let started = root.join("started");
        let deadline = Instant::now() + Duration::from_secs(30);
        while !started.exists() {
            assert!(
                !running.is_finished() && Instant::now() < deadline,
                "af start was not called"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(601)).await;
        tokio::time::resume();
        running.await.expect("round");

        let called = std::fs::read_to_string(&started).expect("start args");
        let called_as = called
            .lines()
            .skip_while(|arg| *arg != "--request-id")
            .nth(1)
            .expect("request id")
            .to_string();
        let held = rt
            .fair
            .with_scheduler(|scheduler| scheduler.settled_starts());
        std::fs::remove_dir_all(&root).expect("cleanup");
        TimedOutStart { called_as, held }
    }

    #[tokio::test]
    async fn a_pm_start_that_times_out_keeps_its_slot() {
        let id = "timed-out-pm-start";
        let start = pm_start_that_times_out(id, &["--provider", "claude", "task"]).await;
        assert_eq!(start.called_as, id);
        assert_eq!(start.held.len(), 1, "the run may exist, so the slot stays");
        assert!(start.held[0].is_run("", Some(id)));
    }

    #[tokio::test]
    async fn a_lowered_pm_start_that_times_out_keeps_its_slot() {
        let id = "timed-out-lowered-pm-start";
        let args = [
            "--provider",
            "claude",
            "--exec-arg",
            "--dangerously-skip-permissions",
            "task",
        ];
        let start = pm_start_that_times_out(id, &args).await;
        assert_ne!(start.called_as, id, "the start is recorded again, lowered");
        assert_eq!(start.held.len(), 1, "the run may exist, so the slot stays");
        assert!(start.held[0].is_run("", Some(&start.called_as)));
    }

    #[test]
    fn a_request_that_is_being_started_is_not_claimed_for_cancelling() {
        let id = "claim-while-starting";
        let argv = ["start", "--request-id", id].map(String::from);
        let starting = track_start(&argv).expect("tracked");
        assert!(claim_start(id).is_none());
        drop(starting);
        let claim = claim_start(id).expect("free");
        assert!(claim_start(id).is_none() && is_in_flight(id));
        drop(claim);
        assert!(!is_in_flight(id));
    }

    #[test]
    fn a_new_request_id_is_a_uuid_v7() {
        let id = new_request_id().expect("clock");
        assert_eq!(
            uuid::Uuid::parse_str(&id).expect("uuid").get_version_num(),
            7
        );
        assert_ne!(Some(id), new_request_id());
    }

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
            request("delegation", &[("origin", json!("bot:step-1"))]),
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
    fn every_recorded_provider_is_checked_again_without_its_model() {
        for (args, expected) in [
            (vec!["the task"], vec![None]),
            (
                vec![
                    "--provider",
                    "claude",
                    "--model",
                    "worker=claude:any-model",
                    "--managed",
                    "a:b",
                ],
                vec![Some("claude"), Some("claude")],
            ),
            (
                vec![
                    "--stage-model",
                    "plan=never-seen-provider:local-model",
                    "--model=review=codex:any-model",
                    "--provider=claude",
                    "--exec-arg",
                    "--model",
                    "--exec-arg",
                    "x:y",
                    "task",
                ],
                vec![Some("claude"), Some("never-seen-provider"), Some("codex")],
            ),
        ] {
            let args: Vec<String> = args.into_iter().map(String::from).collect();
            let expected: Vec<_> = expected
                .into_iter()
                .map(|provider: Option<&str>| provider.map(String::from))
                .collect();
            assert_eq!(recorded_providers(&args), expected);
        }
    }

    #[test]
    fn capacity_busy_hold_and_unclear_ends_wait_for_the_next_round() {
        use StartOutcome::{Declined, NextRound, Started, Unclear};
        let started = Started(Some("r".to_string()));
        for (code, timed_out, stdout, stderr, expected) in [
            (Some(0), false, "{\"run\":\"r\"}", "", started),
            (Some(0), false, "", "", Started(None)),
            (
                Some(2),
                false,
                "{\"refused\":\"at_capacity\"}",
                "",
                NextRound,
            ),
            (Some(2), false, "{\"refused\":\"on_hold\"}", "", NextRound),
            (
                Some(2),
                false,
                "{\"requested\":\"q\",\"run\":\"r\"}",
                "af: at_capacity: the repository is at capacity",
                NextRound,
            ),
            (Some(2), false, "", "af: on_hold: held", NextRound),
            (Some(3), false, "{\"refused\":\"busy\"}", "", NextRound),
            (Some(3), false, "", "", NextRound),
            (Some(1), false, "", "", NextRound),
            (None, true, "", "", Unclear),
            (
                Some(2),
                false,
                "note\n{\"refused\":\"conflict_state\"}",
                "",
                Declined,
            ),
            (Some(2), false, "", "af: dirty_leader: dirty", Declined),
        ] {
            let out = AfInvokeResult {
                code,
                stdout: stdout.to_string(),
                stderr: stderr.to_string(),
                timed_out,
                exe: "af".to_string(),
            };
            assert_eq!(classify_outcome(&out), expected, "{stdout} {stderr}");
        }
    }

    #[test]
    fn a_start_that_is_still_running_here_is_known_until_it_ends() {
        let argv: Vec<String> = ["start", "--request-id", "in-flight-test", "task"]
            .map(String::from)
            .to_vec();
        let first = track_start(&argv);
        let second = track_start(&argv);
        assert!(first.is_some() && second.is_some());
        drop(first);
        assert!(is_in_flight("in-flight-test"));
        drop(second);
        assert!(!is_in_flight("in-flight-test"));
        assert!(track_start(&["status".to_string()]).is_none());
    }
}
