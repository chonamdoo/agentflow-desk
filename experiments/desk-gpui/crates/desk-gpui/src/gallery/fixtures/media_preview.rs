use std::path::PathBuf;
use std::sync::Arc;

use gpui::{ParentElement, ScrollHandle, Styled, div, px, rgb};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::media_preview::{
    ChatImageRef, ChatLoopbackUrlRef, ImagePreviewGallery, ImagePreviewPanelCallbacks,
    render_chat_image_gallery, render_chat_loopback_links, render_image_preview_panel,
};
use crate::theme::{ThemePalette, space, type_scale};

const SOURCES: &[&str] = &["media_preview.rs"];
const LONG_URL: &str = "http://127.0.0.1:4173/organizations/platform/runs/20261208-release/artifacts/screenshot-long-path-verification-summary.png";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(MediaPreview, SOURCES;
    "typical", Typical, typical, || sv(&["미디어 미리보기", "preview-dashboard.png", "http://127.0.0.1:4173/dashboard"]), None;
    "empty", Empty, empty, || sv(&["미디어 미리보기", "첨부된 이미지나 로컬 미리보기 링크가 없습니다."]), None;
    "dense", Dense, dense, || sv(&["미디어 미리보기", "screen-01.png", "screen-02.png", "screen-03.png", "이미지 미리보기"]), None;
    "long-text", LongText, long_text, || sv(&["미디어 미리보기", LONG_URL]), None;
);

fn noop_callbacks() -> ImagePreviewPanelCallbacks {
    ImagePreviewPanelCallbacks {
        on_prev: Arc::new(|| {}),
        on_next: Arc::new(|| {}),
        on_select: Arc::new(|_| {}),
        on_close: Arc::new(|| {}),
    }
}

fn img(label: &str, raw_target: &str) -> ChatImageRef {
    ChatImageRef {
        label: label.to_string(),
        raw_target: raw_target.to_string(),
        path: PathBuf::from(raw_target),
    }
}

fn link(label: &str, url: &str) -> ChatLoopbackUrlRef {
    ChatLoopbackUrlRef {
        label: label.to_string(),
        url: url.to_string(),
    }
}

fn build_view(
    fx: &mut FixtureCx,
    images: Vec<ChatImageRef>,
    links: Vec<ChatLoopbackUrlRef>,
    show_panel: bool,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    let panel_gallery = if show_panel {
        ImagePreviewGallery::new(images.clone(), 0)
    } else {
        None
    };
    Box::new(move || {
        let mut card = card_panel(palette, "미디어 미리보기");
        if images.is_empty() && links.is_empty() {
            card = card.child(
                div()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child("첨부된 이미지나 로컬 미리보기 링크가 없습니다."),
            );
        } else {
            if !images.is_empty() {
                card = card.child(render_chat_image_gallery(
                    "gallery-media",
                    0,
                    &images,
                    palette,
                    None,
                ));
            }
            if !links.is_empty() {
                card = card.child(render_chat_loopback_links(
                    "gallery-links",
                    0,
                    &links,
                    palette,
                    None,
                ));
            }
            if let Some(gallery) = &panel_gallery {
                card = card.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .child(render_image_preview_panel(
                            gallery,
                            palette,
                            noop_callbacks(),
                        )),
                );
            }
        }
        centered_scroll("gallery-media-preview", &scroll, theme, card)
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_view(
        fx,
        vec![img("preview-dashboard.png", "/tmp/nonexistent/preview-dashboard.png")],
        vec![link("http://127.0.0.1:4173/dashboard", "http://127.0.0.1:4173/dashboard")],
        false,
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_view(fx, Vec::new(), Vec::new(), false)
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    build_view(
        fx,
        vec![
            img("screen-01.png", "/tmp/nonexistent/screen-01.png"),
            img("screen-02.png", "/tmp/nonexistent/screen-02.png"),
            img("screen-03.png", "/tmp/nonexistent/screen-03.png"),
            img("screen-04.png", "/tmp/nonexistent/screen-04.png"),
        ],
        vec![
            link("http://127.0.0.1:4173/preview", "http://127.0.0.1:4173/preview"),
            link("http://localhost:3000/reports", "http://localhost:3000/reports"),
        ],
        true,
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_view(
        fx,
        vec![img(
            "very-long-release-verification-artifact-screenshot-filename-20261208.png",
            "/tmp/nonexistent/very-long-release-verification-artifact-screenshot-filename-20261208.png",
        )],
        vec![link(LONG_URL, LONG_URL)],
        true,
    )
}
