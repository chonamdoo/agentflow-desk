use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::cli::{Args, DEFAULT_REMOTE_ATTACH_PORT};

pub const LOCAL_TARGET_ID: &str = "local";
pub const CLOUD_PROVISION_COMMAND_HINT: &str =
    "deploy/vm/gcp/cloud-host.sh up --project ai-bot-trading-test";

fn default_attach_port() -> u16 {
    DEFAULT_REMOTE_ATTACH_PORT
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
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gcp_project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_name: Option<String>,
}

impl CloudHostProfile {
    pub fn subtitle(&self) -> String {
        let mut parts = vec![self.destination.clone()];
        if let Some(region) = self
            .region
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(region.to_string());
        } else if let Some(provider) = self
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(provider.to_string());
        }
        if let Some(instance) = self
            .instance_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(project) = self
                .gcp_project
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                parts.push(format!("{project}/{instance}"));
            } else {
                parts.push(instance.to_string());
            }
        }
        parts.join(" · ")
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

pub fn load_registry(path: &Path) -> CloudHostsRegistry {
    let Ok(raw) = fs::read_to_string(path) else {
        return CloudHostsRegistry::default();
    };
    serde_json::from_str::<CloudHostsRegistry>(&raw).unwrap_or_default()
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

    fn sample_profile() -> CloudHostProfile {
        CloudHostProfile {
            id: "gcp-seoul".to_string(),
            label: "서울 클라우드 (GCP)".to_string(),
            destination: "afdesk@100.88.12.34".to_string(),
            ssh_key: Some(PathBuf::from("/tmp/id_ed25519_attach")),
            attach_port: 4327,
            provider: Some("gcp".to_string()),
            region: Some("asia-northeast3-a".to_string()),
            gcp_project: Some("ai-bot-trading-test".to_string()),
            instance_name: Some("afdesk-vm".to_string()),
        }
    }

    #[test]
    fn registry_round_trip_and_target_switching() {
        let dir = std::env::temp_dir().join(format!(
            "afdesk-cloud-targets-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let path = dir.join("cloud-hosts.json");
        let mut reg = CloudHostsRegistry::default();
        assert!(reg.active_cloud_profile().is_none());

        let profile = sample_profile();
        assert_eq!(
            profile.subtitle(),
            "afdesk@100.88.12.34 · asia-northeast3-a · ai-bot-trading-test/afdesk-vm"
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

        let loaded = load_registry(&path);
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
        let reloaded = load_registry(&path);
        assert!(reloaded.active_cloud_profile().is_none());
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
