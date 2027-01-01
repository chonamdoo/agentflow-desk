use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::pm_swarm::{PmSwarmSlice, SliceState, slice_ref_for_plan};
use serde_json::Value;
use tokio::sync::{Notify, watch};

use super::cli::{AfCallKind, AfInvokeOptions, AfInvokeResult, invoke_af_with_options};
use super::delegation::parse_af_start_output;
use super::worker_autonomy::lowered_start_args;
use crate::af_exec::claim_start;
pub use crate::af_exec::is_in_flight;
#[cfg(test)]
use crate::af_exec::track_start;
use crate::config::HostMode;
use crate::factory::af_port::classify_start_result;
use crate::factory::ports::StartOutcome as FactoryStartOutcome;
use crate::orchestration::fleet_runtime::OrchestrationRuntime;
use crate::orchestration::pm_runtime::{admit_queued_slice, confirm_slice_workflow};
use crate::policy_shadow::{
    AfStartPolicyParams, enforce_af_start_policy, extract_explicit_flag_value,
};
use crate::publish_credential::PublishCredentialHandle;
use crate::routes_wave0::HostModeHandle;

const SELF_MANAGED_ORIGIN_PREFIXES: [&str; 2] = ["issue:", "bot:"];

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
fn plan_queued_starts(all_board: &str, host_id: &str, held: &Replacements) -> Vec<ProjectQueue> {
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
            let mut starts: Vec<_> = board["requests"]
                .as_array()?
                .iter()
                .filter_map(|request| queued_start(request, host_id))
                .collect();
            starts.extend(due_replacements(held, board));
            (!starts.is_empty()).then(|| ProjectQueue {
                path: PathBuf::from(path),
                starts,
            })
        })
        .collect()
}

type Replacements = Mutex<BTreeMap<String, QueuedStart>>;

fn lock(held: &Replacements) -> MutexGuard<'_, BTreeMap<String, QueuedStart>> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

fn due_replacements(held: &Replacements, board: &Value) -> Vec<QueuedStart> {
    let entries = |list: &str| board[list].as_array().into_iter().flatten();
    let mut due = Vec::new();
    lock(held).retain(|old, start| {
        let sent_id = Some(start.request_id.as_str());
        let mut known = entries("requests").chain(entries("cards"));
        if known.any(|entry| text(entry, "request_id") == sent_id) {
            return false;
        }
        let is_old = |entry: &Value| text(entry, "request_id") == Some(old.as_str());
        if !entries("requests").any(|one| is_old(one) && text(one, "state") == Some("cancelled")) {
            return true;
        }
        let is_overtaken = entries("cards").any(|card| {
            start.origin.is_some()
                && [text(card, "key"), text(card, "origin")].contains(&start.origin.as_deref())
                && (!is_old(card) || text(card, "card_state") != Some("CANCELLED"))
        });
        due.extend((!is_overtaken).then(|| start.clone()));
        !is_overtaken
    });
    due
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
            let permission = pm_slice_permission(&db, start.origin.as_deref());
            let attended = matches!(permission, StartPermission::Open);
            let project_paused =
                crate::policy_shadow::is_project_scope_paused_by_id_or_path(&db, None, Some(&path));
            let is_refused = recorded_providers(&start.start_args)
                .iter()
                .any(|provider| {
                    enforce_af_start_policy(AfStartPolicyParams {
                        db: &db,
                        data_dir: &home_dir,
                        host_mode,
                        scope_paused: false,
                        project_paused,
                        explicit_provider: provider.as_deref(),
                        explicit_model: None,
                        write_target: Some(&path),
                        autonomy: crate::policy_shadow::AfStartAutonomy {
                            requested: af_protocol::policy::AutonomyLevel::WorkspaceAuto,
                            attended,
                        },
                    })
                    .is_err()
                });
            if is_refused {
                return StartPermission::Blocked;
            }
            permission
        })
        .await
        .unwrap_or(StartPermission::Blocked)
    }

    async fn keeps_planned_workflow(
        &self,
        project: &ProjectQueue,
        start: &QueuedStart,
        held: &Replacements,
        db: &Arc<DeskDb>,
        slice: &PmSwarmSlice,
    ) -> bool {
        let Err(error) = confirm_slice_workflow(db, &self.home_dir, slice).await else {
            return true;
        };
        if crate::orchestration::pm_workflow::refuses_start(&error.code) {
            if !self.release_queued_request(project, start, held).await {
                return false;
            }
            crate::orchestration::pm_runtime::discard_slice_spec(&self.home_dir, slice);
            let (db, slice_id) = (Arc::clone(db), slice.slice_id.clone());
            let code = error.code.clone();
            let reach = crate::orchestration::pm_workflow::refusal_reach(&code);
            let refused = tokio::task::spawn_blocking(move || {
                db.refuse_pm_slice_start(&slice_id, &error.code, &error.message, reach)
            })
            .await;
            if let Ok(Err(err)) = refused {
                eprintln!("af_queue: a PM slice refused with {code} was not closed: {err}");
            }
        }
        false
    }

    async fn read_board(&self, project: &ProjectQueue) -> Option<Value> {
        let status = ["status".to_string(), "--board".to_string()];
        self.af(project, AfCallKind::Read, &status)
            .await
            .filter(|out| !out.timed_out && out.code == Some(0))
            .and_then(|out| serde_json::from_str::<Value>(out.stdout.trim()).ok())
    }

    fn is_still_queued(&self, board: &Value, start: &QueuedStart) -> bool {
        board["requests"].as_array().is_some_and(|requests| {
            requests
                .iter()
                .any(|request| queued_start(request, &self.host_id).as_ref() == Some(start))
        })
    }

    async fn release_queued_request(
        &self,
        project: &ProjectQueue,
        start: &QueuedStart,
        held: &Replacements,
    ) -> bool {
        let Some(_claim) = claim_start(&start.request_id) else {
            return false;
        };
        let Some(board) = self.read_board(project).await else {
            return false;
        };
        let is_held = lock(held)
            .values()
            .any(|one| one.request_id == start.request_id);
        if is_held {
            let due = due_replacements(held, &board);
            if due.iter().any(|one| one.request_id == start.request_id) {
                lock(held).retain(|old, one| {
                    old != &start.request_id && one.request_id != start.request_id
                });
                return true;
            }
        }
        if !self.is_still_queued(&board, start) {
            return false;
        }
        let abort = [
            "abort".to_string(),
            "--request".to_string(),
            start.request_id.clone(),
        ];
        match self.af(project, AfCallKind::Write, &abort).await {
            Some(out) if !out.timed_out && matches!(out.code, Some(0 | 4)) => {
                lock(held).retain(|old, one| {
                    old != &start.request_id && one.request_id != start.request_id
                });
                true
            }
            outcome => {
                if let Some(fresh_board) = self.read_board(project).await
                    && fresh_board["requests"].as_array().is_some_and(|requests| {
                        requests.iter().any(|one| {
                            text(one, "request_id") == Some(start.request_id.as_str())
                                && text(one, "state") == Some("cancelled")
                        })
                    })
                {
                    lock(held).retain(|old, one| {
                        old != &start.request_id && one.request_id != start.request_id
                    });
                    return true;
                }
                match outcome {
                    Some(out) => eprintln!(
                        "af_queue: queued request {} was not aborted after workflow change (code={:?}, timed_out={})",
                        start.request_id, out.code, out.timed_out
                    ),
                    None => eprintln!(
                        "af_queue: queued request {} was not aborted after workflow change (af call failed)",
                        start.request_id
                    ),
                }
                false
            }
        }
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
        held: &Replacements,
    ) -> Lowering {
        let lowered = lowered_start_args(&self.home_dir, &start.start_args, attended).await;
        let is_again = lock(held)
            .values()
            .any(|one| one.request_id == start.request_id);
        let Some(start_args) = lowered.or_else(|| is_again.then(|| start.start_args.clone()))
        else {
            return Lowering::Unneeded;
        };
        let (Some(_claim), Some(request_id)) = (claim_start(&start.request_id), new_request_id())
        else {
            return Lowering::Skip;
        };
        let Some(board) = self.read_board(project).await else {
            return Lowering::Skip;
        };
        if !board["control"]["hold"].is_null() || is_full(&board) {
            return Lowering::NoSlot;
        }
        if is_again {
            let due = due_replacements(held, &board);
            if !due.iter().any(|one| one.request_id == start.request_id) {
                return Lowering::Skip;
            }
            return Lowering::Replaced(QueuedStart {
                start_args,
                ..start.clone()
            });
        }
        if !self.is_still_queued(&board, start) {
            return Lowering::Skip;
        }
        let abort = [
            "abort".to_string(),
            "--request".to_string(),
            start.request_id.clone(),
        ];
        let out = self.af(project, AfCallKind::Write, &abort).await;
        let Some(out) = out.filter(|out| out.timed_out || matches!(out.code, Some(0 | 4))) else {
            return Lowering::Skip;
        };
        let original = QueuedStart {
            request_id,
            ..start.clone()
        };
        lock(held).insert(start.request_id.clone(), original.clone());
        if out.timed_out {
            return Lowering::Skip;
        }
        Lowering::Replaced(QueuedStart {
            start_args,
            ..original
        })
    }

    async fn run_project(&self, project: &ProjectQueue, held: &Replacements) {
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
                    if !self
                        .keeps_planned_workflow(project, start, held, db, &slice)
                        .await
                    {
                        continue;
                    }
                    let Some(slot) = admit_queued_slice(rt, db, &self.home_dir, &slice).await
                    else {
                        continue;
                    };
                    Some((slot, slice.slice_id))
                }
            };
            let attended = self.db.is_some() && slice.is_none();
            let replaced = match self.lower_permission(project, start, attended, held).await {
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
            let sent = replaced.as_ref().unwrap_or(start);
            let outcome = self.call(project, sent).await;
            if let Some((slot, _)) = &slice {
                slot.close_call();
            }
            if matches!(outcome, StartOutcome::Started(_) | StartOutcome::Declined) {
                lock(held).retain(|old, one| {
                    old != &sent.request_id && one.request_id != sent.request_id
                });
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
                && slice.af_run_id.is_none()
                && db.recheck_estop_epoch(slice.authorized_estop_epoch).is_ok()
                && !is_retried(db, &slice) =>
        {
            StartPermission::PmSlice(Box::new(slice))
        }
        _ => StartPermission::Blocked,
    }
}

fn is_retried(db: &DeskDb, slice: &PmSwarmSlice) -> bool {
    slice.plan_id.as_deref().is_some_and(|plan_id| {
        let own = slice_ref_for_plan(plan_id, &slice.request_id);
        db.list_pm_plan_slices(&slice.project_id, plan_id)
            .map(|all| {
                all.iter()
                    .skip_while(|other| other.slice_id != slice.slice_id)
                    .skip(1)
                    .any(|other| slice_ref_for_plan(plan_id, &other.request_id) == own)
            })
            .unwrap_or(true)
    })
}

/// Calls queued `af start` requests again when a slot frees; it remembers only those it cancelled and still has to record.
#[derive(Default)]
pub struct QueueStarter {
    running: Arc<tokio::sync::Mutex<()>>,
    held: Arc<Replacements>,
}

impl QueueStarter {
    /// Starts one pass in the background unless the previous pass is still running.
    pub fn spawn_round(&self, round: QueueRound) {
        let Ok(running) = Arc::clone(&self.running).try_lock_owned() else {
            return;
        };
        let held = Arc::clone(&self.held);
        let queues = plan_queued_starts(&round.all_board, &round.host_id, &held);
        if queues.is_empty() {
            return;
        }
        tokio::spawn(async move {
            for project in &queues {
                round.run_project(project, &held).await;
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
    use std::time::{Duration, Instant};

    use af_desk_db::pm_swarm::{
        NewPmSwarmSlice, SliceMode, SliceProvenance, plan_slice_request_id,
    };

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
    const PLAN_SHA: &str = "plan-sha-1";

    struct TimedOutStart {
        called_as: String,
        held: Vec<InFlightReservation>,
    }

    const FAKE_AF: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
case "$1" in
state-root) printf '{"resolved":"%s/state-root","source":"env"}\n' "$(pwd)" ;;
status) cat board.json ;;
abort) if [ -f stall-abort ]; then echo > stalled; exec sleep 30; fi ;;
start) printf '%s\n' "$*" >> calls; if [ -f stall-start ]; then exec sleep 30; fi; cat stderr >&2; exit "$(cat code)" ;;
*) exit 1 ;;
esac
"#;

    const FULL_ACCESS: [&str; 5] = [
        "--provider",
        "claude",
        "--exec-arg",
        "--dangerously-skip-permissions",
        "task",
    ];

    struct Desk {
        root: PathBuf,
        db: Arc<DeskDb>,
        rt: OrchestrationRuntime,
        starter: QueueStarter,
    }

    impl Desk {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("af-queue-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(root.join("repo")).expect("repo");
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
                        run_identities: std::collections::BTreeMap::new(),
                    }),
                    Instant::now(),
                );
            });
            let db = Arc::new(DeskDb::open_in_memory(None).expect("db"));
            db.create_project(&json!({
                "id": "p1",
                "name": "p1",
                "path": root.join("repo"),
            }))
            .expect("project");
            let desk = Self {
                db,
                rt,
                starter: QueueStarter::default(),
                root,
            };
            desk.write("af", FAKE_AF);
            let af = desk.root.join("af");
            std::fs::set_permissions(&af, std::fs::Permissions::from_mode(0o755)).expect("mode");
            let lock = json!({"schema": 1, "af": {"path": af}});
            desk.write("tools.lock.json", &lock.to_string());
            let cap =
                json!({"autonomy": {"ownerCap": "supervised", "unattendedCap": "supervised"}});
            desk.write("settings.json", &cap.to_string());
            desk.answer("0", "");
            desk
        }

        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.root.join(name), text).expect(name);
        }

        fn answer(&self, code: &str, stderr: &str) {
            self.write("code", code);
            self.write("stderr", stderr);
        }

        fn store_plan(&self, plan_id: &str) {
            std::fs::create_dir_all(self.root.join("repo/.agent-flow")).expect("team dir");
            self.write(
                "repo/.agent-flow/team.yaml",
                "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n",
            );
            let body = json!({"baseOid": "base", "slices": [{
                "ref": "ref-1",
                "task": "task",
                "ownedPaths": ["src/a.rs"],
                "acceptanceCommand": "true",
                "provider": "claude",
                "model": "any-model",
            }]});
            self.db
                .create_pm_plan("p1", plan_id, PLAN_SHA, &body.to_string())
                .expect("plan");
        }

        fn slice(&self, slice_id: &str, plan_id: Option<&str>, request_id: &str) {
            self.db
                .create_pm_swarm_slice(NewPmSwarmSlice {
                    slice_id: slice_id.to_string(),
                    project_id: "p1".to_string(),
                    mode: SliceMode::Plan,
                    provenance: SliceProvenance::User,
                    declared_owned_paths_json: "[\"src/a.rs\"]".to_string(),
                    plan_id: plan_id.map(str::to_string),
                    plan_sha: plan_id.map(|_| PLAN_SHA.to_string()),
                    authorized_estop_epoch: 0,
                    request_id: request_id.to_string(),
                    pinned_provider: "claude".to_string(),
                    pinned_model: "any-model".to_string(),
                    pinned_effort: None,
                })
                .expect("slice");
        }

        fn spawn(&self, board: &Value) {
            self.spawn_from(board, board);
        }

        fn spawn_from(&self, planned: &Value, current: &Value) {
            self.write("board.json", &current.to_string());
            let all = json!({"projects": [{"path": self.root.join("repo"), "board": planned}]});
            self.starter.spawn_round(QueueRound {
                all_board: all.to_string(),
                host_id: HOST.to_string(),
                home_dir: self.root.clone(),
                db: Some(Arc::clone(&self.db)),
                orchestration: Some(self.rt.clone()),
                host_mode: HostRuntimeState::new(HostMode::Normal).mode_handle(),
                publish_credential: None,
                stops: [watch::channel(false).1, watch::channel(false).1],
                wake: Arc::default(),
            });
        }

        async fn run(&self, board: &Value) {
            self.spawn(board);
            self.starter.wait_until_idle().await;
        }

        async fn run_from(&self, planned: &Value, current: &Value) {
            self.spawn_from(planned, current);
            self.starter.wait_until_idle().await;
        }

        async fn run_past_timeout(&self, board: &Value, stalled_at: &str) {
            self.spawn(board);
            let deadline = Instant::now() + Duration::from_secs(30);
            while !std::fs::read_to_string(self.root.join(stalled_at))
                .is_ok_and(|text| text.ends_with('\n'))
            {
                assert!(Instant::now() < deadline, "af did not stall");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(601)).await;
            tokio::time::resume();
            self.starter.wait_until_idle().await;
        }

        fn starts(&self) -> Vec<String> {
            std::fs::read_to_string(self.root.join("calls"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn sent_id(start: &str) -> String {
        start
            .split_whitespace()
            .skip_while(|arg| *arg != "--request-id")
            .nth(1)
            .expect("request id")
            .to_string()
    }

    fn card(slice: &str, request_id: &str, state: &str) -> Value {
        json!({"key": format!("card:{slice}"), "request_id": request_id, "card_state": state})
    }

    fn queued_board(id: &str) -> Value {
        json!({
            "requests": [request(id, &[("start_args", json!(FULL_ACCESS))])],
            "cards": [card(id, id, "QUEUED")],
        })
    }

    fn cancelled_board(id: &str) -> Value {
        let changes = [
            ("start_args", json!(FULL_ACCESS)),
            ("state", json!("cancelled")),
        ];
        json!({"requests": [request(id, &changes)], "cards": [card(id, id, "CANCELLED")]})
    }

    async fn pm_start_that_times_out(slice_id: &str, start_args: &[&str]) -> TimedOutStart {
        let desk = Desk::new();
        desk.slice(slice_id, None, &format!("request-{slice_id}"));
        desk.write("stall-start", "");
        let board = json!({"requests": [request(slice_id, &[("start_args", json!(start_args))])]});
        desk.run_past_timeout(&board, "calls").await;
        let called_as = sent_id(&desk.starts()[0]);
        let held = desk
            .rt
            .fair
            .with_scheduler(|scheduler| scheduler.settled_starts());
        TimedOutStart { called_as, held }
    }

    #[tokio::test]
    async fn a_start_cancelled_to_be_lowered_is_sent_once_more() {
        for (case, code, stderr) in [
            ("held", "2", "af: on_hold: held"),
            ("busy", "3", ""),
            ("failed", "1", ""),
        ] {
            let desk = Desk::new();
            let id = format!("again-{case}");
            desk.answer(code, stderr);
            desk.run(&queued_board(&id)).await;
            let first = desk.starts();
            assert_eq!(first.len(), 1, "{case}");
            assert!(
                !first[0].contains("--dangerously-skip-permissions"),
                "{case}"
            );

            desk.answer("0", "");
            desk.run(&cancelled_board(&id)).await;
            desk.run(&cancelled_board(&id)).await;
            assert_eq!(desk.starts(), [first[0].as_str(); 2], "{case}");
        }
    }

    #[tokio::test]
    async fn a_card_started_again_by_a_person_is_not_started_twice() {
        for state in ["WORKING", "CANCELLED"] {
            let desk = Desk::new();
            let id = format!("restarted-{state}");
            desk.answer("2", "af: on_hold: held");
            desk.run(&queued_board(&id)).await;
            desk.answer("0", "");
            let mut board = cancelled_board(&id);
            board["cards"] = json!([card(&id, "started-by-a-person", state)]);
            desk.run(&board).await;
            desk.run(&cancelled_board(&id)).await;
            assert_eq!(desk.starts().len(), 1, "{state}");
        }
    }

    #[tokio::test]
    async fn a_board_that_changed_during_the_round_is_read_again_before_the_second_call() {
        let desk = Desk::new();
        let id = "changed-during-the-round";
        desk.answer("2", "af: on_hold: held");
        desk.run(&queued_board(id)).await;
        desk.answer("0", "");
        let planned = cancelled_board(id);
        let mut held = cancelled_board(id);
        held["control"] = json!({"hold": {"gen": 1}});
        desk.run_from(&planned, &held).await;
        assert_eq!(
            desk.starts().len(),
            1,
            "a hold that came later stops the call"
        );

        let mut restarted = cancelled_board(id);
        restarted["cards"] = json!([card(id, "started-by-a-person", "WORKING")]);
        desk.run_from(&planned, &restarted).await;
        desk.run(&planned).await;
        assert_eq!(desk.starts().len(), 1, "a person started the card later");
    }

    #[tokio::test]
    async fn a_start_that_went_out_under_the_old_id_is_forgotten() {
        let desk = Desk::new();
        let id = "started-under-the-old-id";
        desk.write("stall-abort", "");
        desk.run_past_timeout(&queued_board(id), "stalled").await;
        std::fs::remove_file(desk.root.join("stall-abort")).expect("unstall");

        let cap = json!({"autonomy": {"ownerCap": "full", "unattendedCap": "full"}});
        desk.write("settings.json", &cap.to_string());
        desk.run(&queued_board(id)).await;
        assert_eq!(sent_id(&desk.starts()[0]), id);
        desk.run(&cancelled_board(id)).await;
        assert_eq!(desk.starts().len(), 1, "a later cancel is not undone");
    }

    #[tokio::test]
    async fn a_recorded_start_is_left_to_the_queue() {
        let desk = Desk::new();
        let id = "recorded";
        desk.answer("2", "af: at_capacity: full");
        desk.run(&queued_board(id)).await;
        let new_id = sent_id(&desk.starts()[0]);
        desk.answer("0", "");
        let recorded = request(&new_id, &[("origin", json!(format!("card:{id}")))]);
        let mut board = cancelled_board(id);
        board["requests"] = json!([board["requests"][0], recorded]);
        board["cards"] = json!([card(id, &new_id, "QUEUED")]);
        desk.run(&board).await;
        assert_eq!(desk.starts().len(), 2, "by the queue, not also from memory");
    }

    #[tokio::test]
    async fn an_abort_that_times_out_is_sent_once_the_board_shows_it_cancelled() {
        let desk = Desk::new();
        let id = "stalled-abort";
        desk.write("stall-abort", "");
        desk.run_past_timeout(&queued_board(id), "stalled").await;
        assert!(desk.starts().is_empty());
        std::fs::remove_file(desk.root.join("stall-abort")).expect("unstall");

        desk.run(&cancelled_board(id)).await;
        let starts = desk.starts();
        assert_eq!(starts.len(), 1);
        assert_ne!(sent_id(&starts[0]), id);
        assert!(!starts[0].contains("--dangerously-skip-permissions"));
    }

    #[tokio::test]
    async fn a_withdrawn_stopped_or_retried_slice_is_not_started_again() {
        for change in ["nothing", "withdrawn", "stopped", "retried"] {
            let desk = Desk::new();
            let id = format!("slice-{change}");
            let attempt = |number| plan_slice_request_id("plan-1", "ref-1", number);
            desk.store_plan("plan-1");
            desk.slice(&id, Some("plan-1"), &attempt(1));
            desk.answer("2", "af: on_hold: held");
            desk.run(&queued_board(&id)).await;
            assert_eq!(desk.starts().len(), 1, "{change}");

            match change {
                "withdrawn" => {
                    desk.db
                        .transition_pm_swarm_slice(&id, SliceState::Draft, SliceState::Withdrawn)
                        .expect("withdraw");
                }
                "stopped" => {
                    desk.db.set_estop(true).expect("stop");
                }
                "retried" => desk.slice("slice-again", Some("plan-1"), &attempt(2)),
                _ => {}
            }
            desk.answer("0", "");
            desk.run(&cancelled_board(&id)).await;
            let expected = if change == "nothing" { 2 } else { 1 };
            assert_eq!(desk.starts().len(), expected, "{change}");
        }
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
        plan_queued_starts(&all.to_string(), HOST, &Replacements::default())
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
        for unreadable in ["not json", r#"{"projects":[{"id":"p","error":"x"}]}"#] {
            assert!(plan_queued_starts(unreadable, HOST, &Replacements::default()).is_empty());
        }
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
            let queues = plan_queued_starts(&all.to_string(), HOST, &Replacements::default());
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

    #[tokio::test]
    async fn abort_queued_request_succeeds_only_when_af_confirms_exit_zero_or_four() {
        for (state, code, expected, expect_abort) in [
            ("queued", 0, true, true),
            ("queued", 4, true, true),
            ("queued", 1, false, true),
            ("running", 0, false, false),
        ] {
            let desk = Desk::new();
            desk.write(
                "board.json",
                &json!({
                    "requests": [{
                        "request_id": "req-abort-1",
                        "origin": "card:slice-1",
                        "host": HOST,
                        "start_args": ["--provider", "claude"],
                        "state": state,
                        "refused": null,
                    }]
                })
                .to_string(),
            );
            desk.write(
                "af",
                &format!(
                    "#!/bin/sh\ncd \"$(dirname \"$0\")\" || exit 1\ncase \"$1\" in\nstate-root) printf '{{\"resolved\":\"%s/state-root\",\"source\":\"env\"}}\\n' \"$(pwd)\" ;;\nstatus) cat board.json ;;\nabort) printf '%s\\n' \"$*\" >> abort-calls; exit {code} ;;\n*) exit 1 ;;\nesac\n"
                ),
            );
            std::fs::set_permissions(desk.root.join("af"), std::fs::Permissions::from_mode(0o755))
                .expect("mode");
            let round = QueueRound {
                all_board: String::new(),
                host_id: HOST.to_string(),
                home_dir: desk.root.clone(),
                db: Some(Arc::clone(&desk.db)),
                orchestration: Some(desk.rt.clone()),
                host_mode: HostRuntimeState::new(HostMode::Normal).mode_handle(),
                publish_credential: None,
                stops: [
                    tokio::sync::watch::channel(false).1,
                    tokio::sync::watch::channel(false).1,
                ],
                wake: Arc::new(Notify::new()),
            };
            let project = ProjectQueue {
                path: desk.root.join("repo"),
                starts: Vec::new(),
            };
            let start = QueuedStart {
                request_id: "req-abort-1".to_string(),
                origin: Some("card:slice-1".to_string()),
                start_args: vec!["--provider".to_string(), "claude".to_string()],
            };
            let held = Replacements::default();
            assert_eq!(
                round.release_queued_request(&project, &start, &held).await,
                expected,
                "{state} {code}"
            );
            let logged = std::fs::read_to_string(desk.root.join("abort-calls")).unwrap_or_default();
            if expect_abort {
                assert_eq!(logged.trim(), "abort --request req-abort-1");
            } else {
                assert!(logged.is_empty(), "must not abort non-queued: {logged}");
            }
            let _ = std::fs::remove_dir_all(&desk.root);
        }
    }

    #[tokio::test]
    async fn release_queued_request_clears_held_replacement_without_calling_abort() {
        let desk = Desk::new();
        desk.write(
            "board.json",
            &json!({
                "requests": [{
                    "request_id": "old-req",
                    "origin": "card:slice-1",
                    "host": HOST,
                    "start_args": ["--provider", "claude"],
                    "state": "cancelled",
                    "refused": null,
                }],
                "cards": [{
                    "request_id": "old-req",
                    "key": "card:slice-1",
                    "card_state": "CANCELLED",
                }]
            })
            .to_string(),
        );
        desk.write(
            "af",
            "#!/bin/sh\ncd \"$(dirname \"$0\")\" || exit 1\ncase \"$1\" in\nstate-root) printf '{\"resolved\":\"%s/state-root\",\"source\":\"env\"}\\n' \"$(pwd)\" ;;\nstatus) cat board.json ;;\nabort) printf '%s\\n' \"$*\" >> abort-calls; exit 2 ;;\n*) exit 1 ;;\nesac\n",
        );
        std::fs::set_permissions(desk.root.join("af"), std::fs::Permissions::from_mode(0o755))
            .expect("mode");
        let replacement = QueuedStart {
            request_id: "new-req".to_string(),
            origin: Some("card:slice-1".to_string()),
            start_args: vec!["--provider".to_string(), "claude".to_string()],
        };
        let held = Replacements::default();
        lock(&held).insert("old-req".to_string(), replacement.clone());
        let round = QueueRound {
            all_board: String::new(),
            host_id: HOST.to_string(),
            home_dir: desk.root.clone(),
            db: Some(Arc::clone(&desk.db)),
            orchestration: Some(desk.rt.clone()),
            host_mode: HostRuntimeState::new(HostMode::Normal).mode_handle(),
            publish_credential: None,
            stops: [
                tokio::sync::watch::channel(false).1,
                tokio::sync::watch::channel(false).1,
            ],
            wake: Arc::new(Notify::new()),
        };
        let project = ProjectQueue {
            path: desk.root.join("repo"),
            starts: Vec::new(),
        };
        assert!(
            round
                .release_queued_request(&project, &replacement, &held)
                .await
        );
        assert!(lock(&held).is_empty());
        assert!(!desk.root.join("abort-calls").exists());
        let _ = std::fs::remove_dir_all(&desk.root);
    }

    #[tokio::test]
    async fn release_queued_request_recovers_when_abort_fails_but_board_shows_cancelled() {
        let desk = Desk::new();
        desk.write(
            "board.json",
            &json!({
                "requests": [{
                    "request_id": "req-timeout-1",
                    "origin": "card:slice-1",
                    "host": HOST,
                    "start_args": ["--provider", "claude"],
                    "state": "queued",
                    "refused": null,
                }]
            })
            .to_string(),
        );
        desk.write(
            "af",
            "#!/bin/sh\ncd \"$(dirname \"$0\")\" || exit 1\ncase \"$1\" in\nstate-root) printf '{\"resolved\":\"%s/state-root\",\"source\":\"env\"}\\n' \"$(pwd)\" ;;\nstatus) cat board.json ;;\nabort)\n  printf '%s\\n' \"$*\" >> abort-calls\n  sed 's/\"queued\"/\"cancelled\"/' board.json > board.json.tmp && mv board.json.tmp board.json\n  exit 1\n  ;;\n*) exit 1 ;;\nesac\n",
        );
        std::fs::set_permissions(desk.root.join("af"), std::fs::Permissions::from_mode(0o755))
            .expect("mode");
        let round = QueueRound {
            all_board: String::new(),
            host_id: HOST.to_string(),
            home_dir: desk.root.clone(),
            db: Some(Arc::clone(&desk.db)),
            orchestration: Some(desk.rt.clone()),
            host_mode: HostRuntimeState::new(HostMode::Normal).mode_handle(),
            publish_credential: None,
            stops: [
                tokio::sync::watch::channel(false).1,
                tokio::sync::watch::channel(false).1,
            ],
            wake: Arc::new(Notify::new()),
        };
        let project = ProjectQueue {
            path: desk.root.join("repo"),
            starts: Vec::new(),
        };
        let start = QueuedStart {
            request_id: "req-timeout-1".to_string(),
            origin: Some("card:slice-1".to_string()),
            start_args: vec!["--provider".to_string(), "claude".to_string()],
        };
        let held = Replacements::default();
        assert!(round.release_queued_request(&project, &start, &held).await);
        let logged = std::fs::read_to_string(desk.root.join("abort-calls")).expect("abort-calls");
        assert_eq!(logged.trim(), "abort --request req-timeout-1");
        let _ = std::fs::remove_dir_all(&desk.root);
    }
}
