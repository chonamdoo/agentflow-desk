pub use af_policy::{HostMode, ParseHostModeError};
use serde::{Deserialize, Serialize};

pub const EXIT_UNKNOWN_MIGRATIONS: u8 = 78;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HostStatusResponse {
    pub mode: HostMode,
    #[serde(default)]
    pub headless_host: bool,
    #[serde(default)]
    pub can_resume: bool,
    #[serde(default)]
    pub instance_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HostResumeResponse {
    #[cfg_attr(feature = "ts-gen", ts(type = "true"))]
    pub ok: bool,
    #[cfg_attr(feature = "ts-gen", ts(type = "\"normal\""))]
    pub mode: HostMode,
    #[serde(default)]
    #[cfg_attr(feature = "ts-gen", ts(type = "true"))]
    pub restarting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HostModeChangedPayload {
    pub mode: HostMode,
    pub instance_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn host_mode_roundtrips_kebab_case() {
        for (variant, wire) in [
            (HostMode::Normal, "normal"),
            (HostMode::BootHold, "boot-hold"),
            (HostMode::Quarantine, "quarantine"),
            (HostMode::Adopting, "adopting"),
        ] {
            assert_eq!(variant.as_str(), wire);
            assert_eq!(HostMode::from_str(wire), Ok(variant));
            let json = serde_json::to_string(&variant).expect("serialize host mode");
            assert_eq!(json, format!("\"{wire}\""));
            let parsed: HostMode = serde_json::from_str(&json).expect("deserialize host mode");
            assert_eq!(parsed, variant);
        }
        assert!(HostMode::from_str("unknown").is_err());
    }

    #[test]
    fn host_status_omits_none_reason_on_wire() {
        let status = HostStatusResponse {
            mode: HostMode::BootHold,
            headless_host: true,
            can_resume: true,
            instance_id: "inst-1".to_string(),
            reason: None,
        };
        let value = serde_json::to_value(&status).expect("serialize status");
        assert_eq!(
            value,
            serde_json::json!({
                "mode": "boot-hold",
                "headlessHost": true,
                "canResume": true,
                "instanceId": "inst-1",
            })
        );
        let decoded: HostStatusResponse =
            serde_json::from_value(value).expect("deserialize status");
        assert_eq!(decoded, status);
    }
}
