use desk_protocol::{Capabilities, Project};
use gpui::{AppContext, IntoElement, ParentElement, ScrollHandle, Styled, div, px};
use serde_json::json;

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::settings_pane::{SettingsPane, SettingsPaneCallbacks, SettingsTab};
use crate::theme::space;
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::ui_components::render_block_scroll_viewport;

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "typical",
        class: StateClass::Typical,
        build: typical,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["settings_pane.rs"],
        expect: Some(|| {
            super::sv(&[
                "id:settings-pr-feedback-row",
                "PR 검사 실패 · 리뷰 자동 전달",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "capability-hidden",
        class: StateClass::Typical,
        build: capability_hidden_general,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["settings_pane.rs"],
        expect: Some(|| {
            super::sv(&[
                "!id:settings-pr-feedback-row",
                "!text:PR 검사 실패 · 리뷰 자동 전달",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "models-capability-hidden",
        class: StateClass::Typical,
        build: capability_hidden_models,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["settings_pane.rs"],
        expect: Some(|| {
            super::sv(&[
                "!id:settings-utility-model-section",
                "!text:보조(Utility) 모델",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "models-enabled",
        class: StateClass::Typical,
        build: enabled_models,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["settings_pane.rs"],
        expect: Some(|| super::sv(&["id:settings-utility-model-section", "보조(Utility) 모델"])),
        min_nodes: None,
    },
];

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_settings_view(fx, SettingsTab::General, super::all_available_caps())
}

fn capability_hidden_general(fx: &mut FixtureCx) -> GalleryView {
    build_settings_view(
        fx,
        SettingsTab::General,
        super::adr35_section5_disabled_caps(),
    )
}

fn capability_hidden_models(fx: &mut FixtureCx) -> GalleryView {
    build_settings_view(
        fx,
        SettingsTab::Models,
        super::adr35_section5_disabled_caps(),
    )
}

fn enabled_models(fx: &mut FixtureCx) -> GalleryView {
    build_settings_view(fx, SettingsTab::Models, super::all_available_caps())
}

fn build_settings_view(fx: &mut FixtureCx, tab: SettingsTab, caps: Capabilities) -> GalleryView {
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
        factory_limits: None,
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
        pane.set_capabilities(Some(caps), cx);
        pane.sync_from_snapshot(
            &json!({ "appearance": { "language": "ko" } }),
            &[],
            &projects,
            None,
            "0.9.1",
            cx,
        );
        pane.theme_mode = theme;
        pane.active_tab = tab;
        pane
    });
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let body = div()
            .w_full()
            .px(px(space::S6U))
            .py(px(space::S6U))
            .flex()
            .justify_center()
            .child(pane.clone());
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(render_block_scroll_viewport(
                "settings-body-scroll",
                &scroll,
                body,
            ))
            .into_any_element()
    })
}
