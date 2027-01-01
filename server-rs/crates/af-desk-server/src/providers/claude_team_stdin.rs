use std::collections::HashSet;
use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use super::claude::is_claude_terminal_record;

const FOLLOW_UP_TURN_GRACE: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct ClaudeTeamStdinHold {
    live_teams: HashSet<String>,
    team_seen: bool,
    turn_open: bool,
    follow_up_owed: bool,
    release_at: Option<Instant>,
}

impl ClaudeTeamStdinHold {
    pub(super) fn observe(&mut self, record: &Value, now: Instant) {
        if is_claude_terminal_record(record) {
            self.turn_open = false;
        } else if record["type"] != "system" {
            return;
        } else if record["subtype"] == "init" {
            self.turn_open = true;
            self.follow_up_owed = false;
        } else if record["subtype"] == "background_tasks_changed"
            && let Some(tasks) = record["tasks"].as_array()
        {
            self.replace_live_teams(tasks);
        } else {
            return;
        }
        let waits_for_follow_up =
            self.follow_up_owed && self.live_teams.is_empty() && !self.turn_open;
        self.release_at = waits_for_follow_up.then(|| {
            self.release_at
                .unwrap_or_else(|| now + FOLLOW_UP_TURN_GRACE)
        });
    }

    pub(super) fn release_at(&self) -> Option<Instant> {
        self.release_at
    }

    pub(super) fn is_released(&self, now: Instant) -> bool {
        if !self.team_seen {
            return true;
        }
        self.live_teams.is_empty() && !self.turn_open && self.release_at.is_none_or(|at| now >= at)
    }

    fn replace_live_teams(&mut self, tasks: &[Value]) {
        let live_teams: HashSet<String> = tasks
            .iter()
            .filter(|task| {
                matches!(
                    task["task_type"].as_str(),
                    Some("local_workflow" | "local_agent")
                )
            })
            .filter_map(|task| task["task_id"].as_str().map(str::to_string))
            .collect();
        self.follow_up_owed |= !self.live_teams.is_subset(&live_teams);
        self.team_seen |= !live_teams.is_empty();
        self.live_teams = live_teams;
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
    use crate::providers::{ClaudeControlStdioSpec, StreamDialect};

    const TEAM_THEN_FOLLOW_UP_TURN: &str = r#"
expect_answer() {
  IFS= read -r answer || exit 41
  case "$answer" in *"$1"*) ;; *) exit 42 ;; esac
}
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

    async fn run_fake_claude(script: &str) -> CollectedChildOutput {
        let mut child = tokio::process::Command::new("/bin/sh")
            .args(["-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("spawn fake claude");
        let control = ClaudeControlStdioSpec {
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
    async fn stdin_outlives_a_team_and_its_follow_up_turn_but_not_a_stopped_team() {
        let (followed_up, stopped) = tokio::join!(
            run_fake_claude(TEAM_THEN_FOLLOW_UP_TURN),
            run_fake_claude(TEAM_STOPPED_WITHOUT_FOLLOW_UP_TURN),
        );
        assert_eq!(followed_up.status.code(), Some(0));
        assert_eq!(
            followed_up.claude_terminal.expect("final answer")["result"],
            "**세 파일에서 실제 버그를 찾지 못했어요.**"
        );
        assert_eq!(stopped.status.code(), Some(0));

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
    }
}
