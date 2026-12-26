#![forbid(unsafe_code)]

use desk_protocol::{DiffScope, InboxItem, InboxItemKind, InboxItemStatus};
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

impl OpsSnapshot {
    pub fn from_protocol(
        active_diff_scope: DiffScope,
        inbox: &[InboxItem],
        bots_estop: bool,
    ) -> Self {
        let open_items: Vec<_> = inbox
            .iter()
            .filter(|item| item.status == InboxItemStatus::Open)
            .collect();
        let incident_count = open_items
            .iter()
            .filter(|item| {
                matches!(
                    item.kind,
                    InboxItemKind::RunFailed
                        | InboxItemKind::CleanupFailed
                        | InboxItemKind::AttachFailed
                        | InboxItemKind::AttachStalled
                        | InboxItemKind::Conflict
                )
            })
            .count();
        Self {
            active_diff_scope,
            open_inbox_count: open_items.len(),
            incident_count,
            healthy: !bots_estop && incident_count == 0,
        }
    }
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
    use serde_json::json;

    use super::*;

    fn sample_inbox(id: &str, kind: &str, status: &str) -> InboxItem {
        serde_json::from_value(json!({
            "id": id,
            "kind": kind,
            "status": status,
            "title": id,
        }))
        .expect("decode inbox item")
    }

    #[test]
    fn from_protocol_ignores_resolved_items_and_classifies_incidents() {
        let items = vec![
            sample_inbox("i-resolved-fail", "run_failed", "resolved"),
            sample_inbox("i-question", "question", "open"),
        ];
        let needs = OpsSnapshot::from_protocol(DiffScope::Uncommitted, &items, false);
        assert_eq!(needs.open_inbox_count, 1);
        assert_eq!(needs.incident_count, 0);
        assert!(needs.healthy);
        assert_eq!(ops_status_tone(&needs), StatusTone::Needs);

        let estop = OpsSnapshot::from_protocol(DiffScope::Uncommitted, &items, true);
        assert!(!estop.healthy);
        assert_eq!(ops_status_tone(&estop), StatusTone::Failed);

        let incident = OpsSnapshot::from_protocol(
            DiffScope::Session,
            &[sample_inbox("i-fail", "attach_failed", "open")],
            false,
        );
        assert_eq!(incident.open_inbox_count, 1);
        assert_eq!(incident.incident_count, 1);
        assert!(!incident.healthy);
        assert_eq!(ops_status_tone(&incident), StatusTone::Failed);
    }

    #[test]
    fn from_protocol_reports_done_when_healthy_and_inbox_empty() {
        let items = vec![sample_inbox("i-dismissed", "approval", "dismissed")];
        let done = OpsSnapshot::from_protocol(DiffScope::Uncommitted, &items, false);
        assert_eq!(done.open_inbox_count, 0);
        assert_eq!(done.incident_count, 0);
        assert!(done.healthy);
        assert_eq!(ops_status_tone(&done), StatusTone::Done);
    }
}
