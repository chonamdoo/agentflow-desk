use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{BotPinnedSkillItem, GenUiField};
use gpui::{
    AnyElement, App, Bounds, Corner, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, StatefulInteractiveElement, Styled, Window, anchored, deferred, div, px,
    rgb, rgba,
};

use crate::composer::floor_char_boundary;
use crate::theme::{MONO_FONT_FAMILY, ThemePalette, bot_slash_popup, radius, space, type_scale};

pub type SlashSkillHoverHandler = Arc<dyn Fn(usize, &mut App) + Send + Sync>;
pub type SlashSkillPickHandler =
    Arc<dyn Fn(BotPinnedSkillItem, &mut Window, &mut App) + Send + Sync>;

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
    skills: &'a [BotPinnedSkillItem],
    query: &str,
) -> Vec<&'a BotPinnedSkillItem> {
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
    let needs_trailing_space = !text[end..].starts_with(char::is_whitespace);
    let replacement = if needs_trailing_space {
        format!("/skill:{skill_id} ")
    } else {
        format!("/skill:{skill_id}")
    };
    let mut out = String::with_capacity(text.len().saturating_sub(end - start) + replacement.len());
    out.push_str(&text[..start]);
    out.push_str(&replacement);
    out.push_str(&text[end..]);
    let next_cursor = start
        + if needs_trailing_space {
            replacement.len()
        } else {
            replacement.len() + 1
        };
    let clamped = next_cursor.min(out.len());
    (out, clamped)
}

/// Prepares the composer text and cursor position when the user clicks the `"/ 스킬"` chip.
pub fn open_slash_skill_draft(text: &str) -> (String, usize) {
    if text.trim().is_empty() {
        return ("/".to_string(), 1);
    }
    if text.starts_with('/') {
        let token_end = text.find(char::is_whitespace).unwrap_or(text.len());
        return (text.to_string(), token_end);
    }
    (format!("/{}", text.trim_start()), 1)
}

pub fn render_bot_slash_skill_popup(
    id_prefix: &'static str,
    skills: &[&BotPinnedSkillItem],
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

        let mut top_row = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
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
            top_row = top_row.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S1_5U))
                    .py(px(space::legacy::PX1_5))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s3))
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(ver),
            );
        }

        let mut cell = div()
            .id((id_prefix, ix))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S0_5U))
            .px(px(space::S2_5U))
            .py(px(space::legacy::PX7))
            .rounded(px(radius::MD))
            .bg(if is_active {
                rgb(palette.s2)
            } else {
                rgb(palette.surface_popover)
            })
            .hover(|s| s.bg(rgb(palette.s2)))
            .cursor_pointer()
            .on_hover(move |&hovered, _, app| {
                if hovered {
                    on_hover_cb(ix, app);
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_click(move |_, win, app| {
                on_pick_cb(picked.clone(), win, app);
            })
            .child(top_row);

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

        rows = rows.child(cell);
    }

    let popup = div()
        .id((id_prefix, 999usize))
        .w(px(bot_slash_popup::POPUP_WIDTH_PX))
        .max_w_full()
        .p(px(space::S1_5U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.surface_popover))
        .border_1()
        .border_color(rgba(palette.border_strong))
        .shadow(palette.lift_2())
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX5))
                .border_b_1()
                .border_color(rgba(palette.border_subtle))
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.text_tertiary))
                .child("고정 스킬 · /skill:<이름>"),
        )
        .child(rows);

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

pub fn format_bot_a2ui_form_reply(
    title: &str,
    fields: &[GenUiField],
    values: &HashMap<String, String>,
) -> Result<(String, String), String> {
    let mut lines = Vec::new();
    let mut summary_parts = Vec::new();
    for field in fields {
        let label = {
            let trimmed = field.label.trim();
            if trimmed.is_empty() {
                field.id.as_str()
            } else {
                trimmed
            }
        };
        let raw = values
            .get(&field.id)
            .map(String::as_str)
            .unwrap_or(field.value.as_str())
            .trim();
        if field.required && raw.is_empty() {
            return Err(format!("필수 입력 항목을 입력해 주세요: {label}"));
        }
        if !raw.is_empty() {
            lines.push(format!("{label}: {raw}"));
            summary_parts.push(format!("{label}: {raw}"));
        }
    }
    if lines.is_empty() {
        return Err("입력된 항목이 없습니다.".to_string());
    }
    let summary = summary_parts.join(" · ");
    let trimmed_title = title.trim();
    let reply_text = if trimmed_title.is_empty() {
        lines.join("\n")
    } else {
        format!("{trimmed_title}\n{}", lines.join("\n"))
    };
    Ok((summary, reply_text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_skill(id: &str, name: &str, desc: &str, triggers: &[&str]) -> BotPinnedSkillItem {
        BotPinnedSkillItem {
            bot_id: "bot-1".to_string(),
            skill_id: id.to_string(),
            name: name.to_string(),
            description: desc.to_string(),
            version: Some("1.0.0".to_string()),
            triggers: triggers.iter().map(|s| (*s).to_string()).collect(),
            allowed_tools: Vec::new(),
            origin: "reviewed".to_string(),
            git_commit: String::new(),
            tree_sha256: String::new(),
            pinned_at: None,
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

        let (draft, draft_cursor) = open_slash_skill_draft("");
        assert_eq!(draft, "/");
        assert_eq!(draft_cursor, 1);
    }

    #[test]
    fn bot_a2ui_form_reply_validates_required_and_formats_lines() {
        let fields = vec![
            GenUiField {
                id: "target".to_string(),
                label: "대상".to_string(),
                value: String::new(),
                placeholder: String::new(),
                required: true,
                field_type: Some("text".to_string()),
                binding_path: None,
                checks: None,
                label_expr: None,
                placeholder_expr: None,
            },
            GenUiField {
                id: "note".to_string(),
                label: "비고".to_string(),
                value: String::new(),
                placeholder: String::new(),
                required: false,
                field_type: Some("text".to_string()),
                binding_path: None,
                checks: None,
                label_expr: None,
                placeholder_expr: None,
            },
        ];
        let mut values = HashMap::new();
        assert!(format_bot_a2ui_form_reply("배포 확인", &fields, &values).is_err());

        values.insert("target".to_string(), "staging".to_string());
        values.insert("note".to_string(), "ok".to_string());
        let (summary, reply) =
            format_bot_a2ui_form_reply("배포 확인", &fields, &values).expect("valid");
        assert_eq!(summary, "대상: staging · 비고: ok");
        assert_eq!(reply, "배포 확인\n대상: staging\n비고: ok");
    }
}
