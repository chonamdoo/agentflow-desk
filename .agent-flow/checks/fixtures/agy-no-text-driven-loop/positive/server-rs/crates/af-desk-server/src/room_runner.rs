pub enum BotRouting {
    ResponseTags,
    DeskMcpTools,
}

fn parse_room_response(raw: &str) -> String {
    raw.to_string()
}

fn parse_routed_room_response(raw: &str) -> String {
    raw.to_string()
}

pub fn resolve_room_turn(provider_id: &str, raw_text: &str) -> String {
    let uses_mcp_routing = SupportedProvider::from_id(provider_id)
        .is_ok_and(|p| p.descriptor().capabilities.bot_routing == BotRouting::DeskMcpTools);
    if uses_mcp_routing {
        parse_routed_room_response(raw_text)
    } else {
        parse_room_response(raw_text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_tests_may_call_room_parser_directly() {
        assert_eq!(parse_room_response("ok"), "ok");
    }
}
