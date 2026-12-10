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
pub mod composer;
pub mod connect_wizard_modal;
pub mod connections_overview;
pub mod decision_cards;
pub mod diff_pane;
pub mod factory_autonomy;
pub mod factory_stop;
pub mod failover_toast;
pub mod global_search_modal;
pub mod health_studio;
pub mod icons;
pub mod inbox_pane;
pub mod limit_switch_modal;
pub mod main_workspace;
pub mod mcp_install_modal;
pub mod mcp_marketplace;
pub mod media_preview;
pub mod mobile_pairing_view;
pub mod model_picker;
pub mod new_session_modal;
pub mod project_header;
pub mod provider_accounts_view;
pub mod qa_browser_field;
pub mod qa_browser_frame;
pub mod qa_browser_panel;
pub mod qa_pane;
pub mod reports_pane;
pub mod routine_modal;
pub mod schedule_pane;
pub mod selectable_text;
pub mod self_improvement;
pub mod settings_general;
pub mod setup_view;
pub mod studios_think_pane;
pub mod task_pane;
pub mod theme;
pub mod thread_composer;
pub mod thread_working_card;
pub mod turn_diff;
pub mod workbench_git_pane;
pub mod workflow_modal;
pub mod workflow_progress;

use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason,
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
