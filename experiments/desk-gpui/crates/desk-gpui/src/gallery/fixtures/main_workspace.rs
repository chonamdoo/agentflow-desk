use gpui::IntoElement;

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::render_workspace_empty_surface;
use crate::theme::ThemePalette;

const SOURCES: &[&str] = &["main.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(WorkspaceEmpty, SOURCES;
    "typical", Typical, typical, || sv(&["AgentFlow", "시작하려면 사이드바에서 프로젝트를 선택하세요.", "새 작업 만들기"]), None;
    "empty", Empty, empty, || sv(&["AgentFlow", "시작하려면 프로젝트를 추가하세요.", "프로젝트 추가"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || render_workspace_empty_surface(true, palette, None, None).into_any_element())
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || render_workspace_empty_surface(false, palette, None, None).into_any_element())
}
