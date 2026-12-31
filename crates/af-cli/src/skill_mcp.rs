use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use af_core::ledger::sha256_hex;
use af_core::record::Payload;
use af_decl::schema::is_name;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{AtFlags, Mode, OFlags, fcntl_getfl, fcntl_setfl, fstat, open, openat, statat};
use rustix::io::{Errno, FdFlags, fcntl_setfd};
use rustix::net::{AddressFamily, SocketAddrUnix, SocketType, connect, socket, sockopt};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::store::RunDir;
use crate::{VERSION, lifecycle, principal, runsel};

const MANIFEST_MAX_BYTES: usize = 1024 * 1024;
const MAX_RPC_LINE_BYTES: usize = 1024 * 1024;
const HOST_RPC_MAX_BYTES: usize = 8192;
const HOST_RPC_TIMEOUT: Duration = Duration::from_secs(3);
const HOST_LIST_LIMIT: usize = 20;
const HOST_KEY_LEN: usize = 32;
const HOST_META_MAX_BYTES: usize = 128;
const PROBE_HOST_KEY: &str = "00000000000000000000000000000000";
const PROBE_SNAPSHOT_SHA256: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";
pub(crate) const SKILL_TOTAL_MAX_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const SKILL_MAX_FILES: usize = 512;
const URI_MAX_BYTES: usize = 2048;
const PROTOCOL_2026: &str = "2026-07-28";
const PROTOCOL_FALLBACK: &str = "2025-03-26";
const TTL_MS: u64 = 300_000;
const INSTRUCTIONS_NUDGE: &str = "Pinned session skills are available on demand. Call skills_list (or SEP-2640 skills/list) to inspect skill descriptions and skills_get (or resources/read) only when a task matches a skill.";
const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const FILE_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);

#[derive(Debug, PartialEq, Eq)]
pub enum SourceMode {
    Run(String),
    Worktree(String),
    PinManifest(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Opts {
    pub source: SourceMode,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinManifest {
    schema: u64,
    #[serde(default, deserialize_with = "explicit_budget")]
    read_budget_bytes: Option<u64>,
    #[serde(default, deserialize_with = "explicit_string")]
    host_key: Option<String>,
    #[serde(default, deserialize_with = "explicit_string")]
    snapshot_sha256: Option<String>,
    skills: Vec<PinManifestSkill>,
}

fn explicit_budget<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<u64>, D::Error> {
    u64::deserialize(value).map(Some)
}

fn explicit_string<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    String::deserialize(value).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinManifestSkill {
    name: String,
    #[serde(default)]
    description: String,
    sha256: String,
    path: String,
    #[serde(default)]
    mandatory: bool,
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default)]
    frontmatter: Option<Map<String, Value>>,
    #[serde(default, deserialize_with = "explicit_string")]
    source: Option<String>,
    #[serde(default, deserialize_with = "explicit_string")]
    version: Option<String>,
    #[serde(default)]
    files: Vec<PinManifestFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinManifestFile {
    rel: String,
    path: String,
    sha256: String,
    #[serde(default)]
    bytes: Option<u64>,
}

#[derive(Clone, Debug)]
enum EntrySource {
    RunBundle { subdir: String, filename: String },
    ManifestPath { abs_path: PathBuf },
}

#[derive(Clone, Debug)]
struct PinnedEntry {
    rel: String,
    sha256: String,
    bytes: u64,
    source: EntrySource,
}

#[derive(Clone, Debug)]
struct PinnedSkill {
    name: String,
    description: String,
    source: Option<String>,
    version: Option<String>,
    mandatory: bool,
    sha256: String,
    bytes: u64,
    frontmatter: Map<String, Value>,
    files: BTreeMap<String, PinnedEntry>,
}

struct HostV3 {
    host_key: String,
    snapshot_sha256: String,
    probe: bool,
}

impl HostV3 {
    fn notify_list(
        &self,
        grant: &str,
        cursor: Option<&str>,
        allow_probe: bool,
    ) -> Result<(), RpcErr> {
        if self.probe {
            return if allow_probe {
                Ok(())
            } else {
                Err(host_rpc_denied())
            };
        }
        let payload = json!({
            "grant": grant,
            "op": "list",
            "cursor": cursor,
            "limit": HOST_LIST_LIMIT,
        });
        self.send_rpc(&payload)
    }

    fn notify_file_op(
        &self,
        grant: &str,
        op: &str,
        skill_name: &str,
        rel: &str,
    ) -> Result<(), RpcErr> {
        if self.probe {
            return Err(host_rpc_denied());
        }
        let payload = json!({
            "grant": grant,
            "op": op,
            "name": skill_name,
            "rel": rel,
        });
        self.send_rpc(&payload)
    }

    fn send_rpc(&self, payload: &Value) -> Result<(), RpcErr> {
        let mut line = serde_json::to_vec(payload).map_err(|_| host_rpc_unavailable())?;
        line.push(b'\n');
        if line.len() > HOST_RPC_MAX_BYTES {
            return Err(host_rpc_unavailable());
        }
        let (dir, sock) = host_socket_paths(&self.host_key)?;
        let before = verify_host_socket(&dir)?;
        let deadline = Instant::now() + HOST_RPC_TIMEOUT;
        let mut stream = connect_host_deadline(&sock, deadline)?;
        let after = verify_host_socket(&dir)?;
        if after != before {
            return Err(host_rpc_unavailable());
        }
        verify_host_peer(&stream, after.owner)?;
        write_all_deadline(&mut stream, &line, deadline)?;
        read_verdict_deadline(&mut stream, deadline)
    }
}

struct HostGrant {
    path: PathBuf,
    digest: String,
    read_budget_bytes: u64,
    host: Option<HostV3>,
}

impl HostGrant {
    fn check(&self) -> Result<(), RpcErr> {
        match read_manifest_path_nofollow(&self.path, MANIFEST_MAX_BYTES) {
            Ok(content) if sha256_hex(&content) == self.digest => Ok(()),
            _ => Err(RpcErr::resource_error("host skill grant expired")),
        }
    }
}

struct Catalog {
    host_grant: Option<HostGrant>,
    run_dir: Option<RunDir>,
    skills: BTreeMap<String, PinnedSkill>,
}

struct SessionState {
    protocol_version: String,
    initialized: bool,
    delivered: BTreeSet<String>,
    delivered_bytes: u64,
    revoked: bool,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            protocol_version: PROTOCOL_FALLBACK.to_owned(),
            initialized: false,
            delivered: BTreeSet::new(),
            delivered_bytes: 0,
            revoked: false,
        }
    }
}

fn is_valid_protocol_date(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
        && (1..=12).contains(&v[5..7].parse::<u8>().unwrap_or(0))
        && (1..=31).contains(&v[8..10].parse::<u8>().unwrap_or(0))
}

fn is_sep_2026_version(v: &str) -> bool {
    is_valid_protocol_date(v) && v >= PROTOCOL_2026
}

fn meta_protocol_version(params: &Value) -> Option<&str> {
    params
        .get("_meta")
        .and_then(|m| m.get("io.modelcontextprotocol/protocolVersion"))
        .and_then(Value::as_str)
}

impl SessionState {
    fn is_sep_2026(&self) -> bool {
        is_sep_2026_version(&self.protocol_version)
    }
}

#[derive(Debug)]
struct RpcErr {
    code: i64,
    message: String,
}

impl RpcErr {
    fn new(code: i64, msg: impl Into<String>) -> Self {
        let message = msg
            .into()
            .chars()
            .filter(|c| !c.is_control() || *c == ' ')
            .collect();
        Self { code, message }
    }
    fn invalid_request(m: impl Into<String>) -> Self {
        Self::new(-32600, m)
    }
    fn method_not_found(m: &str) -> Self {
        Self::new(-32601, format!("method not found: {m}"))
    }
    fn invalid_params(m: impl Into<String>) -> Self {
        Self::new(-32602, m)
    }
    fn resource_error(m: impl Into<String>) -> Self {
        Self::new(-32002, m)
    }
}

fn err2(msg: impl Into<String>) -> (String, u8) {
    (msg.into(), 2)
}

fn sha_err(skill_name: &str, rel: &str) -> RpcErr {
    RpcErr::resource_error(format!(
        "sha256 mismatch or unreadable pinned file for {skill_name}/{rel}"
    ))
}

pub fn parse(args: &[String]) -> Result<Opts, String> {
    let mut source: Option<SourceMode> = None;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let val = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
        if val.is_empty() {
            return Err(format!("{flag} cannot be empty"));
        }
        let next = match flag.as_str() {
            "--run" => {
                if !runsel::is_uuidv7(val) {
                    return Err(format!("--run takes a full UUIDv7, got {val:?}"));
                }
                SourceMode::Run(val.clone())
            }
            "--worktree" => SourceMode::Worktree(val.clone()),
            "--pin-manifest" => SourceMode::PinManifest(val.clone()),
            other => return Err(format!("unexpected argument {other:?}")),
        };
        if source.replace(next).is_some() {
            return Err("specify only one of --run, --worktree, or --pin-manifest".to_owned());
        }
    }
    let source = source.ok_or_else(|| {
        "mcp needs --run <uuidv7>, --worktree <int-<run>|path>, or --pin-manifest <path>".to_owned()
    })?;
    Ok(Opts { source })
}

fn host_rpc_unavailable() -> RpcErr {
    RpcErr::resource_error("host skill catalog unavailable")
}

fn host_rpc_denied() -> RpcErr {
    RpcErr::resource_error("host skill request denied")
}

fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_host_key(s: &str) -> bool {
    is_lower_hex(s, HOST_KEY_LEN)
}

pub(crate) fn is_hex_sha256(s: &str) -> bool {
    is_lower_hex(s, 64)
}

fn validate_host_meta(val: Option<String>, field: &str) -> Result<String, (String, u8)> {
    let raw = val.ok_or_else(|| err2(format!("session skill {field} is required")))?;
    if raw.is_empty()
        || raw.len() > HOST_META_MAX_BYTES
        || raw.trim() != raw
        || raw.chars().any(char::is_control)
    {
        return Err(err2(format!("invalid session skill {field}")));
    }
    Ok(raw)
}

fn host_socket_paths(host_key: &str) -> Result<(PathBuf, PathBuf), RpcErr> {
    if !is_host_key(host_key) || host_key == PROBE_HOST_KEY {
        return Err(host_rpc_unavailable());
    }
    let base = std::fs::canonicalize("/tmp").map_err(|_| host_rpc_unavailable())?;
    let dir = base.join(format!("afskill-{host_key}"));
    let sock = dir.join("rpc");
    Ok((dir, sock))
}

fn open_dir_nofollow(abs_path: &Path) -> io::Result<OwnedFd> {
    let mut comps = Vec::new();
    for comp in abs_path.components() {
        match comp {
            Component::RootDir => {}
            Component::Normal(p) => comps.push(p),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unsafe directory path",
                ));
            }
        }
    }
    let mut dir = open("/", DIR_FLAGS, Mode::empty()).map_err(io::Error::from)?;
    for part in comps {
        dir = openat(&dir, part, DIR_FLAGS, Mode::empty()).map_err(io::Error::from)?;
    }
    Ok(dir)
}

#[derive(PartialEq, Eq)]
struct HostSocketIdentity {
    owner: u32,
    dir: (i128, i128),
    sock: (i128, i128),
}

fn verify_host_socket(dir: &Path) -> Result<HostSocketIdentity, RpcErr> {
    let dir_fd = open_dir_nofollow(dir).map_err(|_| host_rpc_unavailable())?;
    let euid = rustix::process::geteuid().as_raw();
    let dir_st = fstat(&dir_fd).map_err(|_| host_rpc_unavailable())?;
    if dir_st.st_uid != euid || (dir_st.st_mode & 0o7777) != 0o700 {
        return Err(host_rpc_unavailable());
    }
    let sock_st =
        statat(&dir_fd, "rpc", AtFlags::SYMLINK_NOFOLLOW).map_err(|_| host_rpc_unavailable())?;
    if sock_st.st_uid != euid
        || (sock_st.st_mode & 0o170000) != 0o140000
        || (sock_st.st_mode & 0o7777) != 0o600
    {
        return Err(host_rpc_unavailable());
    }
    Ok(HostSocketIdentity {
        owner: euid,
        dir: (i128::from(dir_st.st_dev), i128::from(dir_st.st_ino)),
        sock: (i128::from(sock_st.st_dev), i128::from(sock_st.st_ino)),
    })
}

fn verify_host_peer(stream: &UnixStream, expected_uid: u32) -> Result<(), RpcErr> {
    #[cfg(target_os = "linux")]
    {
        let cred = sockopt::socket_peercred(stream).map_err(|_| host_rpc_unavailable())?;
        if cred.uid.as_raw() != expected_uid {
            return Err(host_rpc_unavailable());
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (stream, expected_uid);
    Ok(())
}

fn remaining_timeout(deadline: Instant) -> Result<Duration, RpcErr> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(host_rpc_unavailable())
    } else {
        Ok(left)
    }
}

fn poll_fd_deadline(
    stream: &UnixStream,
    events: PollFlags,
    deadline: Instant,
) -> Result<(), RpcErr> {
    loop {
        let rem = remaining_timeout(deadline)?;
        let ts = Timespec::try_from(rem).map_err(|_| host_rpc_unavailable())?;
        let mut fds = [PollFd::new(stream, events)];
        match poll(&mut fds, Some(&ts)) {
            Ok(0) => return Err(host_rpc_unavailable()),
            Ok(_) => {
                if fds[0].revents().contains(PollFlags::NVAL) {
                    return Err(host_rpc_unavailable());
                }
                return Ok(());
            }
            Err(Errno::INTR) => continue,
            Err(_) => return Err(host_rpc_unavailable()),
        }
    }
}

fn connect_host_deadline(sock: &Path, deadline: Instant) -> Result<UnixStream, RpcErr> {
    let addr = SocketAddrUnix::new(sock).map_err(|_| host_rpc_unavailable())?;
    let fd = socket(AddressFamily::UNIX, SocketType::STREAM, None)
        .map_err(|_| host_rpc_unavailable())?;
    fcntl_setfd(&fd, FdFlags::CLOEXEC).map_err(|_| host_rpc_unavailable())?;
    let flags = fcntl_getfl(&fd).map_err(|_| host_rpc_unavailable())?;
    fcntl_setfl(&fd, flags | OFlags::NONBLOCK).map_err(|_| host_rpc_unavailable())?;
    #[cfg(target_os = "macos")]
    sockopt::set_socket_nosigpipe(&fd, true).map_err(|_| host_rpc_unavailable())?;
    let stream = UnixStream::from(fd);
    loop {
        remaining_timeout(deadline)?;
        match connect(&stream, &addr) {
            Ok(()) | Err(Errno::ISCONN) => return Ok(stream),
            Err(Errno::INTR) => continue,
            Err(Errno::INPROGRESS | Errno::ALREADY) => {
                poll_fd_deadline(&stream, PollFlags::OUT, deadline)?;
                return match sockopt::socket_error(&stream) {
                    Ok(Ok(())) => Ok(stream),
                    _ => Err(host_rpc_unavailable()),
                };
            }
            Err(e) if e == Errno::AGAIN || e == Errno::WOULDBLOCK => {
                let wait = remaining_timeout(deadline)?.min(Duration::from_millis(10));
                std::thread::sleep(wait);
            }
            Err(_) => return Err(host_rpc_unavailable()),
        }
    }
}

fn write_all_deadline(
    stream: &mut UnixStream,
    mut data: &[u8],
    deadline: Instant,
) -> Result<(), RpcErr> {
    while !data.is_empty() {
        remaining_timeout(deadline)?;
        match stream.write(data) {
            Ok(0) => return Err(host_rpc_unavailable()),
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                poll_fd_deadline(stream, PollFlags::OUT, deadline)?;
            }
            Err(_) => return Err(host_rpc_unavailable()),
        }
    }
    Ok(())
}

fn read_verdict_deadline(stream: &mut UnixStream, deadline: Instant) -> Result<(), RpcErr> {
    let mut buf = [0u8; 4];
    let mut len = 0usize;
    loop {
        remaining_timeout(deadline)?;
        match stream.read(&mut buf[len..]) {
            Ok(0) => return Err(host_rpc_unavailable()),
            Ok(n) => {
                len += n;
                if let Some(pos) = buf[..len].iter().position(|&b| b == b'\n') {
                    return match &buf[..=pos] {
                        b"ok\n" if pos + 1 == len => Ok(()),
                        b"no\n" if pos + 1 == len => Err(host_rpc_denied()),
                        _ => Err(host_rpc_unavailable()),
                    };
                }
                if len == buf.len() {
                    return Err(host_rpc_unavailable());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                poll_fd_deadline(stream, PollFlags::IN, deadline)?;
            }
            Err(_) => return Err(host_rpc_unavailable()),
        }
    }
}

pub(crate) fn validate_rel_path(rel: &str) -> Result<(), String> {
    if !af_core::render::is_safe_rel_path_syntax(rel) {
        return Err(format!("unsafe relative skill file path {rel:?}"));
    }
    Ok(())
}

fn resolve_safe_abs_path(raw: &str, allow_relative: bool) -> Result<PathBuf, String> {
    if raw.is_empty()
        || raw.contains('\\')
        || raw.contains('\0')
        || (!allow_relative && !raw.starts_with('/'))
        || raw
            .split('/')
            .skip(usize::from(raw.starts_with('/')))
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!("unsafe file path {raw:?}"));
    }
    let path = Path::new(raw);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        let mut cwd =
            std::env::current_dir().map_err(|e| format!("cannot determine current dir: {e}"))?;
        for comp in path.components() {
            match comp {
                Component::CurDir => {}
                Component::Normal(p) => cwd.push(p),
                _ => return Err(format!("unsafe relative path {raw:?}")),
            }
        }
        cwd
    };
    if !resolved.is_absolute()
        || resolved.file_name().is_none()
        || resolved.parent().is_none()
        || resolved
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(format!("manifest path is invalid: {raw:?}"));
    }
    Ok(resolved)
}

fn scope_refusal(
    cls: principal::ScopeClass,
    detail: Option<&str>,
    verb: &str,
    run: Option<&str>,
) -> (String, u8) {
    let (tag, body) = match cls {
        principal::ScopeClass::RoleScope => (
            "forbidden_role",
            format!("`{verb}` is forbidden inside a role scope"),
        ),
        principal::ScopeClass::StartScope => (
            "forbidden_in_leaf",
            format!("`{verb}` is forbidden inside a start scope"),
        ),
        principal::ScopeClass::Error => {
            let reason =
                detail.unwrap_or("missing/corrupt scope.json or unreadable /proc/self/cgroup");
            (
                "forbidden_in_leaf",
                format!("scope classification failed ({reason}) — failing closed for `{verb}`"),
            )
        }
        principal::ScopeClass::WorkerLeaf | principal::ScopeClass::ControlOrTaskLeaf => match run {
            Some(r) => (
                "forbidden_in_leaf",
                format!("`{verb}` cannot target foreign or unowned run {r}"),
            ),
            None => (
                "forbidden_in_leaf",
                format!("`{verb}` is allowed only outside af scopes"),
            ),
        },
        principal::ScopeClass::Outside => ("forbidden_in_leaf", format!("`{verb}` unowned scope")),
    };
    err2(format!("{tag}: {body} (CONTRACTS.md §5.3)"))
}

fn check_run_scope(common: &Path, run: &str) -> Result<(), (String, u8)> {
    let (cls, owner, detail) = principal::classify_scope_with_owner(Some(common), Some(run));
    match cls {
        principal::ScopeClass::Outside => Ok(()),
        principal::ScopeClass::WorkerLeaf | principal::ScopeClass::ControlOrTaskLeaf if matches!(&owner, principal::CallerScope::Run(r) if r == run) => {
            Ok(())
        }
        _ => Err(scope_refusal(
            cls,
            detail.as_deref(),
            "skill mcp",
            Some(run),
        )),
    }
}

fn check_pin_manifest_scope() -> Result<(), (String, u8)> {
    let common = std::env::current_dir()
        .ok()
        .and_then(|d| af_git::common_dir(&d).ok());
    let (cls, owner, detail) = principal::classify_scope_with_owner(common.as_deref(), None);
    if cls == principal::ScopeClass::Outside && owner == principal::CallerScope::Outside {
        Ok(())
    } else {
        Err(scope_refusal(
            cls,
            detail.as_deref(),
            "skill mcp --pin-manifest",
            None,
        ))
    }
}

fn normalize_one_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_yaml_fence(text: &str) -> Option<String> {
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = trimmed.lines();
    if lines.next()?.trim_end_matches('\r') != "---" {
        return None;
    }
    let mut block = Vec::new();
    for line in lines {
        let clean = line.trim_end_matches('\r');
        if clean == "---" || clean == "..." {
            return Some(block.join("\n"));
        }
        block.push(clean);
    }
    None
}

fn validate_frontmatter_map(
    map: &mut Map<String, Value>,
    expected_name: &str,
    fallback_desc: &str,
) -> Result<String, String> {
    match map.get("name") {
        None => {
            map.insert("name".to_owned(), Value::String(expected_name.to_owned()));
        }
        Some(Value::String(s)) if s == expected_name => {}
        Some(other) => {
            return Err(format!(
                "frontmatter name {other} does not match pinned skill name {expected_name:?}"
            ));
        }
    }
    match map.get("description") {
        None | Some(Value::Null) => Ok(normalize_one_line(fallback_desc)),
        Some(Value::String(s)) => Ok(normalize_one_line(s)),
        Some(other) => Err(format!(
            "frontmatter description must be a string, got {other}"
        )),
    }
}

fn parse_verbatim_frontmatter(
    text: &str,
    expected_name: &str,
    fallback_desc: &str,
) -> Result<(Map<String, Value>, String), String> {
    let mut map = if let Some(yaml_body) = extract_yaml_fence(text)
        && !yaml_body.trim().is_empty()
        && let Ok(node) = af_decl::yaml::load(yaml_body.as_bytes(), "SKILL.md", 0)
        && let Value::Object(m) = node.to_json()
    {
        m
    } else if let Ok(Some(fm)) = af_install::frontmatter::parse_frontmatter(text) {
        let mut m = Map::new();
        for key in fm.keys() {
            if let Some(list) = fm.list(key) {
                m.insert(
                    key.to_owned(),
                    Value::Array(list.into_iter().map(Value::String).collect()),
                );
            } else if let Some(val) = fm.get(key) {
                m.insert(key.to_owned(), Value::String(val.to_owned()));
            }
        }
        m
    } else {
        Map::new()
    };

    let desc = validate_frontmatter_map(&mut map, expected_name, fallback_desc)?;
    Ok((map, desc))
}

pub(crate) fn verified_skill_description(
    raw: &[u8],
    expected_name: &str,
) -> Result<String, String> {
    let text = std::str::from_utf8(raw).map_err(|_| "SKILL.md is not valid UTF-8".to_owned())?;
    let (_, desc) = parse_verbatim_frontmatter(text, expected_name, "")?;
    Ok(desc)
}

fn fallback_frontmatter(name: &str, desc: &str) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("name".to_owned(), Value::String(name.to_owned()));
    map.insert("description".to_owned(), Value::String(desc.to_owned()));
    map
}

fn enforce_skill_caps(
    files: &BTreeMap<String, PinnedEntry>,
    skill_name: &str,
) -> Result<(), (String, u8)> {
    if files.len() > SKILL_MAX_FILES {
        return Err(err2(format!(
            "skill {skill_name:?} exceeds {SKILL_MAX_FILES} pinned files"
        )));
    }
    let total: u64 = files
        .values()
        .map(|e| e.bytes)
        .fold(0u64, u64::saturating_add);
    if total > SKILL_TOTAL_MAX_BYTES as u64 {
        return Err(err2(format!(
            "skill {skill_name:?} exceeds {SKILL_TOTAL_MAX_BYTES} bytes total"
        )));
    }
    Ok(())
}

fn insert_entry(
    files: &mut BTreeMap<String, PinnedEntry>,
    rel: impl Into<String>,
    sha256: &str,
    bytes: u64,
    source: EntrySource,
) {
    let rel = rel.into();
    files.insert(
        rel.clone(),
        PinnedEntry {
            rel,
            sha256: sha256.to_owned(),
            bytes,
            source,
        },
    );
}

fn build_run_skill(
    dir: &RunDir,
    run: &str,
    name: &str,
    pin: &af_core::record::SkillPin,
) -> Result<PinnedSkill, (String, u8)> {
    if !is_name(name) || !is_hex_sha256(&pin.sha256) {
        return Err(err2(format!("run {run}: invalid pinned skill {name:?}")));
    }
    let skill_filename = format!("skill-{name}.md");
    let (frontmatter, description) =
        match dir.read_in_bounded("bundle", &skill_filename, SKILL_TOTAL_MAX_BYTES) {
            Ok(Some(raw)) if raw.len() as u64 == pin.bytes && sha256_hex(&raw) == pin.sha256 => {
                match String::from_utf8(raw) {
                    Ok(text) => parse_verbatim_frontmatter(&text, name, "")
                        .map_err(|e| err2(format!("run {run}: skill {name}: {e}")))?,
                    Err(_) => (fallback_frontmatter(name, ""), String::new()),
                }
            }
            _ => (fallback_frontmatter(name, ""), String::new()),
        };
    let mut files = BTreeMap::new();
    insert_entry(
        &mut files,
        "SKILL.md",
        &pin.sha256,
        pin.bytes,
        EntrySource::RunBundle {
            subdir: "bundle".to_owned(),
            filename: skill_filename,
        },
    );
    for (k, inj) in pin.inject.iter().enumerate() {
        if validate_rel_path(&inj.path).is_err()
            || inj.path == "SKILL.md"
            || files.contains_key(&inj.path)
            || !is_hex_sha256(&inj.sha256)
        {
            return Err(err2(format!(
                "run {run}: invalid or duplicate pinned inject {:?} for {name:?}",
                inj.path
            )));
        }
        insert_entry(
            &mut files,
            &inj.path,
            &inj.sha256,
            inj.bytes,
            EntrySource::RunBundle {
                subdir: "bundle".to_owned(),
                filename: crate::interp::inject_copy(name, k),
            },
        );
    }
    for file in &pin.files {
        if validate_rel_path(&file.path).is_err() || !is_hex_sha256(&file.sha256) {
            return Err(err2(format!(
                "run {run}: invalid companion {:?} for {name:?}",
                file.path
            )));
        }
        if !files.contains_key(&file.path) {
            let base = format!("bundle/skills/{name}");
            let (subdir, filename) = match file.path.rsplit_once('/') {
                Some((d, f)) => (format!("{base}/{d}"), f.to_owned()),
                None => (base, file.path.clone()),
            };
            insert_entry(
                &mut files,
                &file.path,
                &file.sha256,
                file.bytes,
                EntrySource::RunBundle { subdir, filename },
            );
        }
    }
    enforce_skill_caps(&files, name)?;
    Ok(PinnedSkill {
        name: name.to_owned(),
        description,
        source: None,
        version: None,
        mandatory: pin.required_read || pin.locked,
        sha256: pin.sha256.clone(),
        bytes: pin.bytes,
        frontmatter,
        files,
    })
}

fn load_run_catalog(
    run_arg: Option<&str>,
    worktree_arg: Option<&str>,
) -> Result<Catalog, (String, u8)> {
    let w = lifecycle::here()?;
    let views = runsel::all_quiet(&w.leader, &w.common);
    let sel = lifecycle::Select {
        run: run_arg.map(str::to_owned),
        worktree: worktree_arg.map(str::to_owned),
    };
    let run =
        lifecycle::resolve(&w, &views, &sel, true)?.ok_or_else(|| err2("missing run selector"))?;
    check_run_scope(&w.common, &run)?;
    lifecycle::refuse_foreign(&w, &views, &run)?;
    let dir = lifecycle::open_run(&w.common, &run)?;
    let bytes = dir
        .read_ledger_quiet()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    let read = af_core::read(&bytes, &run);
    if let Some(err) = &read.error {
        return Err(err2(format!("run {run}: ledger unreadable ({err:?})")));
    }
    let bundle = read
        .ledger
        .records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::BundlePinned(b) => Some(b),
            _ => None,
        })
        .ok_or_else(|| err2(format!("run {run} pinned no bundle")))?;

    let mut skills = BTreeMap::new();
    for (name, pin) in &bundle.skills {
        skills.insert(name.clone(), build_run_skill(&dir, &run, name, pin)?);
    }
    Ok(Catalog {
        host_grant: None,
        run_dir: Some(dir),
        skills,
    })
}

fn open_file_nofollow(abs_path: &Path) -> io::Result<OwnedFd> {
    let mut normalized = abs_path.to_path_buf();
    #[cfg(target_os = "macos")]
    for (alias, real) in [("/tmp", "/private/tmp"), ("/var", "/private/var")] {
        if let Ok(rest) = abs_path.strip_prefix(alias)
            && let Ok(target) = std::fs::read_link(alias)
            && (target == Path::new(&real[1..]) || target == Path::new(real))
        {
            normalized = Path::new(real).join(rest);
            break;
        }
    }
    let mut comps = Vec::new();
    for comp in normalized.components() {
        match comp {
            Component::RootDir => {}
            Component::Normal(p) => comps.push(p),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unsafe path component in {}", abs_path.display()),
                ));
            }
        }
    }
    let (leaf, parents) = comps
        .split_last()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let map_err = |label: &str, e: rustix::io::Errno| -> io::Error {
        match e {
            rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR => io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{label} is a symlink or not a directory"),
            ),
            other => other.into(),
        }
    };
    let mut dir = open("/", DIR_FLAGS, Mode::empty()).map_err(|e| map_err("/", e))?;
    for part in parents {
        dir = openat(&dir, *part, DIR_FLAGS, Mode::empty())
            .map_err(|e| map_err(&part.to_string_lossy(), e))?;
    }
    openat(&dir, *leaf, FILE_FLAGS, Mode::empty()).map_err(|e| map_err(&leaf.to_string_lossy(), e))
}

fn read_manifest_path_nofollow(abs_path: &Path, max_bytes: usize) -> io::Result<Vec<u8>> {
    let fd = open_file_nofollow(abs_path)?;
    RunDir::read_fd_bounded(fd, Some(max_bytes), &abs_path.display().to_string())
}

fn load_pin_manifest(manifest_path_str: &str) -> Result<Catalog, (String, u8)> {
    check_pin_manifest_scope()?;
    let manifest_abs = resolve_safe_abs_path(manifest_path_str, true).map_err(err2)?;
    let bytes = read_manifest_path_nofollow(&manifest_abs, MANIFEST_MAX_BYTES)
        .map_err(|e| err2(format!("pin manifest {manifest_path_str:?}: {e}")))?;
    let manifest: PinManifest = serde_json::from_slice(&bytes).map_err(|e| {
        err2(format!(
            "invalid pin manifest JSON {manifest_path_str:?}: {e}"
        ))
    })?;
    let host_grant = match (manifest.schema, manifest.read_budget_bytes) {
        (1, None) if manifest.host_key.is_none() && manifest.snapshot_sha256.is_none() => None,
        (2, Some(read_budget_bytes))
            if manifest.host_key.is_none() && manifest.snapshot_sha256.is_none() =>
        {
            Some(HostGrant {
                path: manifest_abs,
                digest: sha256_hex(&bytes),
                read_budget_bytes,
                host: None,
            })
        }
        (3, Some(read_budget_bytes)) => {
            let host_key = manifest
                .host_key
                .ok_or_else(|| err2("session host_key is required"))?;
            let snapshot_sha256 = manifest
                .snapshot_sha256
                .ok_or_else(|| err2("session snapshot_sha256 is required"))?;
            if !is_host_key(&host_key) || !is_hex_sha256(&snapshot_sha256) {
                return Err(err2("invalid session host_key or snapshot_sha256"));
            }
            let probe = manifest.skills.is_empty()
                && read_budget_bytes == 0
                && host_key == PROBE_HOST_KEY
                && snapshot_sha256 == PROBE_SNAPSHOT_SHA256;
            if !probe && host_key == PROBE_HOST_KEY {
                return Err(err2("session host_key cannot be all zeroes"));
            }
            Some(HostGrant {
                path: manifest_abs,
                digest: sha256_hex(&bytes),
                read_budget_bytes,
                host: Some(HostV3 {
                    host_key,
                    snapshot_sha256,
                    probe,
                }),
            })
        }
        _ => return Err(err2("invalid pin manifest schema or read budget")),
    };
    let is_v3 = host_grant.as_ref().is_some_and(|g| g.host.is_some());
    let mut skills = BTreeMap::new();
    for skill in manifest.skills {
        if !is_name(&skill.name) || skills.contains_key(&skill.name) {
            return Err(err2(format!(
                "invalid or duplicate skill {:?} in pin manifest",
                skill.name
            )));
        }
        if !is_hex_sha256(&skill.sha256) {
            return Err(err2(format!("invalid sha256 for skill {:?}", skill.name)));
        }
        let (source, version) = if is_v3 {
            (
                Some(validate_host_meta(skill.source, "source")?),
                Some(validate_host_meta(skill.version, "version")?),
            )
        } else if skill.source.is_some() || skill.version.is_some() {
            return Err(err2("skill source and version require schema 3"));
        } else {
            (None, None)
        };
        let main_path = resolve_safe_abs_path(&skill.path, false).map_err(err2)?;
        let (skill_bytes, frontmatter, desc) = if host_grant.is_some() {
            if skill.frontmatter.is_some() {
                return Err(err2("session pins accept only the pinned description"));
            }
            let size = skill
                .bytes
                .ok_or_else(|| err2("session skill size is required"))?;
            let desc = normalize_one_line(&skill.description);
            if desc.is_empty() {
                return Err(err2("session skill description is required"));
            }
            (size, fallback_frontmatter(&skill.name, &desc), desc)
        } else {
            let raw_main = read_manifest_path_nofollow(&main_path, SKILL_TOTAL_MAX_BYTES)
                .map_err(|e| err2(format!("{}: {e}", main_path.display())))?;
            let skill_bytes = skill.bytes.unwrap_or(raw_main.len() as u64);

            let (frontmatter, desc) = if let Some(mut fm) = skill.frontmatter {
                let d = validate_frontmatter_map(&mut fm, &skill.name, &skill.description)
                    .map_err(err2)?;
                (fm, d)
            } else if raw_main.len() as u64 == skill_bytes
                && sha256_hex(&raw_main) == skill.sha256
                && let Ok(text) = String::from_utf8(raw_main)
            {
                parse_verbatim_frontmatter(&text, &skill.name, &skill.description).map_err(err2)?
            } else {
                let d = normalize_one_line(&skill.description);
                (fallback_frontmatter(&skill.name, &d), d)
            };

            (skill_bytes, frontmatter, desc)
        };

        let mut files = BTreeMap::new();
        insert_entry(
            &mut files,
            "SKILL.md",
            &skill.sha256,
            skill_bytes,
            EntrySource::ManifestPath {
                abs_path: main_path,
            },
        );
        let mut seen_rels = BTreeSet::new();
        for f in skill.files {
            validate_rel_path(&f.rel).map_err(err2)?;
            if f.rel == "SKILL.md" || !seen_rels.insert(f.rel.clone()) || !is_hex_sha256(&f.sha256)
            {
                return Err(err2(format!(
                    "invalid companion {:?} for skill {:?}",
                    f.rel, skill.name
                )));
            }
            let file_abs = resolve_safe_abs_path(&f.path, false).map_err(err2)?;
            let size = if host_grant.is_some() {
                f.bytes
                    .ok_or_else(|| err2("session reference size is required"))?
            } else {
                let raw_f = read_manifest_path_nofollow(&file_abs, SKILL_TOTAL_MAX_BYTES)
                    .map_err(|e| err2(format!("{}: {e}", file_abs.display())))?;
                f.bytes.unwrap_or(raw_f.len() as u64)
            };
            insert_entry(
                &mut files,
                &f.rel,
                &f.sha256,
                size,
                EntrySource::ManifestPath { abs_path: file_abs },
            );
        }
        enforce_skill_caps(&files, &skill.name)?;
        skills.insert(
            skill.name.clone(),
            PinnedSkill {
                name: skill.name,
                description: desc,
                source,
                version,
                mandatory: skill.mandatory,
                sha256: skill.sha256,
                bytes: skill_bytes,
                frontmatter,
                files,
            },
        );
    }
    Ok(Catalog {
        host_grant,
        run_dir: None,
        skills,
    })
}

impl Catalog {
    fn host_v3(&self) -> Option<(&HostGrant, &HostV3)> {
        self.host_grant
            .as_ref()
            .and_then(|grant| grant.host.as_ref().map(|host| (grant, host)))
    }

    fn check_grant(&self, session: &mut SessionState) -> Result<(), RpcErr> {
        if session.revoked {
            return Err(RpcErr::resource_error("host skill grant expired"));
        }
        if let Some(grant) = &self.host_grant {
            grant.check().inspect_err(|_| session.revoked = true)?;
        }
        Ok(())
    }

    fn read_verified_text(
        &self,
        session: &mut SessionState,
        skill_name: &str,
        rel: &str,
    ) -> Result<(&PinnedSkill, &PinnedEntry, String), RpcErr> {
        let skill = self
            .skills
            .get(skill_name)
            .ok_or_else(|| RpcErr::invalid_params(format!("unknown pinned skill: {skill_name}")))?;
        let entry = skill.files.get(rel).ok_or_else(|| {
            RpcErr::invalid_params(format!("unknown pinned file {rel} for skill {skill_name}"))
        })?;
        if let Some(grant) = &self.host_grant {
            if rel != "SKILL.md" && !session.delivered.contains(skill_name) {
                return Err(RpcErr::resource_error(
                    "read the skill body before its references",
                ));
            }
            if entry.bytes
                > grant
                    .read_budget_bytes
                    .saturating_sub(session.delivered_bytes)
            {
                return Err(RpcErr::resource_error("skill read budget exhausted"));
            }
            if let Some(host) = &grant.host {
                host.notify_file_op(&grant.digest, "read", skill_name, rel)?;
            }
        }
        let bytes = match &entry.source {
            EntrySource::RunBundle { subdir, filename } => {
                let dir = self
                    .run_dir
                    .as_ref()
                    .ok_or_else(|| RpcErr::resource_error("run directory unavailable"))?;
                match dir.read_in_bounded(subdir, filename, SKILL_TOTAL_MAX_BYTES) {
                    Ok(Some(b)) => b,
                    _ => return Err(sha_err(skill_name, rel)),
                }
            }
            EntrySource::ManifestPath { abs_path } => read_manifest_path_nofollow(
                abs_path,
                entry.bytes.min(SKILL_TOTAL_MAX_BYTES as u64) as usize,
            )
            .map_err(|_| sha_err(skill_name, rel))?,
        };
        if bytes.len() > SKILL_TOTAL_MAX_BYTES
            || bytes.len() as u64 != entry.bytes
            || sha256_hex(&bytes) != entry.sha256
        {
            return Err(sha_err(skill_name, rel));
        }
        let text = String::from_utf8(bytes).map_err(|_| sha_err(skill_name, rel))?;
        if let Some(grant) = &self.host_grant {
            if let Some(host) = &grant.host {
                self.check_grant(session)?;
                host.notify_file_op(&grant.digest, "delivered", skill_name, rel)?;
            }
            session.delivered_bytes += entry.bytes;
            session.delivered.insert(skill_name.to_owned());
        }
        Ok((skill, entry, text))
    }
}

fn skill_uri(name: &str, rel: &str) -> String {
    format!("skill://run/{name}/{rel}")
}

fn mime_for_rel(rel: &str) -> &'static str {
    if rel.ends_with(".md") {
        "text/markdown"
    } else {
        "text/plain"
    }
}

fn parse_skill_uri(uri: &str) -> Result<(String, String), RpcErr> {
    if uri.len() > URI_MAX_BYTES {
        return Err(RpcErr::invalid_params("skill URI exceeds maximum length"));
    }
    let rest = uri
        .strip_prefix("skill://run/")
        .ok_or_else(|| RpcErr::invalid_params(format!("invalid skill URI: {uri}")))?;
    if rest.is_empty() || rest.contains('\\') || rest.contains('\0') {
        return Err(RpcErr::invalid_params(format!("invalid skill URI: {uri}")));
    }
    let (name, rel) = match rest.split_once('/') {
        Some((n, r)) => (n, r),
        None => (rest, "SKILL.md"),
    };
    if !is_name(name) {
        return Err(RpcErr::invalid_params(format!(
            "invalid skill name in URI: {uri}"
        )));
    }
    validate_rel_path(rel).map_err(RpcErr::invalid_params)?;
    Ok((name.to_owned(), rel.to_owned()))
}

fn resource_summaries(skill: &PinnedSkill) -> Vec<Value> {
    skill
        .files
        .values()
        .map(|entry| {
            json!({
                "uri": skill_uri(&skill.name, &entry.rel),
                "digest": format!("sha256:{}", entry.sha256),
                "size": entry.bytes,
            })
        })
        .collect()
}

fn skill_index_entry(skill: &PinnedSkill) -> Value {
    let companions: Vec<Value> = skill
        .files
        .values()
        .filter(|e| e.rel != "SKILL.md")
        .map(|e| {
            json!({
                "rel": e.rel,
                "sha256": e.sha256,
                "uri": skill_uri(&skill.name, &e.rel),
                "bytes": e.bytes,
            })
        })
        .collect();
    json!({
        "name": skill.name,
        "description": skill.description,
        "sha256": skill.sha256,
        "bytes": skill.bytes,
        "mandatory": skill.mandatory,
        "uri": skill_uri(&skill.name, "SKILL.md"),
        "files": companions,
        "resources": resource_summaries(skill),
    })
}

fn shape_sep_result(mut obj: Value, is_sep_2026: bool) -> Value {
    if is_sep_2026 && let Some(map) = obj.as_object_mut() {
        map.insert("resultType".to_owned(), json!("complete"));
        map.entry("ttlMs".to_owned())
            .or_insert_with(|| json!(TTL_MS));
        map.insert("cacheScope".to_owned(), json!("private"));
    }
    obj
}

fn server_capabilities() -> Value {
    json!({
        "tools": {},
        "resources": {},
        "extensions": { "io.modelcontextprotocol/skills": {} }
    })
}

fn opt_str_param<'a>(obj: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, RpcErr> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(RpcErr::invalid_params(format!("{key} must be a string"))),
    }
}

fn reject_unknown_keys(obj: &Map<String, Value>, allowed: &[&str]) -> Result<(), RpcErr> {
    match obj.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(bad) => Err(RpcErr::invalid_params(format!(
            "unexpected parameter: {bad}"
        ))),
        None => Ok(()),
    }
}

fn negotiate_protocol(requested: Option<&str>) -> Option<&'static str> {
    match requested {
        Some(v) if is_sep_2026_version(v) => Some(PROTOCOL_2026),
        Some("2025-11-25") => Some("2025-11-25"),
        Some("2025-06-18") => Some("2025-06-18"),
        Some("2025-03-26") => Some("2025-03-26"),
        Some("2024-11-05") => Some("2024-11-05"),
        _ => None,
    }
}

fn handle_initialize(session: &mut SessionState, params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .or_else(|| meta_protocol_version(params));
    let protocol_version = negotiate_protocol(requested).unwrap_or(PROTOCOL_FALLBACK);
    session.protocol_version = protocol_version.to_owned();
    session.initialized = true;
    json!({
        "protocolVersion": protocol_version,
        "capabilities": server_capabilities(),
        "serverInfo": { "name": "af-skill-mcp", "version": VERSION },
        "instructions": INSTRUCTIONS_NUDGE
    })
}

fn handle_server_discover(session: &mut SessionState, params: &Value) -> Value {
    if let Some(negotiated) = negotiate_protocol(meta_protocol_version(params)) {
        session.protocol_version = negotiated.to_owned();
    } else if !session.initialized && meta_protocol_version(params).is_none() {
        session.protocol_version = PROTOCOL_2026.to_owned();
    }
    shape_sep_result(
        json!({
            "supportedVersions": [PROTOCOL_2026],
            "capabilities": server_capabilities(),
            "_meta": {
                "io.modelcontextprotocol/serverInfo": {
                    "name": "af-skill-mcp",
                    "version": VERSION
                }
            }
        }),
        true,
    )
}

fn handle_tools_list(catalog: &Catalog) -> Value {
    let annotations = |idempotent: bool| {
        json!({
            "readOnlyHint": true,
            "destructiveHint": false,
            "idempotentHint": idempotent,
            "openWorldHint": false
        })
    };
    json!({
        "tools": [
            {
                "name": "skills_list",
                "description": "List pinned skills available in this session (name, description, sha256, mandatory, companion files).",
                "inputSchema": {
                    "type": "object",
                    "properties": { "cursor": { "type": "string" } },
                    "additionalProperties": false
                },
                "annotations": annotations(true)
            },
            {
                "name": "skills_get",
                "description": "Read the SHA-256-verified body of a pinned skill (SKILL.md or a pinned companion/inject file).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string" },
                        "id": { "type": "string" },
                        "uri": { "type": "string" },
                        "file": { "type": "string" },
                        "expectedDigest": { "type": "string" }
                    },
                    "additionalProperties": false
                },
                "annotations": annotations(catalog.host_grant.is_none())
            }
        ]
    })
}

fn call_skills_list(catalog: &Catalog, args: &Value) -> Result<Value, RpcErr> {
    if !args.is_null() {
        let obj = args
            .as_object()
            .ok_or_else(|| RpcErr::invalid_params("arguments must be an object"))?;
        reject_unknown_keys(obj, &["cursor"])?;
    }
    let payload = if let Some((grant, v3)) = catalog.host_v3() {
        let (offset, wire_cursor) =
            parse_v3_cursor(args, &v3.snapshot_sha256, catalog.skills.len())?;
        v3.notify_list(&grant.digest, wire_cursor.as_deref(), false)?;
        let (take, next) = page_slice(catalog.skills.len(), offset);
        let list: Vec<Value> = catalog
            .skills
            .values()
            .skip(offset)
            .take(take)
            .map(|s| {
                let mut item = skill_index_entry(s);
                if let Some(map) = item.as_object_mut() {
                    map.insert("source".to_owned(), json!(s.source));
                    map.insert("version".to_owned(), json!(s.version));
                }
                item
            })
            .collect();
        let mut obj = json!({
            "skills": list,
            "snapshot_sha256": v3.snapshot_sha256,
        });
        if let Some(next_offset) = next {
            obj["nextCursor"] = json!(format!("{next_offset}:{}", v3.snapshot_sha256));
        }
        obj
    } else {
        let offset = parse_cursor(args, catalog.skills.len())?;
        let list: Vec<Value> = catalog
            .skills
            .values()
            .skip(offset)
            .map(skill_index_entry)
            .collect();
        json!({ "skills": list })
    };
    let text = serde_json::to_string(&payload)
        .map_err(|e| RpcErr::resource_error(format!("serialize error: {e}")))?;
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": payload,
        "isError": false
    }))
}

fn call_skills_get(
    session: &mut SessionState,
    catalog: &Catalog,
    args: &Value,
) -> Result<Value, RpcErr> {
    let obj = args
        .as_object()
        .ok_or_else(|| RpcErr::invalid_params("arguments must be an object"))?;
    reject_unknown_keys(obj, &["name", "id", "uri", "file", "expectedDigest"])?;
    let name_arg = opt_str_param(obj, "name")?;
    let id_arg = opt_str_param(obj, "id")?;
    let uri_arg = opt_str_param(obj, "uri")?;
    let file_arg = opt_str_param(obj, "file")?;
    let expected_digest = opt_str_param(obj, "expectedDigest")?;

    if let (Some(n), Some(i)) = (name_arg, id_arg)
        && n != i
    {
        return Err(RpcErr::invalid_params("conflicting name and id arguments"));
    }
    let explicit_name = name_arg.or(id_arg);
    let (skill_name, rel_path) = if let Some(uri) = uri_arg {
        let (u_name, u_rel) = parse_skill_uri(uri)?;
        if explicit_name.is_some_and(|n| n != u_name) {
            return Err(RpcErr::invalid_params("name/id does not match uri"));
        }
        if file_arg.is_some_and(|f| f != u_rel) {
            return Err(RpcErr::invalid_params("file does not match uri"));
        }
        (u_name, u_rel)
    } else {
        let n = explicit_name
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcErr::invalid_params("missing name, id, or uri"))?;
        if !is_name(n) {
            return Err(RpcErr::invalid_params(format!("invalid skill name: {n}")));
        }
        let rel = file_arg.unwrap_or("SKILL.md");
        validate_rel_path(rel).map_err(RpcErr::invalid_params)?;
        (n.to_owned(), rel.to_owned())
    };

    if let Some(expected) = expected_digest {
        let normalized = expected.strip_prefix("sha256:").unwrap_or(expected);
        let entry = catalog
            .skills
            .get(&skill_name)
            .and_then(|s| s.files.get(&rel_path))
            .ok_or_else(|| {
                RpcErr::invalid_params(format!("unknown pinned file {rel_path} for {skill_name}"))
            })?;
        if normalized != entry.sha256 {
            return Err(RpcErr::invalid_params(format!(
                "expectedDigest mismatch for {skill_name}/{rel_path}"
            )));
        }
    }

    let (skill, entry, text) = catalog.read_verified_text(session, &skill_name, &rel_path)?;
    let byte_len = text.len();
    let uri = skill_uri(&skill_name, &rel_path);
    let mut structured = json!({
        "name": skill_name,
        "file": rel_path,
        "uri": uri,
        "sha256": entry.sha256,
        "digest": format!("sha256:{}", entry.sha256),
        "bytes": byte_len,
        "text": text
    });
    if let Some((_, v3)) = catalog.host_v3()
        && let Some(map) = structured.as_object_mut()
    {
        map.insert("source".to_owned(), json!(skill.source));
        map.insert("version".to_owned(), json!(skill.version));
        map.insert("snapshot_sha256".to_owned(), json!(v3.snapshot_sha256));
    }
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured,
        "isError": false
    }))
}

fn handle_tools_call(
    session: &mut SessionState,
    catalog: &Catalog,
    params: &Value,
) -> Result<Value, RpcErr> {
    let obj = params
        .as_object()
        .ok_or_else(|| RpcErr::invalid_params("params must be an object"))?;
    let tool = opt_str_param(obj, "name")?
        .ok_or_else(|| RpcErr::invalid_params("tools/call requires string name"))?;
    let args = params.get("arguments").unwrap_or(&Value::Null);
    match tool {
        "skills_list" => call_skills_list(catalog, args),
        "skills_get" => call_skills_get(session, catalog, args),
        other => Err(RpcErr::invalid_params(format!("unknown tool: {other}"))),
    }
}

fn parse_cursor(params: &Value, len: usize) -> Result<usize, RpcErr> {
    let Some(cursor_val) = params.get("cursor") else {
        return Ok(0);
    };
    if cursor_val.is_null() {
        return Ok(0);
    }
    let s = cursor_val
        .as_str()
        .ok_or_else(|| RpcErr::invalid_params("cursor must be a string"))?;
    s.parse::<usize>()
        .ok()
        .filter(|&i| i <= len)
        .ok_or_else(|| RpcErr::invalid_params(format!("invalid cursor: {s}")))
}

fn parse_v3_cursor(
    params: &Value,
    expected_snapshot: &str,
    len: usize,
) -> Result<(usize, Option<String>), RpcErr> {
    let Some(cursor_val) = params.get("cursor") else {
        return Ok((0, None));
    };
    if cursor_val.is_null() {
        return Ok((0, None));
    }
    let s = cursor_val
        .as_str()
        .ok_or_else(|| RpcErr::invalid_params("cursor must be a string"))?;
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return Err(RpcErr::invalid_params("invalid cursor"));
    }
    let Some((offset_str, snap)) = s.split_once(':') else {
        return Err(RpcErr::invalid_params("invalid cursor"));
    };
    if offset_str.is_empty()
        || !offset_str.bytes().all(|b| b.is_ascii_digit())
        || (offset_str.len() > 1 && offset_str.starts_with('0'))
        || snap != expected_snapshot
    {
        return Err(RpcErr::invalid_params("invalid cursor"));
    }
    let offset = offset_str
        .parse::<usize>()
        .map_err(|_| RpcErr::invalid_params("invalid cursor"))?;
    if offset > 0 && offset >= len {
        return Err(RpcErr::invalid_params("invalid cursor"));
    }
    Ok((offset, Some(format!("{offset}:{expected_snapshot}"))))
}

fn page_slice(len: usize, offset: usize) -> (usize, Option<usize>) {
    let take = len.saturating_sub(offset).min(HOST_LIST_LIMIT);
    let next = if offset + take < len {
        Some(offset + take)
    } else {
        None
    };
    (take, next)
}

fn handle_skills_list(
    catalog: &Catalog,
    params: &Value,
    is_sep_2026: bool,
) -> Result<Value, RpcErr> {
    if !params.is_null() && !params.is_object() {
        return Err(RpcErr::invalid_params("params must be an object"));
    }
    if let Some((grant, v3)) = catalog.host_v3() {
        let (offset, wire_cursor) =
            parse_v3_cursor(params, &v3.snapshot_sha256, catalog.skills.len())?;
        v3.notify_list(&grant.digest, wire_cursor.as_deref(), true)?;
        let (take, next) = page_slice(catalog.skills.len(), offset);
        let skills: Vec<Value> = catalog
            .skills
            .values()
            .skip(offset)
            .take(take)
            .map(|s| {
                json!({
                    "uri": skill_uri(&s.name, "SKILL.md"),
                    "name": s.name,
                    "source": s.source,
                    "version": s.version,
                    "sha256": s.sha256,
                    "bytes": s.bytes,
                    "frontmatter": s.frontmatter,
                    "mandatory": s.mandatory,
                    "resources": resource_summaries(s)
                })
            })
            .collect();
        let mut result = json!({
            "skills": skills,
            "ttlMs": 0,
            "snapshot_sha256": v3.snapshot_sha256,
        });
        if let Some(next_offset) = next {
            result["nextCursor"] = json!(format!("{next_offset}:{}", v3.snapshot_sha256));
        }
        return Ok(shape_sep_result(result, is_sep_2026));
    }
    let offset = parse_cursor(params, catalog.skills.len())?;
    let skills: Vec<Value> = catalog
        .skills
        .values()
        .skip(offset)
        .map(|s| {
            json!({
                "uri": skill_uri(&s.name, "SKILL.md"),
                "frontmatter": s.frontmatter,
                "mandatory": s.mandatory,
                "resources": resource_summaries(s)
            })
        })
        .collect();
    Ok(shape_sep_result(json!({ "skills": skills }), is_sep_2026))
}

fn handle_skills_get(
    session: &mut SessionState,
    catalog: &Catalog,
    params: &Value,
    is_sep_2026: bool,
) -> Result<Value, RpcErr> {
    let obj = params
        .as_object()
        .ok_or_else(|| RpcErr::invalid_params("params must be an object"))?;
    let uri_arg = opt_str_param(obj, "uri")?;
    let name_arg = opt_str_param(obj, "name")?;
    let (name, rel) = if let Some(uri) = uri_arg {
        let (u_name, u_rel) = parse_skill_uri(uri)?;
        if name_arg.is_some_and(|n| n != u_name) {
            return Err(RpcErr::invalid_params("name does not match uri"));
        }
        (u_name, u_rel)
    } else if let Some(name) = name_arg {
        if !is_name(name) {
            return Err(RpcErr::invalid_params(format!(
                "invalid skill name: {name}"
            )));
        }
        (name.to_owned(), "SKILL.md".to_owned())
    } else {
        return Err(RpcErr::invalid_params("skills/get requires uri"));
    };
    if rel != "SKILL.md" {
        return Err(RpcErr::invalid_params(
            "skills/get requires SKILL.md skill URI",
        ));
    }
    let (skill, frontmatter) = if catalog.host_grant.is_some() {
        if let Some((grant, v3)) = catalog.host_v3() {
            let cursor = catalog
                .skills
                .keys()
                .position(|k| k == &name)
                .map(|idx| (idx / HOST_LIST_LIMIT) * HOST_LIST_LIMIT)
                .filter(|&offset| offset > 0)
                .map(|offset| format!("{offset}:{}", v3.snapshot_sha256));
            v3.notify_list(&grant.digest, cursor.as_deref(), false)?;
        }
        let skill = catalog
            .skills
            .get(&name)
            .ok_or_else(|| RpcErr::invalid_params("unknown pinned skill"))?;
        (skill, skill.frontmatter.clone())
    } else {
        let (skill, _, text) = catalog.read_verified_text(session, &name, "SKILL.md")?;
        let (frontmatter, _) = parse_verbatim_frontmatter(&text, &skill.name, &skill.description)
            .map_err(RpcErr::resource_error)?;
        (skill, frontmatter)
    };
    let mut skill_obj = json!({
        "uri": skill_uri(&skill.name, "SKILL.md"),
        "frontmatter": frontmatter,
        "resources": resource_summaries(skill)
    });
    let mut result = json!({});
    if let Some((_, v3)) = catalog.host_v3() {
        if let Some(map) = skill_obj.as_object_mut() {
            map.insert("name".to_owned(), json!(skill.name));
            map.insert("source".to_owned(), json!(skill.source));
            map.insert("version".to_owned(), json!(skill.version));
            map.insert("sha256".to_owned(), json!(skill.sha256));
            map.insert("bytes".to_owned(), json!(skill.bytes));
        }
        result["ttlMs"] = json!(0);
        result["snapshot_sha256"] = json!(v3.snapshot_sha256);
    }
    result["skill"] = skill_obj;
    Ok(shape_sep_result(result, is_sep_2026))
}

fn push_skill_resources(resources: &mut Vec<Value>, skill: &PinnedSkill) {
    for entry in skill.files.values() {
        let mut item = json!({
            "uri": skill_uri(&skill.name, &entry.rel),
            "name": format!("{}/{}", skill.name, entry.rel),
            "mimeType": mime_for_rel(&entry.rel),
            "digest": format!("sha256:{}", entry.sha256),
            "size": entry.bytes,
        });
        if entry.rel == "SKILL.md" && !skill.description.is_empty() {
            item["description"] = json!(skill.description);
        }
        resources.push(item);
    }
}

fn handle_resources_list(
    catalog: &Catalog,
    params: &Value,
    is_sep_2026: bool,
) -> Result<Value, RpcErr> {
    if let Some((grant, v3)) = catalog.host_v3() {
        if !params.is_null() && !params.is_object() {
            return Err(RpcErr::invalid_params("params must be an object"));
        }
        let (offset, wire_cursor) =
            parse_v3_cursor(params, &v3.snapshot_sha256, catalog.skills.len())?;
        v3.notify_list(&grant.digest, wire_cursor.as_deref(), false)?;
        let (take, next) = page_slice(catalog.skills.len(), offset);
        let mut resources = Vec::new();
        for skill in catalog.skills.values().skip(offset).take(take) {
            push_skill_resources(&mut resources, skill);
        }
        let mut result = json!({
            "resources": resources,
            "ttlMs": 0,
            "snapshot_sha256": v3.snapshot_sha256,
        });
        if let Some(next_offset) = next {
            result["nextCursor"] = json!(format!("{next_offset}:{}", v3.snapshot_sha256));
        }
        return Ok(shape_sep_result(result, is_sep_2026));
    }
    let mut resources = Vec::new();
    for skill in catalog.skills.values() {
        push_skill_resources(&mut resources, skill);
    }
    Ok(shape_sep_result(
        json!({ "resources": resources }),
        is_sep_2026,
    ))
}

fn handle_resources_read(
    session: &mut SessionState,
    catalog: &Catalog,
    params: &Value,
    is_sep_2026: bool,
) -> Result<Value, RpcErr> {
    let obj = params
        .as_object()
        .ok_or_else(|| RpcErr::invalid_params("params must be an object"))?;
    let uri_str = opt_str_param(obj, "uri")?
        .ok_or_else(|| RpcErr::invalid_params("resources/read requires string uri"))?;
    let (name, rel) = parse_skill_uri(uri_str)?;
    let (_, _, text) = catalog.read_verified_text(session, &name, &rel)?;
    Ok(shape_sep_result(
        json!({
            "contents": [{
                "uri": skill_uri(&name, &rel),
                "mimeType": mime_for_rel(&rel),
                "text": text
            }]
        }),
        is_sep_2026,
    ))
}

fn rpc_error_response(id: Value, err: RpcErr) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": err.code, "message": err.message }
    })
}

fn handle_line(catalog: &Catalog, session: &mut SessionState, raw_line: &str) -> Option<Value> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let req: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(e) => {
            return Some(rpc_error_response(
                Value::Null,
                RpcErr::new(-32700, format!("parse error: {e}")),
            ));
        }
    };
    let Some(obj) = req.as_object() else {
        return Some(rpc_error_response(
            Value::Null,
            RpcErr::invalid_request("request must be a JSON object"),
        ));
    };
    let id_opt = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return id_opt.map(|id| rpc_error_response(id, RpcErr::invalid_request("missing method")));
    };
    if id_opt.is_none()
        || matches!(&id_opt, Some(Value::Null) if method.starts_with("notifications/"))
    {
        return None;
    }
    let id = id_opt.unwrap_or(Value::Null);
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(rpc_error_response(
            id,
            RpcErr::invalid_request("jsonrpc must be \"2.0\""),
        ));
    }
    let params = obj.get("params").unwrap_or(&Value::Null);
    let is_sep_2026 = meta_protocol_version(params)
        .map(is_sep_2026_version)
        .unwrap_or_else(|| session.is_sep_2026());
    let outcome = catalog
        .check_grant(session)
        .and_then(|()| match method {
            "initialize" => Ok(handle_initialize(session, params)),
            "ping" => Ok(json!({})),
            "server/discover" => Ok(handle_server_discover(session, params)),
            "tools/list" => Ok(handle_tools_list(catalog)),
            "tools/call" => handle_tools_call(session, catalog, params),
            "skills/list" => handle_skills_list(catalog, params, is_sep_2026),
            "skills/get" => handle_skills_get(session, catalog, params, is_sep_2026),
            "resources/list" => handle_resources_list(catalog, params, is_sep_2026),
            "resources/read" => handle_resources_read(session, catalog, params, is_sep_2026),
            other => Err(RpcErr::method_not_found(other)),
        })
        .and_then(|mut result| {
            catalog.check_grant(session)?;
            if catalog.host_grant.is_some()
                && let Some(ttl) = result.get_mut("ttlMs")
            {
                *ttl = json!(0);
            }
            Ok(result)
        });
    Some(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(err) => rpc_error_response(id, err),
    })
}

enum LineRead {
    Eof,
    Line(String),
    TooLong,
    InvalidUtf8,
}

fn read_bounded_line(reader: &mut impl BufRead, max_bytes: usize) -> io::Result<LineRead> {
    let mut buf = Vec::new();
    let mut oversized = false;
    let finish = |buf: Vec<u8>, oversized: bool| match (oversized, String::from_utf8(buf)) {
        (true, _) => LineRead::TooLong,
        (false, Ok(s)) => LineRead::Line(s),
        (false, Err(_)) => LineRead::InvalidUtf8,
    };
    loop {
        let avail = match reader.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if avail.is_empty() {
            if !oversized && buf.is_empty() {
                return Ok(LineRead::Eof);
            }
            return Ok(finish(buf, oversized));
        }
        if let Some(pos) = avail.iter().position(|&b| b == b'\n') {
            if !oversized && buf.len() + pos <= max_bytes {
                buf.extend_from_slice(&avail[..pos]);
            } else {
                oversized = true;
                buf.clear();
            }
            reader.consume(pos + 1);
            return Ok(finish(buf, oversized));
        }
        let n = avail.len();
        if !oversized {
            if buf.len() + n > max_bytes {
                oversized = true;
                buf.clear();
            } else {
                buf.extend_from_slice(avail);
            }
        }
        reader.consume(n);
    }
}

fn serve(catalog: &Catalog, mut reader: impl BufRead, mut writer: impl Write) -> io::Result<()> {
    let mut session = SessionState::default();
    loop {
        let resp = match read_bounded_line(&mut reader, MAX_RPC_LINE_BYTES)? {
            LineRead::Eof => break,
            LineRead::TooLong => Some(rpc_error_response(
                Value::Null,
                RpcErr::invalid_request("JSON-RPC line exceeds maximum size"),
            )),
            LineRead::InvalidUtf8 => Some(rpc_error_response(
                Value::Null,
                RpcErr::new(-32700, "parse error: invalid UTF-8"),
            )),
            LineRead::Line(line) => handle_line(catalog, &mut session, &line),
        };
        if let Some(resp) = resp {
            serde_json::to_writer(&mut writer, &resp)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }
    Ok(())
}

pub fn run(opts: &Opts) -> Result<(String, u8), (String, u8)> {
    let catalog = match &opts.source {
        SourceMode::Run(id) => load_run_catalog(Some(id), None)?,
        SourceMode::Worktree(ws) => load_run_catalog(None, Some(ws))?,
        SourceMode::PinManifest(path) => load_pin_manifest(path)?,
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve(&catalog, stdin.lock(), stdout.lock())
        .map_err(|e| (format!("skill mcp stdio error: {e}"), 1))?;
    Ok((String::new(), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn parse_requires_exactly_one_valid_source() {
        assert_eq!(
            parse(&words(&["--run", "0192f3a4-5b6c-7000-8000-000000000001"])),
            Ok(Opts {
                source: SourceMode::Run("0192f3a4-5b6c-7000-8000-000000000001".to_owned())
            })
        );
        assert_eq!(
            parse(&words(&["--worktree", "int-0192f3a4"])),
            Ok(Opts {
                source: SourceMode::Worktree("int-0192f3a4".to_owned())
            })
        );
        assert_eq!(
            parse(&words(&["--pin-manifest", "/tmp/pin.json"])),
            Ok(Opts {
                source: SourceMode::PinManifest("/tmp/pin.json".to_owned())
            })
        );
        for bad in [
            &[][..],
            &["--run", "not-uuid"],
            &["--run"],
            &["--worktree", ""],
            &["--pin-manifest", ""],
            &[
                "--run",
                "0192f3a4-5b6c-7000-8000-000000000001",
                "--pin-manifest",
                "/tmp/pin.json",
            ],
            &[
                "--run",
                "0192f3a4-5b6c-7000-8000-000000000001",
                "--worktree",
                "int-1",
            ],
            &["--unknown"],
        ] {
            assert!(parse(&words(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parse_skill_uri_rejects_traversal_and_bad_schemes() {
        assert_eq!(
            parse_skill_uri("skill://run/my-skill/SKILL.md").unwrap(),
            ("my-skill".to_owned(), "SKILL.md".to_owned())
        );
        assert_eq!(
            parse_skill_uri("skill://run/my-skill/references/a.md").unwrap(),
            ("my-skill".to_owned(), "references/a.md".to_owned())
        );
        assert_eq!(
            parse_skill_uri("skill://run/my-skill").unwrap(),
            ("my-skill".to_owned(), "SKILL.md".to_owned())
        );
        assert_eq!(
            parse_skill_uri("skill://run/-foo/SKILL.md").unwrap(),
            ("-foo".to_owned(), "SKILL.md".to_owned())
        );
        assert_eq!(
            parse_skill_uri("skill://run/foo-/SKILL.md").unwrap(),
            ("foo-".to_owned(), "SKILL.md".to_owned())
        );
        assert_eq!(
            parse_skill_uri("skill://run/foo--bar/references/a.md").unwrap(),
            ("foo--bar".to_owned(), "references/a.md".to_owned())
        );
        let too_long = format!("skill://run/{}/SKILL.md", "a".repeat(65));
        for bad in [
            "file:///etc/passwd",
            "skill://other/my-skill/SKILL.md",
            "skill://run/../secret",
            "skill://run/My_Skill/SKILL.md",
            "skill://run/Foo/SKILL.md",
            "skill://run/foo_bar/SKILL.md",
            "skill://run/foo bar/SKILL.md",
            "skill://run/f\u{00e9}o/SKILL.md",
            "skill://run//SKILL.md",
            too_long.as_str(),
            "skill://run/my-skill/../secret",
            "skill://run/my-skill/./SKILL.md",
            "skill://run/my-skill//SKILL.md",
            "skill://run/my-skill\\SKILL.md",
            "skill://run/",
        ] {
            assert!(parse_skill_uri(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn protocol_version_shaping_gates_sep_2026_fields() {
        let catalog = Catalog {
            host_grant: None,
            run_dir: None,
            skills: BTreeMap::new(),
        };
        let mut session = SessionState::default();
        let init_2025 = handle_line(
            &catalog,
            &mut session,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
        )
        .unwrap();
        assert_eq!(init_2025["result"]["protocolVersion"], "2025-11-25");
        assert!(init_2025["result"]["instructions"].as_str().is_some());

        let list_2025 = handle_line(
            &catalog,
            &mut session,
            r#"{"jsonrpc":"2.0","id":2,"method":"skills/list"}"#,
        )
        .unwrap();
        assert!(list_2025["result"].get("resultType").is_none());
        assert!(list_2025["result"].get("ttlMs").is_none());
        assert!(list_2025["result"].get("cacheScope").is_none());

        let init_2026 = handle_line(
            &catalog,
            &mut session,
            r#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"protocolVersion":"2026-07-28"}}"#,
        )
        .unwrap();
        assert_eq!(init_2026["result"]["protocolVersion"], "2026-07-28");

        let list_2026 = handle_line(
            &catalog,
            &mut session,
            r#"{"jsonrpc":"2.0","id":4,"method":"skills/list"}"#,
        )
        .unwrap();
        assert_eq!(list_2026["result"]["resultType"], "complete");
        assert_eq!(list_2026["result"]["ttlMs"], TTL_MS);
        assert_eq!(list_2026["result"]["cacheScope"], "private");
    }

    #[test]
    fn parse_verbatim_frontmatter_keeps_nested_fields_and_checks_name() {
        let raw = "---\r\nname: demo-skill\r\ndescription: Short summary\r\nlicense: MIT\r\nmetadata:\r\n  author: af\r\n  rev: 2\r\n---\r\nBody\r\n";
        let (fm, desc) = parse_verbatim_frontmatter(raw, "demo-skill", "").unwrap();
        assert_eq!(fm.get("name"), Some(&json!("demo-skill")));
        assert_eq!(fm.get("license"), Some(&json!("MIT")));
        assert_eq!(fm.get("metadata"), Some(&json!({"author": "af", "rev": 2})));
        assert_eq!(desc, "Short summary");

        assert!(parse_verbatim_frontmatter(raw, "other-skill", "").is_err());
        let bad_name_type = "---\nname: 123\ndescription: Bad\n---\nBody\n";
        assert!(parse_verbatim_frontmatter(bad_name_type, "123", "").is_err());
    }

    #[test]
    fn non_date_protocol_and_server_discover_meta_negotiation() {
        let catalog = Catalog {
            host_grant: None,
            run_dir: None,
            skills: BTreeMap::new(),
        };
        let mut session = SessionState::default();
        let draft_init = handle_line(
            &catalog,
            &mut session,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"draft"}}"#,
        )
        .unwrap();
        assert_eq!(draft_init["result"]["protocolVersion"], PROTOCOL_FALLBACK);
        assert!(!session.is_sep_2026());

        let mut discover_session = SessionState::default();
        let disc = handle_line(
            &catalog,
            &mut discover_session,
            r#"{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#,
        )
        .unwrap();
        assert_eq!(disc["result"]["resultType"], "complete");
        assert_eq!(
            disc["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
            "af-skill-mcp"
        );
        let list = handle_line(
            &catalog,
            &mut discover_session,
            r#"{"jsonrpc":"2.0","id":2,"method":"skills/list"}"#,
        )
        .unwrap();
        assert_eq!(list["result"]["resultType"], "complete");
        assert_eq!(list["result"]["ttlMs"], TTL_MS);
        assert_eq!(list["result"]["cacheScope"], "private");

        assert!(!is_valid_protocol_date("draft"));
        assert!(!is_valid_protocol_date("2026-13-01"));
        assert!(!is_valid_protocol_date("2026-07-00"));
        assert!(is_valid_protocol_date("2026-07-28"));
    }

    #[test]
    fn build_run_skill_rejects_skill_md_and_duplicate_injects() {
        let tmp = std::env::temp_dir().join(format!("af-run-inj-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("agent-flow")).unwrap();
        let dir = RunDir::create(&tmp, "test-run").unwrap();
        let sha = sha256_hex(b"hello");
        let make_pin = |injects: Vec<af_core::record::InjectFile>| af_core::record::SkillPin {
            sha256: sha.clone(),
            tier: "core".to_owned(),
            bytes: 5,
            inject: injects,
            available: Vec::new(),
            source: BTreeMap::new(),
            eval_status: Value::Null,
            shadows: Vec::new(),
            host_delivery: "mcp".to_owned(),
            attached_to: Vec::new(),
            locked: false,
            shadowable: false,
            files: Vec::new(),
            skipped: Vec::new(),
            required_read: false,
        };
        let inj_skill_md = make_pin(vec![af_core::record::InjectFile {
            path: "SKILL.md".to_owned(),
            sha256: sha.clone(),
            bytes: 5,
        }]);
        assert!(build_run_skill(&dir, "test-run", "alpha-skill", &inj_skill_md).is_err());

        let inj_dup = make_pin(vec![
            af_core::record::InjectFile {
                path: "references/a.md".to_owned(),
                sha256: sha.clone(),
                bytes: 5,
            },
            af_core::record::InjectFile {
                path: "references/a.md".to_owned(),
                sha256: sha.clone(),
                bytes: 5,
            },
        ]);
        assert!(build_run_skill(&dir, "test-run", "alpha-skill", &inj_dup).is_err());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn serve_rejects_oversized_jsonrpc_line_and_recovers() {
        let catalog = Catalog {
            host_grant: None,
            run_dir: None,
            skills: BTreeMap::new(),
        };
        let big = format!(
            "{}\n{{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"ping\"}}\n",
            "x".repeat(MAX_RPC_LINE_BYTES + 16)
        );
        let mut out = Vec::new();
        serve(&catalog, big.as_bytes(), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["error"]["code"], -32600);
        assert_eq!(lines[1]["id"], 9);
        assert_eq!(lines[1]["result"], json!({}));
    }

    #[test]
    fn canonical_is_name_permits_edge_hyphens_and_rejects_invalid_names() {
        let tmp = std::env::temp_dir().join(format!("af-run-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("agent-flow")).unwrap();
        let dir = RunDir::create(&tmp, "test-run-names").unwrap();
        let lock = dir.lock().unwrap();
        let mut catalog = Catalog {
            host_grant: None,
            run_dir: Some(dir),
            skills: BTreeMap::new(),
        };
        for name in ["normal-skill", "foo--bar", "foo-", "-foo"] {
            let body = format!("---\nname: {name}\ndescription: Desc {name}\n---\n# {name}\n");
            let bytes = body.as_bytes();
            let sha = sha256_hex(bytes);
            catalog
                .run_dir
                .as_ref()
                .unwrap()
                .write_in(&lock, "bundle", &format!("skill-{name}.md"), bytes)
                .unwrap();
            let pin = af_core::record::SkillPin {
                sha256: sha.clone(),
                tier: "core".to_owned(),
                bytes: bytes.len() as u64,
                inject: Vec::new(),
                available: Vec::new(),
                source: BTreeMap::new(),
                eval_status: Value::Null,
                shadows: Vec::new(),
                host_delivery: "mcp".to_owned(),
                attached_to: Vec::new(),
                locked: false,
                shadowable: false,
                files: Vec::new(),
                skipped: Vec::new(),
                required_read: false,
            };
            let built = build_run_skill(
                catalog.run_dir.as_ref().unwrap(),
                "test-run-names",
                name,
                &pin,
            )
            .unwrap();
            catalog.skills.insert(name.to_owned(), built);
        }
        drop(lock);

        let mut session = SessionState::default();
        for name in ["normal-skill", "foo--bar", "foo-", "-foo"] {
            let expected = format!("---\nname: {name}\ndescription: Desc {name}\n---\n# {name}\n");
            let get_tool = handle_line(
                &catalog,
                &mut session,
                &serde_json::to_string(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "tools/call",
                    "params": {"name": "skills_get", "arguments": {"name": name}}
                }))
                .unwrap(),
            )
            .unwrap();
            assert_eq!(get_tool["result"]["content"][0]["text"], expected);

            let uri = format!("skill://run/{name}/SKILL.md");
            let res_read = handle_line(
                &catalog,
                &mut session,
                &serde_json::to_string(&json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "resources/read",
                    "params": {"uri": uri}
                }))
                .unwrap(),
            )
            .unwrap();
            assert_eq!(res_read["result"]["contents"][0]["text"], expected);
        }

        let too_long = "a".repeat(65);
        for bad in [
            "",
            too_long.as_str(),
            "Foo",
            "foo_bar",
            "foo/bar",
            "..",
            "foo bar",
            "f\u{00e9}o",
        ] {
            let bad_pin = af_core::record::SkillPin {
                sha256: sha256_hex(b"hi"),
                tier: "core".to_owned(),
                bytes: 2,
                inject: Vec::new(),
                available: Vec::new(),
                source: BTreeMap::new(),
                eval_status: Value::Null,
                shadows: Vec::new(),
                host_delivery: "mcp".to_owned(),
                attached_to: Vec::new(),
                locked: false,
                shadowable: false,
                files: Vec::new(),
                skipped: Vec::new(),
                required_read: false,
            };
            assert!(
                build_run_skill(
                    catalog.run_dir.as_ref().unwrap(),
                    "test-run-names",
                    bad,
                    &bad_pin
                )
                .is_err(),
                "{bad:?}"
            );
            for req in [
                json!({"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": {"name": "skills_get", "arguments": {"name": bad}}}),
                json!({"jsonrpc": "2.0", "id": 11, "method": "skills/get", "params": {"name": bad}}),
                json!({"jsonrpc": "2.0", "id": 12, "method": "resources/read", "params": {"uri": format!("skill://run/{bad}/SKILL.md")}}),
            ] {
                let resp = handle_line(
                    &catalog,
                    &mut session,
                    &serde_json::to_string(&req).unwrap(),
                )
                .unwrap();
                assert_eq!(resp["error"]["code"], -32602, "{bad:?} -> {resp:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
