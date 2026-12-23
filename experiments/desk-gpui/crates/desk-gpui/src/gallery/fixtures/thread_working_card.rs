use std::time::{Duration, Instant};

use desk_protocol::{ItemStatus, SubagentReturnBreadcrumb};
use gpui::{IntoElement, ParentElement, Styled, div, px};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::theme::{ThemePalette, space};
use crate::thread_pane::{ThreadItemView, ThreadRoleKind, build_thread_working_card_data};
use crate::working_card::{
    SubagentPanelCallbacks, SubagentRowRenderModel, WorkingCardCallbacks, format_elapsed_ko,
    render_subagent_panel, render_working_card, subagent_status_badge,
};

const SOURCES: &[&str] = &["working_card.rs", "thread_pane.rs"];
const SESSION_ID: &str = "session-demo";
const ELAPSED_MS: u64 = 12_000;

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "done",
        class: StateClass::Typical,
        build: done,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_elapsed),
        min_nodes: Some(11),
    },
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "sending",
        class: StateClass::Busy,
        build: sending,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_elapsed),
        min_nodes: Some(12),
    },
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "auth-expired",
        class: StateClass::Blocked,
        build: auth_expired,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_auth_expired),
        min_nodes: Some(12),
    },
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "helpers",
        class: StateClass::Dense,
        build: helpers,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_helpers),
        min_nodes: None,
    },
];

fn expected_elapsed() -> Vec<String> {
    vec![format_elapsed_ko(ELAPSED_MS, false)]
}

fn expected_auth_expired() -> Vec<String> {
    vec!["프로바이더 로그인이 만료되었습니다.".to_string()]
}

fn expected_helpers() -> Vec<String> {
    [
        "도우미 3개를 불렀어요",
        "저장 위치 찾기",
        "2분째 · src/apply/seats.ts 읽기",
        "멈추기",
        "부모 · 독서 모임 신청",
        "부모 대화로 돌아가기",
        "마감일을 다루는 시험은 아직 없어요.",
        "접기",
        "결과 보기",
    ]
    .map(str::to_string)
    .to_vec()
}

fn helper(title: &str, status: ItemStatus, line: &str) -> SubagentRowRenderModel {
    SubagentRowRenderModel {
        child_thread_id: title.to_string(),
        title: title.to_string(),
        badge: subagent_status_badge(status),
        line: line.to_string(),
        result: None,
        tool_lines: Vec::new(),
        expanded: false,
        shows_stop_button: status == ItemStatus::InProgress,
        is_stopping: false,
    }
}

fn helpers(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let mut tests = helper("지난 시험 살펴보기", ItemStatus::Completed, "1분 걸렸어요");
    tests.result = Some("마감일을 다루는 시험은 아직 없어요.".to_string());
    tests.tool_lines = vec!["끝남 · tests/apply 찾기".to_string()];
    tests.expanded = true;
    let mut long = helper(
        "https://example.com/reading-club/apply-window-and-seats-and-deadline-review",
        ItemStatus::Failed,
        "3분 걸렸어요",
    );
    long.result = Some("주소를 열지 못했어요.".to_string());
    let rows = [
        helper(
            "저장 위치 찾기",
            ItemStatus::InProgress,
            "2분째 · src/apply/seats.ts 읽기",
        ),
        tests,
        long,
    ];
    let open = SubagentReturnBreadcrumb {
        session_id: SESSION_ID.to_string(),
        parent_thread_id: "thread-demo".to_string(),
        parent_title: "독서 모임 신청".to_string(),
        child_thread_id: rows[1].child_thread_id.clone(),
        child_title: rows[1].title.clone(),
    };
    Box::new(move || {
        div()
            .size_full()
            .p(px(space::S6U))
            .child(render_subagent_panel(
                &rows,
                Some(&open),
                &SubagentPanelCallbacks::default(),
                palette,
            ))
            .into_any_element()
    })
}

fn item(id: &str, role_kind: ThreadRoleKind, body: &str) -> ThreadItemView {
    ThreadItemView {
        id: id.to_string(),
        badge: String::new(),
        role_kind,
        body: body.to_string(),
        meta: None,
        error_summary: None,
        file_evidence: None,
        genui_blocks: None,
    }
}

fn done(fx: &mut FixtureCx) -> GalleryView {
    let items = [
        item(
            "item-user",
            ThreadRoleKind::User,
            "변경 사항을 확인해 주세요.",
        ),
        item("item-tool", ThreadRoleKind::Tool, "cargo test --locked"),
    ];
    card(fx, false, Some(ELAPSED_MS), &items)
}

fn sending(fx: &mut FixtureCx) -> GalleryView {
    card(fx, true, None, &[])
}

fn auth_expired(fx: &mut FixtureCx) -> GalleryView {
    let mut err_item = item("item-error", ThreadRoleKind::Error, "unauthorized");
    err_item.badge = "오류".to_string();
    err_item.meta = Some("auth_required".to_string());
    let items = [
        item("item-user", ThreadRoleKind::User, "상태를 확인해 주세요."),
        err_item,
    ];
    card(fx, false, Some(ELAPSED_MS), &items)
}

fn card(
    fx: &mut FixtureCx,
    sending: bool,
    final_elapsed_ms: Option<u64>,
    items: &[ThreadItemView],
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let started = Instant::now();
    let now = started + Duration::from_millis(ELAPSED_MS);
    let data = build_thread_working_card_data(
        SESSION_ID,
        "idle",
        sending,
        items,
        None,
        Some(started),
        Some(started),
        final_elapsed_ms,
        false,
        false,
        now,
    )
    .unwrap_or_else(|| panic!("the working card data builder returned no card"));
    Box::new(move || {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .p(px(space::S6U))
            .child(render_working_card(
                &data,
                &WorkingCardCallbacks::default(),
                palette,
                false,
            ))
            .into_any_element()
    })
}
