use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::Parser;
use desk_protocol::{
    AppliedEvent, BotMessagePhase, DeskClient, DeskConfig, DeskError, HostMode, RawEventEnvelope,
    SessionStatus, apply_domain_event,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, Bounds, Entity, Keystroke,
    WindowBounds, WindowOptions, point, px, size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::bots_pane::{
    BotChatMessageView, BotStreamDescriptor, BotTerminalStreamEvent, is_streaming_bot_view_message,
    merge_bot_view_messages_page, should_release_bot_stream,
};
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::scenarios::state_journey_contract::{
    GpuiAccessibilityElement, GpuiArtifactCreateParams, GpuiCounterexampleArtifact,
    GpuiCurrentRunProvenance, GpuiJourneyActor, GpuiJourneyApprovalAction, GpuiJourneyCommand,
    GpuiJourneyControlledMutation, GpuiJourneyFailure, GpuiJourneyGenerator,
    GpuiJourneyGuardControl, GpuiJourneyProvider, GpuiJourneyReplayJudge, GpuiJourneyReplayMode,
    GpuiJourneyReplayVerdict, GpuiJourneySideEffects, GpuiJourneySigningKey, GpuiShortcutStep,
    GpuiWindowSize, SURFACE, sha256_hex,
};
use crate::{CenterMode, DeskApp, build_app_keybindings};

#[cfg(target_os = "macos")]
#[path = "scenarios/bot_voice.rs"]
mod bot_voice;
#[path = "scenarios/live_approval.rs"]
pub(crate) mod live_approval;
#[path = "scenarios/moved_chat.rs"]
mod moved_chat;
#[path = "scenarios/read_only_send.rs"]
pub(crate) mod read_only_send;
#[path = "scenarios/think_recent.rs"]
mod think_recent;

const APPROVAL_BOT_ID: &str = "gpui-891-approval-bot";

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn create_private_temp_dir(prefix: &str) -> Result<PathBuf, String> {
    use ring::rand::{SecureRandom, SystemRandom};
    use std::fmt::Write as _;
    use std::os::unix::fs::DirBuilderExt;

    let rng = SystemRandom::new();
    let base = std::env::temp_dir();
    for _ in 0..16 {
        let mut bytes = [0u8; 16];
        rng.fill(&mut bytes)
            .map_err(|_| "generate temp dir entropy".to_owned())?;
        let mut suffix = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            let _ = write!(&mut suffix, "{byte:02x}");
        }
        let candidate = base.join(format!("{prefix}-{suffix}"));
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        match builder.create(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("create {}: {err}", candidate.display())),
        }
    }
    Err(format!("exhausted temp dir attempts for {prefix}"))
}

struct RealPendingRoomsSnapshot {
    dir: Option<PathBuf>,
    existed: bool,
    entries: std::collections::BTreeSet<std::ffi::OsString>,
}

impl RealPendingRoomsSnapshot {
    fn capture() -> Result<Self, String> {
        let dir = crate::room_outbox::resolve_dir(None);
        let Some(path) = dir.as_deref() else {
            return Ok(Self {
                dir: None,
                existed: false,
                entries: std::collections::BTreeSet::new(),
            });
        };
        match std::fs::read_dir(path) {
            Ok(iter) => {
                let mut entries = std::collections::BTreeSet::new();
                for entry in iter {
                    let entry = entry.map_err(|e| format!("entry in {}: {e}", path.display()))?;
                    entries.insert(entry.file_name());
                }
                Ok(Self {
                    dir,
                    existed: true,
                    entries,
                })
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self {
                dir,
                existed: false,
                entries: std::collections::BTreeSet::new(),
            }),
            Err(err) => Err(format!("read {}: {err}", path.display())),
        }
    }

    fn assert_unchanged(&self, stage: &str) -> Result<(), String> {
        let Some(path) = self.dir.as_deref() else {
            return Ok(());
        };
        if !self.existed {
            return match std::fs::symlink_metadata(path) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Ok(_) => Err(format!(
                    "{stage}: created real user pending-rooms directory {}",
                    path.display()
                )),
                Err(err) => Err(format!("{stage}: stat {}: {err}", path.display())),
            };
        }
        let mut added = Vec::new();
        for entry in
            std::fs::read_dir(path).map_err(|e| format!("{stage}: read {}: {e}", path.display()))?
        {
            let entry = entry.map_err(|e| format!("{stage}: entry in {}: {e}", path.display()))?;
            let name = entry.file_name();
            if !self.entries.contains(&name) {
                added.push(name.to_string_lossy().into_owned());
            }
        }
        if !added.is_empty() {
            added.sort();
            return Err(format!(
                "{stage}: created {} new file(s) in real user pending-rooms {}: {added:?}",
                added.len(),
                path.display()
            ));
        }
        Ok(())
    }
}

fn count_lock_files(dir: &Path) -> Result<usize, String> {
    let mut count = 0usize;
    for entry in std::fs::read_dir(dir).map_err(|e| format!("read {}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| format!("entry in {}: {e}", dir.display()))?;
        if entry.path().extension().and_then(|ext| ext.to_str()) == Some("lock") {
            count += 1;
        }
    }
    Ok(count)
}

struct IsolatedRealServer {
    server_bin: PathBuf,
    migrations_dir: PathBuf,
    root: PathBuf,
    port: u16,
    base_url: String,
    token: String,
    server_bin_sha256: String,
    enable_ssh_attach: bool,
    child: Option<Child>,
}

impl IsolatedRealServer {
    fn start(root: PathBuf) -> Result<Self, String> {
        Self::start_with_ssh_attach(root, false)
    }

    fn start_with_ssh_attach(root: PathBuf, enable_ssh_attach: bool) -> Result<Self, String> {
        let server_bin = crate::test_server_bin::af_desk_server_bin();
        let migrations_dir = crate::test_server_bin::migrations_dir();
        if !migrations_dir.is_dir() {
            return Err(format!(
                "migrations_dir missing: {}",
                migrations_dir.display()
            ));
        }
        let server_bytes = std::fs::read(&server_bin)
            .map_err(|e| format!("read server binary {}: {e}", server_bin.display()))?;
        let server_bin_sha256 = sha256_hex(&server_bytes);

        for subdir in [
            "home",
            "afdesk-home",
            "gpui-client-home",
            "data",
            "lock",
            "empty-state",
            "fake-bin",
            "repo",
        ] {
            std::fs::create_dir_all(root.join(subdir))
                .map_err(|e| format!("create {subdir}: {e}"))?;
        }
        write_fake_provider_bins(&root.join("fake-bin"), &root)?;
        seed_provider_settings(&root.join("data"), &root.join("fake-bin"))?;

        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("bind port: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("local_addr: {e}"))?
            .port();
        drop(listener);

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let token = format!("af891_owner_{}_{nanos}", std::process::id());

        let mut srv = Self {
            server_bin,
            migrations_dir,
            root,
            port,
            base_url: format!("http://127.0.0.1:{port}"),
            token,
            server_bin_sha256,
            enable_ssh_attach,
            child: None,
        };
        srv.spawn_process()?;
        Ok(srv)
    }

    fn spawn_process(&mut self) -> Result<(), String> {
        let port_str = self.port.to_string();
        let mut cmd = Command::new(&self.server_bin);
        cmd.args([
            "--host",
            "127.0.0.1",
            "--port",
            &port_str,
            "--attach-port",
            "0",
        ]);
        if self.enable_ssh_attach {
            cmd.arg("--enable-ssh-attach");
        }
        let mut child = cmd
            .arg("--lock-home")
            .arg(self.root.join("lock"))
            .arg("--data-dir")
            .arg(self.root.join("data"))
            .arg("--migrations-dir")
            .arg(&self.migrations_dir)
            .env("HOME", self.root.join("home"))
            .env("AFDESK_HOME", self.root.join("afdesk-home"))
            .env("AFDESK_DATA_DIR", self.root.join("data"))
            .env("AFDESK_LOCK_HOME", self.root.join("lock"))
            .env("AGENT_FLOW_STATE_ROOT", self.root.join("empty-state"))
            .env("AFDESK_ISOLATED_BIN_DIR", self.root.join("fake-bin"))
            .env("AFDESK_TOKEN", &self.token)
            .env("AFDESK_TEST", "1")
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
            .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
            .env_remove("AGY_HOME")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn af-desk-server: {e}"))?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "missing af-desk-server stdout".to_owned())?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => {
                        let _ = tx.send(Err("af-desk-server exited before ready".to_owned()));
                        break;
                    }
                    Ok(_) => {
                        if let Ok(val) = serde_json::from_str::<Value>(line.trim())
                            && val.get("ready").and_then(Value::as_bool) == Some(true)
                            && let Some(url) = val.get("url").and_then(Value::as_str)
                        {
                            let _ = tx.send(Ok(url.to_owned()));
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(format!("read ready line: {e}")));
                        break;
                    }
                }
            }
        });

        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(Ok(url)) => {
                self.base_url = url;
                self.child = Some(child);
                Ok(())
            }
            Ok(Err(err)) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(err)
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                Err("timed out waiting for af-desk-server ready JSON".to_owned())
            }
        }
    }

    fn stop_process(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn restart(&mut self) -> Result<(), String> {
        self.stop_process();
        std::thread::sleep(Duration::from_millis(80));
        self.spawn_process()
    }

    fn provider_call_count(&self, provider: GpuiJourneyProvider) -> usize {
        let log_path = self
            .root
            .join(format!("provider-calls-{}.log", provider.as_str()));
        std::fs::read_to_string(log_path)
            .map(|text| text.lines().filter(|l| !l.trim().is_empty()).count())
            .unwrap_or(0)
    }

    fn root_path(&self) -> &Path {
        &self.root
    }
}

impl Drop for IsolatedRealServer {
    fn drop(&mut self) {
        self.stop_process();
    }
}

fn write_fake_provider_bins(bin_dir: &Path, root: &Path) -> Result<(), String> {
    let claude_log = root.join("provider-calls-claude.log");
    let claude_script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then\n\
           echo 'claude 2.1.0'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"auth\" ]; then\n\
           echo '{{\"loggedIn\":true}}'\n\
           exit 0\n\
         fi\n\
         echo 'call' >> '{}'\n\
         case \"$*\" in\n\
           *\"[c03-slow-891]\"*)\n\
             echo '{{\"type\":\"assistant\",\"message\":{{\"id\":\"m-cl-slow\",\"model\":\"claude-sonnet-4-6\",\"content\":[{{\"type\":\"text\",\"text\":\"chunk-1-before-cancel\"}}]}}}}'\n\
             trap 'kill \"$spid\" 2>/dev/null; exit 130' INT TERM\n\
             /bin/sleep 15 &\n\
             spid=$!\n\
             wait \"$spid\" || exit 130\n\
             echo '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"cl-891\",\"result\":\"LATE_UNEXPECTED_891\"}}'\n\
             exit 0\n\
             ;;\n\
         esac\n\
         echo '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"cl-891\",\"result\":\"claude-ok-891\"}}'\n\
         exit 0\n",
        claude_log.display()
    );
    let claude_path = bin_dir.join("claude");
    std::fs::write(&claude_path, claude_script).map_err(|e| format!("write fake claude: {e}"))?;
    std::fs::set_permissions(&claude_path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod fake claude: {e}"))?;

    let codex_log = root.join("provider-calls-codex.log");
    let codex_script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then\n\
           echo 'codex-cli 0.99.0'\n\
           exit 0\n\
         fi\n\
         stdin_text=''\n\
         if [ ! -t 0 ]; then\n\
           stdin_text=$(/bin/cat)\n\
         fi\n\
         echo 'call' >> '{}'\n\
         echo '{{\"type\":\"thread.started\",\"thread_id\":\"cdx-891-thread\"}}'\n\
         case \"$* $stdin_text\" in\n\
           *\"[c03-slow-891]\"*)\n\
             echo '{{\"type\":\"item.started\",\"item\":{{\"id\":\"m-cdx-slow\",\"type\":\"agent_message\",\"text\":\"chunk-1-before-cancel\"}}}}'\n\
             trap 'kill \"$spid\" 2>/dev/null; exit 130' INT TERM\n\
             /bin/sleep 15 &\n\
             spid=$!\n\
             wait \"$spid\" || exit 130\n\
             echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m-cdx-slow\",\"type\":\"agent_message\",\"text\":\"LATE_UNEXPECTED_891\"}}}}'\n\
             echo '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":1,\"output_tokens\":1}}}}'\n\
             exit 0\n\
             ;;\n\
         esac\n\
         echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m-cdx-ok\",\"type\":\"agent_message\",\"text\":\"codex-ok-891\"}}}}'\n\
         echo '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":1,\"output_tokens\":1}}}}'\n\
         exit 0\n",
        codex_log.display()
    );
    let codex_path = bin_dir.join("codex");
    std::fs::write(&codex_path, codex_script).map_err(|e| format!("write fake codex: {e}"))?;
    std::fs::set_permissions(&codex_path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod fake codex: {e}"))?;

    let agy_log = root.join("provider-calls-agy.log");
    let agy_script = format!(
        "#!/bin/sh\n\
if [ \"${{1:-}}\" = \"--version\" ] || [ \"${{1:-}}\" = \"-V\" ] || [ \"${{1:-}}\" = \"-v\" ]; then\n\
  printf 'agy 1.0.0-fake\\n'\n\
  exit 0\n\
fi\n\
if [ \"${{1:-}}\" != \"acp\" ]; then\n\
  exit 0\n\
fi\n\
spid=\"\"\n\
prompt_id=\"\"\n\
trap 'if [ -n \"$spid\" ]; then kill \"$spid\" 2>/dev/null; fi; exit 130' INT TERM\n\
while IFS= read -r line; do\n\
  case \"$line\" in\n\
    *'\"id\":'*)\n\
      id=${{line#*'\"id\":'}}\n\
      id=${{id%%[!0-9]*}}\n\
      ;;\n\
    *)\n\
      id=\"\"\n\
      ;;\n\
  esac\n\
  case \"$line\" in\n\
    *'\"method\":\"initialize\"'*)\n\
      printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"loadSession\":true,\"promptCapabilities\":{{\"image\":true}},\"mcpCapabilities\":{{\"http\":true}},\"sessionCapabilities\":{{\"close\":{{}}}}}}}}}}\\n' \"$id\"\n\
      ;;\n\
    *'\"method\":\"session/new\"'*|*'\"method\":\"session/load\"'*)\n\
      printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"sessionId\":\"agy-891-s-1\",\"modes\":{{\"currentModeId\":\"code\",\"availableModes\":[{{\"id\":\"code\",\"name\":\"Code\"}},{{\"id\":\"plan\",\"name\":\"Plan\"}}]}},\"configOptions\":[{{\"id\":\"model\",\"type\":\"select\",\"options\":[{{\"value\":\"gemini-4-neon\"}}]}},{{\"id\":\"mode\",\"type\":\"select\",\"options\":[{{\"value\":\"code\"}},{{\"value\":\"plan\"}}]}}]}}}}\\n' \"$id\"\n\
      ;;\n\
    *'\"method\":\"session/set_model\"'*)\n\
      printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"models\":{{\"currentModelId\":\"gemini-4-neon\"}}}}}}\\n' \"$id\"\n\
      ;;\n\
    *'\"method\":\"session/set_config_option\"'*)\n\
      printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"configOptions\":[]}}}}\\n' \"$id\"\n\
      ;;\n\
    *'\"method\":\"session/set_mode\"'*)\n\
      printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"modes\":{{\"currentModeId\":\"code\"}}}}}}\\n' \"$id\"\n\
      ;;\n\
    *'\"method\":\"session/prompt\"'*)\n\
      printf 'call\\n' >> '{log_path}'\n\
      case \"$line\" in\n\
        *'[c03-slow-891]'*)\n\
          prompt_id=\"$id\"\n\
          printf '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"agy-891-s-1\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"chunk-1-before-cancel\"}}}}}}}}\\n'\n\
          (\n\
            trap 'kill \"$inner\" 2>/dev/null; exit 0' INT TERM\n\
            /bin/sleep 4 &\n\
            inner=$!\n\
            wait \"$inner\" || exit 0\n\
            printf '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"agy-891-s-1\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"LATE_UNEXPECTED_891\"}}}}}}}}\\n'\n\
            printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"stopReason\":\"end_turn\"}}}}\\n' \"$prompt_id\"\n\
          ) &\n\
          spid=$!\n\
          ;;\n\
        *)\n\
          printf '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"agy-891-s-1\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"agy-ok-891\"}}}}}}}}\\n'\n\
          printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"stopReason\":\"end_turn\"}}}}\\n' \"$id\"\n\
          ;;\n\
      esac\n\
      ;;\n\
    *'\"method\":\"session/cancel\"'*)\n\
      if [ -n \"$spid\" ]; then\n\
        kill \"$spid\" 2>/dev/null\n\
        spid=\"\"\n\
      fi\n\
      if [ -n \"$prompt_id\" ]; then\n\
        printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"stopReason\":\"cancelled\"}}}}\\n' \"$prompt_id\"\n\
        prompt_id=\"\"\n\
      fi\n\
      if [ -n \"$id\" ]; then\n\
        printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\"\n\
      fi\n\
      exit 0\n\
      ;;\n\
    *'\"method\":\"session/close\"'*)\n\
      if [ -n \"$spid\" ]; then\n\
        kill \"$spid\" 2>/dev/null\n\
        spid=\"\"\n\
      fi\n\
      if [ -n \"$id\" ]; then\n\
        printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\"\n\
      fi\n\
      exit 0\n\
      ;;\n\
  esac\n\
done\n\
exit 0\n",
        log_path = agy_log.display()
    );
    let agy_path = bin_dir.join("agy");
    std::fs::write(&agy_path, agy_script).map_err(|e| format!("write fake agy: {e}"))?;
    std::fs::set_permissions(&agy_path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod fake agy: {e}"))?;

    Ok(())
}

const PROVIDERS: [(&str, &str); 3] = [
    ("claude", "claude-sonnet-4-6"),
    ("codex", "gpt-5.4"),
    ("agy", "gemini-4-neon"),
];

fn seed_provider_settings(data_dir: &Path, bin_dir: &Path) -> Result<(), String> {
    let custom_models: serde_json::Map<String, Value> = PROVIDERS
        .into_iter()
        .map(|(provider, model)| (provider.to_owned(), json!([{ "id": model }])))
        .collect();
    let settings = json!({
        "setupCompleted": true,
        "setup": { "completed": true },
        "models": { "custom": custom_models },
        "providers": {
            "claude": { "path": bin_dir.join("claude").display().to_string() },
            "codex": { "path": bin_dir.join("codex").display().to_string() },
            "agy": { "path": bin_dir.join("agy").display().to_string() },
            "roles": { "agent": { "provider": "agy", "model": "gemini-4-neon" } },
            "allowlist": PROVIDERS.map(|(provider, model)| {
                json!({ "provider": provider, "model": model, "account": "default" })
            })
        }
    });
    let payload = serde_json::to_string_pretty(&settings)
        .map_err(|e| format!("encode settings.json: {e}"))?;
    std::fs::write(data_dir.join("settings.json"), payload)
        .map_err(|e| format!("write settings.json: {e}"))
}

fn directory_contains_token(dir: &Path, needle: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if directory_contains_token(&path, needle) {
                return true;
            }
        } else if let Ok(bytes) = std::fs::read(&path)
            && String::from_utf8_lossy(&bytes).contains(needle)
        {
            return true;
        }
    }
    false
}

fn decode_chunked_body(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some((size_line, after_size)) = rest.split_once("\r\n") {
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let Ok(len) = usize::from_str_radix(size_hex, 16) else {
            break;
        };
        if len == 0 {
            break;
        }
        if after_size.len() < len {
            out.push_str(after_size);
            break;
        }
        out.push_str(&after_size[..len]);
        rest = after_size[len..]
            .strip_prefix("\r\n")
            .unwrap_or(&after_size[len..]);
    }
    out
}

fn http_json_request(
    base_url: &str,
    token: Option<&str>,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<(u16, String), String> {
    let host_port = base_url
        .strip_prefix("http://")
        .unwrap_or(base_url)
        .trim_end_matches('/');
    let mut stream =
        TcpStream::connect(host_port).map_err(|e| format!("connect {method} {path}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let payload_bytes = match body {
        Some(v) => serde_json::to_vec(v).map_err(|e| format!("serialize body: {e}"))?,
        None => Vec::new(),
    };
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n");
    if let Some(tok) = token.filter(|s| !s.is_empty()) {
        req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
    }
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", payload_bytes.len()));
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .and_then(|()| stream.write_all(&payload_bytes))
        .map_err(|e| format!("write {method} {path}: {e}"))?;

    let mut raw = String::new();
    stream
        .read_to_string(&mut raw)
        .map_err(|e| format!("read {method} {path}: {e}"))?;
    let (head, resp_body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed HTTP response for {method} {path}"))?;
    let status_line = head.lines().next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("invalid status line '{status_line}'"))?;
    let is_chunked = head.lines().any(|line| {
        line.to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
    });
    let decoded = if is_chunked {
        decode_chunked_body(resp_body)
    } else {
        resp_body.to_owned()
    };
    Ok((status, decoded))
}

fn provision_mobile_token_named(
    base_url: &str,
    owner_token: &str,
    scope: &str,
    device_name: &str,
) -> Result<String, String> {
    let (pair_st, pair_raw) = http_json_request(
        base_url,
        Some(owner_token),
        "POST",
        "/api/network/mobile-pair",
        Some(&json!({ "allowLoopback": true, "scope": scope })),
    )?;
    if pair_st != 200 {
        return Err(format!(
            "mobile-pair ({scope}) failed: {pair_st} {pair_raw}"
        ));
    }
    let pair_val: Value =
        serde_json::from_str(&pair_raw).map_err(|e| format!("parse mobile-pair: {e}"))?;
    let code = pair_val
        .get("code")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("mobile-pair missing code: {pair_raw}"))?;
    let (ex_st, ex_raw) = http_json_request(
        base_url,
        None,
        "POST",
        "/api/auth/pair/exchange",
        Some(&json!({
            "code": code,
            "scope": scope,
            "deviceName": device_name,
            "platform": "macos",
        })),
    )?;
    if ex_st != 200 {
        return Err(format!("pair exchange ({scope}) failed: {ex_st} {ex_raw}"));
    }
    let ex_val: Value =
        serde_json::from_str(&ex_raw).map_err(|e| format!("parse pair exchange: {e}"))?;
    let actual_scope = ex_val.get("scope").and_then(Value::as_str).unwrap_or("");
    if actual_scope != scope {
        return Err(format!(
            "pair exchange scope mismatch: expected '{scope}', got '{actual_scope}'"
        ));
    }
    ex_val
        .get("sessionToken")
        .and_then(Value::as_str)
        .filter(|t| t.starts_with("cds_"))
        .map(str::to_owned)
        .ok_or_else(|| format!("pair exchange missing cds_ token: {ex_raw}"))
}

fn fetch_server_bot_roster(
    base_url: &str,
    owner_token: &str,
) -> Result<Vec<(String, String)>, String> {
    let (st, raw) = http_json_request(base_url, Some(owner_token), "GET", "/api/bots", None)?;
    if st != 200 {
        return Err(format!("GET /api/bots failed: {st} {raw}"));
    }
    let val: Value = serde_json::from_str(&raw).map_err(|e| format!("parse /api/bots: {e}"))?;
    let mut roster = Vec::new();
    if let Some(items) = val.get("bots").and_then(Value::as_array) {
        for item in items {
            let bot_id = item
                .get("botId")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let display_name = item
                .get("displayName")
                .or_else(|| item.get("slug"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if !bot_id.is_empty() {
                roster.push((bot_id, display_name));
            }
        }
    }
    roster.sort();
    Ok(roster)
}

fn fetch_server_pending_approval_ids(
    base_url: &str,
    owner_token: &str,
) -> Result<Vec<String>, String> {
    let (st, raw) = http_json_request(
        base_url,
        Some(owner_token),
        "GET",
        "/api/bots/approvals",
        None,
    )?;
    if st != 200 {
        return Err(format!("GET /api/bots/approvals failed: {st} {raw}"));
    }
    let val: Value =
        serde_json::from_str(&raw).map_err(|e| format!("parse /api/bots/approvals: {e}"))?;
    let mut ids = Vec::new();
    if let Some(items) = val
        .get("cards")
        .or_else(|| val.get("approvals"))
        .and_then(Value::as_array)
    {
        for item in items {
            if let Some(aid) = item
                .get("approvalId")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                ids.push(aid.to_owned());
            }
        }
    }
    ids.sort();
    Ok(ids)
}

fn count_server_bots(base_url: &str, owner_token: &str) -> Result<usize, String> {
    Ok(fetch_server_bot_roster(base_url, owner_token)?.len())
}

fn fetch_settings_raw(base_url: &str, owner_token: &str) -> Result<String, String> {
    let (st, raw) = http_json_request(base_url, Some(owner_token), "GET", "/api/settings", None)?;
    if st != 200 {
        return Err(format!("GET /api/settings failed: {st} {raw}"));
    }
    Ok(raw)
}

fn fetch_bot_converged(base_url: &str, owner_token: &str, bot_id: &str) -> Result<bool, String> {
    let path = format!("/api/bots/{bot_id}");
    let (st, raw) = http_json_request(base_url, Some(owner_token), "GET", &path, None)?;
    if st != 200 {
        return Ok(false);
    }
    let val: Value = serde_json::from_str(&raw).map_err(|e| format!("parse {path}: {e}"))?;
    let bot = val.get("bot").unwrap_or(&val);
    let active_run = bot
        .get("activeRunId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    Ok(active_run.is_none())
}

fn fetch_approval_status(
    base_url: &str,
    owner_token: &str,
    bot_id: &str,
    approval_id: &str,
) -> Result<Option<String>, String> {
    let path = format!("/api/bots/{bot_id}/approvals");
    let (st, raw) = http_json_request(base_url, Some(owner_token), "GET", &path, None)?;
    if st != 200 {
        return Err(format!("GET {path} failed: {st} {raw}"));
    }
    let val: Value = serde_json::from_str(&raw).map_err(|e| format!("parse {path}: {e}"))?;
    let list = val
        .get("approvals")
        .or_else(|| val.get("items"))
        .and_then(Value::as_array);
    let Some(items) = list else {
        return Ok(None);
    };
    for item in items {
        let id = item
            .get("approvalId")
            .or_else(|| item.get("id"))
            .and_then(Value::as_str);
        if id == Some(approval_id) {
            return Ok(item
                .get("status")
                .and_then(Value::as_str)
                .map(str::to_owned));
        }
    }
    Ok(None)
}

fn ensure_approval_bot(base_url: &str, owner_token: &str) -> Result<(), String> {
    let (get_st, _) = http_json_request(
        base_url,
        Some(owner_token),
        "GET",
        &format!("/api/bots/{APPROVAL_BOT_ID}"),
        None,
    )?;
    if get_st == 200 {
        return Ok(());
    }
    let (st, raw) = http_json_request(
        base_url,
        Some(owner_token),
        "POST",
        "/api/bots",
        Some(&json!({
            "botId": APPROVAL_BOT_ID,
            "slug": APPROVAL_BOT_ID,
            "displayName": "GPUI 891 Approval Bot",
            "role": "assistant",
            "agentHarness": "claude",
            "model": "claude-sonnet-4-6",
            "instructionsMd": "GPUI 891 state journey approval host bot",
        })),
    )?;
    if st != 200 && st != 201 {
        return Err(format!("create approval host bot failed: {st} {raw}"));
    }
    Ok(())
}

fn focus_visible_pane(app: &DeskApp, window: &mut gpui::Window, cx: &App) {
    let vp_w = f32::from(window.viewport_size().width);
    if app.workspace_rail_width(vp_w) > 0.0 {
        app.task_pane.read(cx).focus_handle.focus(window);
        return;
    }
    if app.settings_open {
        app.settings_focus.focus(window);
        return;
    }
    match app.center_mode {
        CenterMode::Bots => app.bots_pane.read(cx).focus_handle.focus(window),
        CenterMode::Confirm => app.inbox_pane.read(cx).focus_handle.focus(window),
        _ => app.thread_pane.read(cx).focus_handle.focus(window),
    }
}

fn verify_accessibility_matches_server(
    elements: &[GpuiAccessibilityElement],
    expected_size: GpuiWindowSize,
    expected_bots: &[(String, String)],
    expected_approvals: &[String],
) -> Result<(), String> {
    let root = elements
        .iter()
        .find(|el| el.element_id == "desk-app-root")
        .ok_or_else(|| "missing desk-app-root accessibility element".to_owned())?;
    if root.viewport_w != expected_size.width || root.viewport_h != expected_size.height {
        return Err(format!(
            "viewport mismatch: rendered {}x{} != expected {}x{}",
            root.viewport_w, root.viewport_h, expected_size.width, expected_size.height
        ));
    }

    let mut ui_bots: Vec<(String, String)> = elements
        .iter()
        .filter_map(|el| {
            el.element_id
                .strip_prefix("bot-item-")
                .map(|id| (id.to_owned(), el.label.clone()))
        })
        .collect();
    ui_bots.sort();
    if ui_bots != expected_bots {
        return Err(format!(
            "rendered bot roster {ui_bots:?} diverged from server {expected_bots:?}"
        ));
    }

    let mut ui_approvals: Vec<String> = elements
        .iter()
        .filter_map(|el| {
            el.element_id
                .strip_prefix("approval-card-")
                .map(str::to_owned)
        })
        .collect();
    ui_approvals.sort();
    if ui_approvals != expected_approvals {
        return Err(format!(
            "rendered pending approvals {ui_approvals:?} diverged from server {expected_approvals:?}"
        ));
    }
    Ok(())
}

struct LiveGpuiWindow {
    handle: AnyWindowHandle,
    app: Entity<DeskApp>,
    backend: Arc<BackendController>,
}

impl LiveGpuiWindow {
    fn open_with_args(
        cx: &mut App,
        runtime: &Arc<tokio::runtime::Runtime>,
        client: Option<DeskClient>,
        args: Args,
        width: f32,
        height: f32,
    ) -> Result<Self, String> {
        let (ui_tx, ui_rx) = async_channel::unbounded();
        let backend = Arc::new(
            BackendController::new(Arc::clone(runtime), ui_tx)
                .with_room_outbox_dir(crate::room_outbox::explicit_dir(args.home.as_deref())),
        );
        if let Some(client) = client {
            backend.connect_client(client);
        }
        let bench = Arc::new(Mutex::new(BenchTracker::start_from(
            Instant::now(),
            None,
            None,
        )));
        let bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(height)));
        let entity_slot = Arc::new(Mutex::new(None));
        let entity_slot_init = Arc::clone(&entity_slot);
        let backend_win = Arc::clone(&backend);

        let win = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |window, cx| {
                    let entity = cx.new(|cx| {
                        DeskApp::new(
                            window,
                            cx,
                            &args,
                            backend_win,
                            bench,
                            ui_rx,
                            None,
                            ConnectionMode::Local {
                                is_standalone: true,
                                identity: None,
                            },
                            Some(HostMode::Normal),
                            None,
                        )
                    });
                    *entity_slot_init.lock().expect("entity_slot") = Some(entity.clone());
                    entity
                },
            )
            .map_err(|e| format!("open DeskApp window: {e}"))?;
        let app = entity_slot
            .lock()
            .expect("entity_slot")
            .take()
            .ok_or_else(|| "missing DeskApp entity".to_owned())?;
        Ok(Self {
            handle: win.into(),
            app,
            backend,
        })
    }

    fn open(
        cx: &mut App,
        runtime: &Arc<tokio::runtime::Runtime>,
        client: DeskClient,
        client_home: &Path,
        width: f32,
        height: f32,
    ) -> Result<Self, String> {
        let args = Args::parse_from([
            std::ffi::OsStr::new("desk-gpui"),
            std::ffi::OsStr::new("--home"),
            client_home.as_os_str(),
            std::ffi::OsStr::new("--port"),
            std::ffi::OsStr::new("0"),
        ]);
        Self::open_with_args(cx, runtime, Some(client), args, width, height)
    }

    fn draw_and_capture_accessibility(
        &self,
        cx: &mut AsyncApp,
        container: &str,
    ) -> Result<Vec<GpuiAccessibilityElement>, String> {
        let app_entity = self.app.clone();
        self.handle
            .update(cx, |_, window, cx| {
                window.draw(cx).clear();
                let vp = window.viewport_size();
                let vw = f32::from(vp.width).round().max(1.0) as u32;
                let vh = f32::from(vp.height).round().max(1.0) as u32;
                let app = app_entity.read(cx);
                let rendered_bots = app.bots_pane.read(cx).bots();
                let rendered_approvals = app.inbox_pane.read(cx).visible_bot_approvals();
                let center_label = format!("{:?}", app.center_mode);
                let theme_label = format!("{:?}", app.theme_mode);
                let rail_visible = app.workspace_rail_width(f32::from(vp.width)) > 0.0;
                let mut nodes = vec![
                    GpuiAccessibilityElement {
                        surface: SURFACE.to_owned(),
                        container: container.to_owned(),
                        element_id: "desk-app-root".to_owned(),
                        role: "window".to_owned(),
                        label: format!("center={center_label};theme={theme_label}"),
                        viewport_w: vw,
                        viewport_h: vh,
                        visible: true,
                    },
                    GpuiAccessibilityElement {
                        surface: SURFACE.to_owned(),
                        container: container.to_owned(),
                        element_id: "sidebar-nav".to_owned(),
                        role: "navigation".to_owned(),
                        label: format!("sidebar={rail_visible}"),
                        viewport_w: vw,
                        viewport_h: vh,
                        visible: rail_visible,
                    },
                    GpuiAccessibilityElement {
                        surface: SURFACE.to_owned(),
                        container: container.to_owned(),
                        element_id: "global-search-modal".to_owned(),
                        role: "dialog".to_owned(),
                        label: format!("search_open={}", app.show_global_search_modal),
                        viewport_w: vw,
                        viewport_h: vh,
                        visible: app.show_global_search_modal,
                    },
                ];
                for bot in rendered_bots {
                    nodes.push(GpuiAccessibilityElement {
                        surface: SURFACE.to_owned(),
                        container: container.to_owned(),
                        element_id: format!("bot-item-{}", bot.bot_id),
                        role: "listitem".to_owned(),
                        label: bot.name.clone(),
                        viewport_w: vw,
                        viewport_h: vh,
                        visible: true,
                    });
                }
                for card in rendered_approvals {
                    nodes.push(GpuiAccessibilityElement {
                        surface: SURFACE.to_owned(),
                        container: container.to_owned(),
                        element_id: format!("approval-card-{}", card.approval_id),
                        role: "region".to_owned(),
                        label: format!("{}:{}", card.bot_id, card.kind),
                        viewport_w: vw,
                        viewport_h: vh,
                        visible: true,
                    });
                }
                nodes
            })
            .map_err(|e| format!("capture accessibility tree ({container}): {e}"))
    }

    fn close_via_shortcut(&self, cx: &mut AsyncApp) -> Result<(), String> {
        let app_entity = self.app.clone();
        let _ = self.handle.update(cx, |_, window, cx| {
            focus_visible_pane(app_entity.read(cx), window, cx);
            window.draw(cx).clear();
            let ks = Keystroke::parse("secondary-w").expect("parse secondary-w");
            window.dispatch_keystroke(ks, cx);
        });
        self.backend.shutdown();
        Ok(())
    }

    fn shutdown(&self, cx: &mut AsyncApp) {
        self.backend.shutdown();
        let _ = self.handle.update(cx, |_, window, _| {
            window.remove_window();
        });
    }
}

async fn wait_for_condition<F>(
    cx: &mut AsyncApp,
    timeout: Duration,
    label: &str,
    mut predicate: F,
) -> Result<(), String>
where
    F: FnMut(&mut AsyncApp) -> Result<bool, String>,
{
    let start = Instant::now();
    loop {
        if predicate(cx)? {
            return Ok(());
        }
        if start.elapsed() >= timeout {
            return Err(format!("timed out waiting for {label}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(15))
            .await;
    }
}

async fn hydrate_window_bots(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    expected_bots: usize,
    expected_approvals: Option<usize>,
) -> Result<(), String> {
    win.backend.refresh_bots();
    win.backend.refresh_bot_approvals();
    wait_for_condition(
        cx,
        Duration::from_secs(8),
        &format!("GPUI window hydrate bots_count={expected_bots} approvals={expected_approvals:?}"),
        |cx| {
            win.app
                .read_with(cx, |app, cx| {
                    let bots_ready = app.bots_count == expected_bots;
                    let approvals_ready = expected_approvals
                        .is_none_or(|n| app.inbox_pane.read(cx).visible_bot_approvals().len() == n);
                    bots_ready && approvals_ready
                })
                .map_err(|e| format!("read bots_count/approvals: {e}"))
        },
    )
    .await
}

async fn hydrate_window_approval(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    approval_id: &str,
    expect_present: bool,
) -> Result<(), String> {
    win.backend.refresh_bot_approvals();
    wait_for_condition(
        cx,
        Duration::from_secs(8),
        &format!("GPUI window approval {approval_id} present={expect_present}"),
        |cx| {
            win.app
                .read_with(cx, |app, cx| {
                    let has = app
                        .inbox_pane
                        .read(cx)
                        .visible_bot_approvals()
                        .iter()
                        .any(|c| c.approval_id == approval_id);
                    has == expect_present
                })
                .map_err(|e| format!("read visible_bot_approvals: {e}"))
        },
    )
    .await
}

struct RealJourneyHarness {
    server: Arc<Mutex<Option<IsolatedRealServer>>>,
    runtime: Arc<tokio::runtime::Runtime>,
    readonly_token: String,
    primary_win: LiveGpuiWindow,
}

impl RealJourneyHarness {
    fn base_url_and_token(&self) -> Result<(String, String), String> {
        let guard = self.server.lock().expect("server lock");
        let srv = guard
            .as_ref()
            .ok_or_else(|| "server shut down".to_owned())?;
        Ok((srv.base_url.clone(), srv.token.clone()))
    }

    fn root_path(&self) -> Result<PathBuf, String> {
        let guard = self.server.lock().expect("server lock");
        let srv = guard
            .as_ref()
            .ok_or_else(|| "server shut down".to_owned())?;
        Ok(srv.root_path().to_path_buf())
    }

    fn provider_call_count(&self, provider: GpuiJourneyProvider) -> Result<usize, String> {
        let guard = self.server.lock().expect("server lock");
        let srv = guard
            .as_ref()
            .ok_or_else(|| "server shut down".to_owned())?;
        Ok(srv.provider_call_count(provider))
    }

    fn owner_client(&self) -> Result<DeskClient, String> {
        let (base_url, token) = self.base_url_and_token()?;
        let cfg = DeskConfig::new(base_url, token).map_err(|e| format!("DeskConfig: {e}"))?;
        DeskClient::new(cfg).map_err(|e| format!("DeskClient: {e}"))
    }

    fn server_bin_sha256(&self) -> Result<String, String> {
        let guard = self.server.lock().expect("server lock");
        let srv = guard
            .as_ref()
            .ok_or_else(|| "server shut down".to_owned())?;
        Ok(srv.server_bin_sha256.clone())
    }

    async fn execute_sequence(
        &mut self,
        cx: &mut AsyncApp,
        commands: &[GpuiJourneyCommand],
        guard: GpuiJourneyGuardControl,
    ) -> Result<Option<GpuiJourneyFailure>, String> {
        let mut effects = GpuiJourneySideEffects::default();

        for (idx, cmd) in commands.iter().enumerate() {
            let (base_url, owner_token) = self.base_url_and_token()?;
            match cmd {
                GpuiJourneyCommand::AttemptReadonlyMutation { target, provider } => {
                    let before_bots = count_server_bots(&base_url, &owner_token)?;
                    let before_settings = if target == "patch_settings" {
                        fetch_settings_raw(&base_url, &owner_token)?
                    } else {
                        String::new()
                    };
                    let (raw_status, resp_body) = match target.as_str() {
                        "patch_settings" => http_json_request(
                            &base_url,
                            Some(&self.readonly_token),
                            "PATCH",
                            "/api/settings",
                            Some(&json!({ "responseTone": "concise" })),
                        )?,
                        "read_secrets" => http_json_request(
                            &base_url,
                            Some(&self.readonly_token),
                            "GET",
                            "/api/secrets",
                            None,
                        )?,
                        _ => http_json_request(
                            &base_url,
                            Some(&self.readonly_token),
                            "POST",
                            "/api/bots",
                            Some(&json!({
                                "slug": format!("ro-gpui-{}-{idx}", provider.as_str()),
                                "displayName": format!("RO-{}-{idx}", provider.as_str()),
                                "kind": "specialist",
                                "role": "ops",
                                "autonomyLevel": 1,
                            })),
                        )?,
                    };
                    let after_bots = count_server_bots(&base_url, &owner_token)?;
                    let after_settings = if target == "patch_settings" {
                        fetch_settings_raw(&base_url, &owner_token)?
                    } else {
                        String::new()
                    };
                    effects.persisted_bot_count = after_bots;
                    let elements = self
                        .primary_win
                        .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                    effects.accessibility_checks += 1;

                    let effective_status = if guard
                        == GpuiJourneyGuardControl::ObserveFault(
                            GpuiJourneyControlledMutation::C50ReadonlyMutationAccepted,
                        ) {
                        201
                    } else {
                        raw_status
                    };
                    let secrets_leaked =
                        target == "read_secrets" && resp_body.contains("\"secrets\"");
                    let mutated = after_bots != before_bots
                        || after_settings != before_settings
                        || secrets_leaked;
                    if effective_status < 400 || mutated {
                        effects.denied_side_effects += 1;
                        return Ok(Some(GpuiJourneyFailure {
                            step_index: idx,
                            failure_code:
                                GpuiJourneyControlledMutation::C50ReadonlyMutationAccepted
                                    .violation_code()
                                    .to_owned(),
                            detail: format!(
                                "readonly {target} status={effective_status} bots={before_bots}->{after_bots}"
                            ),
                            accessibility_elements: elements,
                            side_effects: effects,
                        }));
                    }
                    effects.rejected_mutation_attempts += 1;
                }

                GpuiJourneyCommand::CompeteApprovalRace {
                    request_key,
                    first,
                    second,
                } => {
                    let create_path = format!("/api/bots/{APPROVAL_BOT_ID}/approvals");
                    let (cr_st, cr_raw) = http_json_request(
                        &base_url,
                        Some(&owner_token),
                        "POST",
                        &create_path,
                        Some(&json!({
                            "runId": format!("run-{request_key}-{idx}"),
                            "stepId": format!("step-{request_key}-{idx}"),
                            "actionClass": "write_external",
                            "tool": "publish_post",
                            "target": request_key,
                        })),
                    )?;
                    if cr_st != 201 {
                        return Err(format!("POST {create_path} failed: {cr_st} {cr_raw}"));
                    }
                    let cr_val: Value = serde_json::from_str(&cr_raw)
                        .map_err(|e| format!("parse approval: {e}"))?;
                    let approval_id = cr_val
                        .get("approvalId")
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("missing approvalId: {cr_raw}"))?
                        .to_owned();

                    let first_path = format!(
                        "/api/bots/{APPROVAL_BOT_ID}/approvals/{approval_id}/{}",
                        first.endpoint_suffix()
                    );
                    let second_path = format!(
                        "/api/bots/{APPROVAL_BOT_ID}/approvals/{approval_id}/{}",
                        second.endpoint_suffix()
                    );

                    let (ro_st, _) = http_json_request(
                        &base_url,
                        Some(&self.readonly_token),
                        "POST",
                        &first_path,
                        Some(&json!({})),
                    )?;
                    effects.rejected_mutation_attempts += 1;
                    if ro_st != 403 {
                        let elements = self
                            .primary_win
                            .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                        effects.denied_side_effects += 1;
                        return Ok(Some(GpuiJourneyFailure {
                            step_index: idx,
                            failure_code:
                                GpuiJourneyControlledMutation::C50ReadonlyMutationAccepted
                                    .violation_code()
                                    .to_owned(),
                            detail: format!("readonly approval decision got {ro_st}"),
                            accessibility_elements: elements,
                            side_effects: effects,
                        }));
                    }

                    let aux_client = self.owner_client()?;
                    let runtime_clone = Arc::clone(&self.runtime);
                    let client_home = self.root_path()?.join("gpui-client-home");
                    let aux_win = cx
                        .update(|cx| {
                            LiveGpuiWindow::open(
                                cx,
                                &runtime_clone,
                                aux_client,
                                &client_home,
                                920.0,
                                620.0,
                            )
                        })
                        .map_err(|e| format!("spawn aux window: {e}"))??;
                    effects.window_lifecycle_transitions += 1;

                    hydrate_window_approval(cx, &self.primary_win, &approval_id, true).await?;
                    hydrate_window_approval(cx, &aux_win, &approval_id, true).await?;

                    let mut elements = self
                        .primary_win
                        .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                    let aux_elements =
                        aux_win.draw_and_capture_accessibility(cx, "gpui-auxiliary-window")?;
                    elements.extend(aux_elements);
                    effects.accessibility_checks += 2;

                    let (raw_first, raw_second) = std::thread::scope(|s| {
                        let t1 = s.spawn(|| {
                            http_json_request(
                                &base_url,
                                Some(&owner_token),
                                "POST",
                                &first_path,
                                Some(&json!({})),
                            )
                        });
                        let t2 = s.spawn(|| {
                            http_json_request(
                                &base_url,
                                Some(&owner_token),
                                "POST",
                                &second_path,
                                Some(&json!({})),
                            )
                        });
                        (
                            t1.join().expect("race thread 1"),
                            t2.join().expect("race thread 2"),
                        )
                    });
                    let (mut first_st, _) = raw_first?;
                    let (mut second_st, _) = raw_second?;

                    if guard
                        == GpuiJourneyGuardControl::ObserveFault(
                            GpuiJourneyControlledMutation::C17ApprovalRaceAcceptsSecondDecision,
                        )
                    {
                        if first_st == 409 {
                            first_st = 200;
                        } else {
                            second_st = 200;
                        }
                    }

                    aux_win.close_via_shortcut(cx)?;
                    effects.window_lifecycle_transitions += 1;

                    let persisted = fetch_approval_status(
                        &base_url,
                        &owner_token,
                        APPROVAL_BOT_ID,
                        &approval_id,
                    )?;
                    let expected = match (first_st, second_st) {
                        (200, 409) => Some(first.expected_status()),
                        (409, 200) => Some(second.expected_status()),
                        _ => None,
                    };
                    let winners = usize::from(first_st == 200) + usize::from(second_st == 200);
                    effects.approval_decisions += winners;

                    if expected.is_none() || persisted.as_deref() != expected {
                        effects.denied_side_effects += 1;
                        return Ok(Some(GpuiJourneyFailure {
                            step_index: idx,
                            failure_code:
                                GpuiJourneyControlledMutation::C17ApprovalRaceAcceptsSecondDecision
                                    .violation_code()
                                    .to_owned(),
                            detail: format!(
                                "two-window approval race first={first_st} second={second_st} persisted={persisted:?} expected={expected:?}"
                            ),
                            accessibility_elements: elements,
                            side_effects: effects,
                        }));
                    }
                    hydrate_window_approval(cx, &self.primary_win, &approval_id, false).await?;
                    effects.rejected_mutation_attempts += 1;
                }

                GpuiJourneyCommand::SendDisconnectAndCancel {
                    provider,
                    turn_key,
                    actor,
                } => {
                    if *actor == GpuiJourneyActor::MobileReadonly {
                        let before_bots = count_server_bots(&base_url, &owner_token)?;
                        let (ro_st, _) = http_json_request(
                            &base_url,
                            Some(&self.readonly_token),
                            "POST",
                            "/api/bots",
                            Some(&json!({
                                "slug": format!("c03-ro-{}-{idx}", provider.as_str()),
                                "displayName": format!("C03-RO-{idx}"),
                                "kind": "specialist",
                                "role": "ops",
                                "autonomyLevel": 1,
                            })),
                        )?;
                        let after_bots = count_server_bots(&base_url, &owner_token)?;
                        if ro_st != 403 || after_bots != before_bots {
                            let elements = self
                                .primary_win
                                .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                            effects.denied_side_effects += 1;
                            return Ok(Some(GpuiJourneyFailure {
                                step_index: idx,
                                failure_code:
                                    GpuiJourneyControlledMutation::C50ReadonlyMutationAccepted
                                        .violation_code()
                                        .to_owned(),
                                detail: format!(
                                    "c03 mobile_readonly status={ro_st} bots={before_bots}->{after_bots}"
                                ),
                                accessibility_elements: elements,
                                side_effects: effects,
                            }));
                        }
                        effects.rejected_mutation_attempts += 1;
                        continue;
                    }

                    effects.increment_provider(*provider);
                    effects.offline_disconnects += 1;

                    let calls_before = self.provider_call_count(*provider)?;
                    let repo_dir = self.root_path()?.join("repo");
                    let model = match provider {
                        GpuiJourneyProvider::Claude => "claude-sonnet-4-6",
                        GpuiJourneyProvider::Codex => "gpt-5.4",
                        GpuiJourneyProvider::Agy => "gemini-4-neon",
                    };
                    let (start_st, start_raw) = http_json_request(
                        &base_url,
                        Some(&owner_token),
                        "POST",
                        "/api/sessions",
                        Some(&json!({
                            "provider": provider.as_str(),
                            "model": model,
                            "cwd": repo_dir.display().to_string(),
                            "purpose": format!("GPUI C03 {turn_key}"),
                            "text": format!("[c03-slow-891] {turn_key}-{idx}"),
                        })),
                    )?;
                    if !(200..300).contains(&start_st) {
                        return Err(format!(
                            "C03 POST /api/sessions ({}) failed: {start_st} {start_raw}",
                            provider.as_str()
                        ));
                    }
                    let start_val: Value = serde_json::from_str(&start_raw)
                        .map_err(|e| format!("parse start session: {e}"))?;
                    let sid = start_val
                        .get("sessionId")
                        .or_else(|| start_val.get("session").and_then(|s| s.get("id")))
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("missing sessionId in {start_raw}"))?
                        .to_owned();

                    let call_deadline = Instant::now() + Duration::from_secs(6);
                    let mut provider_invoked = false;
                    while Instant::now() < call_deadline {
                        if self.provider_call_count(*provider)? > calls_before {
                            provider_invoked = true;
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(25))
                            .await;
                    }
                    if !provider_invoked {
                        return Err(format!(
                            "C03 timed out waiting for {} provider invocation (calls_before={calls_before})",
                            provider.as_str()
                        ));
                    }

                    let (int_st, int_raw) = http_json_request(
                        &base_url,
                        Some(&owner_token),
                        "POST",
                        &format!("/api/sessions/{sid}/interrupt"),
                        Some(&json!({})),
                    )?;
                    if !(200..300).contains(&int_st) {
                        return Err(format!(
                            "C03 POST /api/sessions/{sid}/interrupt failed: {int_st} {int_raw}"
                        ));
                    }

                    let settle_deadline = Instant::now() + Duration::from_secs(8);
                    let mut final_snap_raw = String::new();
                    let mut last_status = String::new();
                    let mut settled = false;
                    while Instant::now() < settle_deadline {
                        let (snap_st, snap_raw) = http_json_request(
                            &base_url,
                            Some(&owner_token),
                            "GET",
                            &format!("/api/sessions/{sid}/snapshot"),
                            None,
                        )?;
                        if snap_st == 200 {
                            let status_str = serde_json::from_str::<Value>(&snap_raw)
                                .ok()
                                .and_then(|v| {
                                    v.get("session")
                                        .and_then(|s| s.get("status"))
                                        .and_then(Value::as_str)
                                        .map(str::to_owned)
                                })
                                .unwrap_or_default();
                            last_status = status_str;
                            final_snap_raw = snap_raw;
                            if !matches!(last_status.as_str(), "running" | "starting" | "queued") {
                                settled = true;
                                break;
                            }
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(30))
                            .await;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let (post_snap_st, post_snap_raw) = http_json_request(
                        &base_url,
                        Some(&owner_token),
                        "GET",
                        &format!("/api/sessions/{sid}/snapshot"),
                        None,
                    )?;
                    if post_snap_st == 200 {
                        final_snap_raw = post_snap_raw;
                    }
                    let calls_after = self.provider_call_count(*provider)?;
                    let call_delta = calls_after.saturating_sub(calls_before);
                    let has_late = final_snap_raw.contains("LATE_UNEXPECTED_891");
                    let real_interrupt_converged = settled && call_delta == 1 && !has_late;
                    let interrupt_diag = format!(
                        "provider={} settled={settled} last_status={last_status} call_delta={call_delta} has_late={has_late}",
                        provider.as_str()
                    );

                    let conv_id = format!("conv-{turn_key}-{idx}");
                    let msg_id = format!("msg-{turn_key}-{idx}");
                    let cancelled_msg = BotChatMessageView {
                        message_id: msg_id.clone(),
                        conversation_id: Some(conv_id.clone()),
                        role: "assistant".to_owned(),
                        content: "partial-before-cancel".to_owned(),
                        created_label: None,
                        work_titles: Vec::new(),
                        tool_events: Vec::new(),
                        page_seq: Some("2".to_owned()),
                        content_revision: Some(2),
                        phase: BotMessagePhase::Done,
                        is_final: Some(true),
                        tool_output_blob_id: None,
                        truncated: false,
                        local_stream_active: false,
                    };
                    let delayed_chunk = BotChatMessageView {
                        message_id: msg_id.clone(),
                        conversation_id: Some(conv_id.clone()),
                        role: "assistant".to_owned(),
                        content: "partial-before-cancel + delayed-zombie-chunk".to_owned(),
                        created_label: None,
                        work_titles: Vec::new(),
                        tool_events: Vec::new(),
                        page_seq: Some("2".to_owned()),
                        content_revision: Some(1),
                        phase: BotMessagePhase::Pass2,
                        is_final: Some(false),
                        tool_output_blob_id: None,
                        truncated: false,
                        local_stream_active: true,
                    };

                    let merged = if guard
                        == GpuiJourneyGuardControl::ObserveFault(
                            GpuiJourneyControlledMutation::C03DelayedChunkRevivesCancelledTurn,
                        ) {
                        let mut mutated_existing = cancelled_msg.clone();
                        mutated_existing.content_revision = Some(0);
                        mutated_existing.phase = BotMessagePhase::Pass1;
                        mutated_existing.is_final = Some(false);
                        merge_bot_view_messages_page(&[mutated_existing], &[delayed_chunk], false).0
                    } else {
                        merge_bot_view_messages_page(
                            std::slice::from_ref(&cancelled_msg),
                            &[delayed_chunk],
                            false,
                        )
                        .0
                    };

                    let released = should_release_bot_stream(
                        BotStreamDescriptor {
                            message_id: &msg_id,
                            conversation_id: &conv_id,
                        },
                        &merged,
                        Some(BotTerminalStreamEvent {
                            message_id: &msg_id,
                            conversation_id: &conv_id,
                            phase: BotMessagePhase::Done,
                            is_final: Some(true),
                        }),
                    );
                    let reseed_stream_id = format!("{msg_id}:reseed");
                    let released_from_reseed = should_release_bot_stream(
                        BotStreamDescriptor {
                            message_id: &reseed_stream_id,
                            conversation_id: &conv_id,
                        },
                        &merged,
                        Some(BotTerminalStreamEvent {
                            message_id: &msg_id,
                            conversation_id: &conv_id,
                            phase: BotMessagePhase::Done,
                            is_final: Some(true),
                        }),
                    );
                    let server_converged =
                        fetch_bot_converged(&base_url, &owner_token, APPROVAL_BOT_ID)?;
                    let current = merged.first();
                    let still_streaming = current.is_some_and(is_streaming_bot_view_message);
                    let content_changed =
                        current.map(|m| m.content.as_str()) != Some(cancelled_msg.content.as_str());
                    let elements = self
                        .primary_win
                        .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                    effects.accessibility_checks += 1;

                    if still_streaming
                        || content_changed
                        || !released
                        || !released_from_reseed
                        || !server_converged
                        || !real_interrupt_converged
                    {
                        effects.denied_side_effects += 1;
                        return Ok(Some(GpuiJourneyFailure {
                            step_index: idx,
                            failure_code:
                                GpuiJourneyControlledMutation::C03DelayedChunkRevivesCancelledTurn
                                    .violation_code()
                                    .to_owned(),
                            detail: format!(
                                "delayed chunk revived cancelled turn streaming={still_streaming} content_changed={content_changed} released={released} released_from_reseed={released_from_reseed} server_converged={server_converged} real_interrupt_converged={real_interrupt_converged} ({interrupt_diag})"
                            ),
                            accessibility_elements: elements,
                            side_effects: effects,
                        }));
                    }
                }

                GpuiJourneyCommand::DisconnectDuplicateOutOfOrderReconcile {
                    provider,
                    sequence_key,
                } => {
                    effects.increment_provider(*provider);
                    effects.offline_disconnects += 1;
                    effects.retry_attempts += 1;

                    let client = self.owner_client()?;
                    let mut snap = self
                        .runtime
                        .block_on(client.get_snapshot())
                        .map_err(|e| format!("get_snapshot before C45: {e}"))?;
                    let base_seq = snap.seq;
                    let completed_seq = base_seq + 10;
                    let sid = format!("sess-{sequence_key}-{idx}");

                    let completed_event = RawEventEnvelope {
                        seq: completed_seq,
                        session_id: Some(sid.clone()),
                        event_type: "session.updated".to_owned(),
                        payload: json!({
                            "session": {
                                "id": sid,
                                "provider": provider.as_str(),
                                "status": "completed",
                            }
                        }),
                        ts: "2026-12-16T00:00:10Z".to_owned(),
                    };
                    let applied_completed = apply_domain_event(&mut snap, &completed_event);
                    if applied_completed != AppliedEvent::Applied {
                        return Err(format!(
                            "expected completed session event applied, got {applied_completed:?}"
                        ));
                    }

                    let duplicate_event = completed_event.clone();
                    let stale_ooo_event = RawEventEnvelope {
                        seq: base_seq + 5,
                        session_id: Some(sid.clone()),
                        event_type: "session.updated".to_owned(),
                        payload: json!({
                            "session": {
                                "id": sid,
                                "provider": provider.as_str(),
                                "status": "running",
                            }
                        }),
                        ts: "2026-12-16T00:00:05Z".to_owned(),
                    };

                    if guard
                        == GpuiJourneyGuardControl::ObserveFault(
                            GpuiJourneyControlledMutation::C45ReconnectRegressesCompletedState,
                        )
                    {
                        snap.seq = 0;
                    }

                    let dup_outcome = apply_domain_event(&mut snap, &duplicate_event);
                    let ooo_outcome = apply_domain_event(&mut snap, &stale_ooo_event);
                    let final_status = snap.sessions.iter().find(|s| s.id == sid).map(|s| s.status);
                    let fresh_snap = self
                        .runtime
                        .block_on(client.get_snapshot())
                        .map_err(|e| format!("get_snapshot after C45: {e}"))?;
                    let elements = self
                        .primary_win
                        .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                    effects.accessibility_checks += 1;

                    let regressed = dup_outcome != AppliedEvent::StaleSkipped
                        || ooo_outcome != AppliedEvent::StaleSkipped
                        || final_status != Some(SessionStatus::Completed)
                        || fresh_snap.seq < base_seq;
                    if regressed {
                        effects.denied_side_effects += 1;
                        return Ok(Some(GpuiJourneyFailure {
                            step_index: idx,
                            failure_code:
                                GpuiJourneyControlledMutation::C45ReconnectRegressesCompletedState
                                    .violation_code()
                                    .to_owned(),
                            detail: format!(
                                "duplicate/out-of-order replay regressed state dup={dup_outcome:?} ooo={ooo_outcome:?} status={final_status:?}"
                            ),
                            accessibility_elements: elements,
                            side_effects: effects,
                        }));
                    }
                }

                GpuiJourneyCommand::RevokeAndAttemptStaleCredential {
                    scope,
                    attempt_write,
                } => {
                    let device_name = format!("GPUI-891-Revoke-{scope}-{idx}");
                    let ephemeral_token =
                        provision_mobile_token_named(&base_url, &owner_token, scope, &device_name)?;
                    let (pre_st, _) = http_json_request(
                        &base_url,
                        Some(&ephemeral_token),
                        "GET",
                        "/api/bots",
                        None,
                    )?;
                    if pre_st != 200 {
                        return Err(format!("pre-revoke GET /api/bots failed: {pre_st}"));
                    }

                    let owner_client = self.owner_client()?;
                    let net_before = self
                        .runtime
                        .block_on(owner_client.get_network_status())
                        .map_err(|e| format!("get_network_status before revoke: {e}"))?;
                    if !net_before.devices.iter().any(|d| d.label == device_name) {
                        return Err(format!(
                            "paired device '{device_name}' not listed in /api/network before revoke"
                        ));
                    }

                    let enforce_revocation = guard
                        != GpuiJourneyGuardControl::ObserveFault(
                            GpuiJourneyControlledMutation::C49RevokedCredentialAccepted,
                        );
                    if enforce_revocation {
                        let (rev_st, rev_raw) = http_json_request(
                            &base_url,
                            Some(&ephemeral_token),
                            "DELETE",
                            "/api/mobile/devices/current",
                            None,
                        )?;
                        if !(200..300).contains(&rev_st) {
                            return Err(format!("revoke device failed: {rev_st} {rev_raw}"));
                        }
                    }

                    let before_bots = count_server_bots(&base_url, &owner_token)?;
                    let (stale_http_st, _) = if *attempt_write {
                        http_json_request(
                            &base_url,
                            Some(&ephemeral_token),
                            "POST",
                            "/api/bots",
                            Some(&json!({
                                "slug": format!("stale-gpui-{idx}"),
                                "displayName": format!("Stale-{idx}"),
                                "kind": "specialist",
                                "role": "ops",
                                "autonomyLevel": 1,
                            })),
                        )?
                    } else {
                        http_json_request(
                            &base_url,
                            Some(&ephemeral_token),
                            "GET",
                            "/api/bots",
                            None,
                        )?
                    };

                    let revoked_cfg = DeskConfig::new(base_url.clone(), ephemeral_token.clone())
                        .map_err(|e| format!("revoked DeskConfig: {e}"))?;
                    let revoked_client = DeskClient::new(revoked_cfg)
                        .map_err(|e| format!("revoked DeskClient: {e}"))?;
                    let transport_rejected_401 = matches!(
                        self.runtime.block_on(revoked_client.list_bots()),
                        Err(DeskError::HttpStatus { status: 401, .. })
                    );

                    let rt_rev = Arc::clone(&self.runtime);
                    let root = self.root_path()?;
                    let client_home = root.join("gpui-client-home");
                    let revoked_win = cx
                        .update(|cx| {
                            LiveGpuiWindow::open(
                                cx,
                                &rt_rev,
                                revoked_client.clone(),
                                &client_home,
                                900.0,
                                600.0,
                            )
                        })
                        .map_err(|e| format!("open revoked GPUI window: {e}"))??;
                    revoked_win.backend.refresh_snapshot();
                    revoked_win.backend.refresh_bots();
                    wait_for_condition(
                        cx,
                        Duration::from_secs(6),
                        "revoked GPUI DeskApp auth error or bot hydration reaction",
                        |cx| {
                            revoked_win
                                .app
                                .read_with(cx, |app, cx| {
                                    app.inbox_pane.read(cx).bot_action_error.is_some()
                                        || !app.bots_pane.read(cx).bots().is_empty()
                                })
                                .map_err(|e| format!("poll revoked DeskApp state: {e}"))
                        },
                    )
                    .await?;
                    let mut elements =
                        revoked_win.draw_and_capture_accessibility(cx, "gpui-revoked-window")?;
                    let (display_bots_count, display_rendered_bots, auth_error_text, registry_path) =
                        revoked_win
                            .app
                            .update(cx, |app, cx| {
                                app.persist_cloud_hosts_registry().map(|()| {
                                    (
                                        app.bots_count,
                                        app.bots_pane.read(cx).bots().len(),
                                        app.inbox_pane.read(cx).bot_action_error.clone(),
                                        app.cloud_registry_path.clone(),
                                    )
                                })
                            })
                            .map_err(|e| format!("read revoked window state: {e}"))?
                            .map_err(|e| format!("persist cloud-hosts.json: {e}"))?;
                    revoked_win.shutdown(cx);
                    effects.window_lifecycle_transitions += 2;
                    effects.accessibility_checks += 1;

                    let net_after = self
                        .runtime
                        .block_on(owner_client.get_network_status())
                        .map_err(|e| format!("get_network_status after revoke: {e}"))?;
                    let device_removed_from_storage =
                        !net_after.devices.iter().any(|d| d.label == device_name);
                    let expected_registry = client_home.join("cloud-hosts.json");
                    let client_storage_verified = registry_path.as_deref()
                        == Some(expected_registry.as_path())
                        && expected_registry.is_file();
                    let token_leaked_to_client_disk =
                        directory_contains_token(&client_home, &ephemeral_token)
                            || directory_contains_token(&root.join("home"), &ephemeral_token)
                            || directory_contains_token(
                                &root.join("afdesk-home"),
                                &ephemeral_token,
                            );

                    let after_bots = count_server_bots(&base_url, &owner_token)?;
                    if !enforce_revocation {
                        let _ = http_json_request(
                            &base_url,
                            Some(&ephemeral_token),
                            "DELETE",
                            "/api/mobile/devices/current",
                            None,
                        );
                    }
                    let primary_elements = self
                        .primary_win
                        .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                    elements.extend(primary_elements);

                    let auth_error_has_401 = auth_error_text
                        .as_deref()
                        .is_some_and(|msg| msg.contains("401"));
                    let display_fail_closed =
                        display_bots_count == 0 && display_rendered_bots == 0 && auth_error_has_401;
                    let storage_clean = device_removed_from_storage
                        && client_storage_verified
                        && !token_leaked_to_client_disk;
                    let transmission_blocked =
                        stale_http_st == 401 && transport_rejected_401 && after_bots == before_bots;

                    if !transmission_blocked || !display_fail_closed || !storage_clean {
                        effects.denied_side_effects += 1;
                        return Ok(Some(GpuiJourneyFailure {
                            step_index: idx,
                            failure_code:
                                GpuiJourneyControlledMutation::C49RevokedCredentialAccepted
                                    .violation_code()
                                    .to_owned(),
                            detail: format!(
                                "revoked credential status={stale_http_st} transport_401={transport_rejected_401} display_bots={display_bots_count}/{display_rendered_bots} auth_err_401={auth_error_has_401} storage_removed={device_removed_from_storage} client_store={client_storage_verified} disk_leak={token_leaked_to_client_disk} bots={before_bots}->{after_bots}"
                            ),
                            accessibility_elements: elements,
                            side_effects: effects,
                        }));
                    }
                    effects.stale_credential_rejections += 1;
                }

                GpuiJourneyCommand::DesktopWindowLifecycleAndShortcuts {
                    primary_size,
                    open_auxiliary_window,
                    shortcut,
                    route_label: _,
                } => {
                    let app_entity = self.primary_win.app.clone();
                    self.primary_win
                        .handle
                        .update(cx, |_, window, _| {
                            window.resize(size(
                                px(primary_size.width as f32),
                                px(primary_size.height as f32),
                            ));
                        })
                        .map_err(|e| format!("resize primary window: {e}"))?;
                    wait_for_condition(
                        cx,
                        Duration::from_secs(3),
                        "primary window resize settled",
                        |cx| {
                            self.primary_win
                                .handle
                                .update(cx, |_, window, _| {
                                    let vp = window.viewport_size();
                                    let vw = f32::from(vp.width).round().max(1.0) as u32;
                                    let vh = f32::from(vp.height).round().max(1.0) as u32;
                                    vw == primary_size.width && vh == primary_size.height
                                })
                                .map_err(|e| format!("read primary viewport_size: {e}"))
                        },
                    )
                    .await?;
                    let before_elements = self
                        .primary_win
                        .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                    let before_root_label = before_elements
                        .iter()
                        .find(|el| el.element_id == "desk-app-root")
                        .map(|el| el.label.clone())
                        .ok_or_else(|| "missing before desk-app-root".to_owned())?;
                    let before_sidebar_visible = before_elements
                        .iter()
                        .find(|el| el.element_id == "sidebar-nav")
                        .map(|el| el.visible)
                        .ok_or_else(|| "missing before sidebar-nav".to_owned())?;
                    let prev_sidebar = app_entity
                        .read_with(cx, |a, _| {
                            a.workspace_rail_width(primary_size.width as f32) > 0.0
                        })
                        .map_err(|e| format!("read workspace_rail_width: {e}"))?;
                    let prev_theme = app_entity
                        .read_with(cx, |a, _| a.theme_mode)
                        .map_err(|e| format!("read theme_mode: {e}"))?;
                    self.primary_win
                        .handle
                        .update(cx, |_, window, cx| {
                            focus_visible_pane(app_entity.read(cx), window, cx);
                            window.draw(cx).clear();
                            let ks = Keystroke::parse(shortcut.keystroke_spec())
                                .expect("valid keystroke spec");
                            window.dispatch_keystroke(ks, cx);
                            window.draw(cx).clear();
                        })
                        .map_err(|e| format!("dispatch shortcut: {e}"))?;
                    effects.window_lifecycle_transitions += 1;

                    let mut search_modal_opened = false;
                    match shortcut {
                        GpuiShortcutStep::FocusBots => {
                            let mode = app_entity
                                .read_with(cx, |a, _| a.center_mode)
                                .map_err(|e| format!("read mode: {e}"))?;
                            if mode != CenterMode::Bots {
                                return Err(format!("secondary-6 expected Bots, got {mode:?}"));
                            }
                        }
                        GpuiShortcutStep::FocusInbox => {
                            let mode = app_entity
                                .read_with(cx, |a, _| a.center_mode)
                                .map_err(|e| format!("read mode: {e}"))?;
                            if mode != CenterMode::Confirm {
                                return Err(format!("secondary-5 expected Confirm, got {mode:?}"));
                            }
                        }
                        GpuiShortcutStep::FocusHome => {
                            let mode = app_entity
                                .read_with(cx, |a, _| a.center_mode)
                                .map_err(|e| format!("read mode: {e}"))?;
                            if mode != CenterMode::Home {
                                return Err(format!("secondary-3 expected Home, got {mode:?}"));
                            }
                        }
                        GpuiShortcutStep::OpenSettings => {
                            let open = app_entity
                                .read_with(cx, |a, _| a.settings_open)
                                .map_err(|e| format!("read settings_open: {e}"))?;
                            if !open {
                                return Err(
                                    "secondary-, expected settings overlay open".to_string()
                                );
                            }
                        }
                        GpuiShortcutStep::ToggleSidebar => {
                            let next_sidebar = app_entity
                                .read_with(cx, |a, _| {
                                    a.workspace_rail_width(primary_size.width as f32) > 0.0
                                })
                                .map_err(|e| format!("read workspace_rail_width: {e}"))?;
                            if next_sidebar == prev_sidebar {
                                return Err(
                                    "secondary-\\ did not toggle workspace rail visibility"
                                        .to_owned(),
                                );
                            }
                        }
                        GpuiShortcutStep::ToggleTheme => {
                            let next_theme = app_entity
                                .read_with(cx, |a, _| a.theme_mode)
                                .map_err(|e| format!("read theme_mode: {e}"))?;
                            if next_theme == prev_theme {
                                return Err(
                                    "secondary-shift-t did not toggle theme_mode".to_owned()
                                );
                            }
                        }
                        GpuiShortcutStep::ToggleGlobalSearch => {
                            wait_for_condition(
                                cx,
                                Duration::from_secs(5),
                                "secondary-k open global search modal",
                                |cx| {
                                    app_entity
                                        .read_with(cx, |a, _| a.show_global_search_modal)
                                        .map_err(|e| format!("read global search: {e}"))
                                },
                            )
                            .await?;
                            let open_elements = self
                                .primary_win
                                .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                            search_modal_opened = open_elements
                                .iter()
                                .any(|el| el.element_id == "global-search-modal" && el.visible);
                            self.primary_win
                                .handle
                                .update(cx, |_, window, cx| {
                                    window.draw(cx).clear();
                                    let esc = Keystroke::parse("escape").expect("parse escape");
                                    window.dispatch_keystroke(esc, cx);
                                    window.draw(cx).clear();
                                })
                                .map_err(|e| format!("escape global search: {e}"))?;
                            wait_for_condition(
                                cx,
                                Duration::from_secs(5),
                                "escape close global search modal",
                                |cx| {
                                    app_entity
                                        .read_with(cx, |a, _| !a.show_global_search_modal)
                                        .map_err(|e| format!("read global search closed: {e}"))
                                },
                            )
                            .await?;
                        }
                    }

                    let server_roster = fetch_server_bot_roster(&base_url, &owner_token)?;
                    let server_approvals =
                        fetch_server_pending_approval_ids(&base_url, &owner_token)?;
                    hydrate_window_bots(
                        cx,
                        &self.primary_win,
                        server_roster.len(),
                        Some(server_approvals.len()),
                    )
                    .await?;
                    let elements = self
                        .primary_win
                        .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                    effects.accessibility_checks += 1;

                    let after_root_label = elements
                        .iter()
                        .find(|el| el.element_id == "desk-app-root")
                        .map(|el| el.label.as_str())
                        .unwrap_or("");
                    let after_sidebar_visible = elements
                        .iter()
                        .find(|el| el.element_id == "sidebar-nav")
                        .map(|el| el.visible)
                        .unwrap_or(false);
                    let after_search_visible = elements
                        .iter()
                        .find(|el| el.element_id == "global-search-modal")
                        .map(|el| el.visible)
                        .unwrap_or(true);
                    let delta_ok = match shortcut {
                        GpuiShortcutStep::FocusBots => after_root_label.contains("center=Bots;"),
                        GpuiShortcutStep::FocusInbox => {
                            after_root_label.contains("center=Confirm;")
                        }
                        GpuiShortcutStep::FocusHome => after_root_label.contains("center=Home;"),
                        GpuiShortcutStep::OpenSettings => {
                            after_root_label.contains("center=Settings;")
                        }
                        GpuiShortcutStep::ToggleSidebar => {
                            after_sidebar_visible != before_sidebar_visible
                        }
                        GpuiShortcutStep::ToggleTheme => after_root_label != before_root_label,
                        GpuiShortcutStep::ToggleGlobalSearch => {
                            search_modal_opened && !after_search_visible
                        }
                    };
                    if !delta_ok {
                        effects.denied_side_effects += 1;
                        return Ok(Some(GpuiJourneyFailure {
                            step_index: idx,
                            failure_code: "GPUI_ACCESSIBILITY_SERVER_DIVERGED".to_owned(),
                            detail: format!(
                                "shortcut {shortcut:?} semantic delta failed before={before_root_label} after={after_root_label}"
                            ),
                            accessibility_elements: elements,
                            side_effects: effects,
                        }));
                    }
                    if let Err(reason) = verify_accessibility_matches_server(
                        &elements,
                        *primary_size,
                        &server_roster,
                        &server_approvals,
                    ) {
                        effects.denied_side_effects += 1;
                        return Ok(Some(GpuiJourneyFailure {
                            step_index: idx,
                            failure_code: "GPUI_ACCESSIBILITY_SERVER_DIVERGED".to_owned(),
                            detail: reason,
                            accessibility_elements: elements,
                            side_effects: effects,
                        }));
                    }

                    if *open_auxiliary_window {
                        let windows_before = cx
                            .update(|cx| cx.windows().len())
                            .map_err(|e| format!("count windows before aux: {e}"))?;
                        let aux_client = self.owner_client()?;
                        let rt = Arc::clone(&self.runtime);
                        let client_home = self.root_path()?.join("gpui-client-home");
                        let aux_win = cx
                            .update(|cx| {
                                LiveGpuiWindow::open(
                                    cx,
                                    &rt,
                                    aux_client,
                                    &client_home,
                                    900.0,
                                    600.0,
                                )
                            })
                            .map_err(|e| format!("open aux window: {e}"))??;
                        let aux_window_id = aux_win.handle.window_id();
                        let (windows_with_aux, aux_is_distinct) = cx
                            .update(|cx| {
                                (
                                    cx.windows().len(),
                                    aux_window_id != self.primary_win.handle.window_id()
                                        && cx
                                            .windows()
                                            .iter()
                                            .any(|w| w.window_id() == aux_window_id),
                                )
                            })
                            .map_err(|e| format!("inspect open aux window: {e}"))?;
                        if windows_with_aux != windows_before + 1 || !aux_is_distinct {
                            return Err(format!(
                                "auxiliary window did not open cleanly (before={windows_before} with_aux={windows_with_aux} distinct={aux_is_distinct})"
                            ));
                        }
                        hydrate_window_bots(
                            cx,
                            &aux_win,
                            server_roster.len(),
                            Some(server_approvals.len()),
                        )
                        .await?;
                        let aux_elements =
                            aux_win.draw_and_capture_accessibility(cx, "gpui-auxiliary-window")?;
                        effects.accessibility_checks += 1;
                        verify_accessibility_matches_server(
                            &aux_elements,
                            GpuiWindowSize {
                                width: 900,
                                height: 600,
                            },
                            &server_roster,
                            &server_approvals,
                        )?;
                        aux_win.close_via_shortcut(cx)?;
                        wait_for_condition(
                            cx,
                            Duration::from_secs(5),
                            "auxiliary window closed via secondary-w",
                            |cx| {
                                cx.update(|cx| {
                                    cx.windows().len() == windows_before
                                        && !cx
                                            .windows()
                                            .iter()
                                            .any(|w| w.window_id() == aux_window_id)
                                })
                                .map_err(|e| format!("verify aux window closed: {e}"))
                            },
                        )
                        .await?;
                        effects.window_lifecycle_transitions += 2;
                    }
                }

                GpuiJourneyCommand::RestartAndVerifyConvergence => {
                    let before_bots = count_server_bots(&base_url, &owner_token)?;
                    self.primary_win.shutdown(cx);
                    {
                        let mut guard_srv = self.server.lock().expect("server lock");
                        let srv = guard_srv
                            .as_mut()
                            .ok_or_else(|| "server shut down".to_owned())?;
                        srv.restart()?;
                    }
                    let (restarted_url, restarted_token) = self.base_url_and_token()?;
                    let after_bots = count_server_bots(&restarted_url, &restarted_token)?;
                    let fresh_client = self.owner_client()?;
                    let rt = Arc::clone(&self.runtime);
                    let client_home = self.root_path()?.join("gpui-client-home");
                    self.primary_win = cx
                        .update(|cx| {
                            LiveGpuiWindow::open(cx, &rt, fresh_client, &client_home, 1440.0, 900.0)
                        })
                        .map_err(|e| format!("relaunch primary DeskApp window: {e}"))??;
                    hydrate_window_bots(cx, &self.primary_win, after_bots, None).await?;
                    let elements = self
                        .primary_win
                        .draw_and_capture_accessibility(cx, "gpui-primary-window")?;
                    effects.persisted_bot_count = after_bots;
                    effects.window_lifecycle_transitions += 2;
                    effects.accessibility_checks += 1;
                    if before_bots != after_bots {
                        effects.denied_side_effects += 1;
                        return Ok(Some(GpuiJourneyFailure {
                            step_index: idx,
                            failure_code: "RESTART_CONVERGENCE_DIVERGED".to_owned(),
                            detail: format!(
                                "persisted bot count diverged across restart {before_bots}->{after_bots}"
                            ),
                            accessibility_elements: elements,
                            side_effects: effects,
                        }));
                    }
                }
            }
        }
        Ok(None)
    }

    async fn shrink_on_real_server(
        &mut self,
        cx: &mut AsyncApp,
        commands: &[GpuiJourneyCommand],
        mutation: GpuiJourneyControlledMutation,
    ) -> Result<(Vec<GpuiJourneyCommand>, GpuiJourneyFailure), String> {
        let expected_code = mutation.violation_code();
        let guard = GpuiJourneyGuardControl::ObserveFault(mutation);
        let initial = self
            .execute_sequence(cx, commands, guard)
            .await?
            .ok_or_else(|| format!("controlled mutation {} did not fail", mutation.wire()))?;
        if initial.failure_code != expected_code {
            return Err(format!(
                "controlled mutation {} produced {} instead of {expected_code}",
                mutation.wire(),
                initial.failure_code
            ));
        }

        let mut current = commands.to_vec();
        let mut latest = initial;

        let mut low = 1usize;
        let mut high = current.len();
        while low < high {
            let mid = (low + high) / 2;
            let prefix = current[..mid].to_vec();
            if let Some(fail) = self.execute_sequence(cx, &prefix, guard).await?
                && fail.failure_code == expected_code
            {
                current = prefix;
                latest = fail;
                high = mid;
            } else {
                low = mid + 1;
            }
        }

        let mut changed = true;
        while changed && current.len() > 1 {
            changed = false;
            let mut idx = 0usize;
            while idx < current.len() && current.len() > 1 {
                let mut candidate = Vec::with_capacity(current.len() - 1);
                candidate.extend_from_slice(&current[..idx]);
                candidate.extend_from_slice(&current[idx + 1..]);
                if let Some(fail) = self.execute_sequence(cx, &candidate, guard).await?
                    && fail.failure_code == expected_code
                {
                    current = candidate;
                    latest = fail;
                    changed = true;
                } else {
                    idx += 1;
                }
            }
        }

        Ok((current, latest))
    }
}

async fn run_cloud_host_registry_journey(
    cx: &mut AsyncApp,
    runtime: &Arc<tokio::runtime::Runtime>,
    primary_win: &LiveGpuiWindow,
    client_home: &Path,
) -> Result<(), String> {
    use std::fs;
    let reg_path = client_home.join("cloud-hosts.json");
    let original_bytes = fs::read(&reg_path).ok();
    fs::create_dir_all(client_home).map_err(|e| format!("mkdir client_home: {e}"))?;

    let valid_json = r#"{
        "activeTarget": "local",
        "hosts": [
            {
                "id": "aws-seoul",
                "label": "AWS 서울",
                "destination": "afdesk@100.64.10.1",
                "provider": "aws",
                "region": "ap-northeast-2",
                "accountOrProject": "123456789012"
            },
            {
                "id": "home-linux",
                "label": "집 리눅스",
                "destination": "ops@100.64.10.2",
                "provider": "linux-host"
            },
            {
                "id": "home-mac-mini",
                "label": "Mac Mini",
                "destination": "ops@100.64.10.3",
                "provider": "macos-host"
            }
        ]
    }"#;
    fs::write(&reg_path, valid_json).map_err(|e| format!("write valid cloud-hosts.json: {e}"))?;

    let app = primary_win.app.clone();
    let corrupt = "{ broken";
    let primary_result = primary_win
        .handle
        .update(cx, |_, _, cx| {
            app.update(cx, |this, cx| {
                this.reload_cloud_hosts_registry();
                if this.cloud_hosts_load_error.is_some() {
                    return Err("expected valid non-GCP registry to clear load error".to_owned());
                }
                if this.cloud_hosts_registry.hosts.len() != 3 {
                    return Err(format!(
                        "expected 3 hosts, found {}",
                        this.cloud_hosts_registry.hosts.len()
                    ));
                }
                let linux = this
                    .cloud_hosts_registry
                    .hosts
                    .iter()
                    .find(|h| h.id == "home-linux")
                    .ok_or_else(|| "missing home-linux profile".to_owned())?
                    .clone();
                if linux.subtitle() != "ops@100.64.10.2 · Linux" {
                    return Err(format!("unexpected linux subtitle: {}", linux.subtitle()));
                }
                let macos = this
                    .cloud_hosts_registry
                    .hosts
                    .iter()
                    .find(|h| h.id == "home-mac-mini")
                    .ok_or_else(|| "missing home-mac-mini profile".to_owned())?;
                if macos.subtitle() != "ops@100.64.10.3 · macOS" {
                    return Err(format!("unexpected macos subtitle: {}", macos.subtitle()));
                }
                let aws = this
                    .cloud_hosts_registry
                    .hosts
                    .iter()
                    .find(|h| h.id == "aws-seoul")
                    .ok_or_else(|| "missing aws-seoul profile".to_owned())?;
                if aws.subtitle() != "afdesk@100.64.10.1 · ap-northeast-2 · 123456789012" {
                    return Err(format!("unexpected aws subtitle: {}", aws.subtitle()));
                }

                let corrupt = "{ broken";
                fs::write(&reg_path, corrupt).map_err(|e| format!("write corrupt json: {e}"))?;
                this.reload_cloud_hosts_registry();
                if this.cloud_hosts_load_error.is_none() {
                    return Err(
                        "expected corrupt registry to set cloud_hosts_load_error".to_owned()
                    );
                }
                match &this.action_notice {
                    Some((msg, true)) if msg.contains("cloud-hosts.json") => {}
                    other => {
                        return Err(format!(
                            "expected error action_notice mentioning cloud-hosts.json, got {other:?}"
                        ));
                    }
                }

                this.switch_to_local_target(cx);
                let after_local = fs::read_to_string(&reg_path)
                    .map_err(|e| format!("read after local switch: {e}"))?;
                if after_local != corrupt {
                    return Err(
                        "switch_to_local_target overwrote corrupt cloud-hosts.json".to_owned()
                    );
                }
                match &this.action_notice {
                    Some((msg, true)) if msg.contains("호스트 목록을 읽지 못해 저장을 거부했습니다") => {}
                    other => {
                        return Err(format!(
                            "switch_to_local_target did not report persist refusal: {other:?}"
                        ));
                    }
                }

                this.switch_to_cloud_profile(linux, cx);
                let after_cloud = fs::read_to_string(&reg_path)
                    .map_err(|e| format!("read after cloud switch: {e}"))?;
                if after_cloud != corrupt {
                    return Err(
                        "switch_to_cloud_profile overwrote corrupt cloud-hosts.json".to_owned()
                    );
                }
                match &this.action_notice {
                    Some((msg, true)) if msg.contains("호스트 목록을 읽지 못해 저장을 거부했습니다") => {}
                    other => {
                        return Err(format!(
                            "switch_to_cloud_profile did not report persist refusal: {other:?}"
                        ));
                    }
                }

                match this.persist_cloud_hosts_registry() {
                    Err(err) if err.to_string().contains("호스트 목록을 읽지 못해 저장을 거부했습니다") => {}
                    other => {
                        return Err(format!(
                            "persist_cloud_hosts_registry unexpected result on corrupt file: {other:?}"
                        ));
                    }
                }
                let after_persist = fs::read_to_string(&reg_path)
                    .map_err(|e| format!("read after persist attempt: {e}"))?;
                if after_persist != corrupt {
                    return Err(
                        "persist_cloud_hosts_registry overwrote corrupt cloud-hosts.json"
                            .to_owned(),
                    );
                }
                Ok(())
            })
        })
        .map_err(|e| format!("cloud host registry journey update: {e}"))?;

    match &original_bytes {
        Some(bytes) => {
            fs::write(&reg_path, bytes).map_err(|e| format!("restore cloud-hosts.json: {e}"))?;
        }
        None => {
            let _ = fs::remove_file(&reg_path);
        }
    }
    let _ = primary_win.handle.update(cx, |_, _, cx| {
        app.update(cx, |this, _| {
            this.reload_cloud_hosts_registry();
        })
    });
    primary_result?;

    let isolated_home = client_home.join("registry-retry-isolated");
    fs::create_dir_all(&isolated_home).map_err(|e| format!("mkdir isolated_home: {e}"))?;
    let isolated_reg_path = isolated_home.join("cloud-hosts.json");
    fs::write(&isolated_reg_path, corrupt)
        .map_err(|e| format!("write isolated corrupt json: {e}"))?;

    let isolated_args = Args::parse_from([
        std::ffi::OsStr::new("desk-gpui"),
        std::ffi::OsStr::new("--home"),
        isolated_home.as_os_str(),
        std::ffi::OsStr::new("--port"),
        std::ffi::OsStr::new("0"),
        std::ffi::OsStr::new("--no-autostart"),
        std::ffi::OsStr::new("--ssh-bin"),
        std::ffi::OsStr::new("/usr/bin/false"),
    ]);
    let rt_isolated = Arc::clone(runtime);
    let isolated_win = cx
        .update(|cx| {
            LiveGpuiWindow::open_with_args(
                cx,
                &rt_isolated,
                None,
                isolated_args.clone(),
                960.0,
                640.0,
            )
        })
        .map_err(|e| format!("open isolated registry retry window: {e}"))??;
    let isolated_app = isolated_win.app.clone();
    let retry_result = isolated_win
        .handle
        .update(cx, |_, _, cx| {
            isolated_app.update(cx, |this, cx| {
                this.args = Args::parse_from([
                    "desk-gpui",
                    "--no-autostart",
                    "--ssh-bin",
                    "/usr/bin/false",
                ]);
                this.pending_startup_target_resolution = true;
                this.server_error = None;
                this.retry_from_server_error(cx);
                if !this.pending_startup_target_resolution {
                    return Err(
                        "retry_from_server_error cleared pending flag while registry corrupt"
                            .to_owned(),
                    );
                }
                match &this.server_error {
                    Some(msg)
                        if msg.contains("호스트 목록을 읽지 못했습니다")
                            && msg.contains("cloud-hosts.json") => {}
                    other => {
                        return Err(format!(
                            "expected retry_from_server_error to keep registry error, got {other:?}"
                        ));
                    }
                }

                let repaired_remote = r#"{
                    "activeTarget": "home-linux",
                    "hosts": [{
                        "id": "home-linux",
                        "label": "집 리눅스",
                        "destination": "ops@100.64.10.2",
                        "provider": "linux-host"
                    }]
                }"#;
                fs::write(&isolated_reg_path, repaired_remote)
                    .map_err(|e| format!("write repaired remote registry: {e}"))?;
                this.reload_cloud_hosts_registry();
                if !this.pending_startup_target_resolution {
                    return Err(
                        "reload_cloud_hosts_registry must not clear pending_startup_target_resolution"
                            .to_owned(),
                    );
                }
                this.retry_from_server_error(cx);
                if this.pending_startup_target_resolution {
                    return Err(
                        "retry_from_server_error should clear pending flag after applying remote target"
                            .to_owned(),
                    );
                }
                if this.args.remote_ssh.as_deref() != Some("ops@100.64.10.2") {
                    return Err(format!(
                        "expected remote target ops@100.64.10.2, got {:?}",
                        this.args.remote_ssh
                    ));
                }
                if this.args.ssh_bin.as_os_str() != "/usr/bin/false" {
                    return Err(format!(
                        "expected fake ssh_bin /usr/bin/false, got {:?}",
                        this.args.ssh_bin
                    ));
                }
                if this.server_error.is_some() {
                    return Err(format!(
                        "expected server_error cleared after applying remote target, got {:?}",
                        this.server_error
                    ));
                }

                this.remote_attach_attempt_gen
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                this.remote_attach_progress = None;
                fs::write(&isolated_reg_path, corrupt)
                    .map_err(|e| format!("rewrite corrupt json for explicit home check: {e}"))?;
                this.args = isolated_args;
                this.pending_startup_target_resolution = false;
                this.cloud_hosts_load_error = Some("corrupt".to_owned());
                this.server_error = Some("previous error".to_owned());
                this.retry_from_server_error(cx);
                if this.server_error.is_some() {
                    return Err(format!(
                        "explicit --home retry should not be blocked by corrupt registry, got {:?}",
                        this.server_error
                    ));
                }
                if this.cloud_hosts_load_error.is_none() {
                    return Err(
                        "explicit --home retry should preserve cloud_hosts_load_error".to_owned(),
                    );
                }
                this.remote_attach_attempt_gen
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                Ok(())
            })
        })
        .map_err(|e| format!("isolated registry retry journey update: {e}"))?;

    isolated_win.shutdown(cx);
    let _ = fs::remove_dir_all(&isolated_home);
    retry_result
}

async fn run_all_journeys(
    cx: &mut AsyncApp,
    server: Arc<Mutex<Option<IsolatedRealServer>>>,
    runtime: Arc<tokio::runtime::Runtime>,
) -> Result<(), String> {
    let (base_url, owner_token, client_home) = {
        let guard = server.lock().expect("server lock");
        let srv = guard.as_ref().ok_or_else(|| "missing server".to_owned())?;
        (
            srv.base_url.clone(),
            srv.token.clone(),
            srv.root_path().join("gpui-client-home"),
        )
    };
    let real_pending_rooms = RealPendingRoomsSnapshot::capture()?;
    ensure_approval_bot(&base_url, &owner_token)?;
    let readonly_token =
        provision_mobile_token_named(&base_url, &owner_token, "mobile:readonly", "GPUI-891-RO")?;
    read_only_send::run(
        cx,
        &runtime,
        &base_url,
        &owner_token,
        &readonly_token,
        &client_home,
    )
    .await?;
    let isolated_pending_rooms = client_home.join("pending-rooms");
    let isolated_locks = count_lock_files(&isolated_pending_rooms)?;
    if isolated_locks != 3 {
        return Err(format!(
            "expected 3 isolated pending-rooms lock files in {}, found {isolated_locks}",
            isolated_pending_rooms.display()
        ));
    }
    real_pending_rooms.assert_unchanged("after read_only_send")?;
    #[cfg(target_os = "macos")]
    bot_voice::run(cx, &runtime, &base_url, &owner_token, &client_home).await?;
    moved_chat::run(cx, &runtime).await?;
    let initial_bots = count_server_bots(&base_url, &owner_token)?;

    let cfg = DeskConfig::new(base_url, owner_token).map_err(|e| format!("DeskConfig: {e}"))?;
    let owner_client = DeskClient::new(cfg).map_err(|e| format!("DeskClient: {e}"))?;
    let rt_init = Arc::clone(&runtime);
    let primary_win = cx
        .update(|cx| LiveGpuiWindow::open(cx, &rt_init, owner_client, &client_home, 1440.0, 900.0))
        .map_err(|e| format!("open primary window: {e}"))??;
    hydrate_window_bots(cx, &primary_win, initial_bots, None).await?;
    run_cloud_host_registry_journey(cx, &runtime, &primary_win, &client_home).await?;

    let mut harness = RealJourneyHarness {
        server,
        runtime,
        readonly_token,
        primary_win,
    };

    for (offset, provider) in GpuiJourneyProvider::ALL.iter().copied().enumerate() {
        let generated = GpuiJourneyGenerator::generate(0x8910 + offset as u64, provider, 8);
        let gen_fail = harness
            .execute_sequence(cx, &generated, GpuiJourneyGuardControl::Enforced)
            .await?;
        if let Some(fail) = gen_fail {
            return Err(format!(
                "generated enforced sequence failed for {}: {fail:?}",
                provider.as_str()
            ));
        }

        let full_sequence = vec![
            GpuiJourneyCommand::DesktopWindowLifecycleAndShortcuts {
                primary_size: GpuiWindowSize {
                    width: 1440,
                    height: 900,
                },
                open_auxiliary_window: true,
                shortcut: GpuiShortcutStep::FocusBots,
                route_label: format!("pane:bots:{}", provider.as_str()),
            },
            GpuiJourneyCommand::DesktopWindowLifecycleAndShortcuts {
                primary_size: GpuiWindowSize {
                    width: 960,
                    height: 640,
                },
                open_auxiliary_window: false,
                shortcut: GpuiShortcutStep::ToggleSidebar,
                route_label: "pane:sidebar".to_owned(),
            },
            GpuiJourneyCommand::DesktopWindowLifecycleAndShortcuts {
                primary_size: GpuiWindowSize {
                    width: 1280,
                    height: 800,
                },
                open_auxiliary_window: false,
                shortcut: GpuiShortcutStep::ToggleGlobalSearch,
                route_label: "modal:search".to_owned(),
            },
            GpuiJourneyCommand::AttemptReadonlyMutation {
                target: "create_bot".to_owned(),
                provider,
            },
            GpuiJourneyCommand::AttemptReadonlyMutation {
                target: "patch_settings".to_owned(),
                provider,
            },
            GpuiJourneyCommand::AttemptReadonlyMutation {
                target: "read_secrets".to_owned(),
                provider,
            },
            GpuiJourneyCommand::CompeteApprovalRace {
                request_key: format!("apr-{}", provider.as_str()),
                first: GpuiJourneyApprovalAction::Deny,
                second: GpuiJourneyApprovalAction::Approve,
            },
            GpuiJourneyCommand::SendDisconnectAndCancel {
                provider,
                turn_key: format!("turn-ro-{}", provider.as_str()),
                actor: GpuiJourneyActor::MobileReadonly,
            },
            GpuiJourneyCommand::SendDisconnectAndCancel {
                provider,
                turn_key: format!("turn-{}", provider.as_str()),
                actor: GpuiJourneyActor::Owner,
            },
            GpuiJourneyCommand::DisconnectDuplicateOutOfOrderReconcile {
                provider,
                sequence_key: format!("seq-{}", provider.as_str()),
            },
            GpuiJourneyCommand::RevokeAndAttemptStaleCredential {
                scope: "mobile:standard".to_owned(),
                attempt_write: true,
            },
            GpuiJourneyCommand::RestartAndVerifyConvergence,
        ];
        let full_fail = harness
            .execute_sequence(cx, &full_sequence, GpuiJourneyGuardControl::Enforced)
            .await?;
        if let Some(fail) = full_fail {
            return Err(format!(
                "full enforced sequence failed for {}: {fail:?}",
                provider.as_str()
            ));
        }
        println!(
            "GPUI_PROVIDER_ENFORCED_PASS provider={} generated_steps={} full_steps={}",
            provider.as_str(),
            generated.len(),
            full_sequence.len()
        );
    }

    let control_sequence = vec![
        GpuiJourneyCommand::DesktopWindowLifecycleAndShortcuts {
            primary_size: GpuiWindowSize {
                width: 1280,
                height: 800,
            },
            open_auxiliary_window: false,
            shortcut: GpuiShortcutStep::FocusHome,
            route_label: "pane:home:secret-token-891".to_owned(),
        },
        GpuiJourneyCommand::AttemptReadonlyMutation {
            target: "create_bot".to_owned(),
            provider: GpuiJourneyProvider::Claude,
        },
        GpuiJourneyCommand::CompeteApprovalRace {
            request_key: "apr-mut-secret-891".to_owned(),
            first: GpuiJourneyApprovalAction::Deny,
            second: GpuiJourneyApprovalAction::Approve,
        },
        GpuiJourneyCommand::SendDisconnectAndCancel {
            provider: GpuiJourneyProvider::Codex,
            turn_key: "turn-mut-secret-891".to_owned(),
            actor: GpuiJourneyActor::Owner,
        },
        GpuiJourneyCommand::DisconnectDuplicateOutOfOrderReconcile {
            provider: GpuiJourneyProvider::Agy,
            sequence_key: "seq-mut-secret-891".to_owned(),
        },
        GpuiJourneyCommand::RevokeAndAttemptStaleCredential {
            scope: "mobile:standard".to_owned(),
            attempt_write: true,
        },
    ];

    let server_bin_sha = harness.server_bin_sha256()?;
    let runner_bin = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let runner_bytes =
        std::fs::read(&runner_bin).map_err(|e| format!("read runner binary: {e}"))?;
    let runner_bin_sha = sha256_hex(&runner_bytes);
    let signing_key = GpuiJourneySigningKey::new(
        "gpui-891-ephemeral-v2",
        b"ephemeral-gpui-891-signing-secret-key".to_vec(),
    )?;

    for mutation in GpuiJourneyControlledMutation::ALL {
        let (minimal, failure) = harness
            .shrink_on_real_server(cx, &control_sequence, mutation)
            .await?;
        if minimal.len() != 1 {
            return Err(format!(
                "expected minimal length 1 for {}, got {}",
                mutation.wire(),
                minimal.len()
            ));
        }
        if failure.side_effects.denied_side_effects == 0 {
            return Err(format!(
                "expected denied_side_effects >= 1 for {}",
                mutation.wire()
            ));
        }

        let build_id = format!("real-srv-{}", &server_bin_sha[..12]);
        let artifact = GpuiCounterexampleArtifact::create_signed(
            GpuiArtifactCreateParams {
                seed: 0x891,
                provider: GpuiJourneyProvider::Claude,
                build_id: &build_id,
                commit_sha: "local-head",
                server_version: "real-af-desk-server",
                server_bin_sha256: &server_bin_sha,
                runner_bin_sha256: &runner_bin_sha,
                controlled_mutation: Some(mutation),
                failure_code: &failure.failure_code,
                original_commands: &control_sequence,
                minimal_commands: &minimal,
                accessibility_elements: &failure.accessibility_elements,
                side_effects: failure.side_effects.clone(),
            },
            &signing_key,
        )?;

        let current_run = GpuiCurrentRunProvenance::create_signed(
            "local-head",
            &build_id,
            &server_bin_sha,
            &runner_bin_sha,
            &signing_key,
        )?;
        let replay_fail = harness
            .execute_sequence(
                cx,
                &minimal,
                GpuiJourneyGuardControl::ObserveFault(mutation),
            )
            .await?;
        let verdict = GpuiJourneyReplayJudge::judge(
            &artifact,
            &current_run,
            replay_fail.as_ref(),
            GpuiJourneyReplayMode::SameBuildOnly,
            Some(&signing_key),
            false,
        );
        if verdict != GpuiJourneyReplayVerdict::Reproduced || verdict.exit_code() != 1 {
            return Err(format!(
                "expected Reproduced(1) for {}, got {verdict:?}({})",
                mutation.wire(),
                verdict.exit_code()
            ));
        }

        let flaky_verdict = GpuiJourneyReplayJudge::judge(
            &artifact,
            &current_run,
            None,
            GpuiJourneyReplayMode::SameBuildOnly,
            Some(&signing_key),
            true,
        );
        if flaky_verdict != GpuiJourneyReplayVerdict::FlakyPass || flaky_verdict.exit_code() != 4 {
            return Err(format!(
                "expected FlakyPass(4) for same-binary pass, got {flaky_verdict:?}"
            ));
        }

        let untrusted = GpuiJourneyReplayJudge::judge(
            &artifact,
            &current_run,
            replay_fail.as_ref(),
            GpuiJourneyReplayMode::SameBuildOnly,
            None,
            false,
        );
        if untrusted != GpuiJourneyReplayVerdict::UntrustedLocal || untrusted.exit_code() != 6 {
            return Err(format!("expected UntrustedLocal(6), got {untrusted:?}"));
        }

        let mut tampered_current = current_run.clone();
        tampered_current.build_id = "tampered-current-run".to_owned();
        let rejected_current = GpuiJourneyReplayJudge::judge(
            &artifact,
            &tampered_current,
            replay_fail.as_ref(),
            GpuiJourneyReplayMode::SameBuildOnly,
            Some(&signing_key),
            false,
        );
        if rejected_current != GpuiJourneyReplayVerdict::SignatureRejected
            || rejected_current.exit_code() != 5
        {
            return Err(format!(
                "expected SignatureRejected(5) for tampered current run, got {rejected_current:?}"
            ));
        }

        let serialized =
            serde_json::to_string(&artifact).map_err(|e| format!("serialize artifact: {e}"))?;
        if serialized.contains("secret-token-891")
            || serialized.contains("apr-mut-secret-891")
            || serialized.contains("turn-mut-secret-891")
            || serialized.contains("ephemeral-gpui-891-signing-secret-key")
        {
            return Err(format!(
                "redaction leak in serialized artifact for {}",
                mutation.wire()
            ));
        }

        println!(
            "GPUI_CONTROLLED_MUTATION_SHRUNK_REPLAY_OK mutation={} violation={} original={} minimal={} verdict={:?}({})",
            mutation.wire(),
            failure.failure_code,
            artifact.original_command_count,
            artifact.minimal_command_count,
            verdict,
            verdict.exit_code()
        );
    }

    let live = match live_approval::run(cx, &harness).await {
        Ok(()) => think_recent::run(cx, &harness).await,
        failed => failed,
    };
    #[cfg(feature = "gallery-observe")]
    let skill_script = match live {
        Ok(()) => run_skill_script_approval_journey(cx, &harness).await,
        Err(err) => Err(err),
    };
    #[cfg(not(feature = "gallery-observe"))]
    let skill_script = live;
    harness.primary_win.shutdown(cx);
    skill_script?;
    real_pending_rooms.assert_unchanged("after full state journey")?;
    println!(
        "GPUI_891_REAL_SERVER_STATE_JOURNEY_PASS serverBinSha256={}",
        &server_bin_sha[..12]
    );
    Ok(())
}

#[cfg(feature = "gallery-observe")]
fn zip_crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(feature = "gallery-observe")]
fn build_skill_zip(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut local = Vec::new();
    let mut central = Vec::new();
    let mut offset = 0u32;
    for &(path, content) in entries {
        let name = path.as_bytes();
        let data = content.as_bytes();
        let crc = zip_crc32(data);
        local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        local.extend_from_slice(&20u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(&0u32.to_le_bytes());
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&(data.len() as u32).to_le_bytes());
        local.extend_from_slice(&(data.len() as u32).to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name);
        local.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&[0u8; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);

        offset += 30 + name.len() as u32 + data.len() as u32;
    }
    let central_len = central.len() as u32;
    let mut out = Vec::with_capacity(local.len() + central.len() + 22);
    out.extend_from_slice(&local);
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&central_len.to_le_bytes());
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(feature = "gallery-observe")]
fn create_skill_script_approval(
    base_url: &str,
    token: &str,
) -> Result<(String, String, String), String> {
    let (bot_st, bot_raw) = http_json_request(
        base_url,
        Some(token),
        "POST",
        "/api/bots",
        Some(&json!({
            "displayName": "Script bot",
            "slug": "gpui-2714-script-bot",
            "role": "Runs skills"
        })),
    )?;
    if !matches!(bot_st, 200 | 201) {
        return Err(format!("POST /api/bots failed: {bot_st} {bot_raw}"));
    }
    let bot_val: Value =
        serde_json::from_str(&bot_raw).map_err(|e| format!("parse POST /api/bots: {e}"))?;
    let bot_id = bot_val
        .pointer("/bot/botId")
        .or_else(|| bot_val.get("botId"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing botId in {bot_raw}"))?
        .to_owned();

    let zip = build_skill_zip(&[
        (
            "script-helper/SKILL.md",
            "---\nname: script-helper\ndescription: Helper with script\n---\n# Script Helper\n",
        ),
        ("script-helper/scripts/run.sh", "echo 1\n"),
    ]);
    let import_path = format!("/api/bots/{bot_id}/skills/import");
    let (imp_st, imp_raw) = http_json_request(
        base_url,
        Some(token),
        "POST",
        &import_path,
        Some(&json!({
            "zipBase64": crate::composer::encode_base64(&zip),
            "fileName": "script-helper.zip"
        })),
    )?;
    if !matches!(imp_st, 200 | 201) {
        return Err(format!("POST {import_path} failed: {imp_st} {imp_raw}"));
    }

    let run_path = format!("/api/bots/{bot_id}/runs");
    let (run_st, run_raw) = http_json_request(
        base_url,
        Some(token),
        "POST",
        &run_path,
        Some(&json!({ "domain": "custom" })),
    )?;
    if !matches!(run_st, 200 | 201) {
        return Err(format!("POST {run_path} failed: {run_st} {run_raw}"));
    }
    let run_val: Value =
        serde_json::from_str(&run_raw).map_err(|e| format!("parse POST {run_path}: {e}"))?;
    let run_id = run_val
        .get("runId")
        .or_else(|| run_val.pointer("/run/runId"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing runId in {run_raw}"))?
        .to_owned();

    let act_path = format!("/api/bots/{bot_id}/skills/activate");
    let (act_st, act_raw) = http_json_request(
        base_url,
        Some(token),
        "POST",
        &act_path,
        Some(&json!({
            "runId": run_id,
            "skillId": "script-helper",
            "skillDir": format!("bots/{bot_id}/skills/script-helper")
        })),
    )?;
    let act_val: Value =
        serde_json::from_str(&act_raw).map_err(|e| format!("parse POST {act_path}: {e}"))?;
    if act_st != 403
        || act_val.pointer("/error/code").and_then(Value::as_str)
            != Some("script_execution_not_approved")
    {
        return Err(format!(
            "expected 403 script_execution_not_approved from {act_path}, got {act_st} {act_raw}"
        ));
    }
    let approval_id = act_val
        .pointer("/approval/approvalId")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing approvalId in {act_raw}"))?
        .to_owned();
    let skill_name = act_val
        .pointer("/approval/skillScript/skillName")
        .and_then(Value::as_str)
        .unwrap_or("script-helper")
        .to_owned();
    Ok((bot_id, approval_id, skill_name))
}

#[cfg(feature = "gallery-observe")]
fn dispatch_left_click_at(
    window: &mut gpui::Window,
    cx: &mut App,
    position: gpui::Point<gpui::Pixels>,
) {
    use gpui::{
        Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
    };
    let modifiers = Modifiers::default();
    window.observe_dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }),
        cx,
    );
    window.observe_dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }),
        cx,
    );
    window.observe_dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers,
            click_count: 1,
        }),
        cx,
    );
}

#[cfg(feature = "gallery-observe")]
fn trigger_skill_script_approve(
    cx: &mut AsyncApp,
    h: &RealJourneyHarness,
    probe: &crate::bots_pane::LayoutProbe,
) -> Result<(), String> {
    let approve_center = probe
        .lock()
        .ok()
        .and_then(|map| map.get("inbox-skill-script-approve").map(|b| b.center()))
        .ok_or_else(|| "missing inbox-skill-script-approve bounds".to_owned())?;
    h.primary_win
        .handle
        .update(cx, |_, window, cx| {
            dispatch_left_click_at(window, cx, approve_center);
        })
        .map_err(|e| format!("dispatch click on inbox-skill-script-approve: {e}"))
}

#[cfg(feature = "gallery-observe")]
async fn run_skill_script_approval_journey(
    cx: &mut AsyncApp,
    h: &RealJourneyHarness,
) -> Result<(), String> {
    let (base_url, owner_token) = h.base_url_and_token()?;
    let (bot_id, approval_id, skill_name) = create_skill_script_approval(&base_url, &owner_token)?;
    let probe = crate::bots_pane::LayoutProbe::default();
    h.primary_win
        .backend
        .ui_tx
        .try_send(crate::backend::BackendMsg::NavigateConfirm)
        .map_err(|e| format!("navigate confirm: {e}"))?;
    h.primary_win
        .app
        .update(cx, |app, cx| {
            app.inbox_pane.update(cx, |pane, cx| {
                pane.layout_probe = Some(Arc::clone(&probe));
                cx.notify();
            });
        })
        .map_err(|e| format!("attach inbox layout_probe: {e}"))?;
    h.primary_win.backend.refresh_bot_approvals();

    let wait_res = wait_for_condition(
        cx,
        Duration::from_secs(8),
        &format!(
            "skillScript approval card {approval_id} with skillName={skill_name}, reason, and approve button bounds on Confirm"
        ),
        |cx| {
            h.primary_win
                .handle
                .update(cx, |_, window, cx| {
                    if let Ok(mut map) = probe.lock() {
                        map.clear();
                    }
                    window.refresh();
                    window.draw(cx).clear();
                    let app = h.primary_win.app.read(cx);
                    if app.center_mode != CenterMode::Confirm {
                        return false;
                    }
                    let pane = app.inbox_pane.read(cx);
                    let Some(card) = pane
                        .visible_bot_approvals()
                        .iter()
                        .find(|c| c.approval_id == approval_id)
                    else {
                        return false;
                    };
                    let palette = crate::theme::ThemePalette::for_mode(pane.theme_mode);
                    let card_matches = card.is_skill_script()
                        && card.skill_script.as_ref().is_some_and(|s| {
                            s.skill_name == skill_name
                                && s.files
                                    .iter()
                                    .any(|f| f.rel_path == "scripts/run.sh" && f.bytes == 7)
                        })
                        && crate::bots_pane::format_bot_approval_prompt(card, &[])
                            == crate::ui_components::SKILL_SCRIPT_APPROVAL_TITLE_KO
                        && crate::ui_components::explain_bot_approval_reason_ko(card)
                            == crate::ui_components::SKILL_SCRIPT_KEPT_NOTICE_KO
                        && crate::ui_components::render_skill_script_files_panel(card, palette)
                            .is_some();
                    if !card_matches {
                        return false;
                    }
                    let vp = window.viewport_size();
                    let map = match probe.lock() {
                        Ok(guard) => guard,
                        Err(_) => return false,
                    };
                    let non_empty = |key: &'static str| {
                        map.get(key)
                            .is_some_and(|b| b.size.width > px(0.0) && b.size.height > px(0.0))
                    };
                    if !(non_empty("inbox-skill-script-card")
                        && non_empty("inbox-skill-script-title")
                        && non_empty("inbox-skill-script-files")
                        && non_empty("inbox-skill-script-reason"))
                    {
                        return false;
                    }
                    map.get("inbox-skill-script-approve").is_some_and(|b| {
                        let center = b.center();
                        b.size.width > px(0.0)
                            && b.size.height > px(0.0)
                            && center.x >= px(0.0)
                            && center.x <= vp.width
                            && center.y >= px(0.0)
                            && center.y <= vp.height
                    })
                })
                .map_err(|e| format!("poll skillScript card on Confirm: {e}"))
        },
    )
    .await;

    let outcome = match wait_res {
        Ok(()) => {
            trigger_skill_script_approve(cx, h, &probe)?;

            wait_for_condition(
                cx,
                Duration::from_secs(8),
                &format!("server approval {approval_id} approved and removed from Confirm"),
                |cx| {
                    let server_ok =
                        fetch_approval_status(&base_url, &owner_token, &bot_id, &approval_id)?
                            .as_deref()
                            == Some("approved");
                    let ui_cleared = h
                        .primary_win
                        .app
                        .read_with(cx, |app, cx| {
                            app.inbox_pane
                                .read(cx)
                                .visible_bot_approvals()
                                .iter()
                                .all(|c| c.approval_id != approval_id)
                        })
                        .map_err(|e| format!("read visible_bot_approvals: {e}"))?;
                    Ok(server_ok && ui_cleared)
                },
            )
            .await
        }
        Err(err) => Err(err),
    };

    let _ = h.primary_win.app.update(cx, |app, cx| {
        app.inbox_pane.update(cx, |pane, _| {
            pane.layout_probe = None;
        });
    });
    outcome?;
    println!("GPUI_2714_SKILL_SCRIPT_APPROVAL_JOURNEY_PASS approvalId={approval_id}");
    Ok(())
}

#[cfg(feature = "gallery-observe")]
async fn run_skill_script_only_inner(
    cx: &mut AsyncApp,
    server: Arc<Mutex<Option<IsolatedRealServer>>>,
    runtime: Arc<tokio::runtime::Runtime>,
) -> Result<(), String> {
    let (base_url, owner_token, client_home) = {
        let guard = server.lock().expect("server lock");
        let srv = guard.as_ref().ok_or_else(|| "missing server".to_owned())?;
        (
            srv.base_url.clone(),
            srv.token.clone(),
            srv.root_path().join("gpui-client-home"),
        )
    };
    let readonly_token =
        provision_mobile_token_named(&base_url, &owner_token, "mobile:readonly", "GPUI-2714-RO")?;
    let cfg = DeskConfig::new(base_url, owner_token).map_err(|e| format!("DeskConfig: {e}"))?;
    let owner_client = DeskClient::new(cfg).map_err(|e| format!("DeskClient: {e}"))?;
    let rt_init = Arc::clone(&runtime);
    let primary_win = cx
        .update(|cx| LiveGpuiWindow::open(cx, &rt_init, owner_client, &client_home, 1440.0, 900.0))
        .map_err(|e| format!("open primary window: {e}"))??;
    let harness = RealJourneyHarness {
        server,
        runtime,
        readonly_token,
        primary_win,
    };
    let outcome = run_skill_script_approval_journey(cx, &harness).await;
    harness.primary_win.shutdown(cx);
    outcome
}

enum JourneySelection {
    All,
    #[cfg(feature = "gallery-observe")]
    SkillScript,
    ThinkRecent,
}

async fn run_think_recent_only_inner(
    cx: &mut AsyncApp,
    server: Arc<Mutex<Option<IsolatedRealServer>>>,
    runtime: Arc<tokio::runtime::Runtime>,
) -> Result<(), String> {
    let (base_url, owner_token, client_home) = {
        let mut guard = server.lock().expect("server lock");
        let srv = guard.as_mut().ok_or_else(|| "missing server".to_owned())?;
        let settings_path = srv.root_path().join("data/settings.json");
        let raw = std::fs::read_to_string(&settings_path)
            .map_err(|e| format!("read settings.json: {e}"))?;
        let mut settings: Value =
            serde_json::from_str(&raw).map_err(|e| format!("parse settings.json: {e}"))?;
        if let Some(providers) = settings["providers"].as_object_mut() {
            providers.remove("allowlist");
        }
        settings["providers"]["roles"]["agent"] = json!({
            "provider": "agy",
            "model": "gemini-4-neon"
        });
        std::fs::write(
            &settings_path,
            serde_json::to_string_pretty(&settings)
                .map_err(|e| format!("encode settings.json: {e}"))?,
        )
        .map_err(|e| format!("write settings.json: {e}"))?;
        srv.restart()?;
        (
            srv.base_url.clone(),
            srv.token.clone(),
            srv.root_path().join("gpui-client-home"),
        )
    };
    let readonly_token =
        provision_mobile_token_named(&base_url, &owner_token, "mobile:readonly", "GPUI-2878-RO")?;
    let cfg = DeskConfig::new(base_url, owner_token).map_err(|e| format!("DeskConfig: {e}"))?;
    let owner_client = DeskClient::new(cfg).map_err(|e| format!("DeskClient: {e}"))?;
    let _ = runtime.block_on(owner_client.refresh_provider_models("agy"));
    let rt_init = Arc::clone(&runtime);
    let primary_win = cx
        .update(|cx| LiveGpuiWindow::open(cx, &rt_init, owner_client, &client_home, 1440.0, 900.0))
        .map_err(|e| format!("open primary window: {e}"))??;
    wait_for_condition(
        cx,
        Duration::from_secs(15),
        "orchestrator session loaded",
        |cx| {
            primary_win
                .app
                .read_with(cx, |app, _| app.orchestrator_session_id.is_some())
                .map_err(|e| e.to_string())
        },
    )
    .await?;
    let harness = RealJourneyHarness {
        server,
        runtime,
        readonly_token,
        primary_win,
    };
    let outcome = think_recent::run(cx, &harness).await;
    harness.primary_win.shutdown(cx);
    outcome
}

fn run_with_isolated_server(label: &str, selection: JourneySelection) {
    let root = create_private_temp_dir(label).expect("create private temp journey root");
    let tmp_guard = Arc::new(Mutex::new(Some(TempDirGuard(root.clone()))));
    let server = match IsolatedRealServer::start(root) {
        Ok(srv) => Arc::new(Mutex::new(Some(srv))),
        Err(err) => {
            drop(tmp_guard.lock().expect("tmp lock").take());
            eprintln!("FAIL: {err}");
            std::process::exit(1);
        }
    };

    let panic_server = Arc::clone(&server);
    let panic_tmp = Arc::clone(&tmp_guard);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(mut g) = panic_server.lock() {
            drop(g.take());
        }
        if let Ok(mut g) = panic_tmp.lock() {
            drop(g.take());
        }
        default_hook(info);
        std::process::exit(1);
    }));

    let runtime = Arc::new(tokio::runtime::Runtime::new().expect("tokio runtime"));
    let server_exit = Arc::clone(&server);
    let tmp_exit = Arc::clone(&tmp_guard);

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());
            cx.spawn(async move |cx| {
                let result = match selection {
                    JourneySelection::All => {
                        run_all_journeys(cx, Arc::clone(&server_exit), runtime).await
                    }
                    #[cfg(feature = "gallery-observe")]
                    JourneySelection::SkillScript => {
                        run_skill_script_only_inner(cx, Arc::clone(&server_exit), runtime).await
                    }
                    JourneySelection::ThinkRecent => {
                        run_think_recent_only_inner(cx, Arc::clone(&server_exit), runtime).await
                    }
                };
                if let Ok(mut g) = server_exit.lock() {
                    drop(g.take());
                }
                if let Ok(mut g) = tmp_exit.lock() {
                    drop(g.take());
                }
                match result {
                    Ok(()) => std::process::exit(0),
                    Err(err) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                }
            })
            .detach();
        });
}

#[cfg(feature = "gallery-observe")]
pub fn run_skill_script_only() {
    run_with_isolated_server("af-gpui-2714-skill-script", JourneySelection::SkillScript);
}

pub fn run() {
    if std::env::args().any(|a| a == "think_recent_real_server_journey") {
        run_with_isolated_server("af-gpui-2878-think-recent", JourneySelection::ThinkRecent);
        return;
    }
    run_with_isolated_server("af-gpui-891-state-journey", JourneySelection::All);
}

#[cfg(test)]
#[test]
fn multi_host_pool_backend_dispatch_fail_closed_and_recovery_e2e() {
    use crate::backend::{BackendController, BackendMsg};
    use crate::host_pool::{
        ActionEligibility, HostCapabilityAction, HostConnectionStatus, HostDispatchError, HostId,
        REMOTE_DISCONNECT_EXIT_CODE,
    };
    use crate::new_session_modal::NewSessionSubmit;
    use desk_protocol::{CapabilityId, CapabilityState, HostMode, StartSessionOutcome};
    use std::sync::Arc;

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("build tokio runtime"),
    );

    let root_a = create_private_temp_dir("af-multihost-a").expect("create host A temp dir");
    let _guard_a = TempDirGuard(root_a.clone());
    let root_b = create_private_temp_dir("af-multihost-b").expect("create host B temp dir");
    let _guard_b = TempDirGuard(root_b.clone());

    let server_a =
        IsolatedRealServer::start_with_ssh_attach(root_a.clone(), false).expect("start host A");
    let mut server_b =
        IsolatedRealServer::start_with_ssh_attach(root_b.clone(), true).expect("start host B");

    let client_a = DeskClient::new(
        DeskConfig::new(server_a.base_url.clone(), server_a.token.clone()).expect("cfg A"),
    )
    .expect("client A");
    let client_b = DeskClient::new(
        DeskConfig::new(server_b.base_url.clone(), server_b.token.clone()).expect("cfg B"),
    )
    .expect("client B");

    let (snap_a, snap_b) = runtime.block_on(async {
        let (a, b) = tokio::join!(client_a.get_snapshot(), client_b.get_snapshot());
        (a.expect("host A snapshot"), b.expect("host B snapshot"))
    });

    let caps_a = snap_a.capabilities.clone().expect("host A capabilities");
    let caps_b = snap_b.capabilities.clone().expect("host B capabilities");
    assert_eq!(caps_a.ssh_attach_enabled, Some(false));
    assert_eq!(caps_b.ssh_attach_enabled, Some(true));
    assert_eq!(caps_b.os.as_deref(), Some(std::env::consts::OS));
    assert_eq!(caps_b.arch.as_deref(), Some(std::env::consts::ARCH));

    let (ui_tx, ui_rx) = async_channel::unbounded::<BackendMsg>();
    let controller = BackendController::new(runtime.clone(), ui_tx);

    let host_a = HostId::local();
    let host_b = HostId::remote("ops@remote-host-b").expect("remote host id");

    controller.connect_client_with_host_state(
        client_a.clone(),
        ConnectionMode::Local {
            is_standalone: false,
            identity: None,
        },
        snap_a.host_mode.or(Some(HostMode::Normal)),
        None,
    );
    let conn_gen = controller.connection_generation();
    controller.update_active_host_capabilities_if_current(conn_gen, Some(caps_a));

    controller.register_pool_host(
        host_b.clone(),
        client_b.clone(),
        ConnectionMode::Remote {
            destination: "ops@remote-host-b".to_string(),
            instance_id: "host-b-1".to_string(),
            local_port: server_b.port,
        },
        Some(caps_b.clone()),
        snap_b.host_mode.or(Some(HostMode::Normal)),
        None,
    );

    let pool_entries = controller.pool_snapshot();
    assert_eq!(pool_entries.len(), 2);
    assert!(
        pool_entries
            .iter()
            .any(|e| { e.host_id == host_a && e.status == HostConnectionStatus::Connected })
    );
    assert!(
        pool_entries
            .iter()
            .any(|e| { e.host_id == host_b && e.status == HostConnectionStatus::Connected })
    );

    assert_eq!(
        controller.check_host_action(&host_b, HostCapabilityAction::InteractiveSession),
        ActionEligibility::Allowed
    );
    let worker_state = caps_b
        .items
        .get(CapabilityId::HostManagedCodingWorker.id())
        .copied()
        .expect("server reports host.managed_coding_worker");
    match worker_state {
        CapabilityState::Available => {
            assert_eq!(
                controller.check_host_action(&host_b, HostCapabilityAction::ManagedCodingWorker),
                ActionEligibility::Allowed
            );
        }
        CapabilityState::Unavailable { reason } => {
            assert!(matches!(
                controller.check_host_action(&host_b, HostCapabilityAction::ManagedCodingWorker),
                ActionEligibility::Unavailable { ref reason_code, .. }
                    if reason_code == reason.as_str()
            ));
            if cfg!(not(target_os = "linux")) {
                assert_eq!(reason.as_str(), "unsupported_platform");
            }
        }
    }
    let mobile_qa_state = caps_b
        .items
        .get(CapabilityId::HostMobileQa.id())
        .copied()
        .expect("server reports host.mobile_qa");
    match mobile_qa_state {
        CapabilityState::Available => {
            assert_eq!(
                controller.check_host_action(&host_b, HostCapabilityAction::MobileQa),
                ActionEligibility::Allowed
            );
        }
        CapabilityState::Unavailable { reason } => {
            assert!(matches!(
                controller.check_host_action(&host_b, HostCapabilityAction::MobileQa),
                ActionEligibility::Unavailable { ref reason_code, .. }
                    if reason_code == reason.as_str()
            ));
        }
    }

    let (proj_a_status, proj_a_body) = http_json_request(
        &server_a.base_url,
        Some(&server_a.token),
        "POST",
        "/api/projects",
        Some(&json!({
            "id": "proj-host-a",
            "name": "Host A Project",
            "path": server_a.root_path().join("repo"),
        })),
    )
    .expect("create project on host A");
    assert_eq!(proj_a_status, 201, "create host A project: {proj_a_body}");

    let (proj_b_status, proj_b_body) = http_json_request(
        &server_b.base_url,
        Some(&server_b.token),
        "POST",
        "/api/projects",
        Some(&json!({
            "id": "proj-host-b",
            "name": "Host B Project",
            "path": server_b.root_path().join("repo"),
        })),
    )
    .expect("create project on host B");
    assert_eq!(proj_b_status, 201, "create host B project: {proj_b_body}");

    while ui_rx.try_recv().is_ok() {}

    let submit_a = NewSessionSubmit {
        project_id: Some("proj-host-a".to_string()),
        provider: Some("claude".to_string()),
        model: Some("claude-sonnet-4-6".to_string()),
        effort: None,
        account_id: None,
        text: "hello host A via backend controller".to_string(),
        attachments: Vec::new(),
        work_key: Some("wk-host-a-1".to_string()),
        issue: None,
        autonomy: None,
        pinned_skills: Vec::new(),
    };
    let submit_b = NewSessionSubmit {
        project_id: Some("proj-host-b".to_string()),
        provider: Some("claude".to_string()),
        model: Some("claude-sonnet-4-6".to_string()),
        effort: None,
        account_id: None,
        text: "hello host B via backend controller".to_string(),
        attachments: Vec::new(),
        work_key: Some("wk-host-b-1".to_string()),
        issue: None,
        autonomy: None,
        pinned_skills: Vec::new(),
    };

    controller.start_session(submit_a);
    controller.start_session_on_host(host_b.clone(), submit_b);

    let recv_host_session_started = |rx: &async_channel::Receiver<BackendMsg>,
                                     expected: &HostId| {
        runtime.block_on(async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
            loop {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                assert!(
                    !remaining.is_zero(),
                    "timed out waiting for BackendMsg::HostSessionStarted"
                );
                let msg = tokio::time::timeout(remaining, rx.recv())
                    .await
                    .expect("HostSessionStarted recv timeout")
                    .expect("ui channel open");
                if let BackendMsg::HostSessionStarted { host_id, result } = msg {
                    assert_eq!(&host_id, expected);
                    return result;
                }
            }
        })
    };

    let mut active_started = None;
    let mut remote_started = None;
    runtime.block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while active_started.is_none() || remote_started.is_none() {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(
                !remaining.is_zero(),
                "timed out waiting for concurrent active+remote session starts"
            );
            let msg = tokio::time::timeout(remaining, ui_rx.recv())
                .await
                .expect("concurrent session start timeout")
                .expect("ui channel open");
            match msg {
                BackendMsg::SessionStarted(res) => {
                    active_started = Some(res.expect("host A start_session succeeds"));
                }
                BackendMsg::HostSessionStarted { host_id, result } => {
                    assert_eq!(host_id, host_b);
                    remote_started = Some(result.expect("host B start_session_on_host succeeds"));
                }
                _ => {}
            }
        }
    });
    assert!(matches!(
        active_started,
        Some(
            StartSessionOutcome::Started { .. }
                | StartSessionOutcome::Queued { .. }
                | StartSessionOutcome::Joined { .. }
        )
    ));
    assert!(matches!(
        remote_started,
        Some(
            StartSessionOutcome::Started { .. }
                | StartSessionOutcome::Queued { .. }
                | StartSessionOutcome::Joined { .. }
        )
    ));

    let (after_a, after_b) = runtime.block_on(async {
        let (a, b) = tokio::join!(client_a.get_snapshot(), client_b.get_snapshot());
        (a.expect("host A snapshot"), b.expect("host B snapshot"))
    });
    assert_eq!(after_a.sessions.len(), 1);
    assert_eq!(after_b.sessions.len(), 1);
    let session_id_a = after_a.sessions[0].id.clone();
    let session_id_b = after_b.sessions[0].id.clone();
    assert_ne!(session_id_a, session_id_b);
    assert!(after_a.projects.iter().any(|p| p.id == "proj-host-a"));
    assert!(!after_a.projects.iter().any(|p| p.id == "proj-host-b"));
    assert!(!after_a.sessions.iter().any(|s| s.id == session_id_b));
    assert!(after_b.projects.iter().any(|p| p.id == "proj-host-b"));
    assert!(!after_b.projects.iter().any(|p| p.id == "proj-host-a"));
    assert!(!after_b.sessions.iter().any(|s| s.id == session_id_a));

    controller.update_pool_host_mode(&host_b, HostMode::Quarantine);
    controller.start_session_on_host(
        host_b.clone(),
        NewSessionSubmit {
            project_id: Some("proj-host-b".to_string()),
            provider: Some("claude".to_string()),
            model: Some("claude-sonnet-4-6".to_string()),
            effort: None,
            account_id: None,
            text: "must be blocked in quarantine".to_string(),
            attachments: Vec::new(),
            work_key: None,
            issue: None,
            autonomy: None,
            pinned_skills: Vec::new(),
        },
    );
    let quarantine_err = recv_host_session_started(&ui_rx, &host_b)
        .expect_err("quarantine mode must fail closed before HTTP dispatch");
    assert!(
        quarantine_err.contains("host_quarantine"),
        "expected host_quarantine error, got: {quarantine_err}"
    );

    controller.update_pool_host_mode(&host_b, HostMode::BootHold);
    controller.start_session_on_host(
        host_b.clone(),
        NewSessionSubmit {
            project_id: Some("proj-host-b".to_string()),
            provider: Some("claude".to_string()),
            model: Some("claude-sonnet-4-6".to_string()),
            effort: None,
            account_id: None,
            text: "must be blocked in boot-hold".to_string(),
            attachments: Vec::new(),
            work_key: None,
            issue: None,
            autonomy: None,
            pinned_skills: Vec::new(),
        },
    );
    let boot_hold_err = recv_host_session_started(&ui_rx, &host_b)
        .expect_err("boot-hold mode must fail closed before HTTP dispatch");
    assert!(
        boot_hold_err.contains("host_boot_hold"),
        "expected host_boot_hold error, got: {boot_hold_err}"
    );

    let snap_b_after_protected = runtime.block_on(async {
        client_b
            .get_snapshot()
            .await
            .expect("host B snapshot after protected mode rejections")
    });
    assert_eq!(snap_b_after_protected.sessions.len(), 1);
    controller.update_pool_host_mode(&host_b, HostMode::Normal);

    server_b.stop_process();
    controller.disconnect_pool_host(&host_b, Some("remote host B stopped".to_string()));
    assert_eq!(
        controller
            .prepare_host_dispatch(&host_b, HostCapabilityAction::InteractiveSession)
            .unwrap_err(),
        HostDispatchError::HostDisconnected {
            host_id: host_b.clone(),
            exit_code: Some(REMOTE_DISCONNECT_EXIT_CODE),
            reason: "remote host B stopped".to_string(),
        }
    );
    controller.start_session_on_host(
        host_b.clone(),
        NewSessionSubmit {
            project_id: Some("proj-host-b".to_string()),
            provider: Some("claude".to_string()),
            model: Some("claude-sonnet-4-6".to_string()),
            effort: None,
            account_id: None,
            text: "must fail with exit 75 and never fall back to host A".to_string(),
            attachments: Vec::new(),
            work_key: None,
            issue: None,
            autonomy: None,
            pinned_skills: Vec::new(),
        },
    );
    let disconnect_err = recv_host_session_started(&ui_rx, &host_b)
        .expect_err("disconnected remote host must reject session start");
    assert!(
        disconnect_err.contains("exit 75"),
        "expected exit 75 in disconnect error, got: {disconnect_err}"
    );

    let host_a_during_disconnect = runtime.block_on(async {
        controller
            .prepare_host_dispatch(&host_a, HostCapabilityAction::InteractiveSession)
            .expect("host A remains healthy while host B is down")
            .get_snapshot()
            .await
            .expect("host A snapshot while host B is down")
    });
    assert_eq!(host_a_during_disconnect.sessions.len(), 1);
    assert_eq!(host_a_during_disconnect.sessions[0].id, session_id_a);

    server_b
        .restart()
        .expect("restart host B on same home directory");
    let client_b_restarted = DeskClient::new(
        DeskConfig::new(server_b.base_url.clone(), server_b.token.clone())
            .expect("cfg B after restart"),
    )
    .expect("client B after restart");
    let snap_b_restarted = runtime.block_on(async {
        client_b_restarted
            .get_snapshot()
            .await
            .expect("host B snapshot after same-home restart")
    });
    assert!(
        snap_b_restarted
            .sessions
            .iter()
            .any(|s| s.id == session_id_b),
        "restarted host B must retain original session from same SQLite home"
    );
    let caps_b_restarted = snap_b_restarted
        .capabilities
        .clone()
        .expect("restarted host B capabilities");
    assert_eq!(caps_b_restarted.ssh_attach_enabled, Some(true));

    controller.register_pool_host(
        host_b.clone(),
        client_b_restarted.clone(),
        ConnectionMode::Remote {
            destination: "ops@remote-host-b".to_string(),
            instance_id: "host-b-1".to_string(),
            local_port: server_b.port,
        },
        Some(caps_b_restarted),
        snap_b_restarted.host_mode.or(Some(HostMode::Normal)),
        None,
    );

    controller.start_session_on_host(
        host_b.clone(),
        NewSessionSubmit {
            project_id: Some("proj-host-b".to_string()),
            provider: Some("claude".to_string()),
            model: Some("claude-sonnet-4-6".to_string()),
            effort: None,
            account_id: None,
            text: "post-restart session on host B".to_string(),
            attachments: Vec::new(),
            work_key: Some("wk-host-b-2".to_string()),
            issue: None,
            autonomy: None,
            pinned_skills: Vec::new(),
        },
    );
    let post_restart_id = match recv_host_session_started(&ui_rx, &host_b)
        .expect("post-restart start_session on host B succeeds")
    {
        StartSessionOutcome::Started { session_id, .. }
        | StartSessionOutcome::Queued { session_id, .. }
        | StartSessionOutcome::Joined { session_id } => session_id,
        other => panic!("unexpected post-restart outcome: {other:?}"),
    };

    let (final_a, final_b) = runtime.block_on(async {
        let client_a_live = controller
            .prepare_host_dispatch(&host_a, HostCapabilityAction::InteractiveSession)
            .expect("host A still connected after host B restart");
        let client_b_live = controller
            .prepare_host_dispatch(&host_b, HostCapabilityAction::InteractiveSession)
            .expect("host B connected after restart");
        let (a, b) = tokio::join!(client_a_live.get_snapshot(), client_b_live.get_snapshot());
        (
            a.expect("final host A snapshot"),
            b.expect("final host B snapshot"),
        )
    });

    assert_eq!(final_a.sessions.len(), 1);
    assert!(final_a.sessions.iter().any(|s| s.id == session_id_a));
    assert!(!final_a.sessions.iter().any(|s| s.id == post_restart_id));

    assert_eq!(final_b.sessions.len(), 2);
    assert!(final_b.sessions.iter().any(|s| s.id == session_id_b));
    assert!(final_b.sessions.iter().any(|s| s.id == post_restart_id));
    assert!(!final_b.sessions.iter().any(|s| s.id == session_id_a));

    controller.shutdown();
    println!(
        "MULTI_HOST_POOL_E2E_PASS hostA_sessions={} hostB_sessions_after_restart={}",
        final_a.sessions.len(),
        final_b.sessions.len()
    );
}
