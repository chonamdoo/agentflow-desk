use std::env;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const JOURNEY_RUNNER_BIN_ENV: &str = "AFDESK_JOURNEY_RUNNER_BIN";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunnerInvocation {
    Binary(PathBuf),
    CargoManifest(PathBuf),
}

pub fn resolve_runner_invocation(
    env_ov: Option<&str>,
    exe: Option<&Path>,
    cwd: Option<&Path>,
) -> Result<RunnerInvocation, String> {
    if let Some(raw) = env_ov.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        let err = format!("{JOURNEY_RUNNER_BIN_ENV} missing binary: {raw}");
        return p
            .is_file()
            .then_some(RunnerInvocation::Binary(p))
            .ok_or(err);
    }
    let bin = format!("af-journey-runner{}", env::consts::EXE_SUFFIX);
    if let Some(sib) = exe.and_then(Path::parent).map(|d| d.join(&bin))
        && sib.is_file()
    {
        return Ok(RunnerInvocation::Binary(sib));
    }
    let mut cur = cwd.map(Path::to_path_buf);
    while let Some(mut dir) = cur {
        for rel in ["server-rs/Cargo.toml", "Cargo.toml"] {
            let m = dir.join(rel);
            let ok = rel == "server-rs/Cargo.toml"
                || dir.join("crates/af-journey-runner/Cargo.toml").is_file();
            if ok && m.is_file() {
                return Ok(RunnerInvocation::CargoManifest(m));
            }
        }
        cur = dir.pop().then_some(dir);
    }
    Err("af-journey-runner not found; set AFDESK_JOURNEY_RUNNER_BIN".into())
}

pub fn build_runner_command(inv: RunnerInvocation, args: &[String]) -> Command {
    let mut cmd = match inv {
        RunnerInvocation::Binary(bin) => Command::new(bin),
        RunnerInvocation::CargoManifest(manifest) => {
            let mut c = Command::new(env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
            c.args("run --locked --quiet --manifest-path".split_ascii_whitespace())
                .arg(manifest)
                .args("-p af-journey-runner --bin af-journey-runner --".split_ascii_whitespace());
            c
        }
    };
    cmd.args(args);
    cmd
}

pub fn run_cli(args: &[String], stderr: &mut dyn Write) -> i32 {
    let env_bin = env::var(JOURNEY_RUNNER_BIN_ENV).ok();
    let (exe, cwd) = (env::current_exe().ok(), env::current_dir().ok());
    let inv = match resolve_runner_invocation(env_bin.as_deref(), exe.as_deref(), cwd.as_deref()) {
        Ok(v) => v,
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: {err}");
            return 2;
        }
    };
    let mut cmd = build_runner_command(inv, args);
    match cmd.status() {
        Ok(st) => st.code().unwrap_or(1),
        Err(err) => {
            let _ = writeln!(stderr, "ERROR: launch af-journey-runner: {err}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn resolve_fails_closed_on_missing_override_and_prefers_sibling() {
        let dir = env::temp_dir().join(format!("af-tools-j-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("server-rs")).expect("mkdir");
        let missing = dir.join("nope").display().to_string();
        assert!(resolve_runner_invocation(Some(&missing), None, Some(&dir)).is_err());
        let m = dir.join("server-rs/Cargo.toml");
        fs::write(&m, "[workspace]\n").expect("manifest");
        let got_m = resolve_runner_invocation(None, None, Some(&dir)).expect("m");
        assert_eq!(got_m, RunnerInvocation::CargoManifest(m));
        let sib = dir.join(format!("af-journey-runner{}", env::consts::EXE_SUFFIX));
        fs::write(&sib, "stub").expect("stub");
        let got_s = resolve_runner_invocation(None, Some(&dir.join("af-desk-tools")), Some(&dir));
        assert_eq!(got_s.expect("s"), RunnerInvocation::Binary(sib));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn run_cli_forwards_state_model_and_build_replay_args_unchanged() {
        use std::os::unix::fs::PermissionsExt;

        let dir = env::temp_dir().join(format!("af-tools-j-fwd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let log_path = dir.join("argv.log");
        let stub = dir.join("fake-runner");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexit 0\n",
            log_path.display()
        );
        fs::write(&stub, script).expect("write stub");
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).expect("chmod");

        let inv = resolve_runner_invocation(Some(&stub.display().to_string()), None, Some(&dir))
            .expect("resolve");
        assert_eq!(inv, RunnerInvocation::Binary(stub.clone()));

        let forwarded: Vec<String> = [
            "state-model",
            "--seed",
            "0x855",
            "--surface",
            "android",
            "--provider",
            "agy",
            "--class-b-off",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let status = build_runner_command(inv, &forwarded)
            .status()
            .expect("spawn stub");
        assert!(status.success());
        let recorded = fs::read_to_string(&log_path).expect("read log");
        let lines: Vec<String> = recorded.lines().map(str::to_owned).collect();
        assert_eq!(lines, forwarded);
        let _ = fs::remove_dir_all(&dir);
    }
}
