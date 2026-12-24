use std::path::Path;
use std::process::Stdio;

use tokio::process::Command;

pub(crate) fn configure_isolated_git_cmd(cmd: &mut Command, workdir: &Path) {
    crate::publish_credential::strip_publish_credential_env(cmd);
    cmd.current_dir(workdir)
        .stdin(Stdio::null())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
}

pub(crate) async fn run_isolated_git(
    workdir: &Path,
    args: &[&str],
) -> Result<std::process::Output, String> {
    let mut cmd = crate::git_env::git_tokio_command();
    configure_isolated_git_cmd(&mut cmd, workdir);
    cmd.args(args)
        .output()
        .await
        .map_err(|e| format!("Failed to spawn git: {e}"))
}

pub(crate) async fn git_resolve_commit(workdir: &Path, rev: &str) -> Option<String> {
    let target = format!("{rev}^{{commit}}");
    let out = run_isolated_git(workdir, &["rev-parse", "--verify", "--quiet", &target])
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!sha.is_empty()).then_some(sha)
}
