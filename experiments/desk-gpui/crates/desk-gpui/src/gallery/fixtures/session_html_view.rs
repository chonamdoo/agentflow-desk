use desk_protocol::bot_pages::{HTML_PREVIEW_SCHEMA, HtmlPreviewNode, HtmlResultPreview};
use gpui::{IntoElement, ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::session_html_view::{
    HtmlCardActionHandler, HtmlResultCardActions, HtmlResultCardIds, render_html_result_card,
    render_html_result_expanded_overlay, render_session_html_status_note,
    session_html_error_message,
};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &["session_html_view.rs"];
const SAMPLE_TITLE: &str = "summary.html";
const SAMPLE_RAW: &str =
    "<h1>요약 보고</h1>\n<p>응답 속도와 오류 건수를 정리했습니다.</p>\n<script>blocked()</script>";
const LONG_TITLE: &str = "배포 전 전체 회귀 검증 및 정적 규칙 점검 결과 요약 보고서 - long-artifact-name-verification.html";
const LONG_PARAGRAPH: &str = "좁은 화면과 넓은 화면에서 HTML 결과 카드가 줄바꿈과 표 가로 스크롤을 정상적으로 처리하는지 확인하는 긴 한국어 문단입니다. ";
const LOADING_MESSAGE: &str = "HTML 결과를 확인하고 있어요…";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SessionHtmlView, SOURCES;
    "typical", Typical, typical, || sv(&[
        SAMPLE_TITLE,
        "미리 보기",
        "원문",
        "확대",
        "보안상 허용되지 않은 요소 2개를 표시에서 제외했어요.",
        "일부만 표시해요. 전체는 원문에서 확인하세요.",
        "요약 보고",
        "항목",
    ]), None;
    "raw", Typical, raw_source, || sv(&[
        SAMPLE_TITLE,
        "원문",
        SAMPLE_RAW,
        "!text:요약 보고",
        "!text:보안상 허용되지 않은 요소 2개를 표시에서 제외했어요.",
    ]), Some(19);
    "expanded-overlay", Dense, expanded_overlay, || sv(&[SAMPLE_TITLE, "닫기", "확장 보기 표"]), None;
    "unsupported", Empty, unsupported, || sv(&[
        "지원하지 않는 HTML 결과입니다",
        "실행 요소나 지원되지 않는 태그를 제외하고 표시할 읽기 전용 내용이 없습니다.",
    ]), None;
    "loading", Busy, loading, || sv(&[LOADING_MESSAGE, "!text:다시 시도"]), None;
    "status-failed", Blocked, status_failed, || sv(&[
        "HTML 결과를 불러오지 못했어요.",
        "다시 시도",
    ]), None;
    "status-too-large", Blocked, status_too_large, || sv(&[
        "파일이 커서 미리 볼 수 없어요. 결과 탭에서 원문을 받으세요.",
        "!text:다시 시도",
    ]), None;
    "long-text", LongText, long_text, || sv(&[LONG_TITLE, "배포 점검 표"]), None;
);

fn noop_actions() -> HtmlResultCardActions {
    HtmlResultCardActions {
        on_show_preview: Box::new(|_, _| {}),
        on_show_raw: Box::new(|_, _| {}),
        on_toggle_expand: Box::new(|_, _| {}),
        button_focuses: None,
    }
}

fn sample_preview() -> HtmlResultPreview {
    HtmlResultPreview {
        schema: HTML_PREVIEW_SCHEMA.to_owned(),
        supported: true,
        nodes: vec![
            HtmlPreviewNode::Heading {
                level: 1,
                text: "요약 보고".to_owned(),
            },
            HtmlPreviewNode::Paragraph {
                text: "동일 조건 회귀 검증 결과를 읽기 전용 카드로 표시합니다.".to_owned(),
            },
            HtmlPreviewNode::Quote {
                text: "허용되지 않은 실행 스크립트는 서버에서 제거했습니다.".to_owned(),
            },
            HtmlPreviewNode::Code {
                text: "status=ok checks=12 failed=0".to_owned(),
            },
            HtmlPreviewNode::List {
                ordered: false,
                items: vec!["응답 시간 80 ms".to_owned(), "오류 건수 0건".to_owned()],
            },
            HtmlPreviewNode::Table {
                caption: Some("핵심 지표".to_owned()),
                headers: vec!["항목".to_owned(), "이전".to_owned(), "현재".to_owned()],
                rows: vec![
                    vec![
                        "응답 시간".to_owned(),
                        "120 ms".to_owned(),
                        "80 ms".to_owned(),
                    ],
                    vec![
                        "처리량".to_owned(),
                        "1000 건/초".to_owned(),
                        "1500 건/초".to_owned(),
                    ],
                ],
            },
            HtmlPreviewNode::Divider,
        ],
        stripped_count: 2,
        truncated: true,
        unsupported_reason: None,
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let preview = sample_preview();
        let card = render_html_result_card(
            HtmlResultCardIds::SessionArtifact(0),
            SAMPLE_TITLE,
            SAMPLE_RAW,
            Some(&preview),
            false,
            false,
            palette,
            noop_actions(),
        );
        centered_scroll("gallery-session-html-typical", &scroll, theme, card)
    })
}

fn raw_source(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let preview = sample_preview();
        let card = render_html_result_card(
            HtmlResultCardIds::SessionArtifact(0),
            SAMPLE_TITLE,
            SAMPLE_RAW,
            Some(&preview),
            true,
            false,
            palette,
            noop_actions(),
        );
        centered_scroll("gallery-session-html-raw", &scroll, theme, card)
    })
}

fn expanded_overlay(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        let rows: Vec<Vec<String>> = (1..=8)
            .map(|ix| {
                vec![
                    format!("검사-{ix:02}"),
                    "통과".to_owned(),
                    format!("{} ms", 40 + ix * 5),
                    "정상".to_owned(),
                ]
            })
            .collect();
        let preview = HtmlResultPreview {
            schema: HTML_PREVIEW_SCHEMA.to_owned(),
            supported: true,
            nodes: vec![
                HtmlPreviewNode::Heading {
                    level: 2,
                    text: "확장 보기 표".to_owned(),
                },
                HtmlPreviewNode::List {
                    ordered: true,
                    items: vec![
                        "정적 규칙 검사 완료".to_owned(),
                        "레이아웃 경계 확인 완료".to_owned(),
                    ],
                },
                HtmlPreviewNode::Table {
                    caption: Some("상세 결과".to_owned()),
                    headers: vec![
                        "항목".to_owned(),
                        "판정".to_owned(),
                        "소요 시간".to_owned(),
                        "비고".to_owned(),
                    ],
                    rows,
                },
            ],
            stripped_count: 0,
            truncated: false,
            unsupported_reason: None,
        };
        let ids = HtmlResultCardIds::SessionArtifact(0);
        let card = render_html_result_card(
            ids,
            SAMPLE_TITLE,
            SAMPLE_RAW,
            Some(&preview),
            false,
            true,
            palette,
            noop_actions(),
        );
        render_html_result_expanded_overlay(ids, card, palette, None, Box::new(|_, _| {}))
            .into_any_element()
    })
}

fn unsupported(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let preview = HtmlResultPreview {
            schema: HTML_PREVIEW_SCHEMA.to_owned(),
            supported: false,
            nodes: Vec::new(),
            stripped_count: 1,
            truncated: false,
            unsupported_reason: Some("no_renderable_content".to_owned()),
        };
        let card = render_html_result_card(
            HtmlResultCardIds::SessionArtifact(0),
            SAMPLE_TITLE,
            SAMPLE_RAW,
            Some(&preview),
            false,
            false,
            palette,
            noop_actions(),
        );
        centered_scroll("gallery-session-html-unsupported", &scroll, theme, card)
    })
}

fn status_note_view(
    fx: &mut FixtureCx,
    scroll_id: &'static str,
    message: &'static str,
    with_retry: bool,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let retry: Option<HtmlCardActionHandler> = if with_retry {
            Some(Box::new(|_: &mut gpui::Window, _: &mut gpui::App| {}))
        } else {
            None
        };
        let content = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(render_session_html_status_note(0, message, retry, palette));
        centered_scroll(scroll_id, &scroll, theme, content)
    })
}

fn loading(fx: &mut FixtureCx) -> GalleryView {
    status_note_view(fx, "gallery-session-html-loading", LOADING_MESSAGE, false)
}

fn status_failed(fx: &mut FixtureCx) -> GalleryView {
    status_note_view(
        fx,
        "gallery-session-html-failed",
        session_html_error_message(None),
        true,
    )
}

fn status_too_large(fx: &mut FixtureCx) -> GalleryView {
    status_note_view(
        fx,
        "gallery-session-html-too-large",
        session_html_error_message(Some(413)),
        false,
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let headers: Vec<String> = (1..=18).map(|ix| format!("열-{ix:02}")).collect();
        let row: Vec<String> = (1..=18).map(|ix| format!("값-{ix:02}")).collect();
        let preview = HtmlResultPreview {
            schema: HTML_PREVIEW_SCHEMA.to_owned(),
            supported: true,
            nodes: vec![
                HtmlPreviewNode::Heading {
                    level: 1,
                    text: "배포 점검 표".to_owned(),
                },
                HtmlPreviewNode::Paragraph {
                    text: LONG_PARAGRAPH.repeat(3),
                },
                HtmlPreviewNode::Table {
                    caption: Some("가로 스크롤 확인".to_owned()),
                    headers,
                    rows: vec![row],
                },
            ],
            stripped_count: 0,
            truncated: false,
            unsupported_reason: None,
        };
        let card = render_html_result_card(
            HtmlResultCardIds::SessionArtifact(0),
            LONG_TITLE,
            SAMPLE_RAW,
            Some(&preview),
            false,
            false,
            palette,
            noop_actions(),
        );
        centered_scroll("gallery-session-html-long", &scroll, theme, card)
    })
}
