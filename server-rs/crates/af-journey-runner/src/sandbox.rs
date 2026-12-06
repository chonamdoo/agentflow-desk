use std::collections::BTreeMap;
use std::fmt::Display;
use std::fs::{self, File};
use std::net::SocketAddr;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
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
    read_invocations_jsonl, write_workspace_file_confined,
};
use crate::schema::GitRepoFixture;

pub const SANDBOX_TOKEN: &str = "journey-l1-sandbox-token-0123456789abcdef";
pub const CLOSED_LOOPBACK_PROXY_URL: &str = "http://127.0.0.1:1";
pub const FORBIDDEN_ENV_PREFIXES: &str = "ANTHROPIC_ OPENAI_ GEMINI_ GOOGLE_ CLAUDE_ CODEX_ AGY_";
pub const ALLOWED_PASSTHROUGH_ENV_KEYS: [&str; 3] = ["TMPDIR", "LANG", "LC_ALL"];
pub const POSIX_UTILITY_ALLOWLIST: &str =
    "sh cat sed sleep env mkdir rmdir rm dirname basename kill df";
pub const PROFILE_ENV_KEYS: [&str; 3] = ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "AGY_HOME"];
const ALLOWED_CHILD_ENV: &str = "PATH HOME AFDESK_DATA_DIR AFDESK_INVOCATION_ID AFDESK_PARENT_INVOCATION_ID AFDESK_WORK_ITEMS_TOKEN AFDESK_READONLY_BRIEF_TOKEN AGY_CLI_DISABLE_AUTO_UPDATE AGY_CLI_FORCE_FILE_TOKEN_STORAGE XDG_CONFIG_HOME XDG_CACHE_HOME XDG_DATA_HOME NO_PROXY no_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy PWD SHLVL _";
const FIXED_SERVER_ENV: &str = "AFDESK_TEST=1 AFDESK_DISABLE_LIVE_MODEL_DISCOVERY=1 AFDESK_DISABLE_ROUTINE_SCHEDULER=1 AFDESK_DISABLE_STORAGE_MAINTENANCE=1 NO_PROXY=127.0.0.1,localhost,::1 no_proxy=127.0.0.1,localhost,::1 GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0";
const PROXY_KEYS: &str = "HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy";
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
}

#[derive(Debug, Clone, Default)]
pub struct SandboxLaunchConfig {
    pub label: String,
    pub paths: RunnerPaths,
    pub stubbed_providers: BTreeMap<String, FakeProviderSpec>,
    pub fake_script: Vec<FakeScriptRule>,
    pub fake_af: bool,
    pub fake_gh: bool,
    pub fake_gh_issues: Vec<Value>,
    pub fake_gh_prs: Vec<Value>,
    pub seed_profile_dirs: Vec<String>,
    pub host_mode: Option<String>,
    pub git_repos: Vec<GitRepoFixture>,
    pub extra_parent_env: Vec<(String, String)>,
    pub audit_child_env: bool,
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
    let u = key.to_ascii_uppercase();
    FORBIDDEN_ENV_PREFIXES
        .split_ascii_whitespace()
        .any(|p| u.starts_with(p))
}

pub fn is_allowed_child_env_key(key: &str) -> bool {
    ALLOWED_PASSTHROUGH_ENV_KEYS.contains(&key)
        || PROFILE_ENV_KEYS.contains(&key)
        || ALLOWED_CHILD_ENV.split_ascii_whitespace().any(|k| k == key)
}

pub fn build_sanitized_server_env(
    parent_env: impl IntoIterator<Item = (String, String)>,
    extra: &[(String, String)],
    root: &Path,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (k, v) in parent_env.into_iter().chain(extra.iter().cloned()) {
        if ALLOWED_PASSTHROUGH_ENV_KEYS.contains(&k.as_str()) && !has_forbidden_env_prefix(&k) {
            env.insert(k, v);
        }
    }
    let r = root.display();
    for (k, v) in [
        ("PATH", format!("{r}/bin")),
        ("HOME", format!("{r}/home")),
        ("AFDESK_DATA_DIR", format!("{r}/data")),
        ("AFDESK_ISOLATED_BIN_DIR", format!("{r}/bin")),
        ("XDG_CONFIG_HOME", format!("{r}/home/.config")),
        ("XDG_CACHE_HOME", format!("{r}/home/.cache")),
        ("XDG_DATA_HOME", format!("{r}/home/.local/share")),
    ] {
        env.insert(k.into(), v);
    }
    for pair in FIXED_SERVER_ENV.split_ascii_whitespace() {
        if let Some((k, v)) = pair.split_once('=') {
            env.insert(k.into(), v.into());
        }
    }
    for k in PROXY_KEYS.split_ascii_whitespace() {
        env.insert(k.into(), CLOSED_LOOPBACK_PROXY_URL.into());
    }
    env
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

fn init_git_repo(git_bin: &Path, root: &Path, repo_dir: &Path) -> Result<(), String> {
    let run_git = |args: &[&str]| run_sandbox_git(git_bin, root, repo_dir, args);
    run_git(&["init", "-q"])?;
    run_git(&["symbolic-ref", "HEAD", "refs/heads/main"])?;
    run_git(&["config", "user.name", "Journey Test"])?;
    run_git(&["config", "user.email", "journey@example.com"])?;
    run_git(&["add", "-A"])?;
    run_git(&["commit", "--allow-empty", "-q", "-m", "init"])?;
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
    let env = build_sanitized_server_env(std::env::vars(), &cfg.extra_parent_env, root);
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
        let (rq, sq) = (
            sh_quote(&cfg.paths.runner_bin.display().to_string()),
            sh_quote(&fake.display().to_string()),
        );
        for p in cfg.stubbed_providers.keys() {
            let sh = format!(
                "#!/bin/sh\nexec {rq} fake-cli --provider {} --state-dir {sq} -- \"$@\"\n",
                sh_quote(p)
            );
            write_mode(&bin.join(p), sh.as_bytes(), Some(0o755))?;
        }
        if cfg.fake_af {
            for sub in ["af-state", "af-wt"] {
                fs::create_dir_all(root.join(sub)).map_err(s)?;
            }
            let af_bin = bin.join("af");
            let af_sh = format!("#!/bin/sh\nexec {rq} fake-af --state-dir {sq} -- \"$@\"\n");
            write_mode(&af_bin, af_sh.as_bytes(), Some(0o755))?;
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
            let gh_sh = format!("#!/bin/sh\nexec {rq} fake-gh --state-dir {sq} -- \"$@\"\n");
            write_mode(&gh_bin, gh_sh.as_bytes(), Some(0o755))?;
        }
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
            cfg,
            seq,
            child: Some(child),
            _root_guard: guard,
        })
    }

    pub async fn restart_server(&mut self, host_mode: Option<&str>) -> Result<(), String> {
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

    pub async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), String> {
        let url = format!("{}{path}", self.base_url);
        loopback_http(method, &url, Some(SANDBOX_TOKEN), body)
            .await
            .map_err(|e| format!("req {path}: {e:?}"))
    }

    pub async fn wait_for_session_terminal(&self, sid: &str) -> Result<Value, String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let path = format!("/api/sessions/{sid}/snapshot");
        loop {
            let (st, snap) = self.request(Method::GET, &path, None).await?;
            if st != StatusCode::OK {
                return Err(format!("snapshot {sid}: {st} {snap}"));
            }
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
                return Err(format!("timeout session {sid}"));
            }
            sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn wait_for_bot_terminal(
        &self,
        bot_id: &str,
        conv_id: &str,
        msg_id: &str,
    ) -> Result<Value, String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let path = format!("/api/bots/{bot_id}/messages?conversationId={conv_id}");
        loop {
            let (st, payload) = self.request(Method::GET, &path, None).await?;
            if st != StatusCode::OK {
                return Err(format!("bot messages {bot_id}: {st} {payload}"));
            }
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
                return Err(format!("timeout bot {bot_id} message {msg_id}"));
            }
            sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn wait_for_room_terminal(&self, room_id: &str) -> Result<Value, String> {
        let deadline = Instant::now() + Duration::from_secs(15);
        let path = format!("/api/bots/rooms/{room_id}");
        loop {
            let (st, room) = self.request(Method::GET, &path, None).await?;
            if st != StatusCode::OK {
                return Err(format!("room {room_id}: {st} {room}"));
            }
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
                return Err(format!("timeout room {room_id} state={st_s}"));
            }
            sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn wait_for_factory_tick(
        &self,
        project_id: &str,
        min_updated_at: &str,
    ) -> Result<Value, String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let path = format!("/api/projects/{project_id}/factory");
        loop {
            let (st, snap) = self.request(Method::GET, &path, None).await?;
            if st != StatusCode::OK {
                return Err(format!("factory {project_id}: {st} {snap}"));
            }
            let done = snap["loop"]["loop"]["lastPassAt"].is_string()
                && (min_updated_at.is_empty()
                    || snap["loop"]["updatedAt"]
                        .as_str()
                        .is_some_and(|u| u > min_updated_at));
            if done {
                return Ok(snap);
            }
            if Instant::now() >= deadline {
                return Err(format!("timeout factory tick {project_id}"));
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

pub fn find_repo_root() -> Option<PathBuf> {
    let mut cur = std::env::current_dir().ok()?;
    while !cur.join("server-rs/crates/af-desk-db/migrations").is_dir() {
        if !cur.pop() {
            return None;
        }
    }
    Some(cur)
}

pub fn resolve_default_paths(
    server_ov: Option<&Path>,
    mig_ov: Option<&Path>,
) -> Result<RunnerPaths, String> {
    let runner_bin = std::env::current_exe().map_err(s)?;
    let name = format!("af-desk-server{}", std::env::consts::EXE_SUFFIX);
    let env_b = std::env::var("AFDESK_SERVER_BIN").ok();
    let env_p = env_b.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let explicit = server_ov
        .map(Path::to_path_buf)
        .or_else(|| env_p.map(PathBuf::from));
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
    })
}

#[cfg(test)]
mod tests {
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
}
