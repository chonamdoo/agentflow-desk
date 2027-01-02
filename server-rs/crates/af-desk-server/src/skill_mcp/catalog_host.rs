use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use af_skill_bundle::lock::is_lower_hex;
use serde_json::Value;
use subtle::ConstantTimeEq;

use super::{
    ProductSkillCatalogError, ProductSkillCatalogState, SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE,
    is_safe_skill_rel_path, is_valid_skill_mcp_name,
};

pub(super) const HOST_KEY_HEX_LEN: usize = 32;
pub(super) const ZERO_HOST_KEY: &str = "00000000000000000000000000000000";
pub(super) const ZERO_SNAPSHOT_SHA256: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";
const HOST_META_MAX_BYTES: usize = 64;

pub(super) const HOST_PENDING_READ_TTL: Duration = Duration::from_secs(10);
pub(super) const HOST_PENDING_READ_MAX_COUNT: usize = 8;

#[cfg(unix)]
const HOST_RPC_TIMEOUT: Duration = Duration::from_secs(3);
#[cfg(unix)]
const HOST_RPC_MAX_REQUEST_BYTES: usize = 8192;
#[cfg(unix)]
const HOST_RPC_MAX_CONCURRENT_CONNS: usize = 8;
#[cfg(unix)]
const HOST_ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProductSkillCatalogOpKind {
    List,
    Read,
    Delivered,
    Revoked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProductSkillCatalogOutcome {
    Allowed,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProductSkillCatalogFileKind {
    Body,
    Reference,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductSkillCatalogEvent {
    pub op: ProductSkillCatalogOpKind,
    pub outcome: ProductSkillCatalogOutcome,
    pub skill_id: Option<String>,
    pub file_kind: Option<ProductSkillCatalogFileKind>,
    pub source: Option<String>,
    pub version: Option<String>,
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
    pub approval_version: Option<u64>,
    pub truncated: bool,
    pub unobservable: bool,
    pub reason: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub(super) struct PendingReadReservation {
    pub(super) id: u64,
    pub(super) created_at: Instant,
    pub(super) confirming: bool,
}

#[derive(Debug, Clone)]
pub(super) struct ReservedRead {
    pub(super) reservation_id: u64,
    pub(super) source: String,
    pub(super) version: String,
    pub(super) bytes: u64,
    pub(super) sha256: String,
    pub(super) approval_version: Option<u64>,
}

#[derive(Debug, Clone)]
pub(super) struct PreparedDelivery {
    pub(super) name: String,
    pub(super) rel: String,
    pub(super) reservation_id: u64,
    pub(super) source: String,
    pub(super) version: String,
    pub(super) bytes: u64,
    pub(super) sha256: String,
    pub(super) approval_version: Option<u64>,
}

#[derive(Debug, Clone)]
pub(super) struct PendingReadReceipt {
    pub(super) grant: String,
    pub(super) source: String,
    pub(super) version: String,
    pub(super) bytes: u64,
    pub(super) sha256: String,
    pub(super) approval_version: Option<u64>,
    pub(super) reservations: VecDeque<PendingReadReservation>,
}

#[derive(Debug, Clone)]
pub(super) struct ExpiredPendingRead {
    pub(super) skill_id: String,
    pub(super) file_kind: Option<ProductSkillCatalogFileKind>,
    pub(super) source: String,
    pub(super) version: String,
    pub(super) bytes: u64,
    pub(super) sha256: String,
    pub(super) approval_version: Option<u64>,
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UnixPathIdentity {
    dev: u64,
    ino: u64,
    uid: u32,
}

#[cfg(unix)]
#[derive(Debug, Clone)]
pub(super) struct HostSocketPaths {
    dir: PathBuf,
    sock: PathBuf,
    dir_id: UnixPathIdentity,
    sock_id: UnixPathIdentity,
}

#[cfg(not(unix))]
#[derive(Debug, Clone)]
pub(super) struct HostSocketPaths;

pub(super) struct ProductSkillCatalogHost {
    #[cfg(unix)]
    paths: HostSocketPaths,
    shutdown_flag: Arc<AtomicBool>,
    #[cfg(unix)]
    listener_thread: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl std::fmt::Debug for ProductSkillCatalogHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProductSkillCatalogHost")
            .field("shutdown", &self.shutdown_flag.load(Ordering::Acquire))
            .finish()
    }
}

impl ProductSkillCatalogHost {
    #[cfg(unix)]
    pub(super) fn start(
        listener: std::os::unix::net::UnixListener,
        paths: HostSocketPaths,
        shutdown_flag: Arc<AtomicBool>,
        catalog: Arc<ProductSkillCatalogState>,
    ) -> Result<Self, String> {
        if listener.set_nonblocking(true).is_err() {
            cleanup_socket_paths(&paths);
            return Err("failed to configure skill host socket".to_string());
        }
        let active_conns = Arc::clone(&catalog.active_conns);
        let loop_shutdown = Arc::clone(&shutdown_flag);
        let thread_result = std::thread::Builder::new()
            .name("af-skill-rpc-accept".to_string())
            .spawn(move || {
                accept_loop(listener, catalog, loop_shutdown, active_conns);
            });
        let handle = match thread_result {
            Ok(handle) => handle,
            Err(_) => {
                cleanup_socket_paths(&paths);
                return Err("failed to start skill host thread".to_string());
            }
        };
        Ok(Self {
            paths,
            shutdown_flag,
            listener_thread: std::sync::Mutex::new(Some(handle)),
        })
    }

    #[cfg(unix)]
    pub(super) fn shutdown(&self) {
        self.shutdown_flag.store(true, Ordering::Release);
        let handle = self
            .listener_thread
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(join_handle) = handle {
            let _ = join_handle.join();
        }
        cleanup_socket_paths(&self.paths);
    }

    #[cfg(not(unix))]
    pub(super) fn shutdown(&self) {
        self.shutdown_flag.store(true, Ordering::Release);
    }
}

impl Drop for ProductSkillCatalogHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub(super) fn is_valid_real_host_key(key: &str) -> bool {
    is_lower_hex(key, HOST_KEY_HEX_LEN) && key != ZERO_HOST_KEY
}

pub(super) fn is_valid_real_snapshot_sha256(digest: &str) -> bool {
    is_lower_hex(digest, 64) && digest != ZERO_SNAPSHOT_SHA256
}

pub(super) fn generate_host_key() -> Result<String, String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut raw = [0u8; 16];
    for _ in 0..4 {
        getrandom::fill(&mut raw).map_err(|_| "os rng unavailable".to_string())?;
        if raw.iter().any(|&b| b != 0) {
            let mut out = String::with_capacity(HOST_KEY_HEX_LEN);
            for b in raw {
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0f) as usize] as char);
            }
            return Ok(out);
        }
    }
    Err("generated zero host key".to_string())
}

pub fn validate_catalog_source(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= HOST_META_MAX_BYTES
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes.iter().all(|&b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b':' | b'-')
        })
        && !raw.contains("..")
}

pub fn validate_catalog_version(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= HOST_META_MAX_BYTES
        && raw != "."
        && !raw.contains("..")
        && !raw.contains('/')
        && !raw.contains('\\')
        && !raw.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || af_redact::is_bidi_or_invisible_control(c)
                || matches!(c, '<' | '>')
        })
}

pub(super) fn grant_matches(provided: &str, expected: &str) -> bool {
    is_lower_hex(provided, 64)
        && is_lower_hex(expected, 64)
        && bool::from(provided.as_bytes().ct_eq(expected.as_bytes()))
}

pub(super) fn classify_file_kind(rel_path: &str) -> Option<ProductSkillCatalogFileKind> {
    if rel_path == "SKILL.md" {
        Some(ProductSkillCatalogFileKind::Body)
    } else if is_safe_skill_rel_path(rel_path) {
        Some(ProductSkillCatalogFileKind::Reference)
    } else {
        None
    }
}

pub(super) fn prune_expired_pending_reads(
    pending_reads: &mut BTreeMap<(String, String), PendingReadReceipt>,
    now: Instant,
    ttl: Duration,
) -> Vec<ExpiredPendingRead> {
    let mut expired = Vec::new();
    pending_reads.retain(|(skill_id, rel_path), entry| {
        entry.reservations.retain(|res| {
            if !res.confirming && now.saturating_duration_since(res.created_at) >= ttl {
                expired.push(ExpiredPendingRead {
                    skill_id: skill_id.clone(),
                    file_kind: classify_file_kind(rel_path),
                    source: entry.source.clone(),
                    version: entry.version.clone(),
                    bytes: entry.bytes,
                    sha256: entry.sha256.clone(),
                    approval_version: entry.approval_version,
                });
                false
            } else {
                true
            }
        });
        !entry.reservations.is_empty()
    });
    expired
}

pub(super) fn pending_read_count(
    pending_reads: &BTreeMap<(String, String), PendingReadReceipt>,
) -> usize {
    pending_reads
        .values()
        .map(|entry| entry.reservations.len())
        .sum()
}

pub(super) fn pending_reserved_bytes(
    pending_reads: &BTreeMap<(String, String), PendingReadReceipt>,
) -> u64 {
    pending_reads.values().fold(0u64, |acc, entry| {
        acc.saturating_add(entry.bytes.saturating_mul(entry.reservations.len() as u64))
    })
}

pub(super) fn error_reason(err: &ProductSkillCatalogError) -> &'static str {
    match err {
        ProductSkillCatalogError::NotAttached => "not_attached",
        ProductSkillCatalogError::Revoked => "revoked",
        ProductSkillCatalogError::ScopeMismatch => "scope_mismatch",
        ProductSkillCatalogError::InvalidPageSize => "invalid_page_size",
        ProductSkillCatalogError::InvalidCursor => "invalid_cursor",
        ProductSkillCatalogError::DisallowedSource => "disallowed_source",
        ProductSkillCatalogError::UnknownSkill => "unknown_skill",
        ProductSkillCatalogError::UnknownFile => "unknown_file",
        ProductSkillCatalogError::BodyNotYetRead => "body_not_yet_read",
        ProductSkillCatalogError::BudgetExhausted { .. } => "budget_exhausted",
        ProductSkillCatalogError::PendingLimitExceeded => "pending_limit_exceeded",
        ProductSkillCatalogError::IntegrityMismatch => "integrity_mismatch",
        ProductSkillCatalogError::ExcludedSecurity => "excluded_security",
        ProductSkillCatalogError::ExcludedCapacity => "excluded_capacity",
        ProductSkillCatalogError::Io(_) => "io_error",
    }
}

#[cfg(unix)]
pub(super) fn create_unix_host_listener(
    host_key: &str,
    expected_uid: u32,
) -> Result<(std::os::unix::net::UnixListener, HostSocketPaths), String> {
    use std::fs;
    use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
    use std::os::unix::net::UnixListener;

    if !is_valid_real_host_key(host_key) {
        return Err("invalid host key".to_string());
    }
    let tmp_root = fs::canonicalize("/tmp").map_err(|_| "tmp unavailable".to_string())?;
    let tmp_meta = fs::symlink_metadata(&tmp_root).map_err(|_| "tmp stat failed".to_string())?;
    if tmp_meta.file_type().is_symlink() || !tmp_meta.is_dir() {
        return Err("tmp is not a directory".to_string());
    }
    let tmp_mode = tmp_meta.mode();
    if ((tmp_mode & 0o002) != 0) && ((tmp_mode & 0o1000) == 0) {
        return Err("tmp is world-writable without sticky bit".to_string());
    }
    let dir = tmp_root.join(format!("afskill-{host_key}"));
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    builder
        .create(&dir)
        .map_err(|_| "failed to create skill host dir".to_string())?;
    let dir_meta =
        fs::symlink_metadata(&dir).map_err(|_| "failed to stat skill host dir".to_string())?;
    if dir_meta.file_type().is_symlink()
        || !dir_meta.is_dir()
        || dir_meta.uid() != expected_uid
        || (dir_meta.mode() & 0o077) != 0
        || (dir_meta.mode() & 0o700) != 0o700
    {
        return Err("skill host dir failed ownership or mode check".to_string());
    }
    let dir_id = UnixPathIdentity {
        dev: dir_meta.dev(),
        ino: dir_meta.ino(),
        uid: dir_meta.uid(),
    };
    let sock = dir.join("rpc");
    let listener = match UnixListener::bind(&sock) {
        Ok(listener) => listener,
        Err(_) => {
            remove_owned_dir(&dir, dir_id);
            return Err("failed to bind skill host socket".to_string());
        }
    };
    if fs::set_permissions(&sock, fs::Permissions::from_mode(0o600)).is_err() {
        drop(listener);
        remove_owned_sock_by_uid(&sock, expected_uid);
        remove_owned_dir(&dir, dir_id);
        return Err("failed to chmod skill host socket".to_string());
    }
    let sock_meta = match fs::symlink_metadata(&sock) {
        Ok(meta) => meta,
        Err(_) => {
            drop(listener);
            remove_owned_dir(&dir, dir_id);
            return Err("failed to stat skill host socket".to_string());
        }
    };
    if sock_meta.file_type().is_symlink()
        || !sock_meta.file_type().is_socket()
        || sock_meta.uid() != expected_uid
        || (sock_meta.mode() & 0o077) != 0
        || (sock_meta.mode() & 0o600) != 0o600
    {
        drop(listener);
        remove_owned_sock_by_uid(&sock, expected_uid);
        remove_owned_dir(&dir, dir_id);
        return Err("skill host socket failed ownership or mode check".to_string());
    }
    let sock_id = UnixPathIdentity {
        dev: sock_meta.dev(),
        ino: sock_meta.ino(),
        uid: sock_meta.uid(),
    };
    let paths = HostSocketPaths {
        dir,
        sock,
        dir_id,
        sock_id,
    };
    if !verify_socket_paths(&paths) {
        drop(listener);
        cleanup_socket_paths(&paths);
        return Err("skill host socket failed post-bind verification".to_string());
    }
    Ok((listener, paths))
}

#[cfg(unix)]
pub(super) fn verify_socket_paths(paths: &HostSocketPaths) -> bool {
    use std::fs;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    let Ok(dir_meta) = fs::symlink_metadata(&paths.dir) else {
        return false;
    };
    if dir_meta.file_type().is_symlink()
        || !dir_meta.is_dir()
        || dir_meta.dev() != paths.dir_id.dev
        || dir_meta.ino() != paths.dir_id.ino
        || dir_meta.uid() != paths.dir_id.uid
        || (dir_meta.mode() & 0o077) != 0
    {
        return false;
    }
    let Ok(sock_meta) = fs::symlink_metadata(&paths.sock) else {
        return false;
    };
    !sock_meta.file_type().is_symlink()
        && sock_meta.file_type().is_socket()
        && sock_meta.dev() == paths.sock_id.dev
        && sock_meta.ino() == paths.sock_id.ino
        && sock_meta.uid() == paths.sock_id.uid
        && (sock_meta.mode() & 0o077) == 0
}

#[cfg(not(unix))]
pub(super) fn verify_socket_paths(_paths: &HostSocketPaths) -> bool {
    false
}

#[cfg(unix)]
fn remove_owned_sock_by_uid(sock: &std::path::Path, expected_uid: u32) {
    use std::fs;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    if let Ok(meta) = fs::symlink_metadata(sock)
        && !meta.file_type().is_symlink()
        && meta.file_type().is_socket()
        && meta.uid() == expected_uid
    {
        let _ = fs::remove_file(sock);
    }
}

#[cfg(unix)]
fn remove_owned_dir(dir: &std::path::Path, dir_id: UnixPathIdentity) {
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    if let Ok(meta) = fs::symlink_metadata(dir)
        && !meta.file_type().is_symlink()
        && meta.is_dir()
        && meta.dev() == dir_id.dev
        && meta.ino() == dir_id.ino
        && meta.uid() == dir_id.uid
    {
        let _ = fs::remove_dir(dir);
    }
}

#[cfg(unix)]
pub(super) fn cleanup_socket_paths(paths: &HostSocketPaths) {
    use std::fs;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    if let Ok(sock_meta) = fs::symlink_metadata(&paths.sock)
        && !sock_meta.file_type().is_symlink()
        && sock_meta.file_type().is_socket()
        && sock_meta.dev() == paths.sock_id.dev
        && sock_meta.ino() == paths.sock_id.ino
        && sock_meta.uid() == paths.sock_id.uid
    {
        let _ = fs::remove_file(&paths.sock);
    }
    remove_owned_dir(&paths.dir, paths.dir_id);
}

#[cfg(unix)]
struct ActiveConnGuard(Arc<std::sync::atomic::AtomicUsize>);

#[cfg(unix)]
impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(unix)]
enum ParsedRpcRequest {
    List {
        grant: String,
        cursor: Option<String>,
        limit: usize,
    },
    Read {
        grant: String,
        name: String,
        rel: String,
    },
    Delivered {
        grant: String,
        name: String,
        rel: String,
    },
}

#[cfg(unix)]
fn is_transient_accept_error(err: &std::io::Error) -> bool {
    if matches!(
        err.kind(),
        std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::OutOfMemory
    ) {
        return true;
    }
    matches!(
        err.raw_os_error(),
        Some(libc::EMFILE | libc::ENFILE | libc::ENOBUFS | libc::ENOMEM)
    )
}

#[cfg(unix)]
fn accept_loop(
    listener: std::os::unix::net::UnixListener,
    catalog: Arc<ProductSkillCatalogState>,
    shutdown_flag: Arc<AtomicBool>,
    active_conns: Arc<std::sync::atomic::AtomicUsize>,
) {
    loop {
        if shutdown_flag.load(Ordering::Acquire) {
            break;
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                if shutdown_flag.load(Ordering::Acquire) {
                    let _ = write_reply(&mut stream, false);
                    break;
                }
                if stream.set_nonblocking(false).is_err() {
                    let _ = write_reply(&mut stream, false);
                    continue;
                }
                let prev = active_conns.fetch_add(1, Ordering::AcqRel);
                if prev >= HOST_RPC_MAX_CONCURRENT_CONNS {
                    active_conns.fetch_sub(1, Ordering::AcqRel);
                    let _ = write_reply(&mut stream, false);
                    continue;
                }
                let guard = ActiveConnGuard(Arc::clone(&active_conns));
                let catalog_clone = Arc::clone(&catalog);
                let _ = std::thread::Builder::new()
                    .name("af-skill-rpc".to_string())
                    .spawn(move || {
                        let _guard = guard;
                        handle_client_stream(&mut stream, &catalog_clone);
                    });
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {
                if shutdown_flag.load(Ordering::Acquire) {
                    break;
                }
            }
            Err(err) if is_transient_accept_error(&err) => {
                if shutdown_flag.load(Ordering::Acquire) {
                    break;
                }
                std::thread::sleep(HOST_ACCEPT_POLL_INTERVAL);
            }
            Err(_) => break,
        }
    }
}

#[cfg(unix)]
impl ParsedRpcRequest {
    fn op_kind(&self) -> ProductSkillCatalogOpKind {
        match self {
            Self::List { .. } => ProductSkillCatalogOpKind::List,
            Self::Read { .. } => ProductSkillCatalogOpKind::Read,
            Self::Delivered { .. } => ProductSkillCatalogOpKind::Delivered,
        }
    }
}

#[cfg(unix)]
struct ParseRpcError {
    op: ProductSkillCatalogOpKind,
    grant: Option<String>,
    reason: &'static str,
}

#[cfg(unix)]
enum ReadLineResult {
    Line(Vec<u8>),
    Empty,
    Invalid,
}

#[cfg(unix)]
fn parse_op_kind(raw: &str) -> Option<ProductSkillCatalogOpKind> {
    match raw {
        "list" => Some(ProductSkillCatalogOpKind::List),
        "read" => Some(ProductSkillCatalogOpKind::Read),
        "delivered" => Some(ProductSkillCatalogOpKind::Delivered),
        _ => None,
    }
}

#[cfg(unix)]
fn handle_client_stream(
    stream: &mut std::os::unix::net::UnixStream,
    catalog: &ProductSkillCatalogState,
) {
    if stream.set_read_timeout(Some(HOST_RPC_TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(HOST_RPC_TIMEOUT)).is_err()
    {
        let _ = write_reply(stream, false);
        return;
    }
    if !catalog.can_send_reply() {
        let _ = write_reply(stream, false);
        return;
    }
    let line = match read_ndjson_line(stream) {
        ReadLineResult::Line(line) => line,
        ReadLineResult::Empty => {
            let _ = write_reply(stream, false);
            return;
        }
        ReadLineResult::Invalid => {
            let reason = if !catalog.can_send_reply() {
                "revoked"
            } else {
                "invalid_request"
            };
            catalog.record_denied(ProductSkillCatalogOpKind::Read, None, None, reason);
            let _ = write_reply(stream, false);
            return;
        }
    };
    let req = match parse_rpc_request(&line) {
        Ok(req) => req,
        Err(err) => {
            let reason = if !catalog.can_send_reply() {
                "revoked"
            } else if err
                .grant
                .as_deref()
                .is_some_and(|grant| !catalog.matches_host_grant(grant))
            {
                "grant_mismatch"
            } else {
                err.reason
            };
            catalog.record_denied(err.op, None, None, reason);
            let _ = write_reply(stream, false);
            return;
        }
    };
    if !catalog.can_send_reply() {
        catalog.record_denied(req.op_kind(), None, None, "revoked");
        let _ = write_reply(stream, false);
        return;
    }
    match dispatch_rpc_request(req, catalog) {
        DispatchOutcome::ListAllowed => {
            if !catalog.can_send_reply_for_list() {
                catalog.finish_list_response(
                    ProductSkillCatalogOutcome::Denied,
                    false,
                    Some("revoked"),
                );
                let _ = write_reply(stream, false);
            } else if !write_reply(stream, true) {
                catalog.finish_list_response(
                    ProductSkillCatalogOutcome::Denied,
                    true,
                    Some("reply_send_failed"),
                );
            } else {
                catalog.finish_list_response(ProductSkillCatalogOutcome::Allowed, false, None);
            }
        }
        DispatchOutcome::DeliveredPrepared(prepared) => {
            if !catalog.can_send_reply_for_item(&prepared.name) {
                catalog.abort_delivered(&prepared, "revoked", false);
                let _ = write_reply(stream, false);
            } else if !write_reply(stream, true) {
                catalog.abort_delivered(&prepared, "reply_send_failed", true);
            } else {
                catalog.commit_delivered(&prepared);
            }
        }
        DispatchOutcome::Denied => {
            let _ = write_reply(stream, false);
        }
        DispatchOutcome::ReadReserved {
            name,
            rel,
            reserved,
        } => {
            if !catalog.can_send_reply_for_item(&name) {
                catalog.abort_reserved_read(&name, &rel, &reserved, "revoked", false);
                let _ = write_reply(stream, false);
            } else if !write_reply(stream, true) {
                catalog.abort_reserved_read(&name, &rel, &reserved, "reply_send_failed", true);
            }
        }
    }
}

#[cfg(unix)]
fn read_ndjson_line(stream: &mut std::os::unix::net::UnixStream) -> ReadLineResult {
    use std::io::{BufRead, BufReader, Read};

    let mut reader = BufReader::new((&*stream).take(HOST_RPC_MAX_REQUEST_BYTES as u64 + 1));
    let mut buf = Vec::new();
    let Ok(n) = reader.read_until(b'\n', &mut buf) else {
        return ReadLineResult::Invalid;
    };
    if n == 0 {
        return ReadLineResult::Empty;
    }
    if n > HOST_RPC_MAX_REQUEST_BYTES || buf.last() != Some(&b'\n') {
        return ReadLineResult::Invalid;
    }
    if !reader.buffer().is_empty() {
        return ReadLineResult::Invalid;
    }
    buf.pop();
    if buf.is_empty() {
        return ReadLineResult::Invalid;
    }
    ReadLineResult::Line(buf)
}

#[cfg(unix)]
fn write_reply(stream: &mut std::os::unix::net::UnixStream, ok: bool) -> bool {
    use std::io::Write;

    let payload: &[u8] = if ok { b"ok\n" } else { b"no\n" };
    stream.write_all(payload).is_ok() && stream.flush().is_ok()
}

#[cfg(unix)]
fn parse_rpc_request(line: &[u8]) -> Result<ParsedRpcRequest, ParseRpcError> {
    let parse_err = |op, grant, reason| ParseRpcError { op, grant, reason };
    let default_op = ProductSkillCatalogOpKind::Read;
    if line.contains(&b'\r') || line.contains(&0) {
        return Err(parse_err(default_op, None, "invalid_request"));
    }
    let text =
        std::str::from_utf8(line).map_err(|_| parse_err(default_op, None, "invalid_request"))?;
    let value: Value =
        serde_json::from_str(text).map_err(|_| parse_err(default_op, None, "invalid_request"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| parse_err(default_op, None, "invalid_request"))?;
    let raw_op = obj
        .get("op")
        .and_then(Value::as_str)
        .and_then(parse_op_kind);
    let op = raw_op.unwrap_or(default_op);
    let grant = obj
        .get("grant")
        .and_then(Value::as_str)
        .filter(|s| is_lower_hex(s, 64))
        .ok_or_else(|| parse_err(op, None, "invalid_request"))?
        .to_owned();
    let Some(op) = raw_op else {
        return Err(parse_err(default_op, Some(grant), "invalid_request"));
    };
    match op {
        ProductSkillCatalogOpKind::List => {
            if obj.len() != 4 {
                return Err(parse_err(op, Some(grant), "invalid_request"));
            }
            let cursor = match obj
                .get("cursor")
                .ok_or_else(|| parse_err(op, Some(grant.clone()), "invalid_request"))?
            {
                Value::Null => None,
                Value::String(raw) => {
                    if raw.is_empty() || raw.chars().any(char::is_whitespace) {
                        return Err(parse_err(op, Some(grant), "invalid_cursor"));
                    }
                    Some(raw.clone())
                }
                _ => return Err(parse_err(op, Some(grant), "invalid_cursor")),
            };
            let limit = obj
                .get("limit")
                .and_then(Value::as_u64)
                .ok_or_else(|| parse_err(op, Some(grant.clone()), "invalid_request"))?;
            if limit != SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE as u64 {
                return Err(parse_err(op, Some(grant), "invalid_page_size"));
            }
            Ok(ParsedRpcRequest::List {
                grant,
                cursor,
                limit: SKILL_MCP_CATALOG_DEFAULT_PAGE_SIZE,
            })
        }
        ProductSkillCatalogOpKind::Read => {
            if obj.len() != 4 {
                return Err(parse_err(op, Some(grant), "invalid_request"));
            }
            let (Some(name_str), Some(rel_str)) = (
                obj.get("name").and_then(Value::as_str),
                obj.get("rel").and_then(Value::as_str),
            ) else {
                return Err(parse_err(op, Some(grant), "invalid_request"));
            };
            if !is_valid_skill_mcp_name(name_str) {
                return Err(parse_err(op, Some(grant), "unknown_skill"));
            }
            if !is_safe_skill_rel_path(rel_str) {
                return Err(parse_err(op, Some(grant), "unknown_file"));
            }
            Ok(ParsedRpcRequest::Read {
                grant,
                name: name_str.to_owned(),
                rel: rel_str.to_owned(),
            })
        }
        ProductSkillCatalogOpKind::Delivered => {
            if obj.len() != 4 {
                return Err(parse_err(op, Some(grant), "invalid_request"));
            }
            let (Some(name_str), Some(rel_str)) = (
                obj.get("name").and_then(Value::as_str),
                obj.get("rel").and_then(Value::as_str),
            ) else {
                return Err(parse_err(op, Some(grant), "invalid_request"));
            };
            if !is_valid_skill_mcp_name(name_str) {
                return Err(parse_err(op, Some(grant), "unknown_skill"));
            }
            if !is_safe_skill_rel_path(rel_str) {
                return Err(parse_err(op, Some(grant), "unknown_file"));
            }
            Ok(ParsedRpcRequest::Delivered {
                grant,
                name: name_str.to_owned(),
                rel: rel_str.to_owned(),
            })
        }
        ProductSkillCatalogOpKind::Revoked => {
            Err(parse_err(default_op, Some(grant), "invalid_request"))
        }
    }
}

#[cfg(unix)]
enum DispatchOutcome {
    Denied,
    ListAllowed,
    DeliveredPrepared(PreparedDelivery),
    ReadReserved {
        name: String,
        rel: String,
        reserved: ReservedRead,
    },
}

#[cfg(unix)]
fn dispatch_rpc_request(
    req: ParsedRpcRequest,
    catalog: &ProductSkillCatalogState,
) -> DispatchOutcome {
    match req {
        ParsedRpcRequest::List {
            grant,
            cursor,
            limit,
        } => {
            if catalog
                .list_page_via_host(&grant, limit, cursor.as_deref())
                .is_ok()
            {
                DispatchOutcome::ListAllowed
            } else {
                DispatchOutcome::Denied
            }
        }
        ParsedRpcRequest::Read { grant, name, rel } => {
            match catalog.read_file_via_host(&grant, &name, &rel) {
                Ok(reserved) => DispatchOutcome::ReadReserved {
                    name,
                    rel,
                    reserved,
                },
                Err(_) => DispatchOutcome::Denied,
            }
        }
        ParsedRpcRequest::Delivered { grant, name, rel } => {
            match catalog.prepare_delivered(&grant, &name, &rel) {
                Ok(prepared) => DispatchOutcome::DeliveredPrepared(prepared),
                Err(_) => DispatchOutcome::Denied,
            }
        }
    }
}
