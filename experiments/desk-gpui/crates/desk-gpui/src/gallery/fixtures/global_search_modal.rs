use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{
    ProviderDescriptorDto, ProviderRegistry, ServerTranscriptSearchHit, SnippetPart,
};
use gpui::{AppContext, Context, IntoElement, ParentElement, ScrollHandle, Styled, div};

use super::{gallery_entries, sv};
use crate::backend::{UnarchiveQueueState, UnarchiveQueueSummary};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::global_search_modal::{
    DirectoryEntry, GlobalSearchCallbacks, GlobalSearchModal, GlobalSearchRenderSnapshot,
    SearchProjectOption, SearchSessionMeta, render_global_search_surface,
};
use crate::theme::ThemePalette;

const SOURCES: &[&str] = &[
    "global_search_modal.rs",
    "global_search_modal/recall.rs",
    "global_search_modal/restore.rs",
];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(GlobalSearchModal, SOURCES;
    "typical", Typical, typical, || sv(&["지우기", "명령", "답변", "워크스페이스 테스트 검증"]), None;
    "empty", Empty, empty, || sv(&["전체 대화·도구·명령·파일 검색…"]), None;
    "dense", Dense, dense, || sv(&["지우기", "더 불러오기", "워크스페이스 테스트 검증"]), None;
    "loading", Busy, loading, || sv(&["지우기", "검색 중…"]), None;
    "error", Blocked, error, || sv(&["지우기", "검색 오류: 검색 인덱스 조회에 실패했습니다."]), None;
    "long-text", LongText, long_text, || sv(&["지우기", "매우긴세션제목-원격배포검증및대규모트랜스크립트검색테스트-01"]), None;
    "archive", Typical, archive, || sv(&["보관함 · 3개", "열기", "보관 해제", "12월 18일에 보관 · codex · 작업 폴더는 정리됨"]), None;
    "archive-restored", Typical, archive_restored, || sv(&["보관함 · 2개", "봄 모집 포스터 대화를 되돌렸어요. 대화 목록에서 열 수 있어요.", "되돌리는 중…"]), None;
    "archive-refused", Blocked, archive_refused, || sv(&["보관함 · 3개", "작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요."]), None;
    "archive-empty", Empty, archive_empty, || sv(&["보관함 · 0개", "보관한 대화가 없어요."]), Some(8);
);

struct SearchCase<'a> {
    query: &'a str,
    executed_query: &'a str,
    hits: Vec<ServerTranscriptSearchHit>,
    next_cursor: Option<&'a str>,
    loading: bool,
    error: Option<&'a str>,
    session_title: &'a str,
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    surface_view(
        fx,
        SearchCase {
            query: "test",
            executed_query: "test",
            hits: sample_hits(2),
            next_cursor: None,
            loading: false,
            error: None,
            session_title: "워크스페이스 테스트 검증",
        },
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    surface_view(
        fx,
        SearchCase {
            query: "",
            executed_query: "",
            hits: Vec::new(),
            next_cursor: None,
            loading: false,
            error: None,
            session_title: "데모 세션",
        },
    )
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    surface_view(
        fx,
        SearchCase {
            query: "test",
            executed_query: "test",
            hits: sample_hits(5),
            next_cursor: Some("50"),
            loading: false,
            error: None,
            session_title: "워크스페이스 테스트 검증",
        },
    )
}

fn loading(fx: &mut FixtureCx) -> GalleryView {
    surface_view(
        fx,
        SearchCase {
            query: "cargo",
            executed_query: "cargo",
            hits: Vec::new(),
            next_cursor: None,
            loading: true,
            error: None,
            session_title: "워크스페이스 테스트 검증",
        },
    )
}

fn error(fx: &mut FixtureCx) -> GalleryView {
    surface_view(
        fx,
        SearchCase {
            query: "budget",
            executed_query: "budget",
            hits: Vec::new(),
            next_cursor: None,
            loading: false,
            error: Some("검색 인덱스 조회에 실패했습니다."),
            session_title: "워크스페이스 테스트 검증",
        },
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let hits = vec![ServerTranscriptSearchHit {
        session_id: "s-1".into(),
        thread_id: "t-1".into(),
        item_id: "i-long".into(),
        anchor_item_id: "a-long".into(),
        kind: "assistant_message".into(),
        tool_kind: None,
        snippet: "https://logs.internal.example.com/v1/workspaces/team-alpha/runs/run-20261207-01/artifacts/summary.json 결과를 확인해 주세요.".into(),
        snippet_parts: Vec::new(),
        created_at: "2026-12-07T08:15:00Z".into(),
    }];
    surface_view(
        fx,
        SearchCase {
            query: "매우긴한국어트랜스크립트검색어입력-대규모모노레포릴리즈검증로그조회",
            executed_query: "summary",
            hits,
            next_cursor: None,
            loading: false,
            error: None,
            session_title: "매우긴세션제목-원격배포검증및대규모트랜스크립트검색테스트-01",
        },
    )
}

fn surface_view(fx: &mut FixtureCx, case: SearchCase<'_>) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let registry = ProviderRegistry::new(
        [("claude", "Claude"), ("codex", "Codex")]
            .into_iter()
            .map(|(id, name)| ProviderDescriptorDto {
                id: id.into(),
                display_name: name.into(),
                ..Default::default()
            })
            .collect(),
    );
    let projects = vec![
        SearchProjectOption {
            id: "p-1".into(),
            name: "데모 프로젝트".into(),
        },
        SearchProjectOption {
            id: "p-2".into(),
            name: "백엔드 서버".into(),
        },
    ];
    let sessions = HashMap::from([
        (
            "s-1".into(),
            SearchSessionMeta {
                id: "s-1".into(),
                title: case.session_title.into(),
                project_id: Some("p-1".into()),
                provider: "claude".into(),
                role: "agent".into(),
                status: "idle".into(),
                archived: false,
                pinned: false,
                unread: false,
            },
        ),
        (
            "s-2".into(),
            SearchSessionMeta {
                id: "s-2".into(),
                title: "비용 예산 검토".into(),
                project_id: Some("p-2".into()),
                provider: "codex".into(),
                role: "pm".into(),
                status: "completed".into(),
                archived: true,
                pinned: false,
                unread: false,
            },
        ),
    ]);
    let (query, executed_query) = (case.query.to_string(), case.executed_query.to_string());
    let (next_cursor, error) = (
        case.next_cursor.map(str::to_string),
        case.error.map(str::to_string),
    );
    let (hits, loading) = (case.hits, case.loading);
    let providers = vec!["claude".into(), "codex".into()];
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let snap = GlobalSearchRenderSnapshot {
            registry: &registry,
            query: &query,
            executed_query: &executed_query,
            projects: &projects,
            providers: &providers,
            sessions: &sessions,
            project_filter: None,
            provider_filter: None,
            kind_filter: None,
            status_filter: crate::ui_components::nara::ConversationFilter::All,
            owner_only: false,
            include_archived: true,
            hits: &hits,
            selected_index: 0,
            loading,
            loading_more: false,
            next_cursor: next_cursor.as_deref(),
            error: error.as_deref(),
        };
        render_global_search_surface(&snap, &scroll, None, palette).into_any_element()
    })
}

fn archive(fx: &mut FixtureCx) -> GalleryView {
    archive_view(fx, &kept_conversations(), |_, _| {})
}

fn archive_restored(fx: &mut FixtureCx) -> GalleryView {
    archive_view(fx, &kept_conversations(), |modal, cx| {
        modal.restore_entry("s-1", cx);
        modal.restore_entry("s-2", cx);
        modal.finish_restore(
            "s-1",
            Ok(true),
            UnarchiveQueueState::Loaded(UnarchiveQueueSummary::default()),
            false,
            cx,
        );
    })
}

fn archive_refused(fx: &mut FixtureCx) -> GalleryView {
    archive_view(fx, &kept_conversations(), |modal, cx| {
        modal.restore_entry("s-2", cx);
        modal.finish_restore(
            "s-2",
            Err("작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요."),
            UnarchiveQueueState::Loaded(UnarchiveQueueSummary::default()),
            false,
            cx,
        );
    })
}

fn archive_empty(fx: &mut FixtureCx) -> GalleryView {
    archive_view(fx, &[], |_, _| {})
}

fn kept_conversations() -> [(&'static str, &'static str, &'static str); 3] {
    [
        ("s-1", "봄 모집 포스터", "12월 20일에 보관 · claude"),
        (
            "s-2",
            "로그인 문구 정리",
            "12월 18일에 보관 · codex · 작업 폴더는 정리됨",
        ),
        (
            "s-3",
            "여러 부서가 함께 보는 봄 모집 안내 글과 포스터 최종 정리 01",
            "12월 15일에 보관 · claude",
        ),
    ]
}

fn archive_view(
    fx: &mut FixtureCx,
    kept: &[(&str, &str, &str)],
    then: impl FnOnce(&mut GlobalSearchModal, &mut Context<GlobalSearchModal>),
) -> GalleryView {
    let theme = fx.theme;
    let entries = kept
        .iter()
        .map(|(id, title, detail)| DirectoryEntry {
            id: (*id).into(),
            title: (*title).into(),
            detail: (*detail).into(),
        })
        .collect();
    let modal = fx.app.new(|cx| {
        let mut modal = GlobalSearchModal::new(
            cx,
            GlobalSearchCallbacks {
                on_search: Arc::new(|_, _, _| {}),
                on_jump: Arc::new(|_, _, _| {}),
                on_close: Arc::new(|| {}),
            },
        );
        modal.set_theme_mode(theme, cx);
        modal.open_directory("보관함", entries, Some(Rc::new(|_, _, _| {})), cx);
        modal.allow_restore(Rc::new(|_, _| {}), cx);
        then(&mut modal, cx);
        modal
    });
    Box::new(move || {
        div()
            .size_full()
            .flex()
            .child(modal.clone())
            .into_any_element()
    })
}

fn sample_hits(count: usize) -> Vec<ServerTranscriptSearchHit> {
    (0..count)
        .map(|i| {
            let is_cmd = i % 2 == 0;
            ServerTranscriptSearchHit {
                session_id: if is_cmd { "s-1" } else { "s-2" }.into(),
                thread_id: format!("t-{i}"),
                item_id: format!("i-{i}"),
                anchor_item_id: format!("a-{i}"),
                kind: if is_cmd {
                    "tool_call"
                } else {
                    "assistant_message"
                }
                .into(),
                tool_kind: is_cmd.then(|| "command".into()),
                snippet: format!("cargo test #{i} 실행 결과를 확인했습니다."),
                snippet_parts: vec![
                    SnippetPart {
                        text: "cargo ".into(),
                        is_match: false,
                    },
                    SnippetPart {
                        text: "test".into(),
                        is_match: true,
                    },
                    SnippetPart {
                        text: format!(" #{i} 실행 결과를 확인했습니다."),
                        is_match: false,
                    },
                ],
                created_at: "2026-12-07T08:15:00Z".into(),
            }
        })
        .collect()
}
