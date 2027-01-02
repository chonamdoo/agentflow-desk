#[path = "inbox_connection.rs"]
pub mod inbox_connection;

use self::inbox_connection::{InboxConnection, NEEDS_CHECK, render_recheck};
use crate::theme::{component_size, dim, opacity};
use crate::ui_components::{
    render_fill_column_sm, render_fill_row_clip, render_row_between_clamped,
    render_wrap_row_between_clamped,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use desk_protocol::{
    AfAttachRetryRequest, BotApprovalCard, SessionToolApprovalRecord, ToolApprovalStatus,
};
use desk_ui_kit::lang_format;
use gpui::{
    Animation, AnimationExt, App, Context, FocusHandle, Focusable, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, ScrollHandle, Styled, Window, div, prelude::*,
    px, rgb, rgba,
};

use crate::bots_pane::format_bot_approval_prompt;
use crate::connections_pane::connector_kind_label;
use crate::icons::{IconName, bot_character_avatar, icon_svg};
use crate::session_question_card::{
    SessionQuestionCardConfig, SessionQuestionDraftStore, SessionQuestionMeta,
    SessionQuestionRespondError, SessionQuestionRespondHandler, render_session_question_card,
};
use crate::theme::{
    MONO_FONT_FAMILY, StatusBadgeSpec, StatusTone, ThemeMode, ThemePalette, amber_rimmed_card,
    badge_for_inbox_kind, border, danger_pill_colors, motion, primary_action_style, radius, space,
    status_badge, status_pill, type_scale,
};
use crate::thread_pane::humanize_approval_reason_ko;
use crate::ui_components::nara::{
    NaraDisplayLang, NaraSentItem, NaraSentRow, NaraSentStatus, NaraSiftCard, PartState,
    nara_action_button, nara_sent_with_actions, nara_sift_with_actions,
};
use crate::ui_components::{
    SKILL_SCRIPT_APPROVE_LABEL_KO, SKILL_SCRIPT_DENY_LABEL_KO, SKILL_SCRIPT_READONLY_NOTICE_KO,
    explain_bot_approval_reason_ko, explain_inbox_approval_reason_ko,
    render_approval_reason_callout, render_skill_script_files_panel, stopped_run_cancel_label,
    stopped_run_notice,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InboxViewMode {
    #[default]
    Sift,
    Sent,
}

impl InboxViewMode {
    pub const fn label_for(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::Sift, NaraDisplayLang::Ko) => "모아 정하기",
            (Self::Sift, NaraDisplayLang::En) => "Sift",
            (Self::Sent, NaraDisplayLang::Ko) => "보낸 것",
            (Self::Sent, NaraDisplayLang::En) => "Sent",
        }
    }
}

pub type SentItemActionHandler = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InboxFilter {
    #[default]
    All,
    Approval,
    Review,
    Blocked,
}

impl InboxFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Approval, Self::Review, Self::Blocked];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "전체",
            Self::Approval => "승인 대기",
            Self::Review => "병합 검토",
            Self::Blocked => "막힘 · 오류",
        }
    }

    pub fn matches(self, item: &InboxItemView) -> bool {
        let kind = item.kind.trim().to_ascii_lowercase();
        match self {
            Self::All => true,
            Self::Approval => matches!(kind.as_str(), "approval" | "spec_approval" | "question"),
            Self::Review => matches!(kind.as_str(), "pr_review" | "ready_to_merge"),
            Self::Blocked => {
                (kind == "message" && item.is_factory_paused)
                    || matches!(
                        kind.as_str(),
                        "error"
                            | "incident"
                            | "run_failed"
                            | "conflict"
                            | "cleanup_failed"
                            | "attach_failed"
                            | "attach_stalled"
                    )
            }
        }
    }
}

fn inbox_avatar_index(item: &InboxItemView) -> usize {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in item.id.as_bytes().iter().chain(item.kind.as_bytes()) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash as usize
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxItemView {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub priority: String,
    pub title: String,
    pub body: String,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub request_id: Option<String>,
    pub is_factory_paused: bool,
}

impl InboxItemView {
    pub fn is_open(&self) -> bool {
        self.status.trim().eq_ignore_ascii_case("open")
    }

    pub fn is_af_managed(&self) -> bool {
        self.id.starts_with("af:")
    }

    pub fn is_question(&self) -> bool {
        self.kind.trim().eq_ignore_ascii_case("question")
    }

    pub fn is_approval(&self) -> bool {
        matches!(
            self.kind.trim().to_ascii_lowercase().as_str(),
            "approval" | "spec_approval" | "question"
        )
    }

    pub fn can_approve_deny(&self) -> bool {
        !self.is_af_managed() && self.is_approval()
    }

    pub fn factory_spec_target(&self) -> Option<(String, String)> {
        if !self.kind.trim().eq_ignore_ascii_case("spec_approval") {
            return None;
        }
        let pid = self
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let factory_prefix = format!("factory:{pid}:");
        let item_id = self
            .id
            .strip_prefix(&factory_prefix)
            .or_else(|| self.id.strip_prefix("inbox:factory-spec:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        Some((pid.to_string(), item_id.to_string()))
    }

    pub fn redirects_deny_to_factory_spec_feedback(&self, approve: bool) -> bool {
        !approve && self.factory_spec_target().is_some()
    }

    pub fn can_dismiss(&self) -> bool {
        !self.is_af_managed()
    }

    pub fn is_attach_retryable_af(&self) -> bool {
        self.is_af_managed()
            && matches!(
                self.kind.trim().to_ascii_lowercase().as_str(),
                "attach_stalled" | "attach_failed"
            )
    }

    pub fn is_actionable(&self) -> bool {
        self.is_open()
            && !matches!(
                self.kind.trim().to_ascii_lowercase().as_str(),
                "message" | "automation_result"
            )
    }
}

pub(crate) fn sift_defer_key(item: &InboxItemView) -> String {
    format!(
        "{}\0{}\0{}\0{}\0{}",
        item.id,
        item.kind.trim().to_ascii_lowercase(),
        item.title,
        item.body,
        item.request_id.as_deref().unwrap_or("")
    )
}

pub(crate) fn sift_action_button_id(action: &'static str, item: &InboxItemView) -> String {
    format!(
        "inbox-sift-{action}:{}:{}",
        item.id,
        item.request_id.as_deref().unwrap_or("")
    )
}

pub(crate) fn is_sift_item_eligible(
    item: &InboxItemView,
    is_question: bool,
    is_busy: bool,
) -> bool {
    item.is_open() && item.can_approve_deny() && !item.is_question() && !is_question && !is_busy
}

pub(crate) fn sent_tab_label_for_lang(count: usize, lang: NaraDisplayLang) -> String {
    if count == 0 {
        InboxViewMode::Sent.label_for(lang).to_string()
    } else {
        format!("{} {count}", InboxViewMode::Sent.label_for(lang))
    }
}

#[cfg(test)]
pub(crate) fn sent_tab_label_for(count: usize) -> String {
    sent_tab_label_for_lang(count, NaraDisplayLang::Ko)
}

pub(crate) fn normalize_sent_session_id(session_id: Option<&str>) -> Option<String> {
    session_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub(crate) fn sent_item_verify_label(
    status: NaraSentStatus,
    session_id: Option<&str>,
    gate_blocked: bool,
    has_verify_handler: bool,
) -> Option<&'static str> {
    sent_item_verify_label_for_lang(
        status,
        session_id,
        gate_blocked,
        has_verify_handler,
        NaraDisplayLang::Ko,
    )
}

pub(crate) fn sent_item_verify_label_for_lang(
    status: NaraSentStatus,
    session_id: Option<&str>,
    gate_blocked: bool,
    has_verify_handler: bool,
    lang: NaraDisplayLang,
) -> Option<&'static str> {
    if gate_blocked || !has_verify_handler || normalize_sent_session_id(session_id).is_none() {
        return None;
    }
    match status {
        NaraSentStatus::Unknown => status.action_label(lang),
        NaraSentStatus::Sent
        | NaraSentStatus::Read
        | NaraSentStatus::Resolved
        | NaraSentStatus::Queued => Some(lang.text("확인", "Verify")),
        NaraSentStatus::Sending | NaraSentStatus::Failed | NaraSentStatus::Recalled => None,
    }
}

pub(crate) fn merge_resolved_inbox_items(
    resolved_cache: &[desk_protocol::InboxItem],
    snapshot_inbox: &[desk_protocol::InboxItem],
) -> Vec<desk_protocol::InboxItem> {
    let mut seen = HashSet::new();
    let mut merged = Vec::new();
    for item in snapshot_inbox.iter().chain(resolved_cache.iter()) {
        if item.status != desk_protocol::InboxItemStatus::Resolved {
            continue;
        }
        if seen.insert(item.id.clone()) {
            merged.push(item.clone());
        }
    }
    merged
}

pub(crate) fn build_sent_items_from_inbox(
    items: &[desk_protocol::InboxItem],
    live_session_ids: &HashSet<String>,
) -> (Vec<NaraSentItem>, HashMap<String, String>) {
    let mut sent_session_map = HashMap::new();
    let sent_items = items
        .iter()
        .filter(|item| item.status == desk_protocol::InboxItemStatus::Resolved)
        .take(50)
        .map(|item| {
            if let Some(sid) = normalize_sent_session_id(item.session_id.as_deref())
                && live_session_ids.contains(&sid)
            {
                sent_session_map.insert(item.id.clone(), sid);
            }
            let recipient = item
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("확인함")
                .to_string();
            let sent_at = item
                .resolved_at
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    let updated = item.updated_at.trim();
                    (!updated.is_empty()).then_some(updated)
                })
                .unwrap_or("확인함")
                .to_string();
            NaraSentItem {
                id: item.id.clone(),
                recipient,
                summary: item.title.clone(),
                sent_at,
                status: NaraSentStatus::Resolved,
                blocked_reason: None,
            }
        })
        .collect();
    (sent_items, sent_session_map)
}

pub fn filter_open_inbox_items(items: Vec<InboxItemView>) -> Vec<InboxItemView> {
    items.into_iter().filter(|item| item.is_open()).collect()
}

pub fn count_actionable_inbox_items(items: &[InboxItemView]) -> usize {
    items.iter().filter(|item| item.is_actionable()).count()
}

pub type ApproveHandler = Arc<dyn Fn(InboxItemView, bool) + Send + Sync>;
pub type DismissHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type JumpSessionHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type BotApprovalDecideHandler = Arc<dyn Fn(BotApprovalCard, bool) + Send + Sync>;
pub type BotQuestionAnswerHandler = Arc<dyn Fn(BotApprovalCard, String) + Send + Sync>;
pub type RecheckHandler = Arc<dyn Fn() + Send + Sync>;
pub type AttachRetryHandler = Arc<dyn Fn(String, AfAttachRetryRequest) + Send + Sync>;
pub type ToolApprovalDecideHandler = Arc<
    dyn Fn(
            SessionToolApprovalRecord,
            crate::thread_pane::session_tool_approvals::ToolApprovalDecisionKind,
        ) + Send
        + Sync,
>;

fn render_tool_approval_inbox_card(
    ix: usize,
    approval: SessionToolApprovalRecord,
    pane: &InboxPane,
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> gpui::Div {
    let busy = pane.is_tool_approval_busy(&approval.approval_id) || pane.tool_actions_blocked();
    let expanded = pane
        .expanded_tool_approval_ids
        .contains(&approval.approval_id);
    let (input_preview, preview_state) = crate::thread_pane::session_tool_approvals::body_of(
        &approval,
        pane.read_only_connection,
        expanded,
    );
    let shown_tool_name = crate::thread_pane::session_tool_approvals::displayed_tool_name(
        &approval,
        pane.read_only_connection,
    );
    let has_hidden_bidi = crate::thread_pane::session_tool_approvals::has_hidden_bidi_chars(
        &approval,
        pane.read_only_connection,
    );
    let is_plan_tool =
        crate::thread_pane::session_tool_approvals::is_plan_tool_approval_record(&approval);
    let fallback_plan = pane.fallback_plan_for_tool_approval(&approval);
    let extracted_input_plan = is_plan_tool
        .then(|| desk_protocol::extract_plan_body_from_tool_input(&approval.tool_input))
        .flatten();
    let plan_body_from_input = extracted_input_plan
        .as_deref()
        .is_some_and(|text| !desk_protocol::is_empty_plan_body(text));
    let is_empty_plan_tool =
        crate::thread_pane::session_tool_approvals::is_tool_approval_empty_plan_with_fallback(
            &approval,
            fallback_plan,
        );
    let safe_fallback_plan = (!plan_body_from_input)
        .then_some(fallback_plan)
        .flatten()
        .map(|p| {
            if pane.read_only_connection {
                crate::thread_pane::session_tool_approvals::mask_secrets_text(p)
            } else {
                p.to_string()
            }
        });
    let has_hidden_bidi = has_hidden_bidi
        || (is_plan_tool
            && safe_fallback_plan
                .as_deref()
                .is_some_and(desk_protocol::contains_visible_bidi_or_invisible));
    let input_preview = if is_plan_tool
        && !is_empty_plan_tool
        && !plan_body_from_input
        && let Some(plan) = safe_fallback_plan.as_deref()
    {
        let vis_plan = desk_protocol::format_visible_bidi_and_invisible(plan);
        if desk_protocol::trim_ascii_whitespace(&input_preview).is_empty() {
            vis_plan
        } else {
            format!("{vis_plan}\n{input_preview}")
        }
    } else {
        input_preview
    };
    let approve_busy = busy || preview_state.is_truncated() || is_empty_plan_tool;
    let show_truncated_notice =
        preview_state.is_truncated() && !pane.read_only_connection && !pane.tool_actions_blocked();
    let (approve_bg, approve_fg) = primary_action_style(palette, !approve_busy);
    let (reject_fg, reject_bg, reject_border) = danger_pill_colors(palette);
    let mut risk_label = format!("위험 {}", approval.risk_level.label_ko());
    if let Some(left) = crate::thread_pane::session_tool_approvals::time_left_ko(
        &approval.expires_at,
        chrono::Utc::now().timestamp_millis(),
    ) {
        risk_label = format!("{risk_label} · {left}");
    }
    let deny_record = approval.clone();
    let stop_record = approval.clone();
    let allow_record = approval.clone();
    let aid_busy_deny = approval.approval_id.clone();
    let aid_busy_stop = approval.approval_id.clone();
    let aid_busy_allow = approval.approval_id.clone();
    let aid_expand = approval.approval_id.clone();
    let needs_check = pane.connection.tools_need_check();
    amber_rimmed_card(palette)
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .p(px(space::S3_5U))
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(format!("도구 승인 · {shown_tool_name}")),
                )
                .child(div().flex_shrink_0().child(status_pill(
                    palette,
                    if needs_check { NEEDS_CHECK.glyph } else { "" },
                    if needs_check {
                        NEEDS_CHECK.label.to_string()
                    } else {
                        risk_label
                    },
                    StatusTone::Needs,
                ))),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .child(input_preview),
        )
        .children({
            let mut reasons = Vec::new();
            if is_empty_plan_tool {
                reasons.push(crate::ui_components::nara::ApprovalWarningReason::new(
                    crate::ui_components::nara::ApprovalWarningKind::EmptyPlan,
                    "빈 계획은 승인할 수 없어요. 계획 내용이 채워진 뒤 다시 확인해 주세요.",
                ));
            }
            if let Some(sec_warn) = approval.security_warning_text() {
                let raw_sec = if pane.read_only_connection {
                    crate::thread_pane::session_tool_approvals::mask_secrets_text(sec_warn)
                } else {
                    sec_warn.to_string()
                };
                let visible_sec = desk_protocol::format_visible_bidi_and_invisible(&raw_sec);
                let short_sec =
                    crate::ui_components::truncate_utf8_preview(&visible_sec, 120, "…");
                reasons.push(
                    crate::ui_components::nara::ApprovalWarningReason::with_raw_detail(
                        crate::ui_components::nara::ApprovalWarningKind::SecurityWarning,
                        format!("제공자 보안 경고 (자동 허용 제외): {short_sec}"),
                        visible_sec,
                    ),
                );
            }
            if has_hidden_bidi
                || approval
                    .security_warning_text()
                    .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
            {
                reasons.push(crate::ui_components::nara::ApprovalWarningReason::new(
                    crate::ui_components::nara::ApprovalWarningKind::HiddenChars,
                    crate::thread_pane::session_tool_approvals::HIDDEN_BIDI_NOTICE,
                ));
            }
            if show_truncated_notice {
                reasons.push(crate::ui_components::nara::ApprovalWarningReason::new(
                    crate::ui_components::nara::ApprovalWarningKind::Truncated,
                    crate::thread_pane::session_tool_approvals::TRUNCATED_NOTICE,
                ));
            }
            let raw_key = format!("warn-raw:{}", approval.approval_id);
            let raw_expanded = pane.expanded_tool_approval_ids.contains(&raw_key);
            let toggle_handle = cx.entity();
            let toggle_key = raw_key.clone();
            crate::ui_components::nara::render_approval_warning(
                crate::ui_components::nara::ApprovalWarningSpec {
                    request_id: format!("inbox-tool-{}", approval.approval_id),
                    reasons,
                    raw_expanded,
                    lang: pane.display_lang,
                    review_action_label: None,
                    on_toggle_raw: Some(std::rc::Rc::new(move |_, cx| {
                        toggle_handle.update(cx, |this, cx| {
                            this.toggle_tool_approval_expanded(&toggle_key);
                            cx.notify();
                        });
                    })),
                    on_review: None,
                },
                palette,
            )
        })
        .when(preview_state.shows_toggle(), |card| {
            let label = preview_state.toggle_label();
            card.child(
                div().w_full().flex_shrink_0().flex().justify_start().child(
                    crate::ui_components::render_secondary_button(
                        ("inbox-tool-approval-expand", ix),
                        label,
                        palette,
                    )
                    .flex_shrink_0()
                    .text_size(px(type_scale::XS2))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_tool_approval_expanded(&aid_expand);
                        cx.notify();
                    })),
                ),
            )
        })
        .children(inbox_connection::render_tool_recheck(
            ("inbox-tool-approval-recheck", ix),
            pane,
            palette,
            cx,
        ))
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(space::S2U))
                .child(
                    div()
                        .id(("inbox-tool-approval-deny", ix))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3U))
                        .py(px(space::S1U))
                        .rounded(px(radius::MD))
                        .bg(if is_plan_tool {
                            rgb(palette.s2)
                        } else {
                            reject_bg
                        })
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(if is_plan_tool {
                            rgba(palette.line)
                        } else {
                            reject_border
                        })
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_plan_tool {
                            rgb(palette.fg)
                        } else {
                            reject_fg
                        })
                        .when(!busy, |d| {
                            let kind = if is_plan_tool {
                                crate::thread_pane::session_tool_approvals::ToolApprovalDecisionKind::RevisePlan
                            } else {
                                crate::thread_pane::session_tool_approvals::ToolApprovalDecisionKind::Deny
                            };
                            d.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.try_begin_tool_approval(&aid_busy_deny, false) {
                                        return;
                                    }
                                    (this.on_decide_tool_approval)(deny_record.clone(), kind);
                                    cx.notify();
                                }))
                        })
                        .when(busy, |d| d.opacity(opacity::DISABLED))
                        .child(if is_plan_tool {
                            "고쳐 달라고 하기"
                        } else {
                            "거절"
                        }),
                )
                .when(is_plan_tool, |row| {
                    row.child(
                        div()
                            .id(("inbox-tool-approval-stop", ix))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S3U))
                            .py(px(space::S1U))
                            .rounded(px(radius::MD))
                            .bg(reject_bg)
                            .border(px(crate::theme::border::HAIRLINE))
                            .border_color(reject_border)
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(reject_fg)
                            .when(!busy, |d| {
                                d.cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.try_begin_tool_approval(&aid_busy_stop, false) {
                                            return;
                                        }
                                        (this.on_decide_tool_approval)(
                                            stop_record.clone(),
                                            crate::thread_pane::session_tool_approvals::ToolApprovalDecisionKind::StopPlan,
                                        );
                                        cx.notify();
                                    }))
                            })
                            .when(busy, |d| d.opacity(opacity::DISABLED))
                            .child("그만두기"),
                    )
                })
                .child(
                    div()
                        .id(("inbox-tool-approval-approve", ix))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3U))
                        .py(px(space::S1U))
                        .rounded(px(radius::MD))
                        .bg(approve_bg)
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(approve_fg)
                        .when(!approve_busy, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.try_begin_tool_approval(&aid_busy_allow, true) {
                                        return;
                                    }
                                    (this.on_decide_tool_approval)(
                                        allow_record.clone(),
                                        crate::thread_pane::session_tool_approvals::ToolApprovalDecisionKind::Approve,
                                    );
                                    cx.notify();
                                }))
                        })
                        .when(approve_busy, |d| d.opacity(opacity::DISABLED))
                        .child("승인"),
                ),
        )
}

#[derive(Debug, Default)]
pub struct AttachRetryState {
    pub targets: HashMap<String, AfAttachRetryRequest>,
    pub in_flight_ids: HashSet<String>,
}

impl AttachRetryState {
    pub fn target_for(&self, item: &InboxItemView) -> Option<AfAttachRetryRequest> {
        if !item.is_attach_retryable_af() {
            return None;
        }
        self.targets.get(&item.id).cloned()
    }

    pub fn is_in_flight(&self, item_id: &str) -> bool {
        self.in_flight_ids.contains(item_id)
    }

    pub fn begin(
        &mut self,
        item: &InboxItemView,
        gate_blocked: bool,
        other_busy: bool,
    ) -> Option<AfAttachRetryRequest> {
        if gate_blocked || other_busy || self.is_in_flight(&item.id) {
            return None;
        }
        let target = self.target_for(item)?;
        self.in_flight_ids.insert(item.id.clone());
        Some(target)
    }

    pub fn finish(&mut self, item_id: &str) {
        self.in_flight_ids.remove(item_id);
    }

    pub fn retain_open(&mut self, open_items: &[InboxItemView]) {
        self.in_flight_ids
            .retain(|id| open_items.iter().any(|it| &it.id == id));
    }
}

pub struct InboxPane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub english: bool,
    pub display_lang: NaraDisplayLang,
    pub open_items: Vec<InboxItemView>,
    pub bot_approvals: Vec<BotApprovalCard>,
    pub tool_approvals: Vec<SessionToolApprovalRecord>,
    pub busy_tool_approval_id: Option<String>,
    pub expanded_tool_approval_ids: HashSet<String>,
    pub shared_in_flight_tool_approvals: Arc<Mutex<HashSet<String>>>,
    pub selected_bot_question_options: HashMap<String, String>,
    pub session_plan_bodies: HashMap<String, String>,
    pub session_plans_by_turn: HashMap<String, HashMap<String, String>>,
    pub turn_scoped_plan_sessions: HashSet<String>,
    pub question_metas: HashMap<String, SessionQuestionMeta>,
    pub malformed_question_ids: HashSet<String>,
    pub question_drafts: SessionQuestionDraftStore,
    pub attach_retry: AttachRetryState,
    pub active_filter: InboxFilter,
    pub view_mode: InboxViewMode,
    pub sent_items: Vec<NaraSentItem>,
    pub sent_sessions: HashMap<String, String>,
    pub deferred_item_keys: HashSet<String>,
    pub selected_item_id: Option<String>,
    pub error_message: Option<String>,
    pub status_notice: Option<String>,
    pub bot_action_error: Option<String>,
    pub bot_action_busy: bool,
    pub busy_item_id: Option<String>,
    pub gate_blocked: bool,
    pub read_only_connection: bool,
    pub connection: InboxConnection,
    scroll_handle: ScrollHandle,
    pub(crate) detail_scroll_handle: ScrollHandle,
    #[cfg(feature = "gallery")]
    pub(crate) settle_detail_slide: bool,
    on_decide: ApproveHandler,
    on_cancel: Option<Arc<dyn Fn(InboxItemView) + Send + Sync>>,
    on_dismiss: DismissHandler,
    on_jump_session: JumpSessionHandler,
    on_decide_bot_approval: BotApprovalDecideHandler,
    on_answer_bot_question: BotQuestionAnswerHandler,
    on_respond_question: SessionQuestionRespondHandler,
    on_attach_retry: AttachRetryHandler,
    on_recheck: RecheckHandler,
    on_decide_tool_approval: ToolApprovalDecideHandler,
    on_verify_sent: Option<SentItemActionHandler>,
    on_refresh_sent: Option<Arc<dyn Fn() + Send + Sync>>,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
}

impl InboxPane {
    pub fn new(
        cx: &mut Context<Self>,
        on_decide: ApproveHandler,
        on_dismiss: DismissHandler,
        on_jump_session: JumpSessionHandler,
        on_decide_bot_approval: BotApprovalDecideHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            english: false,
            display_lang: NaraDisplayLang::Ko,
            open_items: Vec::new(),
            bot_approvals: Vec::new(),
            tool_approvals: Vec::new(),
            busy_tool_approval_id: None,
            expanded_tool_approval_ids: HashSet::new(),
            shared_in_flight_tool_approvals: Arc::new(Mutex::new(HashSet::new())),
            selected_bot_question_options: HashMap::new(),
            session_plan_bodies: HashMap::new(),
            session_plans_by_turn: HashMap::new(),
            turn_scoped_plan_sessions: HashSet::new(),
            question_metas: HashMap::new(),
            malformed_question_ids: HashSet::new(),
            question_drafts: SessionQuestionDraftStore::default(),
            attach_retry: AttachRetryState::default(),
            active_filter: InboxFilter::All,
            view_mode: InboxViewMode::Sift,
            sent_items: Vec::new(),
            sent_sessions: HashMap::new(),
            deferred_item_keys: HashSet::new(),
            selected_item_id: None,
            error_message: None,
            status_notice: None,
            bot_action_error: None,
            bot_action_busy: false,
            busy_item_id: None,
            gate_blocked: false,
            read_only_connection: false,
            connection: InboxConnection::default(),
            scroll_handle: ScrollHandle::new(),
            detail_scroll_handle: ScrollHandle::new(),
            #[cfg(feature = "gallery")]
            settle_detail_slide: false,
            on_decide,
            on_cancel: None,
            on_dismiss,
            on_jump_session,
            on_decide_bot_approval,
            on_answer_bot_question: Arc::new(|_, _| {}),
            on_respond_question: Arc::new(|_, _, _, _| Ok(())),
            on_attach_retry: Arc::new(|_, _| {}),
            on_recheck: Arc::new(|| {}),
            on_decide_tool_approval: Arc::new(|_, _| {}),
            on_verify_sent: None,
            on_refresh_sent: None,
            layout_probe: None,
        }
    }

    pub fn with_recheck_handler(mut self, handler: RecheckHandler) -> Self {
        self.on_recheck = handler;
        self
    }

    pub fn with_cancel_handler(
        mut self,
        handler: Arc<dyn Fn(InboxItemView) + Send + Sync>,
    ) -> Self {
        self.on_cancel = Some(handler);
        self
    }

    pub fn set_session_plan_context(
        &mut self,
        session_id: String,
        latest_turn_plan: Option<String>,
        plans_by_turn: HashMap<String, String>,
        turn_scoped: bool,
    ) {
        match latest_turn_plan.filter(|p| !desk_protocol::is_empty_plan_body(p)) {
            Some(body) => {
                self.session_plan_bodies.insert(session_id.clone(), body);
            }
            None => {
                self.session_plan_bodies.remove(&session_id);
            }
        }
        let filtered_turns: HashMap<String, String> = plans_by_turn
            .into_iter()
            .filter(|(k, v)| !k.trim().is_empty() && !desk_protocol::is_empty_plan_body(v))
            .collect();
        if filtered_turns.is_empty() {
            self.session_plans_by_turn.remove(&session_id);
        } else {
            self.session_plans_by_turn
                .insert(session_id.clone(), filtered_turns);
        }
        if turn_scoped {
            self.turn_scoped_plan_sessions.insert(session_id);
        } else {
            self.turn_scoped_plan_sessions.remove(&session_id);
        }
    }

    pub(crate) fn fallback_plan_for_tool_approval(
        &self,
        approval: &SessionToolApprovalRecord,
    ) -> Option<&str> {
        if self
            .turn_scoped_plan_sessions
            .contains(&approval.session_id)
            && !approval.turn_id.trim().is_empty()
        {
            return self
                .session_plans_by_turn
                .get(&approval.session_id)
                .and_then(|turns| turns.get(approval.turn_id.trim()))
                .map(String::as_str);
        }
        self.session_plan_bodies
            .get(&approval.session_id)
            .map(String::as_str)
    }

    pub(crate) fn effective_plan_body_for(&self, item: &InboxItemView) -> Option<String> {
        if !crate::thread_pane::is_plan_approval_item(item) {
            return None;
        }
        let extracted = desk_protocol::extract_plan_body_from_text(&item.body);
        if !desk_protocol::is_empty_plan_body(&extracted) {
            return Some(extracted);
        }
        if let Some(sid) = item.session_id.as_deref()
            && let Some(plan) = self.session_plan_bodies.get(sid)
            && !desk_protocol::is_empty_plan_body(plan)
        {
            return Some(plan.clone());
        }
        Some(extracted)
    }

    pub(crate) fn is_empty_plan_for(&self, item: &InboxItemView) -> bool {
        if !crate::thread_pane::is_plan_approval_item(item) {
            return false;
        }
        self.effective_plan_body_for(item)
            .as_deref()
            .is_none_or(desk_protocol::is_empty_plan_body)
    }

    pub fn with_tool_approval_decide_handler(mut self, handler: ToolApprovalDecideHandler) -> Self {
        self.on_decide_tool_approval = handler;
        self
    }

    pub fn with_shared_tool_approval_in_flight(
        mut self,
        shared: Arc<Mutex<HashSet<String>>>,
    ) -> Self {
        self.shared_in_flight_tool_approvals = shared;
        self
    }

    pub fn is_tool_approval_busy(&self, approval_id: &str) -> bool {
        self.busy_tool_approval_id.as_deref() == Some(approval_id)
            || self
                .shared_in_flight_tool_approvals
                .lock()
                .ok()
                .is_some_and(|ids| ids.contains(approval_id))
    }

    pub fn try_begin_tool_approval(&mut self, approval_id: &str, approve: bool) -> bool {
        if self.busy_tool_approval_id.is_some() || self.tool_actions_blocked() {
            return false;
        }
        if !crate::thread_pane::session_tool_approvals::can_begin_inbox_tool_approval_with_turn_plans(
            &self.tool_approvals,
            &self.expanded_tool_approval_ids,
            approval_id,
            self.read_only_connection,
            approve,
            &self.session_plan_bodies,
            &self.session_plans_by_turn,
            &self.turn_scoped_plan_sessions,
        ) {
            return false;
        }
        if let Ok(mut shared) = self.shared_in_flight_tool_approvals.lock()
            && !shared.insert(approval_id.to_string())
        {
            return false;
        }
        self.busy_tool_approval_id = Some(approval_id.to_string());
        true
    }

    pub fn finish_tool_approval(&mut self, approval_id: &str) {
        if let Ok(mut shared) = self.shared_in_flight_tool_approvals.lock() {
            shared.remove(approval_id);
        }
        if self.busy_tool_approval_id.as_deref() == Some(approval_id) {
            self.busy_tool_approval_id = None;
        }
    }

    pub fn with_attach_retry_handler(mut self, handler: AttachRetryHandler) -> Self {
        self.on_attach_retry = handler;
        self
    }

    pub fn set_sent_items(&mut self, items: Vec<NaraSentItem>, sessions: HashMap<String, String>) {
        let valid_ids: HashSet<&str> = items.iter().map(|it| it.id.as_str()).collect();
        self.sent_sessions = sessions
            .into_iter()
            .filter(|(id, _)| valid_ids.contains(id.as_str()))
            .filter_map(|(id, sid)| normalize_sent_session_id(Some(&sid)).map(|s| (id, s)))
            .collect();
        self.sent_items = items;
    }

    pub fn set_on_verify_sent(&mut self, handler: Option<SentItemActionHandler>) {
        self.on_verify_sent = handler;
    }

    pub fn set_on_refresh_sent(&mut self, handler: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.on_refresh_sent = handler;
    }

    pub(crate) fn current_sift_target(&self, item: &InboxItemView) -> Option<InboxItemView> {
        let current = self.open_items.iter().find(|it| {
            it.id == item.id
                && it.request_id == item.request_id
                && it.kind == item.kind
                && it.title == item.title
                && it.body == item.body
        })?;
        if self.actions_blocked() || !self.is_sift_eligible(current) {
            return None;
        }
        Some(current.clone())
    }

    pub fn verify_sent_item(&self, item_id: &str) -> bool {
        let Some(item) = self.sent_items.iter().find(|it| it.id == item_id) else {
            return false;
        };
        let Some(sid) = self
            .sent_sessions
            .get(&item.id)
            .and_then(|s| normalize_sent_session_id(Some(s)))
        else {
            return false;
        };
        if sent_item_verify_label(
            item.status,
            Some(&sid),
            self.gate_blocked,
            self.on_verify_sent.is_some(),
        )
        .is_none()
        {
            return false;
        }
        if let Some(handler) = &self.on_verify_sent {
            handler(sid);
            return true;
        }
        false
    }

    pub fn is_sift_eligible(&self, item: &InboxItemView) -> bool {
        let is_question = item.is_question()
            || self.question_meta_for(item).is_some()
            || self.is_malformed_question(item);
        is_sift_item_eligible(item, is_question, self.is_item_busy(&item.id))
    }

    pub fn defer_sift_item(&mut self, item: &InboxItemView) {
        self.deferred_item_keys.insert(sift_defer_key(item));
        self.status_notice = Some("이번 목록에서 잠시 보류했습니다.".to_string());
    }

    pub fn sent_tab_label(&self) -> String {
        sent_tab_label_for_lang(self.sent_items.len(), self.display_lang)
    }

    pub fn with_bot_question_answer_handler(mut self, handler: BotQuestionAnswerHandler) -> Self {
        self.on_answer_bot_question = handler;
        self
    }

    pub fn with_question_respond_handler(mut self, handler: SessionQuestionRespondHandler) -> Self {
        self.on_respond_question = handler;
        self
    }

    pub fn with_shared_question_in_flight(
        mut self,
        in_flight: Arc<Mutex<HashSet<(String, String)>>>,
    ) -> Self {
        self.question_drafts = SessionQuestionDraftStore::with_shared_in_flight(in_flight);
        self
    }

    pub fn set_question_metas(&mut self, metas: HashMap<String, SessionQuestionMeta>) {
        self.question_metas = metas;
        let open_refs: Vec<&SessionQuestionMeta> = self.question_metas.values().collect();
        self.question_drafts.retain_open(&open_refs);
    }

    pub fn set_malformed_question_ids(&mut self, ids: HashSet<String>) {
        self.malformed_question_ids = ids;
    }

    pub fn question_meta_for(&self, item: &InboxItemView) -> Option<&SessionQuestionMeta> {
        if !item.is_open()
            || item.is_af_managed()
            || !item.kind.trim().eq_ignore_ascii_case("question")
        {
            return None;
        }
        self.question_metas.get(&item.id)
    }

    pub fn is_malformed_question(&self, item: &InboxItemView) -> bool {
        item.is_open()
            && !item.is_af_managed()
            && item.kind.trim().eq_ignore_ascii_case("question")
            && self.malformed_question_ids.contains(&item.id)
    }

    pub(crate) fn selected_detail_item(&self) -> Option<&InboxItemView> {
        self.selected_item_id
            .as_deref()
            .and_then(|sel| self.open_items.iter().find(|it| it.id == sel))
    }

    pub(crate) fn has_selected_answerable_question_card(&self) -> bool {
        if self.actions_blocked() {
            return false;
        }
        let Some(item) = self.selected_detail_item() else {
            return false;
        };
        let Some(meta) = self.question_meta_for(item) else {
            return false;
        };
        meta.verify_for_surface(None, None).is_ok()
            && !self
                .question_drafts
                .is_in_flight(&meta.session_id, &meta.request_id)
    }

    pub fn finish_question_respond(
        &mut self,
        session_id: &str,
        request_id: &str,
        result: &Result<desk_protocol::SessionRequestRespondReceipt, SessionQuestionRespondError>,
    ) {
        self.question_drafts
            .finish_respond(session_id, request_id, result);
        match result {
            Ok(_) => {
                self.error_message = None;
                self.status_notice = self.question_drafts.status_notice.clone();
            }
            Err(err) => {
                self.status_notice = None;
                let has_matching_card = self
                    .question_metas
                    .values()
                    .any(|meta| meta.session_id == session_id && meta.request_id == request_id);
                self.error_message = err.fallback_pane_error(has_matching_card);
            }
        }
    }

    pub fn select_bot_question_option(
        &mut self,
        card_id: impl Into<String>,
        option: impl Into<String>,
    ) {
        let cid = card_id.into();
        let opt = option.into();
        if !cid.trim().is_empty() && !desk_protocol::trim_ascii_whitespace(&opt).is_empty() {
            self.selected_bot_question_options.insert(cid, opt);
        }
    }

    pub fn set_attach_retry_targets(&mut self, targets: HashMap<String, AfAttachRetryRequest>) {
        self.attach_retry.targets = targets;
    }

    pub fn attach_retry_target_for(&self, item: &InboxItemView) -> Option<AfAttachRetryRequest> {
        self.attach_retry.target_for(item)
    }

    pub fn is_item_busy(&self, item_id: &str) -> bool {
        self.busy_item_id.as_deref() == Some(item_id) || self.attach_retry.is_in_flight(item_id)
    }

    pub fn trigger_attach_retry(&mut self, item: &InboxItemView) -> bool {
        let other_busy = self.busy_item_id.as_deref() == Some(item.id.as_str());
        let blocked = self.actions_blocked();
        let Some(target) = self.attach_retry.begin(item, blocked, other_busy) else {
            return false;
        };
        self.error_message = None;
        self.status_notice = None;
        (self.on_attach_retry)(item.id.clone(), target);
        true
    }

    pub fn finish_attach_retry(&mut self, item_id: &str, result: Result<String, String>) {
        self.attach_retry.finish(item_id);
        if self.busy_item_id.as_deref() == Some(item_id) {
            self.busy_item_id = None;
        }
        match result {
            Ok(msg) => {
                self.error_message = None;
                self.status_notice = Some(msg);
            }
            Err(err) => {
                self.status_notice = None;
                self.error_message = Some(err);
            }
        }
    }

    pub fn filtered_items(&self) -> Vec<InboxItemView> {
        self.open_items
            .iter()
            .filter(|item| self.active_filter.matches(item))
            .cloned()
            .collect()
    }

    #[cfg(all(unix, feature = "test-support"))]
    pub(crate) fn decision_handler(&self) -> BotApprovalDecideHandler {
        self.on_decide_bot_approval.clone()
    }

    pub fn visible_bot_approvals(&self) -> &[BotApprovalCard] {
        match self.active_filter {
            InboxFilter::All | InboxFilter::Approval => &self.bot_approvals,
            InboxFilter::Review | InboxFilter::Blocked => &[],
        }
    }

    pub fn set_items(&mut self, items: Vec<InboxItemView>) {
        self.open_items = filter_open_inbox_items(items);
        if let Some(sel) = &self.selected_item_id
            && !self.open_items.iter().any(|it| &it.id == sel)
        {
            self.selected_item_id = None;
        }
        self.busy_item_id = None;
        self.malformed_question_ids
            .retain(|id| self.open_items.iter().any(|it| &it.id == id));
        self.deferred_item_keys
            .retain(|key| self.open_items.iter().any(|it| sift_defer_key(it) == *key));
        self.attach_retry.retain_open(&self.open_items);
    }

    pub fn set_bot_approvals(&mut self, cards: Vec<BotApprovalCard>) {
        prune_selected_bot_question_options(&mut self.selected_bot_question_options, &cards);
        self.bot_approvals = cards;
    }

    pub fn visible_tool_approvals(&self) -> &[SessionToolApprovalRecord] {
        match self.active_filter {
            InboxFilter::All | InboxFilter::Approval => &self.tool_approvals,
            InboxFilter::Review | InboxFilter::Blocked => &[],
        }
    }

    pub fn toggle_tool_approval_expanded(&mut self, approval_id: &str) {
        if !self
            .expanded_tool_approval_ids
            .insert(approval_id.to_string())
        {
            self.expanded_tool_approval_ids.remove(approval_id);
        }
    }

    pub fn set_tool_approvals(&mut self, items: Vec<SessionToolApprovalRecord>) {
        self.tool_approvals = items
            .into_iter()
            .filter(|a| a.status == ToolApprovalStatus::Pending)
            .collect();
        self.expanded_tool_approval_ids
            .retain(|id| self.tool_approvals.iter().any(|a| &a.approval_id == id));
        if let Some(busy_id) = &self.busy_tool_approval_id {
            let still_pending = self
                .tool_approvals
                .iter()
                .any(|a| &a.approval_id == busy_id);
            let still_shared = self
                .shared_in_flight_tool_approvals
                .lock()
                .ok()
                .is_some_and(|ids| ids.contains(busy_id));
            if !still_pending && !still_shared {
                self.busy_tool_approval_id = None;
            }
        }
    }

    pub(crate) fn clear_tool_approvals_on_disconnect(&mut self) {
        self.tool_approvals.clear();
        self.expanded_tool_approval_ids.clear();
        if let Some(busy_id) = self.busy_tool_approval_id.take()
            && let Ok(mut shared) = self.shared_in_flight_tool_approvals.lock()
        {
            shared.remove(&busy_id);
        }
        self.busy_item_id = None;
        self.bot_action_busy = false;
        self.error_message = None;
    }

    pub(crate) fn reset_for_connection(
        &mut self,
        shared_in_flight: Arc<Mutex<HashSet<(String, String)>>>,
    ) {
        self.bot_action_busy = false;
        self.busy_tool_approval_id = None;
        self.tool_approvals.clear();
        self.expanded_tool_approval_ids.clear();
        self.read_only_connection = false;
        clear_inbox_approvals_and_errors(
            &mut self.bot_approvals,
            &mut self.selected_bot_question_options,
            &mut self.error_message,
            &mut self.bot_action_error,
        );
        self.set_question_metas(HashMap::new());
        self.set_malformed_question_ids(HashSet::new());
        self.question_drafts =
            crate::session_question_card::SessionQuestionDraftStore::with_shared_in_flight(
                shared_in_flight,
            );
    }

    fn visible_banner_error(&self) -> Option<&str> {
        filter_visible_inbox_banner_error(
            self.error_message.as_deref(),
            self.bot_action_error.as_deref(),
            self.read_only_connection,
        )
    }

    pub fn actionable_count(&self) -> usize {
        count_actionable_inbox_items(&self.open_items)
            + self.bot_approvals.len()
            + self.tool_approvals.len()
    }
}

impl Focusable for InboxPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn inbox_kind_spec_for_item(item: &InboxItemView) -> StatusBadgeSpec {
    if item.is_factory_paused && item.kind.trim().eq_ignore_ascii_case("message") {
        return StatusBadgeSpec {
            glyph: "!",
            label: "공장 정지",
            tone: StatusTone::Failed,
        };
    }
    inbox_kind_spec(&item.kind)
}

fn inbox_kind_spec(kind: &str) -> StatusBadgeSpec {
    match kind.trim().to_ascii_lowercase().as_str() {
        "pr_review" => StatusBadgeSpec {
            glyph: "✓",
            label: "병합 검토",
            tone: StatusTone::Done,
        },
        "spec_approval" => StatusBadgeSpec {
            glyph: "◉",
            label: "스펙 승인",
            tone: StatusTone::Needs,
        },
        "run_failed" => StatusBadgeSpec {
            glyph: "⊘",
            label: "실행 막힘",
            tone: StatusTone::Failed,
        },
        "conflict" => StatusBadgeSpec {
            glyph: "!",
            label: "충돌",
            tone: StatusTone::Refusal,
        },
        "setup_change" => StatusBadgeSpec {
            glyph: "◌",
            label: "설정 변경",
            tone: StatusTone::Refusal,
        },
        "cleanup_failed" => StatusBadgeSpec {
            glyph: "◌",
            label: "정리 실패",
            tone: StatusTone::Refusal,
        },
        "message" => StatusBadgeSpec {
            glyph: "•",
            label: "안내",
            tone: StatusTone::Idle,
        },
        other => badge_for_inbox_kind(other, false),
    }
}

fn priority_badge_spec(priority: &str) -> StatusBadgeSpec {
    match priority.trim().to_ascii_lowercase().as_str() {
        "critical" | "urgent" => StatusBadgeSpec {
            glyph: "!",
            label: "긴급",
            tone: StatusTone::Failed,
        },
        "high" => StatusBadgeSpec {
            glyph: "▲",
            label: "높음",
            tone: StatusTone::Needs,
        },
        "low" => StatusBadgeSpec {
            glyph: "▾",
            label: "낮음",
            tone: StatusTone::Idle,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "보통",
            tone: StatusTone::Idle,
        },
    }
}

fn render_managed_readonly_chip(palette: &'static ThemePalette) -> gpui::Div {
    let (fg, bg, border) = palette.badge_colors(StatusTone::Sealed);
    div()
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded_full()
        .bg(bg)
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(border)
        .text_size(px(type_scale::legacy::T12))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .whitespace_nowrap()
        .child("❖")
        .child("검증 기록 · 읽기 전용")
}

impl Render for InboxPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let viewport_width: f32 = window.viewport_size().width.into();
        let stacked_narrow = viewport_width < 680.0;
        let pane_w = (viewport_width - 260.0).max(320.0);
        let detail_w = if stacked_narrow {
            viewport_width.max(320.0)
        } else if pane_w < 780.0 {
            (pane_w * 0.44).clamp(240.0, 356.0)
        } else {
            356.0
        };
        let total_count = self.open_items.len();
        let bot_total_count = self.bot_approvals.len();
        let tool_total_count = self.tool_approvals.len();
        let combined_total = total_count + bot_total_count + tool_total_count;
        let actionable = self.actionable_count();
        let filtered = self.filtered_items();
        let filtered_count = filtered.len();
        let visible_bot_cards: Vec<BotApprovalCard> = self.visible_bot_approvals().to_vec();
        let visible_bot_count = visible_bot_cards.len();
        let visible_tool_cards: Vec<SessionToolApprovalRecord> =
            self.visible_tool_approvals().to_vec();
        let visible_tool_count = visible_tool_cards.len();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let (action_bg, _) = primary_action_style(palette, true);

        let mut filter_row = crate::ui_components::render_segmented_toggle_group(palette).w_full();
        for (ix, filter) in InboxFilter::ALL.iter().copied().enumerate() {
            let is_active = self.active_filter == filter;
            filter_row = filter_row.child(
                crate::ui_components::render_segmented_toggle_item(
                    ("inbox-filter-pill", ix),
                    filter.label(),
                    is_active,
                    palette,
                )
                .flex_1()
                .min_w_0()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.active_filter = filter;
                    cx.notify();
                })),
            );
        }

        let mode_tabs = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        nara_action_button(
                            "inbox-mode-sift",
                            InboxViewMode::Sift.label_for(self.display_lang),
                            self.view_mode == InboxViewMode::Sift,
                            false,
                            palette,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.view_mode = InboxViewMode::Sift;
                            cx.notify();
                        })),
                    )
                    .child(
                        nara_action_button(
                            "inbox-mode-sent",
                            &self.sent_tab_label(),
                            self.view_mode == InboxViewMode::Sent,
                            false,
                            palette,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.view_mode = InboxViewMode::Sent;
                            if let Some(refresh) = &this.on_refresh_sent {
                                refresh();
                            }
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .when(
                        self.view_mode == InboxViewMode::Sift && actionable > 0,
                        |d| {
                            d.child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(action_bg)
                                    .child(lang_format!(
                                        self.display_lang,
                                        "대기 {actionable}건",
                                        "{actionable} pending"
                                    )),
                            )
                        },
                    )
                    .child(
                        div()
                            .id("inbox-refresh-btn")
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .cursor_pointer()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.view_mode == InboxViewMode::Sent {
                                    if let Some(refresh) = &this.on_refresh_sent {
                                        refresh();
                                    }
                                } else {
                                    (this.on_recheck)();
                                }
                                cx.notify();
                            }))
                            .child(icon_svg(
                                IconName::Refresh,
                                component_size::ICON_SM,
                                Hsla::from(rgb(palette.fg2)),
                            ))
                            .child(self.display_lang.text("새로고침", "Refresh")),
                    ),
            );
        let header = div()
            .flex_shrink_0()
            .w_full()
            .flex()
            .justify_center()
            .px(px(space::S6U))
            .pt(px(space::S4U))
            .pb(px(space::S4U))
            .child(
                div()
                    .w_full()
                    .max_w(px(crate::theme::thread_layout::READING_MAX_WIDTH_PX))
                    .flex()
                    .flex_col()
                    .gap(px(space::S3U))
                    .child(mode_tabs)
                    .when(
                        self.view_mode == InboxViewMode::Sift && combined_total > 0,
                        |d| d.child(filter_row),
                    ),
            );

        let mut root = div()
            .id("inbox-pane")
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window);
                    cx.notify();
                }),
            )
            .flex()
            .flex_col()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(rgb(palette.bg));

        if let Some(err) = self.visible_banner_error() {
            root = root.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S6U))
                    .py(px(space::S2U))
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        } else if let Some(notice) = self.status_notice.as_ref() {
            let (done_fg, done_bg, done_border) = palette.badge_colors(StatusTone::Done);
            root = root.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S6U))
                    .py(px(space::S2U))
                    .bg(done_bg)
                    .border_b_1()
                    .border_color(done_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(done_fg)
                    .child(notice.clone()),
            );
        }

        if self.view_mode == InboxViewMode::Sent {
            return root
                .child(header)
                .child(render_sent_items_view(self, palette, cx));
        }

        if combined_total == 0 {
            return root
                .child(header)
                .child(render_empty_inbox(self.display_lang, palette));
        }

        let selected_detail = self.selected_detail_item().cloned();

        let mut list_col = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header);

        if filtered_count == 0 && visible_bot_count == 0 && visible_tool_count == 0 {
            list_col = list_col.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child("선택한 필터에 맞는 항목이 없습니다."),
            );
        } else {
            let mut queue_col = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .pb(px(space::S7U));
            let sift_candidates: Vec<&InboxItemView> = filtered
                .iter()
                .filter(|item| self.is_sift_eligible(item))
                .collect();
            let remaining = sift_candidates
                .iter()
                .filter(|item| !self.deferred_item_keys.contains(&sift_defer_key(item)))
                .count();
            if let Some(lead_item) = sift_candidates
                .iter()
                .copied()
                .find(|item| !self.deferred_item_keys.contains(&sift_defer_key(item)))
            {
                let confirm_item = lead_item.clone();
                let deny_item = lead_item.clone();
                let hold_item = lead_item.clone();
                let lead_is_plan = crate::thread_pane::is_plan_approval_item(lead_item);
                let lead_effective_plan = self.effective_plan_body_for(lead_item);
                let lead_empty_plan = self.is_empty_plan_for(lead_item);
                let confirm_id =
                    gpui::SharedString::from(sift_action_button_id("confirm", lead_item));
                let deny_id = gpui::SharedString::from(sift_action_button_id("deny", lead_item));
                let hold_id = gpui::SharedString::from(sift_action_button_id("hold", lead_item));
                let sift_actions = (!self.actions_blocked()).then(|| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(
                            nara_action_button(confirm_id, "승인", true, lead_empty_plan, palette)
                                .when(!lead_empty_plan, |btn| {
                                    btn.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if let Some(current) =
                                                this.current_sift_target(&confirm_item)
                                            {
                                                this.decide(&current, true);
                                            }
                                            cx.notify();
                                        },
                                    ))
                                }),
                        )
                        .child(
                            nara_action_button(
                                deny_id,
                                if lead_is_plan {
                                    "고쳐 달라고 하기"
                                } else {
                                    "거절"
                                },
                                false,
                                false,
                                palette,
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(current) = this.current_sift_target(&deny_item) {
                                        this.decide(&current, false);
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            nara_action_button(
                                hold_id,
                                if lead_is_plan {
                                    "그만두기"
                                } else {
                                    "보류"
                                },
                                false,
                                false,
                                palette,
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(current) = this.current_sift_target(&hold_item) {
                                        if lead_is_plan {
                                            this.cancel(&current);
                                        } else {
                                            this.defer_sift_item(&current);
                                        }
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .into_any_element()
                });
                let (sift_title, sift_title_hidden) =
                    desk_protocol::visualize_bidi_and_invisible_chars(&lead_item.title);
                let sift_body_source = if lead_is_plan
                    && let Some(plan) = lead_effective_plan.as_deref()
                    && !desk_protocol::trim_ascii_whitespace(plan).is_empty()
                {
                    plan
                } else {
                    lead_item.body.as_str()
                };
                let (sift_reason, sift_reason_hidden) =
                    desk_protocol::visualize_bidi_and_invisible_chars(
                        &humanize_approval_reason_ko(sift_body_source),
                    );
                let sift_has_hidden = sift_title_hidden
                    || sift_reason_hidden
                    || desk_protocol::contains_visible_bidi_or_invisible(&lead_item.body);
                let sift_reason_text = if lead_empty_plan {
                    if desk_protocol::trim_ascii_whitespace(&sift_reason).is_empty() {
                        "빈 계획은 승인할 수 없어요. 계획 내용이 채워진 뒤 다시 확인해 주세요."
                            .to_string()
                    } else {
                        format!("빈 계획은 승인할 수 없어요. ({sift_reason})")
                    }
                } else if desk_protocol::trim_ascii_whitespace(&sift_reason).is_empty() {
                    "확인 뒤 한 번에 결정할 수 있습니다.".to_string()
                } else {
                    sift_reason
                };
                queue_col = queue_col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .pb(px(space::S3U))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1_5U))
                        .when(sift_has_hidden, |el| {
                            el.children(crate::ui_components::nara::render_approval_warning(
                                crate::ui_components::nara::ApprovalWarningSpec {
                                    request_id: format!("sift-{}", lead_item.id),
                                    reasons: vec![
                                        crate::ui_components::nara::ApprovalWarningReason::new(
                                            crate::ui_components::nara::ApprovalWarningKind::HiddenChars,
                                            crate::thread_pane::session_tool_approvals::HIDDEN_BIDI_NOTICE,
                                        ),
                                    ],
                                    raw_expanded: false,
                                    lang: self.display_lang,
                                    review_action_label: None,
                                    on_toggle_raw: None,
                                    on_review: None,
                                },
                                palette,
                            ))
                        })
                        .child(nara_sift_with_actions(
                            NaraSiftCard {
                                title: sift_title,
                                reason: sift_reason_text,
                                remaining,
                                ai_guess: false,
                                state: if self.actions_blocked() {
                                    PartState::Offline
                                } else {
                                    PartState::Waiting
                                },
                                lang: self.display_lang,
                            },
                            false,
                            sift_actions,
                            palette,
                        )),
                );
            }
            for (ix, approval) in visible_tool_cards.into_iter().enumerate() {
                queue_col = queue_col.child(div().w_full().min_w_0().pb(px(space::S2_5U)).child(
                    render_tool_approval_inbox_card(ix, approval, self, palette, cx),
                ));
            }
            for (ix, card) in visible_bot_cards.into_iter().enumerate() {
                let is_skill_script = card.is_skill_script();
                queue_col = queue_col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .pb(px(space::S2_5U))
                        .when(is_skill_script, |el| {
                            el.when_some(self.layout_probe.clone(), |el, probe| {
                                el.on_children_prepainted(move |children, _, _| {
                                    if let Ok(mut map) = probe.lock()
                                        && let Some(b) = children.first().copied()
                                    {
                                        map.insert("inbox-skill-script-card", b);
                                    }
                                })
                            })
                        })
                        .child(render_bot_approval_inbox_card(ix, card, self, palette, cx)),
                );
            }
            for (ix, item) in filtered.iter().enumerate() {
                queue_col = queue_col.child(render_inbox_row(ix, item.clone(), self, palette, cx));
            }
            list_col = list_col.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(space::S6U))
                    .pb(px(space::S6U))
                    .child(crate::ui_components::render_block_scroll_viewport(
                        "inbox-items-list",
                        &self.scroll_handle,
                        div().w_full().flex().justify_center().child(
                            div()
                                .w_full()
                                .max_w(px(crate::theme::thread_layout::READING_MAX_WIDTH_PX))
                                .child(queue_col),
                        ),
                    )),
            );
        }

        if stacked_narrow && let Some(detail) = selected_detail {
            let narrow_split = render_fill_row_clip()
                .when_some(self.layout_probe.clone(), |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock() {
                            map.remove("inbox-list-col");
                            if let Some(b) = children.first().copied() {
                                map.insert("inbox-detail-panel", b);
                            }
                        }
                    })
                })
                .child(render_inbox_detail(
                    detail, detail_w, true, self, palette, cx,
                ));
            return root.child(narrow_split);
        }

        let mut split = render_fill_row_clip()
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.first().copied() {
                            map.insert("inbox-list-col", b);
                        }
                        if let Some(b) = children.get(1).copied() {
                            map.insert("inbox-detail-panel", b);
                        }
                    }
                })
            })
            .child(list_col);

        if let Some(detail) = selected_detail {
            split = split.child(render_inbox_detail(
                detail, detail_w, false, self, palette, cx,
            ));
        }

        root.child(split)
    }
}

fn render_sent_items_view(
    pane: &InboxPane,
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> gpui::Div {
    let lang = pane.display_lang;
    if pane.sent_items.is_empty() {
        return div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(space::S2U))
            .px(px(space::S6U))
            .child(
                div()
                    .text_size(px(type_scale::BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(lang.text("아직 보낸 것이 없습니다", "Nothing sent yet")),
            )
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "처리한 항목과 세션 확인 상태가 여기에 표시됩니다.",
                        "Handled items and session verification states appear here.",
                    )),
            );
    }

    let mut col = div()
        .w_full()
        .min_w(px(crate::theme::nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .pb(px(space::S7U));

    for (ix, item) in pane.sent_items.iter().enumerate() {
        let state = match item.status {
            NaraSentStatus::Sending => PartState::Running,
            NaraSentStatus::Failed => PartState::Failed,
            NaraSentStatus::Recalled | NaraSentStatus::Read | NaraSentStatus::Resolved => {
                PartState::Done
            }
            _ if pane.gate_blocked => PartState::Offline,
            _ => PartState::Idle,
        };
        let session_id = pane.sent_sessions.get(&item.id).map(String::as_str);
        let item_id = item.id.clone();
        let action_slot = sent_item_verify_label_for_lang(
            item.status,
            session_id,
            pane.gate_blocked,
            pane.on_verify_sent.is_some(),
            lang,
        )
        .map(|text| {
            nara_action_button(("inbox-sent-verify", ix), text, false, false, palette)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.verify_sent_item(&item_id);
                    cx.notify();
                }))
                .into_any_element()
        });
        let blocked = item
            .blocked_reason
            .as_deref()
            .map(desk_protocol::format_visible_bidi_and_invisible)
            .or_else(|| {
                if item.status == NaraSentStatus::Unknown {
                    Some(
                        lang.text(
                            "전송 결과를 알 수 없어 다시 보내기를 숨겼습니다.",
                            "Delivery outcome is unknown, so resend is hidden.",
                        )
                        .to_string(),
                    )
                } else {
                    None
                }
            });
        col = col.child(nara_sent_with_actions(
            NaraSentRow {
                recipient: format!(
                    "{} · {}",
                    desk_protocol::format_visible_bidi_and_invisible(&item.recipient),
                    item.sent_at
                ),
                summary: desk_protocol::format_visible_bidi_and_invisible(&item.summary),
                delivery_status: item.status.label(lang).to_string(),
                action_label: String::new(),
                state,
            },
            blocked,
            false,
            action_slot,
            palette,
        ));
    }

    div()
        .flex_1()
        .min_h(px(crate::theme::nara_layout::ZERO_PX))
        .w_full()
        .px(px(space::S6U))
        .pb(px(space::S6U))
        .child(crate::ui_components::render_block_scroll_viewport(
            "inbox-sent-list",
            &pane.scroll_handle,
            div().w_full().flex().justify_center().child(
                div()
                    .w_full()
                    .max_w(px(crate::theme::thread_layout::READING_MAX_WIDTH_PX))
                    .child(col),
            ),
        ))
}

fn render_empty_inbox(lang: NaraDisplayLang, palette: &'static ThemePalette) -> gpui::Div {
    let (done_fg, done_bg, done_border) = palette.badge_colors(StatusTone::Done);
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(space::S2_5U))
        .px(px(space::S6U))
        .child(
            div()
                .size(px(space::legacy::PX40))
                .rounded_full()
                .bg(done_bg)
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(done_border)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(type_scale::BODY))
                .font_weight(FontWeight::BOLD)
                .text_color(done_fg)
                .child("✓"),
        )
        .child(
            div()
                .text_size(px(type_scale::BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(lang.text("확인이 필요한 항목이 없습니다", "Nothing needs review")),
        )
        .child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg3))
                .child(lang.text(
                    "승인 요청이나 에이전트 알림이 도착하면 여기에 표시됩니다.",
                    "Approval requests and agent notices appear here.",
                )),
        )
}

fn looks_like_diff_preview(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() < 2 {
        return false;
    }
    let has_hunk_or_header = lines.iter().any(|line| {
        line.starts_with("@@ ")
            || line.starts_with("diff --git ")
            || line.starts_with("+++ ")
            || line.starts_with("--- ")
    });
    if has_hunk_or_header {
        return true;
    }
    let plus_or_minus = lines
        .iter()
        .filter(|line| {
            (line.starts_with('+') && !line.starts_with("++"))
                || (line.starts_with('-') && !line.starts_with("--"))
        })
        .count();
    plus_or_minus >= 2
}

fn build_inbox_context_rows(item: &InboxItemView) -> Vec<(&'static str, String)> {
    let kind_spec = inbox_kind_spec_for_item(item);
    let prio_spec = priority_badge_spec(&item.priority);
    let mut rows = vec![
        ("유형", kind_spec.label.to_string()),
        ("우선순위", prio_spec.label.to_string()),
        (
            "처리 구분",
            if item.is_af_managed() {
                "읽기 전용 기록".to_string()
            } else {
                "사용자 확인 필요".to_string()
            },
        ),
    ];
    if let Some(req_id) = item
        .request_id
        .as_deref()
        .map(desk_protocol::trim_ascii_whitespace)
        .filter(|s| !s.is_empty())
    {
        let visible_req = desk_protocol::format_visible_bidi_and_invisible(req_id);
        rows.push((
            "요청",
            crate::ui_components::truncate_utf8_preview(&visible_req, 28, "…"),
        ));
    }
    if let Some(proj_id) = item
        .project_id
        .as_deref()
        .map(desk_protocol::trim_ascii_whitespace)
        .filter(|s| !s.is_empty())
    {
        let visible_proj = desk_protocol::format_visible_bidi_and_invisible(proj_id);
        rows.push((
            "프로젝트",
            crate::ui_components::truncate_utf8_preview(&visible_proj, 28, "…"),
        ));
    }
    if let Some(sess_id) = item
        .session_id
        .as_deref()
        .map(desk_protocol::trim_ascii_whitespace)
        .filter(|s| !s.is_empty())
    {
        let visible_sess = desk_protocol::format_visible_bidi_and_invisible(sess_id);
        rows.push((
            "대화",
            crate::ui_components::truncate_utf8_preview(&visible_sess, 28, "…"),
        ));
    }
    rows
}

fn render_inbox_body_or_diff_preview(body: &str, palette: &'static ThemePalette) -> gpui::Div {
    let trimmed = desk_protocol::trim_ascii_whitespace(body);
    if trimmed.is_empty() {
        return div()
            .text_size(px(type_scale::legacy::T11_5))
            .line_height(px(type_scale::legacy::LH_18_5))
            .text_color(rgb(palette.fg3))
            .child("추가 설명이 없습니다.");
    }
    let normalized = humanize_approval_reason_ko(trimmed);
    let is_diff = looks_like_diff_preview(&normalized);
    let (visible, _has_hidden) = desk_protocol::visualize_bidi_and_invisible_chars(&normalized);
    if !is_diff {
        div()
            .w_full()
            .min_w_0()
            .text_size(px(type_scale::legacy::T12))
            .line_height(px(type_scale::legacy::LH_19))
            .text_color(rgb(palette.fg2))
            .child(visible)
    } else {
        let mut diff_box = div()
            .w_full()
            .min_w_0()
            .p(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(rgba(palette.line))
            .font_family(MONO_FONT_FAMILY)
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::legacy::LH_17))
            .flex()
            .flex_col()
            .gap(px(space::legacy::PX1_5));

        for line in visible.lines().take(60) {
            let (line_bg, line_fg) = if line.starts_with("@@") {
                (Some(palette.tint_bg(palette.needs)), rgb(palette.needs))
            } else if line.starts_with('+') && !line.starts_with("+++") {
                (Some(palette.tint_bg(palette.done)), rgb(palette.done))
            } else if line.starts_with('-') && !line.starts_with("---") {
                (Some(palette.tint_bg(palette.failed)), rgb(palette.failed))
            } else {
                (None, rgb(palette.fg2))
            };
            let mut row = div()
                .w_full()
                .min_w_0()
                .px(px(space::S1_5U))
                .py(px(space::legacy::PX1))
                .rounded(px(radius::XS))
                .text_color(line_fg)
                .child(line.to_string());
            if let Some(bg) = line_bg {
                row = row.bg(bg);
            }
            diff_box = diff_box.child(row);
        }
        diff_box
    }
}

fn render_inbox_detail(
    item: InboxItemView,
    detail_width: f32,
    stacked_narrow: bool,
    pane: &InboxPane,
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> impl IntoElement {
    let is_open = item.is_open();
    let is_busy = pane.is_item_busy(&item.id);
    let af_managed = item.is_af_managed();
    let question_meta = pane.question_meta_for(&item).cloned();
    let is_malformed_question = pane.is_malformed_question(&item) && question_meta.is_none();
    let is_session_question = question_meta.is_some() || is_malformed_question;
    let attach_retry_target = pane.attach_retry_target_for(&item);
    let blocked = pane.actions_blocked();
    let can_attach_retry = is_open && attach_retry_target.is_some() && !is_busy && !blocked;
    let is_plan = crate::thread_pane::is_plan_approval_item(&item);
    let effective_plan = pane.effective_plan_body_for(&item);
    let is_empty_plan = pane.is_empty_plan_for(&item);
    let display_body = if is_plan
        && let Some(plan) = effective_plan.as_deref()
        && !desk_protocol::trim_ascii_whitespace(plan).is_empty()
    {
        plan.to_string()
    } else {
        item.body.clone()
    };
    let can_decide =
        is_open && item.can_approve_deny() && !is_session_question && !is_busy && !blocked;
    let can_approve = can_decide && !is_empty_plan;
    let can_dismiss = is_open && item.can_dismiss() && !is_busy && !blocked;
    let kind_spec = inbox_kind_spec_for_item(&item);
    let is_attach_stalled = item.kind.trim().eq_ignore_ascii_case("attach_stalled");
    let (action_bg, action_fg) = primary_action_style(palette, can_approve);
    let (retry_bg, retry_fg) = primary_action_style(palette, can_attach_retry);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let item_for_approve = item.clone();
    let item_for_deny = item.clone();
    let item_for_cancel = item.clone();
    let deny_label = if item.redirects_deny_to_factory_spec_feedback(false) {
        "수정 요청"
    } else if is_plan {
        "고쳐 달라고 하기"
    } else {
        "거절"
    };
    let item_for_retry = item.clone();
    let id_for_dismiss = item.id.clone();
    let session_id = item.session_id.clone();
    let avatar_idx = inbox_avatar_index(&item);
    let avatar_hue = palette.agent_color(avatar_idx);
    let pip_hex = palette.tone_hex(kind_spec.tone);
    let context_rows = build_inbox_context_rows(&item);
    let has_diff_preview = looks_like_diff_preview(&humanize_approval_reason_ko(&item.body));

    let mut context_section = div()
        .flex_shrink_0()
        .p(px(space::legacy::PX13))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s2))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(palette.authority_border())
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(icon_svg(
                    IconName::Shield,
                    13.0,
                    Hsla::from(rgb(palette.fg2)),
                ))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T10_5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg2))
                        .child("맥락 및 검증 요약"),
                ),
        );
    for (label, value) in context_rows {
        context_section = context_section.child(render_authority_kv(label, value, palette));
    }

    let display_body_has_hidden = desk_protocol::contains_visible_bidi_or_invisible(&display_body);
    let show_body_in_detail = !is_empty_plan
        || (display_body_has_hidden
            && !desk_protocol::trim_ascii_whitespace(&display_body).is_empty());
    let mut question_and_preview = div()
        .flex_shrink_0()
        .p(px(space::legacy::PX13))
        .rounded(px(radius::LG))
        .bg(palette.bot_prose_bg())
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(palette.bot_prose_border())
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(
            div()
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg4))
                .child(if has_diff_preview {
                    "질문 및 변경 미리보기"
                } else {
                    "질문 및 상세 내용"
                }),
        );
    if show_body_in_detail {
        question_and_preview =
            question_and_preview.child(render_inbox_body_or_diff_preview(&display_body, palette));
    }

    let base_card = if af_managed && !is_attach_stalled {
        div()
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(rgba(palette.line))
    } else {
        amber_rimmed_card(palette)
    };

    let card = base_card
        .w_full()
        .p(px(space::S4U))
        .shadow(palette.lift_2())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2_5U))
                        .flex_1()
                        .min_w_0()
                        .child(bot_character_avatar(
                            avatar_idx,
                            avatar_hue,
                            Some(pip_hex),
                            32.0,
                            palette.s1,
                        ))
                        .child(
                            render_fill_column_sm()
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(type_scale::legacy::T13_5))
                                        .line_height(px(type_scale::legacy::LH_19))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(desk_protocol::format_visible_bidi_and_invisible(
                                            &item.title,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::legacy::PX5))
                                        .child(status_badge(palette, kind_spec))
                                        .when(!pane.connection.is_live(), |d| {
                                            d.child(status_badge(palette, NEEDS_CHECK))
                                        })
                                        .when(af_managed, |d| {
                                            d.child(render_managed_readonly_chip(palette))
                                        }),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("inbox-detail-close")
                        .flex_shrink_0()
                        .size(px(space::legacy::PX26))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(rgba(palette.line))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selected_item_id = None;
                            cx.notify();
                        }))
                        .child(icon_svg(
                            IconName::Close,
                            12.0,
                            Hsla::from(rgb(palette.fg3)),
                        )),
                ),
        )
        .when(
            !af_managed
                && matches!(
                    item.kind.trim().to_ascii_lowercase().as_str(),
                    "approval" | "spec_approval" | "question"
                ),
            |d| {
                d.child(render_approval_reason_callout(
                    palette,
                    explain_inbox_approval_reason_ko(&item.kind, &item.title, &item.body),
                ))
            },
        )
        .when(stacked_narrow, |d| {
            d.child(
                div()
                    .id("inbox-detail-back-btn")
                    .w_full()
                    .pb(px(space::S1U))
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .cursor_pointer()
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .hover(|s| s.text_color(rgb(palette.fg)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selected_item_id = None;
                        cx.notify();
                    }))
                    .child("←")
                    .child(pane.display_lang.text("확인", "Review")),
            )
        })
        .children({
            let mut reasons = Vec::new();
            if is_empty_plan {
                reasons.push(crate::ui_components::nara::ApprovalWarningReason::new(
                    crate::ui_components::nara::ApprovalWarningKind::EmptyPlan,
                    "빈 계획은 승인할 수 없어요. 계획 내용이 채워진 뒤 다시 확인해 주세요.",
                ));
            }
            let detail_has_hidden = desk_protocol::contains_visible_bidi_or_invisible(&item.title)
                || desk_protocol::contains_visible_bidi_or_invisible(&item.body)
                || display_body_has_hidden
                || item
                    .request_id
                    .as_deref()
                    .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
                || item
                    .project_id
                    .as_deref()
                    .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
                || item
                    .session_id
                    .as_deref()
                    .is_some_and(desk_protocol::contains_visible_bidi_or_invisible);
            if detail_has_hidden {
                reasons.push(crate::ui_components::nara::ApprovalWarningReason::new(
                    crate::ui_components::nara::ApprovalWarningKind::HiddenChars,
                    crate::thread_pane::session_tool_approvals::HIDDEN_BIDI_NOTICE,
                ));
            }
            crate::ui_components::nara::render_approval_warning(
                crate::ui_components::nara::ApprovalWarningSpec {
                    request_id: format!("inbox-detail-{}", item.id),
                    reasons,
                    raw_expanded: false,
                    lang: pane.display_lang,
                    review_action_label: None,
                    on_toggle_raw: None,
                    on_review: None,
                },
                palette,
            )
        })
        .child(question_and_preview)
        .when(is_session_question, |d| {
            if let Some(meta) = question_meta.as_ref() {
                d.child(render_session_question_card(
                    meta,
                    pane,
                    SessionQuestionCardConfig {
                        surface: "inbox-detail",
                        expected_session_id: None,
                        transcript_item: None,
                        gate_blocked: blocked,
                        body_max_height_px: None,
                        palette,
                        draft_store: |p| &p.question_drafts,
                        draft_store_mut: |p| &mut p.question_drafts,
                        on_respond: pane.on_respond_question.clone(),
                    },
                    cx,
                ))
            } else {
                d.child(
                    div()
                        .w_full()
                        .px(px(space::S3U))
                        .py(px(space::S2U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border(px(crate::theme::border::HAIRLINE))
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("질문 스키마 또는 식별자가 불완전하여 제출할 수 없습니다."),
                )
            }
        })
        .child(context_section)
        .child(
            div()
                .flex_shrink_0()
                .pt(px(space::S1U))
                .border_t_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .children(render_recheck("inbox-detail-recheck", pane, false, palette, cx))
                .when(attach_retry_target.is_some(), |d| {
                    d.child(
                        div()
                            .id("inbox-detail-attach-retry")
                            .w_full()
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(retry_bg)
                            .when(can_attach_retry, |s| {
                                s.hover(|h| h.shadow(palette.lift_2()))
                                    .active(|a| a.shadow(palette.lift_1()))
                                    .cursor_pointer()
                            })
                            .shadow(palette.lift_1())
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(space::S1_5U))
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(retry_fg)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.trigger_attach_retry(&item_for_retry) {
                                    cx.notify();
                                }
                            }))
                            .child(icon_svg(
                                IconName::Refresh,
                                space::S3U,
                                Hsla::from(retry_fg),
                            ))
                            .child(if is_busy {
                                "다시 붙이는 중…"
                            } else {
                                "다시 붙이기"
                            }),
                    )
                })
                .when(can_decide, |d| {
                    d.child(
                        div()
                            .id("inbox-detail-approve")
                            .w_full()
                            .py(px(space::legacy::PX9))
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .when(can_approve, |s| {
                                s.hover(|h| h.shadow(palette.lift_2()))
                                    .active(|a| a.shadow(palette.lift_1()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.decide(&item_for_approve, true);
                                        cx.notify();
                                    }))
                            })
                            .when(!can_approve, |s| s.opacity(opacity::DISABLED))
                            .shadow(palette.lift_1())
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(space::S1_5U))
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(action_fg)
                            .child(icon_svg(IconName::Check, 13.0, Hsla::from(action_fg)))
                            .child("승인"),
                    )
                    .child(
                        div()
                            .id("inbox-detail-deny")
                            .w_full()
                            .py(px(space::legacy::PX8_5))
                            .rounded(px(radius::MD))
                            .bg(if is_plan { rgb(palette.s2) } else { danger_bg })
                            .hover(|s| s.shadow(palette.lift_2()))
                            .active(|s| s.shadow(palette.lift_1()))
                            .border(px(crate::theme::border::HAIRLINE))
                            .border_color(if is_plan {
                                rgba(palette.line)
                            } else {
                                danger_border
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(space::S1_5U))
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_plan { rgb(palette.fg) } else { danger_fg })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.decide(&item_for_deny, false);
                                cx.notify();
                            }))
                            .child(icon_svg(
                                IconName::Close,
                                12.0,
                                Hsla::from(if is_plan { rgb(palette.fg) } else { danger_fg }),
                            ))
                            .child(deny_label),
                    )
                    .when(is_plan, |el| {
                        el.child(
                            div()
                                .id("inbox-detail-plan-cancel")
                                .w_full()
                                .py(px(space::legacy::PX8_5))
                                .rounded(px(radius::MD))
                                .bg(danger_bg)
                                .hover(|s| s.shadow(palette.lift_2()))
                                .active(|s| s.shadow(palette.lift_1()))
                                .border(px(crate::theme::border::HAIRLINE))
                                .border_color(danger_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(space::S1_5U))
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(danger_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cancel(&item_for_cancel);
                                    cx.notify();
                                }))
                                .child(icon_svg(IconName::Close, 12.0, Hsla::from(danger_fg)))
                                .child("그만두기"),
                        )
                    })
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .when_some(session_id, |d, sid| {
                            d.child(
                                div()
                                    .id("inbox-detail-jump")
                                    .flex_1()
                                    .py(px(space::legacy::PX7))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                                    .border(px(crate::theme::border::HAIRLINE))
                                    .border_color(rgba(palette.line2))
                                    .shadow(palette.lift_1())
                                    .text_center()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        (this.on_jump_session)(sid.clone());
                                    }))
                                    .child("대화 열기"),
                            )
                        })
                        .when(can_dismiss, |d| {
                            d.child(
                                div()
                                    .id("inbox-detail-dismiss")
                                    .flex_1()
                                    .py(px(space::legacy::PX7))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border(px(crate::theme::border::HAIRLINE))
                                    .border_color(rgba(palette.line))
                                    .text_center()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .text_color(rgb(palette.fg3))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.dismiss(&id_for_dismiss);
                                        cx.notify();
                                    }))
                                    .child("숨기기"),
                            )
                        }),
                )
                .child(div().text_size(px(type_scale::XS2)).text_color(rgb(palette.fg4)).child(
                    if !pane.connection.is_live() {
                        "내용과 변경 미리보기는 그대로 읽을 수 있어요."
                    } else if is_busy {
                        "요청을 처리하고 있습니다…"
                    } else if attach_retry_target.is_some() {
                        "자동 검증으로 기록된 항목입니다. 다시 붙이기로 워커 연결 제한을 해제할 수 있습니다."
                    } else if af_managed {
                        "자동 검증으로 기록된 항목입니다. 작업 화면에서 상태를 확인할 수 있습니다."
                    } else {
                        "질문 내용과 맥락 요약을 확인한 뒤 승인 또는 거절을 선택하세요."
                    },
                )),
        );

    #[cfg(feature = "gallery")]
    let detail_slide_easing: fn(f32) -> f32 = if pane.settle_detail_slide {
        |_| 1.0
    } else {
        motion::spring_ease_out
    };
    #[cfg(not(feature = "gallery"))]
    let detail_slide_easing = motion::spring_ease_out;

    div()
        .h_full()
        .min_h_0()
        .flex_shrink_0()
        .bg(rgb(palette.bg))
        .border_l_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(crate::ui_components::render_block_scroll_viewport(
            "inbox-detail-scroll",
            &pane.detail_scroll_handle,
            div()
                .w_full()
                .px(px(space::S3_5U))
                .py(px(space::S3_5U))
                .flex()
                .flex_col()
                .child(card),
        ))
        .with_animation(
            "inbox-detail-slide",
            Animation::new(motion::DUR_3).with_easing(detail_slide_easing),
            move |this, delta| {
                this.w(px(detail_width
                    * (motion::legacy::RATIO0_76
                        + motion::legacy::RATIO0_24 * delta)))
                    .opacity(opacity::legacy::O0_35 + opacity::legacy::O0_65 * delta)
            },
        )
}

fn render_authority_kv(
    label: &'static str,
    value: impl Into<gpui::SharedString>,
    palette: &'static ThemePalette,
) -> gpui::Div {
    render_row_between_clamped()
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .child(value.into()),
        )
}

fn render_inbox_row(
    ix: usize,
    item: InboxItemView,
    pane: &InboxPane,
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> gpui::Stateful<gpui::Div> {
    let is_open = item.is_open();
    let is_busy = pane.is_item_busy(&item.id);
    let is_selected = pane.selected_item_id.as_deref() == Some(item.id.as_str());
    let af_managed = item.is_af_managed();
    let has_question_meta = pane.question_meta_for(&item).is_some();
    let is_malformed_question = pane.is_malformed_question(&item) && !has_question_meta;
    let is_session_question = has_question_meta || is_malformed_question;
    let attach_retry_target = pane.attach_retry_target_for(&item);
    let blocked = pane.actions_blocked();
    let can_attach_retry = is_open && attach_retry_target.is_some() && !is_busy && !blocked;
    let can_decide =
        is_open && item.can_approve_deny() && !is_session_question && !is_busy && !blocked;
    let can_dismiss = is_open && item.can_dismiss() && !is_busy && !blocked;
    let session_id = item.session_id.clone();

    let kind_spec = inbox_kind_spec_for_item(&item);
    let is_attach_stalled = item.kind.trim().eq_ignore_ascii_case("attach_stalled");
    let prio_spec = priority_badge_spec(&item.priority);
    let tone_hex = palette.tone_hex(kind_spec.tone);
    let avatar_idx = inbox_avatar_index(&item);
    let avatar_hue = palette.agent_color(avatar_idx);
    let card_border = if is_selected {
        rgb(palette.ring)
    } else if (!af_managed && item.is_approval()) || is_attach_stalled {
        palette.needs_rim_border()
    } else {
        rgba(palette.line)
    };
    let card_bg = if is_selected { palette.s2 } else { palette.s1 };
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let (retry_bg, retry_fg) = primary_action_style(palette, can_attach_retry);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

    let item_for_select = item.id.clone();
    let item_for_open_question = item.id.clone();
    let item_for_approve = item.clone();
    let item_for_deny = item.clone();
    let item_for_cancel = item.clone();
    let is_plan_row = crate::thread_pane::is_plan_approval_item(&item);
    let deny_label = if item.redirects_deny_to_factory_spec_feedback(false) {
        "수정 요청"
    } else if is_plan_row {
        "고쳐 달라고 하기"
    } else {
        "거절"
    };
    let item_for_retry = item.clone();
    let id_for_dismiss = item.id.clone();
    let effective_plan_row = pane.effective_plan_body_for(&item);
    let is_empty_plan_row = pane.is_empty_plan_for(&item);
    let row_body_source = if is_plan_row
        && let Some(plan) = effective_plan_row.as_deref()
        && !desk_protocol::trim_ascii_whitespace(plan).is_empty()
    {
        plan
    } else {
        item.body.as_str()
    };
    let row_has_hidden_bidi = desk_protocol::contains_visible_bidi_or_invisible(&item.title)
        || desk_protocol::contains_visible_bidi_or_invisible(&item.body)
        || desk_protocol::contains_visible_bidi_or_invisible(row_body_source);
    let body_preview = if is_empty_plan_row {
        if row_has_hidden_bidi && !desk_protocol::trim_ascii_whitespace(row_body_source).is_empty()
        {
            format!(
                "계획 본문이 비어 있어 승인할 수 없어요. · {} · {}",
                crate::thread_pane::session_tool_approvals::HIDDEN_BIDI_NOTICE,
                desk_protocol::format_visible_bidi_and_invisible(row_body_source)
                    .replace("\r\n", " ")
                    .replace(['\n', '\r'], " ")
            )
        } else {
            "계획 본문이 비어 있어 승인할 수 없어요.".to_string()
        }
    } else if desk_protocol::trim_ascii_whitespace(row_body_source).is_empty() {
        "세부 내용을 확인하려면 카드를 클릭하세요.".to_string()
    } else {
        let formatted = desk_protocol::format_visible_bidi_and_invisible(
            &humanize_approval_reason_ko(row_body_source),
        )
        .replace("\r\n", " ")
        .replace(['\n', '\r'], " ");
        if row_has_hidden_bidi {
            format!(
                "{} · {formatted}",
                crate::thread_pane::session_tool_approvals::HIDDEN_BIDI_NOTICE
            )
        } else {
            formatted
        }
    };

    div()
        .when(ix == 0, |el| {
            el.when_some(pane.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock()
                        && let Some(b) = children.first().copied()
                    {
                        map.insert("inbox-row-0-card", b);
                    }
                })
            })
        })
        .id(("inbox-row-wrap", ix))
        .min_h(px(dim::legacy::D106))
        .flex_shrink_0()
        .w_full()
        .pb(px(space::S2_5U))
        .child(
            div()
                .id(("inbox-row", ix))
                .relative()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(space::S3U))
                .w_full()
                .px(px(space::legacy::PX15))
                .py(px(space::S3U))
                .rounded(px(radius::XL))
                .bg(rgb(card_bg))
                .hover(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_2()))
                .active(|s| s.bg(rgb(palette.s2)).shadow(palette.lift_1()))
                .border(if is_selected {
                    px(border::FOCUS)
                } else {
                    px(border::HAIRLINE)
                })
                .border_color(card_border)
                .shadow(palette.lift_1())
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_item_id =
                        if this.selected_item_id.as_deref() == Some(item_for_select.as_str()) {
                            None
                        } else {
                            Some(item_for_select.clone())
                        };
                    cx.notify();
                }))
                .child(div().flex_shrink_0().child(bot_character_avatar(
                    avatar_idx,
                    avatar_hue,
                    Some(tone_hex),
                    32.0,
                    card_bg,
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .text_size(px(type_scale::legacy::T12))
                        .child(
                            render_wrap_row_between_clamped()
                                .when(ix == 0, |el| {
                                    el.when_some(pane.layout_probe.clone(), |el, probe| {
                                        el.on_children_prepainted(move |children, _, _| {
                                            if let Ok(mut map) = probe.lock() {
                                                if let Some(b) = children.first().copied() {
                                                    map.insert("inbox-row-0-title", b);
                                                }
                                                if let Some(b) = children.get(1).copied() {
                                                    map.insert("inbox-row-0-actions", b);
                                                }
                                            }
                                        })
                                    })
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(dim::legacy::D140))
                                        .max_w_full()
                                        .truncate()
                                        .text_size(px(type_scale::legacy::T13_5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(desk_protocol::format_visible_bidi_and_invisible(
                                            &item.title,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .max_w_full()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(space::S1_5U))
                                        .when(is_busy && attach_retry_target.is_none(), |d| {
                                            d.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .px(px(space::S2U))
                                                    .py(px(space::S0_5U))
                                                    .rounded(px(radius::legacy::R6))
                                                    .bg(rgb(palette.s2))
                                                    .text_color(rgb(palette.fg3))
                                                    .child("처리 중…"),
                                            )
                                        })
                                        .when(attach_retry_target.is_some(), |d| {
                                            d.child(
                                                div()
                                                    .id(("inbox-attach-retry", ix))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .px(px(space::S2_5U))
                                                    .py(px(space::S0_5U))
                                                    .rounded(px(radius::SM))
                                                    .bg(retry_bg)
                                                    .text_color(retry_fg)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .shadow(palette.lift_1())
                                                    .when(can_attach_retry, |s| s.cursor_pointer())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(space::S1U))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        if this
                                                            .trigger_attach_retry(&item_for_retry)
                                                        {
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(icon_svg(
                                                        IconName::Refresh,
                                                        space::S3U,
                                                        Hsla::from(retry_fg),
                                                    ))
                                                    .child(if is_busy {
                                                        "다시 붙이는 중…"
                                                    } else {
                                                        "다시 붙이기"
                                                    }),
                                            )
                                        })
                                        .when_some(session_id, |d, sid| {
                                            d.child(
                                                div()
                                                    .id(("inbox-jump", ix))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .px(px(space::S2U))
                                                    .py(px(space::S0_5U))
                                                    .rounded(px(radius::SM))
                                                    .bg(rgb(palette.s2))
                                                    .hover(|s| s.bg(rgb(palette.s3)))
                                                    .border(px(crate::theme::border::HAIRLINE))
                                                    .border_color(rgba(palette.line2))
                                                    .text_color(rgb(palette.fg2))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        (this.on_jump_session)(sid.clone());
                                                    }))
                                                    .child("대화"),
                                            )
                                        })
                                        .when(has_question_meta && !is_busy && !blocked, |d| {
                                            d.child(
                                                div()
                                                    .id(("inbox-question-open", ix))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .px(px(space::S2_5U))
                                                    .py(px(space::S0_5U))
                                                    .rounded(px(radius::SM))
                                                    .bg(action_bg)
                                                    .text_color(action_fg)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .shadow(palette.lift_1())
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.selected_item_id =
                                                            Some(item_for_open_question.clone());
                                                        cx.notify();
                                                    }))
                                                    .child(if is_selected {
                                                        "답변 중"
                                                    } else {
                                                        "답변하기"
                                                    }),
                                            )
                                        })
                                        .when(can_decide, |d| {
                                            let row_can_approve = !is_empty_plan_row;
                                            d.child(
                                                div()
                                                    .id(("inbox-approve", ix))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .px(px(space::S2_5U))
                                                    .py(px(space::S0_5U))
                                                    .rounded(px(radius::SM))
                                                    .bg(action_bg)
                                                    .text_color(action_fg)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .shadow(palette.lift_1())
                                                    .when(row_can_approve, |s| {
                                                        s.cursor_pointer().on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.decide(
                                                                    &item_for_approve,
                                                                    true,
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                    })
                                                    .when(!row_can_approve, |s| {
                                                        s.opacity(opacity::DISABLED)
                                                    })
                                                    .child("승인"),
                                            )
                                            .child(
                                                div()
                                                    .id(("inbox-deny", ix))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .px(px(space::S2U))
                                                    .py(px(space::S0_5U))
                                                    .rounded(px(radius::SM))
                                                    .bg(if is_plan_row {
                                                        rgb(palette.s2)
                                                    } else {
                                                        danger_bg
                                                    })
                                                    .border(px(crate::theme::border::HAIRLINE))
                                                    .border_color(if is_plan_row {
                                                        rgba(palette.line)
                                                    } else {
                                                        danger_border
                                                    })
                                                    .text_color(if is_plan_row {
                                                        rgb(palette.fg)
                                                    } else {
                                                        danger_fg
                                                    })
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.decide(&item_for_deny, false);
                                                        cx.notify();
                                                    }))
                                                    .child(deny_label),
                                            )
                                            .when(
                                                is_plan_row,
                                                |row| {
                                                    row.child(
                                                        div()
                                                            .id(("inbox-cancel-plan", ix))
                                                            .flex_shrink_0()
                                                            .whitespace_nowrap()
                                                            .px(px(space::S2U))
                                                            .py(px(space::S0_5U))
                                                            .rounded(px(radius::SM))
                                                            .bg(danger_bg)
                                                            .border(px(
                                                                crate::theme::border::HAIRLINE,
                                                            ))
                                                            .border_color(danger_border)
                                                            .text_color(danger_fg)
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    this.cancel(&item_for_cancel);
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child("그만두기"),
                                                    )
                                                },
                                            )
                                        })
                                        .when(can_dismiss, |d| {
                                            d.child(
                                                div()
                                                    .id(("inbox-dismiss", ix))
                                                    .flex_shrink_0()
                                                    .whitespace_nowrap()
                                                    .px(px(space::S2U))
                                                    .py(px(space::S0_5U))
                                                    .rounded(px(radius::SM))
                                                    .bg(rgb(palette.s2))
                                                    .hover(|s| s.bg(rgb(palette.s3)))
                                                    .border(px(crate::theme::border::HAIRLINE))
                                                    .border_color(rgba(palette.line))
                                                    .text_color(rgb(palette.fg3))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.dismiss(&id_for_dismiss);
                                                        cx.notify();
                                                    }))
                                                    .child("숨기기"),
                                            )
                                        }),
                                ),
                        )
                        .when(
                            !af_managed
                                && matches!(
                                    item.kind.trim().to_ascii_lowercase().as_str(),
                                    "approval" | "spec_approval" | "question"
                                ),
                            |d| {
                                d.child(render_approval_reason_callout(
                                    palette,
                                    explain_inbox_approval_reason_ko(
                                        &item.kind,
                                        &item.title,
                                        &item.body,
                                    ),
                                ))
                            },
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_color(rgb(palette.fg3))
                                .line_clamp(2)
                                .child(body_preview),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .overflow_hidden()
                                .child(status_badge(palette, kind_spec))
                                .child(status_badge(palette, prio_spec))
                                .when(!pane.connection.is_live(), |d| {
                                    d.child(status_badge(palette, NEEDS_CHECK))
                                })
                                .when(af_managed, |d| {
                                    d.child(render_managed_readonly_chip(palette))
                                }),
                        ),
                ),
        )
}

fn bot_approval_badge_spec(card: &BotApprovalCard) -> (&'static str, &'static str, StatusTone) {
    if card.is_skill_script() {
        ("◉", "스킬 스크립트", StatusTone::Needs)
    } else if card.send_preview.is_some() {
        ("◉", "외부 전송 승인", StatusTone::Needs)
    } else if card.kind.trim().eq_ignore_ascii_case("question") {
        ("?", "질문 응답", StatusTone::Needs)
    } else {
        ("◉", "봇 확인 필요", StatusTone::Needs)
    }
}

fn collect_bot_approval_context_rows(card: &BotApprovalCard) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    if let Some(preview) = card.send_preview.as_ref() {
        rows.push(("채널", connector_kind_label(preview.kind).to_string()));
        let targets = preview.recipients_or_target.join(", ");
        if !desk_protocol::trim_ascii_whitespace(&targets).is_empty() {
            rows.push((
                "대상",
                desk_protocol::format_visible_bidi_and_invisible(&targets),
            ));
        }
        if let Some(subj) = preview
            .subject
            .as_deref()
            .map(desk_protocol::trim_ascii_whitespace)
            .filter(|s| !s.is_empty())
        {
            rows.push((
                "제목",
                desk_protocol::format_visible_bidi_and_invisible(subj),
            ));
        }
    }
    let tool = desk_protocol::trim_ascii_whitespace(&card.descriptor.tool);
    if !tool.is_empty() {
        rows.push((
            "도구",
            desk_protocol::format_visible_bidi_and_invisible(tool),
        ));
    }
    let target = desk_protocol::trim_ascii_whitespace(&card.descriptor.target);
    if !target.is_empty() && card.send_preview.is_none() {
        rows.push((
            "대상",
            desk_protocol::format_visible_bidi_and_invisible(target),
        ));
    }
    if let Some(file) = card
        .descriptor
        .artifact_filename
        .as_deref()
        .map(desk_protocol::trim_ascii_whitespace)
        .filter(|s| !s.is_empty())
    {
        rows.push((
            "첨부",
            desk_protocol::format_visible_bidi_and_invisible(file),
        ));
    }
    if let Some(amount) = card
        .descriptor
        .amount_label
        .as_deref()
        .map(desk_protocol::trim_ascii_whitespace)
        .filter(|s| !s.is_empty())
    {
        rows.push((
            "금액",
            desk_protocol::format_visible_bidi_and_invisible(amount),
        ));
    }
    if let Some(count) = card.descriptor.recipient_count
        && count > 0
    {
        rows.push(("수신자", format!("{count}명")));
    }
    let run_id = desk_protocol::trim_ascii_whitespace(&card.run_id);
    if !run_id.is_empty() {
        let visible_run = desk_protocol::format_visible_bidi_and_invisible(run_id);
        rows.push((
            "작업",
            crate::ui_components::truncate_utf8_preview(&visible_run, 24, "…"),
        ));
    }
    rows
}

fn prune_selected_bot_question_options(
    selected: &mut HashMap<String, String>,
    cards: &[BotApprovalCard],
) {
    selected.retain(|cid, choice| {
        cards.iter().any(|card| {
            &card.card_id == cid
                && card
                    .question_options
                    .iter()
                    .take(6)
                    .any(|opt| desk_protocol::trim_ascii_whitespace(opt) == choice.as_str())
        })
    });
}

fn bot_approval_primary_submit_state(
    selected: &HashMap<String, String>,
    card: &BotApprovalCard,
    gate_blocked: bool,
    bot_action_busy: bool,
) -> (Vec<String>, Option<String>, bool) {
    let question_options: Vec<String> = card
        .question_options
        .iter()
        .map(|s| desk_protocol::trim_ascii_whitespace(s))
        .filter(|s| !s.is_empty())
        .take(6)
        .map(ToString::to_string)
        .collect();
    let selected_option = selected
        .get(&card.card_id)
        .cloned()
        .filter(|sel| question_options.iter().any(|opt| opt == sel));
    let can_submit = !(gate_blocked || bot_action_busy)
        && (question_options.is_empty() || selected_option.is_some());
    (question_options, selected_option, can_submit)
}

fn clear_inbox_approvals_and_errors(
    bot_approvals: &mut Vec<BotApprovalCard>,
    selected_bot_question_options: &mut HashMap<String, String>,
    error_message: &mut Option<String>,
    bot_action_error: &mut Option<String>,
) {
    bot_approvals.clear();
    selected_bot_question_options.clear();
    *error_message = None;
    *bot_action_error = None;
}

fn filter_visible_inbox_banner_error<'a>(
    error_message: Option<&'a str>,
    bot_action_error: Option<&'a str>,
    read_only_connection: bool,
) -> Option<&'a str> {
    let visible = |text: &'a str| {
        (!read_only_connection || text != crate::bots_pane::READ_ONLY_SEND_NOTICE).then_some(text)
    };
    error_message
        .and_then(visible)
        .or_else(|| bot_action_error.and_then(visible))
}

fn skill_script_probe_indices(has_files_panel: bool) -> (usize, Option<usize>, usize) {
    if has_files_panel {
        (1, Some(2), 3)
    } else {
        (1, None, 2)
    }
}

fn render_bot_approval_inbox_card(
    ix: usize,
    card: BotApprovalCard,
    pane: &InboxPane,
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> gpui::Stateful<gpui::Div> {
    let gate_blocked = pane.bot_actions_blocked() || pane.bot_action_busy;
    let controls_disabled = gate_blocked;
    let (question_options, selected_option, can_primary_submit) = bot_approval_primary_submit_state(
        &pane.selected_bot_question_options,
        &card,
        pane.bot_actions_blocked(),
        pane.bot_action_busy,
    );
    let stopped_run = card.is_stopped_run();
    let has_question_options = !stopped_run && !question_options.is_empty();
    let (action_bg, action_fg) = primary_action_style(palette, can_primary_submit);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let (bot_label, bot_label_has_hidden) =
        if desk_protocol::trim_ascii_whitespace(&card.bot_name).is_empty() {
            ("봇".to_string(), false)
        } else {
            desk_protocol::visualize_bidi_and_invisible_chars(&card.bot_name)
        };
    let card_has_hidden_bidi = bot_label_has_hidden
        || desk_protocol::contains_visible_bidi_or_invisible(&card.run_id)
        || desk_protocol::contains_visible_bidi_or_invisible(&card.descriptor.tool)
        || desk_protocol::contains_visible_bidi_or_invisible(&card.descriptor.target)
        || card
            .descriptor
            .artifact_filename
            .as_deref()
            .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
        || card
            .descriptor
            .amount_label
            .as_deref()
            .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
        || card
            .bot_explanation
            .as_deref()
            .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
        || card
            .question_options
            .iter()
            .any(|opt| desk_protocol::contains_visible_bidi_or_invisible(opt))
        || card.skill_script.as_ref().is_some_and(|info| {
            desk_protocol::contains_visible_bidi_or_invisible(&info.skill_name)
                || info
                    .files
                    .iter()
                    .any(|f| desk_protocol::contains_visible_bidi_or_invisible(&f.rel_path))
        })
        || card.send_preview.as_ref().is_some_and(|p| {
            p.recipients_or_target
                .iter()
                .any(|t| desk_protocol::contains_visible_bidi_or_invisible(t))
                || p.subject
                    .as_deref()
                    .is_some_and(desk_protocol::contains_visible_bidi_or_invisible)
        });
    let question_text = if stopped_run {
        stopped_run_notice(pane.english).to_string()
    } else {
        format_bot_approval_prompt(&card, &[])
    };
    let context_rows = collect_bot_approval_context_rows(&card);
    let preview_body = card
        .send_preview
        .as_ref()
        .map(|p| desk_protocol::trim_ascii_whitespace(&p.body_preview).to_string())
        .filter(|s| !s.is_empty());
    let preview_has_hidden = preview_body
        .as_deref()
        .is_some_and(desk_protocol::contains_visible_bidi_or_invisible);
    let is_skill_script = card.is_skill_script();
    let skill_script_panel = is_skill_script
        .then(|| render_skill_script_files_panel(&card, palette))
        .flatten();
    let has_skill_script_panel = skill_script_panel.is_some();
    let (title_ix, files_ix, reason_ix) = skill_script_probe_indices(has_skill_script_panel);
    let hide_skill_script_actions = is_skill_script && pane.read_only_connection;
    let has_context_panel = !is_skill_script
        && (!context_rows.is_empty() || preview_body.is_some() || has_question_options);

    let approve_card = card.clone();
    let missing_question_choice = has_question_options && selected_option.is_none();
    let answer_card = card.clone();
    let deny_card = card.clone();
    let (badge_glyph, badge_text, badge_tone) = if pane.connection.bots_need_check() {
        (NEEDS_CHECK.glyph, NEEDS_CHECK.label, NEEDS_CHECK.tone)
    } else {
        bot_approval_badge_spec(&card)
    };

    let mut card_el = amber_rimmed_card(palette)
        .when(is_skill_script, |el| {
            el.when_some(pane.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock() {
                        if let Some(b) = children.get(title_ix).copied() {
                            map.insert("inbox-skill-script-title", b);
                        }
                        if let Some(ix) = files_ix
                            && let Some(b) = children.get(ix).copied()
                        {
                            map.insert("inbox-skill-script-files", b);
                        }
                        if let Some(b) = children.get(reason_ix).copied() {
                            map.insert("inbox-skill-script-reason", b);
                        }
                    }
                })
            })
        })
        .id(("inbox-bot-approval", ix))
        .w_full()
        .flex_shrink_0()
        .px(px(space::S4U))
        .pt(px(space::S3_5U))
        .pb(px(space::S3_5U))
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w(px(dim::legacy::D140))
                        .max_w_full()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(type_scale::legacy::T13))
                                .text_color(rgb(palette.needs))
                                .child(badge_glyph),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(type_scale::legacy::T13))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child(bot_label),
                        ),
                )
                .child(div().flex_shrink_0().child(status_pill(
                    palette,
                    badge_glyph,
                    gpui::SharedString::from(badge_text),
                    badge_tone,
                ))),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::legacy::LH_19))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .child(question_text),
        )
        .children(skill_script_panel)
        .when(!stopped_run, |el| {
            el.child(render_approval_reason_callout(
                palette,
                explain_bot_approval_reason_ko(&card),
            ))
        })
        .when(card_has_hidden_bidi || preview_has_hidden, |el| {
            el.children(crate::ui_components::nara::render_approval_warning(
                crate::ui_components::nara::ApprovalWarningSpec {
                    request_id: format!("bot-approval-{}", card.approval_id),
                    reasons: vec![crate::ui_components::nara::ApprovalWarningReason::new(
                        crate::ui_components::nara::ApprovalWarningKind::HiddenChars,
                        crate::thread_pane::session_tool_approvals::HIDDEN_BIDI_NOTICE,
                    )],
                    raw_expanded: false,
                    lang: pane.display_lang,
                    review_action_label: None,
                    on_toggle_raw: None,
                    on_review: None,
                },
                palette,
            ))
        });

    if has_context_panel {
        let mut context_panel = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .p(px(space::legacy::PX11))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border(px(crate::theme::border::HAIRLINE))
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U));
        for (label, value) in context_rows {
            context_panel = context_panel.child(render_authority_kv(label, value, palette));
        }
        if let Some(body) = preview_body {
            context_panel = context_panel.child(
                div()
                    .pt(px(space::S1U))
                    .border_t_1()
                    .border_color(rgba(palette.line))
                    .child(render_inbox_body_or_diff_preview(&body, palette)),
            );
        }
        if has_question_options {
            let mut opts_row = div()
                .w_full()
                .min_w_0()
                .pt(px(space::S1U))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U));
            for (opt_ix, opt_label) in question_options.iter().enumerate() {
                let is_selected = selected_option.as_deref() == Some(opt_label.as_str());
                let card_id_for_opt = card.card_id.clone();
                let opt_for_click = opt_label.clone();
                let pill_bg = if controls_disabled {
                    palette.s1
                } else if is_selected {
                    palette.s3
                } else {
                    palette.s1
                };
                let pill_fg = if controls_disabled {
                    rgb(palette.fg4)
                } else if is_selected {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg2)
                };
                let mut pill = div()
                    .id(("inbox-bot-qopt", ix * 16 + opt_ix))
                    .flex_shrink_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(pill_bg))
                    .shadow(palette.lift_1())
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .text_size(px(type_scale::XS2))
                    .font_weight(if is_selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(pill_fg)
                    .whitespace_nowrap();
                if !controls_disabled {
                    pill = pill
                        .hover(|s| s.bg(rgb(palette.s3)).shadow(palette.lift_2()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_bot_question_option(
                                card_id_for_opt.clone(),
                                opt_for_click.clone(),
                            );
                            cx.notify();
                        }));
                } else {
                    pill = pill.cursor_default();
                }
                opts_row = opts_row.child(
                    pill.child(if is_selected { "◉" } else { "○" })
                        .child(desk_protocol::format_visible_bidi_and_invisible(opt_label)),
                );
            }
            context_panel = context_panel.child(opts_row);
        }
        card_el = card_el.child(context_panel);
    }

    if hide_skill_script_actions {
        return card_el.child(
            div()
                .w_full()
                .flex_shrink_0()
                .pt(px(space::S3U))
                .border_t_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(SKILL_SCRIPT_READONLY_NOTICE_KO),
        );
    }

    card_el
        .children(render_recheck(
            ("inbox-bot-recheck", ix),
            pane,
            true,
            palette,
            cx,
        ))
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .pt(px(space::S3U))
                .border_t_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S3U))
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .when(is_skill_script, |el| {
                            el.when_some(pane.layout_probe.clone(), |el, probe| {
                                el.on_children_prepainted(move |children, _, _| {
                                    if let Ok(mut map) = probe.lock() {
                                        if let Some(b) = children.first().copied() {
                                            map.insert("inbox-skill-script-approve", b);
                                        }
                                        if let Some(b) = children.get(1).copied() {
                                            map.insert("inbox-skill-script-deny", b);
                                        }
                                    }
                                })
                            })
                        })
                        .when(!stopped_run, |row| {
                            row.child(
                                div()
                                    .id(("inbox-bot-approve", ix))
                                    .h(px(component_size::INLINE_ACTION_HEIGHT))
                                    .flex_shrink_0()
                                    .px(px(space::S3U))
                                    .rounded(px(radius::MD))
                                    .bg(action_bg)
                                    .when(can_primary_submit, |s| {
                                        s.hover(|h| h.shadow(palette.lift_2())).cursor_pointer()
                                    })
                                    .when(!can_primary_submit, |s| s.cursor_default())
                                    .shadow(palette.lift_1())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(action_fg)
                                    .whitespace_nowrap()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !can_primary_submit
                                            || (is_skill_script && this.read_only_connection)
                                            || !this.begin_bot_action()
                                        {
                                            return;
                                        }
                                        if is_skill_script {
                                            this.bot_action_error = None;
                                        }
                                        cx.notify();
                                        if let Some(chosen) = selected_option.clone() {
                                            let on_answer = this.on_answer_bot_question.clone();
                                            on_answer(answer_card.clone(), chosen);
                                        } else if !has_question_options {
                                            let on_decide = this.on_decide_bot_approval.clone();
                                            on_decide(approve_card.clone(), true);
                                        }
                                    }))
                                    .child(if pane.bot_action_busy {
                                        "처리 중…"
                                    } else if is_skill_script {
                                        SKILL_SCRIPT_APPROVE_LABEL_KO
                                    } else if has_question_options {
                                        "답변 보내기"
                                    } else {
                                        "승인"
                                    }),
                            )
                        })
                        .child(
                            div()
                                .id(("inbox-bot-deny", ix))
                                .h(px(component_size::INLINE_ACTION_HEIGHT))
                                .flex_shrink_0()
                                .px(px(space::S3U))
                                .rounded(px(radius::MD))
                                .bg(danger_bg)
                                .hover(|s| {
                                    if gate_blocked {
                                        s
                                    } else {
                                        s.shadow(palette.lift_2())
                                    }
                                })
                                .border(px(crate::theme::border::HAIRLINE))
                                .border_color(danger_border)
                                .shadow(palette.lift_1())
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(danger_fg)
                                .whitespace_nowrap()
                                .when(!gate_blocked, |s| s.cursor_pointer())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if gate_blocked
                                        || (is_skill_script && this.read_only_connection)
                                        || !this.begin_bot_action()
                                    {
                                        return;
                                    }
                                    if is_skill_script {
                                        this.bot_action_error = None;
                                    }
                                    cx.notify();
                                    let on_deny = this.on_decide_bot_approval.clone();
                                    on_deny(deny_card.clone(), false);
                                }))
                                .child(if is_skill_script {
                                    SKILL_SCRIPT_DENY_LABEL_KO
                                } else if stopped_run {
                                    stopped_run_cancel_label(pane.english)
                                } else {
                                    "거절"
                                }),
                        ),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg4))
                        .child(if pane.bot_action_busy {
                            "응답을 전달하고 있습니다…"
                        } else if pane.connection.bots_need_check() {
                            NEEDS_CHECK.label
                        } else if pane.gate_blocked {
                            "현재 호스트 상태에서는 결정을 보낼 수 없습니다."
                        } else if missing_question_choice {
                            "선택지를 먼저 고른 뒤 답변 보내기를 누르세요."
                        } else if is_skill_script {
                            "파일과 크기를 확인한 뒤 선택하세요."
                        } else if stopped_run {
                            ""
                        } else {
                            "질문과 맥락을 확인한 뒤 선택하세요."
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_item(id: &str, kind: &str, status: &str) -> InboxItemView {
        InboxItemView {
            id: id.to_string(),
            kind: kind.to_string(),
            status: status.to_string(),
            priority: "high".to_string(),
            title: format!("Item {id}"),
            body: "body".to_string(),
            project_id: None,
            session_id: Some("sess-1".to_string()),
            request_id: Some("req-1".to_string()),
            is_factory_paused: false,
        }
    }

    #[test]
    fn filters_open_items_and_protects_af_items() {
        let items = vec![
            sample_item("inbox-1", "approval", "open"),
            sample_item("inbox-2", "message", "resolved"),
            sample_item("af:run-1:gate", "approval", "open"),
            sample_item("inbox-3", "message", "open"),
        ];
        let open = filter_open_inbox_items(items);
        assert_eq!(open.len(), 3);
        assert!(open[0].can_approve_deny());
        assert!(open[0].can_dismiss());
        assert!(open[1].is_af_managed());
        assert!(!open[1].can_approve_deny());
        assert!(!open[1].can_dismiss());
        assert!(!open[2].can_approve_deny());
        assert!(open[2].can_dismiss());
    }

    #[test]
    fn maps_inbox_kinds_and_priorities_to_korean_badges() {
        assert_eq!(inbox_kind_spec("pr_review").label, "병합 검토");
        assert_eq!(inbox_kind_spec("spec_approval").label, "스펙 승인");
        assert_eq!(inbox_kind_spec("run_failed").label, "실행 막힘");
        assert_eq!(inbox_kind_spec("approval").label, "확인 필요");

        assert_eq!(priority_badge_spec("urgent").label, "긴급");
        assert_eq!(priority_badge_spec("high").label, "높음");
        assert_eq!(priority_badge_spec("normal").label, "보통");
        assert_eq!(priority_badge_spec("low").label, "낮음");

        let items = vec![
            sample_item("i-1", "approval", "open"),
            sample_item("i-2", "question", "open"),
            sample_item("i-3", "message", "open"),
            sample_item("i-4", "automation_result", "open"),
            sample_item("i-5", "approval", "resolved"),
        ];
        assert_eq!(count_actionable_inbox_items(&items), 2);
    }

    #[test]
    fn bot_approval_cards_count_as_actionable_and_filter_under_all_and_approval() {
        let mut cards = vec![
            serde_json::from_value::<BotApprovalCard>(serde_json::json!({
                "cardId": "needs_you:run_c99b",
                "approvalId": "needs_you:run_c99b",
                "kind": "question",
                "botId": "bot-1",
                "botName": "코딩",
                "runId": "run_c99b",
                "payloadSha256": "a".repeat(64),
                "policyEpoch": 1,
                "source": "needs_you_run"
            }))
            .unwrap(),
        ];
        assert_eq!(cards.len(), 1);
        assert!(InboxFilter::All.matches(&sample_item("x", "approval", "open")));
        assert!(InboxFilter::Approval.matches(&sample_item("x", "approval", "open")));
        cards.clear();
        assert_eq!(cards.len(), 0);
    }

    #[test]
    fn unified_qa_panel_collects_context_metadata_and_detects_diff_previews() {
        use crate::theme::{DARK_PALETTE, LIGHT_PALETTE};

        let diff_item = InboxItemView {
            id: "inbox-diff-1".to_string(),
            kind: "approval".to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            title: "파일 수정 승인".to_string(),
            body: "@@ -10,3 +10,3 @@\n-old_line()\n+new_line()".to_string(),
            project_id: Some("proj-1".to_string()),
            session_id: Some("sess-1".to_string()),
            request_id: Some("req-1".to_string()),
            is_factory_paused: false,
        };
        assert!(looks_like_diff_preview(&diff_item.body));
        assert!(!looks_like_diff_preview("단순한 안내 문구입니다."));

        let ctx_rows = build_inbox_context_rows(&diff_item);
        assert!(
            ctx_rows
                .iter()
                .any(|(k, v)| *k == "유형" && v == "확인 필요")
        );
        assert!(ctx_rows.iter().any(|(k, v)| *k == "요청" && v == "req-1"));
        assert!(
            ctx_rows
                .iter()
                .any(|(k, v)| *k == "프로젝트" && v == "proj-1")
        );
        assert!(ctx_rows.iter().any(|(k, v)| *k == "대화" && v == "sess-1"));
        let _dark_body = render_inbox_body_or_diff_preview(&diff_item.body, &DARK_PALETTE);
        let _light_body = render_inbox_body_or_diff_preview(&diff_item.body, &LIGHT_PALETTE);

        let card: BotApprovalCard = serde_json::from_value(serde_json::json!({
            "cardId": "needs_you:run_1",
            "approvalId": "needs_you:run_1",
            "kind": "question",
            "botId": "bot-1",
            "botName": "코딩",
            "runId": "run_1",
            "descriptor": {
                "tool": "write_file",
                "actionClass": "write_scoped",
                "target": "src/main.rs",
                "artifactFilename": "patch.diff"
            },
            "questionOptions": ["진행", "취소"],
            "payloadSha256": "b".repeat(64),
            "policyEpoch": 1,
            "source": "needs_you_run"
        }))
        .expect("parse bot approval card");
        let (glyph, badge, _) = bot_approval_badge_spec(&card);
        assert_eq!(glyph, "?");
        assert_eq!(badge, "질문 응답");
        let bot_ctx = collect_bot_approval_context_rows(&card);
        assert!(
            bot_ctx
                .iter()
                .any(|(k, v)| *k == "도구" && v == "write_file")
        );
        assert!(
            bot_ctx
                .iter()
                .any(|(k, v)| *k == "대상" && v == "src/main.rs")
        );
        assert!(
            bot_ctx
                .iter()
                .any(|(k, v)| *k == "첨부" && v == "patch.diff")
        );
        assert!(bot_ctx.iter().any(|(k, v)| *k == "작업" && v == "run_1"));
    }

    #[test]
    fn attach_stalled_and_failed_inbox_spec_filter_and_retry_guard() {
        let stalled_spec = inbox_kind_spec("attach_stalled");
        assert_eq!(stalled_spec.label, "워커 연결 멈춤");
        assert_eq!(stalled_spec.tone, StatusTone::Needs);

        let failed_spec = inbox_kind_spec("attach_failed");
        assert_eq!(failed_spec.label, "세션 연결 실패");
        assert_eq!(failed_spec.tone, StatusTone::Failed);

        let stalled = sample_item("af:proj-1:card:42:attach_stalled", "attach_stalled", "open");
        let failed = sample_item("af:proj-1:card:43:attach_failed", "attach_failed", "open");
        let other_af = sample_item("af:proj-1:card:44:approval", "approval", "open");
        let non_af_stalled = sample_item("inb-99", "attach_stalled", "open");

        assert!(InboxFilter::Blocked.matches(&stalled));
        assert!(InboxFilter::Blocked.matches(&failed));
        assert!(stalled.is_actionable());
        assert!(failed.is_actionable());

        assert!(stalled.is_attach_retryable_af());
        assert!(failed.is_attach_retryable_af());
        assert!(!other_af.is_attach_retryable_af());
        assert!(!non_af_stalled.is_attach_retryable_af());

        assert!(!stalled.can_approve_deny());
        assert!(!stalled.can_dismiss());
        assert!(!failed.can_approve_deny());
        assert!(!failed.can_dismiss());
    }

    #[test]
    fn factory_paused_message_only_matches_blocked_filter() {
        let mut paused = sample_item("factory:proj-1:item-9", "message", "open");
        paused.is_factory_paused = true;
        let regular_message = sample_item("inb-msg-1", "message", "open");
        let worker_notice = sample_item("factory:proj-1:worker", "message", "open");
        let pr_review = sample_item("factory:proj-1:item-10", "pr_review", "open");

        assert!(InboxFilter::Blocked.matches(&paused));
        assert!(!InboxFilter::Blocked.matches(&regular_message));
        assert!(!InboxFilter::Blocked.matches(&worker_notice));
        assert!(!InboxFilter::Blocked.matches(&pr_review));
        assert!(InboxFilter::Review.matches(&pr_review));

        let paused_spec = inbox_kind_spec_for_item(&paused);
        assert_eq!(paused_spec.label, "공장 정지");
        assert_eq!(paused_spec.tone, StatusTone::Failed);
        assert_eq!(inbox_kind_spec_for_item(&regular_message).label, "안내");
    }

    #[test]
    fn attach_retry_state_disables_while_in_flight_and_blocks_non_attach_items() {
        let stalled = sample_item("af:proj-1:card:42:attach_stalled", "attach_stalled", "open");
        let failed = sample_item("af:proj-1:card:43:attach_failed", "attach_failed", "open");
        let other_af = sample_item("af:proj-1:card:44:conflict", "conflict", "open");
        let non_af = sample_item("inb-44", "attach_stalled", "open");

        let mut state = AttachRetryState::default();
        state.targets.insert(
            stalled.id.clone(),
            AfAttachRetryRequest {
                project: "proj-1".to_string(),
                card: "card:42".to_string(),
            },
        );
        state.targets.insert(
            failed.id.clone(),
            AfAttachRetryRequest {
                project: "proj-1".to_string(),
                card: "card:43".to_string(),
            },
        );
        state.targets.insert(
            other_af.id.clone(),
            AfAttachRetryRequest {
                project: "proj-1".to_string(),
                card: "card:44".to_string(),
            },
        );
        state.targets.insert(
            non_af.id.clone(),
            AfAttachRetryRequest {
                project: "proj-1".to_string(),
                card: "card:44".to_string(),
            },
        );

        assert!(state.target_for(&stalled).is_some());
        assert!(state.target_for(&failed).is_some());
        assert!(state.target_for(&other_af).is_none());
        assert!(state.target_for(&non_af).is_none());

        assert_eq!(
            state.begin(&stalled, false, false),
            Some(AfAttachRetryRequest {
                project: "proj-1".to_string(),
                card: "card:42".to_string(),
            })
        );
        assert!(state.is_in_flight(&stalled.id));
        assert_eq!(state.begin(&stalled, false, false), None);

        state.retain_open(&[stalled.clone(), failed.clone()]);
        assert!(state.is_in_flight(&stalled.id));

        assert_eq!(state.begin(&other_af, false, false), None);
        assert_eq!(state.begin(&non_af, false, false), None);
        assert_eq!(state.begin(&failed, true, false), None);
        assert_eq!(state.begin(&failed, false, true), None);

        state.finish(&stalled.id);
        assert!(!state.is_in_flight(&stalled.id));
        assert!(state.begin(&failed, false, false).is_some());

        state.retain_open(&[stalled]);
        assert!(!state.is_in_flight(&failed.id));
    }

    #[test]
    fn spec_approval_and_question_items_are_actionable_and_approvable() {
        let approval = sample_item("inb-a", "approval", "open");
        let spec_approval = sample_item("factory:proj-1:item-9", "spec_approval", "open");
        let question = sample_item("inb-q", "question", "open");
        let af_question = sample_item("af:proj-1:item-9:question", "question", "open");
        let message = sample_item("inb-m", "message", "open");
        let run_failed = sample_item("inb-rf", "run_failed", "open");

        for item in [&approval, &spec_approval, &question] {
            assert!(item.is_approval());
            assert!(item.can_approve_deny());
            assert!(InboxFilter::Approval.matches(item));
            assert!(item.is_actionable());
        }

        assert!(af_question.is_approval());
        assert!(!af_question.can_approve_deny());
        assert!(!message.is_approval());
        assert!(!message.can_approve_deny());
        assert!(!run_failed.is_approval());
        assert!(!run_failed.can_approve_deny());
    }

    #[test]
    fn every_run_the_server_will_not_continue_counts_as_stopped() {
        let card = |source: &str, approval_id: &str, action_class: &str, options: &[&str]| {
            serde_json::from_value::<BotApprovalCard>(serde_json::json!({
                "cardId": approval_id,
                "approvalId": approval_id,
                "source": source,
                "descriptor": { "actionClass": action_class },
                "questionOptions": options,
            }))
            .expect("parse card")
        };
        assert!(card("needs_you_run", "needs_you:run-1", "resume_run", &[]).is_stopped_run());
        assert!(card("needs_you_run", "resume-1", "resume_run", &[]).is_stopped_run());
        assert!(card("needs_you_run", "resume-1", "resume_run", &["09:00"]).is_stopped_run());
        assert!(!card("needs_you_run", "ask-1", "read", &["09:00"]).is_stopped_run());
        assert!(!card("bot_approval", "approval-1", "write_external", &[]).is_stopped_run());
    }

    #[test]
    fn bot_question_options_require_valid_selection_and_prune_stale_entries() {
        let card: BotApprovalCard = serde_json::from_value(serde_json::json!({
            "cardId": "needs_you:run_q1",
            "approvalId": "needs_you:run_q1",
            "kind": "question",
            "botId": "bot-1",
            "botName": "비서",
            "runId": "run_q1",
            "questionOptions": ["  오전 9시 ", "오후 2시", ""],
            "payloadSha256": "c".repeat(64),
            "policyEpoch": 1,
            "source": "needs_you_run"
        }))
        .expect("parse card");

        let mut selected = HashMap::new();
        let (opts, chosen, can_submit) =
            bot_approval_primary_submit_state(&selected, &card, false, false);
        assert_eq!(opts, vec!["오전 9시".to_string(), "오후 2시".to_string()]);
        assert_eq!(chosen, None);
        assert!(!can_submit);

        selected.insert(card.card_id.clone(), "오전 9시".to_string());
        let (_, chosen, can_submit) =
            bot_approval_primary_submit_state(&selected, &card, false, false);
        assert_eq!(chosen.as_deref(), Some("오전 9시"));
        assert!(can_submit);

        let (_, _, blocked_submit) =
            bot_approval_primary_submit_state(&selected, &card, true, false);
        assert!(!blocked_submit);
        let (_, _, busy_submit) = bot_approval_primary_submit_state(&selected, &card, false, true);
        assert!(!busy_submit);

        selected.insert("needs_you:gone".to_string(), "오후 2시".to_string());
        prune_selected_bot_question_options(&mut selected, std::slice::from_ref(&card));
        assert_eq!(
            selected.get("needs_you:run_q1").map(String::as_str),
            Some("오전 9시")
        );
        assert!(!selected.contains_key("needs_you:gone"));

        let changed_card: BotApprovalCard = serde_json::from_value(serde_json::json!({
            "cardId": "needs_you:run_q1",
            "approvalId": "needs_you:run_q1",
            "kind": "question",
            "botId": "bot-1",
            "botName": "비서",
            "runId": "run_q1",
            "questionOptions": ["내일 오전"],
            "payloadSha256": "c".repeat(64),
            "policyEpoch": 1,
            "source": "needs_you_run"
        }))
        .expect("parse changed card");
        prune_selected_bot_question_options(&mut selected, &[changed_card]);
        assert!(selected.is_empty());

        let sep_card: BotApprovalCard = serde_json::from_value(serde_json::json!({
            "cardId": "needs_you:run_q_sep",
            "approvalId": "needs_you:run_q_sep",
            "kind": "question",
            "botId": "bot-1",
            "botName": "비서",
            "runId": "run_q_sep",
            "questionOptions": [" \u{2028}승인\u{2029} "],
            "payloadSha256": "c".repeat(64),
            "policyEpoch": 1,
            "source": "needs_you_run"
        }))
        .expect("parse sep card");
        let mut sep_selected = HashMap::new();
        let (sep_opts, _, _) =
            bot_approval_primary_submit_state(&sep_selected, &sep_card, false, false);
        assert_eq!(sep_opts, vec!["\u{2028}승인\u{2029}".to_string()]);
        sep_selected.insert(sep_card.card_id.clone(), "\u{2028}승인\u{2029}".to_string());
        prune_selected_bot_question_options(&mut sep_selected, std::slice::from_ref(&sep_card));
        assert_eq!(
            sep_selected.get("needs_you:run_q_sep").map(String::as_str),
            Some("\u{2028}승인\u{2029}")
        );
    }

    #[test]
    fn sift_excludes_questions_and_sent_tab_hides_zero_count() {
        let question = sample_item("q-1", "question", "open");
        let approval = sample_item("a-1", "approval", "open");
        let af_item = sample_item("af:run:gate", "approval", "open");

        assert!(!is_sift_item_eligible(&question, false, false));
        assert!(!is_sift_item_eligible(&question, true, false));
        assert!(!is_sift_item_eligible(&approval, false, true));
        assert!(!is_sift_item_eligible(&af_item, false, false));
        assert!(is_sift_item_eligible(&approval, false, false));

        let mut changed = approval.clone();
        changed.body = "변경된 요청 내용".to_string();
        assert_ne!(sift_defer_key(&approval), sift_defer_key(&changed));

        assert_eq!(sent_tab_label_for(0), "보낸 것");
        assert_eq!(sent_tab_label_for(3), "보낸 것 3");
        assert_eq!(sent_tab_label_for_lang(0, NaraDisplayLang::En), "Sent");
        assert_eq!(sent_tab_label_for_lang(3, NaraDisplayLang::En), "Sent 3");
        assert_eq!(InboxViewMode::Sift.label_for(NaraDisplayLang::En), "Sift");
    }

    #[test]
    fn sent_verify_button_omitted_without_session_id() {
        assert_eq!(
            sent_item_verify_label_for_lang(
                NaraSentStatus::Resolved,
                Some("sess-1"),
                false,
                true,
                NaraDisplayLang::En
            ),
            Some("Verify")
        );
        assert_eq!(
            sent_item_verify_label_for_lang(
                NaraSentStatus::Unknown,
                Some("sess-4"),
                false,
                true,
                NaraDisplayLang::En
            ),
            Some("Verify first")
        );
        assert_eq!(
            sent_item_verify_label(NaraSentStatus::Resolved, Some("sess-1"), false, true),
            Some("확인")
        );
        assert_eq!(
            sent_item_verify_label(NaraSentStatus::Read, Some("sess-1"), false, true),
            Some("확인")
        );
        assert_eq!(
            sent_item_verify_label(NaraSentStatus::Sent, Some(" sess-2 "), false, true),
            Some("확인")
        );
        assert_eq!(
            sent_item_verify_label(NaraSentStatus::Queued, Some("sess-3"), false, true),
            Some("확인")
        );
        assert_eq!(
            sent_item_verify_label(NaraSentStatus::Unknown, Some("sess-4"), false, true),
            Some("먼저 확인")
        );
        assert_eq!(
            sent_item_verify_label(NaraSentStatus::Resolved, None, false, true),
            None
        );
        assert_eq!(
            sent_item_verify_label(NaraSentStatus::Resolved, Some("   "), false, true),
            None
        );
        assert_eq!(
            sent_item_verify_label(NaraSentStatus::Unknown, None, false, true),
            None
        );
        assert_eq!(
            sent_item_verify_label(NaraSentStatus::Resolved, Some("sess-1"), true, true),
            None
        );
        assert_eq!(
            sent_item_verify_label(NaraSentStatus::Resolved, Some("sess-1"), false, false),
            None
        );
        for status in [
            NaraSentStatus::Sending,
            NaraSentStatus::Failed,
            NaraSentStatus::Recalled,
        ] {
            assert_eq!(
                sent_item_verify_label(status, Some("sess-1"), false, true),
                None
            );
        }
    }

    #[test]
    fn build_sent_items_tracks_only_resolved_items_and_non_empty_sessions() {
        let mut resolved_with_session: desk_protocol::InboxItem =
            serde_json::from_value(serde_json::json!({
                "id": "inb-1",
                "kind": "approval",
                "status": "resolved",
                "priority": "normal",
                "title": "배포 승인",
                "projectId": "proj-1",
                "sessionId": " sess-1 ",
                "resolvedAt": "2026-12-27T01:00:00Z"
            }))
            .expect("parse resolved with session");
        resolved_with_session.status = desk_protocol::InboxItemStatus::Resolved;

        let resolved_without_session: desk_protocol::InboxItem =
            serde_json::from_value(serde_json::json!({
                "id": "inb-2",
                "kind": "approval",
                "status": "resolved",
                "priority": "normal",
                "title": "세션 없는 완료 항목",
                "projectId": "   "
            }))
            .expect("parse resolved without session");

        let resolved_deleted_session: desk_protocol::InboxItem =
            serde_json::from_value(serde_json::json!({
                "id": "inb-3",
                "kind": "approval",
                "status": "resolved",
                "priority": "normal",
                "title": "삭제된 세션 항목",
                "sessionId": "sess-deleted"
            }))
            .expect("parse resolved deleted session");

        let open_item: desk_protocol::InboxItem = serde_json::from_value(serde_json::json!({
            "id": "inb-4",
            "kind": "approval",
            "status": "open",
            "priority": "normal",
            "title": "열린 항목",
            "sessionId": "sess-4"
        }))
        .expect("parse open item");

        let live_sessions: HashSet<String> = ["sess-1".to_string()].into_iter().collect();
        let merged = merge_resolved_inbox_items(
            &[
                resolved_with_session.clone(),
                resolved_without_session,
                resolved_deleted_session,
            ],
            std::slice::from_ref(&open_item),
        );
        let (items, sessions) = build_sent_items_from_inbox(&merged, &live_sessions);

        assert_eq!(items.len(), 3);
        assert_eq!(items[0].id, "inb-1");
        assert_eq!(items[0].recipient, "proj-1");
        assert_eq!(items[0].sent_at, "2026-12-27T01:00:00Z");
        assert_eq!(items[0].status, NaraSentStatus::Resolved);
        assert_eq!(items[1].id, "inb-2");
        assert_eq!(items[1].recipient, "확인함");
        assert_eq!(items[2].id, "inb-3");
        assert_eq!(sessions.get("inb-1").map(String::as_str), Some("sess-1"));
        assert!(!sessions.contains_key("inb-2"));
        assert!(!sessions.contains_key("inb-3"));
        assert!(!sessions.contains_key("inb-4"));
        assert_eq!(
            sent_item_verify_label(
                items[0].status,
                sessions.get("inb-1").map(String::as_str),
                false,
                true
            ),
            Some("확인")
        );
        assert_eq!(
            sent_item_verify_label(
                items[2].status,
                sessions.get("inb-3").map(String::as_str),
                false,
                true
            ),
            None
        );

        let mut a = sample_item("inb-10", "approval", "open");
        a.request_id = Some("req-a".to_string());
        let mut b = sample_item("inb-10", "approval", "open");
        b.request_id = Some("req-b".to_string());
        assert_ne!(
            sift_action_button_id("confirm", &a),
            sift_action_button_id("confirm", &b)
        );
    }

    #[test]
    fn connection_reset_clears_inbox_approvals_errors_and_dedupes_readonly_banner() {
        let mut approvals = vec![BotApprovalCard {
            card_id: "apr:1".to_string(),
            approval_id: "1".to_string(),
            ..Default::default()
        }];
        let mut selected = HashMap::from([("apr:1".to_string(), "opt".to_string())]);
        let mut err = Some("old error".to_string());
        let mut bot_err = Some("old bot error".to_string());
        clear_inbox_approvals_and_errors(&mut approvals, &mut selected, &mut err, &mut bot_err);
        assert!(approvals.is_empty());
        assert!(selected.is_empty());
        assert!(err.is_none());
        assert!(bot_err.is_none());

        assert_eq!(
            filter_visible_inbox_banner_error(
                None,
                Some(crate::bots_pane::READ_ONLY_SEND_NOTICE),
                true,
            ),
            None
        );
        assert_eq!(
            filter_visible_inbox_banner_error(
                Some(crate::bots_pane::READ_ONLY_SEND_NOTICE),
                Some("other error"),
                true,
            ),
            Some("other error")
        );
        assert_eq!(
            filter_visible_inbox_banner_error(
                None,
                Some(crate::bots_pane::READ_ONLY_SEND_NOTICE),
                false,
            ),
            Some(crate::bots_pane::READ_ONLY_SEND_NOTICE)
        );

        assert_eq!(skill_script_probe_indices(true), (1, Some(2), 3));
        assert_eq!(skill_script_probe_indices(false), (1, None, 2));
    }
}
