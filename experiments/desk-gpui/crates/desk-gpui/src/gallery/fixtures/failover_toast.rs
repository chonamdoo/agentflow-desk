use desk_protocol::{ProviderFailoverEndpoint, ProviderFailoverEvent};
use gpui::{IntoElement, ParentElement, Styled, div, px, rgb};

use super::{gallery_entries, sv};
use crate::failover_toast::{FailoverToastState, render_failover_toast};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView, TYPICAL_MIN_NODES_FLOOR};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &["failover_toast.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(FailoverToast, SOURCES;
    "switched", Typical, switched, || sv(&["사용량 한도로 자동 전환됨", "계정 · 전환 설정"]), Some(TYPICAL_MIN_NODES_FLOOR);
    "exhausted", Blocked, exhausted, || sv(&["사용량 한도 도달 · 대체 계정 모두 소진됨", "계정 · 전환 설정"]), None;
    "long-labels", LongText, long_labels, || sv(&["사용량 한도로 자동 전환됨", "계정 · 전환 설정"]), None;
);

fn switched(fx: &mut FixtureCx) -> GalleryView {
    toast_view(
        fx,
        "usage_limit",
        ("claude", "acct-1", "Claude 개인"),
        Some(("claude", "acct-2", "Claude 회사")),
        "14:30 KST",
        "bot-1",
    )
}

fn exhausted(fx: &mut FixtureCx) -> GalleryView {
    toast_view(
        fx,
        "all_exhausted",
        ("codex", "acct-3", "Codex 기본"),
        None,
        "18:00 KST",
        "bot-2",
    )
}

fn long_labels(fx: &mut FixtureCx) -> GalleryView {
    toast_view(
        fx,
        "usage_limit",
        (
            "claude",
            "acct-l1",
            "매우긴계정이름-프로덕션릴리즈전용-주력계정",
        ),
        Some((
            "claude",
            "acct-l2",
            "매우긴계정이름-비상대체풀-세컨더리계정",
        )),
        "2026-12-07T02:00:00Z",
        "bot-3",
    )
}

fn toast_view(
    fx: &mut FixtureCx,
    reason: &str,
    from: (&str, &str, &str),
    to: Option<(&str, &str, &str)>,
    resets_at: &str,
    target_id: &str,
) -> GalleryView {
    let ep = |(p, id, l): (&str, &str, &str)| ProviderFailoverEndpoint {
        provider: p.into(),
        account_id: Some(id.into()),
        account_label: Some(l.into()),
        model: None,
    };
    let palette = ThemePalette::for_mode(fx.theme);
    let toast = FailoverToastState::from_event(
        ProviderFailoverEvent {
            scope: "bot".into(),
            reason: reason.into(),
            from: ep(from),
            to: to.map(ep),
            resets_at: Some(resets_at.into()),
            target_id: target_id.into(),
            project_id: Some("proj-demo".into()),
        },
        1_000,
    );
    Box::new(move || {
        div()
            .size_full()
            .bg(rgb(palette.bg))
            .p(px(space::S6U))
            .flex()
            .items_end()
            .justify_end()
            .child(render_failover_toast(
                &toast,
                palette,
                || {},
                || {},
                |_, _| {},
            ))
            .into_any_element()
    })
}
