use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::config::BridgeError;

#[derive(Debug, Clone)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
}

pub fn run_command_bounded(
    program: &str,
    args: &[&str],
    env: &[(&str, &str)],
    cwd: Option<&Path>,
    timeout: Duration,
    max_capture_bytes: usize,
) -> Result<CommandOutput, BridgeError> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| BridgeError::new("command_spawn_failed", format!("{program}: {e}")))?;
    let out_pipe = child
        .stdout
        .take()
        .ok_or_else(|| BridgeError::new("command_io_error", "No stdout"))?;
    let err_pipe = child
        .stderr
        .take()
        .ok_or_else(|| BridgeError::new("command_io_error", "No stderr"))?;
    let deadline = Instant::now() + timeout;
    let cap = max_capture_bytes.saturating_add(1024);

    let (status, out_res, err_res) = thread::scope(|s| {
        let oh = s.spawn(move || read_bounded(out_pipe, cap));
        let eh = s.spawn(move || read_bounded(err_pipe, cap));
        let st = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break BridgeError::err("command_timeout", format!("{program} timed out"));
                }
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break BridgeError::err("command_wait_failed", format!("{program}: {e}"));
                }
            }
        };
        (
            st,
            oh.join()
                .unwrap_or_else(|_| BridgeError::err("command_io_error", "Stdout panic")),
            eh.join()
                .unwrap_or_else(|_| BridgeError::err("command_io_error", "Stderr panic")),
        )
    });

    let st = status?;
    let (out_raw, out_over) = out_res?;
    let (err_raw, _) = err_res?;
    let stdout_truncated = out_over || out_raw.len() > max_capture_bytes;
    let stdout =
        String::from_utf8_lossy(&out_raw[..out_raw.len().min(max_capture_bytes)]).into_owned();
    let stderr =
        String::from_utf8_lossy(&err_raw[..err_raw.len().min(max_capture_bytes)]).into_owned();
    Ok(CommandOutput {
        success: st.success(),
        stdout,
        stderr,
        stdout_truncated,
    })
}

fn read_bounded<R: Read>(mut reader: R, limit: usize) -> Result<(Vec<u8>, bool), BridgeError> {
    let mut collected = Vec::new();
    let mut overflow = false;
    let mut buf = [0u8; 8192];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| BridgeError::new("command_io_error", format!("{e}")))?;
        if n == 0 {
            break;
        }
        if collected.len() < limit {
            let take = (limit - collected.len()).min(n);
            collected.extend_from_slice(&buf[..take]);
            overflow |= take < n;
        } else {
            overflow = true;
        }
    }
    Ok((collected, overflow))
}
