use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    choice: String,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Choice {
    Left,
    Right,
    Wait,
    Stop,
}

pub(crate) fn parse_choice(raw: &str) -> Option<Choice> {
    if !raw.trim_start().starts_with('{') {
        return None;
    }
    match serde_json::from_str::<Answer>(raw).ok()?.choice.as_str() {
        "left" => Some(Choice::Left),
        "right" => Some(Choice::Right),
        "wait" => Some(Choice::Wait),
        "stop" => Some(Choice::Stop),
        _ => None,
    }
}
