pub(crate) const DIRECTION_SECTION: &str = "\n\n### 새 체인 방향\n\n";

fn fit_summary_section(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    const GAP: &str = "...[truncated]...";
    if limit <= GAP.len() {
        return GAP[..limit].to_owned();
    }
    let available = limit - GAP.len();
    let head = &text[..text.floor_char_boundary(available / 4)];
    let tail = &text[text.ceil_char_boundary(text.len() - (available - head.len()))..];
    let tail = match tail.find('\n') {
        Some(ix) if tail[ix..].starts_with("\n- **") => &tail[ix..],
        _ => tail,
    };
    format!("{head}{GAP}{tail}")
}

pub(crate) fn bound_chain_summary(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let Some(offset) = text.rfind(DIRECTION_SECTION) else {
        return fit_summary_section(text, limit);
    };
    let (history, direction) = text.split_at(offset);
    let reserve = history
        .len()
        .min(af_desk_db::history_paging::CHAIN_SUMMARY_MAX_BYTES)
        .min(limit / 2);
    let direction = fit_summary_section(direction, limit - reserve);
    let mut bounded = fit_summary_section(history, limit - direction.len());
    bounded.push_str(&direction);
    bounded
}
