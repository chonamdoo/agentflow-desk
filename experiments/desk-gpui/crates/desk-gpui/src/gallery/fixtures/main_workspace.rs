use gpui::IntoElement;

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::ThemePalette;
use crate::{WorkspaceEmptyState, render_workspace_empty_surface};

const SOURCES: &[&str] = &["main.rs", "add_project_entry.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(WorkspaceEmpty, SOURCES;
    "typical", Typical, typical, || sv(&["AgentFlow", "시작하려면 사이드바에서 프로젝트를 선택하세요.", "새 작업 만들기"]), None;
    "empty", Empty, empty, || sv(&["AgentFlow", "시작하려면 프로젝트를 추가하세요.", "프로젝트 추가"]), None;
    "opening", Busy, opening, || sv(&["AgentFlow", "마지막 대화를 여는 중이에요."]), None;
    "offline", Blocked, offline, || sv(&["AgentFlow", "서버에 연결하면 마지막 대화를 열어요."]), None;
);

fn surface(fx: &mut FixtureCx, state: WorkspaceEmptyState) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let focus = fx.app.focus_handle();
    Box::new(move || {
        render_workspace_empty_surface(state, palette, &focus, None, None).into_any_element()
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    surface(fx, WorkspaceEmptyState::PickProject)
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    surface(fx, WorkspaceEmptyState::NoProjects)
}

fn opening(fx: &mut FixtureCx) -> GalleryView {
    surface(fx, WorkspaceEmptyState::Opening)
}

fn offline(fx: &mut FixtureCx) -> GalleryView {
    surface(fx, WorkspaceEmptyState::WaitingForServer)
}
