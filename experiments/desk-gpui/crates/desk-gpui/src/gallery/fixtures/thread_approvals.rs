use desk_protocol::{ApprovalOutcome, SessionToolApprovalRecord};
use gpui::Context;
use serde_json::json;

use super::thread_composer::{SESSION_ID, session};
use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::thread_pane::ThreadPane;
use crate::thread_pane::session_tool_approvals::{ToolApprovalFailure, ToolApprovalGate};

const SOURCES: &[&str] = &["thread_pane.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ThreadApprovals, SOURCES;
    "waiting", Typical, waiting, || sv(&["승인 필요 · local_tool · 위험도 높음", "거절", "승인"]), None;
    "only-reject", Blocked, only_reject, || sv(&["승인 필요 · local_tool · 위험도 높음", "전체 정지 중이에요. 정지를 풀기 전에는 승인할 수 없어요."]), None;
    "offline", Blocked, offline, || sv(&["승인 필요 · local_tool · 위험도 높음", "연결이 끊겼어요. 다시 연결되면 현재 승인 상태를 확인해요."]), None;
    "load-failed", Blocked, load_failed, || sv(&["승인 요청을 불러오지 못했어요. 잠시 뒤 다시 확인해요."]), None;
    "expired", Typical, expired, expired_line, None;
);

fn expired_line() -> Vec<String> {
    let outcome = ApprovalOutcome::not_run(Some("승인 시간 지남".to_string()));
    vec![format!(
        "local_tool · 위험도 높음 · {}",
        outcome.outcome_for_person()
    )]
}

fn waiting(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| open_request(pane, cx))
}

fn only_reject(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        open_request(pane, cx);
        let stopped = ToolApprovalGate {
            full_stop: true,
            ..online()
        };
        pane.sync_tool_approvals(Some(SESSION_ID), 1, stopped, cx);
    })
}

fn offline(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        open_request(pane, cx);
        pane.sync_tool_approvals(Some(SESSION_ID), 1, ToolApprovalGate::default(), cx);
    })
}

fn load_failed(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        first_read(pane, Err(ToolApprovalFailure::Unreachable), cx);
    })
}

fn expired(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        open_request(pane, cx);
        let load = pane
            .reload_tool_approvals(SESSION_ID)
            .unwrap_or_else(|| panic!("the thread pane did not read the approvals again"));
        pane.tool_approvals_loaded(&load, Ok(vec![request("expired", Some("expired"))]), cx);
    })
}

fn open_request(pane: &mut ThreadPane, cx: &mut Context<ThreadPane>) {
    first_read(pane, Ok(vec![request("pending", None)]), cx);
}

fn first_read(
    pane: &mut ThreadPane,
    result: Result<Vec<SessionToolApprovalRecord>, ToolApprovalFailure>,
    cx: &mut Context<ThreadPane>,
) {
    let load = pane
        .sync_tool_approvals(Some(SESSION_ID), 1, online(), cx)
        .unwrap_or_else(|| panic!("the thread pane did not ask for the approvals"));
    pane.tool_approvals_loaded(&load, result, cx);
}

fn online() -> ToolApprovalGate {
    ToolApprovalGate {
        connected: true,
        ..ToolApprovalGate::default()
    }
}

fn request(status: &str, reason: Option<&str>) -> SessionToolApprovalRecord {
    let row = json!({
        "approvalId": "approval-demo",
        "sessionId": SESSION_ID,
        "turnId": "turn-demo",
        "provider": "never-seen-local",
        "requestId": "request-demo",
        "toolName": "local_tool",
        "toolInput": { "command": "make check", "timeout": 600 },
        "riskLevel": "high",
        "mobileApprovable": false,
        "actionHash": "a".repeat(64),
        "status": status,
        "decisionReason": reason,
        "createdAt": "2026-12-23T10:00:00+00:00",
        "expiresAt": "2026-12-23T10:02:00+00:00",
        "executionCwd": "/work/demo"
    });
    serde_json::from_value(row)
        .unwrap_or_else(|error| panic!("the server approval record no longer reads: {error}"))
}
