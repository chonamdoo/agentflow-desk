use super::*;
use crate::bots_pane::LayoutProbe;
use crate::theme::recovery_layout;
use crate::theme::{space, type_scale};
use crate::ui_components::render_composer_hint_chip;

const EARLIER_DRAFT_PILL_KEYS: [&str; 4] = [
    "thread-earlier-draft-pill-0",
    "thread-earlier-draft-pill-1",
    "thread-earlier-draft-pill-2",
    "thread-earlier-draft-pill-3",
];

fn measured(probe: Option<&LayoutProbe>, key: &'static str, child: impl IntoElement) -> Div {
    div()
        .w_full()
        .min_w_0()
        .when_some(probe.cloned(), |el, probe| {
            el.on_children_prepainted(move |bounds, _, _| {
                if let Some(bound) = bounds.first() {
                    probe.lock().expect("layout probe").insert(key, *bound);
                }
            })
        })
        .child(child)
}

impl ThreadPane {
    pub(super) fn render_send_recoveries(
        &self,
        palette: &'static ThemePalette,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.send_ready
            || (self.outbox.entries.is_empty()
                && (!self.new_task_draft || self.saved_inputs.is_empty()))
        {
            return None;
        }
        let active = self.outbox.active.as_ref()?;
        let mut cards = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(gpui::px(space::S1U))
            .pb(px(space::S1U));
        let mut count = 0;
        let probe = self.layout_probe.as_ref();
        if self.new_task_draft {
            let mut drafts = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(gpui::px(space::S2U))
                .when_some(probe.cloned(), |el, probe| {
                    el.on_children_prepainted(move |bounds, _, _| {
                        let mut map = probe.lock().expect("layout probe");
                        for (idx, bound) in bounds.iter().copied().enumerate() {
                            if let Some(key) = EARLIER_DRAFT_PILL_KEYS.get(idx) {
                                map.insert(key, bound);
                            }
                        }
                    })
                });
            let mut draft_count = 0;
            for (origin, saved) in &self.saved_inputs {
                let Chat::New(id) = origin.chat else { continue };
                if origin.server != active.server || saved.project != self.draft_project {
                    continue;
                }
                let label = if saved.composer.text().is_empty() && saved.files.is_empty() {
                    "이전 전송 확인"
                } else {
                    "이전 초안 열기"
                };
                let pill = if draft_count == 0 {
                    div()
                        .flex_shrink_0()
                        .when_some(probe.cloned(), |el, probe| {
                            el.on_children_prepainted(move |bounds, _, _| {
                                if let Some(pill) = bounds.first().copied() {
                                    probe
                                        .lock()
                                        .expect("layout probe")
                                        .insert("thread-earlier-draft-pill", pill);
                                }
                            })
                        })
                        .child(render_composer_hint_chip(palette, label))
                } else {
                    div()
                        .flex_shrink_0()
                        .child(render_composer_hint_chip(palette, label))
                };
                drafts = drafts.child(
                    div()
                        .id(("earlier-unsent-draft", id))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(gpui::px(space::S1U))
                        .cursor_pointer()
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            if pane.reopen_draft(id) {
                                cx.notify();
                            }
                        }))
                        .child(pill)
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg3))
                                .whitespace_nowrap()
                                .child(format!("#{id}")),
                        ),
                );
                draft_count += 1;
                count += 1;
            }
            if draft_count > 0 {
                cards = cards.child(measured(probe, "thread-earlier-draft-row", drafts));
            }
        }
        for entry in self.outbox.entries.values() {
            let intent = &entry.intent;
            let Some(failure) = entry.failure.as_ref() else {
                continue;
            };
            if active != &intent.origin {
                continue;
            }
            let id = intent.id;
            let mut card = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(gpui::px(space::S1U))
                .p(gpui::px(space::S2U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(gpui::px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg));
            card = card.child(measured(
                probe,
                "thread-recovery-reason",
                div()
                    .id(("unsent-reason", id))
                    .w_full()
                    .max_h(px(recovery_layout::FIELD_MAX_HEIGHT_PX))
                    .overflow_y_scroll()
                    .child(failure.reason().to_owned()),
            ));
            if !intent.content.text.is_empty() {
                card = card.child(measured(
                    probe,
                    "thread-recovery-message",
                    div()
                        .id(("unsent-body", id))
                        .w_full()
                        .max_h(px(recovery_layout::FIELD_MAX_HEIGHT_PX))
                        .overflow_y_scroll()
                        .child(intent.content.text.clone()),
                ));
            }
            if !intent.content.files.is_empty() {
                let selection = &intent.content.files;
                let expanded = self.expanded_send_files == Some(id);
                let mut files = div()
                    .id(("unsent-files", id))
                    .w_full()
                    .max_h(px(recovery_layout::FIELD_MAX_HEIGHT_PX))
                    .overflow_y_scroll()
                    .text_color(rgb(palette.fg2));
                if selection.len() == 1 || expanded {
                    files = files.children(
                        selection
                            .iter()
                            .map(|file| div().w_full().child(file.name.clone())),
                    );
                } else {
                    files = files
                        .cursor_pointer()
                        .on_click(cx.listener(move |pane, _, _, cx| {
                            pane.expanded_send_files = Some(id);
                            cx.notify();
                        }))
                        .child(format!(
                            "{} 외 {}개 · 파일 목록 보기",
                            selection[0].name,
                            selection.len() - 1
                        ));
                }
                card = card.child(measured(probe, "thread-recovery-file", files));
            }
            let label = match failure {
                SendFailure::Files(_) => "파일 다시 선택해 보내기",
                SendFailure::Unknown => "기록 확인 후 닫기",
                _ => "다시 보내기",
            };
            let is_install_origin = matches!(failure, SendFailure::InstallOriginUnknown);
            let mut action_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(gpui::px(space::S1_5U));
            if is_install_origin {
                action_row = action_row.child(
                    div()
                        .id(("recover-install-origin", id))
                        .flex()
                        .cursor_pointer()
                        .on_click(cx.listener(|pane, _, _, cx| {
                            pane.open_install_origin_recovery(cx);
                        }))
                        .child(render_composer_hint_chip(palette, "설치 출처 확인")),
                );
            }
            let action = action_row.child(
                div()
                    .id(("recover-chat-send", id))
                    .flex()
                    .cursor_pointer()
                    .on_click(cx.listener(move |pane, _, _, cx| pane.recover_send(id, cx)))
                    .child(render_composer_hint_chip(palette, label)),
            );
            cards = cards.child(measured(
                probe,
                "thread-recovery-row",
                card.child(measured(probe, "thread-recovery-action", action)),
            ));
            count += 1;
        }
        (count != 0).then(|| {
            div()
                .id("thread-unsent")
                .w_full()
                .min_h_0()
                .max_h(px(recovery_layout::LIST_MAX_HEIGHT_PX))
                .overflow_y_scroll()
                .px(gpui::px(space::S3_5U))
                .pt(px(space::S3U))
                .child(cards)
                .into_any_element()
        })
    }
}
