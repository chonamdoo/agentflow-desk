use std::sync::Arc;
use std::time::Duration;

use crate::provider_update::{LookupCacheConfig, LookupClock, TestRegistryOverride};
use crate::server::RunningServer;

pub fn set_test_provider_update_timeout(server: &RunningServer, timeout: Option<Duration>) {
    server.set_test_provider_update_timeout(timeout);
}

pub fn set_test_provider_update_registry(server: &RunningServer, ov: Option<TestRegistryOverride>) {
    server.set_test_provider_update_registry(ov);
}

pub fn set_test_provider_update_lookup_cache_config(
    server: &RunningServer,
    config: LookupCacheConfig,
) {
    server.set_test_provider_update_lookup_cache_config(config);
}

pub fn set_test_provider_update_lookup_clock(server: &RunningServer, clock: Arc<dyn LookupClock>) {
    server.set_test_provider_update_lookup_clock(clock);
}

pub fn set_test_material_ref_guard_disabled(server: &RunningServer, disabled: bool) {
    server.set_test_material_ref_guard_disabled(disabled);
}

pub struct GitRepoTemplateSpec<'a> {
    pub branch: Option<&'a str>,
    pub user: (&'a str, &'a str),
    pub files: &'a [(&'a str, &'a str)],
    pub commit_message: Option<&'a str>,
}

fn run_template_git(
    dir: &std::path::Path,
    user: (&str, &str),
    args: &[&str],
) -> std::io::Result<()> {
    let out = crate::git_env::git_std_command()
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(dir)
        .envs([
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_NAME", user.0),
            ("GIT_AUTHOR_EMAIL", user.1),
            ("GIT_COMMITTER_NAME", user.0),
            ("GIT_COMMITTER_EMAIL", user.1),
            ("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+0000"),
            ("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+0000"),
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(std::io::Error::other(
        String::from_utf8_lossy(&out.stderr).into_owned(),
    ))
}

fn build_git_repo_in(dir: &std::path::Path, spec: &GitRepoTemplateSpec<'_>) -> std::io::Result<()> {
    let mut init = vec!["init", "-q"];
    if let Some(branch) = spec.branch {
        init.extend(["-b", branch]);
    }
    run_template_git(dir, spec.user, &init)?;
    run_template_git(dir, spec.user, &["config", "user.name", spec.user.0])?;
    run_template_git(dir, spec.user, &["config", "user.email", spec.user.1])?;
    for (rel, content) in spec.files {
        let target = dir.join(rel);
        if let Some(p) = target.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::write(target, content)?;
    }
    if let Some(msg) = spec.commit_message {
        run_template_git(dir, spec.user, &["add", "-A"])?;
        run_template_git(dir, spec.user, &["commit", "-q", "-m", msg])?;
    }
    Ok(())
}

#[cfg(unix)]
fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let (ty, from, to) = (
            entry.file_type()?,
            entry.path(),
            dst.join(entry.file_name()),
        );
        if ty.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if ty.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(from)?, to)?;
        } else {
            std::fs::copy(from, to)?;
        }
    }
    Ok(())
}

pub fn materialize_git_repo_template(
    dst: &std::path::Path,
    spec: &GitRepoTemplateSpec<'_>,
) -> std::io::Result<()> {
    #[cfg(unix)]
    if let Some(cache_dir) = (|| {
        use std::os::unix::fs::MetadataExt;
        let dir = std::path::PathBuf::from(std::env::var_os("AFDESK_TEST_DB_TEMPLATE_DIR")?);
        let meta = std::fs::symlink_metadata(&dir).ok()?;
        let uid = crate::workspace_isolation::current_euid().ok()?;
        (meta.is_dir() && (meta.mode() & 0o777) == 0o700 && meta.uid() == uid).then_some(dir)
    })() {
        use sha2::{Digest, Sha256};
        let raw = serde_json::to_vec(&(spec.branch, spec.user, spec.files, spec.commit_message))
            .unwrap_or_default();
        let tmpl = cache_dir.join(format!("git-repo-{:x}", Sha256::digest(&raw)));
        if !tmpl.join(".git").is_dir() {
            let stg = cache_dir.join(format!(".git-stage-{}", uuid::Uuid::new_v4()));
            if !(std::fs::create_dir_all(&stg).is_ok()
                && build_git_repo_in(&stg, spec).is_ok()
                && std::fs::rename(&stg, &tmpl).is_ok())
            {
                let _ = std::fs::remove_dir_all(&stg);
            }
        }
        if tmpl.join(".git").is_dir() {
            return copy_dir_recursive(&tmpl, dst);
        }
    }
    std::fs::create_dir_all(dst)?;
    build_git_repo_in(dst, spec)
}
