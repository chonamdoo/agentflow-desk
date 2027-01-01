use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::orchestration::SwarmBatchDecisionAction;
use gpui::{
    App, Bounds, Context, Div, FocusHandle, FontWeight, InteractiveElement, ParentElement, Pixels,
    ScrollHandle, SharedString, Size, Stateful, Styled, Window, div, point, prelude::*, px,
    relative, rgb, rgba,
};

use crate::pm_work_tasks::unblock_label;
use crate::session_question_card::{
    SessionQuestionCardConfig, SessionQuestionDraftKey, SessionQuestionDraftStore,
    SessionQuestionRespondHandler, render_swarm_decision_card,
};
use crate::swarm_batches::{
    SwarmActionNotice, SwarmBadgePresentation, SwarmBatchPresentation, SwarmSlicePresentation,
};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, dim, radius, space, spacing, type_scale,
};
use crate::ui_components::nara::NaraDisplayLang;

pub(crate) const SWARM_QUESTION_SURFACE: &str = "swarm";
const SWARM_QUESTION_BODY_MAX_HEIGHT_PX: f32 = 200.0;

#[derive(Clone, PartialEq)]
struct LastRevealedFocus {
    focus: FocusHandle,
    viewport_size: Size<Pixels>,
    target_size: Size<Pixels>,
    max_offset_y: Pixels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RevealEdge {
    Top,
    Bottom,
}

type RevealFocusSlot = Rc<RefCell<Option<LastRevealedFocus>>>;

pub(crate) struct SwarmPanelScrollState {
    scroll: ScrollHandle,
    panel_focus: FocusHandle,
    last_revealed_focus: RevealFocusSlot,
    question_scopes: RefCell<HashMap<String, FocusHandle>>,
    active_batch_id: RefCell<Option<String>>,
}

impl SwarmPanelScrollState {
    pub(crate) fn new<V: 'static>(cx: &mut Context<V>) -> Self {
        Self {
            scroll: ScrollHandle::new(),
            panel_focus: cx.focus_handle(),
            last_revealed_focus: Rc::new(RefCell::new(None)),
            question_scopes: RefCell::new(HashMap::new()),
            active_batch_id: RefCell::new(None),
        }
    }

    fn sync_active<V: 'static>(
        &self,
        selected_batch_id: Option<&str>,
        active_question_keys: &HashSet<String>,
        cx: &mut Context<V>,
    ) {
        let mut active_batch = self.active_batch_id.borrow_mut();
        if active_batch.as_deref() != selected_batch_id {
            *active_batch = selected_batch_id.map(str::to_string);
            self.scroll.set_offset(point(Pixels::ZERO, Pixels::ZERO));
            *self.last_revealed_focus.borrow_mut() = None;
        }
        drop(active_batch);

        let mut scopes = self.question_scopes.borrow_mut();
        scopes.retain(|key, _| active_question_keys.contains(key));
        for key in active_question_keys {
            scopes
                .entry(key.clone())
                .or_insert_with(|| cx.focus_handle());
        }
    }

    fn clear_inactive(&self) {
        let mut active_batch = self.active_batch_id.borrow_mut();
        if active_batch.is_some() {
            *active_batch = None;
            self.scroll.set_offset(point(Pixels::ZERO, Pixels::ZERO));
            *self.last_revealed_focus.borrow_mut() = None;
        }
        self.question_scopes.borrow_mut().clear();
    }

    fn question_scope(&self, key: &str) -> Option<FocusHandle> {
        self.question_scopes.borrow().get(key).cloned()
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn contains_focused(&self, window: &Window, cx: &App) -> bool {
        self.panel_focus.contains_focused(window, cx)
    }
}

fn question_footer_focus_handles(
    store: &SessionQuestionDraftStore,
    draft_key: &SessionQuestionDraftKey,
) -> (Option<FocusHandle>, Option<FocusHandle>) {
    (
        store.submit_focus_handle(draft_key),
        store.cancel_focus_handle(draft_key),
    )
}

fn reveal_delta_y(viewport: Bounds<Pixels>, target: Bounds<Pixels>, edge: RevealEdge) -> Pixels {
    if viewport.size.height <= Pixels::ZERO || target.size.height <= Pixels::ZERO {
        return Pixels::ZERO;
    }
    if target.size.height > viewport.size.height {
        return match edge {
            RevealEdge::Top => viewport.top() - target.top(),
            RevealEdge::Bottom => viewport.bottom() - target.bottom(),
        };
    }
    if target.top() < viewport.top() {
        return viewport.top() - target.top();
    }
    if target.bottom() > viewport.bottom() {
        return viewport.bottom() - target.bottom();
    }
    Pixels::ZERO
}

fn compact_batch_id(batch_id: &str, narrow: bool) -> String {
    let max_chars = if narrow { 16 } else { 22 };
    if batch_id.chars().nth(max_chars).is_none() {
        return batch_id.to_string();
    }
    let prefix_len = if narrow { 8 } else { 12 };
    let suffix_len = 6;
    let prefix_end = batch_id
        .char_indices()
        .nth(prefix_len)
        .map_or(batch_id.len(), |(idx, _)| idx);
    let suffix_start = batch_id
        .char_indices()
        .rev()
        .nth(suffix_len - 1)
        .map_or(0, |(idx, _)| idx);
    let mut out =
        String::with_capacity(prefix_end + '…'.len_utf8() + (batch_id.len() - suffix_start));
    out.push_str(&batch_id[..prefix_end]);
    out.push('…');
    out.push_str(&batch_id[suffix_start..]);
    out
}

fn question_scope_key(session_id: &str, request_id: &str) -> String {
    format!("{session_id}\0{request_id}")
}

type SwarmUiCallback = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;
type SwarmBatchSelectCallback = Arc<dyn Fn(String, &mut Window, &mut App) + Send + Sync>;
type SwarmBatchReviseCallback = Arc<dyn Fn(String, &mut Window, &mut App) + Send + Sync>;
type SwarmDecisionCallback =
    Arc<dyn Fn(String, String, SwarmBatchDecisionAction, &mut Window, &mut App) + Send + Sync>;
type SwarmToggleRetryCallback = Arc<dyn Fn(String, String, &mut Window, &mut App) + Send + Sync>;
type SwarmRetrySelectedCallback =
    Arc<dyn Fn(String, Vec<String>, &mut Window, &mut App) + Send + Sync>;

#[derive(Clone)]
pub struct SwarmViewCallbacks {
    pub on_refresh: SwarmUiCallback,
    pub on_select_batch: SwarmBatchSelectCallback,
    pub on_decide: SwarmDecisionCallback,
    pub on_revise: Option<SwarmBatchReviseCallback>,
    pub on_toggle_retry_ref: SwarmToggleRetryCallback,
    pub on_retry_selected: SwarmRetrySelectedCallback,
    pub on_open_inbox: SwarmUiCallback,
    pub on_unblock: Arc<dyn Fn(String, &mut Window, &mut App) + 'static>,
}

pub(crate) struct SwarmQuestionCardContext<'a, V: 'static> {
    pub view: &'a V,
    pub gate_blocked: bool,
    pub draft_store: fn(&V) -> &SessionQuestionDraftStore,
    pub draft_store_mut: fn(&mut V) -> &mut SessionQuestionDraftStore,
    pub on_respond: SessionQuestionRespondHandler,
}

pub struct SwarmPanelProps<'a> {
    pub batches: &'a [SwarmBatchPresentation],
    pub selected_batch_id: Option<&'a str>,
    pub loading: bool,
    pub unsupported_server: bool,
    pub load_error: Option<&'a str>,
    pub action_notice: Option<&'a SwarmActionNotice>,
    pub can_mutate: bool,
    pub workspace_width: f32,
}

fn render_status_badge(
    badge: SwarmBadgePresentation,
    narrow: bool,
    palette: &'static ThemePalette,
) -> Div {
    let (fg, bg, border) = palette.badge_colors(badge.tone);
    div()
        .flex_shrink_0()
        .max_w_full()
        .whitespace_nowrap()
        .px(px(if narrow { space::S1U } else { space::S1_5U }))
        .py(px(space::legacy::PX2_5))
        .rounded(px(radius::SM))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(format!("{} {}", badge.glyph, badge.label))
}

fn render_tone_pill(
    label: String,
    tone: StatusTone,
    narrow: bool,
    palette: &'static ThemePalette,
) -> Div {
    let (fg, bg, border) = palette.badge_colors(tone);
    div()
        .flex_shrink_0()
        .max_w_full()
        .whitespace_nowrap()
        .px(px(if narrow { space::S1U } else { space::S1_5U }))
        .py(px(space::legacy::PX2_5))
        .rounded(px(radius::SM))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(label)
}

fn render_notice_well(text: String, tone: StatusTone, palette: &'static ThemePalette) -> Div {
    let (fg, bg, border) = palette.badge_colors(tone);
    div()
        .w_full()
        .px(px(space::S2_5U))
        .py(px(space::S1_5U))
        .rounded(px(radius::MD))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(type_scale::XS2))
        .text_color(fg)
        .child(text)
}

fn render_action_button(
    id: SharedString,
    label: String,
    primary: bool,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: SwarmUiCallback,
) -> impl IntoElement {
    let (bg, fg, border) = if primary {
        if enabled {
            (
                rgb(palette.action_bg),
                rgb(palette.action_fg),
                rgba(palette.line),
            )
        } else {
            (
                rgb(palette.s2),
                rgb(palette.text_disabled),
                rgba(palette.line),
            )
        }
    } else if enabled {
        (
            rgb(palette.s2),
            rgb(palette.text_primary),
            rgba(palette.line),
        )
    } else {
        (
            rgb(palette.s1),
            rgb(palette.text_disabled),
            rgba(palette.line),
        )
    };

    let mut btn = div()
        .id(id)
        .flex_shrink_0()
        .max_w_full()
        .whitespace_nowrap()
        .px(px(space::S2_5U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(label);

    if enabled {
        btn = btn
            .cursor_pointer()
            .hover(move |s| {
                if primary {
                    s.shadow(palette.lift_2())
                } else {
                    s.bg(rgb(palette.s3))
                }
            })
            .on_click(move |_, window, cx| {
                on_click(window, cx);
            });
    }
    btn
}

struct SliceRowContext<'a, V: 'static> {
    batch: &'a SwarmBatchPresentation,
    can_mutate: bool,
    narrow: bool,
    palette: &'static ThemePalette,
    callbacks: &'a SwarmViewCallbacks,
    question_ctx: &'a SwarmQuestionCardContext<'a, V>,
    scroll_state: &'a SwarmPanelScrollState,
}

fn render_slice_row<V: 'static>(
    slice: &SwarmSlicePresentation,
    idx: usize,
    row_ctx: &SliceRowContext<'_, V>,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    let batch = row_ctx.batch;
    let can_mutate = row_ctx.can_mutate;
    let narrow = row_ctx.narrow;
    let palette = row_ctx.palette;
    let callbacks = row_ctx.callbacks;
    let question_ctx = row_ctx.question_ctx;
    let scroll_state = row_ctx.scroll_state;
    let header_gap = if narrow { space::S1U } else { space::S1_5U };
    let mut header = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(header_gap));

    let mut title_group = div()
        .flex_1()
        .min_w(px(dim::legacy::D160))
        .max_w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(header_gap))
        .child(
            div()
                .max_w_full()
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.text_primary))
                .child(format!("{} {}", slice.badge.glyph, slice.title)),
        )
        .child(render_status_badge(slice.badge, narrow, palette));

    if slice.attempt_count > 1 {
        title_group = title_group.child(render_tone_pill(
            format!("시도 {}회", slice.attempt_count),
            StatusTone::Idle,
            narrow,
            palette,
        ));
    }

    if slice.scope_drift_count > 0 {
        title_group = title_group.child(render_tone_pill(
            format!("범위 이탈 {}건", slice.scope_drift_count),
            StatusTone::Refusal,
            narrow,
            palette,
        ));
    }

    header = header.child(title_group);

    if slice.retryable {
        let mut retry_controls = div()
            .flex_shrink_0()
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1U));

        let toggle_cb = Arc::clone(&callbacks.on_toggle_retry_ref);
        let toggle_batch = batch.batch_id.clone();
        let toggle_ref = slice.slice_ref.clone();
        retry_controls = retry_controls.child(render_action_button(
            SharedString::from(format!("swarm-slice-select-{}-{idx}", batch.batch_id)),
            if slice.selected_for_retry {
                "✓ 선택됨".to_string()
            } else {
                "재시도 선택".to_string()
            },
            slice.selected_for_retry,
            can_mutate,
            palette,
            Arc::new(move |window, cx| {
                toggle_cb(toggle_batch.clone(), toggle_ref.clone(), window, cx);
            }),
        ));

        let retry_cb = Arc::clone(&callbacks.on_retry_selected);
        let retry_batch = batch.batch_id.clone();
        let retry_ref = slice.slice_ref.clone();
        retry_controls = retry_controls.child(render_action_button(
            SharedString::from(format!("swarm-slice-retry-{}-{idx}", batch.batch_id)),
            "이 작업 재시도".to_string(),
            false,
            can_mutate,
            palette,
            Arc::new(move |window, cx| {
                retry_cb(retry_batch.clone(), vec![retry_ref.clone()], window, cx);
            }),
        ));

        header = header.child(retry_controls);
    }

    let mut row = div()
        .id(SharedString::from(format!(
            "swarm-slice-row-{}-{idx}",
            batch.batch_id
        )))
        .w_full()
        .p(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(header);

    if !slice.owned_paths.is_empty() {
        let owned_joined = slice.owned_paths.join(", ");
        row = row.child(
            div()
                .w_full()
                .flex()
                .when(narrow, |el| el.flex_col())
                .when(!narrow, |el| el.flex_wrap().items_baseline())
                .gap(px(space::S1U))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.text_tertiary))
                        .child("담당 범위"),
                )
                .child(
                    div()
                        .when(narrow, |el| el.w_full())
                        .when(!narrow, |el| {
                            el.flex_1().min_w(px(dim::legacy::D120)).max_w_full()
                        })
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.text_secondary))
                        .child(owned_joined),
                ),
        );
    }

    if !slice.actual_changed_paths.is_empty() {
        let changed_joined = slice.actual_changed_paths.join(", ");
        row = row.child(
            div()
                .w_full()
                .flex()
                .when(narrow, |el| el.flex_col())
                .when(!narrow, |el| el.flex_wrap().items_baseline())
                .gap(px(space::S1U))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.text_tertiary))
                        .child("실제 변경"),
                )
                .child(
                    div()
                        .when(narrow, |el| el.w_full())
                        .when(!narrow, |el| {
                            el.flex_1().min_w(px(dim::legacy::D120)).max_w_full()
                        })
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.text_secondary))
                        .child(changed_joined),
                ),
        );
    }

    if let Some(workflow) = &slice.workflow {
        row = row
            .child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.text_secondary))
                    .child(workflow.name.clone()),
            )
            .child(
                div()
                    .w_full()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.text_tertiary))
                    .child(workflow.source.clone()),
            );
    }

    if batch.is_proposed {
        if !slice.model_summary.is_empty() {
            row = row.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.text_tertiary))
                    .child(format!("계획 모델: {}", slice.model_summary)),
            );
        }
        if !slice.acceptance_command.trim().is_empty() {
            row = row.child(
                div()
                    .w_full()
                    .px(px(space::S1_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.sunk))
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.text_secondary))
                    .child(format!("수락 명령: {}", slice.acceptance_command)),
            );
        }
    } else if let Some(run_id) = slice.af_run_id.as_deref() {
        row = row.child(
            div()
                .w_full()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_tertiary))
                .child(format!("실행 ID: {run_id}")),
        );
    } else if !slice.slice_id.trim().is_empty() {
        row = row.child(
            div()
                .w_full()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_tertiary))
                .child(format!("조각 ID: {}", slice.slice_id)),
        );
    }

    if !batch.is_proposed && slice.unknown_submission {
        let hint = if slice.retryable {
            "서버가 실행 부재를 확인해 재시도를 허용했어요."
        } else {
            "제출 여부가 미확정이에요. 서버가 부재를 확인하기 전까지 재전송할 수 없어요."
        };
        row = row.child(
            div()
                .w_full()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.text_tertiary))
                .child(hint),
        );
    }

    for question in &slice.linked_questions {
        let card = render_swarm_decision_card(
            question,
            question_ctx.view,
            SessionQuestionCardConfig {
                surface: SWARM_QUESTION_SURFACE,
                expected_session_id: Some(slice.af_run_id.clone().unwrap_or_default()),
                transcript_item: None,
                gate_blocked: question_ctx.gate_blocked || !can_mutate,
                body_max_height_px: Some(SWARM_QUESTION_BODY_MAX_HEIGHT_PX),
                palette,
                draft_store: question_ctx.draft_store,
                draft_store_mut: question_ctx.draft_store_mut,
                on_respond: question_ctx.on_respond.clone(),
            },
            cx,
        );
        let q_key = question_scope_key(&question.meta.session_id, &question.meta.request_id);
        let q_wrap = if let Some(card_scope_focus) = scroll_state.question_scope(&q_key) {
            let draft_key = question.meta.draft_key();
            let (submit_focus, cancel_focus) = question_footer_focus_handles(
                (question_ctx.draft_store)(question_ctx.view),
                &draft_key,
            );
            let card_scope_focus_check = card_scope_focus.clone();
            let card_scope_focus_track = card_scope_focus;
            let scroll = scroll_state.scroll.clone();
            let last_revealed = Rc::clone(&scroll_state.last_revealed_focus);
            div()
                .w_full()
                .mt(px(space::S1U))
                .on_children_prepainted(move |children, window, cx| {
                    let Some(target_bounds) = children.first().copied() else {
                        return;
                    };
                    if !card_scope_focus_check.contains_focused(window, cx) {
                        return;
                    }
                    let Some(focused) = window.focused(cx) else {
                        return;
                    };
                    let viewport = scroll.bounds();
                    if viewport.size.height <= Pixels::ZERO {
                        return;
                    }
                    let max_y = scroll.max_offset().height.max(Pixels::ZERO);
                    let state = LastRevealedFocus {
                        focus: focused.clone(),
                        viewport_size: viewport.size,
                        target_size: target_bounds.size,
                        max_offset_y: max_y,
                    };
                    let mut last = last_revealed.borrow_mut();
                    if last.as_ref() == Some(&state) {
                        return;
                    }
                    *last = Some(state);
                    let edge = if submit_focus.as_ref() == Some(&focused)
                        || cancel_focus.as_ref() == Some(&focused)
                    {
                        RevealEdge::Bottom
                    } else {
                        RevealEdge::Top
                    };
                    let delta = reveal_delta_y(viewport, target_bounds, edge);
                    if delta != Pixels::ZERO {
                        let offset = scroll.offset();
                        let next_y = (offset.y + delta).clamp(-max_y, Pixels::ZERO);
                        if next_y != offset.y {
                            scroll.set_offset(point(offset.x, next_y));
                            window.request_animation_frame();
                        }
                    }
                })
                .child(
                    div()
                        .w_full()
                        .track_focus(&card_scope_focus_track)
                        .child(card),
                )
        } else {
            div().w_full().mt(px(space::S1U)).child(card)
        };
        row = row.child(q_wrap);
    }

    row
}

pub(crate) fn render_swarm_batches_panel<V: 'static>(
    props: SwarmPanelProps<'_>,
    palette: &'static ThemePalette,
    scroll_state: &SwarmPanelScrollState,
    callbacks: SwarmViewCallbacks,
    question_ctx: SwarmQuestionCardContext<'_, V>,
    cx: &mut Context<V>,
) -> Option<Stateful<Div>> {
    if props.batches.is_empty()
        && !props.unsupported_server
        && props.load_error.is_none()
        && props.action_notice.is_none()
    {
        scroll_state.clear_inactive();
        return None;
    }

    let narrow = props.workspace_width < 640.0;
    let selected_batch = props
        .selected_batch_id
        .and_then(|id| props.batches.iter().find(|b| b.batch_id == id))
        .or_else(|| props.batches.first());
    let mut active_question_keys = HashSet::new();
    if let Some(batch) = selected_batch {
        for slice in &batch.slices {
            for question in &slice.linked_questions {
                active_question_keys.insert(question_scope_key(
                    &question.meta.session_id,
                    &question.meta.request_id,
                ));
            }
        }
    }
    scroll_state.sync_active(
        selected_batch.map(|b| b.batch_id.as_str()),
        &active_question_keys,
        cx,
    );

    let mut panel_content = div()
        .w_full()
        .px(px(if narrow { space::S2U } else { space::S3U }))
        .py(px(space::S2U))
        .flex()
        .flex_col()
        .gap(px(space::S2U));

    if props.unsupported_server {
        panel_content = panel_content.child(render_notice_well(
            "이 서버에서는 묶음 작업 검토 및 실행 API를 지원하지 않아요.".to_string(),
            StatusTone::Needs,
            palette,
        ));
    }

    if let Some(err_msg) = props.load_error {
        panel_content = panel_content.child(render_notice_well(
            err_msg.to_string(),
            StatusTone::Failed,
            palette,
        ));
    }

    if let Some(notice) = props.action_notice {
        panel_content = panel_content.child(render_notice_well(
            notice.message.clone(),
            if notice.is_error {
                StatusTone::Failed
            } else {
                StatusTone::Done
            },
            palette,
        ));
    }

    if let Some(selected_batch) = selected_batch {
        if props.batches.len() > 1 {
            let mut switcher = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1U));
            for (idx, item) in props.batches.iter().enumerate() {
                let is_selected = props.selected_batch_id == Some(item.batch_id.as_str())
                    || (props.selected_batch_id.is_none() && idx == 0);
                let select_cb = Arc::clone(&callbacks.on_select_batch);
                let batch_id = item.batch_id.clone();
                let compact_id = compact_batch_id(&item.batch_id, narrow);
                switcher = switcher.child(render_action_button(
                    SharedString::from(format!("swarm-batch-tab-{idx}")),
                    format!("{} {} ({})", item.badge.glyph, compact_id, item.badge.label),
                    is_selected,
                    true,
                    palette,
                    Arc::new(move |window, cx| {
                        select_cb(batch_id.clone(), window, cx);
                    }),
                ));
            }
            panel_content = panel_content.child(switcher);
        }

        let header_gap = if narrow { space::S1U } else { space::S1_5U };
        let mut card = div()
            .id(SharedString::from(format!(
                "swarm-batch-card-{}",
                selected_batch.batch_id
            )))
            .w_full()
            .p(px(if narrow { space::S2U } else { space::S2_5U }))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S2U));

        let mut top_bar = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(header_gap));

        let mut heading_group = div()
            .flex_1()
            .min_w(px(dim::legacy::D160))
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(header_gap))
            .child(
                div()
                    .max_w_full()
                    .text_size(px(if narrow {
                        type_scale::legacy::T12
                    } else {
                        type_scale::legacy::T13
                    }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.text_primary))
                    .child(selected_batch.title),
            )
            .child(render_status_badge(selected_batch.badge, narrow, palette))
            .child(render_tone_pill(
                selected_batch.integration_label.to_string(),
                selected_batch.integration_tone,
                narrow,
                palette,
            ));

        if selected_batch.excluded_cancelled_count > 0 {
            heading_group = heading_group.child(render_tone_pill(
                format!("취소 제외 {}건", selected_batch.excluded_cancelled_count),
                StatusTone::Idle,
                narrow,
                palette,
            ));
        }

        top_bar = top_bar.child(heading_group).child(render_action_button(
            SharedString::from("swarm-batch-refresh"),
            if props.loading {
                "불러오는 중...".to_string()
            } else {
                "새로고침".to_string()
            },
            false,
            !props.loading,
            palette,
            Arc::clone(&callbacks.on_refresh),
        ));

        card = card.child(top_bar);

        if !selected_batch.batch_id.trim().is_empty() {
            card = card.child(
                div()
                    .w_full()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.text_tertiary))
                    .child(format!("묶음 ID: {}", selected_batch.batch_id)),
            );
        }

        if selected_batch.unknown_count > 0 {
            card = card.child(render_notice_well(
                format!(
                    "제출 여부가 확정되지 않은 작업이 {}건 있어요. 서버가 부재를 확인하기 전까지 재전송하지 않아요.",
                    selected_batch.unknown_count
                ),
                StatusTone::Needs,
                palette,
            ));
        }

        if let Some(reason) = selected_batch.completion_withheld_reason.as_deref() {
            card = card.child(render_notice_well(
                format!("통합 보류 · {reason}"),
                StatusTone::Refusal,
                palette,
            ));
        }

        if let Some(notice) = (question_ctx.draft_store)(question_ctx.view)
            .status_notice
            .as_deref()
        {
            card = card.child(
                render_notice_well(notice.to_string(), StatusTone::Done, palette)
                    .id("session-question-status-swarm"),
            );
        }

        let mut list = div().w_full().flex().flex_col().gap(px(space::S1_5U));

        let row_ctx = SliceRowContext {
            batch: selected_batch,
            can_mutate: props.can_mutate,
            narrow,
            palette,
            callbacks: &callbacks,
            question_ctx: &question_ctx,
            scroll_state,
        };
        for (idx, slice) in selected_batch.slices.iter().enumerate() {
            list = list.child(render_slice_row(slice, idx, &row_ctx, cx));
        }
        card = card.child(list);

        if selected_batch.unlinked_open_project_questions > 0 {
            let open_inbox = Arc::clone(&callbacks.on_open_inbox);
            card = card.child(
                div()
                    .w_full()
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(dim::legacy::D160))
                            .max_w_full()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.text_secondary))
                            .child(format!(
                                "작업 연결 근거가 없는 열린 질문 {}건은 확인함에서 처리할 수 있어요.",
                                selected_batch.unlinked_open_project_questions
                            )),
                    )
                    .child(render_action_button(
                        SharedString::from("swarm-open-inbox-questions"),
                        "확인함에서 보기".to_string(),
                        false,
                        true,
                        palette,
                        open_inbox,
                    )),
            );
        }

        for (index, warning) in selected_batch.warnings.iter().enumerate() {
            card = card.child(render_notice_well(
                warning.message.clone(),
                StatusTone::Needs,
                palette,
            ));
            if let Some((target, label)) = warning.unblock.clone().zip(unblock_label(
                warning.unblock.as_deref(),
                NaraDisplayLang::Ko,
            )) {
                let unblock = Arc::clone(&callbacks.on_unblock);
                card = card.child(render_action_button(
                    SharedString::from(format!("swarm-batch-unblock-{index}")),
                    label.to_string(),
                    false,
                    true,
                    palette,
                    Arc::new(move |window, cx| unblock(target.clone(), window, cx)),
                ));
            }
        }

        if selected_batch.is_proposed {
            let approve_cb = Arc::clone(&callbacks.on_decide);
            let approve_batch = selected_batch.batch_id.clone();
            let approve_sha = selected_batch.plan_sha.clone();
            let reject_cb = Arc::clone(&callbacks.on_decide);
            let reject_batch = selected_batch.batch_id.clone();
            let reject_sha = selected_batch.plan_sha.clone();

            let mut proposed_actions = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U))
                .child(render_action_button(
                    SharedString::from("swarm-batch-approve"),
                    "승인하고 실행".to_string(),
                    true,
                    selected_batch.can_approve,
                    palette,
                    Arc::new(move |window, cx| {
                        approve_cb(
                            approve_batch.clone(),
                            approve_sha.clone(),
                            SwarmBatchDecisionAction::Approve,
                            window,
                            cx,
                        );
                    }),
                ))
                .child(render_action_button(
                    SharedString::from("swarm-batch-reject"),
                    "거절".to_string(),
                    false,
                    selected_batch.can_reject,
                    palette,
                    Arc::new(move |window, cx| {
                        reject_cb(
                            reject_batch.clone(),
                            reject_sha.clone(),
                            SwarmBatchDecisionAction::Reject,
                            window,
                            cx,
                        );
                    }),
                ));
            if let Some(revise_cb) = callbacks.on_revise.as_ref().map(Arc::clone) {
                let revise_batch = selected_batch.batch_id.clone();
                proposed_actions = proposed_actions.child(render_action_button(
                    SharedString::from("swarm-batch-revise"),
                    "계획 수정".to_string(),
                    false,
                    props.can_mutate,
                    palette,
                    Arc::new(move |window, cx| {
                        revise_cb(revise_batch.clone(), window, cx);
                    }),
                ));
            }
            card = card.child(proposed_actions);
        } else if !selected_batch.selected_retry_refs.is_empty()
            || !selected_batch.bulk_retry_refs.is_empty()
        {
            let mut retry_bar = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U));

            if !selected_batch.selected_retry_refs.is_empty() {
                let retry_cb = Arc::clone(&callbacks.on_retry_selected);
                let retry_batch = selected_batch.batch_id.clone();
                let refs = selected_batch.selected_retry_refs.clone();
                let count = refs.len();
                retry_bar = retry_bar.child(render_action_button(
                    SharedString::from("swarm-batch-retry-selected"),
                    format!("선택한 {count}개 재시도"),
                    true,
                    props.can_mutate,
                    palette,
                    Arc::new(move |window, cx| {
                        retry_cb(retry_batch.clone(), refs.clone(), window, cx);
                    }),
                ));
            }

            if !selected_batch.bulk_retry_refs.is_empty() {
                let retry_cb = Arc::clone(&callbacks.on_retry_selected);
                let retry_batch = selected_batch.batch_id.clone();
                let refs = selected_batch.bulk_retry_refs.clone();
                let count = refs.len();
                retry_bar = retry_bar.child(render_action_button(
                    SharedString::from("swarm-batch-retry-failed"),
                    format!("실패한 {count}개 모두 재시도"),
                    selected_batch.selected_retry_refs.is_empty(),
                    props.can_mutate,
                    palette,
                    Arc::new(move |window, cx| {
                        retry_cb(retry_batch.clone(), refs.clone(), window, cx);
                    }),
                ));
            }

            card = card.child(retry_bar);
        }

        panel_content = panel_content.child(card);
    }

    let panel_focus_reset = scroll_state.panel_focus.clone();
    let last_revealed_reset = Rc::clone(&scroll_state.last_revealed_focus);
    Some(
        div()
            .on_children_prepainted(move |_, window, cx| {
                let mut last = last_revealed_reset.borrow_mut();
                if !panel_focus_reset.contains_focused(window, cx)
                    || last
                        .as_ref()
                        .is_some_and(|prev| !prev.focus.is_focused(window))
                {
                    *last = None;
                }
            })
            .id("swarm-batches-panel")
            .block()
            .w_full()
            .min_h_0()
            .flex_shrink_0()
            .max_h(relative(spacing::THREAD_ACTIONS_FRACTION))
            .overflow_y_scroll()
            .track_scroll(&scroll_state.scroll)
            .track_focus(&scroll_state.panel_focus)
            .child(panel_content),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};
    use std::sync::Mutex;

    use desk_protocol::{
        InboxItemStatus, RuntimeResponse, SessionRequestRespondReceipt, UserQuestionOption,
        UserQuestionPrompt,
    };
    use gpui::ElementId;

    use super::*;
    use crate::session_question_card::{
        QuestionCardOrigin, SessionQuestionMeta, SessionQuestionRespondError,
        session_question_cancel_id, session_question_card_id, session_question_custom_input_id,
        session_question_custom_toggle_id, session_question_error_id, session_question_option_id,
        session_question_submit_id,
    };

    fn sample_meta(
        inbox_id: &str,
        session_id: &str,
        request_id: &str,
        item_id: &str,
    ) -> SessionQuestionMeta {
        SessionQuestionMeta {
            inbox_id: inbox_id.to_string(),
            session_id: session_id.to_string(),
            request_id: request_id.to_string(),
            item_id: item_id.to_string(),
            title: "설정 변경".to_string(),
            body: "기존 설정을 유지할까요?".to_string(),
            questions: vec![UserQuestionPrompt {
                id: "config_mode".to_string(),
                header: Some("설정".to_string()),
                question: "기존 설정을 유지할까요?".to_string(),
                options: vec![
                    UserQuestionOption {
                        id: "keep".to_string(),
                        label: "유지".to_string(),
                        description: None,
                    },
                    UserQuestionOption {
                        id: "change".to_string(),
                        label: "변경".to_string(),
                        description: None,
                    },
                ],
                multi_select: false,
                allow_free_text: true,
            }],
        }
    }

    #[test]
    fn swarm_question_element_ids_use_swarm_surface_and_request_id() {
        assert_eq!(SWARM_QUESTION_SURFACE, "swarm");
        assert_eq!(
            session_question_card_id(SWARM_QUESTION_SURFACE, "req-cfg-1"),
            ElementId::Name("session-question-card-swarm-req-cfg-1".into())
        );
        assert_eq!(
            session_question_option_id(SWARM_QUESTION_SURFACE, "req-cfg-1", "config_mode", "keep"),
            ElementId::Name("session-question-opt-swarm-req-cfg-1-config_mode-keep".into())
        );
        assert_eq!(
            session_question_custom_toggle_id(SWARM_QUESTION_SURFACE, "req-cfg-1", "config_mode"),
            ElementId::Name("session-question-custom-toggle-swarm-req-cfg-1-config_mode".into())
        );
        assert_eq!(
            session_question_custom_input_id(SWARM_QUESTION_SURFACE, "req-cfg-1", "config_mode"),
            ElementId::Name("session-question-custom-input-swarm-req-cfg-1-config_mode".into())
        );
        assert_eq!(
            session_question_submit_id(SWARM_QUESTION_SURFACE, "req-cfg-1"),
            ElementId::Name("session-question-submit-swarm-req-cfg-1".into())
        );
        assert_eq!(
            session_question_cancel_id(SWARM_QUESTION_SURFACE, "req-cfg-1"),
            ElementId::Name("session-question-cancel-swarm-req-cfg-1".into())
        );
        assert_eq!(
            session_question_error_id(SWARM_QUESTION_SURFACE, "req-cfg-1"),
            ElementId::Name("session-question-error-swarm-req-cfg-1".into())
        );
        assert_ne!(
            session_question_card_id(SWARM_QUESTION_SURFACE, "req-cfg-1"),
            session_question_card_id(SWARM_QUESTION_SURFACE, "req-cfg-2")
        );
    }

    #[test]
    fn swarm_decision_prompt_element_ids_distinguish_choice_and_text_action_keys() {
        let choice_key = r#"["decide",null,null,null,"dec-cfg",null]"#;
        let text_key = r#"["decide",null,null,null,"dec-cfg",["decision","answer","--worktree","/tmp/w","--run","run-cfg","--id","dec-cfg","--text-stdin"],"text"]"#;
        assert_ne!(
            session_question_card_id(SWARM_QUESTION_SURFACE, choice_key),
            session_question_card_id(SWARM_QUESTION_SURFACE, text_key)
        );
        assert_ne!(
            session_question_option_id(SWARM_QUESTION_SURFACE, choice_key, "decision", "choice-0"),
            session_question_option_id(SWARM_QUESTION_SURFACE, choice_key, "decision", "choice-1")
        );
        assert_ne!(
            session_question_custom_toggle_id(SWARM_QUESTION_SURFACE, text_key, "decision"),
            session_question_custom_input_id(SWARM_QUESTION_SURFACE, text_key, "decision")
        );
    }

    #[test]
    fn swarm_question_activation_enforces_readonly_session_match_single_flight_and_retry() {
        let q1 = sample_meta("inb-1", "sess-cfg", "req-cfg-1", "item-cfg-1");
        let q2 = sample_meta("inb-2", "sess-cfg", "req-cfg-2", "item-cfg-2");
        let shared = Arc::new(Mutex::new(HashSet::new()));
        let mut swarm_store = SessionQuestionDraftStore::with_shared_in_flight(shared.clone());
        let mut inbox_store = SessionQuestionDraftStore::with_shared_in_flight(shared);
        type DispatchedResponses = Arc<Mutex<Vec<(String, String, String, RuntimeResponse)>>>;
        let dispatched: DispatchedResponses = Arc::new(Mutex::new(Vec::new()));
        let dispatched_cb = Arc::clone(&dispatched);
        let on_respond: SessionQuestionRespondHandler =
            Arc::new(move |inbox_id, sid, req_id, response| {
                dispatched_cb
                    .lock()
                    .expect("dispatched")
                    .push((inbox_id, sid, req_id, response));
                Ok(())
            });

        let k1 = q1.draft_key();
        let k2 = q2.draft_key();
        swarm_store.toggle_option(&k1, &q1.questions[0], "keep");

        assert!(
            swarm_store
                .begin_submit(&q1, Some(&q1.session_id), None, true)
                .is_err()
        );
        assert!(
            swarm_store
                .begin_cancel(&q1, Some(&q1.session_id), None, true)
                .is_err()
        );
        assert!(
            swarm_store
                .begin_submit(&q1, Some("sess-wrong"), None, false)
                .is_err()
        );
        assert!(dispatched.lock().expect("dispatched").is_empty());

        let payload1 = swarm_store
            .begin_submit(&q1, Some(&q1.session_id), None, false)
            .expect("submit keep");
        assert_eq!(
            payload1,
            RuntimeResponse::Answer {
                answers: BTreeMap::from([("config_mode".to_string(), vec!["keep".to_string()])]),
            }
        );
        on_respond(
            q1.inbox_id.clone(),
            q1.session_id.clone(),
            q1.request_id.clone(),
            payload1,
        )
        .expect("dispatch keep");

        assert!(swarm_store.is_in_flight(&q1.session_id, &q1.request_id));
        assert!(inbox_store.is_in_flight(&q1.session_id, &q1.request_id));
        assert!(
            swarm_store
                .begin_submit(&q1, Some(&q1.session_id), None, false)
                .is_err()
        );
        assert!(
            inbox_store
                .begin_cancel(&q1, Some(&q1.session_id), None, false)
                .is_err()
        );

        swarm_store.toggle_custom(&k2, &q2.questions[0]);
        swarm_store.set_custom_text(
            &k2,
            &q2.questions[0],
            "직접 답변 첫 줄\n둘째 줄".to_string(),
        );
        let payload2 = swarm_store
            .begin_submit(&q2, Some(&q2.session_id), None, false)
            .expect("submit second request independently");
        assert_eq!(
            payload2,
            RuntimeResponse::Answer {
                answers: BTreeMap::from([(
                    "config_mode".to_string(),
                    vec!["직접 답변 첫 줄\n둘째 줄".to_string()],
                )]),
            }
        );

        swarm_store.finish_respond(
            &q2.session_id,
            &q2.request_id,
            &Err(SessionQuestionRespondError::plain("temporary error")),
        );
        assert!(!swarm_store.is_in_flight(&q2.session_id, &q2.request_id));
        assert!(swarm_store.draft_for(&k2).is_some());

        swarm_store.toggle_option(&k2, &q2.questions[0], "change");
        let retry_payload2 = swarm_store
            .begin_submit(&q2, Some(&q2.session_id), None, false)
            .expect("retry change");
        assert_eq!(
            retry_payload2,
            RuntimeResponse::Answer {
                answers: BTreeMap::from([("config_mode".to_string(), vec!["change".to_string()])]),
            }
        );
        swarm_store.abort_in_flight(
            &q2.session_id,
            &q2.request_id,
            "연결 상태가 변경되었습니다.".to_string(),
        );
        assert!(!swarm_store.is_in_flight(&q2.session_id, &q2.request_id));
        assert!(!inbox_store.is_in_flight(&q2.session_id, &q2.request_id));

        let cancel_payload2 = swarm_store
            .begin_cancel(&q2, Some(&q2.session_id), None, false)
            .expect("cancel q2");
        assert_eq!(cancel_payload2, RuntimeResponse::Cancel);
        swarm_store.finish_respond(
            &q2.session_id,
            &q2.request_id,
            &Ok(SessionRequestRespondReceipt {
                ok: true,
                status: InboxItemStatus::Dismissed,
                seq: 2,
                session_id: q2.session_id.clone(),
                request_id: q2.request_id.clone(),
                idempotent_replay: false,
                settled_inbox_count: 1,
                runtime_resumed: false,
            }),
        );
        assert!(swarm_store.draft_for(&k2).is_none());

        swarm_store.finish_respond(
            &q1.session_id,
            &q1.request_id,
            &Ok(SessionRequestRespondReceipt {
                ok: true,
                status: InboxItemStatus::Resolved,
                seq: 1,
                session_id: q1.session_id.clone(),
                request_id: q1.request_id.clone(),
                idempotent_replay: false,
                settled_inbox_count: 1,
                runtime_resumed: true,
            }),
        );
        assert!(swarm_store.draft_for(&k1).is_none());
        assert!(swarm_store.status_notice.is_some());
        assert_eq!(dispatched.lock().expect("dispatched").len(), 1);
    }

    #[test]
    fn rejected_stale_swarm_respond_rolls_back_shared_in_flight_and_keeps_draft() {
        let q = sample_meta("inb-stale", "sess-cfg", "req-stale", "item-stale");
        let shared = Arc::new(Mutex::new(HashSet::new()));
        let mut swarm_store = SessionQuestionDraftStore::with_shared_in_flight(shared.clone());
        let inbox_store = SessionQuestionDraftStore::with_shared_in_flight(shared);
        let on_respond: SessionQuestionRespondHandler = Arc::new(|_, _, _, _| {
            Err(
                "서버 연결 근거가 사라졌거나 질문이 이미 종료되어 응답을 보낼 수 없습니다."
                    .to_string(),
            )
        });

        let key = q.draft_key();
        swarm_store.toggle_option(&key, &q.questions[0], "keep");
        let expected_draft = swarm_store
            .draft_for(&key)
            .cloned()
            .expect("draft before submit");
        let payload = swarm_store
            .begin_submit(&q, Some(&q.session_id), None, false)
            .expect("begin submit");
        assert!(swarm_store.is_in_flight(&q.session_id, &q.request_id));
        assert!(inbox_store.is_in_flight(&q.session_id, &q.request_id));

        let err = on_respond(
            q.inbox_id.clone(),
            q.session_id.clone(),
            q.request_id.clone(),
            payload,
        )
        .expect_err("stale dispatch must reject");
        swarm_store.abort_in_flight(&q.session_id, &q.request_id, err.clone());

        assert!(!swarm_store.is_in_flight(&q.session_id, &q.request_id));
        assert!(!inbox_store.is_in_flight(&q.session_id, &q.request_id));
        assert_eq!(
            swarm_store.inline_error(&q.session_id, &q.request_id),
            Some(err.as_str())
        );
        let draft = swarm_store.draft_for(&key).expect("draft retained");
        assert_eq!(draft, &expected_draft);
        let entry = draft
            .per_question
            .get(&q.questions[0].id)
            .expect("config_mode draft retained");
        assert_eq!(entry.selected_option_ids, vec!["keep".to_string()]);
        assert!(!entry.custom_open);
        assert!(entry.custom_text.is_empty());
    }

    #[test]
    fn swarm_decision_linked_question_submit_uses_real_af_keys_and_forged_session_stays_blocked() {
        use crate::swarm_batches::LinkedSliceQuestion;

        let long_choice_key = format!(
            r#"["decide",null,null,null,"dec-cfg",["decision","answer","--worktree","/tmp/{}","--run","run-cfg","--id","dec-cfg"]]"#,
            "w".repeat(260)
        );
        assert!(long_choice_key.len() > 256);

        let long_text_key = format!(
            r#"["decide",null,null,null,"dec-cfg",["decision","answer","--worktree","/tmp/{}","--run","run-cfg","--id","dec-cfg","--text-stdin"],"text"]"#,
            "t".repeat(260)
        );
        assert!(long_text_key.len() > 256);

        let choice_q = LinkedSliceQuestion {
            meta: SessionQuestionMeta {
                inbox_id: "af:decision:proj-1:run-cfg:dec-cfg".to_string(),
                session_id: "run-cfg".to_string(),
                request_id: long_choice_key.clone(),
                item_id: long_choice_key.clone(),
                title: "설정 변경".to_string(),
                body: "기존 설정을 유지할까요?".to_string(),
                questions: vec![UserQuestionPrompt {
                    id: "decision".to_string(),
                    header: None,
                    question: "기존 설정을 유지할까요?".to_string(),
                    options: vec![
                        UserQuestionOption {
                            id: "choice-0".to_string(),
                            label: "유지".to_string(),
                            description: None,
                        },
                        UserQuestionOption {
                            id: "choice-1".to_string(),
                            label: "변경".to_string(),
                            description: None,
                        },
                    ],
                    multi_select: false,
                    allow_free_text: false,
                }],
            },
        };

        let text_q = LinkedSliceQuestion {
            meta: SessionQuestionMeta {
                inbox_id: "af:decision:proj-1:run-cfg:dec-cfg-text".to_string(),
                session_id: "run-cfg".to_string(),
                request_id: long_text_key.clone(),
                item_id: long_text_key.clone(),
                title: "직접 답변".to_string(),
                body: "원하는 설정 값을 입력하세요.".to_string(),
                questions: vec![UserQuestionPrompt {
                    id: "decision".to_string(),
                    header: None,
                    question: "원하는 설정 값을 입력하세요.".to_string(),
                    options: vec![],
                    multi_select: false,
                    allow_free_text: true,
                }],
            },
        };

        let shared = Arc::new(Mutex::new(HashSet::new()));
        let mut swarm_store = SessionQuestionDraftStore::with_shared_in_flight(shared.clone());
        let mut inbox_store = SessionQuestionDraftStore::with_shared_in_flight(shared);
        type DispatchedResponses = Arc<Mutex<Vec<(String, String, String, RuntimeResponse)>>>;
        let dispatched: DispatchedResponses = Arc::new(Mutex::new(Vec::new()));
        let dispatched_cb = Arc::clone(&dispatched);
        let on_respond: SessionQuestionRespondHandler =
            Arc::new(move |inbox_id, sid, req_id, response| {
                dispatched_cb
                    .lock()
                    .expect("dispatched")
                    .push((inbox_id, sid, req_id, response));
                Ok(())
            });

        let choice_key = choice_q.meta.draft_key();
        swarm_store.toggle_option(&choice_key, &choice_q.meta.questions[0], "choice-0");
        let run_cfg_origin = QuestionCardOrigin::SwarmDecision {
            expected_run_id: Some("run-cfg".to_string()),
            transcript_item: None,
        };
        let run_other_origin = QuestionCardOrigin::SwarmDecision {
            expected_run_id: Some("run-other".to_string()),
            transcript_item: None,
        };
        let empty_run_origin = QuestionCardOrigin::SwarmDecision {
            expected_run_id: Some(String::new()),
            transcript_item: None,
        };

        assert!(
            inbox_store
                .begin_submit(&choice_q.meta, Some("run-cfg"), None, false)
                .is_err()
        );
        assert!(
            inbox_store
                .begin_cancel(&choice_q.meta, Some("run-cfg"), None, false)
                .is_err()
        );
        assert!(
            swarm_store
                .begin_submit_for_origin(&choice_q.meta, &run_other_origin, false)
                .is_err()
        );
        assert!(
            swarm_store
                .begin_submit_for_origin(&choice_q.meta, &empty_run_origin, false)
                .is_err()
        );
        assert!(
            swarm_store
                .begin_submit_for_origin(&choice_q.meta, &run_cfg_origin, true)
                .is_err()
        );

        let choice_payload = swarm_store
            .begin_submit_for_origin(&choice_q.meta, &run_cfg_origin, false)
            .expect("swarm decision choice submit");
        assert_eq!(
            choice_payload,
            RuntimeResponse::Answer {
                answers: BTreeMap::from([("decision".to_string(), vec!["choice-0".to_string()])]),
            }
        );
        assert!(swarm_store.is_in_flight("run-cfg", &long_choice_key));
        assert!(inbox_store.is_in_flight("run-cfg", &long_choice_key));
        assert!(
            swarm_store
                .begin_submit_for_origin(&choice_q.meta, &run_cfg_origin, false)
                .is_err()
        );

        on_respond(
            choice_q.meta.inbox_id.clone(),
            choice_q.meta.session_id.clone(),
            choice_q.meta.request_id.clone(),
            choice_payload,
        )
        .expect("dispatch choice");

        swarm_store.abort_in_flight(
            "run-cfg",
            &long_choice_key,
            "다시 시도해 주세요.".to_string(),
        );
        assert!(!swarm_store.is_in_flight("run-cfg", &long_choice_key));
        assert!(!inbox_store.is_in_flight("run-cfg", &long_choice_key));
        assert!(swarm_store.draft_for(&choice_key).is_some());

        let text_key = text_q.meta.draft_key();
        swarm_store.set_custom_text(
            &text_key,
            &text_q.meta.questions[0],
            "직접 설정 값\n둘째 줄".to_string(),
        );
        let text_payload = swarm_store
            .begin_submit_for_origin(&text_q.meta, &run_cfg_origin, false)
            .expect("swarm decision text submit");
        assert_eq!(
            text_payload,
            RuntimeResponse::Answer {
                answers: BTreeMap::from([(
                    "decision".to_string(),
                    vec!["직접 설정 값\n둘째 줄".to_string()],
                )]),
            }
        );
        on_respond(
            text_q.meta.inbox_id.clone(),
            text_q.meta.session_id.clone(),
            text_q.meta.request_id.clone(),
            text_payload,
        )
        .expect("dispatch text");

        let sent = dispatched.lock().expect("dispatched");
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].0, "af:decision:proj-1:run-cfg:dec-cfg");
        assert_eq!(sent[0].1, "run-cfg");
        assert_eq!(sent[0].2, long_choice_key);
        assert_eq!(sent[1].0, "af:decision:proj-1:run-cfg:dec-cfg-text");
        assert_eq!(sent[1].1, "run-cfg");
        assert_eq!(sent[1].2, long_text_key);
    }
}
