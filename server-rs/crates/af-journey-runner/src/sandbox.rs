use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Display;
use std::fs::{self, File};
use std::net::SocketAddr;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep, timeout};
use url::{Host, Url};

use crate::fake_cli::{
    AfInvocationRecord, FakeCliStateConfig, FakeProviderSpec, FakeScriptRule, GhInvocationRecord,
    InvocationRecord, SUPPORTED_PROVIDERS, read_af_invocations_jsonl, read_gh_invocations_jsonl,
    read_invocations_jsonl, read_invocations_strict, write_workspace_file_confined,
};
use crate::schema::{GitRepoFixture, StageSkillFixture};
use crate::ws_db::CheckError;

pub const SANDBOX_TOKEN: &str = "journey-l1-sandbox-token-0123456789abcdef";
pub const UNSHIP_TRIGGER: &str = "Remove class_b_off AFDESK_B_OFF/AFDESK_QA_MCP_OFF forwarding in sandbox.rs once all Class B toggles are retired from af-desk-server.";
pub const CLOSED_LOOPBACK_PROXY_URL: &str = "http://127.0.0.1:1";
pub const FORBIDDEN_ENV_PREFIXES: &str =
    "ANTHROPIC_ OPENAI_ GEMINI_ GOOGLE_ CLAUDE_ CODEX_ AGY_ CURSOR_";
pub const FORBIDDEN_EXACT_ENV_KEYS: [&str; 2] = ["AFDESK_VAULT_KEY", "AF_JOURNEY_SIGNING_KEY"];
pub const ALLOWED_PASSTHROUGH_ENV_KEYS: [&str; 3] = ["TMPDIR", "LANG", "LC_ALL"];
pub const POSIX_UTILITY_ALLOWLIST: &str =
    "sh cat sed sleep env mkdir rmdir rm dirname basename kill df";
pub const PROFILE_ENV_KEYS: [&str; 4] = [
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
    "AGY_HOME",
    "CURSOR_CONFIG_DIR",
];
const ALLOWED_CHILD_ENV: &str = "PATH HOME AFDESK_DATA_DIR AFDESK_INVOCATION_ID AFDESK_PARENT_INVOCATION_ID AFDESK_ROOM_ROUTE_TOKEN AFDESK_WORK_ITEMS_TOKEN AFDESK_READONLY_BRIEF_TOKEN AFDESK_RO_TOKEN AFDESK_SECRET_REQUEST_TOKEN AGY_CLI_DISABLE_AUTO_UPDATE AGY_CLI_FORCE_FILE_TOKEN_STORAGE XDG_CONFIG_HOME XDG_CACHE_HOME XDG_DATA_HOME NO_PROXY no_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy PWD SHLVL _";
const FORBIDDEN_ENV_PREFIX_BYTES: [&[u8]; 8] = [
    b"ANTHROPIC_",
    b"OPENAI_",
    b"GEMINI_",
    b"GOOGLE_",
    b"CLAUDE_",
    b"CODEX_",
    b"AGY_",
    b"CURSOR_",
];
static SANDBOX_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxError {
    InvalidUrl(String),
    UnsupportedScheme(String),
    NonLoopbackHost(String),
}

#[derive(Debug, Clone, Default)]
pub struct RunnerPaths {
    pub server_bin: PathBuf,
    pub runner_bin: PathBuf,
    pub migrations_dir: PathBuf,
    pub fixtures_dir: Option<PathBuf>,
    pub ui_cache_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct SandboxLaunchConfig {
    pub label: String,
    pub paths: RunnerPaths,
    pub stubbed_providers: BTreeMap<String, FakeProviderSpec>,
    pub fake_script: Vec<FakeScriptRule>,
    pub fake_af: bool,
    pub fake_af_all_board: Option<Value>,
    pub fake_gh: bool,
    pub fake_gh_issues: Vec<Value>,
    pub fake_gh_prs: Vec<Value>,
    pub seed_profile_dirs: Vec<String>,
    pub host_mode: Option<String>,
    pub git_repos: Vec<GitRepoFixture>,
    pub stage_skills: Vec<StageSkillFixture>,
    pub extra_parent_env: Vec<(String, String)>,
    pub audit_child_env: bool,
    pub class_b_off: bool,
    pub web_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct StagedSkillInfo {
    pub dir: PathBuf,
    pub tree_sha256: String,
    pub manifest: Value,
    pub instructions_bytes: u64,
    pub script_binding_sha256: Option<String>,
}

impl SandboxLaunchConfig {
    pub fn minimal(
        label: impl Into<String>,
        paths: &RunnerPaths,
        stubbed_providers: BTreeMap<String, FakeProviderSpec>,
    ) -> Self {
        Self {
            label: label.into(),
            paths: paths.clone(),
            stubbed_providers,
            ..Self::default()
        }
    }
}

struct TempRootGuard(PathBuf);
impl Drop for TempRootGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn s(e: impl Display) -> String {
    e.to_string()
}

fn write_mode(path: &Path, data: &[u8], mode: Option<u32>) -> Result<(), String> {
    fs::write(path, data).map_err(s)?;
    if let Some(m) = mode {
        fs::set_permissions(path, fs::Permissions::from_mode(m)).map_err(s)?;
    }
    Ok(())
}

pub fn has_forbidden_env_prefix(key: &str) -> bool {
    let bytes = key.as_bytes();
    FORBIDDEN_ENV_PREFIX_BYTES.iter().any(|prefix| {
        bytes
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    })
}

pub fn is_forbidden_exact_env_key(key: &str) -> bool {
    FORBIDDEN_EXACT_ENV_KEYS
        .iter()
        .any(|forbidden| key.eq_ignore_ascii_case(forbidden))
}

pub fn is_allowed_child_env_key(key: &str) -> bool {
    if is_forbidden_exact_env_key(key) {
        return false;
    }
    ALLOWED_PASSTHROUGH_ENV_KEYS.contains(&key)
        || PROFILE_ENV_KEYS.contains(&key)
        || ALLOWED_CHILD_ENV.split_ascii_whitespace().any(|k| k == key)
}

#[inline]
fn join_root_suffix(root: &str, suffix: &str) -> String {
    let mut out = String::with_capacity(root.len() + suffix.len());
    out.push_str(root);
    out.push_str(suffix);
    out
}

#[inline]
fn passthrough_slot_index(key: &str) -> Option<usize> {
    if is_forbidden_exact_env_key(key) {
        return None;
    }
    let idx = ALLOWED_PASSTHROUGH_ENV_KEYS
        .iter()
        .position(|allowed| *allowed == key)?;
    if has_forbidden_env_prefix(key) {
        return None;
    }
    Some(idx)
}

fn finalize_sanitized_server_env(
    passthrough: impl IntoIterator<Item = (String, String)>,
    root: &Path,
) -> BTreeMap<String, String> {
    let root_cow;
    let r = match root.to_str() {
        Some(s) => s,
        None => {
            root_cow = root.to_string_lossy();
            root_cow.as_ref()
        }
    };
    let bin = join_root_suffix(r, "/bin");
    let home = join_root_suffix(r, "/home");
    let xdg_cache = join_root_suffix(&home, "/.cache");
    let xdg_config = join_root_suffix(&home, "/.config");
    let xdg_data = join_root_suffix(&home, "/.local/share");
    let mut env: BTreeMap<String, String> = [
        ("AFDESK_DATA_DIR".to_owned(), join_root_suffix(r, "/data")),
        (
            "AFDESK_DISABLE_LIVE_MODEL_DISCOVERY".to_owned(),
            "1".to_owned(),
        ),
        (
            "AFDESK_DISABLE_ROUTINE_SCHEDULER".to_owned(),
            "1".to_owned(),
        ),
        (
            "AFDESK_DISABLE_STORAGE_MAINTENANCE".to_owned(),
            "1".to_owned(),
        ),
        ("AFDESK_ISOLATED_BIN_DIR".to_owned(), bin.clone()),
        ("AFDESK_TEST".to_owned(), "1".to_owned()),
        ("ALL_PROXY".to_owned(), CLOSED_LOOPBACK_PROXY_URL.to_owned()),
        ("GIT_CONFIG_GLOBAL".to_owned(), "/dev/null".to_owned()),
        ("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned()),
        ("GIT_CONFIG_SYSTEM".to_owned(), "/dev/null".to_owned()),
        ("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned()),
        ("HOME".to_owned(), home),
        (
            "HTTPS_PROXY".to_owned(),
            CLOSED_LOOPBACK_PROXY_URL.to_owned(),
        ),
        (
            "HTTP_PROXY".to_owned(),
            CLOSED_LOOPBACK_PROXY_URL.to_owned(),
        ),
        ("NO_PROXY".to_owned(), "127.0.0.1,localhost,::1".to_owned()),
        ("PATH".to_owned(), bin),
        ("XDG_CACHE_HOME".to_owned(), xdg_cache),
        ("XDG_CONFIG_HOME".to_owned(), xdg_config),
        ("XDG_DATA_HOME".to_owned(), xdg_data),
        ("all_proxy".to_owned(), CLOSED_LOOPBACK_PROXY_URL.to_owned()),
        (
            "http_proxy".to_owned(),
            CLOSED_LOOPBACK_PROXY_URL.to_owned(),
        ),
        (
            "https_proxy".to_owned(),
            CLOSED_LOOPBACK_PROXY_URL.to_owned(),
        ),
        ("no_proxy".to_owned(), "127.0.0.1,localhost,::1".to_owned()),
    ]
    .into_iter()
    .collect();
    for (k, v) in passthrough {
        env.entry(k).or_insert(v);
    }
    env
}

pub fn build_sanitized_server_env(
    parent_env: impl IntoIterator<Item = (String, String)>,
    extra: &[(String, String)],
    root: &Path,
) -> BTreeMap<String, String> {
    let mut slots: [Option<(String, String)>; ALLOWED_PASSTHROUGH_ENV_KEYS.len()] =
        Default::default();
    for (k, v) in parent_env {
        if let Some(idx) = passthrough_slot_index(&k) {
            slots[idx] = Some((k, v));
        }
    }
    for (k, v) in extra {
        if let Some(idx) = passthrough_slot_index(k) {
            match &mut slots[idx] {
                Some((_, existing)) => existing.clone_from(v),
                slot @ None => *slot = Some((k.clone(), v.clone())),
            }
        }
    }
    finalize_sanitized_server_env(slots.into_iter().flatten(), root)
}

pub fn build_sanitized_server_env_slices(
    parent_env: &[(&str, &str)],
    extra: &[(&str, &str)],
    root: &Path,
) -> BTreeMap<String, String> {
    let mut slots: [Option<(&str, &str)>; ALLOWED_PASSTHROUGH_ENV_KEYS.len()] = Default::default();
    for &(k, v) in parent_env {
        if let Some(idx) = passthrough_slot_index(k) {
            slots[idx] = Some((k, v));
        }
    }
    for &(k, v) in extra {
        if let Some(idx) = passthrough_slot_index(k) {
            slots[idx] = Some((k, v));
        }
    }
    finalize_sanitized_server_env(
        slots
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        root,
    )
}

pub fn validate_loopback_url(raw_url: &str) -> Result<Url, SandboxError> {
    let u = Url::parse(raw_url).map_err(|_| SandboxError::InvalidUrl(raw_url.into()))?;
    if !matches!(u.scheme(), "http" | "ws") {
        return Err(SandboxError::UnsupportedScheme(u.scheme().into()));
    }
    let ok = match u.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => false,
    };
    if !ok {
        return Err(SandboxError::NonLoopbackHost(
            u.host_str().unwrap_or_default().into(),
        ));
    }
    Ok(u)
}

pub async fn loopback_http(
    method: Method,
    raw_url: &str,
    auth_token: Option<&str>,
    body: Option<Value>,
) -> Result<(StatusCode, Value), SandboxError> {
    let (st, _, val) = loopback_http_with_cookie(method, raw_url, auth_token, None, body).await?;
    Ok((st, val))
}

pub async fn loopback_http_with_cookie(
    method: Method,
    raw_url: &str,
    auth_token: Option<&str>,
    cookie: Option<&str>,
    body: Option<Value>,
) -> Result<(StatusCode, Option<String>, Value), SandboxError> {
    let u = validate_loopback_url(raw_url)?;
    let host = u.host_str().unwrap_or("127.0.0.1");
    let port = u.port_or_known_default().unwrap_or(80);
    let err = || SandboxError::InvalidUrl(raw_url.into());
    let sock = match u.host() {
        Some(Host::Ipv4(ip)) => TcpStream::connect(SocketAddr::from((ip, port)))
            .await
            .map_err(|_| err())?,
        Some(Host::Ipv6(ip)) => TcpStream::connect(SocketAddr::from((ip, port)))
            .await
            .map_err(|_| err())?,
        Some(Host::Domain(_)) => TcpStream::connect(("localhost", port))
            .await
            .map_err(|_| err())?,
        None => return Err(err()),
    };
    let hs = hyper::client::conn::http1::handshake(TokioIo::new(sock)).await;
    let (mut tx, conn) = hs.map_err(|_| err())?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let uri = u
        .query()
        .map_or_else(|| u.path().into(), |q| format!("{}?{q}", u.path()));
    let raw = body
        .and_then(|v| serde_json::to_vec(&v).ok())
        .unwrap_or_default();
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", format!("{host}:{port}"))
        .header("content-type", "application/json");
    if let Some(tok) = auth_token {
        b = b.header("authorization", format!("Bearer {tok}"));
    }
    if let Some(ck) = cookie {
        b = b.header("cookie", ck);
    }
    let req = b.body(Full::new(Bytes::from(raw))).map_err(|_| err())?;
    let res = tx.send_request(req).await.map_err(|_| err())?;
    let st = res.status();
    let set_cookie = res
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let bytes = res
        .into_body()
        .collect()
        .await
        .map_err(|_| err())?
        .to_bytes();
    let val = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}));
    Ok((st, set_cookie, val))
}

fn validate_label(label: &str) -> Result<(), String> {
    let ok = !label.is_empty()
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !ok {
        return Err(format!("invalid sandbox label: {label}"));
    }
    Ok(())
}

fn validate_stubbed_providers(
    providers: &BTreeMap<String, FakeProviderSpec>,
) -> Result<(), String> {
    for p in providers.keys() {
        if !SUPPORTED_PROVIDERS.contains(&p.as_str()) {
            return Err(format!("unsupported stubbed provider: {p}"));
        }
    }
    Ok(())
}

fn sh_quote(val: &str) -> String {
    format!("'{}'", val.replace('\'', "'\\''"))
}

fn expand_af_board_placeholders(
    value: &Value,
    root: &Path,
    repos: &BTreeMap<String, PathBuf>,
) -> Value {
    let mut pairs: Vec<(String, String)> = Vec::with_capacity(repos.len() + 1);
    pairs.push(("$SANDBOX_ROOT".to_string(), root.display().to_string()));
    for (name, path) in repos {
        pairs.push((
            format!("$REPO_{}", name.to_ascii_uppercase()),
            path.display().to_string(),
        ));
    }
    pairs.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    expand_value_placeholders(value, &pairs)
}

fn expand_value_placeholders(value: &Value, pairs: &[(String, String)]) -> Value {
    match value {
        Value::String(raw) => {
            let mut out = raw.clone();
            for (token, replacement) in pairs {
                if out.contains(token.as_str()) {
                    out = out.replace(token.as_str(), replacement.as_str());
                }
            }
            Value::String(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| expand_value_placeholders(item, pairs))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), expand_value_placeholders(v, pairs)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn find_host_git() -> Result<PathBuf, String> {
    [
        "/usr/bin/git",
        "/opt/homebrew/bin/git",
        "/usr/local/bin/git",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
    .ok_or_else(|| "missing host git binary".into())
}

fn run_sandbox_git(
    git_bin: &Path,
    root: &Path,
    repo_dir: &Path,
    args: &[&str],
) -> Result<String, String> {
    let out = std::process::Command::new(git_bin)
        .env_clear()
        .env("HOME", root.join("home"))
        .env("PATH", root.join("bin"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(repo_dir)
        .output()
        .map_err(s)?;
    if !out.status.success() {
        return Err(format!(
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(s)?;
    for entry in fs::read_dir(src).map_err(s)? {
        let entry = entry.map_err(s)?;
        let file_type = entry.file_type().map_err(s)?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if file_type.is_symlink() {
            symlink(fs::read_link(&from).map_err(s)?, &to).map_err(s)?;
        } else {
            fs::copy(&from, &to).map_err(s)?;
        }
    }
    Ok(())
}

struct GitTemplateCache {
    skeleton_git: PathBuf,
    empty_commit_git: PathBuf,
}

fn git_template_cache() -> &'static Mutex<HashMap<PathBuf, GitTemplateCache>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, GitTemplateCache>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn current_uid(temp_base: &Path) -> Result<u32, String> {
    static UID: OnceLock<u32> = OnceLock::new();
    if let Some(uid) = UID.get() {
        return Ok(*uid);
    }
    let seq = SANDBOX_SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = temp_base.join(format!(".af-uid-probe-{}-{seq}", std::process::id()));
    let _ = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .map_err(s)?;
    let uid = fs::symlink_metadata(&probe).map_err(s)?.uid();
    let _ = fs::remove_file(&probe);
    Ok(*UID.get_or_init(|| uid))
}

fn ensure_private_dir(dir: &Path, uid: u32) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    if let Err(err) = builder.create(dir)
        && err.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(format!("create private cache dir {}: {err}", dir.display()));
    }
    let meta = fs::symlink_metadata(dir).map_err(s)?;
    if !meta.file_type().is_dir() {
        return Err(format!("cache path is not a directory: {}", dir.display()));
    }
    if meta.uid() != uid {
        return Err(format!(
            "cache directory owned by unexpected uid: {}",
            dir.display()
        ));
    }
    if meta.permissions().mode() & 0o777 != 0o700 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(s)?;
    }
    Ok(())
}

fn ensure_cache_subdir(name: &str) -> Result<PathBuf, String> {
    let temp_base = std::env::temp_dir();
    let uid = current_uid(&temp_base)?;
    let cache_root = temp_base.join(format!("af-test-cache-v1-{uid}"));
    ensure_private_dir(&cache_root, uid)?;
    let sub = cache_root.join(name);
    ensure_private_dir(&sub, uid)?;
    Ok(sub)
}

fn write_cached_wrapper(path: &Path, body: &str) -> Result<(), String> {
    let wrappers_dir = ensure_cache_subdir("journey-wrappers")?;
    let digest = sha256_lower_hex(body.as_bytes());
    let cached = wrappers_dir.join(&digest);
    if !cached.is_file() {
        let seq = SANDBOX_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = wrappers_dir.join(format!(".tmp.{digest}.{}.{seq}", std::process::id()));
        write_mode(&tmp, body.as_bytes(), Some(0o555))?;
        if let Err(err) = fs::rename(&tmp, &cached) {
            let _ = fs::remove_file(&tmp);
            if !cached.is_file() {
                return Err(format!(
                    "publish cached wrapper {}: {err}",
                    cached.display()
                ));
            }
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(s)?;
    }
    let _ = fs::remove_file(path);
    if fs::hard_link(&cached, path).is_err() {
        fs::copy(&cached, path).map_err(s)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o555)).map_err(s)?;
    }
    Ok(())
}

fn sandbox_wrapper_script(runner_bin: &Path, subcommand: &str, pass_provider: bool) -> String {
    let rq = sh_quote(&runner_bin.display().to_string());
    let provider_arg = if pass_provider {
        " --provider \"${p##*/}\""
    } else {
        ""
    };
    format!(
        "#!/bin/sh\np=$0\nh=0\nwhile [ -L \"$p\" ]; do\n  h=$((h + 1))\n  [ \"$h\" -le 40 ] || exit 127\n  case \"$p\" in */*) d=${{p%/*}} ;; *) d=. ;; esac\n  if [ -x /usr/bin/readlink ]; then t=$(/usr/bin/readlink \"$p\") || exit 127\n  elif [ -x /bin/readlink ]; then t=$(/bin/readlink \"$p\") || exit 127\n  else exit 127\n  fi\n  case \"$t\" in /*) p=$t ;; *) p=$d/$t ;; esac\ndone\ncase \"$p\" in\n  /*/*) d=${{p%/*}}; if [ \"$h\" -gt 0 ]; then r=$(CDPATH= cd -- \"$d/..\" && pwd) || exit 127; else r=${{d%/*}}; fi ;;\n  *) d=${{p%/*}}; [ \"$d\" = \"$p\" ] && d=.; r=$(CDPATH= cd -- \"$d/..\" && pwd) || exit 127 ;;\nesac\nexec {rq} {subcommand}{provider_arg} --state-dir \"$r/fake\" -- \"$@\"\n"
    )
}

fn ensure_git_templates(git_bin: &Path) -> Result<(PathBuf, PathBuf), String> {
    let mut guard = git_template_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(cache) = guard.get(git_bin)
        && cache.skeleton_git.is_dir()
        && cache.empty_commit_git.is_dir()
    {
        return Ok((cache.skeleton_git.clone(), cache.empty_commit_git.clone()));
    }
    let journey_git_dir = ensure_cache_subdir("journey-git")?;
    let key = sha256_lower_hex(git_bin.to_string_lossy().as_bytes());
    let target_dir = journey_git_dir.join(&key);
    let skeleton_git = target_dir.join("skeleton.git");
    let empty_commit_git = target_dir.join("empty_commit.git");
    if !skeleton_git.is_dir() || !empty_commit_git.is_dir() {
        let seq = SANDBOX_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_dir = journey_git_dir.join(format!(".tmp.{key}.{}.{seq}", std::process::id()));
        let tpl_root = tmp_dir.join("root");
        let skel_repo = tmp_dir.join("skel");
        let empty_repo = tmp_dir.join("empty");
        let staged_skel = tmp_dir.join("skeleton.git");
        let staged_empty = tmp_dir.join("empty_commit.git");
        let build_res = (|| -> Result<(), String> {
            for d in [
                tpl_root.join("home"),
                tpl_root.join("bin"),
                skel_repo.clone(),
                empty_repo.clone(),
            ] {
                fs::create_dir_all(d).map_err(s)?;
            }
            for args in [
                &["init", "-q"][..],
                &["symbolic-ref", "HEAD", "refs/heads/main"][..],
                &["config", "user.name", "Journey Test"][..],
                &["config", "user.email", "journey@example.com"][..],
            ] {
                run_sandbox_git(git_bin, &tpl_root, &skel_repo, args)?;
            }
            copy_dir_recursive(&skel_repo.join(".git"), &empty_repo.join(".git"))?;
            run_sandbox_git(
                git_bin,
                &tpl_root,
                &empty_repo,
                &["commit", "--allow-empty", "-q", "-m", "init"],
            )?;
            fs::rename(skel_repo.join(".git"), &staged_skel).map_err(s)?;
            fs::rename(empty_repo.join(".git"), &staged_empty).map_err(s)?;
            fs::remove_dir_all(&tpl_root).map_err(s)?;
            fs::remove_dir_all(&skel_repo).map_err(s)?;
            fs::remove_dir_all(&empty_repo).map_err(s)?;
            Ok(())
        })();
        if let Err(err) = build_res {
            let _ = fs::remove_dir_all(&tmp_dir);
            return Err(err);
        }
        if let Err(err) = fs::rename(&tmp_dir, &target_dir) {
            let _ = fs::remove_dir_all(&tmp_dir);
            if !skeleton_git.is_dir() || !empty_commit_git.is_dir() {
                return Err(format!(
                    "publish git template {}: {err}",
                    target_dir.display()
                ));
            }
        }
    }
    guard.insert(
        git_bin.to_path_buf(),
        GitTemplateCache {
            skeleton_git: skeleton_git.clone(),
            empty_commit_git: empty_commit_git.clone(),
        },
    );
    Ok((skeleton_git, empty_commit_git))
}

fn init_git_repo(git_bin: &Path, root: &Path, repo_dir: &Path) -> Result<(), String> {
    let (skeleton_git, empty_commit_git) = ensure_git_templates(git_bin)?;
    let has_entries = fs::read_dir(repo_dir).map_err(s)?.next().is_some();
    let dst_git = repo_dir.join(".git");
    if dst_git.exists() {
        let _ = fs::remove_dir_all(&dst_git);
    }
    if has_entries {
        copy_dir_recursive(&skeleton_git, &dst_git)?;
        run_sandbox_git(git_bin, root, repo_dir, &["add", "-A"])?;
        run_sandbox_git(
            git_bin,
            root,
            repo_dir,
            &["commit", "--allow-empty", "-q", "-m", "init"],
        )?;
    } else {
        copy_dir_recursive(&empty_commit_git, &dst_git)?;
    }
    Ok(())
}

async fn spawn_server_process(
    root: &Path,
    cfg: &SandboxLaunchConfig,
    seq: u64,
    host_mode: Option<&str>,
) -> Result<(Child, u16, String), String> {
    let tok_file = root.join("install-token");
    let stderr_path = root.join("server.stderr");
    let mut env = build_sanitized_server_env(std::env::vars(), &cfg.extra_parent_env, root);
    if cfg.class_b_off {
        env.insert("AFDESK_B_OFF".to_owned(), "1".to_owned());
        env.insert("AFDESK_QA_MCP_OFF".to_owned(), "1".to_owned());
    }
    if let Some(web_dir) = &cfg.web_dir {
        env.insert("AFDESK_WEB_DIR".to_owned(), web_dir.display().to_string());
    }
    let mut cmd = Command::new(&cfg.paths.server_bin);
    let base_flags = "--host 127.0.0.1 --port 0 --version 0.2.0-journey-l1";
    cmd.env_clear()
        .envs(&env)
        .args(base_flags.split_ascii_whitespace());
    for (f, v) in [
        ("--token-file", tok_file),
        ("--lock-home", root.join("lock")),
        ("--data-dir", root.join("data")),
        ("--migrations-dir", cfg.paths.migrations_dir.clone()),
    ] {
        cmd.arg(f).arg(v);
    }
    if host_mode == Some("boot-hold") {
        let mode_file = root.join("host-mode");
        write_mode(&mode_file, b"boot-hold\n", None)?;
        cmd.arg("--host-mode")
            .arg("boot-hold")
            .arg("--host-mode-file")
            .arg(mode_file)
            .arg("--headless-host");
    }
    cmd.arg("--instance-id").arg(format!("journey-l1-{seq}"));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(File::create(&stderr_path).map_err(s)?));
    let mut child = cmd.kill_on_drop(true).spawn().map_err(s)?;
    let mut rdr = BufReader::new(child.stdout.take().ok_or("no stdout")?);
    let ready = timeout(Duration::from_secs(10), async {
        let mut line = String::new();
        loop {
            line.clear();
            if rdr.read_line(&mut line).await.map_err(s)? == 0 {
                return Err("af-desk-server exited before ready".to_string());
            }
            if let Ok(v) = serde_json::from_str::<Value>(line.trim())
                && v["ready"] == true
                && let Some(p) = v["port"].as_u64().and_then(|n| u16::try_from(n).ok())
                && p > 0
                && let Some(u) = v["url"].as_str()
            {
                return Ok((p, u.to_string()));
            }
        }
    })
    .await;
    let (port, base_url) = match ready {
        Ok(Ok(pair)) => pair,
        other => {
            let _ = child.kill().await;
            let err = fs::read_to_string(&stderr_path).unwrap_or_default();
            return Err(format!("server start failed ({other:?}): {err}"));
        }
    };
    if let Err(e) = validate_loopback_url(&base_url) {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Err(format!("non-loopback: {e:?}"));
    }
    tokio::spawn(async move {
        let mut l = String::new();
        while rdr.read_line(&mut l).await.unwrap_or(0) > 0 {
            l.clear();
        }
    });
    Ok((child, port, base_url))
}

pub struct OutOfProcessSandbox {
    pub root: PathBuf,
    pub base_url: String,
    pub port: u16,
    pub repos: BTreeMap<String, PathBuf>,
    pub staged_skills: BTreeMap<String, StagedSkillInfo>,
    cfg: SandboxLaunchConfig,
    seq: u64,
    child: Option<Child>,
    _root_guard: TempRootGuard,
}

impl OutOfProcessSandbox {
    pub fn path(&self, sub: &str) -> PathBuf {
        self.root.join(sub)
    }

    pub fn db_path(&self) -> PathBuf {
        self.path("data/agentflow.db")
    }

    pub fn invocations_path(&self) -> PathBuf {
        self.path("fake/invocations.jsonl")
    }

    pub fn af_invocations_path(&self) -> PathBuf {
        self.path("fake/af-invocations.jsonl")
    }

    pub fn gh_invocations_path(&self) -> PathBuf {
        self.path("fake/gh-invocations.jsonl")
    }

    pub fn snapshot_profiles(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let profiles = self.path("data/profiles");
        if !profiles.is_dir() {
            return out;
        }
        let mut stack = vec![profiles.clone()];
        while let Some(cur) = stack.pop() {
            for e in fs::read_dir(&cur).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(rel) = p.strip_prefix(&profiles)
                    && let Ok(bytes) = fs::read(&p)
                {
                    out.insert(rel.to_string_lossy().into(), bytes);
                }
            }
        }
        out
    }

    pub fn write_repo_file(
        &self,
        repo_name: &str,
        rel_path: &str,
        content: &str,
    ) -> Result<(), String> {
        let repo_dir = self
            .repos
            .get(repo_name)
            .ok_or_else(|| format!("missing repo '{repo_name}'"))?;
        write_workspace_file_confined(&self.root, repo_dir, rel_path, content).map(|_| ())
    }

    pub fn commit_repo_file(
        &self,
        repo_name: &str,
        rel_path: &str,
        content: &str,
    ) -> Result<String, String> {
        let repo_dir = self
            .repos
            .get(repo_name)
            .ok_or_else(|| format!("missing repo '{repo_name}'"))?;
        write_workspace_file_confined(&self.root, repo_dir, rel_path, content)?;
        let git_bin = find_host_git()?;
        let run_git = |args: &[&str]| run_sandbox_git(&git_bin, &self.root, repo_dir, args);
        run_git(&["checkout", "-q", "-B", "af/journey-run"])?;
        run_git(&["add", "-A"])?;
        run_git(&["commit", "-q", "-m", "journey change"])?;
        run_git(&["rev-parse", "HEAD"])
    }

    pub async fn start(cfg: SandboxLaunchConfig) -> Result<Self, String> {
        validate_label(&cfg.label)?;
        validate_stubbed_providers(&cfg.stubbed_providers)?;
        let seq = SANDBOX_SEQ.fetch_add(1, Ordering::Relaxed);
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-j-l1-{}-{}-{seq}-{ns}",
            cfg.label,
            std::process::id()
        ));
        let guard = TempRootGuard(root.clone());
        for sub in ["lock", "data", "home", "bin", "fake", "repos/main"] {
            fs::create_dir_all(root.join(sub)).map_err(s)?;
        }
        let (bin, fake) = (root.join("bin"), root.join("fake"));
        let mut repos = BTreeMap::new();
        let needs_git = cfg.git_repos.iter().any(|r| r.init_git);
        let git_bin = if needs_git {
            let gb = find_host_git()?;
            symlink(&gb, bin.join("git")).map_err(s)?;
            Some(gb)
        } else {
            None
        };
        if cfg.git_repos.is_empty() {
            repos.insert("main".into(), root.join("repos/main"));
        } else {
            for repo in &cfg.git_repos {
                validate_label(&repo.name)?;
                let repo_dir = root.join("repos").join(&repo.name);
                fs::create_dir_all(&repo_dir).map_err(s)?;
                for (rel, content) in &repo.initial_files {
                    write_workspace_file_confined(&root, &repo_dir, rel, content)?;
                }
                if repo.init_git
                    && let Some(gb) = git_bin.as_deref()
                {
                    init_git_repo(gb, &root, &repo_dir)?;
                }
                let canon_repo = fs::canonicalize(&repo_dir).map_err(s)?;
                for (rel_link, target) in &repo.symlinks {
                    if !crate::schema::is_normal_rel_path(rel_link) || target.is_empty() {
                        return Err(format!("invalid symlink fixture entry: '{rel_link}'"));
                    }
                    let link_path = repo_dir.join(rel_link);
                    if let Some(parent) = link_path.parent() {
                        fs::create_dir_all(parent).map_err(s)?;
                        let canon_parent = fs::canonicalize(parent).map_err(s)?;
                        if !canon_parent.starts_with(&canon_repo) {
                            return Err(format!(
                                "symlink fixture parent escapes repo: '{rel_link}'"
                            ));
                        }
                    }
                    symlink(Path::new(target), &link_path).map_err(s)?;
                }
                repos.insert(repo.name.clone(), repo_dir);
            }
        }
        for util in POSIX_UTILITY_ALLOWLIST.split_ascii_whitespace() {
            let dst = ["/bin", "/usr/bin"]
                .into_iter()
                .map(|d| Path::new(d).join(util))
                .find(|p| p.is_file());
            symlink(
                dst.ok_or_else(|| format!("missing POSIX '{util}'"))?,
                bin.join(util),
            )
            .map_err(s)?;
        }
        for acc_id in &cfg.seed_profile_dirs {
            validate_label(acc_id)?;
            let pdir = root.join("data/profiles").join(acc_id);
            fs::create_dir_all(&pdir).map_err(s)?;
            write_mode(
                &pdir.join("credentials.json"),
                br#"{"token":"SENTINEL_OAUTH_SECRET_999"}"#,
                None,
            )?;
            write_mode(
                &pdir.join("transcript.jsonl"),
                b"{\"role\":\"user\",\"text\":\"local-cli\"}\n",
                None,
            )?;
        }
        let state = FakeCliStateConfig {
            sandbox_root: root.display().to_string(),
            providers: cfg.stubbed_providers.clone(),
            audit_env: cfg.audit_child_env,
        };
        write_mode(
            &fake.join("state.json"),
            &serde_json::to_vec(&state).map_err(s)?,
            None,
        )?;
        write_mode(
            &fake.join("fake-script.json"),
            &serde_json::to_vec(&cfg.fake_script).map_err(s)?,
            None,
        )?;
        write_mode(&fake.join("invocations.jsonl"), b"", None)?;
        if !cfg.stubbed_providers.is_empty() {
            let cli_sh = sandbox_wrapper_script(&cfg.paths.runner_bin, "fake-cli", true);
            for p in cfg.stubbed_providers.keys() {
                write_cached_wrapper(&bin.join(p), &cli_sh)?;
            }
        }
        if cfg.fake_af {
            for sub in ["af-state", "af-wt"] {
                fs::create_dir_all(root.join(sub)).map_err(s)?;
            }
            if let Some(board) = &cfg.fake_af_all_board {
                let expanded = expand_af_board_placeholders(board, &root, &repos);
                write_mode(
                    &fake.join("af-all-board.json"),
                    &serde_json::to_vec(&expanded).map_err(s)?,
                    None,
                )?;
            }
            let af_bin = bin.join("af");
            let af_sh = sandbox_wrapper_script(&cfg.paths.runner_bin, "fake-af", false);
            write_cached_wrapper(&af_bin, &af_sh)?;
            let lock = json!({"schema": 1, "af": {"path": af_bin.display().to_string()}});
            let lock_bytes = serde_json::to_vec(&lock).map_err(s)?;
            write_mode(&root.join("data/tools.lock.json"), &lock_bytes, None)?;
            write_mode(&root.join("home/tools.lock.json"), &lock_bytes, None)?;
        }
        if cfg.fake_gh {
            write_mode(
                &fake.join("gh-issues.json"),
                &serde_json::to_vec(&cfg.fake_gh_issues).map_err(s)?,
                None,
            )?;
            write_mode(
                &fake.join("gh-prs.json"),
                &serde_json::to_vec(&cfg.fake_gh_prs).map_err(s)?,
                None,
            )?;
            let gh_bin = bin.join("gh");
            let gh_sh = sandbox_wrapper_script(&cfg.paths.runner_bin, "fake-gh", false);
            write_cached_wrapper(&gh_bin, &gh_sh)?;
        }
        let staged_skills =
            stage_skill_fixtures(cfg.paths.fixtures_dir.as_deref(), &root, &cfg.stage_skills)?;
        let tok_file = root.join("install-token");
        write_mode(
            &tok_file,
            format!("{SANDBOX_TOKEN}\n").as_bytes(),
            Some(0o600),
        )?;
        let (child, port, base_url) =
            spawn_server_process(&root, &cfg, seq, cfg.host_mode.as_deref()).await?;
        Ok(Self {
            root,
            base_url,
            port,
            repos,
            staged_skills,
            cfg,
            seq,
            child: Some(child),
            _root_guard: guard,
        })
    }

    pub async fn stop_server(&mut self) {
        if let Some(mut c) = self.child.take() {
            if let Some(pid) = c.id().filter(|&pid| pid > 1) {
                let _ = Command::new(self.path("bin/kill"))
                    .args(["-TERM", &pid.to_string()])
                    .output()
                    .await;
            }
            if timeout(Duration::from_secs(3), c.wait()).await.is_err() {
                let _ = c.kill().await;
                let _ = c.wait().await;
            }
        }
    }

    pub async fn restart_server(&mut self, host_mode: Option<&str>) -> Result<(), String> {
        self.stop_server().await;
        let next_seq = SANDBOX_SEQ.fetch_add(1, Ordering::Relaxed);
        let (child, port, base_url) =
            spawn_server_process(&self.root, &self.cfg, next_seq, host_mode).await?;
        self.seq = next_seq;
        self.port = port;
        self.base_url = base_url;
        self.child = Some(child);
        Ok(())
    }

    pub fn read_invocations(&self) -> Result<Vec<InvocationRecord>, String> {
        read_invocations_jsonl(&self.invocations_path())
    }

    pub fn read_invocations_strict(&self) -> Result<Vec<InvocationRecord>, String> {
        read_invocations_strict(&self.invocations_path())
    }

    pub fn has_stubbed_provider(&self, provider: &str) -> bool {
        self.cfg.stubbed_providers.contains_key(provider)
            && self.path("bin").join(provider).is_file()
    }

    pub fn read_af_invocations(&self) -> Result<Vec<AfInvocationRecord>, String> {
        read_af_invocations_jsonl(&self.af_invocations_path())
    }

    pub fn read_gh_invocations(&self) -> Result<Vec<GhInvocationRecord>, String> {
        read_gh_invocations_jsonl(&self.gh_invocations_path())
    }

    pub async fn request_url(
        &self,
        method: Method,
        raw_url: &str,
        body: Option<Value>,
        with_auth: bool,
    ) -> Result<(StatusCode, Value), SandboxError> {
        loopback_http(method, raw_url, with_auth.then_some(SANDBOX_TOKEN), body).await
    }

    pub async fn request_url_with_cookie(
        &self,
        method: Method,
        raw_url: &str,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> Result<(StatusCode, Option<String>, Value), SandboxError> {
        loopback_http_with_cookie(method, raw_url, None, cookie, body).await
    }

    pub async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), String> {
        self.request_with_token(method, path, SANDBOX_TOKEN, body)
            .await
    }

    pub async fn request_with_token(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), String> {
        let url = format!("{}{path}", self.base_url);
        loopback_http(method, &url, Some(token), body)
            .await
            .map_err(|e| format!("req {path}: {e:?}"))
    }

    pub async fn provision_mobile_token(&self, scope: &str) -> Result<String, String> {
        let (pair_st, pair_body) = self
            .request(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({ "allowLoopback": true, "scope": scope })),
            )
            .await?;
        if pair_st != StatusCode::OK {
            return Err(format!(
                "mobile-pair ({scope}) failed: {pair_st} {pair_body}"
            ));
        }
        let code = pair_body["code"]
            .as_str()
            .filter(|c| !c.is_empty())
            .ok_or_else(|| format!("mobile-pair ({scope}) missing code: {pair_body}"))?;
        let exchange_url = format!("{}/api/auth/pair/exchange", self.base_url);
        let (ex_st, ex_body) = loopback_http(
            Method::POST,
            &exchange_url,
            None,
            Some(json!({
                "code": code,
                "scope": scope,
                "deviceName": format!("Journey {scope}"),
                "platform": "ios",
            })),
        )
        .await
        .map_err(|e| format!("pair exchange ({scope}): {e:?}"))?;
        if ex_st != StatusCode::OK {
            return Err(format!("pair exchange ({scope}) failed: {ex_st} {ex_body}"));
        }
        let actual_scope = ex_body["scope"].as_str().unwrap_or("");
        if actual_scope != scope {
            return Err(format!(
                "pair exchange scope mismatch: expected '{scope}', got '{actual_scope}'"
            ));
        }
        let tok = ex_body["sessionToken"]
            .as_str()
            .filter(|t| t.starts_with("cds_"))
            .ok_or_else(|| {
                format!("pair exchange ({scope}) missing cds_ sessionToken: {ex_body}")
            })?;
        Ok(tok.to_string())
    }

    async fn poll_get_ok(&self, path: &str, label: &str) -> Result<Value, CheckError> {
        let (st, payload) = self
            .request(Method::GET, path, None)
            .await
            .map_err(CheckError::Harness)?;
        if st != StatusCode::OK {
            return Err(CheckError::Harness(format!("{label}: {st} {payload}")));
        }
        Ok(payload)
    }

    pub async fn wait_for_session_terminal(&self, sid: &str) -> Result<Value, String> {
        self.wait_for_session_terminal_classified(sid)
            .await
            .map_err(CheckError::into_message)
    }

    pub async fn wait_for_session_terminal_classified(
        &self,
        sid: &str,
    ) -> Result<Value, CheckError> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let path = format!("/api/sessions/{sid}/snapshot");
        let label = format!("snapshot {sid}");
        loop {
            let snap = self.poll_get_ok(&path, &label).await?;
            let st_s = snap["session"]["status"].as_str().unwrap_or("");
            let busy = snap["turns"].as_array().is_some_and(|ts| {
                ts.iter().any(|t| {
                    matches!(
                        t["status"].as_str(),
                        Some("running" | "starting" | "queued")
                    )
                })
            });
            if st_s != "running" && st_s != "starting" && !busy {
                return Ok(snap);
            }
            if Instant::now() >= deadline {
                return Err(CheckError::Assertion(format!("timeout session {sid}")));
            }
            sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn wait_for_bot_terminal_classified(
        &self,
        bot_id: &str,
        conv_id: &str,
        msg_id: &str,
    ) -> Result<Value, CheckError> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let path = format!("/api/bots/{bot_id}/messages?conversationId={conv_id}");
        let label = format!("bot messages {bot_id}");
        loop {
            let payload = self.poll_get_ok(&path, &label).await?;
            let done = payload["messages"]
                .as_array()
                .and_then(|arr| arr.iter().find(|m| m["messageId"].as_str() == Some(msg_id)))
                .is_some_and(|m| {
                    m["isFinal"].as_bool() == Some(true)
                        || matches!(m["phase"].as_str(), Some("done" | "failed"))
                });
            if done {
                return Ok(payload);
            }
            if Instant::now() >= deadline {
                return Err(CheckError::Assertion(format!(
                    "timeout bot {bot_id} message {msg_id}"
                )));
            }
            sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn wait_for_bot_run_terminal_classified(
        &self,
        bot_id: &str,
        run_id: &str,
    ) -> Result<Value, CheckError> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let path = format!("/api/bots/{bot_id}/runs");
        let label = format!("bot runs {bot_id}");
        loop {
            let payload = self.poll_get_ok(&path, &label).await?;
            if let Some(run) = payload["runs"]
                .as_array()
                .and_then(|arr| arr.iter().find(|r| r["runId"].as_str() == Some(run_id)))
            {
                let state = run["state"].as_str().unwrap_or("");
                if matches!(state, "DONE" | "FAILED" | "ESTOPPED" | "CANCELLED") {
                    return Ok(run.clone());
                }
            }
            if Instant::now() >= deadline {
                return Err(CheckError::Assertion(format!(
                    "timeout bot run {bot_id} {run_id}"
                )));
            }
            sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn wait_for_room_replies(
        &self,
        room_id: &str,
        chain_id: &str,
        origin_id: &str,
        expected: &[String],
    ) -> Result<(), CheckError> {
        if !valid_recipients(expected) {
            return Err(CheckError::Assertion(
                "roomReplies requires unique nonempty expectedRecipients".into(),
            ));
        }
        let path = format!("/api/bots/rooms/{room_id}/chains/{chain_id}/reply-progress");
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let payload = self.poll_get_ok(&path, "room replies").await?;
            if all_replies_match(&payload, chain_id, origin_id, expected) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(CheckError::Assertion(format!(
                    "missing room replies for {room_id} chain {chain_id}"
                )));
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    pub async fn wait_for_room_terminal_classified(
        &self,
        room_id: &str,
    ) -> Result<Value, CheckError> {
        let deadline = Instant::now() + Duration::from_secs(15);
        let path = format!("/api/bots/rooms/{room_id}");
        let label = format!("room {room_id}");
        loop {
            let room = self.poll_get_ok(&path, &label).await?;
            let st_s = room["state"].as_str().unwrap_or("");
            if matches!(
                st_s,
                "COMPLETED"
                    | "HALTED_LOOP"
                    | "HALTED_BUDGET"
                    | "ESTOPPED"
                    | "ARCHIVED"
                    | "AWAITING_OWNER"
            ) {
                return Ok(room);
            }
            if Instant::now() >= deadline {
                return Err(CheckError::Assertion(format!(
                    "timeout room {room_id} state={st_s}"
                )));
            }
            sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn wait_for_factory_tick(
        &self,
        project_id: &str,
        min_updated_at: &str,
    ) -> Result<Value, String> {
        self.wait_for_factory_tick_classified(project_id, min_updated_at)
            .await
            .map_err(CheckError::into_message)
    }

    pub async fn wait_for_factory_tick_classified(
        &self,
        project_id: &str,
        min_updated_at: &str,
    ) -> Result<Value, CheckError> {
        self.wait_for_factory_tick_with_mode(project_id, min_updated_at, false)
            .await
    }

    pub async fn wait_for_factory_tick_settled(
        &self,
        project_id: &str,
        min_updated_at: &str,
    ) -> Result<Value, String> {
        self.wait_for_factory_tick_settled_classified(project_id, min_updated_at)
            .await
            .map_err(CheckError::into_message)
    }

    pub async fn wait_for_factory_tick_settled_classified(
        &self,
        project_id: &str,
        min_updated_at: &str,
    ) -> Result<Value, CheckError> {
        self.wait_for_factory_tick_with_mode(project_id, min_updated_at, true)
            .await
    }

    async fn wait_for_factory_tick_with_mode(
        &self,
        project_id: &str,
        min_updated_at: &str,
        allow_equal_updated_at: bool,
    ) -> Result<Value, CheckError> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let path = format!("/api/projects/{project_id}/factory");
        let label = format!("factory {project_id}");
        loop {
            let snap = self.poll_get_ok(&path, &label).await?;
            let done = snap["loop"]["loop"]["lastPassAt"].is_string()
                && (min_updated_at.is_empty()
                    || snap["loop"]["updatedAt"].as_str().is_some_and(|u| {
                        if allow_equal_updated_at {
                            u >= min_updated_at
                        } else {
                            u > min_updated_at
                        }
                    }));
            if done {
                return Ok(snap);
            }
            if Instant::now() >= deadline {
                return Err(CheckError::Assertion(format!(
                    "timeout factory tick {project_id}"
                )));
            }
            sleep(Duration::from_millis(20)).await;
        }
    }

    pub async fn shutdown(mut self) {
        if let Some(mut c) = self.child.take() {
            if let Some(pid) = c.id().filter(|&pid| pid > 1) {
                let _ = Command::new(self.path("bin/kill"))
                    .args(["-TERM", &pid.to_string()])
                    .output()
                    .await;
            }
            if timeout(Duration::from_secs(3), c.wait()).await.is_err() {
                let _ = c.kill().await;
                let _ = c.wait().await;
            }
        }
    }
}

impl Drop for OutOfProcessSandbox {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            if let Some(pid) = c.id().filter(|&pid| pid > 1) {
                let _ = std::process::Command::new(self.path("bin/kill"))
                    .args(["-TERM", &pid.to_string()])
                    .output();
            }
            let wait_bounded = |child: &mut Child, max_ms: u64| -> bool {
                let start = std::time::Instant::now();
                while start.elapsed() < Duration::from_millis(max_ms) {
                    if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
                        return true;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                matches!(child.try_wait(), Ok(Some(_)) | Err(_))
            };
            if !wait_bounded(&mut c, 500) {
                let _ = c.start_kill();
                let _ = wait_bounded(&mut c, 500);
            }
        }
    }
}

fn sha256_lower_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = input.to_vec();
    let bit_len = (msg.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

fn canonical_json_str(val: &Value) -> String {
    match val {
        Value::Object(map) => {
            let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let mut out = String::from("{");
            for (i, (k, v)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_else(|_| "\"\"".into()));
                out.push(':');
                out.push_str(&canonical_json_str(v));
            }
            out.push('}');
            out
        }
        Value::Array(items) => {
            let mut out = String::from("[");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&canonical_json_str(item));
            }
            out.push(']');
            out
        }
        _ => serde_json::to_string(val).unwrap_or_else(|_| "null".into()),
    }
}

fn is_exec_skill_file(rel: &str, bytes: &[u8], mode: u32) -> bool {
    const EXTS: [&str; 17] = [
        ".sh", ".bash", ".zsh", ".py", ".rb", ".pl", ".js", ".mjs", ".cjs", ".ts", ".mts", ".cts",
        ".ps1", ".bat", ".cmd", ".exe", ".bin",
    ];
    let lower = rel.to_ascii_lowercase();
    rel.starts_with("scripts/")
        || EXTS.iter().any(|e| lower.ends_with(e))
        || bytes.starts_with(b"#!")
        || (mode & 0o111) != 0
}

fn skill_role(rel: &str) -> &'static str {
    if rel == "SKILL.md" {
        "skill_md"
    } else if rel.starts_with("references/") {
        "reference"
    } else if rel.starts_with("scripts/") {
        "script"
    } else {
        "asset"
    }
}

fn copy_skill_tree(
    src_dir: &Path,
    dst_dir: &Path,
    rel_prefix: &str,
    entries: &mut Vec<(String, String, u64, String, bool)>,
) -> Result<(), String> {
    fs::create_dir_all(dst_dir).map_err(s)?;
    let mut items: Vec<_> = fs::read_dir(src_dir)
        .map_err(s)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(s)?;
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        let name_os = entry.file_name();
        let name = name_os.to_str().ok_or("non-utf8 skill path")?;
        let sp = entry.path();
        let meta = fs::symlink_metadata(&sp).map_err(s)?;
        if meta.file_type().is_symlink() {
            return Err(format!("symlink in skill fixture: {name}"));
        }
        let rel = if rel_prefix.is_empty() {
            name.to_string()
        } else {
            format!("{rel_prefix}/{name}")
        };
        let dp = dst_dir.join(name);
        if meta.file_type().is_dir() {
            copy_skill_tree(&sp, &dp, &rel, entries)?;
        } else if meta.file_type().is_file() {
            let bytes = fs::read(&sp).map_err(s)?;
            let mode = meta.permissions().mode();
            let exec = is_exec_skill_file(&rel, &bytes, mode);
            write_mode(&dp, &bytes, exec.then_some(0o755))?;
            entries.push((
                rel.clone(),
                skill_role(&rel).into(),
                bytes.len() as u64,
                sha256_lower_hex(&bytes),
                exec,
            ));
        }
    }
    Ok(())
}

fn is_normal_rel_source(rel: &str) -> bool {
    if rel.is_empty() || rel.ends_with('/') || rel.contains('\\') {
        return false;
    }
    let path = Path::new(rel);
    let mut comps = path.components().peekable();
    !path.is_absolute()
        && comps.peek().is_some()
        && comps.all(|c| matches!(c, Component::Normal(_)))
}

fn resolve_confined_skill_dir(fixtures_root: &Path, source: &str) -> Result<PathBuf, String> {
    if !is_normal_rel_source(source) {
        return Err(format!("invalid skill source path '{source}'"));
    }
    let canon_root = fs::canonicalize(fixtures_root).map_err(s)?;
    let mut cur = canon_root.clone();
    for comp in Path::new(source).components() {
        cur.push(comp.as_os_str());
        let meta = fs::symlink_metadata(&cur)
            .map_err(|_| format!("missing skill fixture '{}'", cur.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!("symlink skill fixture blocked '{}'", cur.display()));
        }
        if !meta.file_type().is_dir() {
            return Err(format!(
                "skill fixture is not a directory '{}'",
                cur.display()
            ));
        }
        let canon_cur = fs::canonicalize(&cur).map_err(s)?;
        if !canon_cur.starts_with(&canon_root) {
            return Err(format!("skill fixture escapes root '{}'", cur.display()));
        }
        cur = canon_cur;
    }
    Ok(cur)
}

fn stage_skill_fixtures_from(
    fixtures_root: &Path,
    root: &Path,
    specs: &[StageSkillFixture],
) -> Result<BTreeMap<String, StagedSkillInfo>, String> {
    let mut out = BTreeMap::new();
    let mut seen_ids = BTreeSet::new();
    for spec in specs {
        validate_label(&spec.id)?;
        if !seen_ids.insert(spec.id.as_str()) {
            return Err(format!("duplicate stageSkills id '{}'", spec.id));
        }
        if let Some(bot_id) = spec.bot_id.as_deref() {
            validate_label(bot_id)?;
        }
        let src = resolve_confined_skill_dir(fixtures_root, &spec.source)?;
        let dst = root.join("data/skill-sources").join(&spec.id);
        let mut files = Vec::new();
        copy_skill_tree(&src, &dst, "", &mut files)?;
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let digest_arr: Vec<Value> = files
            .iter()
            .map(|(r, _, b, h, _)| json!([r, b, h]))
            .collect();
        let tree_sha = sha256_lower_hex(canonical_json_str(&Value::Array(digest_arr)).as_bytes());
        let instr_bytes = files
            .iter()
            .find(|(r, _, _, _, _)| r == "SKILL.md")
            .map(|(_, _, b, _, _)| *b)
            .ok_or("skill fixture missing SKILL.md")?;
        let manifest: Vec<Value> = files
            .iter()
            .map(|(r, role, b, h, exec)| {
                json!({"relPath": r, "role": role, "bytes": b, "sha256": h, "executable": exec})
            })
            .collect();
        let scripts: Vec<Value> = files
            .iter()
            .filter(|(_, _, _, _, exec)| *exec)
            .map(|(r, _, _, h, _)| json!([r, h]))
            .collect();
        let script_bind = spec.bot_id.as_deref().map(|bot_id| {
            let p = json!(["skill_script_exec", bot_id, &spec.id, &tree_sha, scripts]);
            sha256_lower_hex(canonical_json_str(&p).as_bytes())
        });
        out.insert(
            spec.id.clone(),
            StagedSkillInfo {
                dir: dst,
                tree_sha256: tree_sha,
                manifest: Value::Array(manifest),
                instructions_bytes: instr_bytes,
                script_binding_sha256: script_bind,
            },
        );
    }
    Ok(out)
}

fn stage_skill_fixtures(
    fixtures_dir: Option<&Path>,
    root: &Path,
    specs: &[StageSkillFixture],
) -> Result<BTreeMap<String, StagedSkillInfo>, String> {
    if specs.is_empty() {
        return Ok(BTreeMap::new());
    }
    let fixtures_root = fixtures_dir.ok_or("fixtures_dir not configured for stageSkills")?;
    if !fixtures_root.is_dir() {
        return Err(format!(
            "missing fixtures_dir for stageSkills '{}'",
            fixtures_root.display()
        ));
    }
    stage_skill_fixtures_from(fixtures_root, root, specs)
}

fn selected_journey_dir(selected: &Path) -> &Path {
    if selected.is_file()
        || selected
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".journey.json"))
    {
        match selected.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        }
    } else {
        selected
    }
}

fn is_journey_tree_root(dir: &Path) -> bool {
    dir.file_name().and_then(|n| n.to_str()) == Some("journeys")
        || dir.join("schema/journey.v1.schema.json").is_file()
        || dir.join("TEMPLATE.journey.json").is_file()
}

fn resolve_journey_root(selected: &Path) -> Option<PathBuf> {
    let base = selected_journey_dir(selected);
    if is_journey_tree_root(base) {
        return Some(base.to_path_buf());
    }
    for anc in base.ancestors().skip(1) {
        if anc.as_os_str().is_empty()
            || anc.parent().is_none()
            || anc.join(".git").exists()
            || anc.join("Cargo.toml").exists()
        {
            break;
        }
        if is_journey_tree_root(anc) {
            return Some(anc.to_path_buf());
        }
    }
    None
}

pub fn resolve_fixtures_dir_for_journey_path(selected: &Path) -> PathBuf {
    let base = selected_journey_dir(selected);
    let direct = base.join("fixtures");
    if direct.is_dir() {
        return direct;
    }
    if let Some(root) = resolve_journey_root(selected) {
        return root.join("fixtures");
    }
    direct
}

pub fn resolve_schema_path_for_journey_path(selected: &Path) -> Option<PathBuf> {
    let root = resolve_journey_root(selected)
        .unwrap_or_else(|| selected_journey_dir(selected).to_path_buf());
    let schema = root.join("schema/journey.v1.schema.json");
    schema.is_file().then_some(schema)
}

pub fn find_repo_root() -> Option<PathBuf> {
    let mut cur = std::env::current_dir().ok()?;
    while !cur.join("server-rs/crates/af-desk-db/migrations").is_dir() {
        if !cur.pop() {
            return None;
        }
    }
    Some(cur)
}

fn trimmed_env_path(value: Option<&std::ffi::OsStr>) -> Option<&std::ffi::OsStr> {
    let raw = value?;
    match raw.to_str() {
        Some(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| std::ffi::OsStr::new(trimmed))
        }
        None => (!raw.is_empty()).then_some(raw),
    }
}

fn resolve_server_bin_env_values(
    primary: Option<&std::ffi::OsStr>,
    alias: Option<&std::ffi::OsStr>,
) -> Result<Option<PathBuf>, String> {
    match (trimmed_env_path(primary), trimmed_env_path(alias)) {
        (Some(a), Some(b)) => {
            let same = a == b
                || std::fs::canonicalize(a)
                    .ok()
                    .zip(std::fs::canonicalize(b).ok())
                    .is_some_and(|(ca, cb)| ca == cb);
            if same {
                Ok(Some(PathBuf::from(a)))
            } else {
                Err(format!(
                    "AFDESK_SERVER_BIN ({}) and AF_DESK_SERVER_BIN ({}) mismatch",
                    Path::new(a).display(),
                    Path::new(b).display()
                ))
            }
        }
        (Some(a), None) => Ok(Some(PathBuf::from(a))),
        (None, Some(b)) => Ok(Some(PathBuf::from(b))),
        (None, None) => Ok(None),
    }
}

pub fn resolve_server_bin_from_env() -> Result<Option<PathBuf>, String> {
    resolve_server_bin_env_values(
        std::env::var_os("AFDESK_SERVER_BIN").as_deref(),
        std::env::var_os("AF_DESK_SERVER_BIN").as_deref(),
    )
}

pub fn resolve_default_paths(
    server_ov: Option<&Path>,
    mig_ov: Option<&Path>,
) -> Result<RunnerPaths, String> {
    let runner_bin = std::env::current_exe().map_err(s)?;
    let name = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
    let explicit = match server_ov {
        Some(p) => Some(p.to_path_buf()),
        None => resolve_server_bin_from_env()?,
    };
    let root = find_repo_root();
    let server_bin = if let Some(p) = explicit {
        p.is_file().then_some(p).ok_or("missing server binary")?
    } else {
        let sib = runner_bin.parent().map(|d| d.join(&name));
        let tgt = std::env::var("CARGO_TARGET_DIR")
            .ok()
            .map(|d| PathBuf::from(d).join("debug").join(&name));
        let rep = root
            .as_ref()
            .map(|r| r.join("server-rs/target/debug").join(&name));
        [sib, tgt, rep]
            .into_iter()
            .flatten()
            .find(|p| p.is_file())
            .ok_or("af-desk-server not found")?
    };
    let mig = mig_ov
        .map(Path::to_path_buf)
        .or_else(|| root.map(|r| r.join("server-rs/crates/af-desk-db/migrations")));
    let migrations_dir = mig
        .filter(|p| p.is_dir())
        .ok_or("migrations dir not found")?;
    Ok(RunnerPaths {
        server_bin,
        runner_bin,
        migrations_dir,
        fixtures_dir: None,
        ui_cache_dir: None,
    })
}

fn valid_recipients(expected: &[String]) -> bool {
    let mut unique = std::collections::HashSet::new();
    !expected.is_empty()
        && expected
            .iter()
            .all(|id| !id.is_empty() && id.trim() == id && unique.insert(id))
}

fn all_replies_match(payload: &Value, chain: &str, origin: &str, expected: &[String]) -> bool {
    let progress = &payload["replyProgress"];
    let mut pending: std::collections::HashSet<_> = expected.iter().map(|s| s.as_str()).collect();
    valid_recipients(expected)
        && payload["chainId"] == chain
        && progress["chainId"] == chain
        && progress["complete"] == true
        && progress["pairs"].as_array().is_some_and(|pairs| {
            let mut ids = std::collections::HashSet::new();
            pairs
                .iter()
                .filter(|pair| pair["originMessageId"] == origin)
                .all(|pair| {
                    pair["executed"] == true
                        && pair["recipientId"]
                            .as_str()
                            .is_some_and(|id| pending.remove(id))
                        && pair["replyMessageId"]
                            .as_str()
                            .is_some_and(|id| !id.is_empty() && ids.insert(id))
                })
                && pending.is_empty()
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn room_replies_require_the_sent_chain_and_each_unique_answer() {
        let mut value = serde_json::json!({"chainId":"c","replyProgress":{"chainId":"c","complete":true,"pairs":[
            {"originMessageId":"q2","recipientId":"bot1","executed":true,"replyMessageId":"a"},
            {"originMessageId":"q2","recipientId":"bot2","executed":true,"replyMessageId":"b"}
        ]}});
        let expected = ["bot1".to_string(), "bot2".to_string()];
        assert!(!super::valid_recipients(&[]));
        assert!(!super::valid_recipients(&[" ".into()]));
        assert!(!super::valid_recipients(&["bot1".into(), "bot1".into()]));
        let mut prior = value.clone();
        prior["replyProgress"]["pairs"].as_array_mut().unwrap().push(serde_json::json!({"originMessageId":"q1","recipientId":"bot1","executed":true,"replyMessageId":"earlier"}));
        assert!(super::all_replies_match(&prior, "c", "q2", &expected));
        assert!(super::all_replies_match(&value, "c", "q2", &expected));
        let mut missing = value.clone();
        missing["replyProgress"]["pairs"]
            .as_array_mut()
            .unwrap()
            .pop();
        assert!(!super::all_replies_match(&missing, "c", "q2", &expected));
        assert!(!super::all_replies_match(&value, "other", "q2", &expected));
        assert!(!super::all_replies_match(&value, "c", "other", &expected));
        for (target, mutation) in [
            ("/replyProgress/complete", serde_json::json!(false)),
            (
                "/replyProgress/pairs/1/recipientId",
                serde_json::json!("bot1"),
            ),
            (
                "/replyProgress/pairs/1/originMessageId",
                serde_json::json!("q1"),
            ),
            ("/replyProgress/chainId", serde_json::json!("other")),
            (
                "/replyProgress/pairs/0/replyMessageId",
                serde_json::json!(null),
            ),
            (
                "/replyProgress/pairs/1/replyMessageId",
                serde_json::json!("a"),
            ),
            ("/replyProgress", serde_json::json!(null)),
        ] {
            let field = value.pointer_mut(target).unwrap();
            let previous = std::mem::replace(field, mutation);
            assert!(!super::all_replies_match(&value, "c", "q2", &expected));
            *value.pointer_mut(target).unwrap() = previous;
        }
    }

    use std::net::Ipv6Addr;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[tokio::test]
    async fn start_rejects_invalid_label_and_unknown_stubbed_provider() {
        for bad in ["", "../escape", "a/b", "bad label", "a.b"] {
            assert!(validate_label(bad).is_err(), "label should fail: {bad}");
            let cfg = SandboxLaunchConfig::minimal(bad, &RunnerPaths::default(), BTreeMap::new());
            assert!(OutOfProcessSandbox::start(cfg).await.is_err());
        }
        assert!(validate_label("ok_label-01").is_ok());

        let bad_providers = BTreeMap::from([("../evil".into(), FakeProviderSpec::default())]);
        assert!(validate_stubbed_providers(&bad_providers).is_err());
        let cfg =
            SandboxLaunchConfig::minimal("valid-label", &RunnerPaths::default(), bad_providers);
        assert!(OutOfProcessSandbox::start(cfg).await.is_err());
    }

    #[tokio::test]
    async fn loopback_http_connects_to_ipv6_loopback_without_bracket_error() {
        let listener = TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, 0)))
            .await
            .expect("bind [::1]");
        let port = listener.local_addr().expect("addr").port();
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 512];
            let _ = sock.read(&mut buf).await;
            let body = r#"{"ok":true}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            sock.write_all(resp.as_bytes()).await.expect("write");
        });
        let url = format!("http://[::1]:{port}/api/health");
        let (st, val) = loopback_http(Method::GET, &url, None, None)
            .await
            .expect("ipv6 loopback http");
        srv.await.expect("join");
        assert_eq!(st, StatusCode::OK);
        assert_eq!(val["ok"], true);
    }

    #[test]
    fn sandbox_git_and_server_env_strip_host_git_config_and_secrets() {
        let root = std::env::temp_dir().join(format!("af-sb-env-test-{}", std::process::id()));
        let _guard = TempRootGuard(root.clone());
        let repo = root.join("repos/main");
        for d in ["home", "bin", "repos/main"] {
            fs::create_dir_all(root.join(d)).expect("dirs");
        }
        let env = build_sanitized_server_env(
            [
                ("GIT_CONFIG_GLOBAL".into(), "/host/evil.gitconfig".into()),
                ("AWS_SECRET_ACCESS_KEY".into(), "secret".into()),
                ("HOME".into(), "/host/home".into()),
            ],
            &[],
            &root,
        );
        assert_eq!(
            env.get("GIT_CONFIG_NOSYSTEM").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            env.get("GIT_TERMINAL_PROMPT").map(String::as_str),
            Some("0")
        );
        assert_eq!(
            env.get("GIT_CONFIG_GLOBAL").map(String::as_str),
            Some("/dev/null")
        );
        assert!(!env.contains_key("AWS_SECRET_ACCESS_KEY"));
        let gb = find_host_git().expect("host git");
        init_git_repo(&gb, &root, &repo).expect("init_git_repo");
        write_workspace_file_confined(&root, &repo, "a.txt", "hello\n").expect("write");
        run_sandbox_git(&gb, &root, &repo, &["add", "-A"]).expect("add");
        run_sandbox_git(&gb, &root, &repo, &["commit", "-q", "-m", "second"]).expect("commit");
        let origin_list =
            run_sandbox_git(&gb, &root, &repo, &["config", "--list", "--show-origin"])
                .expect("config");
        assert!(
            origin_list
                .lines()
                .all(|l| l.starts_with("file:.git/config\t") || l.starts_with("command line:"))
        );
    }

    #[test]
    fn sha256_and_stage_skill_fixtures_match_expected_digest_and_layout() {
        assert_eq!(
            sha256_lower_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_lower_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let root = std::env::temp_dir().join(format!("af-skill-stage-test-{}", std::process::id()));
        let _guard = TempRootGuard(root.clone());
        let specs = [StageSkillFixture {
            id: "blog-draft".into(),
            source: "synthetic-draft-writer-skill".into(),
            bot_id: Some("u6-bot".into()),
        }];
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(3)
            .expect("repo root")
            .join("tests/journeys/fixtures");
        let staged = stage_skill_fixtures(Some(&fixtures), &root, &specs).expect("stage");
        let info = staged.get("blog-draft").expect("blog-draft");
        assert_eq!(info.tree_sha256.len(), 64);
        assert!(
            info.script_binding_sha256
                .as_ref()
                .is_some_and(|s| s.len() == 64)
        );
        assert!(info.dir.join("SKILL.md").is_file());
        assert!(info.dir.join("scripts/format-draft.sh").is_file());

        assert!(stage_skill_fixtures(None, &root, &specs).is_err());
        assert!(stage_skill_fixtures(Some(&root.join("missing-fixtures")), &root, &specs).is_err());
        assert!(
            stage_skill_fixtures(None, &root, &[])
                .expect("empty")
                .is_empty()
        );
    }

    #[test]
    fn resolve_fixtures_and_schema_anchor_strictly_without_parent_bleed() {
        let base = std::env::temp_dir().join(format!("af-anchor-test-{}", std::process::id()));
        let _guard = TempRootGuard(base.clone());
        let with_fix = base.join("with-fix/tests/journeys");
        let no_fix = base.join("no-fix/tests/journeys");
        let bare = base.join("no-fix/bare-dir");
        fs::create_dir_all(with_fix.join("fixtures/research-pages")).expect("wf");
        fs::create_dir_all(with_fix.join("usecase")).expect("wu");
        fs::create_dir_all(with_fix.join("schema")).expect("ws");
        fs::write(with_fix.join("schema/journey.v1.schema.json"), "{}").expect("sc");
        fs::write(with_fix.join("usecase/u04.journey.json"), "{}").expect("u4");

        fs::create_dir_all(base.join("no-fix/fixtures")).expect("parent fix");
        fs::create_dir_all(no_fix.join("usecase")).expect("nu");
        fs::write(no_fix.join("usecase/u04.journey.json"), "{}").expect("nu4");
        fs::create_dir_all(&bare).expect("bare");
        fs::write(bare.join("u01.journey.json"), "{}").expect("bu1");

        assert_eq!(
            resolve_fixtures_dir_for_journey_path(&with_fix),
            with_fix.join("fixtures")
        );
        assert_eq!(
            resolve_fixtures_dir_for_journey_path(&with_fix.join("usecase")),
            with_fix.join("fixtures")
        );
        assert_eq!(
            resolve_fixtures_dir_for_journey_path(&with_fix.join("usecase/u04.journey.json")),
            with_fix.join("fixtures")
        );
        assert_eq!(
            resolve_schema_path_for_journey_path(&with_fix.join("usecase")),
            Some(with_fix.join("schema/journey.v1.schema.json"))
        );

        let no_fix_resolved = resolve_fixtures_dir_for_journey_path(&no_fix);
        assert_eq!(no_fix_resolved, no_fix.join("fixtures"));
        assert!(!no_fix_resolved.exists());

        let no_fix_sub = resolve_fixtures_dir_for_journey_path(&no_fix.join("usecase"));
        assert_eq!(no_fix_sub, no_fix.join("fixtures"));
        assert!(!no_fix_sub.exists());

        let bare_resolved = resolve_fixtures_dir_for_journey_path(&bare);
        assert_eq!(bare_resolved, bare.join("fixtures"));
        assert!(!bare_resolved.exists());
        assert_eq!(resolve_schema_path_for_journey_path(&bare), None);
    }

    #[test]
    fn stage_skill_fixtures_rejects_escape_symlink_root_and_duplicate_id() {
        let base = std::env::temp_dir().join(format!("af-skill-confine-{}", std::process::id()));
        let _guard = TempRootGuard(base.clone());
        let fixtures = base.join("fixtures");
        let outside = base.join("outside-skill");
        let root = base.join("sb");
        fs::create_dir_all(fixtures.join("good-skill")).expect("good");
        fs::write(fixtures.join("good-skill/SKILL.md"), "# Good\n").expect("md");
        fs::create_dir_all(&outside).expect("out");
        fs::write(outside.join("SKILL.md"), "# Out\n").expect("out md");
        symlink(&outside, fixtures.join("sym-skill")).expect("sym");

        for bad_src in ["../outside-skill", "/etc", "sym-skill", "a\\b"] {
            let specs = [StageSkillFixture {
                id: "sk-1".into(),
                source: bad_src.into(),
                bot_id: None,
            }];
            assert!(
                stage_skill_fixtures_from(&fixtures, &root, &specs).is_err(),
                "{bad_src}"
            );
        }
        let dup_specs = [
            StageSkillFixture {
                id: "dup".into(),
                source: "good-skill".into(),
                bot_id: None,
            },
            StageSkillFixture {
                id: "dup".into(),
                source: "good-skill".into(),
                bot_id: None,
            },
        ];
        assert!(stage_skill_fixtures_from(&fixtures, &root, &dup_specs).is_err());
        let bad_bot = [StageSkillFixture {
            id: "sk-ok".into(),
            source: "good-skill".into(),
            bot_id: Some("../evil".into()),
        }];
        assert!(stage_skill_fixtures_from(&fixtures, &root, &bad_bot).is_err());
    }

    #[test]
    fn sanitized_server_env_filtering_precedence_and_canonical_json_parity() {
        let prefix_bytes_from_str: Vec<&[u8]> = FORBIDDEN_ENV_PREFIXES
            .split_ascii_whitespace()
            .map(str::as_bytes)
            .collect();
        assert_eq!(
            prefix_bytes_from_str.as_slice(),
            &FORBIDDEN_ENV_PREFIX_BYTES
        );

        assert!(!has_forbidden_env_prefix(""));
        assert!(!has_forbidden_env_prefix("A"));
        assert!(!has_forbidden_env_prefix("AGY"));
        assert!(!has_forbidden_env_prefix("äNTHROPIC_"));
        assert!(has_forbidden_env_prefix("ANTHROPIC_ä"));
        assert!(has_forbidden_env_prefix("ANTHROPIC_API_KEY"));
        assert!(has_forbidden_env_prefix("anthropic_secret"));
        assert!(has_forbidden_env_prefix("openAi_key"));
        assert!(has_forbidden_env_prefix("gemini_token"));
        assert!(has_forbidden_env_prefix("google_project"));
        assert!(has_forbidden_env_prefix("claude_home"));
        assert!(has_forbidden_env_prefix("codex_token"));
        assert!(has_forbidden_env_prefix("agy_secret"));
        assert!(has_forbidden_env_prefix("cursor_api_key"));
        assert!(!has_forbidden_env_prefix("ANTHROPIC"));
        assert!(!has_forbidden_env_prefix("TMPDIR"));
        assert!(!has_forbidden_env_prefix("AWS_SECRET_ACCESS_KEY"));

        let parent_pairs: [(&str, &str); 14] = [
            ("TMPDIR", "/tmp/bench"),
            ("LANG", "en_US.UTF-8"),
            ("LC_ALL", "C.UTF-8"),
            ("ANTHROPIC_API_KEY", "sk-ant-bench"),
            ("OPENAI_API_KEY", "sk-openai-bench"),
            ("GEMINI_API_KEY", "gem-bench"),
            ("GOOGLE_API_KEY", "goo-bench"),
            ("CLAUDE_CODE_TOKEN", "tok-claude"),
            ("CODEX_API_KEY", "cdx-bench"),
            ("AGY_SECRET", "agy-bench"),
            ("anthropic_secret", "low-bench"),
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/Users/bench"),
            ("AWS_SECRET_ACCESS_KEY", "aws-bench"),
        ];
        let extra_pairs: [(&str, &str); 3] = [
            ("LC_ALL", "C"),
            ("OPENAI_BASE_URL", "http://example.invalid"),
            ("HOME", "/host/extra-home"),
        ];
        let parent_env: Vec<(String, String)> = parent_pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let extra_env: Vec<(String, String)> = extra_pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();

        let root = Path::new("/tmp/af-bench-sandbox");
        let map = build_sanitized_server_env(parent_env, &extra_env, root);
        let map_slices = build_sanitized_server_env_slices(&parent_pairs, &extra_pairs, root);
        assert_eq!(map, map_slices);

        assert_eq!(map.get("TMPDIR").map(String::as_str), Some("/tmp/bench"));
        assert_eq!(map.get("LANG").map(String::as_str), Some("en_US.UTF-8"));
        assert_eq!(map.get("LC_ALL").map(String::as_str), Some("C"));
        assert_eq!(
            map.get("HOME").map(String::as_str),
            Some("/tmp/af-bench-sandbox/home")
        );
        assert_eq!(
            map.get("PATH").map(String::as_str),
            Some("/tmp/af-bench-sandbox/bin")
        );
        assert!(!map.contains_key("AWS_SECRET_ACCESS_KEY"));
        assert!(!map.contains_key("OPENAI_BASE_URL"));
        assert!(!map.contains_key("anthropic_secret"));

        let canonical = serde_json::to_string(&map).expect("canonical json");
        let expected = concat!(
            r#"{"AFDESK_DATA_DIR":"/tmp/af-bench-sandbox/data","#,
            r#""AFDESK_DISABLE_LIVE_MODEL_DISCOVERY":"1","#,
            r#""AFDESK_DISABLE_ROUTINE_SCHEDULER":"1","#,
            r#""AFDESK_DISABLE_STORAGE_MAINTENANCE":"1","#,
            r#""AFDESK_ISOLATED_BIN_DIR":"/tmp/af-bench-sandbox/bin","#,
            r#""AFDESK_TEST":"1","#,
            r#""ALL_PROXY":"http://127.0.0.1:1","#,
            r#""GIT_CONFIG_GLOBAL":"/dev/null","#,
            r#""GIT_CONFIG_NOSYSTEM":"1","#,
            r#""GIT_CONFIG_SYSTEM":"/dev/null","#,
            r#""GIT_TERMINAL_PROMPT":"0","#,
            r#""HOME":"/tmp/af-bench-sandbox/home","#,
            r#""HTTPS_PROXY":"http://127.0.0.1:1","#,
            r#""HTTP_PROXY":"http://127.0.0.1:1","#,
            r#""LANG":"en_US.UTF-8","#,
            r#""LC_ALL":"C","#,
            r#""NO_PROXY":"127.0.0.1,localhost,::1","#,
            r#""PATH":"/tmp/af-bench-sandbox/bin","#,
            r#""TMPDIR":"/tmp/bench","#,
            r#""XDG_CACHE_HOME":"/tmp/af-bench-sandbox/home/.cache","#,
            r#""XDG_CONFIG_HOME":"/tmp/af-bench-sandbox/home/.config","#,
            r#""XDG_DATA_HOME":"/tmp/af-bench-sandbox/home/.local/share","#,
            r#""all_proxy":"http://127.0.0.1:1","#,
            r#""http_proxy":"http://127.0.0.1:1","#,
            r#""https_proxy":"http://127.0.0.1:1","#,
            r#""no_proxy":"127.0.0.1,localhost,::1"}"#,
        );
        assert_eq!(canonical, expected);
        assert_eq!(
            serde_json::to_string(&map_slices).expect("slices json"),
            expected
        );

        let dup_parent_pairs: [(&str, &str); 3] = [
            ("TMPDIR", "/tmp/first"),
            ("TMPDIR", "/tmp/second"),
            ("HOME", "/host/ignored"),
        ];
        let extra_only_pairs: [(&str, &str); 2] = [("LC_ALL", "ja_JP.UTF-8"), ("LANG", "C.UTF-8")];
        let dup_parent_owned: Vec<(String, String)> = dup_parent_pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let extra_only_owned: Vec<(String, String)> = extra_only_pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let extra_only_owned_res =
            build_sanitized_server_env(dup_parent_owned, &extra_only_owned, root);
        let extra_only_slices_res =
            build_sanitized_server_env_slices(&dup_parent_pairs, &extra_only_pairs, root);
        assert_eq!(extra_only_owned_res, extra_only_slices_res);
        assert_eq!(
            extra_only_owned_res.get("TMPDIR").map(String::as_str),
            Some("/tmp/second")
        );
        assert_eq!(
            extra_only_owned_res.get("LC_ALL").map(String::as_str),
            Some("ja_JP.UTF-8")
        );
        assert_eq!(
            extra_only_owned_res.get("LANG").map(String::as_str),
            Some("C.UTF-8")
        );
        assert_eq!(
            extra_only_owned_res.get("HOME").map(String::as_str),
            Some("/tmp/af-bench-sandbox/home")
        );
    }

    #[test]
    fn sanitized_env_and_child_allowlist_always_scrub_afdesk_vault_key() {
        let vault_key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let signing_key = "c50-test-signing-key-never-in-child-env";
        assert!(!is_allowed_child_env_key("AFDESK_VAULT_KEY"));
        assert!(!is_allowed_child_env_key("afdesk_vault_key"));
        assert!(is_forbidden_exact_env_key("AF_JOURNEY_SIGNING_KEY"));
        assert!(!is_allowed_child_env_key("AF_JOURNEY_SIGNING_KEY"));
        assert!(!is_allowed_child_env_key("af_journey_signing_key"));
        let parent_env = vec![
            ("AFDESK_VAULT_KEY".to_owned(), vault_key.to_owned()),
            ("afdesk_vault_key".to_owned(), vault_key.to_owned()),
            ("AF_JOURNEY_SIGNING_KEY".to_owned(), signing_key.to_owned()),
            ("af_journey_signing_key".to_owned(), signing_key.to_owned()),
            ("TMPDIR".to_owned(), "/tmp/sbox".to_owned()),
        ];
        let extra = vec![
            ("AFDESK_VAULT_KEY".to_owned(), vault_key.to_owned()),
            ("AF_JOURNEY_SIGNING_KEY".to_owned(), signing_key.to_owned()),
        ];
        let map = build_sanitized_server_env(parent_env, &extra, Path::new("/tmp/sbox-root"));
        assert!(!map.contains_key("AFDESK_VAULT_KEY"));
        assert!(!map.contains_key("afdesk_vault_key"));
        assert!(!map.contains_key("AF_JOURNEY_SIGNING_KEY"));
        assert!(!map.contains_key("af_journey_signing_key"));
        assert_eq!(map.get("TMPDIR").map(String::as_str), Some("/tmp/sbox"));
    }

    #[tokio::test]
    async fn wait_for_session_terminal_classified_maps_non_200_and_transport_errors_to_harness() {
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = tokio::io::AsyncReadExt::read(&mut sock, &mut buf).await;
                let resp = "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: 17\r\nConnection: close\r\n\r\n{\"error\":\"crash\"}";
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let root = std::env::temp_dir().join(format!("af-sb-poll-err-{}", std::process::id()));
        fs::create_dir_all(&root).expect("mkdir");
        let mut sb = OutOfProcessSandbox {
            root: root.clone(),
            base_url: format!("http://127.0.0.1:{port}"),
            port,
            repos: BTreeMap::new(),
            staged_skills: BTreeMap::new(),
            cfg: SandboxLaunchConfig::default(),
            seq: 0,
            child: None,
            _root_guard: TempRootGuard(root),
        };
        let err_500 = sb
            .wait_for_session_terminal_classified("s1")
            .await
            .expect_err("500 must fail");
        assert!(
            matches!(err_500, CheckError::Harness(ref m) if m.contains("500")),
            "{err_500:?}"
        );
        let _ = srv.await;

        sb.base_url = "http://127.0.0.1:1".into();
        let err_conn = sb
            .wait_for_session_terminal_classified("s1")
            .await
            .expect_err("closed port must fail");
        assert!(matches!(err_conn, CheckError::Harness(_)), "{err_conn:?}");
    }

    #[test]
    fn expands_af_board_placeholders_longest_first() {
        let root = Path::new("/tmp/sb-root");
        let mut repos = BTreeMap::new();
        repos.insert("main".into(), PathBuf::from("/tmp/sb-root/repos/main"));
        repos.insert(
            "main_ext".into(),
            PathBuf::from("/tmp/sb-root/repos/main_ext"),
        );
        let raw = json!({
            "state_root": "$SANDBOX_ROOT/af-state",
            "projects": [
                { "path": "$REPO_MAIN", "worktree": "$SANDBOX_ROOT/af-wt" },
                { "path": "$REPO_MAIN_EXT" }
            ]
        });
        let expanded = expand_af_board_placeholders(&raw, root, &repos);
        assert_eq!(expanded["state_root"], "/tmp/sb-root/af-state");
        assert_eq!(expanded["projects"][0]["path"], "/tmp/sb-root/repos/main");
        assert_eq!(expanded["projects"][0]["worktree"], "/tmp/sb-root/af-wt");
        assert_eq!(
            expanded["projects"][1]["path"],
            "/tmp/sb-root/repos/main_ext"
        );
    }

    #[test]
    fn resolve_server_bin_handles_match_symlink_mismatch_and_whitespace() {
        use std::ffi::OsStr;

        assert_eq!(resolve_server_bin_env_values(None, None).unwrap(), None);
        assert_eq!(
            resolve_server_bin_env_values(Some(OsStr::new("  ")), Some(OsStr::new("\t\n")))
                .unwrap(),
            None
        );
        assert_eq!(
            resolve_server_bin_env_values(Some(OsStr::new(" /a/srv ")), None).unwrap(),
            Some(PathBuf::from("/a/srv"))
        );
        assert_eq!(
            resolve_server_bin_env_values(None, Some(OsStr::new(" /b/srv\n"))).unwrap(),
            Some(PathBuf::from("/b/srv"))
        );
        assert_eq!(
            resolve_server_bin_env_values(
                Some(OsStr::new(" /same/srv ")),
                Some(OsStr::new("/same/srv"))
            )
            .unwrap(),
            Some(PathBuf::from("/same/srv"))
        );
        let err =
            resolve_server_bin_env_values(Some(OsStr::new("/a/srv")), Some(OsStr::new("/b/srv")))
                .expect_err("mismatch must fail");
        assert!(err.contains("AFDESK_SERVER_BIN"), "{err}");
        assert!(err.contains("AF_DESK_SERVER_BIN"), "{err}");

        #[cfg(unix)]
        {
            let dir =
                std::env::temp_dir().join(format!("af-jr-server-bin-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("mkdir");
            let real = dir.join("af-desk-server");
            let link = dir.join("af-desk-server-link");
            fs::write(&real, "#!/bin/sh\nexit 0\n").expect("write");
            std::os::unix::fs::symlink(&real, &link).expect("symlink");
            let resolved =
                resolve_server_bin_env_values(Some(real.as_os_str()), Some(link.as_os_str()))
                    .expect("symlink match");
            assert_eq!(resolved, Some(real));
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[cfg(unix)]
    #[test]
    fn sandbox_wrapper_script_follows_symlinks_under_minimal_path() {
        let base = std::env::temp_dir().join(format!(
            "af-jr-wrapper-sym-{}-{}",
            std::process::id(),
            SANDBOX_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _guard = TempRootGuard(base.clone());
        let sb = base.join("sb");
        let bin = sb.join("bin");
        let other = base.join("other");
        let other2 = base.join("other2");
        let cwd = base.join("cwd");
        for d in [&bin, &other, &other2, &cwd] {
            fs::create_dir_all(d).expect("mkdir");
        }
        let runner_bin = base.join("fake-runner.sh");
        write_mode(
            &runner_bin,
            b"#!/bin/sh\nprintf '%s\\n' \"$@\"\n",
            Some(0o555),
        )
        .expect("write runner");
        let wrapper = bin.join("claude");
        let body = sandbox_wrapper_script(&runner_bin, "fake-cli", true);
        write_mode(&wrapper, body.as_bytes(), Some(0o555)).expect("write wrapper");
        let alias = other.join("my-alias");
        symlink(&wrapper, &alias).expect("symlink alias");
        let chained = other2.join("chain-alias");
        symlink(Path::new("../other/my-alias"), &chained).expect("symlink chain");
        let expected_state = format!(
            "{}/fake",
            fs::canonicalize(&sb).expect("canonical sb").display()
        );
        for target in [&wrapper, &alias, &chained] {
            let out = std::process::Command::new(target)
                .args(["arg with space", "two"])
                .current_dir(&cwd)
                .env("PATH", &bin)
                .output()
                .expect("run wrapper");
            assert!(
                out.status.success(),
                "wrapper {} failed: {}",
                target.display(),
                String::from_utf8_lossy(&out.stderr)
            );
            let lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_string)
                .collect();
            let got_state = fs::canonicalize(lines[4].strip_suffix("/fake").expect("fake suffix"))
                .map(|p| format!("{}/fake", p.display()))
                .expect("canonical state");
            assert_eq!(lines[0], "fake-cli");
            assert_eq!(lines[1], "--provider");
            assert_eq!(lines[2], "claude");
            assert_eq!(lines[3], "--state-dir");
            assert_eq!(got_state, expected_state);
            assert_eq!(&lines[5..], &["--", "arg with space", "two"]);
        }
    }
}
