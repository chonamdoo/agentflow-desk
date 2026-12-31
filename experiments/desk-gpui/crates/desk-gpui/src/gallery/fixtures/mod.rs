pub mod add_account_modal;
pub mod add_bot_modal;
pub mod add_project_modal;
pub mod af_start_modal;
pub mod af_workflow_modal;
pub mod agent_config_pane;
pub mod automations_pane;
pub mod banners_showcase;
pub mod bot_avatars;
pub mod bot_import_views;
pub mod bots_chat;
pub mod channels_ops;
pub mod completion_check;
pub mod composer;
pub mod connect_wizard_modal;
pub mod connections_hub;
pub mod connections_overview;
pub mod decision_cards;
pub mod diff_pane;
pub mod factory_autonomy;
pub mod factory_stop;
pub mod failover_toast;
pub mod first_run_af;
pub mod global_search_modal;
pub mod health_studio;
pub mod home_project_request;
pub mod host_onboarding_modal;
pub mod icons;
pub mod inbox_pane;
pub mod inline_report;
pub mod limit_switch_modal;
pub mod live_surface;
pub mod main_workspace;
pub mod mcp_install_modal;
pub mod mcp_marketplace;
pub mod media_lightbox;
pub mod media_preview;
pub mod mobile_pairing_view;
pub mod model_picker;
pub mod nara_chat_inbox;
pub mod nara_parts;
pub mod nara_projects_bots_rooms;
pub mod nara_settings;
pub mod nara_tools;
pub mod nara_usage;
pub mod new_session_modal;
pub mod parity_panels;
pub mod pm_work_tasks;
pub mod project_header;
pub mod project_home;
pub mod provider_accounts_view;
pub mod qa_browser_field;
pub mod qa_browser_frame;
pub mod qa_browser_panel;
pub mod qa_pane;
pub mod question_dock;
pub mod remote_login_modal;
pub mod reports_pane;
pub mod routine_modal;
pub mod schedule_pane;
pub mod selectable_text;
pub mod self_improvement;
pub mod session_html_view;
pub mod settings_general;
pub mod settings_overlay;
pub mod settings_updates;
pub mod setup_view;
pub mod studios_think_pane;
pub mod swarm_revise_editor;
pub mod swarm_view;
pub mod task_pane;
pub mod theme;
pub mod thread_approvals;
pub mod thread_composer;
pub mod thread_secret_request;
pub mod thread_working_card;
pub mod todo_list;
pub mod turn_diff;
pub mod turn_jump_rail;
pub mod usage_overlay;
pub mod workbench_git_pane;
pub mod workflow_modal;
pub mod workflow_progress;

use std::collections::HashMap;

use desk_protocol::{
    AfReviewDeclaredConfig, AfReviewDeclaredSlot, AfReviewModelOption, AfReviewPreflightSummary,
    AfReviewStatusResponse, AfReviewUnit, CAPABILITIES_SCHEMA, Capabilities, CapabilityId,
    CapabilityState, CapabilityUnavailableReason,
};
use gpui::{
    AnyElement, Div, FontWeight, IntoElement, ParentElement, ScrollHandle, Styled, div, px, rgb,
    rgba,
};

use crate::theme::{ThemeMode, ThemePalette, radius, space, type_scale};
use crate::ui_components::render_centered_block_scroll_viewport;

pub(super) fn all_available_caps() -> Capabilities {
    Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: CapabilityId::ALL
            .iter()
            .map(|id| (id.id().to_string(), CapabilityState::Available))
            .collect(),
        ..Default::default()
    }
}

pub(super) fn adr35_section5_disabled_caps() -> Capabilities {
    let mut caps = all_available_caps();
    for id in [
        CapabilityId::BotsWorkflowHandoffSteps,
        CapabilityId::BotsWorkflowTriggersSkills,
        CapabilityId::BotsRoutineRunOnceOnWake,
        CapabilityId::AutomationsExtendedGuards,
        CapabilityId::AfStageModels,
        CapabilityId::AfParallelReview,
        CapabilityId::AfEffortMax,
        CapabilityId::AfUnverifiedStartModels,
        CapabilityId::SessionsPrFeedback,
        CapabilityId::SettingsUtilityModel,
        CapabilityId::ChannelsWebhookBotWake,
    ] {
        caps.items.insert(
            id.id().to_string(),
            CapabilityState::Unavailable {
                reason: CapabilityUnavailableReason::Disabled,
            },
        );
    }
    caps
}

pub(super) fn sample_review_status() -> AfReviewStatusResponse {
    let mut available_models = HashMap::new();
    available_models.insert(
        "claude".to_string(),
        vec![AfReviewModelOption {
            id: "claude-opus-5-5".to_string(),
            label: Some("Opus".to_string()),
            efforts: vec!["medium".to_string(), "high".to_string()],
            default_effort: Some("high".to_string()),
        }],
    );
    let mut supports_effort = HashMap::new();
    supports_effort.insert("claude".to_string(), true);
    AfReviewStatusResponse {
        project_id: "proj-demo".to_string(),
        supports_review_config: true,
        supports_policy_config: false,
        degraded_reason: None,
        kit_capabilities: vec!["afdesk/6".to_string()],
        profile: Some("2".to_string()),
        backend: Some("local".to_string()),
        floor: "single".to_string(),
        required: 1,
        usable_count: 1,
        legacy_max_slot_cap: Some(2),
        runner_max_parallel_cap: Some(1),
        max_parallel_cap: 1,
        recommended_max_parallel: 1,
        effective_max_parallel: Some(1),
        independent_provider_count: Some(1),
        min_rounds_cap: Some(1),
        max_rounds_cap: Some(3),
        drift: "none".to_string(),
        revision: None,
        policy: None,
        has_extended_policy: false,
        policy_parse_error: None,
        stack_policies: Vec::new(),
        stack_conflict: false,
        declared: AfReviewDeclaredConfig {
            slots: vec![AfReviewDeclaredSlot {
                provider: "claude".to_string(),
                model: Some("claude-opus-5-5".to_string()),
                effort: Some("high".to_string()),
            }],
            max_parallel: 1,
        },
        units: vec![AfReviewUnit {
            provider: "claude".to_string(),
            pinned: true,
            version: Some("1.0".to_string()),
            launcher: Some("cli".to_string()),
            credential: "subscription".to_string(),
            logged_in: Some(true),
            login_expires_at: None,
            disabled: false,
            usable: true,
            reason: None,
            supports_effort: true,
            account_count: 1,
            account_labels: vec!["Personal".to_string()],
            account_ids: Some(vec!["acc-personal".to_string()]),
        }],
        available_models,
        supports_effort,
        checked_at: "2026-12-10T00:00:00Z".to_string(),
    }
}

pub(super) fn sample_review_preflight() -> AfReviewPreflightSummary {
    let status = sample_review_status();
    AfReviewPreflightSummary {
        supports_review_config: status.supports_review_config,
        supports_policy_config: status.supports_policy_config,
        floor: status.floor,
        required: status.required,
        usable_count: status.usable_count,
        recommended_max_parallel: status.recommended_max_parallel,
        effective_max_parallel: status.effective_max_parallel,
        independent_provider_count: status.independent_provider_count,
        drift: status.drift,
        revision: status.revision,
        policy: status.policy,
        stack_conflict: status.stack_conflict,
        declared: status.declared,
        units: status.units,
        checked_at: status.checked_at,
    }
}

pub(super) fn sv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

pub(super) fn rt() -> std::sync::Arc<tokio::runtime::Runtime> {
    std::sync::Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap(),
    )
}

pub(super) fn card_panel(palette: &'static ThemePalette, title: &'static str) -> Div {
    div()
        .w_full()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.surface_card))
        .border_1()
        .border_color(rgba(palette.border_subtle))
        .flex()
        .flex_col()
        .gap(px(space::S4U))
        .child(
            div()
                .text_size(px(type_scale::BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.text_primary))
                .child(title),
        )
}

pub(super) fn centered_scroll(
    id: &'static str,
    scroll: &ScrollHandle,
    theme: ThemeMode,
    inner: impl IntoElement,
) -> AnyElement {
    let palette = ThemePalette::for_mode(theme);
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(rgb(palette.bg))
        .child(render_centered_block_scroll_viewport(
            id,
            scroll,
            space::S6U,
            space::S5U,
            space::S6U,
            inner,
        ))
        .into_any_element()
}

macro_rules! gallery_entries {
    ($scr:ident, $sources:expr; $($st:literal, $cls:ident, $b:expr, $e:expr, $min:expr;)*) => {
        &[$(crate::gallery::registry::GalleryEntry {
            screen: crate::gallery::registry::ScreenId::$scr,
            state: $st,
            class: crate::gallery::registry::StateClass::$cls,
            build: $b,
            viewports: crate::gallery::registry::ViewportSet::DEFAULT,
            themes: crate::gallery::registry::ThemeSet::DEFAULT,
            sources: $sources,
            expect: Some($e),
            min_nodes: $min,
        }),*]
    };
}

pub(super) use gallery_entries;
