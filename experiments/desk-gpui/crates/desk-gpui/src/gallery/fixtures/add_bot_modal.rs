use std::sync::Arc;

use gpui::{AppContext, IntoElement, ParentElement, Styled, div};

use crate::add_bot_modal::{
    AddBotModal, AddBotModalMode, BOT_TEMPLATES, PickerBotEntry, PickerSelection,
};
use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::theme::ThemePalette;
use crate::ui_components::render_modal_scrim;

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
    },
    GalleryEntry {
        screen: ScreenId::AddBotModal,
        state: "picker-dense",
        class: StateClass::Dense,
        build: picker_dense,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
    },
];

fn picker(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, 3)
}

fn picker_dense(fx: &mut FixtureCx) -> GalleryView {
    modal(fx, 24)
}

fn modal(fx: &mut FixtureCx, bot_count: usize) -> GalleryView {
    let theme = fx.theme;
    let palette = ThemePalette::for_mode(theme);
    let bots = (0..bot_count).map(existing_bot).collect();
    let modal = fx.app.new(|cx| {
        let mut modal = AddBotModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        modal.theme_mode = theme;
        modal.state.set_existing_bots(bots);
        modal.state.mode = AddBotModalMode::Picker;
        modal.state.picker_selection = PickerSelection::Template(BOT_TEMPLATES[0].id);
        modal
    });
    Box::new(move || {
        div()
            .size_full()
            .relative()
            .child(render_modal_scrim(palette, modal.clone()))
            .into_any_element()
    })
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
