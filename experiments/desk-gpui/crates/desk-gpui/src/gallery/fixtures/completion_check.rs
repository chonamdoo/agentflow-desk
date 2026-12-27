use std::sync::Arc;

use desk_protocol::{SessionCheckUsageSummary, TokenCountsSummary};
use gpui::{AppContext, IntoElement};
use serde_json::{Value, json};

use super::{gallery_entries, sv};
use crate::completion_check;
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::thread_pane::{ThreadItemView, ThreadPane, ThreadRoleKind};
use crate::ui_components::nara::NaraDisplayLang;

const SOURCES: &[&str] = &["completion_check.rs", "thread_pane.rs"];
const SESSION_ID: &str = "session-completion-check";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(CompletionCheck, SOURCES;
    "typical", Typical, typical, || sv(&["검사 통과", "자동 반환 0/3회"]), None;
    "failed", Blocked, failed, || sv(&["검사 실패", "cargo test --locked", "exit 101", "12,345 tok"]), None;
    "not-run", Empty, not_run, || sv(&["실행하지 못함", "명령 승인이 필요해요", "웹 프로젝트 설정"]), None;
    "active", Busy, active, || sv(&["검사 실행 중", "자동 반환 1/3회"]), None;
);

fn pane(fx: &mut FixtureCx, raw: Value, usage: Option<SessionCheckUsageSummary>) -> GalleryView {
    let theme = fx.theme;
    let check = completion_check::from_item(&raw).expect("completion check item");
    let pane = fx.app.new(|cx| {
        let mut pane = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
        pane.theme_mode = theme;
        pane.completion_checks_available = true;
        pane.session_completion_check_usage = usage;
        pane.begin_session_load(SESSION_ID);
        pane.set_items(
            SESSION_ID.into(),
            vec![ThreadItemView {
                id: format!("cc-{}", check.chain_id),
                badge: completion_check::title(&check, NaraDisplayLang::Ko).to_string(),
                body: completion_check::plain_text(&check, NaraDisplayLang::Ko),
                role_kind: ThreadRoleKind::CompletionCheck(Arc::new(check)),
                meta: None,
                error_summary: None,
                file_evidence: None,
                genui_blocks: None,
            }],
        );
        pane.displayed_session_id = Some(SESSION_ID.into());
        pane.session_status = "idle".into();
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    pane(
        fx,
        json!({
            "kind": "completion_check",
            "chainId": "cc-typical",
            "state": "reported",
            "status": "passed",
            "returnedCount": 0,
            "maxReturns": 3,
            "autoTurnIds": []
        }),
        None,
    )
}

fn failed(fx: &mut FixtureCx) -> GalleryView {
    pane(
        fx,
        json!({
            "kind": "completion_check",
            "chainId": "cc-failed",
            "state": "reported",
            "status": "failed",
            "reason": "limit_reached",
            "returnedCount": 3,
            "maxReturns": 3,
            "failures": [
                { "index": 0, "command": "cargo test --locked", "exitCode": 101, "timedOut": false }
            ],
            "autoTurnIds": ["t-2", "t-3", "t-4"]
        }),
        Some(SessionCheckUsageSummary {
            turns: 3,
            unknown_turns: 0,
            usage_status: "observed".to_string(),
            totals: Some(TokenCountsSummary {
                total_tokens: 12345,
                ..Default::default()
            }),
        }),
    )
}

fn not_run(fx: &mut FixtureCx) -> GalleryView {
    pane(
        fx,
        json!({
            "kind": "completion_check",
            "chainId": "cc-not-run",
            "state": "reported",
            "status": "not_run",
            "reason": "approval_required",
            "returnedCount": 0,
            "maxReturns": 3,
            "autoTurnIds": []
        }),
        None,
    )
}

fn active(fx: &mut FixtureCx) -> GalleryView {
    pane(
        fx,
        json!({
            "kind": "completion_check",
            "chainId": "cc-active",
            "state": "check_running",
            "status": null,
            "returnedCount": 1,
            "maxReturns": 3,
            "autoTurnIds": ["t-2"]
        }),
        None,
    )
}
