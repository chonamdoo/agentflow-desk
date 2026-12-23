use std::rc::Rc;

use desk_protocol::tool_approvals::ToolApprovalDecision;
use gpui::{IntoElement, ParentElement, Styled, div, rgb};

use super::{gallery_entries, sv};
use crate::features::tool_approvals::view::{
    DockFrame, ToolApprovalCard, ToolApprovalDock, ToolApprovalResult, ToolInputText,
    render_tool_approval_dock,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{StatusTone, ThemePalette};

const SOURCES: &[&str] = &["features/tool_approvals/view.rs"];
const VIEWPORT_HEIGHT: f32 = 900.0;

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ToolApprovals, SOURCES;
    "waiting", Typical, waiting, || sv(&["◉ 승인 필요", "Edit", "위험도 보통", "거절", "승인"]), None;
    "ended", Empty, ended, || sv(&["승인했어요", "다른 곳에서 먼저 거절했어요", "답이 없어 자동으로 거절됐어요"]), None;
    "sending", Busy, sending, || sv(&["승인하는 중…", "거절"]), None;
    "blocked", Blocked, blocked, || sv(&["이 대화의 도구 승인 요청을 불러오지 못했어요.", "다시 불러오기", "서버와 연결이 끊겨 지금은 답할 수 없어요. 다시 연결되면 답할 수 있어요."]), None;
    "long-text", LongText, long_text, || sv(&["위험도 매우 높음", "앞 20000자만 보여요. 전체는 48213자예요."]), None;
);

fn line(label: &str, text: &str) -> ToolInputText {
    ToolInputText {
        label: label.to_string(),
        text: text.to_string(),
        cut: None,
    }
}

fn card() -> ToolApprovalCard {
    ToolApprovalCard {
        approval_id: "tapp-1".to_string(),
        tool: "Edit".to_string(),
        provider: "Claude".to_string(),
        risk: "위험도 보통".to_string(),
        risk_tone: StatusTone::Needs,
        input: vec![
            line("파일", "/Users/me/work/desk/src/main.rs"),
            line("new_string", "let retries = 3;"),
            line("old_string", "let retries = 1;"),
        ],
        folder: Some("/Users/me/work/desk".to_string()),
        timing: Some(
            "14:22:08에 요청했어요. 2분 안에 답하지 않으면 자동으로 거절돼요.".to_string(),
        ),
        notice: None,
        can_approve: true,
        can_deny: true,
        sending: None,
    }
}

fn result(id: &str, tool: &str, text: &str, tone: StatusTone) -> ToolApprovalResult {
    ToolApprovalResult {
        approval_id: id.to_string(),
        tool: tool.to_string(),
        text: text.to_string(),
        tone,
    }
}

fn show(fx: &mut FixtureCx, dock: ToolApprovalDock) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        let frame = DockFrame {
            viewport_height: VIEWPORT_HEIGHT,
            palette,
            focus: &|_| None,
            on_decide: Rc::new(|_, _, _| {}),
            on_retry: Rc::new(|_| {}),
        };
        div()
            .size_full()
            .bg(rgb(palette.bg))
            .children(render_tool_approval_dock(&dock, frame))
            .into_any_element()
    })
}

fn waiting(fx: &mut FixtureCx) -> GalleryView {
    show(
        fx,
        ToolApprovalDock {
            cards: vec![card()],
            ..Default::default()
        },
    )
}

fn ended(fx: &mut FixtureCx) -> GalleryView {
    show(
        fx,
        ToolApprovalDock {
            results: vec![
                result("tapp-1", "Edit", "승인했어요", StatusTone::Done),
                result(
                    "tapp-2",
                    "Bash",
                    "다른 곳에서 먼저 거절했어요",
                    StatusTone::Failed,
                ),
                result(
                    "tapp-3",
                    "WebFetch",
                    "답이 없어 자동으로 거절됐어요",
                    StatusTone::Idle,
                ),
            ],
            ..Default::default()
        },
    )
}

fn sending(fx: &mut FixtureCx) -> GalleryView {
    show(
        fx,
        ToolApprovalDock {
            cards: vec![ToolApprovalCard {
                can_approve: false,
                can_deny: false,
                sending: Some(ToolApprovalDecision::Approve),
                ..card()
            }],
            ..Default::default()
        },
    )
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    show(
        fx,
        ToolApprovalDock {
            cards: vec![ToolApprovalCard {
                can_approve: false,
                can_deny: false,
                notice: Some(
                    "서버와 연결이 끊겨 지금은 답할 수 없어요. 다시 연결되면 답할 수 있어요."
                        .to_string(),
                ),
                ..card()
            }],
            read_error: Some("이 대화의 도구 승인 요청을 불러오지 못했어요.".to_string()),
            ..Default::default()
        },
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let command = "cargo run --release --manifest-path tools/very-long-directory-name/Cargo.toml -- --input /Users/me/work/desk/target/reports --remove-everything\n".repeat(20);
    show(
        fx,
        ToolApprovalDock {
            cards: vec![
                ToolApprovalCard {
                    tool: "mcp__internal_release_service__publish_every_pending_package_now"
                        .to_string(),
                    provider: "provider-with-a-long-unregistered-name".to_string(),
                    risk: "위험도 매우 높음".to_string(),
                    risk_tone: StatusTone::Failed,
                    input: vec![ToolInputText {
                        cut: Some("앞 20000자만 보여요. 전체는 48213자예요.".to_string()),
                        ..line("명령", &command)
                    }],
                    ..card()
                },
                ToolApprovalCard {
                    approval_id: "tapp-2".to_string(),
                    ..card()
                },
            ],
            ..Default::default()
        },
    )
}
