use std::rc::Rc;

use desk_protocol::{SelfImprovementProjectState, SelfImprovementProposal, SelfImprovementSettings};
use gpui::{
    App, ClickEvent, Div, FontWeight, SharedString, Window, div, prelude::*, px, rgb, rgba,
};

use crate::theme::{
    StatusTone, ThemePalette, danger_pill_colors, primary_action_style, radius, space, status_pill,
    transparent, type_scale,
};

pub(crate) const SELF_IMPROVEMENT_CARD_TITLE: &str = "자기 개선";
pub(crate) const SELF_IMPROVEMENT_CARD_SUBTITLE: &str =
    "완료된 작업 기록에서 반복 패턴과 리뷰 교훈을 초안으로 정리합니다. 실제 규칙·스킬 반영은 사람이 직접 확인합니다.";
pub(crate) const SELF_IMPROVEMENT_CAPTURE_TITLE: &str = "리뷰 교훈 수집";
pub(crate) const SELF_IMPROVEMENT_CAPTURE_CAPTION: &str =
    "검토 중 나온 반복 규칙을 초안 교훈 목록에 기록합니다. 실행 중인 작업에는 자동 적용되지 않습니다.";

pub(crate) fn self_improvement_setting_badge(
    settings: Option<&SelfImprovementSettings>,
) -> (&'static str, StatusTone) {
    match settings {
        None => ("설정 미확인", StatusTone::Idle),
        Some(s) if s.enabled => ("설정 켜짐", StatusTone::Done),
        Some(_) => ("설정 꺼짐", StatusTone::Idle),
    }
}

pub(crate) fn self_improvement_setting_label(
    settings: Option<&SelfImprovementSettings>,
) -> &'static str {
    self_improvement_setting_badge(settings).0
}

pub(crate) fn proposal_kind_badge(kind: &str) -> (&'static str, StatusTone) {
    match kind {
        "defect_or_design_change" => ("기반 설계 확인", StatusTone::Needs),
        "gate_first_note" => ("검증 기준 참고", StatusTone::Running),
        "lx_experience_draft" => ("경험 초안", StatusTone::Needs),
        "subtract_lx_skill" => ("스킬 정리 제안", StatusTone::Idle),
        _ => ("검토 초안", StatusTone::Idle),
    }
}

pub(crate) fn is_proposal_review_held(proposal: &SelfImprovementProposal) -> bool {
    proposal
        .model_observed
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .is_empty()
        || proposal.review_status == "inconclusive"
}

pub(crate) fn render_self_improvement_settings_card(
    settings: Option<&SelfImprovementSettings>,
    busy: bool,
    error: Option<&str>,
    palette: &'static ThemePalette,
    on_toggle_enabled: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_toggle_capture: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let enabled = settings.is_some_and(|s| s.enabled);
    let capture_review_lessons = settings.is_some_and(|s| s.capture_review_lessons);
    let disabled = busy || settings.is_none();
    let (status_label, status_tone) = self_improvement_setting_badge(settings);
    let status_badge = status_pill(palette, "●", status_label, status_tone);

    let (enable_bg, enable_fg) = primary_action_style(palette, !disabled);
    let toggle_button = div()
        .id("settings-toggle-self-improvement")
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(if enabled {
            rgb(palette.surface_elevated)
        } else {
            enable_bg
        })
        .when(!disabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.shadow(palette.lift_2()))
                .active(|s| s.shadow(palette.lift_1()))
        })
        .when(disabled, |d| d.opacity(0.6))
        .border_1()
        .border_color(if enabled {
            rgba(palette.border_strong)
        } else {
            transparent()
        })
        .shadow(palette.lift_1())
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if enabled {
            rgb(palette.text_primary)
        } else {
            enable_fg
        })
        .on_click(on_toggle_enabled)
        .child(if enabled {
            "자기 개선 끄기"
        } else {
            "자기 개선 켜기"
        });

    let mut card = div()
        .relative()
        .w_full()
        .max_w(px(760.0))
        .flex_shrink_0()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.surface_card))
        .border_1()
        .border_color(rgba(palette.border_subtle))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S3U))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(220.0))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .text_size(px(type_scale::BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.text_primary))
                                        .child(SELF_IMPROVEMENT_CARD_TITLE),
                                )
                                .child(status_badge),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.text_tertiary))
                                .child(SELF_IMPROVEMENT_CARD_SUBTITLE),
                        ),
                )
                .child(toggle_button),
        );

    if enabled {
        let capture_toggle = div()
            .id("settings-toggle-self-improvement-capture")
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S3U))
            .py(px(space::S1U))
            .rounded(px(radius::PILL))
            .bg(if capture_review_lessons {
                palette.tint_bg(palette.done)
            } else {
                rgb(palette.surface_elevated)
            })
            .border_1()
            .border_color(if capture_review_lessons {
                palette.tint_border(palette.done)
            } else {
                rgba(palette.border_strong)
            })
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .hover(|s| s.shadow(palette.lift_2()))
                    .active(|s| s.shadow(palette.lift_1()))
            })
            .when(disabled, |d| d.opacity(0.6))
            .text_size(px(type_scale::XS2))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if capture_review_lessons {
                rgb(palette.done)
            } else {
                rgb(palette.text_secondary)
            })
            .on_click(on_toggle_capture)
            .child(if capture_review_lessons { "켜짐" } else { "꺼짐" });

        card = card
            .child(div().w_full().h(px(1.0)).bg(rgba(palette.line)))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S3U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.text_primary))
                                    .child(SELF_IMPROVEMENT_CAPTURE_TITLE),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.text_tertiary))
                                    .child(SELF_IMPROVEMENT_CAPTURE_CAPTION),
                            ),
                    )
                    .child(capture_toggle),
            );
    }

    if let Some(err_text) = error {
        card = card.child(
            div()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg)
                .child(err_text.to_string()),
        );
    }

    card
}

pub(crate) type SelfImprovementActionCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub(crate) type SelfImprovementRefreshCallback = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct SelfImprovementSectionActions {
    pub on_refresh: SelfImprovementRefreshCallback,
    pub on_dismiss_proposal: SelfImprovementActionCallback,
    pub on_copy_draft: SelfImprovementActionCallback,
    pub on_forget_lesson: SelfImprovementActionCallback,
}

pub(crate) fn render_self_improvement_project_section(
    state: &SelfImprovementProjectState,
    palette: &'static ThemePalette,
    actions: &SelfImprovementSectionActions,
) -> Div {
    let active_proposals: Vec<&SelfImprovementProposal> = state
        .proposals
        .iter()
        .filter(|p| p.status != "dismissed")
        .collect();
    let on_refresh = Rc::clone(&actions.on_refresh);

    let mut container = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.surface_card))
        .border_1()
        .border_color(rgba(palette.border_subtle))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .text_size(px(type_scale::BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.text_primary))
                                .child("자기 개선 초안 및 교훈"),
                        )
                        .child(status_pill(
                            palette,
                            "●",
                            if state.settings.enabled {
                                "초안 대기"
                            } else {
                                "설정 꺼짐"
                            },
                            if state.settings.enabled {
                                StatusTone::Needs
                            } else {
                                StatusTone::Idle
                            },
                        )),
                )
                .child(
                    div()
                        .id("si-refresh-proposals")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_elevated))
                        .border_1()
                        .border_color(rgba(palette.border_strong))
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.text_primary))
                        .on_click(move |_, window, cx| {
                            on_refresh(window, cx);
                        })
                        .child("새로고침"),
                ),
        );

    let mut proposals_col = div().w_full().flex().flex_col().gap(px(space::S2U));
    if active_proposals.is_empty() {
        proposals_col = proposals_col.child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.surface_elevated))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_tertiary))
                .child("아직 정리된 개선 초안이 없습니다."),
        );
    } else {
        for (idx, proposal) in active_proposals.iter().enumerate() {
            let (kind_label, kind_tone) = proposal_kind_badge(&proposal.kind);
            let held = is_proposal_review_held(proposal);
            let copy_id = proposal.id.clone();
            let dismiss_id = proposal.id.clone();
            let on_copy = Rc::clone(&actions.on_copy_draft);
            let on_dismiss = Rc::clone(&actions.on_dismiss_proposal);

            let mut header_badges = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1U))
                .child(status_pill(palette, "•", kind_label, kind_tone));
            if held {
                header_badges =
                    header_badges.child(status_pill(palette, "!", "판정 보류", StatusTone::Needs));
            }

            let mut row = div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.surface_elevated))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(header_badges)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S1U))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("si-copy-draft-{idx}")))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .px(px(space::S2U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.surface_card))
                                        .border_1()
                                        .border_color(rgba(palette.border_strong))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.text_primary))
                                        .on_click(move |_, window, cx| {
                                            on_copy(copy_id.clone(), window, cx);
                                        })
                                        .child("초안 복사"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("si-dismiss-{idx}")))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .px(px(space::S2U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.surface_card))
                                        .border_1()
                                        .border_color(rgba(palette.border_subtle))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.text_secondary))
                                        .on_click(move |_, window, cx| {
                                            on_dismiss(dismiss_id.clone(), window, cx);
                                        })
                                        .child("숨기기"),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.text_primary))
                        .child(proposal.lesson.clone()),
                );

            if !proposal.remove_when.trim().is_empty() {
                row = row.child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.text_tertiary))
                        .child(format!("정리 기준: {}", proposal.remove_when)),
                );
            }
            proposals_col = proposals_col.child(row);
        }
    }

    container = container
        .child(proposals_col)
        .child(div().w_full().h(px(1.0)).bg(rgba(palette.line)))
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.text_primary))
                .child("기록된 교훈"),
        );

    if state.lessons.is_empty() {
        container = container.child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.surface_elevated))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_tertiary))
                .child("저장된 리뷰 교훈이 없습니다."),
        );
    } else {
        for (idx, lesson) in state.lessons.iter().enumerate() {
            let lid = lesson.id.clone();
            let on_forget = Rc::clone(&actions.on_forget_lesson);
            container = container.child(
                div()
                    .w_full()
                    .p(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.surface_elevated))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.0))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.text_primary))
                            .child(lesson.text.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("si-forget-lesson-{idx}")))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.surface_card))
                            .border_1()
                            .border_color(rgba(palette.border_subtle))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.text_secondary))
                            .on_click(move |_, window, cx| {
                                on_forget(lid.clone(), window, cx);
                            })
                            .child("잊기"),
                    ),
            );
        }
    }

    container
}

#[cfg(test)]
mod tests {
    use desk_protocol::{SelfImprovementLesson, SelfImprovementProjectState};

    use super::*;
    use crate::theme::ThemeMode;

    #[test]
    fn self_improvement_setting_badge_uses_green_done_tone_only_when_enabled() {
        assert_eq!(self_improvement_setting_badge(None), ("설정 미확인", StatusTone::Idle));
        assert_eq!(
            self_improvement_setting_badge(Some(&SelfImprovementSettings {
                enabled: false,
                capture_review_lessons: false,
                proposal_mode: "draft_only".to_string(),
            })),
            ("설정 꺼짐", StatusTone::Idle)
        );
        assert_eq!(
            self_improvement_setting_badge(Some(&SelfImprovementSettings {
                enabled: true,
                capture_review_lessons: true,
                proposal_mode: "draft_only".to_string(),
            })),
            ("설정 켜짐", StatusTone::Done)
        );
        assert_ne!(proposal_kind_badge("lx_experience_draft").1, StatusTone::Done);
    }

    #[test]
    fn primary_ui_copy_excludes_forbidden_protocol_jargon() {
        let all_copy = [
            SELF_IMPROVEMENT_CARD_TITLE,
            SELF_IMPROVEMENT_CARD_SUBTITLE,
            SELF_IMPROVEMENT_CAPTURE_TITLE,
            SELF_IMPROVEMENT_CAPTURE_CAPTION,
            proposal_kind_badge("defect_or_design_change").0,
            proposal_kind_badge("gate_first_note").0,
            proposal_kind_badge("lx_experience_draft").0,
            proposal_kind_badge("subtract_lx_skill").0,
        ]
        .join(" ");

        for forbidden in ["G7", "DC-1b", "af-retro-proposals/1", "model_observed", "remove_when"] {
            assert!(
                !all_copy.contains(forbidden),
                "Primary UI copy must not expose '{forbidden}'"
            );
        }
    }

    #[test]
    fn dark_and_light_themes_render_settings_card_and_project_section_cleanly() {
        let enabled_settings = SelfImprovementSettings {
            enabled: true,
            capture_review_lessons: true,
            proposal_mode: "draft_only".to_string(),
        };
        let state = SelfImprovementProjectState {
            project_id: "proj-1".to_string(),
            settings: enabled_settings.clone(),
            g7_promotion_blocked: true,
            max_allowed_stage: "proposed".to_string(),
            proposals: vec![SelfImprovementProposal {
                id: "prop-1".to_string(),
                project_id: "proj-1".to_string(),
                kind: "lx_experience_draft".to_string(),
                device_class: "B".to_string(),
                status: "proposed".to_string(),
                max_allowed_stage: "proposed".to_string(),
                cue: "Rust API 작업 시".to_string(),
                lesson: "저장 전 입력을 검증합니다.".to_string(),
                evidence: vec!["2회 재작업".to_string()],
                remove_when: "5회 연속 통과".to_string(),
                model_observed: None,
                review_status: "inconclusive".to_string(),
                target_path: Some(".agent-flow/lessons/lx-test/EXPERIENCE.md".to_string()),
                suggested_command: None,
                created_at: "2026-12-02T00:00:00Z".to_string(),
                updated_at: "2026-12-02T00:00:00Z".to_string(),
            }],
            lessons: vec![SelfImprovementLesson {
                id: "lesson-1".to_string(),
                project_id: "proj-1".to_string(),
                key: "si_abc".to_string(),
                text: "변경 후 테스트를 실행합니다.".to_string(),
                source_ref: None,
                created_at: "2026-12-02T00:00:00Z".to_string(),
                last_seen_at: "2026-12-02T00:00:00Z".to_string(),
            }],
        };
        assert!(is_proposal_review_held(&state.proposals[0]));

        let actions = SelfImprovementSectionActions {
            on_refresh: Rc::new(|_, _| {}),
            on_dismiss_proposal: Rc::new(|_, _, _| {}),
            on_copy_draft: Rc::new(|_, _, _| {}),
            on_forget_lesson: Rc::new(|_, _, _| {}),
        };

        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            assert_ne!(palette.done, palette.idle);
            let _card = render_self_improvement_settings_card(
                Some(&enabled_settings),
                false,
                None,
                palette,
                |_, _, _| {},
                |_, _, _| {},
            );
            let _section = render_self_improvement_project_section(&state, palette, &actions);
        }
    }

    #[test]
    fn capture_toggle_and_refresh_section_reflect_enabled_and_disabled_states() {
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let off_settings = SelfImprovementSettings {
            enabled: true,
            capture_review_lessons: false,
            proposal_mode: "draft_only".to_string(),
        };
        let on_settings = SelfImprovementSettings {
            enabled: true,
            capture_review_lessons: true,
            proposal_mode: "draft_only".to_string(),
        };
        let _card_off = render_self_improvement_settings_card(
            Some(&off_settings),
            false,
            None,
            palette,
            |_, _, _| {},
            |_, _, _| {},
        );
        let _card_on = render_self_improvement_settings_card(
            Some(&on_settings),
            false,
            None,
            palette,
            |_, _, _| {},
            |_, _, _| {},
        );
        let state = SelfImprovementProjectState {
            project_id: "proj-1".to_string(),
            settings: on_settings,
            g7_promotion_blocked: true,
            max_allowed_stage: "proposed".to_string(),
            proposals: Vec::new(),
            lessons: vec![SelfImprovementLesson {
                id: "lesson-1".to_string(),
                project_id: "proj-1".to_string(),
                key: "si_key".to_string(),
                text: "리뷰 지적 전 계약을 먼저 확인합니다.".to_string(),
                source_ref: Some("retro:review_contract_drift".to_string()),
                created_at: "2026-12-07T00:00:00Z".to_string(),
                last_seen_at: "2026-12-07T00:00:00Z".to_string(),
            }],
        };
        let actions = SelfImprovementSectionActions {
            on_refresh: Rc::new(|_, _| {}),
            on_dismiss_proposal: Rc::new(|_, _, _| {}),
            on_copy_draft: Rc::new(|_, _, _| {}),
            on_forget_lesson: Rc::new(|_, _, _| {}),
        };
        let _section = render_self_improvement_project_section(&state, palette, &actions);
    }
}
