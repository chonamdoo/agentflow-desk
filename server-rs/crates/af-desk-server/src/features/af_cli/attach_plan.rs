use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::providers::SupportedProvider;

pub const ATTACH_FIRST_INPUT: &str = "Resume work on the existing run in this worktree using the agent-flow entry skill. Start with `af status` and follow the current run's instructions.";
pub const DEFAULT_FAST_EXIT_THRESHOLD_MS: u64 = 10_000;
pub const DEFAULT_MAX_FAST_EXITS: u32 = 3;
pub const DEFAULT_BACKOFF_MS: u64 = 300_000;
pub const DEFAULT_MAX_STALL_TURNS: u32 = 5;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgressFingerprint {
    pub attempt_task: Option<String>,
    pub attempt_n: u64,
    pub waiting_kind: Option<String>,
    pub card_state: String,
}

pub fn progress_fingerprint_for_card(card: &BoardCard, run: &BoardRun) -> ProgressFingerprint {
    ProgressFingerprint {
        attempt_task: run.attempt_task.clone(),
        attempt_n: run.attempt_n.max(1),
        waiting_kind: run.waiting_kind.clone(),
        card_state: card.card_state.clone(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardSnapshot {
    pub projects: Vec<BoardProject>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardProject {
    pub id: String,
    pub path: Option<String>,
    pub cards: Vec<BoardCard>,
    pub runs: Vec<BoardRun>,
    pub requests: Vec<BoardRequest>,
    pub open_pr_runs: BTreeSet<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardCard {
    pub key: String,
    pub origin: Option<String>,
    pub card_state: String,
    pub host: Option<String>,
    pub run: Option<String>,
    pub request_id: Option<String>,
    pub provider: Option<String>,
    pub exec_args: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProviderBlock {
    pub category: String,
    pub exhausted: bool,
    #[serde(default)]
    pub retry_at: Option<u64>,
    #[serde(default)]
    pub error_seq: Option<u64>,
}

pub fn parse_provider_block(val: &Value) -> Option<ProviderBlock> {
    let obj = val.get("provider_block")?.as_object()?;
    let category = obj
        .get("category")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let exhausted = obj.get("exhausted").and_then(Value::as_bool)?;
    let retry_at = obj.get("retry_at").and_then(Value::as_u64);
    let error_seq = obj.get("error_seq").and_then(Value::as_u64);
    Some(ProviderBlock {
        category,
        exhausted,
        retry_at,
        error_seq,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardRun {
    pub run: String,
    pub origin: Option<String>,
    pub host: Option<String>,
    pub desired: Option<String>,
    pub card_state: Option<String>,
    pub provider: Option<String>,
    pub model_observed: Option<String>,
    pub completed_at: Option<String>,
    pub worktree: Option<String>,
    pub attempt_task: Option<String>,
    pub attempt_n: u64,
    pub waiting_kind: Option<String>,
    pub provider_block: Option<ProviderBlock>,
    pub exec_args: Option<Vec<String>>,
    pub worker_path: Option<WorkerPath>,
    pub owner_session_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerPath {
    Attached,
    Managed,
}

fn parse_worker_path(run: &Value) -> Option<WorkerPath> {
    match run.get("worker")?.get("path")?.as_str()? {
        "attached" => Some(WorkerPath::Attached),
        "managed" => Some(WorkerPath::Managed),
        _ => None,
    }
}

impl BoardRun {
    pub fn is_aborted(&self) -> bool {
        self.desired
            .as_deref()
            .is_some_and(|d| d.eq_ignore_ascii_case("aborted"))
            || self.card_state.as_deref().is_some_and(|s| {
                s.eq_ignore_ascii_case("cancelled")
                    || s.eq_ignore_ascii_case("canceled")
                    || s.eq_ignore_ascii_case("aborted")
            })
    }

    pub fn is_merged(&self) -> bool {
        self.card_state
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("merged"))
    }

    pub fn is_done(&self) -> bool {
        !self.is_aborted()
            && (self
                .desired
                .as_deref()
                .is_some_and(|d| d.eq_ignore_ascii_case("done"))
                || self
                    .card_state
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("done")))
    }

    pub fn is_failed(&self) -> bool {
        !self.is_aborted()
            && self.card_state.as_deref().is_some_and(|s| {
                s.eq_ignore_ascii_case("failed") || s.eq_ignore_ascii_case("error")
            })
    }

    pub fn releases_lease(&self) -> bool {
        self.is_aborted() || self.is_merged() || self.is_failed()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardRequest {
    pub request_id: Option<String>,
    pub origin: Option<String>,
    pub run: Option<String>,
    pub state: Option<String>,
    pub refused: Option<String>,
    pub exec_args: Option<Vec<String>>,
}

impl BoardRequest {
    pub fn is_active_queued(&self) -> bool {
        if self.run.is_some() || self.refused.is_some() {
            return false;
        }
        !self.state.as_deref().is_some_and(|s| {
            s.eq_ignore_ascii_case("cancelled")
                || s.eq_ignore_ascii_case("canceled")
                || s.eq_ignore_ascii_case("aborted")
                || s.eq_ignore_ascii_case("refused")
                || s.eq_ignore_ascii_case("failed")
        })
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.as_deref().is_some_and(|s| {
            s.eq_ignore_ascii_case("cancelled")
                || s.eq_ignore_ascii_case("canceled")
                || s.eq_ignore_ascii_case("aborted")
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalAttachState {
    pub live_runs: BTreeSet<String>,
    pub no_scope_runs: BTreeSet<String>,
    pub stalled_runs: BTreeSet<String>,
    pub existing_worktrees: BTreeSet<String>,
    pub backoff_until_ms: BTreeMap<String, u64>,
    pub b_off: bool,
    pub estop_active: bool,
    pub global_factory_kill_switch: bool,
    pub project_factory_kill_switches: BTreeSet<String>,
    pub finished_workers: BTreeSet<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachOwnership {
    Keep,
    Unowned,
    TakeOver { owner_session_id: String },
}

fn attach_ownership(run: &BoardRun, local: &LocalAttachState) -> AttachOwnership {
    let Some(owner) = &run.owner_session_id else {
        return AttachOwnership::Unowned;
    };
    if !local.b_off
        && local
            .finished_workers
            .contains(&(run.run.clone(), owner.clone()))
    {
        AttachOwnership::TakeOver {
            owner_session_id: owner.clone(),
        }
    } else {
        AttachOwnership::Keep
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachTarget {
    pub project_id: String,
    pub project_path: Option<String>,
    pub card_key: String,
    pub origin: Option<String>,
    pub run: String,
    pub provider: SupportedProvider,
    pub worktree: String,
    pub attempt_task: Option<String>,
    pub attempt_n: u64,
    pub fingerprint: ProgressFingerprint,
    pub exec_args: Vec<String>,
    pub ownership: AttachOwnership,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachSkipReason {
    NotIdle,
    NoHost,
    OtherHost,
    NoRun,
    Managed,
    MissingWorktree,
    AlreadyAttachedLocally,
    NoScope,
    UnsupportedProvider,
    NeedsInteractiveSession,
    Stalled,
    BackedOff,
    SuppressedEstop,
    SuppressedKillSwitch,
}

impl AttachSkipReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotIdle => "not_idle",
            Self::NoHost => "no_host",
            Self::OtherHost => "other_host",
            Self::NoRun => "no_run",
            Self::Managed => "managed",
            Self::MissingWorktree => "missing_worktree",
            Self::AlreadyAttachedLocally => "already_attached_locally",
            Self::NoScope => "no_scope",
            Self::UnsupportedProvider => "unsupported",
            Self::NeedsInteractiveSession => "needs_interactive_session",
            Self::Stalled => "stalled",
            Self::BackedOff => "backed_off",
            Self::SuppressedEstop => "suppressed_estop",
            Self::SuppressedKillSwitch => "suppressed_factory_kill_switch",
        }
    }
}

pub fn attach_suppressed(
    origin: Option<&str>,
    project_id: &str,
    local: &LocalAttachState,
) -> Option<AttachSkipReason> {
    let trimmed = origin?.trim();
    if (trimmed.starts_with("bot:") || trimmed.starts_with("room:")) && local.estop_active {
        return Some(AttachSkipReason::SuppressedEstop);
    }
    if trimmed.starts_with("issue:")
        && (local.global_factory_kill_switch
            || local.project_factory_kill_switches.contains(project_id))
    {
        return Some(AttachSkipReason::SuppressedKillSwitch);
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachDecision {
    Attach(Box<AttachTarget>),
    Skip {
        project_id: String,
        card_key: String,
        run: Option<String>,
        reason: AttachSkipReason,
    },
}

pub fn non_empty_str(val: &Value, key: &str) -> Option<String> {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn string_vec_field(val: &Value, key: &str) -> Option<Vec<String>> {
    let arr = val.get(key)?.as_array()?;
    let items: Vec<String> = arr
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();
    (!items.is_empty()).then_some(items)
}

fn parse_attempt(val: Option<&Value>) -> (Option<String>, u64) {
    match val {
        Some(Value::Object(map)) => {
            let task = map
                .get("task")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let n = map
                .get("n")
                .and_then(Value::as_u64)
                .filter(|n| *n > 0)
                .unwrap_or(1);
            (task, n)
        }
        Some(Value::Number(num)) => (None, num.as_u64().filter(|n| *n > 0).unwrap_or(1)),
        _ => (None, 1),
    }
}

fn parse_card(val: &Value) -> Option<BoardCard> {
    let key = non_empty_str(val, "key")
        .or_else(|| non_empty_str(val, "origin"))
        .or_else(|| non_empty_str(val, "run"))?;
    let card_state = non_empty_str(val, "card_state").unwrap_or_default();
    Some(BoardCard {
        key,
        origin: non_empty_str(val, "origin"),
        card_state,
        host: non_empty_str(val, "host"),
        run: non_empty_str(val, "run"),
        request_id: non_empty_str(val, "request_id"),
        provider: non_empty_str(val, "provider"),
        exec_args: string_vec_field(val, "exec_args"),
    })
}

fn parse_run(val: &Value) -> Option<BoardRun> {
    let run = non_empty_str(val, "run")?;
    let (attempt_task, attempt_n) = parse_attempt(val.get("attempt"));
    let waiting_kind = val
        .get("waiting")
        .and_then(|w| w.get("kind"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let provider_block = parse_provider_block(val);
    Some(BoardRun {
        run,
        origin: non_empty_str(val, "origin"),
        host: non_empty_str(val, "host"),
        desired: non_empty_str(val, "desired"),
        card_state: non_empty_str(val, "card_state"),
        provider: non_empty_str(val, "provider"),
        model_observed: non_empty_str(val, "model_observed")
            .or_else(|| non_empty_str(val, "model")),
        completed_at: non_empty_str(val, "completed_at")
            .or_else(|| non_empty_str(val, "finished_at"))
            .or_else(|| non_empty_str(val, "ended_at")),
        worktree: non_empty_str(val, "worktree"),
        attempt_task,
        attempt_n,
        waiting_kind,
        provider_block,
        exec_args: string_vec_field(val, "exec_args"),
        worker_path: parse_worker_path(val),
        owner_session_id: non_empty_str(val, "owner_session_id"),
    })
}

fn parse_request(val: &Value) -> BoardRequest {
    BoardRequest {
        request_id: non_empty_str(val, "request_id").or_else(|| non_empty_str(val, "id")),
        origin: non_empty_str(val, "origin"),
        run: non_empty_str(val, "run"),
        state: non_empty_str(val, "state"),
        refused: non_empty_str(val, "refused"),
        exec_args: string_vec_field(val, "exec_args"),
    }
}

pub fn parse_run_board(raw: &str, run: &str) -> Option<BoardRun> {
    serde_json::from_str::<Value>(raw.trim())
        .ok()?
        .get("runs")?
        .as_array()?
        .iter()
        .filter_map(parse_run)
        .find(|row| row.run == run)
}

pub fn parse_all_board_snapshot(raw: &str) -> Result<BoardSnapshot, String> {
    let parsed: Value =
        serde_json::from_str(raw.trim()).map_err(|err| format!("invalid board json: {err}"))?;
    let Some(root) = parsed.as_object() else {
        return Err("board payload must be a JSON object".to_string());
    };
    let projects_arr = root
        .get("projects")
        .and_then(Value::as_array)
        .ok_or_else(|| "board payload missing projects array".to_string())?;
    let mut projects = Vec::with_capacity(projects_arr.len());
    for proj_val in projects_arr {
        let board_obj = proj_val
            .get("board")
            .filter(|v| v.is_object())
            .unwrap_or(proj_val);
        let id = non_empty_str(proj_val, "id")
            .or_else(|| {
                board_obj
                    .get("project")
                    .and_then(|p| non_empty_str(p, "id"))
            })
            .unwrap_or_default();
        let path = non_empty_str(proj_val, "path").or_else(|| {
            board_obj
                .get("project")
                .and_then(|p| non_empty_str(p, "path"))
        });
        let cards = board_obj
            .get("cards")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_card).collect())
            .unwrap_or_default();
        let runs = board_obj
            .get("runs")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(parse_run).collect())
            .unwrap_or_default();
        let requests = board_obj
            .get("requests")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(parse_request).collect())
            .unwrap_or_default();
        let open_pr_runs = board_obj
            .get("prs")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|pr| pr.get("merged").and_then(Value::as_bool) == Some(false))
                    .filter_map(|pr| non_empty_str(pr, "run"))
                    .collect()
            })
            .unwrap_or_default();
        projects.push(BoardProject {
            id,
            path,
            cards,
            runs,
            requests,
            open_pr_runs,
        });
    }
    Ok(BoardSnapshot { projects })
}

pub fn exec_args_has_non_interactive_permission(
    provider: SupportedProvider,
    exec_args: &[String],
) -> bool {
    (provider.descriptor().af_worker.non_interactive_exec_args)(exec_args)
}

fn resolve_card_exec_args(
    project: &BoardProject,
    card: &BoardCard,
    run_row: &BoardRun,
) -> Vec<String> {
    if let Some(args) = &run_row.exec_args {
        return args.clone();
    }
    if let Some(req) = project.requests.iter().find(|r| {
        (card.request_id.is_some() && r.request_id == card.request_id)
            || r.run.as_deref() == Some(run_row.run.as_str())
    }) && let Some(args) = &req.exec_args
    {
        return args.clone();
    }
    card.exec_args.clone().unwrap_or_default()
}

pub fn plan_attach(
    board: &BoardSnapshot,
    host_id: &str,
    local: &LocalAttachState,
    now_ms: u64,
) -> Vec<AttachDecision> {
    let trimmed_host = host_id.trim();
    if trimmed_host.is_empty() {
        return Vec::new();
    }

    let mut project_indices: Vec<usize> = (0..board.projects.len()).collect();
    project_indices.sort_by(|a, b| {
        let pa = &board.projects[*a];
        let pb = &board.projects[*b];
        pa.id.cmp(&pb.id).then_with(|| pa.path.cmp(&pb.path))
    });

    let mut decisions = Vec::new();
    let mut planned_runs: BTreeSet<String> = BTreeSet::new();

    for proj_idx in project_indices {
        let project = &board.projects[proj_idx];
        let runs_by_id: BTreeMap<&str, &BoardRun> =
            project.runs.iter().map(|r| (r.run.as_str(), r)).collect();

        let mut card_indices: Vec<usize> = (0..project.cards.len()).collect();
        card_indices.sort_by(|a, b| {
            let ca = &project.cards[*a];
            let cb = &project.cards[*b];
            ca.key.cmp(&cb.key).then_with(|| ca.run.cmp(&cb.run))
        });

        for card_idx in card_indices {
            let card = &project.cards[card_idx];
            let skip = |reason: AttachSkipReason| AttachDecision::Skip {
                project_id: project.id.clone(),
                card_key: card.key.clone(),
                run: card.run.clone(),
                reason,
            };

            if card.card_state != "IDLE" {
                decisions.push(skip(AttachSkipReason::NotIdle));
                continue;
            }

            let effective_host = card
                .host
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            match effective_host {
                None => {
                    decisions.push(skip(AttachSkipReason::NoHost));
                    continue;
                }
                Some(h) if h != trimmed_host => {
                    decisions.push(skip(AttachSkipReason::OtherHost));
                    continue;
                }
                Some(_) => {}
            }

            let Some(run_row) = card
                .run
                .as_deref()
                .and_then(|rid| runs_by_id.get(rid).copied())
            else {
                decisions.push(skip(AttachSkipReason::NoRun));
                continue;
            };

            if run_row.desired.as_deref().is_some_and(|d| d != "live") {
                decisions.push(skip(AttachSkipReason::NotIdle));
                continue;
            }

            if run_row
                .provider_block
                .as_ref()
                .is_some_and(|block| block.exhausted)
            {
                decisions.push(skip(AttachSkipReason::NotIdle));
                continue;
            }

            if run_row.worker_path == Some(WorkerPath::Managed) {
                decisions.push(skip(AttachSkipReason::Managed));
                continue;
            }

            if local.live_runs.contains(&run_row.run) || planned_runs.contains(&run_row.run) {
                decisions.push(skip(AttachSkipReason::AlreadyAttachedLocally));
                continue;
            }

            let effective_origin = card.origin.as_deref().or(run_row.origin.as_deref());
            if let Some(reason) = attach_suppressed(effective_origin, &project.id, local) {
                decisions.push(skip(reason));
                continue;
            }

            if local.no_scope_runs.contains(&run_row.run) {
                decisions.push(skip(AttachSkipReason::NoScope));
                continue;
            }

            if !local.b_off && local.stalled_runs.contains(&run_row.run) {
                decisions.push(skip(AttachSkipReason::Stalled));
                continue;
            }

            let composite_key = format!("{}:{}", project.id, card.key);
            if !local.b_off
                && local
                    .backoff_until_ms
                    .get(&composite_key)
                    .is_some_and(|until| now_ms < *until)
            {
                decisions.push(skip(AttachSkipReason::BackedOff));
                continue;
            }

            let Some(worktree) = run_row
                .worktree
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                decisions.push(skip(AttachSkipReason::MissingWorktree));
                continue;
            };

            if !local.existing_worktrees.contains(worktree) {
                decisions.push(skip(AttachSkipReason::MissingWorktree));
                continue;
            }

            let recorded = run_row.provider.as_deref().or(card.provider.as_deref());
            let worker = match recorded {
                Some(raw) => SupportedProvider::from_id(raw).ok(),
                None => SupportedProvider::unrecorded_worker(),
            };
            let provider = match worker {
                Some(p) if p.descriptor().capabilities.af_coding_delegation => p,
                _ => {
                    decisions.push(skip(AttachSkipReason::UnsupportedProvider));
                    continue;
                }
            };

            let exec_args = resolve_card_exec_args(project, card, run_row);
            if !exec_args_has_non_interactive_permission(provider, &exec_args) {
                decisions.push(skip(AttachSkipReason::NeedsInteractiveSession));
                continue;
            }

            planned_runs.insert(run_row.run.clone());
            decisions.push(AttachDecision::Attach(Box::new(AttachTarget {
                project_id: project.id.clone(),
                project_path: project.path.clone(),
                card_key: card.key.clone(),
                origin: card.origin.clone().or_else(|| run_row.origin.clone()),
                run: run_row.run.clone(),
                provider,
                worktree: worktree.to_string(),
                attempt_task: run_row.attempt_task.clone(),
                attempt_n: run_row.attempt_n.max(1),
                fingerprint: progress_fingerprint_for_card(card, run_row),
                exec_args,
                ownership: attach_ownership(run_row, local),
            })));
        }
    }

    decisions
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST_A: &str = "0190a1b2-c3d4-7e5f-8a9b-00000000000a";
    const HOST_B: &str = "0190a1b2-c3d4-7e5f-8a9b-00000000000b";

    fn sample_run(run: &str, host: Option<&str>, provider: &str, exec_args: &[&str]) -> BoardRun {
        BoardRun {
            run: run.to_string(),
            origin: Some(format!("card:{run}")),
            host: host.map(ToString::to_string),
            desired: Some("live".to_string()),
            card_state: Some("IDLE".to_string()),
            provider: Some(provider.to_string()),
            worktree: Some(format!("/wt/{run}")),
            attempt_task: Some("t1".to_string()),
            attempt_n: 1,
            waiting_kind: Some("none".to_string()),
            exec_args: if exec_args.is_empty() {
                None
            } else {
                Some(exec_args.iter().map(ToString::to_string).collect())
            },
            ..BoardRun::default()
        }
    }

    fn sample_card(key: &str, state: &str, host: Option<&str>, run: Option<&str>) -> BoardCard {
        BoardCard {
            key: key.to_string(),
            origin: Some(key.to_string()),
            card_state: state.to_string(),
            host: host.map(ToString::to_string),
            run: run.map(ToString::to_string),
            request_id: None,
            provider: None,
            exec_args: None,
        }
    }

    #[test]
    fn plan_attach_is_deterministic_and_order_stable() {
        let mut local = LocalAttachState::default();
        local.existing_worktrees.insert("/wt/r1".to_string());
        local.existing_worktrees.insert("/wt/r2".to_string());
        let board_a = BoardSnapshot {
            projects: vec![
                BoardProject {
                    id: "proj-b".to_string(),
                    path: Some("/b".to_string()),
                    cards: vec![sample_card("card:z", "IDLE", Some(HOST_A), Some("r2"))],
                    runs: vec![sample_run(
                        "r2",
                        Some(HOST_A),
                        "codex",
                        &["-c", "approval_policy=\"never\""],
                    )],
                    requests: vec![],
                    open_pr_runs: BTreeSet::new(),
                },
                BoardProject {
                    id: "proj-a".to_string(),
                    path: Some("/a".to_string()),
                    cards: vec![sample_card("card:a", "IDLE", Some(HOST_A), Some("r1"))],
                    runs: vec![sample_run(
                        "r1",
                        Some(HOST_A),
                        "claude",
                        &["--permission-mode", "auto"],
                    )],
                    requests: vec![],
                    open_pr_runs: BTreeSet::new(),
                },
            ],
        };
        let board_b = BoardSnapshot {
            projects: vec![board_a.projects[1].clone(), board_a.projects[0].clone()],
        };

        let first = plan_attach(&board_a, HOST_A, &local, 1_000);
        let second = plan_attach(&board_a, HOST_A, &local, 1_000);
        let shuffled = plan_attach(&board_b, HOST_A, &local, 1_000);

        assert_eq!(first, second);
        assert_eq!(first, shuffled);
        assert_eq!(first.len(), 2);
        match (&first[0], &first[1]) {
            (AttachDecision::Attach(t0), AttachDecision::Attach(t1)) => {
                assert_eq!(t0.project_id, "proj-a");
                assert_eq!(t0.run, "r1");
                assert_eq!(t0.provider, SupportedProvider::Claude);
                assert_eq!(t1.project_id, "proj-b");
                assert_eq!(t1.run, "r2");
                assert_eq!(t1.provider, SupportedProvider::Codex);
            }
            other => panic!("expected two Attach decisions, got {other:?}"),
        }
    }

    #[test]
    fn run_without_a_recorded_provider_is_attached_by_the_one_declared_worker() {
        let mut local = LocalAttachState::default();
        local.existing_worktrees.insert("/wt/r1".to_string());
        let mut run = sample_run("r1", Some(HOST_A), "", &["--permission-mode", "auto"]);
        run.provider = None;
        let board = BoardSnapshot {
            projects: vec![BoardProject {
                id: "proj-a".to_string(),
                path: Some("/a".to_string()),
                cards: vec![sample_card("card:a", "IDLE", Some(HOST_A), Some("r1"))],
                runs: vec![run],
                requests: vec![],
                open_pr_runs: BTreeSet::new(),
            }],
        };
        let plan = plan_attach(&board, HOST_A, &local, 1_000);
        let [AttachDecision::Attach(target)] = plan.as_slice() else {
            panic!("expected one Attach decision, got {plan:?}");
        };
        assert_eq!(
            Some(target.provider),
            SupportedProvider::unrecorded_worker()
        );
    }

    #[test]
    fn plan_attach_covers_every_skip_reason() {
        let mut local = LocalAttachState::default();
        for wt in [
            "/wt/live",
            "/wt/noscope",
            "/wt/backoff",
            "/wt/agy",
            "/wt/interactive",
            "/wt/ready",
            "/wt/managed",
        ] {
            local.existing_worktrees.insert(wt.to_string());
        }
        local.live_runs.insert("live".to_string());
        local.no_scope_runs.insert("noscope".to_string());
        local
            .backoff_until_ms
            .insert("p1:card:07-backoff".to_string(), 5_000);

        let board = BoardSnapshot {
            projects: vec![BoardProject {
                id: "p1".to_string(),
                path: Some("/p1".to_string()),
                cards: vec![
                    sample_card("card:01-paused", "PAUSED", Some(HOST_A), Some("ready")),
                    sample_card("card:02-nohost", "IDLE", None, Some("ready")),
                    sample_card("card:03-other", "IDLE", Some(HOST_B), Some("ready")),
                    sample_card("card:04-norun", "IDLE", Some(HOST_A), None),
                    sample_card("card:05-live", "IDLE", Some(HOST_A), Some("live")),
                    sample_card("card:06-noscope", "IDLE", Some(HOST_A), Some("noscope")),
                    sample_card("card:07-backoff", "IDLE", Some(HOST_A), Some("backoff")),
                    sample_card("card:08-nowt", "IDLE", Some(HOST_A), Some("nowt")),
                    sample_card("card:09-agy", "IDLE", Some(HOST_A), Some("agy")),
                    sample_card(
                        "card:10-interactive",
                        "IDLE",
                        Some(HOST_A),
                        Some("interactive"),
                    ),
                    sample_card("card:11-ready", "IDLE", Some(HOST_A), Some("ready")),
                    sample_card("card:12-managed", "IDLE", Some(HOST_A), Some("managed")),
                ],
                runs: vec![
                    sample_run(
                        "live",
                        Some(HOST_A),
                        "claude",
                        &["--permission-mode", "auto"],
                    ),
                    sample_run(
                        "noscope",
                        Some(HOST_A),
                        "claude",
                        &["--permission-mode", "auto"],
                    ),
                    sample_run(
                        "backoff",
                        Some(HOST_A),
                        "claude",
                        &["--permission-mode", "auto"],
                    ),
                    sample_run(
                        "nowt",
                        Some(HOST_A),
                        "claude",
                        &["--permission-mode", "auto"],
                    ),
                    sample_run("agy", Some(HOST_A), "agy", &["--permission-mode", "auto"]),
                    sample_run(
                        "interactive",
                        Some(HOST_A),
                        "claude",
                        &["--permission-mode", "acceptEdits"],
                    ),
                    sample_run(
                        "ready",
                        Some(HOST_A),
                        "claude",
                        &["--permission-mode", "auto"],
                    ),
                    BoardRun {
                        worker_path: Some(WorkerPath::Managed),
                        ..sample_run(
                            "managed",
                            Some(HOST_A),
                            "claude",
                            &["--permission-mode", "auto"],
                        )
                    },
                ],
                requests: vec![],
                open_pr_runs: BTreeSet::new(),
            }],
        };

        let decisions = plan_attach(&board, HOST_A, &local, 2_000);
        let summary: Vec<(&str, &str)> = decisions
            .iter()
            .map(|d| match d {
                AttachDecision::Attach(t) => (t.card_key.as_str(), "attach"),
                AttachDecision::Skip {
                    card_key, reason, ..
                } => (card_key.as_str(), reason.as_str()),
            })
            .collect();

        assert_eq!(
            summary,
            vec![
                ("card:01-paused", "not_idle"),
                ("card:02-nohost", "no_host"),
                ("card:03-other", "other_host"),
                ("card:04-norun", "no_run"),
                ("card:05-live", "already_attached_locally"),
                ("card:06-noscope", "no_scope"),
                ("card:07-backoff", "backed_off"),
                ("card:08-nowt", "missing_worktree"),
                ("card:09-agy", "unsupported"),
                ("card:10-interactive", "needs_interactive_session"),
                ("card:11-ready", "attach"),
                ("card:12-managed", "managed"),
            ]
        );

        let mut local_b_off = local.clone();
        local_b_off.b_off = true;
        let decisions_b_off = plan_attach(&board, HOST_A, &local_b_off, 2_000);
        assert!(matches!(
            &decisions_b_off[6],
            AttachDecision::Attach(t) if t.run == "backoff"
        ));
    }

    #[test]
    fn plan_attach_skips_stalled_runs_unless_b_off() {
        let mut local = LocalAttachState::default();
        local.existing_worktrees.insert("/wt/stalled".to_string());
        local.stalled_runs.insert("stalled".to_string());

        let board = BoardSnapshot {
            projects: vec![BoardProject {
                id: "p1".to_string(),
                path: Some("/p1".to_string()),
                cards: vec![sample_card(
                    "card:stalled",
                    "IDLE",
                    Some(HOST_A),
                    Some("stalled"),
                )],
                runs: vec![sample_run(
                    "stalled",
                    Some(HOST_A),
                    "claude",
                    &["--permission-mode", "auto"],
                )],
                requests: vec![],
                open_pr_runs: BTreeSet::new(),
            }],
        };

        let decisions = plan_attach(&board, HOST_A, &local, 1_000);
        assert!(matches!(
            decisions.as_slice(),
            [AttachDecision::Skip {
                reason: AttachSkipReason::Stalled,
                ..
            }]
        ));

        let mut local_b_off = local;
        local_b_off.b_off = true;
        let decisions_b_off = plan_attach(&board, HOST_A, &local_b_off, 1_000);
        assert!(matches!(
            decisions_b_off.as_slice(),
            [AttachDecision::Attach(t)] if t.run == "stalled"
        ));
    }

    #[test]
    fn non_interactive_permission_checks_claude_and_codex_flags() {
        let words = |s: &[&str]| s.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &[]
        ));
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&["--permission-mode", "default"])
        ));
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&["--permission-mode", "acceptEdits"])
        ));
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&["--permission-mode=dontAsk"])
        ));
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&["--permission-mode", "acceptEdits", "--allowedTools", "Read"])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&["--permission-mode", "acceptEdits", "--allowedTools", "Bash"])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&[
                "--permission-mode=dontAsk",
                "--allowed-tools=Bash(af *),Edit,Read"
            ])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&[
                "--permission-mode",
                "dontAsk",
                "--allowedTools",
                "Bash(af:*)"
            ])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&[
                "--permission-mode",
                "acceptEdits",
                "--allowedTools",
                "Bash(*)"
            ])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&[
                "--permission-mode",
                "dontAsk",
                "--allowedTools",
                "Bash(git *),Bash(af *)"
            ])
        ));
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&[
                "--permission-mode",
                "dontAsk",
                "--allowedTools",
                "Read",
                "Bash(git *)"
            ])
        ));
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&[
                "--permission-mode",
                "acceptEdits",
                "--allowedTools",
                "Bash(af status)"
            ])
        ));
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&["--permission-mode", "dontAsk", "--allowedTools", "Bash()"])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&["--permission-mode", "auto"])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&["--permission-mode", "bypassPermissions"])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&["--dangerously-skip-permissions"])
        ));
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&["--permission-mode", "auto", "--permission-mode", "default"])
        ));
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Claude,
            &words(&[
                "--dangerously-skip-permissions",
                "--permission-mode",
                "acceptEdits"
            ])
        ));

        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Codex,
            &[]
        ));
        assert!(!exec_args_has_non_interactive_permission(
            SupportedProvider::Codex,
            &words(&["--ask-for-approval", "on-request"])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Codex,
            &words(&["-a", "never"])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Codex,
            &words(&["--ask-for-approval", "never"])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Codex,
            &words(&["-c", "approval_policy=\"never\""])
        ));
        assert!(exec_args_has_non_interactive_permission(
            SupportedProvider::Codex,
            &words(&["--dangerously-bypass-approvals-and-sandbox"])
        ));
    }

    #[test]
    fn parse_all_board_snapshot_reads_nested_and_flat_project_shapes() {
        let nested = r#"{
            "schema": "af-board/1",
            "projects": [{
                "id": "p1",
                "path": "/repo",
                "board": {
                    "cards": [{"key": "card:c1", "origin": "card:c1", "card_state": "IDLE", "host": "h1", "run": "r1"}],
                    "runs": [{"run": "r1", "origin": "card:c1", "host": "h1", "desired": "live", "card_state": "IDLE", "provider": "claude", "worktree": "/wt/r1", "attempt": {"task": "t1", "n": 2}, "exec_args": ["--permission-mode", "acceptEdits"]}]
                }
            }],
            "global": {}
        }"#;
        let snap = parse_all_board_snapshot(nested).expect("parse nested");
        assert_eq!(snap.projects.len(), 1);
        assert_eq!(snap.projects[0].cards[0].run.as_deref(), Some("r1"));
        assert_eq!(snap.projects[0].runs[0].attempt_task.as_deref(), Some("t1"));
        assert_eq!(snap.projects[0].runs[0].attempt_n, 2);

        let flat = r#"{
            "schema": "af-board/1",
            "projects": [{
                "id": "fake",
                "cards": [{"key": "card:c2", "card_state": "IDLE", "host": "h1", "run": "r2"}],
                "runs": [{"run": "r2", "desired": "live", "worktree": "/wt/r2", "attempt": {"task": "t1", "n": 1}, "exec_args": []}]
            }],
            "global": {}
        }"#;
        let snap_flat = parse_all_board_snapshot(flat).expect("parse flat");
        assert_eq!(snap_flat.projects[0].runs[0].run, "r2");
    }

    #[test]
    fn first_input_never_contains_continue() {
        assert!(!ATTACH_FIRST_INPUT.to_ascii_lowercase().contains("continue"));
    }

    #[test]
    fn attach_suppressed_checks_origin_against_estop_and_factory_kill_switch() {
        let mut local = LocalAttachState {
            estop_active: true,
            ..LocalAttachState::default()
        };
        assert_eq!(
            attach_suppressed(Some("bot:b1"), "p1", &local),
            Some(AttachSkipReason::SuppressedEstop)
        );
        assert_eq!(
            attach_suppressed(Some("room:r1:card:c1"), "p1", &local),
            Some(AttachSkipReason::SuppressedEstop)
        );
        assert_eq!(attach_suppressed(Some("issue:42"), "p1", &local), None);
        assert_eq!(attach_suppressed(Some("human:u1"), "p1", &local), None);
        assert_eq!(attach_suppressed(None, "p1", &local), None);

        local.estop_active = false;
        local.project_factory_kill_switches.insert("p1".to_string());
        assert_eq!(
            attach_suppressed(Some("issue:42"), "p1", &local),
            Some(AttachSkipReason::SuppressedKillSwitch)
        );
        assert_eq!(attach_suppressed(Some("issue:42"), "p2", &local), None);
        assert_eq!(attach_suppressed(Some("bot:b1"), "p1", &local), None);

        local.project_factory_kill_switches.clear();
        local.global_factory_kill_switch = true;
        assert_eq!(
            attach_suppressed(Some("issue:99"), "p2", &local),
            Some(AttachSkipReason::SuppressedKillSwitch)
        );
        assert_eq!(attach_suppressed(Some("bot:b1"), "p2", &local), None);
    }

    #[test]
    fn plan_attach_skips_exhausted_provider_block_but_not_transient() {
        let mut local = LocalAttachState::default();
        local.existing_worktrees.insert("/wt/perm".to_string());
        local.existing_worktrees.insert("/wt/temp".to_string());
        let mut perm = sample_run(
            "perm",
            Some(HOST_A),
            "claude",
            &["--permission-mode", "auto"],
        );
        perm.provider_block = Some(ProviderBlock {
            category: "auth".to_string(),
            exhausted: true,
            retry_at: None,
            error_seq: Some(42),
        });
        let mut temp = sample_run(
            "temp",
            Some(HOST_A),
            "claude",
            &["--permission-mode", "auto"],
        );
        temp.provider_block = Some(ProviderBlock {
            category: "rate_limit".to_string(),
            exhausted: false,
            retry_at: Some(9_999),
            error_seq: Some(43),
        });
        let board = BoardSnapshot {
            projects: vec![BoardProject {
                id: "p1".to_string(),
                path: Some("/p1".to_string()),
                cards: vec![
                    sample_card("card:perm", "IDLE", Some(HOST_A), Some("perm")),
                    sample_card("card:temp", "IDLE", Some(HOST_A), Some("temp")),
                ],
                runs: vec![perm, temp],
                requests: vec![],
                open_pr_runs: BTreeSet::new(),
            }],
        };
        let decisions = plan_attach(&board, HOST_A, &local, 1_000);
        assert!(matches!(
            &decisions[0],
            AttachDecision::Skip {
                run: Some(run),
                reason: AttachSkipReason::NotIdle,
                ..
            } if run == "perm"
        ));
        assert!(matches!(
            &decisions[1],
            AttachDecision::Attach(target) if target.run == "temp"
        ));
    }
}
