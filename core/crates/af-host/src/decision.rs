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
    /// Feedback about the tool call that just happened or is about to, never
    /// a block (1b `comment-checker`, design §32.x `feat/1b-hooks-3`): Claude
    /// PostToolUse exit 2 + stderr, the JSON hosts `additionalContext`.
    Notice(String),
    /// Stop: keep the session going with this reason for the model (1b
    /// `stop-gate`): `{"decision": "block", "reason"}`, exit 0.
    StopBlock(String),
    /// Stop: let the session end and show the user one line
    /// (`{"systemMessage"}`, exit 0).
    StopNote(String),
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

/// The two Stop answers of Claude and Codex (Codex 0.165.0 measured: a block
/// continues the turn with the reason as a user message; a system message
/// ends it). Never exit 2.
fn stop_json(verdict: &Verdict) -> Option<HookOutput> {
    let body = match verdict {
        Verdict::StopBlock(reason) => serde_json::json!({"decision": "block", "reason": reason}),
        Verdict::StopNote(message) => serde_json::json!({"systemMessage": message}),
        _ => return None,
    };
    let mut line = serde_json::to_string(&body).expect("serialises");
    line.push('\n');
    Some(HookOutput {
        exit_code: 0,
        stdout: line,
        stderr: String::new(),
    })
}

fn notice_text(text: &str) -> String {
    let mut out = text.trim_end_matches('\n').to_owned();
    out.push('\n');
    out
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
        (EventKind::PreTool, Verdict::Notice(text)) => context("PreToolUse", &notice_text(text)),
        (EventKind::PostTool, Verdict::Notice(text)) => context("PostToolUse", &notice_text(text)),
        (EventKind::Stop, Verdict::StopBlock(_) | Verdict::StopNote(_)) => {
            stop_json(verdict).expect("a stop verdict")
        }
        (EventKind::PostTool, Verdict::BindFailed(reason) | Verdict::LeaderChanged(reason)) => {
            context("PostToolUse", &reason_line(reason))
        }
        _ => silent(),
    }
}

fn agy_channel(event: EventKind, verdict: &Verdict) -> HookOutput {
    let stdout = match (event, verdict) {
        (EventKind::PreTool, Verdict::Block(reason)) => crate::agy::deny(reason),
        (EventKind::PreTool | EventKind::Stop, _) => crate::agy::allow(),
        _ => crate::agy::empty(),
    };
    HookOutput {
        exit_code: 0,
        stdout,
        stderr: String::new(),
    }
}

/// The process outcome a hook returns to `host` for `verdict` on `event`.
pub fn decision_out(host: Host, event: EventKind, verdict: &Verdict) -> HookOutput {
    match host {
        Host::Claude => {}
        Host::Agy => return agy_channel(event, verdict),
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
        // 1b `prompt-context` (design §32.x `feat/1b-prompt-context`): Claude
        // only — the JSON hosts register no UserPromptSubmit hook.
        (EventKind::PromptSubmit, Verdict::Context(text)) => HookOutput {
            exit_code: 0,
            stdout: context_json("UserPromptSubmit", text),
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
        // PostToolUse exit 2 is feedback to the model; the edit stands (v1
        // comment-checker bytes, ledger #39).
        (EventKind::PostTool, Verdict::Notice(text)) => HookOutput {
            exit_code: 2,
            stdout: String::new(),
            stderr: notice_text(text),
        },
        (EventKind::Stop, Verdict::StopBlock(_) | Verdict::StopNote(_)) => {
            stop_json(verdict).expect("a stop verdict")
        }
        _ => silent(),
    }
}

pub fn fallback_output(host: Host, hook_name: &str) -> Option<String> {
    match host {
        Host::Agy => Some(crate::agy::fallback_output(hook_name)),
        Host::Claude | Host::Codex | Host::Omp | Host::Pi | Host::Generic => None,
    }
}

pub fn stop_output(host: Host, raw_payload: Option<&[u8]>, verdict: &Verdict) -> HookOutput {
    match host {
        Host::Agy => {
            let state = raw_payload
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
                .and_then(|value| value.as_object().map(crate::agy::stop_state))
                .unwrap_or_default();
            let notice = match verdict {
                Verdict::StopNote(text) => Some(text.as_str()),
                _ => None,
            };
            HookOutput {
                exit_code: 0,
                stdout: crate::agy::stop_output(notice, state),
                stderr: String::new(),
            }
        }
        Host::Claude | Host::Codex | Host::Omp | Host::Pi | Host::Generic => {
            decision_out(host, EventKind::Stop, verdict)
        }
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
    fn notices_never_block_and_stop_answers_are_json_on_every_host() {
        let notice = Verdict::Notice("comment-checker: x\n- a.py:1: y\n".to_owned());
        let claude = decision_out(Host::Claude, EventKind::PostTool, &notice);
        assert_eq!((claude.exit_code, claude.stdout.as_str()), (2, ""));
        assert_eq!(claude.stderr, "comment-checker: x\n- a.py:1: y\n");
        assert_eq!(
            decision_out(Host::Claude, EventKind::PreTool, &notice),
            silent()
        );
        for host in [Host::Codex, Host::Omp, Host::Pi] {
            for event in [EventKind::PreTool, EventKind::PostTool] {
                let out = decision_out(host, event, &notice);
                assert_eq!(out.exit_code, 0, "{host:?} {event:?}");
                assert!(out.stdout.contains("additionalContext"));
            }
        }
        for host in [Host::Claude, Host::Codex] {
            let block = decision_out(host, EventKind::Stop, &Verdict::StopBlock("r".to_owned()));
            assert_eq!(block.exit_code, 0);
            assert_eq!(block.stdout, "{\"decision\":\"block\",\"reason\":\"r\"}\n");
            let note = decision_out(host, EventKind::Stop, &Verdict::StopNote("m".to_owned()));
            assert_eq!(note.stdout, "{\"systemMessage\":\"m\"}\n");
            assert_eq!(
                decision_out(
                    host,
                    EventKind::PostTool,
                    &Verdict::StopBlock("r".to_owned())
                ),
                silent()
            );
        }
        assert_eq!(
            decision_out(
                Host::Generic,
                EventKind::Stop,
                &Verdict::StopBlock("r".to_owned())
            ),
            silent()
        );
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
    fn context_is_additional_context_on_post_tool_session_start_and_prompt_submit_only() {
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
        // §32.x feat/1b-prompt-context: UserPromptSubmit on Claude only.
        let prompt = decision_out(Host::Claude, EventKind::PromptSubmit, &verdict);
        let value: serde_json::Value = serde_json::from_str(&prompt.stdout).expect("json");
        assert_eq!(
            value["hookSpecificOutput"]["hookEventName"],
            "UserPromptSubmit"
        );
        assert_eq!(prompt.exit_code, 0);
        for host in [Host::Codex, Host::Omp, Host::Pi, Host::Generic] {
            assert_eq!(
                decision_out(host, EventKind::PromptSubmit, &verdict),
                silent()
            );
        }
        for event in EVENTS.into_iter().filter(|e| {
            !matches!(
                e,
                EventKind::PostTool | EventKind::SessionStart | EventKind::PromptSubmit
            )
        }) {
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
    fn agy_answers_decision_json_with_documented_fields_only() {
        let verdicts = || {
            let mut all = verdicts().to_vec();
            all.extend([
                Verdict::Context("c".to_owned()),
                Verdict::Notice("n".to_owned()),
                Verdict::StopBlock("b".to_owned()),
                Verdict::StopNote("s".to_owned()),
            ]);
            all
        };
        for event in EVENTS {
            for verdict in verdicts() {
                let out = decision_out(Host::Agy, event, &verdict);
                assert_eq!(out.exit_code, 0, "{event:?} {verdict:?}");
                assert!(out.stderr.is_empty());
                for forbidden in [
                    "updatedInput",
                    "overwrite",
                    "permissionOverrides",
                    "auto_approve",
                    "force_ask",
                    "injectSteps",
                ] {
                    assert!(!out.stdout.contains(forbidden), "{forbidden}");
                }
                let value: serde_json::Value = serde_json::from_str(&out.stdout).expect("json");
                let keys: Vec<&str> = value
                    .as_object()
                    .expect("object")
                    .keys()
                    .map(String::as_str)
                    .collect();
                let blocks = event == EventKind::PreTool && matches!(verdict, Verdict::Block(_));
                let expected: &[&str] = match event {
                    EventKind::PreTool | EventKind::Stop if blocks => &["decision", "reason"],
                    EventKind::PreTool | EventKind::Stop => &["decision"],
                    _ => &[],
                };
                assert_eq!(keys, expected, "{event:?} {verdict:?}");
                if !keys.is_empty() {
                    let decision = value["decision"].as_str().expect("decision");
                    assert_eq!(decision, if blocks { "deny" } else { "allow" });
                }
            }
        }
        let deny = decision_out(
            Host::Agy,
            EventKind::PreTool,
            &Verdict::Block("leader\nwrite".to_owned()),
        );
        assert_eq!(
            deny.stdout,
            "{\"decision\":\"deny\",\"reason\":\"leader\\nwrite\"}\n"
        );
        let allow = decision_out(Host::Agy, EventKind::PreTool, &Verdict::JudgeError);
        assert_eq!(allow.stdout, "{\"decision\":\"allow\"}\n");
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
