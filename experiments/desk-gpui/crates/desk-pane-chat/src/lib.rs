#![forbid(unsafe_code)]

use desk_protocol::{ConnectionState, SessionStatus, Snapshot};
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
    pub session_count: usize,
    pub streaming: bool,
    pub can_interrupt: bool,
}

impl ChatSnapshot {
    pub fn from_protocol(
        connection: ConnectionState,
        snapshot: &Snapshot,
        active_session_id: Option<&str>,
    ) -> Self {
        let active_sessions: Vec<_> = snapshot
            .sessions
            .iter()
            .filter(|s| s.archived_at.is_none())
            .collect();
        let active = active_session_id
            .and_then(|id| active_sessions.iter().copied().find(|s| s.id == id))
            .or_else(|| active_sessions.first().copied());
        let streaming = active.is_some_and(|s| {
            matches!(
                s.status,
                SessionStatus::Starting | SessionStatus::Running | SessionStatus::Queued
            )
        });
        let can_interrupt = active.is_some_and(|s| {
            matches!(
                s.status,
                SessionStatus::Starting
                    | SessionStatus::Running
                    | SessionStatus::Queued
                    | SessionStatus::Waiting
            )
        });
        Self {
            connection,
            active_session_id: active.map(|s| s.id.clone()),
            session_count: active_sessions.len(),
            streaming,
            can_interrupt,
        }
    }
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
    use desk_protocol::Session;
    use serde_json::json;

    use super::*;

    fn sample_session(id: &str, status: &str, archived_at: Option<&str>) -> Session {
        serde_json::from_value(json!({
            "id": id,
            "status": status,
            "archivedAt": archived_at,
        }))
        .expect("decode session")
    }

    fn sample_snapshot(sessions: Vec<Session>) -> Snapshot {
        let mut snap: Snapshot = serde_json::from_value(json!({
            "seq": 1,
            "runner": { "state": "connected" }
        }))
        .expect("snapshot");
        snap.sessions = sessions;
        snap
    }

    #[test]
    fn from_protocol_filters_archived_and_tracks_active_status() {
        let snapshot = sample_snapshot(vec![
            sample_session("arch-1", "running", Some("2026-12-01T00:00:00Z")),
            sample_session("s-idle", "idle", None),
            sample_session("s-run", "running", None),
            sample_session("s-wait", "waiting", None),
        ]);

        let running = ChatSnapshot::from_protocol(ConnectionState::Open, &snapshot, Some("s-run"));
        assert_eq!(running.session_count, 3);
        assert_eq!(running.active_session_id.as_deref(), Some("s-run"));
        assert!(running.streaming);
        assert!(running.can_interrupt);
        assert_eq!(chat_status_tone(&running), StatusTone::Running);

        let waiting = ChatSnapshot::from_protocol(ConnectionState::Open, &snapshot, Some("s-wait"));
        assert!(!waiting.streaming);
        assert!(waiting.can_interrupt);
        assert_eq!(chat_status_tone(&waiting), StatusTone::Idle);

        let fallback =
            ChatSnapshot::from_protocol(ConnectionState::Open, &snapshot, Some("arch-1"));
        assert_eq!(fallback.active_session_id.as_deref(), Some("s-idle"));
        assert!(!fallback.streaming);
        assert!(!fallback.can_interrupt);
    }

    #[test]
    fn chat_status_tone_tracks_connection_and_streaming() {
        let snapshot = sample_snapshot(vec![sample_session("sess-1", "running", None)]);
        let connecting =
            ChatSnapshot::from_protocol(ConnectionState::Connecting, &snapshot, Some("sess-1"));
        assert_eq!(chat_status_tone(&connecting), StatusTone::Needs);

        let disconnected =
            ChatSnapshot::from_protocol(ConnectionState::Disconnected, &snapshot, Some("sess-1"));
        assert_eq!(chat_status_tone(&disconnected), StatusTone::Failed);
    }
}
