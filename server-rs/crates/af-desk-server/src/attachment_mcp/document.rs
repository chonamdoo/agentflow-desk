use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::ReadError;

pub(super) const MAX_OUTPUT: usize = 2 * 1024 * 1024;
pub(super) const TIMEOUT: Duration = Duration::from_secs(5);

fn spawn_decoder() -> Result<Child, ReadError> {
    for path in [
        "/opt/homebrew/bin/pdftotext",
        "/usr/local/bin/pdftotext",
        "/usr/bin/pdftotext",
    ] {
        let pdftotext = Path::new(path);
        let Ok(meta) = pdftotext.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                continue;
            }
        }
        let mut command = Command::new(pdftotext);
        #[cfg(unix)]
        command.process_group(0);
        if let Ok(child) = command
            .env_clear()
            .current_dir("/")
            .args(["-", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            return Ok(child);
        }
    }
    Err(ReadError::Unsupported)
}

#[cfg(unix)]
fn group_rss_kib(pgid: u32) -> Option<usize> {
    let mut ps = Command::new("/bin/ps");
    #[cfg(target_os = "macos")]
    ps.args(["-g", &pgid.to_string(), "-o", "rss="]);
    #[cfg(not(target_os = "macos"))]
    ps.args(["-e", "-o", "pgid=,rss="]);
    let output = ps.env_clear().output().ok()?;
    if !output.status.success() || output.stdout.trim_ascii().is_empty() {
        return None;
    }
    let rows = std::str::from_utf8(&output.stdout).ok()?.lines();
    #[cfg(not(target_os = "macos"))]
    let rows = rows.filter_map(|row| {
        let mut fields = row.split_whitespace();
        if fields.next()?.parse::<u32>().ok()? != pgid {
            return None;
        }
        fields.next()
    });
    let mut rows = rows.peekable();
    rows.peek()?;
    rows.try_fold(0usize, |sum, rss| sum.checked_add(rss.trim().parse().ok()?))
}

fn stop_decoder(child: &mut Child) {
    #[cfg(unix)]
    crate::process_group::signal_process_group(child.id(), "KILL");
    let _ = child.kill();
    let _ = child.wait();
}

pub(super) fn extract(bytes: &[u8]) -> Result<String, ReadError> {
    let deadline = Instant::now() + TIMEOUT;
    let mut child = spawn_decoder()?;
    let mut input = child.stdin.take().ok_or(ReadError::Parse)?;
    let output = child.stdout.take().ok_or(ReadError::Parse)?;
    thread::scope(|scope| {
        let writer = scope.spawn(move || input.write_all(bytes));
        let reader = scope.spawn(move || {
            let mut buf = Vec::new();
            output.take(MAX_OUTPUT as u64 + 1).read_to_end(&mut buf)?;
            Ok::<_, std::io::Error>(buf)
        });
        #[cfg(unix)]
        let mut missed_samples = 0;
        let status = loop {
            if writer.is_finished() && reader.is_finished() {
                match child.try_wait() {
                    Ok(Some(status)) => break status,
                    Ok(None) => {}
                    Err(_) => {
                        stop_decoder(&mut child);
                        return Err(ReadError::Parse);
                    }
                }
            }
            #[cfg(unix)]
            let over_budget = match group_rss_kib(child.id()) {
                Some(kib) => {
                    missed_samples = 0;
                    kib > 384 * 1024
                }
                None => {
                    missed_samples += 1;
                    missed_samples >= 3
                }
            };
            #[cfg(not(unix))]
            let over_budget = false;
            if over_budget || Instant::now() >= deadline {
                stop_decoder(&mut child);
                return Err(ReadError::Limit);
            }
            thread::sleep(Duration::from_millis(15));
        };
        let buf = reader
            .join()
            .ok()
            .and_then(Result::ok)
            .ok_or(ReadError::Parse)?;
        if buf.len() > MAX_OUTPUT {
            return Err(ReadError::Limit);
        }
        match status.code() {
            Some(0) => {}
            #[cfg(unix)]
            None if matches!(status.signal(), Some(libc::SIGXCPU | libc::SIGKILL)) => {
                return Err(ReadError::Limit);
            }
            _ => return Err(ReadError::Parse),
        }
        writer
            .join()
            .ok()
            .and_then(Result::ok)
            .ok_or(ReadError::Parse)?;
        String::from_utf8(buf).map_err(|_| ReadError::Parse)
    })
}
