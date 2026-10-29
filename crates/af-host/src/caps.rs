//! Capability and registration declarations (design §3 Host adapter, §8.2;
//! R12 r1 §3.2 `register`, §3.4, §2.3 `degraded_delta`).
//!
//! A role (`session`/`worker`/`reviewer`) is available when its required
//! capabilities are provided; missing ones drop the host from that role
//! only. No role rejects a session host (#295 — there is no grade gate).
//! Grades (`registered/observed/measured`) are 1b.

use serde::Serialize;

use std::collections::BTreeMap;

use af_core::taxonomy::ProviderCategory;

use crate::collect::{error_kinds, response_start_events};
use crate::event::{EventKind, vocabulary};
use crate::input::{MAX_OUTPUT_LINES, MAX_PAYLOAD_BYTES, MAX_TRANSCRIPT_BYTES};
use crate::{ADAPTERS_1A, Host, KNOWN_HOSTS};

/// Capability names (R12 r1 §3.4 plus the §8.2 rows 1a uses).
pub mod cap {
    pub const HOOK_EVENTS: &str = "hook_events";
    pub const POST_TOOL_FAILURE_EVENT: &str = "post_tool_failure_event";
    pub const SUBAGENT_START_EVENT: &str = "subagent_start_event";
    pub const LOCAL_REGISTRATION_FILE: &str = "local_registration_file";
    pub const SESSION_ID: &str = "session_id";
    /// The PostToolUse payload carries the tool's stdout (its known-prefix
    /// lines) — what a binding is read from (§33.8 (1), #291).
    pub const POST_TOOL_OUTPUT: &str = "post_tool_output";
    pub const TRANSCRIPT_USAGE: &str = "transcript_usage";
    pub const INJECT_RENDER_HOOK: &str = "inject_render_hook";
    pub const HEADLESS: &str = "headless";
    pub const REVIEWER_ISOLATION: &str = "reviewer_isolation";
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationForm {
    MachineLocal,
    Portable,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RegistrationScope {
    RepoRoot,
    Cwd,
}

/// `register` declaration (U2): where the adapter writes its hooks.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    pub file: &'static str,
    pub form: RegistrationForm,
    /// `repo_root` for Claude is `[추정 → 1a probe]` (§8.2).
    pub scope: RegistrationScope,
    pub local_only: bool,
    pub exclude_needed: bool,
    pub skill_links: Vec<&'static str>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    SystemAppend,
    UserMessage,
    FooterAppend,
    StdoutPath,
}

/// `inject_render{placement, max_bytes, reinject_on}` (R14 K-S17).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct InjectRender {
    pub placement: Placement,
    /// `null` = not measured yet (Claude `additionalContext` limit is a 1a probe).
    pub max_bytes: Option<u64>,
    pub reinject_on: Vec<&'static str>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Role {
    pub required: Vec<&'static str>,
    pub optional: Vec<&'static str>,
    pub available: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Roles {
    pub session: Role,
    pub worker: Role,
    pub reviewer: Role,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub host: Host,
    pub known_hosts: Vec<Host>,
    pub adapters_1a: Vec<Host>,
    pub provides: Vec<&'static str>,
    pub roles: Roles,
    pub registration: Vec<Registration>,
    pub events: Events,
    pub command_tools: Vec<&'static str>,
    /// The exact alternation a hook matcher uses (#195).
    pub command_matcher: String,
    pub write_tools: Vec<&'static str>,
    pub edit_tools: Vec<&'static str>,
    pub read_tools: Vec<&'static str>,
    /// How a PreToolUse block reaches the host; `null` = no hooks.
    pub block_signal: Option<&'static str>,
    /// Where the session id comes from; `null` = none.
    pub session_id: Option<&'static str>,
    /// Where host-session usage is observed (`collect_usage`); `null` = never.
    pub usage: Option<&'static str>,
    pub inject_render: InjectRender,
    /// What a degraded host loses (R12 r1 §2.3), empty for a full adapter.
    pub degraded_delta: Vec<&'static str>,
    /// The adapter's host-value table for `provider.error.category` (§5 (iii)).
    pub provider_error_kinds: BTreeMap<&'static str, ProviderCategory>,
    /// `stream_event` kinds that mean a response started (§5 (iv)).
    pub response_start_events: Vec<&'static str>,
    pub limits: Limits,
}

/// The events of an adapter (§33.8 (3)): `registered` are the hooks the
/// installer really writes; `declared` are the ones `normalize` maps. A
/// declaration never stands for a registration (§33.1).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Events {
    pub registered: Vec<EventKind>,
    pub declared: Vec<EventKind>,
}

/// Input size limits of the adapter entry points (§8.2).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub payload_bytes: u64,
    pub transcript_bytes: u64,
    pub output_lines: usize,
}

fn role(required: &[&'static str], optional: &[&'static str], provides: &[&'static str]) -> Role {
    Role {
        required: required.to_vec(),
        optional: optional.to_vec(),
        available: required.iter().all(|c| provides.contains(c)),
    }
}

fn roles(provides: &[&'static str]) -> Roles {
    use cap::*;
    Roles {
        session: role(
            &[],
            &[
                HOOK_EVENTS,
                POST_TOOL_FAILURE_EVENT,
                LOCAL_REGISTRATION_FILE,
                SESSION_ID,
                TRANSCRIPT_USAGE,
                INJECT_RENDER_HOOK,
            ],
            provides,
        ),
        // 1a worker = the bound int-ws host session (§7.1); binding needs
        // hooks, the tool output and the session id (§33.8 (1)).
        worker: role(
            &[
                HOOK_EVENTS,
                LOCAL_REGISTRATION_FILE,
                POST_TOOL_OUTPUT,
                SESSION_ID,
            ],
            &[
                POST_TOOL_FAILURE_EVENT,
                TRANSCRIPT_USAGE,
                SUBAGENT_START_EVENT,
            ],
            provides,
        ),
        reviewer: role(&[HEADLESS, REVIEWER_ISOLATION], &[], provides),
    }
}

/// The `degraded_delta` of a host without hooks (R12 r1 §2.3 rows, R14
/// `skill_export`).
pub const DEGRADED_DELTA: [&str; 11] = [
    "pre_block",
    "tripwire",
    "spool",
    "binding",
    "takeover_exclusivity",
    "guidance",
    "render_reinject",
    "stop_notice",
    "usage_budget",
    "r2",
    "skill_export",
];

/// The declaration of a 1a adapter; `None` for hosts without one.
pub fn capabilities(host: Host) -> Option<Capabilities> {
    let vocab = vocabulary(host)?;
    let (provides, registration, events, block_signal, session_id, usage, inject, delta) =
        match host {
            Host::Claude => {
                use cap::*;
                (
                    vec![
                        HOOK_EVENTS,
                        POST_TOOL_FAILURE_EVENT,
                        SUBAGENT_START_EVENT,
                        LOCAL_REGISTRATION_FILE,
                        SESSION_ID,
                        POST_TOOL_OUTPUT,
                        TRANSCRIPT_USAGE,
                        INJECT_RENDER_HOOK,
                        HEADLESS,
                        REVIEWER_ISOLATION,
                    ],
                    vec![Registration {
                        file: ".claude/settings.local.json",
                        form: RegistrationForm::MachineLocal,
                        scope: RegistrationScope::RepoRoot,
                        local_only: true,
                        exclude_needed: false,
                        skill_links: Vec::new(),
                    }],
                    Events {
                        // install: the five 1a hooks on these three events
                        // plus 1b `session-render` on SessionStart (§33.10) and
                        // `session-compacting` on PreCompact (§33.11).
                        registered: vec![
                            EventKind::PreTool,
                            EventKind::PostTool,
                            EventKind::PostToolFailure,
                            EventKind::SessionStart,
                            EventKind::PreCompact,
                        ],
                        declared: vec![
                            EventKind::PreTool,
                            EventKind::PostTool,
                            EventKind::PostToolFailure,
                            EventKind::Stop,
                            EventKind::SessionStart,
                            EventKind::PreCompact,
                            EventKind::SubagentStart,
                        ],
                    },
                    Some("exit_2_stderr"),
                    Some("payload"),
                    Some("transcript"),
                    InjectRender {
                        placement: Placement::UserMessage,
                        // Measured 2026-10-29: a longer `additionalContext`
                        // becomes a file preview (§33.13).
                        max_bytes: Some(10_000),
                        // 1b `session-render` on SessionStart (§33.2 (3)).
                        reinject_on: vec!["compact", "resume"],
                    },
                    Vec::new(),
                )
            }
            _ => (
                Vec::new(),
                Vec::new(),
                Events {
                    registered: Vec::new(),
                    declared: Vec::new(),
                },
                None,
                None,
                None,
                InjectRender {
                    placement: Placement::StdoutPath,
                    max_bytes: Some(2_048),
                    reinject_on: Vec::new(),
                },
                DEGRADED_DELTA.to_vec(),
            ),
        };
    Some(Capabilities {
        host,
        known_hosts: KNOWN_HOSTS.to_vec(),
        adapters_1a: ADAPTERS_1A.to_vec(),
        roles: roles(&provides),
        provides,
        registration,
        events,
        command_tools: vocab.command_tools.to_vec(),
        command_matcher: vocab.command_tools.join("|"),
        write_tools: vocab.write_tools.to_vec(),
        edit_tools: vocab.edit_tools.to_vec(),
        read_tools: vocab.read_tools.to_vec(),
        block_signal,
        session_id,
        usage,
        inject_render: inject,
        degraded_delta: delta,
        provider_error_kinds: error_kinds(host).iter().copied().collect(),
        response_start_events: response_start_events(host).to_vec(),
        limits: Limits {
            payload_bytes: MAX_PAYLOAD_BYTES,
            transcript_bytes: MAX_TRANSCRIPT_BYTES,
            output_lines: MAX_OUTPUT_LINES,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_events_are_ones_the_adapter_maps() {
        let caps = capabilities(Host::Claude).unwrap();
        let vocab = vocabulary(Host::Claude).unwrap();
        for event in &caps.events.declared {
            assert!(
                vocab.events.iter().any(|(_, kind)| kind == event),
                "{event:?}"
            );
        }
        assert!(!caps.events.declared.contains(&EventKind::PromptSubmit));
        for event in &caps.events.registered {
            assert!(caps.events.declared.contains(event), "{event:?}");
        }
    }

    #[test]
    fn availability_follows_required_capabilities() {
        let claude = capabilities(Host::Claude).unwrap();
        assert!(claude.roles.session.available);
        assert!(claude.roles.worker.available);
        assert!(claude.roles.reviewer.available);
        let generic = capabilities(Host::Generic).unwrap();
        assert!(generic.roles.session.available);
        assert!(!generic.roles.worker.available);
        assert!(!generic.roles.reviewer.available);
        assert!(capabilities(Host::Codex).is_none());
    }
}
