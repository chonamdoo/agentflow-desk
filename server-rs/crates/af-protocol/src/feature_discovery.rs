use serde::{Deserialize, Serialize};

pub const FEATURE_STATUS_SCHEMA: u32 = 1;
pub const DEVICE_DISCOVERY_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum FeatureSettingSource {
    Default,
    Settings,
    Environment,
}

impl FeatureSettingSource {
    pub const ALL: &'static [Self] = &[Self::Default, Self::Settings, Self::Environment];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Settings => "settings",
            Self::Environment => "environment",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum FeatureSettingReason {
    Disabled,
    ClassBOff,
    LspOff,
    MissingRuntime,
    UnsupportedPlatform,
    ReleasePrerequisiteUnmet,
}

impl FeatureSettingReason {
    pub const ALL: &'static [Self] = &[
        Self::Disabled,
        Self::ClassBOff,
        Self::LspOff,
        Self::MissingRuntime,
        Self::UnsupportedPlatform,
        Self::ReleasePrerequisiteUnmet,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct FeatureSettingStatus {
    pub requested: bool,
    pub effective: bool,
    pub source: FeatureSettingSource,
    pub reason: Option<FeatureSettingReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct FeatureStatusResponse {
    pub schema: u32,
    pub lsp_direct_download: FeatureSettingStatus,
    pub claude_force_live_preflight: FeatureSettingStatus,
    pub claude_subscription_verification_required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LspInstallMode {
    Direct,
    Manual,
    Unsupported,
    Disabled,
}

impl LspInstallMode {
    pub const ALL: &'static [Self] = &[
        Self::Direct,
        Self::Manual,
        Self::Unsupported,
        Self::Disabled,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Manual => "manual",
            Self::Unsupported => "unsupported",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LspUnavailableCode {
    UnsupportedPlatform,
    Disabled,
    ClassBOff,
    LspOff,
    MissingRuntime,
    NotInstalled,
    Incompatible,
    NetworkDownloadNotConfigured,
}

impl LspUnavailableCode {
    pub const ALL: &'static [Self] = &[
        Self::UnsupportedPlatform,
        Self::Disabled,
        Self::ClassBOff,
        Self::LspOff,
        Self::MissingRuntime,
        Self::NotInstalled,
        Self::Incompatible,
        Self::NetworkDownloadNotConfigured,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct LspServerAvailability {
    pub platform_supported: bool,
    pub query_available: bool,
    pub direct_download_enabled: bool,
    pub install_mode: LspInstallMode,
    pub unavailable_code: Option<LspUnavailableCode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum DeviceQueryKind {
    CalendarBusy,
    ContactSelected,
}

impl DeviceQueryKind {
    pub const ALL: &'static [Self] = &[Self::CalendarBusy, Self::ContactSelected];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CalendarBusy => "calendar_busy",
            Self::ContactSelected => "contact_selected",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeviceDiscoveryRequest {
    pub device_id: String,
    pub bot_id: String,
    pub conversation_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct DeviceDiscoveryResponse {
    pub schema: u32,
    pub device_id: String,
    pub online: bool,
    pub supported_kinds: Vec<DeviceQueryKind>,
    pub allowed_kinds: Vec<DeviceQueryKind>,
    pub available_kinds: Vec<DeviceQueryKind>,
    pub presence_expires_in_ms: u32,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn device_discovery_request_roundtrip_and_denies_unknown_fields() {
        let req = DeviceDiscoveryRequest {
            device_id: "paired-device-id".to_string(),
            bot_id: "bot-id".to_string(),
            conversation_id: "private-conversation-id".to_string(),
        };
        let wire = json!({
            "deviceId": "paired-device-id",
            "botId": "bot-id",
            "conversationId": "private-conversation-id"
        });
        assert_eq!(serde_json::to_value(&req).expect("encode request"), wire);
        assert_eq!(
            serde_json::from_value::<DeviceDiscoveryRequest>(wire).expect("decode request"),
            req
        );

        for forbidden_key in ["allow", "scope", "requestId", "queryKind", "device_id"] {
            let mut body = json!({
                "deviceId": "paired-device-id",
                "botId": "bot-id",
                "conversationId": "private-conversation-id"
            });
            body.as_object_mut()
                .expect("object")
                .insert(forbidden_key.to_string(), json!("unexpected"));
            assert!(
                serde_json::from_value::<DeviceDiscoveryRequest>(body).is_err(),
                "request must reject unknown field {forbidden_key}"
            );
        }

        let missing_field = json!({
            "deviceId": "paired-device-id",
            "botId": "bot-id"
        });
        assert!(serde_json::from_value::<DeviceDiscoveryRequest>(missing_field).is_err());
    }

    #[cfg(feature = "ts-gen")]
    #[test]
    fn ts_gen_declarations_emit_expected_types() {
        use ts_rs::{Config, TS};

        let cfg = Config::default();

        let source_decl = FeatureSettingSource::decl(&cfg);
        assert!(source_decl.contains("\"default\""));
        assert!(source_decl.contains("\"settings\""));
        assert!(source_decl.contains("\"environment\""));

        let reason_decl = FeatureSettingReason::decl(&cfg);
        for wire in [
            "disabled",
            "class_b_off",
            "lsp_off",
            "missing_runtime",
            "unsupported_platform",
            "release_prerequisite_unmet",
        ] {
            assert!(reason_decl.contains(&format!("\"{wire}\"")));
        }

        let status_decl = FeatureSettingStatus::decl(&cfg);
        assert!(status_decl.contains("requested: boolean"));
        assert!(status_decl.contains("effective: boolean"));
        assert!(status_decl.contains("source: FeatureSettingSource"));
        assert!(status_decl.contains("reason: FeatureSettingReason | null"));

        let response_decl = FeatureStatusResponse::decl(&cfg);
        assert!(response_decl.contains("schema: number"));
        assert!(response_decl.contains("lspDirectDownload: FeatureSettingStatus"));
        assert!(response_decl.contains("claudeForceLivePreflight: FeatureSettingStatus"));
        assert!(response_decl.contains("claudeSubscriptionVerificationRequired: boolean"));

        let mode_decl = LspInstallMode::decl(&cfg);
        for variant in LspInstallMode::ALL {
            assert!(mode_decl.contains(&format!("\"{}\"", variant.as_str())));
        }

        let code_decl = LspUnavailableCode::decl(&cfg);
        for wire in [
            "unsupported_platform",
            "disabled",
            "class_b_off",
            "lsp_off",
            "missing_runtime",
            "not_installed",
            "incompatible",
            "network_download_not_configured",
        ] {
            assert!(code_decl.contains(&format!("\"{wire}\"")));
        }

        let availability_decl = LspServerAvailability::decl(&cfg);
        assert!(availability_decl.contains("platformSupported: boolean"));
        assert!(availability_decl.contains("queryAvailable: boolean"));
        assert!(availability_decl.contains("directDownloadEnabled: boolean"));
        assert!(availability_decl.contains("installMode: LspInstallMode"));
        assert!(availability_decl.contains("unavailableCode: LspUnavailableCode | null"));

        let kind_decl = DeviceQueryKind::decl(&cfg);
        assert!(kind_decl.contains("\"calendar_busy\""));
        assert!(kind_decl.contains("\"contact_selected\""));

        let req_decl = DeviceDiscoveryRequest::decl(&cfg);
        assert!(req_decl.contains("deviceId: string"));
        assert!(req_decl.contains("botId: string"));
        assert!(req_decl.contains("conversationId: string"));

        let resp_decl = DeviceDiscoveryResponse::decl(&cfg);
        assert!(resp_decl.contains("schema: number"));
        assert!(resp_decl.contains("deviceId: string"));
        assert!(resp_decl.contains("online: boolean"));
        assert!(resp_decl.contains("supportedKinds: Array<DeviceQueryKind>"));
        assert!(resp_decl.contains("allowedKinds: Array<DeviceQueryKind>"));
        assert!(resp_decl.contains("availableKinds: Array<DeviceQueryKind>"));
        assert!(resp_decl.contains("presenceExpiresInMs: number"));
    }
}
