use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::ops_studios::GithubPrRecord;
use gpui::{AppContext, IntoElement, ParentElement, Styled, div, px};
use serde_json::{Value, json};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::selectable_text::ChatTextSelection;
use crate::swarm_details::{SwarmDetails, SwarmIdGroup};
use crate::theme::{ThemePalette, space};
use crate::todo_list::TodoList;
use crate::todo_section::{TodoField, TodoMove, TodoSection, TodoView};
use crate::work_board::WorkBoard;
use crate::work_panel::{
    WorkHeaderActions, WorkPanel, WorkPanelView, WorkPrFeed, render_brief_bar, render_work_header,
};
use crate::work_request::{WorkAnswer, WorkRequestState};
use crate::work_request_card::WorkRequestView;

const SOURCES: &[&str] = &["work_panel.rs", "todo_list.rs"];
const TODO_SOURCES: &[&str] = &["todo_section.rs", "work_panel.rs"];
const CHAT_SOURCES: &[&str] = &["work_panel.rs", "work_host.rs", "swarm_details.rs"];
const REQUEST_SOURCES: &[&str] = &["work_request_card.rs"];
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
    "stopped", Blocked, stopped, || sv(&["확인 필요", "멈춤", "실패", "agy · 전체 정지로 멈췄어요", "취소했어요", "이어서 하기", "전체 정지 중이에요. 전체 정지를 푼 뒤 눌러 주세요."]), None;
    "long-text", LongText, long_text, || sv(&[LONG_TITLE, LONG_BRANCH]), None;
);

pub const TODO_ENTRIES: &[GalleryEntry] = gallery_entries!(WorkTodos, TODO_SOURCES;
    "typical", Typical, todo_typical, || sv(&["할 일 1/6", "추가", "2개 더 보기", "남은 할 일 이어서 하기", "바뀐 기록", "나눈 작업이 없어요"]), None;
    "reading", Dense, todo_reading, || sv(&["지킬 것", "저녁 9시 뒤에는 보내지 않기", "완료", "진행", "막힘", "빼기"]), None;
    "adding", Typical, todo_adding, || sv(&["닫기", "저장"]), None;
    "saving", Busy, todo_saving, || sv(&["저장하는 중…"]), None;
    "failed", Blocked, todo_failed, || sv(&["서버와 통신하지 못했어요. 연결을 확인해 주세요.", "바뀐 기록 다시 불러오기"]), None;
    "changes", Dense, todo_changes, || sv(&["접기", "더함 · 포스터 시안 고르기", "완료 · 나눈 계획 승인받기"]), None;
    "archived", Blocked, todo_archived, || sv(&["보관된 대화라 볼 수만 있어요.", "근거", "계획을 승인함"]), None;
    "written-by-ai", Typical, todo_plan, || sv(&["할 일 1/3", "진행 중"]), None;
    "nothing-yet", Empty, todo_empty, || sv(&["할 일", "추가"]), None;
    "long-text", LongText, todo_long_text, || sv(&[LONG_TITLE, LONG_BRANCH]), None;
);

pub const CHAT_ENTRIES: &[GalleryEntry] = gallery_entries!(WorkChatCards, CHAT_SOURCES;
    "typical", Typical, chat_cards, || sv(&["작업 4개", "확인 필요 1 · 진행 중 2 · 대기 1", "PM 대화로 돌아가기 · 새 답 2"]), None;
    "stopped", Blocked, chat_stopped, || sv(&["멈춤", "이어서 하기"]), None;
    "plan-details", Dense, plan_details, || sv(&["자세히 접기", "계획 ID", "작업 ID", "실행 ID", "복사"]), None;
    "long-text", LongText, chat_long_text, || sv(&[LONG_TITLE]), None;
);

pub const REQUEST_ENTRIES: &[GalleryEntry] = gallery_entries!(WorkRequests, REQUEST_SOURCES;
    "choice", Typical, request_choice, || sv(&["모집 포스터 시안 2장", "시안을 골라 주세요", "이걸로 고르기", "브라우저에서 보기", "고칠 점 말하기"]), None;
    "approval", Typical, request_approval, || sv(&["문구를 확인해 주세요", "승인"]), None;
    "question", Typical, request_question, || sv(&["어느 지역을 볼까요?", "서울", "부산", "직접 답하기"]), None;
    "send", Dense, request_send, || sv(&["보내는 계정", "받는 곳", "승인하고 보내기", "보내지 않기"]), None;
    "send-check", Typical, request_send_check, || sv(&["보내졌어요", "보내지지 않았어요"]), None;
    "writing", Dense, request_writing, || sv(&["고칠 점 보내기", "닫기"]), None;
    "sending", Busy, request_sending, || sv(&["답을 보내는 중이에요."]), None;
    "loading", Busy, request_loading, || sv(&["내용을 불러오는 중이에요."]), None;
    "failed", Blocked, request_failed, || sv(&["다시 불러오기"]), None;
    "refused", Blocked, request_refused, || sv(&["전체 정지 중이에요. 전체 정지를 푼 뒤 눌러 주세요.", "승인하고 보내기"]), None;
    "long-text", LongText, request_long_text, || sv(&[LONG_TITLE]), None;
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
        let mut panel = WorkPanel::new(cx);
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
            todo: TodoView {
                session: "s-dev".into(),
                plan: Some(Arc::new(todo)),
                ..Default::default()
            },
            ..view(story(), "s-dev")
        },
        WorkPrFeed::default(),
        |_, _| {},
    )
}

fn todo_item(id: &str, turn: i64, title: &str, status: &str) -> Value {
    json!({
        "id": id, "sessionId": PM, "originTurnSeq": turn, "title": title, "status": status,
        "verbatimConstraint": null, "evidenceRef": null
    })
}

fn todo_story() -> Vec<Value> {
    vec![
        with(
            todo_item("plan", 1, "나눈 계획 승인받기", "verified_done"),
            json!({"evidenceRef": "계획을 승인함"}),
        ),
        todo_item("poster", 2, "포스터 시안 고르기", "in_progress"),
        todo_item("merge", 3, "신청 화면 PR 확인하고 병합하기", "blocked"),
        todo_item("map", 4, "오시는 길 그림 넣기", "dropped_by_user"),
        todo_item("publish", 5, "게시 승인받기", "open"),
        todo_item("banner", 6, "안내 배너 바꾸기", "open"),
        with(
            todo_item("message", 7, "안내 문자 보내기", "open"),
            json!({"verbatimConstraint": "저녁 9시 뒤에는 보내지 않기"}),
        ),
    ]
}

fn todo_view(items: Vec<Value>) -> TodoView {
    let change = |id: &str, action: &str, status: &str, title: &str| json!({"workItemId": id, "action": action, "toStatus": status, "title": title});
    let read = |value: Value| serde_json::from_value(value).expect("todo changes");
    TodoView {
        session: PM.into(),
        items: serde_json::from_value(Value::Array(items)).expect("todo items"),
        changes: read(json!([
            change("plan", "created", "open", "나눈 계획 승인받기"),
            change("poster", "created", "open", "포스터 시안 고르기"),
            change(
                "plan",
                "transitioned",
                "verified_done",
                "나눈 계획 승인받기"
            ),
            change(
                "map",
                "transitioned",
                "dropped_by_user",
                "오시는 길 그림 넣기"
            ),
        ])),
        ..Default::default()
    }
}

fn todo_panel(
    fx: &mut FixtureCx,
    todo: TodoView,
    configure: impl FnOnce(&mut TodoSection, &mut gpui::Context<TodoSection>) + 'static,
) -> GalleryView {
    let view = WorkPanelView {
        viewing: PM.into(),
        now_ms: NOW_MS,
        todo,
        ..Default::default()
    };
    panel(fx, view, WorkPrFeed::default(), |panel, cx| {
        panel.todo.update(cx, configure);
    })
}

fn todo_typical(fx: &mut FixtureCx) -> GalleryView {
    todo_panel(fx, todo_view(todo_story()), |_, _| {})
}

fn todo_reading(fx: &mut FixtureCx) -> GalleryView {
    todo_panel(fx, todo_view(todo_story()), |todo, cx| {
        todo.toggle_item("message", cx);
        todo.write(TodoField::Proof, "문자 32통 보냄".into(), cx);
    })
}

fn todo_adding(fx: &mut FixtureCx) -> GalleryView {
    todo_panel(fx, todo_view(todo_story()), |todo, cx| {
        todo.toggle_form(None, cx);
        todo.write(TodoField::Title, "신청 마감 문구 고치기".into(), cx);
    })
}

fn todo_saving(fx: &mut FixtureCx) -> GalleryView {
    todo_panel(fx, todo_view(todo_story()), |todo, cx| {
        todo.toggle_item("publish", cx);
        todo.move_item(TodoMove::Start, None, cx);
    })
}

fn todo_failed(fx: &mut FixtureCx) -> GalleryView {
    let view = TodoView {
        changes: Vec::new(),
        changes_error: Some("바뀐 기록을 불러오지 못했어요.".into()),
        ..todo_view(todo_story())
    };
    todo_panel(fx, view, |todo, cx| {
        todo.toggle_item("publish", cx);
        todo.move_item(TodoMove::Block, None, cx);
        let message = "서버와 통신하지 못했어요. 연결을 확인해 주세요.";
        todo.finish(PM, Err(message.into()), cx);
    })
}

fn todo_changes(fx: &mut FixtureCx) -> GalleryView {
    todo_panel(fx, todo_view(todo_story()), |todo, cx| {
        todo.toggle_all(cx);
        todo.toggle_changes(cx);
    })
}

fn todo_archived(fx: &mut FixtureCx) -> GalleryView {
    let view = TodoView {
        read_only: true,
        ..todo_view(todo_story())
    };
    todo_panel(fx, view, |todo, cx| todo.toggle_item("plan", cx))
}

fn todo_plan(fx: &mut FixtureCx) -> GalleryView {
    let plan = TodoList::from_item(
        &json!({"status": "in_progress", "todos": [
            {"text": "남은 자리 계산하기", "status": "completed"},
            {"text": "신청 화면에 표시하기", "status": "in_progress"},
            {"text": "검사 실행하기", "status": "pending"}
        ]}),
        false,
    )
    .expect("todo entries");
    let view = TodoView {
        session: PM.into(),
        plan: Some(Arc::new(plan)),
        running: true,
        ..Default::default()
    };
    todo_panel(fx, view, |_, _| {})
}

fn todo_empty(fx: &mut FixtureCx) -> GalleryView {
    let view = TodoView {
        session: PM.into(),
        ..Default::default()
    };
    todo_panel(fx, view, |_, _| {})
}

fn todo_long_text(fx: &mut FixtureCx) -> GalleryView {
    let item = with(
        todo_item("long", 1, LONG_TITLE, "in_progress"),
        json!({"verbatimConstraint": LONG_BRANCH}),
    );
    todo_panel(fx, todo_view(vec![item]), |todo, cx| {
        todo.toggle_item("long", cx);
        todo.toggle_changes(cx);
    })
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
        with(
            task("banner", "ad", "안내 배너", "failed", "codex"),
            json!({"reason": "cancelled"}),
        ),
        with(
            task("publish", "ad", "예약 게시 준비", "paused", "someone-new"),
            json!({"reason": "estop", "sessionId": null, "canPause": false, "canResume": true}),
        ),
    ];
    panel(
        fx,
        WorkPanelView {
            resume_error: Some((
                "publish".into(),
                "전체 정지 중이에요. 전체 정지를 푼 뒤 눌러 주세요.".into(),
            )),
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

fn plan_details(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        let group = |title: Option<&str>, ids: &[(&'static str, &str)]| SwarmIdGroup {
            title: title.map(str::to_string),
            ids: ids
                .iter()
                .map(|(label, id)| (*label, id.to_string()))
                .collect(),
        };
        div()
            .w_full()
            .p(px(space::S4U))
            .child(SwarmDetails {
                key: "gallery-swarm-details".into(),
                groups: vec![
                    group(None, &[("계획 ID", "0198f0a2-6b1e-7c44-9d55-6f0b8a2e4c10")]),
                    group(
                        Some("신청 화면 고치기"),
                        &[
                            ("작업 ID", "0198f0a2-6b1e-7c44-9d55-6f0b8a2e4c11"),
                            ("실행 ID", "run-0198f0a2-6b1e-7c44-9d55-6f0b8a2e4c12"),
                        ],
                    ),
                    group(
                        Some(LONG_TITLE),
                        &[("작업 ID", "0198f0a2-6b1e-7c44-9d55-6f0b8a2e4c13")],
                    ),
                ],
                starts_open: true,
                palette,
            })
            .into_any_element()
    })
}

const POSTER_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' width='360' height='240'><rect width='360' height='240' fill='#f4e3c1'/><circle cx='280' cy='60' r='34' fill='#d9703f'/><rect x='32' y='150' width='180' height='14' fill='#5a4632'/><rect x='32' y='176' width='120' height='10' fill='#8a7660'/></svg>";

fn request_body(kind: &str, title: &str, content: Value, options: Value) -> Value {
    json!({
        "task": {"id": "poster", "title": "모집 포스터 시안 2장"},
        "request": {
            "id": "wreq-poster", "type": kind, "sessionId": "s-poster", "title": title,
            "options": options, "content": content
        },
        "result": null
    })
}

fn request(
    fx: &mut FixtureCx,
    body: Option<Result<Value, String>>,
    configure: impl FnOnce(&mut WorkRequestState),
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let mut state = WorkRequestState::default();
    let title = body
        .as_ref()
        .and_then(|body| body.as_ref().ok())
        .map_or(json!("시안을 골라 주세요"), |body| {
            body["request"]["title"].clone()
        });
    let board = board(vec![with(
        task(
            "poster",
            "design",
            "모집 포스터 시안 2장",
            "needs_review",
            "codex",
        ),
        json!({"request": {"id": "wreq-poster", "title": title}}),
    )]);
    for load in state.sync(Some(&board)) {
        if let Some(body) = &body {
            state.loaded(&load, body.clone());
        }
    }
    configure(&mut state);
    let view = WorkRequestView {
        selection: ChatTextSelection::shared(),
        text_focus: fx.app.focus_handle(),
        input_focus: fx.app.focus_handle(),
        shows_task: true,
        index: 0,
        on_action: Arc::new(|_, _, _| {}),
    };
    Box::new(move || {
        view.selection.borrow_mut().begin_frame();
        div()
            .w_full()
            .p(px(space::S4U))
            .children(state.cards().iter().map(|card| view.render(card, palette)))
            .into_any_element()
    })
}

fn choice_body() -> Value {
    request_body(
        "result",
        "시안을 골라 주세요",
        json!({
            "summary": "두 가지 색으로 그렸어요",
            "options": [
                {"id": "option-1", "title": "따뜻한 색", "format": "svg", "content": POSTER_SVG},
                {"id": "option-2", "title": "차가운 색", "format": "html", "content": "<p>차가운 색</p>"}
            ]
        }),
        json!([{"id": "option-1", "title": "따뜻한 색"}, {"id": "option-2", "title": "차가운 색"}]),
    )
}

fn approval_body(content: &str) -> Value {
    request_body(
        "result",
        "문구를 확인해 주세요",
        json!({"summary": null, "format": "markdown", "content": content}),
        json!([]),
    )
}

fn send_content() -> Value {
    json!({
        "connectorId": "team-mail", "kind": "gmail", "accountLabel": "홍보 메일", "botId": "publisher",
        "recipients": ["press@example.com", "partner@example.com"], "subject": "신청 안내",
        "body": "내일 10시에 신청을 엽니다.\n자리는 스무 개예요.", "threadId": null
    })
}

fn send_body() -> Value {
    request_body(
        "send",
        "홍보 메일(으)로 보낼까요?",
        send_content(),
        json!([]),
    )
}

fn request_choice(fx: &mut FixtureCx) -> GalleryView {
    request(fx, Some(Ok(choice_body())), |_| {})
}

fn request_approval(fx: &mut FixtureCx) -> GalleryView {
    let copy = "## 봄밤 낭독회\n\n**내일** 오전 10시에 신청을 열어요.\n\n- 함께 읽을 스무 분\n- [신청하기](https://example.com/apply)";
    request(fx, Some(Ok(approval_body(copy))), |_| {})
}

fn request_question(fx: &mut FixtureCx) -> GalleryView {
    let body = request_body(
        "question",
        "어느 지역을 볼까요?",
        json!({"context": "두 곳의 자료가 있어요"}),
        json!([{"id": "option-1", "title": "서울"}, {"id": "option-2", "title": "부산"}]),
    );
    request(fx, Some(Ok(body)), |_| {})
}

fn request_send(fx: &mut FixtureCx) -> GalleryView {
    request(fx, Some(Ok(send_body())), |_| {})
}

fn request_send_check(fx: &mut FixtureCx) -> GalleryView {
    let body = request_body(
        "send_check",
        "보냈는지 확인해 주세요",
        send_content(),
        json!([{"id": "sent", "title": "보내졌어요"}, {"id": "not_sent", "title": "보내지지 않았어요"}]),
    );
    request(fx, Some(Ok(body)), |_| {})
}

fn request_writing(fx: &mut FixtureCx) -> GalleryView {
    request(fx, Some(Ok(choice_body())), |state| {
        state.write("wreq-poster", true);
        state.type_text("wreq-poster", "날짜를 더 크게 써 주세요".into());
    })
}

fn request_sending(fx: &mut FixtureCx) -> GalleryView {
    request(fx, Some(Ok(choice_body())), |state| {
        state.begin("wreq-poster", WorkAnswer::Pick("option-1".into()));
    })
}

fn request_loading(fx: &mut FixtureCx) -> GalleryView {
    request(fx, None, |_| {})
}

fn request_failed(fx: &mut FixtureCx) -> GalleryView {
    let message = "서버와 통신하지 못했어요. 연결을 확인해 주세요.";
    request(fx, Some(Err(message.into())), |_| {})
}

fn request_refused(fx: &mut FixtureCx) -> GalleryView {
    request(fx, Some(Ok(send_body())), |state| {
        state.begin("wreq-poster", WorkAnswer::Allow);
        state.finish(
            "wreq-poster",
            Err("전체 정지 중이에요. 전체 정지를 푼 뒤 눌러 주세요.".into()),
        );
    })
}

fn request_long_text(fx: &mut FixtureCx) -> GalleryView {
    let mut body = approval_body(&format!("{LONG_TITLE}\n\n{LONG_BRANCH}"));
    body["request"]["title"] = LONG_TITLE.into();
    body["request"]["content"]["summary"] = LONG_TITLE.into();
    request(fx, Some(Ok(body)), |_| {})
}
