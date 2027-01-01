use desk_protocol::{Capabilities, Project, ReviewCandidate, ReviewPolicy, ReviewSlot};
use gpui::{AppContext, IntoElement, ParentElement, ScrollHandle, Styled, div, px};
use serde_json::json;

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::settings_pane::{SettingsPane, SettingsPaneCallbacks, SettingsTab};
use crate::theme::space;
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::ui_components::render_block_scroll_viewport;

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "typical",
        class: StateClass::Typical,
        build: typical,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &[
            "settings_pane.rs",
            "settings_reply_style.rs",
            "settings_personal_draft.rs",
            "settings_auto_context.rs",
            "settings_privacy.rs",
        ],
        expect: Some(|| {
            super::sv(&[
                "id:settings-pr-feedback-row",
                "PR 검사 실패 · 리뷰 자동 전달",
                "id:settings-continue-after-restart-row",
                "서버가 다시 켜지면 하던 일 이어 하기",
                "기억과 스킬 자동 사용",
                "개인정보 · 사용 통계",
                "기기별 권한",
                "진단 자료 미리보기",
                "id:privacy-diagnostics-toggle",
                "id:privacy-permissions-toggle",
                "대화 검색 범위",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "capability-hidden",
        class: StateClass::Typical,
        build: capability_hidden_general,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &[
            "settings_pane.rs",
            "settings_reply_style.rs",
            "settings_personal_draft.rs",
            "settings_auto_context.rs",
            "settings_privacy.rs",
        ],
        expect: Some(|| {
            super::sv(&[
                "!id:settings-pr-feedback-row",
                "!text:PR 검사 실패 · 리뷰 자동 전달",
                "개인정보 · 사용 통계",
                "기기별 권한",
                "진단 자료 미리보기",
                "id:privacy-diagnostics-toggle",
                "id:privacy-permissions-toggle",
                "대화 검색 범위",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "permission-scope",
        class: StateClass::Typical,
        build: |fx| build_settings_view(fx, SettingsTab::Environment, super::all_available_caps()),
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["settings_pane.rs", "settings_permission_scope.rs"],
        expect: Some(|| super::sv(&["선택한 권한과 실제 허용 범위"])),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "about",
        class: StateClass::Typical,
        build: |fx| build_settings_view(fx, SettingsTab::About, super::all_available_caps()),
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["settings_pane.rs", "settings_about.rs"],
        expect: Some(|| {
            super::sv(&[
                "id:settings-about-hero",
                "앱 · 서버 · 명령줄 도구 버전",
                "id:settings-about-go-updates",
                "id:settings-about-go-pairing",
                "id:settings-about-go-setup",
                "오픈소스 고지 · 개인정보 · 진단",
                "id:settings-about-open-notices",
                "id:settings-about-go-privacy",
                "id:settings-about-go-safety",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "models-capability-hidden",
        class: StateClass::Typical,
        build: capability_hidden_models,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["settings_pane.rs", "ui_components/choice_menu.rs"],
        expect: Some(|| {
            super::sv(&[
                "!id:settings-utility-model-section",
                "!text:보조(Utility) 모델",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "models-enabled",
        class: StateClass::Typical,
        build: enabled_models,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["settings_pane.rs", "ui_components/choice_menu.rs"],
        expect: Some(|| super::sv(&["id:settings-utility-model-section", "보조(Utility) 모델"])),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "review-outcomes",
        class: StateClass::Typical,
        build: review_outcomes,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["review_outcomes.rs"],
        expect: Some(|| super::sv(&["관찰 완료", "관찰 중", "확인 필요", "12"])),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "code-review-enabled",
        class: StateClass::Typical,
        build: enabled_code_review,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["settings_pane.rs", "settings_code_review.rs"],
        expect: Some(|| {
            super::sv(&[
                "id:code-review-settings",
                "id:code-review-slots-section",
                "리뷰어 슬롯 및 명시적 대체 순서",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::SettingsGeneral,
        state: "code-review-capability-hidden",
        class: StateClass::Blocked,
        build: capability_hidden_code_review,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: &["settings_pane.rs", "settings_code_review.rs"],
        expect: Some(|| {
            super::sv(&[
                "id:code-review-capability-disabled",
                "!id:code-review-slots-section",
            ])
        }),
        min_nodes: None,
    },
];

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_settings_view(fx, SettingsTab::General, super::all_available_caps())
}

fn capability_hidden_general(fx: &mut FixtureCx) -> GalleryView {
    build_settings_view(
        fx,
        SettingsTab::General,
        super::adr35_section5_disabled_caps(),
    )
}

fn capability_hidden_models(fx: &mut FixtureCx) -> GalleryView {
    build_settings_view(
        fx,
        SettingsTab::Models,
        super::adr35_section5_disabled_caps(),
    )
}

fn enabled_models(fx: &mut FixtureCx) -> GalleryView {
    build_settings_view(fx, SettingsTab::Models, super::all_available_caps())
}

fn review_outcomes(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let palette = crate::theme::ThemePalette::for_mode(theme);
    let scroll = ScrollHandle::new();
    let stats = json!({"small":{"eligible":9},"large":{"eligible":3},"pending":2});
    let rows = [json!({"owner_verdict": null})];
    Box::new(move || {
        super::centered_scroll(
            "gallery-review-outcomes",
            &scroll,
            theme,
            crate::review_outcomes::review_stats(
                palette,
                &stats,
                &rows,
                crate::ui_components::nara::NaraDisplayLang::Ko,
            ),
        )
    })
}

fn enabled_code_review(fx: &mut FixtureCx) -> GalleryView {
    build_settings_view(fx, SettingsTab::CodeReview, super::all_available_caps())
}

fn capability_hidden_code_review(fx: &mut FixtureCx) -> GalleryView {
    build_settings_view(
        fx,
        SettingsTab::CodeReview,
        super::adr35_section5_disabled_caps(),
    )
}

fn build_settings_view(fx: &mut FixtureCx, tab: SettingsTab, caps: Capabilities) -> GalleryView {
    let theme = fx.theme;
    let factory_stop = fx.app.new(|_| FactoryStopControl::new(|_| false));
    let projects = vec![Project {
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
    }];
    let pane = fx.app.new(|cx| {
        let mut pane = SettingsPane::new(cx, factory_stop, SettingsPaneCallbacks::default());
        pane.set_capabilities(Some(caps), cx);
        pane.sync_from_snapshot(
            &json!({
                "appearance": { "language": "ko" },
                "sessions": { "continueAfterRestart": true }
            }),
            &[],
            &projects,
            None,
            "0.9.1",
            cx,
        );
        pane.server_version_checked_at = Some("2026-01-01T00:00:00Z".to_string());
        pane.theme_mode = theme;
        pane.active_tab = tab;
        if tab == SettingsTab::CodeReview {
            let mut status = super::sample_review_status();
            status.supports_policy_config = true;
            status.kit_capabilities = vec!["afdesk/6".to_string(), "afdesk/9".to_string()];
            status.revision = Some("rev-1".to_string());
            status.runner_max_parallel_cap = Some(2);
            status.effective_max_parallel = Some(1);
            status.independent_provider_count = Some(1);
            status.policy = Some(ReviewPolicy {
                revision: Some("rev-1".to_string()),
                parallel: true,
                max_rounds: 2,
                slots: vec![ReviewSlot {
                    id: "slot-1".to_string(),
                    primary: ReviewCandidate {
                        provider: "claude".to_string(),
                        account_id: "acc-personal".to_string(),
                        model: Some("claude-opus-5-5".to_string()),
                        effort: Some("high".to_string()),
                    },
                    backups: Vec::new(),
                }],
            });
            pane.code_review.selected_project_id = "proj-demo".to_string();
            pane.code_review
                .apply_status_result("proj-demo", None, Ok(status));
        }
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
                "settings-body-scroll",
                &scroll,
                body,
            ))
            .into_any_element()
    })
}
