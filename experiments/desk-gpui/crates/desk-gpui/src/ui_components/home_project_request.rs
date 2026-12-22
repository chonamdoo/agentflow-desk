use crate::ui_components::{render_row_between, render_wrap_row, render_wrap_row_between};
use std::sync::Arc;

use desk_protocol::{
    ConfirmHomeProjectRequestBody, HomeProjectCandidate, HomeProjectRequestResponse,
    SendMessageModelSelection,
};
use gpui::{
    Div, FontWeight, Hsla, InteractiveElement, ParentElement, SharedString, Styled, div,
    prelude::*, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{StatusTone, ThemePalette, radius, space, type_scale};

pub(crate) const HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MSG: &str = "PM 직접 요청에는 첨부 파일을 함께 보낼 수 없어요. 첨부를 빼고 보내거나 프로젝트 PM 대화에서 보내 주세요.";

#[cfg(any(test, feature = "gallery", feature = "test-support"))]
pub(crate) const MAX_VISIBLE_HOME_TARGET_CHIPS: usize = 6;
#[cfg(any(test, feature = "gallery", feature = "test-support"))]
const TARGET_CHIP_LABEL_MAX_WIDTH_PX: f32 = 150.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeProjectTarget {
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
        model_selection: Option<SendMessageModelSelection>,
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
        model_selection: Option<SendMessageModelSelection>,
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
                    model_selection,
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
            model_selection,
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
                content: content.clone(),
                target_project_id: candidate.project_id.clone(),
                target_epoch: candidate.target_epoch.clone(),
                model_selection: model_selection.clone(),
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
            model_selection,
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
        let preserved_model = model_selection.clone();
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
                    model_selection: preserved_model,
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

    pub(crate) fn sole_candidate(&self) -> Option<&HomeProjectCandidate> {
        match self {
            Self::Ambiguous {
                candidates,
                confirming_project_id: None,
                ..
            } => match candidates.as_slice() {
                [candidate] => Some(candidate),
                _ => None,
            },
            _ => None,
        }
    }

    pub(crate) fn can_change_target(&self, has_draft: bool) -> bool {
        match self {
            Self::Sending { .. } => false,
            Self::Ambiguous {
                confirming_project_id,
                ..
            } => confirming_project_id.is_none() && !has_draft,
            _ => true,
        }
    }

    pub(crate) fn candidate_target(&self, project_id: &str) -> Option<HomeProjectTarget> {
        let Self::Ambiguous { candidates, .. } = self else {
            return None;
        };
        candidates
            .iter()
            .find(|c| c.project_id == project_id)
            .map(|c| HomeProjectTarget {
                project_id: c.project_id.clone(),
                project_name: c.project_name.clone(),
                target_epoch: Some(c.target_epoch.clone()),
            })
    }

    pub(crate) fn reconcile_target_change(
        &mut self,
        next_project_id: Option<&str>,
    ) -> Option<String> {
        let Self::Ambiguous {
            content,
            candidates,
            confirming_project_id,
            ..
        } = self
        else {
            return None;
        };
        if confirming_project_id.is_some() {
            return None;
        }
        if let Some(pid) = next_project_id
            && candidates.iter().any(|c| c.project_id == pid)
        {
            return None;
        }
        let preserved = content.clone();
        *self = Self::Idle;
        Some(preserved)
    }

    pub(crate) fn dismiss(&mut self) {
        *self = Self::Idle;
    }
}

pub(crate) fn home_project_label<'a>(
    id: &str,
    name: &str,
    projects: impl Iterator<Item = (&'a str, &'a str)>,
) -> String {
    let mut others = projects
        .filter_map(|(other_id, other_name)| {
            (other_id != id && other_name.trim() == name.trim()).then_some(other_id)
        })
        .peekable();
    if others.peek().is_none() {
        return name.to_owned();
    }
    let suffix = id
        .char_indices()
        .rev()
        .nth(7)
        .map_or(id, |(start, _)| &id[start..]);
    let key = if others.any(|other| other.ends_with(suffix)) {
        id
    } else {
        suffix
    };
    format!("{key} · {name}")
}

pub(crate) fn routed_directive(
    text: &str,
    has_explicit_target: bool,
) -> Option<ParsedHomeProjectDirective> {
    if has_explicit_target {
        return None;
    }
    parse_home_project_directive(text)
}

pub(crate) fn parse_home_project_directive(text: &str) -> Option<ParsedHomeProjectDirective> {
    let trimmed = text.trim();
    let after_cmd = trimmed
        .strip_prefix("/pm")
        .or_else(|| trimmed.strip_prefix("/project"))?;
    if !after_cmd.chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    let rest = after_cmd.trim_start();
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

#[cfg(any(test, feature = "gallery", feature = "test-support"))]
pub(crate) fn select_visible_home_targets<'a>(
    targets: &'a [HomeProjectTarget],
    selected_project_id: Option<&str>,
    max_visible: usize,
) -> (Vec<&'a HomeProjectTarget>, usize) {
    if max_visible == 0 || targets.is_empty() {
        return (Vec::new(), targets.len());
    }
    if targets.len() <= max_visible {
        return (targets.iter().collect(), 0);
    }
    let mut visible: Vec<&'a HomeProjectTarget> = targets.iter().take(max_visible).collect();
    if let Some(selected_id) = selected_project_id
        && !visible.iter().any(|t| t.project_id == selected_id)
        && let Some(selected) = targets.iter().find(|t| t.project_id == selected_id)
        && let Some(last) = visible.last_mut()
    {
        *last = selected;
    }
    let overflow = targets.len().saturating_sub(visible.len());
    (visible, overflow)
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
    if lower.contains("binding_already_consumed")
        || lower.contains("binding_not_pending")
        || lower.contains("request_id_reused")
        || lower.contains("home_message_already_bound")
    {
        return "이미 처리된 요청이에요. 새 요청을 다시 보내 주세요.".to_string();
    }
    if lower.contains("binding_not_found") {
        return "요청 정보를 찾지 못했어요. 새 요청을 다시 보내 주세요.".to_string();
    }
    if lower.contains("raw_sha256_mismatch") {
        return "원래 요청 내용과 달라 확인하지 못했어요. 다시 요청해 주세요.".to_string();
    }
    if lower.contains("target_not_candidate") {
        return "선택한 프로젝트가 후보 목록에 없어요. 후보 중에서 다시 선택해 주세요.".to_string();
    }
    if lower.contains("target_required") {
        return "요청을 보낼 프로젝트를 선택하거나 이름을 입력해 주세요.".to_string();
    }
    if lower.contains("turn_budget_exhausted") {
        return "이 요청의 자동 전달 한도에 도달했어요. 프로젝트 PM 대화에서 이어서 진행해 주세요."
            .to_string();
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

#[cfg(any(test, feature = "gallery", feature = "test-support"))]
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
        .gap(px(space::S1_5U));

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
            .px(px(space::legacy::PX9))
            .py(px(space::legacy::PX3_5))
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

    let (visible_targets, overflow_count) =
        select_visible_home_targets(targets, selected_project_id, MAX_VISIBLE_HOME_TARGET_CHIPS);

    for (ix, target) in visible_targets.into_iter().enumerate() {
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
                .flex()
                .items_center()
                .gap(px(space::legacy::PX4_5))
                .px(px(space::legacy::PX9))
                .py(px(space::legacy::PX3_5))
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
                .child(
                    div()
                        .max_w(px(TARGET_CHIP_LABEL_MAX_WIDTH_PX))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(SharedString::from(target.project_name.clone())),
                ),
        );
    }

    if overflow_count > 0 {
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::legacy::PX3))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.s1))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg3))
                .child(format!("+{overflow_count}개 · /pm 이름으로 지정")),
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
                    .gap(px(space::S1_5U))
                    .p(px(space::S3U))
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
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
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
                .gap(px(space::S2U))
                .p(px(space::S3U))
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
                .px(px(space::S2U))
                .py(px(space::legacy::PX3))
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
                    render_row_between()
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::S2U))
                                .py(px(space::S0_5U))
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
                let mut buttons = render_wrap_row();
                for (ix, candidate) in candidates.iter().enumerate() {
                    let is_this_busy =
                        confirming_project_id.as_deref() == Some(candidate.project_id.as_str());
                    let mut label = home_project_label(
                        &candidate.project_id,
                        &candidate.project_name,
                        candidates
                            .iter()
                            .map(|c| (c.project_id.as_str(), c.project_name.as_str())),
                    );
                    if is_this_busy {
                        label.push_str(" 전달 중...");
                    }
                    let mut btn = div()
                        .id(("home-project-candidate-btn", ix))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX5_5))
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
                        .child(
                            div()
                                .max_w(px(220.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(SharedString::from(label)),
                        );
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
                    .gap(px(space::S1_5U))
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(border)
                    .shadow(palette.lift_1())
                    .child(
                        render_wrap_row_between()
                            .child(
                                div()
                                    .min_w(px(200.0))
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(space::S2U))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(space::S2U))
                                            .py(px(space::S0_5U))
                                            .rounded(px(radius::PILL))
                                            .bg(bg)
                                            .text_size(px(type_scale::XS3))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child("PM에 전달됨"),
                                    )
                                    .child(
                                        div()
                                            .min_w(px(160.0))
                                            .flex_1()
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
                                    .gap(px(space::S1_5U))
                                    .child(
                                        div()
                                            .id("home-project-delivered-open")
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(space::S2U))
                                            .py(px(space::legacy::PX3))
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
                                            .px(px(space::S2U))
                                            .py(px(space::legacy::PX3))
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
                    .gap(px(space::S1_5U))
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(border)
                    .shadow(palette.lift_1())
                    .child(
                        render_wrap_row_between()
                            .child(
                                div()
                                    .min_w(px(200.0))
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(space::S2U))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .whitespace_nowrap()
                                            .px(px(space::S2U))
                                            .py(px(space::S0_5U))
                                            .rounded(px(radius::PILL))
                                            .bg(bg)
                                            .text_size(px(type_scale::XS3))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child("전달 실패"),
                                    )
                                    .child(
                                        div()
                                            .min_w(px(160.0))
                                            .flex_1()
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
                                    .px(px(space::S2U))
                                    .py(px(space::legacy::PX3))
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
    fn parses_pm_and_project_directives_including_quoted_names_and_whitespace() {
        assert_eq!(
            parse_home_project_directive("/pm storefront Ship checkout fix"),
            Some(ParsedHomeProjectDirective {
                project_name: "storefront".into(),
                content: "Ship checkout fix".into(),
            })
        );
        assert_eq!(
            parse_home_project_directive("/pm\tstorefront\nShip checkout fix"),
            Some(ParsedHomeProjectDirective {
                project_name: "storefront".into(),
                content: "Ship checkout fix".into(),
            })
        );
        assert_eq!(
            parse_home_project_directive("/project\n\"My Core App\"\tCheck CI status"),
            Some(ParsedHomeProjectDirective {
                project_name: "My Core App".into(),
                content: "Check CI status".into(),
            })
        );
        assert_eq!(parse_home_project_directive("/pmx foo bar"), None);
        assert_eq!(parse_home_project_directive("/pm storefront"), None);
        assert_eq!(parse_home_project_directive("normal home chat"), None);
    }

    #[test]
    fn ambiguity_reason_and_error_labels_never_leak_raw_protocol_codes() {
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
            "binding_not_found",
            "request_id_reused",
            "home_message_already_bound",
            "raw_sha256_mismatch",
            "target_not_candidate",
            "target_required",
            "turn_budget_exhausted",
            "project_not_found",
        ] {
            let formatted = format_home_project_request_error_ko(code);
            assert!(!formatted.contains(code), "leaked code {code}: {formatted}");
            assert!(!formatted.is_empty());
        }
    }

    #[test]
    fn state_machine_enforces_single_click_confirm_guard_preserves_model_and_recovers() {
        let mut state = HomeProjectRequestUiState::Idle;
        state.begin_send("dup".into(), "Fix flaky test".into());
        assert!(matches!(state, HomeProjectRequestUiState::Sending { .. }));

        let selection = SendMessageModelSelection {
            provider: Some("claude".into()),
            model: "claude-opus-5-5".into(),
            effort: Some("high".into()),
            account_id: "acct-1".into(),
        };

        state.apply_request_result(
            "dup".into(),
            "Fix flaky test".into(),
            Some(selection.clone()),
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
                a2ui: None,
            }),
            |_| None,
        );

        let first = state.begin_confirm("p-a");
        assert!(first.is_some());
        let (binding_id, req) = first.unwrap();
        assert_eq!(binding_id, "hb-1");
        assert_eq!(req.target_project_id, "p-a");
        assert_eq!(req.target_epoch, "ep-a");
        assert_eq!(req.content, "Fix flaky test");
        assert_eq!(req.model_selection, Some(selection.clone()));

        assert_eq!(state.begin_confirm("p-a"), None);
        assert_eq!(state.begin_confirm("p-b"), None);

        state.apply_confirm_result("hb-stale", Err("ignored".into()), |_| None);
        assert_eq!(state.begin_confirm("p-a"), None);

        state.apply_confirm_result("hb-1", Err("일시적인 네트워크 오류".into()), |_| None);
        let retry = state.begin_confirm("p-b");
        assert!(retry.is_some());
        let (_, retry_req) = retry.unwrap();
        assert_eq!(retry_req.target_project_id, "p-b");
        assert_eq!(retry_req.model_selection, Some(selection));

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
        assert_eq!(state.begin_confirm("p-b"), None);
    }

    #[test]
    fn same_named_projects_need_an_explicit_choice_and_keep_the_chosen_epoch() {
        let candidate = |id: &str| HomeProjectCandidate {
            project_id: id.into(),
            project_name: "도서관".into(),
            target_epoch: format!("epoch-{id}"),
        };
        let candidates = vec![candidate("alpha-12345678"), candidate("beta-12345678")];
        let label = |c: &HomeProjectCandidate| {
            home_project_label(
                &c.project_id,
                &c.project_name,
                candidates
                    .iter()
                    .map(|p| (p.project_id.as_str(), p.project_name.as_str())),
            )
        };
        assert_ne!(label(&candidates[0]), label(&candidates[1]));
        let mut state = HomeProjectRequestUiState::Ambiguous {
            binding_id: "binding".into(),
            reason: "multiple_matches".into(),
            content: "배포 상태 확인".into(),
            model_selection: None,
            candidates,
            confirming_project_id: None,
            error: None,
        };
        assert!(state.sole_candidate().is_none());
        assert!(!state.can_change_target(true));
        assert!(state.can_change_target(false));
        let choice = state
            .candidate_target("beta-12345678")
            .expect("direct choice");
        let (_, request) = state.begin_confirm(&choice.project_id).expect("confirm");
        assert_eq!(request.target_project_id, "beta-12345678");
        assert_eq!(request.target_epoch, "epoch-beta-12345678");
        assert_eq!(request.content, "배포 상태 확인");
        assert!(!state.can_change_target(false));
        assert!(state.begin_confirm("alpha-12345678").is_none());
    }

    struct RealServer {
        child: std::process::Child,
        root: std::path::PathBuf,
    }

    impl Drop for RealServer {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[tokio::test]
    async fn real_server_ambiguous_a2ui_response_labels_same_named_projects_apart() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::process::{Command, Stdio};
        use std::time::{SystemTime, UNIX_EPOCH};

        use desk_protocol::{DeskClient, DeskConfig, HomeProjectRequestBody};
        use serde_json::{Value, json};

        let token = "home-ambiguous-real-server-token-0123456789abcdef";
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("af-home-ambig-{}-{nanos}", std::process::id()));
        for dir in ["data", "lock", "home", "one/repo", "two/repo"] {
            std::fs::create_dir_all(root.join(dir)).expect("mkdir");
        }
        let child = Command::new(crate::test_server_bin::af_desk_server_bin())
            .args(["--host", "127.0.0.1", "--port", "0", "--lock-home"])
            .arg(root.join("lock"))
            .arg("--data-dir")
            .arg(root.join("data"))
            .arg("--migrations-dir")
            .arg(crate::test_server_bin::migrations_dir())
            .env("AFDESK_TOKEN", token)
            .env("AFDESK_HOME", &root)
            .env("AF_DESK_HOME", &root)
            .env("HOME", root.join("home"))
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
            .env_remove("AF_BIN")
            .env_remove("AGY_HOME")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn af-desk-server");
        let mut server = RealServer {
            child,
            root: root.clone(),
        };
        let mut stdout = BufReader::new(server.child.stdout.take().expect("stdout"));
        let mut ready_line = String::new();
        stdout.read_line(&mut ready_line).expect("read ready");
        let ready: Value = serde_json::from_str(ready_line.trim()).expect("ready json");
        let port = ready["port"].as_u64().expect("port") as u16;

        let post = |path: &str, body: Value| -> Value {
            let body = body.to_string();
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect");
            write!(
                stream,
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .expect("send");
            let mut raw = String::new();
            stream.read_to_string(&mut raw).expect("read");
            let (_, payload) = raw.split_once("\r\n\r\n").expect("response body");
            serde_json::from_str(payload).expect("json body")
        };
        let mut project_ids: Vec<String> = ["one/repo", "two/repo"]
            .into_iter()
            .map(|dir| {
                let created = post(
                    "/api/projects",
                    json!({ "name": "도서관", "path": root.join(dir) }),
                );
                created["project"]["id"]
                    .as_str()
                    .unwrap_or_else(|| panic!("project id missing: {created}"))
                    .to_string()
            })
            .collect();
        project_ids.sort();

        let client = DeskClient::new(
            DeskConfig::new(format!("http://127.0.0.1:{port}"), token).expect("config"),
        )
        .expect("client");
        let response = client
            .send_home_project_request(&HomeProjectRequestBody {
                content: "배포 상태 확인".into(),
                project_name: Some("도서관".into()),
                ..Default::default()
            })
            .await
            .expect("decode real ambiguous response");
        let HomeProjectRequestResponse::AmbiguousProjectTarget {
            a2ui: Some(surface),
            wakes: 0,
            ..
        } = &response
        else {
            panic!("expected an ambiguous response with a2ui, got {response:?}");
        };
        assert!(surface["components"].is_array(), "{surface}");

        let mut state = HomeProjectRequestUiState::Idle;
        state.begin_send("도서관".into(), "배포 상태 확인".into());
        state.apply_request_result(
            "도서관".into(),
            "배포 상태 확인".into(),
            None,
            Ok(response),
            |_| None,
        );
        let HomeProjectRequestUiState::Ambiguous { candidates, .. } = &state else {
            panic!("expected the choice card, got {state:?}");
        };
        let mut candidate_ids: Vec<String> =
            candidates.iter().map(|c| c.project_id.clone()).collect();
        candidate_ids.sort();
        assert_eq!(candidate_ids, project_ids);
        assert!(candidates.iter().all(|c| c.project_name == "도서관"));
        let labels: Vec<String> = candidates
            .iter()
            .map(|c| {
                home_project_label(
                    &c.project_id,
                    &c.project_name,
                    candidates
                        .iter()
                        .map(|p| (p.project_id.as_str(), p.project_name.as_str())),
                )
            })
            .collect();
        assert_ne!(labels[0], labels[1]);
        assert!(labels.iter().all(|l| l.contains("도서관")), "{labels:?}");
    }

    #[test]
    fn ambiguous_target_change_preserves_candidate_for_explicit_confirm_and_recovers_on_detach() {
        let selection = SendMessageModelSelection {
            provider: Some("claude".into()),
            model: "claude-opus-5-5".into(),
            effort: Some("high".into()),
            account_id: "acct-1".into(),
        };
        let mut state = HomeProjectRequestUiState::Idle;
        state.apply_request_result(
            "dup".into(),
            "배포 상태를 확인해 줘".into(),
            Some(selection.clone()),
            Ok(HomeProjectRequestResponse::AmbiguousProjectTarget {
                binding_id: "hb-2".into(),
                home_message_id: "hm-2".into(),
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
                a2ui: None,
            }),
            |_| None,
        );

        let target_a = state.candidate_target("p-a").expect("candidate target");
        assert_eq!(target_a.target_epoch.as_deref(), Some("ep-a"));
        assert_eq!(state.reconcile_target_change(Some("p-a")), None);
        assert!(matches!(state, HomeProjectRequestUiState::Ambiguous { .. }));

        assert_eq!(state.reconcile_target_change(Some("p-b")), None);
        let (bid, body) = state
            .begin_confirm("p-b")
            .expect("explicit confirm after suggestion apply");
        assert_eq!(bid, "hb-2");
        assert_eq!(body.content, "배포 상태를 확인해 줘");
        assert_eq!(body.target_project_id, "p-b");
        assert_eq!(body.target_epoch, "ep-b");
        assert_eq!(body.model_selection, Some(selection.clone()));

        assert_eq!(state.reconcile_target_change(None), None);
        assert!(matches!(
            state,
            HomeProjectRequestUiState::Ambiguous {
                confirming_project_id: Some(_),
                ..
            }
        ));

        state.apply_confirm_result("hb-2", Err("일시 오류".into()), |_| None);
        let restored_on_other = state.reconcile_target_change(Some("p-outside"));
        assert_eq!(restored_on_other.as_deref(), Some("배포 상태를 확인해 줘"));
        assert_eq!(state, HomeProjectRequestUiState::Idle);
        assert_eq!(state.begin_confirm("p-b"), None);

        state.apply_request_result(
            "dup".into(),
            "두 번째 요청".into(),
            Some(selection),
            Ok(HomeProjectRequestResponse::AmbiguousProjectTarget {
                binding_id: "hb-3".into(),
                home_message_id: "hm-3".into(),
                reason: "multiple_matches".into(),
                candidates: vec![HomeProjectCandidate {
                    project_id: "p-a".into(),
                    project_name: "Dup Alpha".into(),
                    target_epoch: "ep-a".into(),
                }],
                wakes: 0,
                a2ui: None,
            }),
            |_| None,
        );
        let restored_on_clear = state.reconcile_target_change(None);
        assert_eq!(restored_on_clear.as_deref(), Some("두 번째 요청"));
        assert_eq!(state, HomeProjectRequestUiState::Idle);
    }

    #[test]
    fn bounds_visible_target_chips_for_fifty_projects_and_keeps_selected_visible() {
        let targets: Vec<HomeProjectTarget> = (0..50)
            .map(|i| HomeProjectTarget {
                project_id: format!("p-{i:02}"),
                project_name: format!("very-long-project-name-{i:02}-{}", "alpha".repeat(8)),
                target_epoch: Some(format!("ep-{i:02}")),
            })
            .collect();

        let (visible, overflow) =
            select_visible_home_targets(&targets, None, MAX_VISIBLE_HOME_TARGET_CHIPS);
        assert_eq!(visible.len(), MAX_VISIBLE_HOME_TARGET_CHIPS);
        assert_eq!(overflow, 50 - MAX_VISIBLE_HOME_TARGET_CHIPS);

        let (visible_with_tail, overflow_tail) =
            select_visible_home_targets(&targets, Some("p-49"), MAX_VISIBLE_HOME_TARGET_CHIPS);
        assert_eq!(visible_with_tail.len(), MAX_VISIBLE_HOME_TARGET_CHIPS);
        assert_eq!(overflow_tail, 50 - MAX_VISIBLE_HOME_TARGET_CHIPS);
        assert!(visible_with_tail.iter().any(|t| t.project_id == "p-49"));

        let long_name = "매우긴프로젝트이름테스트용문자열".repeat(4);
        let ambiguous = HomeProjectRequestUiState::Ambiguous {
            binding_id: "hb-ambig-long".into(),
            reason: "multiple_matches".into(),
            content: "상태를 확인해 주세요".into(),
            model_selection: None,
            candidates: vec![
                HomeProjectCandidate {
                    project_id: "p-48".into(),
                    project_name: long_name.clone(),
                    target_epoch: "ep-48".into(),
                },
                HomeProjectCandidate {
                    project_id: "p-49".into(),
                    project_name: format!("long-ascii-project-{}", "x".repeat(60)),
                    target_epoch: "ep-49".into(),
                },
            ],
            confirming_project_id: Some("p-48".into()),
            error: Some("임시 오류".into()),
        };
        let delivered = HomeProjectRequestUiState::Delivered {
            binding_id: "hb-long".into(),
            project_id: "p-49".into(),
            project_name: long_name.clone(),
            session_id: "sess-pm-49".into(),
            content: "상태를 확인해 주세요".into(),
        };
        let failed = HomeProjectRequestUiState::Failed {
            target_label: long_name,
            content: "상태를 확인해 주세요".into(),
            message: HOME_PROJECT_ATTACHMENTS_UNSUPPORTED_MSG.into(),
        };
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            let _bar = render_home_target_bar(&targets, Some("p-49"), palette, Arc::new(|_| {}));
            assert!(
                render_home_project_request_card(
                    &ambiguous,
                    palette,
                    Arc::new(|_| {}),
                    Arc::new(|| {}),
                    Arc::new(|_| {}),
                )
                .is_some()
            );
            assert!(
                render_home_project_request_card(
                    &delivered,
                    palette,
                    Arc::new(|_| {}),
                    Arc::new(|| {}),
                    Arc::new(|_| {}),
                )
                .is_some()
            );
            assert!(
                render_home_project_request_card(
                    &failed,
                    palette,
                    Arc::new(|_| {}),
                    Arc::new(|| {}),
                    Arc::new(|_| {}),
                )
                .is_some()
            );
        }
    }
}
