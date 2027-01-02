use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    App, Div, ElementId, FontWeight, Hsla, InteractiveElement, ParentElement, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb,
    rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    ThemePalette, border, component_size, nara_layout, opacity, radius, space, transparent,
    type_scale,
};

use super::NaraDisplayLang;

pub type ClosedSlotCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub type ClosedSlotHoverCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;

const TOAST_HINT_MAX_CHARS: usize = 84;
const TOAST_SUMMARY_MAX_CHARS: usize = 96;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ApprovalWarningKind {
    HiddenChars,
    SecurityWarning,
    EmptyPlan,
    Truncated,
    Policy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalWarningReason {
    pub kind: ApprovalWarningKind,
    pub summary: String,
    pub raw_detail: Option<String>,
}

impl ApprovalWarningReason {
    pub fn new(kind: ApprovalWarningKind, summary: impl Into<String>) -> Self {
        Self {
            kind,
            summary: summary.into(),
            raw_detail: None,
        }
    }

    pub fn with_raw_detail(
        kind: ApprovalWarningKind,
        summary: impl Into<String>,
        raw_detail: impl Into<String>,
    ) -> Self {
        let raw = raw_detail.into();
        Self {
            kind,
            summary: summary.into(),
            raw_detail: (!raw.trim().is_empty()).then_some(raw),
        }
    }
}

pub struct ApprovalWarningSpec {
    pub request_id: String,
    pub reasons: Vec<ApprovalWarningReason>,
    pub raw_expanded: bool,
    pub lang: NaraDisplayLang,
    pub review_action_label: Option<String>,
    pub on_toggle_raw: Option<ClosedSlotCallback>,
    pub on_review: Option<ClosedSlotCallback>,
}

pub fn dedup_approval_warning_reasons(
    reasons: &[ApprovalWarningReason],
) -> Vec<ApprovalWarningReason> {
    let mut seen: BTreeSet<(ApprovalWarningKind, String)> = BTreeSet::new();
    let mut out: Vec<ApprovalWarningReason> = Vec::new();
    for reason in reasons {
        let summary = reason.summary.trim().to_string();
        if summary.is_empty() {
            continue;
        }
        let key = (reason.kind, summary.clone());
        if seen.insert(key) {
            out.push(ApprovalWarningReason {
                kind: reason.kind,
                summary,
                raw_detail: reason
                    .raw_detail
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(ToString::to_string),
            });
        } else if let Some(raw) = reason
            .raw_detail
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            && let Some(existing) = out
                .iter_mut()
                .find(|item| item.kind == reason.kind && item.summary == summary)
            && existing.raw_detail.is_none()
        {
            existing.raw_detail = Some(raw.to_string());
        }
    }
    out
}

fn approval_warning_heading(
    reasons: &[ApprovalWarningReason],
    lang: NaraDisplayLang,
) -> (&'static str, bool) {
    let has_hidden = reasons
        .iter()
        .any(|r| r.kind == ApprovalWarningKind::HiddenChars);
    let has_security = reasons
        .iter()
        .any(|r| r.kind == ApprovalWarningKind::SecurityWarning);
    let has_empty_plan = reasons
        .iter()
        .any(|r| r.kind == ApprovalWarningKind::EmptyPlan);
    if has_hidden && has_security {
        (
            lang.text(
                "숨은 문자 · 보안 경고",
                "Hidden characters · Security warning",
            ),
            false,
        )
    } else if has_security {
        (lang.text("보안 경고", "Security warning"), false)
    } else if has_hidden {
        (
            lang.text("숨은 문자 주의", "Hidden character notice"),
            false,
        )
    } else if has_empty_plan {
        (
            lang.text("빈 계획 승인 차단", "Empty plan approval blocked"),
            true,
        )
    } else {
        (lang.text("승인 전 확인", "Review before approving"), false)
    }
}

pub fn render_approval_warning(
    spec: ApprovalWarningSpec,
    palette: &ThemePalette,
) -> Option<Stateful<Div>> {
    let reasons = dedup_approval_warning_reasons(&spec.reasons);
    if reasons.is_empty() {
        return None;
    }
    let slug = if spec.request_id.trim().is_empty() {
        "default".to_string()
    } else {
        spec.request_id.trim().to_string()
    };
    let (heading, severe_only) = approval_warning_heading(&reasons, spec.lang);
    let accent = if severe_only {
        palette.failed
    } else {
        palette.needs
    };
    let raw_details: Vec<String> = reasons
        .iter()
        .filter_map(|r| r.raw_detail.clone())
        .collect();
    let has_raw_details = !raw_details.is_empty();

    let mut content = div()
        .flex_1()
        .min_w(px(nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(accent))
                .child(heading),
        );

    for reason in &reasons {
        let color = if reason.kind == ApprovalWarningKind::EmptyPlan {
            palette.failed
        } else {
            palette.fg2
        };
        content = content.child(
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(color))
                .child(reason.summary.clone()),
        );
    }

    if has_raw_details && spec.raw_expanded {
        let joined_raw = raw_details.join("\n\n");
        content = content.child(
            div()
                .id(ElementId::Name(
                    format!("nara-approval-warning-raw-{slug}").into(),
                ))
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .p(px(space::S2U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s1))
                .border(px(border::HAIRLINE))
                .border_color(rgba(palette.line))
                .font_family(type_scale::FONT_MONO)
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(joined_raw),
        );
    }

    let mut action_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2U));
    let mut has_actions = false;

    if has_raw_details {
        has_actions = true;
        let toggle_label = if spec.raw_expanded {
            spec.lang.text("원문 접기", "Hide raw text")
        } else {
            spec.lang.text("원문 보기", "Show raw text")
        };
        let on_toggle = spec.on_toggle_raw;
        action_row = action_row.child(
            div()
                .id(ElementId::Name(
                    format!("nara-approval-warning-toggle-{slug}").into(),
                ))
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s1))
                .border(px(border::HAIRLINE))
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .when_some(on_toggle, |el, cb| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .on_click(move |_, win, cx| cb(win, cx))
                })
                .child(toggle_label),
        );
    }

    if let Some(label) = spec
        .review_action_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        has_actions = true;
        let on_review = spec.on_review;
        action_row = action_row.child(
            div()
                .id(ElementId::Name(
                    format!("nara-approval-warning-review-{slug}").into(),
                ))
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s1))
                .border(px(border::HAIRLINE))
                .border_color(rgba(palette.line2))
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .when_some(on_review, |el, cb| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .on_click(move |_, win, cx| cb(win, cx))
                })
                .child(label.to_string()),
        );
    }

    if has_actions {
        content = content.child(action_row);
    }

    Some(
        div()
            .id(ElementId::Name(
                format!("nara-approval-warning-{slug}").into(),
            ))
            .w_full()
            .min_w(px(nara_layout::ZERO_PX))
            .flex_shrink_0()
            .px(px(space::S3U))
            .py(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(palette.tint_bg(accent))
            .border(px(border::HAIRLINE))
            .border_color(palette.tint_border(accent))
            .flex()
            .items_start()
            .gap(px(space::S2U))
            .child(div().flex_shrink_0().pt(px(space::S0_5U)).child(icon_svg(
                IconName::Alert,
                component_size::ICON_SM,
                Hsla::from(rgb(accent)),
            )))
            .child(content),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PmTaskStatusTone {
    Running,
    Waiting,
    Blocked,
    Done,
    Failed,
    Idle,
}

impl PmTaskStatusTone {
    fn color(self, palette: &ThemePalette) -> Hsla {
        match self {
            Self::Running => rgb(palette.running).into(),
            Self::Waiting | Self::Blocked => rgb(palette.needs).into(),
            Self::Done => rgb(palette.done).into(),
            Self::Failed => rgb(palette.failed).into(),
            Self::Idle => rgb(palette.fg3).into(),
        }
    }
}

pub struct PmTaskRowSpec {
    pub task_id: String,
    pub title: String,
    pub status_label: String,
    pub status_tone: PmTaskStatusTone,
    pub summary: String,
    pub selected: bool,
    pub interactive: bool,
    pub on_open_detail: Option<ClosedSlotCallback>,
}

pub fn render_pm_task_row(spec: PmTaskRowSpec, palette: &ThemePalette) -> Stateful<Div> {
    let row_id = SharedString::from(format!("pm-work-task-row-{}", spec.task_id));
    let on_open = spec.on_open_detail;
    div()
        .id(row_id)
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex_shrink_0()
        .px(px(space::S2U))
        .py(px(space::S2_5U))
        .border_b(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .bg(if spec.selected {
            rgba(palette.sel)
        } else {
            transparent()
        })
        .when(spec.interactive && on_open.is_some(), |el| {
            el.cursor_pointer().hover(|s| s.bg(rgba(palette.hov)))
        })
        .when_some(on_open.filter(|_| spec.interactive), |el, cb| {
            el.on_click(move |_, win, cx| cb(win, cx))
        })
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(nara_layout::ZERO_PX))
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(spec.title),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(spec.status_tone.color(palette))
                        .child(spec.status_label),
                ),
        )
        .when(!spec.summary.trim().is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .min_w(px(nara_layout::ZERO_PX))
                    .truncate()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(spec.summary),
            )
        })
}

pub struct ConfirmDangerDialogSpec {
    pub dialog_id: String,
    pub title: String,
    pub body_lines: Vec<String>,
    pub confirm_label: String,
    pub cancel_label: String,
    pub destructive: bool,
    pub confirm_enabled: bool,
    pub on_confirm: Option<ClosedSlotCallback>,
    pub on_cancel: Option<ClosedSlotCallback>,
}

pub fn render_confirm_danger_dialog(
    spec: ConfirmDangerDialogSpec,
    palette: &ThemePalette,
) -> Stateful<Div> {
    let slug = if spec.dialog_id.trim().is_empty() {
        "confirm".to_string()
    } else {
        spec.dialog_id.trim().to_string()
    };
    let confirm_bg = if spec.destructive {
        rgb(palette.failed)
    } else {
        rgb(palette.action_bg)
    };
    let confirm_fg = rgb(palette.action_fg);
    let mut body = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .gap(px(space::S2U));
    for line in spec
        .body_lines
        .into_iter()
        .filter(|line| !line.trim().is_empty())
    {
        body = body.child(
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .text_color(rgb(palette.fg2))
                .child(line),
        );
    }

    let on_cancel = spec.on_cancel;
    let on_confirm = spec.on_confirm;
    let confirm_enabled = spec.confirm_enabled;

    div()
        .id(ElementId::Name(
            format!("nara-confirm-dialog-{slug}").into(),
        ))
        .w_full()
        .max_w(px(nara_layout::DOCK_WIDTH_PX + space::S8U))
        .p(px(space::S5U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_3())
        .flex()
        .flex_col()
        .gap(px(space::S4U))
        .child(
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .text_size(px(type_scale::TITLE))
                .line_height(px(type_scale::LH_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(spec.title),
        )
        .child(body)
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(space::S2U))
                .child(
                    div()
                        .id(ElementId::Name(
                            format!("nara-confirm-cancel-{slug}").into(),
                        ))
                        .min_h(px(component_size::CONTROL_MD))
                        .px(px(space::S3_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border(px(border::HAIRLINE))
                        .border_color(rgba(palette.line2))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .when_some(on_cancel, |el, cb| {
                            el.cursor_pointer()
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .on_click(move |_, win, cx| cb(win, cx))
                        })
                        .child(spec.cancel_label),
                )
                .child(
                    div()
                        .id(ElementId::Name(
                            format!("nara-confirm-submit-{slug}").into(),
                        ))
                        .min_h(px(component_size::CONTROL_MD))
                        .px(px(space::S3_5U))
                        .rounded(px(radius::MD))
                        .bg(confirm_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(confirm_fg)
                        .when(!confirm_enabled, |el| el.opacity(opacity::DISABLED))
                        .when_some(on_confirm.filter(|_| confirm_enabled), |el, cb| {
                            el.cursor_pointer()
                                .hover(|s| s.opacity(opacity::HOVER))
                                .on_click(move |_, win, cx| cb(win, cx))
                        })
                        .child(spec.confirm_label),
                ),
        )
}

pub struct ThreadScheduleRowSpec {
    pub schedule_id: String,
    pub name: String,
    pub status_summary: String,
    pub next_run_summary: Option<String>,
    pub enabled: bool,
    pub locked: bool,
    pub can_edit: bool,
    pub can_run_now: bool,
    pub can_toggle: bool,
    pub lang: NaraDisplayLang,
    pub on_edit: Option<ClosedSlotCallback>,
    pub on_run_now: Option<ClosedSlotCallback>,
    pub on_toggle: Option<ClosedSlotCallback>,
}

pub fn render_thread_schedule_row(
    spec: ThreadScheduleRowSpec,
    palette: &ThemePalette,
) -> Stateful<Div> {
    let sid = spec.schedule_id.trim().to_string();
    let toggle_enabled = spec.can_toggle && !spec.locked;
    let track_bg = if spec.enabled {
        palette.nara_mine()
    } else if toggle_enabled {
        palette.s3
    } else {
        palette.s2
    };
    let knob_bg = if toggle_enabled {
        palette.action_fg
    } else {
        palette.fg2
    };
    let on_toggle = spec.on_toggle;
    let on_edit = spec.on_edit;
    let on_run_now = spec.on_run_now;

    let mut top_row = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .truncate()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(spec.name),
        );

    if spec.can_toggle {
        top_row = top_row.child(
            div()
                .id(ElementId::Name(
                    format!("nara-schedule-toggle-{sid}").into(),
                ))
                .flex_shrink_0()
                .w(px(nara_layout::SWITCH_WIDTH_PX))
                .h(px(nara_layout::SWITCH_HEIGHT_PX))
                .p(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(rgb(track_bg))
                .flex()
                .items_center()
                .when(spec.enabled, |d| d.justify_end())
                .when(!spec.enabled, |d| d.justify_start())
                .when(!toggle_enabled, |d| d.opacity(opacity::DISABLED))
                .when_some(on_toggle.filter(|_| toggle_enabled), |d, cb| {
                    d.cursor_pointer().on_click(move |_, win, cx| cb(win, cx))
                })
                .child(
                    div()
                        .size(px(nara_layout::SWITCH_KNOB_PX))
                        .rounded(px(radius::PILL))
                        .bg(rgb(knob_bg)),
                ),
        );
    }

    let mut detail_line = spec.status_summary;
    if let Some(next_run) = spec
        .next_run_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if detail_line.is_empty() {
            detail_line = next_run.to_string();
        } else {
            detail_line = format!("{detail_line} · {next_run}");
        }
    }

    let mut actions = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2_5U));
    let mut has_actions = false;

    if spec.can_edit && !spec.locked {
        has_actions = true;
        actions = actions.child(
            div()
                .id(ElementId::Name(format!("nara-schedule-edit-{sid}").into()))
                .tab_index(0)
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .when_some(on_edit, |el, cb| {
                    el.cursor_pointer()
                        .hover(|s| s.text_color(rgb(palette.fg)))
                        .on_click(move |_, win, cx| cb(win, cx))
                })
                .child(spec.lang.text("편집", "Edit")),
        );
    }

    if spec.can_run_now && !spec.locked {
        has_actions = true;
        actions = actions.child(
            div()
                .id(ElementId::Name(format!("nara-schedule-run-{sid}").into()))
                .tab_index(0)
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.running))
                .when_some(on_run_now, |el, cb| {
                    el.cursor_pointer().on_click(move |_, win, cx| cb(win, cx))
                })
                .child(spec.lang.text("지금 실행", "Run now")),
        );
    }

    div()
        .id(ElementId::Name(format!("nara-schedule-row-{sid}").into()))
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex_shrink_0()
        .px(px(space::S2U))
        .py(px(space::S2U))
        .border_b(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(top_row)
        .when(!detail_line.is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .min_w(px(nara_layout::ZERO_PX))
                    .truncate()
                    .text_size(px(type_scale::XS3))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(detail_line),
            )
        })
        .when(has_actions, |el| el.child(actions))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttentionToastTone {
    Needs,
    Running,
    Failed,
}

impl AttentionToastTone {
    fn accent(self, palette: &ThemePalette) -> u32 {
        match self {
            Self::Needs => palette.needs,
            Self::Running => palette.running,
            Self::Failed => palette.failed,
        }
    }
}

pub struct AttentionToastSpec {
    pub target_id: String,
    pub summary: String,
    pub short_hint: Option<String>,
    pub tone: AttentionToastTone,
    pub open_label: String,
    pub dismiss_label: String,
    pub on_open: Option<ClosedSlotCallback>,
    pub on_dismiss: Option<ClosedSlotCallback>,
    pub on_hover: Option<ClosedSlotHoverCallback>,
}

pub fn compact_toast_line(raw: &str, max_chars: usize) -> String {
    let single_line: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = single_line.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let kept = crate::truncate_utf8_chars(trimmed, max_chars.saturating_sub(1));
        format!("{kept}…")
    }
}

pub fn render_attention_toast_slot(
    spec: AttentionToastSpec,
    palette: &ThemePalette,
) -> Stateful<Div> {
    let slug = if spec.target_id.trim().is_empty() {
        "default".to_string()
    } else {
        spec.target_id.trim().to_string()
    };
    let accent = spec.tone.accent(palette);
    let summary = compact_toast_line(&spec.summary, TOAST_SUMMARY_MAX_CHARS);
    let hint = spec
        .short_hint
        .as_deref()
        .map(|raw| compact_toast_line(raw, TOAST_HINT_MAX_CHARS))
        .filter(|s| !s.is_empty());
    let on_open = spec.on_open;
    let on_dismiss = spec.on_dismiss;
    let on_hover = spec.on_hover;

    div()
        .id(ElementId::Name(
            format!("nara-attention-toast-{slug}").into(),
        ))
        .w_full()
        .max_w(px(nara_layout::HOST_BAR_MAX_WIDTH_PX))
        .min_h(px(component_size::CONTROL_LG + space::S2U))
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s2))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_2())
        .when_some(on_hover, |el, cb| {
            el.on_hover(move |hovered, win, cx| cb(*hovered, win, cx))
        })
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2_5U))
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(div().flex_shrink_0().child(icon_svg(
                    IconName::Alert,
                    component_size::ICON_MD,
                    Hsla::from(rgb(accent)),
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(nara_layout::ZERO_PX))
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .w_full()
                                .min_w(px(nara_layout::ZERO_PX))
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::LH_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(summary),
                        )
                        .when_some(hint, |col, hint_text| {
                            col.child(
                                div()
                                    .w_full()
                                    .min_w(px(nara_layout::ZERO_PX))
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.fg2))
                                    .child(hint_text),
                            )
                        }),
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
                        .id(ElementId::Name(format!("nara-toast-open-{slug}").into()))
                        .min_h(px(component_size::CONTROL_SM))
                        .px(px(space::S2_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s1))
                        .border(px(border::HAIRLINE))
                        .border_color(rgba(palette.line2))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .whitespace_nowrap()
                        .when_some(on_open, |el, cb| {
                            el.cursor_pointer()
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .on_click(move |_, win, cx| cb(win, cx))
                        })
                        .child(spec.open_label),
                )
                .child(
                    div()
                        .id(ElementId::Name(format!("nara-toast-dismiss-{slug}").into()))
                        .size(px(component_size::CONTROL_SM))
                        .rounded(px(radius::SM))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .when_some(on_dismiss, |el, cb| {
                            el.cursor_pointer()
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .on_click(move |_, win, cx| cb(win, cx))
                        })
                        .child(spec.dismiss_label),
                ),
        )
}
