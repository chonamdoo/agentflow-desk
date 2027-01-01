#![deny(unused_variables)]

use std::collections::BTreeSet;

use af_protocol::ProviderAccountCapabilities;
use af_protocol::session_todos::TodoTrackingCapability;

use super::{
    BotRouting, Capabilities, CliMemory, InstructionPolicy, McpSseSupport, ModelPolicy,
    ProviderDescriptor, QuotaRefreshPolicy, SkillSpec, SkillTransport, SupportedProvider,
    VisualDecisionSupport,
};

pub fn closed_capabilities(provider: SupportedProvider) -> Vec<&'static str> {
    let ProviderDescriptor {
        models,
        instructions,
        skills,
        capabilities,
        quota_refresh,
        cli_sync,
        config_root,
        id: _,
        aliases: _,
        binary_name: _,
        display_name: _,
        setup: _,
        limit_scope: _,
        min_usage_interval_secs: _,
        login_store: _,
        login_dir_rule: _,
        account_env: _,
        turn: _,
        af_worker: _,
        isolation_args: _,
        unrecorded_worker: _,
        cli_update: _,
        team: _,
        hooks: _,
    } = *provider.descriptor();
    let ModelPolicy {
        reasoning_effort,
        visual_decision,
        boxing_decision: _,
        refresh: _,
        strict_live_effort_validation: _,
    } = models;
    let InstructionPolicy {
        reports_compaction,
        channel: _,
        handoff_on_resume: _,
        session_self_read_root_files: _,
        bot_self_read_root_files: _,
    } = instructions;
    let SkillSpec {
        user_dir,
        project_dir,
        subagent_dir,
        extra_user_dirs: _,
        user_command_dirs: _,
        project_command_dirs: _,
        subagent_format: _,
        override_store: _,
    } = skills;
    let Capabilities {
        room_routing,
        auto_fallback,
        af_coding_delegation,
        text_only_one_shot,
        supports_session_continuation,
        live_todo_stream,
        live_subagent_stream,
        live_tool_approval,
        interactive_question,
        subagents,
        fork_handoff,
        images,
        plan_mode,
        subagent_stop,
        history_hide,
        hooks,
        skill_switches,
        mcp_sse,
        forbids_supervised_mutating_mcp,
        config_dir_override,
        cli_memory,
        auto_edit_tool_approval,
        bot_routing: _,
        auto_fallback_priority: _,
        supports_isolated_bot_resume: _,
        read_only: _,
        usage_mode: _,
        usage_tokens: _,
        display_only_text: _,
    } = capabilities;
    let ProviderAccountCapabilities {
        official_login,
        identity_verification,
        isolated_multi_profile,
        individual_logout,
        concurrent_multi_account,
        per_account_usage_source,
        latest_version_check,
        opt_in_auto_update: _,
    } = provider.account_capabilities();
    let TodoTrackingCapability {
        scoped_mcp,
        native_availability: _,
        capture_kind: _,
        can_disable_native: _,
    } = provider.todo_tracking_capability();
    [
        ("room_routing", room_routing == BotRouting::DeskMcpTools),
        ("auto_fallback", auto_fallback),
        ("af_coding_delegation", af_coding_delegation),
        ("text_only_one_shot", text_only_one_shot),
        ("display_text", capabilities.supports_display_text(true)),
        (
            "supports_session_continuation",
            supports_session_continuation,
        ),
        ("live_todo_stream", live_todo_stream.is_supported()),
        ("live_subagent_stream", live_subagent_stream.is_supported()),
        ("live_tool_approval", live_tool_approval),
        ("auto_edit_tool_approval", auto_edit_tool_approval),
        ("interactive_question", interactive_question),
        ("subagents", subagents),
        ("fork_handoff", fork_handoff),
        ("images", images),
        ("plan_mode", plan_mode),
        ("subagent_stop", subagent_stop),
        ("history_hide", history_hide),
        ("hooks", hooks),
        ("skill_switches", skill_switches),
        ("mcp_sse", mcp_sse != McpSseSupport::Unsupported),
        (
            "forbids_supervised_mutating_mcp",
            !forbids_supervised_mutating_mcp,
        ),
        ("config_dir_override", config_dir_override),
        ("cli_memory", !matches!(cli_memory, CliMemory::Unknown)),
        ("official_login", official_login),
        ("identity_verification", identity_verification),
        ("isolated_multi_profile", isolated_multi_profile),
        ("individual_logout", individual_logout),
        ("concurrent_multi_account", concurrent_multi_account),
        ("per_account_usage_source", per_account_usage_source),
        ("latest_version_check", latest_version_check),
        ("reasoning_effort", reasoning_effort),
        (
            "visual_decision",
            visual_decision == VisualDecisionSupport::EveryModel,
        ),
        (
            "quota_refresh",
            quota_refresh != QuotaRefreshPolicy::NotTracked,
        ),
        ("reports_compaction", reports_compaction),
        ("cli_sync", cli_sync.is_some()),
        ("config_root", config_root.is_some()),
        ("skills.user_dir", user_dir.is_some()),
        ("skills.project_dir", project_dir.is_some()),
        ("skills.subagent_dir", subagent_dir.is_some()),
        (
            "skill_transport",
            provider.skill_transport() != SkillTransport::Host,
        ),
        (
            "session_work_tools_mcp",
            provider.supports_session_work_tools_mcp(),
        ),
        ("todo_scoped_mcp", scoped_mcp),
    ]
    .into_iter()
    .filter(|(_, open)| !open)
    .map(|(capability, _)| capability)
    .collect()
}

const GAP_LIST_GUIDE: &str = "tools/provider-capability-gaps.txt (ADR-0013 §2.9)";

fn is_issue_number(field: &str) -> bool {
    field.strip_prefix('#').is_some_and(|number| {
        number.starts_with(|first: char| ('1'..='9').contains(&first))
            && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

pub fn capability_gap_problems(list: &str) -> Vec<String> {
    let closed: BTreeSet<(&str, &str)> = SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| {
            closed_capabilities(provider)
                .into_iter()
                .map(move |capability| (provider.id(), capability))
        })
        .collect();
    let mut listed = BTreeSet::new();
    let mut problems = Vec::new();
    if !list.is_empty() && !list.ends_with('\n') {
        problems.push("the last line has no line break".to_string());
    }
    for line in list.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [provider, capability, issue] = fields[..] else {
            problems.push(format!("not `<provider> <capability> #<issue>`: {line}"));
            continue;
        };
        if !is_issue_number(issue) {
            problems.push(format!("not an issue number: {line}"));
        }
        if !listed.insert((provider, capability)) {
            problems.push(format!("{provider} {capability} is listed twice"));
        }
    }
    problems.extend(closed.difference(&listed).map(|(provider, capability)| {
        format!(
            "{provider} {capability} is closed without an issue number; add a line to {GAP_LIST_GUIDE}"
        )
    }));
    problems.extend(listed.difference(&closed).map(|(provider, capability)| {
        format!("{provider} {capability} is not closed; remove its line from {GAP_LIST_GUIDE}")
    }));
    problems
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "synthetic-provider"))]
    #[test]
    fn every_closed_capability_of_every_registered_provider_names_an_issue() {
        use super::{GAP_LIST_GUIDE, capability_gap_problems};

        let gaps = include_str!("../../../../../tools/provider-capability-gaps.txt");
        assert_eq!(capability_gap_problems(gaps), Vec::<String>::new());

        let format = "not `<provider> <capability> #<issue>`: ";
        let no_line_break = format!("{gaps}claude images #1");
        for (list, problem) in [
            (format!("{gaps}\n"), format.to_string()),
            (
                format!("{gaps}claude images\n"),
                format!("{format}claude images"),
            ),
            (
                format!("{gaps}claude images #0\n"),
                "not an issue number: claude images #0".to_string(),
            ),
            (
                format!("{no_line_break}\n{no_line_break}\n"),
                "claude images is listed twice".to_string(),
            ),
            (
                format!("{no_line_break}\n"),
                format!("claude images is not closed; remove its line from {GAP_LIST_GUIDE}"),
            ),
            (no_line_break, "the last line has no line break".to_string()),
        ] {
            let found = capability_gap_problems(&list);
            assert!(found.contains(&problem), "{problem}: {found:#?}");
        }
    }
}
