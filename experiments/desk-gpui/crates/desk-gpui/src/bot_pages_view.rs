use super::*;
use crate::ui_components::{
    choice_menu::{ChoiceMenu, Entry},
    render_secondary_button, render_toolbar_icon_button,
};
use desk_protocol::bot_pages::{HtmlPreviewNode, HtmlResultPreview, PageCard, PageView};

pub(super) fn page_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    p: &ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    render_secondary_button(id, label, p)
        .focusable()
        .tab_stop(true)
        .focus(|s| s.border_color(rgb(p.running)))
}

pub(super) type PageHandler = Arc<dyn Fn(String, Option<String>, u64) + Send + Sync>;
pub(super) type PageRevokeHandler = Arc<dyn Fn(String, String, u64) + Send + Sync>;

pub(super) struct Viewer {
    pub(super) serial: u64,
    pub(super) page_id: Option<String>,
    pub(super) result: Option<PageView>,
    timer: Option<gpui::Task<()>>,
    slides: SlideSelection,
    html_show_raw: bool,
    html_expanded: bool,
}

#[derive(Default)]
struct SlideSelection(HashMap<usize, usize>);

impl SlideSelection {
    fn active(&self, index: usize, card: &PageCard) -> Option<usize> {
        if card.kind != "SlideDeck" {
            return None;
        }
        let last = card.rows.len().checked_sub(1)?;
        Some(self.0.get(&index).copied().unwrap_or_default().min(last))
    }

    fn position_label(&self, index: usize, card: &PageCard) -> Option<String> {
        let active = self.active(index, card)?;
        Some(format!("{} / {}", active + 1, card.rows.len()))
    }

    fn step(&mut self, index: usize, cards: &[PageCard], forward: bool) {
        let Some(card) = cards.get(index) else {
            return;
        };
        let Some(active) = self.active(index, card) else {
            return;
        };
        let count = card.rows.len();
        let offset = if forward { 1 } else { count - 1 };
        self.0.insert(index, (active + offset) % count);
    }

    fn actions(&self, cards: &[PageCard]) -> Vec<(usize, bool, String)> {
        let mut actions = Vec::new();
        let multiple = cards
            .iter()
            .filter(|c| c.kind == "SlideDeck" && c.rows.len() > 1)
            .nth(1)
            .is_some();
        for (index, card) in cards.iter().enumerate() {
            if card.rows.len() < 2 {
                continue;
            }
            if let Some(position) = self.position_label(index, card) {
                let target = if multiple {
                    format!("{}번째 블록 · {position} · {}", index + 1, card.title)
                } else {
                    position
                };
                for (forward, direction) in [(false, "이전"), (true, "다음")] {
                    actions.push((index, forward, format!("{direction} 슬라이드 · {target}")));
                }
            }
        }
        actions
    }

    fn visible<'a>(&self, index: usize, card: &'a PageCard) -> &'a [Vec<String>] {
        match self.active(index, card) {
            Some(position) => &card.rows[position..=position],
            None => &card.rows,
        }
    }
}

impl Viewer {
    pub(super) fn dismiss_on_escape(&mut self) -> bool {
        if self.html_expanded {
            self.html_expanded = false;
            true
        } else {
            false
        }
    }

    fn remaining(&self) -> Option<Duration> {
        match &self.result {
            Some(PageView::Preview(data)) => data.remaining(),
            _ => None,
        }
    }

    pub(super) fn expire(&mut self) {
        if self.remaining() == Some(Duration::ZERO) {
            self.result = Some(PageView::Expired);
            self.timer = None;
        }
    }
}

fn apply_page_result(viewer: &mut Viewer, result: PageView) -> bool {
    viewer.expire();
    let unreachable = matches!(result, PageView::Failed(None | Some(500..=599)));
    if unreachable
        && matches!(
            viewer.result,
            Some(PageView::Expired | PageView::Failed(Some(410)))
        )
    {
        return false;
    }
    viewer.result = Some(result);
    true
}

fn apply_page_revoked(
    viewer: &mut Viewer,
    page_serial: &mut u64,
    page_id: &str,
    serial: u64,
    result: Result<(), String>,
) -> Result<bool, String> {
    if viewer.page_id.as_deref() != Some(page_id) {
        return Ok(false);
    }
    match result {
        Ok(()) => {
            *page_serial = page_serial.wrapping_add(1);
            viewer.serial = *page_serial;
            viewer.result = Some(PageView::Failed(Some(410)));
            viewer.timer = None;
            Ok(true)
        }
        Err(err) => {
            if viewer.serial != serial {
                Ok(false)
            } else {
                Err(err)
            }
        }
    }
}

impl BotsPane {
    pub(crate) fn viewing_pages(&self) -> bool {
        self.page_viewer.is_some()
    }

    pub(crate) fn viewing_page_library_for(&self, bot: &str) -> bool {
        self.selected_bot_id() == Some(bot)
            && self.active_room_id().is_none()
            && !self.scope_is_unverified()
            && self.connected
            && self
                .page_viewer
                .as_ref()
                .is_some_and(|v| v.page_id.is_none())
    }

    pub(crate) fn begin_memory_refresh_for_bot(&mut self, bot: &str) -> Option<u64> {
        if !self.viewing_page_library_for(bot) {
            return None;
        }
        self.memory_panel.begin_realtime_reload(bot)
    }

    #[cfg(all(feature = "test-support", unix))]
    pub(crate) fn page_state(&self) -> Option<(u64, Option<&PageView>)> {
        self.page_viewer
            .as_ref()
            .map(|viewer| (viewer.serial, viewer.result.as_ref()))
    }

    pub(crate) fn page_changed(
        &mut self,
        bot: &str,
        page_id: &str,
        revoked: bool,
        cx: &mut Context<Self>,
    ) {
        if self.selected_bot_id() != Some(bot) || self.active_room_id().is_some() {
            return;
        }
        let Some(viewer) = self.page_viewer.as_mut() else {
            return;
        };
        match viewer.page_id.as_deref() {
            Some(open) if open != page_id => {}
            Some(_) if revoked => {
                self.page_serial = self.page_serial.wrapping_add(1);
                viewer.serial = self.page_serial;
                viewer.result = Some(PageView::Failed(Some(410)));
                viewer.timer = None;
                cx.notify();
            }
            _ => self.reload_open_page(cx),
        }
    }

    pub(crate) fn reload_open_page(&mut self, cx: &mut Context<Self>) {
        if self.active_room_id().is_some() || self.scope_is_unverified() || !self.connected {
            return;
        }
        let Some(bot) = self.selected_bot_id().map(str::to_owned) else {
            return;
        };
        let Some(load) = self.on_pages.clone() else {
            return;
        };
        let Some(viewer) = self.page_viewer.as_mut() else {
            return;
        };
        self.page_serial = self.page_serial.wrapping_add(1);
        let serial = self.page_serial;
        viewer.serial = serial;
        let page_id = viewer.page_id.clone();
        self.watch_page_expiry(serial, cx);
        load(bot, page_id, serial);
    }

    pub(crate) fn open_pages(
        &mut self,
        page_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = self.selected_bot_id().map(str::to_owned) else {
            return;
        };
        if self.active_room_id().is_some() || self.scope_is_unverified() || !self.connected {
            return;
        }
        let Some(load) = self.on_pages.as_ref() else {
            return;
        };
        window.focus(&self.focus_handle);
        self.page_serial = self.page_serial.wrapping_add(1);
        self.page_viewer = Some(Viewer {
            serial: self.page_serial,
            page_id: page_id.clone(),
            result: None,
            timer: None,
            slides: SlideSelection::default(),
            html_show_raw: false,
            html_expanded: false,
        });
        load(bot.clone(), page_id.clone(), self.page_serial);
        if page_id.is_none() {
            if let Some(load_dash) = self.on_load_bot_dashboard.as_ref() {
                let serial = self.dashboard_panel.begin_load(bot.clone());
                load_dash(bot.clone(), serial);
            }
            if let Some(load_mem) = self.on_load_bot_memory.as_ref() {
                let serial = self.memory_panel.begin_load(bot.clone());
                load_mem(bot, serial);
            }
            if let Some(pid) = self.active_project_id.clone()
                && let Some(load_mat) = self.on_load_project_materials.as_ref()
                && let Some(serial) = self
                    .materials_panel
                    .begin_load(pid.clone(), self.parity_capabilities.as_ref())
            {
                load_mat(pid, serial);
            }
            if let Some(load_harness) = self.on_load_harness_progress.as_ref() {
                let serial = self
                    .harness_panel
                    .begin_load(self.active_project_id.clone());
                load_harness(self.active_project_id.clone(), serial);
            }
        }
        cx.notify();
    }

    pub(crate) fn receive_pages(
        &mut self,
        bot: &str,
        serial: u64,
        result: PageView,
        cx: &mut Context<Self>,
    ) {
        if self.selected_bot_id() != Some(bot)
            || self.active_room_id().is_some()
            || self.scope_is_unverified()
            || !self.connected
        {
            return;
        }
        let Some(viewer) = self.page_viewer.as_mut().filter(|s| s.serial == serial) else {
            return;
        };
        apply_page_result(viewer, result);
        self.watch_page_expiry(serial, cx);
    }

    fn watch_page_expiry(&mut self, serial: u64, cx: &mut Context<Self>) {
        let Some(viewer) = self.page_viewer.as_mut().filter(|s| s.serial == serial) else {
            return;
        };
        viewer.expire();
        if let Some(mut remaining) = viewer.remaining() {
            viewer.timer = Some(cx.spawn(async move |pane, cx| {
                loop {
                    cx.background_executor()
                        .timer(remaining.min(Duration::from_secs(1)))
                        .await;
                    let next = pane
                        .update(cx, |pane, cx| {
                            let current =
                                pane.page_viewer.as_mut().filter(|v| v.serial == serial)?;
                            current.expire();
                            cx.notify();
                            current.remaining()
                        })
                        .ok()
                        .flatten();
                    match next {
                        Some(n) if !n.is_zero() => remaining = n,
                        _ => break,
                    }
                }
            }));
        } else {
            viewer.timer = None;
        }
        cx.notify();
    }

    pub(crate) fn receive_page_revoked(
        &mut self,
        bot: &str,
        page_id: &str,
        serial: u64,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if self.selected_bot_id() != Some(bot) || self.active_room_id().is_some() {
            return;
        }
        let Some(viewer) = self.page_viewer.as_mut() else {
            return;
        };
        match apply_page_revoked(viewer, &mut self.page_serial, page_id, serial, result) {
            Ok(true) => cx.notify(),
            Ok(false) => {}
            Err(err) => {
                self.error_message = Some(format!("자료 철회 실패 · {err}"));
                cx.notify();
            }
        }
    }

    pub(crate) fn revoke_active_page(&mut self, serial: u64, cx: &mut Context<Self>) {
        let Some(bot) = self.selected_bot_id().map(str::to_owned) else {
            return;
        };
        let Some(page_id) = self
            .page_viewer
            .as_ref()
            .filter(|v| v.serial == serial)
            .and_then(|v| v.page_id.clone())
        else {
            return;
        };
        if let Some(revoke) = self.on_pages_revoke.as_ref() {
            revoke(bot, page_id, serial);
            cx.notify();
        }
    }

    fn step_slide(&mut self, serial: u64, index: usize, forward: bool, cx: &mut Context<Self>) {
        let Some(view) = self.page_viewer.as_mut().filter(|v| v.serial == serial) else {
            return;
        };
        view.expire();
        if let Some(PageView::Preview(preview)) = &view.result {
            view.slides.step(index, &preview.cards, forward);
        }
        cx.notify();
    }

    fn slide_navigation(view: &Viewer, index: usize, card: &PageCard) -> Option<gpui::Div> {
        let label = view.slides.position_label(index, card)?;
        let title = view.slides.visible(index, card).first()?.first()?;
        Some(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{label} · {title}")),
        )
    }

    fn page_actions(
        view: &Viewer,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> ChoiceMenu {
        let serial = view.serial;
        let pane = cx.weak_entity();
        let mut items = vec![Entry {
            label: "자료 목록".into(),
            action: std::rc::Rc::new(move |window, cx| {
                let _ = pane.update(cx, |this, cx| {
                    if this
                        .page_viewer
                        .as_ref()
                        .is_some_and(|v| v.serial == serial)
                    {
                        this.open_pages(None, window, cx);
                    }
                });
            }),
        }];
        if let Some(PageView::Preview(preview)) = &view.result {
            for (index, forward, label) in view.slides.actions(&preview.cards) {
                let pane = cx.weak_entity();
                items.push(Entry {
                    label,
                    action: std::rc::Rc::new(move |_, cx| {
                        let _ =
                            pane.update(cx, |this, cx| this.step_slide(serial, index, forward, cx));
                    }),
                });
            }
        }
        if matches!(&view.result, Some(PageView::Preview(_))) && view.page_id.is_some() {
            let pane = cx.weak_entity();
            items.push(Entry {
                label: "자료 철회".into(),
                action: std::rc::Rc::new(move |_, cx| {
                    let _ = pane.update(cx, |this, cx| this.revoke_active_page(serial, cx));
                }),
            });
        }
        ChoiceMenu {
            id: "pages-more-menu",
            trigger: render_toolbar_icon_button(
                "pages-more",
                crate::icons::IconName::Dots,
                "자료 더보기",
                palette,
            ),
            items,
            current: None,
            palette,
        }
    }

    pub(super) fn render_pages(
        &self,
        view: &Viewer,
        p: &'static ThemePalette,
        wide: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .p(px(space::S5U))
            .rounded(px(radius::LG))
            .bg(rgb(p.surface_card))
            .border_1()
            .border_color(rgba(p.line))
            .text_size(px(type_scale::BODY))
            .text_color(rgb(p.fg));
        let mut heading = "저장 자료";
        let mut badge = None;
        let mut badge_color = p.running;
        let close = page_button("pages-close", "미리보기 닫기", p).on_click(cx.listener(
            |this, _, _, cx| {
                this.page_viewer = None;
                cx.notify();
            },
        ));
        let mut actions = render_wrap_row().w_auto().max_w_full();
        if view.page_id.is_some() {
            actions = actions.child(Self::page_actions(view, p, cx));
        }
        if matches!(&view.result, Some(PageView::Preview(_))) && view.remaining().is_some() {
            actions = actions.child(page_badge("로컬 만료 감시".to_owned(), p.done, p));
        }
        actions = actions.child(close);
        match &view.result {
            None => {
                heading = "불러오는 중";
                badge = Some("loading".to_owned());
                body = body.child("저장된 미리보기를 확인하는 중…").child(actions);
            }
            Some(PageView::Library(items)) => {
                body = body.child(actions);
                if items.is_empty() {
                    body = body.child("아직 표시할 내용이 없습니다.");
                }
                for (i, (id, label)) in items.iter().enumerate() {
                    let id = id.to_owned();
                    body = body.child(
                        page_button(("pages-item", i), label.clone(), p)
                            .whitespace_normal()
                            .justify_start()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_pages(Some(id.clone()), window, cx)
                            })),
                    );
                }
                let mut dash_card =
                    crate::parity_panels::render_bot_dashboard_panel(&self.dashboard_panel, p);
                let mut dash_btns = render_wrap_row().w_auto().max_w_full();
                let preview_sha = self
                    .dashboard_panel
                    .dashboard
                    .as_ref()
                    .and_then(|d| d.preview_sha256.clone());
                let dash_state = self.dashboard_panel.dashboard.as_ref().map(|d| d.state);
                if let Some(sha) = preview_sha.clone() {
                    dash_btns = dash_btns.child(page_button("dash-confirm", "확정", p).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let (Some(bot), Some(cb)) = (
                                this.selected_bot_id().map(str::to_owned),
                                this.on_dashboard_action.as_ref(),
                            ) {
                                let serial = this.dashboard_panel.begin_load(bot.clone());
                                cb(bot, "confirm".to_string(), Some(sha.clone()), serial);
                                cx.notify();
                            }
                        }),
                    ));
                }
                if dash_state == Some(desk_protocol::parity::DashboardStateKind::Deleted) {
                    dash_btns = dash_btns.child(page_button("dash-restore", "복구", p).on_click(
                        cx.listener(|this, _, _, cx| {
                            if let (Some(bot), Some(cb)) = (
                                this.selected_bot_id().map(str::to_owned),
                                this.on_dashboard_action.as_ref(),
                            ) {
                                let serial = this.dashboard_panel.begin_load(bot.clone());
                                cb(bot, "restore".to_string(), None, serial);
                                cx.notify();
                            }
                        }),
                    ));
                } else if dash_state.is_some() {
                    dash_btns = dash_btns.child(page_button("dash-delete", "삭제", p).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.dashboard_panel.pending_confirm_action =
                                Some(crate::parity_panels::DashboardDestructiveAction::Delete);
                            cx.notify();
                        }),
                    ));
                    dash_btns = dash_btns.child(page_button("dash-revoke", "철회", p).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.dashboard_panel.pending_confirm_action =
                                Some(crate::parity_panels::DashboardDestructiveAction::Revoke);
                            cx.notify();
                        }),
                    ));
                }
                dash_card = dash_card.child(dash_btns);
                if let Some(pending) = self.dashboard_panel.pending_confirm_action {
                    let (msg, action_key) = match pending {
                        crate::parity_panels::DashboardDestructiveAction::Delete => {
                            ("대시보드를 삭제합니다. 이후 복구할 수 있습니다.", "delete")
                        }
                        crate::parity_panels::DashboardDestructiveAction::Revoke => {
                            ("대시보드를 영구 철회합니다. 되돌릴 수 없습니다.", "revoke")
                        }
                    };
                    dash_card = dash_card.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1_5U))
                            .p(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(rgb(p.s2))
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(p.fg))
                                    .child(msg),
                            )
                            .child(
                                render_wrap_row()
                                    .w_auto()
                                    .max_w_full()
                                    .child(
                                        page_button("dash-confirm-destructive", "확인", p)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.dashboard_panel.pending_confirm_action = None;
                                                if let (Some(bot), Some(cb)) = (
                                                    this.selected_bot_id().map(str::to_owned),
                                                    this.on_dashboard_action.as_ref(),
                                                ) {
                                                    let serial = this
                                                        .dashboard_panel
                                                        .begin_load(bot.clone());
                                                    cb(bot, action_key.to_string(), None, serial);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        page_button("dash-cancel-destructive", "취소", p).on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.dashboard_panel.pending_confirm_action = None;
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            ),
                    );
                }
                body = body.child(dash_card);

                let mut mem_card =
                    crate::parity_panels::render_bot_memory_panel(&self.memory_panel, p);
                let title_display = if self.memory_panel.draft_title.is_empty() {
                    "제목 입력…".to_string()
                } else {
                    self.memory_panel.draft_title.clone()
                };
                let body_display = if self.memory_panel.draft_body.is_empty() {
                    "본문 입력…".to_string()
                } else {
                    self.memory_panel.draft_body.clone()
                };
                let title_focused = self.memory_panel.active_field
                    == Some(crate::parity_panels::MemoryDraftField::Title);
                let body_focused = self.memory_panel.active_field
                    == Some(crate::parity_panels::MemoryDraftField::Body);
                mem_card = mem_card
                    .child(
                        page_button(
                            "mem-draft-title",
                            if title_focused {
                                format!("제목: {title_display} ▏")
                            } else {
                                format!("제목: {title_display}")
                            },
                            p,
                        )
                        .justify_start()
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle);
                            this.memory_panel.active_field =
                                Some(crate::parity_panels::MemoryDraftField::Title);
                            cx.notify();
                        })),
                    )
                    .child(
                        page_button(
                            "mem-draft-body",
                            if body_focused {
                                format!("본문: {body_display} ▏")
                            } else {
                                format!("본문: {body_display}")
                            },
                            p,
                        )
                        .justify_start()
                        .on_click(cx.listener(|this, _, window, cx| {
                            window.focus(&this.focus_handle);
                            this.memory_panel.active_field =
                                Some(crate::parity_panels::MemoryDraftField::Body);
                            cx.notify();
                        })),
                    );
                if let Some(pending_note) = self.memory_panel.pending_conflict_note().cloned() {
                    let pending_rev = pending_note.rev;
                    mem_card = mem_card.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1_5U))
                            .p(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(rgb(p.s2))
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(p.fg))
                                    .child(format!(
                                        "최신 내용(r{pending_rev}): {} — {}",
                                        pending_note.title, pending_note.body
                                    )),
                            )
                            .child(
                                page_button(
                                    "mem-confirm-conflict-rev",
                                    format!("최신 버전(r{pending_rev}) 기준으로 초안 유지"),
                                    p,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        if let Some(bot) = this.selected_bot_id().map(str::to_owned)
                                        {
                                            this.memory_panel
                                                .confirm_conflict_revision(&bot, pending_rev);
                                            cx.notify();
                                        }
                                    },
                                )),
                            ),
                    );
                }
                let can_save_mem = self.memory_panel.can_save_draft();
                let mut mem_ops = render_wrap_row().w_auto().max_w_full();
                if can_save_mem {
                    mem_ops =
                        mem_ops.child(page_button("mem-save-draft", "초안 저장", p).on_click(
                            cx.listener(|this, _, _, cx| {
                                let (Some(bot), Some(cb)) = (
                                    this.selected_bot_id().map(str::to_owned),
                                    this.on_save_bot_memory_draft.as_ref(),
                                ) else {
                                    return;
                                };
                                match this.memory_panel.prepare_save_draft(&bot) {
                                    Ok((note_id, payload, serial)) => {
                                        cb(bot, note_id, payload, serial);
                                    }
                                    Err(msg) => {
                                        this.memory_panel.conflict_notice = Some(msg.to_string());
                                    }
                                }
                                cx.notify();
                            }),
                        ));
                } else if matches!(
                    self.memory_panel.edit_sync,
                    crate::parity_panels::MemoryEditSync::Unavailable
                ) {
                    mem_ops = mem_ops.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(p.fg3))
                            .child("편집하던 기억이 삭제되었거나 비활성 상태입니다. 초안은 유지되며 저장할 수 없습니다."),
                    );
                } else if matches!(
                    self.memory_panel.edit_sync,
                    crate::parity_panels::MemoryEditSync::PendingConflict { .. }
                ) {
                    mem_ops = mem_ops.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(p.fg3))
                            .child("최신 버전을 확인한 뒤 다시 저장할 수 있습니다."),
                    );
                } else if matches!(
                    self.memory_panel.edit_sync,
                    crate::parity_panels::MemoryEditSync::Idle
                ) {
                    mem_ops = mem_ops.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(p.fg3))
                            .child("본문을 수정하면 저장할 수 있습니다."),
                    );
                }
                if !self.memory_panel.draft_title.is_empty()
                    || !self.memory_panel.draft_body.is_empty()
                    || self.memory_panel.editing_note_id.is_some()
                {
                    mem_ops =
                        mem_ops.child(page_button("mem-clear-draft", "초안 비우기", p).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.memory_panel.clear_draft();
                                cx.notify();
                            }),
                        ));
                }
                mem_ops = mem_ops.child(page_button("mem-expire", "만료 정리", p).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let (Some(bot), Some(cb)) = (
                            this.selected_bot_id().map(str::to_owned),
                            this.on_memory_action.as_ref(),
                        ) {
                            let serial = this.memory_panel.begin_load(bot.clone());
                            cb(bot, "expire".to_string(), None, 0, None, serial);
                            cx.notify();
                        }
                    }),
                ));
                mem_card = mem_card.child(mem_ops);
                for (n_ix, note) in self.memory_panel.notes.iter().enumerate() {
                    let note_clone = note.clone();
                    let note_for_approve = note.clone();
                    let note_for_forget = note.clone();
                    let mut n_row = render_wrap_row().w_auto().max_w_full();
                    if note.status == "active" {
                        n_row =
                            n_row.child(page_button(("mem-edit", n_ix), "수정 초안", p).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    window.focus(&this.focus_handle);
                                    this.memory_panel.begin_edit_draft(&note_clone);
                                    cx.notify();
                                }),
                            ));
                    }
                    if matches!(note.status.as_str(), "pending" | "quarantined") {
                        n_row =
                            n_row.child(page_button(("mem-approve", n_ix), "승인", p).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if let (Some(bot), Some(cb)) = (
                                        this.selected_bot_id().map(str::to_owned),
                                        this.on_memory_action.as_ref(),
                                    ) {
                                        let serial = this.memory_panel.begin_load(bot.clone());
                                        cb(
                                            bot,
                                            "approve".to_string(),
                                            Some(note_for_approve.note_id.clone()),
                                            note_for_approve.rev,
                                            Some(note_for_approve.body_sha256.clone()),
                                            serial,
                                        );
                                        cx.notify();
                                    }
                                }),
                            ));
                    }
                    n_row = n_row.child(page_button(("mem-forget", n_ix), "삭제", p).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let (Some(bot), Some(cb)) = (
                                this.selected_bot_id().map(str::to_owned),
                                this.on_memory_action.as_ref(),
                            ) {
                                let serial = this.memory_panel.begin_load(bot.clone());
                                cb(
                                    bot,
                                    "forget".to_string(),
                                    Some(note_for_forget.note_id.clone()),
                                    note_for_forget.rev,
                                    None,
                                    serial,
                                );
                                cx.notify();
                            }
                        }),
                    ));
                    mem_card = mem_card.child(n_row);
                }
                body = body.child(mem_card);

                let mut mat_card =
                    crate::parity_panels::render_project_materials_panel(&self.materials_panel, p);
                let can_send_mat = crate::parity_panels::ProjectMaterialsPanelState::can_send(
                    self.parity_capabilities.as_ref(),
                );
                mat_card = mat_card.child(
                    page_button("mat-refresh", "프로젝트 자료 새로고침", p).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let (Some(pid), Some(cb)) = (
                                this.active_project_id.clone(),
                                this.on_load_project_materials.as_ref(),
                            ) && let Some(serial) = this
                                .materials_panel
                                .begin_load(pid.clone(), this.parity_capabilities.as_ref())
                            {
                                cb(pid, serial);
                            }
                            cx.notify();
                        },
                    )),
                );
                if let Some(list) = &self.materials_panel.list {
                    for (m_ix, item) in list.items.iter().enumerate() {
                        let pid = item.project_id.clone();
                        let mid = item.material_id.clone();
                        let mid_send = item.material_id.clone();
                        let pid_send = item.project_id.clone();
                        let mut m_row = render_wrap_row().w_auto().max_w_full();
                        m_row = m_row.child(
                            page_button(("mat-detail", m_ix), item.title.clone(), p).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(cb) = this.on_load_project_material_detail.as_ref()
                                    {
                                        cb(pid.clone(), mid.clone(), false);
                                    }
                                    cx.notify();
                                }),
                            ),
                        );
                        if can_send_mat {
                            let item_attach = item.clone();
                            m_row = m_row.child(
                                page_button(("mat-send-check", m_ix), "전송 재검증", p).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(cb) =
                                            this.on_load_project_material_detail.as_ref()
                                        {
                                            cb(pid_send.clone(), mid_send.clone(), true);
                                        }
                                        cx.notify();
                                    }),
                                ),
                            );
                            if self.selection.selected_bot_id_owned().is_some() {
                                m_row = m_row.child(
                                    page_button(("mat-attach", m_ix), "대화에 첨부", p).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.attach_project_material_to_active_bot(
                                                item_attach.clone(),
                                                cx,
                                            );
                                            this.page_viewer = None;
                                            cx.notify();
                                        }),
                                    ),
                                );
                            }
                        }
                        mat_card = mat_card.child(m_row);
                    }
                }
                if let Some(sel) = &self.materials_panel.selected {
                    let preview_text = sel
                        .content
                        .clone()
                        .unwrap_or_else(|| sel.item.excerpt.clone());
                    mat_card = mat_card.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(p.fg2))
                            .child(format!("미리보기 · {} — {preview_text}", sel.item.title)),
                    );
                }
                body = body.child(mat_card);

                let mut harness_card =
                    crate::parity_panels::render_harness_progress_panel(&self.harness_panel, p);
                if let Some(list) = &self.harness_panel.list {
                    for (r_ix, run) in list.runs.iter().enumerate() {
                        let rid = run.run_id.clone();
                        let h_serial = self.harness_panel.serial;
                        harness_card = harness_card.child(
                            page_button(("harness-run", r_ix), format!("상세 · {rid}"), p)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(cb) = this.on_load_harness_progress_detail.as_ref()
                                    {
                                        cb(rid.clone(), h_serial);
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                }
                if let Some(sel) = &self.harness_panel.selected {
                    harness_card = harness_card.child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(p.fg2))
                            .child(format!(
                                "선택 실행: {} · {} ({})",
                                sel.run_id, sel.provider, sel.state
                            )),
                    );
                }
                body = body.child(harness_card);
            }
            Some(PageView::Expired | PageView::Failed(_)) => {
                let expired = matches!(view.result, Some(PageView::Expired));
                let text = match &view.result {
                    Some(PageView::Expired) => "표시 유효 시간이 지났습니다.".to_owned(),
                    Some(PageView::Failed(Some(410))) => {
                        "자료가 만료되거나 철회되었습니다 (HTTP 410).".to_owned()
                    }
                    Some(PageView::Failed(Some(401 | 403))) => {
                        "권한이 없어 미리보기를 열 수 없습니다.".to_owned()
                    }
                    Some(PageView::Failed(Some(status))) => {
                        format!("미리보기를 열 수 없습니다 (HTTP {status}).")
                    }
                    _ => "자료 내용과 연결 상태를 확인해 주세요.".to_owned(),
                };
                heading = if expired {
                    "미리보기 만료"
                } else {
                    "표시 차단 · 오류"
                };
                let id = view.page_id.clone();
                let color = if expired { p.needs } else { p.failed };
                badge_color = color;
                badge = Some(if expired {
                    "expired".to_owned()
                } else {
                    "error".to_owned()
                });
                body =
                    body.child(
                        div()
                            .bg(p.tint_bg(color))
                            .rounded(px(radius::LG))
                            .p(px(space::S3U))
                            .text_color(rgb(color))
                            .child(text),
                    )
                    .child(actions.child(
                        page_button("pages-retry", "다시 시도", p).on_click(cx.listener(
                            move |this, _, window, cx| this.open_pages(id.clone(), window, cx),
                        )),
                    ));
            }
            Some(PageView::Preview(preview)) => {
                heading = "StoredPage · 저장 대시보드 블록 뷰";
                badge = Some(preview.source_kind.clone());
                let mut meta = format!(
                    "{} · 버전 v{} · 읽기 전용",
                    self.active_bot_title().unwrap_or_default(),
                    preview.version
                );
                if let Some(remaining) = preview.remaining() {
                    let secs = remaining.as_secs();
                    meta.push_str(&format!(" · 잔여 유효 {}분 {}초", secs / 60, secs % 60));
                }
                body = body.child(
                    render_wrap_row_between()
                        .child(
                            render_fill_column_sm()
                                .gap(px(space::S0_5U))
                                .min_w(px(stored_page_layout::TITLE_MIN_WIDTH))
                                .max_w_full()
                                .child(
                                    div()
                                        .text_size(px(type_scale::TITLE))
                                        .font_weight(FontWeight::BOLD)
                                        .child(preview.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .text_color(rgb(p.fg2))
                                        .child(meta),
                                ),
                        )
                        .child(actions),
                );
                if preview.source_kind == "html_subset" {
                    let show_raw = view.html_show_raw;
                    let expanded = view.html_expanded;
                    let html_card = render_html_result_card(
                        &preview.title,
                        &preview.raw_content,
                        preview.html_preview.as_ref(),
                        show_raw,
                        expanded,
                        p,
                        cx,
                    );
                    if expanded {
                        return div().size_full().child(
                            div()
                                .id("html-result-expanded-overlay")
                                .size_full()
                                .flex()
                                .flex_col()
                                .bg(rgb(p.bg))
                                .p(px(space::S4U))
                                .on_key_down(cx.listener(
                                    |this, event: &gpui::KeyDownEvent, _, cx| {
                                        if event.keystroke.key == "escape"
                                            && let Some(viewer) = this.page_viewer.as_mut()
                                            && viewer.html_expanded
                                        {
                                            viewer.html_expanded = false;
                                            cx.notify();
                                        }
                                    },
                                ))
                                .child(
                                    div()
                                        .id("html-result-expanded-scroll")
                                        .flex_1()
                                        .min_h_0()
                                        .overflow_y_scroll()
                                        .child(html_card),
                                ),
                        );
                    }
                    body = body.child(html_card);
                } else if !preview.content.is_empty() {
                    body = body.child(preview.content.clone());
                }
                if preview.source_kind != "html_subset"
                    && preview.cards.is_empty()
                    && preview.content.is_empty()
                {
                    body = body.child("아직 표시할 내용이 없습니다.");
                }
                let mut index = 0;
                for pair in preview
                    .cards
                    .chunk_by(|a, b| a.kind != "DataTable" && b.kind != "DataTable")
                {
                    for group in pair.chunks(if wide && pair[0].kind != "DataTable" {
                        2
                    } else {
                        1
                    }) {
                        body = body.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_shrink_0()
                                .gap(px(space::S3U))
                                .children(group.iter().map(|card| {
                                    let card_index = index;
                                    index += 1;
                                    let nav = Self::slide_navigation(view, card_index, card);
                                    render_card(card, view.slides.visible(card_index, card), nav, p)
                                })),
                        );
                    }
                }
            }
        }
        let title = render_wrap_row_between()
            .text_size(px(type_scale::H2))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(p.fg))
            .child(heading)
            .when_some(badge, |d, t| d.child(page_badge(t, badge_color, p)));
        div().size_full().child(
            div()
                .id(("pages-scroll", view.serial as usize))
                .size_full()
                .overflow_y_scroll()
                .child(crate::ui_components::render_workspace_content(
                    crate::theme::workspace_content::REPORT,
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(crate::theme::workspace_content::REPORT_HEADER_GAP))
                        .child(title)
                        .child(body),
                )),
        )
    }
}

fn render_html_result_card(
    title: &str,
    raw_source: &str,
    html_preview: Option<&HtmlResultPreview>,
    show_raw: bool,
    expanded: bool,
    p: &ThemePalette,
    cx: &mut Context<BotsPane>,
) -> gpui::Stateful<gpui::Div> {
    let label = if title.trim().is_empty() {
        "HTML 결과"
    } else {
        title
    };
    let preview_btn = page_button(
        if expanded {
            "html-result-expanded-preview"
        } else {
            "html-result-mode-preview"
        },
        "미리 보기",
        p,
    )
    .when(!show_raw, |b| {
        b.bg(p.selected_surface()).text_color(rgb(p.fg))
    })
    .on_click(cx.listener(|this, _, _, cx| {
        if let Some(viewer) = this.page_viewer.as_mut() {
            viewer.html_show_raw = false;
            cx.notify();
        }
    }));
    let raw_btn = page_button(
        if expanded {
            "html-result-expanded-raw"
        } else {
            "html-result-mode-raw"
        },
        "원문",
        p,
    )
    .when(show_raw, |b| {
        b.bg(p.selected_surface()).text_color(rgb(p.fg))
    })
    .on_click(cx.listener(|this, _, _, cx| {
        if let Some(viewer) = this.page_viewer.as_mut() {
            viewer.html_show_raw = true;
            cx.notify();
        }
    }));
    let zoom_btn = page_button(
        if expanded {
            "html-result-expanded-close"
        } else {
            "html-result-expand-btn"
        },
        if expanded { "닫기" } else { "확대" },
        p,
    )
    .on_click(cx.listener(move |this, _, _, cx| {
        if let Some(viewer) = this.page_viewer.as_mut() {
            viewer.html_expanded = !expanded;
            cx.notify();
        }
    }));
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
            .id("html-result-raw")
            .w_full()
            .max_h(px(if expanded {
                stored_page_layout::GRID_MIN - stored_page_layout::PREVIEW_FRAME_MIN
            } else {
                stored_page_layout::PREVIEW_FRAME_MIN + stored_page_layout::PREVIEW_FRAME_MIN
            }))
            .overflow_y_scroll()
            .p(px(space::S3_5U))
            .font_family(crate::theme::MONO_FONT_FAMILY)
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
                    body = body.child(render_html_preview_node(idx, node, p));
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
        .id(if expanded {
            "html-result-card-expanded"
        } else {
            "html-result-card"
        })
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

fn render_html_preview_node(
    idx: usize,
    node: &HtmlPreviewNode,
    p: &ThemePalette,
) -> gpui::AnyElement {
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
            .border_l(px(crate::theme::border::FOCUS))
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
            .font_family(crate::theme::MONO_FONT_FAMILY)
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
                            div()
                                .min_w(px(space::S9U))
                                .flex_1()
                                .px(px(space::S3U))
                                .py(px(space::S2U))
                                .text_size(px(type_scale::UI))
                                .when(col_idx == 0 && !headers.is_empty(), |d| {
                                    d.font_weight(FontWeight::MEDIUM).text_color(rgb(p.fg))
                                })
                                .when(col_idx > 0 || headers.is_empty(), |d| {
                                    d.text_color(rgb(p.fg2))
                                })
                                .child(cell.clone())
                        })),
                );
            }
            div()
                .id(("html-result-table-scroll", idx))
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
            .h(px(crate::theme::border::HAIRLINE))
            .bg(rgba(p.line))
            .into_any_element(),
    }
}

fn page_badge(label: String, color: u32, p: &ThemePalette) -> gpui::Div {
    div()
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .rounded_full()
        .px(px(space::S2U))
        .py(px(space::S1U))
        .text_color(rgb(color))
        .bg(p.tint_bg(color))
        .child(label)
}

fn render_card(
    card: &PageCard,
    rows: &[Vec<String>],
    nav: Option<gpui::Div>,
    p: &ThemePalette,
) -> gpui::Div {
    let mut panel = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(space::S1_5U))
        .py(px(space::S2_5U))
        .when(
            matches!(card.kind.as_str(), "SvgChart" | "SlideDeck"),
            |card| {
                card.pb(px(space::S4U))
                    .gap(px(space::S2U + crate::theme::border::HAIRLINE))
            },
        )
        .px(px(space::S3_5U))
        .rounded(px(radius::LG))
        .bg(rgb(p.bg))
        .border_1()
        .border_color(rgba(p.line))
        .child(
            render_wrap_row_between()
                .font_weight(FontWeight::BOLD)
                .child(card.title.clone())
                .child(page_badge(card.kind.clone(), p.fg2, p)),
        );
    match card.kind.as_str() {
        "SvgChart" => {
            let max = card
                .rows
                .iter()
                .filter_map(|r| r[1].parse::<f64>().ok())
                .map(f64::abs)
                .fold(0.0, f64::max);
            let mut bars = render_wrap_row()
                .justify_center()
                .items_end()
                .min_h(px(stored_page_layout::PREVIEW_FRAME_MIN))
                .p(px(space::S3U))
                .border_1()
                .border_color(rgba(p.line))
                .bg(rgb(p.s1))
                .rounded(px(radius::LG));
            for (idx, item) in card.rows.iter().enumerate() {
                let value = item[1].parse::<f64>().unwrap_or_default();
                let relative = if max > 0.0 {
                    (value.abs() / max) as f32
                } else {
                    0.0
                };
                let color = if value < 0.0 {
                    rgb(p.failed)
                } else {
                    match card.rows.len() - idx {
                        1 => rgb(p.done),
                        2 => rgb(p.running),
                        3 => p.selected_surface(),
                        _ => rgb(p.s2),
                    }
                };
                bars = bars.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .max_w_full()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .rounded(px(radius::XS))
                                .bg(color)
                                .w(px(space::S7U + space::S1U))
                                .h(px(relative * stored_page_layout::CHART_MAX_HEIGHT)),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .child(format!("{} {}", item[0], item[1])),
                        ),
                );
            }
            panel.child(bars)
        }
        "KpiGrid" => {
            let mut group = render_wrap_row();
            for item in &card.rows {
                group = group.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(stored_page_layout::COLUMN_MIN_WIDTH))
                        .gap(px(space::S0_5U))
                        .px(px(space::S3U))
                        .py(px(space::S2_5U))
                        .rounded(px(radius::LG))
                        .bg(rgb(p.s1))
                        .border_1()
                        .border_color(rgba(p.line))
                        .max_w_full()
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .text_color(rgb(p.fg2))
                                .child(item[0].clone()),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::H2))
                                .font_weight(FontWeight::BOLD)
                                .child(item[1].clone()),
                        ),
                );
            }
            panel.child(group)
        }
        "Callout" => panel.gap(px(stored_page_layout::CALLOUT_HEADER_GAP)).child(
            div()
                .rounded(px(radius::LG))
                .bg(p.selected_surface())
                .text_color(p.selected_ink())
                .border(px(crate::theme::border::HAIRLINE))
                .border_color(p.tint_border(p.running))
                .px(px(space::S3U))
                .py(px(space::S2_5U))
                .line_height(px(type_scale::LH_BODY))
                .child(card.rows[0][0].clone()),
        ),
        "DataTable" => {
            let mut table = div()
                .flex()
                .flex_col()
                .rounded(px(radius::MD))
                .border_1()
                .border_color(rgba(p.line));
            for (n, row) in card.rows.iter().enumerate() {
                table = table.child(
                    div()
                        .flex()
                        .w_full()
                        .flex_wrap()
                        .gap(px(space::S2U))
                        .when(n + 1 < card.rows.len(), |r| {
                            r.border_b_1().border_color(rgba(p.line))
                        })
                        .px(px(space::S2U))
                        .py(px(space::S2U - crate::theme::border::HAIRLINE))
                        .text_size(px(type_scale::UI))
                        .bg(rgb(p.s1))
                        .when(n == 0, |d| {
                            d.rounded_t(px(radius::MD - crate::theme::border::HAIRLINE))
                                .bg(rgb(p.s2))
                                .font_weight(FontWeight::BOLD)
                        })
                        .when(n + 1 == card.rows.len(), |d| {
                            d.rounded_b(px(radius::MD - crate::theme::border::HAIRLINE))
                        })
                        .children(row.iter().map(|cell| {
                            div()
                                .min_w(px(stored_page_layout::COLUMN_MIN_WIDTH))
                                .max_w_full()
                                .flex_1()
                                .child(cell.clone())
                        })),
                );
            }
            panel.child(table)
        }
        _ => {
            let mut nav = nav;
            for (n, row) in rows.iter().enumerate() {
                let mut entry = div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .p(px(space::S3U))
                    .when(nav.is_some(), |d| {
                        d.pt(px(space::S1_5U))
                            .min_h(px(stored_page_layout::PREVIEW_FRAME_MIN))
                    })
                    .border_1()
                    .border_color(rgba(p.line))
                    .rounded(px(radius::MD))
                    .bg(rgb(p.s1))
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .child(nav.take().unwrap_or_else(|| {
                        div().font_weight(FontWeight::SEMIBOLD).child(format!(
                            "{} / {} · {}",
                            n + 1,
                            rows.len(),
                            row[0]
                        ))
                    }))
                    .child(row[1].clone());
                if let Some(caption) = row.get(2).filter(|s| !s.is_empty()) {
                    entry = entry.child(
                        div()
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(p.fg2))
                            .child(caption.clone()),
                    );
                }
                panel = panel.child(entry);
            }
            panel
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slide_selection_clamps_the_visible_row_label_and_both_directions_after_shrink() {
        for (forward, expected) in [(true, 0), (false, 1)] {
            let mut cards = [PageCard {
                kind: "SlideDeck".to_owned(),
                title: String::new(),
                rows: (1..=5).map(|n| vec![n.to_string()]).collect(),
            }];
            let mut slides = SlideSelection::default();
            slides.step(0, &cards, false);
            assert_eq!(
                slides.position_label(0, &cards[0]).as_deref(),
                Some("5 / 5")
            );
            cards[0].rows.truncate(3);
            assert_eq!(slides.visible(0, &cards[0]), &cards[0].rows[2..]);
            assert_eq!(
                slides.position_label(0, &cards[0]).as_deref(),
                Some("3 / 3")
            );
            slides.step(0, &cards, forward);
            assert_eq!(
                slides.visible(0, &cards[0]),
                &cards[0].rows[expected..=expected]
            );
            assert_eq!(
                slides.position_label(0, &cards[0]),
                Some(format!("{} / 3", expected + 1))
            );
            cards[0].rows.truncate(1);
            assert_eq!(slides.visible(0, &cards[0]), cards[0].rows);
            assert_eq!(
                slides.position_label(0, &cards[0]).as_deref(),
                Some("1 / 1")
            );
            cards[0].rows.clear();
            assert_eq!(slides.position_label(0, &cards[0]), None);
            assert!(slides.visible(0, &cards[0]).is_empty());
        }
    }

    #[test]
    fn slide_selection_omits_navigation_on_empty_decks() {
        let mut cards = [PageCard {
            kind: "SlideDeck".to_owned(),
            title: String::new(),
            rows: vec![],
        }];
        let mut slides = SlideSelection::default();
        slides.step(0, &cards, false);
        assert_eq!(slides.position_label(0, &cards[0]), None);
        assert!(slides.visible(0, &cards[0]).is_empty());
        cards[0].rows.push(vec!["개요".to_owned()]);
        assert_eq!(
            slides.position_label(0, &cards[0]).as_deref(),
            Some("1 / 1")
        );
    }

    #[test]
    fn slide_selection_menu_separates_equal_titles_and_ignores_static_cards() {
        let mut deck = PageCard {
            kind: "SlideDeck".into(),
            title: "공유".into(),
            rows: vec![vec!["첫 장".into()], vec!["둘째 장".into()]],
        };
        let mut cards = vec![
            deck.clone(),
            PageCard {
                kind: "DataTable".into(),
                ..deck.clone()
            },
            deck.clone(),
        ];
        deck.rows.truncate(1);
        cards.push(deck.clone());
        deck.rows.clear();
        cards.push(deck);
        let mut slides = SlideSelection::default();
        let entries = slides.actions(&cards);
        assert_eq!(entries.len(), 4);
        assert_ne!(entries[0].2, entries[2].2);
        let (index, forward, _) = entries[3];
        slides.step(index, &cards, forward);
        assert_eq!(slides.active(0, &cards[0]), Some(0));
        assert_eq!(slides.active(2, &cards[2]), Some(1));
        assert!(slides.actions(&cards)[3].2.contains("2 / 2"));
    }

    #[test]
    fn slide_selection_is_local_to_each_deck_and_leaves_other_cards_intact() {
        let deck = PageCard {
            kind: "SlideDeck".to_owned(),
            title: String::new(),
            rows: vec![vec!["첫 장".to_owned()], vec!["둘째 장".to_owned()]],
        };
        let cards = [
            deck.clone(),
            deck.clone(),
            PageCard {
                kind: "TabsCssOnly".to_owned(),
                ..deck
            },
        ];
        let mut slides = SlideSelection::default();
        assert_eq!(slides.visible(0, &cards[0]), &cards[0].rows[..1]);
        slides.step(0, &cards, true);
        assert_eq!(slides.visible(0, &cards[0]), &cards[0].rows[1..]);
        assert_eq!(slides.visible(1, &cards[1]), &cards[1].rows[..1]);
        slides.step(0, &cards, true);
        assert_eq!(slides.active(0, &cards[0]), Some(0));
        slides.step(0, &cards, false);
        assert_eq!(slides.active(0, &cards[0]), Some(1));
        slides.step(2, &cards, true);
        assert_eq!(slides.visible(2, &cards[2]), cards[2].rows);
    }

    fn sample_preview() -> PageView {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind stub server");
        let port = listener.local_addr().expect("stub addr").port();
        let body = serde_json::json!({
            "page": {
                "botId": "bot-1",
                "pageId": "page-1",
                "title": "제목",
                "sourceKind": "page_blocks_v1",
                "currentVersion": 1,
                "revokedAt": null,
                "expiresAt": null,
                "compilerVersion": "v1"
            },
            "bundle": {
                "pageId": "page-1",
                "title": "제목",
                "sourceKind": "page_blocks_v1",
                "cspHeader": "default-src 'none'; sandbox",
                "content": "본문",
                "blocks": [],
                "dataSnapshot": {}
            }
        })
        .to_string();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .expect("write response");
        });
        let client = desk_protocol::DeskClient::new(
            desk_protocol::DeskConfig::new(format!("http://127.0.0.1:{port}"), "test-token")
                .expect("config"),
        )
        .expect("client");
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        let view = rt.block_on(client.read_bot_pages("bot-1", Some("page-1")));
        handle.join().expect("join stub server");
        assert!(matches!(view, PageView::Preview(_)), "{view:?}");
        view
    }

    #[test]
    fn revoke_success_closes_open_page_even_after_reload_bumps_serial() {
        let mut page_serial = 2u64;
        let mut viewer = Viewer {
            serial: 2,
            page_id: Some("page-1".to_owned()),
            result: Some(sample_preview()),
            timer: None,
            slides: SlideSelection::default(),
            html_show_raw: false,
            html_expanded: false,
        };
        assert_eq!(
            apply_page_revoked(&mut viewer, &mut page_serial, "other-page", 1, Ok(())),
            Ok(false)
        );
        assert!(matches!(viewer.result, Some(PageView::Preview(_))));
        assert_eq!(
            apply_page_revoked(
                &mut viewer,
                &mut page_serial,
                "page-1",
                1,
                Err("stale failure".to_owned())
            ),
            Ok(false)
        );
        assert!(matches!(viewer.result, Some(PageView::Preview(_))));
        assert_eq!(
            apply_page_revoked(&mut viewer, &mut page_serial, "page-1", 1, Ok(())),
            Ok(true)
        );
        assert_eq!(page_serial, 3);
        assert_eq!(viewer.serial, 3);
        assert!(matches!(viewer.result, Some(PageView::Failed(Some(410)))));
        assert_eq!(
            apply_page_revoked(
                &mut viewer,
                &mut page_serial,
                "page-1",
                3,
                Err("current failure".to_owned())
            ),
            Err("current failure".to_owned())
        );
    }

    #[test]
    fn escape_collapses_html_expanded_before_closing_page_viewer() {
        let mut viewer = Viewer {
            serial: 1,
            page_id: Some("page-1".to_owned()),
            result: Some(sample_preview()),
            timer: None,
            slides: SlideSelection::default(),
            html_show_raw: true,
            html_expanded: true,
        };
        assert!(viewer.dismiss_on_escape());
        assert!(!viewer.html_expanded);
        assert!(viewer.html_show_raw);
        assert!(!viewer.dismiss_on_escape());
    }

    #[test]
    fn unreachable_reload_hides_unverified_preview_but_preserves_revoked_and_expired() {
        let mut preview_viewer = Viewer {
            serial: 1,
            page_id: Some("page-1".to_owned()),
            result: Some(sample_preview()),
            timer: None,
            slides: SlideSelection::default(),
            html_show_raw: false,
            html_expanded: false,
        };
        assert!(apply_page_result(
            &mut preview_viewer,
            PageView::Failed(None)
        ));
        assert!(matches!(
            preview_viewer.result,
            Some(PageView::Failed(None))
        ));

        let mut preview_503 = Viewer {
            serial: 1,
            page_id: Some("page-1".to_owned()),
            result: Some(sample_preview()),
            timer: None,
            slides: SlideSelection::default(),
            html_show_raw: false,
            html_expanded: false,
        };
        assert!(apply_page_result(
            &mut preview_503,
            PageView::Failed(Some(503))
        ));
        assert!(matches!(
            preview_503.result,
            Some(PageView::Failed(Some(503)))
        ));

        for terminal in [PageView::Failed(Some(410)), PageView::Expired] {
            for failure in [PageView::Failed(None), PageView::Failed(Some(502))] {
                let expected_revoked = matches!(terminal, PageView::Failed(Some(410)));
                let mut viewer = Viewer {
                    serial: 1,
                    page_id: Some("page-1".to_owned()),
                    result: Some(terminal.clone()),
                    timer: None,
                    slides: SlideSelection::default(),
                    html_show_raw: false,
                    html_expanded: false,
                };
                assert!(!apply_page_result(&mut viewer, failure));
                if expected_revoked {
                    assert!(matches!(viewer.result, Some(PageView::Failed(Some(410)))));
                } else {
                    assert!(matches!(viewer.result, Some(PageView::Expired)));
                }
            }
        }
    }
}
