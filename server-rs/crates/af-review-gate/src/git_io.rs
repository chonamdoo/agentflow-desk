use std::path::Path;
use std::process::Command;

use af_arch_lint::glob::normalize_posix_path;

use crate::policy::{GatePolicy, parse_policy_json};
use crate::sha256_hex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedBasePolicy {
    pub policy: GatePolicy,
    pub policy_sha256: String,
    pub from_base_blob: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedGitDiff {
    pub diff_text: String,
    pub expected_paths: Vec<String>,
    pub truncated: bool,
}

pub fn resolve_commit_sha(repo_root: &Path, git_ref: &str) -> Result<String, String> {
    validate_git_ref(git_ref, "git ref")?;
    let spec = format!("{git_ref}^{{commit}}");
    let out = run_git(
        repo_root,
        &[
            "-c",
            "core.quotepath=false",
            "rev-parse",
            "--verify",
            "--end-of-options",
            &spec,
        ],
    )?;
    let sha = out.trim().to_string();
    if sha.is_empty() {
        return Err(format!("empty commit sha for ref '{git_ref}'"));
    }
    Ok(sha)
}

pub fn load_policy_from_base_blob(
    repo_root: &Path,
    base_ref: &str,
    policy_rel_path: &str,
) -> Result<LoadedBasePolicy, String> {
    let base_sha = resolve_commit_sha(repo_root, base_ref)?;
    let clean_rel = validate_relative_policy_path(policy_rel_path)?;
    let blob_spec = format!("{base_sha}:{clean_rel}");

    let type_output = git_command(repo_root)
        .args(["-c", "core.quotepath=false", "cat-file", "-t", &blob_spec])
        .output()
        .map_err(|err| format!("failed to execute git cat-file: {err}"))?;

    if !type_output.status.success() {
        let stderr = String::from_utf8_lossy(&type_output.stderr);
        if is_missing_tree_path_error(&stderr) {
            let policy = GatePolicy::default();
            let policy_sha256 = policy.canonical_sha256();
            return Ok(LoadedBasePolicy {
                policy,
                policy_sha256,
                from_base_blob: false,
            });
        }
        return Err(format!(
            "git cat-file -t {blob_spec} failed (exit {:?}): {}",
            type_output.status.code(),
            stderr.trim()
        ));
    }

    let obj_type = String::from_utf8_lossy(&type_output.stdout)
        .trim()
        .to_string();
    if obj_type != "blob" {
        return Err(format!(
            "base policy object {blob_spec} has unexpected git object type '{obj_type}'"
        ));
    }

    let raw = run_git(
        repo_root,
        &["-c", "core.quotepath=false", "cat-file", "blob", &blob_spec],
    )?;
    let policy = parse_policy_json(&raw)?;
    let policy_sha256 = sha256_hex(raw.as_bytes());
    Ok(LoadedBasePolicy {
        policy,
        policy_sha256,
        from_base_blob: true,
    })
}

pub fn load_blob_bytes_at_ref(
    repo_root: &Path,
    git_ref: &str,
    rel_path: &str,
) -> Result<Option<Vec<u8>>, String> {
    let commit_sha = resolve_commit_sha(repo_root, git_ref)?;
    let clean_rel = validate_relative_policy_path(rel_path)?;
    let blob_spec = format!("{commit_sha}:{clean_rel}");

    let type_output = git_command(repo_root)
        .args(["-c", "core.quotepath=false", "cat-file", "-t", &blob_spec])
        .output()
        .map_err(|err| format!("failed to execute git cat-file: {err}"))?;

    if !type_output.status.success() {
        let stderr = String::from_utf8_lossy(&type_output.stderr);
        if is_missing_tree_path_error(&stderr) {
            return Ok(None);
        }
        return Err(format!(
            "git cat-file -t {blob_spec} failed (exit {:?}): {}",
            type_output.status.code(),
            stderr.trim()
        ));
    }

    let obj_type = String::from_utf8_lossy(&type_output.stdout)
        .trim()
        .to_string();
    if obj_type != "blob" {
        return Err(format!(
            "git object {blob_spec} has unexpected object type '{obj_type}'"
        ));
    }

    let blob_output = git_command(repo_root)
        .args(["-c", "core.quotepath=false", "cat-file", "blob", &blob_spec])
        .output()
        .map_err(|err| format!("failed to execute git cat-file blob: {err}"))?;
    if !blob_output.status.success() {
        let stderr = String::from_utf8_lossy(&blob_output.stderr);
        return Err(format!(
            "git cat-file blob {blob_spec} failed (exit {:?}): {}",
            blob_output.status.code(),
            stderr.trim()
        ));
    }
    Ok(Some(blob_output.stdout))
}

pub fn load_git_diff_and_paths(
    repo_root: &Path,
    base_sha: &str,
    range_base_sha: &str,
    head_sha: &str,
    max_diff_bytes: Option<usize>,
) -> Result<LoadedGitDiff, String> {
    validate_git_ref(base_sha, "base_sha")?;
    validate_git_ref(range_base_sha, "range_base_sha")?;
    validate_git_ref(head_sha, "head_sha")?;

    let attr_source_arg = format!("--attr-source={base_sha}");

    let raw_diff = run_git(
        repo_root,
        &[
            &attr_source_arg,
            "-c",
            "core.quotepath=false",
            "diff",
            "--unified=3",
            "--no-ext-diff",
            "--no-color",
            "--no-textconv",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "-M",
            range_base_sha,
            head_sha,
            "--",
        ],
    )?;

    let raw_names = run_git(
        repo_root,
        &[
            &attr_source_arg,
            "-c",
            "core.quotepath=false",
            "diff",
            "--name-only",
            "-M",
            "-z",
            range_base_sha,
            head_sha,
            "--",
        ],
    )?;

    let expected_paths: Vec<String> = raw_names
        .split('\0')
        .map(normalize_posix_path)
        .filter(|p| !p.is_empty())
        .collect();

    let (diff_text, truncated) = match max_diff_bytes {
        Some(limit) if raw_diff.len() > limit => {
            let mut end = limit;
            while end > 0 && !raw_diff.is_char_boundary(end) {
                end -= 1;
            }
            (raw_diff[..end].to_string(), true)
        }
        _ => (raw_diff, false),
    };

    Ok(LoadedGitDiff {
        diff_text,
        expected_paths,
        truncated,
    })
}

pub fn validate_git_ref(value: &str, label: &str) -> Result<(), String> {
    if value.is_empty()
        || value.starts_with('-')
        || value.contains("..")
        || value.contains(':')
        || value.contains("@{")
        || value
            .bytes()
            .any(|b| b == 0 || b == b'\n' || b == b'\r' || b.is_ascii_whitespace())
    {
        return Err(format!("invalid {label}: {value:?}"));
    }
    Ok(())
}

pub fn validate_relative_policy_path(raw: &str) -> Result<String, String> {
    if raw.is_empty()
        || raw.starts_with('/')
        || raw.starts_with('\\')
        || raw.starts_with('-')
        || raw.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r')
    {
        return Err(format!("invalid policy path: {raw:?}"));
    }
    let norm = normalize_posix_path(raw);
    if norm.is_empty() || norm.split('/').any(|seg| seg == "..") {
        return Err(format!(
            "policy path must stay relative inside repo: {raw:?}"
        ));
    }
    Ok(norm)
}

fn is_missing_tree_path_error(stderr: &str) -> bool {
    stderr.contains("does not exist")
        || stderr.contains("Not a valid object name")
        || stderr.contains("exists on disk, but not in")
}

pub(crate) fn git_command(repo_root: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo_root)
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_PREFIX")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES");
    cmd
}

pub(crate) fn run_git(repo_root: &Path, args: &[&str]) -> Result<String, String> {
    let output = git_command(repo_root)
        .args(args)
        .output()
        .map_err(|err| format!("failed to execute git: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "git {} failed (exit {:?}): {}",
            args.join(" "),
            output.status.code(),
            stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
