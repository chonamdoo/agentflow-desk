use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use super::claude::{is_claude_leftover_team_notice, is_claude_terminal_record};
use super::live_progress::{NormalizedItemStatus, map_claude_task_notification_status};
use super::team_results::TeamResultLedger;
use crate::cli_turn_types::{TeamResults, UsagePrecision};
use crate::providers::drivers::json_object_has_error_signal;
use crate::turn_control_wire::{DeliveryOutcome, DeliveryRequest};

const FOLLOW_UP_TURN_GRACE: Duration = Duration::from_secs(3);
pub(crate) const IDLE_TEAM_ANSWER_FLUSH_DELAY: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq)]
enum TeamMemberState {
    Active { run_id: Option<String> },
    Resting { last_run_id: Option<String> },
}

impl TeamMemberState {
    fn into_run_id(self) -> Option<String> {
        match self {
            Self::Active { run_id } => run_id,
            Self::Resting { last_run_id } => last_run_id,
        }
    }

    fn run_id_clone(&self) -> Option<String> {
        match self {
            Self::Active { run_id } => run_id.clone(),
            Self::Resting { last_run_id } => last_run_id.clone(),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LeaderReply {
    #[default]
    First,
    FollowUp,
}

#[derive(Clone, Copy)]
enum DeliveryWait {
    CurrentReply,
    FollowUp(Option<Instant>),
}

#[derive(Default)]
pub(super) struct ClaudeTeamStdinHold {
    live_teams: HashMap<String, TeamMemberState>,
    known_ambient_task_ids: HashSet<String>,
    team_seen: bool,
    delivery_seen: bool,
    turn_open: bool,
    owed_follow_ups: HashSet<Option<String>>,
    release_at: Option<Instant>,
    delivery_wait: Option<DeliveryWait>,
    replays: HashMap<String, DeliveryRequest>,
    failed: bool,
    leader_tools: HashSet<String>,
    next_reply: LeaderReply,
    members_by_run: HashMap<String, String>,
    results: TeamResultLedger,
}

impl ClaudeTeamStdinHold {
    pub(super) fn observe(&mut self, record: &Value, now: Instant) {
        if self.failed {
            return;
        }
        if record["type"] == "user"
            && record["parent_tool_use_id"].is_null()
            && let Some(id) = record["uuid"].as_str()
            && let Some(request) = self.replays.remove(id)
        {
            self.delivery_wait = Some(if self.turn_open || self.next_reply == LeaderReply::First {
                DeliveryWait::CurrentReply
            } else {
                DeliveryWait::FollowUp(None)
            });
            request.settle(DeliveryOutcome::Delivered);
        }
        match (record["type"].as_str(), record["subtype"].as_str()) {
            _ if is_claude_terminal_record(record) => {
                if json_object_has_error_signal(record) {
                    self.failed = true;
                    self.clear_deliveries();
                    return;
                }
                if !is_claude_leftover_team_notice(record) {
                    self.delivery_wait = match self.delivery_wait {
                        Some(DeliveryWait::CurrentReply) => Some(DeliveryWait::FollowUp(None)),
                        Some(DeliveryWait::FollowUp(_)) if !record["origin"]["runId"].is_null() => {
                            Some(DeliveryWait::FollowUp(None))
                        }
                        _ => None,
                    };
                }
                self.turn_open = false;
                self.reply_ended(record);
                if let Some(run_id) = record["origin"]["runId"].as_str() {
                    self.owed_follow_ups.remove(&Some(run_id.to_string()));
                }
            }
            (Some("assistant" | "user"), _) if record["parent_tool_use_id"].is_null() => {
                self.observe_leader_tools(record);
            }
            (Some("system"), Some("init")) => {
                self.turn_open = true;
                self.owed_follow_ups.remove(&None);
            }
            (Some("system"), Some("background_tasks_changed")) => {
                let Some(tasks) = record["tasks"].as_array() else {
                    return;
                };
                self.replace_live_teams(tasks, &record["waiting_task_ids"]);
            }
            (Some("system"), Some("task_notification")) => {
                self.observe_stopped_member(record);
                return;
            }
            _ => return,
        }
        let idle = self.live_teams.is_empty() && !self.leader_is_busy();
        if let Some(DeliveryWait::FollowUp(deadline)) = &mut self.delivery_wait {
            *deadline = idle.then(|| deadline.unwrap_or(now + FOLLOW_UP_TURN_GRACE));
        }
        let waits_for_follow_up = !self.owed_follow_ups.is_empty() && idle;
        self.release_at = waits_for_follow_up.then(|| {
            self.release_at
                .unwrap_or_else(|| now + FOLLOW_UP_TURN_GRACE)
        });
    }

    pub(super) fn await_replay(&mut self, request: DeliveryRequest) {
        self.delivery_seen = true;
        self.replays.insert(request.id.clone(), request);
    }

    pub(super) fn clear_deliveries(&mut self) {
        self.replays.clear();
        self.delivery_wait = None;
    }

    pub(super) fn failed(&self) -> bool {
        self.failed
    }

    pub(super) fn release_at(&self) -> Option<Instant> {
        if self.failed || self.leader_is_busy() || !self.live_teams.is_empty() {
            return None;
        }
        let delivery = match self.delivery_wait {
            Some(DeliveryWait::CurrentReply) => return None,
            Some(DeliveryWait::FollowUp(at)) => at,
            None => None,
        };
        self.release_at
            .max(delivery)
            .max(self.replays.values().map(|r| r.deadline).max())
    }

    pub(super) fn is_released(&self, now: Instant) -> bool {
        if !self.team_seen && !self.delivery_seen {
            return true;
        }
        self.failed
            || (self.live_teams.is_empty()
                && !self.leader_is_busy()
                && !matches!(self.delivery_wait, Some(DeliveryWait::CurrentReply))
                && self.release_at().is_none_or(|at| now >= at))
    }

    pub(super) fn team_results(&self) -> TeamResults {
        if self.results.has_missing() {
            TeamResults::Missing(UsagePrecision::Approximate)
        } else {
            TeamResults::Collected
        }
    }

    fn leader_is_busy(&self) -> bool {
        self.turn_open || !self.leader_tools.is_empty()
    }

    fn reply_ended(&mut self, record: &Value) {
        if is_claude_leftover_team_notice(record) {
            return;
        }
        if let Some(member) = record["origin"]["runId"]
            .as_str()
            .and_then(|run_id| self.members_by_run.get(run_id))
        {
            self.results.settled(member);
        }
        match self.next_reply {
            LeaderReply::First => self.next_reply = LeaderReply::FollowUp,
            LeaderReply::FollowUp => self.results.follow_up_answered(),
        }
    }

    fn observe_leader_tools(&mut self, record: &Value) {
        let blocks = record["message"]["content"].as_array();
        for block in blocks.into_iter().flatten() {
            if let ("tool_use", Some(id)) = (
                block["type"].as_str().unwrap_or_default(),
                block["id"].as_str(),
            ) {
                self.leader_tools.insert(id.to_string());
            } else if let Some(id) = block["tool_use_id"].as_str()
                && self.leader_tools.remove(id)
                && !self.leader_is_busy()
            {
                self.owed_follow_ups.insert(None);
            }
        }
    }

    fn observe_stopped_member(&mut self, record: &Value) {
        let status = record["status"]
            .as_str()
            .and_then(map_claude_task_notification_status);
        if status == Some(NormalizedItemStatus::Cancelled)
            && let Some(task_id) = record["task_id"].as_str()
        {
            self.results.stopped(task_id);
        }
    }

    pub(super) fn has_only_idle_teams(&self) -> bool {
        self.team_seen
            && !self.turn_open
            && !self.live_teams.is_empty()
            && self
                .live_teams
                .values()
                .all(|state| matches!(state, TeamMemberState::Resting { .. }))
    }

    fn replace_live_teams(&mut self, tasks: &[Value], waiting_task_ids: &Value) {
        let mut live_teams: HashMap<String, TeamMemberState> = HashMap::new();
        for task in tasks {
            let Some(task_id) = task["task_id"].as_str() else {
                continue;
            };
            if task["ambient"].as_bool() == Some(true) {
                self.known_ambient_task_ids.insert(task_id.to_string());
                continue;
            }
            if self.known_ambient_task_ids.contains(task_id) {
                continue;
            }
            if matches!(
                task["task_type"].as_str(),
                Some("local_workflow" | "local_agent")
            ) {
                live_teams.insert(
                    task_id.to_string(),
                    TeamMemberState::Active {
                        run_id: task["run_id"].as_str().map(str::to_string),
                    },
                );
            }
        }
        for task_id in waiting_task_ids
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if self.known_ambient_task_ids.contains(task_id) || live_teams.contains_key(task_id) {
                continue;
            }
            let last_run_id = self
                .live_teams
                .get(task_id)
                .and_then(TeamMemberState::run_id_clone);
            live_teams.insert(
                task_id.to_string(),
                TeamMemberState::Resting { last_run_id },
            );
        }
        self.team_seen |= !live_teams.is_empty();
        for (task_id, state) in &live_teams {
            self.results.started(task_id);
            if let TeamMemberState::Active {
                run_id: Some(run_id),
            } = state
            {
                self.members_by_run.insert(run_id.clone(), task_id.clone());
            }
        }
        let ended_runs = std::mem::replace(&mut self.live_teams, live_teams)
            .into_iter()
            .filter(|(task_id, _)| !self.live_teams.contains_key(task_id));
        for (task_id, state) in ended_runs {
            self.results.finished(&task_id);
            self.owed_follow_ups.insert(state.into_run_id());
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::process::Stdio;

    use serde_json::json;

    use super::*;
    use crate::providers::drivers::{
        ChildCollectConfig, ChildCollectOutcome, CollectedChildOutput, OneShotControlOptions,
        StreamingUsageTracker, collect_child_output_with_limits_and_control,
    };
    use crate::providers::{StdioControlSpec, StreamDialect};

    const EXPECT_ANSWER: &str = r#"
expect_answer() {
  IFS= read -r answer || exit 41
  case "$answer" in *"$1"*) ;; *) exit 42 ;; esac
}
"#;

    const TEAM_THEN_FOLLOW_UP_TURN: &str = r#"
IFS= read -r prompt
printf '%s\n' '{"type":"system","subtype":"init","session_id":"a2827bb3-6e1f-4665-a75f-7c82c9ad9cd2","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"w79bil0oq","run_id":"0mych9t36-121d3f3c","task_type":"local_workflow","start_time":1798776814722}]}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"독립 리뷰와 반박 검증 결과가 오면 합쳐서 결론을 낼게요.","session_id":"a2827bb3-6e1f-4665-a75f-7c82c9ad9cd2"}'
sleep 0.2
printf '%s\n' '{"type":"control_request","request_id":"74a5dcbe-0fa4-4f6c-a9a6-0b4017d287b2","request":{"subtype":"can_use_tool","tool_name":"Bash","display_name":"Bash","input":{"command":"grep -noE [-=]{15,} third_party_notices.rs","description":"Compare rule line lengths in constants and tests"},"tool_use_id":"toolu_01SytyuYY8V32c7soqMw781W","agent_id":"a89c0b5a71da9d8d4"}}'
expect_answer 74a5dcbe-0fa4-4f6c-a9a6-0b4017d287b2
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[]}'
sleep 0.2
printf '%s\n' '{"type":"system","subtype":"init","session_id":"a2827bb3-6e1f-4665-a75f-7c82c9ad9cd2","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"control_request","request_id":"1c8a88df-8100-42cb-ae40-569ea1a8e5b5","request":{"subtype":"can_use_tool","tool_name":"Bash","display_name":"Bash","input":{"command":"git status --short","description":"Check what each reviewer read and that the repo is unchanged"},"tool_use_id":"toolu_018zL4ELPgQE9WvTVuq4FVEp"}}'
expect_answer 1c8a88df-8100-42cb-ae40-569ea1a8e5b5
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"**세 파일에서 실제 버그를 찾지 못했어요.**","session_id":"a2827bb3-6e1f-4665-a75f-7c82c9ad9cd2"}'
while IFS= read -r ignored; do :; done
"#;

    const TEAM_STOPPED_WITHOUT_FOLLOW_UP_TURN: &str = r#"
IFS= read -r prompt
printf '%s\n' '{"type":"system","subtype":"init","session_id":"6d3ce7bc-9df0-46ed-ac39-028521ff5093","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"wlqrwhhdx","run_id":"0mych5kj9-738b66a3","task_type":"local_workflow","start_time":1798776617013}]}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"완료 알림이 오면 두 합을 한 줄로 알려드릴게요.","session_id":"6d3ce7bc-9df0-46ed-ac39-028521ff5093"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[]}'
while IFS= read -r ignored; do :; done
"#;

    const TWO_TEAMS_THEN_TWO_FOLLOW_UP_TURNS: &str = r#"
IFS= read -r prompt
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a679f7b8ed8632607","run_id":"0myck12ev-a415d5bb","task_type":"local_agent"},{"task_id":"ac0ae9225fcb66eac","run_id":"0myck12f4-34860bfe","task_type":"local_agent"}]}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"ac0ae9225fcb66eac","run_id":"0myck12f4-34860bfe","task_type":"local_agent"}]}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[]}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"waiting"}'
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"","origin":{"kind":"task-notification","producer":"session-task","runId":"0myck12ev-a415d5bb"}}'
sleep 0.2
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"control_request","request_id":"second-turn","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"git status --short"},"tool_use_id":"toolu_fu1"}}'
expect_answer second-turn
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"final","origin":{"kind":"task-notification","producer":"session-task","runId":"0myck12f4-34860bfe"}}'
while IFS= read -r ignored; do :; done
"#;

    const AGENT_RESTS_AND_WAKES: &str = r#"
IFS= read -r prompt
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a0bc9b2a82a09a067","run_id":"0myck34yf-f52f9f97","task_type":"local_agent"}]}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"waiting"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b9mtg0y9y","run_id":"0myck3580-7358ebbc","task_type":"local_bash","parent_task_id":"a0bc9b2a82a09a067"}],"waiting_task_ids":["a0bc9b2a82a09a067"]}'
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"final","origin":{"kind":"task-notification","producer":"session-task","runId":"0myck34yf-f52f9f97"}}'
sleep 0.2
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[],"waiting_task_ids":["a0bc9b2a82a09a067"]}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a0bc9b2a82a09a067","run_id":"0myck37k4-c8451f0e","task_type":"local_agent"}]}'
printf '%s\n' '{"type":"control_request","request_id":"woken-agent","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"git status --short"},"tool_use_id":"toolu_r1","agent_id":"a0bc9b2a82a09a067"}}'
expect_answer woken-agent
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[]}'
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"final after waking","origin":{"kind":"task-notification","producer":"session-task","runId":"0myck37k4-c8451f0e"}}'
while IFS= read -r ignored; do :; done
"#;

    const RESUMED_AFTER_TEAM_WAS_KILLED: &str = r#"
IFS= read -r prompt
printf '%s\n' '{"type":"system","subtype":"task_notification","status":"stopped","reason":"unfinished_at_resume"}'
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"num_turns":0,"result":"","origin":{"kind":"task-notification"}}'
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
sleep 0.2
printf '%s\n' '{"type":"control_request","request_id":"resumed-turn","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"git status --short"},"tool_use_id":"toolu_k1"}}'
expect_answer resumed-turn
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"num_turns":1,"result":"resumed answer"}'
while IFS= read -r ignored; do :; done
"#;

    async fn run_fake_claude(script: &str) -> CollectedChildOutput {
        run_fake_claude_with_idle_limit(script, None).await
    }

    async fn run_fake_claude_with_idle_limit(
        script: &str,
        idle_team_timeout: Option<Duration>,
    ) -> CollectedChildOutput {
        let mut child = tokio::process::Command::new("/bin/sh")
            .args(["-c", &[EXPECT_ANSWER, script].concat()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn fake claude");
        let control = StdioControlSpec {
            app_server: None,
            initial_user_message: r#"{"type":"user"}"#.to_string(),
        };
        let outcome = collect_child_output_with_limits_and_control(
            &mut child,
            ChildCollectConfig {
                child_pgid: None,
                reap_grace: Duration::from_millis(100),
                stdout_cap: 64 * 1024,
                stderr_cap: 64 * 1024,
                heartbeat_interval: Duration::from_millis(200),
                startup_timeout: None,
                inactivity_timeout: Some(Duration::from_secs(30)),
                idle_team_timeout,
            },
            StreamingUsageTracker::new(StreamDialect::ClaudeStreamJson, None),
            OneShotControlOptions {
                evidence_sink: None,
                interactive_control: Some(&control),
                tool_approval: None,
                live_progress: None,
                subagent_control: None,
                cli_process_tracker: None,
            },
            None,
            |_| {},
        )
        .await
        .expect("fake claude must not reach the inactivity timeout");
        match outcome {
            ChildCollectOutcome::Completed(output) => output,
            ChildCollectOutcome::Cancelled { .. } => panic!("nothing cancels this turn"),
        }
    }

    #[tokio::test]
    async fn idle_only_subagent_with_endless_bash_flushes_early_and_keeps_turn_alive() {
        use crate::cli_turn_types::CliTurnError;
        use crate::providers::drivers::{
            CliProcessRecorder, CliProcessTrackFuture, CliProcessTracker, TrackedCliProcessGuard,
        };
        use std::sync::{Arc, Mutex};

        struct CaptureFlushRecorder {
            flushed: Arc<Mutex<Vec<String>>>,
        }
        struct NoopGuard;
        impl TrackedCliProcessGuard for NoopGuard {
            fn clear_if_gone(self: Box<Self>) -> CliProcessTrackFuture<bool> {
                Box::pin(async { true })
            }
        }
        impl CliProcessRecorder for CaptureFlushRecorder {
            fn record_spawned(
                &self,
                _child_pid: u32,
            ) -> CliProcessTrackFuture<Result<Box<dyn TrackedCliProcessGuard>, CliTurnError>>
            {
                Box::pin(async { Ok(Box::new(NoopGuard) as Box<dyn TrackedCliProcessGuard>) })
            }
            fn keep_unfinished_answer(&self, answer: String) -> CliProcessTrackFuture<()> {
                let flushed = Arc::clone(&self.flushed);
                Box::pin(async move {
                    flushed.lock().expect("lock flushed").push(answer);
                })
            }
        }

        const IDLE_WITH_CHATTY_BASH_THEN_WAKE: &str = r#"
IFS= read -r prompt
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a-idle","run_id":"r-idle","task_type":"local_agent"}]}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"leader answer ready"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"b-loop","run_id":"r-bash","task_type":"local_bash","parent_task_id":"a-idle"}],"waiting_task_ids":["a-idle"]}'
i=0
while [ "$i" -lt 8 ]; do
  printf '%s\n' '{"type":"system","subtype":"task_progress","task_id":"b-loop","task_type":"local_bash"}'
  sleep 0.05
  i=$((i + 1))
done
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a-idle","run_id":"r-wake","task_type":"local_agent"}]}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[]}'
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"final after waking","origin":{"kind":"task-notification","runId":"r-wake"}}'
"#;
        const ACTIVE_TEAM_PASSES_IDLE_WINDOW: &str = r#"
IFS= read -r prompt
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a-work","run_id":"r-work","task_type":"local_agent"}]}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"waiting for active worker"}'
sleep 0.35
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[]}'
printf '%s\n' '{"type":"system","subtype":"init","claude_code_version":"2.1.358"}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"active worker finished","origin":{"kind":"task-notification","runId":"r-work"}}'
while IFS= read -r ignored; do :; done
"#;

        let mut child = tokio::process::Command::new("/bin/sh")
            .args(["-c", IDLE_WITH_CHATTY_BASH_THEN_WAKE])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn idle fake claude");
        let control = StdioControlSpec {
            app_server: None,
            initial_user_message: r#"{"type":"user"}"#.to_string(),
        };
        let flushed = Arc::new(Mutex::new(Vec::new()));
        let proc_tracker = CliProcessTracker::new(Arc::new(CaptureFlushRecorder {
            flushed: Arc::clone(&flushed),
        }));
        let answer_sink = proc_tracker.shared_answer_sink();
        let mut tracker = StreamingUsageTracker::new(StreamDialect::ClaudeStreamJson, None);
        tracker.answer_sink = Some(Arc::clone(&answer_sink));
        let outcome = collect_child_output_with_limits_and_control(
            &mut child,
            ChildCollectConfig {
                child_pgid: None,
                reap_grace: Duration::from_millis(100),
                stdout_cap: 64 * 1024,
                stderr_cap: 64 * 1024,
                heartbeat_interval: Duration::from_millis(50),
                startup_timeout: None,
                inactivity_timeout: Some(Duration::from_secs(30)),
                idle_team_timeout: Some(Duration::from_millis(150)),
            },
            tracker,
            OneShotControlOptions {
                evidence_sink: None,
                interactive_control: Some(&control),
                tool_approval: None,
                live_progress: None,
                subagent_control: None,
                cli_process_tracker: Some(proc_tracker),
            },
            None,
            |_| {},
        )
        .await
        .expect("idle team must stay alive and complete after waking");
        let output = match outcome {
            ChildCollectOutcome::Completed(output) => output,
            ChildCollectOutcome::Cancelled { .. } => panic!("nothing cancels this turn"),
        };
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            output.claude_terminal.expect("final answer")["result"],
            "final after waking"
        );
        assert_eq!(
            flushed.lock().expect("lock flushed").as_slice(),
            &["leader answer ready".to_string()],
            "leader answer must flush once during chatty idle bash before wake-up"
        );

        let active_out = run_fake_claude_with_idle_limit(
            ACTIVE_TEAM_PASSES_IDLE_WINDOW,
            Some(Duration::from_millis(150)),
        )
        .await;
        assert_eq!(active_out.status.code(), Some(0));
        assert_eq!(
            active_out.claude_terminal.expect("final answer")["result"],
            "active worker finished"
        );
    }

    #[tokio::test]
    async fn stdin_outlives_a_team_and_its_follow_up_turn_but_not_a_stopped_team() {
        let (followed_up, stopped, two_teams, woken, resumed) = tokio::join!(
            run_fake_claude(TEAM_THEN_FOLLOW_UP_TURN),
            run_fake_claude(TEAM_STOPPED_WITHOUT_FOLLOW_UP_TURN),
            run_fake_claude(TWO_TEAMS_THEN_TWO_FOLLOW_UP_TURNS),
            run_fake_claude(AGENT_RESTS_AND_WAKES),
            run_fake_claude(RESUMED_AFTER_TEAM_WAS_KILLED),
        );
        let missing = TeamResults::Missing(UsagePrecision::Approximate);
        assert_eq!(stopped.team_results, missing);
        assert_eq!(followed_up.team_results, TeamResults::Collected);
        for (case, output, final_answer) in [
            ("two teams", two_teams, "final"),
            ("woken agent", woken, "final after waking"),
            ("resumed turn", resumed, "resumed answer"),
        ] {
            assert_eq!(output.status.code(), Some(0), "{case}");
            assert_eq!(output.team_results, TeamResults::Collected, "{case}");
            assert_eq!(
                output.claude_terminal.expect("final answer")["result"],
                final_answer
            );
        }
        assert_eq!(followed_up.status.code(), Some(0));
        assert_eq!(
            followed_up.claude_terminal.expect("final answer")["result"],
            "**세 파일에서 실제 버그를 찾지 못했어요.**"
        );
        assert_eq!(stopped.status.code(), Some(0));
        let cut_newline = TEAM_THEN_FOLLOW_UP_TURN
            .replace("while IFS= read -r ignored; do :; done", "")
            .rsplit_once(r"printf '%s\n'")
            .map(|(before, last)| format!("{before}printf '%s'{last}"))
            .expect("last record");
        let cut_newline = run_fake_claude(&cut_newline).await;
        assert_eq!(cut_newline.status.code(), Some(0));
        assert_eq!(cut_newline.team_results, TeamResults::Collected);

        let mut hold = ClaudeTeamStdinHold::default();
        let team_ended_at = Instant::now();
        let tasks_changed = |tasks: Value| json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks});
        hold.observe(
            &tasks_changed(json!([{"task_id": "wlqrwhhdx", "task_type": "local_workflow"}])),
            team_ended_at,
        );
        hold.observe(&tasks_changed(json!([])), team_ended_at);
        hold.observe(
            &tasks_changed(json!([{"task_id": "b7f31c9e2", "task_type": "local_bash"}])),
            team_ended_at + Duration::from_secs(2),
        );
        assert_eq!(
            hold.release_at(),
            Some(team_ended_at + FOLLOW_UP_TURN_GRACE)
        );

        let mut hold = ClaudeTeamStdinHold::default();
        let started_at = Instant::now();
        let at = |seconds: f64| started_at + Duration::from_secs_f64(seconds);
        let first = json!({"task_id": "a6588975c5e5c6341", "run_id": "0mych78ir-6ef7a086", "task_type": "local_agent"});
        let second = json!({"task_id": "acb520c3715a680d2", "run_id": "0mych796g-f732041f", "task_type": "local_agent"});
        let one_reply_for_two_agents = [
            (9.64, tasks_changed(json!([first, second]))),
            (11.12, json!({"type": "result"})),
            (21.91, tasks_changed(json!([second]))),
            (22.06, json!({"type": "system", "subtype": "init"})),
            (24.28, tasks_changed(json!([]))),
            (
                28.10,
                json!({"type": "result", "origin": {"runId": "0mych78ir-6ef7a086"}}),
            ),
            (30.10, tasks_changed(json!([]))),
        ];
        for (seconds, record) in one_reply_for_two_agents {
            hold.observe(&record, at(seconds));
            assert!(!hold.is_released(at(seconds)), "{seconds}");
        }
        assert!(hold.is_released(at(28.10) + FOLLOW_UP_TURN_GRACE));
        assert_eq!(hold.team_results(), TeamResults::Collected);

        let wakes_for_a_moment = [tasks_changed(json!([first])), tasks_changed(json!([]))];
        for record in wakes_for_a_moment {
            hold.observe(&record, at(40.0));
        }
        assert_eq!(hold.team_results(), TeamResults::Collected);

        let mut resting = ClaudeTeamStdinHold::default();
        let rests = json!({"type": "system", "subtype": "background_tasks_changed", "tasks": [], "waiting_task_ids": ["a6588975c5e5c6341"]});
        for record in [
            tasks_changed(json!([first])),
            json!({"type": "result"}),
            rests,
            json!({"type": "system", "subtype": "init"}),
        ] {
            resting.observe(&record, at(1.0));
            assert_eq!(resting.team_results(), missing);
        }
        let other_run = json!({"type": "result", "origin": {"runId": "another-run"}});
        resting.observe(&other_run, at(2.0));
        assert_eq!(resting.team_results(), missing);
        let its_run = json!({"type": "result", "origin": {"runId": "0mych78ir-6ef7a086"}});
        let woken_run = json!({"task_id": "a6588975c5e5c6341", "run_id": "0mych99zz-00000000", "task_type": "local_agent"});
        for record in [
            its_run,
            tasks_changed(json!([woken_run])),
            tasks_changed(json!([])),
        ] {
            resting.observe(&record, at(3.0));
            assert_eq!(resting.team_results(), TeamResults::Collected);
        }

        let third = json!({"task_id": "cancelled", "task_type": "local_agent"});
        let stopped = json!({"type": "system", "subtype": "task_notification", "task_id": "cancelled", "status": "stopped"});
        for records in [
            [
                tasks_changed(json!([third])),
                stopped.clone(),
                tasks_changed(json!([])),
            ],
            [
                tasks_changed(json!([third])),
                tasks_changed(json!([])),
                stopped,
            ],
        ] {
            hold.observe(&records[0], at(41.0));
            assert_eq!(hold.team_results(), missing);
            hold.observe(&records[1], at(42.0));
            hold.observe(&records[2], at(42.0));
            assert_eq!(hold.team_results(), TeamResults::Collected);
        }

        let leader_tool = |kind: &str, id_key: &str, block: &str| {
            let mut content = json!({"type": block});
            content[id_key] = json!("toolu_late");
            json!({"type": kind, "message": {"content": [content]}})
        };
        let mut hold = ClaudeTeamStdinHold::default();
        for record in [
            tasks_changed(json!([first])),
            json!({"type": "result"}),
            tasks_changed(json!([])),
            json!({"type": "system", "subtype": "init"}),
            json!({"type": "result", "origin": {"runId": "0mych78ir-6ef7a086"}}),
        ] {
            hold.observe(&record, at(49.0));
        }
        assert!(hold.is_released(at(49.0)));
        hold.observe(&json!({"type": "system", "subtype": "init"}), at(50.0));
        hold.observe(&leader_tool("assistant", "id", "tool_use"), at(51.0));
        hold.observe(&json!({"type": "result"}), at(52.0));
        assert!(!hold.is_released(at(90.0)));
        assert_eq!(hold.release_at(), None);
        hold.observe(&leader_tool("user", "tool_use_id", "tool_result"), at(91.0));
        assert!(!hold.is_released(at(93.9)));
        assert!(hold.is_released(at(91.0) + FOLLOW_UP_TURN_GRACE));

        let mut ambient_hold = ClaudeTeamStdinHold::default();
        let t0 = Instant::now();
        ambient_hold.observe(&json!({"type": "system", "subtype": "init"}), t0);
        ambient_hold.observe(
            &tasks_changed(json!([{"task_id": "amb1", "run_id": "r-amb", "task_type": "local_agent", "ambient": true}])),
            t0,
        );
        ambient_hold.observe(
            &json!({"type": "result", "subtype": "success", "result": "done"}),
            t0,
        );
        assert!(
            ambient_hold.is_released(t0),
            "ambient: true task must not be counted as a team member"
        );
        ambient_hold.observe(
            &json!({"type": "system", "subtype": "background_tasks_changed", "tasks": [], "waiting_task_ids": ["amb1"]}),
            t0,
        );
        assert!(
            ambient_hold.is_released(t0),
            "known ambient task must stay excluded even in waiting_task_ids"
        );
        ambient_hold.observe(
            &tasks_changed(
                json!([{"task_id": "amb1", "run_id": "r-amb-2", "task_type": "local_agent"}]),
            ),
            t0,
        );
        assert!(
            ambient_hold.is_released(t0),
            "known ambient task omitting ambient field must stay excluded"
        );
        assert!(IDLE_TEAM_ANSWER_FLUSH_DELAY <= Duration::from_secs(30));
    }
}
