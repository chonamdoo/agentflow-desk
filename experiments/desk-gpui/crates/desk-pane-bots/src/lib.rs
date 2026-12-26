#![forbid(unsafe_code)]

use desk_protocol::BotDirectWriteScope;
use desk_ui_kit::theme::{StatusTone, ThemeMode, ThemePalette, component_size, radius, space};
use gpui::{Pixels, px};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotsIntent {
    SelectBot {
        bot_id: String,
    },
    StartRun {
        bot_id: String,
        prompt: String,
    },
    StopRun {
        bot_id: String,
        run_id: String,
    },
    SetWriteScope {
        bot_id: String,
        scope: BotDirectWriteScope,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotsSnapshot {
    pub active_bot_id: Option<String>,
    pub bot_count: usize,
    pub running_count: usize,
    pub pending_approval_count: usize,
    pub write_scope: Option<BotDirectWriteScope>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BotsSurfaceMetrics {
    pub avatar_sm: Pixels,
    pub avatar_md: Pixels,
    pub card_radius: Pixels,
    pub section_gap: Pixels,
}

pub fn bots_surface_metrics() -> BotsSurfaceMetrics {
    BotsSurfaceMetrics {
        avatar_sm: px(component_size::AVATAR_SM),
        avatar_md: px(component_size::AVATAR_MD),
        card_radius: px(radius::LG),
        section_gap: px(space::S4U),
    }
}

pub fn bots_status_tone(snapshot: &BotsSnapshot) -> StatusTone {
    if snapshot.pending_approval_count > 0 {
        StatusTone::Needs
    } else if snapshot.running_count > 0 {
        StatusTone::Running
    } else {
        StatusTone::Idle
    }
}

pub fn bots_palette(mode: ThemeMode) -> &'static ThemePalette {
    ThemePalette::for_mode(mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bots_status_tone_prioritizes_pending_approvals() {
        let needs = BotsSnapshot {
            active_bot_id: Some("bot-1".to_string()),
            bot_count: 2,
            running_count: 1,
            pending_approval_count: 1,
            write_scope: None,
        };
        assert_eq!(bots_status_tone(&needs), StatusTone::Needs);

        let running = BotsSnapshot {
            pending_approval_count: 0,
            ..needs.clone()
        };
        assert_eq!(bots_status_tone(&running), StatusTone::Running);

        let idle = BotsSnapshot {
            running_count: 0,
            ..running
        };
        assert_eq!(bots_status_tone(&idle), StatusTone::Idle);
    }

    #[test]
    fn bots_metrics_and_palette_derive_from_ui_kit_tokens() {
        let metrics = bots_surface_metrics();
        assert_eq!(metrics.avatar_sm, px(component_size::AVATAR_SM));
        assert_eq!(metrics.avatar_md, px(component_size::AVATAR_MD));
        assert_eq!(metrics.card_radius, px(radius::LG));
        assert_eq!(metrics.section_gap, px(space::S4U));
        assert_eq!(bots_palette(ThemeMode::Dark).mode, ThemeMode::Dark);
    }
}
