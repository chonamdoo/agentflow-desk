use desk_protocol::KillSwitchResponse;
use gpui::{AppContext, Entity, IntoElement, ParentElement, Styled, div, px, rgb, rgba};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemeMode, ThemePalette, radius, space};
use crate::ui_components::factory_stop::{FactoryCommand, FactoryRequest, FactoryStopControl};

const SOURCES: &[&str] = &["ui_components/factory_stop.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(FactoryStop, SOURCES;
    "typical", Typical, typical, || sv(&["자동 실행 켜짐", "전체 정지 상태", "전체 정지", "전체 정지 해제"]), None;
    "unknown", Empty, unknown, || sv(&["자동 실행 상태 확인 필요", "상태 확인", "전체 정지"]), None;
    "stopping", Busy, stopping, || sv(&["전체 정지 요청 중", "전체 정지"]), None;
    "stopped", Blocked, stopped, || sv(&["전체 정지 상태", "전체 정지 해제"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let t = fx.theme;
    wrap_cards(
        t,
        [
            ctrl(fx, Some(false), false),
            ctrl(fx, Some(true), false),
            ctrl(fx, None, false),
        ],
    )
}

fn unknown(fx: &mut FixtureCx) -> GalleryView {
    let (t, c) = (fx.theme, ctrl(fx, None, false));
    wrap_cards(t, [c])
}

fn stopping(fx: &mut FixtureCx) -> GalleryView {
    let (t, c) = (fx.theme, ctrl(fx, None, true));
    wrap_cards(t, [c])
}

fn stopped(fx: &mut FixtureCx) -> GalleryView {
    let (t, c) = (fx.theme, ctrl(fx, Some(true), false));
    wrap_cards(t, [c])
}

fn ctrl(
    fx: &mut FixtureCx,
    kill_switch: Option<bool>,
    stopping: bool,
) -> Entity<FactoryStopControl> {
    let theme = fx.theme;
    fx.app.new(|cx| {
        let mut c = FactoryStopControl::new(|_| true);
        c.theme_mode = theme;
        if let Some(ks) = kill_switch {
            c.bind(Some(1), cx);
            let req = FactoryRequest {
                connection: 1,
                sequence: 2,
                command: FactoryCommand::Read,
            };
            c.apply(
                req,
                Some(KillSwitchResponse {
                    ok: true,
                    kill_switch: ks,
                    revision: 7,
                }),
                cx,
            );
        } else if stopping {
            c.bind(Some(3), cx);
            c.issue(3, FactoryCommand::Stop, cx);
        }
        c
    })
}

fn wrap_cards<const N: usize>(
    theme: ThemeMode,
    controls: [Entity<FactoryStopControl>; N],
) -> GalleryView {
    let pal = ThemePalette::for_mode(theme);
    Box::new(move || {
        let mut root = div()
            .size_full()
            .bg(rgb(pal.bg))
            .p(px(space::S6U))
            .flex()
            .flex_col()
            .gap(px(space::S3U));
        for c in &controls {
            root = root.child(
                div()
                    .w_full()
                    .p(px(space::S4U))
                    .rounded(px(radius::XL))
                    .bg(rgb(pal.surface_card))
                    .border_1()
                    .border_color(rgba(pal.border_subtle))
                    .child(c.clone()),
            );
        }
        root.into_any_element()
    })
}
