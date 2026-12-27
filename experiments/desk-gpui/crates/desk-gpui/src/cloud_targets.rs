use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::cli::{Args, DEFAULT_REMOTE_ATTACH_PORT};

pub const LOCAL_TARGET_ID: &str = "local";
pub const CLOUD_PROVISION_COMMAND_HINT: &str =
    "desk-gpui --remote-ssh <user@host> --remote-attach-port 4327";
pub const EMPTY_REMOTE_HOSTS_MESSAGE: &str = "등록된 원격 호스트가 없습니다. 아래 명령으로 연결해 저장하거나 cloud-hosts.json에 호스트를 등록하세요.";

fn default_attach_port() -> u16 {
    DEFAULT_REMOTE_ATTACH_PORT
}

fn non_empty_trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostProviderKind {
    Gcp,
    Aws,
    LinuxHost,
    MacosHost,
    Other(String),
}

impl HostProviderKind {
    pub fn from_str_lossy(raw: &str) -> Self {
        let trimmed = raw.trim();
        match trimmed.to_ascii_lowercase().as_str() {
            "gcp" => Self::Gcp,
            "aws" => Self::Aws,
            "linux-host" | "linux" => Self::LinuxHost,
            "macos-host" | "macos" => Self::MacosHost,
            _ => Self::Other(trimmed.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Gcp => "gcp",
            Self::Aws => "aws",
            Self::LinuxHost => "linux-host",
            Self::MacosHost => "macos-host",
            Self::Other(raw) => raw.as_str(),
        }
    }

    pub fn display_label(&self) -> &str {
        match self {
            Self::Gcp => "GCP",
            Self::Aws => "AWS",
            Self::LinuxHost => "Linux",
            Self::MacosHost => "macOS",
            Self::Other(raw) => raw.as_str(),
        }
    }
}

impl Serialize for HostProviderKind {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for HostProviderKind {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(Self::from_str_lossy(&raw))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudHostProfile {
    pub id: String,
    pub label: String,
    pub destination: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_key: Option<PathBuf>,
    #[serde(default = "default_attach_port")]
    pub attach_port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<HostProviderKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_or_project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gcp_project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_name: Option<String>,
}

impl CloudHostProfile {
    pub fn resolved_account_or_project(&self) -> Option<&str> {
        non_empty_trimmed(self.account_or_project.as_deref())
            .or_else(|| non_empty_trimmed(self.gcp_project.as_deref()))
    }

    pub fn subtitle(&self) -> String {
        let mut parts = vec![self.destination.trim().to_string()];
        if let Some(region) = non_empty_trimmed(self.region.as_deref()) {
            parts.push(region.to_string());
        } else if let Some(provider) = self
            .provider
            .as_ref()
            .and_then(|p| non_empty_trimmed(Some(p.display_label())))
        {
            parts.push(provider.to_string());
        }
        let account = self.resolved_account_or_project();
        let instance = non_empty_trimmed(self.instance_name.as_deref());
        match (account, instance) {
            (Some(project), Some(name)) => parts.push(format!("{project}/{name}")),
            (None, Some(name)) => parts.push(name.to_string()),
            (Some(project), None) => parts.push(project.to_string()),
            (None, None) => {}
        }
        parts.join(" · ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryLoadOutcome {
    Loaded(CloudHostsRegistry),
    NotFound,
    Failed { path: PathBuf, reason: String },
}

impl RegistryLoadOutcome {
    pub fn into_registry_result(self) -> Result<CloudHostsRegistry> {
        match self {
            Self::Loaded(registry) => Ok(registry),
            Self::NotFound => Ok(CloudHostsRegistry::default()),
            Self::Failed { path, reason } => Err(anyhow::anyhow!(
                "failed to load {}: {reason}",
                path.display()
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudHostsRegistry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_target: Option<String>,
    #[serde(default)]
    pub hosts: Vec<CloudHostProfile>,
}

impl CloudHostsRegistry {
    pub fn active_cloud_profile(&self) -> Option<&CloudHostProfile> {
        let target = self.active_target.as_deref()?.trim();
        if target.is_empty() || target == LOCAL_TARGET_ID {
            return None;
        }
        self.hosts.iter().find(|h| h.id == target)
    }

    #[cfg(test)]
    pub fn profile_by_id(&self, id: &str) -> Option<&CloudHostProfile> {
        self.hosts.iter().find(|h| h.id == id)
    }

    pub fn profile_for_destination(&self, destination: &str) -> Option<&CloudHostProfile> {
        let trimmed = destination.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.hosts.iter().find(|h| h.destination.trim() == trimmed)
    }

    pub fn set_active_local(&mut self) {
        self.active_target = Some(LOCAL_TARGET_ID.to_string());
    }

    pub fn set_active_cloud(&mut self, profile_id: &str) {
        self.active_target = Some(profile_id.trim().to_string());
    }

    pub fn upsert_profile(&mut self, profile: CloudHostProfile) {
        if let Some(existing) = self.hosts.iter_mut().find(|h| h.id == profile.id) {
            *existing = profile;
        } else {
            self.hosts.push(profile);
        }
    }
}

pub fn resolve_registry_path(explicit_home: Option<&Path>) -> Option<PathBuf> {
    if let Some(home) = explicit_home {
        return Some(home.join("cloud-hosts.json"));
    }
    let user_home = std::env::var_os("HOME").map(PathBuf::from)?;
    Some(user_home.join(".agentflow-desk").join("cloud-hosts.json"))
}

pub fn load_registry_checked(path: &Path) -> RegistryLoadOutcome {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return RegistryLoadOutcome::NotFound;
        }
        Err(err) => {
            return RegistryLoadOutcome::Failed {
                path: path.to_path_buf(),
                reason: err.to_string(),
            };
        }
    };
    match serde_json::from_str::<CloudHostsRegistry>(&raw) {
        Ok(registry) => RegistryLoadOutcome::Loaded(registry),
        Err(err) => RegistryLoadOutcome::Failed {
            path: path.to_path_buf(),
            reason: err.to_string(),
        },
    }
}

pub fn load_registry(path: &Path) -> Result<CloudHostsRegistry> {
    load_registry_checked(path).into_registry_result()
}

pub fn save_registry_atomic(path: &Path, registry: &CloudHostsRegistry) -> Result<()> {
    let parent = path
        .parent()
        .context("cloud-hosts.json must have a parent directory")?;
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create directory {}", parent.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
    }
    let payload =
        serde_json::to_vec_pretty(registry).context("failed to serialize cloud-hosts.json")?;
    let tmp_name = format!(
        ".cloud-hosts.{}.{}.tmp",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let tmp_path = parent.join(tmp_name);
    let write_res = (|| -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .with_context(|| format!("failed to create temp file {}", tmp_path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(&payload)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&tmp_path, path).with_context(|| {
            format!(
                "failed to atomically replace {} with {}",
                path.display(),
                tmp_path.display()
            )
        })?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

pub fn apply_saved_startup_target(args: &mut Args, registry: &CloudHostsRegistry) -> bool {
    if args.is_remote_mode()
        || args.worktree.is_some()
        || args.url.is_some()
        || args.home.is_some()
        || args.token.is_some()
        || args.token_file.is_some()
        || args.server_entry.is_some()
        || args.bench_report.is_some()
        || args.pty_marker.is_some()
    {
        return false;
    }
    let Some(profile) = registry.active_cloud_profile() else {
        return false;
    };
    let dest = profile.destination.trim();
    if dest.is_empty() {
        return false;
    }
    args.remote_ssh = Some(dest.to_string());
    args.remote_ssh_key = profile.ssh_key.clone();
    args.remote_attach_port = if profile.attach_port == 0 {
        DEFAULT_REMOTE_ATTACH_PORT
    } else {
        profile.attach_port
    };
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn unique_temp_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "afdesk-cloud-targets-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    }

    fn sample_profile() -> CloudHostProfile {
        CloudHostProfile {
            id: "gcp-seoul".to_string(),
            label: "서울 클라우드 (GCP)".to_string(),
            destination: "afdesk@100.88.12.34".to_string(),
            ssh_key: Some(PathBuf::from("/tmp/id_ed25519_attach")),
            attach_port: 4327,
            provider: Some(HostProviderKind::Gcp),
            region: Some("asia-northeast3-a".to_string()),
            account_or_project: None,
            gcp_project: Some("example-gcp-project".to_string()),
            instance_name: Some("afdesk-vm".to_string()),
        }
    }

    #[test]
    fn registry_round_trip_and_target_switching() {
        let dir = unique_temp_dir("roundtrip");
        let path = dir.join("cloud-hosts.json");
        let mut reg = CloudHostsRegistry::default();
        assert!(reg.active_cloud_profile().is_none());

        let profile = sample_profile();
        assert_eq!(
            profile.subtitle(),
            "afdesk@100.88.12.34 · asia-northeast3-a · example-gcp-project/afdesk-vm"
        );
        reg.upsert_profile(profile);
        reg.set_active_cloud("gcp-seoul");
        save_registry_atomic(&path, &reg).expect("save registry");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let loaded = load_registry(&path).expect("load registry");
        assert_eq!(loaded.hosts.len(), 1);
        assert_eq!(
            loaded.active_cloud_profile().map(|p| p.id.as_str()),
            Some("gcp-seoul")
        );
        assert!(loaded.profile_by_id("gcp-seoul").is_some());
        assert!(
            loaded
                .profile_for_destination("afdesk@100.88.12.34")
                .is_some()
        );

        let mut switched = loaded;
        switched.set_active_local();
        save_registry_atomic(&path, &switched).expect("save local");
        let reloaded = load_registry(&path).expect("reload registry");
        assert!(reloaded.active_cloud_profile().is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_gcp_json_deserializes_with_backward_compatibility() {
        let raw = r#"{
            "activeTarget": "gcp-seoul",
            "hosts": [{
                "id": "gcp-seoul",
                "label": "서울 클라우드 (GCP)",
                "destination": "afdesk@100.88.12.34",
                "sshKey": "/tmp/id_ed25519_attach",
                "attachPort": 4327,
                "provider": "gcp",
                "region": "asia-northeast3-a",
                "gcpProject": "legacy-project",
                "instanceName": "afdesk-vm"
            }]
        }"#;
        let reg: CloudHostsRegistry = serde_json::from_str(raw).expect("parse legacy gcp");
        let host = reg.profile_by_id("gcp-seoul").expect("gcp profile");
        assert_eq!(host.provider, Some(HostProviderKind::Gcp));
        assert_eq!(host.resolved_account_or_project(), Some("legacy-project"));
        assert_eq!(host.instance_name.as_deref(), Some("afdesk-vm"));
        assert_eq!(
            host.subtitle(),
            "afdesk@100.88.12.34 · asia-northeast3-a · legacy-project/afdesk-vm"
        );

        let serialized: serde_json::Value = serde_json::to_value(&reg).expect("serialize legacy");
        let host_json = &serialized["hosts"][0];
        assert_eq!(host_json["provider"], "gcp");
        assert_eq!(host_json["gcpProject"], "legacy-project");
        assert_eq!(host_json["instanceName"], "afdesk-vm");
        assert!(host_json.get("accountOrProject").is_none());
    }

    #[test]
    fn provider_agnostic_profiles_round_trip_and_subtitle() {
        let raw = r#"{
            "activeTarget": "home-linux",
            "hosts": [
                {
                    "id": "aws-seoul",
                    "label": "AWS 서울",
                    "destination": "afdesk@100.64.1.10",
                    "provider": "aws",
                    "region": "ap-northeast-2",
                    "accountOrProject": "123456789012"
                },
                {
                    "id": "home-linux",
                    "label": "집 리눅스 미니서버",
                    "destination": "namdoo@100.64.1.20",
                    "provider": "linux-host"
                },
                {
                    "id": "home-mac-mini",
                    "label": "Mac Mini",
                    "destination": "namdoo@100.64.1.30",
                    "provider": "macos-host"
                },
                {
                    "id": "custom-bsd",
                    "label": "홈랩 BSD",
                    "destination": "ops@100.64.1.40",
                    "provider": "Homelab-BSD"
                },
                {
                    "id": "short-linux",
                    "label": "간단 리눅스",
                    "destination": "ops@100.64.1.50",
                    "provider": "linux"
                },
                {
                    "id": "blank-provider",
                    "label": "빈 공급자",
                    "destination": "ops@100.64.1.60",
                    "provider": "   "
                }
            ]
        }"#;
        let reg: CloudHostsRegistry = serde_json::from_str(raw).expect("parse generic hosts");

        let aws = reg.profile_by_id("aws-seoul").expect("aws");
        assert_eq!(aws.provider, Some(HostProviderKind::Aws));
        assert_eq!(
            aws.subtitle(),
            "afdesk@100.64.1.10 · ap-northeast-2 · 123456789012"
        );

        let linux = reg.profile_by_id("home-linux").expect("linux");
        assert_eq!(linux.provider, Some(HostProviderKind::LinuxHost));
        assert_eq!(linux.subtitle(), "namdoo@100.64.1.20 · Linux");

        let macos = reg.profile_by_id("home-mac-mini").expect("macos");
        assert_eq!(macos.provider, Some(HostProviderKind::MacosHost));
        assert_eq!(macos.subtitle(), "namdoo@100.64.1.30 · macOS");

        let custom = reg.profile_by_id("custom-bsd").expect("custom");
        assert_eq!(
            custom.provider,
            Some(HostProviderKind::Other("Homelab-BSD".to_string()))
        );
        assert_eq!(custom.subtitle(), "ops@100.64.1.40 · Homelab-BSD");

        let short_linux = reg.profile_by_id("short-linux").expect("short-linux");
        assert_eq!(short_linux.provider, Some(HostProviderKind::LinuxHost));

        let blank = reg.profile_by_id("blank-provider").expect("blank");
        assert_eq!(blank.subtitle(), "ops@100.64.1.60");

        let serialized: serde_json::Value = serde_json::to_value(&reg).expect("serialize generic");
        assert_eq!(serialized["hosts"][0]["provider"], "aws");
        assert_eq!(serialized["hosts"][0]["accountOrProject"], "123456789012");
        assert!(serialized["hosts"][0].get("gcpProject").is_none());
        assert!(serialized["hosts"][0].get("instanceName").is_none());
        assert_eq!(serialized["hosts"][1]["provider"], "linux-host");
        assert!(serialized["hosts"][1].get("gcpProject").is_none());
        assert!(serialized["hosts"][1].get("instanceName").is_none());
        assert_eq!(serialized["hosts"][2]["provider"], "macos-host");
        assert_eq!(serialized["hosts"][3]["provider"], "Homelab-BSD");
        assert_eq!(serialized["hosts"][4]["provider"], "linux-host");

        let round_tripped: CloudHostsRegistry =
            serde_json::from_value(serialized).expect("re-parse generic");
        assert_eq!(round_tripped.hosts[0], *aws);
        assert_eq!(round_tripped.hosts[1], *linux);
        assert_eq!(round_tripped.hosts[2], *macos);
        assert_eq!(round_tripped.hosts[3], *custom);
        assert_eq!(round_tripped.hosts[4], *short_linux);
        assert_eq!(round_tripped.hosts[5], *blank);

        assert!(!CLOUD_PROVISION_COMMAND_HINT.contains("ai-bot-trading-test"));
        assert!(!EMPTY_REMOTE_HOSTS_MESSAGE.contains("GCP"));
    }

    #[test]
    fn load_registry_fails_closed_on_corrupt_or_unreadable_file() {
        let dir = unique_temp_dir("fail-closed");
        fs::create_dir_all(&dir).expect("mkdir");

        let missing = dir.join("missing.json");
        assert_eq!(
            load_registry_checked(&missing),
            RegistryLoadOutcome::NotFound
        );
        assert_eq!(
            load_registry(&missing).expect("missing defaults to local"),
            CloudHostsRegistry::default()
        );

        let corrupt = dir.join("corrupt.json");
        fs::write(&corrupt, "{ invalid json").expect("write corrupt");
        assert!(matches!(
            load_registry_checked(&corrupt),
            RegistryLoadOutcome::Failed { ref path, .. } if path == &corrupt
        ));
        assert!(load_registry(&corrupt).is_err());

        let empty = dir.join("empty.json");
        fs::write(&empty, "").expect("write empty");
        assert!(matches!(
            load_registry_checked(&empty),
            RegistryLoadOutcome::Failed { ref path, .. } if path == &empty
        ));
        assert!(load_registry(&empty).is_err());

        let subdir = dir.join("dir-instead-of-file");
        fs::create_dir_all(&subdir).expect("mkdir subdir");
        assert!(matches!(
            load_registry_checked(&subdir),
            RegistryLoadOutcome::Failed { ref path, .. } if path == &subdir
        ));
        assert!(load_registry(&subdir).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_target_applies_only_to_plain_launch() {
        let mut reg = CloudHostsRegistry::default();
        reg.upsert_profile(sample_profile());
        reg.set_active_cloud("gcp-seoul");

        let mut plain = Args::try_parse_from(["desk-gpui"]).expect("parse plain");
        assert!(apply_saved_startup_target(&mut plain, &reg));
        assert_eq!(plain.remote_ssh.as_deref(), Some("afdesk@100.88.12.34"));
        assert_eq!(plain.remote_attach_port, 4327);

        let mut isolated =
            Args::try_parse_from(["desk-gpui", "--data-dir", "/tmp/isolated"]).expect("parse");
        assert!(!apply_saved_startup_target(&mut isolated, &reg));
        assert!(isolated.remote_ssh.is_none());
    }
}
