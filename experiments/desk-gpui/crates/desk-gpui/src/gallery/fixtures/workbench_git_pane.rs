use desk_protocol::types::{SessionGitStatusFile, SessionGitStatusResponse};
use desk_protocol::{GithubIssueRecord, GithubPrRecord};
use gpui::{AppContext, IntoElement};
use serde_json::json;

use super::{gallery_entries, rt, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::workbench_git_pane::{WorkbenchGitCallbacks, WorkbenchGitPane, WorkbenchSectionTab};

const SOURCES: &[&str] = &["workbench_git_pane.rs"];
const LONG_TERM_LINE: &str = "error[E0308]: mismatched types in experiments/desk-gpui/crates/desk-gpui/src/features/workflows/runner.rs while checking release gate";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(WorkbenchGit, SOURCES;
    "typical", Typical, typical, || sv(&["Git · GitHub", "터미널", "커밋 (Stage All)", "원격 푸시"]), None;
    "empty", Empty, empty, || sv(&["Git · GitHub", "열려 있는 PR이 없습니다."]), None;
    "dense", Dense, dense, || sv(&["#384 갤러리 커버리지 정리", "#901 로그 버퍼 캡 확인", "승인됨"]), None;
    "blocked", Blocked, blocked, || sv(&["Git · GitHub", "터미널", "대기 중", "+ 새 터미널"]), None;
    "long-text", LongText, long_text, || sv(&["터미널", LONG_TERM_LINE]), None;
);

fn git_status(branch: &str, files: usize) -> SessionGitStatusResponse {
    let entries = (0..files)
        .map(|i| SessionGitStatusFile {
            path: format!("src/file_{i}.rs"),
            status: "M".into(),
        })
        .collect();
    SessionGitStatusResponse {
        branch: Some(branch.into()),
        base_branch: Some("origin/main".into()),
        ahead: 2,
        behind: 0,
        files: entries,
    }
}

fn sample_pr(number: i64, title: &str, state: &str, decision: &str) -> GithubPrRecord {
    serde_json::from_value(json!({
        "projectId": "proj-1",
        "number": number,
        "title": title,
        "state": state,
        "headBranch": "agy/feature",
        "baseBranch": "main",
        "reviewDecision": decision
    }))
    .unwrap()
}

fn sample_issue(number: i64, title: &str, state: &str) -> GithubIssueRecord {
    serde_json::from_value(json!({
        "projectId": "proj-1",
        "number": number,
        "title": title,
        "state": state
    }))
    .unwrap()
}

fn build_pane(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut WorkbenchGitPane, &mut gpui::Context<WorkbenchGitPane>) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = WorkbenchGitPane::new(cx, rt(), WorkbenchGitCallbacks::default());
        pane.set_theme(theme, cx);
        configure(&mut pane, cx);
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        let status = git_status("agy/p0-gallery", 2);
        p.set_context(
            None,
            Some("proj-1".into()),
            Some("sess-1".into()),
            Some(status.clone()),
            cx,
        );
        p.seed_fixtures(
            Some(status),
            vec![sample_issue(101, "레이아웃 점검", "open")],
            vec![sample_pr(384, "갤러리 커버리지", "open", "APPROVED")],
            &["cargo test ok"],
        );
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.set_context(None, Some("proj-1".into()), None, None, cx);
        p.seed_fixtures(None, Vec::new(), Vec::new(), &[]);
    })
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        let status = git_status("agy/p0-dense", 5);
        p.set_context(
            None,
            Some("proj-1".into()),
            Some("sess-1".into()),
            Some(status.clone()),
            cx,
        );
        p.seed_fixtures(
            Some(status),
            vec![
                sample_issue(901, "로그 버퍼 캡 확인", "open"),
                sample_issue(902, "테마 전환 검증", "closed"),
            ],
            vec![
                sample_pr(384, "갤러리 커버리지 정리", "open", "APPROVED"),
                sample_pr(385, "빌드 속도 개선", "open", "CHANGES_REQUESTED"),
            ],
            &["ok"],
        );
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.set_tab(WorkbenchSectionTab::Terminal, cx);
        p.set_context(None, None, None, None, cx);
        p.seed_fixtures(None, Vec::new(), Vec::new(), &[]);
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |p, cx| {
        p.set_tab(WorkbenchSectionTab::Terminal, cx);
        p.set_context(None, Some("proj-1".into()), Some("sess-1".into()), None, cx);
        p.seed_fixtures(
            None,
            Vec::new(),
            Vec::new(),
            &["$ cargo check", LONG_TERM_LINE],
        );
    })
}
