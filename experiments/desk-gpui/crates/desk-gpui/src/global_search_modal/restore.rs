use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{App, Context, Div, ParentElement, StatefulInteractiveElement, Styled, div, px, rgb};

use super::{GlobalSearchModal, matching_entries};
use crate::theme::{ThemePalette, space, type_scale};
use crate::ui_components::render_secondary_button;

pub(crate) type RestoreRequest = Rc<dyn Fn(&str, &mut App)>;

pub(super) struct DirectoryRestore {
    request: RestoreRequest,
    busy: HashSet<String>,
    refused: HashMap<String, &'static str>,
    restored: Option<String>,
}

impl DirectoryRestore {
    pub(super) fn refusal(&self, id: &str) -> Option<&'static str> {
        self.refused.get(id).copied()
    }

    pub(super) fn restored(&self) -> Option<&str> {
        self.restored.as_deref()
    }
}

impl GlobalSearchModal {
    pub(crate) fn allow_restore(&mut self, request: RestoreRequest, cx: &mut Context<Self>) {
        if let Some(directory) = &mut self.directory {
            directory.restore = Some(DirectoryRestore {
                request,
                busy: HashSet::new(),
                refused: HashMap::new(),
                restored: None,
            });
            cx.notify();
        }
    }

    pub(crate) fn restore_entry(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(restore) = self.directory.as_mut().and_then(|d| d.restore.as_mut()) else {
            return;
        };
        if !restore.busy.insert(id.to_string()) {
            return;
        }
        restore.refused.remove(id);
        restore.restored = None;
        let request = Rc::clone(&restore.request);
        request(id, cx);
        cx.notify();
    }

    pub(crate) fn finish_restore(
        &mut self,
        id: &str,
        result: Result<bool, &'static str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let query = self.query_buffer.text().to_string();
        let Some(directory) = &mut self.directory else {
            return false;
        };
        let Some(restore) = &mut directory.restore else {
            return false;
        };
        if !restore.busy.remove(id) {
            return false;
        }
        match result {
            Ok(listed) => {
                if let Some(at) = directory.entries.iter().position(|entry| entry.id == id) {
                    let entry = directory.entries.remove(at);
                    let place = if listed {
                        " 대화 목록에서 열 수 있어요."
                    } else {
                        ""
                    };
                    restore.restored = Some(format!("{} 대화를 되돌렸어요.{place}", entry.title));
                }
                directory.matches = matching_entries(&directory.entries, &query);
                self.selected_index = self
                    .selected_index
                    .min(directory.matches.len().saturating_sub(1));
            }
            Err(reason) => {
                restore.refused.insert(id.to_string(), reason);
            }
        }
        cx.notify();
        true
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn directory_position(&self, id: &str) -> Option<usize> {
        let directory = self.directory.as_ref()?;
        (0..directory.matches.len()).find(|ix| directory.entry(*ix).is_some_and(|e| e.id == id))
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn restore_note(&self, id: &str) -> Option<String> {
        let restore = self.directory.as_ref()?.restore.as_ref()?;
        restore
            .refusal(id)
            .map(str::to_string)
            .or_else(|| restore.restored.clone())
    }

    pub(super) fn render_restore_actions(
        &self,
        ix: usize,
        id: &str,
        restore: &DirectoryRestore,
        palette: &'static ThemePalette,
        cx: &Context<Self>,
    ) -> Div {
        let busy = restore.busy.contains(id);
        let (open_id, restore_id) = (id.to_string(), id.to_string());
        let button = render_secondary_button(
            ("directory-restore", ix),
            if busy {
                "되돌리는 중…"
            } else {
                "보관 해제"
            },
            palette,
        );
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(
                render_secondary_button(("directory-open", ix), "열기", palette).on_click(
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.choose_entry(&open_id, window, cx);
                    }),
                ),
            )
            .child(if busy {
                button.on_click(|_, _, cx| cx.stop_propagation())
            } else {
                button.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.restore_entry(&restore_id, cx);
                }))
            })
    }
}

pub(super) fn render_restored_note(text: String, palette: &'static ThemePalette) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S4U))
        .py(px(space::S2U))
        .bg(palette.tint_bg(palette.done))
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .text_color(rgb(palette.fg))
        .child(text)
}
