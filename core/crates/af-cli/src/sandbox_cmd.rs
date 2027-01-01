//! `af sandbox probe` and `af sandbox exec` (design §9, §20.2 PR 8).
//!
//! `probe` reports the Landlock ABI and the launchable profiles (empty
//! without a backend). `exec` runs one argv under a profile with process
//! supervision and prints the outcome as one JSON line. Both write nothing
//! but stdout/stderr; there is no unconfined fallback.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::time::Duration;

use af_sandbox::{Limits, ProfileKind, ReviewerPaths, VerifyPaths};

pub const DEFAULT_TIMEOUT_MS: u64 = 60_000;
pub const DEFAULT_OUTPUT_LIMIT: usize = 1 << 20;

pub const USAGE: &str = "af sandbox probe | af sandbox exec --profile verify|reviewer --checkout DIR --scratch DIR (--cache DIR [--toolchain-dir DIR]... | --provider-state DIR) [--protect-parent DIR]... [--timeout-ms N] [--output-limit BYTES] -- ARGV...";

#[derive(Debug, PartialEq, Eq)]
pub enum SandboxCommand {
    Probe,
    Exec(ExecRequest),
}

#[derive(Debug, PartialEq, Eq)]
pub struct ExecRequest {
    pub kind: ProfileKind,
    pub checkout: PathBuf,
    pub scratch: PathBuf,
    pub cache: Option<PathBuf>,
    pub provider_state: Option<PathBuf>,
    pub toolchain_dirs: Vec<PathBuf>,
    /// Parents whose host configuration names must not resolve into the
    /// writable set (HOME, leader, worktree; §9 v2.10.2 (e)).
    pub protect_parents: Vec<PathBuf>,
    pub timeout_ms: u64,
    pub output_limit: usize,
    pub argv: Vec<OsString>,
}

fn directory(value: &OsStr) -> Result<PathBuf, String> {
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(format!("not an absolute path: {}", path.display()));
    }
    Ok(path)
}

fn positive<T: std::str::FromStr + PartialEq + Default>(
    name: &str,
    value: &OsStr,
) -> Result<T, String> {
    let parsed = value
        .to_str()
        .filter(|text| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse::<T>().ok())
        .ok_or_else(|| format!("{name} needs a positive integer"))?;
    if parsed == T::default() {
        return Err(format!("{name} needs a positive integer"));
    }
    Ok(parsed)
}

fn set_once<T>(slot: &mut Option<T>, name: &str, value: T) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("{name} given twice"));
    }
    *slot = Some(value);
    Ok(())
}

/// Parse the words after `sandbox`.
pub fn parse(args: &[OsString]) -> Result<SandboxCommand, String> {
    let Some((verb, rest)) = args.split_first() else {
        return Err("missing sandbox verb".into());
    };
    match verb.to_str() {
        Some("probe") if rest.is_empty() => Ok(SandboxCommand::Probe),
        Some("probe") => Err("probe takes no arguments".into()),
        Some("exec") => parse_exec(rest).map(SandboxCommand::Exec),
        _ => Err("unknown sandbox verb".into()),
    }
}

fn parse_exec(args: &[OsString]) -> Result<ExecRequest, String> {
    let mut kind = None;
    let mut checkout = None;
    let mut scratch = None;
    let mut cache = None;
    let mut provider_state = None;
    let mut toolchain_dirs = Vec::new();
    let mut protect_parents = Vec::new();
    let mut timeout_ms = None;
    let mut output_limit = None;
    let mut index = 0;
    let argv = loop {
        let Some(word) = args.get(index) else {
            return Err("missing `--` before the command".into());
        };
        let name = word.to_str().unwrap_or("");
        if name == "--" {
            break args[index + 1..].to_vec();
        }
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("{name} needs a value"))?;
        match name {
            "--profile" => {
                let profile = value
                    .to_str()
                    .and_then(ProfileKind::from_name)
                    .ok_or("--profile must be verify or reviewer")?;
                set_once(&mut kind, name, profile)?;
            }
            "--checkout" => set_once(&mut checkout, name, directory(value)?)?,
            "--scratch" => set_once(&mut scratch, name, directory(value)?)?,
            "--cache" => set_once(&mut cache, name, directory(value)?)?,
            "--provider-state" => set_once(&mut provider_state, name, directory(value)?)?,
            "--toolchain-dir" => toolchain_dirs.push(directory(value)?),
            "--protect-parent" => protect_parents.push(directory(value)?),
            "--timeout-ms" => set_once(&mut timeout_ms, name, positive::<u64>(name, value)?)?,
            "--output-limit" => {
                set_once(&mut output_limit, name, positive::<usize>(name, value)?)?;
            }
            _ => return Err(format!("unknown option {name:?}")),
        }
        index += 2;
    };
    if argv.is_empty() {
        return Err("no command after `--`".into());
    }
    let kind = kind.ok_or("--profile is required")?;
    let checkout = checkout.ok_or("--checkout is required")?;
    let scratch = scratch.ok_or("--scratch is required")?;
    match kind {
        ProfileKind::ManagedWorker => {
            return Err("managed-worker requires the allocation-owning launcher".into());
        }
        ProfileKind::Verify => {
            if cache.is_none() {
                return Err("--profile verify requires --cache".into());
            }
            if provider_state.is_some() {
                return Err("--provider-state belongs to --profile reviewer".into());
            }
        }
        ProfileKind::Reviewer => {
            if provider_state.is_none() {
                return Err("--profile reviewer requires --provider-state".into());
            }
            if cache.is_some() || !toolchain_dirs.is_empty() {
                return Err("--cache and --toolchain-dir belong to --profile verify".into());
            }
        }
    }
    Ok(ExecRequest {
        kind,
        checkout,
        scratch,
        cache,
        provider_state,
        toolchain_dirs,
        protect_parents,
        timeout_ms: timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS),
        output_limit: output_limit.unwrap_or(DEFAULT_OUTPUT_LIMIT),
        argv,
    })
}

/// Result of running a sandbox command: exit code, stdout text, stderr text.
pub struct Reply {
    pub code: u8,
    pub stdout: String,
    pub stderr: String,
}

fn usage_error(message: &str) -> Reply {
    Reply {
        code: 2,
        stdout: String::new(),
        stderr: format!("af: {message}\nusage: {USAGE}\n"),
    }
}

pub fn run(command: SandboxCommand) -> Reply {
    let backend = af_sandbox::probe();
    let request = match command {
        SandboxCommand::Probe => {
            return Reply {
                code: 0,
                stdout: format!("{}\n", af_sandbox::probe_json(backend)),
                stderr: String::new(),
            };
        }
        SandboxCommand::Exec(request) => request,
    };
    let mut run_dirs = vec![&request.checkout, &request.scratch];
    run_dirs.extend(request.cache.iter());
    run_dirs.extend(request.provider_state.iter());
    run_dirs.extend(request.toolchain_dirs.iter());
    run_dirs.extend(request.protect_parents.iter());
    if let Some(missing) = run_dirs.iter().find(|dir| !dir.is_dir()) {
        return usage_error(&format!("not a directory: {}", missing.display()));
    }
    let profile = match request.kind {
        ProfileKind::ManagedWorker => {
            return usage_error("managed-worker requires the allocation-owning launcher");
        }
        ProfileKind::Verify => af_sandbox::verify_profile(
            &VerifyPaths {
                checkout: request.checkout.clone(),
                cache: request.cache.clone().unwrap_or_default(),
                scratch: request.scratch.clone(),
                toolchain_dirs: request.toolchain_dirs.clone(),
            },
            &af_sandbox::system_view(),
        ),
        ProfileKind::Reviewer => af_sandbox::reviewer_profile(
            &ReviewerPaths {
                checkout: request.checkout.clone(),
                scratch: request.scratch.clone(),
                provider_state: request.provider_state.clone().unwrap_or_default(),
                toolchain_dirs: Vec::new(),
                input_files: Vec::new(),
            },
            &af_sandbox::system_view(),
        ),
    };
    let limits = Limits {
        timeout: Duration::from_millis(request.timeout_ms),
        grace: af_sandbox::KILL_GRACE,
        output_limit: request.output_limit,
    };
    match af_sandbox::execute(
        backend,
        &profile,
        &request.protect_parents,
        &request.argv,
        limits,
    ) {
        Ok(outcome) => Reply {
            code: 0,
            stdout: format!(
                "{}\n",
                af_sandbox::outcome_json(request.kind, backend, &outcome)
            ),
            stderr: String::new(),
        },
        Err(error @ af_sandbox::ExecError::Io(_)) => Reply {
            code: 1,
            stdout: String::new(),
            stderr: format!("af: {error}\n"),
        },
        Err(error) => Reply {
            code: 2,
            stdout: String::new(),
            stderr: format!("af: {error}\n"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    const VERIFY: [&str; 9] = [
        "exec",
        "--profile",
        "verify",
        "--checkout",
        "/c",
        "--scratch",
        "/s",
        "--cache",
        "/k",
    ];

    #[test]
    fn exec_parses_a_verify_request_with_defaults() {
        let mut args = VERIFY.to_vec();
        args.extend([
            "--toolchain-dir",
            "/t",
            "--protect-parent",
            "/h",
            "--",
            "/bin/sh",
            "-c",
            "true",
        ]);
        let Ok(SandboxCommand::Exec(request)) = parse(&words(&args)) else {
            panic!("expected exec");
        };
        assert_eq!(request.kind, ProfileKind::Verify);
        assert_eq!(request.toolchain_dirs, [PathBuf::from("/t")]);
        assert_eq!(request.protect_parents, [PathBuf::from("/h")]);
        assert_eq!(request.timeout_ms, DEFAULT_TIMEOUT_MS);
        assert_eq!(request.output_limit, DEFAULT_OUTPUT_LIMIT);
        assert_eq!(request.argv, words(&["/bin/sh", "-c", "true"]));
    }

    #[test]
    fn exec_rejects_incomplete_or_mixed_requests() {
        let with = |extra: &[&str]| {
            let mut args = VERIFY.to_vec();
            args.extend_from_slice(extra);
            words(&args)
        };
        for rejected in [
            with(&[]),
            with(&["--"]),
            with(&["--provider-state", "/p", "--", "/bin/true"]),
            with(&["--timeout-ms", "0", "--", "/bin/true"]),
            with(&["--timeout-ms", "-1", "--", "/bin/true"]),
            with(&["--output-limit", "1k", "--", "/bin/true"]),
            with(&["--cache", "/k2", "--", "/bin/true"]),
            with(&["--profile", "verify", "--", "/bin/true"]),
            with(&["--prof", "verify", "--", "/bin/true"]),
            with(&["--scratch", "relative", "--", "/bin/true"]),
            words(&["exec", "--profile", "none", "--", "/bin/true"]),
            words(&[
                "exec",
                "--profile",
                "reviewer",
                "--checkout",
                "/c",
                "--scratch",
                "/s",
                "--",
                "/bin/true",
            ]),
            words(&[
                "exec",
                "--profile",
                "reviewer",
                "--checkout",
                "/c",
                "--scratch",
                "/s",
                "--provider-state",
                "/p",
                "--cache",
                "/k",
                "--",
                "/bin/true",
            ]),
            words(&["probe", "extra"]),
            words(&["prob"]),
            words(&[]),
        ] {
            assert!(parse(&rejected).is_err(), "{rejected:?}");
        }
        assert_eq!(parse(&words(&["probe"])), Ok(SandboxCommand::Probe));
    }
}
