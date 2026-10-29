//! v1 registration residue (packaging r1 §5.1 (6) H2-3, design §32.x
//! `feat/1b-uninstall-v1`).
//!
//! A v1 project registered its hooks in the host files of the v1
//! `JSON_REGISTRATION_FILES` set as `'<root>/.agent-flow/bin/agent-flow-hook'
//! '<root>/.agent-flow/scripts/hooks/<script>'` (plus `--host <h>` on the two
//! recorders), and in older releases as the bare relative
//! `.agent-flow/scripts/hooks/<script>`. When the v1 `.agent-flow/` is gone
//! those entries stay behind. [`scan`] reads them (read only — `doctor` may
//! call it as it is); only an **exact** v1 entry of this checkout is ever
//! removable ([`strip`]), everything else that merely looks like v1 is
//! reported. Whole-file residue (the generated OMP extension, the v1
//! launcher and scripts) is reported, never removed: no v1 receipt proves
//! whose bytes they are.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::kitjson::{self, Installed, Layout};
use crate::{claude, extension, fsutil};

/// The registration files read: the v1 `JSON_REGISTRATION_FILES` set (#197 —
/// never extended) and the v2 Claude placement.
pub const FILES: [&str; 4] = [
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".Codex/hooks.json",
    ".codex/hooks.json",
];

/// A command containing one of these is v1 residue.
const MARKERS: [&str; 2] = [
    ".agent-flow/bin/agent-flow-hook",
    ".agent-flow/scripts/hooks/",
];

/// The v1 hook scripts (current eight and the four retired ones).
pub const SCRIPTS: [&str; 12] = [
    "bind-host-worktree.py",
    "comment-checker.py",
    "guard-host-worktree.sh",
    "guard-protected-branch.sh",
    "record-command-run.py",
    "record-skill-read.py",
    "show-phase-status.sh",
    "worktree-tripwire.py",
    "prepare-spec-user-prompt.py",
    "confirm-spec-user-prompt.py",
    "guard-spec-approval.sh",
    "guard-worktree.sh",
];

/// The v1 recorders, the only scripts registered with `--host <h>`.
const RECORDERS: [&str; 2] = ["record-command-run.py", "bind-host-worktree.py"];
const HOSTS: [&str; 3] = ["claude", "codex", "omp"];

/// Whole-file residue: reported, never removed.
const FILE_RESIDUE: [(&str, &str); 4] = [
    (
        ".omp/extensions/agent-flow-hooks.ts",
        "a v1 OMP extension; no record proves whose bytes it holds",
    ),
    (
        ".omp/extensions/agent-flow-hooks.mjs",
        "a v1 OMP extension; no record proves whose bytes it holds",
    ),
    (".agent-flow/bin/agent-flow-hook", "the v1 hook launcher"),
    (".agent-flow/scripts/hooks", "v1 hook scripts"),
];

/// One registered command that looks like v1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub file: &'static str,
    pub event: String,
    pub command: String,
    /// An exact v1 registration of this checkout (removable).
    pub exact: bool,
}

impl Entry {
    pub fn line(&self) -> String {
        format!("{} {}: {}", self.file, self.event, self.command)
    }
}

/// What [`scan`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub entries: Vec<Entry>,
    /// `(path, why)` of whole-file residue.
    pub files: Vec<(String, String)>,
    /// `(file, why)` of registration files that could not be read as JSON.
    pub uninspectable: Vec<(String, String)>,
}

impl Scan {
    /// The lines of the residue entries (uninstall reports them; display only).
    pub fn entry_lines(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|e| {
                if e.exact {
                    format!(
                        "v1 residue: {} (not removed — `af install --remove-v1-registrations` \
                         removes the exact v1 entries)",
                        e.line()
                    )
                } else {
                    format!(
                        "v1 residue: {} (not an exact v1 registration of this checkout — remove \
                         it yourself)",
                        e.line()
                    )
                }
            })
            .collect()
    }

    /// The report lines (install and uninstall print them; display only).
    pub fn report(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .files
            .iter()
            .map(|(p, why)| format!("v1 residue: {p} ({why}; not removed)"))
            .collect();
        out.extend(
            self.uninspectable
                .iter()
                .map(|(f, why)| format!("v1 residue check: {f} cannot be inspected ({why})")),
        );
        out
    }
}

/// Whether a command string is v1 residue (any v1 marker in it).
pub fn is_residue(command: &str) -> bool {
    MARKERS.iter().any(|m| command.contains(m))
}

/// Whether `hook` is an exact v1 registration of the checkout `leader`
/// (its realpath): `{type: "command", command}` and nothing else, the
/// command's shell words exactly the absolute launcher + script (+ `--host
/// <h>` on a recorder) or the bare relative script.
pub fn is_exact(hook: &Value, leader: &Path) -> bool {
    let Some(map) = hook.as_object() else {
        return false;
    };
    if map.len() != 2 || map.get("type").and_then(Value::as_str) != Some("command") {
        return false;
    }
    let Some(command) = map.get("command").and_then(Value::as_str) else {
        return false;
    };
    let Some(words) = claude::shell_words(command) else {
        return false;
    };
    let root = leader.to_string_lossy();
    let script = |word: &str, prefix: &str| {
        word.strip_prefix(prefix)
            .filter(|name| SCRIPTS.contains(name))
            .map(str::to_owned)
    };
    match words.as_slice() {
        [relative] => script(relative, ".agent-flow/scripts/hooks/").is_some(),
        [launcher, path, rest @ ..] => {
            if *launcher != format!("{root}/.agent-flow/bin/agent-flow-hook") {
                return false;
            }
            let Some(name) = script(path, &format!("{root}/.agent-flow/scripts/hooks/")) else {
                return false;
            };
            match rest {
                [] => true,
                [flag, host] => {
                    flag == "--host"
                        && HOSTS.contains(&host.as_str())
                        && RECORDERS.contains(&name.as_str())
                }
                _ => false,
            }
        }
        _ => false,
    }
}

fn realpath(leader: &Path) -> PathBuf {
    std::fs::canonicalize(leader).unwrap_or_else(|_| leader.to_path_buf())
}

/// The v1-looking commands of one registration value (`hooks.<event>[].hooks[]`).
fn entries_of(file: &'static str, value: &Value, leader: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let Some(events) = value.get("hooks").and_then(Value::as_object) else {
        return out;
    };
    for (event, blocks) in events {
        for block in blocks.as_array().into_iter().flatten() {
            for hook in block
                .get("hooks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(command) = hook.get("command").and_then(Value::as_str)
                    && is_residue(command)
                {
                    out.push(Entry {
                        file,
                        event: event.clone(),
                        command: command.to_owned(),
                        exact: is_exact(hook, leader),
                    });
                }
            }
        }
    }
    out
}

/// Read the v1 residue of the checkout `leader` (nothing is written; no
/// symlink is followed).
pub fn scan(leader: &Path) -> Scan {
    let leader = realpath(leader);
    let mut scan = Scan::default();
    for file in FILES {
        if let Some(bad) = fsutil::unsafe_component(&leader, Path::new(file)) {
            scan.uninspectable.push((
                file.to_owned(),
                format!("{} is a symlink or not a directory", bad.display()),
            ));
            continue;
        }
        let bytes = match fsutil::read_regular(&leader.join(file)) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(e) => {
                scan.uninspectable.push((file.to_owned(), e.to_string()));
                continue;
            }
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) => scan.entries.extend(entries_of(file, &value, &leader)),
            Err(e) => scan
                .uninspectable
                .push((file.to_owned(), format!("not JSON: {e}"))),
        }
    }
    for (path, why) in FILE_RESIDUE {
        if std::fs::symlink_metadata(leader.join(path)).is_ok() && !is_v2_extension(&leader, path) {
            scan.files.push((path.to_owned(), why.to_owned()));
        }
    }
    scan
}

/// Whether `path` is v2's own generated OMP extension (§32.x
/// feat/1b-codex-omp-adapters writes the same file name): its bytes are the
/// installation record's `host_registrations.omp.asset_sha256` or exactly
/// what this kit generates for the installed binary.
fn is_v2_extension(leader: &Path, path: &str) -> bool {
    if path != extension::OMP_FILE {
        return false;
    }
    let Ok(Some(bytes)) = fsutil::read_regular(&leader.join(path)) else {
        return false;
    };
    let layout = Layout::new(leader, &leader.join(".git"));
    let recorded = match kitjson::read(&layout) {
        Installed::Present(record) => record.value["host_registrations"]["omp"]["asset_sha256"]
            .as_str()
            .map(str::to_owned),
        _ => None,
    };
    recorded.as_deref() == Some(fsutil::sha256_hex(&bytes).as_str())
        || bytes == extension::source(&layout.binary(), "omp").into_bytes()
}

/// `value` without its exact v1 registrations of `leader`, and the removed
/// `(event, command)` pairs.
pub fn strip(value: Value, leader: &Path) -> Result<(Value, Vec<(String, String)>), String> {
    let leader = realpath(leader);
    let (value, removed) = claude::remove_hooks(value, |hook| is_exact(hook, &leader))?;
    let removed = removed
        .into_iter()
        .map(|(event, hook)| {
            let command = hook
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            (event, command)
        })
        .collect();
    Ok((value, removed))
}

/// A value left with no key at all is no registration: its file goes.
pub fn is_empty(value: &Value) -> bool {
    value.as_object().is_some_and(serde_json::Map::is_empty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v1(root: &str, name: &str, host: Option<&str>) -> Value {
        let mut command = format!(
            "{} {}",
            claude::shell_quote(&format!("{root}/.agent-flow/bin/agent-flow-hook")),
            claude::shell_quote(&format!("{root}/.agent-flow/scripts/hooks/{name}"))
        );
        if let Some(h) = host {
            command.push_str(&format!(" --host '{h}'"));
        }
        json!({"type": "command", "command": command})
    }

    #[test]
    fn only_exact_v1_registrations_are_removable() {
        let root = "/work/my repo";
        let leader = Path::new(root);
        for exact in [
            v1(root, "guard-protected-branch.sh", None),
            v1(root, "record-command-run.py", Some("claude")),
            v1(root, "bind-host-worktree.py", Some("omp")),
            v1(root, "prepare-spec-user-prompt.py", None),
            json!({"type": "command", "command": ".agent-flow/scripts/hooks/comment-checker.py"}),
        ] {
            assert!(is_exact(&exact, leader), "{exact}");
        }
        let mut with_timeout = v1(root, "guard-host-worktree.sh", None);
        with_timeout["timeout"] = json!(5);
        let mut trailing = v1(root, "worktree-tripwire.py", None);
        trailing["command"] = json!(format!("{} ; true", trailing["command"].as_str().unwrap()));
        for inexact in [
            v1("/elsewhere", "guard-host-worktree.sh", None),
            v1(root, "not-a-v1-hook.sh", None),
            v1(root, "guard-host-worktree.sh", Some("claude")),
            v1(root, "record-command-run.py", Some("vim")),
            with_timeout,
            trailing,
            json!({"type": "command", "command": "scripts/hooks/guard-protected-branch.sh"}),
            json!({"type": "command", "command": ".agent-flow/scripts/hooks/x/../comment-checker.py"}),
            json!({"type": "command", "command": "'.agent-flow/scripts/hooks/comment-checker.py"}),
        ] {
            assert!(!is_exact(&inexact, leader), "{inexact}");
        }
        let custom = json!({"type": "command", "command": "./custom-hook.sh"});
        let settings = json!({"hooks": {
            "PreToolUse": [{"matcher": "Bash", "hooks": [v1(root, "guard-protected-branch.sh", None), custom.clone()]}],
            "Stop": [{"hooks": [v1(root, "show-phase-status.sh", None)]}],
        }, "permissions": {"allow": []}});
        let (stripped, removed) = strip(settings, leader).unwrap();
        assert_eq!(
            stripped,
            json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [custom]}]}, "permissions": {"allow": []}})
        );
        assert_eq!(removed.len(), 2);
        let (empty, _) = strip(
            json!({"hooks": {"Stop": [{"hooks": [v1(root, "show-phase-status.sh", None)]}]}}),
            leader,
        )
        .unwrap();
        assert!(is_empty(&empty));
        assert!(is_residue(".agent-flow/bin/agent-flow-hook x") && !is_residue("./custom-hook.sh"));
    }
}
