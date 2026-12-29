use std::io::Cursor;

use desk_protocol::live_surface::{LiveSurfaceFrameCodec, LiveSurfaceFrameHeader};
use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, ScrollHandle, Styled, Window,
    div, px,
};
use image::{ImageFormat, Rgba, RgbaImage};

use super::{centered_scroll, gallery_entries, sv};
use crate::features::live_surface::frame::LiveSurfaceFrame;
use crate::features::live_surface::panel::{LiveSurfacePanel, render_device_glyph};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemeMode, ThemePalette, space};

const SOURCES: &[&str] = &[
    "features/live_surface/panel.rs",
    "features/live_surface/frame.rs",
];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(LiveSurface, SOURCES;
    "typical", Typical, typical, || sv(&["실시간 실행 화면"]), None;
);

fn sample_png_bytes() -> Vec<u8> {
    let img = RgbaImage::from_pixel(4, 4, Rgba([40, 120, 220, 255]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png)
        .expect("encode gallery sample png");
    out.into_inner()
}

struct LiveSurfacePreview {
    panel: Entity<LiveSurfacePanel>,
    frame: LiveSurfaceFrame,
    theme: ThemeMode,
    scroll: ScrollHandle,
}

impl Render for LiveSurfacePreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let right_panel = self
            .panel
            .update(cx, |panel, cx| panel.render_right_panel(palette, false, cx));
        let frame_view = div()
            .w(px(160.0))
            .h(px(100.0))
            .child(self.frame.render(|_| {}));
        let content = div()
            .w_full()
            .max_w(px(640.0))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(render_device_glyph(palette.text_secondary))
            .child(frame_view)
            .child(right_panel);
        centered_scroll(
            "gallery-live-surface-scroll",
            &self.scroll,
            self.theme,
            content,
        )
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let panel = fx.app.new(|cx| {
        let mut panel = LiveSurfacePanel::new(cx);
        panel.set_theme(theme, cx);
        panel
    });
    let header = LiveSurfaceFrameHeader {
        version: desk_protocol::live_surface::LIVE_SURFACE_FRAME_VERSION,
        codec: LiveSurfaceFrameCodec::Png,
        rotation_deg: 0,
        generation: 1,
        frame_seq: 1,
        timestamp_ms: 0,
        width: 4,
        height: 4,
    };
    let frame = LiveSurfaceFrame::decode(header, &sample_png_bytes())
        .expect("decode gallery live surface frame");
    let preview = fx.app.new(|_| LiveSurfacePreview {
        panel,
        frame,
        theme,
        scroll: ScrollHandle::new(),
    });
    Box::new(move || preview.clone().into_any_element())
}
