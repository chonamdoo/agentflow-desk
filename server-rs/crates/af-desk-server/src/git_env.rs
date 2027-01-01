use std::ffi::OsStr;
use std::path::Path;
use std::process::Stdio;

pub const GIT_ENV_STRIP_KEYS: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_PREFIX",
];

pub fn strip_git_env_std(cmd: &mut std::process::Command) -> &mut std::process::Command {
    for key in GIT_ENV_STRIP_KEYS {
        cmd.env_remove(key);
    }
    cmd
}

pub fn strip_git_env_tokio(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    for key in GIT_ENV_STRIP_KEYS {
        cmd.env_remove(key);
    }
    cmd
}

pub fn command_std_without_git_env(program: impl AsRef<OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    strip_git_env_std(&mut cmd);
    cmd
}

pub fn command_tokio_without_git_env(program: impl AsRef<OsStr>) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    strip_git_env_tokio(&mut cmd);
    cmd
}

pub fn git_std_command() -> std::process::Command {
    command_std_without_git_env("git")
}

pub fn git_tokio_command() -> tokio::process::Command {
    command_tokio_without_git_env("git")
}

pub fn is_real_git_repo(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    if path.join(".git").exists() {
        return true;
    }
    let mut cmd = git_std_command();
    crate::vault::scrub_std_command_env(&mut cmd);
    cmd.arg("-C")
        .arg(path)
        .args(["rev-parse", "--is-inside-work-tree"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .is_some_and(|out| {
            out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "true"
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_git_env_std_removes_all_seven_git_location_vars() {
        let cmd = git_std_command();
        let removed: Vec<&str> = cmd
            .get_envs()
            .filter_map(|(k, v)| v.is_none().then_some(k.to_str()).flatten())
            .collect();
        for key in GIT_ENV_STRIP_KEYS {
            assert!(
                removed.contains(&key),
                "expected git_std_command to remove {key}, got {removed:?}"
            );
        }
    }

    #[test]
    fn strip_git_env_tokio_removes_all_seven_git_location_vars() {
        let cmd = git_tokio_command();
        let removed: Vec<&str> = cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| v.is_none().then_some(k.to_str()).flatten())
            .collect();
        for key in GIT_ENV_STRIP_KEYS {
            assert!(
                removed.contains(&key),
                "expected git_tokio_command to remove {key}, got {removed:?}"
            );
        }
    }
}
