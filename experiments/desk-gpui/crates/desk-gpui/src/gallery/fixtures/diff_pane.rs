use std::sync::Arc;

use desk_protocol::types::{
    SessionFileContentResponse, SessionFileListResponse, SessionGitStatusResponse,
};
use desk_protocol::{DiffChange, DiffFile, DiffResult, DiffScope, DiffTurn};
use gpui::{AppContext, IntoElement};
use serde_json::json;

use super::{gallery_entries, rt, sv};
use crate::diff_pane::{DiffPane, DiffPaneCallbacks, DiffScopeChoice, DiffViewMode, InspectorTab};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::ui_components::nara::NaraDisplayLang;

const SOURCES: &[&str] = &["diff_pane.rs", "diff_pane/code_analysis.rs"];
const LONG_ERROR: &str = "https://git.internal.example.com/repos/agentflow/compare/main...agy/release-check diff 계산 중 시간 초과가 발생했습니다.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(DiffInspector, SOURCES;
    "typical", Typical, typical, || sv(&["src/lib.rs", "폴더", "변경"]), None;
    "empty", Empty, empty, || sv(&["파일을 찾아보려면 프로젝트를 선택하세요."]), None;
    "dense", Dense, dense, || sv(&["src/lib.rs", "src/ui.rs", "README.md"]), None;
    "english", Dense, english, || sv(&["src/lib.rs", "Files", "Changes", "!text:폴더", "!text:변경"]), None;
    "blocked", Blocked, blocked, || sv(&["원격 저장소 상태를 가져오지 못했습니다."]), None;
    "long-text", LongText, long_text, || sv(&["변경", LONG_ERROR]), None;
);

fn build_pane(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut DiffPane, &mut gpui::Context<DiffPane>) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let callbacks = DiffPaneCallbacks {
        on_reload: Arc::new(|_, _| {}),
        on_refresh_all: Arc::new(|_, _| {}),
        on_read_file: Arc::new(|_, _| {}),
        on_browser_request: Arc::new(|_, _| {}),
    };
    let pane = fx.app.new(|cx| {
        let mut pane = DiffPane::new(cx, DiffScopeChoice::Session, rt(), callbacks);
        pane.theme_mode = theme;
        configure(&mut pane, cx);
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}

fn seed_diff(p: &mut DiffPane, sid: &str, extra: bool, paths: &[(&str, u64, u64)]) {
    p.begin_session_load(sid);
    let mut entries = vec![
        json!({"path": "src", "kind": "dir"}),
        json!({"path": "src/lib.rs", "kind": "file", "sizeBytes": 512}),
        json!({"path": "README.md", "kind": "file", "sizeBytes": 256}),
    ];
    if extra {
        entries.push(json!({"path": "src/ui.rs", "kind": "file", "sizeBytes": 820}));
    }
    let list: SessionFileListResponse =
        serde_json::from_value(json!({"root": "/workspace/core", "entries": entries})).unwrap();
    p.apply_file_list(list);
    let files = paths
        .iter()
        .map(|&(path, additions, deletions)| DiffFile {
            path: path.into(),
            previous_path: None,
            change: DiffChange::Modify,
            additions,
            deletions,
            binary: false,
            patch: "@@ -1,2 +1,3 @@\n fn run() {}\n+fn verify() {}\n".into(),
        })
        .collect();
    let turns = vec![DiffTurn {
        id: "t1".into(),
        index: 1,
        label: "1턴".into(),
        at: "2026-12-07T00:00:00Z".into(),
    }];
    p.apply_result(
        sid.into(),
        DiffResult {
            scope: DiffScope::Session,
            files,
            turns,
            against: None,
        },
    );
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        seed_diff(p, "sess-diff-1", false, &[("src/lib.rs", 2, 1)]);
        p.set_workspace_context(
            Some("agentflow-desk".into()),
            Some("agy/demo".into()),
            Some("/tmp/wt".into()),
        );
        let git: SessionGitStatusResponse = serde_json::from_value(json!({
            "branch": "agy/demo", "baseBranch": "origin/main", "ahead": 1, "behind": 0,
            "files": [{"path": "src/lib.rs", "status": "M"}]
        }))
        .unwrap();
        p.apply_git_status(git);
        p.open_file("src/lib.rs".into(), cx);
        let content: SessionFileContentResponse = serde_json::from_value(json!({
            "path": "src/lib.rs", "content": "pub fn run() -> bool {\n    true\n}\n", "sizeBytes": 34
        })).unwrap();
        p.apply_file_content("src/lib.rs", content);
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, _| p.clear_session())
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    dense_in(fx, NaraDisplayLang::Ko)
}

fn english(fx: &mut FixtureCx) -> GalleryView {
    dense_in(fx, NaraDisplayLang::En)
}

fn dense_in(fx: &mut FixtureCx, lang: NaraDisplayLang) -> GalleryView {
    build_pane(fx, move |p, cx| {
        p.set_display_lang(lang, cx);
        seed_diff(
            p,
            "sess-diff-2",
            true,
            &[
                ("src/lib.rs", 12, 4),
                ("src/ui.rs", 8, 2),
                ("README.md", 3, 1),
            ],
        );
        p.set_workspace_context(Some("agentflow-desk".into()), Some("main".into()), None);
        p.set_tab(InspectorTab::Changes, cx);
        p.set_diff_view_mode(DiffViewMode::Split, cx);
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        seed_diff(p, "sess-diff-3", false, &[]);
        p.error_message = Some("원격 저장소 상태를 가져오지 못했습니다.".into());
        p.set_tab(InspectorTab::Changes, cx);
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        seed_diff(p, "sess-diff-4", false, &[("src/lib.rs", 4, 2)]);
        p.error_message = Some(LONG_ERROR.into());
        p.set_tab(InspectorTab::Changes, cx);
    })
}
