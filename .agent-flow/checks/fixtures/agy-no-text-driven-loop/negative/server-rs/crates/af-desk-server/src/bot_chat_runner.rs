pub enum BotRouting {
    ResponseTags,
    DeskMcpTools,
}

fn parse_subagent_plan(output: &str) -> Option<String> {
    Some(output.to_string())
}

pub fn unguarded_call(text: &str) -> Option<String> {
    parse_subagent_plan(text)
}

pub fn flipped_guard(routing: BotRouting, text: &str) -> Option<String> {
    let uses_mcp_routing = routing == BotRouting::DeskMcpTools;
    if uses_mcp_routing {
        return parse_subagent_plan(text);
    }
    None
}

pub fn weakened_or_guard(routing: BotRouting, fallback: bool, text: &str) -> Option<String> {
    let uses_mcp_routing = routing == BotRouting::DeskMcpTools;
    if !uses_mcp_routing || fallback {
        return parse_subagent_plan(text);
    }
    None
}

pub fn mcp_fallback_to_tags(routing: BotRouting, has_mcp_call: bool, text: &str) -> Option<String> {
    let uses_mcp_routing = routing == BotRouting::DeskMcpTools;
    if !uses_mcp_routing {
        return parse_subagent_plan(text);
    }
    if !has_mcp_call {
        return parse_subagent_plan(text);
    }
    None
}

pub fn spoofed_flag(text: &str) -> Option<String> {
    let uses_mcp_routing = false;
    if !uses_mcp_routing {
        return parse_subagent_plan(text);
    }
    None
}

pub fn or_pattern_match_arm_block(routing: BotRouting, text: &str) -> Option<String> {
    match routing {
        BotRouting::DeskMcpTools | BotRouting::ResponseTags => {
            let res = parse_subagent_plan(text);
            res
        }
    }
}

pub fn or_pattern_match_arm_inline(routing: BotRouting, text: &str) -> Option<String> {
    match routing {
        BotRouting::DeskMcpTools | BotRouting::ResponseTags => parse_subagent_plan(text),
    }
}

pub fn negated_inline_response_tags(routing: BotRouting, text: &str) -> Option<String> {
    if !(routing == BotRouting::ResponseTags) {
        return parse_subagent_plan(text);
    }
    None
}

pub fn negated_inline_desk_mcp(routing: BotRouting, text: &str) -> Option<String> {
    if !(routing != BotRouting::DeskMcpTools) {
        return parse_subagent_plan(text);
    }
    None
}

pub struct Runner;

impl Runner {
    pub fn first(&self, routing: BotRouting) -> bool {
        let uses_mcp_routing = routing == BotRouting::DeskMcpTools;
        uses_mcp_routing
    }

    pub fn second(&self, uses_mcp_routing: bool, text: &str) -> Option<String> {
        if !uses_mcp_routing {
            return parse_subagent_plan(text);
        }
        None
    }
}
