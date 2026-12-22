use std::sync::Arc;

use gpui::{AppContext, IntoElement};

use crate::add_bot_modal::{
    AddBotModal, AddBotModalMode, BOT_TEMPLATES, PickerBotEntry, PickerSelection,
    SubagentModeChoice,
};
use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};

const SOURCES: &[&str] = &["add_bot_modal/mod.rs", "ui_components.rs"];

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::AddBotModal,
        state: "picker",
        class: StateClass::Typical,
        build: picker,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: None,
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::AddBotModal,
        state: "picker-dense",
        class: StateClass::Dense,
        build: picker_dense,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: None,
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::AddBotModal,
        state: "helpers",
        class: StateClass::Typical,
        build: helpers,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| super::sv(&["서브 에이전트", "동시 실행"])),
        min_nodes: None,
    },
];

fn picker(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, 3)
}

fn picker_dense(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, 24)
}

fn helpers(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = AddBotModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        modal.theme_mode = theme;
        modal.state.mode = AddBotModalMode::EditSubagents;
        modal.state.editing_bot_id = Some("bot-demo-1".to_string());
        modal.state.subagent_mode = SubagentModeChoice::Auto;
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}

fn modal(fx: &mut FixtureCx, bot_count: usize) -> GalleryView {
    let theme = fx.theme;
    let bots = (0..bot_count).map(existing_bot).collect();
    let modal = fx.app.new(|cx| {
        let mut modal = AddBotModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        modal.theme_mode = theme;
        modal.state.set_existing_bots(bots);
        modal.state.mode = AddBotModalMode::Picker;
        modal.state.picker_selection = PickerSelection::Template(BOT_TEMPLATES[0].id);
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}

fn existing_bot(index: usize) -> PickerBotEntry {
    PickerBotEntry {
        bot_id: format!("bot-demo-{index}"),
        slug: format!("demo-{index}"),
        name: format!("데모 봇 {index}"),
        role: "보조 역할".to_string(),
        avatar_seed: None,
        origin_template_id: None,
        state: "idle".to_string(),
        autonomy_level: 0,
        exec_host_id: Some("local".to_string()),
        provider_badge: Some("Codex".to_string()),
        active_runs: Vec::new(),
        last_message: None,
    }
}
