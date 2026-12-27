use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::cli::{Args, DEFAULT_REMOTE_ATTACH_PORT};

pub const LOCAL_TARGET_ID: &str = "local";
pub const CLOUD_PROVISION_COMMAND_HINT: &str =
    "desk-gpui --remote-ssh user@host --remote-attach-port 4327";
pub const EMPTY_REMOTE_HOSTS_MESSAGE: &str = "등록된 원격 호스트가 없습니다. 아래 명령으로 연결해 저장하거나 cloud-hosts.json에 호스트를 등록하세요.";

fn default_attach_port() -> u16 {
    DEFAULT_REMOTE_ATTACH_PORT
}

fn non_empty_trimmed(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn push_unique_segment(parts: &mut Vec<String>, candidate: Option<&str>) {
    let Some(trimmed) = non_empty_trimmed(candidate) else {
        return;
    };
    if !parts
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(trimmed))
    {
        parts.push(trimmed.to_string());
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_port: Option<u16>,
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

pub const DEFAULT_SSH_PORT: u16 = 22;

pub fn normalized_ssh_port(port: Option<u16>) -> u16 {
    port.filter(|port| *port > 0).unwrap_or(DEFAULT_SSH_PORT)
}

impl CloudHostProfile {
    pub fn is_host(&self, destination: &str, ssh_port: Option<u16>) -> bool {
        self.destination.trim() == destination.trim()
            && normalized_ssh_port(self.ssh_port) == normalized_ssh_port(ssh_port)
    }

    pub fn resolved_account_or_project(&self) -> Option<&str> {
        non_empty_trimmed(self.account_or_project.as_deref())
            .or_else(|| non_empty_trimmed(self.gcp_project.as_deref()))
    }

    pub fn subtitle(&self) -> String {
        let mut parts = Vec::new();
        push_unique_segment(&mut parts, Some(self.destination.as_str()));
        if let Some(region) = non_empty_trimmed(self.region.as_deref()) {
            push_unique_segment(&mut parts, Some(region));
        } else if let Some(provider) = self.provider.as_ref().map(HostProviderKind::display_label) {
            push_unique_segment(&mut parts, Some(provider));
        }
        let account = self.resolved_account_or_project();
        let instance = non_empty_trimmed(self.instance_name.as_deref());
        match (account, instance) {
            (Some(project), Some(name)) => {
                let combined = format!("{project}/{name}");
                push_unique_segment(&mut parts, Some(&combined));
            }
            (None, Some(name)) => push_unique_segment(&mut parts, Some(name)),
            (Some(project), None) => push_unique_segment(&mut parts, Some(project)),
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
    #[cfg(test)]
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
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub subscription_terms_acknowledged_hosts: std::collections::BTreeSet<String>,
}

impl CloudHostsRegistry {
    pub fn validate(&self) -> Result<()> {
        let mut seen_ids = std::collections::HashSet::new();
        for host in &self.hosts {
            let id = host.id.trim();
            if id.is_empty() {
                anyhow::bail!("host profile id must not be empty");
            }
            if !seen_ids.insert(id) {
                anyhow::bail!("duplicate host profile id '{id}'");
            }
        }
        self.validate_active_target()
    }

    pub fn validate_active_target(&self) -> Result<()> {
        let Some(target) = non_empty_trimmed(self.active_target.as_deref()) else {
            return Ok(());
        };
        if target == LOCAL_TARGET_ID {
            return Ok(());
        }
        let Some(profile) = self.hosts.iter().find(|h| h.id.trim() == target) else {
            anyhow::bail!("activeTarget '{target}' not found in hosts");
        };
        if profile.destination.trim().is_empty() {
            anyhow::bail!("activeTarget '{target}' has an empty destination");
        }
        Ok(())
    }

    pub fn active_cloud_profile(&self) -> Option<&CloudHostProfile> {
        let target = self.active_target.as_deref()?.trim();
        if target.is_empty() || target == LOCAL_TARGET_ID {
            return None;
        }
        self.hosts.iter().find(|h| h.id.trim() == target)
    }

    #[cfg(test)]
    pub fn profile_by_id(&self, id: &str) -> Option<&CloudHostProfile> {
        let target = id.trim();
        self.hosts.iter().find(|h| h.id.trim() == target)
    }

    pub fn profile_for_host(
        &self,
        destination: &str,
        ssh_port: Option<u16>,
    ) -> Option<&CloudHostProfile> {
        if destination.trim().is_empty() {
            return None;
        }
        self.active_cloud_profile()
            .into_iter()
            .chain(&self.hosts)
            .find(|host| host.is_host(destination, ssh_port))
    }

    pub fn unused_host_id(&self, seed: &str) -> String {
        let mut base = slugify_host_id(seed);
        if base.eq_ignore_ascii_case(LOCAL_TARGET_ID) {
            base = format!("{base}-2");
        }
        let mut candidate = base.clone();
        let mut suffix = 2u32;
        while candidate.eq_ignore_ascii_case(LOCAL_TARGET_ID)
            || self
                .hosts
                .iter()
                .any(|existing| existing.id.trim().eq_ignore_ascii_case(&candidate))
        {
            candidate = format!("{base}-{suffix}");
            suffix = suffix.saturating_add(1);
        }
        candidate
    }

    pub fn set_active_local(&mut self) {
        self.active_target = Some(LOCAL_TARGET_ID.to_string());
    }

    pub fn set_active_cloud(&mut self, profile_id: &str) {
        self.active_target = Some(profile_id.trim().to_string());
    }

    pub fn upsert_profile(&mut self, profile: CloudHostProfile) {
        let target = profile.id.trim();
        if let Some(existing) = self.hosts.iter_mut().find(|h| h.id.trim() == target) {
            if !existing.is_host(&profile.destination, profile.ssh_port) {
                self.subscription_terms_acknowledged_hosts.remove(target);
            }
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
            match fs::symlink_metadata(path) {
                Ok(_) => {
                    return RegistryLoadOutcome::Failed {
                        path: path.to_path_buf(),
                        reason: "broken symbolic link".to_string(),
                    };
                }
                Err(meta_err) if meta_err.kind() == std::io::ErrorKind::NotFound => {
                    return RegistryLoadOutcome::NotFound;
                }
                Err(meta_err) => {
                    return RegistryLoadOutcome::Failed {
                        path: path.to_path_buf(),
                        reason: meta_err.to_string(),
                    };
                }
            }
        }
        Err(err) => {
            return RegistryLoadOutcome::Failed {
                path: path.to_path_buf(),
                reason: err.to_string(),
            };
        }
    };
    let registry = match serde_json::from_str::<CloudHostsRegistry>(&raw) {
        Ok(registry) => registry,
        Err(err) => {
            return RegistryLoadOutcome::Failed {
                path: path.to_path_buf(),
                reason: err.to_string(),
            };
        }
    };
    if let Err(err) = registry.validate() {
        return RegistryLoadOutcome::Failed {
            path: path.to_path_buf(),
            reason: err.to_string(),
        };
    }
    RegistryLoadOutcome::Loaded(registry)
}

#[cfg(test)]
pub fn load_registry(path: &Path) -> Result<CloudHostsRegistry> {
    load_registry_checked(path).into_registry_result()
}

pub fn save_registry_atomic(path: &Path, registry: &CloudHostsRegistry) -> Result<()> {
    registry.validate()?;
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

pub fn uses_saved_startup_target(args: &Args) -> bool {
    !(args.is_remote_mode()
        || args.worktree.is_some()
        || args.url.is_some()
        || args.home.is_some()
        || args.token.is_some()
        || args.token_file.is_some()
        || args.server_entry.is_some()
        || args.bench_report.is_some()
        || args.pty_marker.is_some())
}

pub fn apply_saved_startup_target(args: &mut Args, registry: &CloudHostsRegistry) -> Result<bool> {
    if !uses_saved_startup_target(args) {
        return Ok(false);
    }
    registry.validate_active_target()?;
    let Some(profile) = registry.active_cloud_profile() else {
        return Ok(false);
    };
    let dest = profile.destination.trim();
    if dest.is_empty() {
        anyhow::bail!("activeTarget '{}' has an empty destination", profile.id);
    }
    args.remote_ssh = Some(dest.to_string());
    args.remote_ssh_key = profile.ssh_key.clone();
    args.ssh_port = profile.ssh_port.filter(|&p| p > 0);
    args.remote_attach_port = if profile.attach_port == 0 {
        DEFAULT_REMOTE_ATTACH_PORT
    } else {
        profile.attach_port
    };
    Ok(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSshAddress {
    pub user: String,
    pub host: String,
    pub port: u16,
}

impl ParsedSshAddress {
    pub fn destination(&self) -> String {
        format!("{}@{}", self.user, self.host)
    }
}

fn has_unsafe_ssh_input_char(ch: char) -> bool {
    ch.is_control()
        || ch.is_whitespace()
        || matches!(
            ch,
            '\0' | ';'
                | '|'
                | '&'
                | '$'
                | '`'
                | '('
                | ')'
                | '<'
                | '>'
                | '\''
                | '"'
                | '\\'
                | '*'
                | '?'
                | '{'
                | '}'
                | '!'
        )
}

fn is_safe_ssh_user(user: &str) -> bool {
    !user.is_empty()
        && !user.starts_with('-')
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub(crate) fn is_safe_ssh_host(host: &str) -> bool {
    if host.is_empty() || host.starts_with('-') {
        return false;
    }
    if host.contains(':') {
        return host.parse::<std::net::Ipv6Addr>().is_ok();
    }
    host.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !host.contains("..")
}

pub fn parse_ssh_address_input(
    raw: &str,
    default_port: u16,
) -> std::result::Result<ParsedSshAddress, String> {
    if default_port == 0 {
        return Err("SSH 기본 포트는 0일 수 없습니다.".to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("SSH 주소를 입력해 주세요.".to_string());
    }
    if trimmed.chars().any(has_unsafe_ssh_input_char) {
        return Err("SSH 주소에 허용되지 않는 문자나 공백이 포함되어 있습니다.".to_string());
    }
    let without_scheme = if let Some((scheme, rest)) = trimmed.split_once("://") {
        if !scheme.eq_ignore_ascii_case("ssh") {
            return Err("ssh:// 형식 또는 user@host[:port] 형식만 지원합니다.".to_string());
        }
        if rest.contains('/') || rest.contains('#') {
            return Err("SSH 주소에 경로나 프래그먼트를 포함할 수 없습니다.".to_string());
        }
        rest
    } else {
        if trimmed.contains('/') || trimmed.contains('#') {
            return Err("SSH 주소에 경로나 프래그먼트를 포함할 수 없습니다.".to_string());
        }
        trimmed
    };
    if without_scheme.starts_with('-') {
        return Err("SSH 주소는 '-'로 시작할 수 없습니다.".to_string());
    }
    let Some((user, host_and_port)) = without_scheme.split_once('@') else {
        return Err("user@host 또는 user@host:port 형식으로 입력해 주세요.".to_string());
    };
    if host_and_port.contains('@') {
        return Err("SSH 주소에 '@'는 한 번만 사용할 수 있습니다.".to_string());
    }
    if !is_safe_ssh_user(user) {
        return Err("SSH 사용자 이름이 올바르지 않습니다.".to_string());
    }
    let (host, port) = if let Some(rest) = host_and_port.strip_prefix('[') {
        let Some((ipv6, tail)) = rest.split_once(']') else {
            return Err("IPv6 주소 괄호가 닫히지 않았습니다.".to_string());
        };
        if ipv6.parse::<std::net::Ipv6Addr>().is_err() {
            return Err("IPv6 주소 형식이 올바르지 않습니다.".to_string());
        }
        let port = if tail.is_empty() {
            default_port
        } else if let Some(port_str) = tail.strip_prefix(':') {
            parse_nonzero_port(port_str)?
        } else {
            return Err("IPv6 주소 뒤 포트 형식이 올바르지 않습니다.".to_string());
        };
        (ipv6, port)
    } else if host_and_port.parse::<std::net::Ipv6Addr>().is_ok() {
        (host_and_port, default_port)
    } else if let Some((h, port_str)) = host_and_port.rsplit_once(':') {
        if h.contains(':') {
            return Err("IPv6 주소는 [addr]:port 형식으로 입력해 주세요.".to_string());
        }
        (h, parse_nonzero_port(port_str)?)
    } else {
        (host_and_port, default_port)
    };
    if !is_safe_ssh_host(host) {
        return Err("SSH 호스트 이름이 올바르지 않습니다.".to_string());
    }
    Ok(ParsedSshAddress {
        user: user.to_string(),
        host: host.to_string(),
        port,
    })
}

fn parse_nonzero_port(raw: &str) -> std::result::Result<u16, String> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err("SSH 포트는 숫자로 입력해 주세요.".to_string());
    }
    let port = raw
        .parse::<u16>()
        .map_err(|_| "SSH 포트는 1~65535 범위여야 합니다.".to_string())?;
    if port == 0 {
        return Err("SSH 포트는 0일 수 없습니다.".to_string());
    }
    Ok(port)
}

pub fn slugify_host_id(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "remote-host".to_string()
    } else {
        out
    }
}

pub fn upsert_cloud_host_profile(
    path: &Path,
    mut profile: CloudHostProfile,
) -> std::result::Result<CloudHostsRegistry, String> {
    let default_port = profile.ssh_port.unwrap_or(22);
    let parsed = parse_ssh_address_input(&profile.destination, default_port)?;
    profile.destination = parsed.destination();
    if parsed.port != 22 || profile.ssh_port.is_some() {
        profile.ssh_port = Some(parsed.port);
    }
    let mut registry = match load_registry_checked(path) {
        RegistryLoadOutcome::Loaded(reg) => reg,
        RegistryLoadOutcome::NotFound => CloudHostsRegistry::default(),
        RegistryLoadOutcome::Failed { reason, .. } => {
            return Err(format!("cloud-hosts.json을 읽지 못했습니다: {reason}"));
        }
    };
    let explicit_id = profile.id.trim().to_string();
    if explicit_id.eq_ignore_ascii_case(LOCAL_TARGET_ID) {
        return Err(format!("'{LOCAL_TARGET_ID}'은 예약된 호스트 ID입니다."));
    }
    if explicit_id.is_empty() {
        let seed = if profile.label.trim().is_empty() {
            &profile.destination
        } else {
            &profile.label
        };
        profile.id = registry.unused_host_id(seed);
    } else {
        profile.id = explicit_id;
    }
    registry.upsert_profile(profile);
    save_registry_atomic(path, &registry).map_err(|err| err.to_string())?;
    Ok(registry)
}

pub fn mark_host_subscription_terms_acknowledged(
    path: &Path,
    host_id: &str,
) -> std::result::Result<bool, String> {
    let trimmed = host_id.trim();
    if trimmed.is_empty() {
        return Err("호스트 ID가 비어 있습니다.".to_string());
    }
    let mut registry = match load_registry_checked(path) {
        RegistryLoadOutcome::Loaded(reg) => reg,
        RegistryLoadOutcome::NotFound => CloudHostsRegistry::default(),
        RegistryLoadOutcome::Failed { reason, .. } => {
            return Err(format!("cloud-hosts.json을 읽지 못했습니다: {reason}"));
        }
    };
    let inserted = registry
        .subscription_terms_acknowledged_hosts
        .insert(trimmed.to_string());
    if inserted {
        save_registry_atomic(path, &registry).map_err(|err| err.to_string())?;
    }
    Ok(inserted)
}

pub fn is_host_subscription_terms_acknowledged(path: &Path, host_id: &str) -> bool {
    let trimmed = host_id.trim();
    if trimmed.is_empty() {
        return false;
    }
    match load_registry_checked(path) {
        RegistryLoadOutcome::Loaded(registry) => registry
            .subscription_terms_acknowledged_hosts
            .contains(trimmed),
        RegistryLoadOutcome::NotFound | RegistryLoadOutcome::Failed { .. } => false,
    }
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
            ssh_port: None,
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
                .profile_for_host("afdesk@100.88.12.34", Some(22))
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

        let empty_dest = CloudHostProfile {
            id: "aws-empty-dest".to_string(),
            label: "빈 목적지".to_string(),
            destination: "   ".to_string(),
            ssh_key: None,
            ssh_port: None,
            attach_port: 4327,
            provider: Some(HostProviderKind::Aws),
            region: None,
            account_or_project: None,
            gcp_project: None,
            instance_name: None,
        };
        assert_eq!(empty_dest.subtitle(), "AWS");

        let duplicate_seg = CloudHostProfile {
            id: "dup-linux".to_string(),
            label: "중복 세그먼트".to_string(),
            destination: "box".to_string(),
            ssh_key: None,
            ssh_port: None,
            attach_port: 4327,
            provider: Some(HostProviderKind::LinuxHost),
            region: None,
            account_or_project: None,
            gcp_project: None,
            instance_name: Some("linux".to_string()),
        };
        assert_eq!(duplicate_seg.subtitle(), "box · Linux");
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

        let missing_target = dir.join("missing-target.json");
        fs::write(
            &missing_target,
            r#"{"activeTarget":"missing-id","hosts":[]}"#,
        )
        .expect("write missing target");
        assert!(matches!(
            load_registry_checked(&missing_target),
            RegistryLoadOutcome::Failed { ref path, .. } if path == &missing_target
        ));
        assert!(load_registry(&missing_target).is_err());

        let empty_dest_target = dir.join("empty-dest.json");
        fs::write(
            &empty_dest_target,
            r#"{"activeTarget":"blank-host","hosts":[{"id":"blank-host","label":"Blank","destination":"   "}]}"#,
        )
        .expect("write empty dest");
        assert!(matches!(
            load_registry_checked(&empty_dest_target),
            RegistryLoadOutcome::Failed { ref path, .. } if path == &empty_dest_target
        ));
        assert!(load_registry(&empty_dest_target).is_err());

        let dup_ids = dir.join("duplicate-ids.json");
        fs::write(
            &dup_ids,
            r#"{"activeTarget":"local","hosts":[{"id":" prod ","label":"Prod 1","destination":"a@100.64.0.1"},{"id":"prod","label":"Prod 2","destination":"b@100.64.0.2"}]}"#,
        )
        .expect("write duplicate ids");
        assert!(matches!(
            load_registry_checked(&dup_ids),
            RegistryLoadOutcome::Failed { ref path, ref reason }
                if path == &dup_ids && reason.contains("duplicate host profile id 'prod'")
        ));
        assert!(load_registry(&dup_ids).is_err());

        let blank_id = dir.join("blank-id.json");
        fs::write(
            &blank_id,
            r#"{"activeTarget":"local","hosts":[{"id":"   ","label":"Blank ID","destination":"a@100.64.0.1"}]}"#,
        )
        .expect("write blank id");
        assert!(matches!(
            load_registry_checked(&blank_id),
            RegistryLoadOutcome::Failed { ref path, ref reason }
                if path == &blank_id && reason.contains("must not be empty")
        ));
        assert!(load_registry(&blank_id).is_err());

        let mut dup_reg = CloudHostsRegistry::default();
        let mut p1 = sample_profile();
        p1.id = " prod ".to_string();
        let mut p2 = sample_profile();
        p2.id = "prod".to_string();
        dup_reg.hosts.push(p1);
        dup_reg.hosts.push(p2);
        assert!(save_registry_atomic(&dir.join("reject-dup.json"), &dup_reg).is_err());

        let mut upsert_reg = CloudHostsRegistry::default();
        let mut initial = sample_profile();
        initial.id = "prod".to_string();
        upsert_reg.upsert_profile(initial);
        let mut trimmed_update = sample_profile();
        trimmed_update.id = " prod ".to_string();
        trimmed_update.label = "Updated".to_string();
        upsert_reg.upsert_profile(trimmed_update);
        assert_eq!(upsert_reg.hosts.len(), 1);
        assert_eq!(
            upsert_reg.profile_by_id("prod").map(|p| p.label.as_str()),
            Some("Updated")
        );

        #[cfg(unix)]
        {
            let broken_link = dir.join("broken-link.json");
            std::os::unix::fs::symlink(dir.join("nonexistent-target.json"), &broken_link)
                .expect("create symlink");
            assert!(matches!(
                load_registry_checked(&broken_link),
                RegistryLoadOutcome::Failed { ref path, .. } if path == &broken_link
            ));
            assert!(load_registry(&broken_link).is_err());
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_target_applies_only_to_plain_launch() {
        let mut reg = CloudHostsRegistry::default();
        reg.upsert_profile(sample_profile());
        reg.set_active_cloud("gcp-seoul");

        let mut plain = Args::try_parse_from(["desk-gpui"]).expect("parse plain");
        assert!(uses_saved_startup_target(&plain));
        assert!(apply_saved_startup_target(&mut plain, &reg).expect("apply plain"));
        assert_eq!(plain.remote_ssh.as_deref(), Some("afdesk@100.88.12.34"));
        assert_eq!(plain.remote_attach_port, 4327);

        for argv in [
            vec!["desk-gpui", "--data-dir", "/tmp/isolated"],
            vec!["desk-gpui", "--remote-ssh", "ops@100.64.0.1"],
            vec!["desk-gpui", "--url", "http://127.0.0.1:4321"],
            vec!["desk-gpui", "--server-entry", "/tmp/af-desk-server"],
            vec!["desk-gpui", "--bench-report", "/tmp/bench.json"],
        ] {
            let mut explicit = Args::try_parse_from(argv).expect("parse explicit");
            assert!(!uses_saved_startup_target(&explicit));
            assert!(!apply_saved_startup_target(&mut explicit, &reg).expect("skip explicit"));
        }

        let mut missing_reg = CloudHostsRegistry::default();
        missing_reg.set_active_cloud("does-not-exist");
        let mut plain_missing = Args::try_parse_from(["desk-gpui"]).expect("parse plain missing");
        assert!(apply_saved_startup_target(&mut plain_missing, &missing_reg).is_err());

        let mut empty_dest_reg = CloudHostsRegistry::default();
        let mut profile = sample_profile();
        profile.destination = "   ".to_string();
        empty_dest_reg.upsert_profile(profile);
        empty_dest_reg.set_active_cloud("gcp-seoul");
        let mut plain_empty = Args::try_parse_from(["desk-gpui"]).expect("parse plain empty");
        assert!(apply_saved_startup_target(&mut plain_empty, &empty_dest_reg).is_err());

        let mut port_reg = CloudHostsRegistry::default();
        let mut port_profile = sample_profile();
        port_profile.ssh_port = Some(2222);
        port_reg.upsert_profile(port_profile);
        port_reg.set_active_cloud("gcp-seoul");
        let mut plain_port = Args::try_parse_from(["desk-gpui"]).expect("parse plain port");
        assert!(apply_saved_startup_target(&mut plain_port, &port_reg).expect("apply port"));
        assert_eq!(plain_port.ssh_port, Some(2222));
        let opts = crate::remote_attach::RemoteAttachOptions::from_args(&plain_port)
            .expect("RemoteAttachOptions from_args");
        assert_eq!(opts.ssh_port, Some(2222));
    }

    #[test]
    fn parse_ssh_address_input_validates_addresses_and_blocks_injection() {
        let ipv4 = parse_ssh_address_input("afdesk@100.88.12.34", 22).expect("ipv4");
        assert_eq!(ipv4.user, "afdesk");
        assert_eq!(ipv4.host, "100.88.12.34");
        assert_eq!(ipv4.port, 22);
        assert_eq!(ipv4.destination(), "afdesk@100.88.12.34");

        let dns_port =
            parse_ssh_address_input("ops@mini-box.tail1234.ts.net:2222", 22).expect("dns port");
        assert_eq!(dns_port.host, "mini-box.tail1234.ts.net");
        assert_eq!(dns_port.port, 2222);

        let ssh_url =
            parse_ssh_address_input("ssh://deploy@build.example.com:2022", 22).expect("ssh url");
        assert_eq!(ssh_url.user, "deploy");
        assert_eq!(ssh_url.host, "build.example.com");
        assert_eq!(ssh_url.port, 2022);

        let ipv6 = parse_ssh_address_input("ops@[::1]:2200", 22).expect("ipv6");
        assert_eq!(ipv6.host, "::1");
        assert_eq!(ipv6.port, 2200);

        let ipv6_saved =
            parse_ssh_address_input(&ipv6.destination(), 2200).expect("ipv6 roundtrip");
        assert_eq!(ipv6_saved.host, "::1");
        assert_eq!(ipv6_saved.port, 2200);

        for bad in [
            "",
            "only-host",
            "-oProxyCommand=id",
            "-lroot@host",
            "user@-badhost",
            "user@host:0",
            "user@host:99999",
            "user@host\nInjected",
            "user@host;id",
            "user@host name",
            "user@[example.com]:22",
            "http://user@host:22",
            "ssh://user@host/path",
            "a@b@c",
        ] {
            assert!(
                parse_ssh_address_input(bad, 22).is_err(),
                "expected rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn hosts_that_share_an_address_stay_apart_by_ssh_port() {
        let host = |id: &str, ssh_port| CloudHostProfile {
            id: id.to_string(),
            ssh_port,
            ..sample_profile()
        };
        let mut registry = CloudHostsRegistry {
            hosts: vec![host("plain", None), host("other", Some(2222))],
            ..CloudHostsRegistry::default()
        };
        let address = sample_profile().destination;
        let found = |registry: &CloudHostsRegistry, port| {
            registry
                .profile_for_host(&address, port)
                .map(|host| host.id.clone())
        };
        for default_port in [None, Some(0), Some(22)] {
            assert_eq!(found(&registry, default_port).as_deref(), Some("plain"));
        }
        assert_eq!(found(&registry, Some(2222)).as_deref(), Some("other"));
        assert_eq!(found(&registry, Some(2200)), None);
        registry
            .subscription_terms_acknowledged_hosts
            .insert("plain".to_string());
        registry.upsert_profile(host("plain", Some(22)));
        assert!(!registry.subscription_terms_acknowledged_hosts.is_empty());
        registry.upsert_profile(host("plain", Some(2200)));
        assert!(registry.subscription_terms_acknowledged_hosts.is_empty());
        assert_eq!(registry.unused_host_id("plain"), "plain-2");
    }

    #[test]
    fn upsert_cloud_host_profile_and_terms_ack_preserve_entries_and_permissions() {
        let dir = unique_temp_dir("upsert-terms");
        let path = dir.join("cloud-hosts.json");

        let legacy_raw = r#"{
            "activeTarget": "gcp-seoul",
            "hosts": [{
                "id": "gcp-seoul",
                "label": "서울",
                "destination": "afdesk@100.88.12.34",
                "attachPort": 4327
            }]
        }"#;
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(&path, legacy_raw).expect("write legacy");
        assert!(!is_host_subscription_terms_acknowledged(&path, "gcp-seoul"));

        let added = upsert_cloud_host_profile(
            &path,
            CloudHostProfile {
                id: String::new(),
                label: "Home Linux".to_string(),
                destination: "namdoo@100.64.1.20".to_string(),
                ssh_key: None,
                ssh_port: None,
                attach_port: 4327,
                provider: Some(HostProviderKind::LinuxHost),
                region: None,
                account_or_project: None,
                gcp_project: None,
                instance_name: None,
            },
        )
        .expect("upsert new host");
        assert_eq!(added.hosts.len(), 2);
        assert!(added.profile_by_id("gcp-seoul").is_some());
        assert!(added.profile_by_id("home-linux").is_some());

        let ko_1 = upsert_cloud_host_profile(
            &path,
            CloudHostProfile {
                id: String::new(),
                label: "서울 서버".to_string(),
                destination: "ops@100.64.1.30".to_string(),
                ssh_key: None,
                ssh_port: None,
                attach_port: 4327,
                provider: None,
                region: None,
                account_or_project: None,
                gcp_project: None,
                instance_name: None,
            },
        )
        .expect("insert korean 1");
        let ko_2 = upsert_cloud_host_profile(
            &path,
            CloudHostProfile {
                id: String::new(),
                label: "집 맥미니".to_string(),
                destination: "ops@100.64.1.40:2222".to_string(),
                ssh_key: None,
                ssh_port: None,
                attach_port: 4327,
                provider: None,
                region: None,
                account_or_project: None,
                gcp_project: None,
                instance_name: None,
            },
        )
        .expect("insert korean 2");
        assert_eq!(ko_1.hosts.len(), 3);
        assert_eq!(ko_2.hosts.len(), 4);
        assert!(ko_2.profile_by_id("remote-host").is_some());
        assert_eq!(
            ko_2.profile_by_id("remote-host-2").and_then(|h| h.ssh_port),
            Some(2222)
        );

        assert!(
            upsert_cloud_host_profile(
                &path,
                CloudHostProfile {
                    id: "local".to_string(),
                    label: "Reserved".to_string(),
                    destination: "ops@100.64.1.50".to_string(),
                    ssh_key: None,
                    ssh_port: None,
                    attach_port: 4327,
                    provider: None,
                    region: None,
                    account_or_project: None,
                    gcp_project: None,
                    instance_name: None,
                },
            )
            .is_err()
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        assert!(
            mark_host_subscription_terms_acknowledged(&path, "home-linux").expect("mark first")
        );
        assert!(
            !mark_host_subscription_terms_acknowledged(&path, "home-linux").expect("mark second")
        );
        assert!(is_host_subscription_terms_acknowledged(&path, "home-linux"));
        assert!(!is_host_subscription_terms_acknowledged(&path, "gcp-seoul"));

        upsert_cloud_host_profile(
            &path,
            CloudHostProfile {
                id: "home-linux".to_string(),
                label: "Home Linux Updated".to_string(),
                destination: "namdoo@100.64.1.99".to_string(),
                ssh_key: None,
                ssh_port: None,
                attach_port: 4327,
                provider: Some(HostProviderKind::LinuxHost),
                region: None,
                account_or_project: None,
                gcp_project: None,
                instance_name: None,
            },
        )
        .expect("change destination");
        assert!(
            !is_host_subscription_terms_acknowledged(&path, "home-linux"),
            "changing destination must clear terms acknowledgement"
        );

        assert!(
            mark_host_subscription_terms_acknowledged(&path, "home-linux").expect("re-mark ack")
        );
        upsert_cloud_host_profile(
            &path,
            CloudHostProfile {
                id: "home-linux".to_string(),
                label: "Home Linux Port Change".to_string(),
                destination: "namdoo@100.64.1.99".to_string(),
                ssh_key: None,
                ssh_port: Some(2222),
                attach_port: 4327,
                provider: Some(HostProviderKind::LinuxHost),
                region: None,
                account_or_project: None,
                gcp_project: None,
                instance_name: None,
            },
        )
        .expect("change ssh port");
        assert!(
            !is_host_subscription_terms_acknowledged(&path, "home-linux"),
            "changing ssh_port must clear terms acknowledgement"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn registry_upsert_profile_clears_terms_ack_and_supports_ipv6_roundtrip() {
        let mut reg = CloudHostsRegistry::default();
        let mut profile = sample_profile();
        profile.id = "box".to_string();
        profile.destination = "ops@::1".to_string();
        profile.ssh_port = Some(2200);
        reg.upsert_profile(profile.clone());
        reg.subscription_terms_acknowledged_hosts
            .insert("box".to_string());

        reg.upsert_profile(profile.clone());
        assert!(reg.subscription_terms_acknowledged_hosts.contains("box"));

        let mut changed = profile;
        changed.destination = "ops@100.88.12.99".to_string();
        reg.upsert_profile(changed);
        assert!(!reg.subscription_terms_acknowledged_hosts.contains("box"));

        let dir = unique_temp_dir("ipv6-roundtrip");
        let path = dir.join("cloud-hosts.json");
        let first = upsert_cloud_host_profile(
            &path,
            CloudHostProfile {
                id: "ipv6-box".to_string(),
                label: "IPv6 Box".to_string(),
                destination: "ops@[::1]:2200".to_string(),
                ssh_key: None,
                ssh_port: None,
                attach_port: 4327,
                provider: None,
                region: None,
                account_or_project: None,
                gcp_project: None,
                instance_name: None,
            },
        )
        .expect("first ipv6 upsert");
        let saved = first.profile_by_id("ipv6-box").expect("saved ipv6").clone();
        assert_eq!(saved.destination, "ops@::1");
        assert_eq!(saved.ssh_port, Some(2200));

        let second = upsert_cloud_host_profile(&path, saved).expect("idempotent ipv6 re-upsert");
        let re_saved = second.profile_by_id("ipv6-box").expect("re-saved ipv6");
        assert_eq!(re_saved.destination, "ops@::1");
        assert_eq!(re_saved.ssh_port, Some(2200));

        let _ = fs::remove_dir_all(&dir);
    }
}
