use std::cmp::Ordering as CmpOrdering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
use super::proposal_card::{AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID, CompiledLspInstallProposalCard};
use crate::vault::scrub_child_command_env;

const INTENT_TTL_MS: u64 = 15 * 60 * 1000;
const MAX_PENDING_INTENTS: usize = 64;
const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;
const HASH_STREAM_CHUNK_BYTES: usize = 64 * 1024;
const VERSION_PROBE_TIMEOUT_MS: u64 = 2_000;
pub const LSP_REDISCOVER_ENDPOINT: &str = "/api/lsp/rediscover";

pub(crate) fn is_platform_supported_for_os(language: LspLanguage, is_macos: bool) -> bool {
    match language {
        LspLanguage::Swift => is_macos,
        LspLanguage::Rust | LspLanguage::TypeScript | LspLanguage::Kotlin => true,
    }
}

pub(crate) fn is_platform_supported(language: LspLanguage) -> bool {
    is_platform_supported_for_os(language, cfg!(target_os = "macos"))
}

fn unsupported_platform_report(language: LspLanguage) -> HostDiscoveryReport {
    HostDiscoveryReport {
        installed: false,
        binary_path: None,
        origin: None,
        compatibility: CompatibilityState::UnsupportedPlatform,
        compatibility_reason: Some("unsupported_platform:sourcekit_macos_only".to_string()),
        detected_version: None,
        required_runtime: language.required_runtime().map(ToString::to_string),
        runtime_available: false,
        direct_install_supported: false,
        manual_guide: language.manual_install_guide(),
    }
}

pub(crate) struct ServerAvailabilityInput {
    pub platform_supported: bool,
    pub manager_enabled: bool,
    pub class_b_off: bool,
    pub lsp_off: bool,
    pub required_runtime_present: bool,
    pub runtime_available: bool,
    pub direct_install_supported: bool,
    pub direct_download_enabled: bool,
    pub installed: bool,
    pub compatibility: CompatibilityState,
}

pub(crate) fn resolve_server_availability(
    input: ServerAvailabilityInput,
) -> af_protocol::feature_discovery::LspServerAvailability {
    use af_protocol::feature_discovery::{
        LspInstallMode, LspServerAvailability, LspUnavailableCode,
    };
    if !input.platform_supported {
        return LspServerAvailability {
            platform_supported: false,
            query_available: false,
            direct_download_enabled: false,
            install_mode: LspInstallMode::Unsupported,
            unavailable_code: Some(LspUnavailableCode::UnsupportedPlatform),
        };
    }
    if !input.manager_enabled {
        let code = if input.class_b_off {
            LspUnavailableCode::ClassBOff
        } else if input.lsp_off {
            LspUnavailableCode::LspOff
        } else {
            LspUnavailableCode::Disabled
        };
        return LspServerAvailability {
            platform_supported: true,
            query_available: false,
            direct_download_enabled: false,
            install_mode: LspInstallMode::Disabled,
            unavailable_code: Some(code),
        };
    }
    let runtime_ok = !input.required_runtime_present || input.runtime_available;
    if !runtime_ok {
        return LspServerAvailability {
            platform_supported: true,
            query_available: false,
            direct_download_enabled: input.direct_download_enabled,
            install_mode: LspInstallMode::Manual,
            unavailable_code: Some(LspUnavailableCode::MissingRuntime),
        };
    }
    let compatible = input.compatibility == CompatibilityState::Compatible;
    let query_available = input.installed && compatible;
    if input.direct_install_supported && input.direct_download_enabled {
        let unavailable_code = if query_available {
            None
        } else if input.compatibility == CompatibilityState::Incompatible {
            Some(LspUnavailableCode::Incompatible)
        } else {
            Some(LspUnavailableCode::NotInstalled)
        };
        return LspServerAvailability {
            platform_supported: true,
            query_available,
            direct_download_enabled: true,
            install_mode: LspInstallMode::Direct,
            unavailable_code,
        };
    }
    let unavailable_code = if query_available {
        None
    } else if input.compatibility == CompatibilityState::Incompatible {
        Some(LspUnavailableCode::Incompatible)
    } else if input.direct_install_supported && !input.direct_download_enabled {
        Some(LspUnavailableCode::NetworkDownloadNotConfigured)
    } else {
        Some(LspUnavailableCode::NotInstalled)
    };
    LspServerAvailability {
        platform_supported: true,
        query_available,
        direct_download_enabled: input.direct_download_enabled,
        install_mode: LspInstallMode::Manual,
        unavailable_code,
    }
}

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
            Self::TypeScript | Self::Kotlin => vec!["--stdio".to_string()],
            Self::Rust | Self::Swift => Vec::new(),
        }
    }

    fn probe_args(self) -> &'static [&'static str] {
        match self {
            Self::Rust | Self::TypeScript | Self::Kotlin => &["--version"],
            Self::Swift => &["--help"],
        }
    }

    fn probe_outputs_version(self) -> bool {
        !matches!(self, Self::Swift)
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

    pub fn required_runtime(self) -> Option<&'static str> {
        match self {
            Self::Rust => Some("rustup/cargo"),
            Self::TypeScript => Some("node"),
            Self::Kotlin => Some("java"),
            Self::Swift => Some("xcode-clt/swift"),
        }
    }

    pub fn manual_install_guide(self) -> ManualInstallGuide {
        match self {
            Self::Rust => ManualInstallGuide {
                official_url: "https://rust-analyzer.github.io/manual.html#installation".to_string(),
                recommended_command: "rustup component add rust-analyzer".to_string(),
                reason: "Install rust-analyzer via rustup or an approved pinned GitHub release"
                    .to_string(),
                rediscover_endpoint: LSP_REDISCOVER_ENDPOINT.to_string(),
            },
            Self::TypeScript => ManualInstallGuide {
                official_url:
                    "https://github.com/typescript-language-server/typescript-language-server#installing"
                        .to_string(),
                recommended_command: r#"npm install --prefix "$HOME/.local/share/agentflow/typescript-lsp" --ignore-scripts --no-audit --no-fund typescript@6.0.3 typescript-language-server@6.0.2"#
                    .to_string(),
                reason: "TypeScript 7에는 tsserver.js가 없습니다. Node.js가 있는 환경에서 별도로 설치하고 Nara 서버의 PATH 맨 앞에 $HOME/.local/share/agentflow/typescript-lsp/node_modules/.bin을 추가한 뒤 서버를 다시 시작하세요."
                    .to_string(),
                rediscover_endpoint: LSP_REDISCOVER_ENDPOINT.to_string(),
            },
            Self::Kotlin => ManualInstallGuide {
                official_url: "https://github.com/Kotlin/kotlin-lsp".to_string(),
                recommended_command: "Install JDK and official Kotlin/kotlin-lsp release"
                    .to_string(),
                reason: "Requires a compatible Java runtime (JDK/JBR) and official Kotlin LSP release"
                    .to_string(),
                rediscover_endpoint: LSP_REDISCOVER_ENDPOINT.to_string(),
            },
            Self::Swift => ManualInstallGuide {
                official_url: "https://www.swift.org/install/".to_string(),
                recommended_command: if cfg!(target_os = "macos") {
                    "xcode-select --install".to_string()
                } else {
                    "Install the official Swift toolchain from swift.org".to_string()
                },
                reason: "sourcekit-lsp is distributed with Xcode Command Line Tools / Swift toolchain and is not redistributed directly by Nara"
                    .to_string(),
                rediscover_endpoint: LSP_REDISCOVER_ENDPOINT.to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompatibilityState {
    Compatible,
    NotInstalled,
    Incompatible,
    UnsupportedPlatform,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualInstallGuide {
    pub official_url: String,
    pub recommended_command: String,
    pub reason: String,
    pub rediscover_endpoint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostDiscoveryReport {
    pub installed: bool,
    pub binary_path: Option<String>,
    pub origin: Option<BinaryOrigin>,
    pub compatibility: CompatibilityState,
    pub compatibility_reason: Option<String>,
    pub detected_version: Option<String>,
    pub required_runtime: Option<String>,
    pub runtime_available: bool,
    pub direct_install_supported: bool,
    pub manual_guide: ManualInstallGuide,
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
    if let Some(host_bin) = find_host_binary(language, path_override) {
        return Some(DiscoveredBinary {
            path: host_bin,
            origin: BinaryOrigin::HostPath,
        });
    }
    find_managed_binary(data_dir, language).map(|managed| DiscoveredBinary {
        path: managed,
        origin: BinaryOrigin::ManagedToolDir,
    })
}

fn find_host_binary(language: LspLanguage, path_override: Option<&OsString>) -> Option<PathBuf> {
    if let Some(found) = find_executable_in_path(language.server_name(), path_override) {
        return Some(found);
    }
    if path_override.is_none() && language == LspLanguage::Swift && cfg!(target_os = "macos") {
        let clt = PathBuf::from("/Library/Developer/CommandLineTools/usr/bin/sourcekit-lsp");
        if is_valid_executable_binary(&clt) {
            return Some(clt);
        }
    }
    None
}

fn find_executable_in_path(bin_name: &str, path_override: Option<&OsString>) -> Option<PathBuf> {
    let path_var = path_override.cloned().or_else(|| env::var_os("PATH"))?;
    for dir in env::split_paths(&path_var) {
        if !dir.is_absolute() {
            continue;
        }
        let candidate = dir.join(bin_name);
        if is_valid_executable_binary(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn check_host_runtime_available(
    language: LspLanguage,
    path_override: Option<&OsString>,
) -> bool {
    match language {
        LspLanguage::Rust => {
            find_executable_in_path("cargo", path_override).is_some()
                || find_executable_in_path("rustc", path_override).is_some()
        }
        LspLanguage::TypeScript => find_executable_in_path("node", path_override).is_some(),
        LspLanguage::Kotlin => {
            if find_executable_in_path("java", path_override).is_some() {
                return true;
            }
            if path_override.is_none()
                && let Some(java_home) = env::var_os("JAVA_HOME")
            {
                let candidate = PathBuf::from(java_home).join("bin").join("java");
                if is_valid_executable_binary(&candidate) {
                    return true;
                }
            }
            false
        }
        LspLanguage::Swift => {
            if cfg!(not(target_os = "macos")) {
                return false;
            }
            find_executable_in_path("swift", path_override).is_some()
                || find_host_binary(LspLanguage::Swift, path_override).is_some()
        }
    }
}

pub fn is_direct_install_supported_for_host(
    language: LspLanguage,
    runtime_available: bool,
) -> bool {
    match language {
        LspLanguage::Rust => cfg!(any(target_os = "macos", target_os = "linux")),
        LspLanguage::TypeScript => runtime_available,
        LspLanguage::Kotlin => runtime_available,
        LspLanguage::Swift => false,
    }
}

fn drain_bounded_pipe<R: Read + Send + 'static>(
    mut reader: R,
    cap: usize,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if out.len() < cap {
                        let take = (cap - out.len()).min(n);
                        out.extend_from_slice(&chunk[..take]);
                    }
                }
            }
        }
        out
    })
}

fn probe_binary_compatibility(
    language: LspLanguage,
    binary: &Path,
    path_override: Option<&OsString>,
) -> Result<Option<String>, String> {
    let mut cmd = std::process::Command::new(binary);
    cmd.args(language.probe_args())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    super::process::apply_safe_std_child_env(&mut cmd, path_override);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let Ok(mut child) = cmd.spawn() else {
        return Err("binary_probe_spawn_failed".to_string());
    };
    let mut pgid_guard = crate::providers::drivers::ProcessGroupGuard::new(
        Some(child.id()),
        Duration::from_millis(200),
    );
    let out_handle = child
        .stdout
        .take()
        .map(|stdout| drain_bounded_pipe(stdout, 4096));
    let err_handle = child
        .stderr
        .take()
        .map(|stderr| drain_bounded_pipe(stderr, 4096));
    let deadline = std::time::Instant::now() + Duration::from_millis(VERSION_PROBE_TIMEOUT_MS);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                pgid_guard.disarm();
                let out_buf = out_handle.and_then(|h| h.join().ok()).unwrap_or_default();
                let err_buf = err_handle.and_then(|h| h.join().ok()).unwrap_or_default();
                let combined = format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out_buf),
                    String::from_utf8_lossy(&err_buf)
                );
                let lower = combined.to_ascii_lowercase();
                if language == LspLanguage::Rust
                    && (lower.contains("unknown binary")
                        || lower.contains("no default toolchain")
                        || lower.contains("not installed"))
                {
                    return Err("broken_rustup_proxy".to_string());
                }
                if !status.success() {
                    return Err(format!(
                        "binary_probe_failed:exit_{}",
                        status.code().unwrap_or(-1)
                    ));
                }
                if !language.probe_outputs_version() {
                    return Ok(None);
                }
                let first_line = String::from_utf8_lossy(&out_buf)
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| l.trim().chars().take(120).collect::<String>());
                return Ok(first_line);
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    drop(pgid_guard);
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.map(|h| h.join());
                    let _ = err_handle.map(|h| h.join());
                    return Err("binary_probe_timeout".to_string());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                drop(pgid_guard);
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.map(|h| h.join());
                let _ = err_handle.map(|h| h.join());
                return Err("binary_probe_wait_failed".to_string());
            }
        }
    }
}

const TS_WORKSPACE_MODULE_FOLDERS: &[&str] = &[
    "node_modules/typescript/lib",
    ".vscode/pnpify/typescript/lib",
    ".yarn/sdks/typescript/lib",
    ".pnpm/sdks/typescript/lib",
];

const MAX_PACKAGE_JSON_BYTES: u64 = 64 * 1024;
const MAX_SANITIZED_VERSION_LEN: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TsServerProbe {
    NotNodePackage,
    Available,
    Missing { detected_ts_version: Option<String> },
}

fn sanitize_package_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let first = trimmed.chars().next()?;
    if !first.is_ascii_alphanumeric() {
        return None;
    }
    let cleaned: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
        .take(MAX_SANITIZED_VERSION_LEN)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn read_package_json_field(dir: &Path, field: &str) -> Option<String> {
    let path = dir.join("package.json");
    let meta = fs::metadata(&path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_PACKAGE_JSON_BYTES {
        return None;
    }
    let file = fs::File::open(&path).ok()?;
    let opened_meta = file.metadata().ok()?;
    if !opened_meta.file_type().is_file() || opened_meta.len() > MAX_PACKAGE_JSON_BYTES {
        return None;
    }
    let mut buf = Vec::with_capacity(opened_meta.len().min(MAX_PACKAGE_JSON_BYTES) as usize);
    file.take(MAX_PACKAGE_JSON_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_PACKAGE_JSON_BYTES {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_slice(&buf).ok()?;
    parsed
        .get(field)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn read_package_json_version(dir: &Path) -> Option<String> {
    read_package_json_field(dir, "version").and_then(|raw| sanitize_package_version(&raw))
}

fn format_missing_tsserver_reason(detected_ts_version: Option<&str>) -> String {
    match detected_ts_version.and_then(sanitize_package_version) {
        Some(ver) => format!("missing_tsserver:typescript_{ver}"),
        None => "missing_tsserver:no_tsserver_js".to_string(),
    }
}

pub fn is_missing_tsserver_reason(reason: Option<&str>) -> bool {
    reason.is_some_and(|r| r.starts_with("missing_tsserver:"))
}

fn find_ts_lsp_package_dir(binary: &Path) -> Option<PathBuf> {
    let resolved = fs::canonicalize(binary).unwrap_or_else(|_| binary.to_path_buf());
    let start = if resolved.is_dir() {
        resolved.as_path()
    } else {
        resolved.parent()?
    };
    for ancestor in start.ancestors().take(4) {
        if read_package_json_field(ancestor, "name").as_deref()
            == Some("typescript-language-server")
        {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn inspect_typescript_package_dir(ts_dir: &Path) -> Option<TsServerProbe> {
    if !ts_dir.join("package.json").is_file() && !ts_dir.join("lib").is_dir() {
        return None;
    }
    if ts_dir.join("lib").join("tsserver.js").is_file() {
        return Some(TsServerProbe::Available);
    }
    Some(TsServerProbe::Missing {
        detected_ts_version: read_package_json_version(ts_dir),
    })
}

pub fn probe_host_typescript_tsserver(binary: &Path) -> TsServerProbe {
    let Some(pkg_dir) = find_ts_lsp_package_dir(binary) else {
        return TsServerProbe::NotNodePackage;
    };
    for ancestor in pkg_dir.ancestors() {
        let candidate = ancestor.join("node_modules").join("typescript");
        if let Some(result) = inspect_typescript_package_dir(&candidate) {
            return result;
        }
    }
    if let Some(node_path) = env::var_os("NODE_PATH") {
        for entry in env::split_paths(&node_path) {
            if entry.as_os_str().is_empty() {
                continue;
            }
            let candidate = entry.join("typescript");
            if let Some(result) = inspect_typescript_package_dir(&candidate) {
                return result;
            }
        }
    }
    TsServerProbe::Missing {
        detected_ts_version: None,
    }
}

pub fn probe_workspace_typescript_tsserver(worktree_root: &Path) -> TsServerProbe {
    let resolved = fs::canonicalize(worktree_root).unwrap_or_else(|_| worktree_root.to_path_buf());
    for ancestor in resolved.ancestors() {
        for rel in TS_WORKSPACE_MODULE_FOLDERS {
            let lib_folder = ancestor.join(rel);
            if lib_folder.is_dir() {
                if lib_folder.join("tsserver.js").is_file() {
                    return TsServerProbe::Available;
                }
                let detected_ts_version = lib_folder.parent().and_then(read_package_json_version);
                return TsServerProbe::Missing {
                    detected_ts_version,
                };
            }
        }
    }
    TsServerProbe::Missing {
        detected_ts_version: None,
    }
}

pub fn typescript_incompatible_error(detected_ts_version: Option<&str>) -> LspError {
    let guide = LspLanguage::TypeScript.manual_install_guide();
    let detail = match detected_ts_version.and_then(sanitize_package_version) {
        Some(ver) => format!("TypeScript {ver} provides no tsserver.js"),
        None => "No valid tsserver.js installation was found".to_string(),
    };
    LspError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "lsp_incompatible",
        format!(
            "{detail}. {} Command: {} ({}, rediscover: {})",
            guide.reason, guide.recommended_command, guide.official_url, guide.rediscover_endpoint
        ),
    )
    .with_fallback("Read/Grep/Glob")
}

fn fast_stat_discovery_report(
    language: LspLanguage,
    path_override: Option<&OsString>,
    discovered: Option<DiscoveredBinary>,
) -> HostDiscoveryReport {
    let manual_guide = language.manual_install_guide();
    let required_runtime = language.required_runtime().map(ToString::to_string);
    let runtime_available = check_host_runtime_available(language, path_override);
    let direct_install_supported =
        is_direct_install_supported_for_host(language, runtime_available);

    if !is_platform_supported(language) {
        return unsupported_platform_report(language);
    }

    if let Some(found) = discovered {
        if matches!(language, LspLanguage::TypeScript | LspLanguage::Kotlin) && !runtime_available {
            let missing_rt = if language == LspLanguage::TypeScript {
                "missing_runtime:node"
            } else {
                "missing_runtime:java"
            };
            return HostDiscoveryReport {
                installed: false,
                binary_path: Some(found.path.display().to_string()),
                origin: Some(found.origin),
                compatibility: CompatibilityState::Incompatible,
                compatibility_reason: Some(missing_rt.to_string()),
                detected_version: None,
                required_runtime,
                runtime_available,
                direct_install_supported: false,
                manual_guide,
            };
        }
        if language == LspLanguage::TypeScript
            && let TsServerProbe::Missing {
                detected_ts_version,
            } = probe_host_typescript_tsserver(&found.path)
        {
            return HostDiscoveryReport {
                installed: false,
                binary_path: Some(found.path.display().to_string()),
                origin: Some(found.origin),
                compatibility: CompatibilityState::Incompatible,
                compatibility_reason: Some(format_missing_tsserver_reason(
                    detected_ts_version.as_deref(),
                )),
                detected_version: None,
                required_runtime,
                runtime_available,
                direct_install_supported,
                manual_guide,
            };
        }
        return HostDiscoveryReport {
            installed: true,
            binary_path: Some(found.path.display().to_string()),
            origin: Some(found.origin),
            compatibility: CompatibilityState::Compatible,
            compatibility_reason: None,
            detected_version: None,
            required_runtime,
            runtime_available,
            direct_install_supported,
            manual_guide,
        };
    }

    HostDiscoveryReport {
        installed: false,
        binary_path: None,
        origin: None,
        compatibility: CompatibilityState::NotInstalled,
        compatibility_reason: None,
        detected_version: None,
        required_runtime,
        runtime_available,
        direct_install_supported,
        manual_guide,
    }
}

pub fn probe_server_host(
    data_dir: &Path,
    language: LspLanguage,
    path_override: Option<&OsString>,
    override_binary: Option<&Path>,
) -> HostDiscoveryReport {
    let manual_guide = language.manual_install_guide();
    let required_runtime = language.required_runtime().map(ToString::to_string);
    let runtime_available = check_host_runtime_available(language, path_override);
    let direct_install_supported =
        is_direct_install_supported_for_host(language, runtime_available);

    if !is_platform_supported(language) {
        return unsupported_platform_report(language);
    }

    if let Some(bin) = override_binary {
        return HostDiscoveryReport {
            installed: true,
            binary_path: Some(bin.display().to_string()),
            origin: Some(BinaryOrigin::ConfiguredOverride),
            compatibility: CompatibilityState::Compatible,
            compatibility_reason: None,
            detected_version: None,
            required_runtime,
            runtime_available,
            direct_install_supported,
            manual_guide,
        };
    }

    if let Some(host_bin) = find_host_binary(language, path_override) {
        if matches!(language, LspLanguage::TypeScript | LspLanguage::Kotlin) && !runtime_available {
            let missing_rt = if language == LspLanguage::TypeScript {
                "missing_runtime:node"
            } else {
                "missing_runtime:java"
            };
            return HostDiscoveryReport {
                installed: false,
                binary_path: Some(host_bin.display().to_string()),
                origin: Some(BinaryOrigin::HostPath),
                compatibility: CompatibilityState::Incompatible,
                compatibility_reason: Some(missing_rt.to_string()),
                detected_version: None,
                required_runtime,
                runtime_available,
                direct_install_supported: false,
                manual_guide,
            };
        }
        match probe_binary_compatibility(language, &host_bin, path_override) {
            Ok(version) => {
                if language == LspLanguage::TypeScript
                    && let TsServerProbe::Missing {
                        detected_ts_version,
                    } = probe_host_typescript_tsserver(&host_bin)
                {
                    if let Some(managed) = find_managed_binary(data_dir, language)
                        && !matches!(
                            probe_host_typescript_tsserver(&managed),
                            TsServerProbe::Missing { .. }
                        )
                    {
                        let managed_ver = managed
                            .parent()
                            .and_then(|p| p.file_name())
                            .and_then(|s| s.to_str())
                            .map(ToString::to_string);
                        return HostDiscoveryReport {
                            installed: true,
                            binary_path: Some(managed.display().to_string()),
                            origin: Some(BinaryOrigin::ManagedToolDir),
                            compatibility: CompatibilityState::Compatible,
                            compatibility_reason: None,
                            detected_version: managed_ver,
                            required_runtime,
                            runtime_available,
                            direct_install_supported,
                            manual_guide,
                        };
                    }
                    return HostDiscoveryReport {
                        installed: false,
                        binary_path: Some(host_bin.display().to_string()),
                        origin: Some(BinaryOrigin::HostPath),
                        compatibility: CompatibilityState::Incompatible,
                        compatibility_reason: Some(format_missing_tsserver_reason(
                            detected_ts_version.as_deref(),
                        )),
                        detected_version: version,
                        required_runtime,
                        runtime_available,
                        direct_install_supported,
                        manual_guide,
                    };
                }
                return HostDiscoveryReport {
                    installed: true,
                    binary_path: Some(host_bin.display().to_string()),
                    origin: Some(BinaryOrigin::HostPath),
                    compatibility: CompatibilityState::Compatible,
                    compatibility_reason: None,
                    detected_version: version,
                    required_runtime,
                    runtime_available,
                    direct_install_supported,
                    manual_guide,
                };
            }
            Err(reason) => {
                if let Some(managed) = find_managed_binary(data_dir, language) {
                    let managed_ver = managed
                        .parent()
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .map(ToString::to_string);
                    return HostDiscoveryReport {
                        installed: true,
                        binary_path: Some(managed.display().to_string()),
                        origin: Some(BinaryOrigin::ManagedToolDir),
                        compatibility: CompatibilityState::Compatible,
                        compatibility_reason: None,
                        detected_version: managed_ver,
                        required_runtime,
                        runtime_available,
                        direct_install_supported,
                        manual_guide,
                    };
                }
                return HostDiscoveryReport {
                    installed: false,
                    binary_path: Some(host_bin.display().to_string()),
                    origin: Some(BinaryOrigin::HostPath),
                    compatibility: CompatibilityState::Incompatible,
                    compatibility_reason: Some(reason),
                    detected_version: None,
                    required_runtime,
                    runtime_available,
                    direct_install_supported,
                    manual_guide,
                };
            }
        }
    }

    if let Some(managed) = find_managed_binary(data_dir, language) {
        if matches!(language, LspLanguage::TypeScript | LspLanguage::Kotlin) && !runtime_available {
            let missing_rt = if language == LspLanguage::TypeScript {
                "missing_runtime:node"
            } else {
                "missing_runtime:java"
            };
            return HostDiscoveryReport {
                installed: false,
                binary_path: Some(managed.display().to_string()),
                origin: Some(BinaryOrigin::ManagedToolDir),
                compatibility: CompatibilityState::Incompatible,
                compatibility_reason: Some(missing_rt.to_string()),
                detected_version: None,
                required_runtime,
                runtime_available,
                direct_install_supported: false,
                manual_guide,
            };
        }
        let managed_ver = managed
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .map(ToString::to_string);
        if language == LspLanguage::TypeScript
            && let TsServerProbe::Missing {
                detected_ts_version,
            } = probe_host_typescript_tsserver(&managed)
        {
            return HostDiscoveryReport {
                installed: false,
                binary_path: Some(managed.display().to_string()),
                origin: Some(BinaryOrigin::ManagedToolDir),
                compatibility: CompatibilityState::Incompatible,
                compatibility_reason: Some(format_missing_tsserver_reason(
                    detected_ts_version.as_deref(),
                )),
                detected_version: managed_ver,
                required_runtime,
                runtime_available,
                direct_install_supported,
                manual_guide,
            };
        }
        return HostDiscoveryReport {
            installed: true,
            binary_path: Some(managed.display().to_string()),
            origin: Some(BinaryOrigin::ManagedToolDir),
            compatibility: CompatibilityState::Compatible,
            compatibility_reason: None,
            detected_version: managed_ver,
            required_runtime,
            runtime_available,
            direct_install_supported,
            manual_guide,
        };
    }

    if has_corrupted_managed_binary(data_dir, language) {
        return HostDiscoveryReport {
            installed: false,
            binary_path: None,
            origin: Some(BinaryOrigin::ManagedToolDir),
            compatibility: CompatibilityState::Incompatible,
            compatibility_reason: Some("integrity_pin_invalid".to_string()),
            detected_version: None,
            required_runtime,
            runtime_available,
            direct_install_supported,
            manual_guide,
        };
    }

    let missing_reason = if matches!(language, LspLanguage::TypeScript | LspLanguage::Kotlin)
        && !runtime_available
    {
        Some(if language == LspLanguage::TypeScript {
            "missing_runtime:node".to_string()
        } else {
            "missing_runtime:java".to_string()
        })
    } else {
        None
    };

    HostDiscoveryReport {
        installed: false,
        binary_path: None,
        origin: None,
        compatibility: CompatibilityState::NotInstalled,
        compatibility_reason: missing_reason,
        detected_version: None,
        required_runtime,
        runtime_available,
        direct_install_supported,
        manual_guide,
    }
}

fn has_corrupted_managed_binary(data_dir: &Path, language: LspLanguage) -> bool {
    let server_root = data_dir
        .join("tools")
        .join("lsp")
        .join(language.server_name());
    let Ok(entries) = fs::read_dir(&server_root) else {
        return false;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if !fs::symlink_metadata(&path)
            .map(|m| !m.file_type().is_symlink() && m.is_dir())
            .unwrap_or(false)
        {
            continue;
        }
        let candidate = path.join(language.server_name());
        if is_valid_executable_binary(&candidate)
            && verify_managed_binary_integrity(&candidate).is_err()
        {
            return true;
        }
    }
    false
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
        if !is_valid_executable_binary(&candidate) {
            continue;
        }
        if verify_managed_binary_integrity(&candidate).is_err() {
            continue;
        }
        return Some(candidate);
    }
    None
}

pub fn cleanup_stale_partials_on_boot(data_dir: &Path) -> usize {
    let tools_root = data_dir.join("tools").join("lsp");
    let Ok(servers) = fs::read_dir(&tools_root) else {
        return 0;
    };
    let mut removed = 0usize;
    for server_entry in servers.filter_map(Result::ok) {
        let server_dir = server_entry.path();
        if !fs::symlink_metadata(&server_dir)
            .map(|m| !m.file_type().is_symlink() && m.is_dir())
            .unwrap_or(false)
        {
            continue;
        }
        let Ok(versions) = fs::read_dir(&server_dir) else {
            continue;
        };
        for ver_entry in versions.filter_map(Result::ok) {
            let ver_dir = ver_entry.path();
            if !fs::symlink_metadata(&ver_dir)
                .map(|m| !m.file_type().is_symlink() && m.is_dir())
                .unwrap_or(false)
            {
                continue;
            }
            if let Ok(files) = fs::read_dir(&ver_dir) {
                for file_entry in files.filter_map(Result::ok) {
                    let file_path = file_entry.path();
                    if file_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|name| name.ends_with(".partial"))
                        && fs::remove_file(&file_path).is_ok()
                    {
                        removed = removed.saturating_add(1);
                    }
                }
            }
            if let Ok(mut remaining) = fs::read_dir(&ver_dir)
                && remaining.next().is_none()
            {
                let _ = fs::remove_dir(&ver_dir);
            }
        }
    }
    removed
}

pub fn validate_archive_entry_path(
    rel_path: &Path,
    is_symlink: bool,
    extracted_bytes: u64,
) -> Result<(), LspError> {
    if is_symlink {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "archive_symlink_forbidden",
            "Archive entries containing symbolic links are forbidden",
        ));
    }
    if extracted_bytes > MAX_ARTIFACT_BYTES {
        return Err(LspError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "archive_size_limit_exceeded",
            "Archive decompression size exceeds allowed artifact byte budget",
        ));
    }
    if rel_path.is_absolute()
        || rel_path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || rel_path.components().next().is_none()
    {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "archive_path_traversal_forbidden",
            "Archive entry escapes isolated extraction directory",
        ));
    }
    Ok(())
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

    fn direct_download_permitted_error(&self) -> Option<LspError> {
        None
    }
}

pub struct StrictOfflineRejectSource;

impl StrictOfflineRejectSource {
    fn offline_error(url: &str) -> LspError {
        LspError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "network_download_not_configured",
            format!(
                "Unattended or external network download for `{url}` is disabled; install via host package manager or configured verified artifact transport"
            ),
        )
    }
}

impl InstallArtifactSource for StrictOfflineRejectSource {
    fn fetch_to_partial<'a>(
        &'a self,
        source: &'a InstallSourceSpec,
        _partial_path: &'a Path,
        _cancel_rx: &'a mut watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, LspError>> + Send + 'a>>
    {
        let url = source.https_url.clone();
        Box::pin(async move { Err(Self::offline_error(&url)) })
    }

    fn direct_download_permitted_error(&self) -> Option<LspError> {
        Some(Self::offline_error("direct_download"))
    }
}

pub struct RuntimePolicyArtifactSource {
    data_dir: PathBuf,
    disabled_override: Option<bool>,
    policy_disabled: bool,
    verified: Arc<dyn InstallArtifactSource>,
    offline: Arc<dyn InstallArtifactSource>,
}

impl RuntimePolicyArtifactSource {
    pub fn new(
        data_dir: PathBuf,
        disabled_override: Option<bool>,
        policy_disabled: bool,
        verified: Arc<dyn InstallArtifactSource>,
        offline: Arc<dyn InstallArtifactSource>,
    ) -> Self {
        Self {
            data_dir,
            disabled_override,
            policy_disabled,
            verified,
            offline,
        }
    }

    fn is_direct_download_permitted(&self) -> bool {
        let runtime_disabled = self
            .disabled_override
            .unwrap_or_else(super::is_lsp_disabled);
        crate::capability::misc::lsp_direct_download_status(
            Some(&self.data_dir),
            None,
            runtime_disabled,
            self.policy_disabled,
        )
        .effective
    }
}

impl InstallArtifactSource for RuntimePolicyArtifactSource {
    fn fetch_to_partial<'a>(
        &'a self,
        source: &'a InstallSourceSpec,
        partial_path: &'a Path,
        cancel_rx: &'a mut watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, LspError>> + Send + 'a>>
    {
        let transport = if self.is_direct_download_permitted() {
            Arc::clone(&self.verified)
        } else {
            Arc::clone(&self.offline)
        };
        let source = source.clone();
        let partial = partial_path.to_path_buf();
        Box::pin(async move {
            transport
                .fetch_to_partial(&source, &partial, cancel_rx)
                .await
        })
    }

    fn direct_download_permitted_error(&self) -> Option<LspError> {
        if self.is_direct_download_permitted() {
            None
        } else {
            self.offline.direct_download_permitted_error()
        }
    }
}

pub struct VerifiedHttpsArtifactSource;

impl VerifiedHttpsArtifactSource {
    pub fn for_manager(
        data_dir: PathBuf,
        disabled_override: Option<bool>,
        policy_disabled: bool,
    ) -> Arc<dyn InstallArtifactSource> {
        Arc::new(RuntimePolicyArtifactSource::new(
            data_dir,
            disabled_override,
            policy_disabled,
            Arc::new(Self),
            Arc::new(StrictOfflineRejectSource),
        ))
    }
}

impl InstallArtifactSource for VerifiedHttpsArtifactSource {
    fn fetch_to_partial<'a>(
        &'a self,
        source: &'a InstallSourceSpec,
        partial_path: &'a Path,
        cancel_rx: &'a mut watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, LspError>> + Send + 'a>>
    {
        let source = source.clone();
        let partial = partial_path.to_path_buf();
        Box::pin(async move {
            let allowed_any = LspLanguage::all()
                .iter()
                .any(|&lang| validate_official_source(lang, &source).is_ok());
            if !allowed_any {
                return Err(LspError::new(
                    StatusCode::FORBIDDEN,
                    "untrusted_source_host",
                    "Artifact URL failed official allowlist re-validation before download",
                ));
            }
            if *cancel_rx.borrow() {
                return Err(LspError::new(
                    StatusCode::CONFLICT,
                    "install_cancelled",
                    "LSP installation cancelled before download started",
                ));
            }
            let mut cmd = tokio::process::Command::new("curl");
            let max_filesize = MAX_ARTIFACT_BYTES.to_string();
            cmd.args([
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-redirs",
                "0",
                "--connect-timeout",
                "10",
                "--max-time",
                "120",
                "--max-filesize",
                max_filesize.as_str(),
                "--fail",
                "--silent",
                "--show-error",
                "--output",
            ])
            .arg(&partial)
            .arg("--")
            .arg(source.https_url.trim())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
            scrub_child_command_env(&mut cmd);
            #[cfg(unix)]
            {
                cmd.process_group(0);
            }
            let mut child = cmd.spawn().map_err(|_| {
                LspError::new(
                    StatusCode::BAD_GATEWAY,
                    "download_transport_unavailable",
                    "Could not start verified HTTPS download transport",
                )
            })?;
            let child_pid = child.id();
            let status = tokio::select! {
                res = child.wait() => res.map_err(|_| {
                    LspError::new(
                        StatusCode::BAD_GATEWAY,
                        "download_failed",
                        "Failed waiting for verified HTTPS download",
                    )
                })?,
                _ = cancel_rx.changed() => {
                    reap_download_child(&mut child, child_pid).await;
                    let _ = fs::remove_file(&partial);
                    return Err(LspError::new(
                        StatusCode::CONFLICT,
                        "install_cancelled",
                        "LSP installation cancelled during HTTPS download",
                    ));
                }
            };
            if !status.success() {
                let _ = fs::remove_file(&partial);
                return Err(LspError::new(
                    StatusCode::BAD_GATEWAY,
                    "download_failed",
                    format!(
                        "Verified HTTPS download exited with status {}",
                        status.code().unwrap_or(-1)
                    ),
                ));
            }
            let meta = fs::metadata(&partial).map_err(|_| {
                LspError::new(
                    StatusCode::BAD_GATEWAY,
                    "install_artifact_missing",
                    "Downloaded partial artifact is missing",
                )
            })?;
            Ok(meta.len())
        })
    }
}

async fn reap_download_child(child: &mut tokio::process::Child, pid: Option<u32>) {
    let pgid = pid.filter(|&p| p > 1);
    crate::providers::drivers::reap_child_process_group(pgid, Duration::from_millis(500)).await;
    let _ = child.kill().await;
    let _ = tokio::time::timeout(Duration::from_millis(500), child.wait()).await;
}

struct InProgressInstallGuard<'a> {
    coord: &'a LspInstallCoordinator,
    language: LspLanguage,
    approval_id: String,
    completed: bool,
}

impl<'a> InProgressInstallGuard<'a> {
    fn try_acquire(
        coord: &'a LspInstallCoordinator,
        language: LspLanguage,
        approval_id: String,
    ) -> Result<Self, LspError> {
        let mut guard = coord
            .in_progress_servers
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !guard.insert(language) {
            return Err(LspError::new(
                StatusCode::CONFLICT,
                "install_already_in_progress",
                "An installation for this language server is already in progress",
            ));
        }
        Ok(Self {
            coord,
            language,
            approval_id,
            completed: false,
        })
    }

    fn mark_completed(&mut self) {
        self.completed = true;
    }
}

impl Drop for InProgressInstallGuard<'_> {
    fn drop(&mut self) {
        self.coord
            .active_cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.approval_id);
        self.coord
            .in_progress_servers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.language);
        if !self.completed {
            let mut states = self.coord.states.lock().unwrap_or_else(|e| e.into_inner());
            if states.get(&self.language) == Some(&InstallLifecycleState::Installing) {
                let fallback = if find_managed_binary(&self.coord.data_dir, self.language).is_some()
                {
                    InstallLifecycleState::Installed
                } else {
                    InstallLifecycleState::NotInstalled
                };
                states.insert(self.language, fallback);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingProposalSnapshot {
    pub proposal: PendingInstallIntent,
    pub proposal_card: CompiledLspInstallProposalCard,
}

#[derive(Debug, Clone)]
pub struct IssuedProposalSurface {
    pub surface_id: String,
    pub template_id: String,
    pub approval_id: String,
    pub owner: String,
    pub host: String,
    pub root: String,
    pub policy_generation: u64,
    pub expires_at_ms: u64,
    pub replay_only: bool,
}

#[derive(Debug, Clone)]
struct IssuedSurfaceRecord {
    surface: IssuedProposalSurface,
    language: Option<LspLanguage>,
    seq: u64,
    card: Option<CompiledLspInstallProposalCard>,
}

pub struct LspInstallCoordinator {
    data_dir: PathBuf,
    db: Option<Arc<DeskDb>>,
    path_override: Option<OsString>,
    intents: Mutex<HashMap<String, PendingInstallIntent>>,
    surface_issuances: Mutex<HashMap<String, IssuedSurfaceRecord>>,
    next_surface_seq: AtomicU64,
    active_cancels: Mutex<HashMap<String, watch::Sender<bool>>>,
    in_progress_servers: Mutex<HashSet<LspLanguage>>,
    states: Mutex<BTreeMap<LspLanguage, InstallLifecycleState>>,
    last_errors: Mutex<BTreeMap<LspLanguage, String>>,
    discovery_cache: Mutex<BTreeMap<LspLanguage, HostDiscoveryReport>>,
    source: Arc<dyn InstallArtifactSource>,
}

impl LspInstallCoordinator {
    pub fn new(
        data_dir: PathBuf,
        db: Option<Arc<DeskDb>>,
        path_override: Option<OsString>,
        source: Arc<dyn InstallArtifactSource>,
    ) -> Self {
        let _ = cleanup_stale_partials_on_boot(&data_dir);
        Self {
            data_dir,
            db,
            path_override,
            intents: Mutex::new(HashMap::new()),
            surface_issuances: Mutex::new(HashMap::new()),
            next_surface_seq: AtomicU64::new(1),
            active_cancels: Mutex::new(HashMap::new()),
            in_progress_servers: Mutex::new(HashSet::new()),
            states: Mutex::new(BTreeMap::new()),
            last_errors: Mutex::new(BTreeMap::new()),
            discovery_cache: Mutex::new(BTreeMap::new()),
            source,
        }
    }

    fn insert_issued_surface(
        &self,
        surface: IssuedProposalSurface,
        language: Option<LspLanguage>,
        card: Option<CompiledLspInstallProposalCard>,
    ) {
        let now = now_ms();
        let seq = self.next_surface_seq.fetch_add(1, Ordering::AcqRel);
        let mut guard = self
            .surface_issuances
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, existing| existing.surface.expires_at_ms > now);
        while guard.len() >= MAX_PENDING_INTENTS {
            let Some(oldest) = guard
                .iter()
                .min_by_key(|(_, item)| (item.surface.expires_at_ms, item.seq))
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            guard.remove(&oldest);
        }
        guard.insert(
            surface.surface_id.clone(),
            IssuedSurfaceRecord {
                surface,
                language,
                seq,
                card,
            },
        );
    }

    pub fn register_issued_surface(&self, surface: IssuedProposalSurface) {
        self.insert_issued_surface(surface, None, None);
    }

    pub fn register_issued_surface_with_card(
        &self,
        surface: IssuedProposalSurface,
        language: LspLanguage,
        card: CompiledLspInstallProposalCard,
    ) {
        self.insert_issued_surface(surface, Some(language), Some(card));
    }

    pub fn lookup_issued_surface(&self, surface_id: &str) -> Option<IssuedProposalSurface> {
        self.surface_issuances
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(surface_id)
            .map(|record| record.surface.clone())
    }

    pub fn mark_surface_replay_only(&self, surface_id: &str) -> bool {
        let mut guard = self
            .surface_issuances
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(record) = guard.get_mut(surface_id) {
            record.surface.replay_only = true;
            return true;
        }
        false
    }

    pub fn mark_approval_surfaces_replay_only(&self, approval_id: &str) {
        let mut guard = self
            .surface_issuances
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for record in guard.values_mut() {
            if record.surface.approval_id == approval_id {
                record.surface.replay_only = true;
            }
        }
    }

    pub fn pending_proposal_for(
        &self,
        language: LspLanguage,
        binding: &InstallBinding,
    ) -> Option<PendingProposalSnapshot> {
        if !is_local_desktop_owner_actor(&binding.owner) {
            return None;
        }
        if self.state_for(language) != InstallLifecycleState::PendingApproval {
            return None;
        }
        let now = now_ms();
        let mut candidates: Vec<(u64, u64, String, CompiledLspInstallProposalCard)> = {
            let guard = self
                .surface_issuances
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard
                .values()
                .filter_map(|record| {
                    if record.language != Some(language) {
                        return None;
                    }
                    let surface = &record.surface;
                    if surface.replay_only
                        || surface.expires_at_ms <= now
                        || surface.template_id != AF_LSP_INSTALL_PROPOSAL_TEMPLATE_ID
                        || surface.owner != binding.owner
                        || surface.host != binding.host
                        || surface.root != binding.root
                        || surface.policy_generation != binding.policy_generation
                    {
                        return None;
                    }
                    let card = record.card.as_ref()?;
                    Some((
                        record.seq,
                        surface.expires_at_ms,
                        surface.approval_id.clone(),
                        card.clone(),
                    ))
                })
                .collect()
        };
        candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        for (_seq, _surface_expires_at_ms, approval_id, proposal_card) in candidates {
            let Some(proposal) = self.peek_pending_intent(&approval_id) else {
                continue;
            };
            if proposal.language == language
                && proposal.approval_id == approval_id
                && proposal.expires_at_ms > now
                && proposal.owner == binding.owner
                && proposal.host == binding.host
                && proposal.root == binding.root
                && proposal.policy_generation == binding.policy_generation
            {
                return Some(PendingProposalSnapshot {
                    proposal,
                    proposal_card,
                });
            }
        }
        None
    }

    pub fn last_error_for(&self, language: LspLanguage) -> Option<String> {
        self.last_errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&language)
            .cloned()
    }

    pub fn discovery_report_for(
        &self,
        language: LspLanguage,
        override_binary: Option<&Path>,
    ) -> HostDiscoveryReport {
        if override_binary.is_some() {
            return probe_server_host(
                &self.data_dir,
                language,
                self.path_override.as_ref(),
                override_binary,
            );
        }
        let host_bin = find_host_binary(language, self.path_override.as_ref());
        let managed_bin = find_managed_binary(&self.data_dir, language);
        let host_str = host_bin.as_ref().map(|p| p.display().to_string());
        let managed_str = managed_bin.as_ref().map(|p| p.display().to_string());
        if let Some(cached) = self
            .discovery_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&language)
            .cloned()
        {
            let matches_disk = match cached.origin {
                Some(BinaryOrigin::ManagedToolDir) => cached.binary_path == managed_str,
                Some(BinaryOrigin::HostPath) => cached.binary_path == host_str,
                _ => cached.binary_path.is_none() && host_str.is_none() && managed_str.is_none(),
            };
            if matches_disk {
                return cached;
            }
        }
        let discovered = match (host_bin, managed_bin) {
            (Some(path), _) => Some(DiscoveredBinary {
                path,
                origin: BinaryOrigin::HostPath,
            }),
            (None, Some(path)) => Some(DiscoveredBinary {
                path,
                origin: BinaryOrigin::ManagedToolDir,
            }),
            (None, None) => None,
        };
        fast_stat_discovery_report(language, self.path_override.as_ref(), discovered)
    }

    pub async fn rediscover_all(&self) {
        let data_dir = self.data_dir.clone();
        let path_override = self.path_override.clone();
        let probed = tokio::task::spawn_blocking(move || {
            LspLanguage::all()
                .iter()
                .map(|&lang| {
                    let report = probe_server_host(&data_dir, lang, path_override.as_ref(), None);
                    (lang, report)
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        if !probed.is_empty() {
            self.commit_rediscovered_reports(probed);
        }
    }

    fn commit_rediscovered_reports(&self, probed: Vec<(LspLanguage, HostDiscoveryReport)>) {
        self.last_errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let mut cache = self
            .discovery_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cache.clear();
        let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        for (lang, report) in probed {
            let installed = report.installed;
            cache.insert(lang, report);
            let current = states.get(&lang).copied();
            if matches!(
                current,
                Some(InstallLifecycleState::PendingApproval | InstallLifecycleState::Installing)
            ) {
                continue;
            }
            if installed {
                states.insert(lang, InstallLifecycleState::Installed);
            } else {
                states.insert(lang, InstallLifecycleState::NotInstalled);
            }
        }
    }

    pub fn discovery_report_for_worktree(
        &self,
        language: LspLanguage,
        override_binary: Option<&Path>,
        worktree_root: Option<&Path>,
    ) -> HostDiscoveryReport {
        let mut report = self.discovery_report_for(language, override_binary);
        if language == LspLanguage::TypeScript
            && report.compatibility == CompatibilityState::Incompatible
            && is_missing_tsserver_reason(report.compatibility_reason.as_deref())
            && report.runtime_available
            && let Some(root) = worktree_root
        {
            match probe_workspace_typescript_tsserver(root) {
                TsServerProbe::Available => {
                    report.installed = true;
                    report.compatibility = CompatibilityState::Compatible;
                    report.compatibility_reason = None;
                }
                TsServerProbe::Missing {
                    detected_ts_version: Some(ver),
                } => {
                    report.compatibility_reason =
                        Some(format_missing_tsserver_reason(Some(ver.as_str())));
                }
                TsServerProbe::Missing {
                    detected_ts_version: None,
                }
                | TsServerProbe::NotNodePackage => {}
            }
        }
        report
    }

    fn resolve_ts_candidate_for_worktree(
        candidate: PathBuf,
        origin: BinaryOrigin,
        worktree_root: &Path,
    ) -> Result<DiscoveredBinary, LspError> {
        match probe_host_typescript_tsserver(&candidate) {
            TsServerProbe::Available | TsServerProbe::NotNodePackage => Ok(DiscoveredBinary {
                path: candidate,
                origin,
            }),
            TsServerProbe::Missing {
                detected_ts_version: bin_ts_ver,
            } => match probe_workspace_typescript_tsserver(worktree_root) {
                TsServerProbe::Available => Ok(DiscoveredBinary {
                    path: candidate,
                    origin,
                }),
                TsServerProbe::Missing {
                    detected_ts_version: ws_ver,
                } => Err(typescript_incompatible_error(
                    ws_ver.as_deref().or(bin_ts_ver.as_deref()),
                )),
                TsServerProbe::NotNodePackage => {
                    Err(typescript_incompatible_error(bin_ts_ver.as_deref()))
                }
            },
        }
    }

    pub fn resolve_launch_binary_for_worktree(
        &self,
        language: LspLanguage,
        worktree_root: &Path,
    ) -> Result<Option<DiscoveredBinary>, LspError> {
        if language != LspLanguage::TypeScript {
            return Ok(self.resolve_launch_binary(language));
        }
        let host_bin = find_host_binary(language, self.path_override.as_ref());
        let managed_bin = find_managed_binary(&self.data_dir, language);
        let runtime_ok = check_host_runtime_available(language, self.path_override.as_ref());
        if !runtime_ok {
            return Ok(None);
        }
        if let Some(host) = host_bin {
            let host_str = host.display().to_string();
            let cached = self
                .discovery_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&language)
                .cloned();
            let mut skip_host = false;
            let mut host_cached_installed = false;
            if let Some(report) = cached {
                if report.origin == Some(BinaryOrigin::ManagedToolDir)
                    && report.installed
                    && let Some(managed) = managed_bin
                {
                    return Self::resolve_ts_candidate_for_worktree(
                        managed,
                        BinaryOrigin::ManagedToolDir,
                        worktree_root,
                    )
                    .map(Some);
                }
                if report.origin == Some(BinaryOrigin::HostPath)
                    && report.binary_path.as_deref() == Some(host_str.as_str())
                    && report.compatibility == CompatibilityState::Incompatible
                    && !is_missing_tsserver_reason(report.compatibility_reason.as_deref())
                {
                    skip_host = true;
                }
                if report.origin == Some(BinaryOrigin::HostPath)
                    && report.binary_path.as_deref() == Some(host_str.as_str())
                    && report.installed
                {
                    host_cached_installed = true;
                }
            }
            if !skip_host
                && !host_cached_installed
                && managed_bin.is_some()
                && probe_binary_compatibility(language, &host, self.path_override.as_ref()).is_err()
            {
                skip_host = true;
            }
            if !skip_host {
                match probe_host_typescript_tsserver(&host) {
                    TsServerProbe::Available | TsServerProbe::NotNodePackage => {
                        return Ok(Some(DiscoveredBinary {
                            path: host,
                            origin: BinaryOrigin::HostPath,
                        }));
                    }
                    TsServerProbe::Missing {
                        detected_ts_version: host_ts_ver,
                    } => {
                        let ws_probe = probe_workspace_typescript_tsserver(worktree_root);
                        if matches!(ws_probe, TsServerProbe::Available) {
                            return Ok(Some(DiscoveredBinary {
                                path: host,
                                origin: BinaryOrigin::HostPath,
                            }));
                        }
                        if let Some(managed) = managed_bin
                            && !matches!(
                                probe_host_typescript_tsserver(&managed),
                                TsServerProbe::Missing { .. }
                            )
                        {
                            return Ok(Some(DiscoveredBinary {
                                path: managed,
                                origin: BinaryOrigin::ManagedToolDir,
                            }));
                        }
                        let ws_ver = match ws_probe {
                            TsServerProbe::Missing {
                                detected_ts_version,
                            } => detected_ts_version,
                            _ => None,
                        };
                        return Err(typescript_incompatible_error(
                            ws_ver.as_deref().or(host_ts_ver.as_deref()),
                        ));
                    }
                }
            }
        }
        if let Some(managed) = managed_bin {
            return Self::resolve_ts_candidate_for_worktree(
                managed,
                BinaryOrigin::ManagedToolDir,
                worktree_root,
            )
            .map(Some);
        }
        Ok(None)
    }

    pub fn resolve_launch_binary(&self, language: LspLanguage) -> Option<DiscoveredBinary> {
        let host_bin = find_host_binary(language, self.path_override.as_ref());
        let managed_bin = find_managed_binary(&self.data_dir, language);
        if let Some(host) = host_bin {
            let host_str = host.display().to_string();
            let cached = self
                .discovery_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&language)
                .cloned();
            if let Some(report) = cached {
                if report.origin == Some(BinaryOrigin::ManagedToolDir)
                    && report.installed
                    && let Some(managed) = managed_bin
                {
                    return Some(DiscoveredBinary {
                        path: managed,
                        origin: BinaryOrigin::ManagedToolDir,
                    });
                }
                if report.origin == Some(BinaryOrigin::HostPath)
                    && report.binary_path.as_deref() == Some(host_str.as_str())
                    && report.compatibility == CompatibilityState::Incompatible
                {
                    return managed_bin.map(|managed| DiscoveredBinary {
                        path: managed,
                        origin: BinaryOrigin::ManagedToolDir,
                    });
                }
                if report.origin == Some(BinaryOrigin::HostPath)
                    && report.binary_path.as_deref() == Some(host_str.as_str())
                    && report.installed
                {
                    return Some(DiscoveredBinary {
                        path: host,
                        origin: BinaryOrigin::HostPath,
                    });
                }
            }
            if managed_bin.is_some()
                && probe_binary_compatibility(language, &host, self.path_override.as_ref()).is_err()
            {
                return managed_bin.map(|managed| DiscoveredBinary {
                    path: managed,
                    origin: BinaryOrigin::ManagedToolDir,
                });
            }
            return Some(DiscoveredBinary {
                path: host,
                origin: BinaryOrigin::HostPath,
            });
        }
        managed_bin.map(|managed| DiscoveredBinary {
            path: managed,
            origin: BinaryOrigin::ManagedToolDir,
        })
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
        if let Some(cached) = self
            .discovery_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&language)
        {
            return if cached.installed {
                InstallLifecycleState::Installed
            } else {
                InstallLifecycleState::NotInstalled
            };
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
        if !is_platform_supported(input.language) {
            return Err(LspError::new(
                StatusCode::NOT_IMPLEMENTED,
                "unsupported_platform",
                "sourcekit-lsp with Apple SDK requires macOS Xcode Command Line Tools",
            ));
        }
        let runtime_ok = check_host_runtime_available(input.language, self.path_override.as_ref());
        if !is_direct_install_supported_for_host(input.language, runtime_ok) {
            let guide = input.language.manual_install_guide();
            return Err(LspError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "manual_install_required",
                format!(
                    "{}; follow {} ({}) then call {}",
                    guide.reason,
                    guide.official_url,
                    guide.recommended_command,
                    guide.rediscover_endpoint
                ),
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
        self.mark_approval_surfaces_replay_only(approval_id);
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
            self.restore_state_after_abort(intent.language, InstallLifecycleState::Cancelled, None);
            return Ok(InstallLifecycleState::Cancelled);
        }
        if let Some(stored) = removed_db {
            if let Ok(intent) = serde_json::from_str::<PendingInstallIntent>(&stored.payload_json) {
                self.restore_state_after_abort(
                    intent.language,
                    InstallLifecycleState::Cancelled,
                    None,
                );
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
        let preview_lang = self.peek_intent_language(&request.approval_id);
        if let Some(lang) = preview_lang {
            if !is_platform_supported(lang) {
                return Err(LspError::new(
                    StatusCode::NOT_IMPLEMENTED,
                    "unsupported_platform",
                    "sourcekit-lsp with Apple SDK requires macOS Xcode Command Line Tools",
                ));
            }
            let runtime_ok = check_host_runtime_available(lang, self.path_override.as_ref());
            if !is_direct_install_supported_for_host(lang, runtime_ok) {
                let guide = lang.manual_install_guide();
                return Err(LspError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "manual_install_required",
                    format!(
                        "{}; follow {} ({}) then call {}",
                        guide.reason,
                        guide.official_url,
                        guide.recommended_command,
                        guide.rediscover_endpoint
                    ),
                ));
            }
            if self
                .in_progress_servers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&lang)
            {
                return Err(LspError::new(
                    StatusCode::CONFLICT,
                    "install_already_in_progress",
                    "An installation for this language server is already in progress",
                ));
            }
        }
        let intent =
            self.consume_intent_cas(binding, &request.approval_id, &request.intent_hash)?;
        self.mark_approval_surfaces_replay_only(&intent.approval_id);
        if let Some(err) = self.source.direct_download_permitted_error() {
            self.restore_state_after_abort(
                intent.language,
                InstallLifecycleState::NotInstalled,
                Some(err.message.clone()),
            );
            return Err(err);
        }
        let mut in_progress =
            InProgressInstallGuard::try_acquire(self, intent.language, intent.approval_id.clone())?;
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        self.active_cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(intent.approval_id.clone(), cancel_tx);
        self.set_state(intent.language, InstallLifecycleState::Installing);

        let result = self.execute_verified_install(&intent, &mut cancel_rx).await;

        in_progress.mark_completed();
        drop(in_progress);

        match &result {
            Ok(_) => {
                self.last_errors
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&intent.language);
                self.discovery_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&intent.language);
                self.set_state(intent.language, InstallLifecycleState::Installed);
            }
            Err(err) if err.code == "install_cancelled" => {
                self.restore_state_after_abort(
                    intent.language,
                    InstallLifecycleState::Cancelled,
                    Some(err.message.clone()),
                );
            }
            Err(err) => {
                self.restore_state_after_abort(
                    intent.language,
                    InstallLifecycleState::NotInstalled,
                    Some(err.message.clone()),
                );
            }
        }
        result
    }

    pub fn peek_pending_intent(&self, approval_id: &str) -> Option<PendingInstallIntent> {
        if let Some(intent) = self
            .intents
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(approval_id)
            .cloned()
        {
            return Some(intent);
        }
        if let Some(db) = &self.db
            && let Ok(Some(stored)) = db.get_lsp_install_intent(approval_id)
            && let Ok(intent) = serde_json::from_str::<PendingInstallIntent>(&stored.payload_json)
        {
            return Some(intent);
        }
        None
    }

    pub fn defer_install(
        &self,
        binding: &InstallBinding,
        approval_id: &str,
    ) -> Result<InstallLifecycleState, LspError> {
        if !is_local_desktop_owner_actor(&binding.owner) {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "owner_approval_required",
                "Only the local desktop owner may defer LSP install proposals",
            ));
        }
        let Some(intent) = self.peek_pending_intent(approval_id) else {
            return Err(LspError::new(
                StatusCode::NOT_FOUND,
                "install_intent_not_found",
                "No pending LSP install matches this approval ID",
            ));
        };
        if intent.owner != binding.owner
            || intent.host != binding.host
            || intent.root != binding.root
            || intent.policy_generation != binding.policy_generation
        {
            return Err(LspError::new(
                StatusCode::CONFLICT,
                "install_binding_mismatch",
                "Install approval owner, host, root, or policy generation changed since preview",
            ));
        }
        if intent.expires_at_ms <= now_ms() {
            return Err(LspError::new(
                StatusCode::CONFLICT,
                "install_intent_expired_or_used",
                "Install approval intent has expired",
            ));
        }
        Ok(self.state_for(intent.language))
    }

    pub fn continue_without_lsp(
        &self,
        binding: &InstallBinding,
        approval_id: Option<&str>,
        language: Option<LspLanguage>,
    ) -> Result<InstallLifecycleState, LspError> {
        if !is_local_desktop_owner_actor(&binding.owner) {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "owner_approval_required",
                "Only the local desktop owner may dismiss LSP install proposals",
            ));
        }
        if let Some(id) = approval_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(intent) = self.peek_pending_intent(id) {
                if intent.owner != binding.owner
                    || intent.host != binding.host
                    || intent.root != binding.root
                    || intent.policy_generation != binding.policy_generation
                {
                    return Err(LspError::new(
                        StatusCode::CONFLICT,
                        "install_binding_mismatch",
                        "Install approval owner, host, root, or policy generation changed since preview",
                    ));
                }
                let _ = self.cancel_install(id);
                let lang = intent.language;
                if self.state_for(lang) == InstallLifecycleState::Installed
                    || self.resolve_launch_binary(lang).is_some()
                {
                    self.set_state(lang, InstallLifecycleState::Installed);
                } else {
                    self.restore_state_after_abort(lang, InstallLifecycleState::NotInstalled, None);
                }
                return Ok(self.state_for(lang));
            }
            let _ = self.cancel_install(id);
            if let Some(lang) = language {
                return Ok(self.state_for(lang));
            }
            return Ok(InstallLifecycleState::NotInstalled);
        }
        if let Some(lang) = language {
            return Ok(self.state_for(lang));
        }
        Ok(InstallLifecycleState::NotInstalled)
    }

    fn peek_intent_language(&self, approval_id: &str) -> Option<LspLanguage> {
        self.peek_pending_intent(approval_id).map(|i| i.language)
    }

    fn restore_state_after_abort(
        &self,
        language: LspLanguage,
        fallback_state: InstallLifecycleState,
        error_msg: Option<String>,
    ) {
        if let Some(msg) = error_msg {
            self.last_errors
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(language, msg);
        }
        self.discovery_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&language);
        if find_managed_binary(&self.data_dir, language).is_some() {
            self.set_state(language, InstallLifecycleState::Installed);
        } else {
            self.set_state(language, fallback_state);
        }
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
            cleanup_failed_install(&partial, &pin_partial, parent);
            return Err(err);
        }
        if *cancel_rx.borrow() {
            cleanup_failed_install(&partial, &pin_partial, parent);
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
                    cleanup_failed_install(&partial, &pin_partial, parent);
                    return Err(err);
                }
            };

        let target_rel = intent
            .target_path
            .strip_prefix(parent)
            .unwrap_or_else(|_| Path::new(&intent.server_name));
        let partial_is_symlink = fs::symlink_metadata(&partial)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(true);
        if let Err(err) = validate_archive_entry_path(target_rel, partial_is_symlink, actual_len) {
            cleanup_failed_install(&partial, &pin_partial, parent);
            return Err(err);
        }

        if let Ok(existing_meta) = fs::symlink_metadata(&intent.target_path)
            && existing_meta.file_type().is_symlink()
        {
            cleanup_failed_install(&partial, &pin_partial, parent);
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
                cleanup_failed_install(&partial, &pin_partial, parent);
                LspError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "install_chmod_failed",
                    "Could not mark verified LSP binary as executable",
                )
            })?;
        }

        if write_sha256_pin_sidecar_atomic(&pin, &pin_partial, &actual_sha).is_err() {
            cleanup_failed_install(&partial, &pin_partial, parent);
            return Err(LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "install_pin_write_failed",
                "Could not persist SHA-256 verification pin for installed LSP binary",
            ));
        }

        fs::rename(&partial, &intent.target_path).map_err(|_| {
            cleanup_failed_install(&partial, &pin_partial, parent);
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

fn cleanup_failed_install(partial: &Path, pin_partial: &Path, parent_dir: &Path) {
    let _ = fs::remove_file(partial);
    let _ = fs::remove_file(pin_partial);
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn write_stub_binary(dir: &Path, name: &str, script: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, script).expect("write stub binary");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod stub binary");
        path
    }

    #[test]
    fn swift_probe_uses_help_and_omits_usage_text_from_version() {
        let root = std::env::temp_dir().join(format!("af-swift-probe-ok-{}", Uuid::new_v4()));
        let data = root.join("data");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data).expect("mkdir data");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");

        let stub = write_stub_binary(
            &bin_dir,
            "sourcekit-lsp",
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  echo \"Error: Unknown option '--version'\" >&2\n  exit 64\nfi\nif [ \"$1\" = \"--help\" ]; then\n  echo \"OVERVIEW: Language Server Protocol implementation for Swift and C-based\"\n  echo \"USAGE: sourcekit-lsp <options> <subcommand>\"\n  exit 0\nfi\nexit 2\n",
        );

        let probed = probe_binary_compatibility(LspLanguage::Swift, &stub, None);
        assert_eq!(probed, Ok(None));

        let path_override = OsString::from(bin_dir.as_os_str());
        let report = probe_server_host(&data, LspLanguage::Swift, Some(&path_override), None);
        if cfg!(target_os = "macos") {
            assert!(report.installed, "{report:?}");
            assert_eq!(report.origin, Some(BinaryOrigin::HostPath));
            assert_eq!(report.compatibility, CompatibilityState::Compatible);
            assert_eq!(report.compatibility_reason, None);
            assert_eq!(report.detected_version, None);
        } else {
            assert!(!report.installed);
            assert_eq!(
                report.compatibility,
                CompatibilityState::UnsupportedPlatform
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn swift_probe_fails_when_help_exits_nonzero() {
        let root = std::env::temp_dir().join(format!("af-swift-probe-fail-{}", Uuid::new_v4()));
        let data = root.join("data");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data).expect("mkdir data");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");

        let stub = write_stub_binary(
            &bin_dir,
            "sourcekit-lsp",
            "#!/bin/sh\necho \"xcrun: error: unable to find utility sourcekit-lsp\" >&2\nexit 72\n",
        );

        let probed = probe_binary_compatibility(LspLanguage::Swift, &stub, None);
        assert_eq!(probed, Err("binary_probe_failed:exit_72".to_string()));

        let path_override = OsString::from(bin_dir.as_os_str());
        let report = probe_server_host(&data, LspLanguage::Swift, Some(&path_override), None);
        if cfg!(target_os = "macos") {
            assert!(!report.installed, "{report:?}");
            assert_eq!(report.compatibility, CompatibilityState::Incompatible);
            assert_eq!(
                report.compatibility_reason.as_deref(),
                Some("binary_probe_failed:exit_72")
            );
            assert_eq!(report.detected_version, None);
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn non_swift_probes_keep_version_flag_and_broken_rustup_detection() {
        let root = std::env::temp_dir().join(format!("af-non-swift-probe-{}", Uuid::new_v4()));
        let bin_dir = root.join("bin");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");

        for (lang, expected) in [
            (LspLanguage::Rust, "rust-analyzer 1.88.0"),
            (LspLanguage::TypeScript, "6.0.2"),
            (LspLanguage::Kotlin, "kotlin-lsp 0.1.0"),
        ] {
            let script = format!(
                "#!/bin/sh\nif [ \"$1\" != \"--version\" ]; then\n  exit 99\nfi\necho \"{expected}\"\n"
            );
            let stub = write_stub_binary(&bin_dir, lang.server_name(), &script);
            let probed = probe_binary_compatibility(lang, &stub, None);
            assert_eq!(probed, Ok(Some(expected.to_string())));
        }

        let broken_rustup = write_stub_binary(
            &bin_dir,
            "rust-analyzer-broken",
            "#!/bin/sh\necho \"error: unknown binary 'rust-analyzer' in official toolchain\" >&2\nexit 1\n",
        );
        let broken = probe_binary_compatibility(LspLanguage::Rust, &broken_rustup, None);
        assert_eq!(broken, Err("broken_rustup_proxy".to_string()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r06_platform_predicate_and_availability_priority_table() {
        use af_protocol::feature_discovery::{LspInstallMode, LspUnavailableCode};

        assert!(is_platform_supported_for_os(LspLanguage::Swift, true));
        assert!(!is_platform_supported_for_os(LspLanguage::Swift, false));
        assert!(is_platform_supported_for_os(LspLanguage::Rust, false));
        assert!(is_platform_supported_for_os(LspLanguage::TypeScript, false));
        assert!(is_platform_supported_for_os(LspLanguage::Kotlin, false));

        let swift_non_macos = resolve_server_availability(ServerAvailabilityInput {
            platform_supported: false,
            manager_enabled: false,
            class_b_off: true,
            lsp_off: true,
            required_runtime_present: false,
            runtime_available: false,
            direct_install_supported: false,
            direct_download_enabled: true,
            installed: true,
            compatibility: CompatibilityState::Compatible,
        });
        assert!(!swift_non_macos.platform_supported);
        assert!(!swift_non_macos.query_available);
        assert!(!swift_non_macos.direct_download_enabled);
        assert_eq!(swift_non_macos.install_mode, LspInstallMode::Unsupported);
        assert_eq!(
            swift_non_macos.unavailable_code,
            Some(LspUnavailableCode::UnsupportedPlatform)
        );

        let class_b_disabled = resolve_server_availability(ServerAvailabilityInput {
            platform_supported: true,
            manager_enabled: false,
            class_b_off: true,
            lsp_off: true,
            required_runtime_present: false,
            runtime_available: true,
            direct_install_supported: true,
            direct_download_enabled: true,
            installed: false,
            compatibility: CompatibilityState::NotInstalled,
        });
        assert_eq!(class_b_disabled.install_mode, LspInstallMode::Disabled);
        assert_eq!(
            class_b_disabled.unavailable_code,
            Some(LspUnavailableCode::ClassBOff)
        );

        let lsp_off = resolve_server_availability(ServerAvailabilityInput {
            platform_supported: true,
            manager_enabled: false,
            class_b_off: false,
            lsp_off: true,
            required_runtime_present: false,
            runtime_available: true,
            direct_install_supported: true,
            direct_download_enabled: true,
            installed: false,
            compatibility: CompatibilityState::NotInstalled,
        });
        assert_eq!(lsp_off.unavailable_code, Some(LspUnavailableCode::LspOff));

        let missing_runtime = resolve_server_availability(ServerAvailabilityInput {
            platform_supported: true,
            manager_enabled: true,
            class_b_off: false,
            lsp_off: false,
            required_runtime_present: true,
            runtime_available: false,
            direct_install_supported: false,
            direct_download_enabled: true,
            installed: false,
            compatibility: CompatibilityState::NotInstalled,
        });
        assert_eq!(missing_runtime.install_mode, LspInstallMode::Manual);
        assert_eq!(
            missing_runtime.unavailable_code,
            Some(LspUnavailableCode::MissingRuntime)
        );

        let direct_ready = resolve_server_availability(ServerAvailabilityInput {
            platform_supported: true,
            manager_enabled: true,
            class_b_off: false,
            lsp_off: false,
            required_runtime_present: false,
            runtime_available: true,
            direct_install_supported: true,
            direct_download_enabled: true,
            installed: false,
            compatibility: CompatibilityState::NotInstalled,
        });
        assert_eq!(direct_ready.install_mode, LspInstallMode::Direct);
        assert_eq!(
            direct_ready.unavailable_code,
            Some(LspUnavailableCode::NotInstalled)
        );

        let manual_no_consent = resolve_server_availability(ServerAvailabilityInput {
            platform_supported: true,
            manager_enabled: true,
            class_b_off: false,
            lsp_off: false,
            required_runtime_present: false,
            runtime_available: true,
            direct_install_supported: true,
            direct_download_enabled: false,
            installed: false,
            compatibility: CompatibilityState::NotInstalled,
        });
        assert_eq!(manual_no_consent.install_mode, LspInstallMode::Manual);
        assert_eq!(
            manual_no_consent.unavailable_code,
            Some(LspUnavailableCode::NetworkDownloadNotConfigured)
        );

        let installed_ok = resolve_server_availability(ServerAvailabilityInput {
            platform_supported: true,
            manager_enabled: true,
            class_b_off: false,
            lsp_off: false,
            required_runtime_present: false,
            runtime_available: true,
            direct_install_supported: true,
            direct_download_enabled: false,
            installed: true,
            compatibility: CompatibilityState::Compatible,
        });
        assert!(installed_ok.query_available);
        assert_eq!(installed_ok.install_mode, LspInstallMode::Manual);
        assert_eq!(installed_ok.unavailable_code, None);

        let incompatible_direct = resolve_server_availability(ServerAvailabilityInput {
            platform_supported: true,
            manager_enabled: true,
            class_b_off: false,
            lsp_off: false,
            required_runtime_present: false,
            runtime_available: true,
            direct_install_supported: true,
            direct_download_enabled: true,
            installed: true,
            compatibility: CompatibilityState::Incompatible,
        });
        assert!(!incompatible_direct.query_available);
        assert_eq!(incompatible_direct.install_mode, LspInstallMode::Direct);
        assert_eq!(
            incompatible_direct.unavailable_code,
            Some(LspUnavailableCode::Incompatible)
        );

        let incompatible_manual = resolve_server_availability(ServerAvailabilityInput {
            platform_supported: true,
            manager_enabled: true,
            class_b_off: false,
            lsp_off: false,
            required_runtime_present: false,
            runtime_available: true,
            direct_install_supported: true,
            direct_download_enabled: false,
            installed: true,
            compatibility: CompatibilityState::Incompatible,
        });
        assert!(!incompatible_manual.query_available);
        assert_eq!(incompatible_manual.install_mode, LspInstallMode::Manual);
        assert_eq!(
            incompatible_manual.unavailable_code,
            Some(LspUnavailableCode::Incompatible)
        );
    }
}
