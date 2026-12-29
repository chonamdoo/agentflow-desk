use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use desk_protocol::bot_pages::{HTML_PREVIEW_SCHEMA, HtmlPreviewNode, HtmlResultPreview};
use desk_protocol::{
    ArtifactHtmlPreviewResponse, SessionArtifactRecord, is_attributed_html_turn_artifact,
};
use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, px,
    rgb, rgba,
};

use crate::theme::{
    MONO_FONT_FAMILY, ThemePalette, border, radius, space, stored_page_layout, type_scale,
};
use crate::thread_pane::{ThreadItemView, ThreadRoleKind};
use crate::ui_components::render_secondary_button;

pub(crate) type HtmlCardActionHandler = Box<dyn Fn(&mut Window, &mut App) + 'static>;
pub(crate) type SessionHtmlPreviewRequestHandler =
    Arc<dyn Fn(Vec<SessionHtmlPreviewRequest>) + Send + Sync>;

pub(crate) struct HtmlResultCardActions {
    pub(crate) on_show_preview: HtmlCardActionHandler,
    pub(crate) on_show_raw: HtmlCardActionHandler,
    pub(crate) on_toggle_expand: HtmlCardActionHandler,
    pub(crate) button_focuses: Option<[gpui::FocusHandle; 3]>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum HtmlResultCardIds {
    BotPages,
    SessionArtifact(usize),
}

impl HtmlResultCardIds {
    fn card_id(self, expanded: bool) -> ElementId {
        match self {
            Self::BotPages => {
                if expanded {
                    ElementId::from("html-result-card-expanded")
                } else {
                    ElementId::from("html-result-card")
                }
            }
            Self::SessionArtifact(slot) => ElementId::from((
                if expanded {
                    "session-html-result-card-expanded"
                } else {
                    "session-html-result-card"
                },
                slot,
            )),
        }
    }

    fn mode_preview_id(self, expanded: bool) -> ElementId {
        match self {
            Self::BotPages => {
                if expanded {
                    ElementId::from("html-result-expanded-preview")
                } else {
                    ElementId::from("html-result-mode-preview")
                }
            }
            Self::SessionArtifact(slot) => ElementId::from((
                if expanded {
                    "session-html-result-expanded-preview"
                } else {
                    "session-html-result-mode-preview"
                },
                slot,
            )),
        }
    }

    fn mode_raw_id(self, expanded: bool) -> ElementId {
        match self {
            Self::BotPages => {
                if expanded {
                    ElementId::from("html-result-expanded-raw")
                } else {
                    ElementId::from("html-result-mode-raw")
                }
            }
            Self::SessionArtifact(slot) => ElementId::from((
                if expanded {
                    "session-html-result-expanded-raw"
                } else {
                    "session-html-result-mode-raw"
                },
                slot,
            )),
        }
    }

    fn zoom_id(self, expanded: bool) -> ElementId {
        match self {
            Self::BotPages => {
                if expanded {
                    ElementId::from("html-result-expanded-close")
                } else {
                    ElementId::from("html-result-expand-btn")
                }
            }
            Self::SessionArtifact(slot) => ElementId::from((
                if expanded {
                    "session-html-result-expanded-close"
                } else {
                    "session-html-result-expand-btn"
                },
                slot,
            )),
        }
    }

    fn raw_scroll_id(self) -> ElementId {
        match self {
            Self::BotPages => ElementId::from("html-result-raw"),
            Self::SessionArtifact(slot) => ElementId::from(("session-html-result-raw", slot)),
        }
    }

    fn table_scroll_id(self, idx: usize) -> ElementId {
        match self {
            Self::BotPages => ElementId::from(("html-result-table-scroll", idx)),
            Self::SessionArtifact(slot) => {
                let salt = slot.wrapping_mul(1024).wrapping_add(idx);
                ElementId::from(("session-html-result-table-scroll", salt))
            }
        }
    }

    fn overlay_id(self) -> ElementId {
        match self {
            Self::BotPages => ElementId::from("html-result-expanded-overlay"),
            Self::SessionArtifact(slot) => {
                ElementId::from(("session-html-result-expanded-overlay", slot))
            }
        }
    }

    fn overlay_scroll_id(self) -> ElementId {
        match self {
            Self::BotPages => ElementId::from("html-result-expanded-scroll"),
            Self::SessionArtifact(slot) => {
                ElementId::from(("session-html-result-expanded-scroll", slot))
            }
        }
    }
}

pub(crate) fn html_card_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    p: &ThemePalette,
) -> Stateful<Div> {
    render_secondary_button(id, label, p)
        .focusable()
        .tab_stop(true)
        .focus(|s| s.border_color(rgb(p.running)))
}

pub(crate) fn render_html_result_card(
    ids: HtmlResultCardIds,
    title: &str,
    raw_source: &str,
    html_preview: Option<&HtmlResultPreview>,
    show_raw: bool,
    expanded: bool,
    p: &ThemePalette,
    actions: HtmlResultCardActions,
) -> Stateful<Div> {
    let label = if title.trim().is_empty() {
        "HTML 결과"
    } else {
        title
    };
    let mut preview_btn = html_card_button(ids.mode_preview_id(expanded), "미리 보기", p);
    if !show_raw {
        preview_btn = preview_btn.bg(p.selected_surface()).text_color(rgb(p.fg));
    }
    if let Some(focuses) = &actions.button_focuses {
        preview_btn = preview_btn.track_focus(&focuses[0]);
    }
    let on_show_preview = actions.on_show_preview;
    preview_btn = preview_btn.on_click(move |_, window, cx| on_show_preview(window, cx));

    let mut raw_btn = html_card_button(ids.mode_raw_id(expanded), "원문", p);
    if show_raw {
        raw_btn = raw_btn.bg(p.selected_surface()).text_color(rgb(p.fg));
    }
    if let Some(focuses) = &actions.button_focuses {
        raw_btn = raw_btn.track_focus(&focuses[1]);
    }
    let on_show_raw = actions.on_show_raw;
    raw_btn = raw_btn.on_click(move |_, window, cx| on_show_raw(window, cx));

    let on_toggle_expand = actions.on_toggle_expand;
    let mut zoom_btn = html_card_button(
        ids.zoom_id(expanded),
        if expanded { "닫기" } else { "확대" },
        p,
    );
    if let Some(focuses) = &actions.button_focuses {
        zoom_btn = zoom_btn.track_focus(&focuses[2]);
    }
    zoom_btn = zoom_btn.on_click(move |_, window, cx| on_toggle_expand(window, cx));

    let header = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .px(px(space::S3U))
        .py(px(space::S2U))
        .border_b_1()
        .border_color(rgba(p.line))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(p.fg))
                .child(label.to_owned()),
        )
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(space::S1U))
                .child(preview_btn)
                .child(raw_btn)
                .child(zoom_btn),
        );
    let content = if show_raw {
        div()
            .id(ids.raw_scroll_id())
            .w_full()
            .max_h(px(if expanded {
                stored_page_layout::GRID_MIN - stored_page_layout::PREVIEW_FRAME_MIN
            } else {
                stored_page_layout::PREVIEW_FRAME_MIN + stored_page_layout::PREVIEW_FRAME_MIN
            }))
            .overflow_y_scroll()
            .p(px(space::S3_5U))
            .font_family(MONO_FONT_FAMILY)
            .text_size(px(type_scale::XS2))
            .text_color(rgb(p.fg))
            .child(raw_source.to_owned())
            .into_any_element()
    } else {
        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .p(px(space::S3_5U));
        let stripped = html_preview.map(|h| h.stripped_count).unwrap_or(0);
        let truncated = html_preview.is_some_and(|h| h.truncated);
        if stripped > 0 {
            body = body.child(
                div()
                    .rounded(px(radius::MD))
                    .bg(rgb(p.s2))
                    .border_1()
                    .border_color(rgba(p.line))
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(p.fg3))
                    .child(format!(
                        "보안상 허용되지 않은 요소 {stripped}개를 표시에서 제외했어요."
                    )),
            );
        }
        if truncated {
            body = body.child(
                div()
                    .rounded(px(radius::MD))
                    .bg(rgb(p.s2))
                    .border_1()
                    .border_color(rgba(p.line))
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(p.fg3))
                    .child("일부만 표시해요. 전체는 원문에서 확인하세요."),
            );
        }
        match html_preview.filter(|h| h.supported && !h.nodes.is_empty()) {
            Some(preview) => {
                for (idx, node) in preview.nodes.iter().enumerate() {
                    body = body.child(render_html_preview_node(ids, idx, node, p));
                }
            }
            None => {
                let reason = html_preview.and_then(|h| h.unsupported_reason.as_deref());
                let detail = match reason {
                    Some("html_too_large") => {
                        "파일 크기가 커서 안전한 미리 보기를 만들지 못했습니다. 원문에서 텍스트로 확인해 주세요."
                    }
                    Some("no_renderable_content") => {
                        "실행 요소나 지원되지 않는 태그를 제외하고 표시할 읽기 전용 내용이 없습니다."
                    }
                    _ => {
                        "서버가 허용한 읽기 전용 구조가 없어 미리 보기를 표시할 수 없습니다. 원문만 볼 수 있습니다."
                    }
                };
                body = body.child(
                    div()
                        .rounded(px(radius::MD))
                        .bg(rgb(p.s2))
                        .border_1()
                        .border_color(rgba(p.line))
                        .p(px(space::S3U))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(p.fg))
                                .child("지원하지 않는 HTML 결과입니다"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(p.fg3))
                                .child(detail),
                        ),
                );
            }
        }
        body.into_any_element()
    };
    div()
        .id(ids.card_id(expanded))
        .w_full()
        .min_w(px(space::S0_5U))
        .flex()
        .flex_col()
        .rounded(px(radius::LG))
        .bg(rgb(p.s1))
        .border_1()
        .border_color(rgba(p.line))
        .child(header)
        .child(content)
}

pub(crate) fn render_html_result_expanded_overlay(
    ids: HtmlResultCardIds,
    card: Stateful<Div>,
    p: &ThemePalette,
    focus_handle: Option<gpui::FocusHandle>,
    on_escape: HtmlCardActionHandler,
) -> Stateful<Div> {
    let mut overlay = div()
        .id(ids.overlay_id())
        .size_full()
        .flex()
        .flex_col()
        .bg(rgb(p.bg))
        .p(px(space::S4U))
        .occlude();
    let mouse_left_focus = focus_handle.clone();
    let mouse_right_focus = focus_handle.clone();
    if let Some(handle) = focus_handle {
        overlay = overlay.track_focus(&handle);
    }
    overlay
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            if let Some(handle) = mouse_left_focus.as_ref() {
                handle.focus(window);
            }
            cx.stop_propagation();
        })
        .on_mouse_down(gpui::MouseButton::Right, move |_, window, cx| {
            if let Some(handle) = mouse_right_focus.as_ref() {
                handle.focus(window);
            }
            cx.stop_propagation();
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                on_escape(window, cx);
            }
        })
        .child(
            div()
                .id(ids.overlay_scroll_id())
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(card),
        )
}

pub(crate) fn render_html_preview_node(
    ids: HtmlResultCardIds,
    idx: usize,
    node: &HtmlPreviewNode,
    p: &ThemePalette,
) -> AnyElement {
    match node {
        HtmlPreviewNode::Heading { level, text } => {
            let size = match level {
                1 => type_scale::H2,
                2 => type_scale::TITLE,
                _ => type_scale::UI,
            };
            div()
                .text_size(px(size))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(p.fg))
                .child(text.clone())
                .into_any_element()
        }
        HtmlPreviewNode::Paragraph { text } => div()
            .text_size(px(type_scale::UI))
            .text_color(rgb(p.fg2))
            .child(text.clone())
            .into_any_element(),
        HtmlPreviewNode::Quote { text } => div()
            .border_l(px(border::FOCUS))
            .border_color(rgba(p.line))
            .pl(px(space::S3U))
            .text_size(px(type_scale::UI))
            .text_color(rgb(p.fg2))
            .child(text.clone())
            .into_any_element(),
        HtmlPreviewNode::Code { text } => div()
            .rounded(px(radius::MD))
            .bg(rgb(p.s2))
            .border_1()
            .border_color(rgba(p.line))
            .p(px(space::S3U))
            .font_family(MONO_FONT_FAMILY)
            .text_size(px(type_scale::XS2))
            .text_color(rgb(p.fg))
            .child(text.clone())
            .into_any_element(),
        HtmlPreviewNode::List { ordered, items } => {
            let mut list = div()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .pl(px(space::S3U));
            for (item_idx, item) in items.iter().enumerate() {
                let marker = if *ordered {
                    format!("{}. ", item_idx + 1)
                } else {
                    "• ".to_owned()
                };
                list = list.child(
                    div()
                        .text_size(px(type_scale::UI))
                        .text_color(rgb(p.fg2))
                        .child(format!("{marker}{item}")),
                );
            }
            list.into_any_element()
        }
        HtmlPreviewNode::Table {
            caption,
            headers,
            rows,
        } => {
            let mut table = div().flex().flex_col().min_w(px(space::S0_5U));
            if let Some(cap) = caption {
                table = table.child(
                    div()
                        .px(px(space::S3U))
                        .py(px(space::S2U))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(p.fg3))
                        .child(cap.clone()),
                );
            }
            if !headers.is_empty() {
                table = table.child(
                    div()
                        .flex()
                        .bg(rgb(p.s2))
                        .border_b_1()
                        .border_color(rgba(p.line))
                        .children(headers.iter().map(|h| {
                            div()
                                .min_w(px(space::S9U))
                                .flex_1()
                                .px(px(space::S3U))
                                .py(px(space::S2U))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(p.fg3))
                                .child(h.clone())
                        })),
                );
            }
            for row in rows {
                table = table.child(
                    div()
                        .flex()
                        .border_b_1()
                        .border_color(rgba(p.line))
                        .children(row.iter().enumerate().map(|(col_idx, cell)| {
                            let mut cell_div = div()
                                .min_w(px(space::S9U))
                                .flex_1()
                                .px(px(space::S3U))
                                .py(px(space::S2U))
                                .text_size(px(type_scale::UI));
                            if col_idx == 0 && !headers.is_empty() {
                                cell_div = cell_div
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(p.fg));
                            } else {
                                cell_div = cell_div.text_color(rgb(p.fg2));
                            }
                            cell_div.child(cell.clone())
                        })),
                );
            }
            div()
                .id(ids.table_scroll_id(idx))
                .w_full()
                .min_w(px(space::S0_5U))
                .overflow_x_scroll()
                .rounded(px(radius::MD))
                .border_1()
                .border_color(rgba(p.line))
                .child(table)
                .into_any_element()
        }
        HtmlPreviewNode::Divider => div()
            .w_full()
            .h(px(border::HAIRLINE))
            .bg(rgba(p.line))
            .into_any_element(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExpandedOverlayKeyAction {
    Close,
    CycleFocus { reverse: bool },
    ActivateFocused,
    Block,
    Pass,
}

pub(crate) fn expanded_overlay_key_action(
    key: &str,
    shift: bool,
    platform: bool,
    control: bool,
) -> ExpandedOverlayKeyAction {
    if key == "escape" {
        return ExpandedOverlayKeyAction::Close;
    }
    if key == "tab" && !platform && !control {
        return ExpandedOverlayKeyAction::CycleFocus { reverse: shift };
    }
    if matches!(key, "enter" | "return" | "space") {
        return ExpandedOverlayKeyAction::ActivateFocused;
    }
    if matches!(key, "backspace" | "delete") {
        return ExpandedOverlayKeyAction::Block;
    }
    if platform || control {
        let lower = key.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "a" | "c"
                | "v"
                | "x"
                | "z"
                | "y"
                | "u"
                | "f"
                | "k"
                | "up"
                | "down"
                | "left"
                | "right"
                | "home"
                | "end"
        ) {
            return ExpandedOverlayKeyAction::Block;
        }
        return ExpandedOverlayKeyAction::Pass;
    }
    ExpandedOverlayKeyAction::Block
}

pub(crate) fn cycle_expanded_button_index(current: Option<usize>, reverse: bool) -> usize {
    match (current, reverse) {
        (Some(ix), false) => (ix + 1) % 3,
        (Some(ix), true) => (ix + 2) % 3,
        (None, false) => 0,
        (None, true) => 2,
    }
}

pub(crate) fn session_html_error_message(status: Option<u16>) -> &'static str {
    match status {
        Some(413) => "파일이 커서 미리 볼 수 없어요. 결과 탭에서 원문을 받으세요.",
        Some(410) => "자료가 만료되거나 철회되어 미리 보기를 닫았습니다.",
        Some(401 | 403) => "권한이 없어 HTML 결과를 볼 수 없습니다.",
        Some(409) => "결과 파일이 변경되어 미리 보기를 다시 불러와야 합니다.",
        Some(404) => "HTML 결과를 찾을 수 없거나 철회되었습니다.",
        Some(422) => "HTML 결과를 텍스트로 읽을 수 없습니다.",
        _ => "HTML 결과를 불러오지 못했어요.",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionHtmlScope {
    pub connection_scope: String,
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionHtmlPreviewRequest {
    pub epoch: u64,
    pub request_seq: u64,
    pub scope: SessionHtmlScope,
    pub artifact_id: String,
    pub item_id: String,
    pub thread_id: String,
    pub sha256: String,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionHtmlLoadState {
    Loading,
    Ready(ArtifactHtmlPreviewResponse),
    Failed { status: Option<u16> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionHtmlCardState {
    pub(crate) slot_id: usize,
    pub(crate) title: String,
    pub(crate) item_id: String,
    pub(crate) thread_id: String,
    pub(crate) sha256: String,
    pub(crate) size_bytes: i64,
    pub(crate) media_type: String,
    pub(crate) request_seq: u64,
    pub(crate) show_raw: bool,
    pub(crate) load_state: SessionHtmlLoadState,
}

#[derive(Debug, Default)]
pub(crate) struct SessionHtmlPreviewState {
    epoch: u64,
    next_request_seq: u64,
    next_slot_id: usize,
    last_artifact_list_seq: Option<u64>,
    scope: Option<SessionHtmlScope>,
    raw_artifacts: Vec<SessionArtifactRecord>,
    artifacts_by_item: HashMap<String, Vec<String>>,
    cards: HashMap<String, SessionHtmlCardState>,
    slot_ids: HashMap<String, usize>,
    expanded_artifact_id: Option<String>,
}

impl SessionHtmlPreviewState {
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    pub(crate) fn has_expanded(&self) -> bool {
        self.expanded_card().is_some()
    }

    #[cfg(test)]
    pub(crate) fn expanded_artifact_id(&self) -> Option<&str> {
        self.expanded_artifact_id.as_deref()
    }

    pub(crate) fn card_ids_for_item(&self, item_id: &str) -> &[String] {
        self.artifacts_by_item
            .get(item_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn card(&self, artifact_id: &str) -> Option<&SessionHtmlCardState> {
        self.cards.get(artifact_id)
    }

    pub(crate) fn expanded_card(&self) -> Option<(&str, &SessionHtmlCardState)> {
        let id = self.expanded_artifact_id.as_deref()?;
        let card = self.cards.get(id)?;
        matches!(card.load_state, SessionHtmlLoadState::Ready(_)).then_some((id, card))
    }

    pub(crate) fn wipe(&mut self) -> Vec<String> {
        let changed_items: Vec<String> = self.artifacts_by_item.keys().cloned().collect();
        self.epoch = self.epoch.wrapping_add(1);
        self.last_artifact_list_seq = None;
        self.scope = None;
        self.raw_artifacts.clear();
        self.artifacts_by_item.clear();
        self.cards.clear();
        self.slot_ids.clear();
        self.expanded_artifact_id = None;
        changed_items
    }

    pub(crate) fn wipe_if_connection_scope_changed(
        &mut self,
        next: Option<&str>,
    ) -> (bool, Vec<String>) {
        let Some(next_scope) = next else {
            let had_state = self.scope.is_some()
                || !self.raw_artifacts.is_empty()
                || !self.cards.is_empty()
                || self.expanded_artifact_id.is_some();
            let changed_items = self.wipe();
            return (had_state, changed_items);
        };
        let Some(current) = &self.scope else {
            return (false, Vec::new());
        };
        if current.connection_scope == next_scope {
            return (false, Vec::new());
        }
        (true, self.wipe())
    }

    pub(crate) fn wipe_if_session_changed(&mut self, next: Option<&str>) -> (bool, Vec<String>) {
        let Some(next_session) = next else {
            let had_state = self.scope.is_some()
                || !self.raw_artifacts.is_empty()
                || !self.cards.is_empty()
                || self.expanded_artifact_id.is_some();
            let changed_items = self.wipe();
            return (had_state, changed_items);
        };
        let Some(current) = &self.scope else {
            return (false, Vec::new());
        };
        if current.session_id == next_session {
            return (false, Vec::new());
        }
        (true, self.wipe())
    }

    pub(crate) fn apply_artifact_list(
        &mut self,
        connection_scope: &str,
        session_id: &str,
        expected_epoch: u64,
        list_seq: u64,
        result: Result<Vec<SessionArtifactRecord>, Option<u16>>,
        items: &[ThreadItemView],
        item_thread_ids: &HashMap<String, String>,
    ) -> (Vec<SessionHtmlPreviewRequest>, Vec<String>) {
        if self.epoch != expected_epoch {
            return (Vec::new(), Vec::new());
        }
        if self
            .last_artifact_list_seq
            .is_some_and(|prev| list_seq <= prev)
        {
            return (Vec::new(), Vec::new());
        }
        let target_scope = SessionHtmlScope {
            connection_scope: connection_scope.to_owned(),
            session_id: session_id.to_owned(),
        };
        if let Some(current) = &self.scope
            && current != &target_scope
        {
            return (Vec::new(), Vec::new());
        }
        let Ok(artifacts) = result else {
            let changed_items = self.wipe();
            return (Vec::new(), changed_items);
        };
        self.last_artifact_list_seq = Some(list_seq);
        self.scope = Some(target_scope);
        self.raw_artifacts = artifacts;
        self.reconcile(items, item_thread_ids)
    }

    pub(crate) fn reconcile(
        &mut self,
        items: &[ThreadItemView],
        item_thread_ids: &HashMap<String, String>,
    ) -> (Vec<SessionHtmlPreviewRequest>, Vec<String>) {
        let Some(scope) = self.scope.clone() else {
            let changed_items: Vec<String> = self.artifacts_by_item.keys().cloned().collect();
            self.artifacts_by_item.clear();
            self.cards.clear();
            self.expanded_artifact_id = None;
            return (Vec::new(), changed_items);
        };
        let prev_by_item = self.artifacts_by_item.clone();
        let assistant_ids: HashSet<&str> = items
            .iter()
            .filter(|item| item.role_kind == ThreadRoleKind::Assistant)
            .map(|item| item.id.as_str())
            .collect();

        let mut next_by_item: HashMap<String, Vec<String>> = HashMap::new();
        let mut kept_ids: HashSet<String> = HashSet::new();
        let mut requests = Vec::new();
        let mut changed_items: HashSet<String> = HashSet::new();
        let raw_artifacts = std::mem::take(&mut self.raw_artifacts);

        for artifact in &raw_artifacts {
            let Some(item_id) = artifact.item_id.as_deref() else {
                continue;
            };
            if !assistant_ids.contains(item_id) {
                continue;
            }
            let expected_thread = item_thread_ids.get(item_id).map(String::as_str);
            if !is_attributed_html_turn_artifact(artifact, &scope.session_id, expected_thread) {
                continue;
            }
            let Some(thread_id) = artifact.thread_id.as_deref() else {
                continue;
            };
            let Some(sha256) = artifact.sha256.as_deref() else {
                continue;
            };
            if !kept_ids.insert(artifact.id.clone()) {
                continue;
            }
            next_by_item
                .entry(item_id.to_owned())
                .or_default()
                .push(artifact.id.clone());

            let unchanged = self.cards.get(&artifact.id).is_some_and(|existing| {
                existing.item_id == item_id
                    && existing.thread_id == thread_id
                    && existing.sha256 == sha256
                    && existing.size_bytes == artifact.size_bytes
                    && existing.media_type == artifact.media_type
            });
            if unchanged {
                continue;
            }
            if let Some(prev) = self.cards.get(&artifact.id) {
                changed_items.insert(prev.item_id.clone());
            }
            changed_items.insert(item_id.to_owned());
            if self.expanded_artifact_id.as_deref() == Some(artifact.id.as_str()) {
                self.expanded_artifact_id = None;
            }
            let slot_id = self.allocate_slot_id(&artifact.id);
            let request_seq = self.allocate_request_seq();
            self.cards.insert(
                artifact.id.clone(),
                SessionHtmlCardState {
                    slot_id,
                    title: artifact.name.clone(),
                    item_id: item_id.to_owned(),
                    thread_id: thread_id.to_owned(),
                    sha256: sha256.to_owned(),
                    size_bytes: artifact.size_bytes,
                    media_type: artifact.media_type.clone(),
                    request_seq,
                    show_raw: false,
                    load_state: SessionHtmlLoadState::Loading,
                },
            );
            requests.push(SessionHtmlPreviewRequest {
                epoch: self.epoch,
                request_seq,
                scope: scope.clone(),
                artifact_id: artifact.id.clone(),
                item_id: item_id.to_owned(),
                thread_id: thread_id.to_owned(),
                sha256: sha256.to_owned(),
                size_bytes: artifact.size_bytes,
            });
        }

        self.raw_artifacts = raw_artifacts;
        for (id, card) in &self.cards {
            if !kept_ids.contains(id) {
                changed_items.insert(card.item_id.clone());
            }
        }
        self.cards.retain(|id, _| kept_ids.contains(id));
        if self
            .expanded_artifact_id
            .as_deref()
            .is_some_and(|id| !kept_ids.contains(id))
        {
            self.expanded_artifact_id = None;
        }
        for (item_id, prev_ids) in &prev_by_item {
            if next_by_item.get(item_id) != Some(prev_ids) {
                changed_items.insert(item_id.clone());
            }
        }
        for (item_id, next_ids) in &next_by_item {
            if prev_by_item.get(item_id) != Some(next_ids) {
                changed_items.insert(item_id.clone());
            }
        }
        self.artifacts_by_item = next_by_item;
        (requests, changed_items.into_iter().collect())
    }

    pub(crate) fn apply_preview_result(
        &mut self,
        request: &SessionHtmlPreviewRequest,
        result: Result<ArtifactHtmlPreviewResponse, Option<u16>>,
    ) -> Vec<String> {
        if self.epoch != request.epoch || self.scope.as_ref() != Some(&request.scope) {
            return Vec::new();
        }
        let matches_card = self.cards.get(&request.artifact_id).is_some_and(|card| {
            card.request_seq == request.request_seq
                && card.item_id == request.item_id
                && card.thread_id == request.thread_id
                && card.sha256 == request.sha256
                && card.size_bytes == request.size_bytes
        });
        if !matches_card {
            return Vec::new();
        }
        match result {
            Ok(response) => {
                let valid_identity = response.artifact_id == request.artifact_id
                    && response.session_id == request.scope.session_id
                    && response.item_id == request.item_id
                    && response.html_preview.schema == HTML_PREVIEW_SCHEMA
                    && !response.raw_source.contains('\0');
                if !valid_identity {
                    if let Some(card) = self.cards.get_mut(&request.artifact_id) {
                        card.load_state = SessionHtmlLoadState::Failed { status: None };
                    }
                    if self.expanded_artifact_id.as_deref() == Some(request.artifact_id.as_str()) {
                        self.expanded_artifact_id = None;
                    }
                    return vec![request.item_id.clone()];
                }
                if let Some(card) = self.cards.get_mut(&request.artifact_id) {
                    card.title = response.title.clone();
                    card.load_state = SessionHtmlLoadState::Ready(response);
                }
                vec![request.item_id.clone()]
            }
            Err(Some(401)) => self.wipe(),
            Err(status) => {
                if let Some(card) = self.cards.get_mut(&request.artifact_id) {
                    card.load_state = SessionHtmlLoadState::Failed { status };
                }
                if self.expanded_artifact_id.as_deref() == Some(request.artifact_id.as_str()) {
                    self.expanded_artifact_id = None;
                }
                vec![request.item_id.clone()]
            }
        }
    }

    pub(crate) fn retry_card(&mut self, artifact_id: &str) -> Option<SessionHtmlPreviewRequest> {
        let scope = self.scope.clone()?;
        let card = self.cards.get(artifact_id)?;
        if !matches!(card.load_state, SessionHtmlLoadState::Failed { .. }) {
            return None;
        }
        let item_id = card.item_id.clone();
        let thread_id = card.thread_id.clone();
        let sha256 = card.sha256.clone();
        let size_bytes = card.size_bytes;
        let request_seq = self.allocate_request_seq();
        if let Some(card) = self.cards.get_mut(artifact_id) {
            card.request_seq = request_seq;
            card.load_state = SessionHtmlLoadState::Loading;
        }
        if self.expanded_artifact_id.as_deref() == Some(artifact_id) {
            self.expanded_artifact_id = None;
        }
        Some(SessionHtmlPreviewRequest {
            epoch: self.epoch,
            request_seq,
            scope,
            artifact_id: artifact_id.to_owned(),
            item_id,
            thread_id,
            sha256,
            size_bytes,
        })
    }

    pub(crate) fn set_show_raw(&mut self, artifact_id: &str, show_raw: bool) -> bool {
        let Some(card) = self.cards.get_mut(artifact_id) else {
            return false;
        };
        if card.show_raw == show_raw {
            return false;
        }
        card.show_raw = show_raw;
        true
    }

    pub(crate) fn set_expanded(&mut self, artifact_id: &str, expanded: bool) -> bool {
        if expanded {
            let ready = self
                .cards
                .get(artifact_id)
                .is_some_and(|card| matches!(card.load_state, SessionHtmlLoadState::Ready(_)));
            if !ready || self.expanded_artifact_id.as_deref() == Some(artifact_id) {
                return false;
            }
            self.expanded_artifact_id = Some(artifact_id.to_owned());
            true
        } else if self.expanded_artifact_id.as_deref() == Some(artifact_id) {
            self.expanded_artifact_id = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn dismiss_expanded_on_escape(&mut self) -> bool {
        self.expanded_artifact_id.take().is_some()
    }

    fn allocate_request_seq(&mut self) -> u64 {
        self.next_request_seq = self.next_request_seq.wrapping_add(1);
        self.next_request_seq
    }

    fn allocate_slot_id(&mut self, artifact_id: &str) -> usize {
        if let Some(&existing) = self.slot_ids.get(artifact_id) {
            return existing;
        }
        let slot = self.next_slot_id;
        self.next_slot_id = self.next_slot_id.wrapping_add(1);
        self.slot_ids.insert(artifact_id.to_owned(), slot);
        slot
    }
}

pub(crate) fn render_session_html_status_note(
    slot_id: usize,
    message: &'static str,
    retry: Option<HtmlCardActionHandler>,
    p: &ThemePalette,
) -> Div {
    let mut row = div()
        .id(("session-html-status-note", slot_id))
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .rounded(px(radius::MD))
        .border_1()
        .border_color(rgba(p.line))
        .bg(rgb(p.s2))
        .px(px(space::S3U))
        .py(px(space::S2U))
        .text_size(px(type_scale::XS2))
        .text_color(rgb(p.fg3))
        .child(div().flex_1().min_w_0().child(message));
    if let Some(on_retry) = retry {
        row = row.child(
            html_card_button(("session-html-retry-btn", slot_id), "다시 시도", p)
                .on_click(move |_, window, cx| on_retry(window, cx)),
        );
    }
    div().w_full().min_w(px(space::S0_5U)).child(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{DARK_PALETTE, LIGHT_PALETTE};

    fn html_artifact_id(ch: char) -> String {
        format!("tres-{}", ch.to_string().repeat(64))
    }

    fn sha(ch: char) -> String {
        ch.to_string().repeat(64)
    }

    fn make_artifact(
        id: &str,
        session_id: &str,
        thread_id: &str,
        item_id: &str,
        media_type: &str,
        digest: &str,
    ) -> SessionArtifactRecord {
        SessionArtifactRecord {
            id: id.to_owned(),
            kind: "file".to_owned(),
            name: "result.html".to_owned(),
            media_type: media_type.to_owned(),
            path: format!("artifacts/{session_id}/results/result.html"),
            size_bytes: 128,
            sha256: Some(digest.to_owned()),
            project_id: Some("proj-1".to_owned()),
            session_id: Some(session_id.to_owned()),
            thread_id: Some(thread_id.to_owned()),
            item_id: Some(item_id.to_owned()),
            created_at: "2026-12-30T00:00:00Z".to_owned(),
            is_executable: false,
        }
    }

    fn make_item(id: &str, role_kind: ThreadRoleKind, body: &str) -> ThreadItemView {
        ThreadItemView {
            id: id.to_owned(),
            badge: String::new(),
            role_kind,
            body: body.to_owned(),
            meta: None,
            error_summary: None,
            file_evidence: None,
            genui_blocks: None,
        }
    }

    fn make_preview(
        artifact_id: &str,
        session_id: &str,
        item_id: &str,
        raw_source: &str,
    ) -> ArtifactHtmlPreviewResponse {
        ArtifactHtmlPreviewResponse {
            artifact_id: artifact_id.to_owned(),
            session_id: session_id.to_owned(),
            item_id: item_id.to_owned(),
            title: "summary.html".to_owned(),
            raw_source: raw_source.to_owned(),
            html_preview: HtmlResultPreview {
                schema: HTML_PREVIEW_SCHEMA.to_owned(),
                supported: true,
                nodes: vec![
                    HtmlPreviewNode::Heading {
                        level: 1,
                        text: "요약".to_owned(),
                    },
                    HtmlPreviewNode::Paragraph {
                        text: "본문".to_owned(),
                    },
                    HtmlPreviewNode::Table {
                        caption: Some("표".to_owned()),
                        headers: vec!["항목".to_owned(), "값".to_owned()],
                        rows: vec![vec!["건수".to_owned(), "3".to_owned()]],
                    },
                    HtmlPreviewNode::Divider,
                ],
                stripped_count: 2,
                truncated: true,
                unsupported_reason: None,
            },
        }
    }

    #[test]
    fn attributes_only_verified_turn_html_artifacts_to_matching_assistant_items() {
        let valid_id = html_artifact_id('a');
        let forged_id = "att-forged-html";
        let other_session_id = html_artifact_id('b');
        let wrong_thread_id = html_artifact_id('c');
        let non_html_id = html_artifact_id('d');
        let user_item_art_id = html_artifact_id('e');
        let exec_art_id = html_artifact_id('f');
        let body_mentioned_id = html_artifact_id('9');

        let mut exec_art = make_artifact(&exec_art_id, "s1", "t1", "a1", "text/html", &sha('6'));
        exec_art.is_executable = true;

        let artifacts = vec![
            make_artifact(
                &valid_id,
                "s1",
                "t1",
                "a1",
                "text/html; charset=utf-8",
                &sha('1'),
            ),
            make_artifact(forged_id, "s1", "t1", "a1", "text/html", &sha('2')),
            make_artifact(&other_session_id, "s2", "t1", "a1", "text/html", &sha('3')),
            make_artifact(
                &wrong_thread_id,
                "s1",
                "t-other",
                "a1",
                "text/html",
                &sha('4'),
            ),
            make_artifact(&non_html_id, "s1", "t1", "a1", "text/markdown", &sha('5')),
            make_artifact(&user_item_art_id, "s1", "t1", "u1", "text/html", &sha('7')),
            exec_art,
        ];
        let items = vec![
            make_item("u1", ThreadRoleKind::User, &body_mentioned_id),
            make_item(
                "a1",
                ThreadRoleKind::Assistant,
                &format!("ref {body_mentioned_id}"),
            ),
        ];
        let mut thread_ids = HashMap::new();
        thread_ids.insert("a1".to_owned(), "t1".to_owned());

        let mut state = SessionHtmlPreviewState::default();
        let (reqs, changed_items) =
            state.apply_artifact_list("host-a", "s1", 0, 1, Ok(artifacts), &items, &thread_ids);
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].artifact_id, valid_id);
        assert_eq!(changed_items, vec!["a1".to_owned()]);
        assert_eq!(
            state.card_ids_for_item("a1"),
            std::slice::from_ref(&valid_id)
        );
        assert!(state.card_ids_for_item("u1").is_empty());
    }

    #[test]
    fn wipes_raw_source_and_expanded_view_on_switch_disconnect_revoke_and_stale_responses() {
        let aid = html_artifact_id('a');
        let items = vec![make_item("a1", ThreadRoleKind::Assistant, "done")];
        let mut thread_ids = HashMap::new();
        thread_ids.insert("a1".to_owned(), "t1".to_owned());

        let mut state = SessionHtmlPreviewState::default();
        let (reqs, _) = state.apply_artifact_list(
            "host-a",
            "s1",
            0,
            1,
            Ok(vec![make_artifact(
                &aid,
                "s1",
                "t1",
                "a1",
                "text/html",
                &sha('1'),
            )]),
            &items,
            &thread_ids,
        );
        assert_eq!(reqs.len(), 1);
        let req = reqs[0].clone();
        assert!(
            !state
                .apply_preview_result(
                    &req,
                    Ok(make_preview(
                        &aid,
                        "s1",
                        "a1",
                        "<script>blocked()</script><h1>요약</h1>"
                    ))
                )
                .is_empty()
        );
        assert!(state.set_show_raw(&aid, true));
        assert!(state.set_expanded(&aid, true));
        assert_eq!(state.expanded_artifact_id(), Some(aid.as_str()));

        assert!(state.dismiss_expanded_on_escape());
        assert_eq!(state.expanded_artifact_id(), None);
        assert!(state.card(&aid).unwrap().show_raw);

        assert!(state.set_expanded(&aid, true));
        let mut mismatched = make_preview(&aid, "s1", "a1", "bad\0source");
        mismatched.item_id = "other-item".to_owned();
        assert!(!state.apply_preview_result(&req, Ok(mismatched)).is_empty());
        assert_eq!(state.expanded_artifact_id(), None);
        assert!(matches!(
            state.card(&aid).unwrap().load_state,
            SessionHtmlLoadState::Failed { status: None }
        ));

        let retry_req = state.retry_card(&aid).unwrap();
        assert!(
            state
                .apply_preview_result(&req, Ok(make_preview(&aid, "s1", "a1", "stale")))
                .is_empty()
        );
        assert!(
            !state
                .apply_preview_result(&retry_req, Ok(make_preview(&aid, "s1", "a1", "fresh")))
                .is_empty()
        );
        assert!(state.set_expanded(&aid, true));

        assert!(
            !state
                .apply_preview_result(&retry_req, Err(Some(413)))
                .is_empty()
        );
        assert_eq!(state.expanded_artifact_id(), None);
        assert!(matches!(
            state.card(&aid).unwrap().load_state,
            SessionHtmlLoadState::Failed { status: Some(413) }
        ));
        assert_eq!(
            session_html_error_message(Some(413)),
            "파일이 커서 미리 볼 수 없어요. 결과 탭에서 원문을 받으세요."
        );

        let retry_401 = state.retry_card(&aid).unwrap();
        assert!(
            !state
                .apply_preview_result(&retry_401, Err(Some(401)))
                .is_empty()
        );
        assert!(state.card(&aid).is_none());
        assert!(state.expanded_artifact_id().is_none());
        assert!(
            state
                .apply_preview_result(
                    &retry_401,
                    Ok(make_preview(&aid, "s1", "a1", "late-after-revoke"))
                )
                .is_empty()
        );

        let e2 = state.epoch();
        let (reqs_s2, _) = state.apply_artifact_list(
            "host-a",
            "s2",
            e2,
            1,
            Ok(vec![make_artifact(
                &aid,
                "s2",
                "t2",
                "a1",
                "text/html",
                &sha('2'),
            )]),
            &items,
            &HashMap::from([("a1".to_owned(), "t2".to_owned())]),
        );
        assert_eq!(reqs_s2.len(), 1);
        assert!(
            !state
                .apply_preview_result(&reqs_s2[0], Ok(make_preview(&aid, "s2", "a1", "host-a-s2")))
                .is_empty()
        );
        assert!(state.set_expanded(&aid, true));
        assert!(state.wipe_if_connection_scope_changed(Some("host-b")).0);
        assert!(state.card(&aid).is_none());
        assert!(state.expanded_artifact_id().is_none());
        assert!(
            state
                .apply_preview_result(
                    &reqs_s2[0],
                    Ok(make_preview(&aid, "s2", "a1", "late-after-host-switch"))
                )
                .is_empty()
        );

        let e3 = state.epoch();
        let (reqs_err, _) =
            state.apply_artifact_list("host-b", "s2", e3, 1, Err(None), &items, &HashMap::new());
        assert!(reqs_err.is_empty());
        assert!(state.card(&aid).is_none());
    }

    #[test]
    fn initial_scope_assignment_preserves_epoch_for_thread_first_list_second() {
        let aid = html_artifact_id('a');
        let items = vec![make_item("a1", ThreadRoleKind::Assistant, "done")];
        let thread_ids = HashMap::from([("a1".to_owned(), "t1".to_owned())]);

        let mut state = SessionHtmlPreviewState::default();
        let _ = state.wipe();
        let captured_epoch = state.epoch();

        assert!(!state.wipe_if_session_changed(Some("s1")).0);
        assert!(!state.wipe_if_connection_scope_changed(Some("host-a")).0);
        assert_eq!(state.epoch(), captured_epoch);

        let (reqs, changed_items) = state.apply_artifact_list(
            "host-a",
            "s1",
            captured_epoch,
            1,
            Ok(vec![make_artifact(
                &aid,
                "s1",
                "t1",
                "a1",
                "text/html",
                &sha('1'),
            )]),
            &items,
            &thread_ids,
        );
        assert_eq!(reqs.len(), 1);
        assert_eq!(changed_items, vec!["a1".to_owned()]);
        assert_eq!(reqs[0].artifact_id, aid);
        let (session_wiped, session_items) = state.wipe_if_session_changed(Some("s2"));
        assert!(session_wiped);
        assert_eq!(session_items, vec!["a1".to_owned()]);
        assert_ne!(state.epoch(), captured_epoch);
        let epoch_before_none = state.epoch();
        assert!(!state.wipe_if_connection_scope_changed(None).0);
        assert_ne!(state.epoch(), epoch_before_none);
    }

    #[test]
    fn stale_artifact_list_response_is_ignored_after_newer_response() {
        let aid_b = html_artifact_id('b');
        let aid_revoked = html_artifact_id('r');
        let items = vec![make_item("a1", ThreadRoleKind::Assistant, "done")];
        let thread_ids = HashMap::from([("a1".to_owned(), "t1".to_owned())]);

        let mut state = SessionHtmlPreviewState::default();
        let epoch = state.epoch();
        let (reqs_b, _) = state.apply_artifact_list(
            "host-a",
            "s1",
            epoch,
            2,
            Ok(vec![make_artifact(
                &aid_b,
                "s1",
                "t1",
                "a1",
                "text/html",
                &sha('2'),
            )]),
            &items,
            &thread_ids,
        );
        assert_eq!(reqs_b.len(), 1);
        assert!(
            !state
                .apply_preview_result(&reqs_b[0], Ok(make_preview(&aid_b, "s1", "a1", "latest-b")))
                .is_empty()
        );

        let (reqs_empty, changed_empty) = state.apply_artifact_list(
            "host-a",
            "s1",
            epoch,
            1,
            Ok(Vec::new()),
            &items,
            &thread_ids,
        );
        assert!(reqs_empty.is_empty());
        assert!(changed_empty.is_empty());
        assert_eq!(state.card_ids_for_item("a1"), std::slice::from_ref(&aid_b));

        let (reqs_revoked, changed_revoked) = state.apply_artifact_list(
            "host-a",
            "s1",
            epoch,
            1,
            Ok(vec![make_artifact(
                &aid_revoked,
                "s1",
                "t1",
                "a1",
                "text/html",
                &sha('9'),
            )]),
            &items,
            &thread_ids,
        );
        assert!(reqs_revoked.is_empty());
        assert!(changed_revoked.is_empty());
        assert!(state.card(&aid_revoked).is_none());

        let (reqs_err, changed_err) = state.apply_artifact_list(
            "host-a",
            "s1",
            epoch,
            1,
            Err(Some(500)),
            &items,
            &thread_ids,
        );
        assert!(reqs_err.is_empty());
        assert!(changed_err.is_empty());
        assert!(state.card(&aid_b).is_some());
    }

    #[test]
    fn expanded_overlay_key_action_blocks_send_and_edit_keys_until_escape() {
        assert_eq!(
            expanded_overlay_key_action("escape", false, false, false),
            ExpandedOverlayKeyAction::Close
        );
        assert_eq!(
            expanded_overlay_key_action("tab", false, false, false),
            ExpandedOverlayKeyAction::CycleFocus { reverse: false }
        );
        assert_eq!(
            expanded_overlay_key_action("tab", true, false, false),
            ExpandedOverlayKeyAction::CycleFocus { reverse: true }
        );
        assert_eq!(cycle_expanded_button_index(None, false), 0);
        assert_eq!(cycle_expanded_button_index(Some(0), false), 1);
        assert_eq!(cycle_expanded_button_index(Some(1), false), 2);
        assert_eq!(cycle_expanded_button_index(Some(2), false), 0);
        assert_eq!(cycle_expanded_button_index(None, true), 2);
        assert_eq!(cycle_expanded_button_index(Some(0), true), 2);
        assert_eq!(
            expanded_overlay_key_action("enter", false, false, false),
            ExpandedOverlayKeyAction::ActivateFocused
        );
        assert_eq!(
            expanded_overlay_key_action("enter", false, true, false),
            ExpandedOverlayKeyAction::ActivateFocused
        );
        assert_eq!(
            expanded_overlay_key_action("return", false, false, true),
            ExpandedOverlayKeyAction::ActivateFocused
        );
        assert_eq!(
            expanded_overlay_key_action("space", false, false, false),
            ExpandedOverlayKeyAction::ActivateFocused
        );
        assert_eq!(
            expanded_overlay_key_action("backspace", false, false, false),
            ExpandedOverlayKeyAction::Block
        );
        assert_eq!(
            expanded_overlay_key_action("delete", false, false, false),
            ExpandedOverlayKeyAction::Block
        );
        assert_eq!(
            expanded_overlay_key_action("a", false, false, false),
            ExpandedOverlayKeyAction::Block
        );
        for cmd_key in ["a", "v", "x", "z", "u", "f"] {
            assert_eq!(
                expanded_overlay_key_action(cmd_key, false, true, false),
                ExpandedOverlayKeyAction::Block,
                "cmd+{cmd_key}"
            );
        }
        assert_eq!(
            expanded_overlay_key_action("q", false, true, false),
            ExpandedOverlayKeyAction::Pass
        );
    }

    #[test]
    fn renders_shared_card_with_both_themes_and_unique_session_ids() {
        let aid = html_artifact_id('a');
        let preview = make_preview(&aid, "s1", "a1", "<h1>요약</h1><script>x</script>");
        for palette in [&DARK_PALETTE, &LIGHT_PALETTE] {
            for show_raw in [false, true] {
                for expanded in [false, true] {
                    let card = render_html_result_card(
                        HtmlResultCardIds::SessionArtifact(0),
                        &preview.title,
                        &preview.raw_source,
                        Some(&preview.html_preview),
                        show_raw,
                        expanded,
                        palette,
                        HtmlResultCardActions {
                            on_show_preview: Box::new(|_, _| {}),
                            on_show_raw: Box::new(|_, _| {}),
                            on_toggle_expand: Box::new(|_, _| {}),
                            button_focuses: None,
                        },
                    );
                    if expanded {
                        let _overlay = render_html_result_expanded_overlay(
                            HtmlResultCardIds::SessionArtifact(0),
                            card,
                            palette,
                            None,
                            Box::new(|_, _| {}),
                        );
                    }
                }
            }
        }
        assert_ne!(
            HtmlResultCardIds::SessionArtifact(0).card_id(false),
            HtmlResultCardIds::SessionArtifact(1).card_id(false)
        );
    }

    #[test]
    fn artifact_refresh_change_and_removal_clear_stale_preview_and_keep_report_blocks() {
        let aid = html_artifact_id('a');
        let mut assistant = make_item("a1", ThreadRoleKind::Assistant, "report + html");
        let report_json = r#"{"version":1,"title":"지표","source":"ci","asOf":"2026-12-30T00:00:00Z","kpis":[{"label":"통과","value":3,"unit":"건"}]}"#;
        let compiled = desk_protocol::compile_inline_report_json(report_json, "a1").unwrap();
        let wire_blocks = compiled.to_genui_blocks_value().unwrap();
        let blocks = desk_protocol::InlineGenUiBlock::list_from_item(
            &serde_json::json!({ "genuiBlocks": wire_blocks }),
        );
        let core_blocks: Vec<crate::genui_view::CoreInlineBlock> = blocks
            .iter()
            .map(|b| crate::genui_view::CoreInlineBlock::resolve("a1", b))
            .collect();
        assistant.genui_blocks = Some(Arc::new(core_blocks));
        let items = vec![assistant];
        let thread_ids = HashMap::from([("a1".to_owned(), "t1".to_owned())]);

        let mut state = SessionHtmlPreviewState::default();
        let (reqs, _) = state.apply_artifact_list(
            "host-a",
            "s1",
            0,
            1,
            Ok(vec![make_artifact(
                &aid,
                "s1",
                "t1",
                "a1",
                "text/html",
                &sha('1'),
            )]),
            &items,
            &thread_ids,
        );
        assert_eq!(reqs.len(), 1);
        assert!(
            !state
                .apply_preview_result(&reqs[0], Ok(make_preview(&aid, "s1", "a1", "v1")))
                .is_empty()
        );
        assert!(state.set_expanded(&aid, true));
        assert!(
            !crate::inline_report_view::extract_inline_report_entries_from_core(
                items[0].genui_blocks.as_deref().unwrap()
            )
            .is_empty()
        );

        let (changed_reqs, changed_items) = state.apply_artifact_list(
            "host-a",
            "s1",
            state.epoch(),
            2,
            Ok(vec![make_artifact(
                &aid,
                "s1",
                "t1",
                "a1",
                "text/html",
                &sha('2'),
            )]),
            &items,
            &thread_ids,
        );
        assert_eq!(changed_reqs.len(), 1);
        assert_eq!(changed_items, vec!["a1".to_owned()]);
        assert_eq!(state.expanded_artifact_id(), None);
        assert!(matches!(
            state.card(&aid).unwrap().load_state,
            SessionHtmlLoadState::Loading
        ));

        let (removed_reqs, removed_items) = state.apply_artifact_list(
            "host-a",
            "s1",
            state.epoch(),
            3,
            Ok(Vec::new()),
            &items,
            &thread_ids,
        );
        assert!(removed_reqs.is_empty());
        assert_eq!(removed_items, vec!["a1".to_owned()]);
        assert!(state.card(&aid).is_none());
        assert!(state.card_ids_for_item("a1").is_empty());
    }
}
