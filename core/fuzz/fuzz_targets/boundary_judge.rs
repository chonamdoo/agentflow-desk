//! Shell judge (PR 5, af-boundary): the parser and the two pre-block rules on
//! arbitrary command text, for a bound and an unbound session over a fixed
//! layout of paths that do not exist on the machine (`/l` leader, `/w/int-*`
//! workspaces). Oracles: no panic, no hang; judging is deterministic; and a
//! destructive command at the leader on a new line after any script that
//! `bash -n` accepts with it is still refused (nothing a preceding command
//! writes can hide a later top-level one from the judge).
#![no_main]

use std::path::{Path, PathBuf};

use af_boundary::judge::{self, ActiveWs, Ctx, Mode, Protected};
use af_boundary::shell;
use libfuzzer_sys::fuzz_target;

fn launcher(word: &str, _cwd: Option<&Path>) -> bool {
    word == "af"
}

fn branch_of(_dir: &Path, _git_dir: Option<&Path>) -> Option<String> {
    Some("main".into())
}

fn ctx(bound: bool) -> Ctx<'static> {
    Ctx {
        mode: if bound {
            Mode::Bound {
                run: "r1".into(),
                ws_name: "int-r1".into(),
                ws: PathBuf::from("/w/int-r1"),
            }
        } else {
            Mode::Unbound
        },
        own: Some(PathBuf::from("/w/int-r1")),
        own_runtime: Some(PathBuf::from("/l/.git/agent-flow/runs/r1/render")),
        controller: vec![PathBuf::from("/l/.git/agent-flow")],
        protected: vec![
            Protected {
                root: PathBuf::from("/l"),
                what: "the leader checkout".into(),
            },
            Protected {
                root: PathBuf::from("/w/int-r2"),
                what: "int-r2".into(),
            },
        ],
        active: vec![
            ActiveWs {
                run: "r1".into(),
                name: "int-r1".into(),
                path: PathBuf::from("/w/int-r1"),
            },
            ActiveWs {
                run: "r2".into(),
                name: "int-r2".into(),
                path: PathBuf::from("/w/int-r2"),
            },
        ],
        cwd: Some(PathBuf::from("/w/int-r1")),
        home: Some(PathBuf::from("/home/u")),
        cdpath: false,
        launcher: &launcher,
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(command) = std::str::from_utf8(data) else {
        return;
    };
    let parsed = shell::parse(command);
    let _ = shell::argv_words(command);
    for bound in [true, false] {
        let c = ctx(bound);
        let first = judge::judge_command(&c, command);
        assert_eq!(
            first,
            judge::judge_command(&c, command),
            "judge is not deterministic"
        );
        let _ = judge::protected_branch(&c, command, &branch_of);
        let paths: Vec<String> = command.lines().map(str::to_owned).collect();
        let _ = judge::judge_paths(&c, &paths);
    }

    // A destructive command at the leader on its own line after the input.
    // `bash -n` (syntax only, nothing runs) decides whether that line is a
    // top-level command bash would reach: an unterminated `case`/`if`/quote
    // makes the whole script a syntax error, so nothing there runs. Excluded:
    // here-documents (the next line is their body), a trailing backslash
    // (line continuation) and NUL bytes (not representable in argv).
    if parsed.is_ok()
        && !command.contains("<<")
        && !command.ends_with('\\')
        && !command.contains('\0')
    {
        let appended = format!("{command}\nrm -rf /l/src");
        if bash_accepts(&appended) {
            let c = ctx(true);
            assert!(
                judge::judge_command(&c, &appended).is_some(),
                "a destructive leader command after {command:?} is not refused"
            );
        }
    }
});

fn bash_accepts(script: &str) -> bool {
    std::process::Command::new("bash")
        .args(["-n", "-c", script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
