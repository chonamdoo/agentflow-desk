use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::ReadError;

const MAX_OUTPUT: usize = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(target_os = "macos")]
const PYTHON: &[&str] = &[
    "/opt/homebrew/bin/python3",
    "/usr/local/bin/python3",
    "/Library/Developer/CommandLineTools/usr/bin/python3",
    "/Applications/Xcode.app/Contents/Developer/usr/bin/python3",
];
#[cfg(not(target_os = "macos"))]
const PYTHON: &[&str] = &["/usr/bin/python3", "/usr/local/bin/python3"];

fn spawn_decoder(kind: &str) -> Result<Child, ReadError> {
    for path in PYTHON {
        let Ok(python) = Path::new(path).canonicalize() else {
            continue;
        };
        if !python.is_file() {
            continue;
        }
        #[cfg(target_os = "macos")]
        if python == Path::new("/usr/bin/python3") {
            continue;
        }
        let mut command = Command::new(python);
        #[cfg(unix)]
        command.process_group(0);
        if let Ok(child) = command
            .env_clear()
            .current_dir("/")
            .args(["-I", "-S", "-B", "-c", include_str!("extract.py"), kind])
            .arg(MAX_OUTPUT.to_string())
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

#[cfg(target_os = "macos")]
fn group_rss_kib(pgid: u32) -> Option<usize> {
    let output = Command::new("/bin/ps")
        .env_clear()
        .args(["-g", &pgid.to_string(), "-o", "rss="])
        .output()
        .ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }
    std::str::from_utf8(&output.stdout)
        .ok()?
        .split_whitespace()
        .try_fold(0usize, |sum, rss| sum.checked_add(rss.parse().ok()?))
}

fn stop_decoder(child: &mut Child) {
    #[cfg(unix)]
    crate::process_group::signal_process_group(child.id(), "KILL");
    let _ = child.kill();
    let _ = child.wait();
}

pub(super) fn extract(kind: &str, bytes: &[u8]) -> Result<String, ReadError> {
    let deadline = Instant::now() + TIMEOUT;
    let mut child = spawn_decoder(kind)?;
    let mut input = child.stdin.take().ok_or(ReadError::Parse)?;
    let output = child.stdout.take().ok_or(ReadError::Parse)?;
    thread::scope(|scope| {
        let writer = scope.spawn(move || input.write_all(bytes));
        let reader = scope.spawn(move || {
            let mut buf = Vec::new();
            output.take(MAX_OUTPUT as u64 + 1).read_to_end(&mut buf)?;
            Ok::<_, std::io::Error>(buf)
        });
        #[cfg(target_os = "macos")]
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
            #[cfg(target_os = "macos")]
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
            #[cfg(not(target_os = "macos"))]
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
            Some(20) => return Err(ReadError::Unsupported),
            Some(21) => return Err(ReadError::Limit),
            #[cfg(unix)]
            None if matches!(status.signal(), Some(libc::SIGXCPU | libc::SIGKILL)) => {
                return Err(ReadError::Limit);
            }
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
