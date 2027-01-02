use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_protocol::{
    ChunkedEvidenceHeader, EvidenceUploadReservation, FixedMacExecutor,
    HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES, HYBRID_EVIDENCE_MAX_TOTAL_BYTES, OwnerApprovedPlan,
    SignedGitBundleManifest, SignedWorkerCapabilities, WorkerNodeRole, WorkerTaskLease,
    validate_artifact_rel_path, validate_lower_sha256,
};
use af_remote_secure::IdentityPublicKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

use crate::executor::QaVerdict;
use crate::hybrid_auth::{
    HybridAuthError, HybridTrustRoots, ObservedGitBundle, PinnedCoordinatorHostKey,
    PinnedOwnerDeviceKey, VerifiedHybridLease, verify_dual_signed_task_lease,
    verify_signed_git_bundle_manifest,
};
use crate::hybrid_executor::{
    ActiveLeaseState, AdmissionError, FixedExecutorCommandSpec, HybridCapabilityScheduler,
    HybridExecutionOutcome, HybridExecutionReport, IsolatedBundleExecutor, IsolatedExecutorError,
    LeaseIdentityBinding, MacSleepAdmissionGuard, MobileQaEvidenceBinding,
    PersistedActiveLeaseRecord, PinnedWorkerNodeKey, PlanSliceRequirement, PowerState,
    PreparedHybridExecution, SandboxLevel, ScheduledAssignment, SchedulerError,
    TrustedNodeTrustCheck, WorkerNodeRegistration, assert_not_af_run_done,
    fixed_executor_command_spec,
};
use crate::journal::{
    JobJournal, JournalEntry, JournalError, JournalState, coordinator_journal_dir_name,
};
use crate::transport::{
    ActiveLeaseEvidenceGuard, ActiveLeaseEvidenceSnapshot, EvidenceGuardError,
    VerifiedEvidenceUpload,
};

pub type SleepEventHook = Arc<dyn Fn(PowerState) + Send + Sync>;

pub const HYBRID_RUNTIME_STATE_FILE: &str = "runtime-state.json";
pub const HYBRID_TRUST_STORE_FILE: &str = "trust-store.json";
pub const HYBRID_RUNTIME_LOCK_FILE: &str = "hybrid-runtime.lock";
pub const HYBRID_TRUST_LOCK_FILE: &str = "hybrid-trust.lock";

const SANDBOX_EXEC_BIN: &str = "/usr/bin/sandbox-exec";
const SAFE_FIXED_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
const AUTHORITY_POLL_INTERVAL: Duration = Duration::from_millis(50);
const SLEEP_DRIFT_TOLERANCE_MS: u64 = 5_000;

pub type AuthorityCheckFn<'a> = &'a (dyn Fn() -> Result<(), HybridRuntimeError> + Sync);

#[derive(Clone, Copy)]
pub struct FixedCommandContext<'a> {
    pub sandbox_level: SandboxLevel,
    pub target_device_id: &'a str,
    pub app_qa_run_id: &'a str,
    pub expected_suite_version: Option<&'a str>,
    pub authority_check: Option<AuthorityCheckFn<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedCommandOutput {
    pub verdict: QaVerdict,
    pub exit_code: Option<i32>,
    pub mobile_qa_binding: Option<MobileQaEvidenceBinding>,
    pub qa_summary_sha256: Option<String>,
}

pub trait FixedCommandRunner: Send + Sync {
    fn run_fixed(
        &self,
        spec: FixedExecutorCommandSpec,
        workdir: &Path,
        prepared: &PreparedHybridExecution,
        ctx: FixedCommandContext<'_>,
    ) -> Result<FixedCommandOutput, HybridRuntimeError>;
}

struct IsolatedTempDir {
    path: PathBuf,
}

impl IsolatedTempDir {
    fn create(prefix: &str) -> Result<Self, HybridRuntimeError> {
        let base = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        ensure_private_dir(&base)?;
        Ok(Self { path: base })
    }
}

impl Drop for IsolatedTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn check_ssh_dir_no_private_identity(ssh_dir: &Path) -> Result<(), HybridRuntimeError> {
    let meta = match fs::symlink_metadata(ssh_dir) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                "cannot inspect .ssh: {err}"
            )));
        }
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(HybridRuntimeError::UnsafeExecutionAccount(
            "personal identity material present: .ssh".to_string(),
        ));
    }
    let entries = fs::read_dir(ssh_dir).map_err(|err| {
        HybridRuntimeError::UnsafeExecutionAccount(format!("cannot read .ssh: {err}"))
    })?;
    for entry_res in entries {
        let entry = entry_res.map_err(|err| {
            HybridRuntimeError::UnsafeExecutionAccount(format!("cannot read .ssh entry: {err}"))
        })?;
        let path = entry.path();
        let entry_meta = fs::symlink_metadata(&path).map_err(|err| {
            HybridRuntimeError::UnsafeExecutionAccount(format!("cannot stat .ssh entry: {err}"))
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let name_lower = name.to_ascii_lowercase();
        if entry_meta.file_type().is_symlink() || !entry_meta.is_file() {
            return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                "personal identity material present: .ssh/{name}"
            )));
        }
        let is_safe_public_name = matches!(
            name_lower.as_str(),
            "known_hosts" | "known_hosts.old" | "authorized_keys"
        ) || name_lower.ends_with(".pub");
        if !is_safe_public_name {
            return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                "personal identity material present: .ssh/{name}"
            )));
        }
        if name_lower.ends_with(".pub") {
            let content = fs::read(&path).map_err(|err| {
                HybridRuntimeError::UnsafeExecutionAccount(format!(
                    "cannot inspect .ssh/{name}: {err}"
                ))
            })?;
            let text = String::from_utf8_lossy(&content);
            if text.contains("PRIVATE KEY") {
                return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                    "personal identity material present: .ssh/{name}"
                )));
            }
        }
    }
    Ok(())
}

fn check_gnupg_dir_no_private_identity(gnupg_dir: &Path) -> Result<(), HybridRuntimeError> {
    let meta = match fs::symlink_metadata(gnupg_dir) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                "cannot inspect .gnupg: {err}"
            )));
        }
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(HybridRuntimeError::UnsafeExecutionAccount(
            "personal identity material present: .gnupg".to_string(),
        ));
    }
    let entries = fs::read_dir(gnupg_dir).map_err(|err| {
        HybridRuntimeError::UnsafeExecutionAccount(format!("cannot read .gnupg: {err}"))
    })?;
    for entry_res in entries {
        let entry = entry_res.map_err(|err| {
            HybridRuntimeError::UnsafeExecutionAccount(format!("cannot read .gnupg entry: {err}"))
        })?;
        let path = entry.path();
        let entry_meta = fs::symlink_metadata(&path).map_err(|err| {
            HybridRuntimeError::UnsafeExecutionAccount(format!("cannot stat .gnupg entry: {err}"))
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let name_lower = name.to_ascii_lowercase();
        if entry_meta.file_type().is_symlink() {
            return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                "personal identity material present: .gnupg/{name}"
            )));
        }
        if matches!(
            name_lower.as_str(),
            "private-keys-v1.d" | "openpgp-revocs.d"
        ) {
            if !entry_meta.is_dir() {
                return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                    "personal identity material present: .gnupg/{name}"
                )));
            }
            let mut sub_entries = fs::read_dir(&path).map_err(|err| {
                HybridRuntimeError::UnsafeExecutionAccount(format!(
                    "cannot read .gnupg/{name}: {err}"
                ))
            })?;
            if sub_entries.next().is_some() {
                return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                    "personal identity material present: .gnupg/{name}"
                )));
            }
            continue;
        }
        if name_lower == "secring.gpg"
            || name_lower == "secring.gpg~"
            || name_lower.ends_with(".key")
            || name_lower.ends_with(".sec")
        {
            return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                "personal identity material present: .gnupg/{name}"
            )));
        }
    }
    Ok(())
}

fn check_gh_config_dir_no_identity(home_path: &Path) -> Result<(), HybridRuntimeError> {
    let config_dir = home_path.join(".config");
    match fs::symlink_metadata(&config_dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(HybridRuntimeError::UnsafeExecutionAccount(
                    "personal identity material present: .config".to_string(),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                "cannot inspect .config: {err}"
            )));
        }
    }
    let config_entries = fs::read_dir(&config_dir).map_err(|err| {
        HybridRuntimeError::UnsafeExecutionAccount(format!("cannot read .config: {err}"))
    })?;
    for entry_res in config_entries {
        let entry = entry_res.map_err(|err| {
            HybridRuntimeError::UnsafeExecutionAccount(format!("cannot read .config entry: {err}"))
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.eq_ignore_ascii_case("gh") {
            continue;
        }
        let gh_dir = entry.path();
        let meta = fs::symlink_metadata(&gh_dir).map_err(|err| {
            HybridRuntimeError::UnsafeExecutionAccount(format!(
                "cannot inspect .config/{name}: {err}"
            ))
        })?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                "personal identity material present: .config/{name}"
            )));
        }
        let mut entries = fs::read_dir(&gh_dir).map_err(|err| {
            HybridRuntimeError::UnsafeExecutionAccount(format!("cannot read .config/{name}: {err}"))
        })?;
        if entries.next().is_some() {
            return Err(HybridRuntimeError::UnsafeExecutionAccount(format!(
                "personal identity material present: .config/{name}"
            )));
        }
    }
    Ok(())
}

fn reject_personal_signing_identity() -> Result<(), HybridRuntimeError> {
    if std::env::var_os("SSH_AUTH_SOCK").is_some_and(|v| !v.is_empty()) {
        return Err(HybridRuntimeError::UnsafeExecutionAccount(
            "SSH_AUTH_SOCK is set".to_string(),
        ));
    }
    let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) else {
        return Err(HybridRuntimeError::UnsafeExecutionAccount(
            "HOME is unset or empty".to_string(),
        ));
    };
    let home_path = Path::new(&home);
    check_ssh_dir_no_private_identity(&home_path.join(".ssh"))?;
    check_gnupg_dir_no_private_identity(&home_path.join(".gnupg"))?;
    check_gh_config_dir_no_identity(home_path)?;
    Ok(())
}

fn build_sandbox_deny_profile(home: &Path) -> String {
    let mut home_roots = vec![home.to_path_buf()];
    if let Ok(canonical_home) = fs::canonicalize(home)
        && !canonical_home.as_os_str().is_empty()
        && !home_roots.contains(&canonical_home)
    {
        home_roots.push(canonical_home);
    }
    let mut seen = BTreeSet::new();
    let mut deny_clauses = String::new();
    for root in &home_roots {
        for sub in [".ssh", ".gnupg", ".aws", ".config/gh"] {
            let candidate = root.join(sub);
            let mut targets = vec![candidate.clone()];
            if let Ok(canonical_sub) = fs::canonicalize(&candidate)
                && !canonical_sub.as_os_str().is_empty()
            {
                targets.push(canonical_sub);
            }
            for target in targets {
                let raw = target.to_string_lossy().into_owned();
                if !seen.insert(raw.clone()) {
                    continue;
                }
                let escaped = raw.replace('\\', "\\\\").replace('"', "\\\"");
                deny_clauses.push_str(&format!(" (subpath \"{escaped}\")"));
            }
        }
    }
    format!("(version 1)(allow default)(deny file-read*{deny_clauses})")
}

fn build_isolated_command(
    spec: FixedExecutorCommandSpec,
    workdir: &Path,
    isolated_home: &Path,
    sandbox_level: SandboxLevel,
    real_home: Option<&Path>,
) -> Result<Command, HybridRuntimeError> {
    let mut cmd = if sandbox_level == SandboxLevel::Isolated {
        if !Path::new(SANDBOX_EXEC_BIN).exists() {
            return Err(HybridRuntimeError::IsolationUnavailable(
                "sandbox-exec is required for isolated sandbox level".to_string(),
            ));
        }
        let Some(home) = real_home.filter(|p| !p.as_os_str().is_empty()) else {
            return Err(HybridRuntimeError::IsolationUnavailable(
                "HOME must be set for isolated sandbox level".to_string(),
            ));
        };
        let profile = build_sandbox_deny_profile(home);
        let mut c = Command::new(SANDBOX_EXEC_BIN);
        c.arg("-p").arg(profile).arg(spec.program);
        c
    } else {
        Command::new(spec.program)
    };
    cmd.current_dir(workdir).args(spec.args).env_clear();
    cmd.env("PATH", SAFE_FIXED_PATH)
        .env("HOME", isolated_home)
        .env("TMPDIR", isolated_home)
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "/usr/bin/false");
    if sandbox_level == SandboxLevel::Standard {
        for key in [
            "DEVELOPER_DIR",
            "ANDROID_HOME",
            "ANDROID_SDK_ROOT",
            "JAVA_HOME",
        ] {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
    } else {
        cmd.env("CARGO_HOME", isolated_home.join("cargo"));
    }
    Ok(cmd)
}

fn kill_child_process_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let pgid = child.id();
        let _ = Command::new("/bin/kill")
            .args(["-9", &format!("-{pgid}")])
            .env_clear()
            .env("PATH", SAFE_FIXED_PATH)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn spawn_and_poll_with_authority(
    mut cmd: Command,
    program: &'static str,
    authority_check: Option<AuthorityCheckFn<'_>>,
) -> Result<std::process::ExitStatus, HybridRuntimeError> {
    cmd.stdin(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|err| HybridRuntimeError::CommandIo {
        program,
        detail: err.to_string(),
    })?;
    loop {
        if let Some(check) = authority_check
            && let Err(err) = check()
        {
            kill_child_process_group(&mut child);
            return Err(err);
        }
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => std::thread::sleep(AUTHORITY_POLL_INTERVAL),
            Err(err) => {
                kill_child_process_group(&mut child);
                return Err(HybridRuntimeError::CommandIo {
                    program,
                    detail: err.to_string(),
                });
            }
        }
    }
}

fn parse_mobile_qa_binding_from_summary_json(
    raw: &str,
    expected_run_id: &str,
    expected_device_id: &str,
    expected_suite_version: &str,
) -> Result<MobileQaEvidenceBinding, HybridRuntimeError> {
    let value: serde_json::Value = serde_json::from_str(raw)
        .map_err(|err| HybridRuntimeError::StateParse(format!("invalid qa summary json: {err}")))?;
    let Some(obj) = value.as_object() else {
        return Err(HybridRuntimeError::StateParse(
            "qa summary json must be an object".to_string(),
        ));
    };
    let get_str = |key: &str| {
        obj.get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let artifact_sha256 = get_str("artifactSha256").ok_or(HybridRuntimeError::Executor(
        IsolatedExecutorError::MissingMobileQaBinding,
    ))?;
    let installed_bundle_sha256 = get_str("installedSha256")
        .or_else(|| get_str("installedBundleSha256"))
        .ok_or(HybridRuntimeError::Executor(
            IsolatedExecutorError::MissingMobileQaBinding,
        ))?;
    let actual_run_id = get_str("runId").ok_or(HybridRuntimeError::Executor(
        IsolatedExecutorError::MissingMobileQaBinding,
    ))?;
    let dedicated_device_id = obj
        .get("devices")
        .and_then(serde_json::Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(serde_json::Value::as_object)
        .and_then(|d| d.get("id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| get_str("deviceId"))
        .ok_or(HybridRuntimeError::Executor(
            IsolatedExecutorError::MissingMobileQaBinding,
        ))?;
    let suite_version = get_str("suiteVersion").ok_or(HybridRuntimeError::Executor(
        IsolatedExecutorError::MissingMobileQaBinding,
    ))?;
    if actual_run_id != expected_run_id {
        return Err(HybridRuntimeError::MobileQaRunIdMismatch {
            expected_run_id: expected_run_id.to_string(),
            actual_run_id,
        });
    }
    let binding = MobileQaEvidenceBinding {
        artifact_sha256,
        installed_bundle_sha256,
        actual_run_id,
        dedicated_device_id,
        suite_version,
    };
    crate::hybrid_executor::validate_mobile_qa_binding(
        &binding,
        expected_device_id,
        expected_suite_version,
    )?;
    Ok(binding)
}

fn clear_stale_qa_summary(summary_path: &Path) -> Result<(), HybridRuntimeError> {
    match fs::symlink_metadata(summary_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(HybridRuntimeError::UnsafePath(
                    summary_path.display().to_string(),
                ));
            }
            fs::remove_file(summary_path).map_err(|err| {
                HybridRuntimeError::StateIo(format!("failed to clear stale qa summary: {err}"))
            })?;
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(HybridRuntimeError::StateIo(format!(
            "failed to stat qa summary: {err}"
        ))),
    }
}

fn read_qa_summary_output(
    summary_path: &Path,
    verdict: QaVerdict,
    ctx: FixedCommandContext<'_>,
) -> Result<(Option<MobileQaEvidenceBinding>, Option<String>), HybridRuntimeError> {
    match fs::symlink_metadata(summary_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(HybridRuntimeError::UnsafePath(
                    summary_path.display().to_string(),
                ));
            }
            let raw_bytes = fs::read(summary_path).map_err(|err| {
                HybridRuntimeError::StateIo(format!("failed to read qa summary: {err}"))
            })?;
            let summary_sha = af_redact::sha256_hex(&raw_bytes);
            let binding = if verdict == QaVerdict::Pass {
                if let Some(expected_suite) = ctx.expected_suite_version {
                    let raw = std::str::from_utf8(&raw_bytes).map_err(|err| {
                        HybridRuntimeError::StateParse(format!("invalid qa summary utf8: {err}"))
                    })?;
                    Some(parse_mobile_qa_binding_from_summary_json(
                        raw,
                        ctx.app_qa_run_id,
                        ctx.target_device_id,
                        expected_suite,
                    )?)
                } else {
                    None
                }
            } else {
                None
            };
            Ok((binding, Some(summary_sha)))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(HybridRuntimeError::MissingRequiredEvidence(
                "summary.json (runner execution output)".to_string(),
            ))
        }
        Err(err) => Err(HybridRuntimeError::StateIo(format!(
            "failed to stat qa summary: {err}"
        ))),
    }
}

#[derive(Debug, Default)]
pub struct StdFixedCommandRunner;

impl FixedCommandRunner for StdFixedCommandRunner {
    fn run_fixed(
        &self,
        spec: FixedExecutorCommandSpec,
        workdir: &Path,
        _prepared: &PreparedHybridExecution,
        ctx: FixedCommandContext<'_>,
    ) -> Result<FixedCommandOutput, HybridRuntimeError> {
        reject_personal_signing_identity()?;
        let summary_path = workdir.join("summary.json");
        if spec.executor.is_qa_executor() {
            clear_stale_qa_summary(&summary_path)?;
        }
        let real_home = std::env::var_os("HOME").map(PathBuf::from);
        let isolated_home = IsolatedTempDir::create("af-hybrid-sandbox")?;
        if ctx.sandbox_level != SandboxLevel::Standard {
            ensure_private_dir(&isolated_home.path.join("cargo"))?;
        }
        let cmd = build_isolated_command(
            spec,
            workdir,
            &isolated_home.path,
            ctx.sandbox_level,
            real_home.as_deref(),
        )?;
        let status = spawn_and_poll_with_authority(cmd, spec.program, ctx.authority_check)?;
        let exit_code = status.code();
        let verdict = if status.success() {
            QaVerdict::Pass
        } else {
            QaVerdict::Fail
        };
        let (mobile_qa_binding, qa_summary_sha256) = if spec.executor.is_qa_executor() {
            read_qa_summary_output(&summary_path, verdict, ctx)?
        } else {
            (None, None)
        };
        Ok(FixedCommandOutput {
            verdict,
            exit_code,
            mobile_qa_binding,
            qa_summary_sha256,
        })
    }
}

#[derive(Debug, Error)]
pub enum HybridRuntimeError {
    #[error(transparent)]
    Auth(#[from] HybridAuthError),
    #[error(transparent)]
    Scheduler(#[from] SchedulerError),
    #[error(transparent)]
    Admission(#[from] AdmissionError),
    #[error(transparent)]
    Executor(#[from] IsolatedExecutorError),
    #[error(transparent)]
    Journal(#[from] JournalError),
    #[error(transparent)]
    Evidence(#[from] EvidenceGuardError),
    #[error("fixed command execution failed for {program}: {detail}")]
    CommandIo {
        program: &'static str,
        detail: String,
    },
    #[error("assigned node {assigned_node_id} does not match expected node {expected_node_id}")]
    NodeAssignmentMismatch {
        expected_node_id: String,
        assigned_node_id: String,
    },
    #[error("assigned slice {assigned_slice_id} does not match lease slice {lease_slice_id}")]
    SliceAssignmentMismatch {
        lease_slice_id: String,
        assigned_slice_id: String,
    },
    #[error(
        "assigned executor {assigned_executor:?} does not match lease executor {lease_executor:?}"
    )]
    ExecutorAssignmentMismatch {
        lease_executor: FixedMacExecutor,
        assigned_executor: Option<FixedMacExecutor>,
    },
    #[error("assigned role {assigned_role:?} does not match lease role {lease_role:?}")]
    RoleAssignmentMismatch {
        lease_role: WorkerNodeRole,
        assigned_role: WorkerNodeRole,
    },
    #[error(
        "mobile qa actual run id {actual_run_id} does not match expected run id {expected_run_id}"
    )]
    MobileQaRunIdMismatch {
        expected_run_id: String,
        actual_run_id: String,
    },
    #[error("evidence chunk arithmetic overflow")]
    EvidenceOverflow,
    #[error("hybrid runtime state i/o error: {0}")]
    StateIo(String),
    #[error("hybrid runtime state parse error: {0}")]
    StateParse(String),
    #[error("invalid hex encoding for field {0}")]
    InvalidHex(String),
    #[error("trust store missing in state dir: {0}")]
    TrustStoreMissing(String),
    #[error("trust store invalid: {0}")]
    TrustStoreInvalid(String),
    #[error("node {0} is not approved in local trust store")]
    NodeNotApproved(String),
    #[error("auth session is missing or revoked")]
    AuthSessionInactive,
    #[error("insecure permissions {mode:#o} on {path}")]
    InsecurePermissions { path: String, mode: u32 },
    #[error("unsafe symlink or non-directory path: {0}")]
    UnsafePath(String),
    #[error("failed to acquire state dir lock: {0}")]
    LockFailed(String),
    #[error("unsafe execution account: {0}")]
    UnsafeExecutionAccount(String),
    #[error("execution isolation unavailable: {0}")]
    IsolationUnavailable(String),
    #[error("missing required qa evidence: {0}")]
    MissingRequiredEvidence(String),
    #[error("duplicate evidence relative path: {0}")]
    DuplicateEvidencePath(String),
    #[error("uploaded summary.json digest mismatch: expected {expected}, got {actual}")]
    EvidenceSummaryMismatch { expected: String, actual: String },
    #[error("uploaded summary.json binding mismatch: {0}")]
    EvidenceBindingMismatch(String),
    #[error("host sleep jump detected during execution")]
    HostSleepDetected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HybridPersistedState {
    pub power_state: PowerState,
    pub connection_generation: u64,
    pub committed_evidence_bytes: u64,
    #[serde(default)]
    pub active_lease_ids: Vec<String>,
    #[serde(default)]
    pub active_leases: Vec<PersistedActiveLeaseRecord>,
    #[serde(default)]
    pub invalidated_leases: Vec<String>,
}

impl Default for HybridPersistedState {
    fn default() -> Self {
        Self {
            power_state: PowerState::Awake,
            connection_generation: 1,
            committed_evidence_bytes: 0,
            active_lease_ids: Vec::new(),
            active_leases: Vec::new(),
            invalidated_leases: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HybridStatusReport {
    pub state_dir: String,
    pub state_present: bool,
    pub power_state: PowerState,
    pub connection_generation: u64,
    pub committed_evidence_bytes: u64,
    pub active_lease_ids: Vec<String>,
    pub coordinator_dirs: usize,
    pub journal_total: usize,
    pub journal_counts: BTreeMap<String, usize>,
    pub fixed_executors: Vec<String>,
}

fn default_sandbox_level() -> SandboxLevel {
    SandboxLevel::Strict
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrustedNodeEntry {
    pub node_id: String,
    pub role: WorkerNodeRole,
    pub host_key_epoch: u64,
    pub public_key_hex: String,
    pub approved: bool,
    #[serde(default)]
    pub allowed_permission_scopes: Vec<String>,
    #[serde(default)]
    pub approved_model: Option<String>,
    #[serde(default = "default_sandbox_level")]
    pub sandbox_level: SandboxLevel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrustedOwnerDeviceEntry {
    pub owner_device_id: String,
    pub owner_key_epoch: u64,
    pub public_key_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrustedCoordinatorHostEntry {
    pub coordinator_host_id: String,
    pub host_key_epoch: u64,
    pub public_key_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalAuthSessionState {
    pub auth_session_id: String,
    pub node_id: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HybridTrustStore {
    pub local_node_id: String,
    pub expected_node_role: WorkerNodeRole,
    pub expected_project_id: String,
    pub current_estop_epoch: u64,
    pub owner_device: TrustedOwnerDeviceEntry,
    pub coordinator_host: TrustedCoordinatorHostEntry,
    pub approved_nodes: Vec<TrustedNodeEntry>,
    #[serde(default)]
    pub expected_suite_versions: BTreeMap<String, String>,
    pub auth_session: LocalAuthSessionState,
}

impl HybridTrustStore {
    pub fn validate(&self) -> Result<(), HybridRuntimeError> {
        if self.local_node_id.trim().is_empty() {
            return Err(HybridRuntimeError::TrustStoreInvalid(
                "localNodeId is required".to_string(),
            ));
        }
        if self.expected_project_id.trim().is_empty() {
            return Err(HybridRuntimeError::TrustStoreInvalid(
                "expectedProjectId is required".to_string(),
            ));
        }
        if self.owner_device.owner_device_id.trim().is_empty() {
            return Err(HybridRuntimeError::TrustStoreInvalid(
                "ownerDevice.ownerDeviceId is required".to_string(),
            ));
        }
        if self.owner_device.owner_key_epoch < 1 {
            return Err(HybridRuntimeError::TrustStoreInvalid(
                "ownerDevice.ownerKeyEpoch must be >= 1".to_string(),
            ));
        }
        if self.coordinator_host.coordinator_host_id.trim().is_empty() {
            return Err(HybridRuntimeError::TrustStoreInvalid(
                "coordinatorHost.coordinatorHostId is required".to_string(),
            ));
        }
        if self.coordinator_host.host_key_epoch < 1 {
            return Err(HybridRuntimeError::TrustStoreInvalid(
                "coordinatorHost.hostKeyEpoch must be >= 1".to_string(),
            ));
        }
        let owner_pk = parse_pubkey_hex(
            &self.owner_device.public_key_hex,
            "ownerDevice.publicKeyHex",
        )?;
        let coord_pk = parse_pubkey_hex(
            &self.coordinator_host.public_key_hex,
            "coordinatorHost.publicKeyHex",
        )?;
        if owner_pk.ct_eq(&coord_pk) {
            return Err(HybridRuntimeError::Auth(
                HybridAuthError::OwnerKeyEqualsPmHostKey,
            ));
        }
        let mut seen_nodes = BTreeSet::new();
        for node in &self.approved_nodes {
            if node.node_id.trim().is_empty() {
                return Err(HybridRuntimeError::TrustStoreInvalid(
                    "approvedNodes.nodeId is required".to_string(),
                ));
            }
            if !seen_nodes.insert(node.node_id.as_str()) {
                return Err(HybridRuntimeError::TrustStoreInvalid(format!(
                    "duplicate nodeId in approvedNodes: {}",
                    node.node_id
                )));
            }
            if node.host_key_epoch < 1 {
                return Err(HybridRuntimeError::TrustStoreInvalid(format!(
                    "approvedNodes.hostKeyEpoch must be >= 1 for {}",
                    node.node_id
                )));
            }
            parse_pubkey_hex(&node.public_key_hex, "approvedNodes.publicKeyHex")?;
            let mut seen_scopes = BTreeSet::new();
            for scope in &node.allowed_permission_scopes {
                if scope.trim().is_empty()
                    || scope.trim() != scope
                    || scope.bytes().any(|b| b.is_ascii_control())
                {
                    return Err(HybridRuntimeError::TrustStoreInvalid(format!(
                        "invalid allowedPermissionScopes entry for {}",
                        node.node_id
                    )));
                }
                if !seen_scopes.insert(scope.as_str()) {
                    return Err(HybridRuntimeError::TrustStoreInvalid(format!(
                        "duplicate allowedPermissionScopes entry for {}",
                        node.node_id
                    )));
                }
            }
            if let Some(ref model) = node.approved_model
                && (model.trim().is_empty()
                    || model.trim() != model
                    || model.bytes().any(|b| b.is_ascii_control()))
            {
                return Err(HybridRuntimeError::TrustStoreInvalid(format!(
                    "invalid approvedModel for {}",
                    node.node_id
                )));
            }
        }
        for (exec_key, suite_ver) in &self.expected_suite_versions {
            if exec_key.trim().is_empty()
                || suite_ver.trim().is_empty()
                || suite_ver.trim() != suite_ver
                || suite_ver.bytes().any(|b| b.is_ascii_control())
            {
                return Err(HybridRuntimeError::TrustStoreInvalid(
                    "expectedSuiteVersions contains invalid entry".to_string(),
                ));
            }
        }
        if self.auth_session.auth_session_id.trim().is_empty()
            || self.auth_session.node_id.trim().is_empty()
        {
            return Err(HybridRuntimeError::TrustStoreInvalid(
                "authSession requires non-empty authSessionId and nodeId".to_string(),
            ));
        }
        Ok(())
    }

    pub fn local_approved_node(&self) -> Result<&TrustedNodeEntry, HybridRuntimeError> {
        let entry = self
            .approved_nodes
            .iter()
            .find(|n| n.node_id == self.local_node_id)
            .ok_or_else(|| HybridRuntimeError::NodeNotApproved(self.local_node_id.clone()))?;
        if !entry.approved || entry.role != self.expected_node_role {
            return Err(HybridRuntimeError::NodeNotApproved(
                self.local_node_id.clone(),
            ));
        }
        Ok(entry)
    }

    pub fn resolve_trust_roots(&self) -> Result<HybridTrustRoots, HybridRuntimeError> {
        self.validate()?;
        let _ = self.local_approved_node()?;
        Ok(HybridTrustRoots {
            expected_node_id: self.local_node_id.clone(),
            expected_node_role: self.expected_node_role,
            expected_project_id: self.expected_project_id.clone(),
            current_estop_epoch: self.current_estop_epoch,
            owner_device: PinnedOwnerDeviceKey {
                owner_device_id: self.owner_device.owner_device_id.clone(),
                owner_key_epoch: self.owner_device.owner_key_epoch,
                public_key: parse_pubkey_hex(
                    &self.owner_device.public_key_hex,
                    "ownerDevice.publicKeyHex",
                )?,
            },
            coordinator_host: PinnedCoordinatorHostKey {
                coordinator_host_id: self.coordinator_host.coordinator_host_id.clone(),
                host_key_epoch: self.coordinator_host.host_key_epoch,
                public_key: parse_pubkey_hex(
                    &self.coordinator_host.public_key_hex,
                    "coordinatorHost.publicKeyHex",
                )?,
            },
        })
    }

    pub fn expected_suite_version_for(&self, executor: FixedMacExecutor) -> Option<&str> {
        self.expected_suite_versions
            .get(executor.as_str())
            .map(String::as_str)
    }

    pub fn rotate_auth_session(
        &mut self,
        new_session_id: String,
        node_id: Option<String>,
    ) -> Result<(), HybridRuntimeError> {
        if new_session_id.trim().is_empty() {
            return Err(HybridRuntimeError::TrustStoreInvalid(
                "new authSessionId must be non-empty".to_string(),
            ));
        }
        let target_node = node_id.unwrap_or_else(|| self.local_node_id.clone());
        if target_node.trim().is_empty() {
            return Err(HybridRuntimeError::TrustStoreInvalid(
                "nodeId must be non-empty".to_string(),
            ));
        }
        self.auth_session = LocalAuthSessionState {
            auth_session_id: new_session_id,
            node_id: target_node,
            active: true,
        };
        Ok(())
    }

    pub fn revoke_auth_session(&mut self) {
        self.auth_session.active = false;
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HybridEvidencePayloadInput {
    pub upload_id: String,
    pub rel_path: String,
    pub content_type: String,
    pub bytes_hex: String,
    pub expected_sha256: String,
    pub available_free_bytes: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HybridExecInput {
    pub capabilities: SignedWorkerCapabilities,
    pub online: bool,
    pub power_state: PowerState,
    pub repo_id: String,
    pub commit_sha: String,
    pub plan: OwnerApprovedPlan,
    pub lease: WorkerTaskLease,
    pub slice_requirement: PlanSliceRequirement,
    pub bundle_manifest: SignedGitBundleManifest,
    pub bundle_bytes_hex: String,
    pub observed_commit_sha: String,
    pub observed_changed_paths: Vec<String>,
    pub target_device_id: String,
    pub request_id: String,
    pub platform: String,
    pub attempt: i64,
    pub lease_epoch: u64,
    pub connection_generation: u64,
    #[serde(default)]
    pub evidence_payloads: Vec<HybridEvidencePayloadInput>,
}

pub(crate) fn decode_hex(raw: &str, field: &'static str) -> Result<Vec<u8>, HybridRuntimeError> {
    if !raw.len().is_multiple_of(2) {
        return Err(HybridRuntimeError::InvalidHex(field.to_string()));
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i < bytes.len() {
        let hi = (bytes[i] as char)
            .to_digit(16)
            .ok_or_else(|| HybridRuntimeError::InvalidHex(field.to_string()))?;
        let lo = (bytes[i + 1] as char)
            .to_digit(16)
            .ok_or_else(|| HybridRuntimeError::InvalidHex(field.to_string()))?;
        out.push(((hi << 4) | lo) as u8);
        i += 2;
    }
    Ok(out)
}

pub(crate) fn parse_pubkey_hex(
    raw: &str,
    field: &'static str,
) -> Result<IdentityPublicKey, HybridRuntimeError> {
    let bytes = decode_hex(raw, field)?;
    IdentityPublicKey::from_bytes(&bytes)
        .map_err(|_| HybridRuntimeError::InvalidHex(field.to_string()))
}

impl HybridExecInput {
    pub fn into_runtime_parts(
        self,
        trust_store: &HybridTrustStore,
    ) -> Result<
        (
            PinnedWorkerNodeKey,
            WorkerNodeRegistration,
            HybridRuntimeRequest,
        ),
        HybridRuntimeError,
    > {
        let roots = trust_store.resolve_trust_roots()?;
        let local_node = trust_store.local_approved_node()?;
        let local_pk = parse_pubkey_hex(&local_node.public_key_hex, "approvedNodes.publicKeyHex")?;
        let pinned_key = PinnedWorkerNodeKey {
            node_id: local_node.node_id.clone(),
            host_key_epoch: local_node.host_key_epoch,
            public_key: local_pk,
        };
        let registration = WorkerNodeRegistration {
            node_id: local_node.node_id.clone(),
            role: local_node.role,
            host_key_epoch: local_node.host_key_epoch,
            public_key: local_pk,
            capabilities: self.capabilities,
            allowed_permission_scopes: local_node.allowed_permission_scopes.clone(),
            online: self.online,
            power_state: self.power_state,
            repo_id: self.repo_id,
            commit_sha: self.commit_sha,
            sandbox_level: local_node.sandbox_level,
            approved_model: local_node.approved_model.clone(),
        };
        let expected_suite_version = trust_store
            .expected_suite_version_for(self.lease.executor)
            .map(str::to_string);
        let bundle_bytes = decode_hex(&self.bundle_bytes_hex, "bundleBytesHex")?;
        let mut evidence_payloads = Vec::with_capacity(self.evidence_payloads.len());
        for p in self.evidence_payloads {
            validate_lower_sha256(&p.expected_sha256, "evidencePayloads.expectedSha256")
                .map_err(|_| HybridRuntimeError::InvalidHex("expectedSha256".to_string()))?;
            evidence_payloads.push(HybridEvidencePayload {
                upload_id: p.upload_id,
                rel_path: p.rel_path,
                content_type: p.content_type,
                bytes: decode_hex(&p.bytes_hex, "evidencePayloads.bytesHex")?,
                expected_sha256: p.expected_sha256,
                available_free_bytes: p.available_free_bytes,
            });
        }
        let req = HybridRuntimeRequest {
            roots,
            expected_suite_version,
            plan: self.plan,
            lease: self.lease,
            slice_requirement: self.slice_requirement,
            bundle_manifest: self.bundle_manifest,
            bundle_bytes,
            observed_commit_sha: self.observed_commit_sha,
            observed_changed_paths: self.observed_changed_paths,
            target_device_id: self.target_device_id,
            request_id: self.request_id,
            platform: self.platform,
            attempt: self.attempt,
            lease_epoch: self.lease_epoch,
            connection_generation: self.connection_generation,
            evidence_payloads,
        };
        Ok((pinned_key, registration, req))
    }
}

pub fn ensure_private_dir(path: &Path) -> Result<(), HybridRuntimeError> {
    if matches!(fs::symlink_metadata(path), Err(ref err) if err.kind() == std::io::ErrorKind::NotFound)
    {
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(HybridRuntimeError::StateIo(err.to_string())),
        }
    }
    let meta =
        fs::symlink_metadata(path).map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(HybridRuntimeError::UnsafePath(path.display().to_string()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o7777;
        if mode != 0o700 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o700))
                .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
        }
        let after = fs::symlink_metadata(path)
            .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?
            .permissions()
            .mode()
            & 0o7777;
        if after != 0o700 {
            return Err(HybridRuntimeError::InsecurePermissions {
                path: path.display().to_string(),
                mode: after,
            });
        }
    }
    Ok(())
}

pub(crate) fn verify_private_file(path: &Path) -> Result<(), HybridRuntimeError> {
    let meta =
        fs::symlink_metadata(path).map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(HybridRuntimeError::UnsafePath(path.display().to_string()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o7777;
        if mode != 0o600 {
            return Err(HybridRuntimeError::InsecurePermissions {
                path: path.display().to_string(),
                mode,
            });
        }
    }
    Ok(())
}

fn write_private_atomic(
    state_dir: &Path,
    file_name: &str,
    tmp_prefix: &str,
    payload: &[u8],
) -> Result<PathBuf, HybridRuntimeError> {
    ensure_private_dir(state_dir)?;
    let path = state_dir.join(file_name);
    let tmp_path = state_dir.join(format!("{tmp_prefix}{}", Uuid::new_v4()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(&tmp_path)
        .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
    if let Err(err) = file.write_all(payload).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp_path);
        return Err(HybridRuntimeError::StateIo(err.to_string()));
    }
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600)) {
            let _ = fs::remove_file(&tmp_path);
            return Err(HybridRuntimeError::StateIo(err.to_string()));
        }
    }
    if let Err(err) = fs::rename(&tmp_path, &path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(HybridRuntimeError::StateIo(err.to_string()));
    }
    verify_private_file(&path)?;
    Ok(path)
}

fn acquire_named_lock(state_dir: &Path, lock_name: &str) -> Result<File, HybridRuntimeError> {
    ensure_private_dir(state_dir)?;
    let lock_path = state_dir.join(lock_name);
    match fs::symlink_metadata(&lock_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(HybridRuntimeError::UnsafePath(
                    lock_path.display().to_string(),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(HybridRuntimeError::LockFailed(err.to_string())),
    }
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts
        .open(&lock_path)
        .map_err(|err| HybridRuntimeError::LockFailed(err.to_string()))?;
    let meta = fs::symlink_metadata(&lock_path)
        .map_err(|err| HybridRuntimeError::LockFailed(err.to_string()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(HybridRuntimeError::UnsafePath(
            lock_path.display().to_string(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let file_meta = file
            .metadata()
            .map_err(|err| HybridRuntimeError::LockFailed(err.to_string()))?;
        if file_meta.dev() != meta.dev() || file_meta.ino() != meta.ino() {
            return Err(HybridRuntimeError::UnsafePath(
                lock_path.display().to_string(),
            ));
        }
        if (meta.permissions().mode() & 0o7777) != 0o600 {
            fs::set_permissions(&lock_path, fs::Permissions::from_mode(0o600))
                .map_err(|err| HybridRuntimeError::LockFailed(err.to_string()))?;
        }
        let after = fs::symlink_metadata(&lock_path)
            .map_err(|err| HybridRuntimeError::LockFailed(err.to_string()))?
            .permissions()
            .mode()
            & 0o7777;
        if after != 0o600 {
            return Err(HybridRuntimeError::InsecurePermissions {
                path: lock_path.display().to_string(),
                mode: after,
            });
        }
    }
    file.lock()
        .map_err(|err| HybridRuntimeError::LockFailed(err.to_string()))?;
    Ok(file)
}

pub struct StateDirLock {
    _file: File,
}

impl StateDirLock {
    pub fn acquire(state_dir: &Path) -> Result<Self, HybridRuntimeError> {
        let file = acquire_named_lock(state_dir, HYBRID_RUNTIME_LOCK_FILE)?;
        Ok(Self { _file: file })
    }
}

pub struct TrustStoreLock {
    _file: File,
}

impl TrustStoreLock {
    pub fn acquire(state_dir: &Path) -> Result<Self, HybridRuntimeError> {
        let file = acquire_named_lock(state_dir, HYBRID_TRUST_LOCK_FILE)?;
        Ok(Self { _file: file })
    }
}

pub fn load_trust_store(state_dir: &Path) -> Result<HybridTrustStore, HybridRuntimeError> {
    let path = state_dir.join(HYBRID_TRUST_STORE_FILE);
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(HybridRuntimeError::UnsafePath(path.display().to_string()));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(HybridRuntimeError::TrustStoreMissing(
                path.display().to_string(),
            ));
        }
        Err(err) => return Err(HybridRuntimeError::StateIo(err.to_string())),
    }
    verify_private_file(&path)?;
    let raw =
        fs::read_to_string(&path).map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
    let parsed: HybridTrustStore = serde_json::from_str(&raw)
        .map_err(|err| HybridRuntimeError::TrustStoreInvalid(err.to_string()))?;
    parsed.validate()?;
    Ok(parsed)
}

pub fn save_trust_store(
    state_dir: &Path,
    store: &HybridTrustStore,
) -> Result<PathBuf, HybridRuntimeError> {
    store.validate()?;
    let payload = serde_json::to_vec_pretty(store)
        .map_err(|err| HybridRuntimeError::TrustStoreInvalid(err.to_string()))?;
    write_private_atomic(
        state_dir,
        HYBRID_TRUST_STORE_FILE,
        ".tmp-hybrid-trust-",
        &payload,
    )
}

pub fn enroll_trust_store_locked(
    state_dir: &Path,
    store: &HybridTrustStore,
) -> Result<PathBuf, HybridRuntimeError> {
    let _lock = TrustStoreLock::acquire(state_dir)?;
    save_trust_store(state_dir, store)
}

pub fn rotate_trust_store_auth_session_locked(
    state_dir: &Path,
    new_session_id: String,
    node_id: Option<String>,
) -> Result<LocalAuthSessionState, HybridRuntimeError> {
    let _lock = TrustStoreLock::acquire(state_dir)?;
    let mut store = load_trust_store(state_dir)?;
    store.rotate_auth_session(new_session_id, node_id)?;
    save_trust_store(state_dir, &store)?;
    Ok(store.auth_session)
}

pub fn revoke_trust_store_auth_session_locked(
    state_dir: &Path,
) -> Result<LocalAuthSessionState, HybridRuntimeError> {
    let _lock = TrustStoreLock::acquire(state_dir)?;
    let mut store = load_trust_store(state_dir)?;
    store.revoke_auth_session();
    save_trust_store(state_dir, &store)?;
    Ok(store.auth_session)
}

pub fn load_persisted_state(
    state_dir: &Path,
) -> Result<Option<HybridPersistedState>, HybridRuntimeError> {
    let path = state_dir.join(HYBRID_RUNTIME_STATE_FILE);
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(HybridRuntimeError::UnsafePath(path.display().to_string()));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(HybridRuntimeError::StateIo(err.to_string())),
    }
    verify_private_file(&path)?;
    let raw =
        fs::read_to_string(&path).map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
    let parsed: HybridPersistedState = serde_json::from_str(&raw)
        .map_err(|err| HybridRuntimeError::StateParse(err.to_string()))?;
    if parsed.connection_generation < 1 {
        return Err(HybridRuntimeError::StateParse(
            "connectionGeneration must be >= 1".to_string(),
        ));
    }
    Ok(Some(parsed))
}

fn actual_free_bytes_for_path(path: &Path) -> Result<u64, HybridRuntimeError> {
    let out = Command::new("/bin/df")
        .args(["-Pk"])
        .arg(path)
        .env_clear()
        .env("PATH", SAFE_FIXED_PATH)
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .output()
        .map_err(|err| HybridRuntimeError::StateIo(format!("df failed: {err}")))?;
    if !out.status.success() {
        return Err(HybridRuntimeError::StateIo(
            "df exited with non-zero status".to_string(),
        ));
    }
    let stdout = String::from_utf8(out.stdout)
        .map_err(|_| HybridRuntimeError::StateIo("df produced non-utf8 output".to_string()))?;
    let data_line = stdout
        .lines()
        .nth(1)
        .ok_or_else(|| HybridRuntimeError::StateIo("df output missing data line".to_string()))?;
    let avail_kib_str = data_line.split_whitespace().nth(3).ok_or_else(|| {
        HybridRuntimeError::StateIo("df output missing available KiB".to_string())
    })?;
    let avail_kib: u64 = avail_kib_str
        .parse()
        .map_err(|_| HybridRuntimeError::StateIo("df available KiB parse failed".to_string()))?;
    avail_kib
        .checked_mul(1024)
        .ok_or(HybridRuntimeError::EvidenceOverflow)
}

fn sync_dir(dir: &Path) -> Result<(), HybridRuntimeError> {
    let file = File::open(dir).map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
    file.sync_all()
        .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))
}

const HYBRID_EVIDENCE_DIR: &str = "evidence";
const HYBRID_EVIDENCE_STAGING_DIR: &str = "evidence-staging";

struct PreparedEvidencePaths {
    staging_lease_dir: PathBuf,
    staging_parent_dir: PathBuf,
    final_dirs: Vec<PathBuf>,
    final_lease_dir: PathBuf,
    final_parent_dir: PathBuf,
    final_path: PathBuf,
}

struct StagedEvidenceFile {
    staging_lease_dir: PathBuf,
    staging_parent_dir: PathBuf,
    final_dirs: Vec<PathBuf>,
    final_lease_dir: PathBuf,
    final_parent_dir: PathBuf,
    final_path: PathBuf,
    tmp_path: PathBuf,
    expected_bytes: u64,
    expected_sha256: String,
    finalized: bool,
}

impl StagedEvidenceFile {
    fn from_prepared(
        paths: PreparedEvidencePaths,
        tmp_path: PathBuf,
        expected_bytes: u64,
        expected_sha256: String,
    ) -> Self {
        Self {
            staging_lease_dir: paths.staging_lease_dir,
            staging_parent_dir: paths.staging_parent_dir,
            final_dirs: paths.final_dirs,
            final_lease_dir: paths.final_lease_dir,
            final_parent_dir: paths.final_parent_dir,
            final_path: paths.final_path,
            tmp_path,
            expected_bytes,
            expected_sha256,
            finalized: false,
        }
    }
}

#[derive(Default)]
struct StagedEvidenceBatch {
    files: Vec<StagedEvidenceFile>,
    committed: bool,
}

impl StagedEvidenceBatch {
    fn push(&mut self, file: StagedEvidenceFile) {
        self.files.push(file);
    }

    fn finalize_all(&mut self) -> Result<(), HybridRuntimeError> {
        for item in &mut self.files {
            if item.finalized {
                continue;
            }
            if let Err(err) = finalize_evidence_temp_file(
                &item.tmp_path,
                &item.final_dirs,
                &item.final_parent_dir,
                &item.final_path,
                item.expected_bytes,
                &item.expected_sha256,
                &mut item.finalized,
            ) {
                self.cleanup_now();
                return Err(err);
            }
        }
        Ok(())
    }

    fn mark_committed(&mut self) {
        self.committed = true;
        let mut staging_dirs_to_prune = BTreeSet::new();
        for item in self.files.drain(..) {
            collect_ancestor_dirs_inclusive(
                &mut staging_dirs_to_prune,
                &item.staging_parent_dir,
                &item.staging_lease_dir,
            );
        }
        remove_dirs_deepest_first(staging_dirs_to_prune);
    }

    fn cleanup_now(&mut self) {
        if self.committed {
            return;
        }
        let mut dirs_to_prune = BTreeSet::new();
        for item in self.files.drain(..) {
            if item.finalized {
                let _ = fs::remove_file(&item.final_path);
                collect_ancestor_dirs_inclusive(
                    &mut dirs_to_prune,
                    &item.final_parent_dir,
                    &item.final_lease_dir,
                );
            } else {
                let _ = fs::remove_file(&item.tmp_path);
            }
            collect_ancestor_dirs_inclusive(
                &mut dirs_to_prune,
                &item.staging_parent_dir,
                &item.staging_lease_dir,
            );
        }
        remove_dirs_deepest_first(dirs_to_prune);
    }
}

fn collect_ancestor_dirs_inclusive(out: &mut BTreeSet<PathBuf>, start: &Path, stop_at: &Path) {
    let mut cur = start;
    loop {
        out.insert(cur.to_path_buf());
        if cur == stop_at {
            break;
        }
        match cur.parent() {
            Some(parent) if parent.starts_with(stop_at) => cur = parent,
            _ => break,
        }
    }
}

fn remove_dirs_deepest_first(dirs: BTreeSet<PathBuf>) {
    let mut sorted: Vec<PathBuf> = dirs.into_iter().collect();
    sorted.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for dir in sorted {
        let _ = fs::remove_dir(&dir);
    }
}

fn prune_empty_ancestors(start: &Path, stop_at: &Path) {
    let mut dirs = BTreeSet::new();
    collect_ancestor_dirs_inclusive(&mut dirs, start, stop_at);
    remove_dirs_deepest_first(dirs);
}

impl Drop for StagedEvidenceBatch {
    fn drop(&mut self) {
        if !self.committed {
            self.cleanup_now();
        }
    }
}

fn staged_file_allocated_bytes(file: &File, logical_written_bytes: u64) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = file.metadata() {
            return meta.blocks().saturating_mul(512).max(logical_written_bytes);
        }
    }
    let _ = file;
    logical_written_bytes
}

fn effective_commit_free_bytes(
    live_free_bytes: u64,
    initial_free_bytes: u64,
    reported_free_bytes: u64,
    logical_bytes: u64,
    allocated_bytes: u64,
) -> u64 {
    let conservative_allocated = allocated_bytes.max(logical_bytes);
    let block_overhead = conservative_allocated.saturating_sub(logical_bytes);
    let upper = initial_free_bytes
        .min(reported_free_bytes)
        .saturating_sub(block_overhead);
    live_free_bytes.saturating_add(logical_bytes).min(upper)
}

fn reject_duplicate_evidence_paths(
    payloads: &[HybridEvidencePayload],
) -> Result<(), HybridRuntimeError> {
    let mut seen = BTreeSet::new();
    for payload in payloads {
        let key = payload.rel_path.to_ascii_lowercase();
        if !seen.insert(key) {
            return Err(HybridRuntimeError::DuplicateEvidencePath(
                payload.rel_path.clone(),
            ));
        }
    }
    Ok(())
}

fn evidence_dir_segment(raw_id: &str) -> String {
    af_redact::sha256_hex(raw_id.as_bytes())
}

#[cfg(test)]
fn evidence_lease_dir(state_dir: &Path, coordinator_host_id: &str, lease_id: &str) -> PathBuf {
    state_dir
        .join(HYBRID_EVIDENCE_DIR)
        .join(evidence_dir_segment(coordinator_host_id))
        .join(evidence_dir_segment(lease_id))
}

fn ensure_evidence_dirs_pruning_returning_created(
    dirs: &[PathBuf],
) -> Result<Vec<PathBuf>, HybridRuntimeError> {
    let mut created_dirs = Vec::new();
    for dir in dirs {
        let existed = !matches!(
            fs::symlink_metadata(dir),
            Err(ref err) if err.kind() == std::io::ErrorKind::NotFound
        );
        match ensure_private_dir(dir) {
            Ok(()) => {
                if !existed {
                    created_dirs.push(dir.clone());
                }
            }
            Err(err) => {
                if !existed {
                    let _ = fs::remove_dir(dir);
                }
                for created in created_dirs.iter().rev() {
                    let _ = fs::remove_dir(created);
                }
                return Err(err);
            }
        }
    }
    Ok(created_dirs)
}

fn ensure_evidence_dirs_pruning(dirs: &[PathBuf]) -> Result<(), HybridRuntimeError> {
    ensure_evidence_dirs_pruning_returning_created(dirs).map(|_| ())
}

fn build_evidence_dirs(
    root: &Path,
    coordinator_host_id: &str,
    lease_id: &str,
    artifact_rel_path: &str,
) -> (Vec<PathBuf>, PathBuf, PathBuf, PathBuf) {
    let coord_dir = root.join(evidence_dir_segment(coordinator_host_id));
    let lease_dir = coord_dir.join(evidence_dir_segment(lease_id));
    let mut dirs = vec![root.to_path_buf(), coord_dir, lease_dir.clone()];
    let rel_path = Path::new(artifact_rel_path);
    let mut cur = lease_dir.clone();
    if let Some(parent) = rel_path.parent() {
        for component in parent.components() {
            cur.push(component);
            dirs.push(cur.clone());
        }
    }
    let file_path = lease_dir.join(rel_path);
    (dirs, lease_dir, cur, file_path)
}

fn prepare_evidence_target_path(
    state_dir: &Path,
    coordinator_host_id: &str,
    lease_id: &str,
    artifact_rel_path: &str,
) -> Result<PreparedEvidencePaths, HybridRuntimeError> {
    validate_artifact_rel_path(artifact_rel_path)
        .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
    let staging_root = state_dir.join(HYBRID_EVIDENCE_STAGING_DIR);
    let (staging_dirs, staging_lease_dir, staging_parent_dir, _) = build_evidence_dirs(
        &staging_root,
        coordinator_host_id,
        lease_id,
        artifact_rel_path,
    );
    ensure_private_dir(&staging_dirs[0])?;
    ensure_private_dir(&staging_dirs[1])?;
    ensure_evidence_dirs_pruning(&staging_dirs[2..])?;
    let final_root = state_dir.join(HYBRID_EVIDENCE_DIR);
    let (final_dirs, final_lease_dir, final_parent_dir, final_path) = build_evidence_dirs(
        &final_root,
        coordinator_host_id,
        lease_id,
        artifact_rel_path,
    );
    Ok(PreparedEvidencePaths {
        staging_lease_dir,
        staging_parent_dir,
        final_dirs,
        final_lease_dir,
        final_parent_dir,
        final_path,
    })
}

fn measure_committed_evidence_bytes_on_disk(
    evidence_root: &Path,
) -> Result<u64, HybridRuntimeError> {
    match fs::symlink_metadata(evidence_root) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(HybridRuntimeError::UnsafePath(
                    evidence_root.display().to_string(),
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(err) => return Err(HybridRuntimeError::StateIo(err.to_string())),
    }
    let mut total: u64 = 0;
    let mut stack = vec![evidence_root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for item in
            fs::read_dir(&dir).map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?
        {
            let item = item.map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
            let path = item.path();
            let meta = fs::symlink_metadata(&path)
                .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
            if meta.file_type().is_symlink() {
                return Err(HybridRuntimeError::UnsafePath(path.display().to_string()));
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                total = total
                    .checked_add(meta.len())
                    .ok_or(HybridRuntimeError::EvidenceOverflow)?;
            } else {
                return Err(HybridRuntimeError::UnsafePath(path.display().to_string()));
            }
        }
    }
    Ok(total)
}

fn create_evidence_temp_file(parent_dir: &Path) -> Result<(PathBuf, File), HybridRuntimeError> {
    let tmp_path = parent_dir.join(format!(".tmp-ev-{}", Uuid::new_v4()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts
        .open(&tmp_path)
        .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
    Ok((tmp_path, file))
}

#[cfg(unix)]
fn unix_open_nofollow_flags() -> i32 {
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))]
    {
        0x0100 | 0x0004
    }
    #[cfg(all(
        any(target_os = "linux", target_os = "android"),
        any(target_arch = "aarch64", target_arch = "arm")
    ))]
    {
        0x8000 | 0x800
    }
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64",
            target_arch = "riscv32",
            target_arch = "s390x"
        )
    ))]
    {
        0x20000 | 0x800
    }
    #[cfg(all(
        target_os = "android",
        any(target_arch = "x86_64", target_arch = "x86")
    ))]
    {
        0x20000 | 0x800
    }
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "m68k"
        )
    ))]
    {
        0x8000 | 0x800
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
        all(
            any(target_os = "linux", target_os = "android"),
            any(target_arch = "aarch64", target_arch = "arm")
        ),
        all(
            target_os = "linux",
            any(
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "riscv64",
                target_arch = "riscv32",
                target_arch = "s390x",
                target_arch = "powerpc",
                target_arch = "powerpc64",
                target_arch = "m68k"
            )
        ),
        all(
            target_os = "android",
            any(target_arch = "x86_64", target_arch = "x86")
        )
    )))]
    {
        compile_error!("unsupported unix target for O_NOFOLLOW");
    }
}

fn open_evidence_temp_nofollow(tmp_path: &Path) -> Result<File, HybridRuntimeError> {
    let meta = match fs::symlink_metadata(tmp_path) {
        Ok(meta) => meta,
        Err(err) => {
            let _ = fs::remove_file(tmp_path);
            return Err(HybridRuntimeError::StateIo(err.to_string()));
        }
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        let _ = fs::remove_file(tmp_path);
        return Err(HybridRuntimeError::UnsafePath(
            tmp_path.display().to_string(),
        ));
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(unix_open_nofollow_flags());
    }
    let file = match opts.open(tmp_path) {
        Ok(file) => file,
        Err(err) => {
            let _ = fs::remove_file(tmp_path);
            return Err(HybridRuntimeError::StateIo(err.to_string()));
        }
    };
    let open_meta = match file.metadata() {
        Ok(meta) => meta,
        Err(err) => {
            let _ = fs::remove_file(tmp_path);
            return Err(HybridRuntimeError::StateIo(err.to_string()));
        }
    };
    if !open_meta.file_type().is_file() {
        let _ = fs::remove_file(tmp_path);
        return Err(HybridRuntimeError::UnsafePath(
            tmp_path.display().to_string(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(err) = file.set_permissions(fs::Permissions::from_mode(0o600)) {
            let _ = fs::remove_file(tmp_path);
            return Err(HybridRuntimeError::StateIo(err.to_string()));
        }
    }
    Ok(file)
}

fn finalize_evidence_temp_file(
    tmp_path: &Path,
    final_dirs: &[PathBuf],
    final_parent_dir: &Path,
    final_path: &Path,
    expected_bytes: u64,
    expected_sha256: &str,
    finalized: &mut bool,
) -> Result<(), HybridRuntimeError> {
    let mut reader = open_evidence_temp_nofollow(tmp_path)?;
    let mut hasher = Sha256::new();
    let mut actual_bytes: u64 = 0;
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
                actual_bytes = actual_bytes
                    .checked_add(n as u64)
                    .ok_or(HybridRuntimeError::EvidenceOverflow)?;
            }
            Err(err) => {
                let _ = fs::remove_file(tmp_path);
                return Err(HybridRuntimeError::StateIo(err.to_string()));
            }
        }
    }
    drop(reader);
    let actual_sha = format!("{:x}", hasher.finalize());
    if actual_bytes != expected_bytes || actual_sha != expected_sha256 {
        let _ = fs::remove_file(tmp_path);
        return Err(HybridRuntimeError::Evidence(
            EvidenceGuardError::FileDigestMismatch,
        ));
    }
    let created_dirs = match ensure_evidence_dirs_pruning_returning_created(final_dirs) {
        Ok(created) => created,
        Err(err) => {
            let _ = fs::remove_file(tmp_path);
            return Err(err);
        }
    };
    if let Err(err) = fs::rename(tmp_path, final_path) {
        let _ = fs::remove_file(tmp_path);
        for created in created_dirs.iter().rev() {
            let _ = fs::remove_dir(created);
        }
        return Err(HybridRuntimeError::StateIo(err.to_string()));
    }
    *finalized = true;
    verify_private_file(final_path)?;
    sync_dir(final_parent_dir)?;
    Ok(())
}

fn validate_required_qa_evidence(
    payloads: &[HybridEvidencePayload],
    verified: &[VerifiedEvidenceUpload],
    expected_summary_sha256: Option<&str>,
    expected_mobile_qa_binding: Option<&MobileQaEvidenceBinding>,
) -> Result<(), HybridRuntimeError> {
    reject_duplicate_evidence_paths(payloads)?;
    let mut seen_verified = BTreeSet::new();
    for item in verified {
        let key = item.artifact_rel_path.to_ascii_lowercase();
        if !seen_verified.insert(key) {
            return Err(HybridRuntimeError::DuplicateEvidencePath(
                item.artifact_rel_path.clone(),
            ));
        }
    }
    let verified_summary = verified
        .iter()
        .find(|item| item.artifact_rel_path == "summary.json" && item.total_bytes > 0)
        .ok_or_else(|| {
            HybridRuntimeError::MissingRequiredEvidence("summary.json (JSON object)".to_string())
        })?;
    let payload_summary = payloads
        .iter()
        .find(|p| p.rel_path == "summary.json" && !p.bytes.is_empty())
        .ok_or_else(|| {
            HybridRuntimeError::MissingRequiredEvidence("summary.json (JSON object)".to_string())
        })?;
    let payload_summary_sha = af_redact::sha256_hex(&payload_summary.bytes);
    if payload_summary_sha != verified_summary.file_sha256 {
        return Err(HybridRuntimeError::EvidenceSummaryMismatch {
            expected: verified_summary.file_sha256.clone(),
            actual: payload_summary_sha,
        });
    }
    let summary_value: serde_json::Value =
        serde_json::from_slice(&payload_summary.bytes).map_err(|_| {
            HybridRuntimeError::MissingRequiredEvidence("summary.json (JSON object)".to_string())
        })?;
    if !summary_value.is_object() {
        return Err(HybridRuntimeError::MissingRequiredEvidence(
            "summary.json (JSON object)".to_string(),
        ));
    }
    let expected_sha = expected_summary_sha256.ok_or_else(|| {
        HybridRuntimeError::MissingRequiredEvidence(
            "summary.json (runner execution digest)".to_string(),
        )
    })?;
    if verified_summary.file_sha256 != expected_sha {
        return Err(HybridRuntimeError::EvidenceSummaryMismatch {
            expected: expected_sha.to_string(),
            actual: verified_summary.file_sha256.clone(),
        });
    }
    if let Some(expected_binding) = expected_mobile_qa_binding {
        let raw = std::str::from_utf8(&payload_summary.bytes).map_err(|_| {
            HybridRuntimeError::EvidenceBindingMismatch(
                "summary.json is not valid utf8".to_string(),
            )
        })?;
        let uploaded_binding = parse_mobile_qa_binding_from_summary_json(
            raw,
            &expected_binding.actual_run_id,
            &expected_binding.dedicated_device_id,
            &expected_binding.suite_version,
        )?;
        if &uploaded_binding != expected_binding {
            return Err(HybridRuntimeError::EvidenceBindingMismatch(
                "uploaded summary.json binding does not match executed qa binding".to_string(),
            ));
        }
    }
    let report_ok = verified
        .iter()
        .any(|item| item.artifact_rel_path.starts_with("report.") && item.total_bytes > 0);
    if !report_ok {
        return Err(HybridRuntimeError::MissingRequiredEvidence(
            "report.*".to_string(),
        ));
    }
    Ok(())
}

pub fn save_persisted_state(
    state_dir: &Path,
    state: &HybridPersistedState,
) -> Result<PathBuf, HybridRuntimeError> {
    let payload = serde_json::to_vec_pretty(state)
        .map_err(|err| HybridRuntimeError::StateParse(err.to_string()))?;
    write_private_atomic(
        state_dir,
        HYBRID_RUNTIME_STATE_FILE,
        ".tmp-hybrid-state-",
        &payload,
    )
}

fn journal_state_name(state: &JournalState) -> &'static str {
    match state {
        JournalState::Reserved { .. } => "reserved",
        JournalState::Starting { .. } => "starting",
        JournalState::Gated { .. } => "gated",
        JournalState::Started { .. } => "started",
        JournalState::Reporting { .. } => "reporting",
        JournalState::CancelAcking { .. } => "cancel_acking",
        JournalState::Completed { .. } => "completed",
    }
}

pub fn inspect_hybrid_state_dir(
    state_dir: &Path,
) -> Result<HybridStatusReport, HybridRuntimeError> {
    let persisted = load_persisted_state(state_dir)?;
    let state_present = persisted.is_some();
    let state = persisted.unwrap_or_default();

    let journals_root = state_dir.join("journals");
    let coordinators_root = journals_root.join("coordinators");
    let mut coordinator_dirs = 0usize;
    let mut journal_total = 0usize;
    let mut journal_counts = BTreeMap::new();
    let journals_root_ok = match fs::symlink_metadata(&journals_root) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(HybridRuntimeError::UnsafePath(
                    journals_root.display().to_string(),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = meta.permissions().mode() & 0o7777;
                if mode & 0o077 != 0 {
                    return Err(HybridRuntimeError::InsecurePermissions {
                        path: journals_root.display().to_string(),
                        mode,
                    });
                }
            }
            true
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => return Err(HybridRuntimeError::StateIo(err.to_string())),
    };
    if journals_root_ok {
        match fs::symlink_metadata(&coordinators_root) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(HybridRuntimeError::UnsafePath(
                        coordinators_root.display().to_string(),
                    ));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = meta.permissions().mode() & 0o7777;
                    if mode & 0o077 != 0 {
                        return Err(HybridRuntimeError::InsecurePermissions {
                            path: coordinators_root.display().to_string(),
                            mode,
                        });
                    }
                }
                for item in fs::read_dir(&coordinators_root)
                    .map_err(|e| HybridRuntimeError::StateIo(e.to_string()))?
                {
                    let item = item.map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
                    let path = item.path();
                    let item_meta = fs::symlink_metadata(&path)
                        .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
                    if item_meta.file_type().is_symlink() {
                        return Err(HybridRuntimeError::UnsafePath(path.display().to_string()));
                    }
                    if !item_meta.is_dir() {
                        continue;
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let mode = item_meta.permissions().mode() & 0o7777;
                        if mode & 0o077 != 0 {
                            return Err(HybridRuntimeError::InsecurePermissions {
                                path: path.display().to_string(),
                                mode,
                            });
                        }
                    }
                    coordinator_dirs += 1;
                    let journal = JobJournal::new_strict(path);
                    for entry in journal.list_entries()? {
                        journal_total += 1;
                        let key = journal_state_name(&entry.state).to_string();
                        *journal_counts.entry(key).or_insert(0) += 1;
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(HybridRuntimeError::StateIo(err.to_string())),
        }
    }

    let fixed_executors = HybridNodeRuntime::fixed_executor_specs()
        .into_iter()
        .map(|s| s.executor.as_str().to_string())
        .collect();

    Ok(HybridStatusReport {
        state_dir: state_dir.display().to_string(),
        state_present,
        power_state: state.power_state,
        connection_generation: state.connection_generation,
        committed_evidence_bytes: state.committed_evidence_bytes,
        active_lease_ids: state.active_lease_ids,
        coordinator_dirs,
        journal_total,
        journal_counts,
        fixed_executors,
    })
}

fn validate_assignment_matches_lease(
    assignment: &ScheduledAssignment,
    verified_lease: &VerifiedHybridLease,
) -> Result<(), HybridRuntimeError> {
    if assignment.node_id != verified_lease.target_node_id() {
        return Err(HybridRuntimeError::NodeAssignmentMismatch {
            expected_node_id: verified_lease.target_node_id().to_string(),
            assigned_node_id: assignment.node_id.clone(),
        });
    }
    if assignment.slice_id != verified_lease.slice_id() {
        return Err(HybridRuntimeError::SliceAssignmentMismatch {
            lease_slice_id: verified_lease.slice_id().to_string(),
            assigned_slice_id: assignment.slice_id.clone(),
        });
    }
    if assignment.executor != Some(verified_lease.executor()) {
        return Err(HybridRuntimeError::ExecutorAssignmentMismatch {
            lease_executor: verified_lease.executor(),
            assigned_executor: assignment.executor,
        });
    }
    if assignment.role != verified_lease.role() {
        return Err(HybridRuntimeError::RoleAssignmentMismatch {
            lease_role: verified_lease.role(),
            assigned_role: assignment.role,
        });
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct HybridEvidencePayload {
    pub upload_id: String,
    pub rel_path: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub expected_sha256: String,
    pub available_free_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct HybridRuntimeRequest {
    pub roots: HybridTrustRoots,
    pub expected_suite_version: Option<String>,
    pub plan: OwnerApprovedPlan,
    pub lease: WorkerTaskLease,
    pub slice_requirement: PlanSliceRequirement,
    pub bundle_manifest: SignedGitBundleManifest,
    pub bundle_bytes: Vec<u8>,
    pub observed_commit_sha: String,
    pub observed_changed_paths: Vec<String>,
    pub target_device_id: String,
    pub request_id: String,
    pub platform: String,
    pub attempt: i64,
    pub lease_epoch: u64,
    pub connection_generation: u64,
    pub evidence_payloads: Vec<HybridEvidencePayload>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HybridRuntimeResult {
    pub assignment: ScheduledAssignment,
    pub report: HybridExecutionReport,
    pub verified_evidence: Vec<VerifiedEvidenceUpload>,
    pub journal_path: PathBuf,
}

pub struct HybridNodeRuntime {
    scheduler: Mutex<HybridCapabilityScheduler>,
    admission: Arc<MacSleepAdmissionGuard>,
    executor: IsolatedBundleExecutor,
    evidence_guard: ActiveLeaseEvidenceGuard,
    local_auth_session: Mutex<Option<LocalAuthSessionState>>,
    trust_store_backed: bool,
    state_dir: Option<PathBuf>,
    journal_base_dir: PathBuf,
    checkout_parent: PathBuf,
    command_runner: Arc<dyn FixedCommandRunner>,
    sleep_hook: Mutex<Option<SleepEventHook>>,
    sleep_baseline: Mutex<(Instant, SystemTime)>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
}

struct AdmittedExecutionContext<'a> {
    req: &'a HybridRuntimeRequest,
    verified_lease: &'a VerifiedHybridLease,
    verified_bundle: &'a crate::hybrid_auth::VerifiedGitBundle,
    binding: &'a LeaseIdentityBinding,
    auth_session_id: &'a str,
    journal: &'a JobJournal,
    entry: &'a JournalEntry,
    assignment: &'a ScheduledAssignment,
    journal_path: &'a Path,
}

struct EvidenceUploadContext<'a> {
    req: &'a HybridRuntimeRequest,
    prepared: &'a PreparedHybridExecution,
    binding: &'a LeaseIdentityBinding,
    auth_session_id: &'a str,
    node_id: &'a str,
    clock: &'a Arc<dyn Fn() -> u64 + Send + Sync>,
}

struct CompletionTrustSnapshot<'a> {
    req: &'a HybridRuntimeRequest,
    assignment: &'a ScheduledAssignment,
}

struct CompletionAuthority<'a> {
    node_id: &'a str,
    auth_session_id: &'a str,
    expires_at_ms: u64,
    trust_snapshot: Option<CompletionTrustSnapshot<'a>>,
}

struct CompleteLeaseArgs<'a> {
    binding: &'a LeaseIdentityBinding,
    journal: &'a JobJournal,
    started_entry: &'a JournalEntry,
    verdict: QaVerdict,
    committed_delta: u64,
    authority: CompletionAuthority<'a>,
}

fn collect_completed_journal_leases(
    journal_base_dir: &Path,
) -> Result<BTreeMap<String, BTreeSet<String>>, HybridRuntimeError> {
    let coordinators_root = journal_base_dir.join("coordinators");
    let mut completed = BTreeMap::new();
    match fs::symlink_metadata(&coordinators_root) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(HybridRuntimeError::UnsafePath(
                    coordinators_root.display().to_string(),
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = meta.permissions().mode() & 0o7777;
                if mode & 0o077 != 0 {
                    return Err(HybridRuntimeError::InsecurePermissions {
                        path: coordinators_root.display().to_string(),
                        mode,
                    });
                }
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(completed),
        Err(err) => return Err(HybridRuntimeError::StateIo(err.to_string())),
    }
    for item in fs::read_dir(&coordinators_root)
        .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?
    {
        let item = item.map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
        let path = item.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
        if meta.file_type().is_symlink() {
            return Err(HybridRuntimeError::UnsafePath(path.display().to_string()));
        }
        if !meta.is_dir() {
            continue;
        }
        let dir_name = item.file_name().to_string_lossy().into_owned();
        let journal = JobJournal::new_strict(path);
        for entry in journal.list_entries()? {
            if let JournalState::Completed { lease_id, .. } = entry.state {
                completed
                    .entry(dir_name.clone())
                    .or_insert_with(BTreeSet::new)
                    .insert(lease_id);
            }
        }
    }
    Ok(completed)
}

fn reconcile_completed_journal_leases(
    journal_base_dir: &Path,
    admission: &MacSleepAdmissionGuard,
) -> Result<bool, HybridRuntimeError> {
    let completed_journals = collect_completed_journal_leases(journal_base_dir)?;
    let mut reconciled = false;
    if !completed_journals.is_empty() {
        for record in admission.persisted_active_leases() {
            let coord_dir_name = coordinator_journal_dir_name(&record.coordinator_host_id);
            if completed_journals
                .get(&coord_dir_name)
                .is_some_and(|leases| leases.contains(&record.lease_id))
                && admission.mark_lease_unknown_and_invalidate(&record.lease_id)
            {
                reconciled = true;
            }
        }
    }
    Ok(reconciled)
}

impl HybridNodeRuntime {
    pub fn new(
        journal_base_dir: PathBuf,
        checkout_parent: PathBuf,
        command_runner: Arc<dyn FixedCommandRunner>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            scheduler: Mutex::new(HybridCapabilityScheduler::new()),
            admission: Arc::new(MacSleepAdmissionGuard::new()),
            executor: IsolatedBundleExecutor::new(),
            evidence_guard: ActiveLeaseEvidenceGuard::new(),
            local_auth_session: Mutex::new(None),
            trust_store_backed: false,
            state_dir: None,
            journal_base_dir,
            checkout_parent,
            command_runner,
            sleep_hook: Mutex::new(None),
            sleep_baseline: Mutex::new((Instant::now(), SystemTime::now())),
            clock,
        }
    }

    pub fn load_from_state_dir(
        state_dir: &Path,
        command_runner: Arc<dyn FixedCommandRunner>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Result<Self, HybridRuntimeError> {
        ensure_private_dir(state_dir)?;
        let _lock = StateDirLock::acquire(state_dir)?;
        Self::load_from_state_dir_with_lock_held(state_dir, command_runner, clock)
    }

    fn load_from_state_dir_with_lock_held(
        state_dir: &Path,
        command_runner: Arc<dyn FixedCommandRunner>,
        clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Result<Self, HybridRuntimeError> {
        let checkout_parent = state_dir.join("checkouts");
        ensure_private_dir(&checkout_parent)?;
        let journal_base_dir = state_dir.join("journals");
        ensure_private_dir(&journal_base_dir)?;
        let mut runtime = Self::new(journal_base_dir, checkout_parent, command_runner, clock);
        runtime.state_dir = Some(state_dir.to_path_buf());
        let mut persisted_committed_bytes = 0u64;
        if let Some(persisted) = load_persisted_state(state_dir)? {
            runtime
                .admission
                .restore_state(persisted.power_state, persisted.connection_generation);
            runtime
                .admission
                .restore_invalidated_leases(persisted.invalidated_leases);
            runtime
                .admission
                .restore_active_leases(persisted.active_leases, runtime.now_ms());
            persisted_committed_bytes = persisted.committed_evidence_bytes;
        }
        let mut state_dirty =
            reconcile_completed_journal_leases(&runtime.journal_base_dir, &runtime.admission)?;
        let actual_disk_evidence_bytes =
            measure_committed_evidence_bytes_on_disk(&state_dir.join("evidence"))?;
        let reconciled_committed_bytes = persisted_committed_bytes.max(actual_disk_evidence_bytes);
        if actual_disk_evidence_bytes > persisted_committed_bytes {
            state_dirty = true;
        }
        runtime
            .evidence_guard
            .set_total_committed_bytes(reconciled_committed_bytes)?;
        if state_dirty {
            let mut reconciled = runtime.persisted_state();
            reconciled.committed_evidence_bytes = reconciled_committed_bytes;
            save_persisted_state(state_dir, &reconciled)?;
        }
        let trust_path = state_dir.join(HYBRID_TRUST_STORE_FILE);
        match fs::symlink_metadata(&trust_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return Err(HybridRuntimeError::UnsafePath(
                        trust_path.display().to_string(),
                    ));
                }
                let store = load_trust_store(state_dir)?;
                runtime.trust_store_backed = true;
                *runtime
                    .local_auth_session
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(store.auth_session);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(HybridRuntimeError::StateIo(err.to_string())),
        }
        Ok(runtime)
    }

    pub fn production_from_state_dir(state_dir: &Path) -> Result<Self, HybridRuntimeError> {
        let clock = Arc::new(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0)
        });
        Self::load_from_state_dir(state_dir, Arc::new(StdFixedCommandRunner), clock)
    }

    pub fn execute_locked_in_state_dir(
        state_dir: &Path,
        input: HybridExecInput,
    ) -> Result<(HybridRuntimeResult, u64), HybridRuntimeError> {
        let trust_store = load_trust_store(state_dir)?;
        let (pinned_key, registration, req) = input.into_runtime_parts(&trust_store)?;
        let runtime = {
            ensure_private_dir(state_dir)?;
            let _lock = StateDirLock::acquire(state_dir)?;
            let clock = Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0)
            });
            let mut rt = Self::load_from_state_dir_with_lock_held(
                state_dir,
                Arc::new(StdFixedCommandRunner),
                clock,
            )?;
            rt.trust_store_backed = true;
            rt
        };
        let now_ms = runtime.now_ms();
        runtime.pin_node_key(pinned_key)?;
        runtime.register_node(registration, now_ms)?;
        let out = runtime.execute(req)?;
        Ok((out, runtime.total_committed_bytes()))
    }

    pub fn production(journal_base_dir: PathBuf, checkout_parent: PathBuf) -> Self {
        let clock = Arc::new(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0)
        });
        Self::new(
            journal_base_dir,
            checkout_parent,
            Arc::new(StdFixedCommandRunner),
            clock,
        )
    }

    pub fn set_live_auth_session(&self, session: LocalAuthSessionState) {
        *self
            .local_auth_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(session);
    }

    pub fn read_live_auth_session(&self) -> Result<LocalAuthSessionState, HybridRuntimeError> {
        if let Some(store) = self.read_live_trust_store_with_lock(false)? {
            return Ok(store.auth_session);
        }
        self.local_auth_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or(HybridRuntimeError::AuthSessionInactive)
    }

    fn detect_host_sleep_jump(&self, node_id: &str) -> Result<(), HybridRuntimeError> {
        self.detect_host_sleep_jump_inner(node_id, true)
    }

    fn detect_host_sleep_jump_locked(&self, node_id: &str) -> Result<(), HybridRuntimeError> {
        self.detect_host_sleep_jump_inner(node_id, false)
    }

    fn detect_host_sleep_jump_inner(
        &self,
        node_id: &str,
        persist: bool,
    ) -> Result<(), HybridRuntimeError> {
        let now_mono = Instant::now();
        let now_wall = SystemTime::now();
        let (prev_mono, prev_wall) = {
            let mut guard = self
                .sleep_baseline
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let prev = *guard;
            *guard = (now_mono, now_wall);
            prev
        };
        let mono_elapsed_ms = now_mono.saturating_duration_since(prev_mono).as_millis() as u64;
        let wall_elapsed_ms = now_wall
            .duration_since(prev_wall)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(mono_elapsed_ms);
        if wall_elapsed_ms.saturating_sub(mono_elapsed_ms) > SLEEP_DRIFT_TOLERANCE_MS {
            if persist {
                let _ = self.on_sleep_event(node_id);
            } else {
                self.apply_sleep_in_memory(node_id);
            }
            return Err(HybridRuntimeError::HostSleepDetected);
        }
        Ok(())
    }

    fn acquire_trust_lock_if_needed(
        &self,
        dir: &Path,
    ) -> Result<Option<TrustStoreLock>, HybridRuntimeError> {
        let trust_path = dir.join(HYBRID_TRUST_STORE_FILE);
        let should_lock = if self.trust_store_backed {
            true
        } else {
            match fs::symlink_metadata(&trust_path) {
                Ok(_) => true,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
                Err(err) => return Err(HybridRuntimeError::StateIo(err.to_string())),
            }
        };
        if should_lock {
            Ok(Some(TrustStoreLock::acquire(dir)?))
        } else {
            Ok(None)
        }
    }

    fn verify_live_session_for_lease(
        &self,
        lease_id: &str,
        expected_session_id: &str,
        expected_node_id: &str,
        require_running_authority: bool,
    ) -> Result<LocalAuthSessionState, HybridRuntimeError> {
        self.verify_live_session_for_lease_inner(
            lease_id,
            expected_session_id,
            expected_node_id,
            require_running_authority,
            false,
        )
    }

    fn verify_live_session_for_lease_inner(
        &self,
        lease_id: &str,
        expected_session_id: &str,
        expected_node_id: &str,
        require_running_authority: bool,
        acquire_trust_lock: bool,
    ) -> Result<LocalAuthSessionState, HybridRuntimeError> {
        let trust_store_opt = self.read_live_trust_store_with_lock(acquire_trust_lock)?;
        let session = if let Some(ref store) = trust_store_opt {
            store.auth_session.clone()
        } else {
            self.local_auth_session
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
                .ok_or(HybridRuntimeError::AuthSessionInactive)?
        };
        if !session.active {
            return Err(HybridRuntimeError::AuthSessionInactive);
        }
        if session.auth_session_id != expected_session_id {
            return Err(HybridRuntimeError::Evidence(
                EvidenceGuardError::AuthSessionMismatch,
            ));
        }
        if session.node_id != expected_node_id {
            return Err(HybridRuntimeError::NodeAssignmentMismatch {
                expected_node_id: expected_node_id.to_string(),
                assigned_node_id: session.node_id,
            });
        }
        if let Some(ref store) = trust_store_opt {
            let local_node = store.local_approved_node()?;
            if local_node.node_id != expected_node_id {
                return Err(HybridRuntimeError::NodeAssignmentMismatch {
                    expected_node_id: expected_node_id.to_string(),
                    assigned_node_id: local_node.node_id.clone(),
                });
            }
        }
        if require_running_authority {
            let auth = self.admission.live_lease_authority(lease_id)?;
            if auth.auth_session_id != session.auth_session_id {
                return Err(HybridRuntimeError::Evidence(
                    EvidenceGuardError::AuthSessionMismatch,
                ));
            }
            if auth.node_id != session.node_id {
                return Err(HybridRuntimeError::Evidence(
                    EvidenceGuardError::NodeIdMismatch,
                ));
            }
        }
        Ok(session)
    }

    fn read_live_trust_store_with_lock(
        &self,
        acquire_trust_lock: bool,
    ) -> Result<Option<HybridTrustStore>, HybridRuntimeError> {
        if let Some(ref dir) = self.state_dir {
            let trust_path = dir.join(HYBRID_TRUST_STORE_FILE);
            let should_read_store = if self.trust_store_backed {
                true
            } else {
                match fs::symlink_metadata(&trust_path) {
                    Ok(_) => true,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
                    Err(err) => return Err(HybridRuntimeError::StateIo(err.to_string())),
                }
            };
            if should_read_store {
                let _trust_lock = if acquire_trust_lock {
                    Some(TrustStoreLock::acquire(dir)?)
                } else {
                    None
                };
                match load_trust_store(dir) {
                    Ok(store) => {
                        *self
                            .local_auth_session
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) =
                            Some(store.auth_session.clone());
                        return Ok(Some(store));
                    }
                    Err(err) => {
                        *self
                            .local_auth_session
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) = None;
                        return Err(err);
                    }
                }
            }
        }
        Ok(None)
    }

    fn verify_live_trust_for_completion(
        &self,
        lease_id: &str,
        authority: &CompletionAuthority<'_>,
        acquire_trust_lock: bool,
        now_ms: u64,
    ) -> Result<(), HybridRuntimeError> {
        let trust_store_opt = self.read_live_trust_store_with_lock(acquire_trust_lock)?;
        let session = if let Some(ref store) = trust_store_opt {
            store.auth_session.clone()
        } else {
            self.local_auth_session
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
                .ok_or(HybridRuntimeError::AuthSessionInactive)?
        };
        if !session.active {
            return Err(HybridRuntimeError::AuthSessionInactive);
        }
        if session.auth_session_id != authority.auth_session_id {
            return Err(HybridRuntimeError::Evidence(
                EvidenceGuardError::AuthSessionMismatch,
            ));
        }
        if session.node_id != authority.node_id {
            return Err(HybridRuntimeError::NodeAssignmentMismatch {
                expected_node_id: authority.node_id.to_string(),
                assigned_node_id: session.node_id,
            });
        }
        if let Some(ref store) = trust_store_opt {
            let live_roots = store.resolve_trust_roots()?;
            let local_node = store.local_approved_node()?;
            if local_node.node_id != authority.node_id {
                return Err(HybridRuntimeError::NodeAssignmentMismatch {
                    expected_node_id: authority.node_id.to_string(),
                    assigned_node_id: local_node.node_id.clone(),
                });
            }
            if let Some(ref snap) = authority.trust_snapshot {
                if live_roots.expected_node_id != snap.req.roots.expected_node_id
                    || live_roots.expected_node_role != snap.req.roots.expected_node_role
                    || live_roots.expected_project_id != snap.req.roots.expected_project_id
                {
                    return Err(HybridRuntimeError::TrustStoreInvalid(
                        "trust roots changed before completion".to_string(),
                    ));
                }
                if live_roots.owner_device.owner_device_id
                    != snap.req.roots.owner_device.owner_device_id
                    || live_roots.owner_device.owner_key_epoch
                        != snap.req.roots.owner_device.owner_key_epoch
                    || !live_roots
                        .owner_device
                        .public_key
                        .ct_eq(&snap.req.roots.owner_device.public_key)
                {
                    return Err(HybridRuntimeError::TrustStoreInvalid(
                        "owner device trust changed before completion".to_string(),
                    ));
                }
                if live_roots.coordinator_host.coordinator_host_id
                    != snap.req.roots.coordinator_host.coordinator_host_id
                    || live_roots.coordinator_host.host_key_epoch
                        != snap.req.roots.coordinator_host.host_key_epoch
                    || !live_roots
                        .coordinator_host
                        .public_key
                        .ct_eq(&snap.req.roots.coordinator_host.public_key)
                {
                    return Err(HybridRuntimeError::TrustStoreInvalid(
                        "coordinator trust changed before completion".to_string(),
                    ));
                }
                let revalidated_lease = verify_dual_signed_task_lease(
                    &live_roots,
                    &snap.req.plan,
                    &snap.req.lease,
                    now_ms,
                )?;
                let live_node_pk =
                    parse_pubkey_hex(&local_node.public_key_hex, "approvedNodes.publicKeyHex")?;
                if local_node.sandbox_level != snap.assignment.sandbox_level {
                    return Err(HybridRuntimeError::TrustStoreInvalid(
                        "sandboxLevel changed before completion".to_string(),
                    ));
                }
                if !local_node
                    .allowed_permission_scopes
                    .contains(&snap.req.slice_requirement.required_permission_scope)
                {
                    return Err(HybridRuntimeError::TrustStoreInvalid(
                        "required permission scope removed before completion".to_string(),
                    ));
                }
                if let Some(ref required_model) = snap.req.slice_requirement.required_model
                    && local_node.approved_model.as_deref() != Some(required_model.as_str())
                {
                    return Err(HybridRuntimeError::TrustStoreInvalid(
                        "approvedModel changed before completion".to_string(),
                    ));
                }
                if store.expected_suite_version_for(snap.req.lease.executor)
                    != snap.req.expected_suite_version.as_deref()
                {
                    return Err(HybridRuntimeError::TrustStoreInvalid(
                        "expectedSuiteVersions changed before completion".to_string(),
                    ));
                }
                let revalidated_assignment = {
                    let sched = self
                        .scheduler
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    sched.verify_node_matches_trust(&TrustedNodeTrustCheck {
                        node_id: &local_node.node_id,
                        role: local_node.role,
                        host_key_epoch: local_node.host_key_epoch,
                        public_key: &live_node_pk,
                        sandbox_level: local_node.sandbox_level,
                        allowed_permission_scopes: &local_node.allowed_permission_scopes,
                        approved_model: local_node.approved_model.as_deref(),
                    })?;
                    sched.select_for_approved_plan(
                        &snap.req.plan,
                        &live_roots.owner_device,
                        live_roots.current_estop_epoch,
                        &live_roots.expected_project_id,
                        &snap.req.slice_requirement,
                        now_ms,
                    )?
                };
                validate_assignment_matches_lease(&revalidated_assignment, &revalidated_lease)?;
                if revalidated_assignment.sandbox_level != local_node.sandbox_level {
                    return Err(HybridRuntimeError::TrustStoreInvalid(
                        "assignment sandboxLevel mismatch before completion".to_string(),
                    ));
                }
            }
        }
        let auth = self.admission.live_lease_authority(lease_id)?;
        if auth.auth_session_id != session.auth_session_id {
            return Err(HybridRuntimeError::Evidence(
                EvidenceGuardError::AuthSessionMismatch,
            ));
        }
        if auth.node_id != session.node_id {
            return Err(HybridRuntimeError::Evidence(
                EvidenceGuardError::NodeIdMismatch,
            ));
        }
        Ok(())
    }

    fn sync_and_save_state(
        &self,
        state_dir: &Path,
        own_lease_id: Option<&str>,
        committed_delta: u64,
        before_save: impl FnOnce() -> Result<(), HybridRuntimeError>,
    ) -> Result<PathBuf, HybridRuntimeError> {
        self.sync_and_save_state_with_evidence(
            state_dir,
            own_lease_id,
            committed_delta,
            None,
            before_save,
        )
    }

    fn sync_and_save_state_with_evidence(
        &self,
        state_dir: &Path,
        own_lease_id: Option<&str>,
        committed_delta: u64,
        mut staged_evidence: Option<&mut StagedEvidenceBatch>,
        before_save: impl FnOnce() -> Result<(), HybridRuntimeError>,
    ) -> Result<PathBuf, HybridRuntimeError> {
        let _lock = StateDirLock::acquire(state_dir)?;
        let persisted_committed = if let Some(persisted) = load_persisted_state(state_dir)? {
            self.admission.merge_persisted_state(
                persisted.power_state,
                persisted.connection_generation,
                persisted.active_leases,
                persisted.invalidated_leases,
                own_lease_id,
                self.now_ms(),
            );
            persisted.committed_evidence_bytes
        } else {
            self.total_committed_bytes().saturating_sub(committed_delta)
        };
        let _ = reconcile_completed_journal_leases(&self.journal_base_dir, &self.admission)?;
        let actual_disk_evidence_bytes =
            measure_committed_evidence_bytes_on_disk(&state_dir.join("evidence"))?;
        let disk_committed = persisted_committed.max(actual_disk_evidence_bytes);
        let target_total = if committed_delta > 0 {
            let updated_total = match disk_committed.checked_add(committed_delta) {
                Some(total) => total,
                None => {
                    if let Some(batch) = staged_evidence.as_mut() {
                        batch.cleanup_now();
                    }
                    let _ = self
                        .evidence_guard
                        .set_total_committed_bytes(disk_committed);
                    return Err(HybridRuntimeError::EvidenceOverflow);
                }
            };
            if updated_total > HYBRID_EVIDENCE_MAX_TOTAL_BYTES {
                if let Some(batch) = staged_evidence.as_mut() {
                    batch.cleanup_now();
                }
                let _ = self
                    .evidence_guard
                    .set_total_committed_bytes(disk_committed);
                return Err(HybridRuntimeError::Evidence(EvidenceGuardError::Protocol(
                    af_protocol::HybridWorkerError::BudgetExceeded {
                        kind: "total",
                        actual: updated_total,
                        limit: HYBRID_EVIDENCE_MAX_TOTAL_BYTES,
                    },
                )));
            }
            updated_total
        } else {
            disk_committed
        };
        if let Err(err) = before_save() {
            if matches!(err, HybridRuntimeError::HostSleepDetected) {
                let mut sleep_state = self.persisted_state();
                sleep_state.committed_evidence_bytes = disk_committed;
                let _ = save_persisted_state(state_dir, &sleep_state);
            }
            if let Some(batch) = staged_evidence.as_mut() {
                batch.cleanup_now();
            }
            let _ = self
                .evidence_guard
                .set_total_committed_bytes(disk_committed);
            return Err(err);
        }
        if let Some(batch) = staged_evidence.as_mut()
            && let Err(err) = batch.finalize_all()
        {
            let _ = self
                .evidence_guard
                .set_total_committed_bytes(disk_committed);
            return Err(err);
        }
        let mut next = self.persisted_state();
        next.committed_evidence_bytes = target_total;
        match save_persisted_state(state_dir, &next) {
            Ok(path) => {
                if let Some(batch) = staged_evidence.as_mut() {
                    batch.mark_committed();
                }
                self.evidence_guard
                    .set_total_committed_bytes(target_total)?;
                Ok(path)
            }
            Err(err) => {
                if let Some(batch) = staged_evidence.as_mut() {
                    batch.cleanup_now();
                }
                let _ = self
                    .evidence_guard
                    .set_total_committed_bytes(disk_committed);
                Err(err)
            }
        }
    }

    pub fn total_committed_bytes(&self) -> u64 {
        self.evidence_guard.total_committed_bytes().unwrap_or(0)
    }

    pub fn persisted_state(&self) -> HybridPersistedState {
        let active_leases = self.admission.persisted_active_leases();
        let active_lease_ids = active_leases.iter().map(|l| l.lease_id.clone()).collect();
        let invalidated_leases = self.admission.persisted_invalidated_leases();
        HybridPersistedState {
            power_state: self.power_state(),
            connection_generation: self.current_connection_generation(),
            committed_evidence_bytes: self.total_committed_bytes(),
            active_lease_ids,
            active_leases,
            invalidated_leases,
        }
    }

    pub fn save_state_to_dir(&self, state_dir: &Path) -> Result<PathBuf, HybridRuntimeError> {
        save_persisted_state(state_dir, &self.persisted_state())
    }

    pub fn now_ms(&self) -> u64 {
        (self.clock)()
    }

    pub fn fixed_executor_specs() -> Vec<FixedExecutorCommandSpec> {
        FixedMacExecutor::ALL
            .iter()
            .copied()
            .map(fixed_executor_command_spec)
            .collect()
    }

    pub fn set_sleep_hook(&self, hook: SleepEventHook) {
        let mut guard = self
            .sleep_hook
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *guard = Some(hook);
    }

    pub fn power_state(&self) -> PowerState {
        self.admission.power_state()
    }

    pub fn current_connection_generation(&self) -> u64 {
        self.admission.current_connection_generation()
    }

    pub fn cutover_connection_generation(&self) -> u64 {
        self.admission.cutover_connection_generation()
    }

    pub fn pin_node_key(&self, key: PinnedWorkerNodeKey) -> Result<(), HybridRuntimeError> {
        let mut sched = self
            .scheduler
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        sched.pin_node_key(key)?;
        Ok(())
    }

    pub fn register_node(
        &self,
        reg: WorkerNodeRegistration,
        now_ms: u64,
    ) -> Result<(), HybridRuntimeError> {
        let mut sched = self
            .scheduler
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        sched.register_node(reg, now_ms)?;
        Ok(())
    }

    fn apply_sleep_in_memory(&self, node_id: &str) {
        self.admission.on_sleep();
        let mut sched = self
            .scheduler
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.admission.power_state() == PowerState::Sleeping {
            let _ = sched.set_power_state(node_id, PowerState::Sleeping);
        }
    }

    pub fn on_sleep_event(&self, node_id: &str) -> Result<(), HybridRuntimeError> {
        self.apply_sleep_in_memory(node_id);
        let persist_res = if let Some(ref dir) = self.state_dir {
            self.sync_and_save_state(dir, None, 0, || {
                self.admission.on_sleep();
                Ok(())
            })
            .map(|_| ())
        } else {
            Ok(())
        };
        let state = self.admission.power_state();
        if let Some(hook) = self
            .sleep_hook
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            hook(state);
        }
        persist_res
    }

    pub fn on_wake_event(&self, node_id: &str) -> Result<(), HybridRuntimeError> {
        if let Some(ref dir) = self.state_dir {
            self.sync_and_save_state(dir, None, 0, || {
                self.admission.on_wake()?;
                Ok(())
            })?;
        } else {
            self.admission.on_wake()?;
        }
        {
            let mut sched = self
                .scheduler
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let _ = sched.set_power_state(node_id, PowerState::Awake);
        }
        if let Some(hook) = self
            .sleep_hook
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            hook(PowerState::Awake);
        }
        Ok(())
    }

    pub fn on_revoke_event(&self, node_id: &str) -> Result<Vec<String>, HybridRuntimeError> {
        let mut invalidated = self.admission.revoke();
        {
            let mut sched = self
                .scheduler
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let _ = sched.set_power_state(node_id, PowerState::Revoked);
        }
        let persist_res = if let Some(ref dir) = self.state_dir {
            let mut disk_invalidated = Vec::new();
            let res = self.sync_and_save_state(dir, None, 0, || {
                disk_invalidated = self.admission.revoke();
                Ok(())
            });
            let mut seen: BTreeSet<String> = invalidated.into_iter().collect();
            for id in disk_invalidated {
                seen.insert(id);
            }
            invalidated = seen.into_iter().collect();
            res.map(|_| ())
        } else {
            Ok(())
        };
        if let Some(hook) = self
            .sleep_hook
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            hook(PowerState::Revoked);
        }
        persist_res.map(|()| invalidated)
    }

    pub fn expire_lease(
        &self,
        lease_id: &str,
    ) -> Result<crate::hybrid_executor::LeaseExpiryOutcome, AdmissionError> {
        self.admission.expire_lease(lease_id)
    }

    pub fn execute(
        &self,
        req: HybridRuntimeRequest,
    ) -> Result<HybridRuntimeResult, HybridRuntimeError> {
        let now_ms = (self.clock)();
        let verified_lease =
            verify_dual_signed_task_lease(&req.roots, &req.plan, &req.lease, now_ms)?;
        if req.request_id != verified_lease.request_id() {
            return Err(HybridRuntimeError::Admission(
                AdmissionError::LeaseBindingMismatch {
                    lease_id: verified_lease.lease_id().to_string(),
                    field: "request_id",
                },
            ));
        }
        if req.platform != verified_lease.platform() {
            return Err(HybridRuntimeError::Admission(
                AdmissionError::LeaseBindingMismatch {
                    lease_id: verified_lease.lease_id().to_string(),
                    field: "platform",
                },
            ));
        }
        if req.attempt != verified_lease.attempt() {
            return Err(HybridRuntimeError::Admission(
                AdmissionError::LeaseBindingMismatch {
                    lease_id: verified_lease.lease_id().to_string(),
                    field: "attempt",
                },
            ));
        }
        self.detect_host_sleep_jump(verified_lease.target_node_id())?;
        let assignment = {
            let sched = self
                .scheduler
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            sched.select_for_approved_plan(
                &req.plan,
                &req.roots.owner_device,
                req.roots.current_estop_epoch,
                &req.roots.expected_project_id,
                &req.slice_requirement,
                now_ms,
            )?
        };
        validate_assignment_matches_lease(&assignment, &verified_lease)?;
        let observed = ObservedGitBundle {
            commit_sha: &req.observed_commit_sha,
            changed_paths: &req.observed_changed_paths,
        };
        let verified_bundle = verify_signed_git_bundle_manifest(
            &req.bundle_manifest,
            &verified_lease,
            &req.roots.coordinator_host.public_key,
            &req.bundle_bytes,
            &observed,
        )?;
        let session = self.read_live_auth_session()?;
        if !session.active {
            return Err(HybridRuntimeError::AuthSessionInactive);
        }
        if session.node_id != verified_lease.target_node_id() {
            return Err(HybridRuntimeError::NodeAssignmentMismatch {
                expected_node_id: verified_lease.target_node_id().to_string(),
                assigned_node_id: session.node_id,
            });
        }

        let binding = LeaseIdentityBinding {
            lease_id: verified_lease.lease_id().to_string(),
            coordinator_host_id: verified_lease.coordinator_host_id().to_string(),
            target_device_id: req.target_device_id.clone(),
            lease_epoch: req.lease_epoch,
            connection_generation: req.connection_generation,
        };
        let app_qa_run_id = format!("dq-{}-{}-{}", req.request_id, req.platform, req.attempt);
        let entry = JournalEntry::new_reserved(
            req.request_id.clone(),
            req.platform.clone(),
            req.attempt,
            app_qa_run_id,
            binding.lease_id.clone(),
        );
        let (journal, journal_path) = if let Some(ref dir) = self.state_dir {
            let mut reserved_out: Option<(JobJournal, PathBuf)> = None;
            let mut admitted = false;
            let res = self.sync_and_save_state(dir, None, 0, || {
                self.admission.admit_lease_with_authority_and_expiry(
                    &binding,
                    &session.node_id,
                    &session.auth_session_id,
                    verified_lease.expires_at_ms(),
                )?;
                admitted = true;
                let j = JobJournal::for_coordinator(
                    &self.journal_base_dir,
                    verified_lease.coordinator_host_id(),
                )?;
                let jp = j.reserve_exclusive(&entry)?;
                reserved_out = Some((j, jp));
                Ok(())
            });
            if let Err(err) = res {
                if admitted {
                    let _ = self.sync_and_save_state(dir, Some(&binding.lease_id), 0, || {
                        let _ = self.admission.expire_lease(&binding.lease_id);
                        Ok(())
                    });
                }
                return Err(err);
            }
            reserved_out.ok_or_else(|| {
                HybridRuntimeError::StateIo("journal reservation missing".to_string())
            })?
        } else {
            self.admission.admit_lease_with_authority_and_expiry(
                &binding,
                &session.node_id,
                &session.auth_session_id,
                verified_lease.expires_at_ms(),
            )?;
            let j = match JobJournal::for_coordinator(
                &self.journal_base_dir,
                verified_lease.coordinator_host_id(),
            ) {
                Ok(j) => j,
                Err(err) => {
                    let _ = self.admission.expire_lease(&binding.lease_id);
                    return Err(err.into());
                }
            };
            let jp = match j.reserve_exclusive(&entry) {
                Ok(p) => p,
                Err(err) => {
                    let _ = self.admission.expire_lease(&binding.lease_id);
                    return Err(err.into());
                }
            };
            (j, jp)
        };

        let ctx = AdmittedExecutionContext {
            req: &req,
            verified_lease: &verified_lease,
            verified_bundle: &verified_bundle,
            binding: &binding,
            auth_session_id: &session.auth_session_id,
            journal: &journal,
            entry: &entry,
            assignment: &assignment,
            journal_path: &journal_path,
        };
        let result = self.execute_admitted(ctx);
        if result.is_err() {
            if let Some(ref dir) = self.state_dir {
                let _ = self.sync_and_save_state(dir, Some(&binding.lease_id), 0, || {
                    let _ = self.admission.expire_lease(&binding.lease_id);
                    Ok(())
                });
            } else {
                let _ = self.admission.expire_lease(&binding.lease_id);
            }
        }
        result
    }

    fn execute_admitted(
        &self,
        ctx: AdmittedExecutionContext<'_>,
    ) -> Result<HybridRuntimeResult, HybridRuntimeError> {
        let clock = Arc::clone(&self.clock);
        let node_id = ctx.verified_lease.target_node_id();
        let mut prepared = self.executor.prepare_execution(
            ctx.verified_lease,
            ctx.verified_bundle,
            ctx.binding,
            ctx.req.lease.executor,
            &self.admission,
            clock(),
        )?;
        if let Some(ref suite_version) = ctx.req.expected_suite_version {
            prepared = prepared.with_expected_suite_version(suite_version.clone());
        }

        let checkout = self.executor.materialize_isolated_checkout(
            &prepared,
            &self.admission,
            ctx.verified_bundle,
            &ctx.req.bundle_bytes,
            &self.checkout_parent,
            || clock(),
        )?;

        self.detect_host_sleep_jump(node_id)?;
        self.verify_live_session_for_lease(
            &ctx.binding.lease_id,
            ctx.auth_session_id,
            node_id,
            false,
        )?;
        let pre_mark_now_ms = clock();
        self.admission.ensure_admissible(ctx.binding)?;
        if pre_mark_now_ms >= prepared.expires_at_ms() {
            return Err(HybridRuntimeError::Executor(
                IsolatedExecutorError::LeaseExpired {
                    now_ms: pre_mark_now_ms,
                    expires_at_ms: prepared.expires_at_ms(),
                },
            ));
        }

        let started_entry = ctx.entry.with_started(ctx.binding.lease_id.clone(), None);
        if let Some(ref dir) = self.state_dir {
            self.sync_and_save_state(dir, Some(&ctx.binding.lease_id), 0, || {
                self.admission.mark_running(ctx.binding)?;
                Ok(())
            })?;
        } else {
            self.admission.mark_running(ctx.binding)?;
        }
        ctx.journal.update_atomic(&started_entry)?;

        self.detect_host_sleep_jump(node_id)?;
        self.verify_live_session_for_lease(
            &ctx.binding.lease_id,
            ctx.auth_session_id,
            node_id,
            true,
        )?;
        let pre_spawn_now_ms = clock();
        self.admission.ensure_admissible(ctx.binding)?;
        if pre_spawn_now_ms >= prepared.expires_at_ms() {
            return Err(HybridRuntimeError::Executor(
                IsolatedExecutorError::LeaseExpired {
                    now_ms: pre_spawn_now_ms,
                    expires_at_ms: prepared.expires_at_ms(),
                },
            ));
        }

        let workdir = checkout
            .repo_dir()
            .join(prepared.command_spec().relative_workdir);
        let authority_check = || {
            self.detect_host_sleep_jump(node_id)?;
            self.verify_live_session_for_lease(
                &ctx.binding.lease_id,
                ctx.auth_session_id,
                node_id,
                true,
            )?;
            let now_ms = clock();
            self.admission.ensure_admissible(ctx.binding)?;
            if now_ms >= prepared.expires_at_ms() {
                return Err(HybridRuntimeError::Executor(
                    IsolatedExecutorError::LeaseExpired {
                        now_ms,
                        expires_at_ms: prepared.expires_at_ms(),
                    },
                ));
            }
            Ok(())
        };
        let cmd_out = self.command_runner.run_fixed(
            prepared.command_spec(),
            &workdir,
            &prepared,
            FixedCommandContext {
                sandbox_level: ctx.assignment.sandbox_level,
                target_device_id: &ctx.binding.target_device_id,
                app_qa_run_id: &ctx.entry.app_qa_run_id,
                expected_suite_version: ctx.req.expected_suite_version.as_deref(),
                authority_check: Some(&authority_check),
            },
        )?;

        if prepared.executor().is_qa_executor()
            && cmd_out.verdict == QaVerdict::Pass
            && let Some(ref qa_binding) = cmd_out.mobile_qa_binding
            && qa_binding.actual_run_id != ctx.entry.app_qa_run_id
        {
            return Err(HybridRuntimeError::MobileQaRunIdMismatch {
                expected_run_id: ctx.entry.app_qa_run_id.clone(),
                actual_run_id: qa_binding.actual_run_id.clone(),
            });
        }

        let (verified_evidence, mut staged_evidence) = self.verify_evidence_uploads_staged(
            EvidenceUploadContext {
                req: ctx.req,
                prepared: &prepared,
                binding: ctx.binding,
                auth_session_id: ctx.auth_session_id,
                node_id,
                clock: &clock,
            },
            || {},
        )?;
        let committed_delta: u64 = verified_evidence.iter().map(|v| v.total_bytes).sum();

        let rollback_evidence = |batch: &mut StagedEvidenceBatch| {
            batch.cleanup_now();
            if committed_delta > 0 {
                let _ = self.evidence_guard.rollback_job_commit(
                    &ctx.binding.coordinator_host_id,
                    &ctx.binding.lease_id,
                    committed_delta,
                );
            }
        };

        if prepared.executor().is_qa_executor()
            && matches!(cmd_out.verdict, QaVerdict::Pass | QaVerdict::Fail)
            && let Err(err) = validate_required_qa_evidence(
                &ctx.req.evidence_payloads,
                &verified_evidence,
                cmd_out.qa_summary_sha256.as_deref(),
                cmd_out.mobile_qa_binding.as_ref(),
            )
        {
            rollback_evidence(&mut staged_evidence);
            return Err(err);
        }

        if let Err(err) = self.detect_host_sleep_jump(node_id) {
            rollback_evidence(&mut staged_evidence);
            return Err(err);
        }
        if let Err(err) = self.verify_live_session_for_lease(
            &ctx.binding.lease_id,
            ctx.auth_session_id,
            node_id,
            true,
        ) {
            rollback_evidence(&mut staged_evidence);
            return Err(err);
        }

        let outcome = HybridExecutionOutcome {
            verdict: cmd_out.verdict,
            exit_code: cmd_out.exit_code,
            target_executor: prepared.executor(),
            target_device_id: ctx.binding.target_device_id.clone(),
            lease_id: ctx.binding.lease_id.clone(),
            coordinator_host_id: ctx.binding.coordinator_host_id.clone(),
            checkout_sha: Some(checkout.commit_sha().to_string()),
            changed_paths: checkout.changed_paths().to_vec(),
            mobile_qa_binding: cmd_out.mobile_qa_binding,
        };
        let report =
            match self
                .executor
                .build_execution_report(&prepared, &self.admission, clock(), outcome)
            {
                Ok(r) => r,
                Err(err) => {
                    rollback_evidence(&mut staged_evidence);
                    return Err(err.into());
                }
            };
        if let Err(err) = assert_not_af_run_done(&report) {
            rollback_evidence(&mut staged_evidence);
            return Err(err.into());
        }

        self.complete_and_record_journal_with_delta(
            CompleteLeaseArgs {
                binding: ctx.binding,
                journal: ctx.journal,
                started_entry: &started_entry,
                verdict: report.verdict,
                committed_delta,
                authority: CompletionAuthority {
                    node_id,
                    auth_session_id: ctx.auth_session_id,
                    expires_at_ms: prepared.expires_at_ms(),
                    trust_snapshot: Some(CompletionTrustSnapshot {
                        req: ctx.req,
                        assignment: ctx.assignment,
                    }),
                },
            },
            Some(&mut staged_evidence),
        )?;

        Ok(HybridRuntimeResult {
            assignment: ctx.assignment.clone(),
            report,
            verified_evidence,
            journal_path: ctx.journal_path.to_path_buf(),
        })
    }

    #[cfg(test)]
    fn complete_and_record_journal(
        &self,
        binding: &LeaseIdentityBinding,
        journal: &JobJournal,
        started_entry: &JournalEntry,
        verdict: QaVerdict,
    ) -> Result<(), HybridRuntimeError> {
        self.complete_and_record_journal_with_delta(
            CompleteLeaseArgs {
                binding,
                journal,
                started_entry,
                verdict,
                committed_delta: 0,
                authority: CompletionAuthority {
                    node_id: "mac-worker-rt",
                    auth_session_id: "auth-sess-1",
                    expires_at_ms: u64::MAX,
                    trust_snapshot: None,
                },
            },
            None,
        )
    }

    fn rollback_completion_evidence(
        &self,
        staged_evidence: &mut Option<&mut StagedEvidenceBatch>,
        binding: &LeaseIdentityBinding,
        committed_delta: u64,
        total_synced_to_disk: bool,
    ) {
        if let Some(batch) = staged_evidence.as_mut() {
            batch.cleanup_now();
        }
        if committed_delta > 0 {
            if total_synced_to_disk {
                let _ = self.evidence_guard.rollback_job_commit_keep_total(
                    &binding.coordinator_host_id,
                    &binding.lease_id,
                    committed_delta,
                );
            } else {
                let _ = self.evidence_guard.rollback_job_commit(
                    &binding.coordinator_host_id,
                    &binding.lease_id,
                    committed_delta,
                );
            }
        }
    }

    fn complete_and_record_journal_with_delta(
        &self,
        args: CompleteLeaseArgs<'_>,
        staged_evidence: Option<&mut StagedEvidenceBatch>,
    ) -> Result<(), HybridRuntimeError> {
        self.complete_and_record_journal_inner(args, staged_evidence, None, None)
    }

    fn complete_and_record_journal_inner(
        &self,
        args: CompleteLeaseArgs<'_>,
        mut staged_evidence: Option<&mut StagedEvidenceBatch>,
        on_after_finalize: Option<&dyn Fn()>,
        on_after_complete_journal: Option<&dyn Fn()>,
    ) -> Result<(), HybridRuntimeError> {
        let CompleteLeaseArgs {
            binding,
            journal,
            started_entry,
            verdict,
            committed_delta,
            authority,
        } = args;
        let completed_entry =
            started_entry.with_completed(binding.lease_id.clone(), verdict.as_str());
        if let Some(ref dir) = self.state_dir {
            let _state_lock = match StateDirLock::acquire(dir) {
                Ok(l) => l,
                Err(err) => {
                    self.rollback_completion_evidence(
                        &mut staged_evidence,
                        binding,
                        committed_delta,
                        false,
                    );
                    return Err(err);
                }
            };
            let _trust_lock = match self.acquire_trust_lock_if_needed(dir) {
                Ok(l) => l,
                Err(err) => {
                    self.rollback_completion_evidence(
                        &mut staged_evidence,
                        binding,
                        committed_delta,
                        false,
                    );
                    return Err(err);
                }
            };
            let persisted_committed = match load_persisted_state(dir) {
                Ok(Some(persisted)) => {
                    self.admission.merge_persisted_state(
                        persisted.power_state,
                        persisted.connection_generation,
                        persisted.active_leases,
                        persisted.invalidated_leases,
                        Some(&binding.lease_id),
                        self.now_ms(),
                    );
                    persisted.committed_evidence_bytes
                }
                Ok(None) => self.total_committed_bytes().saturating_sub(committed_delta),
                Err(err) => {
                    self.rollback_completion_evidence(
                        &mut staged_evidence,
                        binding,
                        committed_delta,
                        false,
                    );
                    return Err(err);
                }
            };
            if let Err(err) =
                reconcile_completed_journal_leases(&self.journal_base_dir, &self.admission)
            {
                self.rollback_completion_evidence(
                    &mut staged_evidence,
                    binding,
                    committed_delta,
                    false,
                );
                return Err(err);
            }
            let actual_disk_evidence_bytes =
                match measure_committed_evidence_bytes_on_disk(&dir.join("evidence")) {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        self.rollback_completion_evidence(
                            &mut staged_evidence,
                            binding,
                            committed_delta,
                            false,
                        );
                        return Err(err);
                    }
                };
            let disk_committed = persisted_committed.max(actual_disk_evidence_bytes);
            let fail_after_disk_load = |batch_opt: &mut Option<&mut StagedEvidenceBatch>,
                                        err: HybridRuntimeError|
             -> HybridRuntimeError {
                let _ = self
                    .evidence_guard
                    .set_total_committed_bytes(disk_committed);
                self.rollback_completion_evidence(batch_opt, binding, committed_delta, true);
                err
            };
            let target_total = if committed_delta > 0 {
                let updated_total = match disk_committed.checked_add(committed_delta) {
                    Some(total) => total,
                    None => {
                        return Err(fail_after_disk_load(
                            &mut staged_evidence,
                            HybridRuntimeError::EvidenceOverflow,
                        ));
                    }
                };
                if updated_total > HYBRID_EVIDENCE_MAX_TOTAL_BYTES {
                    return Err(fail_after_disk_load(
                        &mut staged_evidence,
                        HybridRuntimeError::Evidence(EvidenceGuardError::Protocol(
                            af_protocol::HybridWorkerError::BudgetExceeded {
                                kind: "total",
                                actual: updated_total,
                                limit: HYBRID_EVIDENCE_MAX_TOTAL_BYTES,
                            },
                        )),
                    ));
                }
                updated_total
            } else {
                disk_committed
            };
            if let Err(err) = self.detect_host_sleep_jump_locked(authority.node_id) {
                if matches!(err, HybridRuntimeError::HostSleepDetected) {
                    let mut sleep_state = self.persisted_state();
                    sleep_state.committed_evidence_bytes = disk_committed;
                    let _ = save_persisted_state(dir, &sleep_state);
                }
                return Err(fail_after_disk_load(&mut staged_evidence, err));
            }
            let now_ms = self.now_ms();
            if let Err(err) =
                self.verify_live_trust_for_completion(&binding.lease_id, &authority, false, now_ms)
            {
                return Err(fail_after_disk_load(&mut staged_evidence, err));
            }
            if now_ms >= authority.expires_at_ms {
                return Err(fail_after_disk_load(
                    &mut staged_evidence,
                    HybridRuntimeError::Executor(IsolatedExecutorError::LeaseExpired {
                        now_ms,
                        expires_at_ms: authority.expires_at_ms,
                    }),
                ));
            }
            if let Err(err) = self.admission.ensure_admissible(binding) {
                return Err(fail_after_disk_load(&mut staged_evidence, err.into()));
            }
            if let Some(batch) = staged_evidence.as_mut()
                && let Err(err) = batch.finalize_all()
            {
                return Err(fail_after_disk_load(&mut staged_evidence, err));
            }
            if let Some(hook) = on_after_finalize {
                hook();
            }
            let commit_now_ms = self.now_ms();
            if commit_now_ms >= authority.expires_at_ms {
                return Err(fail_after_disk_load(
                    &mut staged_evidence,
                    HybridRuntimeError::Executor(IsolatedExecutorError::LeaseExpired {
                        now_ms: commit_now_ms,
                        expires_at_ms: authority.expires_at_ms,
                    }),
                ));
            }
            if let Err(err) = journal.update_atomic(&completed_entry) {
                return Err(fail_after_disk_load(&mut staged_evidence, err.into()));
            }
            if let Some(hook) = on_after_complete_journal {
                hook();
            }
            let completed_record = match self
                .admission
                .complete_lease_returning_record(binding, self.now_ms())
            {
                Ok(record) => record,
                Err(err) => {
                    if let Err(restore_err) = journal.update_atomic(started_entry) {
                        if let Some(batch) = staged_evidence.as_mut() {
                            batch.mark_committed();
                        }
                        let _ = self
                            .admission
                            .mark_lease_unknown_and_invalidate(&binding.lease_id);
                        let _ = self.evidence_guard.set_total_committed_bytes(target_total);
                        let mut unknown_state = self.persisted_state();
                        unknown_state.committed_evidence_bytes = target_total;
                        let _ = save_persisted_state(dir, &unknown_state);
                        return Err(HybridRuntimeError::StateIo(format!(
                            "lease completion failed ({err}) and journal rollback failed ({restore_err}); evidence preserved for completed journal"
                        )));
                    }
                    return Err(fail_after_disk_load(&mut staged_evidence, err.into()));
                }
            };
            let mut next = self.persisted_state();
            next.committed_evidence_bytes = target_total;
            if let Err(err) = save_persisted_state(dir, &next) {
                if let Err(restore_err) = journal.update_atomic(started_entry) {
                    if let Some(batch) = staged_evidence.as_mut() {
                        batch.mark_committed();
                    }
                    self.admission.restore_lease_as_unknown(completed_record);
                    let _ = self.evidence_guard.set_total_committed_bytes(target_total);
                    return Err(HybridRuntimeError::StateIo(format!(
                        "state save failed ({err}) and journal rollback failed ({restore_err}); evidence preserved for completed journal"
                    )));
                }
                return Err(fail_after_disk_load(&mut staged_evidence, err));
            }
            if let Some(batch) = staged_evidence.as_mut() {
                batch.mark_committed();
            }
            self.evidence_guard
                .set_total_committed_bytes(target_total)?;
            Ok(())
        } else {
            let fail_no_dir = |batch_opt: &mut Option<&mut StagedEvidenceBatch>,
                               err: HybridRuntimeError|
             -> HybridRuntimeError {
                self.rollback_completion_evidence(batch_opt, binding, committed_delta, false);
                err
            };
            if let Err(err) = self.detect_host_sleep_jump(authority.node_id) {
                return Err(fail_no_dir(&mut staged_evidence, err));
            }
            let now_ms = self.now_ms();
            if let Err(err) =
                self.verify_live_trust_for_completion(&binding.lease_id, &authority, true, now_ms)
            {
                return Err(fail_no_dir(&mut staged_evidence, err));
            }
            if now_ms >= authority.expires_at_ms {
                return Err(fail_no_dir(
                    &mut staged_evidence,
                    HybridRuntimeError::Executor(IsolatedExecutorError::LeaseExpired {
                        now_ms,
                        expires_at_ms: authority.expires_at_ms,
                    }),
                ));
            }
            if let Err(err) = self.admission.ensure_admissible(binding) {
                return Err(fail_no_dir(&mut staged_evidence, err.into()));
            }
            if let Some(batch) = staged_evidence.as_mut()
                && let Err(err) = batch.finalize_all()
            {
                return Err(fail_no_dir(&mut staged_evidence, err));
            }
            if let Some(hook) = on_after_finalize {
                hook();
            }
            let commit_now_ms = self.now_ms();
            if commit_now_ms >= authority.expires_at_ms {
                return Err(fail_no_dir(
                    &mut staged_evidence,
                    HybridRuntimeError::Executor(IsolatedExecutorError::LeaseExpired {
                        now_ms: commit_now_ms,
                        expires_at_ms: authority.expires_at_ms,
                    }),
                ));
            }
            if let Err(err) = journal.update_atomic(&completed_entry) {
                return Err(fail_no_dir(&mut staged_evidence, err.into()));
            }
            if let Err(err) = self.admission.complete_lease(binding, self.now_ms()) {
                if let Err(restore_err) = journal.update_atomic(started_entry) {
                    if let Some(batch) = staged_evidence.as_mut() {
                        batch.mark_committed();
                    }
                    let _ = self
                        .admission
                        .mark_lease_unknown_and_invalidate(&binding.lease_id);
                    return Err(HybridRuntimeError::StateIo(format!(
                        "lease completion failed ({err}) and journal rollback failed ({restore_err}); evidence preserved for completed journal"
                    )));
                }
                return Err(fail_no_dir(&mut staged_evidence, err.into()));
            }
            if let Some(batch) = staged_evidence.as_mut() {
                batch.mark_committed();
            }
            Ok(())
        }
    }

    fn live_evidence_snapshot(
        &self,
        lease_id: &str,
        lease_expires_at_ms: u64,
        job_used_bytes: u64,
        total_used_bytes: u64,
        available_free_bytes: u64,
    ) -> Result<ActiveLeaseEvidenceSnapshot, HybridRuntimeError> {
        let auth = self.admission.live_lease_authority(lease_id)?;
        let session = self.read_live_auth_session()?;
        if !session.active {
            return Ok(ActiveLeaseEvidenceSnapshot {
                lease_id: auth.lease_id,
                coordinator_host_id: auth.coordinator_host_id,
                auth_session_id: auth.auth_session_id,
                node_id: auth.node_id,
                lease_active: false,
                lease_expires_at_ms,
                job_used_bytes,
                total_used_bytes,
                available_free_bytes,
            });
        }
        if session.auth_session_id != auth.auth_session_id {
            return Err(HybridRuntimeError::Evidence(
                EvidenceGuardError::AuthSessionMismatch,
            ));
        }
        if session.node_id != auth.node_id {
            return Err(HybridRuntimeError::Evidence(
                EvidenceGuardError::NodeIdMismatch,
            ));
        }
        let lease_active = auth.power_state == PowerState::Awake
            && auth.state == ActiveLeaseState::Running
            && auth.connection_generation == auth.current_connection_generation;
        Ok(ActiveLeaseEvidenceSnapshot {
            lease_id: auth.lease_id,
            coordinator_host_id: auth.coordinator_host_id,
            auth_session_id: auth.auth_session_id,
            node_id: auth.node_id,
            lease_active,
            lease_expires_at_ms,
            job_used_bytes,
            total_used_bytes,
            available_free_bytes,
        })
    }

    #[cfg(test)]
    fn verify_evidence_uploads_with_hook(
        &self,
        ctx: EvidenceUploadContext<'_>,
        on_before_commit: impl FnMut(),
    ) -> Result<Vec<VerifiedEvidenceUpload>, HybridRuntimeError> {
        let (verified, mut batch) = self.verify_evidence_uploads_staged(ctx, on_before_commit)?;
        batch.finalize_all()?;
        batch.mark_committed();
        Ok(verified)
    }

    fn verify_evidence_uploads_staged(
        &self,
        ctx: EvidenceUploadContext<'_>,
        mut on_before_commit: impl FnMut(),
    ) -> Result<(Vec<VerifiedEvidenceUpload>, StagedEvidenceBatch), HybridRuntimeError> {
        reject_duplicate_evidence_paths(&ctx.req.evidence_payloads)?;
        let mut verified = Vec::with_capacity(ctx.req.evidence_payloads.len());
        let mut batch = StagedEvidenceBatch::default();

        for payload in &ctx.req.evidence_payloads {
            match self.stage_single_evidence_file(payload, &ctx, &mut batch, &mut on_before_commit)
            {
                Ok(committed) => verified.push(committed),
                Err(err) => {
                    self.rollback_staged_evidence(&mut batch, ctx.binding, &verified);
                    return Err(err);
                }
            }
        }

        Ok((verified, batch))
    }

    fn stage_single_evidence_file(
        &self,
        payload: &HybridEvidencePayload,
        ctx: &EvidenceUploadContext<'_>,
        batch: &mut StagedEvidenceBatch,
        on_before_commit: &mut impl FnMut(),
    ) -> Result<VerifiedEvidenceUpload, HybridRuntimeError> {
        validate_lower_sha256(&payload.expected_sha256, "expectedSha256")
            .map_err(|_| HybridRuntimeError::InvalidHex("expectedSha256".to_string()))?;
        let initial_free_bytes = if let Some(ref dir) = self.state_dir {
            actual_free_bytes_for_path(dir)?
        } else {
            payload.available_free_bytes
        };
        let effective_free_bytes = initial_free_bytes.min(payload.available_free_bytes);
        let total_used_bytes = self.evidence_guard.total_committed_bytes()?;
        let job_used_bytes = self
            .evidence_guard
            .committed_job_bytes(&ctx.binding.coordinator_host_id, &ctx.binding.lease_id)?;
        let start_snapshot = self.live_evidence_snapshot(
            &ctx.binding.lease_id,
            ctx.prepared.expires_at_ms(),
            job_used_bytes,
            total_used_bytes,
            effective_free_bytes,
        )?;
        let now_ms = (ctx.clock)();
        let file_bytes = payload.bytes.len() as u64;
        let file_sha = payload.expected_sha256.clone();
        let reservation = EvidenceUploadReservation {
            upload_id: payload.upload_id.clone(),
            lease_id: ctx.binding.lease_id.clone(),
            coordinator_host_id: ctx.binding.coordinator_host_id.clone(),
            auth_session_id: ctx.auth_session_id.to_string(),
            node_id: ctx.node_id.to_string(),
            artifact_rel_path: payload.rel_path.clone(),
            file_bytes,
            job_used_bytes,
            total_used_bytes,
            available_free_bytes: effective_free_bytes,
        };
        let mut token = self
            .evidence_guard
            .begin_upload(&reservation, &start_snapshot, now_ms)?;

        let mut staged_file = if let Some(ref dir) = self.state_dir {
            let paths = prepare_evidence_target_path(
                dir,
                &ctx.binding.coordinator_host_id,
                &ctx.binding.lease_id,
                &payload.rel_path,
            )?;
            let (tmp_path, file) = match create_evidence_temp_file(&paths.staging_parent_dir) {
                Ok(pair) => pair,
                Err(err) => {
                    prune_empty_ancestors(&paths.staging_parent_dir, &paths.staging_lease_dir);
                    return Err(err);
                }
            };
            Some((paths, tmp_path, file))
        } else {
            None
        };
        let cleanup_staged_file = |staged: &mut Option<(PreparedEvidencePaths, PathBuf, File)>| {
            if let Some((paths, tmp_path, file)) = staged.take() {
                drop(file);
                let _ = fs::remove_file(&tmp_path);
                prune_empty_ancestors(&paths.staging_parent_dir, &paths.staging_lease_dir);
            }
        };
        let mut staged_written_bytes: u64 = 0;

        let chunk_size = HYBRID_EVIDENCE_LOGICAL_CHUNK_BYTES;
        let total_chunks = if payload.bytes.is_empty() {
            0usize
        } else {
            payload.bytes.len().div_ceil(chunk_size)
        };
        for idx in 0..total_chunks {
            let start = idx * chunk_size;
            let end = (start + chunk_size).min(payload.bytes.len());
            let chunk = &payload.bytes[start..end];
            let chunk_sha = af_redact::sha256_hex(chunk);
            let header = ChunkedEvidenceHeader {
                upload_id: payload.upload_id.clone(),
                lease_id: ctx.binding.lease_id.clone(),
                coordinator_host_id: ctx.binding.coordinator_host_id.clone(),
                auth_session_id: ctx.auth_session_id.to_string(),
                node_id: ctx.node_id.to_string(),
                artifact_rel_path: payload.rel_path.clone(),
                chunk_index: idx as u32,
                total_chunks: total_chunks as u32,
                chunk_bytes: chunk.len() as u32,
                chunk_sha256: chunk_sha,
                total_file_bytes: file_bytes,
                file_sha256: file_sha.clone(),
            };
            let chunk_total_used = match self.evidence_guard.total_committed_bytes() {
                Ok(v) => v,
                Err(err) => {
                    cleanup_staged_file(&mut staged_file);
                    return Err(err.into());
                }
            };
            let chunk_job_used = match self
                .evidence_guard
                .committed_job_bytes(&ctx.binding.coordinator_host_id, &ctx.binding.lease_id)
            {
                Ok(v) => v,
                Err(err) => {
                    cleanup_staged_file(&mut staged_file);
                    return Err(err.into());
                }
            };
            let chunk_snapshot = match self.live_evidence_snapshot(
                &ctx.binding.lease_id,
                ctx.prepared.expires_at_ms(),
                chunk_job_used,
                chunk_total_used,
                effective_free_bytes,
            ) {
                Ok(s) => s,
                Err(err) => {
                    cleanup_staged_file(&mut staged_file);
                    return Err(err);
                }
            };
            if let Err(err) = self.evidence_guard.verify_chunk(
                &mut token,
                &header,
                chunk,
                &chunk_snapshot,
                (ctx.clock)(),
            ) {
                cleanup_staged_file(&mut staged_file);
                return Err(err.into());
            }
            if let Some((_, _, file)) = staged_file.as_mut() {
                if let Err(err) = file.write_all(chunk) {
                    cleanup_staged_file(&mut staged_file);
                    return Err(HybridRuntimeError::StateIo(err.to_string()));
                }
                staged_written_bytes = staged_written_bytes.saturating_add(chunk.len() as u64);
            }
        }

        if let Some((_, _, file)) = staged_file.as_mut()
            && let Err(err) = file.sync_all()
        {
            cleanup_staged_file(&mut staged_file);
            return Err(HybridRuntimeError::StateIo(err.to_string()));
        }

        on_before_commit();
        let commit_free_bytes = if let Some(ref dir) = self.state_dir {
            let allocated_bytes = staged_file
                .as_ref()
                .map(|(_, _, f)| staged_file_allocated_bytes(f, staged_written_bytes))
                .unwrap_or(staged_written_bytes);
            match actual_free_bytes_for_path(dir) {
                Ok(free) => effective_commit_free_bytes(
                    free,
                    initial_free_bytes,
                    payload.available_free_bytes,
                    staged_written_bytes,
                    allocated_bytes,
                ),
                Err(err) => {
                    cleanup_staged_file(&mut staged_file);
                    return Err(err);
                }
            }
        } else {
            payload.available_free_bytes
        };
        let commit_total_used = match self.evidence_guard.total_committed_bytes() {
            Ok(v) => v,
            Err(err) => {
                cleanup_staged_file(&mut staged_file);
                return Err(err.into());
            }
        };
        let commit_job_used = match self
            .evidence_guard
            .committed_job_bytes(&ctx.binding.coordinator_host_id, &ctx.binding.lease_id)
        {
            Ok(v) => v,
            Err(err) => {
                cleanup_staged_file(&mut staged_file);
                return Err(err.into());
            }
        };
        let commit_snapshot = match self.live_evidence_snapshot(
            &ctx.binding.lease_id,
            ctx.prepared.expires_at_ms(),
            commit_job_used,
            commit_total_used,
            commit_free_bytes,
        ) {
            Ok(s) => s,
            Err(err) => {
                cleanup_staged_file(&mut staged_file);
                return Err(err);
            }
        };
        let committed = match self.evidence_guard.commit_upload(
            token,
            &file_sha,
            &commit_snapshot,
            (ctx.clock)(),
        ) {
            Ok(c) => c,
            Err(err) => {
                cleanup_staged_file(&mut staged_file);
                return Err(err.into());
            }
        };
        if let Some((paths, tmp_path, file)) = staged_file.take() {
            drop(file);
            batch.push(StagedEvidenceFile::from_prepared(
                paths,
                tmp_path,
                committed.total_bytes,
                committed.file_sha256.clone(),
            ));
        }
        Ok(committed)
    }

    fn rollback_staged_evidence(
        &self,
        batch: &mut StagedEvidenceBatch,
        binding: &LeaseIdentityBinding,
        verified: &[VerifiedEvidenceUpload],
    ) {
        batch.cleanup_now();
        let bytes: u64 = verified.iter().map(|v| v.total_bytes).sum();
        if bytes > 0 {
            let _ = self.evidence_guard.rollback_job_commit(
                &binding.coordinator_host_id,
                &binding.lease_id,
                bytes,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use af_protocol::{
        RedactedBytes, SignedWorkerCapabilities, WorkerCapabilityTag, WorkerNodeRole,
        git_bundle_manifest_signing_transcript, owner_approved_plan_signing_transcript,
        worker_capabilities_signing_transcript, worker_task_lease_signing_transcript,
    };
    use af_remote_secure::IdentityKeypair;
    use uuid::Uuid;

    use crate::hybrid_auth::{PinnedCoordinatorHostKey, PinnedOwnerDeviceKey};
    use crate::hybrid_executor::SandboxLevel;

    use super::*;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(prefix: &str) -> Self {
            let base = fs::canonicalize(std::env::temp_dir()).unwrap();
            let path = base.join(format!("{prefix}-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    struct StubFixedRunner {
        verdict: QaVerdict,
        exit_code: Option<i32>,
        calls: Mutex<Vec<FixedMacExecutor>>,
        mobile_qa_binding: Option<MobileQaEvidenceBinding>,
    }

    impl FixedCommandRunner for StubFixedRunner {
        fn run_fixed(
            &self,
            spec: FixedExecutorCommandSpec,
            workdir: &Path,
            _prepared: &PreparedHybridExecution,
            _ctx: FixedCommandContext<'_>,
        ) -> Result<FixedCommandOutput, HybridRuntimeError> {
            assert!(workdir.exists());
            self.calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(spec.executor);
            Ok(FixedCommandOutput {
                verdict: self.verdict,
                exit_code: self.exit_code,
                mobile_qa_binding: self.mobile_qa_binding.clone(),
                qa_summary_sha256: None,
            })
        }
    }

    struct QaStubFixedRunner {
        verdict: QaVerdict,
        exit_code: Option<i32>,
        calls: Mutex<Vec<FixedMacExecutor>>,
        mobile_qa_binding: Option<MobileQaEvidenceBinding>,
        qa_summary_sha256: Option<String>,
    }

    impl FixedCommandRunner for QaStubFixedRunner {
        fn run_fixed(
            &self,
            spec: FixedExecutorCommandSpec,
            workdir: &Path,
            _prepared: &PreparedHybridExecution,
            _ctx: FixedCommandContext<'_>,
        ) -> Result<FixedCommandOutput, HybridRuntimeError> {
            assert!(workdir.exists());
            self.calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(spec.executor);
            Ok(FixedCommandOutput {
                verdict: self.verdict,
                exit_code: self.exit_code,
                mobile_qa_binding: self.mobile_qa_binding.clone(),
                qa_summary_sha256: self.qa_summary_sha256.clone(),
            })
        }
    }

    fn run_git(repo: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "git failed: {:?}", out.stderr);
        String::from_utf8(out.stdout).unwrap()
    }

    fn build_bundle(files: &[(&str, &str)]) -> (TempDir, String, Vec<u8>) {
        let dir = TempDir::new("af-rt-src");
        let repo = dir.path.join("repo");
        fs::create_dir_all(&repo).unwrap();
        run_git(&repo, &["init", "--quiet", "--template=", "-b", "main"]);
        run_git(&repo, &["config", "user.email", "rt@example.com"]);
        run_git(&repo, &["config", "user.name", "RT User"]);
        for (rel, body) in files {
            let p = repo.join(rel);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(p, body).unwrap();
        }
        run_git(&repo, &["add", "-A"]);
        run_git(&repo, &["commit", "--quiet", "-m", "rt fixture"]);
        let sha = run_git(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        let bundle_path = dir.path.join("rt.bundle");
        run_git(
            &repo,
            &["bundle", "create", bundle_path.to_str().unwrap(), "main"],
        );
        let bytes = fs::read(&bundle_path).unwrap();
        (dir, sha, bytes)
    }

    fn build_request(
        lease_id: &str,
        connection_generation: u64,
        commit_sha: &str,
        bundle_bytes: Vec<u8>,
        node_kp: &IdentityKeypair,
    ) -> (WorkerNodeRegistration, HybridRuntimeRequest) {
        build_request_with_expiry(
            lease_id,
            connection_generation,
            30_000,
            commit_sha,
            bundle_bytes,
            node_kp,
        )
    }

    fn build_request_with_expiry(
        lease_id: &str,
        connection_generation: u64,
        expires_at_ms: u64,
        commit_sha: &str,
        bundle_bytes: Vec<u8>,
        node_kp: &IdentityKeypair,
    ) -> (WorkerNodeRegistration, HybridRuntimeRequest) {
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        let plan_sha: String = std::iter::repeat_n('a', 64).collect();
        let bundle_sha = af_redact::sha256_hex(&bundle_bytes);
        let mut caps = SignedWorkerCapabilities {
            worker_node_id: "mac-worker-rt".to_string(),
            host_key_epoch: 1,
            role: WorkerNodeRole::MacWorker,
            capabilities: vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
            allowed_executors: vec![FixedMacExecutor::MacosGpuiBuild],
            issued_at_ms: 1_000,
            expires_at_ms: 60_000,
            signature: RedactedBytes(Vec::new()),
        };
        let ctx = worker_capabilities_signing_transcript(&caps).unwrap();
        caps.signature = RedactedBytes(node_kp.sign(&ctx).unwrap().to_vec());
        let reg = WorkerNodeRegistration {
            node_id: "mac-worker-rt".to_string(),
            role: WorkerNodeRole::MacWorker,
            host_key_epoch: 1,
            public_key: node_kp.public_key(),
            capabilities: caps,
            allowed_permission_scopes: vec!["build:isolated".to_string()],
            online: true,
            power_state: PowerState::Awake,
            repo_id: "repo-rt".to_string(),
            commit_sha: commit_sha.to_string(),
            sandbox_level: SandboxLevel::Strict,
            approved_model: Some("model-a".to_string()),
        };

        let roots = HybridTrustRoots {
            expected_node_id: "mac-worker-rt".to_string(),
            expected_node_role: WorkerNodeRole::MacWorker,
            expected_project_id: "proj-rt".to_string(),
            current_estop_epoch: 1,
            owner_device: PinnedOwnerDeviceKey {
                owner_device_id: "owner-1".to_string(),
                owner_key_epoch: 1,
                public_key: owner_kp.public_key(),
            },
            coordinator_host: PinnedCoordinatorHostKey {
                coordinator_host_id: "coord-seoul".to_string(),
                host_key_epoch: 1,
                public_key: pm_kp.public_key(),
            },
        };
        let mut plan = OwnerApprovedPlan {
            plan_id: "plan-rt".to_string(),
            project_id: "proj-rt".to_string(),
            plan_sha: plan_sha.clone(),
            estop_epoch: 1,
            allowed_executors: vec![FixedMacExecutor::MacosGpuiBuild],
            allowed_commit_sha: commit_sha.to_string(),
            owner_device_id: "owner-1".to_string(),
            owner_key_epoch: 1,
            issued_at_ms: 1_000,
            expires_at_ms: 60_000,
            signature: RedactedBytes(Vec::new()),
        };
        let ptx = owner_approved_plan_signing_transcript(&plan).unwrap();
        plan.signature = RedactedBytes(owner_kp.sign(&ptx).unwrap().to_vec());

        let mut lease = WorkerTaskLease {
            lease_id: lease_id.to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            coordinator_key_epoch: 1,
            target_node_id: "mac-worker-rt".to_string(),
            request_id: format!("req-{lease_id}"),
            platform: "macos".to_string(),
            attempt: 1,
            plan_id: "plan-rt".to_string(),
            plan_sha: plan_sha.clone(),
            slice_id: "slice-rt".to_string(),
            executor: FixedMacExecutor::MacosGpuiBuild,
            commit_sha: commit_sha.to_string(),
            bundle_sha256: bundle_sha.clone(),
            bundle_max_bytes: bundle_bytes.len() as u64,
            issued_at_ms: 2_000,
            expires_at_ms,
            pm_host_signature: RedactedBytes(Vec::new()),
        };
        let ltx = worker_task_lease_signing_transcript(&lease).unwrap();
        lease.pm_host_signature = RedactedBytes(pm_kp.sign(&ltx).unwrap().to_vec());

        let mut bundle_manifest = SignedGitBundleManifest {
            bundle_sha256: bundle_sha,
            size_bytes: bundle_bytes.len() as u64,
            commit_sha: commit_sha.to_string(),
            allowed_path_prefixes: vec!["experiments/desk-gpui/".to_string()],
            lease_id: lease_id.to_string(),
            plan_sha,
            signature: RedactedBytes(Vec::new()),
        };
        let mtx = git_bundle_manifest_signing_transcript(&bundle_manifest).unwrap();
        bundle_manifest.signature = RedactedBytes(pm_kp.sign(&mtx).unwrap().to_vec());

        let req = HybridRuntimeRequest {
            roots,
            expected_suite_version: None,
            plan,
            lease,
            slice_requirement: PlanSliceRequirement {
                slice_id: "slice-rt".to_string(),
                required_tags: vec![WorkerCapabilityTag::Macos, WorkerCapabilityTag::Gpui],
                required_executor: Some(FixedMacExecutor::MacosGpuiBuild),
                required_role: Some(WorkerNodeRole::MacWorker),
                required_permission_scope: "build:isolated".to_string(),
                repo_id: "repo-rt".to_string(),
                commit_sha: commit_sha.to_string(),
                sandbox_level: SandboxLevel::Strict,
                required_model: Some("model-a".to_string()),
            },
            bundle_manifest,
            bundle_bytes,
            observed_commit_sha: commit_sha.to_string(),
            observed_changed_paths: vec!["experiments/desk-gpui/Cargo.toml".to_string()],
            target_device_id: "mac-device-rt".to_string(),
            request_id: format!("req-{lease_id}"),
            platform: "macos".to_string(),
            attempt: 1,
            lease_epoch: 1,
            connection_generation,
            evidence_payloads: vec![HybridEvidencePayload {
                upload_id: format!("up-{lease_id}"),
                rel_path: "summary.json".to_string(),
                content_type: "application/json".to_string(),
                bytes: br#"{"ok":true}"#.to_vec(),
                expected_sha256: af_redact::sha256_hex(br#"{"ok":true}"#),
                available_free_bytes: 4 * 1024 * 1024 * 1024,
            }],
        };
        (reg, req)
    }

    #[test]
    fn hybrid_node_runtime_runs_end_to_end_and_enforces_sleep_and_cgen_cutover() {
        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        let journal_dir = TempDir::new("af-rt-journal");
        let checkout_dir = TempDir::new("af-rt-checkout");
        let runner = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        let clock_val = Arc::new(AtomicU64::new(5_000));
        let clock_ref = Arc::clone(&clock_val);
        let runtime = HybridNodeRuntime::new(
            journal_dir.path.clone(),
            checkout_dir.path.clone(),
            runner.clone(),
            Arc::new(move || clock_ref.load(Ordering::Relaxed)),
        );
        runtime.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-sess-1".to_string(),
            node_id: "mac-worker-rt".to_string(),
            active: true,
        });

        let seen_power = Arc::new(Mutex::new(Vec::new()));
        let seen_ref = Arc::clone(&seen_power);
        runtime.set_sleep_hook(Arc::new(move |state| {
            seen_ref
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(state);
        }));

        let node_kp = IdentityKeypair::generate().unwrap();
        runtime
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        let (reg, req) =
            build_request("lease-rt-1", 1, &commit_sha, bundle_bytes.clone(), &node_kp);
        runtime.register_node(reg, 5_000).unwrap();

        let result = runtime.execute(req.clone()).unwrap();
        assert_eq!(result.assignment.node_id, "mac-worker-rt");
        assert_eq!(result.report.verdict, QaVerdict::Pass);
        assert!(!result.report.is_af_run_done);
        assert_eq!(
            result.report.checkout_sha.as_deref(),
            Some(commit_sha.as_str())
        );
        assert_eq!(result.verified_evidence.len(), 1);
        assert!(result.journal_path.exists());
        assert_eq!(
            runner
                .calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_slice(),
            &[FixedMacExecutor::MacosGpuiBuild]
        );

        assert!(matches!(
            runtime.execute(req),
            Err(HybridRuntimeError::Admission(
                AdmissionError::LeaseInvalidated(_)
            ))
        ));

        runtime.on_sleep_event("mac-worker-rt").unwrap();
        let (_, sleep_req) =
            build_request("lease-rt-2", 1, &commit_sha, bundle_bytes.clone(), &node_kp);
        assert!(matches!(
            runtime.execute(sleep_req),
            Err(HybridRuntimeError::Scheduler(
                SchedulerError::NodeSleeping { .. }
            ))
        ));
        runtime.on_wake_event("mac-worker-rt").unwrap();
        assert_eq!(
            seen_power
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_slice(),
            &[PowerState::Sleeping, PowerState::Awake]
        );

        let next_gen = runtime.cutover_connection_generation();
        assert_eq!(next_gen, 2);
        let (_, stale_gen_req) =
            build_request("lease-rt-3", 1, &commit_sha, bundle_bytes.clone(), &node_kp);
        assert!(matches!(
            runtime.execute(stale_gen_req),
            Err(HybridRuntimeError::Admission(
                AdmissionError::StaleConnectionGeneration {
                    expected: 2,
                    actual: 1,
                    ..
                }
            ))
        ));

        let (_, new_gen_req) = build_request("lease-rt-4", 2, &commit_sha, bundle_bytes, &node_kp);
        let ok2 = runtime.execute(new_gen_req).unwrap();
        assert_eq!(ok2.report.verdict, QaVerdict::Pass);
        assert!(!ok2.report.is_af_run_done);
        let expected_bytes = (br#"{"ok":true}"#.len() * 2) as u64;
        assert_eq!(runtime.total_committed_bytes(), expected_bytes);
        assert_eq!(runtime.evidence_guard.in_flight_total_bytes().unwrap(), 0);
    }

    fn build_qa_request(
        lease_id: &str,
        commit_sha: &str,
        bundle_bytes: Vec<u8>,
        node_kp: &IdentityKeypair,
    ) -> (WorkerNodeRegistration, HybridRuntimeRequest) {
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        let plan_sha: String = std::iter::repeat_n('b', 64).collect();
        let bundle_sha = af_redact::sha256_hex(&bundle_bytes);
        let mut caps = SignedWorkerCapabilities {
            worker_node_id: "mac-qa-rt".to_string(),
            host_key_epoch: 1,
            role: WorkerNodeRole::MacQaNode,
            capabilities: vec![
                WorkerCapabilityTag::Macos,
                WorkerCapabilityTag::IosSimulator,
            ],
            allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
            issued_at_ms: 1_000,
            expires_at_ms: 60_000,
            signature: RedactedBytes(Vec::new()),
        };
        let ctx = worker_capabilities_signing_transcript(&caps).unwrap();
        caps.signature = RedactedBytes(node_kp.sign(&ctx).unwrap().to_vec());
        let reg = WorkerNodeRegistration {
            node_id: "mac-qa-rt".to_string(),
            role: WorkerNodeRole::MacQaNode,
            host_key_epoch: 1,
            public_key: node_kp.public_key(),
            capabilities: caps,
            allowed_permission_scopes: vec!["qa:run".to_string()],
            online: true,
            power_state: PowerState::Awake,
            repo_id: "repo-qa".to_string(),
            commit_sha: commit_sha.to_string(),
            sandbox_level: SandboxLevel::Strict,
            approved_model: Some("model-a".to_string()),
        };
        let roots = HybridTrustRoots {
            expected_node_id: "mac-qa-rt".to_string(),
            expected_node_role: WorkerNodeRole::MacQaNode,
            expected_project_id: "proj-qa".to_string(),
            current_estop_epoch: 1,
            owner_device: PinnedOwnerDeviceKey {
                owner_device_id: "owner-1".to_string(),
                owner_key_epoch: 1,
                public_key: owner_kp.public_key(),
            },
            coordinator_host: PinnedCoordinatorHostKey {
                coordinator_host_id: "coord-seoul".to_string(),
                host_key_epoch: 1,
                public_key: pm_kp.public_key(),
            },
        };
        let mut plan = OwnerApprovedPlan {
            plan_id: "plan-qa".to_string(),
            project_id: "proj-qa".to_string(),
            plan_sha: plan_sha.clone(),
            estop_epoch: 1,
            allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
            allowed_commit_sha: commit_sha.to_string(),
            owner_device_id: "owner-1".to_string(),
            owner_key_epoch: 1,
            issued_at_ms: 1_000,
            expires_at_ms: 60_000,
            signature: RedactedBytes(Vec::new()),
        };
        let ptx = owner_approved_plan_signing_transcript(&plan).unwrap();
        plan.signature = RedactedBytes(owner_kp.sign(&ptx).unwrap().to_vec());
        let mut lease = WorkerTaskLease {
            lease_id: lease_id.to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            coordinator_key_epoch: 1,
            target_node_id: "mac-qa-rt".to_string(),
            request_id: format!("req-{lease_id}"),
            platform: "ios".to_string(),
            attempt: 1,
            plan_id: "plan-qa".to_string(),
            plan_sha: plan_sha.clone(),
            slice_id: "slice-qa".to_string(),
            executor: FixedMacExecutor::IosSimulatorQa,
            commit_sha: commit_sha.to_string(),
            bundle_sha256: bundle_sha.clone(),
            bundle_max_bytes: bundle_bytes.len() as u64,
            issued_at_ms: 2_000,
            expires_at_ms: 30_000,
            pm_host_signature: RedactedBytes(Vec::new()),
        };
        let ltx = worker_task_lease_signing_transcript(&lease).unwrap();
        lease.pm_host_signature = RedactedBytes(pm_kp.sign(&ltx).unwrap().to_vec());
        let mut bundle_manifest = SignedGitBundleManifest {
            bundle_sha256: bundle_sha,
            size_bytes: bundle_bytes.len() as u64,
            commit_sha: commit_sha.to_string(),
            allowed_path_prefixes: vec!["mobile/ios/".to_string()],
            lease_id: lease_id.to_string(),
            plan_sha,
            signature: RedactedBytes(Vec::new()),
        };
        let mtx = git_bundle_manifest_signing_transcript(&bundle_manifest).unwrap();
        bundle_manifest.signature = RedactedBytes(pm_kp.sign(&mtx).unwrap().to_vec());
        let req = HybridRuntimeRequest {
            roots,
            expected_suite_version: Some("1.0.0".to_string()),
            plan,
            lease,
            slice_requirement: PlanSliceRequirement {
                slice_id: "slice-qa".to_string(),
                required_tags: vec![
                    WorkerCapabilityTag::Macos,
                    WorkerCapabilityTag::IosSimulator,
                ],
                required_executor: Some(FixedMacExecutor::IosSimulatorQa),
                required_role: Some(WorkerNodeRole::MacQaNode),
                required_permission_scope: "qa:run".to_string(),
                repo_id: "repo-qa".to_string(),
                commit_sha: commit_sha.to_string(),
                sandbox_level: SandboxLevel::Strict,
                required_model: Some("model-a".to_string()),
            },
            bundle_manifest,
            bundle_bytes,
            observed_commit_sha: commit_sha.to_string(),
            observed_changed_paths: vec!["mobile/ios/App.swift".to_string()],
            target_device_id: "ios-sim-rt".to_string(),
            request_id: format!("req-{lease_id}"),
            platform: "ios".to_string(),
            attempt: 1,
            lease_epoch: 1,
            connection_generation: 1,
            evidence_payloads: {
                let valid_sha: String = std::iter::repeat_n('3', 64).collect();
                let summary_bytes = format!(
                    r#"{{"runId":"dq-req-{lease_id}-ios-1","artifactSha256":"{valid_sha}","installedSha256":"{valid_sha}","suiteVersion":"1.0.0","devices":[{{"id":"ios-sim-rt"}}]}}"#
                )
                .into_bytes();
                let summary_sha = af_redact::sha256_hex(&summary_bytes);
                vec![
                    HybridEvidencePayload {
                        upload_id: format!("up-{lease_id}-sum"),
                        rel_path: "summary.json".to_string(),
                        content_type: "application/json".to_string(),
                        bytes: summary_bytes,
                        expected_sha256: summary_sha,
                        available_free_bytes: 4 * 1024 * 1024 * 1024,
                    },
                    HybridEvidencePayload {
                        upload_id: format!("up-{lease_id}-rep"),
                        rel_path: "report.json".to_string(),
                        content_type: "application/json".to_string(),
                        bytes: br#"{"report":"ok"}"#.to_vec(),
                        expected_sha256: af_redact::sha256_hex(br#"{"report":"ok"}"#),
                        available_free_bytes: 4 * 1024 * 1024 * 1024,
                    },
                ]
            },
        };
        (reg, req)
    }

    #[test]
    fn runtime_enforces_assignment_binding_and_mobile_qa_attestation() {
        let (_src, commit_sha, bundle_bytes) =
            build_bundle(&[("mobile/ios/App.swift", "struct App {}\n")]);
        let state_dir = TempDir::new("af-rt-qa");
        let node_kp = IdentityKeypair::generate().unwrap();
        let (reg, req) =
            build_qa_request("lease-qa-1", &commit_sha, bundle_bytes.clone(), &node_kp);
        let runner_missing = Arc::new(QaStubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
            qa_summary_sha256: Some(req.evidence_payloads[0].expected_sha256.clone()),
        });
        let runtime = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner_missing,
            Arc::new(|| 5_000),
        )
        .unwrap();
        runtime.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-qa-1".to_string(),
            node_id: "mac-qa-rt".to_string(),
            active: true,
        });
        runtime
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-qa-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        runtime.register_node(reg, 5_000).unwrap();

        let mut bad_slice = req.clone();
        bad_slice.slice_requirement.slice_id = "other-slice".to_string();
        assert!(matches!(
            runtime.execute(bad_slice),
            Err(HybridRuntimeError::SliceAssignmentMismatch { .. })
        ));
        assert!(runtime.admission.active_lease_ids().is_empty());

        let mut no_exec = req.clone();
        no_exec.slice_requirement.required_executor = None;
        assert!(matches!(
            runtime.execute(no_exec),
            Err(HybridRuntimeError::ExecutorAssignmentMismatch { .. })
        ));
        assert!(runtime.admission.active_lease_ids().is_empty());

        let verified_lease =
            verify_dual_signed_task_lease(&req.roots, &req.plan, &req.lease, 5_000).unwrap();
        let mismatched_role = ScheduledAssignment {
            slice_id: "slice-qa".to_string(),
            node_id: "mac-qa-rt".to_string(),
            role: WorkerNodeRole::MacWorker,
            executor: Some(FixedMacExecutor::IosSimulatorQa),
            repo_id: "repo-qa".to_string(),
            commit_sha: commit_sha.clone(),
            sandbox_level: SandboxLevel::Strict,
        };
        assert!(matches!(
            validate_assignment_matches_lease(&mismatched_role, &verified_lease),
            Err(HybridRuntimeError::RoleAssignmentMismatch { .. })
        ));

        let mismatched_exec = ScheduledAssignment {
            role: WorkerNodeRole::MacQaNode,
            executor: Some(FixedMacExecutor::AndroidEmulatorQa),
            ..mismatched_role
        };
        assert!(matches!(
            validate_assignment_matches_lease(&mismatched_exec, &verified_lease),
            Err(HybridRuntimeError::ExecutorAssignmentMismatch { .. })
        ));

        assert!(matches!(
            runtime.execute(req.clone()),
            Err(HybridRuntimeError::Executor(
                IsolatedExecutorError::MissingMobileQaBinding
            ))
        ));

        let runner_wrong_run = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: Some(MobileQaEvidenceBinding {
                artifact_sha256: std::iter::repeat_n('3', 64).collect(),
                installed_bundle_sha256: std::iter::repeat_n('3', 64).collect(),
                actual_run_id: "dq-other-ios-1".to_string(),
                dedicated_device_id: "ios-sim-rt".to_string(),
                suite_version: "1.0.0".to_string(),
            }),
        });
        let rt_wrong = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner_wrong_run,
            Arc::new(|| 5_000),
        )
        .unwrap();
        rt_wrong.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-qa-1".to_string(),
            node_id: "mac-qa-rt".to_string(),
            active: true,
        });
        rt_wrong
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-qa-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        let (reg2, req2) =
            build_qa_request("lease-qa-2", &commit_sha, bundle_bytes.clone(), &node_kp);
        rt_wrong.register_node(reg2, 5_000).unwrap();
        assert!(matches!(
            rt_wrong.execute(req2),
            Err(HybridRuntimeError::MobileQaRunIdMismatch { .. })
        ));

        let (reg3, req3) = build_qa_request("lease-qa-3", &commit_sha, bundle_bytes, &node_kp);
        let runner_ok = Arc::new(QaStubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: Some(MobileQaEvidenceBinding {
                artifact_sha256: std::iter::repeat_n('3', 64).collect(),
                installed_bundle_sha256: std::iter::repeat_n('3', 64).collect(),
                actual_run_id: "dq-req-lease-qa-3-ios-1".to_string(),
                dedicated_device_id: "ios-sim-rt".to_string(),
                suite_version: "1.0.0".to_string(),
            }),
            qa_summary_sha256: Some(req3.evidence_payloads[0].expected_sha256.clone()),
        });
        let rt_ok =
            HybridNodeRuntime::load_from_state_dir(&state_dir.path, runner_ok, Arc::new(|| 5_000))
                .unwrap();
        rt_ok.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-qa-1".to_string(),
            node_id: "mac-qa-rt".to_string(),
            active: true,
        });
        rt_ok
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-qa-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        rt_ok.register_node(reg3, 5_000).unwrap();
        let ok = rt_ok.execute(req3).unwrap();
        assert_eq!(ok.report.verdict, QaVerdict::Pass);
        assert!(ok.report.mobile_qa_binding.is_some());
        rt_ok.save_state_to_dir(&state_dir.path).unwrap();

        let status = inspect_hybrid_state_dir(&state_dir.path).unwrap();
        assert!(status.state_present);
        assert_eq!(status.journal_counts.get("completed"), Some(&1));
        assert_eq!(status.journal_counts.get("started"), Some(&2));
    }

    #[test]
    fn runtime_blocks_mid_upload_cutover_session_rotation_and_revocation() {
        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        let node_kp = IdentityKeypair::generate().unwrap();
        let modes = ["cutover", "session", "revoke"];
        for mode in modes {
            let state_dir = TempDir::new("af-rt-mid");
            let runner = Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            });
            let clock_arc: Arc<dyn Fn() -> u64 + Send + Sync> = Arc::new(|| 5_000);
            let runtime = HybridNodeRuntime::load_from_state_dir(
                &state_dir.path,
                runner,
                Arc::clone(&clock_arc),
            )
            .unwrap();
            let (_reg, req) = build_request(
                &format!("lease-mid-{mode}"),
                1,
                &commit_sha,
                bundle_bytes.clone(),
                &node_kp,
            );
            let owner_kp_s = IdentityKeypair::generate().unwrap();
            let pm_kp_s = IdentityKeypair::generate().unwrap();
            let trust_store = HybridTrustStore {
                local_node_id: "mac-worker-rt".to_string(),
                expected_node_role: WorkerNodeRole::MacWorker,
                expected_project_id: "proj-rt".to_string(),
                current_estop_epoch: 1,
                owner_device: TrustedOwnerDeviceEntry {
                    owner_device_id: "owner-1".to_string(),
                    owner_key_epoch: 1,
                    public_key_hex: encode_hex(owner_kp_s.public_key().as_bytes()),
                },
                coordinator_host: TrustedCoordinatorHostEntry {
                    coordinator_host_id: "coord-seoul".to_string(),
                    host_key_epoch: 1,
                    public_key_hex: encode_hex(pm_kp_s.public_key().as_bytes()),
                },
                approved_nodes: vec![TrustedNodeEntry {
                    node_id: "mac-worker-rt".to_string(),
                    role: WorkerNodeRole::MacWorker,
                    host_key_epoch: 1,
                    public_key_hex: encode_hex(node_kp.public_key().as_bytes()),
                    approved: true,
                    allowed_permission_scopes: vec!["build:isolated".to_string()],
                    approved_model: Some("model-a".to_string()),
                    sandbox_level: SandboxLevel::Strict,
                }],
                expected_suite_versions: BTreeMap::new(),
                auth_session: LocalAuthSessionState {
                    auth_session_id: "auth-sess-1".to_string(),
                    node_id: "mac-worker-rt".to_string(),
                    active: true,
                },
            };
            save_trust_store(&state_dir.path, &trust_store).unwrap();
            let verified_lease =
                verify_dual_signed_task_lease(&req.roots, &req.plan, &req.lease, 5_000).unwrap();
            let observed = ObservedGitBundle {
                commit_sha: &req.observed_commit_sha,
                changed_paths: &req.observed_changed_paths,
            };
            let verified_bundle = verify_signed_git_bundle_manifest(
                &req.bundle_manifest,
                &verified_lease,
                &req.roots.coordinator_host.public_key,
                &req.bundle_bytes,
                &observed,
            )
            .unwrap();
            let binding = LeaseIdentityBinding {
                lease_id: verified_lease.lease_id().to_string(),
                coordinator_host_id: verified_lease.coordinator_host_id().to_string(),
                target_device_id: req.target_device_id.clone(),
                lease_epoch: req.lease_epoch,
                connection_generation: req.connection_generation,
            };
            runtime
                .admission
                .admit_lease_with_authority_and_expiry(
                    &binding,
                    verified_lease.target_node_id(),
                    "auth-sess-1",
                    verified_lease.expires_at_ms(),
                )
                .unwrap();
            let prepared = runtime
                .executor
                .prepare_execution(
                    &verified_lease,
                    &verified_bundle,
                    &binding,
                    req.lease.executor,
                    &runtime.admission,
                    5_000,
                )
                .unwrap();
            runtime.admission.mark_running(&binding).unwrap();

            let adm = Arc::clone(&runtime.admission);
            let dir_copy = state_dir.path.clone();
            let err = runtime
                .verify_evidence_uploads_with_hook(
                    EvidenceUploadContext {
                        req: &req,
                        prepared: &prepared,
                        binding: &binding,
                        auth_session_id: "auth-sess-1",
                        node_id: verified_lease.target_node_id(),
                        clock: &clock_arc,
                    },
                    || match mode {
                        "cutover" => {
                            adm.cutover_connection_generation();
                        }
                        "session" => {
                            rotate_trust_store_auth_session_locked(
                                &dir_copy,
                                "auth-sess-rotated".to_string(),
                                None,
                            )
                            .unwrap();
                        }
                        "revoke" => {
                            revoke_trust_store_auth_session_locked(&dir_copy).unwrap();
                        }
                        _ => unreachable!(),
                    },
                )
                .unwrap_err();
            match mode {
                "cutover" => assert!(matches!(
                    err,
                    HybridRuntimeError::Admission(AdmissionError::StaleConnectionGeneration { .. })
                )),
                "session" => assert!(matches!(
                    err,
                    HybridRuntimeError::Evidence(EvidenceGuardError::AuthSessionMismatch)
                )),
                "revoke" => assert!(matches!(
                    err,
                    HybridRuntimeError::Evidence(EvidenceGuardError::LeaseInactive)
                )),
                _ => unreachable!(),
            }
            assert_eq!(runtime.total_committed_bytes(), 0);
            assert_eq!(runtime.evidence_guard.in_flight_total_bytes().unwrap(), 0);
        }
    }

    #[test]
    fn runtime_checks_expiry_before_spawn_and_completes_lease_before_journal_completed() {
        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        let state_dir = TempDir::new("af-rt-race");
        let runner = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        let tick = Arc::new(AtomicU64::new(0));
        let tick_ref = Arc::clone(&tick);
        let runtime = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner.clone(),
            Arc::new(move || {
                let n = tick_ref.fetch_add(1, Ordering::Relaxed);
                if n >= 6 { 30_000 } else { 5_000 }
            }),
        )
        .unwrap();
        runtime.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-sess-1".to_string(),
            node_id: "mac-worker-rt".to_string(),
            active: true,
        });
        let node_kp = IdentityKeypair::generate().unwrap();
        runtime
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        let (reg, req) = build_request(
            "lease-spawn-exp",
            1,
            &commit_sha,
            bundle_bytes.clone(),
            &node_kp,
        );
        runtime.register_node(reg, 5_000).unwrap();
        assert!(matches!(
            runtime.execute(req),
            Err(HybridRuntimeError::Executor(
                IsolatedExecutorError::LeaseExpired {
                    now_ms: 30_000,
                    expires_at_ms: 30_000,
                }
            ))
        ));
        assert!(
            runner
                .calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        );

        let order_state_dir = TempDir::new("af-rt-order");
        let rt2 = HybridNodeRuntime::load_from_state_dir(
            &order_state_dir.path,
            runner,
            Arc::new(|| 5_000),
        )
        .unwrap();
        rt2.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-sess-1".to_string(),
            node_id: "mac-worker-rt".to_string(),
            active: true,
        });
        let binding = LeaseIdentityBinding {
            lease_id: "lease-order-1".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        rt2.admission
            .admit_lease_with_authority(&binding, "mac-worker-rt", "auth-sess-1")
            .unwrap();
        rt2.admission.mark_running(&binding).unwrap();
        let journal = JobJournal::for_coordinator(&rt2.journal_base_dir, "coord-seoul").unwrap();
        let reserved = JournalEntry::new_reserved(
            "req-order".to_string(),
            "macos".to_string(),
            1,
            "dq-req-order-macos-1".to_string(),
            binding.lease_id.clone(),
        );
        journal.reserve_exclusive(&reserved).unwrap();
        let started = reserved.with_started(binding.lease_id.clone(), None);
        journal.update_atomic(&started).unwrap();

        rt2.cutover_connection_generation();
        assert!(matches!(
            rt2.complete_and_record_journal(&binding, &journal, &started, QaVerdict::Pass),
            Err(HybridRuntimeError::Admission(
                AdmissionError::StaleConnectionGeneration {
                    expected: 2,
                    actual: 1,
                    ..
                }
            ))
        ));
        let entries = journal.list_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(matches!(entries[0].state, JournalState::Started { .. }));
    }

    #[test]
    fn runtime_tracks_total_committed_bytes_without_double_counting_inflight() {
        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        let state_dir = TempDir::new("af-rt-bytes");
        let persisted = HybridPersistedState {
            power_state: PowerState::Awake,
            connection_generation: 1,
            committed_evidence_bytes: af_protocol::HYBRID_EVIDENCE_MAX_TOTAL_BYTES - 100,
            active_lease_ids: Vec::new(),
            active_leases: Vec::new(),
            invalidated_leases: Vec::new(),
        };
        save_persisted_state(&state_dir.path, &persisted).unwrap();
        let runner = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        let runtime =
            HybridNodeRuntime::load_from_state_dir(&state_dir.path, runner, Arc::new(|| 5_000))
                .unwrap();
        runtime.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-sess-1".to_string(),
            node_id: "mac-worker-rt".to_string(),
            active: true,
        });
        assert_eq!(
            runtime.total_committed_bytes(),
            af_protocol::HYBRID_EVIDENCE_MAX_TOTAL_BYTES - 100
        );

        let node_kp = IdentityKeypair::generate().unwrap();
        runtime
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        let (reg, mut req) = build_request(
            "lease-bytes-1",
            1,
            &commit_sha,
            bundle_bytes.clone(),
            &node_kp,
        );
        req.evidence_payloads = vec![
            HybridEvidencePayload {
                upload_id: "up-b1".to_string(),
                rel_path: "a.bin".to_string(),
                content_type: "application/octet-stream".to_string(),
                bytes: vec![1u8; 60],
                expected_sha256: af_redact::sha256_hex(&[1u8; 60]),
                available_free_bytes: 4 * 1024 * 1024 * 1024,
            },
            HybridEvidencePayload {
                upload_id: "up-b2".to_string(),
                rel_path: "b.bin".to_string(),
                content_type: "application/octet-stream".to_string(),
                bytes: vec![2u8; 40],
                expected_sha256: af_redact::sha256_hex(&[2u8; 40]),
                available_free_bytes: 4 * 1024 * 1024 * 1024,
            },
        ];
        runtime.register_node(reg, 5_000).unwrap();
        let ok = runtime.execute(req).unwrap();
        assert_eq!(ok.verified_evidence.len(), 2);
        assert_eq!(
            runtime.total_committed_bytes(),
            af_protocol::HYBRID_EVIDENCE_MAX_TOTAL_BYTES
        );
        assert_eq!(runtime.evidence_guard.in_flight_total_bytes().unwrap(), 0);

        let (_, mut over_req) =
            build_request("lease-bytes-2", 1, &commit_sha, bundle_bytes, &node_kp);
        over_req.evidence_payloads = vec![HybridEvidencePayload {
            upload_id: "up-b3".to_string(),
            rel_path: "c.bin".to_string(),
            content_type: "application/octet-stream".to_string(),
            bytes: vec![3u8; 1],
            expected_sha256: af_redact::sha256_hex(&[3u8; 1]),
            available_free_bytes: 4 * 1024 * 1024 * 1024,
        }];
        assert!(matches!(
            runtime.execute(over_req),
            Err(HybridRuntimeError::Evidence(EvidenceGuardError::Protocol(
                af_protocol::HybridWorkerError::BudgetExceeded { kind: "total", .. }
            )))
        ));
    }

    fn encode_hex(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            use std::fmt::Write as _;
            let _ = write!(out, "{b:02x}");
        }
        out
    }

    fn sample_trust_store(
        node_kp: &IdentityKeypair,
        owner_kp: &IdentityKeypair,
        pm_kp: &IdentityKeypair,
        approved: bool,
    ) -> HybridTrustStore {
        HybridTrustStore {
            local_node_id: "mac-worker-rt".to_string(),
            expected_node_role: WorkerNodeRole::MacWorker,
            expected_project_id: "proj-rt".to_string(),
            current_estop_epoch: 1,
            owner_device: TrustedOwnerDeviceEntry {
                owner_device_id: "owner-1".to_string(),
                owner_key_epoch: 1,
                public_key_hex: encode_hex(owner_kp.public_key().as_bytes()),
            },
            coordinator_host: TrustedCoordinatorHostEntry {
                coordinator_host_id: "coord-seoul".to_string(),
                host_key_epoch: 1,
                public_key_hex: encode_hex(pm_kp.public_key().as_bytes()),
            },
            approved_nodes: vec![TrustedNodeEntry {
                node_id: "mac-worker-rt".to_string(),
                role: WorkerNodeRole::MacWorker,
                host_key_epoch: 1,
                public_key_hex: encode_hex(node_kp.public_key().as_bytes()),
                approved,
                allowed_permission_scopes: vec!["build:isolated".to_string()],
                approved_model: Some("model-a".to_string()),
                sandbox_level: SandboxLevel::Strict,
            }],
            expected_suite_versions: BTreeMap::new(),
            auth_session: LocalAuthSessionState {
                auth_session_id: "auth-sess-1".to_string(),
                node_id: "mac-worker-rt".to_string(),
                active: true,
            },
        }
    }

    #[test]
    fn trust_store_rejects_untrusted_request_fields_unapproved_node_and_bad_permissions() {
        for forbidden_key in [
            "pinnedNodes",
            "registrations",
            "expectedNodeId",
            "roots",
            "authSessionId",
            "approved",
            "allowedPermissionScopes",
            "sandboxLevel",
            "approvedModel",
        ] {
            let payload = format!(r#"{{"{forbidden_key}": true}}"#);
            assert!(
                serde_json::from_str::<HybridExecInput>(&payload).is_err(),
                "request JSON must reject {forbidden_key}"
            );
        }

        let state_dir = TempDir::new("af-rt-trust");
        assert!(matches!(
            load_trust_store(&state_dir.path),
            Err(HybridRuntimeError::TrustStoreMissing(_))
        ));

        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        let unapproved = sample_trust_store(&node_kp, &owner_kp, &pm_kp, false);
        save_trust_store(&state_dir.path, &unapproved).unwrap();
        let loaded = load_trust_store(&state_dir.path).unwrap();
        assert!(matches!(
            loaded.resolve_trust_roots(),
            Err(HybridRuntimeError::NodeNotApproved(_))
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let trust_path = state_dir.path.join(HYBRID_TRUST_STORE_FILE);
            fs::set_permissions(&trust_path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(matches!(
                load_trust_store(&state_dir.path),
                Err(HybridRuntimeError::InsecurePermissions { .. })
            ));
        }
    }

    #[test]
    fn persisted_active_lease_blocks_second_runtime_on_same_device() {
        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        let state_dir = TempDir::new("af-rt-xproc");
        let runner = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        let rt1 = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner.clone(),
            Arc::new(|| 5_000),
        )
        .unwrap();
        let binding_1 = LeaseIdentityBinding {
            lease_id: "lease-held-1".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        rt1.admission
            .admit_lease_with_authority_and_expiry(
                &binding_1,
                "mac-worker-rt",
                "auth-sess-1",
                30_000,
            )
            .unwrap();
        rt1.admission.mark_running(&binding_1).unwrap();
        rt1.save_state_to_dir(&state_dir.path).unwrap();

        let rt2 = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner.clone(),
            Arc::new(|| 5_000),
        )
        .unwrap();
        rt2.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-sess-1".to_string(),
            node_id: "mac-worker-rt".to_string(),
            active: true,
        });
        let node_kp = IdentityKeypair::generate().unwrap();
        rt2.pin_node_key(PinnedWorkerNodeKey {
            node_id: "mac-worker-rt".to_string(),
            host_key_epoch: 1,
            public_key: node_kp.public_key(),
        })
        .unwrap();
        let (reg2, req2) = build_request("lease-held-2", 1, &commit_sha, bundle_bytes, &node_kp);
        rt2.register_node(reg2, 5_000).unwrap();
        assert!(matches!(
            rt2.execute(req2),
            Err(HybridRuntimeError::Admission(
                AdmissionError::DeviceAlreadyLeased {
                    ref target_device_id,
                    ref existing_lease_id,
                    ref requested_lease_id,
                }
            )) if target_device_id == "mac-device-rt"
                && existing_lease_id == "lease-held-1"
                && requested_lease_id == "lease-held-2"
        ));

        let rt_expired =
            HybridNodeRuntime::load_from_state_dir(&state_dir.path, runner, Arc::new(|| 35_000))
                .unwrap();
        assert_eq!(
            rt_expired.admission.lease_state("lease-held-1"),
            Some(ActiveLeaseState::Unknown)
        );
    }

    #[cfg(unix)]
    #[test]
    fn load_from_state_dir_enforces_0700_checkouts_and_rejects_symlink() {
        use std::os::unix::fs::PermissionsExt;
        let state_dir = TempDir::new("af-rt-perms");
        let checkouts = state_dir.path.join("checkouts");
        fs::create_dir_all(&checkouts).unwrap();
        fs::set_permissions(&checkouts, fs::Permissions::from_mode(0o755)).unwrap();
        let runner = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        HybridNodeRuntime::load_from_state_dir(&state_dir.path, runner.clone(), Arc::new(|| 5_000))
            .unwrap();
        let mode = fs::symlink_metadata(&checkouts)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);

        let sym_dir = TempDir::new("af-rt-sym");
        let target = TempDir::new("af-rt-sym-target");
        std::os::unix::fs::symlink(&target.path, sym_dir.path.join("checkouts")).unwrap();
        assert!(matches!(
            HybridNodeRuntime::load_from_state_dir(&sym_dir.path, runner, Arc::new(|| 5_000)),
            Err(HybridRuntimeError::UnsafePath(_))
        ));
    }

    #[test]
    fn trust_store_rejects_duplicate_nodes_and_zero_epochs() {
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();

        let mut dup = sample_trust_store(&node_kp, &owner_kp, &pm_kp, true);
        let cloned = dup.approved_nodes[0].clone();
        dup.approved_nodes.push(cloned);
        assert!(matches!(
            dup.validate(),
            Err(HybridRuntimeError::TrustStoreInvalid(_))
        ));

        let mut zero_owner = sample_trust_store(&node_kp, &owner_kp, &pm_kp, true);
        zero_owner.owner_device.owner_key_epoch = 0;
        assert!(matches!(
            zero_owner.validate(),
            Err(HybridRuntimeError::TrustStoreInvalid(_))
        ));

        let mut zero_coord = sample_trust_store(&node_kp, &owner_kp, &pm_kp, true);
        zero_coord.coordinator_host.host_key_epoch = 0;
        assert!(matches!(
            zero_coord.validate(),
            Err(HybridRuntimeError::TrustStoreInvalid(_))
        ));

        let mut zero_node = sample_trust_store(&node_kp, &owner_kp, &pm_kp, true);
        zero_node.approved_nodes[0].host_key_epoch = 0;
        assert!(matches!(
            zero_node.validate(),
            Err(HybridRuntimeError::TrustStoreInvalid(_))
        ));
    }

    #[test]
    fn trust_store_lock_allows_live_revoke_while_state_dir_lock_is_held() {
        let state_dir = TempDir::new("af-rt-split-lock");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        let store = sample_trust_store(&node_kp, &owner_kp, &pm_kp, true);
        enroll_trust_store_locked(&state_dir.path, &store).unwrap();

        let _exec_lock = StateDirLock::acquire(&state_dir.path).unwrap();
        let rotated = rotate_trust_store_auth_session_locked(
            &state_dir.path,
            "auth-sess-live-2".to_string(),
            None,
        )
        .unwrap();
        assert_eq!(rotated.auth_session_id, "auth-sess-live-2");
        assert!(rotated.active);

        let revoked = revoke_trust_store_auth_session_locked(&state_dir.path).unwrap();
        assert!(!revoked.active);
    }

    #[test]
    fn read_live_auth_session_fails_closed_when_trust_store_vanishes_or_becomes_symlink() {
        let state_dir = TempDir::new("af-rt-vanish");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        let store = sample_trust_store(&node_kp, &owner_kp, &pm_kp, true);
        save_trust_store(&state_dir.path, &store).unwrap();

        let runner = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        let runtime =
            HybridNodeRuntime::load_from_state_dir(&state_dir.path, runner, Arc::new(|| 5_000))
                .unwrap();
        assert!(runtime.read_live_auth_session().unwrap().active);

        let trust_path = state_dir.path.join(HYBRID_TRUST_STORE_FILE);
        fs::remove_file(&trust_path).unwrap();
        assert!(matches!(
            runtime.read_live_auth_session(),
            Err(HybridRuntimeError::TrustStoreMissing(_))
        ));

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(state_dir.path.join("nonexistent.json"), &trust_path)
                .unwrap();
            assert!(matches!(
                runtime.read_live_auth_session(),
                Err(HybridRuntimeError::UnsafePath(_))
            ));
        }
    }

    struct RevokingRunner {
        state_dir: PathBuf,
        calls: Mutex<usize>,
    }

    impl FixedCommandRunner for RevokingRunner {
        fn run_fixed(
            &self,
            _spec: FixedExecutorCommandSpec,
            _workdir: &Path,
            _prepared: &PreparedHybridExecution,
            ctx: FixedCommandContext<'_>,
        ) -> Result<FixedCommandOutput, HybridRuntimeError> {
            *self.calls.lock().unwrap_or_else(PoisonError::into_inner) += 1;
            revoke_trust_store_auth_session_locked(&self.state_dir).unwrap();
            if let Some(check) = ctx.authority_check {
                check()?;
            }
            Ok(FixedCommandOutput {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                mobile_qa_binding: None,
                qa_summary_sha256: None,
            })
        }
    }

    #[test]
    fn empty_evidence_execution_blocks_report_on_post_spawn_revoke_and_persists_unknown() {
        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        let state_dir = TempDir::new("af-rt-empty-ev");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        let store = sample_trust_store(&node_kp, &owner_kp, &pm_kp, true);
        enroll_trust_store_locked(&state_dir.path, &store).unwrap();

        let runner = Arc::new(RevokingRunner {
            state_dir: state_dir.path.clone(),
            calls: Mutex::new(0),
        });
        let runtime =
            HybridNodeRuntime::load_from_state_dir(&state_dir.path, runner, Arc::new(|| 5_000))
                .unwrap();
        runtime
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        let (reg, mut req) =
            build_request("lease-rev-empty", 1, &commit_sha, bundle_bytes, &node_kp);
        req.evidence_payloads.clear();
        runtime.register_node(reg, 5_000).unwrap();
        assert!(matches!(
            runtime.execute(req),
            Err(HybridRuntimeError::AuthSessionInactive)
        ));

        let persisted = load_persisted_state(&state_dir.path).unwrap().unwrap();
        assert_eq!(persisted.active_leases.len(), 1);
        assert_eq!(persisted.active_leases[0].lease_id, "lease-rev-empty");
        assert_eq!(persisted.active_leases[0].status, ActiveLeaseState::Unknown);
    }

    #[test]
    fn completed_lease_persists_invalidated_and_blocks_cross_process_replay() {
        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        let state_dir = TempDir::new("af-rt-replay");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();

        let runner = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        let rt1 = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner.clone(),
            Arc::new(|| 5_000),
        )
        .unwrap();
        rt1.pin_node_key(PinnedWorkerNodeKey {
            node_id: "mac-worker-rt".to_string(),
            host_key_epoch: 1,
            public_key: node_kp.public_key(),
        })
        .unwrap();
        let (reg1, req1) = build_request(
            "lease-replay-1",
            1,
            &commit_sha,
            bundle_bytes.clone(),
            &node_kp,
        );
        let mut aligned_store = sample_trust_store(&node_kp, &owner_kp, &pm_kp, true);
        aligned_store.owner_device.public_key_hex =
            encode_hex(req1.roots.owner_device.public_key.as_bytes());
        aligned_store.coordinator_host.public_key_hex =
            encode_hex(req1.roots.coordinator_host.public_key.as_bytes());
        enroll_trust_store_locked(&state_dir.path, &aligned_store).unwrap();
        rt1.register_node(reg1, 5_000).unwrap();
        let ok = rt1.execute(req1.clone()).unwrap();
        assert_eq!(ok.verified_evidence.len(), 1);
        let ev_path = evidence_lease_dir(&state_dir.path, "coord-seoul", "lease-replay-1")
            .join("summary.json");
        assert!(ev_path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::symlink_metadata(&ev_path).unwrap().permissions().mode() & 0o7777;
            assert_eq!(mode, 0o600);
        }

        let persisted = load_persisted_state(&state_dir.path).unwrap().unwrap();
        assert!(
            persisted
                .invalidated_leases
                .contains(&"lease-replay-1".to_string())
        );

        let rt2 =
            HybridNodeRuntime::load_from_state_dir(&state_dir.path, runner, Arc::new(|| 5_000))
                .unwrap();
        rt2.pin_node_key(PinnedWorkerNodeKey {
            node_id: "mac-worker-rt".to_string(),
            host_key_epoch: 1,
            public_key: node_kp.public_key(),
        })
        .unwrap();
        let (reg2, _) = build_request("lease-replay-1", 1, &commit_sha, bundle_bytes, &node_kp);
        rt2.register_node(reg2, 5_000).unwrap();
        assert!(matches!(
            rt2.execute(req1),
            Err(HybridRuntimeError::Admission(
                AdmissionError::LeaseInvalidated(ref id)
            )) if id == "lease-replay-1"
        ));
    }

    #[test]
    fn persisted_running_state_survives_crash_without_manual_save_and_becomes_unknown() {
        struct CrashingRunner {
            state_dir: PathBuf,
        }
        impl FixedCommandRunner for CrashingRunner {
            fn run_fixed(
                &self,
                _spec: FixedExecutorCommandSpec,
                _workdir: &Path,
                _prepared: &PreparedHybridExecution,
                _ctx: FixedCommandContext<'_>,
            ) -> Result<FixedCommandOutput, HybridRuntimeError> {
                let mid = load_persisted_state(&self.state_dir).unwrap().unwrap();
                assert_eq!(mid.active_leases.len(), 1);
                assert_eq!(mid.active_leases[0].status, ActiveLeaseState::Running);
                Err(HybridRuntimeError::CommandIo {
                    program: "cargo",
                    detail: "simulated crash".to_string(),
                })
            }
        }
        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        let state_dir = TempDir::new("af-rt-crash-run");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();
        let rt = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(CrashingRunner {
                state_dir: state_dir.path.clone(),
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        rt.pin_node_key(PinnedWorkerNodeKey {
            node_id: "mac-worker-rt".to_string(),
            host_key_epoch: 1,
            public_key: node_kp.public_key(),
        })
        .unwrap();
        let (reg, req) = build_request("lease-crash-1", 1, &commit_sha, bundle_bytes, &node_kp);
        rt.register_node(reg, 5_000).unwrap();
        assert!(rt.execute(req).is_err());

        let rt_restarted = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 35_000),
        )
        .unwrap();
        assert_eq!(
            rt_restarted.admission.lease_state("lease-crash-1"),
            Some(ActiveLeaseState::Unknown)
        );
    }

    #[cfg(unix)]
    #[test]
    fn exact_permissions_and_symlink_guards_cover_state_journals_and_lock() {
        use std::os::unix::fs::PermissionsExt;
        let state_dir = TempDir::new("af-rt-exact-perms");
        let tight_dir = state_dir.path.join("tight");
        fs::create_dir_all(&tight_dir).unwrap();
        fs::set_permissions(&tight_dir, fs::Permissions::from_mode(0o500)).unwrap();
        ensure_private_dir(&tight_dir).unwrap();
        assert_eq!(
            fs::symlink_metadata(&tight_dir)
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o700
        );

        let journals = state_dir.path.join("journals");
        fs::create_dir_all(&journals).unwrap();
        fs::set_permissions(&journals, fs::Permissions::from_mode(0o755)).unwrap();
        let runner = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        HybridNodeRuntime::load_from_state_dir(&state_dir.path, runner, Arc::new(|| 5_000))
            .unwrap();
        assert_eq!(
            fs::symlink_metadata(&journals)
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o700
        );

        let state_file = state_dir.path.join(HYBRID_RUNTIME_STATE_FILE);
        fs::write(&state_file, "{}").unwrap();
        fs::set_permissions(&state_file, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(
            load_persisted_state(&state_dir.path),
            Err(HybridRuntimeError::InsecurePermissions { mode: 0o700, .. })
        ));

        let lock_dir = TempDir::new("af-rt-lock-sym");
        std::os::unix::fs::symlink(
            lock_dir.path.join("dangling.lock"),
            lock_dir.path.join(HYBRID_RUNTIME_LOCK_FILE),
        )
        .unwrap();
        assert!(matches!(
            StateDirLock::acquire(&lock_dir.path),
            Err(HybridRuntimeError::UnsafePath(_))
        ));
    }

    #[test]
    fn evidence_snapshot_rejects_admission_authority_divergence_and_bad_expected_hash() {
        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        let state_dir = TempDir::new("af-rt-auth-div");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();
        let runner = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        let runtime =
            HybridNodeRuntime::load_from_state_dir(&state_dir.path, runner, Arc::new(|| 5_000))
                .unwrap();
        let binding = LeaseIdentityBinding {
            lease_id: "lease-div-1".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        runtime
            .admission
            .admit_lease_with_authority_and_expiry(&binding, "mac-worker-rt", "auth-sess-1", 30_000)
            .unwrap();
        runtime.admission.mark_running(&binding).unwrap();
        runtime
            .admission
            .rotate_auth_session("lease-div-1", "auth-sess-adm-2")
            .unwrap();
        assert!(matches!(
            runtime.live_evidence_snapshot("lease-div-1", 30_000, 0, 0, 4 * 1024 * 1024 * 1024),
            Err(HybridRuntimeError::Evidence(
                EvidenceGuardError::AuthSessionMismatch
            ))
        ));
        runtime
            .admission
            .rotate_auth_session("lease-div-1", "auth-sess-1")
            .unwrap();
        runtime
            .admission
            .reassign_lease_node("lease-div-1", "other-node")
            .unwrap();
        assert!(matches!(
            runtime.live_evidence_snapshot("lease-div-1", 30_000, 0, 0, 4 * 1024 * 1024 * 1024),
            Err(HybridRuntimeError::Evidence(
                EvidenceGuardError::NodeIdMismatch
            ))
        ));

        runtime
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        let (reg, mut bad_hash_req) =
            build_request("lease-bad-sha", 1, &commit_sha, bundle_bytes, &node_kp);
        bad_hash_req.target_device_id = "other-device".to_string();
        bad_hash_req.evidence_payloads[0].expected_sha256 = std::iter::repeat_n('0', 64).collect();
        runtime.register_node(reg, 5_000).unwrap();
        assert!(matches!(
            runtime.execute(bad_hash_req),
            Err(HybridRuntimeError::Evidence(
                EvidenceGuardError::ChunkDigestMismatch | EvidenceGuardError::FileDigestMismatch
            ))
        ));
    }

    #[test]
    fn mobile_qa_summary_parser_validates_binding_and_isolated_command_clears_env() {
        let valid_sha: String = std::iter::repeat_n('4', 64).collect();
        let summary = format!(
            r#"{{"runId":"dq-r1-ios-1","artifactSha256":"{valid_sha}","installedSha256":"{valid_sha}","suiteVersion":"2.0.0","devices":[{{"id":"ios-sim-1"}}]}}"#
        );
        let parsed = parse_mobile_qa_binding_from_summary_json(
            &summary,
            "dq-r1-ios-1",
            "ios-sim-1",
            "2.0.0",
        )
        .unwrap();
        assert_eq!(parsed.dedicated_device_id, "ios-sim-1");
        assert!(matches!(
            parse_mobile_qa_binding_from_summary_json(
                &summary,
                "dq-other-ios-1",
                "ios-sim-1",
                "2.0.0",
            ),
            Err(HybridRuntimeError::MobileQaRunIdMismatch { .. })
        ));

        let iso = IsolatedTempDir::create("af-iso-cmd").unwrap();
        let cmd = build_isolated_command(
            fixed_executor_command_spec(FixedMacExecutor::MacosGpuiBuild),
            &iso.path,
            &iso.path,
            SandboxLevel::Strict,
            None,
        )
        .unwrap();
        let envs: BTreeMap<String, String> = cmd
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().into_owned(),
                    v?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        assert_eq!(envs.get("PATH").map(String::as_str), Some(SAFE_FIXED_PATH));
        assert_eq!(
            envs.get("HOME").map(String::as_str),
            Some(iso.path.to_string_lossy().as_ref())
        );
        assert_eq!(
            envs.get("GIT_SSH_COMMAND").map(String::as_str),
            Some("/usr/bin/false")
        );
        assert!(!envs.contains_key("SSH_AUTH_SOCK"));
    }

    #[test]
    fn revoke_between_precheck_and_state_dir_lock_blocks_complete_and_journal() {
        let state_dir = TempDir::new("af-rt-lock-revoke");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();

        let runtime = Arc::new(
            HybridNodeRuntime::load_from_state_dir(
                &state_dir.path,
                Arc::new(StubFixedRunner {
                    verdict: QaVerdict::Pass,
                    exit_code: Some(0),
                    calls: Mutex::new(Vec::new()),
                    mobile_qa_binding: None,
                }),
                Arc::new(|| 5_000),
            )
            .unwrap(),
        );
        let binding = LeaseIdentityBinding {
            lease_id: "lease-lock-rev".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        runtime
            .admission
            .admit_lease_with_authority_and_expiry(&binding, "mac-worker-rt", "auth-sess-1", 30_000)
            .unwrap();
        runtime.admission.mark_running(&binding).unwrap();
        let journal =
            JobJournal::for_coordinator(&runtime.journal_base_dir, "coord-seoul").unwrap();
        let reserved = JournalEntry::new_reserved(
            "req-lock-rev".to_string(),
            "macos".to_string(),
            1,
            "dq-req-lock-rev-macos-1".to_string(),
            binding.lease_id.clone(),
        );
        journal.reserve_exclusive(&reserved).unwrap();
        let started = reserved.with_started(binding.lease_id.clone(), None);
        journal.update_atomic(&started).unwrap();

        assert!(
            runtime
                .verify_live_session_for_lease(
                    &binding.lease_id,
                    "auth-sess-1",
                    "mac-worker-rt",
                    true
                )
                .is_ok()
        );
        let lock = StateDirLock::acquire(&state_dir.path).unwrap();
        let rt_bg = Arc::clone(&runtime);
        let binding_bg = binding.clone();
        let journal_bg = journal.clone();
        let started_bg = started.clone();
        let handle = std::thread::spawn(move || {
            rt_bg.complete_and_record_journal_with_delta(
                CompleteLeaseArgs {
                    binding: &binding_bg,
                    journal: &journal_bg,
                    started_entry: &started_bg,
                    verdict: QaVerdict::Pass,
                    committed_delta: 0,
                    authority: CompletionAuthority {
                        node_id: "mac-worker-rt",
                        auth_session_id: "auth-sess-1",
                        expires_at_ms: 30_000,
                        trust_snapshot: None,
                    },
                },
                None,
            )
        });
        std::thread::sleep(Duration::from_millis(80));
        revoke_trust_store_auth_session_locked(&state_dir.path).unwrap();
        drop(lock);

        let err = handle.join().unwrap().unwrap_err();
        assert!(matches!(err, HybridRuntimeError::AuthSessionInactive));
        assert_eq!(
            runtime.admission.lease_state("lease-lock-rev"),
            Some(ActiveLeaseState::Running)
        );
        let entries = journal.list_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(matches!(entries[0].state, JournalState::Started { .. }));
    }

    #[test]
    fn sleep_state_persists_and_survives_stale_awake_merge() {
        let state_dir = TempDir::new("af-rt-sleep-persist");
        let rt = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        save_persisted_state(
            &state_dir.path,
            &HybridPersistedState {
                power_state: PowerState::Awake,
                connection_generation: 1,
                committed_evidence_bytes: 0,
                active_lease_ids: Vec::new(),
                active_leases: Vec::new(),
                invalidated_leases: Vec::new(),
            },
        )
        .unwrap();
        rt.on_sleep_event("mac-worker-rt").unwrap();
        let on_disk = load_persisted_state(&state_dir.path).unwrap().unwrap();
        assert_eq!(on_disk.power_state, PowerState::Sleeping);

        let rt_reload = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        assert_eq!(rt_reload.power_state(), PowerState::Sleeping);

        rt.on_wake_event("mac-worker-rt").unwrap();
        let woken = load_persisted_state(&state_dir.path).unwrap().unwrap();
        assert_eq!(woken.power_state, PowerState::Awake);
    }

    #[test]
    fn qa_evidence_rejects_duplicate_paths_and_mismatched_uploaded_summary() {
        let (_src, commit_sha, bundle_bytes) =
            build_bundle(&[("mobile/ios/App.swift", "struct App {}\n")]);
        let state_dir = TempDir::new("af-rt-dup-sum");
        let node_kp = IdentityKeypair::generate().unwrap();
        let valid_sha: String = std::iter::repeat_n('3', 64).collect();
        let runner = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: Some(MobileQaEvidenceBinding {
                artifact_sha256: valid_sha.clone(),
                installed_bundle_sha256: valid_sha.clone(),
                actual_run_id: "dq-req-lease-qa-dup-ios-1".to_string(),
                dedicated_device_id: "ios-sim-rt".to_string(),
                suite_version: "1.0.0".to_string(),
            }),
        });
        let runtime =
            HybridNodeRuntime::load_from_state_dir(&state_dir.path, runner, Arc::new(|| 5_000))
                .unwrap();
        runtime.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-qa-1".to_string(),
            node_id: "mac-qa-rt".to_string(),
            active: true,
        });
        runtime
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-qa-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();

        let (reg, mut dup_req) =
            build_qa_request("lease-qa-dup", &commit_sha, bundle_bytes.clone(), &node_kp);
        let dup_item = dup_req.evidence_payloads[0].clone();
        dup_req.evidence_payloads.push(HybridEvidencePayload {
            upload_id: "up-dup-2".to_string(),
            rel_path: "SUMMARY.JSON".to_string(),
            ..dup_item
        });
        runtime.register_node(reg, 5_000).unwrap();
        assert!(matches!(
            runtime.execute(dup_req),
            Err(HybridRuntimeError::DuplicateEvidencePath(_))
        ));
        assert_eq!(runtime.total_committed_bytes(), 0);

        let (reg2, mut mismatch_req) =
            build_qa_request("lease-qa-mismatch", &commit_sha, bundle_bytes, &node_kp);
        mismatch_req.evidence_payloads[0].bytes = br#"{"ok":true}"#.to_vec();
        mismatch_req.evidence_payloads[0].expected_sha256 =
            af_redact::sha256_hex(br#"{"ok":true}"#);
        let runner_mismatch = Arc::new(QaStubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: Some(MobileQaEvidenceBinding {
                artifact_sha256: valid_sha.clone(),
                installed_bundle_sha256: valid_sha,
                actual_run_id: "dq-req-lease-qa-mismatch-ios-1".to_string(),
                dedicated_device_id: "ios-sim-rt".to_string(),
                suite_version: "1.0.0".to_string(),
            }),
            qa_summary_sha256: Some(af_redact::sha256_hex(br#"{"ok":true}"#)),
        });
        let rt_mismatch = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner_mismatch,
            Arc::new(|| 5_000),
        )
        .unwrap();
        rt_mismatch.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-qa-1".to_string(),
            node_id: "mac-qa-rt".to_string(),
            active: true,
        });
        rt_mismatch
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-qa-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        rt_mismatch.register_node(reg2, 5_000).unwrap();
        assert!(matches!(
            rt_mismatch.execute(mismatch_req),
            Err(HybridRuntimeError::Executor(
                IsolatedExecutorError::MissingMobileQaBinding
            ))
        ));
        let ev_dir = evidence_lease_dir(&state_dir.path, "coord-seoul", "lease-qa-mismatch");
        assert!(!ev_dir.exists());
        assert_eq!(rt_mismatch.total_committed_bytes(), 0);

        let summary_bytes = br#"{"ok":true}"#.to_vec();
        let verified_sum = vec![
            VerifiedEvidenceUpload {
                upload_id: "u1".to_string(),
                lease_id: "l1".to_string(),
                coordinator_host_id: "coord".to_string(),
                auth_session_id: "s1".to_string(),
                node_id: "n1".to_string(),
                artifact_rel_path: "summary.json".to_string(),
                total_bytes: summary_bytes.len() as u64,
                total_chunks: 1,
                file_sha256: af_redact::sha256_hex(&summary_bytes),
            },
            VerifiedEvidenceUpload {
                upload_id: "u2".to_string(),
                lease_id: "l1".to_string(),
                coordinator_host_id: "coord".to_string(),
                auth_session_id: "s1".to_string(),
                node_id: "n1".to_string(),
                artifact_rel_path: "report.json".to_string(),
                total_bytes: 2,
                total_chunks: 1,
                file_sha256: af_redact::sha256_hex(b"{}"),
            },
        ];
        let payloads = vec![
            HybridEvidencePayload {
                upload_id: "u1".to_string(),
                rel_path: "summary.json".to_string(),
                content_type: "application/json".to_string(),
                bytes: summary_bytes,
                expected_sha256: af_redact::sha256_hex(br#"{"ok":true}"#),
                available_free_bytes: 4 * 1024 * 1024 * 1024,
            },
            HybridEvidencePayload {
                upload_id: "u2".to_string(),
                rel_path: "report.json".to_string(),
                content_type: "application/json".to_string(),
                bytes: b"{}".to_vec(),
                expected_sha256: af_redact::sha256_hex(b"{}"),
                available_free_bytes: 4 * 1024 * 1024 * 1024,
            },
        ];
        let wrong_sha: String = std::iter::repeat_n('a', 64).collect();
        assert!(matches!(
            validate_required_qa_evidence(&payloads, &verified_sum, Some(&wrong_sha), None),
            Err(HybridRuntimeError::EvidenceSummaryMismatch { .. })
        ));
    }

    #[test]
    fn evidence_budget_under_lock_preserves_lease_cleans_staged_and_syncs_guard() {
        let state_dir = TempDir::new("af-rt-budget-lock");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();
        let runtime = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        let binding = LeaseIdentityBinding {
            lease_id: "lease-b-lock".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        runtime
            .admission
            .admit_lease_with_authority_and_expiry(&binding, "mac-worker-rt", "auth-sess-1", 30_000)
            .unwrap();
        runtime.admission.mark_running(&binding).unwrap();

        let disk_total = HYBRID_EVIDENCE_MAX_TOTAL_BYTES - 5;
        save_persisted_state(
            &state_dir.path,
            &HybridPersistedState {
                power_state: PowerState::Awake,
                connection_generation: 1,
                committed_evidence_bytes: disk_total,
                active_lease_ids: vec!["lease-b-lock".to_string()],
                active_leases: runtime.admission.persisted_active_leases(),
                invalidated_leases: Vec::new(),
            },
        )
        .unwrap();

        let paths =
            prepare_evidence_target_path(&state_dir.path, "coord-seoul", "lease-b-lock", "out.bin")
                .unwrap();
        let lease_dir = paths.final_lease_dir.clone();
        let final_path = paths.final_path.clone();
        let (tmp_path, mut file) = create_evidence_temp_file(&paths.staging_parent_dir).unwrap();
        file.write_all(&[7u8; 10]).unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut batch = StagedEvidenceBatch::default();
        batch.push(StagedEvidenceFile::from_prepared(
            paths,
            tmp_path.clone(),
            10,
            af_redact::sha256_hex(&[7u8; 10]),
        ));

        let journal =
            JobJournal::for_coordinator(&runtime.journal_base_dir, "coord-seoul").unwrap();
        let reserved = JournalEntry::new_reserved(
            "req-b-lock".to_string(),
            "macos".to_string(),
            1,
            "dq-req-b-lock-macos-1".to_string(),
            binding.lease_id.clone(),
        );
        journal.reserve_exclusive(&reserved).unwrap();
        let started = reserved.with_started(binding.lease_id.clone(), None);
        journal.update_atomic(&started).unwrap();

        let err = runtime
            .complete_and_record_journal_with_delta(
                CompleteLeaseArgs {
                    binding: &binding,
                    journal: &journal,
                    started_entry: &started,
                    verdict: QaVerdict::Pass,
                    committed_delta: 10,
                    authority: CompletionAuthority {
                        node_id: "mac-worker-rt",
                        auth_session_id: "auth-sess-1",
                        expires_at_ms: 30_000,
                        trust_snapshot: None,
                    },
                },
                Some(&mut batch),
            )
            .unwrap_err();
        batch.cleanup_now();
        assert!(matches!(
            err,
            HybridRuntimeError::Evidence(EvidenceGuardError::Protocol(
                af_protocol::HybridWorkerError::BudgetExceeded { kind: "total", .. }
            ))
        ));
        assert_eq!(
            runtime.admission.lease_state("lease-b-lock"),
            Some(ActiveLeaseState::Running)
        );
        assert_eq!(runtime.total_committed_bytes(), disk_total);
        assert!(!tmp_path.exists());
        assert!(!final_path.exists());
        assert!(!lease_dir.exists());

        let zero_dir = TempDir::new("af-rt-budget-zero");
        save_persisted_state(
            &zero_dir.path,
            &HybridPersistedState {
                power_state: PowerState::Awake,
                connection_generation: 1,
                committed_evidence_bytes: 512,
                active_lease_ids: Vec::new(),
                active_leases: Vec::new(),
                invalidated_leases: Vec::new(),
            },
        )
        .unwrap();
        let rt_zero = HybridNodeRuntime::load_from_state_dir(
            &zero_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        rt_zero.evidence_guard.set_total_committed_bytes(0).unwrap();
        rt_zero
            .sync_and_save_state(&zero_dir.path, None, 0, || Ok(()))
            .unwrap();
        assert_eq!(rt_zero.total_committed_bytes(), 512);
    }

    #[test]
    fn staged_file_allocated_bytes_compensates_written_bytes() {
        let dir = TempDir::new("af-rt-free-space");
        let (tmp_path, mut file) = create_evidence_temp_file(&dir.path).unwrap();
        let payload = vec![0x5au8; 16 * 1024];
        file.write_all(&payload).unwrap();
        file.sync_all().unwrap();
        let alloc = staged_file_allocated_bytes(&file, payload.len() as u64);
        assert!(alloc >= payload.len() as u64);
        drop(file);
        let _ = fs::remove_file(&tmp_path);

        let min_free = af_protocol::HYBRID_EVIDENCE_MIN_FREE_BYTES;
        let initial = min_free + 100;
        let live_after_block = initial - 4_096;
        let commit_free = effective_commit_free_bytes(live_after_block, initial, initial, 1, 4_096);
        assert_eq!(commit_free - 1, min_free + 100 - 4_096);
        assert!(commit_free - 1 < min_free);
        let capped = effective_commit_free_bytes(initial + 8_192, initial, initial, 1, 4_096);
        assert_eq!(capped - 1, min_free + 100 - 4_096);
    }

    #[test]
    fn personal_signing_identity_and_isolated_sandbox_fail_closed() {
        let iso = IsolatedTempDir::create("af-iso-unset-home").unwrap();
        assert!(matches!(
            build_isolated_command(
                fixed_executor_command_spec(FixedMacExecutor::MacosGpuiBuild),
                &iso.path,
                &iso.path,
                SandboxLevel::Isolated,
                None,
            ),
            Err(HybridRuntimeError::IsolationUnavailable(_))
        ));

        let fake_home = TempDir::new("af-fake-home");
        let ssh_dir = fake_home.path.join(".ssh");
        fs::create_dir_all(&ssh_dir).unwrap();
        fs::write(ssh_dir.join("known_hosts"), "github.com ssh-ed25519 AAA\n").unwrap();
        fs::write(ssh_dir.join("deploy.pub"), "ssh-ed25519 AAA test\n").unwrap();
        check_ssh_dir_no_private_identity(&ssh_dir).unwrap();

        fs::write(ssh_dir.join("custom_deploy_key"), "secret").unwrap();
        assert!(matches!(
            check_ssh_dir_no_private_identity(&ssh_dir),
            Err(HybridRuntimeError::UnsafeExecutionAccount(_))
        ));
        fs::remove_file(ssh_dir.join("custom_deploy_key")).unwrap();

        fs::write(
            ssh_dir.join("sneaky.pub"),
            "-----BEGIN OPENSSH PRIVATE KEY-----",
        )
        .unwrap();
        assert!(matches!(
            check_ssh_dir_no_private_identity(&ssh_dir),
            Err(HybridRuntimeError::UnsafeExecutionAccount(_))
        ));

        let gnupg_dir = fake_home.path.join(".gnupg");
        fs::create_dir_all(gnupg_dir.join("openpgp-revocs.d")).unwrap();
        fs::write(gnupg_dir.join("openpgp-revocs.d/rev.asc"), "rev").unwrap();
        assert!(matches!(
            check_gnupg_dir_no_private_identity(&gnupg_dir),
            Err(HybridRuntimeError::UnsafeExecutionAccount(_))
        ));

        let gnupg_upper = TempDir::new("af-gnupg-upper");
        fs::write(gnupg_upper.path.join("SECRING.GPG"), "secret").unwrap();
        assert!(matches!(
            check_gnupg_dir_no_private_identity(&gnupg_upper.path),
            Err(HybridRuntimeError::UnsafeExecutionAccount(_))
        ));
        fs::remove_file(gnupg_upper.path.join("SECRING.GPG")).unwrap();
        fs::create_dir_all(gnupg_upper.path.join("PRIVATE-KEYS-V1.D")).unwrap();
        fs::write(
            gnupg_upper.path.join("PRIVATE-KEYS-V1.D/abc.key"),
            "private",
        )
        .unwrap();
        assert!(matches!(
            check_gnupg_dir_no_private_identity(&gnupg_upper.path),
            Err(HybridRuntimeError::UnsafeExecutionAccount(_))
        ));

        let ssh_upper = TempDir::new("af-ssh-upper");
        fs::write(ssh_upper.path.join("KNOWN_HOSTS"), "host key\n").unwrap();
        fs::write(ssh_upper.path.join("DEPLOY.PUB"), "ssh-ed25519 AAA\n").unwrap();
        check_ssh_dir_no_private_identity(&ssh_upper.path).unwrap();
        fs::write(
            ssh_upper.path.join("SNEAKY.PUB"),
            "-----BEGIN OPENSSH PRIVATE KEY-----",
        )
        .unwrap();
        assert!(matches!(
            check_ssh_dir_no_private_identity(&ssh_upper.path),
            Err(HybridRuntimeError::UnsafeExecutionAccount(_))
        ));

        let gh_dir = fake_home.path.join(".config/gh");
        fs::create_dir_all(&gh_dir).unwrap();
        fs::write(gh_dir.join("config.yml"), "git_protocol: ssh\n").unwrap();
        assert!(matches!(
            check_gh_config_dir_no_identity(&fake_home.path),
            Err(HybridRuntimeError::UnsafeExecutionAccount(_))
        ));

        let gh_upper_home = TempDir::new("af-gh-upper-home");
        fs::create_dir_all(gh_upper_home.path.join(".config/GH")).unwrap();
        fs::write(
            gh_upper_home.path.join(".config/GH/hosts.yml"),
            "github.com:\n",
        )
        .unwrap();
        assert!(matches!(
            check_gh_config_dir_no_identity(&gh_upper_home.path),
            Err(HybridRuntimeError::UnsafeExecutionAccount(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn sandbox_deny_profile_includes_raw_and_canonical_home_and_deduplicates() {
        let base = TempDir::new("af-sandbox-home-canon");
        let real_home = base.path.join("real-home");
        fs::create_dir_all(real_home.join(".ssh")).unwrap();
        let link_home = base.path.join("link-home");
        std::os::unix::fs::symlink(&real_home, &link_home).unwrap();
        let real_ssh_target = base.path.join("actual-ssh");
        fs::create_dir_all(&real_ssh_target).unwrap();
        let real_home_canonical = fs::canonicalize(&real_home).unwrap();
        fs::remove_dir(real_home.join(".ssh")).unwrap();
        std::os::unix::fs::symlink(&real_ssh_target, real_home.join(".ssh")).unwrap();
        let real_ssh_canonical = fs::canonicalize(&real_ssh_target).unwrap();

        let link_profile = build_sandbox_deny_profile(&link_home);
        for sub in [".ssh", ".gnupg", ".aws", ".config/gh"] {
            let raw_clause = format!("(subpath \"{}\")", link_home.join(sub).to_string_lossy());
            let canon_clause = format!(
                "(subpath \"{}\")",
                real_home_canonical.join(sub).to_string_lossy()
            );
            assert_eq!(link_profile.matches(&raw_clause).count(), 1);
            assert_eq!(link_profile.matches(&canon_clause).count(), 1);
        }
        let ssh_target_clause = format!("(subpath \"{}\")", real_ssh_canonical.to_string_lossy());
        assert_eq!(link_profile.matches(&ssh_target_clause).count(), 1);

        let canon_profile = build_sandbox_deny_profile(&real_home_canonical);
        for sub in [".ssh", ".gnupg", ".aws", ".config/gh"] {
            let canon_clause = format!(
                "(subpath \"{}\")",
                real_home_canonical.join(sub).to_string_lossy()
            );
            assert_eq!(canon_profile.matches(&canon_clause).count(), 1);
        }
        assert_eq!(canon_profile.matches(&ssh_target_clause).count(), 1);
        assert_eq!(canon_profile.matches("(subpath ").count(), 5);

        let missing_home = base.path.join("does-not-exist-home");
        let missing_profile = build_sandbox_deny_profile(&missing_home);
        assert_eq!(missing_profile.matches("(subpath ").count(), 4);
        for sub in [".ssh", ".gnupg", ".aws", ".config/gh"] {
            let raw_clause = format!("(subpath \"{}\")", missing_home.join(sub).to_string_lossy());
            assert_eq!(missing_profile.matches(&raw_clause).count(), 1);
        }

        if Path::new(SANDBOX_EXEC_BIN).exists() {
            let iso = IsolatedTempDir::create("af-iso-canon").unwrap();
            let cmd = build_isolated_command(
                fixed_executor_command_spec(FixedMacExecutor::MacosGpuiBuild),
                &iso.path,
                &iso.path,
                SandboxLevel::Isolated,
                Some(&link_home),
            )
            .unwrap();
            let args: Vec<String> = cmd
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            assert_eq!(args[0], "-p");
            assert_eq!(args[1], link_profile);
        }
    }

    #[test]
    fn detect_host_sleep_jump_triggers_and_persists_sleeping() {
        let state_dir = TempDir::new("af-rt-sleep-jump");
        let rt = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        {
            let mut baseline = rt
                .sleep_baseline
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            baseline.1 =
                SystemTime::now() - Duration::from_millis(SLEEP_DRIFT_TOLERANCE_MS + 2_000);
        }
        assert!(matches!(
            rt.detect_host_sleep_jump("mac-worker-rt"),
            Err(HybridRuntimeError::HostSleepDetected)
        ));
        assert_eq!(rt.power_state(), PowerState::Sleeping);
        let persisted = load_persisted_state(&state_dir.path).unwrap().unwrap();
        assert_eq!(persisted.power_state, PowerState::Sleeping);
    }

    #[cfg(unix)]
    #[test]
    fn spawn_and_poll_with_authority_kills_child_and_grandchild_on_revoke() {
        let dir = TempDir::new("af-rt-kill-pgid");
        let pid_file = dir.path.join("grandchild.pid");
        let script = format!("sleep 30 & echo $! > {}; wait", pid_file.display());
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", &script]);
        let checks = AtomicU64::new(0);
        let err = spawn_and_poll_with_authority(
            cmd,
            "sh",
            Some(&|| {
                let n = checks.fetch_add(1, Ordering::SeqCst);
                if pid_file.exists() && n >= 2 {
                    Err(HybridRuntimeError::AuthSessionInactive)
                } else {
                    Ok(())
                }
            }),
        )
        .unwrap_err();
        assert!(matches!(err, HybridRuntimeError::AuthSessionInactive));
        let pid_str = fs::read_to_string(&pid_file).unwrap();
        let grandchild_pid = pid_str.trim();
        let mut alive = true;
        for _ in 0..20 {
            let status = Command::new("/bin/kill")
                .args(["-0", grandchild_pid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap();
            if !status.success() {
                alive = false;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            !alive,
            "grandchild pid {grandchild_pid} still alive after revoke"
        );
    }

    #[test]
    fn crash_recovery_loads_uncleaned_persisted_running_lease_without_reexec() {
        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        let state_dir = TempDir::new("af-rt-real-crash");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();

        let (reg, req) = build_request(
            "lease-real-crash",
            1,
            &commit_sha,
            bundle_bytes.clone(),
            &node_kp,
        );
        save_persisted_state(
            &state_dir.path,
            &HybridPersistedState {
                power_state: PowerState::Awake,
                connection_generation: 1,
                committed_evidence_bytes: 0,
                active_lease_ids: vec!["lease-real-crash".to_string()],
                active_leases: vec![PersistedActiveLeaseRecord {
                    lease_id: "lease-real-crash".to_string(),
                    coordinator_host_id: "coord-seoul".to_string(),
                    target_device_id: "mac-device-rt".to_string(),
                    lease_epoch: 1,
                    connection_generation: 1,
                    status: ActiveLeaseState::Running,
                    node_id: Some("mac-worker-rt".to_string()),
                    auth_session_id: Some("auth-sess-1".to_string()),
                    expires_at_ms: 30_000,
                }],
                invalidated_leases: Vec::new(),
            },
        )
        .unwrap();
        let journal =
            JobJournal::for_coordinator(state_dir.path.join("journals"), "coord-seoul").unwrap();
        let reserved = JournalEntry::new_reserved(
            req.request_id.clone(),
            req.platform.clone(),
            req.attempt,
            "dq-req-lease-real-crash-macos-1".to_string(),
            "lease-real-crash".to_string(),
        );
        journal.reserve_exclusive(&reserved).unwrap();
        journal
            .update_atomic(&reserved.with_started("lease-real-crash".to_string(), None))
            .unwrap();

        let runner_before = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        let rt_before = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner_before.clone(),
            Arc::new(|| 10_000),
        )
        .unwrap();
        rt_before
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        rt_before.register_node(reg.clone(), 10_000).unwrap();
        assert_eq!(
            rt_before.admission.lease_state("lease-real-crash"),
            Some(ActiveLeaseState::Running)
        );
        assert!(matches!(
            rt_before.execute(req.clone()),
            Err(HybridRuntimeError::Admission(
                AdmissionError::DuplicateLease(ref id)
            )) if id == "lease-real-crash"
        ));
        assert!(
            runner_before
                .calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        );

        save_persisted_state(
            &state_dir.path,
            &HybridPersistedState {
                power_state: PowerState::Awake,
                connection_generation: 1,
                committed_evidence_bytes: 0,
                active_lease_ids: vec!["lease-real-crash".to_string()],
                active_leases: vec![PersistedActiveLeaseRecord {
                    lease_id: "lease-real-crash".to_string(),
                    coordinator_host_id: "coord-seoul".to_string(),
                    target_device_id: "mac-device-rt".to_string(),
                    lease_epoch: 1,
                    connection_generation: 1,
                    status: ActiveLeaseState::Running,
                    node_id: Some("mac-worker-rt".to_string()),
                    auth_session_id: Some("auth-sess-1".to_string()),
                    expires_at_ms: 30_000,
                }],
                invalidated_leases: Vec::new(),
            },
        )
        .unwrap();
        let runner_after = Arc::new(StubFixedRunner {
            verdict: QaVerdict::Pass,
            exit_code: Some(0),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
        });
        let rt_after = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner_after.clone(),
            Arc::new(|| 35_000),
        )
        .unwrap();
        assert_eq!(
            rt_after.admission.lease_state("lease-real-crash"),
            Some(ActiveLeaseState::Unknown)
        );
        rt_after
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-worker-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        let (reg_after, req_after) = build_request_with_expiry(
            "lease-real-crash",
            1,
            40_000,
            &commit_sha,
            bundle_bytes,
            &node_kp,
        );
        rt_after.register_node(reg_after, 35_000).unwrap();
        assert!(matches!(
            rt_after.execute(req_after),
            Err(HybridRuntimeError::Admission(
                AdmissionError::LeaseInvalidated(ref id)
            )) if id == "lease-real-crash"
        ));
        assert!(
            runner_after
                .calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        );
    }

    #[test]
    fn qa_fail_verdict_requires_runner_summary_and_matching_digest() {
        let (_src, commit_sha, bundle_bytes) =
            build_bundle(&[("mobile/ios/App.swift", "struct App {}\n")]);
        let state_dir = TempDir::new("af-rt-qa-fail-sum");
        let node_kp = IdentityKeypair::generate().unwrap();

        let runner_no_summary = Arc::new(QaStubFixedRunner {
            verdict: QaVerdict::Fail,
            exit_code: Some(1),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
            qa_summary_sha256: None,
        });
        let rt_missing = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner_no_summary,
            Arc::new(|| 5_000),
        )
        .unwrap();
        rt_missing.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-qa-1".to_string(),
            node_id: "mac-qa-rt".to_string(),
            active: true,
        });
        rt_missing
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-qa-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        let (reg1, req1) = build_qa_request(
            "lease-qa-fail-missing",
            &commit_sha,
            bundle_bytes.clone(),
            &node_kp,
        );
        rt_missing.register_node(reg1, 5_000).unwrap();
        assert!(matches!(
            rt_missing.execute(req1),
            Err(HybridRuntimeError::MissingRequiredEvidence(_))
        ));
        assert_eq!(rt_missing.total_committed_bytes(), 0);

        let wrong_digest: String = std::iter::repeat_n('f', 64).collect();
        let runner_mismatch = Arc::new(QaStubFixedRunner {
            verdict: QaVerdict::Fail,
            exit_code: Some(1),
            calls: Mutex::new(Vec::new()),
            mobile_qa_binding: None,
            qa_summary_sha256: Some(wrong_digest),
        });
        let rt_mismatch = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            runner_mismatch,
            Arc::new(|| 5_000),
        )
        .unwrap();
        rt_mismatch.set_live_auth_session(LocalAuthSessionState {
            auth_session_id: "auth-qa-1".to_string(),
            node_id: "mac-qa-rt".to_string(),
            active: true,
        });
        rt_mismatch
            .pin_node_key(PinnedWorkerNodeKey {
                node_id: "mac-qa-rt".to_string(),
                host_key_epoch: 1,
                public_key: node_kp.public_key(),
            })
            .unwrap();
        let (reg2, req2) = build_qa_request(
            "lease-qa-fail-mismatch",
            &commit_sha,
            bundle_bytes,
            &node_kp,
        );
        rt_mismatch.register_node(reg2, 5_000).unwrap();
        assert!(matches!(
            rt_mismatch.execute(req2),
            Err(HybridRuntimeError::EvidenceSummaryMismatch { .. })
        ));
        assert_eq!(rt_mismatch.total_committed_bytes(), 0);
    }

    #[test]
    fn staged_evidence_cleanup_prunes_nested_ancestors_and_commit_clears_files() {
        let dir = TempDir::new("af-rt-nested-ev");
        let paths =
            prepare_evidence_target_path(&dir.path, "coord-a", "lease-nest", "a/b/shot.png")
                .unwrap();
        let staging_lease_dir = paths.staging_lease_dir.clone();
        let lease_dir = paths.final_lease_dir.clone();
        let parent_dir = paths.final_parent_dir.clone();
        let final_path = paths.final_path.clone();
        assert!(staging_lease_dir.exists());
        assert!(!dir.path.join(HYBRID_EVIDENCE_DIR).exists());
        let (tmp_path, mut file) = create_evidence_temp_file(&paths.staging_parent_dir).unwrap();
        file.write_all(b"pngdata").unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut batch = StagedEvidenceBatch::default();
        batch.push(StagedEvidenceFile::from_prepared(
            paths,
            tmp_path,
            7,
            af_redact::sha256_hex(b"pngdata"),
        ));
        batch.finalize_all().unwrap();
        assert!(final_path.exists());
        batch.cleanup_now();
        assert!(!final_path.exists());
        assert!(!parent_dir.exists());
        assert!(!lease_dir.join("a").exists());
        assert!(!lease_dir.exists());
        assert!(!staging_lease_dir.exists());

        let paths2 =
            prepare_evidence_target_path(&dir.path, "coord-a", "lease-commit", "a/b/ok.png")
                .unwrap();
        let staging_lease_dir2 = paths2.staging_lease_dir.clone();
        let final_path2 = paths2.final_path.clone();
        let (tmp_path2, mut file2) = create_evidence_temp_file(&paths2.staging_parent_dir).unwrap();
        file2.write_all(b"okdata").unwrap();
        file2.sync_all().unwrap();
        drop(file2);
        let mut committed_batch = StagedEvidenceBatch::default();
        committed_batch.push(StagedEvidenceFile::from_prepared(
            paths2,
            tmp_path2,
            6,
            af_redact::sha256_hex(b"okdata"),
        ));
        committed_batch.finalize_all().unwrap();
        committed_batch.mark_committed();
        committed_batch.cleanup_now();
        assert!(final_path2.exists());
        assert!(!staging_lease_dir2.exists());
    }

    #[cfg(unix)]
    #[test]
    fn inspect_hybrid_state_dir_rejects_symlinked_journals_and_0644_entries() {
        use std::os::unix::fs::PermissionsExt;

        let sym_state = TempDir::new("af-rt-sym-journals");
        let real_journals = TempDir::new("af-rt-real-journals");
        std::os::unix::fs::symlink(&real_journals.path, sym_state.path.join("journals")).unwrap();
        assert!(matches!(
            inspect_hybrid_state_dir(&sym_state.path),
            Err(HybridRuntimeError::UnsafePath(_))
        ));

        let perm_state = TempDir::new("af-rt-0644-entry");
        let journals_dir = perm_state.path.join("journals");
        ensure_private_dir(&journals_dir).unwrap();
        let journal = JobJournal::for_coordinator(&journals_dir, "coord-perm").unwrap();
        let entry = JournalEntry::new_reserved(
            "req-perm".to_string(),
            "ios".to_string(),
            1,
            "dq-perm".to_string(),
            "lease-perm".to_string(),
        );
        let entry_path = journal.reserve_exclusive(&entry).unwrap();
        fs::set_permissions(&entry_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            inspect_hybrid_state_dir(&perm_state.path),
            Err(HybridRuntimeError::Journal(JournalError::Io(_)))
        ));
    }

    #[test]
    fn on_revoke_event_propagates_state_save_error() {
        let state_dir = TempDir::new("af-rt-revoke-err");
        let rt = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        let state_file = state_dir.path.join(HYBRID_RUNTIME_STATE_FILE);
        fs::create_dir_all(&state_file).unwrap();
        let res = rt.on_revoke_event("mac-worker-rt");
        assert!(res.is_err());
        assert_eq!(rt.power_state(), PowerState::Revoked);
    }

    #[test]
    fn completion_rollback_does_not_double_subtract_total_committed_bytes() {
        let state_dir = TempDir::new("af-rt-no-double-sub");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();
        let runtime = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        let binding = LeaseIdentityBinding {
            lease_id: "lease-no-dbl".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        runtime
            .admission
            .admit_lease_with_authority_and_expiry(&binding, "mac-worker-rt", "auth-sess-1", 30_000)
            .unwrap();
        runtime.admission.mark_running(&binding).unwrap();

        let disk_total = HYBRID_EVIDENCE_MAX_TOTAL_BYTES - 5;
        save_persisted_state(
            &state_dir.path,
            &HybridPersistedState {
                power_state: PowerState::Awake,
                connection_generation: 1,
                committed_evidence_bytes: disk_total,
                active_lease_ids: vec!["lease-no-dbl".to_string()],
                active_leases: runtime.admission.persisted_active_leases(),
                invalidated_leases: Vec::new(),
            },
        )
        .unwrap();
        runtime
            .evidence_guard
            .set_total_committed_bytes(disk_total + 10)
            .unwrap();
        let journal =
            JobJournal::for_coordinator(&runtime.journal_base_dir, "coord-seoul").unwrap();
        let reserved = JournalEntry::new_reserved(
            "req-no-dbl".to_string(),
            "macos".to_string(),
            1,
            "dq-req-no-dbl-macos-1".to_string(),
            binding.lease_id.clone(),
        );
        journal.reserve_exclusive(&reserved).unwrap();
        let started = reserved.with_started(binding.lease_id.clone(), None);
        journal.update_atomic(&started).unwrap();

        let paths =
            prepare_evidence_target_path(&state_dir.path, "coord-seoul", "lease-no-dbl", "a.bin")
                .unwrap();
        let lease_dir = paths.final_lease_dir.clone();
        let (tmp_path, mut file) = create_evidence_temp_file(&paths.staging_parent_dir).unwrap();
        file.write_all(&[1u8; 10]).unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut batch = StagedEvidenceBatch::default();
        batch.push(StagedEvidenceFile::from_prepared(
            paths,
            tmp_path,
            10,
            af_redact::sha256_hex(&[1u8; 10]),
        ));

        let err = runtime
            .complete_and_record_journal_with_delta(
                CompleteLeaseArgs {
                    binding: &binding,
                    journal: &journal,
                    started_entry: &started,
                    verdict: QaVerdict::Pass,
                    committed_delta: 10,
                    authority: CompletionAuthority {
                        node_id: "mac-worker-rt",
                        auth_session_id: "auth-sess-1",
                        expires_at_ms: 30_000,
                        trust_snapshot: None,
                    },
                },
                Some(&mut batch),
            )
            .unwrap_err();
        assert!(matches!(
            err,
            HybridRuntimeError::Evidence(EvidenceGuardError::Protocol(
                af_protocol::HybridWorkerError::BudgetExceeded { kind: "total", .. }
            ))
        ));
        assert_eq!(runtime.total_committed_bytes(), disk_total);
        assert_eq!(
            runtime
                .evidence_guard
                .committed_job_bytes("coord-seoul", "lease-no-dbl")
                .unwrap(),
            0
        );
        assert!(!lease_dir.exists());
    }

    #[test]
    fn completion_revalidates_full_trust_store_estop_epoch_and_node_capabilities() {
        type TrustMutator = Box<dyn Fn(&mut HybridTrustStore) + Send + Sync>;
        struct MutateTrustRunner {
            state_dir: PathBuf,
            mutate: TrustMutator,
        }
        impl FixedCommandRunner for MutateTrustRunner {
            fn run_fixed(
                &self,
                _spec: FixedExecutorCommandSpec,
                _workdir: &Path,
                _prepared: &PreparedHybridExecution,
                _ctx: FixedCommandContext<'_>,
            ) -> Result<FixedCommandOutput, HybridRuntimeError> {
                let mut store = load_trust_store(&self.state_dir)?;
                (self.mutate)(&mut store);
                save_trust_store(&self.state_dir, &store)?;
                Ok(FixedCommandOutput {
                    verdict: QaVerdict::Pass,
                    exit_code: Some(0),
                    mobile_qa_binding: None,
                    qa_summary_sha256: None,
                })
            }
        }

        let cases: Vec<(&str, TrustMutator)> = vec![
            (
                "lease-b1-estop",
                Box::new(|store| {
                    store.current_estop_epoch = store.current_estop_epoch.saturating_add(1);
                }),
            ),
            (
                "lease-b1-unapprove",
                Box::new(|store| {
                    store.approved_nodes[0].approved = false;
                }),
            ),
            (
                "lease-b1-scope",
                Box::new(|store| {
                    store.approved_nodes[0].allowed_permission_scopes.clear();
                }),
            ),
            (
                "lease-b1-model",
                Box::new(|store| {
                    store.approved_nodes[0].approved_model = Some("model-other".to_string());
                }),
            ),
            (
                "lease-b1-sandbox",
                Box::new(|store| {
                    store.approved_nodes[0].sandbox_level = SandboxLevel::Isolated;
                }),
            ),
            (
                "lease-b1-coord",
                Box::new(|store| {
                    store.coordinator_host.host_key_epoch =
                        store.coordinator_host.host_key_epoch.saturating_add(1);
                }),
            ),
        ];

        let (_src, commit_sha, bundle_bytes) = build_bundle(&[(
            "experiments/desk-gpui/Cargo.toml",
            "[package]\nname=\"x\"\n",
        )]);
        for (lease_id, mutate) in cases {
            let state_dir = TempDir::new("af-rt-b1");
            let node_kp = IdentityKeypair::generate().unwrap();
            let owner_kp = IdentityKeypair::generate().unwrap();
            let pm_kp = IdentityKeypair::generate().unwrap();
            let (reg, req) =
                build_request(lease_id, 1, &commit_sha, bundle_bytes.clone(), &node_kp);
            let mut store = sample_trust_store(&node_kp, &owner_kp, &pm_kp, true);
            store.owner_device.public_key_hex =
                encode_hex(req.roots.owner_device.public_key.as_bytes());
            store.coordinator_host.public_key_hex =
                encode_hex(req.roots.coordinator_host.public_key.as_bytes());
            enroll_trust_store_locked(&state_dir.path, &store).unwrap();

            let runtime = HybridNodeRuntime::load_from_state_dir(
                &state_dir.path,
                Arc::new(MutateTrustRunner {
                    state_dir: state_dir.path.clone(),
                    mutate,
                }),
                Arc::new(|| 5_000),
            )
            .unwrap();
            runtime
                .pin_node_key(PinnedWorkerNodeKey {
                    node_id: "mac-worker-rt".to_string(),
                    host_key_epoch: 1,
                    public_key: node_kp.public_key(),
                })
                .unwrap();
            runtime.register_node(reg, 5_000).unwrap();

            assert!(
                runtime.execute(req).is_err(),
                "expected failure for {lease_id}"
            );
            let journal =
                JobJournal::for_coordinator(&runtime.journal_base_dir, "coord-seoul").unwrap();
            let entries = journal.list_entries().unwrap();
            assert_eq!(entries.len(), 1);
            assert!(matches!(entries[0].state, JournalState::Started { .. }));
            let ev_dir = evidence_lease_dir(&state_dir.path, "coord-seoul", lease_id);
            assert!(!ev_dir.exists());
            let persisted = load_persisted_state(&state_dir.path).unwrap().unwrap();
            assert!(!persisted.invalidated_leases.contains(&lease_id.to_string()));
            assert_eq!(persisted.committed_evidence_bytes, 0);
        }
    }

    #[test]
    fn qa_summary_provenance_removes_stale_summary_before_execution() {
        let dir = TempDir::new("af-rt-m1-summary");
        let summary_path = dir.path.join("summary.json");
        fs::write(&summary_path, br#"{"runId":"stale","ok":true}"#).unwrap();

        clear_stale_qa_summary(&summary_path).unwrap();
        assert!(!summary_path.exists());

        let status = Command::new("/usr/bin/true").status().unwrap();
        assert!(status.success());

        let ctx = FixedCommandContext {
            sandbox_level: SandboxLevel::Strict,
            target_device_id: "ios-sim-1",
            app_qa_run_id: "dq-run-1",
            expected_suite_version: Some("1.0.0"),
            authority_check: None,
        };
        assert!(matches!(
            read_qa_summary_output(&summary_path, QaVerdict::Pass, ctx),
            Err(HybridRuntimeError::MissingRequiredEvidence(_))
        ));

        #[cfg(unix)]
        {
            let target = dir.path.join("outside-target.json");
            fs::write(&target, br#"{"keep":true}"#).unwrap();
            std::os::unix::fs::symlink(&target, &summary_path).unwrap();
            assert!(matches!(
                clear_stale_qa_summary(&summary_path),
                Err(HybridRuntimeError::UnsafePath(_))
            ));
            assert!(target.exists());
        }
    }

    #[test]
    fn completion_journal_rollback_failure_preserves_evidence_and_startup_reconciles() {
        let state_dir = TempDir::new("af-rt-m2-rollback");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();
        let runtime = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        let binding = LeaseIdentityBinding {
            lease_id: "lease-m2-rb".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        runtime
            .admission
            .admit_lease_with_authority_and_expiry(&binding, "mac-worker-rt", "auth-sess-1", 30_000)
            .unwrap();
        runtime.admission.mark_running(&binding).unwrap();
        save_persisted_state(&state_dir.path, &runtime.persisted_state()).unwrap();

        let journal =
            JobJournal::for_coordinator(&runtime.journal_base_dir, "coord-seoul").unwrap();
        let reserved = JournalEntry::new_reserved(
            "req-m2-rb".to_string(),
            "macos".to_string(),
            1,
            "dq-req-m2-rb-macos-1".to_string(),
            binding.lease_id.clone(),
        );
        let entry_path = journal.reserve_exclusive(&reserved).unwrap();
        let started = reserved.with_started(binding.lease_id.clone(), None);
        journal.update_atomic(&started).unwrap();

        let paths =
            prepare_evidence_target_path(&state_dir.path, "coord-seoul", "lease-m2-rb", "out.bin")
                .unwrap();
        let final_path = paths.final_path.clone();
        let (tmp_path, mut file) = create_evidence_temp_file(&paths.staging_parent_dir).unwrap();
        file.write_all(b"keep-me").unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut batch = StagedEvidenceBatch::default();
        batch.push(StagedEvidenceFile::from_prepared(
            paths,
            tmp_path,
            7,
            af_redact::sha256_hex(b"keep-me"),
        ));

        let state_file_path = state_dir.path.join(HYBRID_RUNTIME_STATE_FILE);
        let fail_save_and_rollback = || {
            let _ = fs::remove_file(&state_file_path);
            fs::create_dir_all(&state_file_path).unwrap();
            let _ = fs::remove_file(&entry_path);
            fs::create_dir_all(&entry_path).unwrap();
        };
        let err = runtime
            .complete_and_record_journal_inner(
                CompleteLeaseArgs {
                    binding: &binding,
                    journal: &journal,
                    started_entry: &started,
                    verdict: QaVerdict::Pass,
                    committed_delta: 7,
                    authority: CompletionAuthority {
                        node_id: "mac-worker-rt",
                        auth_session_id: "auth-sess-1",
                        expires_at_ms: 30_000,
                        trust_snapshot: None,
                    },
                },
                Some(&mut batch),
                None,
                Some(&fail_save_and_rollback),
            )
            .unwrap_err();
        let _ = fs::remove_dir(&entry_path);
        let _ = fs::remove_dir(&state_file_path);
        assert!(
            err.to_string().contains("journal rollback failed"),
            "unexpected error: {err}"
        );
        assert!(final_path.exists());
        assert_eq!(
            runtime.admission.lease_state("lease-m2-rb"),
            Some(ActiveLeaseState::Unknown)
        );
        assert!(
            runtime
                .admission
                .persisted_invalidated_leases()
                .contains(&"lease-m2-rb".to_string())
        );
        assert!(matches!(
            runtime.admission.admit_lease_with_authority_and_expiry(
                &binding,
                "mac-worker-rt",
                "auth-sess-1",
                30_000,
            ),
            Err(AdmissionError::LeaseInvalidated(ref id)) if id == "lease-m2-rb"
        ));
        assert_eq!(runtime.total_committed_bytes(), 7);

        let reloaded_rb = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        assert_eq!(reloaded_rb.total_committed_bytes(), 7);
        let persisted_rb = load_persisted_state(&state_dir.path).unwrap().unwrap();
        assert_eq!(persisted_rb.committed_evidence_bytes, 7);
        assert!(matches!(
            reloaded_rb.sync_and_save_state(
                &state_dir.path,
                None,
                HYBRID_EVIDENCE_MAX_TOTAL_BYTES - 6,
                || Ok(()),
            ),
            Err(HybridRuntimeError::Evidence(EvidenceGuardError::Protocol(
                af_protocol::HybridWorkerError::BudgetExceeded { kind: "total", .. }
            )))
        ));

        let rec_dir = TempDir::new("af-rt-m2-reconcile");
        let rec_journal_dir = rec_dir.path.join("journals");
        ensure_private_dir(&rec_journal_dir).unwrap();
        let rec_journal = JobJournal::for_coordinator(&rec_journal_dir, "coord-seoul").unwrap();
        let rec_entry = JournalEntry::new_reserved(
            "req-m2-rec".to_string(),
            "macos".to_string(),
            1,
            "dq-req-m2-rec-macos-1".to_string(),
            "lease-m2-rec".to_string(),
        );
        rec_journal.reserve_exclusive(&rec_entry).unwrap();
        rec_journal
            .update_atomic(&rec_entry.with_completed("lease-m2-rec".to_string(), "pass"))
            .unwrap();
        let other_journal = JobJournal::for_coordinator(&rec_journal_dir, "coord-other").unwrap();
        let other_entry = JournalEntry::new_reserved(
            "req-m2-other".to_string(),
            "macos".to_string(),
            1,
            "dq-req-m2-other-macos-1".to_string(),
            "lease-m2-same-id-other-coord".to_string(),
        );
        other_journal.reserve_exclusive(&other_entry).unwrap();
        other_journal
            .update_atomic(
                &other_entry.with_completed("lease-m2-same-id-other-coord".to_string(), "pass"),
            )
            .unwrap();

        save_persisted_state(
            &rec_dir.path,
            &HybridPersistedState {
                power_state: PowerState::Awake,
                connection_generation: 1,
                committed_evidence_bytes: 0,
                active_lease_ids: vec![
                    "lease-m2-rec".to_string(),
                    "lease-m2-same-id-other-coord".to_string(),
                ],
                active_leases: vec![
                    PersistedActiveLeaseRecord {
                        lease_id: "lease-m2-rec".to_string(),
                        coordinator_host_id: "coord-seoul".to_string(),
                        target_device_id: "mac-dev-1".to_string(),
                        lease_epoch: 1,
                        connection_generation: 1,
                        status: ActiveLeaseState::Running,
                        node_id: Some("mac-worker-rt".to_string()),
                        auth_session_id: Some("auth-sess-1".to_string()),
                        expires_at_ms: 30_000,
                    },
                    PersistedActiveLeaseRecord {
                        lease_id: "lease-m2-same-id-other-coord".to_string(),
                        coordinator_host_id: "coord-seoul".to_string(),
                        target_device_id: "mac-dev-2".to_string(),
                        lease_epoch: 1,
                        connection_generation: 1,
                        status: ActiveLeaseState::Running,
                        node_id: Some("mac-worker-rt".to_string()),
                        auth_session_id: Some("auth-sess-1".to_string()),
                        expires_at_ms: 30_000,
                    },
                ],
                invalidated_leases: Vec::new(),
            },
        )
        .unwrap();
        let rec_rt = HybridNodeRuntime::load_from_state_dir(
            &rec_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        assert_eq!(
            rec_rt.admission.lease_state("lease-m2-rec"),
            Some(ActiveLeaseState::Unknown)
        );
        assert!(
            rec_rt
                .admission
                .persisted_invalidated_leases()
                .contains(&"lease-m2-rec".to_string())
        );
        assert_eq!(
            rec_rt.admission.lease_state("lease-m2-same-id-other-coord"),
            Some(ActiveLeaseState::Running)
        );
        let rec_persisted = load_persisted_state(&rec_dir.path).unwrap().unwrap();
        assert!(
            rec_persisted
                .invalidated_leases
                .contains(&"lease-m2-rec".to_string())
        );
        assert_eq!(
            rec_persisted
                .active_leases
                .iter()
                .find(|item| item.lease_id == "lease-m2-rec")
                .map(|item| item.status),
            Some(ActiveLeaseState::Unknown)
        );

        let new_binding = LeaseIdentityBinding {
            lease_id: "lease-m2-new-same-dev".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-dev-1".to_string(),
            lease_epoch: 2,
            connection_generation: 1,
        };
        rec_rt
            .sync_and_save_state(&rec_dir.path, None, 0, || {
                rec_rt.admission.admit_lease_with_authority_and_expiry(
                    &new_binding,
                    "mac-worker-rt",
                    "auth-sess-1",
                    30_000,
                )?;
                Ok(())
            })
            .unwrap();
        assert_eq!(
            rec_rt.admission.lease_state("lease-m2-rec"),
            Some(ActiveLeaseState::Unknown)
        );
        assert_eq!(
            rec_rt.admission.lease_state("lease-m2-new-same-dev"),
            Some(ActiveLeaseState::Leased)
        );
        let mut stale_disk = load_persisted_state(&rec_dir.path).unwrap().unwrap();
        for item in &mut stale_disk.active_leases {
            if item.lease_id == "lease-m2-rec" {
                item.status = ActiveLeaseState::Running;
            }
        }
        stale_disk.invalidated_leases.clear();
        save_persisted_state(&rec_dir.path, &stale_disk).unwrap();
        rec_rt
            .sync_and_save_state(&rec_dir.path, None, 0, || Ok(()))
            .unwrap();
        assert_eq!(
            rec_rt.admission.lease_state("lease-m2-rec"),
            Some(ActiveLeaseState::Unknown)
        );
        assert!(
            rec_rt
                .admission
                .persisted_invalidated_leases()
                .contains(&"lease-m2-rec".to_string())
        );
    }

    #[test]
    fn completion_rechecks_expiry_after_finalize_all() {
        let state_dir = TempDir::new("af-rt-m3-expiry");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();
        let clock = Arc::new(AtomicU64::new(5_000));
        let clock_ref = Arc::clone(&clock);
        let runtime = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(move || clock_ref.load(Ordering::Relaxed)),
        )
        .unwrap();
        let binding = LeaseIdentityBinding {
            lease_id: "lease-m3-exp".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        runtime
            .admission
            .admit_lease_with_authority_and_expiry(&binding, "mac-worker-rt", "auth-sess-1", 30_000)
            .unwrap();
        runtime.admission.mark_running(&binding).unwrap();
        save_persisted_state(&state_dir.path, &runtime.persisted_state()).unwrap();

        let journal =
            JobJournal::for_coordinator(&runtime.journal_base_dir, "coord-seoul").unwrap();
        let reserved = JournalEntry::new_reserved(
            "req-m3-exp".to_string(),
            "macos".to_string(),
            1,
            "dq-req-m3-exp-macos-1".to_string(),
            binding.lease_id.clone(),
        );
        journal.reserve_exclusive(&reserved).unwrap();
        let started = reserved.with_started(binding.lease_id.clone(), None);
        journal.update_atomic(&started).unwrap();

        let paths =
            prepare_evidence_target_path(&state_dir.path, "coord-seoul", "lease-m3-exp", "ev.bin")
                .unwrap();
        let staging_lease_dir = paths.staging_lease_dir.clone();
        let lease_dir = paths.final_lease_dir.clone();
        let final_path = paths.final_path.clone();
        let (tmp_path, mut file) = create_evidence_temp_file(&paths.staging_parent_dir).unwrap();
        file.write_all(b"data").unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut batch = StagedEvidenceBatch::default();
        batch.push(StagedEvidenceFile::from_prepared(
            paths,
            tmp_path,
            4,
            af_redact::sha256_hex(b"data"),
        ));

        let expire_clock = || clock.store(30_000, Ordering::Relaxed);
        let err = runtime
            .complete_and_record_journal_inner(
                CompleteLeaseArgs {
                    binding: &binding,
                    journal: &journal,
                    started_entry: &started,
                    verdict: QaVerdict::Pass,
                    committed_delta: 4,
                    authority: CompletionAuthority {
                        node_id: "mac-worker-rt",
                        auth_session_id: "auth-sess-1",
                        expires_at_ms: 30_000,
                        trust_snapshot: None,
                    },
                },
                Some(&mut batch),
                Some(&expire_clock),
                None,
            )
            .unwrap_err();
        assert!(matches!(
            err,
            HybridRuntimeError::Executor(IsolatedExecutorError::LeaseExpired {
                now_ms: 30_000,
                expires_at_ms: 30_000,
            })
        ));
        assert!(!final_path.exists());
        assert!(!lease_dir.exists());
        assert!(!staging_lease_dir.exists());
        assert_eq!(
            runtime.admission.lease_state("lease-m3-exp"),
            Some(ActiveLeaseState::Running)
        );
        let entries = journal.list_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert!(matches!(entries[0].state, JournalState::Started { .. }));
    }

    #[test]
    fn evidence_paths_avoid_case_insensitive_collisions_and_prune_on_error() {
        let dir = TempDir::new("af-rt-m4-case");
        let paths_a =
            prepare_evidence_target_path(&dir.path, "Coord-A", "Lease-A", "summary.json").unwrap();
        let paths_b =
            prepare_evidence_target_path(&dir.path, "coord-a", "lease-a", "summary.json").unwrap();
        assert_ne!(paths_a.staging_lease_dir, paths_b.staging_lease_dir);
        assert_ne!(paths_a.final_lease_dir, paths_b.final_lease_dir);
        assert_ne!(paths_a.final_path, paths_b.final_path);
        assert!(!dir.path.join(HYBRID_EVIDENCE_DIR).exists());
        ensure_evidence_dirs_pruning(&paths_a.final_dirs).unwrap();
        ensure_evidence_dirs_pruning(&paths_b.final_dirs).unwrap();
        fs::write(&paths_a.final_path, b"upper").unwrap();
        fs::write(&paths_b.final_path, b"lower").unwrap();
        assert_eq!(fs::read(&paths_a.final_path).unwrap(), b"upper");
        assert_eq!(fs::read(&paths_b.final_path).unwrap(), b"lower");

        let err_dir = TempDir::new("af-rt-m1-prune");
        let staging_root = err_dir.path.join(HYBRID_EVIDENCE_STAGING_DIR);
        ensure_private_dir(&staging_root).unwrap();
        let coord_dir = staging_root.join(evidence_dir_segment("coord-prune"));
        ensure_private_dir(&coord_dir).unwrap();
        let bad_lease_path = coord_dir.join(evidence_dir_segment("lease-prune"));
        fs::write(&bad_lease_path, b"not-a-dir").unwrap();
        assert!(
            prepare_evidence_target_path(&err_dir.path, "coord-prune", "lease-prune", "a/b.bin")
                .is_err()
        );
        assert!(!bad_lease_path.join("a").exists());
        assert!(staging_root.exists());
        assert!(coord_dir.exists());

        #[cfg(unix)]
        {
            let path_max = if cfg!(any(
                target_os = "macos",
                target_os = "ios",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd",
                target_os = "dragonfly"
            )) {
                1024usize
            } else {
                4096usize
            };
            let long_root = TempDir::new("af-rt-m1-shared-keep");
            let coord_id = "coord-keep-shared";
            let lease_id = "lease-keep-shared";
            let rel_seg = "x".repeat(220);
            let rel_path = format!("fresh/{rel_seg}/b.bin");
            let overhead = HYBRID_EVIDENCE_STAGING_DIR.len() + 1 + 64 + 1 + 64 + 1 + 5 + 1;
            let mut state_dir = long_root.path.clone();
            let target_state_len = path_max.saturating_sub(overhead + 1 + 120);
            while state_dir.as_os_str().len() < target_state_len {
                let step = (target_state_len - state_dir.as_os_str().len()).min(100);
                if step == 1 {
                    state_dir = state_dir.join("d");
                    break;
                }
                state_dir = state_dir.join("d".repeat(step - 1));
            }
            fs::create_dir_all(&state_dir).unwrap();
            let shared_root = state_dir.join(HYBRID_EVIDENCE_STAGING_DIR);
            let shared_coord = shared_root.join(evidence_dir_segment(coord_id));
            let lease_dir = shared_coord.join(evidence_dir_segment(lease_id));
            assert!(!shared_root.exists());
            assert!(
                prepare_evidence_target_path(&state_dir, coord_id, lease_id, &rel_path).is_err()
            );
            assert!(!lease_dir.join("fresh").exists());
            assert!(!lease_dir.exists());
            assert!(shared_root.exists());
            assert!(shared_coord.exists());
        }

        #[cfg(unix)]
        {
            let sym_dir = TempDir::new("af-rt-m1-sym-prune");
            let sym_staging_root = sym_dir.path.join(HYBRID_EVIDENCE_STAGING_DIR);
            let sym_coord = sym_staging_root.join(evidence_dir_segment("coord-sym"));
            let sym_lease = sym_coord.join(evidence_dir_segment("lease-sym"));
            ensure_private_dir(&sym_lease).unwrap();
            let outside = TempDir::new("af-rt-m1-outside");
            std::os::unix::fs::symlink(&outside.path, sym_lease.join("a")).unwrap();
            assert!(matches!(
                prepare_evidence_target_path(&sym_dir.path, "coord-sym", "lease-sym", "a/b.bin"),
                Err(HybridRuntimeError::UnsafePath(_))
            ));
            assert!(outside.path.exists());

            let sym_ev_dir = TempDir::new("af-rt-m1-final-sym");
            let sym_paths = prepare_evidence_target_path(
                &sym_ev_dir.path,
                "coord-fsym",
                "lease-fsym",
                "a/b.bin",
            )
            .unwrap();
            let (tmp_path, mut file) =
                create_evidence_temp_file(&sym_paths.staging_parent_dir).unwrap();
            file.write_all(b"sym-test").unwrap();
            file.sync_all().unwrap();
            drop(file);
            let ev_root = sym_ev_dir.path.join(HYBRID_EVIDENCE_DIR);
            let ev_outside = TempDir::new("af-rt-m1-ev-outside");
            std::os::unix::fs::symlink(&ev_outside.path, &ev_root).unwrap();
            let staging_lease_dir = sym_paths.staging_lease_dir.clone();
            let mut sym_batch = StagedEvidenceBatch::default();
            sym_batch.push(StagedEvidenceFile::from_prepared(
                sym_paths,
                tmp_path,
                8,
                af_redact::sha256_hex(b"sym-test"),
            ));
            assert!(matches!(
                sym_batch.finalize_all(),
                Err(HybridRuntimeError::UnsafePath(_))
            ));
            assert!(ev_outside.path.exists());
            assert!(!staging_lease_dir.exists());
        }

        let deep_dir = TempDir::new("af-rt-m1-deep-prune");
        let deep_ev_root = deep_dir.path.join(HYBRID_EVIDENCE_DIR);
        let deep_coord = deep_ev_root.join(evidence_dir_segment("coord-deep"));
        let deep_lease = deep_coord.join(evidence_dir_segment("lease-deep"));
        ensure_private_dir(&deep_lease).unwrap();
        let fresh_a = deep_lease.join("fresh_a");
        let fresh_b = fresh_a.join("fresh_b");
        let too_long = fresh_b.join("x".repeat(256));
        assert!(!fresh_a.exists());
        assert!(!fresh_b.exists());
        let err = ensure_evidence_dirs_pruning(&[fresh_a.clone(), fresh_b, too_long]).unwrap_err();
        assert!(
            matches!(err, HybridRuntimeError::StateIo(ref msg) if msg.to_ascii_lowercase().contains("too long")),
            "unexpected pruning error: {err}"
        );
        assert!(!fresh_a.exists());

        let measure_dir = TempDir::new("af-rt-m3-measure");
        let measure_ev_root = measure_dir.path.join(HYBRID_EVIDENCE_DIR);
        let measure_lease = measure_ev_root
            .join(evidence_dir_segment("coord-m"))
            .join(evidence_dir_segment("lease-m"));
        ensure_private_dir(&measure_lease).unwrap();
        fs::write(measure_lease.join("final.bin"), b"12345").unwrap();
        fs::write(measure_lease.join(".tmp-report.bin"), b"123456789").unwrap();
        let measure_staging_lease = measure_dir
            .path
            .join(HYBRID_EVIDENCE_STAGING_DIR)
            .join(evidence_dir_segment("coord-m"))
            .join(evidence_dir_segment("lease-s"));
        ensure_private_dir(&measure_staging_lease).unwrap();
        fs::write(measure_staging_lease.join(".tmp-ev-staged"), b"0000000000").unwrap();
        assert_eq!(
            measure_committed_evidence_bytes_on_disk(&measure_ev_root).unwrap(),
            14
        );
        #[cfg(unix)]
        {
            let target = measure_dir.path.join("outside.bin");
            fs::write(&target, b"secret").unwrap();
            std::os::unix::fs::symlink(&target, measure_lease.join("link.bin")).unwrap();
            assert!(matches!(
                measure_committed_evidence_bytes_on_disk(&measure_ev_root),
                Err(HybridRuntimeError::UnsafePath(_))
            ));
        }
    }

    #[test]
    fn finalized_dot_tmp_evidence_is_counted_after_double_failure_reload() {
        let state_dir = TempDir::new("af-rt-dot-tmp-reload");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();
        let runtime = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        let binding = LeaseIdentityBinding {
            lease_id: "lease-dot-tmp".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        runtime
            .admission
            .admit_lease_with_authority_and_expiry(&binding, "mac-worker-rt", "auth-sess-1", 30_000)
            .unwrap();
        runtime.admission.mark_running(&binding).unwrap();
        save_persisted_state(&state_dir.path, &runtime.persisted_state()).unwrap();

        let journal =
            JobJournal::for_coordinator(&runtime.journal_base_dir, "coord-seoul").unwrap();
        let reserved = JournalEntry::new_reserved(
            "req-dot-tmp".to_string(),
            "macos".to_string(),
            1,
            "dq-req-dot-tmp-macos-1".to_string(),
            binding.lease_id.clone(),
        );
        let entry_path = journal.reserve_exclusive(&reserved).unwrap();
        let started = reserved.with_started(binding.lease_id.clone(), None);
        journal.update_atomic(&started).unwrap();

        let payload = b"report-bytes";
        let paths = prepare_evidence_target_path(
            &state_dir.path,
            "coord-seoul",
            "lease-dot-tmp",
            ".tmp-report.bin",
        )
        .unwrap();
        let staging_lease_dir = paths.staging_lease_dir.clone();
        let final_path = paths.final_path.clone();
        assert!(!state_dir.path.join(HYBRID_EVIDENCE_DIR).exists());
        let (tmp_path, mut file) = create_evidence_temp_file(&paths.staging_parent_dir).unwrap();
        file.write_all(payload).unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut batch = StagedEvidenceBatch::default();
        batch.push(StagedEvidenceFile::from_prepared(
            paths,
            tmp_path,
            payload.len() as u64,
            af_redact::sha256_hex(payload),
        ));

        let state_file_path = state_dir.path.join(HYBRID_RUNTIME_STATE_FILE);
        let fail_save_and_rollback = || {
            let _ = fs::remove_file(&state_file_path);
            fs::create_dir_all(&state_file_path).unwrap();
            let _ = fs::remove_file(&entry_path);
            fs::create_dir_all(&entry_path).unwrap();
        };
        let err = runtime
            .complete_and_record_journal_inner(
                CompleteLeaseArgs {
                    binding: &binding,
                    journal: &journal,
                    started_entry: &started,
                    verdict: QaVerdict::Pass,
                    committed_delta: payload.len() as u64,
                    authority: CompletionAuthority {
                        node_id: "mac-worker-rt",
                        auth_session_id: "auth-sess-1",
                        expires_at_ms: 30_000,
                        trust_snapshot: None,
                    },
                },
                Some(&mut batch),
                None,
                Some(&fail_save_and_rollback),
            )
            .unwrap_err();
        let _ = fs::remove_dir(&entry_path);
        let _ = fs::remove_dir(&state_file_path);
        assert!(
            err.to_string().contains("journal rollback failed"),
            "unexpected error: {err}"
        );
        assert!(final_path.exists());
        assert!(!staging_lease_dir.exists());
        assert_eq!(
            measure_committed_evidence_bytes_on_disk(&state_dir.path.join(HYBRID_EVIDENCE_DIR))
                .unwrap(),
            payload.len() as u64
        );

        let reloaded = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        assert_eq!(reloaded.total_committed_bytes(), payload.len() as u64);
    }

    #[test]
    fn concurrent_staging_cleanup_does_not_race_with_committed_scan_or_completion() {
        let state_dir = TempDir::new("af-rt-conc-staging");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();
        let evidence_root = state_dir.path.join(HYBRID_EVIDENCE_DIR);
        let existing_lease_dir = evidence_lease_dir(&state_dir.path, "coord-seoul", "lease-old");
        ensure_private_dir(&existing_lease_dir).unwrap();
        fs::write(existing_lease_dir.join("existing.bin"), b"12345678").unwrap();
        let runtime = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        assert_eq!(runtime.total_committed_bytes(), 8);

        let binding = LeaseIdentityBinding {
            lease_id: "lease-conc-commit".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        runtime
            .admission
            .admit_lease_with_authority_and_expiry(&binding, "mac-worker-rt", "auth-sess-1", 30_000)
            .unwrap();
        runtime.admission.mark_running(&binding).unwrap();
        save_persisted_state(&state_dir.path, &runtime.persisted_state()).unwrap();

        let journal =
            JobJournal::for_coordinator(&runtime.journal_base_dir, "coord-seoul").unwrap();
        let reserved = JournalEntry::new_reserved(
            "req-conc-commit".to_string(),
            "macos".to_string(),
            1,
            "dq-req-conc-commit-macos-1".to_string(),
            binding.lease_id.clone(),
        );
        journal.reserve_exclusive(&reserved).unwrap();
        let started = reserved.with_started(binding.lease_id.clone(), None);
        journal.update_atomic(&started).unwrap();

        let commit_payload = b"0123456789abcdef";
        let paths = prepare_evidence_target_path(
            &state_dir.path,
            "coord-seoul",
            "lease-conc-commit",
            "committed.bin",
        )
        .unwrap();
        let staging_lease_dir = paths.staging_lease_dir.clone();
        let final_path = paths.final_path.clone();
        let (tmp_path, mut file) = create_evidence_temp_file(&paths.staging_parent_dir).unwrap();
        file.write_all(commit_payload).unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut batch = StagedEvidenceBatch::default();
        batch.push(StagedEvidenceFile::from_prepared(
            paths,
            tmp_path,
            commit_payload.len() as u64,
            af_redact::sha256_hex(commit_payload),
        ));

        let worker_dir = state_dir.path.clone();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let worker_barrier = Arc::clone(&barrier);
        let worker = std::thread::spawn(move || -> Result<(), HybridRuntimeError> {
            worker_barrier.wait();
            for i in 0..100usize {
                let noise_lease = format!("lease-noise-{i}");
                let noise_paths = prepare_evidence_target_path(
                    &worker_dir,
                    "coord-seoul",
                    &noise_lease,
                    "nested/scratch.bin",
                )?;
                let (noise_tmp, mut noise_file) =
                    create_evidence_temp_file(&noise_paths.staging_parent_dir)?;
                noise_file
                    .write_all(b"noise-payload")
                    .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
                noise_file
                    .sync_all()
                    .map_err(|err| HybridRuntimeError::StateIo(err.to_string()))?;
                drop(noise_file);
                let mut noise_batch = StagedEvidenceBatch::default();
                noise_batch.push(StagedEvidenceFile::from_prepared(
                    noise_paths,
                    noise_tmp,
                    13,
                    af_redact::sha256_hex(b"noise-payload"),
                ));
                noise_batch.cleanup_now();
            }
            Ok(())
        });

        barrier.wait();
        for _ in 0..50 {
            assert_eq!(
                measure_committed_evidence_bytes_on_disk(&evidence_root).unwrap(),
                8
            );
        }
        runtime
            .complete_and_record_journal_with_delta(
                CompleteLeaseArgs {
                    binding: &binding,
                    journal: &journal,
                    started_entry: &started,
                    verdict: QaVerdict::Pass,
                    committed_delta: commit_payload.len() as u64,
                    authority: CompletionAuthority {
                        node_id: "mac-worker-rt",
                        auth_session_id: "auth-sess-1",
                        expires_at_ms: 30_000,
                        trust_snapshot: None,
                    },
                },
                Some(&mut batch),
            )
            .unwrap();
        for _ in 0..50 {
            assert_eq!(
                measure_committed_evidence_bytes_on_disk(&evidence_root).unwrap(),
                24
            );
        }
        worker.join().unwrap().unwrap();
        assert!(final_path.exists());
        assert!(!staging_lease_dir.exists());
        assert_eq!(runtime.total_committed_bytes(), 24);
    }

    #[test]
    fn complete_without_state_file_does_not_double_count_committed_delta() {
        let state_dir = TempDir::new("af-rt-n1-no-state");
        let node_kp = IdentityKeypair::generate().unwrap();
        let owner_kp = IdentityKeypair::generate().unwrap();
        let pm_kp = IdentityKeypair::generate().unwrap();
        enroll_trust_store_locked(
            &state_dir.path,
            &sample_trust_store(&node_kp, &owner_kp, &pm_kp, true),
        )
        .unwrap();
        let runtime = HybridNodeRuntime::load_from_state_dir(
            &state_dir.path,
            Arc::new(StubFixedRunner {
                verdict: QaVerdict::Pass,
                exit_code: Some(0),
                calls: Mutex::new(Vec::new()),
                mobile_qa_binding: None,
            }),
            Arc::new(|| 5_000),
        )
        .unwrap();
        let binding = LeaseIdentityBinding {
            lease_id: "lease-n1-no-state".to_string(),
            coordinator_host_id: "coord-seoul".to_string(),
            target_device_id: "mac-device-rt".to_string(),
            lease_epoch: 1,
            connection_generation: 1,
        };
        runtime
            .admission
            .admit_lease_with_authority_and_expiry(&binding, "mac-worker-rt", "auth-sess-1", 30_000)
            .unwrap();
        runtime.admission.mark_running(&binding).unwrap();
        runtime
            .evidence_guard
            .set_total_committed_bytes(100)
            .unwrap();

        let journal =
            JobJournal::for_coordinator(&runtime.journal_base_dir, "coord-seoul").unwrap();
        let reserved = JournalEntry::new_reserved(
            "req-n1".to_string(),
            "macos".to_string(),
            1,
            "dq-req-n1-macos-1".to_string(),
            binding.lease_id.clone(),
        );
        journal.reserve_exclusive(&reserved).unwrap();
        let started = reserved.with_started(binding.lease_id.clone(), None);
        journal.update_atomic(&started).unwrap();

        let paths = prepare_evidence_target_path(
            &state_dir.path,
            "coord-seoul",
            "lease-n1-no-state",
            "a.bin",
        )
        .unwrap();
        let final_path = paths.final_path.clone();
        let (tmp_path, mut file) = create_evidence_temp_file(&paths.staging_parent_dir).unwrap();
        file.write_all(&[9u8; 10]).unwrap();
        file.sync_all().unwrap();
        drop(file);
        let mut batch = StagedEvidenceBatch::default();
        batch.push(StagedEvidenceFile::from_prepared(
            paths,
            tmp_path,
            10,
            af_redact::sha256_hex(&[9u8; 10]),
        ));

        assert!(!state_dir.path.join(HYBRID_RUNTIME_STATE_FILE).exists());
        runtime
            .complete_and_record_journal_with_delta(
                CompleteLeaseArgs {
                    binding: &binding,
                    journal: &journal,
                    started_entry: &started,
                    verdict: QaVerdict::Pass,
                    committed_delta: 10,
                    authority: CompletionAuthority {
                        node_id: "mac-worker-rt",
                        auth_session_id: "auth-sess-1",
                        expires_at_ms: 30_000,
                        trust_snapshot: None,
                    },
                },
                Some(&mut batch),
            )
            .unwrap();
        assert!(final_path.exists());
        assert_eq!(runtime.total_committed_bytes(), 100);
        let persisted = load_persisted_state(&state_dir.path).unwrap().unwrap();
        assert_eq!(persisted.committed_evidence_bytes, 100);
    }

    #[cfg(unix)]
    #[test]
    fn finalize_evidence_temp_file_rejects_symlink_without_chmodding_target() {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let state_dir = TempDir::new("af-rt-m2-sym-state");
        let external_dir = TempDir::new("af-rt-m2-sym-ext");
        let external_target = external_dir.path.join("secret.txt");
        fs::write(&external_target, b"external").unwrap();
        fs::set_permissions(&external_target, fs::Permissions::from_mode(0o644)).unwrap();

        let paths =
            prepare_evidence_target_path(&state_dir.path, "coord-m2", "lease-m2", "a.bin").unwrap();
        let (tmp_path, file) = create_evidence_temp_file(&paths.staging_parent_dir).unwrap();
        drop(file);
        fs::remove_file(&tmp_path).unwrap();
        std::os::unix::fs::symlink(&external_target, &tmp_path).unwrap();

        assert!(
            OpenOptions::new()
                .read(true)
                .custom_flags(unix_open_nofollow_flags())
                .open(&tmp_path)
                .is_err()
        );

        let mut finalized = false;
        let err = finalize_evidence_temp_file(
            &tmp_path,
            &paths.final_dirs,
            &paths.final_parent_dir,
            &paths.final_path,
            8,
            &af_redact::sha256_hex(b"external"),
            &mut finalized,
        );
        assert!(err.is_err());
        assert!(!finalized);
        assert!(!paths.final_path.exists());
        let target_mode = fs::symlink_metadata(&external_target)
            .unwrap()
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(target_mode, 0o644);
        assert_eq!(fs::read(&external_target).unwrap(), b"external");
    }
}
