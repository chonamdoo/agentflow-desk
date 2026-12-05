use desk_protocol::Project;
use gpui::{AppContext, IntoElement};
use serde_json::json;

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::settings_pane::{SettingsPane, SettingsPaneCallbacks, SettingsTab};
use crate::ui_components::factory_stop::FactoryStopControl;

pub const ENTRIES: &[GalleryEntry] = &[GalleryEntry {
    screen: ScreenId::SettingsGeneral,
    state: "typical",
    class: StateClass::Typical,
    build: typical,
    viewports: ViewportSet::DEFAULT,
    themes: ThemeSet::DEFAULT,
    sources: &["settings_pane.rs"],
}];

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let factory_stop = fx.app.new(|_| FactoryStopControl::new(|_| false));
    let projects = vec![Project {
        id: "proj-demo".to_string(),
        name: "데모 프로젝트".to_string(),
        slug: "demo-project".to_string(),
        path: "/Users/demo/project".to_string(),
        is_git_repo: true,
        default_branch: Some("main".to_string()),
        default_provider: Some("claude".to_string()),
        default_model: None,
        default_effort: None,
        autonomy: None,
        autonomy_mode: "assisted".to_string(),
        pinned: true,
        sort_order: 0,
        kind: "github".to_string(),
        github: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
        archived_at: None,
    }];
    let pane = fx.app.new(|cx| {
        let mut pane = SettingsPane::new(cx, factory_stop, SettingsPaneCallbacks::default());
        pane.sync_from_snapshot(
            &json!({ "appearance": { "language": "ko" } }),
            &[],
            &projects,
            None,
            "0.9.1",
            cx,
        );
        pane.theme_mode = theme;
        pane.active_tab = SettingsTab::General;
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}
