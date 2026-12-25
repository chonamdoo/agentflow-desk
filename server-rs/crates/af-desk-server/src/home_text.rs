use chrono::NaiveDate;

pub const HOME_TURN_CONTEXT_MAX_BYTES: usize = 256;

pub fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn sanitize_name(raw: &str) -> String {
    raw.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn format_home_turn_context(
    utc_date: NaiveDate,
    project_names: &[String],
    fleet_counter: Option<&str>,
) -> String {
    let cleaned: Vec<String> = project_names
        .iter()
        .map(|raw| sanitize_name(raw))
        .filter(|name| !name.is_empty())
        .collect();
    let head = format!(
        "[Turn Context]\nCurrent UTC date: {}.\nRegistered projects: {}",
        utc_date.format("%Y-%m-%d"),
        cleaned.len()
    );
    let tail = ". Use get_project_brief for details.";
    let counter = fleet_counter
        .map(sanitize_name)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let room = HOME_TURN_CONTEXT_MAX_BYTES.saturating_sub(head.len() + tail.len() + 1);
            format!("\n{}", truncate_utf8(&line, room))
        })
        .unwrap_or_default();
    let budget = HOME_TURN_CONTEXT_MAX_BYTES - counter.len();
    let mut names = String::new();
    let mut listed = 0usize;
    for name in &cleaned {
        let sep = if listed == 0 { " (" } else { ", " };
        let more = cleaned.len() - listed - 1;
        let reserve = if more > 0 { ", …)".len() } else { ")".len() };
        if head.len() + names.len() + sep.len() + name.len() + reserve + tail.len() > budget {
            break;
        }
        names.push_str(sep);
        names.push_str(name);
        listed += 1;
    }
    if listed > 0 {
        names.push_str(if listed < cleaned.len() {
            ", …)"
        } else {
            ")"
        });
    }
    let full = format!("{head}{names}{tail}");
    format!("{}{counter}", truncate_utf8(&full, budget))
}
