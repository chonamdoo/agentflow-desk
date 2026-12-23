use std::path::Path;

use af_desk_base::settings_flags::{resolve_bool_setting_with_env, resolve_explicit_bool_setting};
use af_protocol::feature_discovery::{FeatureSettingReason, FeatureSettingStatus};
use serde_json::Value;

use crate::{CLASS_B_OFF_ENV, LSP_OFF_ENV, parse_off_flag};

pub const LSP_ENABLED_ENV: &str = "AFDESK_LSP_ENABLED";
pub const LSP_DIRECT_DOWNLOAD_ENV: &str = "AFDESK_LSP_DIRECT_DOWNLOAD";
pub const UNSHIP_TRIGGER: &str = "Remove lsp.manager and lsp.bridge capability gates when server-rs/crates/af-lsp-manager/ is unshipped under ADR-0002 §2.3.";

pub fn is_lsp_class_b_off() -> bool {
    parse_off_flag(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
}

pub fn is_lsp_off_flag() -> bool {
    parse_off_flag(std::env::var(LSP_OFF_ENV).ok().as_deref())
}

pub fn lsp_feature_enabled(opt_in: bool, disabled: bool, policy_disabled: bool) -> bool {
    opt_in && !disabled && !policy_disabled
}

pub fn lsp_opt_in_enabled(data_dir: Option<&Path>, settings: Option<&Value>) -> bool {
    resolve_bool_setting_with_env(data_dir, settings, "/lsp/enabled", LSP_ENABLED_ENV).0
}

pub fn lsp_bridge_opt_in_enabled(
    data_dir: Option<&Path>,
    settings: Option<&Value>,
    manager_opt_in: bool,
) -> bool {
    match resolve_explicit_bool_setting(data_dir, settings, "/lsp/bridgeEnabled") {
        Some(false) => false,
        Some(true) | None => manager_opt_in,
    }
}

pub fn lsp_bridge_enabled_for_turn(
    data_dir: Option<&Path>,
    settings: Option<&Value>,
    runtime_disabled: bool,
) -> bool {
    let manager_opt_in = lsp_opt_in_enabled(data_dir, settings);
    let bridge_opt_in = lsp_bridge_opt_in_enabled(data_dir, settings, manager_opt_in);
    lsp_feature_enabled(bridge_opt_in, runtime_disabled, false)
}

pub fn lsp_direct_download_status(
    data_dir: Option<&Path>,
    settings: Option<&Value>,
    runtime_disabled: bool,
    policy_disabled: bool,
) -> FeatureSettingStatus {
    let (requested, source) = resolve_bool_setting_with_env(
        data_dir,
        settings,
        "/lsp/directDownload",
        LSP_DIRECT_DOWNLOAD_ENV,
    );
    if is_lsp_class_b_off() {
        return FeatureSettingStatus {
            requested,
            effective: false,
            source,
            reason: Some(FeatureSettingReason::ClassBOff),
        };
    }
    if is_lsp_off_flag() {
        return FeatureSettingStatus {
            requested,
            effective: false,
            source,
            reason: Some(FeatureSettingReason::LspOff),
        };
    }
    if runtime_disabled || policy_disabled || !lsp_opt_in_enabled(data_dir, settings) {
        return FeatureSettingStatus {
            requested,
            effective: false,
            source,
            reason: Some(FeatureSettingReason::Disabled),
        };
    }
    if !requested {
        return FeatureSettingStatus {
            requested: false,
            effective: false,
            source,
            reason: Some(FeatureSettingReason::Disabled),
        };
    }
    FeatureSettingStatus {
        requested: true,
        effective: true,
        source,
        reason: None,
    }
}
