use std::path::PathBuf;

use gpui::{IntoElement, ParentElement, Styled, div, px, rgb, rgba};

use super::{card_panel, gallery_entries, sv};
use crate::composer::{
    ComposerAttachment, ComposerAttachmentKind, ComposerBuffer, compose_prompt_with_attachments,
    render_attach_button, render_attachment_strip,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{MONO_FONT_FAMILY, ThemePalette, radius, space, type_scale};

const SOURCES: &[&str] = &["composer.rs"];
const LONG_PROMPT: &str = "https://ci.internal.example.com/organizations/platform/runs/20261207/summary.json 첨부 파일과 함께 변경된 diff를 점검해 주세요.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ComposerAttachments, SOURCES;
    "typical", Typical, typical, || sv(&["메시지 첨부 영역", "svg-button:gallery-composer-attach", "spec.md"]), None;
    "empty", Empty, empty, || sv(&["메시지 첨부 영역", "첨부된 파일이 없습니다.", "svg-button:gallery-composer-attach"]), None;
    "dense", Dense, dense, || sv(&["메시지 첨부 영역", "IMG", "CODE", "DOC", "ZIP"]), None;
    "blocked", Blocked, blocked, || sv(&["메시지 첨부 영역", "응답 생성 중에는 첨부를 변경할 수 없습니다."]), None;
    "long-text", LongText, long_text, || sv(&["메시지 첨부 영역", LONG_PROMPT]), None;
    "long-attachments", LongText, long_attachments, || sv(&["메시지 첨부 영역", "architecture-release-checklist-documentation-2026.markdown", "에이전트플로우_데스크_통합검증_리포트_최종본_20261207.pdf", ".github-enterprise-workflow-secret-rotation-config"]), None;
);

fn atts(items: &[(&str, u64, bool, &str)]) -> Vec<ComposerAttachment> {
    items
        .iter()
        .map(|&(name, size_bytes, img, mime)| ComposerAttachment {
            path: PathBuf::from(format!("/workspace/demo/{name}")),
            name: name.to_string(),
            size_bytes,
            kind: if img {
                ComposerAttachmentKind::Image
            } else {
                ComposerAttachmentKind::File
            },
            media_type: mime.to_string(),
        })
        .collect()
}

fn build_view(
    fx: &mut FixtureCx,
    prompt: &'static str,
    attachments: Vec<ComposerAttachment>,
    disabled: bool,
    notice: Option<&'static str>,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        let mut buf = ComposerBuffer::new();
        if !prompt.is_empty() {
            buf.replace_text_in_range(None, prompt);
        }
        let body = compose_prompt_with_attachments(buf.text(), &attachments)
            .unwrap_or_else(|| "전송할 메시지를 입력하세요...".into());
        let chip_box = render_attachment_strip(
            "gallery-composer-att",
            &attachments,
            palette,
            disabled,
            |_, _, _| {},
        )
        .map(|chips| div().pb(px(space::S2U)).child(chips))
        .unwrap_or_else(|| {
            div()
                .p(px(space::S3U))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child("첨부된 파일이 없습니다.")
        });
        let s1_box = div()
            .w_full()
            .px(px(space::S3U))
            .pt(px(space::S3U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s1));
        let sunk_box = div()
            .w_full()
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .p(px(space::S3U))
            .text_size(px(type_scale::UI))
            .text_color(rgb(palette.fg));
        let mut card = card_panel(palette, "메시지 첨부 영역")
            .child(s1_box.child(chip_box))
            .child(sunk_box.child(body));
        if let Some(msg) = notice {
            card = card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.failed))
                    .child(msg),
            );
        }
        let summary = format!(
            "첨부 {}개 · {}자",
            attachments.len(),
            buf.text().chars().count()
        );
        let attach_btn = render_attach_button(
            "gallery-composer-attach",
            crate::composer::ComposerLayout::for_width(
                crate::theme::thread_layout::READING_MAX_WIDTH_PX,
            ),
            palette,
            disabled,
            None,
            |_, _| {},
        );
        let footer = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(attach_btn)
            .child(
                div()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg4))
                    .child(summary),
            );
        div()
            .size_full()
            .bg(rgb(palette.bg))
            .p(px(space::S6U))
            .flex()
            .flex_col()
            .child(card.child(footer))
            .into_any_element()
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let items = atts(&[("spec.md", 4096, false, "text/markdown")]);
    build_view(fx, "변경된 문서를 검토해 주세요.", items, false, None)
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_view(fx, "", Vec::new(), false, None)
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let items = atts(&[
        ("preview.png", 128_400, true, "image/png"),
        ("main.rs", 24_120, false, "text/rust"),
        ("report.pdf", 890_000, false, "application/pdf"),
        ("bundle.zip", 2_400_000, false, "application/zip"),
    ]);
    build_view(
        fx,
        "스크린샷과 로그를 함께 첨부했습니다.",
        items,
        false,
        None,
    )
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    let items = atts(&[("trace.json", 15_200, false, "application/json")]);
    let msg = "응답 생성 중에는 첨부를 변경할 수 없습니다.";
    build_view(
        fx,
        "현재 응답이 완료된 뒤 다시 첨부할 수 있습니다.",
        items,
        true,
        Some(msg),
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_view(fx, LONG_PROMPT, Vec::new(), false, None)
}

fn long_attachments(fx: &mut FixtureCx) -> GalleryView {
    let items = atts(&[
        (
            "architecture-release-checklist-documentation-2026.markdown",
            64_512,
            false,
            "text/markdown",
        ),
        (
            "에이전트플로우_데스크_통합검증_리포트_최종본_20261207.pdf",
            512_000,
            false,
            "application/pdf",
        ),
        (
            ".github-enterprise-workflow-secret-rotation-config",
            4_096,
            false,
            "text/plain",
        ),
    ]);
    build_view(
        fx,
        "첨부 파일 이름 말줄임 레이아웃을 확인합니다.",
        items,
        false,
        None,
    )
}
