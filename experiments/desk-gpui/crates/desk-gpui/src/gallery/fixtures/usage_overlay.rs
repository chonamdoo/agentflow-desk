use std::sync::{Arc, Mutex};

use clap::Parser;
use desk_protocol::{RateLimitWindow, RateLimitsResponse};
use gpui::{AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div};

use super::{gallery_entries, rt, sv};
use crate::backend::BackendController;
use crate::cli::Args;
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::nara::{UsageFilterOption, UsageOverlayTab};
use crate::{BenchTracker, ConnectionMode, DeskApp};

const SOURCES: &[&str] = &["usage_overlay.rs", "desk-ui-kit/src/nara/usage_overlay.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(UsageOverlay, SOURCES;
    "typical", Typical, typical, || sv(&["id:usage-overlay-modal"]), None;
);

struct UsageOverlayPreview {
    desk: Option<Entity<DeskApp>>,
    theme: ThemeMode,
}

impl Render for UsageOverlayPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let theme = self.theme;
        let desk = self.desk.get_or_insert_with(|| {
            let (ui_tx, ui_rx) = async_channel::unbounded();
            let backend = Arc::new(BackendController::new(rt(), ui_tx));
            let bench = Arc::new(Mutex::new(BenchTracker::start_from(
                std::time::Instant::now(),
                None,
                None,
            )));
            let args = Args::parse_from(["desk-gpui", "--home", "/nonexistent-af-gallery-home"]);
            cx.new(|cx| {
                let mut app = DeskApp::new(
                    window,
                    cx,
                    &args,
                    backend,
                    bench,
                    ui_rx,
                    Some("offline".to_string()),
                    ConnectionMode::Local {
                        is_standalone: false,
                        identity: None,
                    },
                    None,
                    None,
                );
                app.theme_mode = theme;
                app.usage_overlay.open = true;
                app.usage_overlay.active_tab = UsageOverlayTab::Limits;
                app.usage_overlay.loading_limits = false;
                app.usage_overlay.active_host_id = "local".to_string();
                app.usage_overlay.connected_hosts = vec![UsageFilterOption {
                    id: "local".to_string(),
                    label: "이 컴퓨터".to_string(),
                }];
                app.usage_overlay.limits_by_host.insert(
                    "local".to_string(),
                    (
                        "이 컴퓨터".to_string(),
                        RateLimitsResponse {
                            windows: vec![RateLimitWindow {
                                provider: "claude".to_string(),
                                account_id: Some("acc-1".to_string()),
                                account_label: Some("기본 계정".to_string()),
                                window_id: "5h".to_string(),
                                status: "ok".to_string(),
                                used_percent: Some(32.0),
                                used_percent_at: None,
                                resets_at: None,
                                window_minutes: Some(300),
                                observed_at: "2026-12-20T00:00:00Z".to_string(),
                                label: "5시간 한도".to_string(),
                                stale: false,
                                ..Default::default()
                            }],
                            ..Default::default()
                        },
                    ),
                );
                app
            })
        });
        let overlay = desk.update(cx, |app, cx| app.render_usage_overlay(palette, window, cx));
        div().relative().size_full().children(overlay)
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let preview = fx.app.new(|_| UsageOverlayPreview { desk: None, theme });
    Box::new(move || preview.clone().into_any_element())
}
