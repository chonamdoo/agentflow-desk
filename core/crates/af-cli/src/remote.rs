use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rustix::fs::{FlockOperation, Mode, OFlags, flock, fsync, open};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::principal::{self, Principal, ScopeClass};

pub(crate) const USAGE: &str = "usage: af remote add <alias> --ssh <user@host> [--af <abs-path>] \
| af remote list | af remote remove <alias> | af --remote <alias> <verb> [args...]";

pub(crate) const ALLOWED_VERBS: [&str; 15] = [
    "status",
    "doctor",
    "replay",
    "state-root",
    "start",
    "abort",
    "pause",
    "resume",
    "hold",
    "reconcile",
    "publish",
    "merge",
    "project",
    "host",
    "gc",
];

const UNREACHABLE_EXIT_CODE: u8 = 75;
const UNREACHABLE_STDERR: &str = "{\"error\":\"remote_unreachable\",\"accepted\":\"unknown\"}\n";
const CONFIG_SCHEMA: u64 = 1;
const CONFIG_LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_REMOTE_AF: &str = "af";
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoteEntry {
    ssh: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    af: Option<String>,
}

impl RemoteEntry {
    fn resolved_af(&self) -> &str {
        self.af.as_deref().unwrap_or(DEFAULT_REMOTE_AF)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemotesFile {
    schema: u64,
    remotes: BTreeMap<String, RemoteEntry>,
}

impl Default for RemotesFile {
    fn default() -> Self {
        Self {
            schema: CONFIG_SCHEMA,
            remotes: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MgmtCommand {
    Help,
    Add {
        alias: String,
        ssh: String,
        af: Option<String>,
    },
    List,
    Remove {
        alias: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemoteExit {
    Passthrough(u8),
    Unreachable,
}

pub(crate) fn try_dispatch(raw_args: &[OsString]) -> Option<ExitCode> {
    let first = raw_args.get(1)?.to_str()?;
    if first == "--remote" || first.starts_with("--remote=") {
        return Some(run_remote_exec(&raw_args[1..]));
    }
    if first == "remote" {
        return Some(run_remote_mgmt(&raw_args[2..]));
    }
    None
}

fn run_remote_mgmt(raw_args: &[OsString]) -> ExitCode {
    let args = match decode_utf8_args(raw_args) {
        Ok(args) => args,
        Err(msg) => return crate::write_all("", &format!("af: {msg}\n"), 2),
    };
    let cmd = match parse_mgmt(&args) {
        Ok(cmd) => cmd,
        Err(msg) => return crate::write_all("", &format!("af: {msg}\n{USAGE}\n"), 2),
    };
    let outcome = match cmd {
        MgmtCommand::Help => Ok((format!("{USAGE}\n"), 0)),
        MgmtCommand::Add { alias, ssh, af } => exec_add(&alias, &ssh, af.as_deref()),
        MgmtCommand::List => exec_list(),
        MgmtCommand::Remove { alias } => exec_remove(&alias),
    };
    match outcome {
        Ok((out, code)) => crate::write_all(&out, "", code),
        Err((err, code)) => crate::write_all("", &format!("af: {err}\n"), code),
    }
}

fn run_remote_exec(raw_args: &[OsString]) -> ExitCode {
    let args = match decode_utf8_args(raw_args) {
        Ok(args) => args,
        Err(msg) => return crate::write_all("", &format!("af: {msg}\n"), 2),
    };
    let (alias, remote_argv) = match parse_remote_exec(&args) {
        Ok(parsed) => parsed,
        Err(msg) => return crate::write_all("", &format!("af: {msg}\n{USAGE}\n"), 2),
    };

    let use_pty = match evaluate_local_principal() {
        Ok(use_pty) => use_pty,
        Err((msg, code)) => return crate::write_all("", &format!("af: {msg}\n"), code),
    };

    if let Err((msg, code)) = check_allowed_verb(remote_argv) {
        return crate::write_all("", &format!("af: {msg}\n"), code);
    }

    let entry = match lookup_remote_entry(alias) {
        Ok(entry) => entry,
        Err((msg, code)) => return crate::write_all("", &format!("af: {msg}\n"), code),
    };

    let quote = !crate::seams::disabled("remote_quoting");
    let remote_cmd = match build_remote_command(entry.resolved_af(), remote_argv, quote) {
        Ok(cmd) => cmd,
        Err(msg) => return crate::write_all("", &format!("af: {msg}\n"), 2),
    };

    spawn_ssh(&entry.ssh, &remote_cmd, use_pty)
}

fn decode_utf8_args(raw_args: &[OsString]) -> Result<Vec<String>, String> {
    raw_args
        .iter()
        .map(|arg| {
            arg.to_str()
                .map(str::to_owned)
                .ok_or_else(|| "invalid_args: non-UTF-8 argument is not supported".to_owned())
        })
        .collect()
}

fn parse_remote_exec(args: &[String]) -> Result<(&str, &[String]), String> {
    let first = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| "invalid_args: missing --remote".to_owned())?;
    let (alias, rest) = if first == "--remote" {
        let alias = args
            .get(1)
            .map(String::as_str)
            .ok_or_else(|| "invalid_args: missing alias for --remote".to_owned())?;
        (alias, &args[2..])
    } else if let Some(alias) = first.strip_prefix("--remote=") {
        (alias, &args[1..])
    } else {
        return Err("invalid_args: expected --remote <alias>".to_owned());
    };
    validate_alias(alias)?;
    if rest.is_empty() {
        return Err("invalid_args: missing remote verb after --remote <alias>".to_owned());
    }
    Ok((alias, rest))
}

fn parse_mgmt(args: &[String]) -> Result<MgmtCommand, String> {
    match args.first().map(String::as_str) {
        Some("--help" | "-h" | "help") => Ok(MgmtCommand::Help),
        Some("list") => {
            if args.len() == 1 {
                Ok(MgmtCommand::List)
            } else if matches!(args.get(1).map(String::as_str), Some("--help" | "-h"))
                && args.len() == 2
            {
                Ok(MgmtCommand::Help)
            } else {
                Err("invalid_args: `af remote list` takes no extra arguments".to_owned())
            }
        }
        Some("remove") => {
            if matches!(args.get(1).map(String::as_str), Some("--help" | "-h")) && args.len() == 2 {
                return Ok(MgmtCommand::Help);
            }
            if args.len() != 2 {
                return Err("invalid_args: `af remote remove` expects <alias>".to_owned());
            }
            validate_alias(&args[1])?;
            Ok(MgmtCommand::Remove {
                alias: args[1].clone(),
            })
        }
        Some("add") => parse_mgmt_add(&args[1..]),
        Some(other) => Err(format!("invalid_args: unknown remote subcommand {other:?}")),
        None => Err("invalid_args: missing remote subcommand (add|list|remove)".to_owned()),
    }
}

fn parse_mgmt_add(args: &[String]) -> Result<MgmtCommand, String> {
    if matches!(args, [flag] if flag == "--help" || flag == "-h") {
        return Ok(MgmtCommand::Help);
    }
    let mut alias: Option<String> = None;
    let mut ssh: Option<String> = None;
    let mut af: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let tok = args[index].as_str();
        if tok == "--ssh" {
            let val = args
                .get(index + 1)
                .ok_or_else(|| "invalid_args: missing value for --ssh".to_owned())?;
            if ssh.replace(val.clone()).is_some() {
                return Err("invalid_args: duplicate --ssh".to_owned());
            }
            index += 2;
        } else if let Some(val) = tok.strip_prefix("--ssh=") {
            if ssh.replace(val.to_owned()).is_some() {
                return Err("invalid_args: duplicate --ssh".to_owned());
            }
            index += 1;
        } else if tok == "--af" {
            let val = args
                .get(index + 1)
                .ok_or_else(|| "invalid_args: missing value for --af".to_owned())?;
            if af.replace(val.clone()).is_some() {
                return Err("invalid_args: duplicate --af".to_owned());
            }
            index += 2;
        } else if let Some(val) = tok.strip_prefix("--af=") {
            if af.replace(val.to_owned()).is_some() {
                return Err("invalid_args: duplicate --af".to_owned());
            }
            index += 1;
        } else if tok.starts_with('-') {
            return Err(format!("invalid_args: unknown flag {tok:?}"));
        } else if alias.is_none() {
            alias = Some(tok.to_owned());
            index += 1;
        } else {
            return Err(format!("invalid_args: unexpected argument {tok:?}"));
        }
    }
    let alias = alias.ok_or_else(|| "invalid_args: missing <alias>".to_owned())?;
    let ssh = ssh.ok_or_else(|| "invalid_args: missing --ssh <user@host>".to_owned())?;
    validate_alias(&alias)?;
    validate_ssh_dest(&ssh)?;
    if let Some(ref af_path) = af {
        validate_af_path(af_path)?;
    }
    Ok(MgmtCommand::Add { alias, ssh, af })
}

pub(crate) fn validate_alias(alias: &str) -> Result<(), String> {
    if alias.is_empty()
        || alias.starts_with('-')
        || alias.starts_with('.')
        || !alias
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(format!("invalid_args: invalid remote alias {alias:?}"));
    }
    Ok(())
}

pub(crate) fn validate_ssh_dest(dest: &str) -> Result<(), String> {
    if dest.is_empty()
        || dest.starts_with('-')
        || dest
            .chars()
            .any(|ch| ch.is_ascii_whitespace() || ch.is_control())
    {
        return Err(format!("invalid_args: invalid ssh destination {dest:?}"));
    }
    Ok(())
}

pub(crate) fn validate_af_path(path: &str) -> Result<(), String> {
    if path.is_empty()
        || !path.starts_with('/')
        || path.chars().any(|ch| matches!(ch, '\0' | '\r' | '\n'))
    {
        return Err(format!(
            "invalid_args: --af must be an absolute path, got {path:?}"
        ));
    }
    Ok(())
}

pub(crate) fn check_allowed_verb(remote_argv: &[String]) -> Result<&str, (String, u8)> {
    let mut rest = remote_argv;
    while let Some(first) = rest.first().map(String::as_str) {
        if first == "--project" {
            if rest.len() < 2 || rest[1].is_empty() {
                return Err((
                    "remote_verb_unsupported: missing value for --project".to_owned(),
                    2,
                ));
            }
            rest = &rest[2..];
        } else if let Some(val) = first.strip_prefix("--project=") {
            if val.is_empty() {
                return Err((
                    "remote_verb_unsupported: empty value for --project".to_owned(),
                    2,
                ));
            }
            rest = &rest[1..];
        } else {
            break;
        }
    }
    let Some(verb) = rest.first().map(String::as_str) else {
        return Err(("remote_verb_unsupported: missing remote verb".to_owned(), 2));
    };
    if ALLOWED_VERBS.contains(&verb) {
        Ok(verb)
    } else {
        Err((
            format!("remote_verb_unsupported: verb {verb:?} is not permitted over --remote"),
            2,
        ))
    }
}

fn evaluate_local_principal() -> Result<bool, (String, u8)> {
    let stdin_tty = io::stdin().is_terminal();
    let stdout_tty = io::stdout().is_terminal();
    if crate::seams::disabled("remote_principal_check") {
        return Ok(stdin_tty && stdout_tty);
    }
    let scope_class = principal::classify_scope(None, None);
    let role_in_scope = match principal::caller_role_from_cgroup() {
        Ok(Some(_)) | Err(_) => true,
        Ok(None) => false,
    };
    let local_principal = principal::derive();
    decide_remote_pty(
        scope_class,
        role_in_scope,
        local_principal,
        stdin_tty,
        stdout_tty,
    )
}

pub(crate) fn decide_remote_pty(
    scope_class: ScopeClass,
    role_in_scope: bool,
    local_principal: Principal,
    stdin_tty: bool,
    stdout_tty: bool,
) -> Result<bool, (String, u8)> {
    if !matches!(scope_class, ScopeClass::Outside)
        || role_in_scope
        || local_principal == Principal::Worker
    {
        return Err((
            "remote_from_scope: af --remote cannot be invoked from inside an execution or role scope"
                .to_owned(),
            2,
        ));
    }
    Ok(local_principal == Principal::Human && stdin_tty && stdout_tty)
}

pub(crate) fn posix_single_quote(arg: &str) -> String {
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('\'');
    for ch in arg.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

pub(crate) fn build_remote_command(
    af_path: &str,
    argv: &[String],
    quote: bool,
) -> Result<String, String> {
    if af_path.contains('\0') || argv.iter().any(|arg| arg.contains('\0')) {
        return Err("invalid_args: NUL byte is not allowed in remote argv".to_owned());
    }
    let mut parts = Vec::with_capacity(1 + argv.len());
    if quote {
        parts.push(posix_single_quote(af_path));
        for arg in argv {
            parts.push(posix_single_quote(arg));
        }
    } else {
        parts.push(af_path.to_owned());
        parts.extend(argv.iter().cloned());
    }
    Ok(parts.join(" "))
}

pub(crate) fn map_remote_exit(status: Option<i32>) -> RemoteExit {
    match status {
        Some(code @ (0 | 1 | 2 | 3 | 4 | 78)) => RemoteExit::Passthrough(code as u8),
        _ => RemoteExit::Unreachable,
    }
}

fn map_exit_status(status: ExitStatus) -> RemoteExit {
    map_remote_exit(status.code())
}

pub(crate) fn sanitized_ssh_env_vars() -> Vec<&'static str> {
    let mut vars = vec!["AF_HUMAN_SURFACE"];
    for host in af_host::ADAPTERS {
        for marker in host.session_markers() {
            if !vars.contains(marker) {
                vars.push(marker);
            }
        }
    }
    vars
}

fn spawn_ssh(dest: &str, remote_cmd: &str, use_pty: bool) -> ExitCode {
    let mut cmd = ProcessCommand::new("ssh");
    cmd.arg(if use_pty { "-tt" } else { "-T" });
    cmd.arg(dest);
    cmd.arg(remote_cmd);
    cmd.stdin(Stdio::inherit());
    cmd.stdout(Stdio::inherit());
    cmd.stderr(Stdio::inherit());
    for var in sanitized_ssh_env_vars() {
        cmd.env_remove(var);
    }

    let status = match cmd.status() {
        Ok(status) => map_exit_status(status),
        Err(_) => RemoteExit::Unreachable,
    };
    match status {
        RemoteExit::Passthrough(code) => ExitCode::from(code),
        RemoteExit::Unreachable => {
            let mut stderr = io::stderr().lock();
            let _ = stderr.write_all(UNREACHABLE_STDERR.as_bytes());
            let _ = stderr.flush();
            ExitCode::from(UNREACHABLE_EXIT_CODE)
        }
    }
}

fn config_path() -> Result<PathBuf, (String, u8)> {
    let env = af_install::state_root::Env::unpinned_from_process();
    let home =
        af_install::state_root::home(&env).map_err(|e| (format!("remote config: {e}"), 2))?;
    Ok(home.join(".config").join("af").join("remotes.json"))
}

fn read_config(path: &Path) -> Result<Option<RemotesFile>, (String, u8)> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err((
                format!("remote_config_unreadable: {}: {e}", path.display()),
                2,
            ));
        }
    };
    let parsed: RemotesFile = serde_json::from_slice(&bytes)
        .map_err(|e| (format!("remote_config_corrupt: {}: {e}", path.display()), 2))?;
    if parsed.schema != CONFIG_SCHEMA {
        return Err((
            format!(
                "remote_config_unsupported: unsupported schema {} in {}",
                parsed.schema,
                path.display()
            ),
            2,
        ));
    }
    for (alias, entry) in &parsed.remotes {
        validate_alias(alias).map_err(|e| (e, 2))?;
        validate_ssh_dest(&entry.ssh).map_err(|e| (e, 2))?;
        if let Some(ref af_path) = entry.af {
            validate_af_path(af_path).map_err(|e| (e, 2))?;
        }
    }
    Ok(Some(parsed))
}

fn write_config_atomic(path: &Path, cfg: &RemotesFile) -> Result<(), (String, u8)> {
    let parent = path
        .parent()
        .ok_or_else(|| ("remote config path has no parent directory".to_owned(), 1))?;
    fs::create_dir_all(parent)
        .map_err(|e| (format!("cannot create {}: {e}", parent.display()), 1))?;

    let mut bytes = serde_json::to_vec_pretty(cfg)
        .map_err(|e| (format!("cannot serialize remotes config: {e}"), 1))?;
    bytes.push(b'\n');

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".remotes.json.tmp.{}.{seq}", std::process::id()));
    let write_res = (|| -> io::Result<()> {
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, path)?;
        let dir_fd = open(
            parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)?;
        fsync(&dir_fd).map_err(io::Error::from)?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err((format!("cannot write {}: {e}", path.display()), 1));
    }
    Ok(())
}

fn acquire_config_lock(path: &Path) -> Result<File, (String, u8)> {
    let parent = path
        .parent()
        .ok_or_else(|| ("remote config path has no parent directory".to_owned(), 1))?;
    fs::create_dir_all(parent)
        .map_err(|e| (format!("cannot create {}: {e}", parent.display()), 1))?;
    let lock_path = parent.join(".remotes.json.lock");
    let fd = open(
        &lock_path,
        OFlags::CREATE | OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::from_raw_mode(0o600),
    )
    .map_err(|e| {
        (
            format!(
                "cannot open {}: {}",
                lock_path.display(),
                io::Error::from(e)
            ),
            1,
        )
    })?;
    let file = File::from(fd);
    let deadline = Instant::now() + CONFIG_LOCK_TIMEOUT;
    loop {
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(file),
            Err(Errno::WOULDBLOCK | Errno::INTR) => {
                if Instant::now() >= deadline {
                    return Err((
                        format!("timed out waiting for lock {}", lock_path.display()),
                        1,
                    ));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(e) => {
                return Err((
                    format!(
                        "cannot lock {}: {}",
                        lock_path.display(),
                        io::Error::from(e)
                    ),
                    1,
                ));
            }
        }
    }
}

fn add_remote_at(
    path: &Path,
    alias: &str,
    ssh: &str,
    af: Option<&str>,
) -> Result<String, (String, u8)> {
    let _lock = acquire_config_lock(path)?;
    let mut cfg = read_config(path)?.unwrap_or_default();
    let entry = RemoteEntry {
        ssh: ssh.to_owned(),
        af: af.map(str::to_owned),
    };
    let resolved_af = entry.resolved_af().to_owned();
    cfg.remotes.insert(alias.to_owned(), entry);
    write_config_atomic(path, &cfg)?;
    Ok(resolved_af)
}

fn remove_remote_at(path: &Path, alias: &str) -> Result<(), (String, u8)> {
    let _lock = acquire_config_lock(path)?;
    let mut cfg = read_config(path)?.ok_or_else(|| {
        (
            format!("remote_not_found: no remote configured with alias {alias:?}"),
            2,
        )
    })?;
    if cfg.remotes.remove(alias).is_none() {
        return Err((
            format!("remote_not_found: no remote configured with alias {alias:?}"),
            2,
        ));
    }
    write_config_atomic(path, &cfg)?;
    Ok(())
}

fn exec_add(alias: &str, ssh: &str, af: Option<&str>) -> crate::Outcome {
    let path = config_path()?;
    let resolved_af = add_remote_at(&path, alias, ssh, af)?;
    Ok((
        crate::line(&json!({
            "alias": alias,
            "ssh": ssh,
            "af": resolved_af,
        })),
        0,
    ))
}

fn exec_list() -> crate::Outcome {
    let path = config_path()?;
    let cfg = read_config(&path)?.unwrap_or_default();
    let items: Vec<_> = cfg
        .remotes
        .iter()
        .map(|(alias, entry)| {
            json!({
                "alias": alias,
                "ssh": entry.ssh,
                "af": entry.resolved_af(),
            })
        })
        .collect();
    Ok((crate::line(&json!({ "remotes": items })), 0))
}

fn exec_remove(alias: &str) -> crate::Outcome {
    let path = config_path()?;
    remove_remote_at(&path, alias)?;
    Ok((crate::line(&json!({ "removed": alias })), 0))
}

fn lookup_remote_entry(alias: &str) -> Result<RemoteEntry, (String, u8)> {
    let path = config_path()?;
    let cfg = read_config(&path)?.ok_or_else(|| {
        (
            format!("remote_not_found: no remote configured with alias {alias:?}"),
            2,
        )
    })?;
    cfg.remotes.get(alias).cloned().ok_or_else(|| {
        (
            format!("remote_not_found: no remote configured with alias {alias:?}"),
            2,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_posix_single_quote_preserves_special_characters() {
        assert_eq!(posix_single_quote(""), "''");
        assert_eq!(posix_single_quote("status"), "'status'");
        assert_eq!(posix_single_quote("hello world"), "'hello world'");
        assert_eq!(posix_single_quote("it's"), "'it'\\''s'");
        assert_eq!(posix_single_quote("'"), "''\\'''");
        assert_eq!(posix_single_quote("$(id)"), "'$(id)'");
        assert_eq!(posix_single_quote("`whoami`"), "'`whoami`'");
        assert_eq!(posix_single_quote("a;b|c$HOME\"x\""), "'a;b|c$HOME\"x\"'");
    }

    #[test]
    fn remote_build_command_quoting_and_unquoted_contrast() {
        let argv = vec![
            "start".to_owned(),
            "--reason".to_owned(),
            "it's $(id) ok".to_owned(),
            String::new(),
        ];
        let quoted = build_remote_command("/usr/local/bin/af", &argv, true).unwrap();
        assert_eq!(
            quoted,
            "'/usr/local/bin/af' 'start' '--reason' 'it'\\''s $(id) ok' ''"
        );
        let unquoted = build_remote_command("/usr/local/bin/af", &argv, false).unwrap();
        assert_eq!(unquoted, "/usr/local/bin/af start --reason it's $(id) ok ");
        assert_ne!(quoted, unquoted);
    }

    #[test]
    fn remote_verb_allowlist_accepts_contract_verbs_and_rejects_others() {
        for verb in ALLOWED_VERBS {
            let argv = vec![verb.to_owned(), "--flag".to_owned()];
            assert_eq!(check_allowed_verb(&argv).unwrap(), verb);
        }
        let with_project = vec![
            "--project".to_owned(),
            "p1".to_owned(),
            "status".to_owned(),
            "--board".to_owned(),
        ];
        assert_eq!(check_allowed_verb(&with_project).unwrap(), "status");

        for rejected in [
            vec!["scope".to_owned(), "exec".to_owned()],
            vec!["work".to_owned()],
            vec!["tools".to_owned()],
            vec!["remote".to_owned(), "list".to_owned()],
            vec!["unknown".to_owned()],
            vec!["--version".to_owned()],
            vec!["--project".to_owned(), "p1".to_owned(), "scope".to_owned()],
            vec!["--project".to_owned(), "p1".to_owned()],
        ] {
            let err = check_allowed_verb(&rejected).unwrap_err();
            assert_eq!(err.1, 2);
            assert!(err.0.contains("remote_verb_unsupported"), "{}", err.0);
        }
    }

    #[test]
    fn remote_principal_and_pty_matrix() {
        for scope in [
            ScopeClass::WorkerLeaf,
            ScopeClass::ControlOrTaskLeaf,
            ScopeClass::RoleScope,
            ScopeClass::StartScope,
            ScopeClass::Error,
        ] {
            let err = decide_remote_pty(scope, false, Principal::Human, true, true).unwrap_err();
            assert_eq!(err.1, 2);
            assert!(err.0.contains("remote_from_scope"), "{}", err.0);
        }
        let role_err =
            decide_remote_pty(ScopeClass::Outside, true, Principal::Human, true, true).unwrap_err();
        assert_eq!(role_err.1, 2);
        assert!(role_err.0.contains("remote_from_scope"));

        let worker_err =
            decide_remote_pty(ScopeClass::Outside, false, Principal::Worker, true, true)
                .unwrap_err();
        assert_eq!(worker_err.1, 2);
        assert!(worker_err.0.contains("remote_from_scope"));

        assert!(!decide_remote_pty(ScopeClass::Outside, false, Principal::Ci, true, true).unwrap());
        assert!(
            decide_remote_pty(ScopeClass::Outside, false, Principal::Human, true, true).unwrap()
        );
        assert!(
            !decide_remote_pty(ScopeClass::Outside, false, Principal::Human, true, false).unwrap()
        );
        assert!(
            !decide_remote_pty(ScopeClass::Outside, false, Principal::Human, false, true).unwrap()
        );
        assert!(
            !decide_remote_pty(ScopeClass::Outside, false, Principal::Human, false, false).unwrap()
        );
    }

    #[test]
    fn remote_exit_code_mapping() {
        for code in [0, 1, 2, 3, 4, 78] {
            assert_eq!(
                map_remote_exit(Some(code)),
                RemoteExit::Passthrough(code as u8)
            );
        }
        for unreachable in [
            Some(5),
            Some(75),
            Some(127),
            Some(130),
            Some(137),
            Some(255),
            None,
        ] {
            assert_eq!(map_remote_exit(unreachable), RemoteExit::Unreachable);
        }
    }

    #[test]
    fn remote_mgmt_parsing_and_validation() {
        assert_eq!(
            parse_mgmt(&[
                "add".to_owned(),
                "vm".to_owned(),
                "--ssh".to_owned(),
                "afdesk@vm".to_owned(),
                "--af".to_owned(),
                "/usr/local/bin/af".to_owned(),
            ])
            .unwrap(),
            MgmtCommand::Add {
                alias: "vm".to_owned(),
                ssh: "afdesk@vm".to_owned(),
                af: Some("/usr/local/bin/af".to_owned()),
            }
        );
        assert_eq!(parse_mgmt(&["list".to_owned()]).unwrap(), MgmtCommand::List);
        assert_eq!(
            parse_mgmt(&["remove".to_owned(), "vm".to_owned()]).unwrap(),
            MgmtCommand::Remove {
                alias: "vm".to_owned()
            }
        );
        assert!(validate_ssh_dest("-oProxyCommand=id").is_err());
        assert!(validate_ssh_dest("user@host extra").is_err());
        assert!(validate_af_path("relative/af").is_err());
        assert!(validate_alias("../bad").is_err());
        assert!(validate_alias("-bad").is_err());
    }

    #[test]
    fn remote_sanitized_ssh_env_vars_cover_human_surface_and_all_host_markers() {
        let vars = sanitized_ssh_env_vars();
        assert!(vars.contains(&"AF_HUMAN_SURFACE"));
        assert!(vars.contains(&"AF_HOST_SESSION"));
        assert!(vars.contains(&"CLAUDECODE"));
        assert!(vars.contains(&"CODEX_THREAD_ID"));
        for host in af_host::ADAPTERS {
            for marker in host.session_markers() {
                assert!(vars.contains(marker), "missing host marker {marker}");
            }
        }
    }

    #[test]
    fn remote_config_lock_serializes_concurrent_add_and_remove() {
        let dir = std::env::temp_dir().join(format!(
            "af-remote-lock-test-{}-{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join("remotes.json");
        let _ = fs::remove_dir_all(&dir);

        add_remote_at(&path, "drop-me", "u@drop", None).unwrap();

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(9));
        let mut handles = Vec::new();
        for i in 0..8 {
            let p = path.clone();
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                add_remote_at(&p, &format!("vm-{i}"), &format!("u@vm-{i}"), None).unwrap();
            }));
        }
        {
            let p = path.clone();
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                remove_remote_at(&p, "drop-me").unwrap();
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }

        let cfg = read_config(&path).unwrap().unwrap();
        assert!(!cfg.remotes.contains_key("drop-me"));
        assert_eq!(cfg.remotes.len(), 8);
        for i in 0..8 {
            assert_eq!(cfg.remotes[&format!("vm-{i}")].ssh, format!("u@vm-{i}"));
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
