use std::sync::Arc;

use gpui::{
    App, Div, FontWeight, Hsla, InteractiveElement, ParentElement, SharedString, Styled, Window,
    div, prelude::*, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::project_home_starters::should_use_modal_evidence_fallback;
use crate::theme::{StatusTone, ThemePalette, radius, space, thread_layout, type_scale};
use crate::ui_components::render_secondary_button;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreSendTargetKind {
    HomeGeneral,
    ProjectPm {
        project_id: String,
        stale_epoch: bool,
    },
    PersonalBot {
        bot_id: String,
    },
    GroupRoom {
        room_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupAudienceSummary {
    pub room_name: String,
    pub readers_line: String,
    pub replier_line: String,
}

pub fn format_group_readers_label(readers: &[String]) -> String {
    match readers.len() {
        0 => "참여 봇 없음".to_string(),
        1 => format!("{}에게 공개", readers[0]),
        _ => format!("{} 모두에게 공개", readers.join(", ")),
    }
}

pub fn format_group_replier_label(replier: &str) -> String {
    let trimmed = replier.trim();
    if trimmed.is_empty() {
        "답장: 자동".to_string()
    } else if trimmed.starts_with("답장:") {
        trimmed.to_string()
    } else {
        format!("답장: {trimmed}")
    }
}

pub fn build_group_audience_summary(
    room_name: &str,
    readers: &[String],
    replier: &str,
) -> GroupAudienceSummary {
    GroupAudienceSummary {
        room_name: room_name.to_string(),
        readers_line: format_group_readers_label(readers),
        replier_line: format_group_replier_label(replier),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreSendTargetSummary {
    pub target: PreSendTargetKind,
    pub recipient_label: String,
    pub audience_label: String,
    pub replier_label: String,
    pub scope_note: String,
    pub can_clear_target: bool,
}

pub fn build_home_target_summary(
    project_target: Option<(&str, &str, bool)>,
) -> PreSendTargetSummary {
    match project_target {
        Some((project_id, project_name, stale_epoch)) => PreSendTargetSummary {
            target: PreSendTargetKind::ProjectPm {
                project_id: project_id.to_string(),
                stale_epoch,
            },
            recipient_label: if stale_epoch {
                format!("다시 선택하세요 · {project_name}")
            } else {
                project_name.to_string()
            },
            audience_label: format!("{project_name} 프로젝트 대화"),
            replier_label: "답장: 프로젝트 담당자".to_string(),
            scope_note: if stale_epoch {
                "대상 상태가 바뀌어 다시 선택이 필요해요.".to_string()
            } else {
                "읽기 전용 기본 · 보내기 전에 대상을 바꿀 수 있어요.".to_string()
            },
            can_clear_target: true,
        },
        None => PreSendTargetSummary {
            target: PreSendTargetKind::HomeGeneral,
            recipient_label: "홈 전체".to_string(),
            audience_label: "내 홈 대화".to_string(),
            replier_label: "답장: 총괄".to_string(),
            scope_note: "직업이나 프로젝트 선택 없이 바로 시작할 수 있어요.".to_string(),
            can_clear_target: false,
        },
    }
}

pub fn build_project_target_summary(
    project_id: &str,
    project_name: &str,
    branch: Option<&str>,
    held: bool,
) -> PreSendTargetSummary {
    let branch_suffix = branch
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(|b| format!(" · {b}"))
        .unwrap_or_default();
    let scope_note = if held {
        "프로젝트 실행이 보류 상태예요. 기존 정책을 유지해요.".to_string()
    } else {
        "읽기 전용 기본 · 파일 변경과 승인은 기존 확인 절차를 따라요.".to_string()
    };
    PreSendTargetSummary {
        target: PreSendTargetKind::ProjectPm {
            project_id: project_id.to_string(),
            stale_epoch: false,
        },
        recipient_label: format!("{project_name}{branch_suffix}"),
        audience_label: format!("{project_name} 프로젝트 대화"),
        replier_label: "답장: 프로젝트 담당자".to_string(),
        scope_note,
        can_clear_target: false,
    }
}

pub fn build_personal_bot_target_summary(
    bot_id: &str,
    bot_name: &str,
    role: &str,
) -> PreSendTargetSummary {
    let trimmed_role = role.trim();
    let scope_note = if trimmed_role.is_empty() {
        "직접 선택한 개인 봇 대화예요.".to_string()
    } else {
        format!("{trimmed_role} · 직접 선택한 개인 봇 대화예요.")
    };
    PreSendTargetSummary {
        target: PreSendTargetKind::PersonalBot {
            bot_id: bot_id.to_string(),
        },
        recipient_label: bot_name.to_string(),
        audience_label: format!("{bot_name} (1:1 대화)"),
        replier_label: format!("답장: {bot_name}"),
        scope_note,
        can_clear_target: false,
    }
}

pub fn build_group_room_target_summary(
    room_id: &str,
    room_name: &str,
    readers: Vec<String>,
    replier_label: String,
) -> PreSendTargetSummary {
    let audience = build_group_audience_summary(room_name, &readers, &replier_label);
    PreSendTargetSummary {
        target: PreSendTargetKind::GroupRoom {
            room_id: room_id.to_string(),
        },
        recipient_label: audience.room_name,
        audience_label: audience.readers_line,
        replier_label: audience.replier_line,
        scope_note: "그룹 공개 범위와 답장 봇을 확인한 뒤 보내세요.".to_string(),
        can_clear_target: false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetSuggestion {
    pub suggested_target: PreSendTargetKind,
    pub display_name: String,
    pub reason: String,
    pub dismissed: bool,
}

impl TargetSuggestion {
    pub fn new(suggested_target: PreSendTargetKind, display_name: String, reason: String) -> Self {
        Self {
            suggested_target,
            display_name,
            reason,
            dismissed: false,
        }
    }

    pub fn is_active(&self) -> bool {
        !self.dismissed
    }

    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }

    pub fn replace(
        &mut self,
        next_target: PreSendTargetKind,
        next_name: String,
        next_reason: String,
    ) {
        self.suggested_target = next_target;
        self.display_name = next_name;
        self.reason = next_reason;
        self.dismissed = false;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreSendReadiness {
    Ready,
    OfflineRoomQueue,
    BlockedOffline,
    BlockedEstop,
    BlockedStaleTarget,
    BlockedHostHold,
}

impl PreSendReadiness {
    pub fn notice_message(self) -> Option<&'static str> {
        match self {
            Self::Ready => None,
            Self::OfflineRoomQueue => Some(
                "오프라인이에요. 보내기를 누르면 기기에 보관해요. 다시 연결한 뒤 전송을 확인하세요.",
            ),
            Self::BlockedOffline => {
                Some("오프라인 상태예요. 다시 연결한 뒤 보내 주세요. 초안은 그대로 유지돼요.")
            }
            Self::BlockedEstop => {
                Some("전체 정지 상태에서는 새 요청을 보낼 수 없어요. 초안은 그대로 유지돼요.")
            }
            Self::BlockedStaleTarget => {
                Some("선택한 프로젝트 상태가 바뀌었어요. 대상을 다시 선택해 주세요.")
            }
            Self::BlockedHostHold => {
                Some("호스트가 대기 중이에요. 재개한 뒤 다시 보내 주세요. 초안은 그대로 유지돼요.")
            }
        }
    }
}

pub fn evaluate_pre_send_readiness(
    connected: bool,
    can_start_work: bool,
    estop_active: bool,
    summary: &PreSendTargetSummary,
) -> PreSendReadiness {
    if !connected {
        return PreSendReadiness::BlockedOffline;
    }
    if estop_active {
        return PreSendReadiness::BlockedEstop;
    }
    if matches!(
        summary.target,
        PreSendTargetKind::ProjectPm {
            stale_epoch: true,
            ..
        }
    ) {
        return PreSendReadiness::BlockedStaleTarget;
    }
    if !can_start_work {
        return PreSendReadiness::BlockedHostHold;
    }
    PreSendReadiness::Ready
}

pub(crate) type PreSendWindowAction = Arc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct PreSendBarCallbacks {
    pub on_change_target: Option<PreSendWindowAction>,
    pub on_clear_target: Option<PreSendWindowAction>,
    pub on_add_project: Option<PreSendWindowAction>,
    pub on_toggle_evidence_panel: Option<PreSendWindowAction>,
    pub on_apply_suggestion: Option<PreSendWindowAction>,
    pub on_dismiss_suggestion: Option<PreSendWindowAction>,
}

pub(crate) fn render_pre_send_target_bar(
    summary: &PreSendTargetSummary,
    readiness: PreSendReadiness,
    suggestion: Option<&TargetSuggestion>,
    workspace_width: f32,
    evidence_panel_open: bool,
    palette: &'static ThemePalette,
    callbacks: PreSendBarCallbacks,
) -> Div {
    let is_group = matches!(summary.target, PreSendTargetKind::GroupRoom { .. });
    let (scope_fg, scope_bg, scope_border) = if is_group {
        palette.badge_colors(StatusTone::Human)
    } else {
        palette.badge_colors(StatusTone::Idle)
    };
    let (replier_fg, replier_bg, replier_border) = palette.badge_colors(StatusTone::Running);

    let mut badges_row = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U))
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line2))
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(SharedString::from(format!(
                    "받는 곳: {}",
                    summary.recipient_label
                ))),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(scope_bg)
                .border_1()
                .border_color(scope_border)
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(scope_fg)
                .child(SharedString::from(format!(
                    "읽는 대상: {}",
                    summary.audience_label
                ))),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(replier_bg)
                .border_1()
                .border_color(replier_border)
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(replier_fg)
                .child(SharedString::from(summary.replier_label.clone())),
        );

    if let Some(on_change) = callbacks.on_change_target {
        badges_row = badges_row.child(
            render_secondary_button("pre-send-change-target", "변경", palette)
                .on_click(move |_, window, cx| on_change(window, cx)),
        );
    }

    if summary.can_clear_target
        && let Some(on_clear) = callbacks.on_clear_target
    {
        badges_row = badges_row.child(
            render_secondary_button("pre-send-clear-target", "대상 해제", palette)
                .on_click(move |_, window, cx| on_clear(window, cx)),
        );
    }

    if let Some(on_add_project) = callbacks.on_add_project {
        badges_row = badges_row.child(
            render_secondary_button("home-add-project", "프로젝트 추가", palette)
                .on_click(move |_, window, cx| on_add_project(window, cx)),
        );
    }

    let mut top_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(badges_row);

    if let Some(on_toggle_panel) = callbacks.on_toggle_evidence_panel {
        let panel_label = if evidence_panel_open {
            if should_use_modal_evidence_fallback(workspace_width) {
                "근거 창 닫기"
            } else {
                "작업 패널 닫기"
            }
        } else if should_use_modal_evidence_fallback(workspace_width) {
            "근거 창 열기"
        } else {
            "작업 패널"
        };
        top_row = top_row.child(
            div()
                .id("pre-send-toggle-evidence-panel")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2_5U))
                .py(px(space::S1U))
                .rounded(px(radius::MD))
                .bg(if evidence_panel_open {
                    rgb(palette.s3)
                } else {
                    rgb(palette.s2)
                })
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(if evidence_panel_open {
                    palette.active_border()
                } else {
                    rgba(palette.line2)
                })
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .cursor_pointer()
                .on_click(move |_, window, cx| on_toggle_panel(window, cx))
                .child(icon_svg(
                    IconName::PanelRight,
                    type_scale::UI,
                    Hsla::from(rgb(palette.fg2)),
                ))
                .child(panel_label),
        );
    }

    let mut card = div()
        .w_full()
        .max_w(px(thread_layout::READING_MAX_WIDTH_PX))
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(top_row)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(icon_svg(
                    IconName::Shield,
                    type_scale::UI,
                    Hsla::from(rgb(palette.fg3)),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(SharedString::from(summary.scope_note.clone())),
                ),
        );

    if let Some(active_suggestion) = suggestion.filter(|s| s.is_active()) {
        let mut suggestion_row = div()
            .w_full()
            .px(px(space::S2_5U))
            .py(px(space::S1_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line2))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg2))
                    .child(SharedString::from(format!(
                        "제안: {} ({})",
                        active_suggestion.display_name, active_suggestion.reason
                    ))),
            );
        let mut actions = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(space::S1_5U));
        if let Some(on_apply) = callbacks.on_apply_suggestion {
            actions = actions.child(
                render_secondary_button("pre-send-apply-suggestion", "제안 적용", palette)
                    .on_click(move |_, window, cx| on_apply(window, cx)),
            );
        }
        if let Some(on_dismiss) = callbacks.on_dismiss_suggestion {
            actions = actions.child(
                render_secondary_button("pre-send-dismiss-suggestion", "제안 취소", palette)
                    .on_click(move |_, window, cx| on_dismiss(window, cx)),
            );
        }
        suggestion_row = suggestion_row.child(actions);
        card = card.child(suggestion_row);
    }

    if let Some(notice) = readiness.notice_message() {
        let (warn_fg, warn_bg, warn_border) = palette.badge_colors(StatusTone::Needs);
        card = card.child(
            div()
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .rounded(px(radius::MD))
                .bg(warn_bg)
                .border_1()
                .border_color(warn_border)
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(icon_svg(IconName::Alert, type_scale::UI, warn_fg))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(warn_fg)
                        .child(notice),
                ),
        );
    }

    div()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S6U))
        .pt(px(space::S1_5U))
        .pb(px(space::S1U))
        .flex()
        .justify_center()
        .child(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_room_summary_explicitly_separates_readers_and_replier() {
        let summary = build_group_room_target_summary(
            "room-1",
            "릴리즈 점검",
            vec!["PR 리뷰".to_string(), "UI 디자인".to_string()],
            "PR 리뷰".to_string(),
        );

        assert_eq!(summary.recipient_label, "릴리즈 점검");
        assert_eq!(summary.audience_label, "PR 리뷰, UI 디자인 모두에게 공개");
        assert_eq!(summary.replier_label, "답장: PR 리뷰");
        assert!(!summary.can_clear_target);
    }

    #[test]
    fn group_audience_handles_zero_and_single_reader_cleanly() {
        let empty = build_group_audience_summary("빈 방", &[], "");
        assert_eq!(empty.readers_line, "참여 봇 없음");
        assert_eq!(empty.replier_line, "답장: 자동");

        let single =
            build_group_audience_summary("검토 방", &["분석 봇".to_string()], "답장: 모든 봇");
        assert_eq!(single.readers_line, "분석 봇에게 공개");
        assert_eq!(single.replier_line, "답장: 모든 봇");
    }

    #[test]
    fn home_and_project_summaries_preserve_neutral_fallback_and_readiness_guards() {
        let home = build_home_target_summary(None);
        assert_eq!(home.recipient_label, "홈 전체");
        assert!(!home.can_clear_target);
        assert_eq!(
            evaluate_pre_send_readiness(true, true, false, &home),
            PreSendReadiness::Ready
        );
        assert_eq!(
            evaluate_pre_send_readiness(false, true, false, &home),
            PreSendReadiness::BlockedOffline
        );
        assert_eq!(
            evaluate_pre_send_readiness(true, true, true, &home),
            PreSendReadiness::BlockedEstop
        );
        assert_eq!(
            evaluate_pre_send_readiness(true, false, false, &home),
            PreSendReadiness::BlockedHostHold
        );

        let stale = build_home_target_summary(Some(("p1", "새 작업 공간", true)));
        assert_eq!(stale.recipient_label, "다시 선택하세요 · 새 작업 공간");
        assert!(stale.can_clear_target);
        assert_eq!(
            evaluate_pre_send_readiness(true, true, false, &stale),
            PreSendReadiness::BlockedStaleTarget
        );

        let project = build_project_target_summary("p2", "새 작업 공간", Some("main"), false);
        assert_eq!(project.recipient_label, "새 작업 공간 · main");
        assert_eq!(project.replier_label, "답장: 프로젝트 담당자");
    }

    #[test]
    fn personal_bot_summary_and_changeable_cancellable_suggestion_never_auto_switch() {
        let bot = build_personal_bot_target_summary("b1", "정리 도우미", "메모 정리");
        assert_eq!(bot.recipient_label, "정리 도우미");
        assert_eq!(bot.audience_label, "정리 도우미 (1:1 대화)");
        assert_eq!(bot.replier_label, "답장: 정리 도우미");

        let mut suggestion = TargetSuggestion::new(
            PreSendTargetKind::ProjectPm {
                project_id: "p1".to_string(),
                stale_epoch: false,
            },
            "새 작업 공간".to_string(),
            "프로젝트 요청으로 제안됨".to_string(),
        );
        assert!(suggestion.is_active());

        suggestion.replace(
            PreSendTargetKind::PersonalBot {
                bot_id: "b1".to_string(),
            },
            "정리 도우미".to_string(),
            "사용자가 대상을 변경함".to_string(),
        );
        assert!(suggestion.is_active());
        assert_eq!(suggestion.display_name, "정리 도우미");

        suggestion.dismiss();
        assert!(!suggestion.is_active());
    }
}
