use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::ReadError;

const MAX_OUTPUT: usize = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(target_os = "macos")]
fn within_memory_limit(pid: u32) -> bool {
    Command::new("/bin/ps")
        .env_clear()
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|rss| rss.trim().parse::<usize>().ok())
        .is_some_and(|kb| kb <= 384 * 1024)
}

pub(super) fn extract(kind: &str, bytes: &[u8]) -> Result<String, ReadError> {
    let deadline = Instant::now() + TIMEOUT;
    let mut child = Command::new("/usr/bin/python3")
        .env_clear()
        .current_dir("/")
        .args(["-I", "-S", "-B", "-c", include_str!("extract.py"), kind])
        .arg(MAX_OUTPUT.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| ReadError::Unsupported)?;

    let mut input = child.stdin.take().ok_or(ReadError::Parse)?;
    let output = child.stdout.take().ok_or(ReadError::Parse)?;
    thread::scope(|scope| {
        let writer = scope.spawn(move || input.write_all(bytes));
        let reader = scope.spawn(move || {
            let mut buf = Vec::new();
            output.take(MAX_OUTPUT as u64 + 1).read_to_end(&mut buf)?;
            Ok::<_, std::io::Error>(buf)
        });
        let status = loop {
            #[cfg(target_os = "macos")]
            let within_budget = within_memory_limit(child.id());
            #[cfg(not(target_os = "macos"))]
            let within_budget = true;
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if within_budget && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(15));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ReadError::Limit);
                }
            }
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
            Some(20) => return Err(ReadError::Unsupported),
            Some(21) | None => return Err(ReadError::Limit),
            Some(23) => return Err(ReadError::Boundary),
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
