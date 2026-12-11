use super::Result;
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;
use std::fs::File;
use std::io::{Read, Seek};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use tokio::time::sleep;

pub(super) struct OwnedChild(Child);

impl OwnedChild {
    pub fn start(cmd: &mut Command) -> Result<Self> {
        Ok(Self(
            cmd.stdin(Stdio::null())
                .process_group(0)
                .spawn()
                .map_err(|e| {
                    format!(
                        "could not start {}: {e}",
                        cmd.get_program().to_string_lossy()
                    )
                })?,
        ))
    }
    pub fn status(&mut self) -> Result<Option<ExitStatus>> {
        Ok(self.0.try_wait()?)
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_some() {
            return;
        }
        let group = Pid::from_raw(self.0.id() as i32);
        let _ = killpg(group, Signal::SIGTERM);
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if self.0.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = killpg(group, Signal::SIGKILL);
        let _ = self.0.wait();
    }
}

pub(super) struct Output {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

pub(super) fn redact(line: &str) -> &str {
    if ["agentflow://pair", "code=", "afdesk_pair_uri"]
        .iter()
        .any(|s| line.contains(s))
    {
        "<REDACTED>"
    } else {
        line
    }
}

fn collect(mut file: File) -> Result<String> {
    file.rewind()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub(super) async fn output(cmd: &mut Command) -> Result<Output> {
    let out = tempfile::tempfile()?;
    let err = tempfile::tempfile()?;
    let mut child = OwnedChild::start(cmd.stdout(out.try_clone()?).stderr(err.try_clone()?))?;
    let status = loop {
        if let Some(status) = child.status()? {
            break status;
        }
        sleep(Duration::from_millis(50)).await;
    };
    Ok(Output {
        status,
        stdout: collect(out)?,
        stderr: collect(err)?,
    })
}

pub(super) async fn checked(cmd: &mut Command) -> Result<String> {
    let result = output(cmd).await?;
    if !result.status.success() {
        let args: Vec<_> = cmd
            .get_args()
            .map(|arg| redact(arg.to_str().unwrap_or("?")))
            .collect();
        let tail = |s: &str| {
            let lines: Vec<_> = s.lines().map(redact).collect();
            lines[lines.len().saturating_sub(12)..].join("\n")
        };
        return Err(format!(
            "{} {args:?} failed ({}):\n{}\n{}",
            cmd.get_program().to_string_lossy(),
            result.status,
            tail(&result.stdout),
            tail(&result.stderr)
        )
        .into());
    }
    Ok(result.stdout)
}
