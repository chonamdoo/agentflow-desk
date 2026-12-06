use std::env;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::config::{BridgeError, err, map_err, miss};

const BASE_ENV: &[&str] = &[
    "PATH", "HOME", "TMPDIR", "LANG", "LC_ALL", "LC_CTYPE", "USER", "LOGNAME",
];
const HERDR_ENV: &[&str] = &[
    "HERDR_SOCKET_PATH",
    "HERDR_CONFIG_PATH",
    "HERDR_SESSION",
    "HERDR_WORKSPACE_ID",
    "HERDR_TAB_ID",
    "HERDR_PANE_ID",
    "HERDR_ENV",
];
const GH_ENV: &[&str] = &["GH_CONFIG_DIR", "GH_HOST"];
const GIT_FIXED: &[(&str, &str)] = &[
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
];
const GH_FIXED: &[(&str, &str)] = &[
    ("GH_PROMPT_DISABLED", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
];

#[derive(Clone, Copy)]
pub enum ToolEnvProfile {
    Git,
    Herdr,
    Gh,
}

pub struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
}

pub fn run_cmd_ok(
    prog: &str,
    args: &[&str],
    profile: ToolEnvProfile,
    cwd: Option<&Path>,
    to: Duration,
    max_b: usize,
    fail_code: &'static str,
) -> Result<CommandOutput, BridgeError> {
    let mut cmd = Command::new(prog);
    cmd.args(args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (extra, fixed): (&[&str], &[(&str, &str)]) = match profile {
        ToolEnvProfile::Git => (&[], GIT_FIXED),
        ToolEnvProfile::Herdr => (HERDR_ENV, &[]),
        ToolEnvProfile::Gh => (GH_ENV, GH_FIXED),
    };
    for k in BASE_ENV.iter().chain(extra) {
        if let Some(v) = env::var_os(k) {
            cmd.env(k, v);
        }
    }
    for (k, v) in fixed {
        cmd.env(k, v);
    }
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    let mut child = map_err(cmd.spawn(), "command_spawn_failed")?;
    let out_p = miss(child.stdout.take(), "command_io_error", "No stdout")?;
    let err_p = miss(child.stderr.take(), "command_io_error", "No stderr")?;
    let (deadline, cap) = (Instant::now() + to, max_b.saturating_add(1024));

    let (status, out_res, err_res) = thread::scope(|s| {
        let oh = s.spawn(move || read_bounded(out_p, cap));
        let eh = s.spawn(move || read_bounded(err_p, cap));
        let st = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) if Instant::now() >= deadline => {
                    let _ = (child.kill(), child.wait());
                    break err("command_timeout", format!("{prog} timed out"));
                }
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                Err(e) => {
                    let _ = (child.kill(), child.wait());
                    break err("command_wait_failed", format!("{prog}: {e}"));
                }
            }
        };
        let j = |h: thread::ScopedJoinHandle<'_, Result<(Vec<u8>, bool), BridgeError>>| {
            h.join()
                .unwrap_or_else(|_| err("command_io_error", "IO panic"))
        };
        (st, j(oh), j(eh))
    });

    let st = status?;
    let ((out_raw, out_over), (err_raw, _)) = (out_res?, err_res?);
    let out = CommandOutput {
        success: st.success(),
        stdout: String::from_utf8_lossy(&out_raw[..out_raw.len().min(max_b)]).into_owned(),
        stderr: String::from_utf8_lossy(&err_raw[..err_raw.len().min(max_b)]).into_owned(),
        stdout_truncated: out_over || out_raw.len() > max_b,
    };
    if out.success {
        Ok(out)
    } else {
        err(fail_code, out.stderr.trim())
    }
}

fn read_bounded<R: Read>(mut r: R, limit: usize) -> Result<(Vec<u8>, bool), BridgeError> {
    let (mut col, mut over, mut buf) = (Vec::new(), false, [0u8; 8192]);
    loop {
        let n = map_err(r.read(&mut buf), "command_io_error")?;
        if n == 0 {
            break;
        }
        if col.len() < limit {
            let take = (limit - col.len()).min(n);
            col.extend_from_slice(&buf[..take]);
            over |= take < n;
        } else {
            over = true;
        }
    }
    Ok((col, over))
}
