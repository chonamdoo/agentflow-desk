//! `af scope init [--root <dir>]` (CONTRACTS.md §3.2, §4.1–§4.2, §11, §14).
//!
//! Validates Grade A prerequisites via [`af_sandbox::cgroup::Root::init_checked`]
//! and atomically writes `<state>/scope.json`. Missing Grade A prerequisites
//! return exit code 78 (`no_scope`) with a diagnostic explaining what is missing.

use std::io::Write;
use std::path::PathBuf;

use af_sandbox::cgroup::{InitError, Root, join_self_hint};
use serde_json::json;

use crate::{Outcome, line};

#[derive(Debug, PartialEq, Eq)]
pub enum ScopeCommand {
    Init { root: Option<PathBuf> },
}

pub fn parse(args: &[&str]) -> Option<ScopeCommand> {
    let ["init", rest @ ..] = args else {
        return None;
    };
    let mut root = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--root" => {
                let val = *rest.get(i + 1)?;
                if val.is_empty() || val.starts_with("--") || root.is_some() {
                    return None;
                }
                root = Some(PathBuf::from(val));
                i += 2;
            }
            _ => return None,
        }
    }
    Some(ScopeCommand::Init { root })
}

pub fn run(command: &ScopeCommand) -> Outcome {
    match command {
        ScopeCommand::Init { root } => run_init(root.as_deref()),
    }
}

fn run_init(root_arg: Option<&std::path::Path>) -> Outcome {
    let env = af_install::state_root::Env::from_process();
    let state = af_install::state_root::state_root(&env)
        .map_err(|e| (format!("scope init: cannot resolve state root: {e}"), 1))?;

    match Root::init_checked(&state, root_arg) {
        Ok(root) => {
            if let Some(hint) = join_self_hint(&root) {
                let _ = writeln!(std::io::stderr().lock(), "af: note: {hint}");
            }
            let body = json!({
                "schema": af_sandbox::cgroup::SCOPE_SCHEMA,
                "root": root.path(),
                "grade": root.grade(),
            });
            Ok((line(&body), 0))
        }
        Err(InitError::NoScope(why)) => Err((format!("no_scope: {why}"), 78)),
        Err(InitError::Io(e)) => Err((format!("scope init: {e}"), 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_scope_init_variants() {
        assert_eq!(parse(&["init"]), Some(ScopeCommand::Init { root: None }));
        assert_eq!(
            parse(&["init", "--root", "/sys/fs/cgroup/afdesk"]),
            Some(ScopeCommand::Init {
                root: Some(PathBuf::from("/sys/fs/cgroup/afdesk"))
            })
        );
        // Relative `--root` passes CLI syntax parsing so `Root::init_checked`
        // reports `no_scope` (exit 78) cleanly.
        assert_eq!(
            parse(&["init", "--root", "relative/path"]),
            Some(ScopeCommand::Init {
                root: Some(PathBuf::from("relative/path"))
            })
        );
        for bad in [
            &[][..],
            &["exec"][..],
            &["init", "--root"][..],
            &["init", "--root", ""][..],
            &["init", "--root", "--bogus"][..],
            &["init", "--root", "/a", "--root", "/b"][..],
            &["init", "--unknown"][..],
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}
