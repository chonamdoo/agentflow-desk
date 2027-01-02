use std::io;
use std::pin::Pin;
use std::process::Stdio;
use std::task::{Context, Poll};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader, ReadBuf};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

use super::outcomes::MAX_DISCOVERY_STDERR_BYTES;
use super::{DiscoveryBatch, DiscoveryFailure, MAX_DISCOVERY_LINES};
use crate::cli_turn_types::pgid_reap_grace_duration;
use crate::process_group::{ProcessGroupGuard, reap_child_process_group};

const MAX_DISCOVERY_LINE_BYTES: usize = 1024 * 1024;
const MAX_DISCOVERY_STDOUT_BYTES: usize = 2 * 1024 * 1024;

struct DiscoveryProcess {
    child: Child,
    group: Option<u32>,
    guard: ProcessGroupGuard,
}

impl DiscoveryProcess {
    fn spawn(cmd: &mut Command) -> Result<Self, DiscoveryFailure> {
        #[cfg(unix)]
        cmd.process_group(0);
        let child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| match err.kind() {
                io::ErrorKind::NotFound => DiscoveryFailure::CliMissing,
                _ => DiscoveryFailure::Unavailable,
            })?;
        let group = child.id();
        Ok(Self {
            child,
            group,
            guard: ProcessGroupGuard::new(group, pgid_reap_grace_duration()),
        })
    }

    async fn finish(&mut self) {
        let grace = pgid_reap_grace_duration();
        let _ = self.child.start_kill();
        let _ = tokio::join!(
            reap_child_process_group(self.group, grace),
            timeout(grace + Duration::from_secs(1), self.child.wait())
        );
        self.guard.disarm();
    }
}

async fn read_capped_and_drain<R: AsyncRead + Unpin>(
    mut reader: R,
    limit: usize,
) -> (Vec<u8>, bool) {
    let mut bytes = Vec::new();
    let mut truncated = false;
    let mut scratch = [0u8; 8192];
    loop {
        match reader.read(&mut scratch).await {
            Ok(0) => return (bytes, truncated),
            Err(_) => return (bytes, true),
            Ok(n) => {
                let take = n.min(limit - bytes.len());
                bytes.extend_from_slice(&scratch[..take]);
                truncated |= take < n;
            }
        }
    }
}

pub(crate) async fn run_discovery_cli(
    cmd: &mut Command,
    budget: Duration,
) -> Result<String, DiscoveryFailure> {
    run_discovery_cli_with_auth_check(cmd, budget, |_| false).await
}

pub(crate) async fn run_discovery_cli_with_auth_check(
    cmd: &mut Command,
    budget: Duration,
    logged_out: impl FnOnce(&str) -> bool,
) -> Result<String, DiscoveryFailure> {
    if budget.is_zero() {
        return Err(DiscoveryFailure::Timeout);
    }
    let mut process = DiscoveryProcess::spawn(cmd.stdin(Stdio::null()))?;
    let stdout = process
        .child
        .stdout
        .take()
        .ok_or(DiscoveryFailure::Unavailable)?;
    let stderr = process
        .child
        .stderr
        .take()
        .ok_or(DiscoveryFailure::Unavailable)?;
    let result = timeout(budget, async {
        tokio::join!(
            process.child.wait(),
            read_capped_and_drain(stdout, MAX_DISCOVERY_STDOUT_BYTES),
            read_capped_and_drain(stderr, MAX_DISCOVERY_STDERR_BYTES)
        )
    })
    .await;
    process.finish().await;
    let (status, (output, truncated), (errors, _)) =
        result.map_err(|_| DiscoveryFailure::Timeout)?;
    let stdout = String::from_utf8_lossy(&output);
    let stderr = String::from_utf8_lossy(&errors);
    if truncated || !status.is_ok_and(|s| s.success()) {
        if !truncated && logged_out(&stdout) {
            return Err(DiscoveryFailure::AuthRequired);
        }
        return Err(DiscoveryFailure::classify(format!("{stderr}\n{stdout}")));
    }
    Ok(stdout.into_owned())
}

pub(crate) struct DiscoveryStdout {
    pipe: ChildStdout,
    prefix: Vec<u8>,
    lines_left: usize,
}

impl AsyncRead for DiscoveryStdout {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let start = buf.filled().len();
        let result = Pin::new(&mut self.pipe).poll_read(cx, buf);
        let bytes = &buf.filled()[start..];
        let take = bytes
            .len()
            .min(MAX_DISCOVERY_STDOUT_BYTES - self.prefix.len());
        self.prefix.extend_from_slice(&bytes[..take]);
        result
    }
}

pub(crate) type DiscoveryReader = BufReader<DiscoveryStdout>;

pub(crate) async fn run_discovery_rpc(
    cmd: &mut Command,
    budget: Duration,
    probe: impl AsyncFnOnce(ChildStdin, &mut DiscoveryReader) -> Result<DiscoveryBatch, String>,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    let mut process = DiscoveryProcess::spawn(cmd.stdin(Stdio::piped()))?;
    let stdin = process
        .child
        .stdin
        .take()
        .ok_or(DiscoveryFailure::Unavailable)?;
    let stdout = process
        .child
        .stdout
        .take()
        .ok_or(DiscoveryFailure::Unavailable)?;
    let stderr = process
        .child
        .stderr
        .take()
        .ok_or(DiscoveryFailure::Unavailable)?;
    let mut reader = BufReader::new(DiscoveryStdout {
        pipe: stdout,
        prefix: Vec::new(),
        lines_left: MAX_DISCOVERY_LINES,
    });
    let (result, diagnostics) = {
        let operation = async {
            let result = timeout(budget, probe(stdin, &mut reader)).await;
            if matches!(result, Ok(Err(_))) {
                let _ = timeout(
                    Duration::from_millis(250),
                    tokio::io::copy(&mut reader, &mut tokio::io::sink()),
                )
                .await;
            }
            process.finish().await;
            result
        };
        let errors = read_capped_and_drain(stderr, MAX_DISCOVERY_STDERR_BYTES);
        tokio::pin!(errors, operation);
        tokio::select! {
            result = &mut operation => (result, timeout(Duration::from_millis(250), &mut errors).await.ok()),
            bytes = &mut errors => (operation.await, Some(bytes)),
        }
    };
    let reason = match result {
        Ok(Ok(batch)) => return Ok(batch),
        Ok(Err(reason)) => reason,
        Err(_) => "timed out".to_owned(),
    };
    let (bytes, _) = diagnostics.unwrap_or_default();
    let stderr = String::from_utf8_lossy(&bytes);
    let prefix = &reader.get_ref().prefix;
    let stdout = prefix
        .split_inclusive(|b| *b == b'\n')
        .filter(|line| prefix.len() < MAX_DISCOVERY_STDOUT_BYTES || line.ends_with(b"\n"))
        .filter(|line| serde_json::from_slice::<serde::de::IgnoredAny>(line).is_err())
        .map(String::from_utf8_lossy)
        .collect::<String>();
    Err(DiscoveryFailure::classify(format!(
        "{reason}\n{stderr}\n{stdout}"
    )))
}

pub(crate) async fn read_discovery_json_line_matching(
    reader: &mut DiscoveryReader,
    mut predicate: impl FnMut(&Value) -> bool,
) -> Result<Value, String> {
    let mut bytes = Vec::new();
    while reader.get_ref().lines_left > 0 {
        reader.get_mut().lines_left -= 1;
        bytes.clear();
        let n = reader
            .take(MAX_DISCOVERY_LINE_BYTES as u64 + 1)
            .read_until(b'\n', &mut bytes)
            .await
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("Unexpected EOF before discovery response".to_owned());
        }
        if bytes.last() == Some(&b'\n') {
            bytes.pop();
        }
        if bytes.len() > MAX_DISCOVERY_LINE_BYTES {
            return Err("Discovery output line exceeded limit".to_owned());
        }
        if let Ok(value) = serde_json::from_slice(&bytes)
            && predicate(&value)
        {
            return Ok(value);
        }
    }
    Err("Exceeded maximum discovery output lines".to_owned())
}
