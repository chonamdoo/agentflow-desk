use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use af_desk_db::write::new_uuid;
use tokio::io::AsyncWriteExt;

use crate::isolated_git::{configure_isolated_git_cmd, run_isolated_git};

const CHECKPOINT_ROOT: &str = "refs/codeden/checkpoints";

pub(crate) struct TempIndexDir(pub(crate) PathBuf);

impl TempIndexDir {
    pub(crate) fn create(tag: &str) -> Result<Self, String> {
        let short: String = ref_component(tag).chars().take(24).collect();
        let path = std::env::temp_dir().join(format!("codeden-idx-{short}-{}", new_uuid()));
        fs::create_dir_all(&path).map_err(|e| format!("Failed to create temp index dir: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o700));
        }
        Ok(Self(path))
    }

    pub(crate) fn index_file(&self) -> PathBuf {
        self.0.join("index")
    }
}

impl Drop for TempIndexDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn ref_component(session_id: &str) -> String {
    let cleaned: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "_".to_string()
    } else {
        cleaned
    }
}

pub fn checkpoint_ref(session_id: &str, index: i64) -> String {
    format!("{CHECKPOINT_ROOT}/{}/{index}", ref_component(session_id))
}

pub(crate) async fn run_isolated_git_env(
    workdir: &Path,
    args: &[&str],
    envs: &[(&str, &str)],
    stdin_bytes: Option<&[u8]>,
) -> Result<std::process::Output, String> {
    let mut cmd = crate::git_env::git_tokio_command();
    configure_isolated_git_cmd(&mut cmd, workdir);
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.args(args);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn git: {e}"))?;
    if let Some(input) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin
            .write_all(input)
            .await
            .map_err(|e| format!("Failed to write git stdin: {e}"))?;
        drop(stdin);
    }
    child
        .wait_with_output()
        .await
        .map_err(|e| format!("Failed to wait for git: {e}"))
}

pub(crate) async fn git_top_level(workdir: &Path) -> Result<PathBuf, String> {
    let out = run_isolated_git(workdir, &["rev-parse", "--show-toplevel"]).await?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if raw.is_empty() {
        return Err("Not a git repository".to_string());
    }
    Ok(PathBuf::from(raw))
}

pub(crate) async fn snapshot_tree(top: &Path, session_id: &str) -> Result<String, String> {
    let tmp = TempIndexDir::create(session_id)?;
    let idx = tmp.index_file();
    let idx_s = idx.to_string_lossy().into_owned();
    let tmp_s = tmp.0.to_string_lossy().into_owned();
    let envs = [
        ("GIT_INDEX_FILE", idx_s.as_str()),
        ("TMPDIR", tmp_s.as_str()),
    ];
    let add = run_isolated_git_env(top, &["add", "-A", "--", "."], &envs, None).await?;
    if !add.status.success() {
        return Err(format!(
            "git add failed: {}",
            String::from_utf8_lossy(&add.stderr).trim()
        ));
    }
    let write = run_isolated_git_env(top, &["write-tree"], &envs, None).await?;
    if !write.status.success() {
        return Err(format!(
            "git write-tree failed: {}",
            String::from_utf8_lossy(&write.stderr).trim()
        ));
    }
    let tree = String::from_utf8_lossy(&write.stdout).trim().to_string();
    if tree.is_empty() {
        return Err("git write-tree returned empty tree sha".to_string());
    }
    Ok(tree)
}
