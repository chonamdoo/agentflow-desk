pub enum BotRouting {
    ResponseTags,
    DeskMcpTools,
}

fn parse_subagent_plan(output: &str) -> Option<String> {
    Some(output.to_string())
}

pub fn planned_subagent_tasks(provider_id: &str, text: &str) -> Option<String> {
    let uses_mcp_routing = SupportedProvider::from_id(provider_id)
        .is_ok_and(|p| p.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools);
    if !uses_mcp_routing {
        let plan = parse_subagent_plan(text);
        return plan;
    }
    None
}

pub fn unrelated_plan_fn(plan: &str) -> &str {
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_tests_may_call_parser_directly() {
        assert!(parse_subagent_plan("ok").is_some());
    }
}
