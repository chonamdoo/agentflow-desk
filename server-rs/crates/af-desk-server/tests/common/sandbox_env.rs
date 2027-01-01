use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::features::af_cli::attach::AfAttachConfig;
use af_desk_server::mcp_contract::SECRET_REQUEST_TOKEN_ENV_VAR;
use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::drivers::TestProviderExecEnv;
use af_desk_server::server::{RunningServer, spawn_isolated_server_with_attach_config};
use af_desk_server::setup_status::SetupProbeEnv;
use af_desk_server::work_items::SESSION_WORK_ITEMS_TOKEN_ENV_VAR;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use url::{Host, Url};

use super::fake_provider::{FakeCliSpec, build_universal_fake_cli};

pub const SANDBOX_TOKEN: &str = "combo-e2e-sandbox-token-0123456789abcdef";
pub const CLOSED_LOOPBACK_PROXY_URL: &str = "http://127.0.0.1:1";
pub const FORBIDDEN_ENV_PREFIXES: [&str; 7] = [
    "ANTHROPIC_",
    "OPENAI_",
    "GEMINI_",
    "GOOGLE_",
    "CLAUDE_",
    "CODEX_",
    "AGY_",
];
const ALLOWED_PASSTHROUGH_ENV_KEYS: [&str; 3] = ["TMPDIR", "LANG", "LC_ALL"];
const POSIX_UTILITY_ALLOWLIST: [&str; 11] = [
    "sh", "cat", "sed", "sleep", "env", "mkdir", "rmdir", "rm", "dirname", "basename", "kill",
];
static SANDBOX_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxError {
    InvalidUrl(String),
    UnsupportedScheme(String),
    NonLoopbackHost(String),
}

pub fn has_forbidden_env_prefix(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    FORBIDDEN_ENV_PREFIXES.iter().any(|p| upper.starts_with(p))
}

pub fn is_allowed_child_env_key(key: &str) -> bool {
    ALLOWED_PASSTHROUGH_ENV_KEYS.contains(&key)
        || key == SESSION_WORK_ITEMS_TOKEN_ENV_VAR
        || key == SECRET_REQUEST_TOKEN_ENV_VAR
        || matches!(
            key,
            "PATH"
                | "HOME"
                | "AFDESK_DATA_DIR"
                | "AFDESK_INVOCATION_ID"
                | "AFDESK_PARENT_INVOCATION_ID"
                | "XDG_CONFIG_HOME"
                | "XDG_CACHE_HOME"
                | "XDG_DATA_HOME"
                | "NO_PROXY"
                | "no_proxy"
                | "HTTP_PROXY"
                | "HTTPS_PROXY"
                | "ALL_PROXY"
                | "http_proxy"
                | "https_proxy"
                | "all_proxy"
                | "PWD"
                | "SHLVL"
                | "_"
                | "GROK_CLAUDE_MCPS_ENABLED"
                | "GROK_CURSOR_MCPS_ENABLED"
        )
}

pub fn strip_forbidden_env_vars(env: &mut BTreeMap<String, String>) -> Vec<String> {
    env.retain(|key, _| !has_forbidden_env_prefix(key));
    FORBIDDEN_ENV_PREFIXES
        .iter()
        .map(|p| (*p).to_string())
        .collect()
}

pub fn build_sanitized_child_env(
    parent_env: impl IntoIterator<Item = (String, String)>,
    extra_test_env: &[(&str, &str)],
    bin_dir: &Path,
    home_dir: &Path,
    data_dir: &Path,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut env: BTreeMap<String, String> = parent_env
        .into_iter()
        .filter(|(k, _)| ALLOWED_PASSTHROUGH_ENV_KEYS.contains(&k.as_str()))
        .collect();
    for (k, v) in extra_test_env {
        env.insert((*k).to_string(), (*v).to_string());
    }
    let stripped_prefixes = strip_forbidden_env_vars(&mut env);
    let home = home_dir.display();
    for (k, v) in [
        ("PATH", bin_dir.display().to_string()),
        ("HOME", home.to_string()),
        ("AFDESK_DATA_DIR", data_dir.display().to_string()),
        ("XDG_CONFIG_HOME", format!("{home}/.config")),
        ("XDG_CACHE_HOME", format!("{home}/.cache")),
        ("XDG_DATA_HOME", format!("{home}/.local/share")),
        ("NO_PROXY", "127.0.0.1,localhost,::1".to_string()),
        ("no_proxy", "127.0.0.1,localhost,::1".to_string()),
    ] {
        env.insert(k.to_string(), v);
    }
    for k in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        env.insert(k.to_string(), CLOSED_LOOPBACK_PROXY_URL.to_string());
    }
    (env, stripped_prefixes)
}

pub fn validate_loopback_url(raw_url: &str) -> Result<Url, SandboxError> {
    let parsed = Url::parse(raw_url).map_err(|_| SandboxError::InvalidUrl(raw_url.to_string()))?;
    match parsed.scheme() {
        "http" | "ws" => {}
        other => return Err(SandboxError::UnsupportedScheme(other.to_string())),
    }
    let allowed = match parsed.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    };
    if !allowed {
        return Err(SandboxError::NonLoopbackHost(
            parsed.host_str().unwrap_or_default().to_string(),
        ));
    }
    Ok(parsed)
}

pub fn populate_posix_allowlist_bin(bin_dir: &Path) {
    fs::create_dir_all(bin_dir).expect("create isolated bin dir");
    for utility in POSIX_UTILITY_ALLOWLIST {
        let target = [Path::new("/bin"), Path::new("/usr/bin")]
            .into_iter()
            .map(|dir| dir.join(utility))
            .find(|path| path.is_file())
            .unwrap_or_else(|| panic!("POSIX utility '{utility}' not found"));
        let link_path = bin_dir.join(utility);
        if !link_path.exists() {
            symlink(&target, &link_path).expect("symlink posix utility");
        }
    }
}

struct TempRootGuard {
    root: PathBuf,
    data_dir: PathBuf,
}

impl Drop for TempRootGuard {
    fn drop(&mut self) {
        af_desk_server::features::af_cli::cli::set_test_af_exec_env(self.data_dir.clone(), None);
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub struct SandboxHarness {
    pub root: PathBuf,
    pub bin_dir: PathBuf,
    pub home_dir: PathBuf,
    pub data_dir: PathBuf,
    pub repo_dir: PathBuf,
    config: Config,
    exec_env: TestProviderExecEnv,
    attach: AfAttachConfig,
    server: Option<RunningServer>,
    _root_guard: TempRootGuard,
}

async fn launch(
    config: &Config,
    exec_env: &TestProviderExecEnv,
    attach: AfAttachConfig,
) -> RunningServer {
    let server = spawn_isolated_server_with_attach_config(
        config.clone(),
        exec_env.home_dir.clone(),
        exec_env.bin_dir.clone(),
        attach,
    )
    .await
    .expect("spawn sandbox server");
    assert!(server.local_addr.ip().is_loopback());
    server.set_test_setup_probe_env(
        Some(SetupProbeEnv::for_isolated_path(
            exec_env.bin_dir.clone(),
            exec_env.home_dir.clone(),
            Duration::from_millis(600),
        )),
        Some(Duration::from_secs(60)),
    );
    server.set_test_provider_exec_env(Some(exec_env.clone()));
    server
}

impl SandboxHarness {
    pub async fn start(label: &str) -> Self {
        Self::start_with_attach(label, AfAttachConfig::default()).await
    }

    pub async fn start_with_attach(label: &str, attach: AfAttachConfig) -> Self {
        Self::start_with_mode_and_env(label, HostMode::Normal, &[], attach).await
    }

    pub async fn start_with_attach_and_setup<F>(
        label: &str,
        attach: AfAttachConfig,
        setup: F,
    ) -> Self
    where
        F: FnOnce(&Path, &Path, &Path),
    {
        Self::start_with_mode_env_and_setup(label, HostMode::Normal, &[], attach, setup).await
    }

    pub async fn start_with_mode(label: &str, host_mode: HostMode) -> Self {
        Self::start_with_mode_and_env(label, host_mode, &[], AfAttachConfig::default()).await
    }

    pub async fn start_with_extra_parent_env(
        label: &str,
        extra_parent_env: &[(&str, &str)],
    ) -> Self {
        Self::start_with_mode_and_env(
            label,
            HostMode::Normal,
            extra_parent_env,
            AfAttachConfig::default(),
        )
        .await
    }

    async fn start_with_mode_and_env(
        label: &str,
        host_mode: HostMode,
        extra_parent_env: &[(&str, &str)],
        attach: AfAttachConfig,
    ) -> Self {
        Self::start_with_mode_env_and_setup(
            label,
            host_mode,
            extra_parent_env,
            attach,
            |_, _, _| {},
        )
        .await
    }

    async fn start_with_mode_env_and_setup<F>(
        label: &str,
        host_mode: HostMode,
        extra_parent_env: &[(&str, &str)],
        attach: AfAttachConfig,
        setup: F,
    ) -> Self
    where
        F: FnOnce(&Path, &Path, &Path),
    {
        let seq = SANDBOX_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-combo-e2e-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let (lock_home, data_dir, home_dir, bin_dir, repo_dir) = (
            root.join("lock"),
            root.join("data"),
            root.join("home"),
            root.join("bin"),
            root.join("repo"),
        );
        let root_guard = TempRootGuard {
            root: root.clone(),
            data_dir: data_dir.clone(),
        };
        for dir in [&lock_home, &data_dir, &home_dir, &repo_dir] {
            fs::create_dir_all(dir).expect("create sandbox subdir");
        }
        populate_posix_allowlist_bin(&bin_dir);

        let (child_env, stripped_env_prefixes) = build_sanitized_child_env(
            std::env::vars(),
            extra_parent_env,
            &bin_dir,
            &home_dir,
            &data_dir,
        );

        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: SANDBOX_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.2.0-combo-e2e".to_string(),
            instance_id: format!("combo-e2e-{seq}"),
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            host_mode,
            resume_cmd: None,
        };
        let exec_env = TestProviderExecEnv {
            bin_dir: bin_dir.clone(),
            home_dir: home_dir.clone(),
            child_env,
            stripped_env_prefixes,
        };
        setup(&root, &home_dir, &data_dir);
        let server = launch(&config, &exec_env, attach.clone()).await;
        Self {
            root: root.clone(),
            bin_dir,
            home_dir,
            data_dir,
            repo_dir,
            config,
            exec_env,
            attach,
            server: Some(server),
            _root_guard: root_guard,
        }
    }

    pub fn server(&self) -> &RunningServer {
        self.server.as_ref().expect("sandbox server active")
    }

    pub async fn restart_after_crash(&mut self) {
        if let Some(server) = self.server.take() {
            server.abort_for_test().await;
        }
        self.server = Some(launch(&self.config, &self.exec_env, self.attach.clone()).await);
    }

    pub async fn shutdown(mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown().await;
        }
    }

    pub fn install_fake_provider(
        &self,
        provider: SupportedProvider,
        spec: &FakeCliSpec<'_>,
    ) -> PathBuf {
        let bin_path = self.bin_dir.join(provider.descriptor().binary_name);
        build_universal_fake_cli(&bin_path, spec);
        bin_path
    }

    pub async fn request_url(
        &self,
        method: Method,
        raw_url: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), SandboxError> {
        let parsed = validate_loopback_url(raw_url)?;
        let host = parsed.host_str().expect("validated host");
        let port = parsed.port_or_known_default().expect("http port");
        let stream = TcpStream::connect((host, port)).await.expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let uri = parsed.query().map_or_else(
            || parsed.path().to_string(),
            |q| format!("{}?{q}", parsed.path()),
        );
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("json"))
            .unwrap_or_default();
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", format!("{host}:{port}"))
            .header("authorization", format!("Bearer {SANDBOX_TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(bytes::Bytes::from(payload)))
            .expect("build request");
        let res = sender.send_request(req).await.expect("send request");
        let status = res.status();
        let raw = res
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let json = serde_json::from_slice(&raw)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw).to_string() }));
        Ok((status, json))
    }

    pub async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.server().port());
        self.request_url(method, &url, body)
            .await
            .expect("loopback request")
    }

    pub async fn wait_for_session_terminal(&self, sid: &str) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let (st, snap) = self
                .request(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
                .await;
            assert_eq!(st, StatusCode::OK);
            let status = snap["session"]["status"].as_str().unwrap_or("");
            if status != "running" && status != "starting" && self.server().active_turn_count() == 0
            {
                return snap;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timeout session {sid}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}
