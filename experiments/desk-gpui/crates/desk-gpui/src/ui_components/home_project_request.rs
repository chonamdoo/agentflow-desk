use std::sync::Arc;

use desk_protocol::{
    ConfirmHomeProjectRequestBody, HomeProjectCandidate, HomeProjectRequestResponse,
};
use gpui::{
    Div, FontWeight, Hsla, InteractiveElement, ParentElement, SharedString, Styled, div,
    prelude::*, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{StatusTone, ThemePalette, radius, type_scale};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HomeProjectTarget {
    pub(crate) project_id: String,
    pub(crate) project_name: String,
    pub(crate) target_epoch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedHomeProjectDirective {
    pub(crate) project_name: String,
    pub(crate) content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum HomeProjectRequestUiState {
    #[default]
    Idle,
    Sending {
        target_label: String,
        content: String,
    },
    Ambiguous {
        binding_id: String,
        reason: String,
        content: String,
        candidates: Vec<HomeProjectCandidate>,
        confirming_project_id: Option<String>,
        error: Option<String>,
    },
    Delivered {
        binding_id: String,
        project_id: String,
        project_name: String,
        session_id: String,
        content: String,
    },
    Failed {
        target_label: String,
        content: String,
        message: String,
    },
}

impl HomeProjectRequestUiState {
    pub(crate) fn begin_send(&mut self, target_label: String, content: String) {
        *self = Self::Sending {
            target_label,
            content,
        };
    }

    pub(crate) fn apply_request_result(
        &mut self,
        target_label: String,
        content: String,
        result: Result<HomeProjectRequestResponse, String>,
        resolve_project_name: impl Fn(&str) -> Option<String>,
    ) {
        match result {
            Ok(HomeProjectRequestResponse::DirectRouted {
                binding_id,
                project_id,
                session_id,
                ..
            }) => {
                let project_name = resolve_project_name(&project_id).unwrap_or(target_label);
                *self = Self::Delivered {
                    binding_id,
                    project_id,
                    project_name,
                    session_id,
                    content,
                };
            }
            Ok(HomeProjectRequestResponse::AmbiguousProjectTarget {
                binding_id,
                reason,
                candidates,
                ..
            }) => {
                *self = Self::Ambiguous {
                    binding_id,
                    reason,
                    content,
                    candidates,
                    confirming_project_id: None,
                    error: None,
                };
            }
            Err(message) => {
                *self = Self::Failed {
                    target_label,
                    content,
                    message: format_home_project_request_error_ko(&message),
                };
            }
        }
    }

    pub(crate) fn begin_confirm(
        &mut self,
        project_id: &str,
    ) -> Option<(String, ConfirmHomeProjectRequestBody)> {
        let Self::Ambiguous {
            binding_id,
            content,
            candidates,
            confirming_project_id,
            error,
            ..
        } = self
        else {
            return None;
        };
        if confirming_project_id.is_some() {
            return None;
        }
        let candidate = candidates.iter().find(|c| c.project_id == project_id)?;
        *confirming_project_id = Some(candidate.project_id.clone());
        *error = None;
        Some((
            binding_id.clone(),
            ConfirmHomeProjectRequestBody {
                content: Some(content.clone()),
                target_project_id: candidate.project_id.clone(),
                target_epoch: candidate.target_epoch.clone(),
            },
        ))
    }

    pub(crate) fn apply_confirm_result(
        &mut self,
        binding_id: &str,
        result: Result<HomeProjectRequestResponse, String>,
        resolve_project_name: impl Fn(&str) -> Option<String>,
    ) {
        let Self::Ambiguous {
            binding_id: current_binding,
            content,
            candidates,
            confirming_project_id,
            error,
            ..
        } = self
        else {
            return;
        };
        if current_binding != binding_id {
            return;
        }
        let original_content = content.clone();
        match result {
            Ok(HomeProjectRequestResponse::DirectRouted {
                binding_id: next_binding_id,
                project_id,
                session_id,
                ..
            }) => {
                let fallback_name = candidates
                    .iter()
                    .find(|c| c.project_id == project_id)
                    .map(|c| c.project_name.clone())
                    .unwrap_or_else(|| project_id.clone());
                let project_name = resolve_project_name(&project_id).unwrap_or(fallback_name);
                *self = Self::Delivered {
                    binding_id: next_binding_id,
                    project_id,
                    project_name,
                    session_id,
                    content: original_content,
                };
            }
            Ok(HomeProjectRequestResponse::AmbiguousProjectTarget {
                binding_id: next_binding_id,
                reason,
                candidates: next_candidates,
                ..
            }) => {
                *self = Self::Ambiguous {
                    binding_id: next_binding_id,
                    reason,
                    content: original_content,
                    candidates: next_candidates,
                    confirming_project_id: None,
                    error: None,
                };
            }
            Err(message) => {
                *confirming_project_id = None;
                *error = Some(format_home_project_request_error_ko(&message));
            }
        }
    }

    pub(crate) fn dismiss(&mut self) {
        *self = Self::Idle;
    }
}

pub(crate) fn parse_home_project_directive(text: &str) -> Option<ParsedHomeProjectDirective> {
    let trimmed = text.trim();
    let rest = trimmed
        .strip_prefix("/pm ")
        .or_else(|| trimmed.strip_prefix("/project "))?
        .trim();
    if rest.is_empty() {
        return None;
    }
    let first = rest.chars().next()?;
    if first == '"' || first == '\'' {
        let after_open = &rest[first.len_utf8()..];
        let close_idx = after_open.find(first)?;
        let project_name = after_open[..close_idx].trim();
        let content = after_open[close_idx + first.len_utf8()..].trim();
        if project_name.is_empty() || content.is_empty() {
            return None;
        }
        return Some(ParsedHomeProjectDirective {
            project_name: project_name.to_string(),
            content: content.to_string(),
        });
    }
    let split_idx = rest.find(char::is_whitespace)?;
    let project_name = rest[..split_idx].trim();
    let content = rest[split_idx..].trim();
    if project_name.is_empty() || content.is_empty() {
        return None;
    }
    Some(ParsedHomeProjectDirective {
        project_name: project_name.to_string(),
        content: content.to_string(),
    })
}

pub(crate) fn ambiguity_reason_label_ko(reason: &str) -> &'static str {
    match reason {
        "multiple_matches" => {
            "같은 이름의 프로젝트가 여러 개 있어요. 요청을 전달할 프로젝트를 선택해 주세요."
        }
        "released_name" => "이미 정리된 프로젝트 이름이에요. 활성 프로젝트 중에서 선택해 주세요.",
        _ => "일치하는 프로젝트를 찾지 못했어요. 요청을 전달할 프로젝트를 아래에서 선택해 주세요.",
    }
}

pub(crate) fn format_home_project_request_error_ko(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("estop_active") {
        return "전체 정지가 켜져 있어 요청을 전달할 수 없어요. 정지를 해제한 뒤 다시 시도해 주세요."
            .to_string();
    }
    if lower.contains("target_epoch_mismatch") {
        return "프로젝트 상태가 바뀌어 요청을 전달하지 못했어요. 목록을 확인한 뒤 다시 시도해 주세요."
            .to_string();
    }
    if lower.contains("binding_already_consumed") || lower.contains("binding_not_pending") {
        return "이미 처리된 요청이에요. 새 요청을 다시 보내 주세요.".to_string();
    }
    if lower.contains("raw_sha256_mismatch") {
        return "원래 요청 내용과 달라 확인하지 못했어요. 다시 요청해 주세요.".to_string();
    }
    if lower.contains("target_not_candidate") {
        return "선택한 프로젝트가 후보 목록에 없어요. 후보 중에서 다시 선택해 주세요.".to_string();
    }
    if lower.contains("project_not_found") {
        return "대상 프로젝트를 찾지 못했어요. 활성 프로젝트인지 확인해 주세요.".to_string();
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "요청을 처리하지 못했어요.".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn render_home_target_bar(
    targets: &[HomeProjectTarget],
    selected_project_id: Option<&str>,
    palette: &ThemePalette,
    on_select: Arc<dyn Fn(Option<HomeProjectTarget>) + Send + Sync>,
) -> Div {
    let mut row = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0));

    row = row.child(
        div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_size(px(type_scale::XS2))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.fg3))
            .child("PM 직접 요청 대상"),
    );

    let all_selected = selected_project_id.is_none();
    let (all_fg, all_bg, all_border) = if all_selected {
        palette.badge_colors(StatusTone::Running)
    } else {
        (
            Hsla::from(rgb(palette.fg2)),
            rgb(palette.s2),
            rgba(palette.line),
        )
    };
    let on_clear = Arc::clone(&on_select);
    row = row.child(
        div()
            .id("home-pm-target-all")
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(9.0))
            .py(px(3.5))
            .rounded(px(radius::PILL))
            .bg(all_bg)
            .hover(|s| s.bg(rgb(palette.s3)))
            .border_1()
            .border_color(all_border)
            .text_size(px(type_scale::XS2))
            .font_weight(FontWeight::MEDIUM)
            .text_color(all_fg)
            .cursor_pointer()
            .on_click(move |_, _, _| on_clear(None))
            .child("홈 전체"),
    );

    for (ix, target) in targets.iter().enumerate() {
        let is_selected = selected_project_id == Some(target.project_id.as_str());
        let (fg, bg, border) = if is_selected {
            palette.badge_colors(StatusTone::Running)
        } else {
            (
                Hsla::from(rgb(palette.fg2)),
                rgb(palette.s2),
                rgba(palette.line),
            )
        };
        let on_pick = Arc::clone(&on_select);
        let target_clone = target.clone();
        row = row.child(
            div()
                .id(("home-pm-target-chip", ix))
                .flex_shrink_0()
                .whitespace_nowrap()
                .flex()
                .items_center()
                .gap(px(4.5))
                .px(px(9.0))
                .py(px(3.5))
                .rounded(px(radius::PILL))
                .bg(bg)
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(border)
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .cursor_pointer()
                .on_click(move |_, _, _| {
                    if is_selected {
                        on_pick(None);
                    } else {
                        on_pick(Some(target_clone.clone()));
                    }
                })
                .child(icon_svg(IconName::Folder, 11.0, fg))
                .child(SharedString::from(target.project_name.clone())),
        );
    }

    row
}

pub(crate) fn render_home_project_request_card(
    state: &HomeProjectRequestUiState,
    palette: &ThemePalette,
    on_confirm: Arc<dyn Fn(String) + Send + Sync>,
    on_dismiss: Arc<dyn Fn() + Send + Sync>,
    on_open_project: Arc<dyn Fn(String) + Send + Sync>,
) -> Option<Div> {
    match state {
        HomeProjectRequestUiState::Idle => None,
        HomeProjectRequestUiState::Sending {
            target_label,
            content,
        } => {
            let (fg, bg, border) = palette.badge_colors(StatusTone::Running);
            Some(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(border)
                    .shadow(palette.lift_1())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(radius::PILL))
                                    .bg(bg)
                                    .text_size(px(type_scale::XS3))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child("요청 전달 중"),
                            )
                            .child(
                                div()
                                    .min_w(px(160.0))
                                    .flex_1()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!("{target_label} PM에게 요청 전달 중")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(SharedString::from(content.clone())),
                    ),
            )
        }
        HomeProjectRequestUiState::Ambiguous {
            reason,
            content,
            candidates,
            confirming_project_id,
            error,
            ..
        } => {
            let (fg, bg, border) = palette.badge_colors(StatusTone::Needs);
            let busy = confirming_project_id.is_some();
            let mut card = div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(border)
                .shadow(palette.lift_1());

            let dismiss_cb = Arc::clone(&on_dismiss);
            let mut dismiss_btn = div()
                .id("home-project-ambiguity-dismiss")
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .child("취소");
            if !busy {
                dismiss_btn = dismiss_btn
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .cursor_pointer()
                    .on_click(move |_, _, _| dismiss_cb());
            }

            card = card
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(radius::PILL))
                                .bg(bg)
                                .text_size(px(type_scale::XS3))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child("프로젝트 선택 필요"),
                        )
                        .child(dismiss_btn),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(palette.fg))
                        .child(ambiguity_reason_label_ko(reason)),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(SharedString::from(content.clone())),
                );

            if candidates.is_empty() {
                card = card.child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(
                            "선택할 수 있는 활성 프로젝트가 없어요. 먼저 프로젝트를 추가해 주세요.",
                        ),
                );
            } else {
                let mut buttons = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.0));
                for (ix, candidate) in candidates.iter().enumerate() {
                    let is_this_busy =
                        confirming_project_id.as_deref() == Some(candidate.project_id.as_str());
                    let label = if is_this_busy {
                        format!("{} 전달 중...", candidate.project_name)
                    } else {
                        candidate.project_name.clone()
                    };
                    let mut btn = div()
                        .id(("home-project-candidate-btn", ix))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(5.5))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if busy && !is_this_busy {
                            palette.fg3
                        } else {
                            palette.fg
                        }))
                        .child(icon_svg(
                            IconName::Folder,
                            11.5,
                            Hsla::from(rgb(palette.fg2)),
                        ))
                        .child(SharedString::from(label));
                    if !busy {
                        let pid = candidate.project_id.clone();
                        let confirm_cb = Arc::clone(&on_confirm);
                        btn = btn
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .cursor_pointer()
                            .on_click(move |_, _, _| confirm_cb(pid.clone()));
                    }
                    buttons = buttons.child(btn);
                }
                card = card.child(buttons);
            }

            if let Some(err_msg) = error {
                let (err_fg, _, _) = palette.badge_colors(StatusTone::Failed);
                card = card.child(
                    div()
                        .w_full()
                        .text_size(px(type_scale::XS2))
                        .text_color(err_fg)
                        .child(SharedString::from(err_msg.clone())),
                );
            }

            Some(card)
        }
        HomeProjectRequestUiState::Delivered {
            project_id,
            project_name,
            content,
            ..
        } => {
            let (fg, bg, border) = palette.badge_colors(StatusTone::Done);
            let pid = project_id.clone();
            let open_cb = Arc::clone(&on_open_project);
            let dismiss_cb = Arc::clone(&on_dismiss);
            Some(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(border)
                    .shadow(palette.lift_1())
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(radius::PILL))
                                            .bg(bg)
                                            .text_size(px(type_scale::XS3))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child("PM에 전달됨"),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(px(type_scale::UI))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(format!(
                                                "{project_name} PM에게 요청을 전달했어요"
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .id("home-project-delivered-open")
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(radius::MD))
                                            .bg(rgb(palette.s2))
                                            .hover(|s| s.bg(rgb(palette.s3)))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg))
                                            .cursor_pointer()
                                            .on_click(move |_, _, _| open_cb(pid.clone()))
                                            .child("프로젝트 열기"),
                                    )
                                    .child(
                                        div()
                                            .id("home-project-delivered-dismiss")
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(radius::MD))
                                            .bg(rgb(palette.s2))
                                            .hover(|s| s.bg(rgb(palette.s3)))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg2))
                                            .cursor_pointer()
                                            .on_click(move |_, _, _| dismiss_cb())
                                            .child("닫기"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(SharedString::from(content.clone())),
                    ),
            )
        }
        HomeProjectRequestUiState::Failed {
            target_label,
            message,
            ..
        } => {
            let (fg, bg, border) = palette.badge_colors(StatusTone::Failed);
            let dismiss_cb = Arc::clone(&on_dismiss);
            Some(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(border)
                    .shadow(palette.lift_1())
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(radius::PILL))
                                            .bg(bg)
                                            .text_size(px(type_scale::XS3))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child("전달 실패"),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .text_size(px(type_scale::UI))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(format!(
                                                "{target_label} 요청을 전달하지 못했어요"
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .id("home-project-failed-dismiss")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| dismiss_cb())
                                    .child("닫기"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(SharedString::from(message.clone())),
                    ),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;

    #[test]
    fn parses_pm_and_project_directives_including_quoted_names() {
        assert_eq!(
            parse_home_project_directive("/pm storefront Ship checkout fix"),
            Some(ParsedHomeProjectDirective {
                project_name: "storefront".into(),
                content: "Ship checkout fix".into(),
            })
        );
        assert_eq!(
            parse_home_project_directive("/project \"My Core App\" Check CI status"),
            Some(ParsedHomeProjectDirective {
                project_name: "My Core App".into(),
                content: "Check CI status".into(),
            })
        );
        assert_eq!(parse_home_project_directive("/pm storefront"), None);
        assert_eq!(parse_home_project_directive("normal home chat"), None);
    }

    #[test]
    fn ambiguity_reason_labels_never_leak_raw_protocol_codes() {
        for raw in ["multiple_matches", "released_name", "no_match"] {
            let label = ambiguity_reason_label_ko(raw);
            assert!(!label.contains(raw));
            assert!(!label.is_empty());
        }
        for code in [
            "estop_active",
            "target_epoch_mismatch",
            "binding_already_consumed",
            "binding_not_pending",
            "raw_sha256_mismatch",
            "target_not_candidate",
            "project_not_found",
        ] {
            let formatted = format_home_project_request_error_ko(code);
            assert!(!formatted.contains(code), "leaked code {code}: {formatted}");
            assert!(!formatted.is_empty());
        }
    }

    #[test]
    fn state_machine_enforces_single_click_confirm_guard_and_recovers_on_error() {
        let mut state = HomeProjectRequestUiState::Idle;
        state.begin_send("dup".into(), "Fix flaky test".into());
        assert!(matches!(state, HomeProjectRequestUiState::Sending { .. }));

        state.apply_request_result(
            "dup".into(),
            "Fix flaky test".into(),
            Ok(HomeProjectRequestResponse::AmbiguousProjectTarget {
                binding_id: "hb-1".into(),
                home_message_id: "hm-1".into(),
                reason: "multiple_matches".into(),
                candidates: vec![
                    HomeProjectCandidate {
                        project_id: "p-a".into(),
                        project_name: "Dup Alpha".into(),
                        target_epoch: "ep-a".into(),
                    },
                    HomeProjectCandidate {
                        project_id: "p-b".into(),
                        project_name: "Dup Beta".into(),
                        target_epoch: "ep-b".into(),
                    },
                ],
                wakes: 0,
            }),
            |_| None,
        );

        let first = state.begin_confirm("p-a");
        assert!(first.is_some());
        let (binding_id, req) = first.unwrap();
        assert_eq!(binding_id, "hb-1");
        assert_eq!(req.target_project_id, "p-a");
        assert_eq!(req.target_epoch, "ep-a");
        assert_eq!(req.content.as_deref(), Some("Fix flaky test"));

        assert_eq!(state.begin_confirm("p-a"), None);
        assert_eq!(state.begin_confirm("p-b"), None);

        state.apply_confirm_result("hb-stale", Err("ignored".into()), |_| None);
        assert_eq!(state.begin_confirm("p-a"), None);

        state.apply_confirm_result("hb-1", Err("일시적인 네트워크 오류".into()), |_| None);
        let retry = state.begin_confirm("p-b");
        assert!(retry.is_some());
        assert_eq!(retry.unwrap().1.target_project_id, "p-b");

        state.apply_confirm_result(
            "hb-1",
            Ok(HomeProjectRequestResponse::DirectRouted {
                binding_id: "hb-1".into(),
                home_message_id: "hm-1".into(),
                project_id: "p-b".into(),
                session_id: "sess-pm-b".into(),
                wake: None,
                turn: None,
            }),
            |pid| (pid == "p-b").then(|| "Dup Beta".into()),
        );
        assert_eq!(
            state,
            HomeProjectRequestUiState::Delivered {
                binding_id: "hb-1".into(),
                project_id: "p-b".into(),
                project_name: "Dup Beta".into(),
                session_id: "sess-pm-b".into(),
                content: "Fix flaky test".into(),
            }
        );
    }

    #[test]
    fn renders_home_target_bar_and_cards_under_dark_and_light_palettes() {
        let targets = vec![HomeProjectTarget {
            project_id: "p-1".into(),
            project_name: "Alpha".into(),
            target_epoch: Some("ep-1".into()),
        }];
        let ambig = HomeProjectRequestUiState::Ambiguous {
            binding_id: "hb-1".into(),
            reason: "multiple_matches".into(),
            content: "Fix test".into(),
            candidates: vec![HomeProjectCandidate {
                project_id: "p-1".into(),
                project_name: "Alpha".into(),
                target_epoch: "ep-1".into(),
            }],
            confirming_project_id: None,
            error: None,
        };
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let _bar = render_home_target_bar(&targets, Some("p-1"), palette, Arc::new(|_| {}));
            let card = render_home_project_request_card(
                &ambig,
                palette,
                Arc::new(|_| {}),
                Arc::new(|| {}),
                Arc::new(|_| {}),
            );
            assert!(card.is_some());
        }
    }
}
