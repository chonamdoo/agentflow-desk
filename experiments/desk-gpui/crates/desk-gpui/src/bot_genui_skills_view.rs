use crate::ui_components::render_row_between;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::BotSkillItem;
use gpui::{
    AnyElement, App, Bounds, Corner, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, StatefulInteractiveElement, Styled, Window, anchored, deferred, div, px,
    rgb,
};

use crate::composer::floor_char_boundary;
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, bot_slash_popup, opacity, radius, space, type_scale,
};
use crate::ui_components::{render_mono_tag_chip, render_popover_panel};

pub fn format_withdrawn_skill_notice(withdrawn: &desk_protocol::BotSkillWithdrawn) -> String {
    let reason = withdrawn.reason.trim();
    let replacement = withdrawn
        .replacement
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (reason.is_empty(), replacement) {
        (false, Some(rep)) => format!("철회 사유: {reason} · 대체 스킬: {rep}"),
        (false, None) => format!("철회 사유: {reason}"),
        (true, Some(rep)) => format!("철회된 스킬 · 대체 스킬: {rep}"),
        (true, None) => "철회된 검토 릴리스 스킬이에요.".to_string(),
    }
}

pub type SlashSkillHoverHandler = Arc<dyn Fn(usize, &mut App) + Send + Sync>;
pub type SlashSkillPickHandler = Arc<dyn Fn(BotSkillItem, &mut Window, &mut App) + Send + Sync>;

/// Extracts an active `/...` or `/skill:...` token at `cursor_byte` if at start or preceded by whitespace.
pub fn extract_slash_skill_query(text: &str, cursor_byte: usize) -> Option<(Range<usize>, String)> {
    let end = floor_char_boundary(text, cursor_byte);
    let before = &text[..end];
    for (idx, ch) in before.char_indices().rev() {
        if ch.is_whitespace() {
            return None;
        }
        if ch == '/' {
            if idx > 0 {
                let prev = before[..idx].chars().next_back()?;
                if !prev.is_whitespace() {
                    return None;
                }
            }
            let query = &before[idx + 1..end];
            return Some((idx..end, query.to_string()));
        }
    }
    None
}

/// Filters pinned skills for the bot composer slash autocomplete, preferring prefix matches.
pub fn filter_slash_skill_candidates<'a>(
    skills: &'a [BotSkillItem],
    query: &str,
) -> Vec<&'a BotSkillItem> {
    let trimmed = query.trim().to_ascii_lowercase();
    let needle = trimmed.strip_prefix("skill:").unwrap_or(&trimmed).trim();
    if needle.is_empty() {
        return skills.iter().collect();
    }

    let mut prefix = Vec::new();
    let mut substring = Vec::new();
    for skill in skills {
        let sid = skill.skill_id.to_ascii_lowercase();
        let name = skill.name.to_lowercase();
        let desc = skill.description.to_lowercase();
        let trigger_prefix = skill
            .triggers
            .iter()
            .any(|t| t.to_ascii_lowercase().starts_with(needle));
        let trigger_sub = skill
            .triggers
            .iter()
            .any(|t| t.to_ascii_lowercase().contains(needle));
        if sid.starts_with(needle) || name.starts_with(needle) || trigger_prefix {
            prefix.push(skill);
        } else if sid.contains(needle)
            || name.contains(needle)
            || desc.contains(needle)
            || trigger_sub
        {
            substring.push(skill);
        }
    }
    prefix.extend(substring);
    prefix
}

/// Applies the chosen pinned skill as `/skill:<skill_id> ` and returns `(next_text, next_cursor)`.
pub fn apply_slash_skill_pick(
    text: &str,
    replace_range: Range<usize>,
    skill_id: &str,
) -> (String, usize) {
    let start = floor_char_boundary(text, replace_range.start);
    let end = floor_char_boundary(text, replace_range.end).max(start);
    let trailing_ws_bytes = text[end..]
        .chars()
        .next()
        .filter(|c| c.is_whitespace())
        .map_or(0, char::len_utf8);
    let replacement = if trailing_ws_bytes == 0 {
        format!("/skill:{skill_id} ")
    } else {
        format!("/skill:{skill_id}")
    };
    let mut out = String::with_capacity(text.len().saturating_sub(end - start) + replacement.len());
    out.push_str(&text[..start]);
    out.push_str(&replacement);
    out.push_str(&text[end..]);
    let next_cursor = (start + replacement.len() + trailing_ws_bytes).min(out.len());
    (out, next_cursor)
}

pub fn render_bot_slash_skill_popup(
    id_prefix: &'static str,
    skills: &[&BotSkillItem],
    active_index: usize,
    composer_bounds: Option<Bounds<Pixels>>,
    palette: &'static ThemePalette,
    on_hover: SlashSkillHoverHandler,
    on_pick: SlashSkillPickHandler,
) -> AnyElement {
    let mut rows = div().w_full().flex().flex_col().gap(px(space::S0_5U));
    let visible_count = skills.len().min(8);
    let clamped_active = active_index.min(visible_count.saturating_sub(1));

    for (ix, skill) in skills.iter().take(visible_count).enumerate() {
        let is_active = ix == clamped_active;
        let on_hover_cb = Arc::clone(&on_hover);
        let on_pick_cb = Arc::clone(&on_pick);
        let picked = (*skill).clone();
        let slash_label = format!("/skill:{}", skill.skill_id);
        let version_badge = skill
            .version
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| format!("v{v}"));

        let mut top_row = render_row_between().child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child(slash_label),
        );
        if let Some(ver) = version_badge {
            top_row = top_row.child(render_mono_tag_chip(ver, palette));
        }
        if skill.withdrawn.is_some() {
            let (fg, bg, border) = palette.badge_colors(StatusTone::Failed);
            top_row = top_row.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S1_5U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(bg)
                    .border(px(crate::theme::border::HAIRLINE))
                    .border_color(border)
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child("철회됨"),
            );
        }

        let is_withdrawn = skill.withdrawn.is_some();
        let mut cell = div()
            .id((id_prefix, ix))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S0_5U))
            .px(px(space::S2_5U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(if is_active {
                rgb(palette.s2)
            } else {
                rgb(palette.surface_popover)
            })
            .on_hover(move |&hovered, _, app| {
                if hovered {
                    on_hover_cb(ix, app);
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(top_row);
        if is_withdrawn {
            cell = cell.opacity(opacity::DISABLED);
        } else {
            cell = cell
                .hover(|s| s.bg(rgb(palette.s2)))
                .cursor_pointer()
                .on_click(move |_, win, app| {
                    on_pick_cb(picked.clone(), win, app);
                });
        }

        let sub = if !skill.description.trim().is_empty() {
            Some(skill.description.trim().to_string())
        } else if !skill.name.trim().is_empty() && skill.name.trim() != skill.skill_id {
            Some(skill.name.trim().to_string())
        } else {
            None
        };
        if let Some(desc) = sub {
            cell = cell.child(
                div()
                    .w_full()
                    .truncate()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.text_tertiary))
                    .child(desc),
            );
        }
        if let Some(withdrawn) = skill.withdrawn.as_ref() {
            cell = cell.child(
                div()
                    .w_full()
                    .truncate()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.failed))
                    .child(format_withdrawn_skill_notice(withdrawn)),
            );
        }

        rows = rows.child(cell);
    }

    let popup = render_popover_panel(
        (id_prefix, 999usize),
        bot_slash_popup::POPUP_WIDTH_PX,
        "고정 스킬 · /skill:<이름>",
        rows,
        palette,
    );

    if let Some(bounds) = composer_bounds {
        deferred(
            anchored()
                .anchor(Corner::BottomLeft)
                .position(gpui::point(bounds.left(), bounds.top() - px(space::S2U)))
                .snap_to_window_with_margin(px(space::S2U))
                .child(popup),
        )
        .with_priority(3)
        .into_any_element()
    } else {
        deferred(
            div()
                .absolute()
                .bottom(px(bot_slash_popup::FALLBACK_BOTTOM_PX))
                .left(px(space::S4U))
                .child(popup),
        )
        .with_priority(3)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_skill(id: &str, name: &str, desc: &str, triggers: &[&str]) -> BotSkillItem {
        BotSkillItem {
            bot_id: "bot-1".to_string(),
            skill_id: id.to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            version: Some("1.0.0".to_string()),
            origin: "reviewed".to_string(),
            tree_sha256: String::new(),
            instructions_bytes: 0,
            pinned_at: 0,
            triggers: triggers.iter().map(|s| (*s).to_string()).collect(),
            allowed_tools: Vec::new(),
            withdrawn: None,
        }
    }

    #[test]
    fn slash_skill_extract_filter_and_pick_work() {
        assert_eq!(
            extract_slash_skill_query("/", 1),
            Some((0..1, "".to_string()))
        );
        assert_eq!(
            extract_slash_skill_query("run /qa", 7),
            Some((4..7, "qa".to_string()))
        );
        assert_eq!(extract_slash_skill_query("http://a/b", 10), None);

        let skills = vec![
            sample_skill("qa-summary", "QA Summary", "Verify verdict", &["qa"]),
            sample_skill(
                "write-for-work",
                "Write for Work",
                "Polish Korean prose",
                &["write"],
            ),
        ];
        let qa_matches = filter_slash_skill_candidates(&skills, "skill:qa");
        assert_eq!(qa_matches.len(), 1);
        assert_eq!(qa_matches[0].skill_id, "qa-summary");

        let (picked, cursor) = apply_slash_skill_pick("check /wri now", 6..10, "write-for-work");
        assert_eq!(picked, "check /skill:write-for-work now");
        assert_eq!(cursor, "check /skill:write-for-work ".len());

        let draft = "검토 / 다음";
        let (range, query) = extract_slash_skill_query(draft, "검토 /".len()).unwrap();
        let choices = filter_slash_skill_candidates(&skills, &query);
        assert_eq!(choices.len(), 2);
        let (text, cursor) = apply_slash_skill_pick(draft, range, &choices[0].skill_id);
        assert_eq!(text, "검토 /skill:qa-summary 다음");
        assert_eq!(cursor, "검토 /skill:qa-summary ".len());

        let withdrawn = desk_protocol::BotSkillWithdrawn {
            reason: "보안 정책 변경".to_string(),
            replacement: Some("safe-review".to_string()),
        };
        assert_eq!(
            format_withdrawn_skill_notice(&withdrawn),
            "철회 사유: 보안 정책 변경 · 대체 스킬: safe-review"
        );
    }
}
