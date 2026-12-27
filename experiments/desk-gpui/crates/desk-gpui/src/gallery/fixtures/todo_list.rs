use std::sync::Arc;

use gpui::{AppContext, IntoElement};
use serde_json::{Value, json};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::thread_pane::{ThreadItemView, ThreadPane, ThreadRoleKind};
use crate::todo_list::TodoList;

const SOURCES: &[&str] = &["todo_list.rs", "thread_pane.rs"];
const SESSION_ID: &str = "session-todo-list";
const LONG_TEXT: &str = "신청 화면에 모집 기간과 남은 자리를 함께 보여 주고 마감된 뒤에는 신청 단추 대신 다음 모집 일정을 안내하도록 바꾸기";
const LONG_PATH: &str = "experiments/desk-gpui/crates/desk-gpui/src/features/workflows/very-long-nested-module-path-validation-spec.rs";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(TodoList, SOURCES;
    "typical", Typical, typical, || sv(&["할 일 2/4", "신청 마감 처리", "진행 중", "검사 4개 실행"]), None;
    "stopped", Blocked, stopped, || sv(&["할 일 2/4", "신청 마감 처리", "멈춤"]), None;
    "dense", Dense, dense, || sv(&["할 일 5/12", "작업 단계 12"]), None;
    "long-text", LongText, long_text, || sv(&["할 일 1/2", LONG_TEXT, LONG_PATH]), None;
);

fn pane(fx: &mut FixtureCx, status: &str, todos: Value) -> GalleryView {
    let theme = fx.theme;
    let list = TodoList::from_item(&json!({ "status": status, "todos": todos }), false)
        .expect("todo entries");
    let pane = fx.app.new(|cx| {
        let mut pane = ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
        pane.theme_mode = theme;
        pane.begin_session_load(SESSION_ID);
        pane.set_items(
            SESSION_ID.into(),
            vec![ThreadItemView {
                id: "item-todo".into(),
                badge: list.title(),
                body: list.plain_text(),
                role_kind: ThreadRoleKind::TodoList(Arc::new(list)),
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

fn apply_steps() -> Value {
    json!([
        { "text": "신청 화면과 저장 위치 찾기", "status": "completed" },
        { "text": "모집 기간과 남은 자리 표시", "status": "completed" },
        { "text": "신청 마감 처리", "status": "in_progress" },
        { "text": "검사 4개 실행", "status": "pending" }
    ])
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    pane(fx, "in_progress", apply_steps())
}

fn stopped(fx: &mut FixtureCx) -> GalleryView {
    pane(fx, "completed", apply_steps())
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let todos = (1..=12)
        .map(|step| {
            let status = match step {
                1..=5 => "completed",
                6 => "in_progress",
                _ => "pending",
            };
            json!({ "text": format!("작업 단계 {step}"), "status": status })
        })
        .collect();
    pane(fx, "in_progress", Value::Array(todos))
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    pane(
        fx,
        "in_progress",
        json!([
            { "text": LONG_TEXT, "status": "completed" },
            { "text": LONG_PATH, "status": "in_progress" }
        ]),
    )
}
