use std::rc::Rc;

use gpui::{
    AppContext, Context, FocusHandle, IntoElement, ParentElement, Render, ScrollHandle, Styled,
    Window, div, px,
};

use super::{centered_scroll, gallery_entries, sv};
use crate::connections_hub::{
    ConnectionsHubTab, ExternalBotsHubState, ExternalBotsLoadState, ExternalBotsTabCallbacks,
    render_connections_hub_header, render_external_bots_tab,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemeMode, ThemePalette, space};

const SOURCES: &[&str] = &["connections_hub.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ConnectionsHub, SOURCES;
    "typical", Typical, typical, || sv(&["연결", "허용할 그룹 대화방", "id:external-bots-room-room-1", "✓ 배포 점검 방"]), None;
);

struct ConnectionsHubPreview {
    tab_focus: [FocusHandle; 3],
    theme: ThemeMode,
    scroll: ScrollHandle,
}

impl Render for ConnectionsHubPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let mut state = ExternalBotsHubState::default();
        state.bots_state = ExternalBotsLoadState::Loaded(Vec::new());
        state.selected_room_ids.push("room-1".to_string());
        let rooms = vec![("room-1".to_string(), "배포 점검 방".to_string())];
        let header = render_connections_hub_header(
            ConnectionsHubTab::ExternalBots,
            &self.tab_focus,
            palette,
            |_, _, _| {},
        );
        let body = render_external_bots_tab(
            &state,
            &rooms,
            1_700_000_000_000,
            false,
            palette,
            ExternalBotsTabCallbacks {
                on_refresh: Rc::new(|_, _| {}),
                on_toggle_room: Rc::new(|_, _, _| {}),
                on_issue_code: Rc::new(|_, _| {}),
                on_copy_code: Rc::new(|_, _, _| {}),
                on_dismiss_code: Rc::new(|_, _| {}),
                on_request_revoke: Rc::new(|_, _, _| {}),
                on_confirm_revoke: Rc::new(|_, _, _| {}),
                on_cancel_revoke: Rc::new(|_, _| {}),
            },
        );
        let inner = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .child(header)
            .child(body);
        centered_scroll(
            "gallery-connections-hub-scroll",
            &self.scroll,
            self.theme,
            inner,
        )
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let entity = fx.app.new(|cx| ConnectionsHubPreview {
        tab_focus: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
        theme,
        scroll: ScrollHandle::new(),
    });
    Box::new(move || entity.clone().into_any_element())
}
