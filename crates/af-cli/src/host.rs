//! `af host …` — read-only views of the 1a host adapter verbs (design §8.2):
//!
//! - `normalize --host <h>`: stdin hook payload → one `HostEvent` line.
//! - `collect --host <h> [--exit-code N | --signal N]`: stdin = a spawned
//!   CLI's output stream → `provider.error` observations + `worker.exited`.
//! - `transcript --host <h> --transcript <path> --since <t> --until <t>`:
//!   host-session usage and API errors inside the window (`collect_usage`).
//! - `capabilities --host <h>`: the adapter declaration.
//!
//! None of them writes anything, and none is a lifecycle exemption.

use std::io::{self, Read};

use af_host::Host;
use af_host::collect::ProcessEnd;
use af_host::input::{MAX_PAYLOAD_BYTES, MAX_TRANSCRIPT_BYTES};
use af_host::usage::{TranscriptView, Window};

pub enum HostCommand {
    Normalize(Host),
    Collect(Host, ProcessEnd),
    Transcript {
        host: Host,
        path: String,
        window: Window,
    },
    Capabilities(Host),
}

/// A known host with a 1a adapter. Hosts known to the enum but without an
/// adapter (Codex, OMP, Pi) and unknown names are both usage errors.
fn adapter(name: &str) -> Option<Host> {
    Host::parse(name).filter(|host| host.has_1a_adapter())
}

fn exit_status(text: &str) -> Option<i64> {
    let code: i64 = text.parse().ok()?;
    ((0..=255).contains(&code) && code.to_string() == text).then_some(code)
}

fn signal(text: &str) -> Option<i32> {
    let number: i32 = text.parse().ok()?;
    ((1..=64).contains(&number) && number.to_string() == text).then_some(number)
}

/// The words after `host`. Exact match only.
pub fn parse(words: &[&str]) -> Option<HostCommand> {
    Some(match words {
        ["normalize", "--host", h] => HostCommand::Normalize(adapter(h)?),
        ["collect", "--host", h] => HostCommand::Collect(adapter(h)?, ProcessEnd::Unobserved),
        ["collect", "--host", h, "--exit-code", n] => {
            HostCommand::Collect(adapter(h)?, ProcessEnd::Exited(exit_status(n)?))
        }
        ["collect", "--host", h, "--signal", n] => {
            HostCommand::Collect(adapter(h)?, ProcessEnd::Signaled(signal(n)?))
        }
        [
            "transcript",
            "--host",
            h,
            "--transcript",
            path,
            "--since",
            since,
            "--until",
            until,
        ] if !path.is_empty() => HostCommand::Transcript {
            host: adapter(h)?,
            path: (*path).to_owned(),
            window: Window::parse(since, until)?,
        },
        ["capabilities", "--host", h] => HostCommand::Capabilities(adapter(h)?),
        _ => return None,
    })
}

/// Stdin, bounded (`MAX_PAYLOAD_BYTES`); the digest covers the whole input.
/// `Err(digest)` means the input was too large and was not kept.
fn stdin_bytes() -> Result<Result<Vec<u8>, String>, (String, u8)> {
    af_host::input::read_bounded(io::stdin().lock(), MAX_PAYLOAD_BYTES)
        .map_err(|e| (format!("cannot read stdin: {e}"), 1))
}

/// A host transcript, bounded. `None` = unreadable (unobserved),
/// `Some(Err(()))` = larger than `MAX_TRANSCRIPT_BYTES` (not read).
pub(crate) fn transcript_bytes(path: &str) -> Option<Result<Vec<u8>, ()>> {
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() > MAX_TRANSCRIPT_BYTES {
        return Some(Err(()));
    }
    let mut bytes = Vec::new();
    file.take(MAX_TRANSCRIPT_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_TRANSCRIPT_BYTES {
        return Some(Err(()));
    }
    Some(Ok(bytes))
}

fn json_line(value: &impl serde::Serialize) -> String {
    let mut text = serde_json::to_string(value).expect("output serialises");
    text.push('\n');
    text
}

pub(crate) fn pricing() -> Result<af_host::usage::Pricing, (String, u8)> {
    let bytes = af_install::asset_bytes("pricing.json")
        .ok_or_else(|| ("embedded pricing.json is missing".to_owned(), 1))?;
    af_host::usage::parse_pricing(bytes).map_err(|e| (format!("embedded pricing.json: {e}"), 1))
}

pub fn run(command: &HostCommand) -> Result<(String, u8), (String, u8)> {
    let text = match command {
        HostCommand::Normalize(host) => {
            let event = match stdin_bytes()? {
                Ok(raw) => af_host::event::normalize(*host, &raw),
                Err(digest) => af_host::event::oversized(*host, digest),
            };
            json_line(&event.expect("1a adapter"))
        }
        HostCommand::Collect(host, end) => {
            let collected = match stdin_bytes()? {
                Ok(stream) => af_host::collect::collect(*host, &stream, *end),
                Err(_) => af_host::collect::oversized(*end),
            };
            json_line(&collected)
        }
        HostCommand::Transcript { host, path, window } => {
            let pricing = pricing()?;
            // The transcript is host-owned: read only, never copied. Any
            // read failure is "unobserved", not an error and never zero.
            let view = if *host == Host::Claude {
                match transcript_bytes(path) {
                    Some(Ok(bytes)) => {
                        af_host::usage::collect_usage(*host, &bytes, *window, &pricing)
                    }
                    Some(Err(())) => TranscriptView::oversized(),
                    None => TranscriptView::unobserved(),
                }
            } else {
                // No usage source: the transcript is not even opened.
                TranscriptView::unobserved()
            };
            json_line(&view)
        }
        HostCommand::Capabilities(host) => {
            json_line(&af_host::caps::capabilities(*host).expect("1a adapter"))
        }
    };
    Ok((text, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_pricing_parses_strictly() {
        assert!(pricing().is_ok());
    }

    #[test]
    fn numbers_are_canonical_decimal() {
        assert_eq!(exit_status("0"), Some(0));
        assert_eq!(exit_status("255"), Some(255));
        for bad in ["", "-1", "256", "+1", "01", "1.0", "x"] {
            assert_eq!(exit_status(bad), None, "{bad:?}");
        }
        assert_eq!(signal("9"), Some(9));
        for bad in ["0", "65", "09", "-9"] {
            assert_eq!(signal(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn only_1a_adapters_parse() {
        assert!(parse(&["normalize", "--host", "claude"]).is_some());
        assert!(parse(&["normalize", "--host", "generic"]).is_some());
        for host in ["codex", "omp", "pi", "unknown", "", "Claude"] {
            assert!(parse(&["normalize", "--host", host]).is_none(), "{host:?}");
        }
        assert!(
            parse(&[
                "transcript",
                "--host",
                "claude",
                "--transcript",
                "/t",
                "--since",
                "2026-10-27T10:00:00Z",
                "--until",
                "2026-10-27T09:00:00Z"
            ])
            .is_none()
        );
    }
}
