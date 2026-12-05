pub enum BotRouting {
    ResponseTags,
    DeskMcpTools,
}

fn parse_subagent_plan(output: &str) -> Option<String> {
    Some(output.to_string())
}

pub fn planned_subagent_tasks(routing: BotRouting, text: &str) -> Option<String> {
    let uses_mcp_routing = matches!(routing, BotRouting::DeskMcpTools);
    let _ = uses_mcp_routing;
    let uses_mcp_routing = routing == BotRouting::DeskMcpTools;
    if !uses_mcp_routing {
        return parse_subagent_plan(text);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_tests_may_call_parser_directly() {
        assert!(parse_subagent_plan("ok").is_some());
    }
}
