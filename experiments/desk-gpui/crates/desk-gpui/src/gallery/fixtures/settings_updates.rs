use desk_protocol::{UpdateNotesResponse, UpdateStatusResponse};
use gpui::{AppContext, IntoElement, ParentElement, ScrollHandle, Styled, div, px};
use serde_json::json;

use super::{gallery_entries, sv};
use crate::app_updates::{InstalledBuildSource, InstalledMacAppBuild};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::settings_pane::{SettingsPane, SettingsPaneCallbacks, SettingsTab};
use crate::theme::space;
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::ui_components::render_block_scroll_viewport;

const SOURCES: &[&str] = &["app_updates.rs", "settings_pane.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SettingsUpdates, SOURCES;
    "updates", Typical, updates_available, || sv(&["Nara · Mac", "새 버전이 있습니다", "설치 방법 보기", "나중에", "id:mac-update-guide-btn", "id:mac-update-later-btn"]), None;
    "release", Dense, release_expanded, || sv(&["Nara · Mac", "변경 내용", "id:mac-update-notes-list", "설치 방법 보기"]), None;
    "install", Typical, install_guide, || sv(&["Mac 앱 설치", "id:mac-update-guide-modal", "id:mac-update-guide-confirm"]), None;
    "current", Empty, current_version, || sv(&["Nara · Mac", "최신 버전입니다", "업데이트 확인", "!id:mac-update-guide-btn"]), None;
    "updateerror", Blocked, update_error, || sv(&["Nara · Mac", "버전을 확인하지 못했어요", "다시 시도", "id:mac-update-retry-btn"]), None;
    "unconfigured", Empty, update_unconfigured, || sv(&["Nara · Mac", "이 서버는 업데이트를 확인하지 않아요", "!text:버전을 확인하지 못했어요", "!text:다시 시도", "!id:mac-update-retry-btn"]), None;
);

fn fixture_installed(version: &str) -> InstalledMacAppBuild {
    InstalledMacAppBuild {
        version: version.to_string(),
        build_number: Some("20261213".to_string()),
        source: InstalledBuildSource::MacAppBundle,
    }
}

fn desktop_response(latest: &str, available: bool) -> UpdateStatusResponse {
    UpdateStatusResponse {
        current: Some("1.0.0".to_string()),
        latest: Some(latest.to_string()),
        update_available: Some(available),
        enabled: Some(true),
        checked_at: Some("2026-12-13T03:00:00Z".to_string()),
        source: Some("desktop".to_string()),
        ..Default::default()
    }
}

fn build_updates_view(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut SettingsPane) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let factory_stop = fx.app.new(|_| FactoryStopControl::new(|_| false));
    let pane = fx.app.new(|cx| {
        let mut pane = SettingsPane::new(cx, factory_stop, SettingsPaneCallbacks::default());
        pane.set_capabilities(Some(super::all_available_caps()), cx);
        pane.sync_from_snapshot(
            &json!({ "appearance": { "language": "ko" }, "updates": { "mode": "notify" } }),
            &[],
            &[],
            None,
            "1.0.0",
            cx,
        );
        pane.theme_mode = theme;
        pane.active_tab = SettingsTab::UpdatesNetwork;
        pane.render_inline_guide_modal = true;
        configure(&mut pane);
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
                "settings-updates-scroll",
                &scroll,
                body,
            ))
            .into_any_element()
    })
}

fn updates_available(fx: &mut FixtureCx) -> GalleryView {
    build_updates_view(fx, |pane| {
        pane.app_update
            .reverify_installed_build(fixture_installed("1.0.0"));
        let seq = pane.app_update.begin_check(0).expect("begin");
        pane.app_update
            .apply_status_response(0, Some(seq), Ok(desktop_response("1.1.0", true)));
        pane.updates = Some(desktop_response("1.1.0", true));
    })
}

fn release_expanded(fx: &mut FixtureCx) -> GalleryView {
    build_updates_view(fx, |pane| {
        pane.app_update
            .reverify_installed_build(fixture_installed("1.0.0"));
        let seq = pane.app_update.begin_check(0).expect("begin");
        pane.app_update
            .apply_status_response(0, Some(seq), Ok(desktop_response("1.1.0", true)));
        pane.app_update.notes_expanded = true;
        pane.updates = Some(desktop_response("1.1.0", true));
        pane.update_notes = Some(UpdateNotesResponse {
            version: Some("1.1.0".to_string()),
            body: Some(
                "- 답장 입력창에 초점이 있을 때 바깥 테두리만 강조됩니다.\n- 사이드바 하단에서 새 버전 알림을 확인하고 설정으로 바로 이동할 수 있습니다."
                    .to_string(),
            ),
            url: Some("https://github.com/chonamdoo/agentflow-desk/releases/tag/v1.1.0".to_string()),
            notes: Vec::new(),
        });
    })
}

fn install_guide(fx: &mut FixtureCx) -> GalleryView {
    build_updates_view(fx, |pane| {
        pane.app_update
            .reverify_installed_build(fixture_installed("1.0.0"));
        let seq = pane.app_update.begin_check(0).expect("begin");
        pane.app_update
            .apply_status_response(0, Some(seq), Ok(desktop_response("1.1.0", true)));
        pane.app_update.guide_open = true;
        pane.updates = Some(desktop_response("1.1.0", true));
        pane.update_notes = Some(UpdateNotesResponse {
            version: Some("1.1.0".to_string()),
            body: None,
            url: Some(
                "https://github.com/chonamdoo/agentflow-desk/releases/tag/v1.1.0".to_string(),
            ),
            notes: Vec::new(),
        });
    })
}

fn current_version(fx: &mut FixtureCx) -> GalleryView {
    build_updates_view(fx, |pane| {
        pane.app_update
            .reverify_installed_build(fixture_installed("1.1.0"));
        let seq = pane.app_update.begin_check(0).expect("begin");
        pane.app_update
            .apply_status_response(0, Some(seq), Ok(desktop_response("1.1.0", false)));
        pane.updates = Some(desktop_response("1.1.0", false));
    })
}

fn update_error(fx: &mut FixtureCx) -> GalleryView {
    build_updates_view(fx, |pane| {
        pane.app_update
            .reverify_installed_build(fixture_installed("1.0.0"));
        let seq = pane.app_update.begin_check(0).expect("begin");
        pane.app_update.apply_status_response(
            0,
            Some(seq),
            Err("연결을 확인하고 다시 시도하세요.".to_string()),
        );
    })
}

fn update_unconfigured(fx: &mut FixtureCx) -> GalleryView {
    build_updates_view(fx, |pane| {
        pane.app_update
            .reverify_installed_build(fixture_installed("1.0.0"));
        let status = UpdateStatusResponse {
            current: Some("1.0.0".to_string()),
            enabled: Some(true),
            source: Some("source".to_string()),
            check_configured: Some(false),
            ..Default::default()
        };
        let seq = pane.app_update.begin_check(0).expect("begin");
        pane.app_update
            .apply_status_response(0, Some(seq), Ok(status.clone()));
        pane.updates = Some(status);
    })
}
