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
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::*;

    #[test]
    fn feature_setting_source_roundtrip_and_rejects_unknown() {
        let expected = [
            (FeatureSettingSource::Default, "default"),
            (FeatureSettingSource::Settings, "settings"),
            (FeatureSettingSource::Environment, "environment"),
        ];
        assert_eq!(FeatureSettingSource::ALL.len(), expected.len());
        for (variant, wire) in expected {
            assert_eq!(variant.as_str(), wire);
            let encoded = serde_json::to_string(&variant).expect("encode source");
            assert_eq!(encoded, format!("\"{wire}\""));
            let decoded: FeatureSettingSource =
                serde_json::from_str(&encoded).expect("decode source");
            assert_eq!(decoded, variant);
        }
        for invalid in ["\"env\"", "\"cli\"", "\"DEFAULT\"", "\"\""] {
            assert!(
                serde_json::from_str::<FeatureSettingSource>(invalid).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn feature_setting_reason_roundtrip_and_rejects_unknown() {
        let expected = [
            (FeatureSettingReason::Disabled, "disabled"),
            (FeatureSettingReason::ClassBOff, "class_b_off"),
            (FeatureSettingReason::LspOff, "lsp_off"),
            (FeatureSettingReason::MissingRuntime, "missing_runtime"),
            (
                FeatureSettingReason::UnsupportedPlatform,
                "unsupported_platform",
            ),
            (
                FeatureSettingReason::ReleasePrerequisiteUnmet,
                "release_prerequisite_unmet",
            ),
        ];
        assert_eq!(FeatureSettingReason::ALL.len(), expected.len());
        for (variant, wire) in expected {
            let encoded = serde_json::to_string(&variant).expect("encode reason");
            assert_eq!(encoded, format!("\"{wire}\""));
            let decoded: FeatureSettingReason =
                serde_json::from_str(&encoded).expect("decode reason");
            assert_eq!(decoded, variant);
        }
        for invalid in [
            "\"not_built\"",
            "\"missing_dependency\"",
            "\"unknown\"",
            "\"\"",
        ] {
            assert!(
                serde_json::from_str::<FeatureSettingReason>(invalid).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn feature_status_response_roundtrip_matches_contract_wire_shape() {
        let payload = FeatureStatusResponse {
            schema: FEATURE_STATUS_SCHEMA,
            lsp_direct_download: FeatureSettingStatus {
                requested: false,
                effective: false,
                source: FeatureSettingSource::Default,
                reason: Some(FeatureSettingReason::Disabled),
            },
            claude_force_live_preflight: FeatureSettingStatus {
                requested: false,
                effective: false,
                source: FeatureSettingSource::Default,
                reason: None,
            },
            claude_subscription_verification_required: true,
        };
        let wire = json!({
            "schema": 1,
            "lspDirectDownload": {
                "requested": false,
                "effective": false,
                "source": "default",
                "reason": "disabled"
            },
            "claudeForceLivePreflight": {
                "requested": false,
                "effective": false,
                "source": "default",
                "reason": null
            },
            "claudeSubscriptionVerificationRequired": true
        });
        assert_eq!(
            serde_json::to_value(&payload).expect("encode feature status"),
            wire
        );
        let decoded: FeatureStatusResponse =
            serde_json::from_value(wire).expect("decode feature status");
        assert_eq!(decoded, payload);

        let unknown_reason = json!({
            "schema": 1,
            "lspDirectDownload": {
                "requested": false,
                "effective": false,
                "source": "default",
                "reason": "invented_reason"
            },
            "claudeForceLivePreflight": {
                "requested": false,
                "effective": false,
                "source": "default",
                "reason": null
            },
            "claudeSubscriptionVerificationRequired": true
        });
        assert!(serde_json::from_value::<FeatureStatusResponse>(unknown_reason).is_err());

        let unknown_source = json!({
            "schema": 1,
            "lspDirectDownload": {
                "requested": false,
                "effective": false,
                "source": "override",
                "reason": null
            },
            "claudeForceLivePreflight": {
                "requested": false,
                "effective": false,
                "source": "default",
                "reason": null
            },
            "claudeSubscriptionVerificationRequired": true
        });
        assert!(serde_json::from_value::<FeatureStatusResponse>(unknown_source).is_err());
    }

    #[test]
    fn lsp_install_mode_and_unavailable_code_roundtrip_and_reject_unknown() {
        let modes = [
            (LspInstallMode::Direct, "direct"),
            (LspInstallMode::Manual, "manual"),
            (LspInstallMode::Unsupported, "unsupported"),
            (LspInstallMode::Disabled, "disabled"),
        ];
        assert_eq!(LspInstallMode::ALL.len(), modes.len());
        for (variant, wire) in modes {
            assert_eq!(variant.as_str(), wire);
            let encoded = serde_json::to_string(&variant).expect("encode mode");
            assert_eq!(encoded, format!("\"{wire}\""));
            let decoded: LspInstallMode = serde_json::from_str(&encoded).expect("decode mode");
            assert_eq!(decoded, variant);
        }
        for invalid in ["\"auto\"", "\"offline\"", "\"DIRECT\"", "\"\""] {
            assert!(
                serde_json::from_str::<LspInstallMode>(invalid).is_err(),
                "{invalid}"
            );
        }

        let codes = [
            (
                LspUnavailableCode::UnsupportedPlatform,
                "unsupported_platform",
            ),
            (LspUnavailableCode::Disabled, "disabled"),
            (LspUnavailableCode::ClassBOff, "class_b_off"),
            (LspUnavailableCode::LspOff, "lsp_off"),
            (LspUnavailableCode::MissingRuntime, "missing_runtime"),
            (LspUnavailableCode::NotInstalled, "not_installed"),
            (LspUnavailableCode::Incompatible, "incompatible"),
            (
                LspUnavailableCode::NetworkDownloadNotConfigured,
                "network_download_not_configured",
            ),
        ];
        assert_eq!(LspUnavailableCode::ALL.len(), codes.len());
        for (variant, wire) in codes {
            let encoded = serde_json::to_string(&variant).expect("encode code");
            assert_eq!(encoded, format!("\"{wire}\""));
            let decoded: LspUnavailableCode = serde_json::from_str(&encoded).expect("decode code");
            assert_eq!(decoded, variant);
        }
        for invalid in [
            "\"not_built\"",
            "\"release_prerequisite_unmet\"",
            "\"unknown\"",
            "\"\"",
        ] {
            assert!(
                serde_json::from_str::<LspUnavailableCode>(invalid).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn lsp_server_availability_roundtrip_matches_contract_wire_shape() {
        let blocked = LspServerAvailability {
            platform_supported: true,
            query_available: false,
            direct_download_enabled: false,
            install_mode: LspInstallMode::Manual,
            unavailable_code: Some(LspUnavailableCode::NetworkDownloadNotConfigured),
        };
        let blocked_wire = json!({
            "platformSupported": true,
            "queryAvailable": false,
            "directDownloadEnabled": false,
            "installMode": "manual",
            "unavailableCode": "network_download_not_configured"
        });
        assert_eq!(
            serde_json::to_value(&blocked).expect("encode blocked"),
            blocked_wire
        );
        assert_eq!(
            serde_json::from_value::<LspServerAvailability>(blocked_wire).expect("decode blocked"),
            blocked
        );

        let ready = LspServerAvailability {
            platform_supported: true,
            query_available: true,
            direct_download_enabled: true,
            install_mode: LspInstallMode::Direct,
            unavailable_code: None,
        };
        let ready_wire = json!({
            "platformSupported": true,
            "queryAvailable": true,
            "directDownloadEnabled": true,
            "installMode": "direct",
            "unavailableCode": null
        });
        assert_eq!(
            serde_json::to_value(&ready).expect("encode ready"),
            ready_wire
        );
        assert_eq!(
            serde_json::from_value::<LspServerAvailability>(ready_wire).expect("decode ready"),
            ready
        );

        let unknown_code = json!({
            "platformSupported": true,
            "queryAvailable": false,
            "directDownloadEnabled": false,
            "installMode": "manual",
            "unavailableCode": "unexpected_code"
        });
        assert!(serde_json::from_value::<LspServerAvailability>(unknown_code).is_err());

        let snake_case_keys = json!({
            "platform_supported": true,
            "query_available": true,
            "direct_download_enabled": false,
            "install_mode": "manual",
            "unavailable_code": null
        });
        assert!(serde_json::from_value::<LspServerAvailability>(snake_case_keys).is_err());
    }

    #[test]
    fn device_query_kind_roundtrip_ordering_and_rejects_unknown() {
        let expected = [
            (DeviceQueryKind::CalendarBusy, "calendar_busy"),
            (DeviceQueryKind::ContactSelected, "contact_selected"),
        ];
        assert_eq!(DeviceQueryKind::ALL.len(), expected.len());
        let mut set = BTreeSet::new();
        for (variant, wire) in expected {
            set.insert(variant);
            assert_eq!(variant.as_str(), wire);
            let encoded = serde_json::to_string(&variant).expect("encode kind");
            assert_eq!(encoded, format!("\"{wire}\""));
            let decoded: DeviceQueryKind = serde_json::from_str(&encoded).expect("decode kind");
            assert_eq!(decoded, variant);
        }
        assert_eq!(set.len(), 2);
        for invalid in ["\"calendar\"", "\"contacts\"", "\"calendarBusy\"", "\"\""] {
            assert!(
                serde_json::from_str::<DeviceQueryKind>(invalid).is_err(),
                "{invalid}"
            );
        }
    }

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

    #[test]
    fn device_discovery_response_roundtrip_online_and_offline_wire_shapes() {
        let online = DeviceDiscoveryResponse {
            schema: DEVICE_DISCOVERY_SCHEMA,
            device_id: "paired-device-id".to_string(),
            online: true,
            supported_kinds: vec![
                DeviceQueryKind::CalendarBusy,
                DeviceQueryKind::ContactSelected,
            ],
            allowed_kinds: vec![DeviceQueryKind::CalendarBusy],
            available_kinds: vec![DeviceQueryKind::CalendarBusy],
            presence_expires_in_ms: 42_000,
        };
        let online_wire = json!({
            "schema": 1,
            "deviceId": "paired-device-id",
            "online": true,
            "supportedKinds": ["calendar_busy", "contact_selected"],
            "allowedKinds": ["calendar_busy"],
            "availableKinds": ["calendar_busy"],
            "presenceExpiresInMs": 42000
        });
        assert_eq!(
            serde_json::to_value(&online).expect("encode online"),
            online_wire
        );
        assert_eq!(
            serde_json::from_value::<DeviceDiscoveryResponse>(online_wire).expect("decode online"),
            online
        );

        let offline = DeviceDiscoveryResponse {
            schema: DEVICE_DISCOVERY_SCHEMA,
            device_id: "paired-device-id".to_string(),
            online: false,
            supported_kinds: vec![],
            allowed_kinds: vec![DeviceQueryKind::CalendarBusy],
            available_kinds: vec![],
            presence_expires_in_ms: 0,
        };
        let offline_wire = json!({
            "schema": 1,
            "deviceId": "paired-device-id",
            "online": false,
            "supportedKinds": [],
            "allowedKinds": ["calendar_busy"],
            "availableKinds": [],
            "presenceExpiresInMs": 0
        });
        assert_eq!(
            serde_json::to_value(&offline).expect("encode offline"),
            offline_wire
        );
        assert_eq!(
            serde_json::from_value::<DeviceDiscoveryResponse>(offline_wire)
                .expect("decode offline"),
            offline
        );

        let unknown_kind = json!({
            "schema": 1,
            "deviceId": "paired-device-id",
            "online": true,
            "supportedKinds": ["calendar_busy", "location_live"],
            "allowedKinds": ["calendar_busy"],
            "availableKinds": ["calendar_busy"],
            "presenceExpiresInMs": 42000
        });
        assert!(serde_json::from_value::<DeviceDiscoveryResponse>(unknown_kind).is_err());

        let wrong_type = json!({
            "schema": 1,
            "deviceId": "paired-device-id",
            "online": "true",
            "supportedKinds": [],
            "allowedKinds": [],
            "availableKinds": [],
            "presenceExpiresInMs": "0"
        });
        assert!(serde_json::from_value::<DeviceDiscoveryResponse>(wrong_type).is_err());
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
