use crate::ui_components::render_wrap_row_between;
use std::rc::Rc;

use desk_protocol::{
    SelfImprovementProjectState, SelfImprovementProposal, SelfImprovementSettings,
};
use gpui::{
    App, ClickEvent, Div, FontWeight, SharedString, Window, div, prelude::*, px, rgb, rgba,
};

use crate::theme::{
    StatusTone, ThemePalette, danger_pill_colors, primary_action_style, radius, space, status_pill,
    transparent, type_scale,
};

pub(crate) const SELF_IMPROVEMENT_CARD_TITLE: &str = "자기 개선";
pub(crate) const SELF_IMPROVEMENT_CARD_SUBTITLE: &str = "완료된 작업 기록에서 반복 패턴과 리뷰 교훈을 초안으로 정리합니다. 실제 규칙·스킬 반영은 사람이 직접 확인합니다.";
pub(crate) const SELF_IMPROVEMENT_CAPTURE_TITLE: &str = "리뷰 교훈 수집";
pub(crate) const SELF_IMPROVEMENT_CAPTURE_CAPTION: &str = "검토 중 나온 반복 규칙을 초안 교훈 목록에 기록합니다. 실행 중인 작업에는 자동 적용되지 않습니다.";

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
            .child(if capture_review_lessons {
                "켜짐"
            } else {
                "꺼짐"
            });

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

pub(crate) const MAX_LESSON_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LessonAddBlockReason {
    Archived,
    ReadOnly,
    SettingsLoading,
    SettingsUnavailable,
    SelfImprovementDisabled,
    CaptureDisabled,
}

impl LessonAddBlockReason {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Archived => "보관한 프로젝트라 배운 것을 적을 수 없습니다.",
            Self::ReadOnly => "읽기 전용 상태라 배운 것을 적을 수 없습니다.",
            Self::SettingsLoading => "설정을 확인하는 중입니다. 잠시 후 다시 시도해 주세요.",
            Self::SettingsUnavailable => {
                "설정을 불러오지 못해 배운 것을 적을 수 없습니다. 다시 시도해 주세요."
            }
            Self::SelfImprovementDisabled => {
                "자기 개선이 꺼져 있어 배운 것을 적을 수 없습니다. 먼저 켜 주세요."
            }
            Self::CaptureDisabled => {
                "리뷰 교훈 수집이 꺼져 있어 배운 것을 적을 수 없습니다. 먼저 켜 주세요."
            }
        }
    }
}

pub(crate) fn lesson_add_block_reason(
    settings: Option<&SelfImprovementSettings>,
    settings_load_failed: bool,
    read_only: bool,
    archived: bool,
) -> Option<LessonAddBlockReason> {
    if archived {
        Some(LessonAddBlockReason::Archived)
    } else if read_only {
        Some(LessonAddBlockReason::ReadOnly)
    } else {
        match settings {
            None if settings_load_failed => Some(LessonAddBlockReason::SettingsUnavailable),
            None => Some(LessonAddBlockReason::SettingsLoading),
            Some(s) if !s.enabled => Some(LessonAddBlockReason::SelfImprovementDisabled),
            Some(s) if !s.capture_review_lessons => Some(LessonAddBlockReason::CaptureDisabled),
            Some(_) => None,
        }
    }
}

pub(crate) struct SelfImprovementLessonAddView<'a> {
    pub open: bool,
    pub busy: bool,
    pub can_submit: bool,
    pub char_count: usize,
    pub block_reason: Option<LessonAddBlockReason>,
    pub error: Option<&'a str>,
    pub notice: Option<&'a str>,
    pub input: Option<gpui::AnyElement>,
    pub draft_preview: Option<&'a str>,
}

pub(crate) struct SelfImprovementSectionActions {
    pub on_refresh: SelfImprovementRefreshCallback,
    pub on_dismiss_proposal: SelfImprovementActionCallback,
    pub on_copy_draft: SelfImprovementActionCallback,
    pub on_forget_lesson: SelfImprovementActionCallback,
    pub on_toggle_lesson_add: SelfImprovementRefreshCallback,
    pub on_submit_lesson_add: SelfImprovementRefreshCallback,
    pub on_cancel_lesson_add: SelfImprovementRefreshCallback,
}

pub(crate) fn render_self_improvement_lesson_blocked_notice(
    reason: LessonAddBlockReason,
    palette: &'static ThemePalette,
) -> gpui::Stateful<Div> {
    div()
        .id("si-lesson-add-blocked")
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.surface_elevated))
        .border_1()
        .border_color(rgba(palette.border_subtle))
        .text_size(px(type_scale::XS2))
        .text_color(rgb(palette.text_secondary))
        .child(reason.message())
}

fn self_improvement_skip_notice(state: &SelfImprovementProjectState) -> Option<String> {
    if !state.skipped && state.status.as_deref() != Some("skipped") {
        return None;
    }
    let server_text = state
        .notice
        .as_deref()
        .or(state.message.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(text) = server_text {
        return Some(text.to_string());
    }
    let fallback = match state.reason_code.as_deref() {
        Some("general_project") => {
            "일반 프로젝트라 코드 점검은 건너뛰었어요. 기록과 문서는 점검할 수 있어요."
        }
        Some("mixed_scope_unenforceable") => {
            "혼합 프로젝트라 저장소 전체 코드 점검은 건너뛰었어요. 허용 범위가 강제되는 작업만 실행할 수 있어요."
        }
        Some("git_unavailable") => {
            "Git 저장소를 확인할 수 없어 코드 점검은 건너뛰었어요. Git을 초기화하거나 저장소 폴더를 연결한 뒤 다시 시도해 주세요."
        }
        Some("outside_code_scope") => "허용된 코드 범위 밖의 변경이라 코드 점검을 건너뛰었어요.",
        _ => "현재 프로젝트에서는 자동 코드 점검을 건너뛰어요.",
    };
    Some(fallback.to_string())
}

pub(crate) fn render_self_improvement_project_section(
    state: &SelfImprovementProjectState,
    lesson_add: SelfImprovementLessonAddView<'_>,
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
            render_wrap_row_between()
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
                    render_wrap_row_between().child(header_badges).child(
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

    let on_toggle_lesson_add = Rc::clone(&actions.on_toggle_lesson_add);
    let on_submit_lesson_add = Rc::clone(&actions.on_submit_lesson_add);
    let on_cancel_lesson_add = Rc::clone(&actions.on_cancel_lesson_add);
    let add_disabled = lesson_add.block_reason.is_some() || lesson_add.busy;
    let over_limit = lesson_add.char_count > MAX_LESSON_CHARS;
    let submit_disabled = lesson_add.block_reason.is_some()
        || lesson_add.busy
        || !lesson_add.can_submit
        || over_limit;
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let (submit_bg, submit_fg) = primary_action_style(palette, !submit_disabled);

    if let Some(skip_text) = self_improvement_skip_notice(state) {
        container = container.child(
            div()
                .id("si-code-check-skipped")
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.surface_elevated))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_secondary))
                .child(skip_text),
        );
    }

    container = container
        .child(proposals_col)
        .child(div().w_full().h(px(1.0)).bg(rgba(palette.line)))
        .child(
            render_wrap_row_between()
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.text_primary))
                        .child("기록된 교훈"),
                )
                .child(
                    div()
                        .id("si-lesson-add-toggle")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_elevated))
                        .border_1()
                        .border_color(rgba(palette.border_strong))
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.text_primary))
                        .when(add_disabled, |d| d.opacity(0.6))
                        .when(!add_disabled, |d| {
                            d.cursor_pointer().on_click(move |_, window, cx| {
                                on_toggle_lesson_add(window, cx);
                            })
                        })
                        .child("배운 것 적기"),
                ),
        );

    if let Some(reason) = lesson_add.block_reason {
        container = container.child(
            div()
                .id("si-lesson-add-blocked")
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.surface_elevated))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_secondary))
                .child(reason.message()),
        );
    }

    let over_limit = lesson_add.char_count > MAX_LESSON_CHARS;
    if lesson_add.open {
        let mut form = div()
            .id("si-lesson-add-form")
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
                render_wrap_row_between()
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.text_secondary))
                            .child("배운 것"),
                    )
                    .child(
                        div()
                            .id("si-lesson-char-count")
                            .text_size(px(type_scale::XS2))
                            .text_color(if over_limit {
                                danger_fg
                            } else {
                                rgb(palette.text_tertiary)
                            })
                            .child(format!("{}/{MAX_LESSON_CHARS}", lesson_add.char_count)),
                    ),
            );
        if let Some(input) = lesson_add.input {
            form = form.child(div().w_full().flex().child(input));
        } else if let Some(preview) = lesson_add.draft_preview {
            form = form.child(
                div()
                    .id("si-lesson-draft-preview")
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .opacity(0.7)
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.text_secondary))
                    .child(if preview.is_empty() {
                        "예: 배포는 오전에만".to_string()
                    } else {
                        preview.to_string()
                    }),
            );
        } else {
            form = form.child(
                div()
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.text_tertiary))
                    .child("예: 배포는 오전에만"),
            );
        }
        if over_limit {
            form = form.child(
                div()
                    .id("si-lesson-add-limit-error")
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(format!("{MAX_LESSON_CHARS}자 이하로 적어 주세요.")),
            );
        }
        if let Some(err) = lesson_add.error {
            form = form.child(
                div()
                    .id("si-lesson-add-error")
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }
        if let Some(notice) = lesson_add.notice {
            form = form.child(
                div()
                    .id("si-lesson-add-notice")
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.text_secondary))
                    .child(notice.to_string()),
            );
        }
        form = form.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .id("si-lesson-add-submit")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(submit_bg)
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(submit_fg)
                        .when(submit_disabled, |d| d.opacity(0.6))
                        .when(!submit_disabled, |d| {
                            d.cursor_pointer().on_click(move |_, window, cx| {
                                on_submit_lesson_add(window, cx);
                            })
                        })
                        .child(if lesson_add.busy {
                            "저장 중…"
                        } else {
                            "적기"
                        }),
                )
                .child(
                    div()
                        .id("si-lesson-add-cancel")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_card))
                        .border_1()
                        .border_color(rgba(palette.border_strong))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.text_primary))
                        .when(lesson_add.busy, |d| d.opacity(0.6))
                        .when(!lesson_add.busy, |d| {
                            d.cursor_pointer().on_click(move |_, window, cx| {
                                on_cancel_lesson_add(window, cx);
                            })
                        })
                        .child("취소"),
                ),
        );
        container = container.child(form);
    } else if let Some(notice) = lesson_add.notice {
        container = container.child(
            div()
                .id("si-lesson-add-notice")
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.surface_elevated))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_secondary))
                .child(notice.to_string()),
        );
    }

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
            let is_manual = lesson.source_ref.as_deref() == Some("manual");
            let forget_disabled = lesson_add.block_reason == Some(LessonAddBlockReason::Archived)
                || lesson_add.block_reason == Some(LessonAddBlockReason::ReadOnly);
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
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.text_primary))
                                    .child(lesson.text.clone()),
                            )
                            .when(is_manual, |d| {
                                d.child(status_pill(palette, "•", "내가 적음", StatusTone::Idle))
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("si-forget-lesson-{idx}")))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.surface_card))
                            .border_1()
                            .border_color(rgba(palette.border_subtle))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.text_secondary))
                            .when(forget_disabled, |d| d.opacity(0.6))
                            .when(!forget_disabled, |d| {
                                d.cursor_pointer().on_click(move |_, window, cx| {
                                    on_forget(lid.clone(), window, cx);
                                })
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
    use super::*;

    #[test]
    fn self_improvement_setting_badge_uses_green_done_tone_only_when_enabled() {
        assert_eq!(
            self_improvement_setting_badge(None),
            ("설정 미확인", StatusTone::Idle)
        );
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
        assert_ne!(
            proposal_kind_badge("lx_experience_draft").1,
            StatusTone::Done
        );
    }

    #[test]
    fn inconclusive_review_status_holds_proposal() {
        let proposal = SelfImprovementProposal {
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
        };
        assert!(is_proposal_review_held(&proposal));
    }

    #[test]
    fn lesson_add_block_reason_prioritizes_archived_and_read_only_over_settings() {
        let on = SelfImprovementSettings {
            enabled: true,
            capture_review_lessons: true,
            proposal_mode: "draft_only".to_string(),
        };
        let capture_off = SelfImprovementSettings {
            enabled: true,
            capture_review_lessons: false,
            proposal_mode: "draft_only".to_string(),
        };
        let disabled = SelfImprovementSettings::default();
        assert_eq!(
            lesson_add_block_reason(Some(&on), false, false, false),
            None
        );
        assert_eq!(
            lesson_add_block_reason(None, false, false, false),
            Some(LessonAddBlockReason::SettingsLoading)
        );
        assert_eq!(
            lesson_add_block_reason(None, true, false, false),
            Some(LessonAddBlockReason::SettingsUnavailable)
        );
        assert_eq!(
            lesson_add_block_reason(Some(&disabled), false, false, false),
            Some(LessonAddBlockReason::SelfImprovementDisabled)
        );
        assert_eq!(
            lesson_add_block_reason(Some(&capture_off), false, false, false),
            Some(LessonAddBlockReason::CaptureDisabled)
        );
        assert_eq!(
            lesson_add_block_reason(Some(&disabled), false, true, false),
            Some(LessonAddBlockReason::ReadOnly)
        );
        assert_eq!(
            lesson_add_block_reason(Some(&disabled), false, true, true),
            Some(LessonAddBlockReason::Archived)
        );
    }
}
