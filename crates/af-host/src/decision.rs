//! `decision_out` — how a hook verdict reaches the host (design §8.2 "차단
//! 신호"; R12 r1 §3.3 rules 5–6).
//!
//! Rule 5: a judge error is *allow* on PreToolUse (#203). Post hooks always
//! exit 0 except a failed bind, which is exit 2 with the reason on stderr
//! (v1 `bind-host-worktree`; PostToolUse exit 2 is feedback, not a block),
//! and the tripwire's stop notice "the leader changed" (design §7.2·K-M6:
//! exit 2 = the stop notice, never a fact — `continue` records the fact).
//! Rule 6: no output ever rewrites the tool input (`updatedInput` 0, #327).

use crate::Host;
use crate::event::EventKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Block(String),
    /// The judge itself failed (an exception, a timeout).
    JudgeError,
    /// The bind hook could not record the binding.
    BindFailed(String),
    /// The tripwire saw the leader change outside the bound worktree.
    LeaderChanged(String),
    /// Allow, with context for the model of the bound owner session
    /// (Claude `additionalContext` on PostToolUse; design §8.3 R11 (1),
    /// v2.10.14: the render and the attempt token of the current attempt).
    Context(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookOutput {
    pub exit_code: u8,
    pub stdout: String,
    pub stderr: String,
}

const fn silent() -> HookOutput {
    HookOutput {
        exit_code: 0,
        stdout: String::new(),
        stderr: String::new(),
    }
}

fn reason_line(reason: &str) -> String {
    let mut line = reason.replace('\n', " ");
    line.push('\n');
    line
}

fn context_json(event_name: &str, text: &str) -> String {
    let mut line = serde_json::to_string(&serde_json::json!({
        "hookSpecificOutput": {"hookEventName": event_name, "additionalContext": text}
    }))
    .expect("serialises");
    line.push('\n');
    line
}

/// Codex and the OMP/Pi extension shim (design §32.x
/// `feat/1b-codex-omp-adapters`): a PreToolUse block is exit 2 + stderr; a
/// post event never exits 2 — Codex replaces the tool output the model sees
/// with the hook text on exit 2 (measured 0.165.0, the #467/#471 defect
/// shape) — so a failed bind and the tripwire notice go out as
/// `additionalContext`, which keeps the output and reaches the model.
fn json_channel(event: EventKind, verdict: &Verdict) -> HookOutput {
    let context = |name: &str, text: &str| HookOutput {
        exit_code: 0,
        stdout: context_json(name, text),
        stderr: String::new(),
    };
    match (event, verdict) {
        (EventKind::PreTool, Verdict::Block(reason)) => HookOutput {
            exit_code: 2,
            stdout: String::new(),
            stderr: reason_line(reason),
        },
        (EventKind::PostTool, Verdict::Context(text)) => context("PostToolUse", text),
        (EventKind::SessionStart, Verdict::Context(text)) => context("SessionStart", text),
        (EventKind::PostTool, Verdict::BindFailed(reason) | Verdict::LeaderChanged(reason)) => {
            context("PostToolUse", &reason_line(reason))
        }
        _ => silent(),
    }
}

/// The process outcome a hook returns to `host` for `verdict` on `event`.
pub fn decision_out(host: Host, event: EventKind, verdict: &Verdict) -> HookOutput {
    match host {
        Host::Claude => {}
        Host::Codex | Host::Omp | Host::Pi => return json_channel(event, verdict),
        // generic registers no hooks; nothing it could return is a signal.
        Host::Generic => return silent(),
    }
    match (event, verdict) {
        (EventKind::PreTool, Verdict::Block(reason)) => HookOutput {
            exit_code: 2,
            stdout: String::new(),
            stderr: reason_line(reason),
        },
        (EventKind::PostTool, Verdict::Context(text)) => HookOutput {
            exit_code: 0,
            stdout: {
                let mut line = serde_json::to_string(&serde_json::json!({
                    "hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": text}
                }))
                .expect("serialises");
                line.push('\n');
                line
            },
            stderr: String::new(),
        },
        (EventKind::SessionStart, Verdict::Context(text)) => HookOutput {
            exit_code: 0,
            stdout: {
                let mut line = serde_json::to_string(&serde_json::json!({
                    "hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": text}
                }))
                .expect("serialises");
                line.push('\n');
                line
            },
            stderr: String::new(),
        },
        (
            EventKind::PostTool | EventKind::PostToolFailure,
            Verdict::BindFailed(reason) | Verdict::LeaderChanged(reason),
        ) => HookOutput {
            exit_code: 2,
            stdout: String::new(),
            stderr: reason_line(reason),
        },
        _ => silent(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENTS: [EventKind; 9] = [
        EventKind::PreTool,
        EventKind::PostTool,
        EventKind::PostToolFailure,
        EventKind::Stop,
        EventKind::SessionStart,
        EventKind::PreCompact,
        EventKind::PromptSubmit,
        EventKind::SubagentStart,
        EventKind::Unknown,
    ];

    fn verdicts() -> [Verdict; 5] {
        [
            Verdict::Allow,
            Verdict::Block("leader write\nblocked".to_owned()),
            Verdict::JudgeError,
            Verdict::BindFailed("no claim".to_owned()),
            Verdict::LeaderChanged("README.md".to_owned()),
        ]
    }

    #[test]
    fn the_tripwire_notice_is_exit_2_on_post_events_only() {
        for event in EVENTS {
            let out = decision_out(Host::Claude, event, &Verdict::LeaderChanged("x".to_owned()));
            let post = matches!(event, EventKind::PostTool | EventKind::PostToolFailure);
            assert_eq!(out.exit_code == 2, post, "{event:?}");
        }
    }

    #[test]
    fn judge_error_is_allow_and_only_pre_tool_blocks() {
        for event in EVENTS {
            let error = decision_out(Host::Claude, event, &Verdict::JudgeError);
            assert_eq!(error, silent(), "{event:?}");
        }
        let block = decision_out(
            Host::Claude,
            EventKind::PreTool,
            &Verdict::Block("a\nb".to_owned()),
        );
        assert_eq!(block.exit_code, 2);
        assert_eq!(block.stderr, "a b\n");
        for event in EVENTS
            .into_iter()
            .filter(|e| !matches!(e, EventKind::PreTool))
        {
            let out = decision_out(Host::Claude, event, &Verdict::Block("x".to_owned()));
            assert_eq!(out, silent(), "{event:?}");
        }
    }

    #[test]
    fn only_a_failed_bind_on_a_post_event_is_exit_2() {
        for event in EVENTS {
            let out = decision_out(Host::Claude, event, &Verdict::BindFailed("x".to_owned()));
            let post = matches!(event, EventKind::PostTool | EventKind::PostToolFailure);
            assert_eq!(out.exit_code == 2, post, "{event:?}");
        }
    }

    #[test]
    fn no_output_rewrites_tool_input() {
        for host in [Host::Claude, Host::Generic] {
            for event in EVENTS {
                for verdict in verdicts() {
                    let out = decision_out(host, event, &verdict);
                    assert!(!out.stdout.contains("updatedInput"));
                    assert!(out.stdout.is_empty(), "{host:?} {event:?} {verdict:?}");
                }
            }
        }
    }

    #[test]
    fn context_is_additional_context_on_post_tool_and_session_start_only() {
        let verdict = Verdict::Context("render\nAF_ATTEMPT_TOKEN=x".to_owned());
        let out = decision_out(Host::Claude, EventKind::PostTool, &verdict);
        assert_eq!(out.exit_code, 0);
        let value: serde_json::Value = serde_json::from_str(&out.stdout).expect("json");
        assert_eq!(value["hookSpecificOutput"]["hookEventName"], "PostToolUse");
        assert_eq!(
            value["hookSpecificOutput"]["additionalContext"],
            "render\nAF_ATTEMPT_TOKEN=x"
        );
        assert!(!out.stdout.contains("updatedInput"));
        // §33.10: SessionStart carries the same context under its own name.
        let start = decision_out(Host::Claude, EventKind::SessionStart, &verdict);
        let value: serde_json::Value = serde_json::from_str(&start.stdout).expect("json");
        assert_eq!(value["hookSpecificOutput"]["hookEventName"], "SessionStart");
        assert_eq!(start.exit_code, 0);
        for event in EVENTS
            .into_iter()
            .filter(|e| !matches!(e, EventKind::PostTool | EventKind::SessionStart))
        {
            assert_eq!(
                decision_out(Host::Claude, event, &verdict),
                silent(),
                "{event:?}"
            );
        }
        assert_eq!(
            decision_out(Host::Generic, EventKind::PostTool, &verdict),
            silent()
        );
    }

    #[test]
    fn json_channel_hosts_block_pre_tool_and_never_exit_2_after_a_tool() {
        for host in [Host::Codex, Host::Omp, Host::Pi] {
            for event in EVENTS {
                for verdict in verdicts() {
                    let out = decision_out(host, event, &verdict);
                    assert!(!out.stdout.contains("updatedInput"));
                    let blocks =
                        event == EventKind::PreTool && matches!(verdict, Verdict::Block(_));
                    assert_eq!(out.exit_code == 2, blocks, "{host:?} {event:?} {verdict:?}");
                }
            }
            let bind = decision_out(
                host,
                EventKind::PostTool,
                &Verdict::BindFailed("no\nclaim".into()),
            );
            let value: serde_json::Value = serde_json::from_str(&bind.stdout).expect("json");
            assert_eq!(
                value["hookSpecificOutput"]["additionalContext"],
                "no claim\n"
            );
            assert!(bind.stderr.is_empty());
        }
    }

    #[test]
    fn generic_never_signals() {
        for event in EVENTS {
            for verdict in verdicts() {
                assert_eq!(decision_out(Host::Generic, event, &verdict), silent());
            }
        }
    }
}
