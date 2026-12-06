pub enum BotRouting {
    ResponseTags,
    DeskMcpTools,
}

fn parse_room_response(raw: &str) -> String {
    raw.to_string()
}

pub fn parse_routed_room_response(raw: &str) -> String {
    parse_room_response(raw)
}

pub fn flipped_room_guard(routing: BotRouting, raw_text: &str) -> String {
    let uses_mcp_routing = routing == BotRouting::DeskMcpTools;
    if uses_mcp_routing {
        parse_room_response(raw_text)
    } else {
        raw_text.to_string()
    }
}

pub fn narrowed_mcp_guard(routing: BotRouting, extra: bool, raw_text: &str) -> String {
    let uses_mcp_routing = routing == BotRouting::DeskMcpTools;
    if uses_mcp_routing && extra {
        raw_text.to_string()
    } else {
        parse_room_response(raw_text)
    }
}

pub fn negated_mcp_else_guard(routing: BotRouting, raw_text: &str) -> String {
    if !(routing == BotRouting::DeskMcpTools) {
        raw_text.to_string()
    } else {
        parse_room_response(raw_text)
    }
}
