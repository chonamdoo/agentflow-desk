use super::*;
use crate::theme::type_scale;
use crate::ui_components::{
    build_room_hint_tooltip, render_primary_button, render_surface_card_column,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const TITLE: &str = "새 대화에서 이어졌어요";
pub(crate) const BODY: &str =
    "마지막에 보낸 말은 새 대화로 이어졌어요. 여기 있던 대화와 쓰던 글은 그대로 남아 있어요.";
const OPEN: &str = "열기";
const OPEN_NAME: &str = "새 대화 열기";
pub(crate) const OPEN_ID: &str = "thread-moved-chat-open";

pub(crate) type OpenMovedChat = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Default)]
pub(super) struct MovedChats {
    newest: BTreeMap<Origin, String>,
    unlisted: BTreeSet<String>,
    open: Option<OpenMovedChat>,
}

pub(crate) struct MovedSend {
    pub from: Arc<str>,
    pub intent: Option<Arc<SendIntent>>,
    pub stop: bool,
}

impl MovedChats {
    pub(super) fn forget(&mut self, origin: &Origin) {
        self.newest.remove(origin);
    }

    fn record(&mut self, origin: Origin, to: &str) {
        self.newest.insert(origin, to.to_owned());
        self.unlisted.insert(to.to_owned());
    }

    fn target(&self, origin: &Origin) -> Option<&str> {
        self.newest.get(origin).map(String::as_str)
    }

    fn leads(&self, server: &Arc<str>, from: &str, to: &str) -> bool {
        let mut at = from;
        for _ in 0..self.newest.len() {
            let origin = Origin {
                server: Arc::clone(server),
                chat: Chat::Existing(Arc::from(at)),
            };
            let Some(next) = self.target(&origin) else {
                return false;
            };
            if next == to {
                return true;
            }
            at = next;
        }
        false
    }
}

impl ThreadPane {
    pub(crate) fn set_on_open_moved_chat(&mut self, open: OpenMovedChat) {
        self.moved_chats.open = Some(open);
    }

    pub(crate) fn moved_chat(&self) -> Option<&str> {
        self.moved_chats.target(self.outbox.active.as_ref()?)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn expect_listing(&mut self, id: &str) {
        self.moved_chats.unlisted.insert(id.to_owned());
    }

    pub(crate) fn note_listed<'a>(&mut self, ids: impl Iterator<Item = &'a str>) {
        for id in ids {
            self.moved_chats.unlisted.remove(id);
        }
    }

    pub(crate) fn awaits_listing(&self, id: &str) -> bool {
        self.moved_chats.unlisted.contains(id)
    }

    pub(crate) fn chat_leads_to(&self, from: &str, to: &str) -> bool {
        self.send_server
            .as_ref()
            .is_some_and(|server| self.moved_chats.leads(server, from, to))
    }

    pub(crate) fn finish_moved_send(
        &mut self,
        id: u64,
        to: &str,
        cx: &mut Context<Self>,
    ) -> Option<MovedSend> {
        let origin = self.outbox.entries.get(&id)?.intent.origin.clone();
        let Chat::Existing(from) = &origin.chat else {
            return None;
        };
        let from = Arc::clone(from);
        let stop = self.outbox.active.as_ref() == Some(&origin)
            && std::mem::take(&mut self.pending_stop_after_send);
        let intent = self.finish_send(id, Ok(()), cx);
        self.moved_chats.record(origin, to);
        if intent.is_some() {
            self.reset_working_tracking();
            self.sync_working_timer(cx);
        }
        cx.notify();
        Some(MovedSend {
            from,
            stop: stop && intent.is_some(),
            intent,
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn waits_for_answer(&self) -> bool {
        self.is_turn_active()
    }

    pub(super) fn render_moved_chat(&self, palette: &'static ThemePalette) -> Option<AnyElement> {
        let to = self.moved_chat()?.to_owned();
        let open = self.moved_chats.open.clone();
        let button = render_primary_button(OPEN_ID, OPEN, palette, true)
            .tab_index(0)
            .tooltip(build_room_hint_tooltip(OPEN_NAME, palette))
            .on_click(move |_, _, _| {
                if let Some(open) = &open {
                    open(to.clone());
                }
            });
        let parts = ["thread-moved-chat-title", "thread-moved-chat-body"];
        let probe = self.layout_probe.clone();
        let card = render_surface_card_column(palette)
            .min_w_0()
            .when_some(self.layout_probe.clone(), |card, probe| {
                card.on_children_prepainted(move |bounds, _, _| {
                    probe
                        .lock()
                        .expect("layout probe")
                        .extend(parts.into_iter().zip(bounds));
                })
            })
            .child(
                div()
                    .w_full()
                    .text_size(px(type_scale::BODY))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(TITLE),
            )
            .child(
                div()
                    .w_full()
                    .text_size(px(type_scale::BODY))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg2))
                    .child(BODY),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .when_some(probe, |row, probe| {
                        row.on_children_prepainted(move |bounds, _, _| {
                            if let Some(button) = bounds.first() {
                                probe.lock().expect("layout probe").insert(OPEN_ID, *button);
                            }
                        })
                    })
                    .child(button),
            );
        Some(
            div()
                .w_full()
                .flex_shrink_0()
                .pt(px(space::S2U))
                .bg(rgb(palette.bg))
                .child(centered_reading_row(
                    div()
                        .w_full()
                        .when_some(self.layout_probe.clone(), |row, probe| {
                            row.on_children_prepainted(move |bounds, _, _| {
                                if let Some(card) = bounds.first() {
                                    probe
                                        .lock()
                                        .expect("layout probe")
                                        .insert("thread-moved-chat", *card);
                                }
                            })
                        })
                        .child(card),
                ))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
#[path = "moved_chat_tests.rs"]
mod tests;
