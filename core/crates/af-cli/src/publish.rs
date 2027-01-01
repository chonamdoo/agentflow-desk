//! `af publish --run <id> [--base <branch>] [--draft]` — K20 PR publisher
//! (CONTRACTS.md §3.8, §2.2 `pr.opened`, Design Change #62).

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use af_core::record::Payload;
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, TimedLock};
use crate::store::RunDir;

const PUBLISH_LOCK_TIMEOUT: Duration = Duration::from_secs(90);
const GH_PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(15);
const NETWORK_CMD_TIMEOUT: Duration = Duration::from_secs(20);
const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
pub struct PublishOpts {
    pub run: String,
    pub base: Option<String>,
    pub draft: bool,
}

pub fn parse(args: &[&str]) -> Option<PublishOpts> {
    let mut run: Option<String> = None;
    let mut base: Option<String> = None;
    let mut draft = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--run" => {
                i += 1;
                let v = *args.get(i)?;
                let canon = control::canonicalize_uuid(v)?;
                run = Some(canon);
            }
            "--base" => {
                i += 1;
                let v = *args.get(i)?;
                if v.is_empty() || v.starts_with('-') {
                    return None;
                }
                base = Some(v.to_owned());
            }
            "--draft" => {
                draft = true;
            }
            _ => return None,
        }
        i += 1;
    }
    Some(PublishOpts {
        run: run?,
        base,
        draft,
    })
}

fn publish_lock_path(common: &Path) -> PathBuf {
    common.join("agent-flow").join("publish.lock")
}

/// Resolve hermetic `git` from installed `kit.json` `toolchain.git` when present (#168 m7).
fn resolve_git_bin(leader: &Path, common: &Path) -> PathBuf {
    let layout = af_install::kitjson::Layout::new(leader, common);
    if let af_install::kitjson::Installed::Present(rec) = af_install::kitjson::read(&layout)
        && let Some(p) = rec.toolchain_path("git")
        && p.is_file()
    {
        return p;
    }
    PathBuf::from("git")
}

pub(crate) struct CmdOutput {
    pub(crate) exit_code: Option<i32>,
    pub(crate) timed_out: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

impl CmdOutput {
    pub(crate) fn success(&self) -> bool {
        self.exit_code == Some(0)
    }
}

#[derive(Debug)]
pub(crate) enum CmdRunError {
    Spawn(String),
    Wait(String),
}

impl std::fmt::Display for CmdRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CmdRunError::Spawn(msg) | CmdRunError::Wait(msg) => f.write_str(msg),
        }
    }
}

fn capture_cmd_pipe(
    pipe: impl Read + Send + 'static,
) -> std::io::Result<mpsc::Receiver<std::io::Result<Vec<u8>>>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        let max_output = 2 * 1024 * 1024;
        let mut buf = Vec::new();
        let result = pipe
            .take(max_output + 1)
            .read_to_end(&mut buf)
            .and_then(|n| {
                if n as u64 > max_output {
                    Err(std::io::Error::other("output limit exceeded"))
                } else {
                    Ok(buf)
                }
            });
        let _ = tx.send(result);
    })?;
    Ok(rx)
}

fn receive_cmd_pipe(
    pipe: mpsc::Receiver<std::io::Result<Vec<u8>>>,
) -> Result<Vec<u8>, CmdRunError> {
    pipe.recv_timeout(PIPE_DRAIN_GRACE)
        .map_err(|e| CmdRunError::Wait(format!("command output pipe: {e}")))?
        .map_err(|e| CmdRunError::Wait(format!("command output pipe: {e}")))
}

/// Run an external git/gh command non-interactively in its own process group (`process_group(0)`).
/// On timeout, terminates the entire process group via `killpg`, reaps the direct child, and
/// waits at most `PIPE_DRAIN_GRACE` for pipe readers so grandchildren holding pipes can never
/// hang `publish` or `publish.lock` (#168 M2, #167 M8).
pub(crate) fn run_cmd_bounded(
    mut cmd: Command,
    timeout: Duration,
) -> Result<CmdOutput, CmdRunError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| CmdRunError::Spawn(e.to_string()))?;
    let child_pid = child.id();
    let pipes = capture_cmd_pipe(child.stdout.take().expect("piped stdout")).and_then(|stdout| {
        capture_cmd_pipe(child.stderr.take().expect("piped stderr")).map(|stderr| (stdout, stderr))
    });
    let (out_rx, err_rx) = match pipes {
        Ok(pipes) => pipes,
        Err(e) => {
            af_sandbox::supervise::kill_pgrp(child_pid);
            let _ = child.kill();
            let _ = child.wait();
            return Err(CmdRunError::Wait(format!("command output pipe: {e}")));
        }
    };

    let deadline = Instant::now() + timeout;
    let exit_code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    af_sandbox::supervise::kill_pgrp(child_pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(CmdOutput {
                        exit_code: None,
                        timed_out: true,
                        stdout: Vec::new(),
                        stderr: Vec::new(),
                    });
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                af_sandbox::supervise::kill_pgrp(child_pid);
                let _ = child.kill();
                let _ = child.wait();
                return Err(CmdRunError::Wait(e.to_string()));
            }
        }
    };

    Ok(CmdOutput {
        exit_code,
        timed_out: false,
        stdout: receive_cmd_pipe(out_rx)?,
        stderr: receive_cmd_pipe(err_rx)?,
    })
}

pub(crate) fn find_gh_executable() -> Option<PathBuf> {
    find_executable("gh", Path::new(""))
}

fn find_executable(name: &str, cwd: &Path) -> Option<PathBuf> {
    let path_env = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let cand = cwd.join(dir).join(name);
        if let Ok(meta) = std::fs::metadata(&cand)
            && meta.is_file()
        {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 != 0 {
                    return Some(cand);
                }
            }
            #[cfg(not(unix))]
            {
                return Some(cand);
            }
        }
    }
    None
}

fn default_base_branch(git_bin: &Path, leader: &Path) -> String {
    let mut cmd = Command::new(git_bin);
    cmd.args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .current_dir(leader);
    if let Ok(out) = run_cmd_bounded(cmd, Duration::from_secs(10))
        && out.success()
    {
        let raw = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if let Some(stripped) = raw.strip_prefix("origin/")
            && !stripped.is_empty()
        {
            return stripped.to_owned();
        }
    }
    let mut cmd = Command::new(git_bin);
    cmd.args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(leader);
    if let Ok(out) = run_cmd_bounded(cmd, Duration::from_secs(10))
        && out.success()
    {
        let raw = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !raw.is_empty() && raw != "HEAD" {
            return raw;
        }
    }
    "main".to_owned()
}

fn parse_github_repo_slug(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/');
    let rest = if let Some(s) = trimmed.strip_prefix("git@github.com:") {
        s
    } else if let Some(s) = trimmed.strip_prefix("ssh://git@github.com/") {
        s
    } else if let Some(s) = trimmed.strip_prefix("https://github.com/") {
        s
    } else {
        trimmed.strip_prefix("http://github.com/")?
    };
    parse_repo_slug(rest)
}

fn parse_repo_slug(path: &str) -> Option<String> {
    let clean = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = clean.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    let valid_segment = |s: &str| {
        !s.is_empty()
            && !matches!(s, "." | "..")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    if parts.next().is_some() || !valid_segment(owner) || !valid_segment(repo) {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

fn has_colon_before_slash(url: &str) -> bool {
    match (url.find(':'), url.find('/')) {
        (Some(colon), Some(slash)) => colon < slash,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

fn looks_like_remote_url(url: &str) -> bool {
    url.contains("://") || has_colon_before_slash(url)
}

fn configured_ssh_executable(executable: &Path, leader: &Path) -> Option<PathBuf> {
    if executable == Path::new("ssh") || executable == Path::new("/usr/bin/ssh") {
        return Some(executable.to_owned());
    }
    if executable.file_name()? != "ssh" {
        return None;
    }
    let selected = leader.join(executable).canonicalize().ok()?;
    let expected = find_executable("ssh", leader)?.canonicalize().ok()?;
    (selected == expected).then_some(selected)
}

fn ssh_option_with_value(word: &str) -> Option<(usize, u8)> {
    let flags = word.strip_prefix('-')?.as_bytes();
    let index = flags
        .iter()
        .position(|flag| b"BbcDEeFIiJLlmOoPpQRSWw".contains(flag))?;
    Some((index + 1, flags[index]))
}

fn isolated_git(git_bin: &Path, leader: &Path) -> Command {
    let mut cmd = Command::new(git_bin);
    cmd.env_clear()
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .args(["--no-pager", "--git-dir=/dev/null"])
        .current_dir(leader);
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    cmd
}

fn git_shell_home_prefix(git_bin: &Path, leader: &Path, home: Option<&OsStr>) -> Option<OsString> {
    let mut git = isolated_git(git_bin, leader);
    git.args(["var", "GIT_SHELL_PATH"]);
    let out = run_cmd_bounded(git, Duration::from_secs(10)).ok()?;
    let shell = Path::new(OsStr::from_bytes(out.stdout.strip_suffix(b"\n")?));
    if !out.success() || !shell.is_absolute() {
        return None;
    }
    let mut cmd = Command::new(shell);
    cmd.env_clear()
        .args(["-c", "printf '%s' ~/"])
        .current_dir(leader);
    if let Some(home) = home {
        cmd.env("HOME", home);
    }
    let out = run_cmd_bounded(cmd, Duration::from_secs(10)).ok()?;
    out.success()
        .then(|| OsStr::from_bytes(&out.stdout).to_owned())
}

fn expand_ssh_config_home(git_bin: &Path, leader: &Path, value: &str) -> Option<OsString> {
    let (login, suffix) = value.strip_prefix('~')?.split_once('/')?;
    let mut path = if login.is_empty() {
        let home = std::env::var_os("HOME");
        match home {
            Some(mut home) if !home.is_empty() => {
                home.push("/");
                home
            }
            _ => git_shell_home_prefix(git_bin, leader, home.as_deref())?,
        }
    } else {
        let Some(home) = af_sandbox::supervise::named_user_home(login) else {
            return Some(value.into());
        };
        let mut home = home.into_os_string();
        home.push("/");
        home
    };
    path.push(suffix);
    Some(path)
}

fn add_ssh_probe_options(
    cmd: &mut Command,
    options: &[(String, bool)],
    git_bin: &Path,
    leader: &Path,
) -> Option<()> {
    let mut options = options.iter();
    let mut destination_seen = false;
    while let Some((word, _)) = options.next() {
        let positional = !word.starts_with('-') || word == "-";
        if word == "--" || (destination_seen && positional) {
            cmd.arg(word).args(options.map(|(word, _)| word));
            break;
        }
        destination_seen |= positional;
        let Some((index, option)) = ssh_option_with_value(word) else {
            cmd.arg(word);
            continue;
        };
        let separate_value = index + 1 == word.len();
        if option == b'E' {
            if separate_value {
                options.next()?;
            }
            if index > 1 {
                cmd.arg(&word[..index]);
            }
            continue;
        }
        cmd.arg(word);
        if separate_value {
            let (value, home_prefix) = options.next()?;
            if option == b'F' && *home_prefix {
                cmd.arg(expand_ssh_config_home(git_bin, leader, value)?);
            } else {
                cmd.arg(value);
            }
        }
    }
    Some(())
}

fn ssh_command_for_alias(git_bin: &Path, ssh_bin: &Path, leader: &Path) -> Option<Command> {
    let mut config = Command::new(git_bin);
    config
        .args([
            "config",
            "--includes",
            "--null",
            "--get-regexp",
            r"^(core\.sshcommand|remote\.origin\.receivepack)$",
        ])
        .env_remove("GIT_CONFIG")
        .current_dir(leader);
    let out = run_cmd_bounded(config, Duration::from_secs(10)).ok()?;
    if out.timed_out || !matches!(out.exit_code, Some(0 | 1)) {
        return None;
    }
    let mut configured = None;
    for entry in std::str::from_utf8(&out.stdout)
        .ok()?
        .split_terminator('\0')
    {
        let (key, value) = entry.split_once('\n')?;
        if key != "core.sshcommand" {
            return None;
        }
        configured = Some(value);
    }
    let env_command = std::env::var_os("GIT_SSH_COMMAND");
    let command = match env_command.as_deref() {
        Some(value) => Some(value.to_str()?),
        None => configured,
    };
    if let Some(command) = command {
        if command.contains(['\0', '\n', '\r', '$', '`', ';', '&', '|', '<', '>']) {
            return None;
        }
        let words = af_install::claude::shell_words_with_home_prefix(command)?;
        let ((executable, _), options) = words.split_first()?;
        let mut cmd = Command::new(configured_ssh_executable(Path::new(executable), leader)?);
        cmd.arg("-G");
        add_ssh_probe_options(&mut cmd, options, git_bin, leader)?;
        return Some(cmd);
    }
    let executable = match std::env::var_os("GIT_SSH") {
        Some(executable) => configured_ssh_executable(Path::new(&executable), leader)?,
        None => ssh_bin.to_owned(),
    };
    let mut cmd = Command::new(executable);
    cmd.arg("-G");
    Some(cmd)
}

fn decode_ssh_uri(uri: &str) -> Option<String> {
    let mut decoded = Vec::with_capacity(uri.len());
    let mut bytes = uri.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

fn resolve_github_ssh_alias(
    git_bin: &Path,
    ssh_bin: &Path,
    leader: &Path,
    url: &str,
) -> Option<String> {
    let decoded;
    let (destination, port, path) = if let Some(uri) = url.strip_prefix("ssh://") {
        decoded = decode_ssh_uri(uri)?;
        let (authority, path) = decoded.split_at(decoded.find('/')?);
        let (destination, port) = match authority.split_once(':') {
            Some((destination, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (
                destination,
                Some(port.parse::<std::num::NonZeroU16>().ok()?),
            ),
            Some(_) => return None,
            None => (authority, None),
        };
        (destination, port, path)
    } else {
        let (destination, path) = url.split_once(':')?;
        (destination, None, path)
    };
    let host = destination.strip_prefix("git@").unwrap_or(destination);
    if !host.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return None;
    }
    let slug = parse_repo_slug(path.strip_prefix('/').unwrap_or(path).trim_end_matches('/'))?;
    let receive_pack = format!("git-receive-pack '{path}'");
    let mut ssh = ssh_command_for_alias(git_bin, ssh_bin, leader)?;
    if let Some(port) = port {
        ssh.args(["-p", &port.to_string()]);
    }
    ssh.args(["--", destination, &receive_pack])
        .env("SHELL", "/dev/null")
        .current_dir(leader);
    let out = run_cmd_bounded(ssh, Duration::from_secs(10)).ok()?;
    if !out.success() {
        return None;
    }
    let config = std::str::from_utf8(&out.stdout).ok()?;
    let hostname = config
        .lines()
        .find_map(|line| line.strip_prefix("hostname "))?;
    let port = config.lines().find_map(|line| line.strip_prefix("port "))?;
    ((hostname.eq_ignore_ascii_case("github.com") && port == "22")
        || (hostname.eq_ignore_ascii_case("ssh.github.com") && port == "443"))
        .then_some(slug)
}

fn safe_directory_matches(git_bin: &Path, leader: &Path, target: &Path) -> Option<bool> {
    let entries = protected_git_trust_config(git_bin, leader)?;
    if entries.is_empty() {
        return Some(false);
    }
    let version = git_version(git_bin, leader)?;
    let normalized_target = git_path_key(target)?;
    let target_spelling_is_supported =
        version >= (2, 47, 0) || target.as_os_str() == normalized_target.as_os_str();
    let mut fields = entries.strip_suffix(b"\0")?.split(|&byte| byte == 0);
    let mut trusted = false;
    while let Some(scope) = fields.next() {
        if !matches!(scope, b"system" | b"global") {
            return None;
        }
        let origin = fields.next()?;
        let entry = fields.next()?;
        let (key, value) = match entry.iter().position(|&byte| byte == b'\n') {
            Some(index) => (&entry[..index], &entry[index + 1..]),
            None => (entry, &[][..]),
        };
        if key != b"safe.directory" {
            validate_git_include_path(git_bin, leader, origin, value)?;
            continue;
        }
        match value {
            b"" => trusted = false,
            b"*" => trusted = true,
            _ => {
                let value = OsStr::from_bytes(value);
                let expanded;
                let path = if value.as_bytes().starts_with(b"~")
                    || value.as_bytes().starts_with(b"%(prefix)/")
                {
                    expanded = expand_git_config_path(git_bin, leader, value)?;
                    expanded.as_os_str()
                } else {
                    value
                };
                if target_spelling_is_supported {
                    trusted |= if path == "." {
                        version >= (2, 47, 0)
                            && git_path_key(leader).as_deref() == Some(&normalized_target)
                    } else {
                        safe_directory_path_matches(Path::new(path), &normalized_target, version)
                    };
                }
            }
        }
    }
    Some(trusted)
}

fn validate_git_include_path(
    git_bin: &Path,
    leader: &Path,
    origin: &[u8],
    value: &[u8],
) -> Option<()> {
    let source = Path::new(OsStr::from_bytes(origin.strip_prefix(b"file:")?));
    if value.is_empty() {
        return None;
    }
    let path = OsStr::from_bytes(value);
    let expanded;
    let path = if value.starts_with(b"~") || value.starts_with(b"%(prefix)/") {
        expanded = expand_git_config_path(git_bin, leader, path)?;
        expanded.as_os_str()
    } else {
        path
    };
    validate_git_config_file(&leader.join(source.parent()?).join(path))
}

fn validate_git_config_file(path: &Path) -> Option<()> {
    match path.metadata() {
        Ok(meta) if meta.is_file() => rustix::fs::access(path, rustix::fs::Access::READ_OK).ok(),
        Err(err) if err.raw_os_error() == Some(rustix::io::Errno::NOENT.raw_os_error()) => Some(()),
        _ => None,
    }
}

fn git_config_bool(git_bin: &Path, leader: &Path, value: &OsStr) -> Option<bool> {
    let mut query = isolated_git(git_bin, leader);
    query
        .args(["config", "--file", "/dev/null", "--type=bool", "--default"])
        .arg(value)
        .args(["--get", "core.afNoSystem"]);
    let output = run_cmd_bounded(query, Duration::from_secs(10)).ok()?;
    if !output.success() {
        return None;
    }
    match output.stdout.as_slice() {
        b"true\n" => Some(true),
        b"false\n" => Some(false),
        _ => None,
    }
}

fn protected_git_trust_config(git_bin: &Path, leader: &Path) -> Option<Vec<u8>> {
    let system_disabled = match std::env::var_os("GIT_CONFIG_NOSYSTEM") {
        Some(value) => git_config_bool(git_bin, leader, &value)?,
        None => false,
    };
    let system = std::env::var_os("GIT_CONFIG_SYSTEM").map(PathBuf::from);
    for path in direct_git_global_files()
        .into_iter()
        .chain(system.as_ref().filter(|_| !system_disabled).cloned())
    {
        if path == Path::new("/dev/null") {
            continue;
        }
        validate_git_config_file(&leader.join(path))?;
    }
    let mut git = isolated_git(git_bin, leader);
    git.env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("GIT_CONFIG_SYSTEM")
        .env(
            "GIT_CONFIG_NOSYSTEM",
            if system_disabled { "1" } else { "0" },
        );
    for name in [
        "HOME",
        "XDG_CONFIG_HOME",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
    ] {
        if let Some(value) = std::env::var_os(name) {
            git.env(name, value);
        }
    }
    git.args([
        "config",
        "--includes",
        "--show-scope",
        "--show-origin",
        "--null",
        "--get-regexp",
        r"^(safe\.directory|include\.path)$",
    ]);
    let out = run_cmd_bounded(git, Duration::from_secs(10)).ok()?;
    match out.exit_code {
        Some(0) if out.stdout.ends_with(b"\0") => Some(out.stdout),
        Some(1) if out.stdout.is_empty() => Some(Vec::new()),
        _ => None,
    }
}

fn direct_git_global_files() -> Vec<PathBuf> {
    if let Some(path) = std::env::var_os("GIT_CONFIG_GLOBAL") {
        return vec![PathBuf::from(path)];
    }
    let home = std::env::var_os("HOME");
    let xdg = std::env::var_os("XDG_CONFIG_HOME").filter(|path| !path.is_empty());
    let xdg = xdg.map(PathBuf::from).or_else(|| {
        let mut path = home.clone()?;
        path.push("/.config");
        Some(PathBuf::from(path))
    });
    let user = home.map(|mut path| {
        path.push("/.gitconfig");
        PathBuf::from(path)
    });
    xdg.map(|dir| dir.join("git/config"))
        .into_iter()
        .chain(user)
        .collect()
}

fn git_version(git_bin: &Path, leader: &Path) -> Option<(u32, u32, u32)> {
    let mut git = isolated_git(git_bin, leader);
    git.arg("--version");
    let out = run_cmd_bounded(git, Duration::from_secs(10)).ok()?;
    out.success().then_some(())?;
    let mut parts = std::str::from_utf8(&out.stdout)
        .ok()?
        .strip_prefix("git version ")?
        .split_ascii_whitespace()
        .next()?
        .split('.');
    Some((
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ))
}

fn expand_git_config_path(git_bin: &Path, leader: &Path, value: &OsStr) -> Option<OsString> {
    let mut git = isolated_git(git_bin, leader);
    git.env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "af.probepath")
        .env("GIT_CONFIG_VALUE_0", value)
        .args([
            "config",
            "--no-includes",
            "--null",
            "--type=path",
            "--get",
            "af.probepath",
        ]);
    if let Some(home) = std::env::var_os("HOME") {
        git.env("HOME", home);
    }
    let out = run_cmd_bounded(git, Duration::from_secs(10)).ok()?;
    out.success().then_some(())?;
    Some(OsStr::from_bytes(out.stdout.strip_suffix(b"\0")?).to_owned())
}

fn safe_directory_path_matches(path: &Path, target: &Path, version: (u32, u32, u32)) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let wildcard = Some(OsStr::new("*"));
    let normalized = git_path_key(path).or_else(|| {
        if !path.as_os_str().as_bytes().ends_with(b"/*")
            || !path
                .symlink_metadata()
                .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
        {
            return None;
        }
        Some(git_path_key(path.parent()?)?.join("*"))
    });
    normalized.is_some_and(|normalized| {
        if version < (2, 47, 0) && path.as_os_str() != normalized.as_os_str() {
            return false;
        }
        if normalized.file_name() == wildcard && version >= (2, 45, 3) {
            normalized
                .parent()
                .is_some_and(|base| target != base && target.starts_with(base))
        } else {
            normalized == target
        }
    })
}

fn git_path_key(path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok()?;
    resolve_git_path_spelling(PathBuf::new(), path, &mut 0)
}

fn resolve_git_path_spelling(
    mut base: PathBuf,
    path: &Path,
    symlinks: &mut usize,
) -> Option<PathBuf> {
    for component in path.components() {
        match component {
            Component::RootDir => base = PathBuf::from("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                base.pop();
            }
            Component::Normal(name) => {
                base.push(name);
                if base.symlink_metadata().ok()?.is_symlink() {
                    *symlinks += 1;
                    if *symlinks > 32 {
                        return None;
                    }
                    let link = base.read_link().ok()?;
                    base.pop();
                    base = resolve_git_path_spelling(base, &link, symlinks)?;
                }
            }
            Component::Prefix(_) => return None,
        }
    }
    Some(base)
}

fn local_git_path(git_bin: &Path, leader: &Path, target: &OsStr) -> Option<PathBuf> {
    if let Some(url) = target.as_bytes().strip_prefix(b"file://") {
        let path = decode_git_file_url_path(url)?;
        return Some(PathBuf::from(OsString::from_vec(path)));
    }
    if target.as_bytes().starts_with(b"~") {
        let expanded = expand_git_config_path(git_bin, leader, target)?;
        return (!expanded.is_empty()).then(|| leader.join(expanded));
    }
    Some(leader.join(target))
}

fn decode_git_file_url_path(mut url: &[u8]) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity(url.len());
    while let Some((&byte, rest)) = url.split_first() {
        if byte == b'%'
            && let [high, low, tail @ ..] = rest
            && let (Some(high), Some(low)) = (hex_nibble(*high), hex_nibble(*low))
            && high | low != 0
        {
            decoded.push(high << 4 | low);
            url = tail;
        } else {
            decoded.push(byte);
            url = rest;
        }
    }
    let start = decoded.iter().position(|&byte| byte == b'/')?;
    decoded.drain(..start);
    Some(decoded)
}

fn is_local_git_repo(git_bin: &Path, leader: &Path, target: &OsStr, owner: u32) -> bool {
    let Some(target) = local_git_path(git_bin, leader, target) else {
        return false;
    };
    let mut target = target.as_os_str().as_bytes();
    while target.len() > 1
        && let Some(trimmed) = target.strip_suffix(b"/")
    {
        target = trimmed;
    }
    let target = PathBuf::from(OsStr::from_bytes(target));
    let mut dot_git = target.as_os_str().to_owned();
    dot_git.push(".git");
    let dot_git = PathBuf::from(dot_git);
    let sudo_uid = (owner == 0)
        .then(|| std::env::var("SUDO_UID").ok()?.parse::<u32>().ok())
        .flatten();
    let owned = |path: &Path| {
        path.symlink_metadata()
            .is_ok_and(|meta| meta.uid() == owner || Some(meta.uid()) == sudo_uid)
    };
    for candidate in [target.join(".git"), target, dot_git.join(".git"), dot_git] {
        let Ok(meta) = candidate.metadata() else {
            continue;
        };
        if !meta.is_dir() && !meta.is_file() {
            continue;
        }
        let mut probe = isolated_git(git_bin, leader);
        probe
            .args(["rev-parse", "--resolve-git-dir"])
            .arg(&candidate);
        let Ok(out) = run_cmd_bounded(probe, Duration::from_secs(10)) else {
            return false;
        };
        if out.success()
            && let Some(git_dir) = out.stdout.strip_suffix(b"\n")
        {
            let git_dir = Path::new(OsStr::from_bytes(git_dir));
            return (owned(&candidate) && git_dir.canonicalize().is_ok_and(|path| owned(&path)))
                || safe_directory_matches(git_bin, leader, &candidate) == Some(true);
        }
        if meta.is_file() || out.timed_out {
            return false;
        }
    }
    false
}

fn validate_origin_transport(git_bin: &Path, leader: &Path) -> Result<(), (String, u8)> {
    let mut cmd = Command::new(git_bin);
    cmd.args([
        "config",
        "--includes",
        "--name-only",
        "--get-regexp",
        r"^remote\.origin\.vcs$",
    ])
    .env_remove("GIT_CONFIG")
    .current_dir(leader);
    let out = run_cmd_bounded(cmd, Duration::from_secs(10))
        .map_err(|e| (format!("publish: cannot inspect remote.origin.vcs: {e}"), 1))?;
    match (out.timed_out, out.exit_code) {
        (false, Some(1)) => Ok(()),
        (false, Some(0)) => Err((
            "publish: origin uses an unsupported remote helper (remote.origin.vcs)".to_owned(),
            1,
        )),
        _ => Err(("publish: cannot inspect remote.origin.vcs".to_owned(), 1)),
    }
}

/// Resolve the single push target slug for `origin`. Rejects ambiguous multiple push URLs
/// and unparseable remote URLs rather than falling back to a mismatched fetch URL (#167 M7).
fn resolve_origin_push_slug(
    git_bin: &Path,
    ssh_bin: &Path,
    leader: &Path,
) -> Result<Option<String>, (String, u8)> {
    let mut cmd = Command::new(git_bin);
    cmd.args(["remote", "get-url", "--push", "--all", "origin"])
        .current_dir(leader);
    let out = run_cmd_bounded(cmd, Duration::from_secs(10))
        .map_err(|e| (format!("publish: cannot inspect origin push URL: {e}"), 1))?;
    if out.timed_out {
        return Err((
            "publish: timed out inspecting origin push URL".to_owned(),
            1,
        ));
    }
    if !out.success() {
        return Err((
            "publish: origin remote is not configured or cannot be inspected".to_owned(),
            1,
        ));
    }
    validate_origin_transport(git_bin, leader)?;
    let urls: Vec<&str> = std::str::from_utf8(&out.stdout)
        .unwrap_or("")
        .lines()
        .collect();
    let Some(first) = urls.first().copied() else {
        return Err(("publish: origin remote has no push URL".to_owned(), 1));
    };
    if urls.iter().any(|url| *url != first) {
        return Err((
            "publish: origin has multiple distinct push URLs (ambiguous PR target)".to_owned(),
            1,
        ));
    }
    if first.trim().is_empty() {
        Err(("publish: origin remote has no push URL".to_owned(), 1))
    } else if let Some(slug) = parse_github_repo_slug(first) {
        Ok(Some(slug))
    } else if first.starts_with("file://") {
        if is_local_git_repo(
            git_bin,
            leader,
            OsStr::new(first),
            rustix::process::geteuid().as_raw(),
        ) {
            Ok(None)
        } else {
            Err((
                "publish: origin file URL is not a local Git repository".to_owned(),
                1,
            ))
        }
    } else if looks_like_remote_url(first) {
        resolve_github_ssh_alias(git_bin, ssh_bin, leader, first)
            .map(Some)
            .ok_or_else(|| {
                (
                    "publish: cannot parse GitHub owner/repo from origin push URL".to_owned(),
                    1,
                )
            })
    } else {
        if is_local_git_repo(
            git_bin,
            leader,
            OsStr::new(first),
            rustix::process::geteuid().as_raw(),
        ) {
            Ok(None)
        } else {
            Err((
                "publish: origin push path is not a local Git repository".to_owned(),
                1,
            ))
        }
    }
}

fn resolve_authenticated_publish_target(
    git_bin: &Path,
    ssh_bin: &Path,
    gh_bin: &Path,
    leader: &Path,
) -> Result<Option<String>, (String, u8)> {
    let mut auth_cmd = Command::new(gh_bin);
    auth_cmd.args(["auth", "status"]).current_dir(leader);
    let auth_out = run_cmd_bounded(auth_cmd, GH_PREFLIGHT_TIMEOUT)
        .map_err(|e| (format!("publish: failed to invoke gh auth status: {e}"), 1))?;
    if auth_out.timed_out {
        return Err(("publish: gh auth status timed out".to_owned(), 1));
    }
    if !auth_out.success() {
        return Err((
            format!(
                "publish: gh auth status failed: {}",
                sanitize_stderr(&auth_out.stderr)
            ),
            1,
        ));
    }
    resolve_origin_push_slug(git_bin, ssh_bin, leader)
}

/// Extract a valid `http(s)://.../pull/<positive-number>` URL and PR number from output.
/// Rejects non-pull URLs and `/pull/0`. When `expected_slug` is `Some("owner/repo")`,
/// also verifies the URL belongs to `github.com/<owner>/<repo>/pull/<num>` (#157 m3, #167 M7).
fn extract_pr_url_and_number(text: &str, expected_slug: Option<&str>) -> Option<(String, u64)> {
    for line in text.lines() {
        for tok in line.split_whitespace() {
            let trimmed = tok.trim_end_matches([',', ';', ')', ']']);
            if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
                continue;
            }
            if let Some(num) = parse_pr_number_strict(trimmed) {
                if let Some(slug) = expected_slug
                    && !pr_url_matches_slug(trimmed, slug)
                {
                    continue;
                }
                return Some((trimmed.to_owned(), num));
            }
        }
    }
    None
}

fn pr_url_matches_slug(url: &str, expected_slug: &str) -> bool {
    let rest = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("http://github.com/"));
    let Some(after_host) = rest else {
        return false;
    };
    let Some((repo_part, _)) = after_host.split_once("/pull/") else {
        return false;
    };
    repo_part.eq_ignore_ascii_case(expected_slug)
}

fn parse_pr_number_strict(url: &str) -> Option<u64> {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let without_slash = without_query.trim_end_matches('/');
    let (_, after_pull) = without_slash.rsplit_once("/pull/")?;
    let digits = after_pull.split('/').next().unwrap_or("");
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = digits.parse::<u64>().ok()?;
    (num > 0).then_some(num)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_once(input: &[u8], escaped: &[bool]) -> Option<(Vec<u8>, Vec<bool>)> {
    if !input.contains(&b'%') {
        return None;
    }
    let mut out = Vec::with_capacity(input.len());
    let mut out_escaped = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%'
            && let Some(hi) = input.get(i + 1).copied().and_then(hex_nibble)
            && let Some(lo) = input.get(i + 2).copied().and_then(hex_nibble)
        {
            out.push((hi << 4) | lo);
            out_escaped.push(true);
            changed = true;
            i += 3;
            continue;
        }
        out.push(input[i]);
        out_escaped.push(escaped[i]);
        i += 1;
    }
    changed.then_some((out, out_escaped))
}

fn ipv6_host_len(rest: &[u8]) -> Option<usize> {
    const MAX_IPV6_LITERAL_LEN: usize = 45;
    if rest.first() != Some(&b'[') {
        return None;
    }
    let close = rest[1..]
        .iter()
        .take(MAX_IPV6_LITERAL_LEN + 1)
        .position(|&b| b == b']')?
        + 1;
    if close == 1
        || !rest[1..close]
            .iter()
            .all(|&b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.'))
    {
        return None;
    }
    let next = rest.get(close + 1).copied();
    if next.is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b':' | b'/' | b'?' | b'#' | b'"'))
    {
        Some(close + 1)
    } else {
        None
    }
}

fn has_url_userinfo(input: &[u8], escaped: &[bool]) -> bool {
    let mut in_authority = false;
    let mut authority_start = 0usize;
    let mut has_colon = false;
    let mut colon_in_authority = false;
    let mut non_digit_after_authority_colon = false;
    let mut i = 0;
    while let Some(&byte) = input.get(i) {
        if byte == b':' && input.get(i + 1..i + 3) == Some(b"//") {
            in_authority = true;
            authority_start = i + 3;
            has_colon = false;
            colon_in_authority = false;
            non_digit_after_authority_colon = false;
            i += 3;
            continue;
        }
        if byte == b'@' && (in_authority || has_colon) {
            return true;
        }
        if !escaped[i] && (byte.is_ascii_whitespace() || matches!(byte, b'?' | b'#' | b'"')) {
            in_authority = false;
            has_colon = false;
            colon_in_authority = false;
            non_digit_after_authority_colon = false;
            i += 1;
            continue;
        }
        if byte == b'/' && !escaped[i] {
            if in_authority && !(colon_in_authority && non_digit_after_authority_colon) {
                has_colon = false;
            }
            in_authority = false;
            colon_in_authority = false;
            non_digit_after_authority_colon = false;
            i += 1;
            continue;
        }
        if in_authority {
            if i == authority_start
                && let Some(len) = ipv6_host_len(&input[i..])
            {
                i += len;
                continue;
            }
            if byte == b':' {
                if colon_in_authority {
                    non_digit_after_authority_colon = true;
                } else {
                    has_colon = true;
                    colon_in_authority = true;
                    non_digit_after_authority_colon = false;
                }
            } else if colon_in_authority && !byte.is_ascii_digit() {
                non_digit_after_authority_colon = true;
            }
        } else if byte == b':' {
            has_colon = true;
        }
        i += 1;
    }
    false
}

fn contains_sensitive_stderr(raw: &[u8]) -> bool {
    const MAX_DECODE_PASSES: usize = 16;
    let mut input = std::borrow::Cow::Borrowed(raw);
    let mut escaped = vec![false; raw.len()];
    let mut passes_left = MAX_DECODE_PASSES;
    loop {
        if has_url_userinfo(&input, &escaped)
            || af_core::secret::secret_shaped(&String::from_utf8_lossy(&input)).is_some()
        {
            return true;
        }
        let Some((decoded, decoded_escaped)) = percent_decode_once(&input, &escaped) else {
            return false;
        };
        if passes_left == 0 {
            return true;
        }
        passes_left -= 1;
        input = std::borrow::Cow::Owned(decoded);
        escaped = decoded_escaped;
    }
}

/// Sanitize command stderr for error messages: check secret patterns on the FULL
/// stderr BEFORE truncating so secrets beyond byte 240 cannot leak or bypass redaction (#157 m2).
pub(crate) fn sanitize_stderr(raw: &[u8]) -> String {
    if contains_sensitive_stderr(raw) {
        return "<redacted>".to_owned();
    }
    let full = String::from_utf8_lossy(raw);
    let collapsed = full.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s = String::new();
    for ch in collapsed.chars().take(240) {
        s.push(ch);
    }
    if s.is_empty() {
        "command exited with non-zero status".to_owned()
    } else {
        s
    }
}

/// Strictly adopt an existing open PR via JSON-only `gh pr list`, requiring exact
/// `headRefName == branch`, `baseRefName == base`, non-empty `headRefOid == sha`,
/// explicit positive `number` matching the `/pull/<num>` URL, and (when `repo_slug`
/// is known) matching host/owner/repo and `headRepositoryOwner.login` (#167 M7, #168 m8).
fn lookup_existing_pr(
    gh_bin: &Path,
    leader: &Path,
    branch: &str,
    base: &str,
    sha: &str,
    repo_slug: Option<&str>,
) -> Option<(String, u64)> {
    let mut cmd = Command::new(gh_bin);
    cmd.args([
        "pr",
        "list",
        "--head",
        branch,
        "--base",
        base,
        "--state",
        "open",
        "--json",
        "url,number,headRefName,baseRefName,headRefOid,headRepositoryOwner",
    ])
    .current_dir(leader);
    if let Some(slug) = repo_slug {
        cmd.args(["--repo", slug]);
    }
    let out = run_cmd_bounded(cmd, GH_PREFLIGHT_TIMEOUT).ok()?;
    if !out.success() {
        return None;
    }
    let expected_owner = repo_slug.and_then(|s| s.split('/').next());
    let items = serde_json::from_slice::<Vec<Value>>(&out.stdout).ok()?;
    for item in items {
        if item.get("headRefName").and_then(Value::as_str) != Some(branch) {
            continue;
        }
        if item.get("baseRefName").and_then(Value::as_str) != Some(base) {
            continue;
        }
        let Some(oid) = item.get("headRefOid").and_then(Value::as_str) else {
            continue;
        };
        if oid.is_empty() || oid != sha {
            continue;
        }
        let Some(json_num) = item.get("number").and_then(Value::as_u64) else {
            continue;
        };
        if json_num == 0 {
            continue;
        }
        if let Some(exp_owner) = expected_owner
            && let Some(head_owner) = item.get("headRepositoryOwner").and_then(|o| {
                o.get("login")
                    .and_then(Value::as_str)
                    .or_else(|| o.as_str())
            })
            && !head_owner.eq_ignore_ascii_case(exp_owner)
        {
            continue;
        }
        let Some(url_raw) = item.get("url").and_then(Value::as_str) else {
            continue;
        };
        let Some((url, url_num)) = extract_pr_url_and_number(url_raw, repo_slug) else {
            continue;
        };
        if json_num != url_num {
            continue;
        }
        return Some((url, url_num));
    }
    None
}

fn ensure_control_ledger_synced(common: &Path) -> Result<(), (String, u8)> {
    let ctl_lock = TimedLock::acquire(
        &control::control_lock_path(common),
        "publish",
        PUBLISH_LOCK_TIMEOUT,
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("publish: control lock failed: {e}"), 3))?;
    control::sync_control_ledger(common, &ctl_lock)
        .map_err(|e| (format!("publish: control ledger sync failed: {e}"), 1))
}

pub(crate) fn load_done_run_sha(
    common: &Path,
    run_id: &str,
    verb: &str,
) -> Result<String, (String, u8)> {
    let run_dir = RunDir::open(common, run_id)
        .map_err(|e| crate::lifecycle::open_error(common, run_id, &e))?;
    let bytes = run_dir
        .read_ledger()
        .map_err(|e| (format!("{verb}: cannot read ledger: {e}"), 1))?;
    let read = af_core::ledger::read(&bytes, run_id);
    if read.error.is_some() {
        return Err((format!("{verb}: run ledger is corrupt or unreadable"), 1));
    }
    let records = &read.ledger.records;

    let run_path = common.join("agent-flow").join("runs").join(run_id);
    let has_aborted_marker = std::fs::symlink_metadata(run_path.join("aborted.json")).is_ok()
        || std::fs::symlink_metadata(run_path.join("corrupt.aborted")).is_ok();
    let has_aborted = records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunAborted(_)));
    let has_done = records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunDone(_)));
    if has_aborted || has_aborted_marker || !has_done {
        return Err((
            format!("{verb}: run {run_id} is not in desired=done state"),
            2,
        ));
    }

    let summary = crate::summary::card(run_id, records)
        .ok_or_else(|| (format!("{verb}: failed to build run summary"), 2))?;
    let sha = summary["summary"]["sha"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (format!("{verb}: run.done summary has no sha"), 2))?
        .to_owned();
    Ok(sha)
}

pub fn run(opts: &PublishOpts) -> Outcome {
    let w = crate::lifecycle::here()?;
    if crate::principal::is_in_scope(Some(&w.common), Some(&opts.run)) {
        return Err((
            "publish: cannot run from inside an execution scope".to_owned(),
            2,
        ));
    }
    let sha = load_done_run_sha(&w.common, &opts.run, "publish")?;

    let _pub_lock = TimedLock::acquire(
        &publish_lock_path(&w.common),
        "publish",
        PUBLISH_LOCK_TIMEOUT,
        control::HolderKillPolicy::Never,
    )
    .map_err(|e| (format!("publish: publish lock failed: {e}"), 3))?;

    let branch = format!("af/{}", opts.run);

    let existing_ctl = control::read(&w.common)
        .map_err(|e| (format!("publish: cannot read control ledger: {e}"), 1))?;
    if let Some(ref ctl) = existing_ctl
        && let Some(pr) = ctl.prs_by_run.get(&opts.run)
    {
        ensure_control_ledger_synced(&w.common)?;
        let body = json!({
            "run": pr.run,
            "sha": pr.sha,
            "url": pr.url,
            "number": pr.number,
            "branch": branch,
            "already_opened": true,
        });
        return Ok((crate::line(&body), 0));
    }

    let git_bin = resolve_git_bin(&w.leader, &w.common);
    let gh_bin = find_gh_executable()
        .ok_or_else(|| ("publish: `gh` executable not found in PATH".to_owned(), 1))?;
    let repo_slug =
        resolve_authenticated_publish_target(&git_bin, Path::new("ssh"), &gh_bin, &w.leader)?;

    let refspec = format!("{sha}:refs/heads/{branch}");
    let mut push_cmd = Command::new(&git_bin);
    push_cmd
        .args(["push", "origin", &refspec])
        .current_dir(&w.leader);
    let push = run_cmd_bounded(push_cmd, NETWORK_CMD_TIMEOUT)
        .map_err(|e| (format!("publish: failed to run git push: {e}"), 1))?;
    if push.timed_out {
        return Err(("publish: git push timed out".to_owned(), 1));
    }
    if !push.success() {
        return Err((
            format!(
                "publish: git push failed: {}",
                sanitize_stderr(&push.stderr)
            ),
            1,
        ));
    }

    let base = opts
        .base
        .clone()
        .unwrap_or_else(|| default_base_branch(&git_bin, &w.leader));
    let title = existing_ctl
        .as_ref()
        .and_then(|c| c.request_for_run(&opts.run))
        .and_then(|r| r.title.clone())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| format!("af: {}", opts.run));
    let pr_body = format!("Published from agent-flow run `{}` at `{}`.", opts.run, sha);

    let mut gh_cmd = Command::new(&gh_bin);
    gh_cmd
        .args([
            "pr", "create", "--head", &branch, "--base", &base, "--title", &title, "--body",
            &pr_body,
        ])
        .current_dir(&w.leader);
    if let Some(ref slug) = repo_slug {
        gh_cmd.args(["--repo", slug]);
    }
    if opts.draft {
        gh_cmd.arg("--draft");
    }

    let gh_out = run_cmd_bounded(gh_cmd, NETWORK_CMD_TIMEOUT)
        .map_err(|e| (format!("publish: failed to invoke gh: {e}"), 1))?;
    if gh_out.timed_out {
        return Err(("publish: gh pr create timed out".to_owned(), 1));
    }
    let (url, number) = if gh_out.success() {
        let stdout_text = String::from_utf8_lossy(&gh_out.stdout);
        extract_pr_url_and_number(&stdout_text, repo_slug.as_deref()).ok_or_else(|| {
            (
                "publish: gh pr create did not return a valid PR URL matching target repository"
                    .to_owned(),
                1,
            )
        })?
    } else {
        let err_raw = String::from_utf8_lossy(&gh_out.stderr).to_ascii_lowercase();
        if err_raw.contains("already exists")
            && let Some(found) = lookup_existing_pr(
                &gh_bin,
                &w.leader,
                &branch,
                &base,
                &sha,
                repo_slug.as_deref(),
            )
        {
            found
        } else {
            return Err((
                format!(
                    "publish: gh pr create failed: {}",
                    sanitize_stderr(&gh_out.stderr)
                ),
                1,
            ));
        }
    };

    let lock = TimedLock::acquire(
        &control::control_lock_path(&w.common),
        "publish",
        PUBLISH_LOCK_TIMEOUT,
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| (format!("publish: control lock failed: {e}"), 3))?;
    let recheck = control::read(&w.common)
        .map_err(|e| (format!("publish: control ledger unreadable: {e}"), 1))?;
    if let Some(ctl) = recheck
        && let Some(pr) = ctl.prs_by_run.get(&opts.run)
    {
        control::sync_control_ledger(&w.common, &lock)
            .map_err(|e| (format!("publish: control ledger sync failed: {e}"), 1))?;
        let body = json!({
            "run": pr.run,
            "sha": pr.sha,
            "url": pr.url,
            "number": pr.number,
            "branch": branch,
            "already_opened": true,
        });
        return Ok((crate::line(&body), 0));
    }
    let payload = json!({
        "run": opts.run,
        "sha": sha,
        "url": url,
        "number": number,
    });
    control::append_under_lock(&w.common, &lock, "pr.opened", payload)
        .map_err(|e| (format!("publish: failed to record pr.opened: {e}"), 1))?;

    let body = json!({
        "run": opts.run,
        "sha": sha,
        "url": url,
        "number": number,
        "branch": branch,
    });
    Ok((crate::line(&body), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0192f3a4-5b6c-7000-8000-000000000001";

    #[test]
    fn parse_publish_flags() {
        let p = parse(&["--run", ID, "--base", "main", "--draft"]).unwrap();
        assert_eq!(p.run, ID);
        assert_eq!(p.base.as_deref(), Some("main"));
        assert!(p.draft);
        assert!(parse(&["--draft"]).is_none());
        assert!(parse(&["--run", "not-a-uuid"]).is_none());
    }

    #[test]
    fn pr_url_and_slug_parsing() {
        assert_eq!(
            parse_pr_number_strict("https://github.com/org/repo/pull/42"),
            Some(42)
        );
        assert_eq!(
            parse_pr_number_strict("https://github.com/org/repo/pull/7/"),
            Some(7)
        );
        assert_eq!(
            parse_pr_number_strict("https://github.com/org/repo/pull/0"),
            None
        );
        assert_eq!(
            parse_pr_number_strict("https://github.com/org/repo/issues/7"),
            None
        );
        assert_eq!(extract_pr_url_and_number("not a url", None), None);
        assert_eq!(
            extract_pr_url_and_number("https://github.com/org/repo/issues/12", None),
            None
        );
        assert_eq!(
            extract_pr_url_and_number("https://github.com/org/repo/pull/0", None),
            None
        );
        assert_eq!(
            extract_pr_url_and_number(
                "Creating PR...\nhttps://github.com/org/repo/pull/99\n",
                Some("org/repo")
            ),
            Some(("https://github.com/org/repo/pull/99".to_owned(), 99))
        );
        assert_eq!(
            extract_pr_url_and_number("https://github.com/other/repo/pull/99\n", Some("org/repo")),
            None
        );
        assert_eq!(
            parse_github_repo_slug("git@github.com:org/repo.git"),
            Some("org/repo".to_owned())
        );
        assert_eq!(
            parse_github_repo_slug("https://github.com/org/repo.git"),
            Some("org/repo".to_owned())
        );
        assert_eq!(parse_github_repo_slug("/tmp/bare/origin.git"), None);
        for path in ["./repo.git", "../repo.git", "org/.", "org/..", "org/...git"] {
            let url = format!("https://github.com/{path}");
            assert_eq!(parse_github_repo_slug(&url), None, "{url}");
        }
    }

    #[test]
    fn looks_like_remote_url_distinguishes_scp_from_local_paths() {
        for remote in [
            "host:repo.git",
            "host:org/repo.git",
            "[::1]:repo.git",
            "user@host:repo.git",
            "ext::sh -c true",
            "foo/bar://baz",
            "https://example.com/org/repo.git",
        ] {
            assert!(looks_like_remote_url(remote), "{remote}");
        }
        for local in [
            "./host:repo.git",
            "../host:repo.git",
            "/tmp/host:repo.git",
            "sub/host:repo.git",
            "docs",
        ] {
            assert!(!looks_like_remote_url(local), "{local}");
        }
    }

    #[test]
    fn sanitize_stderr_checks_secrets_before_truncation() {
        let prefix = "x".repeat(300);
        let with_late_secret = format!("{prefix} ghp_1234567890abcdefghijklmnopqrstuvwxyz1234");
        assert_eq!(sanitize_stderr(with_late_secret.as_bytes()), "<redacted>");
    }

    #[test]
    fn sanitize_stderr_redacts_url_userinfo() {
        for scheme in ["http", "https"] {
            let stderr = format!(
                "fatal: failed to access '{scheme}://user:secret_tok@github.com/example/repo.git'"
            );
            assert_eq!(sanitize_stderr(stderr.as_bytes()), "<redacted>");
        }
    }

    #[test]
    fn sanitize_stderr_redacts_percent_encoded_tokens_and_userinfo() {
        for sample in [
            "fatal: failed to access 'https://user%3Asecret_tok%40github.com/example/repo.git'",
            "fatal: failed to access 'https://user%3Asecret%2Fpart%40github.com/example/repo.git'",
            "fatal: failed to access 'https://token%40github.com/example/repo.git'",
            "fatal: invalid remote 'https%3A%2F%2Fuser%3Asecret_tok%40github.com%2Fexample%2Frepo.git'",
            "https%3A%2F%2Fuser%3Apass%2Fword%40example.com",
            "https%253A%252F%252Fuser%3Apass%2Fword%2540example.com",
            "https%253A%2F%252Ftoken%2Fpart%2540example.com",
            "user:pass@localhost",
            "user%3Apass%2Fword%2540example.com",
            "https://user:pass'word@example.com/repo.git",
            "https://token'word@example.com/repo.git",
            "https://user:pass'word%2Fpart@example.com/repo.git",
            "https://user%3Apass'word%2Fpart%40example.com/repo.git",
            "https://token'word%2Fpart%40example.com/repo.git",
            "https%3A%2F%2Fuser%3Apass'word%2Fpart%40example.com",
            "https://user:pass/word'x@example.com",
            "https://user:pass/a/b'c@example.com",
            "user:pass'word@example.com",
            "user%3Apass'word%2Fpart%40example.com",
            "user%3Apass'word/part%40example.com",
            "user:pass/a/b'c@example.com",
            "fatal: unable to access 'https://user:pass'word%2Fpart%40github.com/org/repo.git/'",
            "fatal: failed to access 'https://github.com/example/repo.git?access%5Ftoken=secret_val'",
            "fatal: failed to access 'https://github.com/example/repo.git?token%3Dsecret_val'",
            "fatal: failed to access 'https://github.com/example/repo.git?x=1%26api%5Fkey%3Dsecret_val'",
            "fatal: failed to access 'https://github.com/example/repo.git?access%255Ftoken=secret_val'",
            "ghp%5F1234567890abcdefghijklmnopqrstuvwxyz1234",
        ] {
            assert_eq!(sanitize_stderr(sample.as_bytes()), "<redacted>", "{sample}");
        }
        for benign in [
            "fatal: repository 'file://localhost/tmp/%62are.git' not found",
            "https://example.com/path/user@example.com",
            "fatal: repository 'https://example.com/org/repo.git' not found",
            "fatal: unable to access 'https://example.com': contact user@example.com",
            "https://example.com:8080/path/user@example.com",
            "https://[::1]:8080/path/user@example.com",
            "{\"author\":\"user@example.com\"}",
        ] {
            assert_ne!(sanitize_stderr(benign.as_bytes()), "<redacted>", "{benign}");
        }
        for depth in [5, 16, 17] {
            let escape = |tail| format!("%{}{tail}", "25".repeat(depth - 1));
            let sample = format!(
                "https{}{}{}user{}pass{}word{}example.com",
                escape("3A"),
                escape("2F"),
                escape("2F"),
                escape("3A"),
                escape("2F"),
                escape("40"),
            );
            assert_eq!(sanitize_stderr(sample.as_bytes()), "<redacted>", "{depth}");
        }
    }

    #[test]
    fn ipv6_host_check_bounds_the_bracket_scan() {
        let longest = "[ffff:ffff:ffff:ffff:ffff:ffff:255.255.255.255]";
        let with_port = format!("{longest}:8080/path/user@example.com");
        assert_eq!(ipv6_host_len(with_port.as_bytes()), Some(longest.len()));
        let too_long = format!("[{}]", "f".repeat(46));
        assert_eq!(ipv6_host_len(too_long.as_bytes()), None);
        let unterminated = "https://[".repeat(4096);
        assert_ne!(sanitize_stderr(unterminated.as_bytes()), "<redacted>");
    }

    #[test]
    fn resolve_origin_push_slug_validates_transport_and_allows_identical_urls() {
        let dir = std::env::temp_dir().join(format!("af-pub-origin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let leader = dir.join("repo");
        let common = leader.join(".git");
        std::fs::create_dir_all(&leader).unwrap();
        let resolve =
            || resolve_origin_push_slug(Path::new("git"), Path::new("/dev/null"), &leader);
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&leader)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?} -> {out:?}");
        };
        git(&["init", "-q", "-b", "main"]);

        let (why_missing, code_missing) = resolve().unwrap_err();
        assert_eq!(code_missing, 1);
        assert!(why_missing.starts_with("publish: "), "{why_missing}");

        git(&[
            "remote",
            "add",
            "origin",
            "https://github.com/example/repo.git",
        ]);
        resolve().unwrap();

        git(&[
            "remote",
            "set-url",
            "--push",
            "origin",
            "https://github.com/example/repo.git",
        ]);
        git(&[
            "remote",
            "set-url",
            "--add",
            "--push",
            "origin",
            "https://github.com/other/repo.git",
        ]);
        let (why_multi, code_multi) = resolve().unwrap_err();
        assert_eq!(code_multi, 1);
        assert!(
            why_multi.contains("multiple distinct push URLs"),
            "{why_multi}"
        );

        git(&[
            "config",
            "--replace-all",
            "remote.origin.pushurl",
            "https://github.com/example/repo.git",
        ]);
        git(&[
            "config",
            "--add",
            "remote.origin.pushurl",
            "https://github.com/example/repo.git",
        ]);
        assert_eq!(resolve().unwrap().as_deref(), Some("example/repo"));

        git(&["remote", "remove", "origin"]);
        git(&[
            "remote",
            "add",
            "origin",
            "https://gitlab.example.com/org/repo.git",
        ]);
        let (why_invalid, code_invalid) = resolve().unwrap_err();
        assert_eq!(code_invalid, 1);
        assert!(
            why_invalid.contains("cannot parse GitHub owner/repo"),
            "{why_invalid}"
        );

        let local_bare = dir.join("bare.git");
        git(&["remote", "remove", "origin"]);
        git(&["remote", "add", "origin", local_bare.to_str().unwrap()]);
        let (why_path, code_path) = resolve().unwrap_err();
        assert_eq!(code_path, 1);
        assert!(why_path.contains("origin"), "{why_path}");
        std::fs::create_dir_all(&local_bare).unwrap();
        let (why_empty_dir, code_empty_dir) = resolve().unwrap_err();
        assert_eq!(code_empty_dir, 1);
        assert!(why_empty_dir.contains("origin"), "{why_empty_dir}");
        assert!(why_empty_dir.contains("Git repository"), "{why_empty_dir}");

        let empty_subdir = leader.join("empty-subdir");
        std::fs::create_dir_all(&empty_subdir).unwrap();
        git(&["remote", "set-url", "origin", "empty-subdir"]);
        let (why_subdir, code_subdir) = resolve().unwrap_err();
        assert_eq!(code_subdir, 1);
        assert!(why_subdir.contains("Git repository"), "{why_subdir}");

        let empty_file_url = format!("file://{}", local_bare.display());
        git(&["remote", "set-url", "origin", &empty_file_url]);
        let (why_empty_file, code_empty_file) = resolve().unwrap_err();
        assert_eq!(code_empty_file, 1);
        assert!(
            why_empty_file.contains("Git repository"),
            "{why_empty_file}"
        );

        git(&["init", "--bare", "-q", local_bare.to_str().unwrap()]);
        git(&["remote", "set-url", "origin", local_bare.to_str().unwrap()]);
        resolve().unwrap();
        git(&["config", "remote.origin.vcs", "ext"]);
        let (why_vcs, code_vcs) = resolve().unwrap_err();
        assert_eq!(code_vcs, 1);
        assert!(why_vcs.contains("remote.origin.vcs"), "{why_vcs}");
        git(&["config", "--unset", "remote.origin.vcs"]);
        resolve().unwrap();
        let local_url = format!("file://localhost{}/%62are.git", dir.display());
        git(&["remote", "set-url", "origin", &local_url]);
        resolve().unwrap();
        let encoded_path = format!("{}/%62are.git", dir.display()).replace('/', "%2F");
        let encoded_path_url = format!("file://localhost{encoded_path}");
        git(&["remote", "set-url", "origin", &encoded_path_url]);
        resolve().unwrap();

        let docs = leader.join("docs");
        std::fs::create_dir(&docs).unwrap();
        let rewrite_to_bare = format!("url.{}.insteadOf", local_bare.display());
        git(&["config", &rewrite_to_bare, docs.to_str().unwrap()]);
        git(&["remote", "set-url", "origin", "docs"]);
        let (why_rewrite, code_rewrite) = resolve().unwrap_err();
        assert_eq!(code_rewrite, 1);
        assert!(why_rewrite.contains("Git repository"), "{why_rewrite}");

        git(&["config", "--unset", &rewrite_to_bare]);
        git(&["init", "--bare", "-q", "docs.git"]);
        resolve().unwrap();
        let docs_file_url = format!("file://localhost{}/%64ocs", leader.display());
        git(&["remote", "set-url", "origin", &docs_file_url]);
        resolve().unwrap();

        let rewrite_to_empty = format!("url.{}.insteadOf", empty_subdir.display());
        git(&["config", &rewrite_to_empty, docs.to_str().unwrap()]);
        git(&["init", "-q", docs.to_str().unwrap()]);
        resolve().unwrap();
        git(&["remote", "set-url", "origin", "docs"]);
        resolve().unwrap();

        let scp_repo = leader.join("host:repo.git");
        let scp_nested = leader.join("host:org").join("repo.git");
        std::fs::create_dir_all(&scp_nested).unwrap();
        git(&["init", "--bare", "-q", scp_repo.to_str().unwrap()]);
        git(&["init", "--bare", "-q", scp_nested.to_str().unwrap()]);
        for remote in ["host:repo.git", "host:org/repo.git", "[::1]:repo.git"] {
            git(&["remote", "set-url", "origin", remote]);
            let (why_scp, code_scp) = resolve().unwrap_err();
            assert_eq!(code_scp, 1, "{remote} -> {why_scp}");
            assert!(
                why_scp.contains("cannot parse GitHub owner/repo"),
                "{remote} -> {why_scp}"
            );
        }
        for local_rel in ["./host:repo.git", "./host:org/repo.git"] {
            git(&["remote", "set-url", "origin", local_rel]);
            resolve().unwrap();
        }

        for (raw_url, leaked) in [
            (
                "http://user:secret_tok@github.com/example/repo.git",
                "secret_tok",
            ),
            (
                "https://user:secret_tok@github.com/example/repo.git",
                "secret_tok",
            ),
            (
                "https://user%3Asecret_tok%40github.com/example/repo.git",
                "secret_tok",
            ),
            (
                "https://github.com/example/repo.git?access%5Ftoken=secret_val",
                "secret_val",
            ),
        ] {
            git(&["remote", "set-url", "origin", raw_url]);
            let (why_secret, code_secret) = resolve().unwrap_err();
            assert_eq!(code_secret, 1);
            assert!(
                why_secret.contains("cannot parse GitHub owner/repo"),
                "{why_secret}"
            );
            assert!(!why_secret.contains(leaked), "{why_secret}");
            assert!(!why_secret.contains("access%5Ftoken"), "{why_secret}");
        }

        let git_config_path = common.join("config");
        let existing_cfg = std::fs::read_to_string(&git_config_path).unwrap();
        std::fs::write(
            &git_config_path,
            format!(
                "{existing_cfg}\n[remote \"origin\"]\n\turl = \"https://github.com/example/repo?access%5Ftoken=secret_val\n"
            ),
        )
        .unwrap();
        let (why_cfg, code_cfg) = resolve().unwrap_err();
        assert_eq!(code_cfg, 1);
        assert!(why_cfg.contains("origin"), "{why_cfg}");
        assert!(!why_cfg.contains("secret_val"), "{why_cfg}");
        assert!(!why_cfg.contains("access%5Ftoken"), "{why_cfg}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_origin_push_slug_preserves_home_relative_push_path() {
        const FIXTURE: &str = "AF_PUBLISH_LOCAL_HOME_FIXTURE";
        let Some(dir) = std::env::var_os(FIXTURE).map(PathBuf::from) else {
            let dir = std::env::temp_dir().join(format!("af-pub-home-{}", std::process::id()));
            let out = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "publish::tests::resolve_origin_push_slug_preserves_home_relative_push_path",
                ])
                .env_clear()
                .env(FIXTURE, &dir)
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("HOME", dir.join("home"))
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stdout)
            );
            return;
        };
        let leader = dir.join("repo");
        let bare = dir.join("home/bare.git");
        std::fs::create_dir_all(&leader).unwrap();
        std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
        let git_bin = Path::new("git");
        let git = |args: &[&str]| {
            let out = Command::new(git_bin)
                .args(args)
                .current_dir(&leader)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?} -> {out:?}");
        };
        git(&["init", "-q"]);
        git(&["init", "--bare", "-q", bare.to_str().unwrap()]);
        git(&["remote", "add", "origin", "./unused-fetch.git"]);
        git(&["remote", "set-url", "--push", "origin", "~/bare.git"]);
        let resolve = || resolve_origin_push_slug(git_bin, Path::new("/dev/null"), &leader);
        assert_eq!(resolve(), Ok(None));

        let user = Command::new("id").arg("-un").output().unwrap();
        assert!(user.status.success());
        let login = std::str::from_utf8(&user.stdout).unwrap().trim();
        git(&[
            "init",
            "--bare",
            "-q",
            bare.parent().unwrap().to_str().unwrap(),
        ]);
        git(&["remote", "set-url", "--push", "origin", "~"]);
        assert_eq!(resolve(), Ok(None));
        assert_eq!(
            local_git_path(git_bin, &leader, OsStr::new(&format!("~{login}"))),
            af_sandbox::supervise::named_user_home(login),
        );
        let named = format!(
            "~{login}/{}{}",
            "../".repeat(32),
            bare.strip_prefix("/").unwrap().display()
        );
        git(&["remote", "set-url", "--push", "origin", &named]);
        assert_eq!(resolve(), Ok(None));

        let literal_tilde_path = leader.join("~/missing.git");
        git(&["init", "--bare", "-q", literal_tilde_path.to_str().unwrap()]);
        git(&["remote", "set-url", "--push", "origin", "~/missing.git"]);
        let (why, code) = resolve().unwrap_err();
        assert_eq!(code, 1);
        assert!(why.contains("not a local Git repository"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn system_configuration_switch_uses_git_boolean_syntax() {
        let git = Path::new("git");
        let cwd = std::env::current_dir().unwrap();
        for (value, expected) in [
            ("00", Some(false)),
            ("0k", Some(false)),
            ("-0", Some(false)),
            ("3k", Some(true)),
            ("oFF", Some(false)),
            ("unexpected", None),
        ] {
            assert_eq!(git_config_bool(git, &cwd, OsStr::new(value)), expected);
        }
    }

    #[test]
    fn local_probe_checks_protected_safe_directory_without_transport_config() {
        const FIXTURE: &str = "AF_PUBLISH_LOCAL_CONFIG_FIXTURE";
        let Some(dir) = std::env::var_os(FIXTURE).map(PathBuf::from) else {
            let dir = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("af-pub-local-config-{}", std::process::id()));
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "publish::tests::local_probe_checks_protected_safe_directory_without_transport_config"])
                .env_clear()
                .env(FIXTURE, &dir)
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("HOME", &dir)
                .env("GIT_CONFIG_GLOBAL", dir.join("config-dir/global.cfg"))
                .env("GIT_CONFIG_SYSTEM", dir.join("system.cfg"))
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stdout)
            );
            return;
        };
        std::fs::create_dir_all(&dir).unwrap();
        let git_bin = Path::new("git");
        assert!(
            Command::new(git_bin)
                .args(["init", "-q"])
                .current_dir(&dir)
                .status()
                .unwrap()
                .success()
        );
        let leader_config = dir.join(".git/config");
        let base = std::fs::read_to_string(&leader_config).unwrap();
        std::fs::write(
            &leader_config,
            format!("{base}\n[safe]\n directory = *\n[remote \"fixture\"]\n url = https://repo-only.invalid/project\n"),
        )
        .unwrap();
        for repo in ["target.git", "other.git"] {
            let init = Command::new(git_bin)
                .args(["init", "--bare", "-q", repo])
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(init.status.success());
        }
        let target = dir.join("target.git");
        let other = dir.join("other.git");
        let config = target.join("config");
        std::fs::write(dir.join("ignored.cfg"), "invalid syntax!\n").unwrap();
        let base = std::fs::read_to_string(&config).unwrap();
        std::fs::write(
            &config,
            format!("{base}\n[safe]\n directory = *\n[include]\n path = ../ignored.cfg\n"),
        )
        .unwrap();
        let foreign_owner = u32::MAX - 1;
        let shared =
            |path: &Path| is_local_git_repo(git_bin, &dir, path.as_os_str(), foreign_owner);
        assert!(is_local_git_repo(
            git_bin,
            &dir,
            target.as_os_str(),
            rustix::process::geteuid().as_raw()
        ));
        assert!(!shared(&target));
        std::fs::write(
            dir.join("system.cfg"),
            "[safe]\n directory = ~/target.git\n[include]\n path = missing.cfg\n",
        )
        .unwrap();
        assert!(shared(&target), "missing system include");
        std::fs::write(
            dir.join("system.cfg"),
            "[include]\n path = ignored.cfg\n[safe]\n directory = *\n",
        )
        .unwrap();
        assert!(!shared(&target), "malformed protected include");
        std::fs::write(
            dir.join("ignored.cfg"),
            "[url \"ext::fixture-helper\"]\n insteadOf = ./missing.git\n",
        )
        .unwrap();
        let config_dir = dir.join("config-dir");
        std::fs::create_dir_all(&config_dir).unwrap();
        let global = config_dir.join("global.cfg");
        std::fs::write(
            &global,
            "[include]\n path = ../ignored.cfg\n[safe]\n directory\n directory = ~/target.git\n[url \"ext::fixture-helper\"]\n insteadOf = ./missing.git\n",
        )
        .unwrap();
        assert!(shared(&target));
        assert!(!shared(&other));
        assert!(!shared(Path::new("./missing.git")));
        assert!(shared(Path::new(&format!(
            "file://localhost{}",
            target.display()
        ))));
        std::fs::write(dir.join("reset.cfg"), "[safe]\n directory =\n").unwrap();
        let match_target = "[safe]\n directory =\n directory = ~/target.git\n";
        for path in ["reset.cfg", "~/missing.cfg"] {
            std::fs::write(
                &global,
                format!("{match_target}[include]\n path = {path}\n"),
            )
            .unwrap();
            assert!(shared(&target), "missing include {path}");
        }
        for path in [
            "../reset.cfg",
            "~/reset.cfg",
            "../reset.cfg/not-a-directory",
        ] {
            std::fs::write(
                &global,
                format!("{match_target}[include]\n path = {path}\n"),
            )
            .unwrap();
            assert!(!shared(&target), "reset or unsafe include {path}");
        }
        std::fs::write(&global, "[include]\n path = ../reset.cfg\n").unwrap();
        assert!(!shared(&target));
        std::fs::create_dir(config_dir.join("nested")).unwrap();
        std::fs::write(
            config_dir.join("nested/trust.cfg"),
            "[safe]\n directory = ~/target.git\n[include]\n path = missing.cfg\n",
        )
        .unwrap();
        std::fs::write(
            config_dir.join("bridge.cfg"),
            "[include]\n path = nested/trust.cfg\n",
        )
        .unwrap();
        std::fs::write(
            &global,
            "[safe]\n directory =\n[include]\n path = bridge.cfg\n",
        )
        .unwrap();
        assert!(shared(&target), "nested relative include");
        assert!(!shared(&other));
        std::fs::write(
            config_dir.join("nested/trust.cfg"),
            "[safe]\n directory = ~/target.git\n[include]\n path = ../bridge.cfg/not-a-directory\n",
        )
        .unwrap();
        assert!(!shared(&target), "unsafe nested include");
        std::fs::write(
            config_dir.join("nested/trust.cfg"),
            "[safe]\n directory = ~/target.git\n",
        )
        .unwrap();
        std::fs::write(
            &global,
            "[safe]\n directory =\n[includeIf \"gitdir:**\"]\n path = nested/trust.cfg\n",
        )
        .unwrap();
        assert!(
            !shared(&target),
            "protected lookup has no repository context"
        );
        std::fs::write(
            &global,
            "[safe]\n directory =\n[includeIf \"hasconfig:remote.*.url:https://repo-only.invalid/**\"]\n path = nested/trust.cfg\n",
        )
        .unwrap();
        assert!(
            !shared(&target),
            "repository URL cannot activate a protected include"
        );
        std::fs::write(
            dir.join("system.cfg"),
            "[remote \"fixture\"]\n url = https://example.invalid/project\n",
        )
        .unwrap();
        std::fs::write(
            &global,
            "[includeIf \"hasconfig:remote.*.url:https://example.invalid/**\"]\n path = nested/trust.cfg\n",
        )
        .unwrap();
        assert!(
            shared(&target),
            "conditional include from protected configuration"
        );
        assert!(!shared(&other));
        std::fs::write(
            &global,
            format!(
                "{match_target}[includeIf \"hasconfig:remote.*.url:https://inactive.invalid/**\"]\n path = bridge.cfg/not-a-directory\n[includeIf \"hasconfig:remote.*.url:https://active.invalid/**\"]\n path = ../reset.cfg\n"
            ),
        )
        .unwrap();
        assert!(shared(&target), "inactive conditional include path");
        std::fs::write(
            dir.join("system.cfg"),
            "[remote \"fixture\"]\n url = https://active.invalid/project\n",
        )
        .unwrap();
        assert!(!shared(&target), "active conditional include resets trust");
        std::fs::write(dir.join("reset.cfg"), "invalid syntax!\n").unwrap();
        assert!(!shared(&target), "malformed active conditional include");
        let pattern = dir.join("fixtures");
        std::fs::create_dir_all(&pattern).unwrap();
        let child = pattern.join("child.git");
        std::fs::rename(&target, &child).unwrap();
        std::fs::write(
            &global,
            format!(
                "[safe]\n directory =\n directory = {}/*/\n",
                pattern.display()
            ),
        )
        .unwrap();
        assert!(!shared(&child));
        std::fs::write(
            &global,
            format!(
                "[safe]\n directory =\n directory = {}\n directory = ~invalid r15 login/unused\n",
                child.display(),
            ),
        )
        .unwrap();
        assert!(!shared(&child));
        std::fs::write(
            &global,
            format!(
                "[safe]\n directory =\n directory = {}/*\n",
                pattern.display()
            ),
        )
        .unwrap();
        let version = git_version(git_bin, &dir).unwrap();
        assert_eq!(shared(&child), version >= (2, 45, 3));
        std::os::unix::fs::symlink(&other, pattern.join("*")).unwrap();
        assert!(!shared(&child));
        assert_eq!(shared(&other), version >= (2, 47, 0));
        std::fs::write(
            &global,
            format!(
                "[safe]\n directory =\n directory = {}/CHILD.GIT\n",
                pattern.display()
            ),
        )
        .unwrap();
        assert!(!shared(&child));
        let pointer = dir.join("pointer");
        std::fs::write(&pointer, "gitdir: other.git\n").unwrap();
        assert!(is_local_git_repo(
            git_bin,
            &dir,
            OsStr::new("pointer///"),
            rustix::process::geteuid().as_raw(),
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn local_probe_ignores_sender_command_scope_trust() {
        const FIXTURE: &str = "AF_PUBLISH_LOCAL_COMMAND_CONFIG_FIXTURE";
        let Some(dir) = std::env::var_os(FIXTURE).map(PathBuf::from) else {
            let fixture =
                std::env::temp_dir().join(format!("af-pub-local-command-{}", std::process::id()));
            for source in ["count", "parameters"] {
                let dir = fixture.join(source);
                let mut test = Command::new(std::env::current_exe().unwrap());
                test.args([
                    "--exact",
                    "publish::tests::local_probe_ignores_sender_command_scope_trust",
                ])
                .env_clear()
                .env(FIXTURE, &dir)
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("HOME", &dir)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null");
                if source == "count" {
                    test.env("GIT_CONFIG_COUNT", "1")
                        .env("GIT_CONFIG_KEY_0", "safe.directory")
                        .env("GIT_CONFIG_VALUE_0", "*");
                } else {
                    test.env("GIT_CONFIG_PARAMETERS", "'safe.directory=*'");
                }
                let out = test.output().unwrap();
                assert!(
                    out.status.success(),
                    "{source}: {}",
                    String::from_utf8_lossy(&out.stdout)
                );
            }
            std::fs::remove_dir_all(&fixture).unwrap();
            return;
        };
        std::fs::create_dir_all(&dir).unwrap();
        let git_bin = Path::new("git");
        let init = Command::new(git_bin)
            .args(["init", "--bare", "-q", "target.git"])
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(init.status.success(), "{init:?}");
        assert!(!is_local_git_repo(
            git_bin,
            &dir,
            OsStr::new("target.git"),
            u32::MAX - 1
        ));
    }

    #[test]
    fn ssh_config_home_matches_the_shell_without_home() {
        const FIXTURE: &str = "AF_PUBLISH_SSH_HOME_FIXTURE";
        if std::env::var_os(FIXTURE).is_some() {
            let expected = Command::new("/bin/sh")
                .args(["-c", "printf '%s' ~/disposable-r15-config"])
                .output()
                .unwrap();
            assert!(expected.status.success());
            let actual =
                expand_ssh_config_home(Path::new("git"), Path::new("."), "~/disposable-r15-config");
            assert!(actual.is_some_and(|path| path.as_encoded_bytes() == expected.stdout));
            return;
        }
        for home in [None, Some("")] {
            let mut test = Command::new(std::env::current_exe().unwrap());
            test.args([
                "--exact",
                "publish::tests::ssh_config_home_matches_the_shell_without_home",
            ])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env(FIXTURE, "1");
            if let Some(home) = home {
                test.env("HOME", home);
            }
            assert!(test.output().unwrap().status.success(), "HOME={home:?}");
        }
    }

    #[test]
    fn resolve_origin_push_slug_requires_github_ssh_alias() {
        use std::os::unix::fs::PermissionsExt;

        let Some(dir) = std::env::var_os("AF_PUBLISH_SSH_FIXTURE").map(PathBuf::from) else {
            let dir = std::env::temp_dir().join(format!("af-pub-ssh-alias-{}", std::process::id()));
            let path = std::env::var_os("PATH").unwrap();
            let path = std::env::join_paths(
                std::iter::once(dir.join("bin")).chain(std::env::split_paths(&path)),
            )
            .unwrap();
            let out = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "publish::tests::resolve_origin_push_slug_requires_github_ssh_alias",
                ])
                .env_clear()
                .env("AF_PUBLISH_SSH_FIXTURE", &dir)
                .env("PATH", path)
                .env("HOME", dir.join("home"))
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr),
            );
            return;
        };
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?} -> {out:?}");
            out.stdout
        };
        let ssh_bin = dir.join("bin/ssh");
        let ssh_config = dir.join("ssh_config");
        let calls = dir.join("calls");
        std::fs::write(
            &ssh_config,
            "Host github-work\n  HostName github.com\n  User git\nHost github-443\n  HostName ssh.github.com\n  Port 443\n  User git\nHost other-work\n  HostName example.invalid\n  User git\n",
        )
        .unwrap();
        std::fs::write(
            &ssh_bin,
            r#"#!/bin/sh
fixture=${0%/bin/ssh}
printf 'ssh\n' >> "$fixture/calls"
printf '%s\n' "$@" > "$fixture/argv"
[ "$1" = -G ] && [ "$SHELL" = /dev/null ] || exit 1
config=$fixture/ssh_config
port_arg=
while getopts 'G4vE:F:o:p:' flag; do
    case $flag in
        E) [ "$OPTARG" = "$fixture/probe.log" ] && : > "$OPTARG" ;;
        F) config=$OPTARG ;;
        p) port_arg=$OPTARG ;;
        G|4|v|o) ;;
        *) exit 1 ;;
    esac
done
shift "$((OPTIND - 1))"
printf '%s\n' "$config" > "$fixture/config-arg"
case "$2" in
    "git-receive-pack 'example/repo.git'"|"git-receive-pack '/example/repo.git'") ;;
    *) exit 1 ;;
esac
[ "$config" -ef "$fixture/ssh_config" ] || [ "$config" -ef "$fixture/ssh config" ] || exit 1
awk -v host="${1#git@}" -v port_arg="$port_arg" '
    $1 == "Match" { exit 1 }
    $1 == "Host" { selected = ($2 == host) }
    selected && $1 == "HostName" { print "hostname " $2; matched = 1 }
    selected && $1 == "Port" { port = $2 }
    END { if (!matched) exit 1; print "port " (port_arg ? port_arg : (port ? port : 22)) }
' "$config"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&ssh_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        git(&["init", "-q"]);
        git(&[
            "remote",
            "add",
            "origin",
            "https://github.com/other/fetch.git",
        ]);
        let resolve = || resolve_origin_push_slug(Path::new("git"), &ssh_bin, &dir);
        let alias = "github-work:example/repo.git";
        git(&["remote", "set-url", "--push", "origin", alias]);
        assert_eq!(resolve(), Ok(Some("example/repo".to_owned())));
        git(&[
            "remote",
            "set-url",
            "--push",
            "origin",
            "git@github-work:example/repo.git",
        ]);
        assert_eq!(resolve(), Ok(Some("example/repo".to_owned())));
        git(&[
            "remote",
            "set-url",
            "--push",
            "origin",
            "github-443:example/repo.git",
        ]);
        assert_eq!(resolve(), Ok(Some("example/repo".to_owned())));

        for (url, destination, port) in [
            ("git@github-work:/example/repo.git", "git@github-work", None),
            (
                "ssh://git@github-work/example/repo.git",
                "git@github-work",
                None,
            ),
            (
                "ssh://github-work:22/example/repo.git",
                "github-work",
                Some("22"),
            ),
            (
                "ssh://git@github-443:443/example/repo.git",
                "git@github-443",
                Some("443"),
            ),
            (
                "ssh://g%69t%40github%2Dwork%3A%32%32/exampl%65%2Frepo%2Egit",
                "git@github-work",
                Some("22"),
            ),
            (
                "ssh://github-443:%34%34%33%2Fexample/repo.git",
                "github-443",
                Some("443"),
            ),
        ] {
            git(&["remote", "set-url", "--push", "origin", url]);
            assert_eq!(resolve(), Ok(Some("example/repo".to_owned())), "{url}");
            let argv = std::fs::read_to_string(dir.join("argv")).unwrap();
            let mut expected = vec!["-G"];
            if let Some(port) = port {
                expected.extend(["-p", port]);
            }
            expected.extend(["--", destination, "git-receive-pack '/example/repo.git'"]);
            assert_eq!(argv.lines().collect::<Vec<_>>(), expected, "{url}");
        }
        for url in [
            "github-work://example/repo.git",
            "github-work:example%2Frepo.git",
            "ssh://github-work/%2Fexample/repo.git",
            "ssh://github-work/example/%2e%2e",
            "ssh://github-work/example%2Frepo%2Fextra",
            "ssh://github-work/example/repo%0A.git",
            "ssh://github-work/example/repo%00.git",
            "ssh://github-work/example/repo%252F.git",
            "ssh://github-work/example/repo%2.git",
            "ssh://github-work/example/repo%ZZ.git",
            "ssh://github-work/example/repo%FF.git",
            "ssh://github-work/example/repo%27.git",
            "ssh://git%40%2Dgithub-work/example/repo.git",
            "ssh://git%40github%0D-work/example/repo.git",
            "ssh://other%40github-work/example/repo.git",
            "ssh://github-work:%2B22/example/repo.git",
            "ssh://github-work:%32%32%09/example/repo.git",
            "ssh://github-work:0/example/repo.git",
            "ssh://github-work:65536/example/repo.git",
        ] {
            let before = std::fs::read(&calls).unwrap();
            git(&["remote", "set-url", "--push", "origin", url]);
            assert!(resolve().is_err(), "{url}");
            assert_eq!(std::fs::read(&calls).unwrap(), before, "{url}");
        }
        git(&[
            "remote",
            "set-url",
            "--push",
            "origin",
            "ssh://github-work:443/example/repo.git",
        ]);
        assert!(resolve().is_err());
        git(&[
            "remote",
            "set-url",
            "--push",
            "origin",
            "github-443:example/repo.git",
        ]);

        let config = af_install::claude::shell_quote(ssh_config.to_str().unwrap());
        git(&["config", "core.sshCommand", &format!("ssh -F {config}")]);
        assert_eq!(resolve(), Ok(Some("example/repo".to_owned())));
        let log = dir.join("probe.log");
        let log_arg = af_install::claude::shell_quote(log.to_str().unwrap());
        for (option, retained) in [
            (format!("-E {log_arg}"), None),
            (format!("-E{log_arg}"), None),
            (format!("-vE {log_arg}"), Some("-v")),
            (format!("-4vE{log_arg}"), Some("-4v")),
        ] {
            let command = format!("ssh -F {config} -o 'SendEnv -E' {option}");
            git(&["config", "core.sshCommand", &command]);
            assert_eq!(resolve(), Ok(Some("example/repo".to_owned())), "{option}");
            assert!(!log.exists(), "{option}");
            let argv = std::fs::read_to_string(dir.join("argv")).unwrap();
            let mut args = vec!["-G", "-F", ssh_config.to_str().unwrap(), "-o", "SendEnv -E"];
            args.extend(retained);
            args.extend(["--", "github-443", "git-receive-pack 'example/repo.git'"]);
            assert_eq!(argv.lines().collect::<Vec<_>>(), args, "{option}");
            assert_eq!(
                git(&["config", "--get", "core.sshCommand"]),
                format!("{command}\n").as_bytes(),
            );
        }
        let home_config = format!(
            "~/{}{}",
            "../".repeat(32),
            ssh_config.strip_prefix("/").unwrap().display()
        );
        for option in ["-F", "-vF", "-o BatchMode=yes -4F"] {
            git(&[
                "config",
                "core.sshCommand",
                &format!("ssh {option} {home_config}"),
            ]);
            assert_eq!(resolve(), Ok(Some("example/repo".to_owned())), "{option}");
        }
        let spaced_config = dir.join("ssh config");
        std::fs::copy(&ssh_config, &spaced_config).unwrap();
        let quoted_suffix = af_install::claude::shell_quote(&format!(
            "{}{}",
            "../".repeat(32),
            spaced_config.strip_prefix("/").unwrap().display()
        ));
        git(&[
            "config",
            "core.sshCommand",
            &format!("ssh -F ~/{quoted_suffix}"),
        ]);
        assert_eq!(resolve(), Ok(Some("example/repo".to_owned())));
        for literal in [
            format!("'{home_config}'"),
            format!("\"{home_config}\""),
            format!("\\{home_config}"),
        ] {
            git(&["config", "core.sshCommand", &format!("ssh -F {literal}")]);
            assert_eq!(resolve().unwrap_err().1, 1, "{literal}");
        }
        let user = Command::new("id").arg("-un").output().unwrap();
        assert!(user.status.success());
        let login = std::str::from_utf8(&user.stdout).unwrap().trim();
        let named_config = home_config.replacen('~', &format!("~{login}"), 1);
        git(&[
            "config",
            "core.sshCommand",
            &format!("ssh -F {named_config}"),
        ]);
        assert_eq!(resolve(), Ok(Some("example/repo".to_owned())));
        for literal in [
            format!("'{named_config}'"),
            format!("\"{named_config}\""),
            format!("\\{named_config}"),
            home_config.replacen('~', &format!("~'{login}'"), 1),
            home_config.replacen('~', &format!("~\\{login}"), 1),
        ] {
            git(&["config", "core.sshCommand", &format!("ssh -F {literal}")]);
            assert_eq!(resolve().unwrap_err().1, 1, "{literal}");
            assert_eq!(
                std::fs::read_to_string(dir.join("config-arg")).unwrap(),
                format!("{named_config}\n")
            );
        }
        git(&["config", "--unset", "core.sshCommand"]);

        for url in [
            "other-work:example/repo.git",
            "unknown-work:example/repo.git",
            "github-work:repo.git",
            "github-work:example/../repo.git",
            "github-work::example/repo.git",
        ] {
            git(&["remote", "set-url", "--push", "origin", url]);
            let (why, code) = resolve().unwrap_err();
            assert_eq!(code, 1, "{url} -> {why}");
            assert!(
                why.contains("cannot parse GitHub owner/repo"),
                "{url} -> {why}"
            );
        }

        git(&["remote", "set-url", "--push", "origin", alias]);
        for key in ["core.sshCommand", "remote.origin.receivepack"] {
            git(&["config", key, "false"]);
            assert_eq!(resolve().unwrap_err().1, 1, "{key}");
            git(&["config", "--unset", key]);
        }

        let foreign_ssh = dir.join("ssh");
        std::fs::copy(&ssh_bin, &foreign_ssh).unwrap();
        git(&["config", "core.sshCommand", foreign_ssh.to_str().unwrap()]);
        std::fs::write(&calls, "").unwrap();
        assert_eq!(resolve().unwrap_err().1, 1);
        assert_eq!(std::fs::read_to_string(&calls).unwrap(), "");
        git(&["config", "--unset", "core.sshCommand"]);

        let fake_gh = dir.join("gh");
        std::fs::write(
            &fake_gh,
            "#!/bin/sh\nprintf 'auth\\n' >> \"${0%/*}/calls\"\n[ \"$*\" = 'auth status' ] && [ -f \"${0%/*}/authenticated\" ]\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake_gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let resolve_authenticated =
            || resolve_authenticated_publish_target(Path::new("git"), &ssh_bin, &fake_gh, &dir);
        let (why, code) = resolve_authenticated().unwrap_err();
        assert_eq!(code, 1);
        assert!(why.contains("gh auth status failed"), "{why}");
        assert_eq!(std::fs::read_to_string(&calls).unwrap(), "auth\n");
        std::fs::write(&calls, "").unwrap();
        std::fs::write(dir.join("authenticated"), "").unwrap();
        assert_eq!(resolve_authenticated(), Ok(Some("example/repo".to_owned())));
        assert_eq!(std::fs::read_to_string(&calls).unwrap(), "auth\nssh\n");

        let config = std::fs::read_to_string(&ssh_config).unwrap();
        std::fs::write(&ssh_config, format!("{config}Match exec \"exit 0\"\n")).unwrap();
        assert_eq!(resolve_authenticated().unwrap_err().1, 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn resolve_origin_push_slug_never_leaks_git_stderr() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicU64, Ordering};

        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "af-pub-origin-leak-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake_git = dir.join("git");
        std::fs::write(
            &fake_git,
            "#!/bin/sh\necho \"fatal: invalid origin 'https://user%3Asecret_tok%40github.com/example/repo?access%5Ftoken=secret_val'\" >&2\nexit 128\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake_git, std::fs::Permissions::from_mode(0o755)).unwrap();

        let (why, code) =
            resolve_origin_push_slug(&fake_git, Path::new("/dev/null"), &dir).unwrap_err();
        assert_eq!(code, 1);
        assert!(why.contains("origin"), "{why}");
        assert!(!why.contains("secret_tok"), "{why}");
        assert!(!why.contains("secret_val"), "{why}");
        assert!(!why.contains("access%5Ftoken"), "{why}");
        assert!(!why.contains("github.com"), "{why}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
