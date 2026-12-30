use std::sync::Arc;

use gpui::{AppContext, IntoElement, ParentElement, Styled, div, px};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::task_pane::{
    BotSidebarItem, ProjectSidebarItem, ProjectTaskSidebarItem, RoomSidebarItem, SidebarCallbacks,
    SidebarSelection, TaskListPane,
};

const SOURCES: &[&str] = &[
    "task_pane.rs",
    "task_pane/project_window.rs",
    "features/workflows/review_slots_panel.rs",
];
const LONG_SIDEBAR_ERROR: &str = "https://desk.internal.example.com/api/events/stream 연결이 끊어져 프로젝트 목록 동기화를 다시 시도하는 중입니다.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SidebarTasks, SOURCES;
    "typical", Typical, typical, || sv(&["Nara", "코어 저장소", "인증 흐름 정리"]), None;
    "empty", Empty, empty, || sv(&["Nara", "프로젝트", "새 봇", "!id:sidebar-project-0", "!id:sidebar-bot-0"]), None;
    "dense", Dense, dense, || sv(&["Nara", "코어 저장소", "id:sidebar-bot-0", "배포 회의실"]), None;
    "blocked", Blocked, blocked, || sv(&["Nara", "서버와 연결이 끊어졌습니다."]), None;
    "long-text", LongText, long_text, || sv(&["Nara", LONG_SIDEBAR_ERROR]), None;
    "capability-hidden", Typical, capability_hidden, || sv(&["run-rev-1", "!id:af-run-reviewers", "!id:af-run-review-independence", "!text:단일 리뷰"]), None;
    "reviewers-enabled", Typical, reviewers_enabled, || sv(&["run-rev-1", "id:af-run-reviewers", "id:af-run-review-independence", "단일 리뷰"]), None;
    "update-notice", Typical, update_notice, || sv(&["Nara", "id:sidebar-update-notice"]), None;
);

fn noop_callbacks() -> SidebarCallbacks {
    SidebarCallbacks {
        on_select_session: Arc::new(|_| {}),
        on_new_session: Arc::new(|| {}),
        on_select_project: Arc::new(|_| {}),
        on_select_project_task: Arc::new(|_, _| {}),
        on_new_task_for_project: Arc::new(|_| {}),
        on_delete_project: Arc::new(|_| {}),
        on_delete_project_task: Arc::new(|_, _| {}),
        on_discard_draft: Arc::new(|_| {}),
        on_add_project: Arc::new(|| {}),
        on_select_bot: Arc::new(|_| {}),
        on_delete_bot: Arc::new(|_| {}),
        on_select_room: Arc::new(|_| {}),
        on_create_room: Arc::new(|| {}),
        on_add_bot: Arc::new(|| {}),
        on_select_home: Arc::new(|| {}),
        on_select_confirm: Arc::new(|| {}),
        on_select_connections: Arc::new(|| {}),
        on_open_workflows: Arc::new(|| {}),
        on_select_schedule: Arc::new(|| {}),
        on_select_settings: Arc::new(|| {}),
        on_open_web: Arc::new(|| {}),
        on_toggle_theme: Arc::new(|| {}),
        on_open_task_qa: Arc::new(|_| {}),
    }
}

fn sample_project(id: &str, name: &str, working_count: usize, held: bool) -> ProjectSidebarItem {
    ProjectSidebarItem {
        id: id.into(),
        name: name.into(),
        branch: Some("main".into()),
        working_count,
        merge_ready_count: 0,
        pending_confirm_count: 0,
        held,
        tasks: vec![ProjectTaskSidebarItem {
            id: format!("{id}-t1"),
            project_id: id.into(),
            session_id: Some(format!("{id}-s1")),
            title: "인증 흐름 정리".into(),
            status_key: "working".into(),
            is_card_state: true,
            is_draft: false,
            pinned_at: None,
        }],
    }
}

fn build_pane(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut TaskListPane) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = TaskListPane::new(cx, noop_callbacks());
        pane.theme_mode = theme;
        configure(&mut pane);
        pane
    });
    Box::new(move || {
        div()
            .w(px(crate::SIDEBAR_WIDTH_PX))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(pane.clone())
            .into_any_element()
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p| {
        p.active_selection = SidebarSelection::Project("proj-1".into());
        p.projects = vec![sample_project("proj-1", "코어 저장소", 1, false)];
        p.active_session_id = Some("proj-1-s1".into());
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p| {
        p.active_selection = SidebarSelection::Home;
    })
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p| {
        p.confirm_count = 3;
        p.projects = vec![
            sample_project("proj-1", "코어 저장소", 2, false),
            sample_project("proj-2", "모바일 클라이언트", 0, false),
        ];
        p.bots = vec![BotSidebarItem {
            bot_id: "bot-1".into(),
            title: "연구 보조".into(),
            working: true,
            needs_confirm: false,
            paused: false,
            estopped: false,
            is_primary: true,
            permission_hint: Some("읽기".into()),
            avatar_seed: None,
            approval_mode: Some("ask_every_time".into()),
            autonomy_level: 0,
            archived: false,
        }];
        p.rooms = vec![RoomSidebarItem {
            room_id: "room-1".into(),
            name: "배포 회의실".into(),
            mode: "round_robin".into(),
            state: "active".into(),
            hop_count: 1,
            max_hops: 4,
            member_count: 2,
            standup_next_index: 0,
            member_avatars: Vec::new(),
        }];
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p| {
        p.projects = vec![sample_project("proj-1", "코어 저장소", 0, true)];
        p.error_message = Some("서버와 연결이 끊어졌습니다.".into());
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p| {
        p.projects = vec![sample_project("proj-1", "코어 저장소", 1, false)];
        p.error_message = Some(LONG_SIDEBAR_ERROR.into());
    })
}

fn update_notice(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p| {
        p.active_selection = SidebarSelection::Project("proj-1".into());
        p.projects = vec![sample_project("proj-1", "코어 저장소", 1, false)];
        p.update_notice_version = Some("1.1.0".to_string());
    })
}

fn sample_run_with_reviewers() -> crate::task_pane::TaskRunItem {
    crate::task_pane::TaskRunItem {
        run_id: "run-rev-1".into(),
        card_state: "reviewing".into(),
        desired: "merge".into(),
        worktree: "wt-rev-1".into(),
        qa_verdict: None,
        review: Some(desk_protocol::AfBoardRunReview {
            floor: Some("2".into()),
            required: Some(2),
            max_parallel: Some(2),
            independence: Some("single".into()),
            slots: vec![
                desk_protocol::AfBoardRunReviewSlot {
                    reviewer: "claude".into(),
                    model_requested: Some("opus".into()),
                    model_observed: Some("claude-opus-5-5".into()),
                    effort: Some("high".into()),
                    verdict: Some("approve".into()),
                    seq: Some(1),
                },
                desk_protocol::AfBoardRunReviewSlot {
                    reviewer: "codex".into(),
                    model_requested: Some("gpt-5.4".into()),
                    model_observed: Some("gpt-5.4".into()),
                    effort: Some("high".into()),
                    verdict: None,
                    seq: Some(2),
                },
            ],
        }),
    }
}

fn capability_hidden(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p| {
        p.capabilities = Some(super::adr35_section5_disabled_caps());
        p.runs = vec![sample_run_with_reviewers()];
        p.filter_composer.replace_text_in_range(None, "run-rev");
    })
}

fn reviewers_enabled(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p| {
        p.capabilities = Some(super::all_available_caps());
        p.runs = vec![sample_run_with_reviewers()];
        p.filter_composer.replace_text_in_range(None, "run-rev");
    })
}
