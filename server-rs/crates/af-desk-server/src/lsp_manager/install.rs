use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use http::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use url::{Host, Url};
use uuid::Uuid;

use super::LspError;

const INTENT_TTL_MS: u64 = 15 * 60 * 1000;
const MAX_PENDING_INTENTS: usize = 64;
const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspLanguage {
    Rust,
    TypeScript,
    Kotlin,
    Swift,
}

impl LspLanguage {
    pub fn parse(raw: &str) -> Result<Self, LspError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rust" | "rs" | "rust-analyzer" => Ok(Self::Rust),
            "typescript" | "ts" | "tsx" | "javascript" | "js" | "typescript-language-server" => {
                Ok(Self::TypeScript)
            }
            "kotlin" | "kt" | "kts" | "kotlin-lsp" => Ok(Self::Kotlin),
            "swift" | "sourcekit-lsp" => Ok(Self::Swift),
            other => Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "unsupported_language",
                format!("Unsupported LSP language `{other}`"),
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::Kotlin => "kotlin",
            Self::Swift => "swift",
        }
    }

    pub fn server_name(self) -> &'static str {
        match self {
            Self::Rust => "rust-analyzer",
            Self::TypeScript => "typescript-language-server",
            Self::Kotlin => "kotlin-lsp",
            Self::Swift => "sourcekit-lsp",
        }
    }

    pub fn default_args(self) -> Vec<String> {
        match self {
            Self::TypeScript => vec!["--stdio".to_string()],
            Self::Rust | Self::Kotlin | Self::Swift => Vec::new(),
        }
    }

    pub fn allowed_official_hosts(self) -> &'static [&'static str] {
        match self {
            Self::Rust => &[
                "github.com",
                "objects.githubusercontent.com",
                "static.rust-lang.org",
            ],
            Self::TypeScript => &["registry.npmjs.org"],
            Self::Kotlin => &[
                "github.com",
                "objects.githubusercontent.com",
                "download.jetbrains.com",
            ],
            Self::Swift => &["download.swift.org", "github.com"],
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::Rust, Self::TypeScript, Self::Kotlin, Self::Swift]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinaryOrigin {
    ManagedToolDir,
    HostPath,
    ConfiguredOverride,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredBinary {
    pub path: PathBuf,
    pub origin: BinaryOrigin,
}

pub fn discover_installed_binary(
    data_dir: &Path,
    language: LspLanguage,
    path_override: Option<&OsString>,
) -> Option<DiscoveredBinary> {
    if let Some(managed) = find_managed_binary(data_dir, language) {
        return Some(DiscoveredBinary {
            path: managed,
            origin: BinaryOrigin::ManagedToolDir,
        });
    }
    let path_var = path_override.cloned().or_else(|| env::var_os("PATH"))?;
    let bin_name = language.server_name();
    for dir in env::split_paths(&path_var) {
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(bin_name);
        if is_valid_executable_binary(&candidate) {
            return Some(DiscoveredBinary {
                path: candidate,
                origin: BinaryOrigin::HostPath,
            });
        }
    }
    None
}

fn find_managed_binary(data_dir: &Path, language: LspLanguage) -> Option<PathBuf> {
    let server_root = data_dir
        .join("tools")
        .join("lsp")
        .join(language.server_name());
    let entries = fs::read_dir(&server_root).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            fs::symlink_metadata(path)
                .map(|m| !m.file_type().is_symlink() && m.is_dir())
                .unwrap_or(false)
        })
        .collect();
    versions.sort();
    versions.reverse();
    for version_dir in versions {
        let candidate = version_dir.join(language.server_name());
        if is_valid_executable_binary(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn is_valid_executable_binary(path: &Path) -> bool {
    let Ok(sym_meta) = fs::symlink_metadata(path) else {
        return false;
    };
    let meta = if sym_meta.file_type().is_symlink() {
        let Ok(target_meta) = fs::metadata(path) else {
            return false;
        };
        target_meta
    } else {
        sym_meta
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallSourceSpec {
    pub official_provider: String,
    pub https_url: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequiredPermissions {
    pub outbound_domain: String,
    pub write_dir: String,
    pub executable_mode: String,
    pub toolchain_invocation: bool,
    pub read_scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPreviewInput {
    pub language: LspLanguage,
    pub version: String,
    pub source: InstallSourceSpec,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingInstallIntent {
    pub approval_id: String,
    pub intent_hash: String,
    pub language: LspLanguage,
    pub server_name: String,
    pub version: String,
    pub source: InstallSourceSpec,
    pub target_path: PathBuf,
    pub required_permissions: RequiredPermissions,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalOrigin {
    Owner,
    Model,
    Agent,
    A2uiCard,
    Unattended,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallApprovalRequest {
    pub approval_id: String,
    pub intent_hash: String,
    pub origin: ApprovalOrigin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallLifecycleState {
    NotInstalled,
    PendingApproval,
    Installing,
    Installed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallExecutionResult {
    pub server_name: String,
    pub version: String,
    pub installed_path: PathBuf,
    pub verified_sha256: String,
    pub verified_bytes: u64,
    pub state: InstallLifecycleState,
}

pub trait InstallArtifactSource: Send + Sync {
    fn fetch_to_partial<'a>(
        &'a self,
        source: &'a InstallSourceSpec,
        partial_path: &'a Path,
        cancel_rx: &'a mut watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, LspError>> + Send + 'a>>;
}

pub struct StrictOfflineRejectSource;

impl InstallArtifactSource for StrictOfflineRejectSource {
    fn fetch_to_partial<'a>(
        &'a self,
        source: &'a InstallSourceSpec,
        _partial_path: &'a Path,
        _cancel_rx: &'a mut watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, LspError>> + Send + 'a>>
    {
        let url = source.https_url.clone();
        Box::pin(async move {
            Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "network_download_not_configured",
                format!(
                    "Unattended or external network download for `{url}` is disabled; install via host package manager or configured verified artifact transport"
                ),
            ))
        })
    }
}

pub struct LspInstallCoordinator {
    data_dir: PathBuf,
    intents: Mutex<HashMap<String, PendingInstallIntent>>,
    active_cancels: Mutex<HashMap<String, watch::Sender<bool>>>,
    in_progress_servers: Mutex<HashSet<LspLanguage>>,
    states: Mutex<BTreeMap<LspLanguage, InstallLifecycleState>>,
    source: Arc<dyn InstallArtifactSource>,
}

impl LspInstallCoordinator {
    pub fn new(data_dir: PathBuf, source: Arc<dyn InstallArtifactSource>) -> Self {
        Self {
            data_dir,
            intents: Mutex::new(HashMap::new()),
            active_cancels: Mutex::new(HashMap::new()),
            in_progress_servers: Mutex::new(HashSet::new()),
            states: Mutex::new(BTreeMap::new()),
            source,
        }
    }

    pub fn state_for(&self, language: LspLanguage) -> InstallLifecycleState {
        if discover_installed_binary(&self.data_dir, language, None).is_some() {
            return InstallLifecycleState::Installed;
        }
        self.states
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&language)
            .copied()
            .unwrap_or(InstallLifecycleState::NotInstalled)
    }

    pub fn active_install_count(&self) -> usize {
        self.in_progress_servers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub fn preview_install(
        &self,
        input: InstallPreviewInput,
    ) -> Result<PendingInstallIntent, LspError> {
        if input.language == LspLanguage::Swift && cfg!(not(target_os = "macos")) {
            return Err(LspError::new(
                StatusCode::NOT_IMPLEMENTED,
                "unsupported_platform",
                "sourcekit-lsp with Apple SDK requires macOS Xcode Command Line Tools",
            ));
        }
        validate_pinned_version(&input.version)?;
        let domain = validate_official_source(input.language, &input.source)?;
        let target_dir = self
            .data_dir
            .join("tools")
            .join("lsp")
            .join(input.language.server_name())
            .join(&input.version);
        let target_path = target_dir.join(input.language.server_name());
        validate_isolated_target_path(&self.data_dir, &target_path)?;

        let required_permissions = RequiredPermissions {
            outbound_domain: domain,
            write_dir: target_dir.display().to_string(),
            executable_mode: "0755".to_string(),
            toolchain_invocation: false,
            read_scope: "worktree_readonly_bridge".to_string(),
        };
        let intent_hash = compute_intent_hash(
            input.language,
            &input.version,
            &input.source,
            &target_path,
            &required_permissions,
        );
        let now = now_ms();
        let intent = PendingInstallIntent {
            approval_id: format!("lsp-apr-{}", Uuid::new_v4()),
            intent_hash,
            language: input.language,
            server_name: input.language.server_name().to_string(),
            version: input.version,
            source: input.source,
            target_path,
            required_permissions,
            expires_at_ms: now.saturating_add(INTENT_TTL_MS),
        };
        let mut guard = self.intents.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, existing| existing.expires_at_ms > now);
        while guard.len() >= MAX_PENDING_INTENTS {
            let Some(oldest) = guard
                .iter()
                .min_by_key(|(_, item)| item.expires_at_ms)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            guard.remove(&oldest);
        }
        guard.insert(intent.approval_id.clone(), intent.clone());
        drop(guard);
        self.set_state(input.language, InstallLifecycleState::PendingApproval);
        Ok(intent)
    }

    pub fn cancel_install(&self, approval_id: &str) -> Result<InstallLifecycleState, LspError> {
        let removed_intent = self
            .intents
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(approval_id);
        let active_tx = self
            .active_cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(approval_id)
            .cloned();
        if let Some(tx) = active_tx {
            let _ = tx.send(true);
            return Ok(InstallLifecycleState::Cancelled);
        }
        if let Some(intent) = removed_intent {
            self.set_state(intent.language, InstallLifecycleState::NotInstalled);
            return Ok(InstallLifecycleState::NotInstalled);
        }
        Err(LspError::new(
            StatusCode::NOT_FOUND,
            "install_intent_not_found",
            "No pending or active install matches this approval ID",
        ))
    }

    pub fn cancel_all_active(&self) {
        let senders: Vec<watch::Sender<bool>> = self
            .active_cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for tx in senders {
            let _ = tx.send(true);
        }
    }

    pub async fn approve_and_install(
        &self,
        actor: &str,
        request: InstallApprovalRequest,
    ) -> Result<InstallExecutionResult, LspError> {
        validate_owner_approval(actor, request.origin)?;
        let intent = self.consume_intent_cas(&request.approval_id, &request.intent_hash)?;
        {
            let mut active = self
                .in_progress_servers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if !active.insert(intent.language) {
                return Err(LspError::new(
                    StatusCode::CONFLICT,
                    "install_already_in_progress",
                    "An installation for this language server is already in progress",
                ));
            }
        }
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        self.active_cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(intent.approval_id.clone(), cancel_tx);
        self.set_state(intent.language, InstallLifecycleState::Installing);

        let result = self.execute_verified_install(&intent, &mut cancel_rx).await;

        self.active_cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&intent.approval_id);
        self.in_progress_servers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&intent.language);

        match &result {
            Ok(_) => self.set_state(intent.language, InstallLifecycleState::Installed),
            Err(_) => self.set_state(intent.language, InstallLifecycleState::NotInstalled),
        }
        result
    }

    fn consume_intent_cas(
        &self,
        approval_id: &str,
        expected_hash: &str,
    ) -> Result<PendingInstallIntent, LspError> {
        let now = now_ms();
        let mut guard = self.intents.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, item| item.expires_at_ms > now);
        let Some(existing) = guard.get(approval_id) else {
            return Err(LspError::new(
                StatusCode::CONFLICT,
                "install_intent_expired_or_used",
                "Install approval intent was not found, already consumed, or expired",
            ));
        };
        let hash_matches: bool = existing
            .intent_hash
            .as_bytes()
            .ct_eq(expected_hash.trim().as_bytes())
            .into();
        if !hash_matches {
            return Err(LspError::new(
                StatusCode::CONFLICT,
                "install_intent_hash_mismatch",
                "Install approval intent hash does not match previewed proposal",
            ));
        }
        guard.remove(approval_id).ok_or_else(|| {
            LspError::new(
                StatusCode::CONFLICT,
                "install_intent_expired_or_used",
                "Install approval intent was already consumed",
            )
        })
    }

    async fn execute_verified_install(
        &self,
        intent: &PendingInstallIntent,
        cancel_rx: &mut watch::Receiver<bool>,
    ) -> Result<InstallExecutionResult, LspError> {
        validate_isolated_target_path(&self.data_dir, &intent.target_path)?;
        let parent = intent.target_path.parent().ok_or_else(|| {
            LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "invalid_install_target",
                "Install target has no parent directory",
            )
        })?;
        fs::create_dir_all(parent).map_err(|_| {
            LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "install_dir_failed",
                "Could not prepare isolated LSP tool directory",
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }

        let partial = partial_path(&intent.target_path);
        let _ = fs::remove_file(&partial);

        let fetch_res = self
            .source
            .fetch_to_partial(&intent.source, &partial, cancel_rx)
            .await;
        if let Err(err) = fetch_res {
            cleanup_failed_install(&partial, parent);
            return Err(err);
        }
        if *cancel_rx.borrow() {
            cleanup_failed_install(&partial, parent);
            return Err(LspError::new(
                StatusCode::CONFLICT,
                "install_cancelled",
                "LSP server installation was cancelled before verification",
            ));
        }

        let (actual_sha, actual_len) =
            match verify_partial_file(&partial, &intent.source.sha256, intent.source.size_bytes) {
                Ok(verified) => verified,
                Err(err) => {
                    cleanup_failed_install(&partial, parent);
                    return Err(err);
                }
            };

        if let Ok(existing_meta) = fs::symlink_metadata(&intent.target_path)
            && existing_meta.file_type().is_symlink()
        {
            cleanup_failed_install(&partial, parent);
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "symlink_target_forbidden",
                "Install target path cannot be a symlink",
            ));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&partial, fs::Permissions::from_mode(0o755)).map_err(|_| {
                cleanup_failed_install(&partial, parent);
                LspError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "install_chmod_failed",
                    "Could not mark verified LSP binary as executable",
                )
            })?;
        }

        fs::rename(&partial, &intent.target_path).map_err(|_| {
            cleanup_failed_install(&partial, parent);
            LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "install_rename_failed",
                "Could not atomically promote verified LSP binary",
            )
        })?;

        write_sha256_pin_sidecar(&intent.target_path, &actual_sha).map_err(|_| {
            let _ = fs::remove_file(&intent.target_path);
            LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "install_pin_write_failed",
                "Could not persist SHA-256 verification pin for installed LSP binary",
            )
        })?;

        Ok(InstallExecutionResult {
            server_name: intent.server_name.clone(),
            version: intent.version.clone(),
            installed_path: intent.target_path.clone(),
            verified_sha256: actual_sha,
            verified_bytes: actual_len,
            state: InstallLifecycleState::Installed,
        })
    }

    fn set_state(&self, language: LspLanguage, state: InstallLifecycleState) {
        self.states
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(language, state);
    }
}

pub fn is_local_desktop_owner_actor(actor: &str) -> bool {
    actor.starts_with("desktop_owner:")
}

pub fn validate_owner_approval(actor: &str, origin: ApprovalOrigin) -> Result<(), LspError> {
    if origin != ApprovalOrigin::Owner {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "owner_approval_required",
            "Model, agent, A2UI card, or unattended callers cannot approve LSP installations",
        ));
    }
    if !is_local_desktop_owner_actor(actor) {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "owner_approval_required",
            "Only the local desktop owner may approve LSP server installations",
        ));
    }
    Ok(())
}

pub fn verify_managed_binary_integrity(binary_path: &Path) -> Result<(), LspError> {
    let pin_path = sha256_pin_path(binary_path);
    let expected = fs::read_to_string(&pin_path).map_err(|_| {
        LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary is missing its SHA-256 verification pin",
        )
    })?;
    let expected_trimmed = expected.trim();
    if !is_valid_sha256_hex(expected_trimmed) {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary SHA-256 verification pin is malformed",
        ));
    }
    let meta = fs::symlink_metadata(binary_path).map_err(|_| {
        LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary could not be inspected before execution",
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary cannot be a symlink",
        ));
    }
    let bytes = fs::read(binary_path).map_err(|_| {
        LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary could not be read before execution",
        )
    })?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    let mut actual_sha = String::with_capacity(64);
    for b in digest {
        actual_sha.push_str(&format!("{b:02x}"));
    }
    let matches: bool = actual_sha
        .as_bytes()
        .ct_eq(expected_trimmed.as_bytes())
        .into();
    if !matches {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary failed pre-execution SHA-256 verification",
        ));
    }
    Ok(())
}

fn sha256_pin_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(".sha256");
    PathBuf::from(name)
}

fn write_sha256_pin_sidecar(target: &Path, sha256_hex: &str) -> std::io::Result<()> {
    let pin = sha256_pin_path(target);
    fs::write(&pin, format!("{sha256_hex}\n"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&pin, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub fn validate_pinned_version(version: &str) -> Result<(), LspError> {
    let trimmed = version.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_install_proposal",
            "Version must be an exact non-empty pinned release identifier",
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "latest" | "nightly" | "canary" | "next")
        || trimmed.contains("..")
        || trimmed.starts_with('^')
        || trimmed.starts_with('~')
        || trimmed.contains('*')
    {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "unpinned_version_forbidden",
            "Floating version tags and range specifiers are forbidden",
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_install_proposal",
            "Version contains disallowed characters",
        ));
    }
    Ok(())
}

pub fn validate_official_source(
    language: LspLanguage,
    source: &InstallSourceSpec,
) -> Result<String, LspError> {
    if source.official_provider.trim().is_empty() {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_install_proposal",
            "Official provider identifier is required",
        ));
    }
    if !is_valid_sha256_hex(&source.sha256) {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_install_proposal",
            "SHA-256 pin must be exactly 64 lowercase hexadecimal characters",
        ));
    }
    if source.size_bytes == 0 || source.size_bytes > MAX_ARTIFACT_BYTES {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_install_proposal",
            "Pinned artifact byte size must be positive and within bounds",
        ));
    }
    let parsed = Url::parse(source.https_url.trim()).map_err(|_| {
        LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_install_proposal",
            "Source URL is not a valid URL",
        )
    })?;
    if parsed.scheme() != "https" {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "non_https_source_forbidden",
            "Only HTTPS official release URLs are allowed",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_install_proposal",
            "Embedded credentials in source URL are forbidden",
        ));
    }
    let host_str = match parsed.host() {
        Some(Host::Domain(domain)) => domain.to_ascii_lowercase(),
        Some(Host::Ipv4(ip)) if is_private_or_loopback_ip(IpAddr::V4(ip)) => {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "ssrf_source_blocked",
                "Loopback or private IP source URL is forbidden",
            ));
        }
        Some(Host::Ipv6(ip)) if is_private_or_loopback_ip(IpAddr::V6(ip)) => {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "ssrf_source_blocked",
                "Loopback or private IPv6 source URL is forbidden",
            ));
        }
        _ => {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "untrusted_source_host",
                "Raw IP hosts are forbidden for official LSP release sources",
            ));
        }
    };
    if host_str == "localhost" || host_str.ends_with(".local") || host_str.ends_with(".internal") {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "ssrf_source_blocked",
            "Localhost or internal domain is forbidden",
        ));
    }
    if !language
        .allowed_official_hosts()
        .iter()
        .any(|allowed| *allowed == host_str)
    {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "untrusted_source_host",
            format!("Host `{host_str}` is not in the trusted official release allowlist"),
        ));
    }
    Ok(host_str)
}

fn validate_isolated_target_path(data_dir: &Path, target: &Path) -> Result<(), LspError> {
    let tools_root = data_dir.join("tools").join("lsp");
    let rel = target.strip_prefix(&tools_root).map_err(|_| {
        LspError::new(
            StatusCode::FORBIDDEN,
            "invalid_install_proposal",
            "Install target must remain inside isolated tools/lsp directory",
        )
    })?;
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "invalid_install_proposal",
            "Install target contains disallowed path components",
        ));
    }
    Ok(())
}

fn verify_partial_file(
    partial: &Path,
    expected_sha256: &str,
    expected_bytes: u64,
) -> Result<(String, u64), LspError> {
    let meta = fs::symlink_metadata(partial).map_err(|_| {
        LspError::new(
            StatusCode::BAD_GATEWAY,
            "install_artifact_missing",
            "Downloaded partial artifact is missing",
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "symlink_target_forbidden",
            "Downloaded artifact cannot be a symlink",
        ));
    }
    let bytes = fs::read(partial).map_err(|_| {
        LspError::new(
            StatusCode::BAD_GATEWAY,
            "install_read_failed",
            "Could not read downloaded partial artifact",
        )
    })?;
    let actual_len = bytes.len() as u64;
    if actual_len != expected_bytes {
        return Err(LspError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "artifact_size_mismatch",
            format!(
                "Artifact size mismatch: expected {expected_bytes} bytes, got {actual_len} bytes"
            ),
        ));
    }
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    let mut actual_sha = String::with_capacity(64);
    for b in digest {
        actual_sha.push_str(&format!("{b:02x}"));
    }
    let equal: bool = actual_sha
        .as_bytes()
        .ct_eq(expected_sha256.as_bytes())
        .into();
    if !equal {
        return Err(LspError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "checksum_mismatch",
            "Downloaded LSP artifact failed SHA-256 verification",
        ));
    }
    Ok((actual_sha, actual_len))
}

fn cleanup_failed_install(partial: &Path, parent_dir: &Path) {
    let _ = fs::remove_file(partial);
    if let Ok(mut entries) = fs::read_dir(parent_dir)
        && entries.next().is_none()
    {
        let _ = fs::remove_dir(parent_dir);
    }
}

fn partial_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(".partial");
    PathBuf::from(name)
}

pub fn is_valid_sha256_hex(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

fn compute_intent_hash(
    language: LspLanguage,
    version: &str,
    source: &InstallSourceSpec,
    target_path: &Path,
    perms: &RequiredPermissions,
) -> String {
    let payload = serde_json::json!({
        "language": language.as_str(),
        "serverName": language.server_name(),
        "version": version,
        "source": source,
        "targetPath": target_path.display().to_string(),
        "requiredPermissions": perms,
    });
    let mut hasher = Sha256::new();
    hasher.update(payload.to_string().as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub async fn write_bytes_cancellable(
    data: &[u8],
    chunk_size: usize,
    chunk_delay: std::time::Duration,
    partial_path: &Path,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<u64, LspError> {
    let mut file = tokio::fs::File::create(partial_path).await.map_err(|_| {
        LspError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "install_write_failed",
            "Could not create partial artifact file",
        )
    })?;
    let mut written = 0u64;
    let step = chunk_size.max(1);
    for chunk in data.chunks(step) {
        if *cancel_rx.borrow() {
            return Err(LspError::new(
                StatusCode::CONFLICT,
                "install_cancelled",
                "LSP installation cancelled during artifact transfer",
            ));
        }
        file.write_all(chunk).await.map_err(|_| {
            LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "install_write_failed",
                "Failed writing partial artifact chunk",
            )
        })?;
        written = written.saturating_add(chunk.len() as u64);
        if !chunk_delay.is_zero() {
            tokio::select! {
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        return Err(LspError::new(
                            StatusCode::CONFLICT,
                            "install_cancelled",
                            "LSP installation cancelled during artifact transfer",
                        ));
                    }
                }
                _ = tokio::time::sleep(chunk_delay) => {}
            }
        }
    }
    file.flush().await.map_err(|_| {
        LspError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "install_write_failed",
            "Failed flushing partial artifact file",
        )
    })?;
    Ok(written)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
