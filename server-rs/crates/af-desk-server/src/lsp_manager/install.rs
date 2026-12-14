use std::cmp::Ordering as CmpOrdering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::{ConsumeLspInstallCasInput, DeskDb, LspInstallCasOutcome, StoredLspInstallIntent};
use http::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
#[cfg(any(test, feature = "test-support"))]
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use url::{Host, Url};
use uuid::Uuid;

use super::LspError;

const INTENT_TTL_MS: u64 = 15 * 60 * 1000;
const MAX_PENDING_INTENTS: usize = 64;
const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;
const HASH_STREAM_CHUNK_BYTES: usize = 64 * 1024;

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

    pub fn allowed_official_url_prefixes(self) -> &'static [&'static str] {
        match self {
            Self::Rust => &[
                "https://github.com/rust-lang/rust-analyzer/releases/download/",
                "https://static.rust-lang.org/",
            ],
            Self::TypeScript => &[
                "https://registry.npmjs.org/typescript-language-server/-/",
                "https://registry.npmjs.org/typescript/-/",
            ],
            Self::Kotlin => &[
                "https://github.com/Kotlin/kotlin-lsp/releases/download/",
                "https://download.jetbrains.com/kotlin/",
            ],
            Self::Swift => &[
                "https://download.swift.org/",
                "https://github.com/swiftlang/sourcekit-lsp/releases/download/",
            ],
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
    if let Some(path_var) = path_override.cloned().or_else(|| env::var_os("PATH")) {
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
    }
    find_managed_binary(data_dir, language).map(|managed| DiscoveredBinary {
        path: managed,
        origin: BinaryOrigin::ManagedToolDir,
    })
}

fn find_managed_binary(data_dir: &Path, language: LspLanguage) -> Option<PathBuf> {
    let server_root = data_dir
        .join("tools")
        .join("lsp")
        .join(language.server_name());
    let entries = fs::read_dir(&server_root).ok()?;
    let mut versions: Vec<(String, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let valid_dir = fs::symlink_metadata(&path)
                .map(|m| !m.file_type().is_symlink() && m.is_dir())
                .unwrap_or(false);
            let name = entry.file_name().to_str()?.to_string();
            valid_dir.then_some((name, path))
        })
        .collect();
    versions.sort_by(|a, b| compare_version_desc(&a.0, &b.0));
    for (_, version_dir) in versions {
        let candidate = version_dir.join(language.server_name());
        if is_valid_executable_binary(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn compare_version_desc(a: &str, b: &str) -> CmpOrdering {
    compare_version_asc(b, a)
}

fn compare_version_asc(a: &str, b: &str) -> CmpOrdering {
    let mut a_parts = a.split(['.', '-', '_']);
    let mut b_parts = b.split(['.', '-', '_']);
    loop {
        match (a_parts.next(), b_parts.next()) {
            (Some(x), Some(y)) => {
                let nx = x.strip_prefix(['v', 'V']).unwrap_or(x).parse::<u64>();
                let ny = y.strip_prefix(['v', 'V']).unwrap_or(y).parse::<u64>();
                let ord = match (nx, ny) {
                    (Ok(nx), Ok(ny)) => nx.cmp(&ny),
                    _ => x.cmp(y),
                };
                if ord != CmpOrdering::Equal {
                    return ord;
                }
            }
            (Some(_), None) => return CmpOrdering::Greater,
            (None, Some(_)) => return CmpOrdering::Less,
            (None, None) => return a.cmp(b),
        }
    }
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
pub struct InstallBinding {
    pub owner: String,
    pub host: String,
    pub root: String,
    pub policy_generation: u64,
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
    pub owner: String,
    pub host: String,
    pub root: String,
    pub policy_generation: u64,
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
    db: Option<Arc<DeskDb>>,
    path_override: Option<OsString>,
    intents: Mutex<HashMap<String, PendingInstallIntent>>,
    active_cancels: Mutex<HashMap<String, watch::Sender<bool>>>,
    in_progress_servers: Mutex<HashSet<LspLanguage>>,
    states: Mutex<BTreeMap<LspLanguage, InstallLifecycleState>>,
    source: Arc<dyn InstallArtifactSource>,
}

impl LspInstallCoordinator {
    pub fn new(
        data_dir: PathBuf,
        db: Option<Arc<DeskDb>>,
        path_override: Option<OsString>,
        source: Arc<dyn InstallArtifactSource>,
    ) -> Self {
        Self {
            data_dir,
            db,
            path_override,
            intents: Mutex::new(HashMap::new()),
            active_cancels: Mutex::new(HashMap::new()),
            in_progress_servers: Mutex::new(HashSet::new()),
            states: Mutex::new(BTreeMap::new()),
            source,
        }
    }

    pub fn state_for(&self, language: LspLanguage) -> InstallLifecycleState {
        if let Some(explicit) = self
            .states
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&language)
            .copied()
        {
            return explicit;
        }
        if discover_installed_binary(&self.data_dir, language, self.path_override.as_ref())
            .is_some()
        {
            return InstallLifecycleState::Installed;
        }
        InstallLifecycleState::NotInstalled
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn active_install_count(&self) -> usize {
        self.in_progress_servers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub fn preview_install(
        &self,
        binding: &InstallBinding,
        input: InstallPreviewInput,
    ) -> Result<PendingInstallIntent, LspError> {
        if !is_local_desktop_owner_actor(&binding.owner) {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "owner_approval_required",
                "Only the local desktop owner may create LSP install proposals",
            ));
        }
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
            binding,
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
            owner: binding.owner.clone(),
            host: binding.host.clone(),
            root: binding.root.clone(),
            policy_generation: binding.policy_generation,
            language: input.language,
            server_name: input.language.server_name().to_string(),
            version: input.version,
            source: input.source,
            target_path,
            required_permissions,
            expires_at_ms: now.saturating_add(INTENT_TTL_MS),
        };

        if let Some(db) = &self.db {
            let payload_json = serde_json::to_string(&intent).map_err(|_| {
                LspError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "install_intent_store_failed",
                    "Could not serialize LSP install intent",
                )
            })?;
            let stored = StoredLspInstallIntent {
                approval_id: intent.approval_id.clone(),
                intent_hash: intent.intent_hash.clone(),
                owner: intent.owner.clone(),
                host: intent.host.clone(),
                root: intent.root.clone(),
                policy_generation: intent.policy_generation,
                expires_at_ms: intent.expires_at_ms,
                payload_json,
            };
            db.store_lsp_install_intent(&stored, now).map_err(|_| {
                LspError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "install_intent_store_failed",
                    "Could not persist LSP install intent to database",
                )
            })?;
        } else {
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
        }
        self.set_state(input.language, InstallLifecycleState::PendingApproval);
        Ok(intent)
    }

    pub fn cancel_install(&self, approval_id: &str) -> Result<InstallLifecycleState, LspError> {
        let removed_db = self
            .db
            .as_deref()
            .and_then(|db| db.delete_lsp_install_intent(approval_id).ok())
            .flatten();
        let removed_mem = self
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
        if let Some(intent) = removed_mem {
            self.set_state(intent.language, InstallLifecycleState::Cancelled);
            return Ok(InstallLifecycleState::Cancelled);
        }
        if let Some(stored) = removed_db {
            if let Ok(intent) = serde_json::from_str::<PendingInstallIntent>(&stored.payload_json) {
                self.set_state(intent.language, InstallLifecycleState::Cancelled);
            }
            return Ok(InstallLifecycleState::Cancelled);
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
        binding: &InstallBinding,
        request: InstallApprovalRequest,
    ) -> Result<InstallExecutionResult, LspError> {
        validate_owner_approval(&binding.owner, request.origin)?;
        let intent =
            self.consume_intent_cas(binding, &request.approval_id, &request.intent_hash)?;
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
            Err(err) if err.code == "install_cancelled" => {
                self.set_state(intent.language, InstallLifecycleState::Cancelled)
            }
            Err(_) => self.set_state(intent.language, InstallLifecycleState::NotInstalled),
        }
        result
    }

    fn consume_intent_cas(
        &self,
        binding: &InstallBinding,
        approval_id: &str,
        expected_hash: &str,
    ) -> Result<PendingInstallIntent, LspError> {
        let now = now_ms();
        if let Some(db) = &self.db {
            let outcome = db
                .consume_lsp_install_intent_cas(&ConsumeLspInstallCasInput {
                    approval_id,
                    expected_intent_hash: expected_hash,
                    expected_owner: &binding.owner,
                    expected_host: &binding.host,
                    expected_root: &binding.root,
                    expected_policy_generation: binding.policy_generation,
                    now_ms: now,
                })
                .map_err(|_| {
                    LspError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "install_intent_store_failed",
                        "Could not verify LSP install intent in database",
                    )
                })?;
            return match outcome {
                LspInstallCasOutcome::Consumed(stored) => serde_json::from_str::<
                    PendingInstallIntent,
                >(&stored.payload_json)
                .map_err(|_| {
                    LspError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "install_intent_store_failed",
                        "Corrupted LSP install intent payload",
                    )
                }),
                LspInstallCasOutcome::NotFoundOrExpired => Err(LspError::new(
                    StatusCode::CONFLICT,
                    "install_intent_expired_or_used",
                    "Install approval intent was not found, already consumed, or expired",
                )),
                LspInstallCasOutcome::IntentHashMismatch => Err(LspError::new(
                    StatusCode::CONFLICT,
                    "install_intent_hash_mismatch",
                    "Install approval intent hash does not match previewed proposal",
                )),
                LspInstallCasOutcome::BindingMismatch => Err(LspError::new(
                    StatusCode::CONFLICT,
                    "install_binding_mismatch",
                    "Install approval owner, host, root, or policy generation changed since preview",
                )),
            };
        }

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
        if existing.owner != binding.owner
            || existing.host != binding.host
            || existing.root != binding.root
            || existing.policy_generation != binding.policy_generation
        {
            return Err(LspError::new(
                StatusCode::CONFLICT,
                "install_binding_mismatch",
                "Install approval owner, host, root, or policy generation changed since preview",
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
        let pin = sha256_pin_path(&intent.target_path);
        let pin_partial = partial_path(&pin);
        let _ = fs::remove_file(&partial);
        let _ = fs::remove_file(&pin_partial);

        let fetch_res = self
            .source
            .fetch_to_partial(&intent.source, &partial, cancel_rx)
            .await;
        if let Err(err) = fetch_res {
            cleanup_failed_install(&partial, &pin, &pin_partial, parent);
            return Err(err);
        }
        if *cancel_rx.borrow() {
            cleanup_failed_install(&partial, &pin, &pin_partial, parent);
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
                    cleanup_failed_install(&partial, &pin, &pin_partial, parent);
                    return Err(err);
                }
            };

        if let Ok(existing_meta) = fs::symlink_metadata(&intent.target_path)
            && existing_meta.file_type().is_symlink()
        {
            cleanup_failed_install(&partial, &pin, &pin_partial, parent);
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "symlink_target_forbidden",
                "Install target path cannot be a symlink",
            ));
        }

        if write_sha256_pin_sidecar_atomic(&pin, &pin_partial, &actual_sha).is_err() {
            cleanup_failed_install(&partial, &pin, &pin_partial, parent);
            return Err(LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "install_pin_write_failed",
                "Could not persist SHA-256 verification pin for installed LSP binary",
            ));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&partial, fs::Permissions::from_mode(0o755)).map_err(|_| {
                cleanup_failed_install(&partial, &pin, &pin_partial, parent);
                LspError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "install_chmod_failed",
                    "Could not mark verified LSP binary as executable",
                )
            })?;
        }

        fs::rename(&partial, &intent.target_path).map_err(|_| {
            cleanup_failed_install(&partial, &pin, &pin_partial, parent);
            LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "install_rename_failed",
                "Could not atomically promote verified LSP binary",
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
    let pin_file = open_readonly_nofollow(&pin_path).map_err(|_| {
        LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary is missing its SHA-256 verification pin",
        )
    })?;
    let pin_meta = pin_file.metadata().map_err(|_| {
        LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary SHA-256 verification pin could not be inspected",
        )
    })?;
    if !pin_meta.is_file() || pin_meta.len() > 256 {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary SHA-256 verification pin is invalid",
        ));
    }
    let mut expected = String::new();
    pin_file
        .take(257)
        .read_to_string(&mut expected)
        .map_err(|_| {
            LspError::new(
                StatusCode::FORBIDDEN,
                "lsp_binary_integrity_failed",
                "Managed LSP binary SHA-256 verification pin could not be read",
            )
        })?;
    if expected.len() > 256 {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary SHA-256 verification pin is invalid",
        ));
    }
    let expected_trimmed = expected.trim();
    if !is_valid_sha256_hex(expected_trimmed) {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary SHA-256 verification pin is malformed",
        ));
    }

    let mut bin_file = open_readonly_nofollow(binary_path).map_err(|_| {
        LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_binary_integrity_failed",
            "Managed LSP binary could not be opened safely before execution",
        )
    })?;
    let (actual_sha, _) =
        stream_sha256_bounded(&mut bin_file, MAX_ARTIFACT_BYTES, None).map_err(|_| {
            LspError::new(
                StatusCode::FORBIDDEN,
                "lsp_binary_integrity_failed",
                "Managed LSP binary failed streaming integrity read",
            )
        })?;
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

fn open_readonly_nofollow(path: &Path) -> std::io::Result<fs::File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    opts.open(path)
}

fn stream_sha256_bounded(
    file: &mut fs::File,
    max_bytes: u64,
    expected_bytes: Option<u64>,
) -> Result<(String, u64), LspError> {
    let meta = file.metadata().map_err(|_| {
        LspError::new(
            StatusCode::BAD_GATEWAY,
            "install_read_failed",
            "Could not inspect artifact metadata",
        )
    })?;
    if !meta.is_file() {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "symlink_target_forbidden",
            "Artifact must be a regular file",
        ));
    }
    let meta_len = meta.len();
    if meta_len > max_bytes {
        return Err(LspError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "artifact_size_mismatch",
            "Artifact exceeds maximum allowed byte size",
        ));
    }
    if let Some(expected) = expected_bytes
        && meta_len != expected
    {
        return Err(LspError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "artifact_size_mismatch",
            format!("Artifact size mismatch: expected {expected} bytes, got {meta_len} bytes"),
        ));
    }
    let mut hasher = Sha256::new();
    let mut buf = [0u8; HASH_STREAM_CHUNK_BYTES];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|_| {
            LspError::new(
                StatusCode::BAD_GATEWAY,
                "install_read_failed",
                "Could not stream artifact bytes",
            )
        })?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            return Err(LspError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "artifact_size_mismatch",
                "Artifact exceeded maximum allowed byte size during streaming verification",
            ));
        }
        hasher.update(&buf[..n]);
    }
    if let Some(expected) = expected_bytes
        && total != expected
    {
        return Err(LspError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "artifact_size_mismatch",
            format!("Artifact size mismatch: expected {expected} bytes, got {total} bytes"),
        ));
    }
    let digest = hasher.finalize();
    let mut actual_sha = String::with_capacity(64);
    for b in digest {
        actual_sha.push_str(&format!("{b:02x}"));
    }
    Ok((actual_sha, total))
}

fn sha256_pin_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(".sha256");
    PathBuf::from(name)
}

fn write_sha256_pin_sidecar_atomic(
    pin: &Path,
    pin_partial: &Path,
    sha256_hex: &str,
) -> std::io::Result<()> {
    let _ = fs::remove_file(pin_partial);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(pin_partial)?;
    file.write_all(format!("{sha256_hex}\n").as_bytes())?;
    file.sync_all()?;
    drop(file);
    if let Ok(meta) = fs::symlink_metadata(pin)
        && meta.file_type().is_symlink()
    {
        let _ = fs::remove_file(pin_partial);
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "pin destination is a symlink",
        ));
    }
    fs::rename(pin_partial, pin)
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
    if !parsed.username().is_empty() || parsed.password().is_some() || parsed.port().is_some() {
        return Err(LspError::new(
            StatusCode::BAD_REQUEST,
            "invalid_install_proposal",
            "Embedded credentials or non-default ports in source URL are forbidden",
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
    let normalized_url = parsed.as_str();
    let lower_path = parsed.path().to_ascii_lowercase();
    if lower_path.contains("%2e") || lower_path.contains("%2f") || lower_path.contains("%5c") {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "untrusted_source_host",
            "Official release artifact URLs cannot contain encoded path traversal sequences",
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "untrusted_source_host",
            "Official release artifact URLs cannot contain query strings or fragments",
        ));
    }
    let prefix_ok = language
        .allowed_official_url_prefixes()
        .iter()
        .any(|prefix| normalized_url.starts_with(prefix) && normalized_url.len() > prefix.len());
    if !prefix_ok {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "untrusted_source_host",
            format!("URL `{normalized_url}` is outside the official repository prefix allowlist"),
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
    let mut file = open_readonly_nofollow(partial).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            LspError::new(
                StatusCode::BAD_GATEWAY,
                "install_artifact_missing",
                "Downloaded partial artifact is missing",
            )
        } else {
            LspError::new(
                StatusCode::FORBIDDEN,
                "symlink_target_forbidden",
                "Downloaded artifact cannot be a symlink or unreadable file",
            )
        }
    })?;
    let (actual_sha, actual_len) =
        stream_sha256_bounded(&mut file, MAX_ARTIFACT_BYTES, Some(expected_bytes))?;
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

fn cleanup_failed_install(partial: &Path, pin: &Path, pin_partial: &Path, parent_dir: &Path) {
    let _ = fs::remove_file(partial);
    let _ = fs::remove_file(pin_partial);
    let _ = fs::remove_file(pin);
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
    binding: &InstallBinding,
    language: LspLanguage,
    version: &str,
    source: &InstallSourceSpec,
    target_path: &Path,
    perms: &RequiredPermissions,
) -> String {
    let payload = serde_json::json!({
        "owner": binding.owner,
        "host": binding.host,
        "root": binding.root,
        "policyGeneration": binding.policy_generation,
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

#[cfg(any(test, feature = "test-support"))]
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
