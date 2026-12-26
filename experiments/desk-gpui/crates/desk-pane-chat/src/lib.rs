#![forbid(unsafe_code)]

use desk_protocol::ConnectionState;
use desk_ui_kit::theme::{
    StatusTone, ThemeMode, ThemePalette, component_size, radius, space, type_scale,
};
use gpui::{Pixels, px};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatIntent {
    SelectSession { session_id: String },
    SubmitDraft { session_id: String, text: String },
    InterruptSession { session_id: String },
    FindInThread { query: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSnapshot {
    pub connection: ConnectionState,
    pub active_session_id: Option<String>,
    pub message_count: usize,
    pub streaming: bool,
    pub can_interrupt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChatSurfaceMetrics {
    pub max_reading_width: Pixels,
    pub composer_min_height: Pixels,
    pub composer_radius: Pixels,
    pub row_gap: Pixels,
    pub body_font_size: Pixels,
}

pub fn chat_surface_metrics() -> ChatSurfaceMetrics {
    ChatSurfaceMetrics {
        max_reading_width: px(component_size::COMPOSER_MAX_WIDTH),
        composer_min_height: px(component_size::COMPOSER_MIN_HEIGHT),
        composer_radius: px(radius::XL),
        row_gap: px(space::S3U),
        body_font_size: px(type_scale::BODY),
    }
}

pub fn chat_status_tone(snapshot: &ChatSnapshot) -> StatusTone {
    match snapshot.connection {
        ConnectionState::Open if snapshot.streaming => StatusTone::Running,
        ConnectionState::Open => StatusTone::Idle,
        ConnectionState::Connecting => StatusTone::Needs,
        ConnectionState::Disconnected => StatusTone::Failed,
    }
}

pub fn chat_palette(mode: ThemeMode) -> &'static ThemePalette {
    ThemePalette::for_mode(mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_status_tone_tracks_connection_and_streaming() {
        let streaming = ChatSnapshot {
            connection: ConnectionState::Open,
            active_session_id: Some("sess-1".to_string()),
            message_count: 4,
            streaming: true,
            can_interrupt: true,
        };
        assert_eq!(chat_status_tone(&streaming), StatusTone::Running);

        let disconnected = ChatSnapshot {
            connection: ConnectionState::Disconnected,
            active_session_id: None,
            message_count: 0,
            streaming: false,
            can_interrupt: false,
        };
        assert_eq!(chat_status_tone(&disconnected), StatusTone::Failed);
    }

    #[test]
    fn chat_metrics_and_palette_derive_from_ui_kit_tokens() {
        let metrics = chat_surface_metrics();
        assert_eq!(metrics.composer_radius, px(radius::XL));
        assert_eq!(metrics.row_gap, px(space::S3U));
        assert_eq!(metrics.body_font_size, px(type_scale::BODY));
        assert_eq!(chat_palette(ThemeMode::Dark).mode, ThemeMode::Dark);
        assert_eq!(chat_palette(ThemeMode::Light).mode, ThemeMode::Light);
    }
}
