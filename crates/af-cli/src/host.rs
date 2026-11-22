//! `af host …` — read-only views of the host adapter verbs (design §8.2):
//!
//! - `normalize --host <h>`: stdin hook payload → one `HostEvent` line.
//! - `collect --host <h> [--exit-code N | --signal N]`: stdin = a spawned
//!   CLI's output stream → `provider.error` observations + `worker.exited`.
//! - `transcript --host <h> --transcript <path> --since <t> --until <t>`:
//!   host-session usage and API errors inside the window (`collect_usage`).
//! - `capabilities --host <h>`: the adapter declaration.
//!
//! None of them writes anything, and none is a lifecycle exemption.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use af_host::Host;
use af_host::collect::ProcessEnd;
use af_host::input::{MAX_PAYLOAD_BYTES, MAX_TRANSCRIPT_BYTES};
use af_host::usage::{TranscriptView, Window};
use serde_json::json;

use crate::control;

pub enum HostCommand {
    Normalize(Host),
    Collect(Host, ProcessEnd),
    Transcript {
        host: Host,
        path: String,
        window: Window,
    },
    Capabilities(Host),
    Id,
    Claim {
        origin: String,
        host: Option<String>,
    },
}

/// A known host with an adapter (all five since 1b PR 6); unknown names are
/// usage errors.
fn adapter(name: &str) -> Option<Host> {
    Host::parse(name).filter(|host| host.has_adapter())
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
        ["id"] => HostCommand::Id,
        ["claim", "--origin", o] => HostCommand::Claim {
            origin: (*o).to_owned(),
            host: None,
        },
        ["claim", "--origin", o, "--host", h] | ["claim", "--host", h, "--origin", o] => {
            HostCommand::Claim {
                origin: (*o).to_owned(),
                host: Some((*h).to_owned()),
            }
        }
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

pub fn resolve_host_id() -> Result<String, (String, u8)> {
    let env = af_install::state_root::Env::from_process();
    let sr =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    host_id_in(&sr).map_err(|e| (format!("cannot resolve or initialize host-id: {e}"), 1))
}

fn host_id_in(state_root: &Path) -> io::Result<String> {
    let path = state_root.join("host-id");
    let read_id = || {
        let id = fs::read_to_string(&path)?;
        control::canonicalize_uuid(id.trim())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid host-id"))
    };
    match read_id() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        result => return result,
    }

    fs::create_dir_all(state_root)?;
    let new_id = crate::start::uuidv7()?;
    let tmp_path = state_root.join(format!(".host-id.{}.{new_id}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp_path)?;
    let published = (|| {
        writeln!(file, "{new_id}")?;
        file.sync_all()?;
        fs::hard_link(&tmp_path, &path)
    })();
    let _ = fs::remove_file(&tmp_path);
    match published {
        Ok(()) => {
            File::open(state_root)?.sync_all()?;
            Ok(new_id)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => read_id(),
        Err(e) => Err(e),
    }
}

pub fn run(command: &HostCommand) -> Result<(String, u8), (String, u8)> {
    let text = match command {
        HostCommand::Normalize(host) => {
            let event = match stdin_bytes()? {
                Ok(raw) => af_host::event::normalize(*host, &raw),
                Err(digest) => af_host::event::oversized(*host, digest),
            };
            json_line(&event.expect("an adapter"))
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
            let view = if matches!(host, Host::Claude | Host::Codex) {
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
            json_line(&af_host::caps::capabilities(*host).expect("an adapter"))
        }
        HostCommand::Id => {
            let id = resolve_host_id()?;
            return Ok((format!("{id}\n"), 0));
        }
        HostCommand::Claim { origin, host } => {
            if af_core::secret::secret_shaped(origin).is_some() {
                return Err(("origin is secret-shaped".to_owned(), 2));
            }
            if !crate::control::valid_origin(origin) {
                return Err((
                    format!("invalid origin {origin:?}: must match ^[a-z]+:[A-Za-z0-9_-]{{1,64}}$"),
                    2,
                ));
            }
            if let Some(host) = host {
                if host.is_empty() {
                    return Err(("host must not be empty".to_owned(), 2));
                }
                if af_core::secret::secret_shaped(host).is_some() {
                    return Err(("host string is secret-shaped".to_owned(), 2));
                }
            }
            let cwd =
                std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))?;
            let common = af_git::common_dir(&cwd).map_err(|e| (format!("{e}"), 2))?;
            let leader = af_install::target::leader_of(&common).unwrap_or_else(|| common.clone());
            let layout = af_install::kitjson::Layout::new(&leader, &common);
            match af_install::kitjson::read(&layout) {
                af_install::kitjson::Installed::Present(rec) => {
                    if !rec.has_capability("afdesk/2") {
                        return Err((
                            "kit_too_old: kit lacks required capability afdesk/2".to_string(),
                            78,
                        ));
                    }
                }
                af_install::kitjson::Installed::Missing => {
                    return Err((
                        "kit_missing: repository kit is not installed".to_string(),
                        78,
                    ));
                }
                af_install::kitjson::Installed::Damaged(why) => {
                    return Err((format!("kit_damaged: repository kit is damaged: {why}"), 78));
                }
            }

            let target_host = match host {
                Some(host) => host.clone(),
                None => resolve_host_id()?,
            };
            let lock_path = control::control_lock_path(&common);
            let lock = control::TimedLock::acquire(
                &lock_path,
                "host-claim",
                std::time::Duration::from_secs(control::DEFAULT_LOCK_SECS),
                control::HolderKillPolicy::AfterOwnerAge,
            )
            .map_err(|e| (format!("cannot acquire control.lock: {e}"), 3))?;

            let principal = crate::principal::derive();
            control::append_under_lock(
                &common,
                &lock,
                "host.claimed",
                json!({
                    "origin": origin,
                    "host": target_host,
                    "by": principal.kind(),
                }),
            )
            .map_err(|e| (format!("append host.claimed: {e}"), 1))?;
            drop(lock);

            let receipt = json!({
                "schema": 1,
                "verb": "host.claim",
                "origin": origin,
                "host": target_host,
                "exit": 0,
            });
            return Ok((crate::line(&receipt), 0));
        }
    };
    Ok((text, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_host_id_creation_publishes_one_id() {
        let state_root = std::env::temp_dir().join(format!(
            "af-host-id-{}-{}",
            std::process::id(),
            crate::start::uuidv7().unwrap()
        ));
        fs::create_dir(&state_root).unwrap();
        let barrier = std::sync::Barrier::new(8);
        let ids = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        host_id_in(&state_root).unwrap()
                    })
                })
                .collect();
            threads
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .collect::<Vec<_>>()
        });
        let persisted = host_id_in(&state_root).unwrap();
        assert!(ids.iter().all(|id| *id == persisted));
        fs::remove_file(state_root.join("host-id")).unwrap();
        fs::remove_dir(state_root).unwrap();
    }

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
    fn only_known_hosts_parse() {
        for host in ["claude", "codex", "omp", "pi", "generic"] {
            assert!(parse(&["normalize", "--host", host]).is_some(), "{host}");
        }
        for host in ["unknown", "", "Claude"] {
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
