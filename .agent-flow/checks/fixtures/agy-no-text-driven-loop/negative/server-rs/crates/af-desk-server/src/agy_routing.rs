use crate::bot_chat_runner::{
    parse_subagent_plan as parse_plan, parse_subagent_plan as parse_plan_alt,
};

pub fn route_from_agy_text(text: &str) -> Option<String> {
    let _ = parse_plan_alt(text);
    parse_plan(text)
}
