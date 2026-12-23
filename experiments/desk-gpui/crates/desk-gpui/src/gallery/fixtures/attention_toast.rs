use desk_protocol::{InboxItem, NotificationSettings};
use gpui::{IntoElement, ParentElement, Styled, div, px, rgb};
use serde_json::json;

use super::{gallery_entries, sv};
use crate::attention::{Attention, render_attention_toasts};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView, TYPICAL_MIN_NODES_FLOOR};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &["attention.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(AttentionToast, SOURCES;
    "approval", Typical, approval, || sv(&["승인이 필요합니다", "배포를 승인해 주세요", "대화 열기"]), Some(TYPICAL_MIN_NODES_FLOOR);
    "many", Busy, many, || sv(&["외 1건은 인박스에서 확인하세요.", "승인이 필요합니다"]), None;
    "long-title", LongText, long_title, || sv(&["에이전트가 답을 기다립니다", "대화 열기"]), None;
);

fn approval(fx: &mut FixtureCx) -> GalleryView {
    toasts_view(fx, &[("approval", "배포를 승인해 주세요")])
}

fn many(fx: &mut FixtureCx) -> GalleryView {
    toasts_view(
        fx,
        &[
            ("approval", "첫 번째 요청"),
            ("approval", "두 번째 요청"),
            ("question", "어느 저장소에 올릴까요?"),
            ("approval", "네 번째 요청"),
        ],
    )
}

fn long_title(fx: &mut FixtureCx) -> GalleryView {
    toasts_view(
        fx,
        &[(
            "question",
            "아주 긴 질문이 이어져도 알림 카드 밖으로 나가지 않고 세 줄 안에서 읽을 수 있어야 하며 닫기 버튼도 가려지지 않아야 합니다. 이 문장은 일부러 길게 적었습니다.",
        )],
    )
}

fn toasts_view(fx: &mut FixtureCx, requests: &[(&str, &str)]) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let items: Vec<InboxItem> = requests
        .iter()
        .enumerate()
        .map(|(index, (kind, title))| {
            serde_json::from_value(json!({
                "id": format!("request-{index}"),
                "kind": kind,
                "status": "open",
                "notify": "needs_you",
                "title": title,
                "sessionId": "session-demo"
            }))
            .expect("inbox item")
        })
        .collect();
    let settings = NotificationSettings::default();
    let mut attention = Attention::default();
    attention.sync(&[], &settings, true, 0);
    attention.sync(&items, &settings, true, 1_000);
    Box::new(move || {
        div()
            .size_full()
            .bg(rgb(palette.bg))
            .p(px(space::S6U))
            .flex()
            .items_end()
            .justify_end()
            .child(render_attention_toasts(
                &attention.toasts,
                palette,
                |_, _, _| {},
            ))
            .into_any_element()
    })
}
