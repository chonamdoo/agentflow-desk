#![forbid(unsafe_code)]

use desk_protocol::{DiffScope, InboxItemStatus};
use desk_ui_kit::theme::{StatusTone, ThemeMode, ThemePalette, border, radius, space, type_scale};
use gpui::{Pixels, px};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpsIntent {
    SelectDiffScope {
        scope: DiffScope,
    },
    ResolveInboxItem {
        item_id: String,
        status: InboxItemStatus,
    },
    RefreshUsage,
    OpenSettings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpsSnapshot {
    pub active_diff_scope: DiffScope,
    pub open_inbox_count: usize,
    pub incident_count: usize,
    pub healthy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpsSurfaceMetrics {
    pub hairline: Pixels,
    pub card_radius: Pixels,
    pub inset: Pixels,
    pub heading_size: Pixels,
}

pub fn ops_surface_metrics() -> OpsSurfaceMetrics {
    OpsSurfaceMetrics {
        hairline: px(border::HAIRLINE),
        card_radius: px(radius::MD),
        inset: px(space::S3U),
        heading_size: px(type_scale::TITLE),
    }
}

pub fn ops_status_tone(snapshot: &OpsSnapshot) -> StatusTone {
    if !snapshot.healthy || snapshot.incident_count > 0 {
        StatusTone::Failed
    } else if snapshot.open_inbox_count > 0 {
        StatusTone::Needs
    } else {
        StatusTone::Done
    }
}

pub fn ops_palette(mode: ThemeMode) -> &'static ThemePalette {
    ThemePalette::for_mode(mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_status_tone_tracks_health_incidents_and_inbox() {
        let unhealthy = OpsSnapshot {
            active_diff_scope: DiffScope::Uncommitted,
            open_inbox_count: 2,
            incident_count: 1,
            healthy: false,
        };
        assert_eq!(ops_status_tone(&unhealthy), StatusTone::Failed);

        let needs = OpsSnapshot {
            incident_count: 0,
            healthy: true,
            ..unhealthy.clone()
        };
        assert_eq!(ops_status_tone(&needs), StatusTone::Needs);

        let done = OpsSnapshot {
            open_inbox_count: 0,
            ..needs
        };
        assert_eq!(ops_status_tone(&done), StatusTone::Done);
    }

    #[test]
    fn ops_metrics_and_palette_derive_from_ui_kit_tokens() {
        let metrics = ops_surface_metrics();
        assert_eq!(metrics.hairline, px(border::HAIRLINE));
        assert_eq!(metrics.card_radius, px(radius::MD));
        assert_eq!(metrics.inset, px(space::S3U));
        assert_eq!(metrics.heading_size, px(type_scale::TITLE));
        assert_eq!(ops_palette(ThemeMode::Light).mode, ThemeMode::Light);
    }
}
