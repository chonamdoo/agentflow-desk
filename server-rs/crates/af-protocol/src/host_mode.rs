pub use af_policy::{HostMode, ParseHostModeError};
use serde::{Deserialize, Serialize};

pub const EXIT_UNKNOWN_MIGRATIONS: u8 = 78;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum HostPressureKind {
    Cpu,
    Memory,
    Disk,
}

impl HostPressureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Disk => "disk",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum HostServerSource {
    Project,
    Agent,
    Host,
}

impl HostServerSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Agent => "agent",
            Self::Host => "host",
        }
    }

    pub const fn sort_rank(self) -> u8 {
        match self {
            Self::Project => 0,
            Self::Agent => 1,
            Self::Host => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HostResourcesSnapshot {
    pub host_name: Option<String>,
    pub cpu_cores: u32,
    pub load_avg_1m: Option<f64>,
    pub cpu_busy_ratio: Option<f64>,
    pub overloaded: bool,
    pub pressure_kind: Option<HostPressureKind>,
    #[cfg_attr(feature = "ts-gen", ts(type = "number | null"))]
    pub memory_total_bytes: Option<u64>,
    #[cfg_attr(feature = "ts-gen", ts(type = "number | null"))]
    pub memory_used_bytes: Option<u64>,
    #[cfg_attr(feature = "ts-gen", ts(type = "number | null"))]
    pub disk_total_bytes: Option<u64>,
    #[cfg_attr(feature = "ts-gen", ts(type = "number | null"))]
    pub disk_free_bytes: Option<u64>,
    pub disk_low: bool,
    pub waiting_tasks_count: u32,
    pub sampled_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HostLocalServer {
    pub port: u16,
    pub host: String,
    pub url: String,
    pub label: String,
    pub source: HostServerSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-gen", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct HostResourcesChangedPayload {
    pub host_resources: HostResourcesSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub servers: Option<Vec<HostLocalServer>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub host_resources: Option<HostResourcesSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-gen", ts(optional))]
    pub servers: Option<Vec<HostLocalServer>>,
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
            host_resources: None,
            servers: None,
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

    #[test]
    fn host_resources_and_servers_roundtrip_camel_case() {
        let snapshot = HostResourcesSnapshot {
            host_name: Some("TestHost".to_string()),
            cpu_cores: 12,
            load_avg_1m: Some(22.6),
            cpu_busy_ratio: Some(0.94),
            overloaded: true,
            pressure_kind: Some(HostPressureKind::Cpu),
            memory_total_bytes: Some(34_359_738_368),
            memory_used_bytes: Some(19_541_101_445),
            disk_total_bytes: Some(994_662_584_320),
            disk_free_bytes: Some(212_400_000_000),
            disk_low: false,
            waiting_tasks_count: 2,
            sampled_at: "2026-12-26T14:52:00+09:00".to_string(),
        };
        let servers = vec![
            HostLocalServer {
                port: 5173,
                host: "localhost".to_string(),
                url: "http://localhost:5173".to_string(),
                label: "workout".to_string(),
                source: HostServerSource::Project,
                project_id: Some("prj_workout".to_string()),
            },
            HostLocalServer {
                port: 4226,
                host: "localhost".to_string(),
                url: "http://localhost:4226".to_string(),
                label: "sccache".to_string(),
                source: HostServerSource::Agent,
                project_id: None,
            },
        ];
        let status = HostStatusResponse {
            mode: HostMode::Normal,
            headless_host: false,
            can_resume: false,
            instance_id: "inst-2".to_string(),
            reason: None,
            host_resources: Some(snapshot.clone()),
            servers: Some(servers.clone()),
        };
        let value = serde_json::to_value(&status).expect("serialize full status");
        assert_eq!(value["hostResources"]["pressureKind"], "cpu");
        assert_eq!(value["hostResources"]["waitingTasksCount"], 2);
        assert_eq!(value["hostResources"]["cpuBusyRatio"], 0.94);
        assert_eq!(value["servers"][0]["source"], "project");
        assert_eq!(value["servers"][0]["projectId"], "prj_workout");
        assert!(value["servers"][1].get("projectId").is_none());
        let decoded: HostStatusResponse =
            serde_json::from_value(value).expect("deserialize full status");
        assert_eq!(decoded, status);

        let event = HostResourcesChangedPayload {
            host_resources: snapshot.clone(),
            servers: Some(servers),
        };
        let event_val = serde_json::to_value(&event).expect("serialize event payload");
        assert!(event_val["servers"].is_array());
        let event_decoded: HostResourcesChangedPayload =
            serde_json::from_value(event_val).expect("deserialize event payload");
        assert_eq!(event_decoded, event);

        let event_without_servers = HostResourcesChangedPayload {
            host_resources: snapshot,
            servers: None,
        };
        let omitted_val =
            serde_json::to_value(&event_without_servers).expect("serialize event without servers");
        assert!(omitted_val.get("servers").is_none());
        let omitted_decoded: HostResourcesChangedPayload =
            serde_json::from_value(omitted_val).expect("deserialize event without servers");
        assert_eq!(omitted_decoded, event_without_servers);
    }

    #[test]
    fn host_pressure_and_server_source_serialize_lowercase() {
        for (kind, wire) in [
            (HostPressureKind::Cpu, "cpu"),
            (HostPressureKind::Memory, "memory"),
            (HostPressureKind::Disk, "disk"),
        ] {
            assert_eq!(kind.as_str(), wire);
            assert_eq!(serde_json::to_string(&kind).unwrap(), format!("\"{wire}\""));
        }
        for (source, wire, rank) in [
            (HostServerSource::Project, "project", 0),
            (HostServerSource::Agent, "agent", 1),
            (HostServerSource::Host, "host", 2),
        ] {
            assert_eq!(source.as_str(), wire);
            assert_eq!(source.sort_rank(), rank);
            assert_eq!(
                serde_json::to_string(&source).unwrap(),
                format!("\"{wire}\"")
            );
        }
    }
}
