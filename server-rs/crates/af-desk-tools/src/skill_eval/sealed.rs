use std::collections::BTreeSet;
use std::env;
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use chrono::Utc;
use serde_json::{Value, json};

use super::constants::RECEIPT_SCHEMA_VERSION;
use super::skill_bundle::{load_skill_bundle, sha256_hex_bytes};

pub const GIT_ENV_SCRUB_KEYS: [&str; 9] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
    "GIT_CEILING_DIRECTORIES",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
];

fn strip_git_env(cmd: &mut Command) -> &mut Command {
    for key in GIT_ENV_SCRUB_KEYS {
        cmd.env_remove(key);
    }
    cmd
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchmarkTamperedError {
    pub path: PathBuf,
    pub expected: String,
    pub actual: String,
    pub reason: String,
}

impl BenchmarkTamperedError {
    pub fn new(
        path: impl Into<PathBuf>,
        expected: impl Into<String>,
        actual: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            expected: expected.into(),
            actual: actual.into(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for BenchmarkTamperedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "benchmark_tampered ({}): {} expected={} actual={}",
            self.reason,
            self.path.display(),
            self.expected,
            self.actual
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldoutBoundaryError(pub String);

impl fmt::Display for HoldoutBoundaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone)]
pub struct BenchmarkSeal {
    pub benchmark_path: PathBuf,
    pub manifest_path: Option<PathBuf>,
    pub digest_sha256: String,
    pub file_digests: Vec<(PathBuf, String)>,
    pub benchmark_doc: Value,
}

#[derive(Debug, Clone)]
pub struct GitProbeOutput {
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes =
        fs::read(path).map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
    Ok(sha256_hex_bytes(&bytes))
}

pub fn default_seal_path(benchmark_path: &Path) -> PathBuf {
    let name = benchmark_path
        .file_name()
        .map(|n| format!("{}.sha256", n.to_string_lossy()))
        .unwrap_or_else(|| "benchmark.sha256".to_string());
    benchmark_path.with_file_name(name)
}

pub fn read_seal_file(seal_path: &Path) -> Result<String, BenchmarkTamperedError> {
    let raw = fs::read_to_string(seal_path).map_err(|_| {
        BenchmarkTamperedError::new(
            seal_path,
            "existing_seal_manifest",
            "missing",
            "seal_manifest_missing",
        )
    })?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(BenchmarkTamperedError::new(
            seal_path,
            "non-empty sha256",
            "",
            "empty_seal_manifest",
        ));
    }
    let first_token = trimmed
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !is_sha256_hex(&first_token) {
        return Err(BenchmarkTamperedError::new(
            seal_path,
            "64-char hex sha256",
            first_token,
            "malformed_seal_manifest",
        ));
    }
    Ok(first_token)
}

pub fn write_seal_file(
    benchmark_path: &Path,
    seal_path: Option<&Path>,
) -> Result<(PathBuf, String), String> {
    let resolved_benchmark = fs::canonicalize(benchmark_path)
        .map_err(|err| format!("Failed to resolve {}: {err}", benchmark_path.display()))?;
    let digest = sha256_file(&resolved_benchmark)?;
    let target = match seal_path {
        Some(p) => {
            if p.exists() {
                fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
            } else if let Some(parent) = p.parent() {
                let base = if parent.as_os_str().is_empty() {
                    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
                } else {
                    fs::create_dir_all(parent).map_err(|err| err.to_string())?;
                    fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf())
                };
                match p.file_name() {
                    Some(name) => base.join(name),
                    None => p.to_path_buf(),
                }
            } else {
                p.to_path_buf()
            }
        }
        None => default_seal_path(&resolved_benchmark),
    };
    let bname = resolved_benchmark
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "benchmark.json".to_string());
    fs::write(&target, format!("{digest}  {bname}\n"))
        .map_err(|err| format!("Failed to write {}: {err}", target.display()))?;
    Ok((target, digest))
}

pub fn is_inside_directory(target_path: &Path, directory_path: &Path) -> bool {
    let resolved_target = resolve_best_effort(target_path);
    let resolved_dir = resolve_best_effort(directory_path);
    resolved_target.strip_prefix(&resolved_dir).is_ok()
}

fn resolve_best_effort(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut cur = abs.as_path();
    let mut suffix = Vec::new();
    while !cur.exists() {
        if let Some(name) = cur.file_name() {
            suffix.push(name.to_os_string());
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        cur = parent;
    }
    let mut base = fs::canonicalize(cur).unwrap_or_else(|_| cur.to_path_buf());
    for part in suffix.into_iter().rev() {
        base.push(part);
    }
    base
}

fn resolve_companion_files(
    benchmark_path: &Path,
    payload: &Value,
) -> Result<Vec<PathBuf>, BenchmarkTamperedError> {
    let resolved = resolve_best_effort(benchmark_path);
    let base_dir = resolved
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut files = vec![resolved.clone()];
    if let Some(companions) = payload.get("sealed_files").and_then(Value::as_array) {
        for entry_val in companions {
            let Some(entry) = entry_val.as_str() else {
                continue;
            };
            if entry.trim().is_empty() {
                continue;
            }
            let raw_entry = Path::new(entry);
            if raw_entry.is_absolute() {
                return Err(BenchmarkTamperedError::new(
                    &resolved,
                    "relative_companion_path",
                    entry,
                    "absolute_companion_path_forbidden",
                ));
            }
            let candidate = resolve_best_effort(&base_dir.join(raw_entry));
            if !is_inside_directory(&candidate, &base_dir) {
                return Err(BenchmarkTamperedError::new(
                    &resolved,
                    base_dir.display().to_string(),
                    candidate.display().to_string(),
                    "companion_path_escapes_benchmark_dir",
                ));
            }
            files.push(candidate);
        }
    }
    files.sort();
    let mut deduped = Vec::new();
    let mut seen = BTreeSet::new();
    for p in files {
        if seen.insert(p.clone()) {
            deduped.push(p);
        }
    }
    Ok(deduped)
}

pub fn capture_benchmark_seal(
    benchmark_path: &Path,
    manifest_path: Option<&Path>,
    require_manifest: bool,
) -> Result<BenchmarkSeal, BenchmarkTamperedError> {
    let resolved_benchmark = resolve_best_effort(benchmark_path);
    if !resolved_benchmark.is_file() {
        return Err(BenchmarkTamperedError::new(
            &resolved_benchmark,
            "existing_file",
            "missing",
            "benchmark_file_missing",
        ));
    }
    let raw_bytes = fs::read(&resolved_benchmark).map_err(|_| {
        BenchmarkTamperedError::new(
            &resolved_benchmark,
            "readable_file",
            "unreadable",
            "benchmark_file_missing",
        )
    })?;
    let digest = sha256_hex_bytes(&raw_bytes);

    let resolved_manifest = if let Some(mpath) = manifest_path {
        let rm = resolve_best_effort(mpath);
        if !rm.is_file() {
            return Err(BenchmarkTamperedError::new(
                rm,
                "existing_seal_manifest",
                "missing",
                "seal_manifest_missing",
            ));
        }
        Some(rm)
    } else {
        let candidate = default_seal_path(&resolved_benchmark);
        if candidate.is_file() {
            Some(candidate)
        } else if require_manifest {
            return Err(BenchmarkTamperedError::new(
                candidate,
                "existing_seal_manifest",
                "missing",
                "seal_manifest_missing",
            ));
        } else {
            None
        }
    };

    if let Some(ref mp) = resolved_manifest {
        let expected = read_seal_file(mp)?;
        if expected != digest {
            return Err(BenchmarkTamperedError::new(
                &resolved_benchmark,
                expected,
                &digest,
                "seal_manifest_mismatch",
            ));
        }
    }

    let raw_str = String::from_utf8(raw_bytes).map_err(|err| {
        BenchmarkTamperedError::new(
            &resolved_benchmark,
            "valid_json_object",
            err.to_string(),
            "benchmark_malformed_json",
        )
    })?;
    let parsed_doc: Value = serde_json::from_str(&raw_str).map_err(|err| {
        BenchmarkTamperedError::new(
            &resolved_benchmark,
            "valid_json_object",
            err.to_string(),
            "benchmark_malformed_json",
        )
    })?;
    if !parsed_doc.is_object() {
        return Err(BenchmarkTamperedError::new(
            &resolved_benchmark,
            "json_object",
            "non_object",
            "benchmark_not_object",
        ));
    }

    let companions = resolve_companion_files(&resolved_benchmark, &parsed_doc)?;
    let mut file_digests = Vec::with_capacity(companions.len());
    for path in companions {
        if path == resolved_benchmark {
            file_digests.push((path, digest.clone()));
            continue;
        }
        if !path.is_file() {
            return Err(BenchmarkTamperedError::new(
                path,
                "existing_companion_file",
                "missing",
                "sealed_companion_missing",
            ));
        }
        let fdigest = sha256_file(&path).map_err(|_| {
            BenchmarkTamperedError::new(
                &path,
                "existing_companion_file",
                "missing",
                "sealed_companion_missing",
            )
        })?;
        file_digests.push((path, fdigest));
    }

    Ok(BenchmarkSeal {
        benchmark_path: resolved_benchmark,
        manifest_path: resolved_manifest,
        digest_sha256: digest,
        file_digests,
        benchmark_doc: parsed_doc,
    })
}

pub fn verify_benchmark_seal(seal: &BenchmarkSeal) -> Result<String, BenchmarkTamperedError> {
    if !seal.benchmark_path.is_file() {
        return Err(BenchmarkTamperedError::new(
            &seal.benchmark_path,
            &seal.digest_sha256,
            "missing",
            "benchmark_deleted_mid_loop",
        ));
    }
    let current_digest = sha256_file(&seal.benchmark_path).map_err(|_| {
        BenchmarkTamperedError::new(
            &seal.benchmark_path,
            &seal.digest_sha256,
            "missing",
            "benchmark_deleted_mid_loop",
        )
    })?;
    if current_digest != seal.digest_sha256 {
        return Err(BenchmarkTamperedError::new(
            &seal.benchmark_path,
            &seal.digest_sha256,
            current_digest,
            "benchmark_modified_mid_loop",
        ));
    }
    if let Some(ref mp) = seal.manifest_path {
        if !mp.is_file() {
            return Err(BenchmarkTamperedError::new(
                mp,
                &seal.digest_sha256,
                "missing",
                "seal_manifest_deleted_mid_loop",
            ));
        }
        let manifest_digest = read_seal_file(mp)?;
        if manifest_digest != seal.digest_sha256 {
            return Err(BenchmarkTamperedError::new(
                mp,
                &seal.digest_sha256,
                manifest_digest,
                "seal_manifest_modified_mid_loop",
            ));
        }
    }
    for (path, expected_digest) in &seal.file_digests {
        if !path.is_file() {
            return Err(BenchmarkTamperedError::new(
                path,
                expected_digest,
                "missing",
                "sealed_companion_deleted_mid_loop",
            ));
        }
        let actual_digest = sha256_file(path).map_err(|_| {
            BenchmarkTamperedError::new(
                path,
                expected_digest,
                "missing",
                "sealed_companion_deleted_mid_loop",
            )
        })?;
        if actual_digest != *expected_digest {
            return Err(BenchmarkTamperedError::new(
                path,
                expected_digest,
                actual_digest,
                "sealed_companion_modified_mid_loop",
            ));
        }
    }
    Ok(current_digest)
}

pub fn derive_harness_repo_root() -> PathBuf {
    if let Ok(exe) = env::current_exe() {
        let mut cur = exe.as_path();
        while let Some(parent) = cur.parent() {
            if parent.join("server-rs").join("Cargo.toml").is_file() {
                return resolve_best_effort(parent);
            }
            cur = parent;
        }
    }
    let manifest_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("."));
    resolve_best_effort(manifest_root)
}

fn default_git_probe(probe_dir: &Path) -> Result<GitProbeOutput, String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(probe_dir)
        .arg("rev-parse")
        .arg("--show-toplevel")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    strip_git_env(&mut cmd);
    cmd.env("LC_ALL", "C");

    let mut child = cmd.spawn().map_err(|err| err.to_string())?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let out_handle = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_string(&mut buf);
        }
        buf
    });
    let err_handle = thread::spawn(move || {
        let mut buf = String::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_string(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_handle.join();
                    let _ = err_handle.join();
                    return Err("git rev-parse timed out after 5s".to_string());
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return Err(err.to_string());
            }
        }
    };

    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    Ok(GitProbeOutput {
        returncode: status.code().unwrap_or(-1),
        stdout,
        stderr,
    })
}

pub fn find_git_toplevel_with<F>(
    target_path: &Path,
    runner: F,
) -> Result<Option<PathBuf>, HoldoutBoundaryError>
where
    F: FnOnce(&Path) -> Result<GitProbeOutput, String>,
{
    let resolved = resolve_best_effort(target_path);
    let mut probe_dir = if resolved.is_dir() {
        resolved.clone()
    } else {
        resolved
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    };
    while !probe_dir.exists() {
        let Some(parent) = probe_dir.parent() else {
            break;
        };
        if parent == probe_dir {
            break;
        }
        probe_dir = parent.to_path_buf();
    }
    if !probe_dir.is_dir() {
        return Err(HoldoutBoundaryError(format!(
            "Unable to locate existing parent directory for holdout boundary check: {}",
            target_path.display()
        )));
    }

    let proc = runner(&probe_dir).map_err(|err| {
        HoldoutBoundaryError(format!(
            "Fail-closed git boundary probe error for {}: {err}",
            target_path.display()
        ))
    })?;

    if proc.returncode != 0 {
        if proc
            .stderr
            .to_ascii_lowercase()
            .contains("not a git repository")
        {
            return Ok(None);
        }
        return Err(HoldoutBoundaryError(format!(
            "Fail-closed git boundary probe failed (rc={}) for {}: {}",
            proc.returncode,
            target_path.display(),
            proc.stderr.trim()
        )));
    }

    let top = proc.stdout.trim();
    if top.is_empty() {
        return Err(HoldoutBoundaryError(format!(
            "Fail-closed git boundary probe returned empty toplevel for {}",
            target_path.display()
        )));
    }
    Ok(Some(resolve_best_effort(Path::new(top))))
}

pub fn find_git_toplevel(target_path: &Path) -> Result<Option<PathBuf>, HoldoutBoundaryError> {
    find_git_toplevel_with(target_path, default_git_probe)
}

pub fn validate_external_holdout_path_with<F>(
    holdout_suite_path: &Path,
    extra_repo_root: Option<&Path>,
    runner: F,
) -> Result<(), HoldoutBoundaryError>
where
    F: FnOnce(&Path) -> Result<GitProbeOutput, String>,
{
    let resolved_holdout = resolve_best_effort(holdout_suite_path);
    let canonical_root = derive_harness_repo_root();
    if is_inside_directory(&resolved_holdout, &canonical_root) {
        return Err(HoldoutBoundaryError(format!(
            "Layer-2 sealed holdout suite must live outside harness repo root: {}",
            resolved_holdout.display()
        )));
    }
    if let Some(extra) = extra_repo_root
        && is_inside_directory(&resolved_holdout, extra)
    {
        return Err(HoldoutBoundaryError(format!(
            "Layer-2 sealed holdout suite must live outside repo root: {}",
            resolved_holdout.display()
        )));
    }
    if let Some(git_top) = find_git_toplevel_with(&resolved_holdout, runner)? {
        return Err(HoldoutBoundaryError(format!(
            "Layer-2 sealed holdout suite must live outside any git worktree ({}): {}",
            git_top.display(),
            resolved_holdout.display()
        )));
    }
    Ok(())
}

pub fn validate_external_holdout_path(
    holdout_suite_path: &Path,
    extra_repo_root: Option<&Path>,
) -> Result<(), HoldoutBoundaryError> {
    validate_external_holdout_path_with(holdout_suite_path, extra_repo_root, default_git_probe)
}

#[derive(Debug)]
pub enum ReceiptError {
    Boundary(HoldoutBoundaryError),
    Tampered(BenchmarkTamperedError),
    Invalid(String),
}

impl fmt::Display for ReceiptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Boundary(e) => write!(f, "{e}"),
            Self::Tampered(e) => write!(f, "{e}"),
            Self::Invalid(s) => write!(f, "{s}"),
        }
    }
}

pub fn build_layer2_pass_receipt(
    skill_path: &Path,
    holdout_suite_path: &Path,
    repo_root: Option<&Path>,
    eval_report: &Value,
    seal: &BenchmarkSeal,
) -> Result<Value, ReceiptError> {
    validate_external_holdout_path(holdout_suite_path, repo_root)
        .map_err(ReceiptError::Boundary)?;
    if seal.manifest_path.is_none() {
        return Err(ReceiptError::Tampered(BenchmarkTamperedError::new(
            default_seal_path(holdout_suite_path),
            "existing_seal_manifest",
            "missing",
            "seal_manifest_missing",
        )));
    }
    verify_benchmark_seal(seal).map_err(ReceiptError::Tampered)?;
    if !eval_report
        .get("passed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(ReceiptError::Invalid(
            "Cannot emit Layer-2 pass receipt when holdout evaluation failed".to_string(),
        ));
    }
    let bundle = load_skill_bundle(skill_path).map_err(ReceiptError::Invalid)?;
    let passed_at = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    Ok(json!({
        "schemaVersion": RECEIPT_SCHEMA_VERSION,
        "skillId": bundle.name(),
        "version": bundle.version(),
        "bundleSha256": bundle.bundle_sha256,
        "sealedSuiteSha256": seal.digest_sha256,
        "score": eval_report.get("score").cloned().unwrap_or(json!(0.0)),
        "totalChecks": eval_report.get("totalChecks").cloned().unwrap_or(json!(0)),
        "passedChecks": eval_report.get("passedChecks").cloned().unwrap_or(json!(0)),
        "passedAt": passed_at,
    }))
}

#[cfg(test)]
mod git_env_tests {
    use super::*;

    #[test]
    fn strip_git_env_removes_all_seven_git_isolation_vars() {
        let mut cmd = Command::new("git");
        strip_git_env(&mut cmd);
        let removed: Vec<&str> = cmd
            .get_envs()
            .filter_map(|(k, v)| v.is_none().then_some(k.to_str()).flatten())
            .collect();
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_COMMON_DIR",
            "GIT_PREFIX",
        ] {
            assert!(
                removed.contains(&key),
                "expected strip_git_env to remove {key}, got {removed:?}"
            );
        }
    }
}
