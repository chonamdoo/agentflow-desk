//! agy (Google Antigravity CLI) adapter constants and hook outputs (design
//! §8.1 agy build gate, §8.2 agy column, §8.3 agy delivery, §33.8 agy
//! column). Everything here is pure; the payload shapes are documented
//! examples and no agy behaviour is measured (§33.15).

use serde_json::{Map, Value, json};

pub const AGY_SPAWN_ENABLED: bool = false;

pub const REINJECT_ENABLED: bool = false;

pub const PRE_TOOL_HOOKS: [&str; 2] = ["guard-host-worktree", "guard-protected-branch"];

pub const PRE_TOOL_MATCHER: &str = "run_command|write_file|edit_file|read_file";

fn line(value: &Value) -> String {
    let mut text = serde_json::to_string(value).expect("serialises");
    text.push('\n');
    text
}

pub fn allow() -> String {
    line(&json!({"decision": "allow"}))
}

pub fn deny(reason: &str) -> String {
    line(&json!({"decision": "deny", "reason": reason}))
}

pub fn empty() -> String {
    line(&json!({}))
}

pub fn pre_invocation_output() -> String {
    empty()
}

pub fn fallback_output(hook: &str) -> String {
    if PRE_TOOL_HOOKS.contains(&hook) {
        allow()
    } else {
        empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct StopState {
    pub full_idle: Option<bool>,
    pub continuation_active: Option<bool>,
}

pub fn stop_state(payload: &Map<String, Value>) -> StopState {
    StopState {
        full_idle: payload.get("fullyIdle").and_then(Value::as_bool),
        continuation_active: payload.get("continuationActive").and_then(Value::as_bool),
    }
}

pub fn stop_output(notice: Option<&str>, state: StopState) -> String {
    match (notice, state.full_idle, state.continuation_active) {
        (Some(text), Some(true), Some(false)) => {
            line(&json!({"decision": "continue", "reason": text}))
        }
        _ => allow(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Value {
        assert!(text.ends_with('\n') && text.matches('\n').count() == 1);
        serde_json::from_str(text).expect("json")
    }

    #[test]
    fn the_spawn_gate_and_reinjection_are_off() {
        assert!(!std::hint::black_box(AGY_SPAWN_ENABLED));
        assert!(!std::hint::black_box(REINJECT_ENABLED));
    }

    #[test]
    fn decisions_carry_the_required_decision_field_and_nothing_else() {
        assert_eq!(parsed(&allow()), json!({"decision": "allow"}));
        assert_eq!(
            parsed(&deny("no\nwrite")),
            json!({"decision": "deny", "reason": "no\nwrite"})
        );
        assert_eq!(parsed(&empty()), json!({}));
    }

    #[test]
    fn the_fallback_answers_allow_for_pre_tool_hooks_and_empty_otherwise() {
        for hook in PRE_TOOL_HOOKS {
            assert_eq!(parsed(&fallback_output(hook)), json!({"decision": "allow"}));
        }
        for hook in ["bind-host-worktree", "stop-gate", "session-render", ""] {
            assert_eq!(parsed(&fallback_output(hook)), json!({}), "{hook}");
        }
    }

    #[test]
    fn a_notice_is_continued_once_only_when_idle_and_not_already_continuing() {
        let state = |idle, active| StopState {
            full_idle: idle,
            continuation_active: active,
        };
        assert_eq!(
            parsed(&stop_output(
                Some("one line"),
                state(Some(true), Some(false))
            )),
            json!({"decision": "continue", "reason": "one line"})
        );
        for blocked in [
            state(Some(false), Some(false)),
            state(Some(true), Some(true)),
            state(Some(false), Some(true)),
            state(None, Some(false)),
            state(Some(true), None),
            StopState::default(),
        ] {
            assert_eq!(
                parsed(&stop_output(Some("one line"), blocked)),
                json!({"decision": "allow"}),
                "{blocked:?}"
            );
        }
        assert_eq!(
            parsed(&stop_output(None, state(Some(true), Some(false)))),
            json!({"decision": "allow"})
        );
    }

    #[test]
    fn the_stop_state_reads_only_booleans() {
        let payload = |v: Value| stop_state(v.as_object().expect("object"));
        assert_eq!(
            payload(json!({"fullyIdle": true, "continuationActive": false})),
            StopState {
                full_idle: Some(true),
                continuation_active: Some(false)
            }
        );
        assert_eq!(
            payload(json!({"fullyIdle": "true", "continuationActive": 0})),
            StopState::default()
        );
    }

    #[test]
    fn pre_invocation_never_injects() {
        assert_eq!(parsed(&pre_invocation_output()), json!({}));
    }
}
