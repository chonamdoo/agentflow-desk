use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{SlashCommand, SlashCommandKind};
use gpui::{
    AnyElement, App, Bounds, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, StatefulInteractiveElement, Styled, Window, anchored, deferred, div, px,
    rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{ThemePalette, radius, space, thread_layout, type_scale};

pub const SIDE_CHAT_NEEDS_REPLY_REASON_KO: &str = "첫 응답 이후에 사용할 수 있습니다.";
pub const SIDE_CHAT_NESTED_REASON_KO: &str = "사이드 채팅 안에서는 사용할 수 없습니다.";
pub const SIDE_CHAT_ATTACHMENTS_RETRY_KO: &str = "사이드 채팅은 생성됐지만 첨부 메시지 전송에 실패했습니다. 초안과 첨부를 유지한 채 다시 시도해 주세요.";
pub const COMPACT_RUNNING_REASON_KO: &str = "진행 중인 응답이 끝난 뒤 사용할 수 있습니다.";
pub const COMPACT_RUNNING_REASON_EN: &str = "Available after the active response finishes.";
pub const COMPACT_PENDING_REASON_KO: &str =
    "대화 압축이 진행 중입니다. 완료된 뒤 다시 시도해 주세요.";
pub const COMPACT_PENDING_REASON_EN: &str =
    "Compacting conversation. Wait until it finishes and try again.";

pub const fn compact_running_reason(
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> &'static str {
    match lang {
        crate::ui_components::nara::NaraDisplayLang::Ko => COMPACT_RUNNING_REASON_KO,
        crate::ui_components::nara::NaraDisplayLang::En => COMPACT_RUNNING_REASON_EN,
    }
}

pub const fn compact_pending_reason(
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> &'static str {
    match lang {
        crate::ui_components::nara::NaraDisplayLang::Ko => COMPACT_PENDING_REASON_KO,
        crate::ui_components::nara::NaraDisplayLang::En => COMPACT_PENDING_REASON_EN,
    }
}

pub const fn compact_pending_chip_label(
    lang: crate::ui_components::nara::NaraDisplayLang,
) -> &'static str {
    match lang {
        crate::ui_components::nara::NaraDisplayLang::Ko => "압축 중…",
        crate::ui_components::nara::NaraDisplayLang::En => "Compacting…",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideChatVerb {
    Btw,
    Side,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSideChatDraft {
    pub command: SideChatVerb,
    pub question: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlashSuggestion {
    pub name: String,
    pub label: String,
    pub description: String,
    pub argument_hint: Option<String>,
    pub kind: SlashCommandKind,
    pub insert: String,
    pub disabled_reason: Option<String>,
}

pub type SlashHoverHandler = Arc<dyn Fn(usize, &mut App) + Send + Sync>;
pub type SlashPickHandler = Arc<dyn Fn(SlashSuggestion, &mut Window, &mut App) + Send + Sync>;

fn floor_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Parses a leading `/btw` or `/side` command at prompt start (ignoring leading whitespace).
pub fn parse_side_chat_draft(text: &str) -> Option<ParsedSideChatDraft> {
    let rest = text.trim_start().strip_prefix('/')?;
    let mut token_end = 0usize;
    for (idx, ch) in rest.char_indices() {
        if ch.is_whitespace() {
            break;
        }
        token_end = idx + ch.len_utf8();
    }
    let token = &rest[..token_end];
    let command = if token.eq_ignore_ascii_case("btw") {
        SideChatVerb::Btw
    } else if token.eq_ignore_ascii_case("side") {
        SideChatVerb::Side
    } else {
        return None;
    };
    let question = rest[token_end..].trim().to_string();
    Some(ParsedSideChatDraft { command, question })
}

/// Returns `true` when the prompt begins with `/compact`.
pub fn is_compact_draft(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('/') else {
        return false;
    };
    let token = rest.split_whitespace().next().unwrap_or("");
    token.eq_ignore_ascii_case("compact")
}

/// Extracts a `/` command query when the caret is inside a leading `/command` token.
pub fn extract_slash_command_query(
    text: &str,
    cursor_byte: usize,
) -> Option<(Range<usize>, String)> {
    let cursor = floor_char_boundary(text, cursor_byte);
    let before = &text[..cursor];
    let after_slash = before.strip_prefix('/')?;
    if !after_slash
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | ':' | '.' | '-'))
    {
        return None;
    }
    Some((0..cursor, after_slash.to_string()))
}

/// Replaces the `/` trigger range with the chosen command or skill token plus a trailing space.
pub fn apply_slash_command(
    text: &str,
    replace_range: Range<usize>,
    insert: &str,
) -> (String, usize) {
    let start = floor_char_boundary(text, replace_range.start);
    let end = floor_char_boundary(text, replace_range.end).max(start);
    let replacement = format!("{insert} ");
    let mut out = String::with_capacity(text.len().saturating_sub(end - start) + replacement.len());
    out.push_str(&text[..start]);
    out.push_str(&replacement);
    out.push_str(&text[end..]);
    let next_cursor = start + replacement.len();
    (out, next_cursor)
}

fn command_matches_query(name: &str, kind: SlashCommandKind, query_lower: &str) -> (bool, bool) {
    if query_lower.is_empty() {
        return (true, true);
    }
    let lower = name.to_ascii_lowercase();
    if kind == SlashCommandKind::Skill && !lower.starts_with("skill:") {
        let prefixed = format!("skill:{lower}");
        let matches = lower.contains(query_lower) || prefixed.contains(query_lower);
        let starts = lower.starts_with(query_lower) || prefixed.starts_with(query_lower);
        (matches, starts)
    } else {
        (lower.contains(query_lower), lower.starts_with(query_lower))
    }
}

fn to_suggestion(cmd: SlashCommand, disabled_reason: Option<String>) -> SlashSuggestion {
    let is_skill = cmd.kind == SlashCommandKind::Skill;
    let label = if cmd.name.starts_with("skill:") {
        format!("/{}", cmd.name)
    } else if is_skill {
        format!("/skill:{}", cmd.name)
    } else {
        format!("/{}", cmd.name)
    };
    let argument_hint = cmd
        .argument_hint
        .filter(|h| !h.trim().is_empty())
        .or_else(|| is_skill.then(|| "<인자>".to_string()));
    SlashSuggestion {
        name: cmd.name,
        insert: label.clone(),
        label,
        description: cmd.description,
        argument_hint,
        kind: cmd.kind,
        disabled_reason,
    }
}

/// Merges host commands (`/btw`, `/side`, `/compact`) with server commands/skills and ranks matches.
pub fn build_slash_suggestions(
    server_commands: &[SlashCommand],
    query: &str,
    side_chat_disabled_reason: Option<&str>,
    compact_disabled_reason: Option<&str>,
    include_compact: bool,
    workflow_btw_priority: bool,
) -> Vec<SlashSuggestion> {
    let (btw_description, btw_disabled_reason) = if workflow_btw_priority {
        ("현재 워크플로우 진행 상태와 막힌 지점을 조회합니다", None)
    } else {
        (
            "메인 스레드를 바꾸지 않고 읽기 전용으로 빠르게 질문합니다",
            side_chat_disabled_reason.map(ToString::to_string),
        )
    };
    let mut host_entries: Vec<SlashSuggestion> = vec![
        to_suggestion(
            SlashCommand {
                name: "btw".to_string(),
                description: btw_description.to_string(),
                kind: SlashCommandKind::Command,
                provider: None,
                argument_hint: Some("<질문>".to_string()),
            },
            btw_disabled_reason,
        ),
        to_suggestion(
            SlashCommand {
                name: "side".to_string(),
                description: "현재 대화 옆에 읽기 전용 사이드 채팅을 엽니다".to_string(),
                kind: SlashCommandKind::Command,
                provider: None,
                argument_hint: Some("<질문>".to_string()),
            },
            side_chat_disabled_reason.map(ToString::to_string),
        ),
    ];
    let mut reserved: HashSet<String> = ["btw", "side"].into_iter().map(str::to_string).collect();
    if include_compact {
        host_entries.push(to_suggestion(
            SlashCommand {
                name: "compact".to_string(),
                description: "대화를 요약해 컨텍스트를 정리합니다".to_string(),
                kind: SlashCommandKind::Command,
                provider: None,
                argument_hint: None,
            },
            compact_disabled_reason.map(ToString::to_string),
        ));
        reserved.insert("compact".to_string());
    }

    let mut all_entries = host_entries;
    for cmd in server_commands {
        let lower = cmd.name.to_ascii_lowercase();
        if reserved.contains(&lower) {
            continue;
        }
        all_entries.push(to_suggestion(cmd.clone(), None));
    }

    let q_lower = query.to_ascii_lowercase();
    let mut starts_commands = Vec::new();
    let mut contains_commands = Vec::new();
    let mut starts_skills = Vec::new();
    let mut contains_skills = Vec::new();

    for entry in all_entries {
        let (matches, starts) = command_matches_query(&entry.name, entry.kind, &q_lower);
        if !matches {
            continue;
        }
        match (entry.kind, starts) {
            (SlashCommandKind::Command, true) => starts_commands.push(entry),
            (SlashCommandKind::Command, false) => contains_commands.push(entry),
            (SlashCommandKind::Skill, true) => starts_skills.push(entry),
            (SlashCommandKind::Skill, false) => contains_skills.push(entry),
        }
    }

    let mut ordered = Vec::with_capacity(
        starts_commands.len()
            + contains_commands.len()
            + starts_skills.len()
            + contains_skills.len(),
    );
    ordered.extend(starts_commands);
    ordered.extend(contains_commands);
    ordered.extend(starts_skills);
    ordered.extend(contains_skills);
    ordered
}

/// Renders the anchored `/` commands and skills popup above the composer.
pub fn render_slash_command_popup(
    id_prefix: &'static str,
    suggestions: &[SlashSuggestion],
    active_index: usize,
    composer_bounds: Option<Bounds<Pixels>>,
    palette: &'static ThemePalette,
    on_hover: SlashHoverHandler,
    on_pick: SlashPickHandler,
) -> AnyElement {
    let visible: Vec<&SlashSuggestion> = suggestions.iter().take(10).collect();
    let clamped_active = if visible.is_empty() {
        0
    } else {
        active_index.min(visible.len() - 1)
    };

    let mut list = div().w_full().flex().flex_col().gap(px(space::S0_5U));
    let mut current_group: Option<SlashCommandKind> = None;

    for (ix, item) in visible.iter().enumerate() {
        if current_group != Some(item.kind) {
            current_group = Some(item.kind);
            let group_label = match item.kind {
                SlashCommandKind::Command => "명령",
                SlashCommandKind::Skill => "스킬",
            };
            list = list.child(
                div()
                    .px(px(space::S2U))
                    .pt(if ix == 0 {
                        px(space::S0_5U)
                    } else {
                        px(space::S1_5U)
                    })
                    .pb(px(space::S0_5U))
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_tertiary))
                    .child(group_label),
            );
        }

        let is_active = ix == clamped_active;
        let disabled = item.disabled_reason.is_some();
        let detail = item
            .disabled_reason
            .as_deref()
            .unwrap_or(item.description.as_str())
            .to_string();
        let icon = if disabled {
            IconName::Shield
        } else if item.kind == SlashCommandKind::Skill {
            IconName::Sparkles
        } else {
            IconName::Terminal
        };
        let icon_color = if disabled {
            Hsla::from(rgb(palette.needs))
        } else if item.kind == SlashCommandKind::Skill {
            Hsla::from(rgb(palette.fg2))
        } else {
            Hsla::from(rgb(palette.fg3))
        };

        let on_hover_cb = Arc::clone(&on_hover);
        let on_pick_cb = Arc::clone(&on_pick);
        let picked = (*item).clone();

        let mut title_row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .child(icon_svg(icon, 13.0, icon_color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if disabled { palette.fg3 } else { palette.fg }))
                    .child(item.label.clone()),
            );
        if let Some(hint) = item.argument_hint.as_ref() {
            title_row = title_row.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.text_tertiary))
                    .child(hint.clone()),
            );
        }

        let mut row = div()
            .id((id_prefix, ix))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S0_5U))
            .px(px(space::S2_5U))
            .py(px(space::S1_5U))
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
            .on_click(move |_, win, app| {
                on_pick_cb(picked.clone(), win, app);
            })
            .child(title_row);

        if !detail.is_empty() {
            row = row.child(
                div()
                    .w_full()
                    .truncate()
                    .pl(px(space::S5U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(detail),
            );
        }
        if !disabled {
            row = row.hover(|s| s.bg(rgb(palette.s2))).cursor_pointer();
        }
        list = list.child(row);
    }

    if visible.is_empty() {
        list = list.child(
            div()
                .px(px(space::S2_5U))
                .py(px(space::S2U))
                .text_size(px(type_scale::UI))
                .text_color(rgb(palette.fg3))
                .child("일치하는 명령어나 스킬이 없습니다."),
        );
    }

    let popup = div()
        .id((id_prefix, 999usize))
        .w(px(thread_layout::SLASH_POPUP_WIDTH_PX))
        .max_w_full()
        .p(px(space::S1_5U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.surface_popover))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_3())
        .child(
            div()
                .px(px(space::S2U))
                .pb(px(space::S1U))
                .border_b_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child("명령어 및 스킬"),
        )
        .child(div().pt(px(space::S1U)).child(list));

    let anchor_pos = composer_bounds.map_or_else(
        || {
            gpui::point(
                px(thread_layout::SLASH_FALLBACK_ANCHOR_X_PX),
                px(thread_layout::SLASH_FALLBACK_ANCHOR_Y_PX),
            )
        },
        |b| gpui::point(b.left(), (b.top() - px(space::S2U)).max(px(space::S3U))),
    );

    deferred(
        anchored()
            .position(anchor_pos)
            .anchor(gpui::Corner::BottomLeft)
            .snap_to_window_with_margin(px(space::S2U))
            .child(popup),
    )
    .with_priority(2)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_leading_slash_queries_and_ignores_mid_sentence_or_after_space() {
        assert_eq!(extract_slash_command_query("", 0), None);
        assert_eq!(
            extract_slash_command_query("/", 1),
            Some((0..1, "".to_string()))
        );
        assert_eq!(
            extract_slash_command_query("/skill:react", 12),
            Some((0..12, "skill:react".to_string()))
        );
        assert_eq!(
            extract_slash_command_query("/frontend:fix-issue", 19),
            Some((0..19, "frontend:fix-issue".to_string()))
        );
        assert_eq!(extract_slash_command_query("/btw question", 13), None);
        assert_eq!(extract_slash_command_query("hello /btw", 10), None);
    }

    #[test]
    fn parses_side_chat_and_compact_drafts_strictly_at_start() {
        assert_eq!(
            parse_side_chat_draft("/btw Why did this fail?"),
            Some(ParsedSideChatDraft {
                command: SideChatVerb::Btw,
                question: "Why did this fail?".to_string(),
            })
        );
        assert_eq!(
            parse_side_chat_draft("/SIDE   "),
            Some(ParsedSideChatDraft {
                command: SideChatVerb::Side,
                question: String::new(),
            })
        );
        assert_eq!(
            parse_side_chat_draft(" /btw leading question"),
            Some(ParsedSideChatDraft {
                command: SideChatVerb::Btw,
                question: "leading question".to_string(),
            })
        );
        assert_eq!(
            parse_side_chat_draft("\t/side check"),
            Some(ParsedSideChatDraft {
                command: SideChatVerb::Side,
                question: "check".to_string(),
            })
        );
        assert_eq!(parse_side_chat_draft("/btween"), None);
        assert_eq!(parse_side_chat_draft("explain /btw"), None);
        assert!(is_compact_draft("/compact"));
        assert!(is_compact_draft("/COMPACT focus on errors"));
        assert!(!is_compact_draft("/compacting"));
        assert!(!is_compact_draft("run /compact"));
    }

    #[test]
    fn builds_and_ranks_commands_before_skills_with_skill_prefix_matching() {
        let server = vec![
            SlashCommand {
                name: "react-best-practices".to_string(),
                description: "React guidelines".to_string(),
                kind: SlashCommandKind::Skill,
                provider: Some("claude".to_string()),
                argument_hint: None,
            },
            SlashCommand {
                name: "frontend:fix-issue".to_string(),
                description: "Fix UI issue".to_string(),
                kind: SlashCommandKind::Command,
                provider: Some("claude".to_string()),
                argument_hint: Some("[issue]".to_string()),
            },
            SlashCommand {
                name: "btw".to_string(),
                description: "Duplicate provider btw".to_string(),
                kind: SlashCommandKind::Command,
                provider: Some("claude".to_string()),
                argument_hint: None,
            },
        ];

        let all = build_slash_suggestions(
            &server,
            "",
            Some(SIDE_CHAT_NEEDS_REPLY_REASON_KO),
            None,
            true,
            false,
        );
        let labels: Vec<&str> = all.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "/btw",
                "/side",
                "/compact",
                "/frontend:fix-issue",
                "/skill:react-best-practices"
            ]
        );
        assert_eq!(
            all[0].disabled_reason.as_deref(),
            Some(SIDE_CHAT_NEEDS_REPLY_REASON_KO)
        );
        assert_eq!(all[2].disabled_reason, None);

        let workflow_all = build_slash_suggestions(
            &server,
            "",
            Some(SIDE_CHAT_NEEDS_REPLY_REASON_KO),
            None,
            true,
            true,
        );
        assert_eq!(workflow_all[0].label, "/btw");
        assert_eq!(workflow_all[0].disabled_reason, None);
        assert_eq!(
            workflow_all[0].description,
            "현재 워크플로우 진행 상태와 막힌 지점을 조회합니다"
        );
        assert_eq!(workflow_all[1].label, "/side");
        assert_eq!(
            workflow_all[1].disabled_reason.as_deref(),
            Some(SIDE_CHAT_NEEDS_REPLY_REASON_KO)
        );

        let skill_only = build_slash_suggestions(&server, "skill:react", None, None, true, false);
        assert_eq!(skill_only.len(), 1);
        assert_eq!(skill_only[0].insert, "/skill:react-best-practices");

        let (applied, cursor) = apply_slash_command("/skill:re", 0..9, &skill_only[0].insert);
        assert_eq!(applied, "/skill:react-best-practices ");
        assert_eq!(cursor, applied.len());
    }
}
