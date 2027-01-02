use std::sync::Arc;

use desk_protocol::{WorkTaskDetailResponse, WorkTaskListResponse};
use gpui::{IntoElement, ParentElement, ScrollHandle, Styled, div, px, rgb};
use serde_json::json;

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::pm_work_tasks::{
    PmWorkTaskActionError, PmWorkTaskBackBarCallbacks, PmWorkTaskBackBarProps,
    PmWorkTaskDecisionCallbacks, PmWorkTaskListCallbacks, PmWorkTasksUiState,
    render_pm_work_task_back_bar, render_pm_work_task_decision_card,
    render_pm_work_task_list_panel, render_pm_work_task_mobile_pill,
    render_pm_work_task_sheet_overlay,
};
use crate::theme::{ThemePalette, space};
use crate::ui_components::nara::NaraDisplayLang;

const SOURCES: &[&str] = &["pm_work_tasks.rs"];
const LONG_TASK_TITLE: &str =
    "신규 서비스 출시 안내 메일 발송 전 수신자 목록과 일정 문구 최종 점검 작업";
const LONG_BODY: &str = "좁은 화면과 넓은 화면에서 PM 담당 작업 목록과 결과 확인 카드의 본문이 찌그러지거나 가로로 넘치지 않고 자연스럽게 줄바꿈되는지 확인하는 예시 본문입니다. ";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(PmWorkTasks, SOURCES;
    "typical", Typical, typical, || sv(&[
        "id:pm-work-task-back-bar",
        "id:work-task-back-to-pm",
        "PM 대화",
        "+2",
        "id:pm-task-decision-slice-mail",
        "발송 별도 승인",
        "발송 승인",
        "id:pm-work-tasks-panel",
        "작업 목록",
        "안내 메일",
        "id:pm-work-tasks-mobile-trigger",
        "작업 3",
    ]), None;
    "empty", Empty, empty, || sv(&["id:pm-work-tasks-panel", "작업 목록", "표시할 작업이 없어요."]), None;
    "loading", Busy, loading, || sv(&["id:pm-work-tasks-panel", "작업 목록을 불러오는 중이에요…"]), None;
    "error", Blocked, error, || sv(&[
        "id:pm-work-tasks-panel",
        "작업 목록을 불러오지 못했어요.",
        "id:pm-work-tasks-retry-btn",
        "다시 시도",
        "지난 시도 · 읽기 전용",
    ]), None;
    "choice-attempts", Dense, choice_attempts, || sv(&[
        "id:pm-task-more-menu",
        "멈추기",
        "결과 확인",
        "시안을 골라 주세요",
        "따뜻한 색",
        "차가운 색",
        "지난 시도",
        "읽기 전용 열기",
    ]), None;
    "blocked", Blocked, blocked, || sv(&[
        "id:pm-work-tasks-panel",
        "막힘",
        "이 프로젝트에 ‘자동’ 이상 권한이 정해지지 않아 작업자가 혼자 일할 수 없어요. 프로젝트 권한을 ‘자동’ 이상으로 고르면 이어서 시작해요.",
        "id:pm-work-task-unblock-slice-poster",
        "프로젝트 권한 열기",
    ]), None;
    "sheet-overlay", Dense, sheet_overlay, || sv(&[
        "id:pm-work-tasks-sheet-backdrop",
        "id:pm-work-tasks-sheet-panel",
        "id:pm-work-tasks-sheet-close",
        "닫기",
        "id:pm-work-tasks-panel",
        "포스터 시안",
    ]), None;
    "long-text", LongText, long_text, || sv(&[
        "id:pm-work-tasks-panel",
        LONG_TASK_TITLE,
        "결과 확인",
        "승인",
        "거절",
    ]), None;
);

fn list_callbacks() -> PmWorkTaskListCallbacks {
    PmWorkTaskListCallbacks {
        on_select_filter: Arc::new(|_, _, _| {}),
        on_open_task: Arc::new(|_, _, _, _| {}),
        on_retry: Arc::new(|_, _| {}),
        on_unblock: Arc::new(|_, _, _| {}),
        on_continue_team: Some(Arc::new(|_, _, _| {})),
        can_continue_team: true,
    }
}

fn back_bar_callbacks() -> PmWorkTaskBackBarCallbacks {
    PmWorkTaskBackBarCallbacks {
        on_back_to_pm: Arc::new(|_, _| {}),
        on_toggle_menu: Arc::new(|_, _| {}),
        on_mutate: Arc::new(|_, _, _, _| {}),
        on_continue_team: Some(Arc::new(|_, _, _| {})),
        on_unblock: Some(Arc::new(|_, _, _| {})),
    }
}

fn decision_callbacks() -> PmWorkTaskDecisionCallbacks {
    PmWorkTaskDecisionCallbacks {
        on_respond: Arc::new(|_, _, _, _, _, _| {}),
        on_open_attempt: Arc::new(|_, _, _, _| {}),
    }
}

fn sample_list() -> WorkTaskListResponse {
    serde_json::from_value(json!({
        "schema": "desk-work-tasks/1",
        "sessionId": "session-pm",
        "projectId": "project-1",
        "revision": "0123456789abcdef",
        "pm": { "answerCount": 2, "latestAnswerAt": "2026-12-30T05:00:00Z" },
        "tasks": [
            {
                "id": "slice-mail",
                "ref": "mail",
                "batchId": "plan",
                "kind": "ad",
                "title": "안내 메일",
                "status": "needs_review",
                "reason": "send",
                "activity": "홍보 메일(으)로 보낼까요?",
                "completion": "human_approval",
                "waitingFor": [],
                "todo": null,
                "provider": "claude",
                "model": "model",
                "effort": null,
                "attempt": 1,
                "sessionId": "session-mail",
                "runId": null,
                "changedFiles": 0,
                "startedAt": "2026-12-30T05:00:00Z",
                "endedAt": null,
                "elapsedMs": 60000,
                "canPause": true,
                "canResume": false,
                "request": {
                    "id": "wreq-mail",
                    "type": "send",
                    "title": "홍보 메일(으)로 보낼까요?",
                    "sessionId": "session-mail",
                    "createdAt": "2026-12-30T05:00:00Z",
                    "options": []
                }
            },
            {
                "id": "slice-poster",
                "ref": "poster",
                "batchId": "plan",
                "kind": "design",
                "title": "포스터 시안",
                "status": "running",
                "reason": null,
                "activity": "시안을 준비하고 있어요",
                "completion": "human_choice",
                "waitingFor": [],
                "todo": { "done": 2, "total": 4 },
                "provider": "claude",
                "model": "model",
                "effort": null,
                "attempt": 1,
                "sessionId": "session-poster",
                "runId": null,
                "changedFiles": 2,
                "startedAt": "2026-12-30T05:00:00Z",
                "endedAt": null,
                "elapsedMs": 120000,
                "canPause": true,
                "canResume": false,
                "request": null
            },
            {
                "id": "slice-copy",
                "ref": "copy",
                "batchId": "plan",
                "kind": "ad",
                "title": "광고 문구",
                "status": "done",
                "reason": null,
                "activity": "문구 승인 완료",
                "completion": "human_approval",
                "waitingFor": [],
                "todo": null,
                "provider": "claude",
                "model": "model",
                "effort": null,
                "attempt": 1,
                "sessionId": "session-copy",
                "runId": null,
                "changedFiles": 0,
                "startedAt": "2026-12-30T04:50:00Z",
                "endedAt": "2026-12-30T04:55:00Z",
                "elapsedMs": 300000,
                "canPause": false,
                "canResume": false,
                "request": null
            }
        ]
    }))
    .expect("gallery pm work tasks list")
}

fn loaded_state(list: WorkTaskListResponse) -> PmWorkTasksUiState {
    let mut state = PmWorkTasksUiState::default();
    let (conn, parent, seq) =
        state.begin_list_load(list.session_id.clone(), Some(list.project_id.clone()));
    let _ = state.accept_list(conn, &parent, seq, Ok(list), false);
    state
}

fn sample_send_detail() -> WorkTaskDetailResponse {
    serde_json::from_value(json!({
        "task": {
            "id": "slice-mail",
            "ref": "mail",
            "batchId": "plan",
            "kind": "ad",
            "title": "안내 메일",
            "status": "needs_review",
            "reason": "send",
            "activity": "홍보 메일(으)로 보낼까요?",
            "completion": "human_approval",
            "waitingFor": [],
            "todo": null,
            "provider": "claude",
            "model": "model",
            "effort": null,
            "attempt": 1,
            "sessionId": "session-mail",
            "runId": null,
            "changedFiles": 0,
            "startedAt": "2026-12-30T05:00:00Z",
            "endedAt": null,
            "elapsedMs": 60000,
            "canPause": true,
            "canResume": false,
            "request": {
                "id": "wreq-mail",
                "type": "send",
                "title": "홍보 메일(으)로 보낼까요?",
                "sessionId": "session-mail",
                "createdAt": "2026-12-30T05:00:00Z",
                "options": []
            }
        },
        "request": {
            "id": "wreq-mail",
            "type": "send",
            "title": "홍보 메일(으)로 보낼까요?",
            "sessionId": "session-mail",
            "createdAt": "2026-12-30T05:00:00Z",
            "options": [],
            "content": {
                "accountLabel": "홍보 메일",
                "body": "내일 10시에 신청을 엽니다.",
                "botId": "publisher",
                "connectorId": "team-mail",
                "kind": "gmail",
                "recipients": ["press@example.com", "partner@example.com"],
                "subject": "신청 안내",
                "threadId": "thread-1"
            }
        },
        "result": null,
        "attempts": []
    }))
    .expect("gallery pm send detail")
}

fn sample_choice_detail() -> WorkTaskDetailResponse {
    serde_json::from_value(json!({
        "task": {
            "id": "slice-poster",
            "ref": "poster",
            "batchId": "plan",
            "kind": "design",
            "title": "포스터 시안",
            "status": "needs_review",
            "reason": "result",
            "activity": "시안을 골라 주세요",
            "completion": "human_choice",
            "waitingFor": [],
            "todo": null,
            "provider": "claude",
            "model": "model",
            "effort": null,
            "attempt": 3,
            "sessionId": "session-poster",
            "runId": null,
            "changedFiles": 0,
            "startedAt": "2026-12-30T05:00:00Z",
            "endedAt": null,
            "elapsedMs": 60000,
            "canPause": true,
            "canResume": false,
            "request": {
                "id": "wreq-poster",
                "type": "result",
                "title": "시안을 골라 주세요",
                "sessionId": "session-poster",
                "createdAt": "2026-12-30T05:00:00Z",
                "options": [
                    { "id": "option-1", "title": "따뜻한 색" },
                    { "id": "option-2", "title": "차가운 색" }
                ]
            }
        },
        "request": {
            "id": "wreq-poster",
            "type": "result",
            "title": "시안을 골라 주세요",
            "sessionId": "session-poster",
            "createdAt": "2026-12-30T05:00:00Z",
            "options": [
                { "id": "option-1", "title": "따뜻한 색" },
                { "id": "option-2", "title": "차가운 색" }
            ],
            "content": {
                "summary": "두 가지 색으로 그렸어요",
                "options": [
                    {
                        "id": "option-1",
                        "title": "따뜻한 색",
                        "format": "svg",
                        "content": "따뜻한 주황 계열 포스터 시안"
                    },
                    {
                        "id": "option-2",
                        "title": "차가운 색",
                        "format": "html",
                        "content": "차가운 파랑 계열 포스터 시안"
                    }
                ]
            }
        },
        "result": null,
        "attempts": [
            {
                "attempt": 1,
                "status": "failed",
                "reason": "turn_failed",
                "sessionId": "session-poster-1",
                "startedAt": "2026-12-30T04:40:00Z",
                "endedAt": "2026-12-30T04:42:00Z"
            },
            {
                "attempt": 2,
                "status": "failed",
                "reason": "turn_failed",
                "sessionId": null,
                "startedAt": "2026-12-30T04:45:00Z",
                "endedAt": "2026-12-30T04:47:00Z"
            }
        ]
    }))
    .expect("gallery pm choice detail")
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let state = loaded_state(sample_list());
        let detail = sample_send_detail();
        let back_bar = render_pm_work_task_back_bar(
            PmWorkTaskBackBarProps {
                task: Some(&detail.task),
                unread_pm_answers: 2,
                is_past_attempt: false,
                menu_open: false,
                can_mutate: true,
                busy: false,
                action_error: None,
                lang: NaraDisplayLang::Ko,
                palette,
            },
            back_bar_callbacks(),
        );
        let decision = render_pm_work_task_decision_card(
            &detail,
            true,
            false,
            None,
            NaraDisplayLang::Ko,
            palette,
            decision_callbacks(),
        );
        let list_panel = render_pm_work_task_list_panel(
            &state,
            Some("session-mail"),
            NaraDisplayLang::Ko,
            palette,
            list_callbacks(),
        );
        let pill = render_pm_work_task_mobile_pill(3, NaraDisplayLang::Ko, palette, |_, _| {});
        let content = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(back_bar)
            .children(decision)
            .child(list_panel)
            .child(pill);
        centered_scroll("gallery-pm-work-tasks-typical", &scroll, theme, content)
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let mut list = sample_list();
        list.tasks.clear();
        let state = loaded_state(list);
        let panel = render_pm_work_task_list_panel(
            &state,
            None,
            NaraDisplayLang::Ko,
            palette,
            list_callbacks(),
        );
        centered_scroll("gallery-pm-work-tasks-empty", &scroll, theme, panel)
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let mut list = sample_list();
        let task = &mut list.tasks[1];
        task.status = "needs_review".to_string();
        task.reason = Some("worker_permission".to_string());
        task.activity = Some(
            "이 프로젝트에 ‘자동’ 이상 권한이 정해지지 않아 작업자가 혼자 일할 수 없어요. 프로젝트 권한을 ‘자동’ 이상으로 고르면 이어서 시작해요."
                .to_string(),
        );
        task.unblock = Some("project_permission".to_string());
        let state = loaded_state(list);
        let panel = render_pm_work_task_list_panel(
            &state,
            None,
            NaraDisplayLang::Ko,
            palette,
            list_callbacks(),
        );
        centered_scroll("gallery-pm-work-tasks-blocked", &scroll, theme, panel)
    })
}

fn loading(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let mut state = PmWorkTasksUiState::default();
        let _ = state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        let panel = render_pm_work_task_list_panel(
            &state,
            None,
            NaraDisplayLang::Ko,
            palette,
            list_callbacks(),
        );
        centered_scroll("gallery-pm-work-tasks-loading", &scroll, theme, panel)
    })
}

fn error(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let mut state = PmWorkTasksUiState::default();
        let (conn, parent, seq) =
            state.begin_list_load("session-pm".to_string(), Some("project-1".to_string()));
        let _ = state.accept_list(
            conn,
            &parent,
            seq,
            Err(PmWorkTaskActionError::plain(
                "작업 목록을 불러오지 못했어요.",
            )),
            false,
        );
        let back_bar = render_pm_work_task_back_bar(
            PmWorkTaskBackBarProps {
                task: None,
                unread_pm_answers: 0,
                is_past_attempt: true,
                menu_open: false,
                can_mutate: false,
                busy: false,
                action_error: Some("보기만 권한에서는 작업 상태를 바꿀 수 없어요."),
                lang: NaraDisplayLang::Ko,
                palette,
            },
            back_bar_callbacks(),
        );
        let panel = render_pm_work_task_list_panel(
            &state,
            None,
            NaraDisplayLang::Ko,
            palette,
            list_callbacks(),
        );
        let content = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(back_bar)
            .child(panel);
        centered_scroll("gallery-pm-work-tasks-error", &scroll, theme, content)
    })
}

fn choice_attempts(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let detail = sample_choice_detail();
        let back_bar = render_pm_work_task_back_bar(
            PmWorkTaskBackBarProps {
                task: Some(&detail.task),
                unread_pm_answers: 0,
                is_past_attempt: false,
                menu_open: true,
                can_mutate: true,
                busy: false,
                action_error: None,
                lang: NaraDisplayLang::Ko,
                palette,
            },
            back_bar_callbacks(),
        );
        let decision = render_pm_work_task_decision_card(
            &detail,
            true,
            false,
            None,
            NaraDisplayLang::Ko,
            palette,
            decision_callbacks(),
        );
        let content = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(back_bar)
            .children(decision);
        centered_scroll("gallery-pm-work-tasks-choice", &scroll, theme, content)
    })
}

fn sheet_overlay(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        let state = loaded_state(sample_list());
        let panel = render_pm_work_task_list_panel(
            &state,
            Some("session-poster"),
            NaraDisplayLang::Ko,
            palette,
            list_callbacks(),
        );
        let overlay = render_pm_work_task_sheet_overlay(
            panel,
            NaraDisplayLang::Ko,
            palette,
            Arc::new(|_, _| {}),
        );
        div()
            .relative()
            .size_full()
            .bg(rgb(palette.bg))
            .child(overlay)
            .into_any_element()
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let scroll = ScrollHandle::new();
    let theme = fx.theme;
    Box::new(move || {
        let mut list = sample_list();
        if let Some(first) = list.tasks.first_mut() {
            first.title = LONG_TASK_TITLE.to_string();
        }
        let state = loaded_state(list);
        let detail: WorkTaskDetailResponse = serde_json::from_value(json!({
            "task": {
                "id": "slice-copy-long",
                "ref": "copy",
                "batchId": "plan",
                "kind": "ad",
                "title": LONG_TASK_TITLE,
                "status": "needs_review",
                "reason": "result",
                "activity": "문구를 확인해 주세요",
                "completion": "human_approval",
                "waitingFor": [],
                "todo": null,
                "provider": "claude",
                "model": "model",
                "effort": null,
                "attempt": 1,
                "sessionId": "session-copy-long",
                "runId": null,
                "changedFiles": 0,
                "startedAt": "2026-12-30T05:00:00Z",
                "endedAt": null,
                "elapsedMs": 4200000,
                "canPause": false,
                "canResume": true,
                "request": {
                    "id": "wreq-copy-long",
                    "type": "result",
                    "title": LONG_TASK_TITLE,
                    "sessionId": "session-copy-long",
                    "createdAt": "2026-12-30T05:00:00Z",
                    "options": []
                }
            },
            "request": {
                "id": "wreq-copy-long",
                "type": "result",
                "title": LONG_TASK_TITLE,
                "sessionId": "session-copy-long",
                "createdAt": "2026-12-30T05:00:00Z",
                "options": [],
                "content": {
                    "summary": "출시 공지 초안을 정리했어요.",
                    "format": "markdown",
                    "content": LONG_BODY.repeat(3)
                }
            },
            "result": null,
            "attempts": []
        }))
        .expect("gallery pm long detail");
        let list_panel = render_pm_work_task_list_panel(
            &state,
            Some("session-mail"),
            NaraDisplayLang::Ko,
            palette,
            list_callbacks(),
        );
        let decision = render_pm_work_task_decision_card(
            &detail,
            true,
            false,
            None,
            NaraDisplayLang::Ko,
            palette,
            decision_callbacks(),
        );
        let content = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(list_panel)
            .children(decision);
        centered_scroll("gallery-pm-work-tasks-long", &scroll, theme, content)
    })
}
