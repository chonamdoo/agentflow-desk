use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use http::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use uuid::Uuid;

use super::LspError;
use super::path_guard::CanonicalWorktreeRoot;
pub use crate::providers::drivers::{is_safe_child_pgid, reap_child_process_group};

const EXIT_WAIT_TIMEOUT: Duration = Duration::from_secs(2);
const REAP_GRACE_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnforcementGrade {
    LinuxCgroupHardCap,
    LinuxProcBestEffort,
    MacOsBestEffortPgid,
    UnsupportedPlatform,
}

impl EnforcementGrade {
    pub fn detect() -> Self {
        #[cfg(target_os = "linux")]
        {
            Self::LinuxProcBestEffort
        }
        #[cfg(target_os = "macos")]
        {
            Self::MacOsBestEffortPgid
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            Self::UnsupportedPlatform
        }
    }

    pub fn supports_hard_memory_cap(self) -> bool {
        matches!(self, Self::LinuxCgroupHardCap)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryEnforcementPolicy {
    BestEffort,
    RequireHardCap,
}

pub trait RssSampler: Send + Sync {
    fn sample_rss_bytes(&self, pid: u32, pgid: Option<u32>) -> Option<u64>;

    fn sample_rss_bytes_async<'a>(
        &'a self,
        pid: u32,
        pgid: Option<u32>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<u64>> + Send + 'a>> {
        let sampled = self.sample_rss_bytes(pid, pgid);
        Box::pin(async move { sampled })
    }
}

pub struct SystemRssSampler;

impl RssSampler for SystemRssSampler {
    fn sample_rss_bytes(&self, pid: u32, pgid: Option<u32>) -> Option<u64> {
        sample_system_rss_blocking(pid, pgid)
    }

    fn sample_rss_bytes_async<'a>(
        &'a self,
        pid: u32,
        pgid: Option<u32>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<u64>> + Send + 'a>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || sample_system_rss_blocking(pid, pgid))
                .await
                .ok()
                .flatten()
        })
    }
}

fn sample_system_rss_blocking(pid: u32, pgid: Option<u32>) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        sample_linux_proc_rss_bytes(pid, pgid)
    }
    #[cfg(target_os = "macos")]
    {
        sample_macos_ps_rss_bytes(pid, pgid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (pid, pgid);
        None
    }
}

#[cfg(target_os = "linux")]
fn sample_linux_proc_rss_bytes(pid: u32, pgid: Option<u32>) -> Option<u64> {
    if let Some(target_pgid) = pgid
        && is_safe_child_pgid(target_pgid)
        && let Ok(entries) = fs::read_dir("/proc")
    {
        let mut total = 0u64;
        let mut found = false;
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
                continue;
            };
            let Ok(candidate_pid) = name.parse::<u32>() else {
                continue;
            };
            if read_linux_pgrp(candidate_pid) == Some(target_pgid)
                && let Some(rss) = read_linux_single_pid_rss(candidate_pid)
            {
                total = total.saturating_add(rss);
                found = true;
            }
        }
        if found {
            return Some(total);
        }
    }
    read_linux_single_pid_rss(pid)
}

#[cfg(target_os = "linux")]
fn read_linux_pgrp(pid: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after_comm = stat.rsplit_once(')')?.1;
    let mut fields = after_comm.split_whitespace();
    let _state = fields.next()?;
    let _ppid = fields.next()?;
    fields.next()?.parse::<u32>().ok()
}

#[cfg(target_os = "linux")]
fn read_linux_single_pid_rss(pid: u32) -> Option<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kib = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            return kib.checked_mul(1024);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn sample_macos_ps_rss_bytes(pid: u32, pgid: Option<u32>) -> Option<u64> {
    if let Some(group) = pgid
        && is_safe_child_pgid(group)
        && let Some(bytes) = run_ps_rss(&["-o", "rss=", "-g", &group.to_string()])
    {
        return Some(bytes);
    }
    run_ps_rss(&["-o", "rss=", "-p", &pid.to_string()])
}

#[cfg(target_os = "macos")]
fn run_ps_rss(args: &[&str]) -> Option<u64> {
    let out = std::process::Command::new("/bin/ps")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut total_kib = 0u64;
    let mut saw_any = false;
    for token in text.split_whitespace() {
        if let Ok(kib) = token.parse::<u64>() {
            total_kib = total_kib.saturating_add(kib);
            saw_any = true;
        }
    }
    saw_any.then(|| total_kib.saturating_mul(1024))
}

pub(crate) const SAFE_LSP_CHILD_ENV_KEYS: [&str; 9] = [
    "PATH",
    "HOME",
    "USER",
    "LANG",
    "RUSTUP_HOME",
    "CARGO_HOME",
    "JAVA_HOME",
    "NODE_PATH",
    "DEVELOPER_DIR",
];

pub(crate) fn apply_safe_std_child_env(
    cmd: &mut std::process::Command,
    path_override: Option<&std::ffi::OsString>,
) {
    cmd.env_clear().env("LC_ALL", "C");
    for inherited in SAFE_LSP_CHILD_ENV_KEYS {
        if inherited == "PATH"
            && let Some(override_path) = path_override
        {
            cmd.env("PATH", override_path);
            continue;
        }
        if let Some(val) = env::var_os(inherited) {
            cmd.env(inherited, val);
        }
    }
}

pub(crate) fn apply_safe_tokio_child_env(cmd: &mut Command) {
    cmd.env_clear().env("LC_ALL", "C");
    for inherited in SAFE_LSP_CHILD_ENV_KEYS {
        if let Some(val) = env::var_os(inherited) {
            cmd.env(inherited, val);
        }
    }
}

pub struct LspChildProcess {
    child: Child,
    pid: u32,
    pgid: Option<u32>,
    cache_dir: PathBuf,
    cache_cleanup: CacheDirCleanupGuard,
}

impl LspChildProcess {
    pub fn spawn(
        binary: &Path,
        args: &[String],
        worktree_root: &CanonicalWorktreeRoot,
        data_dir: &Path,
        language_tag: &str,
    ) -> Result<(Self, ChildStdin, ChildStdout), LspError> {
        let cache_dir = prepare_isolated_cache_dir(data_dir, language_tag, worktree_root.path())?;
        let cache_cleanup = CacheDirCleanupGuard::new(cache_dir.clone());
        let tmp_dir = cache_dir.join("tmp");
        create_private_dir(&tmp_dir).map_err(|_| {
            LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lsp_cache_dir_failed",
                "Could not prepare isolated LSP temporary directory",
            )
        })?;

        let mut cmd = Command::new(binary);
        cmd.args(args).current_dir(worktree_root.path());
        apply_safe_tokio_child_env(&mut cmd);
        if language_tag == super::install::LspLanguage::Rust.as_str() {
            cmd.env("CARGO_TARGET_DIR", cache_dir.join("target"));
        }
        if language_tag == super::install::LspLanguage::Swift.as_str()
            && !has_swift_scratch_arg(args)
        {
            let scratch_dir = cache_dir.join("scratch");
            create_private_dir(&scratch_dir).map_err(|_| {
                LspError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "lsp_cache_dir_failed",
                    "Could not prepare isolated Swift LSP scratch directory",
                )
            })?;
            cmd.arg("--scratch-path").arg(&scratch_dir);
        }
        cmd.env("XDG_CACHE_HOME", &cache_dir)
            .env("TMPDIR", &tmp_dir);

        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| {
                LspError::new(
                    StatusCode::BAD_GATEWAY,
                    "lsp_spawn_failed",
                    format!(
                        "Failed to launch language server `{}`: {err}",
                        binary.display()
                    ),
                )
            })?;

        let pid = child.id().unwrap_or(0);
        let pgid = (pid > 0 && is_safe_child_pgid(pid)).then_some(pid);
        let stdin = child.stdin.take().ok_or_else(|| {
            LspError::new(
                StatusCode::BAD_GATEWAY,
                "lsp_stdio_unavailable",
                "Language server stdin pipe unavailable",
            )
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            LspError::new(
                StatusCode::BAD_GATEWAY,
                "lsp_stdio_unavailable",
                "Language server stdout pipe unavailable",
            )
        })?;
        Ok((
            Self {
                child,
                pid,
                pgid,
                cache_dir,
                cache_cleanup,
            },
            stdin,
            stdout,
        ))
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn pgid(&self) -> Option<u32> {
        self.pgid
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn is_exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)) | Err(_))
    }

    pub async fn wait_or_reap(mut self) {
        if !matches!(
            tokio::time::timeout(EXIT_WAIT_TIMEOUT, self.child.wait()).await,
            Ok(Ok(_))
        ) {
            reap_child_process_group(self.pgid, REAP_GRACE_TIMEOUT).await;
            let _ = self.child.kill().await;
            let _ = tokio::time::timeout(REAP_GRACE_TIMEOUT, self.child.wait()).await;
        } else {
            reap_child_process_group(self.pgid, REAP_GRACE_TIMEOUT).await;
        }
        self.cache_cleanup.disarm();
        reclaim_isolated_cache_dir(self.cache_dir).await;
    }

    pub async fn force_reap(mut self) {
        reap_child_process_group(self.pgid, REAP_GRACE_TIMEOUT).await;
        let _ = self.child.kill().await;
        let _ = tokio::time::timeout(REAP_GRACE_TIMEOUT, self.child.wait()).await;
        self.cache_cleanup.disarm();
        reclaim_isolated_cache_dir(self.cache_dir).await;
    }
}

struct CacheDirCleanupGuard {
    path: Option<PathBuf>,
}

impl CacheDirCleanupGuard {
    pub fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    pub fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for CacheDirCleanupGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take()
            && let Err(err) = fs::remove_dir_all(&path)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!(
                "Failed to reclaim isolated LSP cache directory `{}` on drop: {err}",
                path.display()
            );
        }
    }
}

async fn reclaim_isolated_cache_dir(cache_dir: PathBuf) {
    let _ = tokio::task::spawn_blocking(move || match fs::remove_dir_all(&cache_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            eprintln!(
                "Failed to reclaim isolated LSP cache directory `{}`: {err}",
                cache_dir.display()
            );
        }
    })
    .await;
}

pub(crate) fn sweep_stale_lsp_cache_dir(data_dir: &Path) {
    let root = data_dir.join("lsp-cache");
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
        Err(err) => {
            eprintln!(
                "Failed to read stale LSP cache root `{}`: {err}",
                root.display()
            );
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let res = if file_type.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(err) = res
            && err.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!(
                "Failed to sweep stale LSP cache entry `{}`: {err}",
                path.display()
            );
        }
    }
}

fn prepare_isolated_cache_dir(
    data_dir: &Path,
    language_tag: &str,
    worktree_root: &Path,
) -> Result<PathBuf, LspError> {
    let mut hasher = Sha256::new();
    hasher.update(language_tag.as_bytes());
    hasher.update(b"\0");
    hasher.update(worktree_root.as_os_str().as_encoded_bytes());
    let digest = hasher.finalize();
    let mut key = String::with_capacity(16);
    for b in &digest[..8] {
        key.push_str(&format!("{b:02x}"));
    }
    let needs_canonical = !data_dir.is_absolute()
        || data_dir
            .components()
            .any(|component| matches!(component, Component::ParentDir));
    let resolved_data_dir = if data_dir.is_absolute() {
        data_dir.to_path_buf()
    } else {
        env::current_dir()
            .map(|cwd| cwd.join(data_dir))
            .map_err(|_| {
                LspError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "lsp_cache_dir_failed",
                    "Could not resolve absolute LSP cache directory",
                )
            })?
    };
    let root = resolved_data_dir.join("lsp-cache");
    create_private_dir(&root).map_err(|_| {
        LspError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lsp_cache_dir_failed",
            "Could not create root LSP cache directory",
        )
    })?;
    let root = if needs_canonical {
        fs::canonicalize(&root).map_err(|_| {
            LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lsp_cache_dir_failed",
                "Could not canonicalize root LSP cache directory",
            )
        })?
    } else {
        root
    };
    let nonce = Uuid::new_v4().simple().to_string();
    let isolated = root.join(format!("{language_tag}-{key}-{}", &nonce[..16]));
    create_private_dir(&isolated).map_err(|_| {
        LspError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "lsp_cache_dir_failed",
            "Could not create isolated worktree LSP cache directory",
        )
    })?;
    Ok(isolated)
}

fn has_swift_scratch_arg(args: &[String]) -> bool {
    args.iter().any(|arg| {
        arg == "--scratch-path"
            || arg.starts_with("--scratch-path=")
            || arg == "--build-path"
            || arg.starts_with("--build-path=")
    })
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    struct ScopedTempDir {
        root: PathBuf,
    }

    impl ScopedTempDir {
        pub fn new(label: &str) -> Self {
            let root = env::temp_dir().join(format!("af-lsp-proc-{label}-{}", Uuid::new_v4()));
            fs::create_dir_all(&root).expect("create temp dir");
            Self { root }
        }
    }

    impl Drop for ScopedTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[cfg(unix)]
    fn write_arg_echo_script(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let script = dir.join("echo-args.sh");
        fs::write(
            &script,
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done\n",
        )
        .expect("write script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod script");
        script
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn swift_spawn_passes_isolated_scratch_path_outside_worktree() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = ScopedTempDir::new("swift-scratch");
        let data_dir = tmp.root.join("data");
        let worktree = tmp.root.join("swift-pkg");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&worktree).expect("mkdir worktree");
        let root =
            CanonicalWorktreeRoot::parse(&worktree.display().to_string()).expect("canonical root");
        let script = write_arg_echo_script(&tmp.root);

        let (child, stdin, mut stdout) =
            LspChildProcess::spawn(&script, &[], &root, &data_dir, "swift").expect("spawn swift");
        drop(stdin);
        let mut output = String::new();
        stdout
            .read_to_string(&mut output)
            .await
            .expect("read stdout");
        let cache_dir = child.cache_dir().to_path_buf();
        let expected_scratch = cache_dir.join("scratch");
        assert!(expected_scratch.is_dir());
        assert!(!expected_scratch.starts_with(root.path()));
        let mode = fs::metadata(&expected_scratch)
            .expect("scratch metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);

        child.wait_or_reap().await;

        let args: Vec<&str> = output.lines().collect();
        assert_eq!(args.len(), 2, "unexpected swift args: {args:?}");
        assert_eq!(args[0], "--scratch-path");
        assert_eq!(Path::new(args[1]), expected_scratch.as_path());
        assert!(!expected_scratch.exists());
        assert!(!cache_dir.exists());
        assert!(
            fs::read_dir(root.path())
                .expect("read worktree")
                .next()
                .is_none()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn swift_spawn_resolves_relative_data_dir_and_reclaims_unique_cache_dir_on_force_reap() {
        let tmp = ScopedTempDir::new("swift-relative-reclaim");
        let data_dir = tmp.root.join("data");
        let worktree = tmp.root.join("swift-pkg");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&worktree).expect("mkdir worktree");
        let canonical_data = fs::canonicalize(&data_dir).expect("canonical data");
        let cwd = env::current_dir().expect("cwd");
        let mut relative_data = PathBuf::new();
        for component in cwd.components() {
            if matches!(component, Component::Normal(_)) {
                relative_data.push("..");
            }
        }
        for component in canonical_data.components() {
            if let Component::Normal(part) = component {
                relative_data.push(part);
            }
        }
        assert!(!relative_data.is_absolute());

        let root =
            CanonicalWorktreeRoot::parse(&worktree.display().to_string()).expect("canonical root");
        let script = write_arg_echo_script(&tmp.root);

        let (child_a, stdin_a, mut stdout_a) =
            LspChildProcess::spawn(&script, &[], &root, &relative_data, "swift")
                .expect("spawn first swift");
        drop(stdin_a);
        let mut out_a = String::new();
        stdout_a.read_to_string(&mut out_a).await.expect("read a");
        let cache_a = child_a.cache_dir().to_path_buf();
        let scratch_a = cache_a.join("scratch");

        let (child_b, stdin_b, mut stdout_b) =
            LspChildProcess::spawn(&script, &[], &root, &relative_data, "swift")
                .expect("spawn second swift");
        drop(stdin_b);
        let mut out_b = String::new();
        stdout_b.read_to_string(&mut out_b).await.expect("read b");
        let cache_b = child_b.cache_dir().to_path_buf();
        let scratch_b = cache_b.join("scratch");

        let args_a: Vec<&str> = out_a.lines().collect();
        assert_eq!(args_a.len(), 2);
        assert_eq!(args_a[0], "--scratch-path");
        assert!(Path::new(args_a[1]).is_absolute());
        assert_eq!(Path::new(args_a[1]), scratch_a.as_path());
        assert!(scratch_a.starts_with(canonical_data.join("lsp-cache")));
        assert!(!scratch_a.starts_with(root.path()));
        assert_ne!(cache_a, cache_b);
        assert!(scratch_a.is_dir());
        assert!(scratch_b.is_dir());

        child_a.force_reap().await;
        assert!(!cache_a.exists());
        assert!(!scratch_a.exists());
        assert!(cache_b.is_dir());
        assert!(scratch_b.is_dir());

        child_b.force_reap().await;
        assert!(!cache_b.exists());
        assert!(!scratch_b.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn swift_spawn_preserves_explicit_scratch_or_build_path_arg() {
        let tmp = ScopedTempDir::new("swift-explicit");
        let data_dir = tmp.root.join("data");
        let worktree = tmp.root.join("swift-pkg");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&worktree).expect("mkdir worktree");
        let root =
            CanonicalWorktreeRoot::parse(&worktree.display().to_string()).expect("canonical root");
        let script = write_arg_echo_script(&tmp.root);

        for explicit in [
            vec!["--scratch-path".to_string(), "/tmp/custom-a".to_string()],
            vec!["--scratch-path=/tmp/custom-b".to_string()],
            vec!["--build-path".to_string(), "/tmp/custom-c".to_string()],
            vec!["--build-path=/tmp/custom-d".to_string()],
        ] {
            let (child, stdin, mut stdout) =
                LspChildProcess::spawn(&script, &explicit, &root, &data_dir, "swift")
                    .expect("spawn swift with explicit arg");
            drop(stdin);
            let mut output = String::new();
            stdout
                .read_to_string(&mut output)
                .await
                .expect("read stdout");
            let cache_dir = child.cache_dir().to_path_buf();
            child.wait_or_reap().await;

            let actual: Vec<String> = output.lines().map(ToOwned::to_owned).collect();
            assert_eq!(actual, explicit);
            assert!(!cache_dir.join("scratch").exists());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn non_swift_spawn_omits_swift_scratch_path() {
        let tmp = ScopedTempDir::new("non-swift");
        let data_dir = tmp.root.join("data");
        let worktree = tmp.root.join("repo");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&worktree).expect("mkdir worktree");
        let root =
            CanonicalWorktreeRoot::parse(&worktree.display().to_string()).expect("canonical root");
        let script = write_arg_echo_script(&tmp.root);

        for language_tag in ["rust", "typescript", "kotlin"] {
            let (child, stdin, mut stdout) =
                LspChildProcess::spawn(&script, &[], &root, &data_dir, language_tag)
                    .expect("spawn non-swift");
            drop(stdin);
            let mut output = String::new();
            stdout
                .read_to_string(&mut output)
                .await
                .expect("read stdout");
            let cache_dir = child.cache_dir().to_path_buf();
            child.wait_or_reap().await;

            assert!(
                output.is_empty(),
                "{language_tag} received unexpected args: {output}"
            );
            assert!(!cache_dir.join("scratch").exists());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropped_child_process_reclaims_cache_dir_and_startup_sweep_cleans_orphans() {
        let tmp = ScopedTempDir::new("drop-and-sweep");
        let data_dir = tmp.root.join("data");
        let worktree = tmp.root.join("swift-pkg");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&worktree).expect("mkdir worktree");
        let root =
            CanonicalWorktreeRoot::parse(&worktree.display().to_string()).expect("canonical root");
        let script = write_arg_echo_script(&tmp.root);

        let (child, stdin, stdout) =
            LspChildProcess::spawn(&script, &[], &root, &data_dir, "swift").expect("spawn swift");
        let cache_dir = child.cache_dir().to_path_buf();
        let scratch_dir = cache_dir.join("scratch");
        assert!(cache_dir.is_dir());
        assert!(scratch_dir.is_dir());
        drop(stdin);
        drop(stdout);
        drop(child);
        assert!(!scratch_dir.exists());
        assert!(!cache_dir.exists());

        let orphan = data_dir.join("lsp-cache/swift-orphan-deadbeef/scratch");
        fs::create_dir_all(&orphan).expect("mkdir orphan");
        fs::write(orphan.join("stale.txt"), "stale").expect("write orphan file");
        let orphan_root = data_dir.join("lsp-cache/swift-orphan-deadbeef");
        assert!(orphan_root.is_dir());

        sweep_stale_lsp_cache_dir(&data_dir);
        assert!(!orphan_root.exists());
        assert!(data_dir.is_dir());
    }
}
