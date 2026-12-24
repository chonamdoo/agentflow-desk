use std::sync::Arc;

use desk_protocol::file_evidence::FileEvidence;
use gpui::{AppContext, IntoElement};
use serde_json::json;

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::thread_pane::{ThreadItemView, ThreadPane, ThreadRoleKind};

const SOURCES: &[&str] = &["turn_diff.rs"];
const SESSION_ID: &str = "session-turn-diff";
const LONG_PATH: &str = "experiments/desk-gpui/crates/desk-gpui/src/features/workflows/very-long-nested-module-path-validation-spec.rs";
const LONG_PATCH: &str = "+pub fn verify_long_nested_workflow_boundary_and_report_status(status: &str) -> bool { !status.is_empty() }";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(TurnDiff, SOURCES;
    "typical", Typical, typical, || sv(&["파일 기록 1건 접기", "파일 수정 (적용됨)", "src/lib.rs"]), None;
    "empty", Empty, empty, || sv(&["저장된 파일 기록이 없습니다."]), None;
    "dense", Dense, dense, || sv(&["파일 기록 일부 3건 접기", "변경 내용을 일부만 표시합니다."]), None;
    "blocked", Blocked, blocked, || sv(&["파일 기록 1건 접기", "파일 수정 (실패)", "변경 내용이 생략되었습니다."]), None;
    "long-text", LongText, long_text, || sv(&["파일 기록 1건 접기", LONG_PATH, LONG_PATCH]), None;
);

fn make_evidence(value: serde_json::Value) -> Arc<FileEvidence> {
    let desk_protocol::Item::AssistantMessage(msg) = serde_json::from_value(json!({
        "kind": "assistant_message",
        "status": "completed",
        "id": "a",
        "text": "답변",
        "fileEvidence": value
    }))
    .unwrap() else {
        panic!("assistant message missing");
    };
    msg.file_evidence.unwrap()
}

fn build_pane(fx: &mut FixtureCx, evidence: Arc<FileEvidence>, expand: bool) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
        pane.theme_mode = theme;
        pane.begin_session_load(SESSION_ID);
        pane.set_items(
            SESSION_ID.into(),
            vec![ThreadItemView {
                id: "item-diff".into(),
                badge: "Assistant".into(),
                role_kind: ThreadRoleKind::Assistant,
                body: "파일 변경 결과를 정리했습니다.".into(),
                meta: None,
                error_summary: None,
                file_evidence: Some(evidence),
                genui_blocks: None,
                output_hidden: false,
            }],
        );
        pane.displayed_session_id = Some(SESSION_ID.into());
        pane.session_status = "idle".into();
        if expand {
            pane.toggle_file_record(0, "item-diff", cx);
        }
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let ev = make_evidence(json!({
        "files": [{
            "action": "edit",
            "state": "applied",
            "path": "src/lib.rs",
            "patch": "@@ -1,2 +1,2 @@\n-old()\n+new()"
        }],
        "truncated": false
    }));
    build_pane(fx, ev, true)
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    let ev = make_evidence(json!({ "files": [], "truncated": false }));
    build_pane(fx, ev, false)
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let long_lines = (0..30)
        .map(|i| format!("+line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let ev = make_evidence(json!({
        "files": [
            { "action": "add", "state": "applied", "path": "src/a.rs", "patch": long_lines },
            { "action": "edit", "state": "reported", "path": "src/b.rs", "patch": "" },
            { "action": "read", "state": "read", "path": "src/c.rs" }
        ],
        "truncated": true
    }));
    build_pane(fx, ev, true)
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    let ev = make_evidence(json!({
        "files": [{
            "action": "edit",
            "state": "failed",
            "path": "src/blocked.rs",
            "patchTruncated": true
        }],
        "truncated": false
    }));
    build_pane(fx, ev, true)
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let ev = make_evidence(json!({
        "files": [{
            "action": "edit",
            "state": "applied",
            "path": LONG_PATH,
            "patch": LONG_PATCH
        }],
        "truncated": false
    }));
    build_pane(fx, ev, true)
}
