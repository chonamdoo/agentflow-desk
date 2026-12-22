use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::ops_studios::GithubPrRecord;
use gpui::{AppContext, IntoElement, ParentElement, Styled, div, px};
use serde_json::{Value, json};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, space};
use crate::todo_list::TodoList;
use crate::work_board::WorkBoard;
use crate::work_panel::{
    WorkHeaderActions, WorkPanel, WorkPanelView, WorkPrFeed, render_brief_bar, render_work_header,
};

const SOURCES: &[&str] = &["work_panel.rs", "todo_list.rs"];
const CHAT_SOURCES: &[&str] = &["work_panel.rs", "work_host.rs"];
const NOW_MS: i64 = 1_798_002_360_000;
const PM: &str = "pm-1";
const LONG_TITLE: &str = "신청 화면에 모집 기간과 남은 자리를 함께 보여 주고 마감된 뒤에는 다음 모집 일정을 안내하도록 바꾸는 작업";
const LONG_BRANCH: &str =
    "feature/2631-apply-form-recruiting-period-and-remaining-seats-with-very-long-branch-name";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(WorkPanel, SOURCES;
    "typical", Typical, typical, || sv(&["동시에 하는 작업", "2개 진행 중 · 1개 확인 필요", "PM 대화", "기다리는 작업 1", "연결된 PR 1", "+38", "−12"]), None;
    "work-session", Busy, work_session, || sv(&["새 답이 있어요", "할 일 2/4", "신청 마감 처리"]), None;
    "pr-open", Dense, pr_open, || sv(&["브랜치", "검사 4개 통과", "변경 보기", "병합하기"]), None;
    "finished", Dense, finished, || sv(&["모두 끝났어요", "끝난 작업 4"]), None;
    "empty", Empty, empty, || sv(&["나눈 작업이 없어요"]), None;
    "stopped", Blocked, stopped, || sv(&["확인 필요", "멈춤", "실패", "agy · 전체 정지로 멈췄어요"]), None;
    "long-text", LongText, long_text, || sv(&[LONG_TITLE, LONG_BRANCH]), None;
);

pub const CHAT_ENTRIES: &[GalleryEntry] = gallery_entries!(WorkChatCards, CHAT_SOURCES;
    "typical", Typical, chat_cards, || sv(&["작업 4개", "확인 필요 1 · 진행 중 2 · 대기 1", "PM 대화로 돌아가기 · 새 답 2"]), None;
    "stopped", Blocked, chat_stopped, || sv(&["멈춤", "이어서 하기"]), None;
    "long-text", LongText, chat_long_text, || sv(&[LONG_TITLE]), None;
);

fn task(id: &str, kind: &str, title: &str, status: &str, provider: &str) -> Value {
    json!({
        "id": id, "ref": id, "batchId": "batch-1", "kind": kind, "title": title,
        "status": status, "reason": null, "activity": null, "completion": "human_choice",
        "waitingFor": [], "todo": null, "provider": provider, "model": "모델 이름",
        "sessionId": format!("s-{id}"), "runId": null,
        "startedAt": "2026-12-23T05:00:00.000Z", "endedAt": null, "elapsedMs": 0,
        "canPause": true, "canResume": false
    })
}

fn with(mut task: Value, fields: Value) -> Value {
    for (key, value) in fields.as_object().expect("fields") {
        task[key] = value.clone();
    }
    task
}

fn story() -> Vec<Value> {
    vec![
        with(
            task(
                "dev",
                "dev",
                "신청 화면에 모집 기간과 남은 자리 표시",
                "running",
                "claude",
            ),
            json!({"activity": "신청 마감 처리 중", "todo": {"done": 2, "total": 4}, "completion": "checks"}),
        ),
        with(
            task(
                "poster",
                "design",
                "모집 포스터 시안 2장",
                "needs_review",
                "codex",
            ),
            json!({"reason": "result", "activity": "시안 2장이 나왔어요"}),
        ),
        with(
            task("copy", "ad", "모집 문구 3가지", "running", "agy"),
            json!({"activity": "두 번째 문구 쓰는 중", "todo": {"done": 1, "total": 3}}),
        ),
        with(
            task("publish", "ad", "예약 게시 준비", "waiting", "someone-new"),
            json!({
                "reason": "dependency", "sessionId": null, "startedAt": null,
                "waitingFor": [
                    {"ref": "poster", "title": "모집 포스터 시안 2장"},
                    {"ref": "copy", "title": "모집 문구 3가지"}
                ]
            }),
        ),
    ]
}

fn board(tasks: Vec<Value>) -> Arc<WorkBoard> {
    Arc::new(
        WorkBoard::from_wire(&json!({
            "schema": "desk-work-tasks/1", "sessionId": PM, "projectId": "p-1", "revision": "r",
            "pm": {"answerCount": 4}, "tasks": tasks
        }))
        .expect("work board"),
    )
}

fn view(tasks: Vec<Value>, viewing: &str) -> WorkPanelView {
    WorkPanelView {
        board: Some(board(tasks)),
        viewing: viewing.to_string(),
        now_ms: NOW_MS,
        worktree_branches: vec![("s-dev".into(), "apply-form".into())],
        ..Default::default()
    }
}

fn prs(title: &str, branch: &str, state: &str) -> WorkPrFeed {
    let record: GithubPrRecord = serde_json::from_value(json!({
        "id": "p-1:42", "projectId": "p-1", "number": 42, "title": title, "state": state,
        "headBranch": branch, "baseBranch": "main", "sessionId": "s-dev",
        "checks": {"total": 4, "passed": 4, "failed": 0, "pending": 0}
    }))
    .expect("pr");
    WorkPrFeed {
        records: vec![record],
        lines: HashMap::from([(42, (38, 12))]),
        ..Default::default()
    }
}

fn panel(
    fx: &mut FixtureCx,
    view: WorkPanelView,
    prs: WorkPrFeed,
    configure: impl FnOnce(&mut WorkPanel, &mut gpui::Context<WorkPanel>) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let panel = fx.app.new(|cx| {
        let mut panel = WorkPanel::new();
        panel.set_theme(theme, cx);
        panel.set_view(view, cx);
        panel.set_prs(prs, cx);
        configure(&mut panel, cx);
        panel
    });
    Box::new(move || {
        div()
            .w(px(crate::DIFF_PANE_WIDTH_PX))
            .h_full()
            .flex()
            .flex_col()
            .child(panel.clone())
            .into_any_element()
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    panel(
        fx,
        view(story(), PM),
        prs(
            "신청 화면에 모집 기간과 남은 자리 표시",
            "apply-form",
            "draft",
        ),
        |_, _| {},
    )
}

fn work_session(fx: &mut FixtureCx) -> GalleryView {
    let todo = TodoList::from_item(
        &json!({"status": "in_progress", "todos": [
            {"text": "신청 화면과 저장 위치 찾기", "status": "completed"},
            {"text": "모집 기간과 남은 자리 표시", "status": "completed"},
            {"text": "신청 마감 처리", "status": "in_progress"},
            {"text": "검사 4개 실행", "status": "pending"}
        ]}),
        false,
    )
    .expect("todo entries");
    panel(
        fx,
        WorkPanelView {
            unread: 2,
            todo: Some(Arc::new(todo)),
            ..view(story(), "s-dev")
        },
        WorkPrFeed::default(),
        |_, _| {},
    )
}

fn pr_open(fx: &mut FixtureCx) -> GalleryView {
    panel(
        fx,
        view(story(), "s-dev"),
        prs(
            "신청 화면에 모집 기간과 남은 자리 표시",
            "apply-form",
            "open",
        ),
        |panel, cx| panel.toggle_pr(42, cx),
    )
}

fn finished(fx: &mut FixtureCx) -> GalleryView {
    let done = story()
        .into_iter()
        .map(|task| {
            with(
                task,
                json!({
                    "status": "done", "reason": null, "activity": null,
                    "startedAt": "2026-12-23T05:00:00.000Z",
                    "endedAt": "2026-12-23T05:14:00.000Z", "elapsedMs": 840_000
                }),
            )
        })
        .collect();
    panel(fx, view(done, PM), WorkPrFeed::default(), |panel, cx| {
        panel.toggle_finished(cx)
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    panel(fx, view(Vec::new(), PM), WorkPrFeed::default(), |_, _| {})
}

fn stopped_task() -> Value {
    with(
        task("copy", "ad", "모집 문구 3가지", "paused", "agy"),
        json!({"reason": "estop", "canPause": false, "canResume": true}),
    )
}

fn stopped(fx: &mut FixtureCx) -> GalleryView {
    let tasks = vec![
        task(
            "poster",
            "design",
            "모집 포스터 시안 2장",
            "a-new-state",
            "someone-new",
        ),
        stopped_task(),
        with(
            task("dev", "dev", "신청 화면 고치기", "failed", "claude"),
            json!({"reason": "run_failed"}),
        ),
    ];
    panel(
        fx,
        WorkPanelView {
            error: Some("작업 목록을 새로 읽지 못했어요. 연결을 확인해 주세요.".into()),
            ..view(tasks, PM)
        },
        WorkPrFeed::default(),
        |_, _| {},
    )
}

fn long_task() -> Value {
    with(
        task("dev", "dev", LONG_TITLE, "running", "claude"),
        json!({
            "activity": "experiments/desk-gpui/crates/desk-gpui/src/features/workflows/very-long-nested-module-path.rs 고치는 중",
            "todo": {"done": 11, "total": 12}
        }),
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    panel(
        fx,
        view(vec![long_task()], PM),
        prs(LONG_TITLE, LONG_BRANCH, "open"),
        |panel, cx| panel.toggle_pr(42, cx),
    )
}

fn cards(fx: &mut FixtureCx, tasks: Vec<Value>, fold: Option<bool>, unread: u64) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let board = board(tasks);
    Box::new(move || {
        let actions = WorkHeaderActions {
            on_back: Some(Box::new(|_, _| {})),
            on_resume: Box::new(|_, _| {}),
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .p(px(space::S4U))
            .child(render_brief_bar(&board, fold, palette, |_, _| {}))
            .child(render_work_header(
                &board.tasks[0],
                &Default::default(),
                unread,
                false,
                None,
                palette,
                actions,
            ))
            .into_any_element()
    })
}

fn chat_cards(fx: &mut FixtureCx) -> GalleryView {
    cards(fx, story(), None, 2)
}

fn chat_stopped(fx: &mut FixtureCx) -> GalleryView {
    cards(fx, vec![stopped_task()], Some(false), 0)
}

fn chat_long_text(fx: &mut FixtureCx) -> GalleryView {
    cards(fx, vec![long_task()], Some(true), 0)
}
