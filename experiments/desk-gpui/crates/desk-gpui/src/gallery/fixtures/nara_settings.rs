use desk_protocol::{
    Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason, Project,
};
use gpui::{AppContext, IntoElement, ParentElement, ScrollHandle, Styled, div, px};
use serde_json::{Value, json};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::settings_pane::{SettingsPane, SettingsPaneCallbacks, SettingsTab};
use crate::theme::{ThemePalette, space};
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::ui_components::nara::{
    NaraDisplayLang, NaraFormRow, NaraPickMenu, PartState, nara_form_with_slot, nara_pick_with_slot,
};
use crate::ui_components::render_block_scroll_viewport;

const SETTINGS_SOURCES: &[&str] = &["desk-ui-kit/src/nara/work_parts.rs", "settings_pane.rs"];
const LONG_ERROR: &str = "저장하지 못했습니다-서버응답검증실패로이전확인된값으로복원되었습니다-네트워크연결및유휴압축임계값범위40에서90사이를다시확인해달라는긴안내문구입니다";

pub const SETTINGS_ENTRIES: &[GalleryEntry] = gallery_entries!(NaraSettings, SETTINGS_SOURCES;
    "typical", Typical, settings_typical, || sv(&["id:settings-idle-compaction-section", "쉬는 대화 미리 압축", crate::settings_pane::IDLE_COMPACTION_CLARIFICATION_KO, "최소 50%"]), None;
    "empty", Empty, settings_omitted, || sv(&["!id:settings-idle-compaction-section", "자동 컨텍스트 압축"]), None;
    "dense", Dense, settings_dense, || sv(&["id:settings-idle-compaction-section", "쉬는 대화 미리 압축", "최소 70%"]), None;
    "long-text", LongText, settings_long_text, || sv(&["id:settings-idle-compaction-section", LONG_ERROR]), None;
    "blocked", Blocked, settings_blocked, || sv(&["id:settings-idle-compaction-section", "40부터 90까지의 정수를 넣어 주세요."]), None;
    "busy", Busy, settings_busy, || sv(&["표시 언어", "쉬는 대화 미리 압축", "저장 중"]), None;
    "english", Dense, settings_english, || sv(&["id:settings-idle-compaction-section", "Display language", "Idle compaction", "Min 70%", "!text:쉬는 대화 미리 압축", "!text:최소 70%"]), None;
    "english-network", Dense, settings_english_network, || sv(&["Self-update: Turned off", "Mobile device", "Read only", "Can view screens only. Approving and running are blocked. · 192.0.2.10", "!hangul"]), None;
);

fn sample_projects() -> Vec<Project> {
    vec![Project {
        id: "proj-demo".to_string(),
        name: "데모 프로젝트".to_string(),
        slug: "demo-project".to_string(),
        path: "/Users/demo/project".to_string(),
        is_git_repo: true,
        project_mode: None,
        code_scope_globs: Vec::new(),
        default_branch: Some("main".to_string()),
        default_provider: Some("claude".to_string()),
        default_model: None,
        default_effort: None,
        default_accounts: Default::default(),
        autonomy: None,
        autonomy_mode: "assisted".to_string(),
        factory_limits: None,
        pinned: true,
        sort_order: 0,
        kind: "github".to_string(),
        github: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
        archived_at: None,
        kill_switch: false,
    }]
}

fn build_nara_settings_pane(
    fx: &mut FixtureCx,
    settings_json: Value,
    caps: Capabilities,
    configure: impl FnOnce(&mut SettingsPane) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let factory_stop = fx.app.new(|_| FactoryStopControl::new(|_| false));
    let projects = sample_projects();
    let pane = fx.app.new(|cx| {
        let mut pane = SettingsPane::new(cx, factory_stop, SettingsPaneCallbacks::default());
        pane.set_capabilities(Some(caps), cx);
        pane.sync_from_snapshot(&settings_json, &[], &projects, None, "0.9.1", cx);
        pane.theme_mode = theme;
        pane.active_tab = SettingsTab::General;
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
                "gallery-nara-settings-scroll",
                &scroll,
                body,
            ))
            .into_any_element()
    })
}

fn settings_typical(fx: &mut FixtureCx) -> GalleryView {
    build_nara_settings_pane(
        fx,
        json!({
            "appearance": { "language": "ko" },
            "compaction": {
                "autoCompactThresholdPercent": 60,
                "idleCompactEnabled": true,
                "idleCompactMinUsedPercent": 50
            }
        }),
        super::all_available_caps(),
        |_| {},
    )
}

fn settings_omitted(fx: &mut FixtureCx) -> GalleryView {
    build_nara_settings_pane(
        fx,
        json!({
            "appearance": { "language": "ko" },
            "compaction": { "autoCompactThresholdPercent": 60 }
        }),
        super::all_available_caps(),
        |_| {},
    )
}

fn settings_english(fx: &mut FixtureCx) -> GalleryView {
    build_nara_settings_pane(
        fx,
        json!({
            "appearance": { "language": "en" },
            "compaction": {
                "autoCompactThresholdPercent": 80,
                "idleCompactEnabled": true,
                "idleCompactMinUsedPercent": 70
            }
        }),
        super::all_available_caps(),
        |_| {},
    )
}

fn settings_english_network(fx: &mut FixtureCx) -> GalleryView {
    let mut caps = super::all_available_caps();
    caps.items.insert(
        CapabilityId::AppSelfUpdate.id().to_string(),
        CapabilityState::Unavailable {
            reason: CapabilityUnavailableReason::Disabled,
        },
    );
    build_nara_settings_pane(
        fx,
        json!({ "appearance": { "language": "en" } }),
        caps,
        |pane| {
            pane.active_tab = SettingsTab::UpdatesNetwork;
            pane.connected_devices = vec![
                serde_json::from_value(json!({
                    "id": "device-1",
                    "scope": "mobile:readonly",
                    "address": "192.0.2.10"
                }))
                .expect("remote device"),
            ];
        },
    )
}

fn settings_dense(fx: &mut FixtureCx) -> GalleryView {
    build_nara_settings_pane(
        fx,
        json!({
            "appearance": { "language": "ko" },
            "compaction": {
                "autoCompactThresholdPercent": 75,
                "idleCompactEnabled": true,
                "idleCompactMinUsedPercent": 70
            }
        }),
        super::all_available_caps(),
        |pane| {
            pane.notice = Some(("유휴 압축 설정을 저장했습니다.".to_string(), false));
        },
    )
}

fn settings_long_text(fx: &mut FixtureCx) -> GalleryView {
    build_nara_settings_pane(
        fx,
        json!({
            "appearance": { "language": "ko" },
            "compaction": {
                "idleCompactEnabled": true,
                "idleCompactMinUsedPercent": 55
            }
        }),
        super::all_available_caps(),
        |pane| {
            pane.idle_compaction_error = Some(LONG_ERROR.to_string());
        },
    )
}

fn settings_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_nara_settings_pane(
        fx,
        json!({
            "appearance": { "language": "ko" },
            "compaction": {
                "idleCompactEnabled": true,
                "idleCompactMinUsedPercent": 50
            }
        }),
        super::all_available_caps(),
        |pane| {
            pane.idle_compaction_error = Some("40부터 90까지의 정수를 넣어 주세요.".to_string());
            pane.notice = Some(("40부터 90까지의 정수를 넣어 주세요.".to_string(), true));
        },
    )
}

fn settings_busy(fx: &mut FixtureCx) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let root = card_panel(palette, "설정")
            .gap(px(space::S3U))
            .child(nara_pick_with_slot(
                "표시 언어".into(),
                NaraPickMenu {
                    search_placeholder: "언어 검색".into(),
                    options: vec![("한국어".into(), true), ("English".into(), false)],
                    state: PartState::Running,
                    lang: NaraDisplayLang::Ko,
                },
                true,
                None,
                palette,
            ))
            .child(nara_form_with_slot(
                NaraFormRow {
                    label: "쉬는 대화 미리 압축".into(),
                    value: "저장 중".into(),
                    error: None,
                    summary_sentence: Some(
                        "지금은 1시간 캐시를 쓴 Claude 대화에만 적용돼요.".into(),
                    ),
                    state: PartState::Running,
                },
                true,
                None,
                palette,
            ));
        centered_scroll("gallery-nara-settings-busy", &scroll, theme, root)
    })
}
