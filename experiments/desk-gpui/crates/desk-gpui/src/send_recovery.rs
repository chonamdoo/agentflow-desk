use super::*;
use crate::bots_pane::LayoutProbe;
use crate::ui_components::render_composer_hint_chip;

fn measured(probe: Option<&LayoutProbe>, key: &'static str, child: impl IntoElement) -> Div {
    div().w_full().min_w_0().when_some(probe.cloned(), |el, probe| {
        el.on_children_prepainted(move |bounds, _, _| {
            if let Some(bound) = bounds.first() { probe.lock().expect("layout probe").insert(key, *bound); }
        })
    }).child(child)
}

impl ThreadPane {
    pub(super) fn render_send_recoveries(&self, palette: &'static ThemePalette, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.send_ready || (self.outbox.entries.is_empty() && (!self.new_task_draft || self.saved_inputs.is_empty())) { return None; }
        let active = self.outbox.active.as_ref()?;
        let mut cards = div().w_full().flex().flex_col().gap_1();
        let mut count = 0;
        if self.new_task_draft {
            for (origin, saved) in &self.saved_inputs {
                let Chat::New(id) = origin.chat else { continue };
                if origin.server != active.server || saved.project != self.draft_project { continue; }
                let label = if saved.composer.text().is_empty() && saved.files.is_empty() { "이전 전송 확인" } else { "이전 초안 열기" };
                cards = cards.child(div().id(("earlier-unsent-draft", id)).flex().items_center().gap_1().cursor_pointer()
                    .on_click(cx.listener(move |pane, _, _, cx| { if pane.reopen_draft(id) { cx.notify(); } }))
                    .child(render_composer_hint_chip(palette, label)).child(format!("#{id}")));
                count += 1;
            }
        }
        for entry in self.outbox.entries.values() {
            let intent = &entry.intent;
            let Some(failure) = entry.failure.as_ref() else { continue };
            if active != &intent.origin { continue; }
            let id = intent.id;
            let probe = self.layout_probe.as_ref();
            let mut card = div().w_full().min_w_0().flex().flex_col().gap_1().p_2()
                .rounded(px(radius::SM)).bg(rgb(palette.s2)).border_1().border_color(rgba(palette.line))
                .text_xs().text_color(rgb(palette.fg));
            card = card.child(measured(probe, "thread-recovery-reason", div().id(("unsent-reason", id))
                .w_full().max_h(px(44.0)).overflow_y_scroll().child(failure.reason().to_owned())));
            if !intent.content.text.is_empty() {
                card = card.child(measured(probe, "thread-recovery-message", div().id(("unsent-body", id))
                    .w_full().max_h(px(44.0)).overflow_y_scroll().child(intent.content.text.clone())));
            }
            if !intent.content.files.is_empty() {
                let selection = &intent.content.files;
                let expanded = self.expanded_send_files == Some(id);
                let mut files = div().id(("unsent-files", id)).w_full().max_h(px(44.0)).overflow_y_scroll()
                    .text_color(rgb(palette.fg2));
                if selection.len() == 1 || expanded {
                    files = files.children(selection.iter().map(|file| div().w_full().child(file.name.clone())));
                } else {
                    files = files.cursor_pointer().on_click(cx.listener(move |pane, _, _, cx| {
                        pane.expanded_send_files = Some(id);
                        cx.notify();
                    })).child(format!("{} 외 {}개 · 파일 목록 보기", selection[0].name, selection.len() - 1));
                }
                card = card.child(measured(probe, "thread-recovery-file", files));
            }
            let label = match failure {
                SendFailure::Files(_) => "파일 다시 선택해 보내기",
                SendFailure::Unknown => "기록 확인 후 닫기",
                _ => "다시 보내기",
            };
            let action = div().id(("recover-chat-send", id)).flex().cursor_pointer()
                .on_click(cx.listener(move |pane, _, _, cx| pane.recover_send(id, cx)))
                .child(render_composer_hint_chip(palette, label));
            cards = cards.child(measured(probe, "thread-recovery-row", card.child(measured(probe, "thread-recovery-action", action))));
            count += 1;
        }
        (count != 0).then(|| div().id("thread-unsent").w_full().min_h_0().max_h(px(180.0)).overflow_y_scroll().child(cards).into_any_element())
    }
}
