use super::{Result, process::OwnedChild};
use af_journey_runner::sandbox::loopback_http;
use http::Method;
use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use tokio::time::{sleep, timeout};
use url::Url;

pub(super) struct Server {
    pub port: u16,
    token: String,
    _child: OwnedChild,
}

impl Server {
    pub async fn start(repo: &Path, bin: &Path, port: u16, root: &Path) -> Result<Self> {
        let home = root.join("home");
        let user_home = root.join("user-home");
        let isolated = root.join("isolated-bin");
        for dir in [&home, &user_home, &isolated] {
            fs::create_dir(dir)?;
        }
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes)?;
        let token = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let token_file = home.join("install-token");
        writeln!(
            OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&token_file)?,
            "{token}"
        )?;
        let ready = root.join("ready.json");
        let log = root.join("server.log");
        let mut cmd = Command::new(bin);
        cmd.args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--token-file",
        ])
        .arg(token_file)
        .arg("--lock-home")
        .arg(&home)
        .arg("--data-dir")
        .arg(&home)
        .arg("--migrations-dir")
        .arg(repo.join("server-rs/crates/af-desk-db/migrations"))
        .env("HOME", user_home)
        .env("CODEDEN_HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_ISOLATED_BIN_DIR", &isolated)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_NO_PATH_REFRESH", "1")
        .env("CODEDEN_UPDATE_CHECK", "0")
        .env("XDG_DATA_HOME", root.join("xdg/data"))
        .env("XDG_CONFIG_HOME", root.join("xdg/config"))
        .env("XDG_STATE_HOME", root.join("xdg/state"))
        .env("XDG_CACHE_HOME", root.join("xdg/cache"))
        .stdout(File::create(&ready)?)
        .stderr(File::create(log)?);
        let mut child = OwnedChild::start(&mut cmd)?;
        let port = timeout(Duration::from_secs(25), async {
            loop {
                if let Some(status) = child.status()? {
                    return Err(format!("af-desk-server exited before ready ({status})").into());
                }
                let bytes = fs::read(&ready)?;
                if let Some(first) = bytes.split(|b| *b == b'\n').next()
                    && let Ok(line) = serde_json::from_slice::<Value>(first)
                    && line["ready"] == true
                    && let Some(port) = line["port"]
                        .as_u64()
                        .and_then(|p| u16::try_from(p).ok())
                        .filter(|p| *p != 0)
                {
                    return Ok::<_, Box<dyn std::error::Error>>(port);
                }
                sleep(Duration::from_millis(50)).await;
            }
        })
        .await??;
        let server = Self {
            port,
            token,
            _child: child,
        };
        server.request("/api/health", None, Some(200)).await?;
        println!("[mobile-ui-e2e] af-desk-server ready on 127.0.0.1:{port}");
        Ok(server)
    }

    async fn request(
        &self,
        path: &str,
        body: Option<Value>,
        expected: Option<u16>,
    ) -> Result<Value> {
        let method = if body.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let (status, value) = timeout(
            Duration::from_secs(15),
            loopback_http(method, &url, Some(&self.token), body),
        )
        .await?
        .map_err(|e| format!("{path}: {e:?}"))?;
        if !status.is_success() || expected.is_some_and(|n| n != status.as_u16()) {
            return Err(format!("{path} returned {status}").into());
        }
        Ok(value)
    }

    pub async fn seed(&self) -> Result<()> {
        self.request("/api/setup/complete", Some(json!({})), None)
            .await?;
        let bot = self.request("/api/bots",Some(json!({
            "displayName":"MCP Verify Bot","role":"MCP Verifier","kind":"assistant","autonomyLevel":1
        })),None).await?;
        let id = bot["bot"]["botId"]
            .as_str()
            .or_else(|| bot["botId"].as_str())
            .ok_or("missing botId")?;
        for (install, name, enabled) in [
            ("mcp-attached", "Attached MCP", true),
            ("mcp-unattached", "Unattached MCP", false),
        ] {
            self.request("/api/mcp-marketplace/install",Some(json!({
                "installId":install,"catalogId":"custom","name":name,"publisher":"test","trustTier":"community_pinned",
                "category":"dev_code","transport":"stdio","riskTier":"read_only","pinnedVersion":"1.0.0","enabled":enabled,"confirmedByOwner":true,
                "specWithoutSecrets":{"type":"stdio","command":"/usr/bin/true","args":[]},
                "secrets":{},"targetProviders":[af_protocol::providers::DEFAULT_SESSION_PROVIDER_ID],"targetBotIds":[id]
            })),Some(201)).await?;
        }
        println!("[mobile-ui-e2e] Seeded MCP Verify Bot and two MCP installs");
        Ok(())
    }

    pub async fn pair_uri(&self) -> Result<String> {
        let data = self
            .request(
                "/api/network/mobile-pair",
                Some(json!({"allowLoopback":true,"scope":"mobile:standard"})),
                Some(200),
            )
            .await?;
        let mut uri = Url::parse("agentflow://pair")?;
        {
            let mut query = uri.query_pairs_mut();
            query
                .append_pair("host", &format!("http://127.0.0.1:{}", self.port))
                .append_pair(
                    "code",
                    data["code"]
                        .as_str()
                        .filter(|c| !c.is_empty())
                        .ok_or("missing pairing code")?,
                )
                .append_pair("scope", "mobile:standard");
            if let Some(id) = data["environmentId"]
                .as_str()
                .or_else(|| data["envId"].as_str())
            {
                query.append_pair("env", id);
            }
        }
        Ok(uri.into())
    }
}
