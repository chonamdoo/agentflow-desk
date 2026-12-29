use std::io::Cursor;
use std::sync::Arc;

use desk_protocol::file_viewer::{GalleryItem, ViewerKind};
use gpui::{
    AppContext, Context, FocusHandle, IntoElement, ParentElement, Render, RenderImage, Styled,
    Window, div,
};
use image::{Frame, ImageFormat, Rgba, RgbaImage};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::media_lightbox::{
    LightboxSlide, LightboxState, MediaLightboxCallbacks, render_media_lightbox,
};
use crate::ui_components::nara::NaraDisplayLang;

const SOURCES: &[&str] = &["ui_components/media_lightbox.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(MediaLightbox, SOURCES;
    "typical", Typical, typical, || sv(&["screenshot.png (1/1)", "id:ml-close"]), None;
);

struct MediaLightboxPreview {
    state: LightboxState,
    focus_handle: FocusHandle,
    theme: ThemeMode,
}

impl Render for MediaLightboxPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        div().size_full().child(render_media_lightbox(
            &self.state,
            palette,
            NaraDisplayLang::Ko,
            &self.focus_handle,
            MediaLightboxCallbacks::default(),
        ))
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let img = RgbaImage::from_pixel(4, 4, Rgba([64, 150, 230, 255]));
    let mut raw = Cursor::new(Vec::new());
    img.write_to(&mut raw, ImageFormat::Png)
        .expect("encode gallery lightbox png");
    let raw_bytes = raw.into_inner();
    let decoded = Arc::new(RenderImage::new([Frame::new(img)]));
    let mut state = LightboxState::new(true);
    state.open = true;
    state.project_id = Some("proj-demo".to_string());
    state.active_index = 0;
    state.slides = vec![LightboxSlide {
        item: GalleryItem {
            index: 0,
            path: "artifacts/screenshot.png".to_string(),
            name: "screenshot.png".to_string(),
            size_bytes: raw_bytes.len() as u64,
            etag: "\"etag-img-1\"".to_string(),
            viewer_kind: ViewerKind::Image,
            mime_type: "image/png".to_string(),
            is_executable: false,
            previewable: true,
            max_preview_bytes: 10_485_760,
        },
        decoded: Some(decoded),
        raw_bytes: Some(raw_bytes),
        error: None,
    }];
    let preview = fx.app.new(|cx| MediaLightboxPreview {
        state,
        focus_handle: cx.focus_handle(),
        theme,
    });
    Box::new(move || preview.clone().into_any_element())
}
