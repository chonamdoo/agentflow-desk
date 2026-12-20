use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, lookup_host};
use tokio::process::{Child, Command};
use tokio::task::{JoinHandle, JoinSet};
use uuid::Uuid;

use crate::features::browser_core::policy::{check_allowed_hostname, check_ssrf_ip};

use super::{LiveBrowserError, LiveBrowserResult};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PROXY_CONNECTIONS: usize = 128;
const START_TIMEOUT: Duration = Duration::from_secs(12);
const EXIT_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub enum EgressMode {
    Workbench {
        protected_ports: Arc<RwLock<BTreeSet<u16>>>,
    },
    Bot {
        #[cfg(feature = "test-support")]
        allowed_test_ports: Arc<RwLock<BTreeSet<u16>>>,
    },
}

pub(super) struct LiveEgressProxy {
    address: SocketAddr,
    debugging_port: Arc<AtomicU16>,
    task: JoinHandle<()>,
}

#[derive(Clone)]
struct ProxyPolicy {
    proxy_port: u16,
    debugging_port: Arc<AtomicU16>,
    mode: EgressMode,
}

impl ProxyPolicy {
    fn allows_hostname(&self, host: &str) -> bool {
        let normalized = host.trim_end_matches('.').to_ascii_lowercase();
        if normalized.is_empty() {
            return false;
        }
        match &self.mode {
            EgressMode::Workbench { .. } => !matches!(
                normalized.as_str(),
                "metadata"
                    | "instance-data"
                    | "metadata.google.internal"
                    | "metadata.goog"
                    | "metadata.azure.com"
                    | "metadata.tencentyun.com"
                    | "metadata.aliyuncs.com"
            ),
            EgressMode::Bot {
                #[cfg(feature = "test-support")]
                allowed_test_ports,
            } => {
                #[cfg(feature = "test-support")]
                if (normalized == "127.0.0.1" || normalized == "localhost")
                    && allowed_test_ports
                        .read()
                        .map(|g| !g.is_empty())
                        .unwrap_or(false)
                {
                    return true;
                }
                check_allowed_hostname(&normalized).is_ok()
            }
        }
    }

    fn allows_addr(&self, addr: SocketAddr) -> bool {
        let port = addr.port();
        if port == 0
            || port == self.proxy_port
            || port == self.debugging_port.load(Ordering::Relaxed)
        {
            return false;
        }
        let canonical = addr.ip().to_canonical();
        match &self.mode {
            EgressMode::Workbench { protected_ports } => {
                if !workbench_ip_allowed(canonical) {
                    return false;
                }
                if canonical.is_loopback() {
                    return protected_ports
                        .read()
                        .map(|guard| !guard.contains(&port))
                        .unwrap_or(false);
                }
                true
            }
            EgressMode::Bot {
                #[cfg(feature = "test-support")]
                allowed_test_ports,
            } => {
                #[cfg(feature = "test-support")]
                if canonical == IpAddr::V4(Ipv4Addr::LOCALHOST)
                    && allowed_test_ports
                        .read()
                        .map(|guard| guard.contains(&port))
                        .unwrap_or(false)
                {
                    return true;
                }
                check_ssrf_ip(canonical).is_ok()
            }
        }
    }
}

pub(super) fn workbench_ip_allowed(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !v4.is_link_local() && !v4.is_unspecified() && v4.octets() != [100, 100, 100, 200]
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return workbench_ip_allowed(IpAddr::V4(mapped));
            }
            !v6.is_unspecified()
                && !v6.is_unicast_link_local()
                && v6.segments() != [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254]
        }
    }
}

impl LiveEgressProxy {
    pub(super) async fn bind(mode: EgressMode) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let debugging_port = Arc::new(AtomicU16::new(0));
        let policy = ProxyPolicy {
            proxy_port: address.port(),
            debugging_port: Arc::clone(&debugging_port),
            mode,
        };
        let task = tokio::spawn(Self::serve(listener, policy));
        Ok(Self {
            address,
            debugging_port,
            task,
        })
    }

    pub(super) fn proxy_argument(&self) -> String {
        format!("--proxy-server=socks5://{}", self.address)
    }

    pub(super) fn block_debugging_port(&self, port: u16) {
        self.debugging_port.store(port, Ordering::Relaxed);
    }

    async fn serve(listener: TcpListener, policy: ProxyPolicy) {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept(), if connections.len() < MAX_PROXY_CONNECTIONS => {
                    let Ok((stream, _)) = accepted else { return };
                    connections.spawn(proxy_connection(stream, policy.clone()));
                }
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        }
    }
}

impl Drop for LiveEgressProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn proxy_connection(mut client: TcpStream, policy: ProxyPolicy) -> io::Result<()> {
    let target = tokio::time::timeout(CONNECT_TIMEOUT, async {
        authenticate(&mut client).await?;
        let result = connect_target(&mut client, &policy).await;
        let code = match &result {
            Ok(_) => 0,
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => 2,
            Err(_) => 4,
        };
        client.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        result
    })
    .await;
    let mut target = target??;
    tokio::io::copy_bidirectional(&mut client, &mut target).await?;
    Ok(())
}

async fn authenticate(client: &mut TcpStream) -> io::Result<()> {
    if client.read_u8().await? != 5 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid socks5"));
    }
    let count = client.read_u8().await?;
    let mut methods = vec![0; usize::from(count)];
    client.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        client.write_all(&[5, 255]).await?;
        return Err(io::Error::new(io::ErrorKind::InvalidData, "no auth"));
    }
    client.write_all(&[5, 0]).await
}

async fn connect_target(client: &mut TcpStream, policy: &ProxyPolicy) -> io::Result<TcpStream> {
    let mut request = [0; 4];
    client.read_exact(&mut request).await?;
    let [5, 1, 0, address_kind] = request else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported cmd",
        ));
    };
    let target = TargetAddress::read(client, address_kind).await?;
    let port = client.read_u16().await?;
    let addresses = target.resolve(port, policy).await?;
    if addresses.is_empty() || addresses.iter().any(|addr| !policy.allows_addr(*addr)) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    TcpStream::connect(addresses.as_slice()).await
}

enum TargetAddress {
    Ip(IpAddr),
    Domain(String),
}

impl TargetAddress {
    async fn read(client: &mut TcpStream, kind: u8) -> io::Result<Self> {
        match kind {
            1 => {
                let mut octets = [0; 4];
                client.read_exact(&mut octets).await?;
                Ok(Self::Ip(Ipv4Addr::from(octets).into()))
            }
            4 => {
                let mut octets = [0; 16];
                client.read_exact(&mut octets).await?;
                Ok(Self::Ip(std::net::Ipv6Addr::from(octets).into()))
            }
            3 => {
                let length = client.read_u8().await?;
                let mut bytes = vec![0; usize::from(length)];
                client.read_exact(&mut bytes).await?;
                let host = String::from_utf8(bytes)
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "utf8 host"))?;
                Ok(Self::Domain(host))
            }
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "bad atyp")),
        }
    }

    async fn resolve(self, port: u16, policy: &ProxyPolicy) -> io::Result<Vec<SocketAddr>> {
        match self {
            Self::Ip(ip) => Ok(vec![SocketAddr::new(ip, port)]),
            Self::Domain(host) if policy.allows_hostname(&host) => {
                Ok(lookup_host((host.as_str(), port)).await?.collect())
            }
            Self::Domain(_) => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }
}

pub(super) struct PrivateDirectory(Option<PathBuf>);

impl PrivateDirectory {
    pub(super) fn create(path: PathBuf) -> io::Result<Self> {
        create_private_dir(&path)?;
        Ok(Self(Some(path)))
    }

    pub(super) fn path(&self) -> &Path {
        self.0.as_deref().expect("private directory active")
    }

    pub(super) fn remove(&mut self) -> io::Result<()> {
        let Some(path) = &self.0 else {
            return Ok(());
        };
        match fs::remove_dir_all(path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        self.0 = None;
        Ok(())
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

pub(super) fn create_private_dir(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(path)?.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "browser path is not a directory",
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
            }
            Ok(())
        }
        Err(err) => Err(err),
    }
}

pub(super) fn prepare_profiles_root(data_dir: &Path) -> io::Result<PathBuf> {
    let root = data_dir.join("live-browser-profiles");
    create_private_dir(&root)?;
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| Uuid::parse_str(name).is_ok_and(|id| id.to_string() == name))
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    Ok(root)
}

pub(super) fn find_browser_binary() -> Option<PathBuf> {
    let macos_chrome =
        PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
    if is_executable(&macos_chrome) {
        return Some(macos_chrome);
    }
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            ["chromium", "google-chrome", "chromium-browser"]
                .into_iter()
                .map(|name| dir.join(name))
                .find(|candidate| is_executable(candidate))
        })
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    meta.is_file()
}

pub(super) struct LiveChromeProcess {
    child: Child,
    profile: PrivateDirectory,
    network: LiveEgressProxy,
}

impl LiveChromeProcess {
    pub(super) async fn launch(
        binary: &Path,
        profile_dir: PathBuf,
        mode: EgressMode,
    ) -> LiveBrowserResult<Self> {
        let profile = PrivateDirectory::create(profile_dir)
            .map_err(|_| LiveBrowserError::gateway("Could not create browser profile"))?;
        let network = LiveEgressProxy::bind(mode)
            .await
            .map_err(|_| LiveBrowserError::gateway("Could not start browser egress proxy"))?;
        let mut command = Command::new(binary);
        command.args([
            "--headless=new",
            "--disable-gpu",
            "--no-first-run",
            "--no-default-browser-check",
            "--remote-debugging-address=127.0.0.1",
            "--remote-debugging-port=0",
            "--proxy-bypass-list=<-loopback>",
            "--disable-quic",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            "--disable-background-networking",
            "--disable-extensions",
            "--use-mock-keychain",
            "--password-store=basic",
        ]);
        let mut profile_arg = std::ffi::OsString::from("--user-data-dir=");
        profile_arg.push(profile.path());
        command
            .arg(profile_arg)
            .arg(network.proxy_argument())
            .arg("about:blank");
        command.env_clear().env("HOME", profile.path());
        for name in ["PATH", "LANG", "LC_ALL", "TMPDIR", "XDG_RUNTIME_DIR"] {
            if let Some(value) = env::var_os(name) {
                command.env(name, value);
            }
        }
        #[cfg(unix)]
        command.process_group(0);
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| LiveBrowserError::gateway("Could not start headless browser"))?;
        Ok(Self {
            child,
            profile,
            network,
        })
    }

    pub(super) async fn wait_debugging_endpoint(&mut self) -> LiveBrowserResult<(u16, String)> {
        let endpoint = self.profile.path().join("DevToolsActivePort");
        let (port, path) = tokio::time::timeout(START_TIMEOUT, async {
            loop {
                match tokio::fs::read_to_string(&endpoint).await {
                    Ok(value) => {
                        let mut lines = value.lines();
                        if let (Some(port_raw), Some(path)) = (lines.next(), lines.next()) {
                            let port = port_raw.parse::<u16>().map_err(|_| {
                                LiveBrowserError::gateway("Invalid browser debugging port")
                            })?;
                            return Ok((port, path.to_owned()));
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => {
                        return Err(LiveBrowserError::gateway(
                            "Could not read browser debugging endpoint",
                        ));
                    }
                }
                match self.child.try_wait() {
                    Ok(None) => {}
                    _ => {
                        return Err(LiveBrowserError::gateway(
                            "Headless browser exited during startup",
                        ));
                    }
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .map_err(|_| LiveBrowserError::timeout("Browser startup timed out"))??;
        self.network.block_debugging_port(port);
        Ok((port, path))
    }

    pub(super) async fn stop(mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.child.id() {
            let mut kill = Command::new("/bin/kill");
            kill.args(["-KILL", "--", &format!("-{pid}")])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            let _ = tokio::time::timeout(EXIT_TIMEOUT, kill.status()).await;
        }
        let _ = tokio::time::timeout(EXIT_TIMEOUT, self.child.kill()).await;
        let _ = self.profile.remove();
    }

    pub(super) async fn stop_gracefully_and_snapshot<F, E>(mut self, snapshot: F) -> Result<(), E>
    where
        F: FnOnce(&Path) -> Result<(), E>,
    {
        if tokio::time::timeout(EXIT_TIMEOUT, self.child.wait())
            .await
            .is_err()
        {
            #[cfg(unix)]
            if let Some(pid) = self.child.id() {
                let mut kill = Command::new("/bin/kill");
                kill.args(["-KILL", "--", &format!("-{pid}")])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true);
                let _ = tokio::time::timeout(EXIT_TIMEOUT, kill.status()).await;
            }
            let _ = tokio::time::timeout(EXIT_TIMEOUT, self.child.kill()).await;
        }
        let result = snapshot(self.profile.path());
        let _ = self.profile.remove();
        result
    }
}
