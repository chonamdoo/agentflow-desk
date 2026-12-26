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
use crate::{ADAPTERS, Host, KNOWN_HOSTS};

/// Capability names (R12 r1 §3.4 plus the §8.2 rows 1a uses).
pub mod cap {
    pub const HOOK_EVENTS: &str = "hook_events";
    pub const POST_TOOL_FAILURE_EVENT: &str = "post_tool_failure_event";
    pub const SUBAGENT_START_EVENT: &str = "subagent_start_event";
    pub const LOCAL_REGISTRATION_FILE: &str = "local_registration_file";
    /// U2 (6): a tracked shared file may hold a portable registration
    /// (`install --registration shared`, design §32.x `feat/1b-multi` 1).
    pub const PORTABLE_REGISTRATION: &str = "portable_registration";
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
    /// Codex `additionalContext` arrives as a developer message (measured).
    DeveloperMessage,
    /// agy `injectSteps[].systemMessage` (design §8.3 agy delivery (5)).
    SystemMessage,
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
    /// The hosts with an adapter in this kit.
    pub adapters: Vec<Host>,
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
    /// What a post-tool event says about the result: `host_reported`
    /// (Claude: a success-only event plus a failure event), `payload`
    /// (OMP/Pi `details`/`is_error`), `unreported` (Codex: it fires on
    /// failures too and carries no exit code — a bind needs the lifecycle
    /// `continue_receipt:` line, #327); `null` = no hooks.
    pub post_tool_result: Option<&'static str>,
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

/// One host's declaration constants (R12 r1 §3.6 checklist).
struct Decl {
    provides: Vec<&'static str>,
    registration: Vec<Registration>,
    events: Events,
    block_signal: Option<&'static str>,
    session_id: Option<&'static str>,
    post_tool_result: Option<&'static str>,
    usage: Option<&'static str>,
    inject: InjectRender,
    delta: Vec<&'static str>,
}

fn extension_decl(file: &'static str) -> Decl {
    use cap::*;
    Decl {
        provides: vec![
            HOOK_EVENTS,
            LOCAL_REGISTRATION_FILE,
            SESSION_ID,
            POST_TOOL_OUTPUT,
        ],
        registration: vec![Registration {
            file,
            form: RegistrationForm::MachineLocal,
            // `[추정]`: the extension is discovered from the session cwd.
            scope: RegistrationScope::Cwd,
            local_only: false,
            exclude_needed: true,
            skill_links: Vec::new(),
        }],
        events: Events {
            registered: vec![EventKind::PreTool, EventKind::PostTool],
            declared: vec![EventKind::PreTool, EventKind::PostTool],
        },
        block_signal: Some("shim_block"),
        session_id: Some("payload"),
        post_tool_result: Some("payload"),
        // No captured transcript: usage is not guessed (§32.x).
        usage: None,
        inject: InjectRender {
            placement: Placement::StdoutPath,
            max_bytes: None,
            reinject_on: Vec::new(),
        },
        delta: vec!["render_reinject", "stop_notice", "usage_budget"],
    }
}

/// What the user still has to do before `host` runs hooks that were copied
/// into a new checkout; `None` when it runs them as they are.
pub fn copied_hooks_trust(host: Host) -> Option<&'static str> {
    match host {
        Host::Agy => Some(
            "agy loads workspace hooks only \
             once the folder is trusted in agy (unmeasured whether a new workspace path needs \
             its own trust); until then agy runs none of them there",
        ),
        Host::Codex => Some(
            "Codex trusts hooks per path: \
             review and trust them there (/hooks) before starting Codex in that workspace; \
             until then Codex runs none of them there",
        ),
        Host::Claude | Host::Omp | Host::Pi | Host::Generic => None,
    }
}

fn decl(host: Host) -> Decl {
    use cap::*;
    match host {
        Host::Claude => Decl {
            provides: vec![
                HOOK_EVENTS,
                POST_TOOL_FAILURE_EVENT,
                SUBAGENT_START_EVENT,
                LOCAL_REGISTRATION_FILE,
                PORTABLE_REGISTRATION,
                SESSION_ID,
                POST_TOOL_OUTPUT,
                TRANSCRIPT_USAGE,
                INJECT_RENDER_HOOK,
                HEADLESS,
                REVIEWER_ISOLATION,
            ],
            registration: vec![
                Registration {
                    file: ".claude/settings.local.json",
                    form: RegistrationForm::MachineLocal,
                    scope: RegistrationScope::RepoRoot,
                    local_only: true,
                    exclude_needed: false,
                    skill_links: Vec::new(),
                },
                // The opt-in portable form: `"$CLAUDE_PROJECT_DIR"/.agent-flow/bin/af`
                // entries in the tracked shared file (U2 (6)).
                Registration {
                    file: ".claude/settings.json",
                    form: RegistrationForm::Portable,
                    scope: RegistrationScope::RepoRoot,
                    local_only: false,
                    exclude_needed: false,
                    skill_links: Vec::new(),
                },
            ],
            events: Events {
                // install: the five 1a hooks on these three events plus 1b
                // `session-render` on SessionStart (§33.10) and
                // `session-compacting` on PreCompact (§33.11).
                registered: vec![
                    EventKind::PreTool,
                    EventKind::PostTool,
                    EventKind::PostToolFailure,
                    EventKind::Stop,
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
            block_signal: Some("exit_2_stderr"),
            session_id: Some("payload"),
            post_tool_result: Some("host_reported"),
            usage: Some("transcript"),
            inject: InjectRender {
                placement: Placement::UserMessage,
                // Measured 2026-10-29: a longer `additionalContext` becomes
                // a file preview (§33.13).
                max_bytes: Some(10_000),
                // 1b `session-render` on SessionStart (§33.2 (3)).
                reinject_on: vec!["compact", "resume"],
            },
            delta: Vec::new(),
        },
        // Measured 0.165.0 (§32.x `feat/1b-codex-omp-adapters`).
        Host::Codex => Decl {
            provides: vec![
                HOOK_EVENTS,
                SUBAGENT_START_EVENT,
                LOCAL_REGISTRATION_FILE,
                SESSION_ID,
                POST_TOOL_OUTPUT,
                TRANSCRIPT_USAGE,
                INJECT_RENDER_HOOK,
                HEADLESS,
                REVIEWER_ISOLATION,
            ],
            registration: vec![Registration {
                file: ".codex/hooks.json",
                form: RegistrationForm::MachineLocal,
                // The session checkout's root file (a worktree session does
                // not read the main checkout's), found from subdirectories.
                scope: RegistrationScope::Cwd,
                local_only: false,
                // Still discovered when excluded (measured).
                exclude_needed: true,
                skill_links: Vec::new(),
            }],
            events: Events {
                registered: vec![
                    EventKind::PreTool,
                    EventKind::PostTool,
                    EventKind::Stop,
                    EventKind::SessionStart,
                    EventKind::PreCompact,
                ],
                declared: vec![
                    EventKind::PreTool,
                    EventKind::PostTool,
                    EventKind::Stop,
                    EventKind::SessionStart,
                    EventKind::PreCompact,
                    EventKind::PromptSubmit,
                    EventKind::SubagentStart,
                ],
            },
            block_signal: Some("exit_2_stderr"),
            session_id: Some("payload"),
            post_tool_result: Some("unreported"),
            usage: Some("transcript"),
            inject: InjectRender {
                placement: Placement::DeveloperMessage,
                // Not measured (hooks/list reports `additionalContextLimit`
                // null); the hook bounds a render like Claude's.
                max_bytes: None,
                // `resume` measured (same session id); `compact` registered,
                // not measured.
                reinject_on: vec!["compact", "resume"],
            },
            delta: Vec::new(),
        },
        Host::Agy => Decl {
            provides: vec![
                HOOK_EVENTS,
                POST_TOOL_FAILURE_EVENT,
                LOCAL_REGISTRATION_FILE,
                SESSION_ID,
                HEADLESS,
            ],
            registration: vec![Registration {
                file: ".agents/hooks.json",
                form: RegistrationForm::MachineLocal,
                scope: RegistrationScope::Cwd,
                local_only: false,
                exclude_needed: true,
                skill_links: Vec::new(),
            }],
            events: Events {
                registered: vec![EventKind::PreTool],
                declared: vec![
                    EventKind::PreTool,
                    EventKind::PostTool,
                    EventKind::PostToolFailure,
                    EventKind::Stop,
                    EventKind::SessionStart,
                ],
            },
            block_signal: Some("json_decision_deny"),
            session_id: Some("payload"),
            post_tool_result: Some("host_reported"),
            usage: None,
            inject: InjectRender {
                placement: Placement::SystemMessage,
                max_bytes: None,
                reinject_on: Vec::new(),
            },
            delta: DEGRADED_DELTA
                .into_iter()
                .filter(|item| *item != "pre_block")
                .collect(),
        },
        Host::Omp => extension_decl(".omp/extensions/agent-flow-hooks.ts"),
        Host::Pi => extension_decl(".pi/extensions/agent-flow-hooks.ts"),
        Host::Generic => Decl {
            provides: Vec::new(),
            registration: Vec::new(),
            events: Events {
                registered: Vec::new(),
                declared: Vec::new(),
            },
            block_signal: None,
            session_id: None,
            post_tool_result: None,
            usage: None,
            inject: InjectRender {
                placement: Placement::StdoutPath,
                max_bytes: Some(2_048),
                reinject_on: Vec::new(),
            },
            delta: DEGRADED_DELTA.to_vec(),
        },
    }
}

/// The declaration of a host adapter; `None` for a host without one.
pub fn capabilities(host: Host) -> Option<Capabilities> {
    let vocab = vocabulary(host)?;
    let d = decl(host);
    Some(Capabilities {
        host,
        known_hosts: KNOWN_HOSTS.to_vec(),
        adapters: ADAPTERS.to_vec(),
        roles: roles(&d.provides),
        provides: d.provides,
        registration: d.registration,
        events: d.events,
        command_tools: vocab.command_tools.to_vec(),
        command_matcher: if host == Host::Agy {
            crate::agy::PRE_TOOL_MATCHER.to_owned()
        } else {
            vocab.command_tools.join("|")
        },
        write_tools: vocab.write_tools.to_vec(),
        edit_tools: vocab.edit_tools.to_vec(),
        read_tools: vocab.read_tools.to_vec(),
        block_signal: d.block_signal,
        session_id: d.session_id,
        post_tool_result: d.post_tool_result,
        usage: d.usage,
        inject_render: d.inject,
        degraded_delta: d.delta,
        provider_error_kinds: af_core::sort::btree_map(error_kinds(host).iter().copied()),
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
        for host in KNOWN_HOSTS {
            let caps = capabilities(host).unwrap();
            let vocab = vocabulary(host).unwrap();
            for event in &caps.events.declared {
                let promoted = host == Host::Agy && *event == EventKind::PostToolFailure;
                assert!(
                    promoted || vocab.events.iter().any(|(_, kind)| kind == event),
                    "{host:?} {event:?}"
                );
            }
            for event in &caps.events.registered {
                assert!(caps.events.declared.contains(event), "{host:?} {event:?}");
            }
        }
        let claude = capabilities(Host::Claude).unwrap();
        assert!(!claude.events.declared.contains(&EventKind::PromptSubmit));
    }

    #[test]
    fn agy_declares_what_it_registers_and_no_more() {
        let agy = capabilities(Host::Agy).unwrap();
        assert_eq!(agy.events.registered, vec![EventKind::PreTool]);
        assert_eq!(
            agy.provides,
            vec![
                cap::HOOK_EVENTS,
                cap::POST_TOOL_FAILURE_EVENT,
                cap::LOCAL_REGISTRATION_FILE,
                cap::SESSION_ID,
                cap::HEADLESS,
            ]
        );
        for missing in [
            cap::POST_TOOL_OUTPUT,
            cap::INJECT_RENDER_HOOK,
            cap::TRANSCRIPT_USAGE,
            cap::REVIEWER_ISOLATION,
            cap::SUBAGENT_START_EVENT,
            cap::PORTABLE_REGISTRATION,
        ] {
            assert!(!agy.provides.contains(&missing), "{missing}");
        }
        assert_eq!(agy.degraded_delta.len(), DEGRADED_DELTA.len() - 1);
        assert!(!agy.degraded_delta.contains(&"pre_block"));
        for item in [
            "binding",
            "stop_notice",
            "render_reinject",
            "r2",
            "skill_export",
        ] {
            assert!(agy.degraded_delta.contains(&item), "{item}");
        }
        assert!(agy.inject_render.reinject_on.is_empty());
        assert_eq!(agy.inject_render.max_bytes, None);
        assert_eq!(agy.usage, None);
        assert_eq!(agy.registration.len(), 1);
        assert_eq!(agy.registration[0].file, ".agents/hooks.json");
        assert!(agy.registration[0].exclude_needed && !agy.registration[0].local_only);
    }

    #[test]
    fn the_agy_matcher_is_the_exact_alternation_of_its_tool_names() {
        let agy = capabilities(Host::Agy).unwrap();
        let mut names: Vec<&str> = Vec::new();
        for list in [
            &agy.command_tools,
            &agy.write_tools,
            &agy.edit_tools,
            &agy.read_tools,
        ] {
            names.extend(list.iter().copied());
        }
        assert_eq!(agy.command_matcher, names.join("|"));
        assert_eq!(agy.command_tools, vec!["run_command"]);
    }

    #[test]
    fn only_agy_places_a_render_as_a_system_message() {
        for host in KNOWN_HOSTS {
            let placement = capabilities(host).unwrap().inject_render.placement;
            assert_eq!(placement == Placement::SystemMessage, host == Host::Agy);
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
        let codex = capabilities(Host::Codex).unwrap();
        assert!(codex.roles.session.available && codex.roles.worker.available);
        assert!(codex.roles.reviewer.available);
        let agy = capabilities(Host::Agy).unwrap();
        assert!(agy.roles.session.available);
        assert!(!agy.roles.worker.available, "no post_tool_output");
        assert!(!agy.roles.reviewer.available, "no isolation flags");
        for host in [Host::Omp, Host::Pi] {
            let ext = capabilities(host).unwrap();
            assert!(ext.roles.session.available && ext.roles.worker.available);
            assert!(
                !ext.roles.reviewer.available,
                "{host:?}: outside the reviewer pool"
            );
        }
    }
}
