use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::process::{Child, Command};
use uuid::Uuid;

use super::cdp::Cdp;
use super::network::BrowserNetwork;
use super::{QaError, QaResult};

const START_TIMEOUT: Duration = Duration::from_secs(12);
const EXIT_TIMEOUT: Duration = Duration::from_secs(1);

pub(super) struct BrowserProcess {
    child: Child,
    profile: PrivateDirectory,
    network: BrowserNetwork,
}

impl BrowserProcess {
    pub async fn launch(
        binary: &Path,
        profile: PrivateDirectory,
        protected_ports: Arc<RwLock<BTreeSet<u16>>>,
    ) -> QaResult<Self> {
        let network = BrowserNetwork::bind_with_protected_ports(protected_ports)
            .await
            .map_err(|_| QaError::browser("Could not start browser network guard"))?;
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
            .map_err(|_| QaError::browser("Could not start headless browser"))?;
        Ok(Self {
            child,
            profile,
            network,
        })
    }

    pub async fn connect(&mut self) -> QaResult<Cdp> {
        let (port, path) = tokio::time::timeout(START_TIMEOUT, self.debugging_endpoint())
            .await
            .map_err(|_| QaError::timeout("Browser startup timed out"))??;
        self.network.block_debugging_port(port);
        Cdp::connect(port, &path).await
    }

    async fn debugging_endpoint(&mut self) -> QaResult<(u16, String)> {
        let endpoint = self.profile.path().join("DevToolsActivePort");
        loop {
            match tokio::fs::read_to_string(&endpoint).await {
                Ok(value) => {
                    let mut lines = value.lines();
                    if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                        let port = port
                            .parse()
                            .map_err(|_| QaError::browser("Invalid browser debugging port"))?;
                        return Ok((port, path.to_owned()));
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(_) => {
                    return Err(QaError::browser(
                        "Could not read browser debugging endpoint",
                    ));
                }
            }
            match self.child.try_wait() {
                Ok(None) => {}
                _ => return Err(QaError::browser("Headless browser exited during startup")),
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    pub async fn close(mut self, cdp: Option<&Cdp>) -> QaResult<()> {
        if let Some(cdp) = cdp {
            let _ = tokio::time::timeout(EXIT_TIMEOUT, cdp.close()).await;
            if matches!(
                tokio::time::timeout(EXIT_TIMEOUT, self.child.wait()).await,
                Ok(Ok(_))
            ) {
                return self.remove_profile();
            }
        }
        self.force_stop().await?;
        self.remove_profile()
    }

    async fn force_stop(&mut self) -> QaResult<()> {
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
        tokio::time::timeout(EXIT_TIMEOUT, self.child.kill())
            .await
            .map_err(|_| QaError::timeout("Browser shutdown timed out"))?
            .map_err(|_| QaError::browser("Could not stop headless browser"))
    }

    fn remove_profile(&mut self) -> QaResult<()> {
        self.profile
            .remove()
            .map_err(|_| QaError::browser("Could not remove browser profile"))
    }
}

pub(super) fn find_browser() -> Option<PathBuf> {
    let app = PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
    if is_executable(&app) {
        return Some(app);
    }
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            ["chromium", "google-chrome"]
                .into_iter()
                .map(|name| dir.join(name))
                .find(|path| is_executable(path))
        })
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    metadata.is_file()
}

pub(super) fn prepare_profiles(data_dir: &Path) -> io::Result<PathBuf> {
    let root = data_dir.join("qa-browser-profiles");
    match create_private(&root) {
        Ok(()) => return Ok(root),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    if !fs::symlink_metadata(&root)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid browser profiles directory",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    }
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| Uuid::parse_str(name).is_ok_and(|id| id.to_string() == name))
        {
            fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(root)
}

pub(super) struct PrivateDirectory(Option<PathBuf>);

impl PrivateDirectory {
    pub fn create(path: PathBuf) -> io::Result<Self> {
        create_private(&path)?;
        Ok(Self(Some(path)))
    }

    pub fn path(&self) -> &Path {
        self.0.as_deref().expect("directory has not been removed")
    }

    fn remove(&mut self) -> io::Result<()> {
        let Some(path) = &self.0 else { return Ok(()) };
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

fn create_private(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}
