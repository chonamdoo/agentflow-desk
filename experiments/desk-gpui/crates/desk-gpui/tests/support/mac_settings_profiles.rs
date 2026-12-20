use crate::add_bot_modal::AddBotModalState;
use crate::bot_avatars::{PRESET_COUNT, ResolvedBotAvatar, resolve_bot_avatar};
use crate::icons::IconName;
use crate::settings_pane::SettingsTab;
use crate::theme::{ThemeMode, ThemePalette};
use crate::{SETTINGS_LINKS, SettingsLink, SettingsPage, settings_rail_width};
use desk_protocol::{BotSummary, CreateBotRequest};

pub fn new_bot_request(index: usize) -> CreateBotRequest {
    assert_eq!(PRESET_COUNT, 16);
    assert!(index < PRESET_COUNT);
    let mut state = AddBotModalState {
        selected_avatar_preset: index,
        ..Default::default()
    };
    state
        .name_composer
        .replace_text_in_range(None, &format!("profile-{index}"));
    state.build_request().expect("new bot form")
}

pub fn check_reopened_avatar(bot: &BotSummary, index: usize) {
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let palette = ThemePalette::for_mode(mode);
        let avatar = resolve_bot_avatar(
            bot.avatar_seed.as_deref(),
            &bot.bot_id,
            palette.agents.len(),
        );
        assert!(matches!(avatar, ResolvedBotAvatar::Preset(selected) if selected == index));
    }
}

pub fn check_settings_navigation() {
    let page = SettingsPage::Native(SettingsTab::General);
    assert_eq!(
        SETTINGS_LINKS
            .iter()
            .filter(|link| link.page == page)
            .count(),
        1
    );
    let current = SettingsLink::current(page);
    assert!(matches!(current.icon(), IconName::Settings));
    assert_eq!(current.heading(), "개인 설정 · 일반");
    let rail = settings_rail_width(1280., true, false, false);
    assert!(rail > 0.);
    assert_eq!(settings_rail_width(1280., true, false, true), rail);
    assert_eq!(settings_rail_width(390., true, true, false), 390.);
    assert_eq!(settings_rail_width(390., true, true, true), 0.);
}
