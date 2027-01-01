//! HOME and the user state root (packaging r1 §4.7 판정표, #315).
//!
//! Install-root discovery never needs HOME (it is the git common dir);
//! HOME only locates the user state root used by `start` and refuses
//! HOME itself as a project.

use std::path::{Path, PathBuf};

pub const HOME_UNDETERMINED: &str = "home directory could not be determined";
pub const STATE_ROOT_RELATIVE: &str = "AGENT_FLOW_STATE_ROOT must be an absolute path";

static PINNED_STATE_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn pin_process_state_root(path: PathBuf) {
    let _ = PINNED_STATE_ROOT.set(path);
}

pub fn pinned_state_root() -> Option<PathBuf> {
    PINNED_STATE_ROOT.get().cloned()
}

/// The environment inputs of the judgement (read once by the caller).
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub home: Option<String>,
    pub xdg_state_home: Option<String>,
    pub state_root: Option<String>,
    /// `PATH`, the toolchain and provider candidate search path.
    pub path: Option<String>,
}

impl Env {
    pub fn from_process() -> Env {
        let var = |name: &str| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned());
        let pinned = PINNED_STATE_ROOT.get().map(|p| p.display().to_string());
        Env {
            home: var("HOME"),
            xdg_state_home: var("XDG_STATE_HOME"),
            state_root: pinned.or_else(|| var("AGENT_FLOW_STATE_ROOT")),
            path: var("PATH"),
        }
    }

    pub fn unpinned_from_process() -> Env {
        let var = |name: &str| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned());
        Env {
            home: var("HOME"),
            xdg_state_home: var("XDG_STATE_HOME"),
            state_root: var("AGENT_FLOW_STATE_ROOT"),
            path: var("PATH"),
        }
    }
}

/// The passwd home of `uid` from `passwd` text (`/etc/passwd` format).
pub fn passwd_home(passwd: &str, uid: u32) -> Option<PathBuf> {
    passwd.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        (fields.len() >= 7 && fields[2].parse::<u32>().ok() == Some(uid))
            .then(|| PathBuf::from(fields[5]))
            .filter(|p| p.is_absolute())
    })
}

fn process_passwd_home() -> Option<PathBuf> {
    let text = std::fs::read_to_string("/etc/passwd").ok()?;
    passwd_home(&text, rustix::process::getuid().as_raw())
}

/// HOME: `HOME` when absolute, the passwd home when unset or empty, and
/// "cannot be determined" for a relative value or a failed lookup.
pub fn home_with(env: &Env, passwd: impl FnOnce() -> Option<PathBuf>) -> Result<PathBuf, String> {
    match env.home.as_deref() {
        None | Some("") => passwd().ok_or_else(|| HOME_UNDETERMINED.to_owned()),
        Some(value) if Path::new(value).is_absolute() => Ok(PathBuf::from(value)),
        Some(_) => Err(HOME_UNDETERMINED.to_owned()),
    }
}

pub fn home(env: &Env) -> Result<PathBuf, String> {
    home_with(env, process_passwd_home)
}

/// `AGENT_FLOW_STATE_ROOT` → `$XDG_STATE_HOME/agent-flow` → `$HOME/.local/state/agent-flow`.
pub fn state_root_with(
    env: &Env,
    passwd: impl FnOnce() -> Option<PathBuf>,
) -> Result<PathBuf, String> {
    state_root_and_source_with(env, passwd).map(|(p, _)| p)
}

pub fn state_root_and_source_with(
    env: &Env,
    passwd: impl FnOnce() -> Option<PathBuf>,
) -> Result<(PathBuf, &'static str), String> {
    if let Some(value) = env.state_root.as_deref().filter(|v| !v.is_empty()) {
        return if Path::new(value).is_absolute() {
            Ok((PathBuf::from(value), "env"))
        } else {
            Err(STATE_ROOT_RELATIVE.to_owned())
        };
    }
    if let Some(value) = env
        .xdg_state_home
        .as_deref()
        .filter(|v| Path::new(v).is_absolute())
    {
        return Ok((Path::new(value).join("agent-flow"), "xdg"));
    }
    Ok((
        home_with(env, passwd)?.join(".local/state/agent-flow"),
        "home",
    ))
}

pub fn state_root(env: &Env) -> Result<PathBuf, String> {
    state_root_with(env, process_passwd_home)
}

pub fn state_root_and_source(env: &Env) -> Result<(PathBuf, &'static str), String> {
    state_root_and_source_with(env, process_passwd_home)
}

pub fn check_repo_alias(state: &std::path::Path, common: &std::path::Path) -> Result<(), String> {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    fn resolved_path(path: &Path) -> std::io::Result<PathBuf> {
        match fs::canonicalize(path) {
            Ok(path) => Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                    return Err(e);
                };
                Ok(resolved_path(parent)?.join(name))
            }
            Err(e) => Err(e),
        }
    }

    fn same_inode(a: &Path, b: &Path) -> bool {
        fs::metadata(a)
            .ok()
            .zip(fs::metadata(b).ok())
            .is_some_and(|(a, b)| (a.dev(), a.ino()) == (b.dev(), b.ino()))
    }

    let runtime = common.join("agent-flow");
    let error = |e| format!("state root: {e}");
    if resolved_path(state).map_err(error)? == resolved_path(&runtime).map_err(error)?
        || same_inode(state, &runtime)
        || same_inode(&state.join("control.lock"), &runtime.join("control.lock"))
    {
        return Err(format!(
            "state_root_alias: {} aliases repository runtime {}; choose a separate AGENT_FLOW_STATE_ROOT",
            state.display(),
            runtime.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(home: Option<&str>, xdg: Option<&str>, root: Option<&str>) -> Env {
        Env {
            home: home.map(str::to_owned),
            xdg_state_home: xdg.map(str::to_owned),
            state_root: root.map(str::to_owned),
            path: None,
        }
    }

    #[test]
    fn judgement_table() {
        let pw = || Some(PathBuf::from("/pw"));
        let none = || None;
        let root = |e: Env, p: fn() -> Option<PathBuf>| state_root_with(&e, p);
        assert_eq!(
            root(env(Some("/h"), None, None), pw),
            Ok("/h/.local/state/agent-flow".into())
        );
        assert_eq!(
            root(env(Some(""), None, None), pw),
            Ok("/pw/.local/state/agent-flow".into())
        );
        assert_eq!(
            root(env(None, None, None), none),
            Err(HOME_UNDETERMINED.into())
        );
        assert_eq!(
            root(env(Some("rel"), None, None), pw),
            Err(HOME_UNDETERMINED.into())
        );
        assert_eq!(
            root(env(Some("/h"), Some("rel"), None), pw),
            Ok("/h/.local/state/agent-flow".into())
        );
        assert_eq!(
            root(env(Some("/h"), Some("/x"), None), pw),
            Ok("/x/agent-flow".into())
        );
        assert_eq!(
            root(env(None, None, Some("rel")), pw),
            Err(STATE_ROOT_RELATIVE.into())
        );
        assert_eq!(root(env(None, None, Some("/s")), none), Ok("/s".into()));
    }

    #[test]
    fn state_root_and_source_cases() {
        let pw = || Some(PathBuf::from("/pw"));
        assert_eq!(
            state_root_and_source_with(&env(Some("/h"), None, Some("/explicit")), pw),
            Ok((PathBuf::from("/explicit"), "env"))
        );
        assert_eq!(
            state_root_and_source_with(&env(Some("/h"), Some("/xdg"), None), pw),
            Ok((PathBuf::from("/xdg/agent-flow"), "xdg"))
        );
        assert_eq!(
            state_root_and_source_with(&env(Some("/h"), None, None), pw),
            Ok((PathBuf::from("/h/.local/state/agent-flow"), "home"))
        );
    }

    #[test]
    fn passwd_lookup_by_uid() {
        let text = "root:x:0:0:root:/root:/bin/sh\nu:x:1000:1000::/home/u:/bin/sh\nbad:x:7:7::rel:/bin/sh\n";
        assert_eq!(passwd_home(text, 1000), Some("/home/u".into()));
        assert_eq!(passwd_home(text, 7), None);
        assert_eq!(passwd_home(text, 42), None);
    }
}
