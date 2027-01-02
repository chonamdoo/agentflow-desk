#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_db::session_tool_approvals::{
    CreateSessionToolApprovalInput, ToolApprovalRiskLevel, compute_tool_action_hash,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::provider_update::{
    ActiveUpdateRecord, AutoUpdateTickOutcome, TestRegistryOverride,
};
use af_desk_server::provider_update_auto::{
    AUTO_UPDATE_RETRY_BACKOFF_SECS, AUTO_UPDATE_SOAK_WINDOW_SECS, AccountAuthCheckState,
    AccountAuthProbeInput, AutoUpdateCandidateSnapshot, AutoUpdateCandidateSource,
    DEFAULT_AUTH_FLOW_LEASE_SECS, PostUpdateProbeHook, SkillVerificationEntry,
    SyntheticAutoUpdateClock, VerificationPhase, format_epoch_rfc3339,
};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::drivers::TestProviderExecEnv;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::setup_status::SetupProbeEnv;
use af_desk_server::test_support::set_test_provider_update_registry;
use af_protocol::provider_cli_update::{
    ProviderCliPostUpdateCheck, ProviderCliPostUpdateCheckStatus, ProviderCliUpdateCheckStatus,
    ProviderCliUpdateTrigger,
};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "cli-auto-update-e2e-token-0123456789abcdef";
const POLL_TIMEOUT: Duration = Duration::from_secs(12);
const BASE_EPOCH: i64 = 1_766_100_000;

struct MapCandidateSource {
    entries: Mutex<BTreeMap<SupportedProvider, AutoUpdateCandidateSnapshot>>,
    supported_auto_update_providers: &'static [SupportedProvider],
}

impl MapCandidateSource {
    fn new(supported_auto_update_providers: &'static [SupportedProvider]) -> Self {
        Self {
            entries: Mutex::new(BTreeMap::new()),
            supported_auto_update_providers,
        }
    }

    fn set(&self, provider: SupportedProvider, snap: AutoUpdateCandidateSnapshot) {
        self.entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(provider, snap);
    }
}

impl AutoUpdateCandidateSource for MapCandidateSource {
    fn fetch_candidate(
        &self,
        provider: SupportedProvider,
        _data_dir: &Path,
        _current_version: Option<&str>,
    ) -> AutoUpdateCandidateSnapshot {
        let mut snap = self
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&provider)
            .cloned()
            .unwrap_or_else(AutoUpdateCandidateSnapshot::unavailable);
        snap.opt_in_auto_update_supported = snap.opt_in_auto_update_supported
            && self.supported_auto_update_providers.contains(&provider);
        snap
    }
}

struct ControlledProbeHook {
    auth_probe_calls: AtomicUsize,
    pre_auth: Mutex<BTreeMap<String, AccountAuthCheckState>>,
    post_auth: Mutex<BTreeMap<String, AccountAuthCheckState>>,
    pre_models: Mutex<BTreeSet<String>>,
    post_models: Mutex<BTreeSet<String>>,
    post_mcp_disconnected: Mutex<BTreeSet<String>>,
    post_drop_skills: Mutex<BTreeSet<String>>,
}

impl ControlledProbeHook {
    fn new() -> Self {
        Self {
            auth_probe_calls: AtomicUsize::new(0),
            pre_auth: Mutex::new(BTreeMap::new()),
            post_auth: Mutex::new(BTreeMap::new()),
            pre_models: Mutex::new(BTreeSet::new()),
            post_models: Mutex::new(BTreeSet::new()),
            post_mcp_disconnected: Mutex::new(BTreeSet::new()),
            post_drop_skills: Mutex::new(BTreeSet::new()),
        }
    }
}

impl PostUpdateProbeHook for ControlledProbeHook {
    fn probe_account_auth<'a>(
        &'a self,
        input: AccountAuthProbeInput<'a>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = AccountAuthCheckState> + Send + 'a>>
    {
        self.auth_probe_calls.fetch_add(1, Ordering::SeqCst);
        let state = match input.phase {
            VerificationPhase::PreUpdate => self
                .pre_auth
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(input.account_id)
                .cloned(),
            VerificationPhase::PostUpdate => self
                .post_auth
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(input.account_id)
                .cloned(),
        }
        .unwrap_or(AccountAuthCheckState::Authenticated { identity: None });
        Box::pin(async move { state })
    }

    fn probe_models(
        &self,
        phase: VerificationPhase,
        _provider: SupportedProvider,
        _data_dir: &Path,
        _bin: &Path,
        _probe_env: &SetupProbeEnv,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<BTreeSet<String>>> + Send + '_>>
    {
        let models = match phase {
            VerificationPhase::PreUpdate => self
                .pre_models
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
            VerificationPhase::PostUpdate => self
                .post_models
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
        };
        Box::pin(async move { Some(models) })
    }

    fn override_mcp_connectivity(
        &self,
        phase: VerificationPhase,
        _provider: SupportedProvider,
        server_id: &str,
        default_connected: bool,
    ) -> bool {
        if phase == VerificationPhase::PostUpdate
            && self
                .post_mcp_disconnected
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(server_id)
        {
            return false;
        }
        default_connected
    }

    fn override_skills(
        &self,
        phase: VerificationPhase,
        _provider: SupportedProvider,
        mut discovered: BTreeMap<String, SkillVerificationEntry>,
    ) -> BTreeMap<String, SkillVerificationEntry> {
        if phase == VerificationPhase::PostUpdate {
            let drop_set = self
                .post_drop_skills
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            for id in drop_set.iter() {
                discovered.remove(id);
            }
        }
        discovered
    }
}

struct FakeCliHandles {
    ver_file: PathBuf,
    next_ver_file: PathBuf,
    update_log: PathBuf,
    turn_log: PathBuf,
    gate_file: PathBuf,
    exit_code_file: PathBuf,
    stderr_file: PathBuf,
}

impl FakeCliHandles {
    fn update_count(&self) -> usize {
        fs::read_to_string(&self.update_log)
            .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
            .unwrap_or(0)
    }

    fn turn_count(&self) -> usize {
        fs::read_to_string(&self.turn_log)
            .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
            .unwrap_or(0)
    }
}

struct AutoUpdateFx {
    srv: Option<RunningServer>,
    root: PathBuf,
    data_dir: PathBuf,
    lock_dir: PathBuf,
    home_dir: PathBuf,
    bin_dir: PathBuf,
    clock: Arc<SyntheticAutoUpdateClock>,
    candidates: Arc<MapCandidateSource>,
    use_candidate_override: bool,
    probe_hook: Option<Arc<ControlledProbeHook>>,
    supported_auto_update_providers: &'static [SupportedProvider],
}

impl Drop for AutoUpdateFx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl AutoUpdateFx {
    async fn start(supported_auto_update_providers: &'static [SupportedProvider]) -> Self {
        Self::start_with_options(supported_auto_update_providers, true, BASE_EPOCH).await
    }

    async fn start_real_lookup(
        supported_auto_update_providers: &'static [SupportedProvider],
        initial_epoch: i64,
    ) -> Self {
        Self::start_with_options(supported_auto_update_providers, false, initial_epoch).await
    }

    async fn start_with_options(
        supported_auto_update_providers: &'static [SupportedProvider],
        use_candidate_override: bool,
        initial_epoch: i64,
    ) -> Self {
        let root =
            std::env::temp_dir().join(format!("af-cli-auto-update-e2e-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        for dir in [&data_dir, &lock_dir, &home_dir, &bin_dir] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let mut fx = Self {
            srv: None,
            root,
            data_dir,
            lock_dir,
            home_dir,
            bin_dir,
            clock: Arc::new(SyntheticAutoUpdateClock::new(initial_epoch)),
            candidates: Arc::new(MapCandidateSource::new(supported_auto_update_providers)),
            use_candidate_override,
            probe_hook: None,
            supported_auto_update_providers,
        };
        fx.boot_server(HostMode::Normal).await;
        fx
    }

    async fn boot_server(&mut self, host_mode: HostMode) {
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: self.lock_dir.clone(),
            data_dir: Some(self.data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "cli-auto-update-e2e".into(),
            instance_id: format!("inst-auto-{}", uuid::Uuid::new_v4()),
            attach_port: None,
            headless_host: host_mode != HostMode::Normal,
            enable_ssh_attach: false,
            host_mode,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(
            cfg,
            self.home_dir.clone(),
            self.bin_dir.clone(),
            true,
        )
        .await
        .expect("spawn server");
        srv.set_test_setup_probe_env(
            Some(SetupProbeEnv::for_isolated_path(
                self.bin_dir.clone(),
                self.home_dir.clone(),
                Duration::from_secs(5),
            )),
            Some(Duration::ZERO),
        );
        let mut child_env = BTreeMap::new();
        child_env.insert("HOME".into(), self.home_dir.display().to_string());
        child_env.insert(
            "PATH".into(),
            format!("{}:/usr/bin:/bin", self.bin_dir.display()),
        );
        srv.set_test_provider_exec_env(Some(TestProviderExecEnv {
            bin_dir: self.bin_dir.clone(),
            home_dir: self.home_dir.clone(),
            child_env,
            stripped_env_prefixes: Vec::new(),
        }));
        let mgr = srv.provider_update_manager();
        mgr.set_auto_update_clock(Arc::clone(&self.clock) as Arc<_>);
        if self.use_candidate_override {
            mgr.set_auto_update_candidate_source(Arc::clone(&self.candidates) as Arc<_>);
        }
        if let Some(hook) = &self.probe_hook {
            mgr.set_post_update_probe_hook(Arc::clone(hook) as Arc<_>);
        }
        for provider in SupportedProvider::ALL {
            mgr.set_opt_in_auto_update_override_for_test(
                provider,
                self.supported_auto_update_providers
                    .contains(&provider)
                    .then_some(true),
            );
        }
        self.srv = Some(srv);
    }

    async fn shutdown_server(&mut self) {
        if let Some(srv) = self.srv.take() {
            srv.shutdown().await;
        }
    }

    fn server(&self) -> &RunningServer {
        self.srv.as_ref().expect("running server")
    }

    fn install_fake_cli(&self, name: &str, initial_ver: &str, next_ver: &str) -> FakeCliHandles {
        let state_dir = self.root.join(format!("fake-cli-{name}"));
        fs::create_dir_all(&state_dir).expect("mkdir cli state");
        let ver_file = state_dir.join("version.txt");
        let next_ver_file = state_dir.join("next_version.txt");
        let update_log = state_dir.join("update.log");
        let turn_log = state_dir.join("turn.log");
        let gate_file = state_dir.join("update.gate");
        let exit_code_file = state_dir.join("exit_code.txt");
        let stderr_file = state_dir.join("stderr.txt");
        fs::write(&ver_file, format!("{initial_ver}\n")).expect("write ver");
        fs::write(&next_ver_file, format!("{next_ver}\n")).expect("write next ver");
        fs::write(&exit_code_file, "0\n").expect("write exit");
        fs::write(&stderr_file, "").expect("write stderr");

        let bin_path = self.bin_dir.join(name);
        let script = format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
VER_FILE="{ver_file}"
NEXT_VER_FILE="{next_ver_file}"
UPDATE_LOG="{update_log}"
TURN_LOG="{turn_log}"
GATE_FILE="{gate_file}"
EXIT_CODE_FILE="{exit_code_file}"
STDERR_FILE="{stderr_file}"

if [ "${{1:-}}" = "--version" ]; then
  /bin/cat "$VER_FILE"
  exit 0
fi

if [ "${{1:-}}" = "auth" ] && [ "${{2:-}}" = "status" ]; then
  printf '{{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","email":"owner@example.com","accountUuid":"acct-e2e-1","orgId":"org-e2e-1"}}\n'
  exit 0
fi

if [ "${{1:-}}" = "login" ] && [ "${{2:-}}" = "status" ]; then
  printf 'Logged in using ChatGPT\n'
  exit 0
fi

if [ "${{1:-}}" = "update" ]; then
  printf '%s\n' "$*" >> "$UPDATE_LOG"
  while [ -f "$GATE_FILE" ]; do
    /bin/sleep 0.05
  done
  code="$(/bin/cat "$EXIT_CODE_FILE" 2>/dev/null || echo 0)"
  if [ -s "$STDERR_FILE" ]; then
    /bin/cat "$STDERR_FILE" >&2
  fi
  if [ "$code" = "0" ]; then
    /bin/cp "$NEXT_VER_FILE" "$VER_FILE"
    printf 'updated ok\n'
  fi
  exit "$code"
fi

printf '%s\n' "$*" >> "$TURN_LOG"
exit 0
"#,
            ver_file = ver_file.display(),
            next_ver_file = next_ver_file.display(),
            update_log = update_log.display(),
            turn_log = turn_log.display(),
            gate_file = gate_file.display(),
            exit_code_file = exit_code_file.display(),
            stderr_file = stderr_file.display(),
        );
        fs::write(&bin_path, script).expect("write script");
        fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).expect("chmod");
        FakeCliHandles {
            ver_file,
            next_ver_file,
            update_log,
            turn_log,
            gate_file,
            exit_code_file,
            stderr_file,
        }
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.req_with_token(method, path, body, Some(TOKEN)).await
    }

    async fn req_with_token(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        token: Option<&str>,
    ) -> (StatusCode, Value) {
        let port = self.server().port();
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("encode"))
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json");
        if let Some(tok) = token {
            builder = builder.header("authorization", format!("Bearer {tok}"));
        }
        let req = builder
            .body(Full::new(Bytes::from(payload)))
            .expect("request");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
        (status, parsed)
    }

    async fn wait_idle(&self, provider: &str) -> Value {
        let deadline = Instant::now() + POLL_TIMEOUT;
        loop {
            let (st, body) = self
                .req(
                    Method::GET,
                    &format!("/api/providers/{provider}/update"),
                    None,
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{body}");
            if body["state"] == "idle" {
                return body;
            }
            assert!(Instant::now() < deadline, "timed out waiting idle: {body}");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn pair_mobile_token(&self, scope: &str) -> String {
        let (st, pair) = self
            .req(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({ "allowLoopback": true, "scope": scope })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pair}");
        let code = pair["code"].as_str().expect("pair code");
        let (st2, exchanged) = self
            .req_with_token(
                Method::POST,
                "/api/auth/pair/exchange",
                Some(json!({
                    "code": code,
                    "deviceId": format!("auto-upd-mobile-{scope}"),
                    "deviceName": "test-phone"
                })),
                None,
            )
            .await;
        assert_eq!(st2, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("mobile token")
            .to_string()
    }
}

fn stable_candidate(version: &str, published_secs: i64) -> AutoUpdateCandidateSnapshot {
    AutoUpdateCandidateSnapshot {
        latest_version: Some(version.to_string()),
        is_stable: true,
        compatible: true,
        published_at: format_epoch_rfc3339(published_secs),
        checked_at: format_epoch_rfc3339(published_secs + 60),
        check_status: ProviderCliUpdateCheckStatus::UpdateAvailable,
        install_method: Some("native".to_string()),
        install_method_supported: true,
        opt_in_auto_update_supported: true,
    }
}

#[tokio::test]
async fn default_off_capability_gate_validation_and_mobile_owner_enforcement() {
    let fx = AutoUpdateFx::start(&[]).await;
    let claude = fx.install_fake_cli("claude", "1.9.0", "1.10.0");
    let codex = fx.install_fake_cli("codex", "0.179.0", "0.180.0");
    let agy = fx.install_fake_cli("agy", "1.6.0", "1.6.1");

    let pub_secs = BASE_EPOCH - AUTO_UPDATE_SOAK_WINDOW_SECS - 120;
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.10.0", pub_secs),
    );
    fx.candidates.set(
        SupportedProvider::Codex,
        stable_candidate("0.180.0", pub_secs),
    );
    fx.candidates
        .set(SupportedProvider::Agy, stable_candidate("1.6.1", pub_secs));

    let (snap_st, snap) = fx.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["providers.cli_update"]["state"],
        "available"
    );
    assert_eq!(
        snap["capabilities"]["items"]["providers.cli_auto_update"]["state"],
        "unavailable"
    );
    assert_eq!(
        snap["capabilities"]["items"]["providers.cli_auto_update"]["reason"],
        "disabled"
    );

    for provider in SupportedProvider::ALL {
        let (st, status) = fx
            .req(
                Method::GET,
                &format!("/api/providers/{}/update", provider.id()),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{status}");
        assert_eq!(status["autoUpdate"]["enabled"], false);
        assert_eq!(status["autoUpdate"]["effectiveEnabled"], false);
        assert_eq!(status["autoUpdate"]["eligible"], false);

        let tick = fx
            .server()
            .trigger_provider_auto_update_tick(provider)
            .await;
        assert!(
            matches!(tick, AutoUpdateTickOutcome::Skipped { .. }),
            "{tick:?}"
        );
    }
    assert_eq!(claude.update_count(), 0);
    assert_eq!(codex.update_count(), 0);
    assert_eq!(agy.update_count(), 0);

    let (st, patched) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let (st, status_disabled_cap) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_disabled_cap["autoUpdate"]["enabled"], true);
    assert_eq!(status_disabled_cap["autoUpdate"]["effectiveEnabled"], false);
    assert_eq!(status_disabled_cap["autoUpdate"]["eligible"], false);
    let tick_disabled_cap = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(matches!(
        tick_disabled_cap,
        AutoUpdateTickOutcome::Skipped { .. }
    ));
    assert_eq!(claude.update_count(), 0);

    for bad_patch in [
        json!({ "providers": { "cliAutoUpdate": "yes" } }),
        json!({ "providers": { "cliAutoUpdate": { "unknown-cli": { "enabled": true } } } }),
        json!({ "providers": { "cliAutoUpdate": { "anthropic-messages": { "enabled": true } } } }),
        json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": "true" } } } }),
        json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true, "extra": 1 } } } }),
    ] {
        let (bad_st, bad_body) = fx
            .req(Method::PATCH, "/api/settings", Some(bad_patch))
            .await;
        assert_eq!(bad_st, StatusCode::BAD_REQUEST, "{bad_body}");
        assert_eq!(bad_body["error"]["code"], "invalid_settings_patch");
    }

    for (scope, expected_settings_code) in [
        ("mobile:standard", "owner_required"),
        ("mobile:readonly", "forbidden"),
    ] {
        let mob_tok = fx.pair_mobile_token(scope).await;
        let (mob_st, mob_body) = fx
            .req_with_token(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "providers": { "cliAutoUpdate": { "codex": { "enabled": true } } } })),
                Some(&mob_tok),
            )
            .await;
        assert_eq!(mob_st, StatusCode::FORBIDDEN, "{mob_body}");
        assert_eq!(mob_body["error"]["code"], expected_settings_code);

        let (mob_get_st, mob_get_body) = fx
            .req_with_token(
                Method::GET,
                "/api/providers/claude/update",
                None,
                Some(&mob_tok),
            )
            .await;
        assert_eq!(mob_get_st, StatusCode::FORBIDDEN, "{mob_get_body}");
        let (mob_post_st, mob_post_body) = fx
            .req_with_token(
                Method::POST,
                "/api/providers/claude/update",
                None,
                Some(&mob_tok),
            )
            .await;
        assert_eq!(mob_post_st, StatusCode::FORBIDDEN, "{mob_post_body}");
    }

    let (allow_switch_st, allow_switch_body) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowConversationAccountSwitch": true } })),
        )
        .await;
    assert_eq!(allow_switch_st, StatusCode::OK, "{allow_switch_body}");

    for (scope, expected_settings_code) in [
        ("mobile:standard", "owner_required"),
        ("mobile:readonly", "forbidden"),
    ] {
        let mob_tok = fx.pair_mobile_token(scope).await;
        let (mob_get_st, mob_get_body) = fx
            .req_with_token(
                Method::GET,
                "/api/providers/claude/update",
                None,
                Some(&mob_tok),
            )
            .await;
        assert_eq!(mob_get_st, StatusCode::FORBIDDEN, "{mob_get_body}");
        let (mob_post_st, mob_post_body) = fx
            .req_with_token(
                Method::POST,
                "/api/providers/claude/update",
                None,
                Some(&mob_tok),
            )
            .await;
        assert_eq!(mob_post_st, StatusCode::FORBIDDEN, "{mob_post_body}");
        let (mob_patch_st, mob_patch_body) = fx
            .req_with_token(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "providers": { "cliAutoUpdate": { "codex": { "enabled": true } } } })),
                Some(&mob_tok),
            )
            .await;
        assert_eq!(mob_patch_st, StatusCode::FORBIDDEN, "{mob_patch_body}");
        assert_eq!(mob_patch_body["error"]["code"], expected_settings_code);
    }
    assert_eq!(claude.update_count(), 0);
    assert_eq!(codex.update_count(), 0);

    let mut unsupported = stable_candidate("0.180.0", pub_secs);
    unsupported.install_method_supported = false;
    unsupported.check_status = ProviderCliUpdateCheckStatus::UnsupportedInstallMethod;
    fx.candidates.set(SupportedProvider::Codex, unsupported);
    let (unsup_st, unsup_body) = fx
        .req(Method::POST, "/api/providers/codex/update", None)
        .await;
    assert_eq!(unsup_st, StatusCode::CONFLICT, "{unsup_body}");
    assert_eq!(unsup_body["error"]["code"], "provider_update_unsupported");
    assert_eq!(codex.update_count(), 0);
}

#[tokio::test]
async fn synthetic_clock_24h_soak_clock_regression_and_mid_timer_consent_revocation() {
    let fx = AutoUpdateFx::start(&[SupportedProvider::Claude]).await;
    let (snap_st, snap) = fx.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["providers.cli_update"]["state"],
        "available"
    );
    assert_eq!(
        snap["capabilities"]["items"]["providers.cli_auto_update"]["state"],
        "available"
    );
    let claude = fx.install_fake_cli("claude", "1.9.0", "1.10.0");

    let published_secs = BASE_EPOCH;
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.10.0", published_secs),
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    fx.clock
        .set_wall_secs(Some(published_secs + AUTO_UPDATE_SOAK_WINDOW_SECS - 1));
    let before = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            before,
            AutoUpdateTickOutcome::Deferred { ref reason, .. } if reason == "release_soak_pending"
        ),
        "{before:?}"
    );
    assert_eq!(claude.update_count(), 0);

    fx.clock.regress_wall_secs(600);
    let regressed = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            regressed,
            AutoUpdateTickOutcome::Skipped { ref reason }
                if reason == "skip_clock_or_publish_time_uncertain"
        ),
        "{regressed:?}"
    );
    assert_eq!(claude.update_count(), 0);

    let (st_off, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": false } } } })),
        )
        .await;
    assert_eq!(st_off, StatusCode::OK);

    fx.clock
        .set_wall_secs(Some(published_secs + AUTO_UPDATE_SOAK_WINDOW_SECS + 10));
    let after_revoke = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            after_revoke,
            AutoUpdateTickOutcome::Skipped { ref reason } if reason == "skip_auto_disabled"
        ),
        "{after_revoke:?}"
    );
    assert_eq!(claude.update_count(), 0);

    let (st_on, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st_on, StatusCode::OK);

    fx.clock
        .set_wall_secs(Some(published_secs + AUTO_UPDATE_SOAK_WINDOW_SECS));
    let exact = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            exact,
            AutoUpdateTickOutcome::Started { ref target_version } if target_version == "1.10.0"
        ),
        "{exact:?}"
    );
    let settled = fx.wait_idle("claude").await;
    assert_eq!(settled["currentVersion"], "1.10.0");
    assert_eq!(settled["lastUpdate"]["outcome"], "updated");
    assert_eq!(settled["lastUpdate"]["outcomeDetail"], "upgraded");
    assert_eq!(settled["lastUpdate"]["trigger"], "auto");
    assert_eq!(claude.update_count(), 1);
    assert_eq!(claude.turn_count(), 0);

    let repeat = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(matches!(repeat, AutoUpdateTickOutcome::Skipped { .. }));
    assert_eq!(claude.update_count(), 1);
}

#[tokio::test]
async fn transient_retry_cap_persists_across_restart_and_permanent_uncertain_never_retry() {
    let mut fx = AutoUpdateFx::start(&[SupportedProvider::Claude, SupportedProvider::Codex]).await;
    let claude = fx.install_fake_cli("claude", "1.9.0", "1.10.0");
    let codex = fx.install_fake_cli("codex", "2.0.0", "1.9.0");

    let pub_secs = BASE_EPOCH - AUTO_UPDATE_SOAK_WINDOW_SECS - 60;
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.10.0", pub_secs),
    );
    fx.candidates.set(
        SupportedProvider::Codex,
        stable_candidate("2.1.0", pub_secs),
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "cliAutoUpdate": {
                        "claude": { "enabled": true },
                        "codex": { "enabled": true }
                    }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    fs::write(&claude.exit_code_file, "1\n").expect("fail exit");
    fs::write(&claude.stderr_file, "HTTP 503 Service Unavailable\n").expect("transient err");

    let first = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(matches!(first, AutoUpdateTickOutcome::Started { .. }));
    let after_first = fx.wait_idle("claude").await;
    assert_eq!(after_first["lastUpdate"]["outcome"], "failed");
    assert_eq!(
        after_first["lastUpdate"]["outcomeDetail"],
        "transient_network"
    );
    assert_eq!(after_first["lastUpdate"]["failureClass"], "transient");
    assert_eq!(after_first["autoUpdate"]["retryCount"], 0);
    assert_eq!(claude.update_count(), 1);

    fx.clock.advance_secs(AUTO_UPDATE_RETRY_BACKOFF_SECS - 1);
    let too_soon = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            too_soon,
            AutoUpdateTickOutcome::Deferred { ref reason, .. } if reason == "retry_backoff"
        ),
        "{too_soon:?}"
    );
    assert_eq!(claude.update_count(), 1);

    fx.clock.advance_secs(1);
    let second = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(matches!(second, AutoUpdateTickOutcome::Started { .. }));
    let after_second = fx.wait_idle("claude").await;
    assert_eq!(after_second["lastUpdate"]["outcome"], "failed");
    assert_eq!(after_second["autoUpdate"]["retryCount"], 1);
    assert_eq!(claude.update_count(), 2);

    fx.shutdown_server().await;
    fx.clock.advance_secs(AUTO_UPDATE_RETRY_BACKOFF_SECS * 2);
    fx.boot_server(HostMode::Normal).await;

    let after_restart_status = fx.wait_idle("claude").await;
    assert_eq!(after_restart_status["autoUpdate"]["retryCount"], 1);
    let exhausted = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            exhausted,
            AutoUpdateTickOutcome::Skipped { ref reason }
                if reason == "skip_auto_paused_or_retry_exhausted"
        ),
        "{exhausted:?}"
    );
    assert_eq!(claude.update_count(), 2);

    let downgrade_run = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Codex)
        .await;
    assert!(matches!(
        downgrade_run,
        AutoUpdateTickOutcome::Started { .. }
    ));
    let codex_after = fx.wait_idle("codex").await;
    assert_eq!(codex_after["lastUpdate"]["outcome"], "failed");
    assert_eq!(codex_after["lastUpdate"]["outcomeDetail"], "downgraded");
    assert_eq!(codex_after["lastUpdate"]["failureClass"], "permanent");
    assert_eq!(codex_after["autoUpdate"]["autoPausedReason"], "downgraded");
    assert_eq!(codex.update_count(), 1);

    fx.clock.advance_secs(AUTO_UPDATE_RETRY_BACKOFF_SECS * 2);
    let no_retry_perm = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Codex)
        .await;
    assert!(
        matches!(
            no_retry_perm,
            AutoUpdateTickOutcome::Skipped { ref reason }
                if reason == "skip_auto_paused_or_retry_exhausted"
        ),
        "{no_retry_perm:?}"
    );
    assert_eq!(codex.update_count(), 1);
}

#[tokio::test]
async fn idle_protection_concurrent_lock_and_interrupted_restart_recovery() {
    let mut fx = AutoUpdateFx::start(&[SupportedProvider::Claude]).await;
    let claude = fx.install_fake_cli("claude", "1.9.0", "1.10.0");
    let pub_secs = BASE_EPOCH - AUTO_UPDATE_SOAK_WINDOW_SECS - 60;
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.10.0", pub_secs),
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let db = DeskDb::open(&fx.data_dir.join("agentflow.db"), None).expect("open db");
    let action_hash = compute_tool_action_hash(
        "sess-auto-1",
        "turn-auto-1",
        "claude",
        "req-auto-1",
        "Edit",
        &json!({"file":"a.rs"}),
    );
    let created_at = format_epoch_rfc3339(BASE_EPOCH - 10).expect("ts");
    let expires_at = format_epoch_rfc3339(BASE_EPOCH + 3600).expect("exp");
    db.create_session_tool_approval(&CreateSessionToolApprovalInput {
        approval_id: "appr-auto-1",
        session_id: "sess-auto-1",
        turn_id: "turn-auto-1",
        provider: "claude",
        request_id: "req-auto-1",
        tool_name: "Edit",
        tool_input: &json!({"file":"a.rs"}),
        risk_level: ToolApprovalRiskLevel::Medium,
        security_warning: None,
        action_hash: &action_hash,
        created_at: &created_at,
        expires_at: &expires_at,
    })
    .expect("create approval");

    let defer_appr = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            defer_appr,
            AutoUpdateTickOutcome::Deferred { ref reason, .. } if reason == "approval_pending"
        ),
        "{defer_appr:?}"
    );
    let (manual_appr_st, manual_appr_body) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(manual_appr_st, StatusCode::CONFLICT, "{manual_appr_body}");
    assert_eq!(
        manual_appr_body["error"]["code"],
        "provider_update_deferred"
    );
    assert_eq!(manual_appr_body["error"]["deferReason"], "approval_pending");
    assert_eq!(claude.update_count(), 0);

    db.expire_pending_session_tool_approvals(
        false,
        "resolved_for_test",
        &format_epoch_rfc3339(BASE_EPOCH).expect("now"),
    )
    .expect("expire approval");

    let mgr = fx.server().provider_update_manager();
    let auth_guard = mgr.begin_auth_flow(SupportedProvider::Claude);
    let defer_auth = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            defer_auth,
            AutoUpdateTickOutcome::Deferred { ref reason, .. } if reason == "auth_in_progress"
        ),
        "{defer_auth:?}"
    );
    let (manual_auth_st, manual_auth_body) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(manual_auth_st, StatusCode::CONFLICT, "{manual_auth_body}");
    assert_eq!(manual_auth_body["error"]["deferReason"], "auth_in_progress");
    drop(auth_guard);

    let turn_guard = mgr
        .try_acquire_turn_guard(SupportedProvider::Claude)
        .expect("turn guard");
    let defer_turn = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            defer_turn,
            AutoUpdateTickOutcome::Deferred { ref reason, .. }
                if reason == "provider_turn_running"
        ),
        "{defer_turn:?}"
    );
    drop(turn_guard);
    assert_eq!(claude.update_count(), 0);

    fs::write(&claude.gate_file, "hold").expect("gate");
    let manual_fut = fx.req(Method::POST, "/api/providers/claude/update", None);
    let auto_fut = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude);
    let ((man_st, man_body), auto_out) = tokio::join!(manual_fut, auto_fut);
    let one_started = (man_st == StatusCode::ACCEPTED
        && matches!(
            auto_out,
            AutoUpdateTickOutcome::Deferred { ref reason, .. } if reason == "update_in_progress"
        ))
        || (man_st == StatusCode::CONFLICT
            && man_body["error"]["code"] == "provider_update_in_progress"
            && matches!(auto_out, AutoUpdateTickOutcome::Started { .. }));
    assert!(
        one_started,
        "expected exactly one winner: manual=({man_st}, {man_body}), auto={auto_out:?}"
    );
    let _ = fs::remove_file(&claude.gate_file);
    let settled = fx.wait_idle("claude").await;
    assert_eq!(settled["currentVersion"], "1.10.0");
    assert_eq!(claude.update_count(), 1);

    fx.shutdown_server().await;
    let store_path = fx.data_dir.join("provider-updates.json");
    let mut raw_store: Value =
        serde_json::from_str(&fs::read_to_string(&store_path).expect("read store"))
            .expect("parse store");
    raw_store["providers"]["claude"]["activeUpdate"] = serde_json::to_value(ActiveUpdateRecord {
        started_at: "2026-12-19T00:00:00Z".to_string(),
        before_version: Some("1.10.0".to_string()),
        trigger: Some(ProviderCliUpdateTrigger::Auto),
        target_version: Some("1.11.0".to_string()),
        executable_path: Some(fx.bin_dir.join("claude").display().to_string()),
    })
    .expect("encode active");
    fs::write(
        &store_path,
        serde_json::to_vec_pretty(&raw_store).expect("ser"),
    )
    .expect("write store");
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.11.0", pub_secs),
    );
    fs::write(&claude.next_ver_file, "1.11.0\n").expect("next ver");

    fx.boot_server(HostMode::Normal).await;
    let recovered = fx.wait_idle("claude").await;
    assert_eq!(recovered["state"], "idle");
    assert_eq!(recovered["lastUpdate"]["outcome"], "failed");
    assert_eq!(recovered["lastUpdate"]["outcomeDetail"], "server_restarted");
    assert_eq!(recovered["lastUpdate"]["failureClass"], "uncertain");

    let no_blind_rerun = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            no_blind_rerun,
            AutoUpdateTickOutcome::Skipped { ref reason }
                if reason == "skip_auto_paused_or_retry_exhausted"
        ),
        "{no_blind_rerun:?}"
    );
    assert_eq!(claude.update_count(), 1);
}

#[tokio::test]
async fn pre_post_verification_stale_probe_guard_and_partial_failure_pause_recovery() {
    let mut fx = AutoUpdateFx::start(&[SupportedProvider::Claude]).await;
    let hook = Arc::new(ControlledProbeHook::new());
    fx.probe_hook = Some(Arc::clone(&hook));
    fx.server()
        .provider_update_manager()
        .set_post_update_probe_hook(Arc::clone(&hook) as Arc<_>);

    let claude = fx.install_fake_cli("claude", "1.9.0", "1.10.0");
    let pub_secs = BASE_EPOCH - AUTO_UPDATE_SOAK_WINDOW_SECS - 60;
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.10.0", pub_secs),
    );

    let skill_dir = fx
        .home_dir
        .join(".claude")
        .join("skills")
        .join("skill-alpha");
    fs::create_dir_all(&skill_dir).expect("mkdir skill");
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: skill-alpha\ndescription: demo\n---\nBody\n",
    )
    .expect("write skill");

    let db = DeskDb::open(&fx.data_dir.join("agentflow.db"), None).expect("open db");
    let acc1 = db
        .create_provider_account(&json!({
            "providerKind": "claude",
            "label": "Account 1",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir"
        }))
        .expect("create acc1");
    let acc2 = db
        .create_provider_account(&json!({
            "providerKind": "claude",
            "label": "Account 2",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir"
        }))
        .expect("create acc2");
    let acc1_id = acc1["id"].as_str().expect("acc1 id").to_string();
    let acc2_id = acc2["id"].as_str().expect("acc2 id").to_string();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO mcp_marketplace_installs \
             (install_id, catalog_id, name, title_ko, publisher, trust_tier, category, \
              transport, risk_tier, pinned_version, enabled, spec_without_secrets_json, \
              vault_refs_json, required_secrets_json, target_providers_json, \
              target_bot_ids_json, tool_manifest_sha256, last_test_ok, installed_at, updated_at) \
             VALUES ('mcp-1', 'cat-1', 'MCP One', 'MCP 1', 'pub', 'verified_official', 'dev_code', \
                     'stdio', 'read_only', '1.0.0', 1, '{}', '{}', '[]', '[\"claude\"]', \
                     '[]', NULL, 1, 1000, 1000)",
            [],
        )?;
        Ok(())
    })
    .expect("insert mcp");

    {
        let mut pre_a = hook.pre_auth.lock().unwrap_or_else(|p| p.into_inner());
        pre_a.insert(
            acc1_id.clone(),
            AccountAuthCheckState::Authenticated {
                identity: Some("user1@example.com".to_string()),
            },
        );
        pre_a.insert(
            acc2_id.clone(),
            AccountAuthCheckState::Authenticated {
                identity: Some("user2@example.com".to_string()),
            },
        );
        let mut post_a = hook.post_auth.lock().unwrap_or_else(|p| p.into_inner());
        post_a.insert(
            acc1_id.clone(),
            AccountAuthCheckState::Authenticated {
                identity: Some("user1@example.com".to_string()),
            },
        );
        post_a.insert(
            acc2_id.clone(),
            AccountAuthCheckState::Authenticated {
                identity: Some("user2@example.com".to_string()),
            },
        );
        hook.pre_models
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert("claude-sonnet".to_string());
        hook.post_models
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert("claude-sonnet".to_string());
    }

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let mgr = fx.server().provider_update_manager();
    let stale_epoch = mgr.begin_verification_probe_epoch(SupportedProvider::Claude);

    let ok_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(matches!(ok_tick, AutoUpdateTickOutcome::Started { .. }));
    let ok_status = fx.wait_idle("claude").await;
    assert_eq!(ok_status["lastUpdate"]["outcome"], "updated");
    assert_eq!(ok_status["postUpdateCheck"]["status"], "passed");
    assert_eq!(ok_status["postUpdateCheck"]["issues"], json!([]));
    assert_eq!(claude.turn_count(), 0);
    assert!(hook.auth_probe_calls.load(Ordering::SeqCst) >= 4);

    let stale_accepted = mgr.commit_post_update_check_if_current(
        &fx.data_dir,
        SupportedProvider::Claude,
        stale_epoch,
        ProviderCliPostUpdateCheck {
            status: ProviderCliPostUpdateCheckStatus::Degraded,
            issues: vec!["stale_probe_should_be_ignored".to_string()],
        },
    );
    assert!(!stale_accepted);
    let after_stale = fx.wait_idle("claude").await;
    assert_eq!(after_stale["postUpdateCheck"]["status"], "passed");

    fs::write(&claude.next_ver_file, "1.11.0\n").expect("next ver 1.11");
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.11.0", pub_secs),
    );
    {
        let mut post_a = hook.post_auth.lock().unwrap_or_else(|p| p.into_inner());
        post_a.insert(
            acc1_id.clone(),
            AccountAuthCheckState::CheckFailed {
                reason_code: "status_probe_timeout".to_string(),
            },
        );
    }

    let check_fail_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(matches!(
        check_fail_tick,
        AutoUpdateTickOutcome::Started { .. }
    ));
    let check_fail_status = fx.wait_idle("claude").await;
    assert_eq!(check_fail_status["lastUpdate"]["outcome"], "updated");
    assert_eq!(check_fail_status["postUpdateCheck"]["status"], "unverified");
    assert_eq!(
        check_fail_status["postUpdateCheck"]["issues"],
        json!([format!("account_status_check_failed:{acc1_id}")])
    );
    assert_eq!(
        check_fail_status["autoUpdate"]["autoPausedReason"],
        format!("account_status_check_failed:{acc1_id}")
    );
    assert_eq!(claude.turn_count(), 0);

    let (st_off, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": false } } } })),
        )
        .await;
    assert_eq!(st_off, StatusCode::OK);
    let (st_on, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st_on, StatusCode::OK);

    let after_toggle = fx.wait_idle("claude").await;
    assert_eq!(after_toggle["autoUpdate"]["autoPausedReason"], Value::Null);

    fs::write(&claude.next_ver_file, "1.12.0\n").expect("next ver 1.12");
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.12.0", pub_secs),
    );
    {
        let mut post_a = hook.post_auth.lock().unwrap_or_else(|p| p.into_inner());
        post_a.insert(
            acc1_id.clone(),
            AccountAuthCheckState::Authenticated {
                identity: Some("user1@example.com".to_string()),
            },
        );
        post_a.insert(acc2_id.clone(), AccountAuthCheckState::Unauthenticated);
        hook.post_mcp_disconnected
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert("mcp-1".to_string());
        hook.post_drop_skills
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert("skill-alpha".to_string());
    }

    let degraded_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(matches!(
        degraded_tick,
        AutoUpdateTickOutcome::Started { .. }
    ));
    let degraded_status = fx.wait_idle("claude").await;
    assert_eq!(degraded_status["lastUpdate"]["outcome"], "updated");
    assert_eq!(degraded_status["postUpdateCheck"]["status"], "degraded");
    let issues = degraded_status["postUpdateCheck"]["issues"]
        .as_array()
        .expect("issues array");
    assert!(
        issues
            .iter()
            .any(|v| v == &format!("account_unauthenticated:{acc2_id}"))
    );
    assert!(
        issues
            .iter()
            .any(|v| v == "mcp_missing_or_disconnected:mcp-1")
    );
    assert!(
        issues
            .iter()
            .any(|v| v == "skills_missing_or_permission_changed:skill-alpha")
    );
    assert!(degraded_status["autoUpdate"]["autoPausedReason"].is_string());

    fs::write(&claude.next_ver_file, "1.13.0\n").expect("next ver 1.13");
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.13.0", pub_secs),
    );
    let paused_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            paused_tick,
            AutoUpdateTickOutcome::Skipped { ref reason }
                if reason == "skip_auto_paused_or_retry_exhausted"
        ),
        "{paused_tick:?}"
    );
    assert!(claude.ver_file.exists());
    assert_eq!(
        fs::read_to_string(&claude.ver_file).expect("ver").trim(),
        "1.12.0"
    );

    {
        let mut post_a = hook.post_auth.lock().unwrap_or_else(|p| p.into_inner());
        post_a.insert(
            acc2_id.clone(),
            AccountAuthCheckState::Authenticated {
                identity: Some("user2@example.com".to_string()),
            },
        );
        hook.post_mcp_disconnected
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        hook.post_drop_skills
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }
    let (man_st, _) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(man_st, StatusCode::ACCEPTED);
    let recovered_manual = fx.wait_idle("claude").await;
    assert_eq!(recovered_manual["lastUpdate"]["outcome"], "updated");
    assert_eq!(recovered_manual["postUpdateCheck"]["status"], "passed");
    assert_eq!(
        recovered_manual["autoUpdate"]["autoPausedReason"],
        Value::Null
    );
    assert_eq!(claude.turn_count(), 0);
}

#[tokio::test]
async fn http_login_routes_defer_updates_and_clear_on_lease_expiry_or_ready_probe() {
    let fx = AutoUpdateFx::start(&[SupportedProvider::Claude]).await;
    let claude = fx.install_fake_cli("claude", "1.9.0", "1.10.0");
    let pub_secs = BASE_EPOCH - AUTO_UPDATE_SOAK_WINDOW_SECS - 60;
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.10.0", pub_secs),
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (login_st, _) = fx.req(Method::POST, "/api/setup/login/claude", None).await;
    assert_eq!(login_st, StatusCode::OK);

    let defer_auto = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            defer_auto,
            AutoUpdateTickOutcome::Deferred { ref reason, .. } if reason == "auth_in_progress"
        ),
        "{defer_auto:?}"
    );
    let _ = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;

    let (manual_st, manual_body) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(manual_st, StatusCode::CONFLICT, "{manual_body}");
    assert_eq!(manual_body["error"]["code"], "provider_update_deferred");
    assert_eq!(manual_body["error"]["deferReason"], "auth_in_progress");
    assert_eq!(claude.update_count(), 0);

    let persisted = fx
        .server()
        .provider_update_manager()
        .read_persisted_entry_for_test(&fx.data_dir, SupportedProvider::Claude);
    let auth_defer_audits = persisted
        .audit_log
        .iter()
        .filter(|e| e.outcome == "deferred" && e.reason_code.as_deref() == Some("auth_in_progress"))
        .count();
    assert_eq!(auth_defer_audits, 1);

    fx.clock
        .advance_secs(DEFAULT_AUTH_FLOW_LEASE_SECS as i64 + 1);
    let expired_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(expired_tick, AutoUpdateTickOutcome::Started { .. }),
        "{expired_tick:?}"
    );
    let settled = fx.wait_idle("claude").await;
    assert_eq!(settled["currentVersion"], "1.10.0");
    assert_eq!(claude.update_count(), 1);

    let db = DeskDb::open(&fx.data_dir.join("agentflow.db"), None).expect("open db");
    let acc = db
        .create_provider_account(&json!({
            "providerKind": "claude",
            "label": "Claude Auth Test",
            "authMode": "subscription_cli",
            "profileIsolation": "host_default"
        }))
        .expect("create claude account");
    let acc_id = acc["id"].as_str().expect("account id");

    let (cmd_st, _) = fx
        .req(
            Method::POST,
            &format!("/api/provider-accounts/{acc_id}/login-command"),
            None,
        )
        .await;
    assert_eq!(cmd_st, StatusCode::OK);

    let (blocked_st, blocked_body) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(blocked_st, StatusCode::CONFLICT, "{blocked_body}");
    assert_eq!(blocked_body["error"]["deferReason"], "auth_in_progress");

    let (probe_st, probe_body) = fx
        .req(
            Method::POST,
            &format!("/api/provider-accounts/{acc_id}/probe?refresh=1"),
            Some(json!({})),
        )
        .await;
    assert_eq!(probe_st, StatusCode::OK, "{probe_body}");

    let (unblocked_st, _) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(unblocked_st, StatusCode::ACCEPTED);
    let _ = fx.wait_idle("claude").await;
    assert_eq!(claude.turn_count(), 0);
}

#[tokio::test]
async fn forward_clock_jump_restart_epoch_seeding_and_live_mcp_executable_check() {
    let mut fx = AutoUpdateFx::start(&[SupportedProvider::Claude]).await;
    let claude = fx.install_fake_cli("claude", "1.9.0", "1.10.0");
    let pub_secs = BASE_EPOCH;
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.10.0", pub_secs),
    );

    let mcp_bin = fx.bin_dir.join("mcp-live-demo");
    fs::write(&mcp_bin, "#!/bin/sh\nexit 0\n").expect("write mcp bin");
    fs::set_permissions(&mcp_bin, fs::Permissions::from_mode(0o755)).expect("chmod mcp bin");

    let db = DeskDb::open(&fx.data_dir.join("agentflow.db"), None).expect("open db");
    let spec_json = json!({ "type": "stdio", "command": "mcp-live-demo", "args": [] }).to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO mcp_marketplace_installs \
             (install_id, catalog_id, name, title_ko, publisher, trust_tier, category, \
              transport, risk_tier, pinned_version, enabled, spec_without_secrets_json, \
              vault_refs_json, required_secrets_json, target_providers_json, \
              target_bot_ids_json, tool_manifest_sha256, last_test_ok, installed_at, updated_at) \
             VALUES ('mcp-live-1', 'cat-live', 'MCP Live', 'MCP Live', 'pub', 'verified_official', \
                     'dev_code', 'stdio', 'read_only', '1.0.0', 1, ?1, '{}', '[]', \
                     '[\"claude\"]', '[]', NULL, 1, 1000, 1000)",
            [&spec_json],
        )?;
        Ok(())
    })
    .expect("insert live mcp");

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    fx.clock.set_wall_secs(Some(pub_secs + 120));
    let soak_defer = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(matches!(
        soak_defer,
        AutoUpdateTickOutcome::Deferred { ref reason, .. } if reason == "release_soak_pending"
    ));

    fx.clock
        .jump_wall_secs_without_monotonic(AUTO_UPDATE_SOAK_WINDOW_SECS + 1000);
    let jumped = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            jumped,
            AutoUpdateTickOutcome::Skipped { ref reason }
                if reason == "skip_clock_or_publish_time_uncertain"
        ),
        "{jumped:?}"
    );
    assert_eq!(claude.update_count(), 0);

    fx.clock.advance_secs(60);
    let ok_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(ok_tick, AutoUpdateTickOutcome::Started { .. }),
        "{ok_tick:?}"
    );
    let ok_status = fx.wait_idle("claude").await;
    assert_eq!(ok_status["currentVersion"], "1.10.0");
    assert_eq!(ok_status["postUpdateCheck"]["status"], "passed");

    fx.shutdown_server().await;
    fx.boot_server(HostMode::Normal).await;

    fs::write(&claude.next_ver_file, "1.11.0\n").expect("next ver 1.11");
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.11.0", pub_secs),
    );
    let remove_cmd = format!(
        "#!/bin/sh\nif [ \"${{1:-}}\" = \"--version\" ]; then /bin/cat \"{}\"; exit 0; fi\nif [ \"${{1:-}}\" = \"update\" ]; then /bin/rm -f \"{}\"; /bin/cp \"{}\" \"{}\"; exit 0; fi\nexit 0\n",
        claude.ver_file.display(),
        mcp_bin.display(),
        claude.next_ver_file.display(),
        claude.ver_file.display(),
    );
    let claude_bin = fx.bin_dir.join("claude");
    fs::write(&claude_bin, remove_cmd).expect("rewrite claude");
    fs::set_permissions(&claude_bin, fs::Permissions::from_mode(0o755)).expect("chmod claude");

    let post_restart_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(post_restart_tick, AutoUpdateTickOutcome::Started { .. }),
        "{post_restart_tick:?}"
    );
    let degraded = fx.wait_idle("claude").await;
    assert_eq!(degraded["currentVersion"], "1.11.0");
    assert_eq!(degraded["postUpdateCheck"]["status"], "degraded");
    let issues = degraded["postUpdateCheck"]["issues"]
        .as_array()
        .expect("issues");
    assert!(
        issues
            .iter()
            .any(|v| v == "mcp_missing_or_disconnected:mcp-live-1"),
        "{issues:?}"
    );
    assert!(degraded["autoUpdate"]["autoPausedReason"].is_string());
    assert_eq!(claude.turn_count(), 0);
}

struct RevokeDuringPreUpdateHook {
    data_dir: PathBuf,
}

impl PostUpdateProbeHook for RevokeDuringPreUpdateHook {
    fn probe_account_auth<'a>(
        &'a self,
        _input: AccountAuthProbeInput<'a>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = AccountAuthCheckState> + Send + 'a>>
    {
        Box::pin(async move { AccountAuthCheckState::Authenticated { identity: None } })
    }

    fn probe_models(
        &self,
        phase: VerificationPhase,
        _provider: SupportedProvider,
        _data_dir: &Path,
        _bin: &Path,
        _probe_env: &SetupProbeEnv,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<BTreeSet<String>>> + Send + '_>>
    {
        if phase == VerificationPhase::PreUpdate {
            let settings_path = self.data_dir.join("settings.json");
            let _ = fs::write(
                &settings_path,
                serde_json::to_vec_pretty(&json!({
                    "providers": { "cliAutoUpdate": { "claude": { "enabled": false } } }
                }))
                .expect("encode revoked settings"),
            );
        }
        Box::pin(async move { Some(BTreeSet::new()) })
    }
}

#[tokio::test]
async fn pre_spawn_consent_revocation_aborts_cleanly_without_retry_or_uncertain_failure() {
    let fx = AutoUpdateFx::start(&[SupportedProvider::Claude]).await;
    let claude = fx.install_fake_cli("claude", "1.9.0", "1.10.0");
    let pub_secs = BASE_EPOCH - AUTO_UPDATE_SOAK_WINDOW_SECS - 60;
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.10.0", pub_secs),
    );

    fx.server()
        .provider_update_manager()
        .set_post_update_probe_hook(Arc::new(RevokeDuringPreUpdateHook {
            data_dir: fx.data_dir.clone(),
        }));

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(tick, AutoUpdateTickOutcome::Started { .. }),
        "{tick:?}"
    );
    let settled = fx.wait_idle("claude").await;
    assert_eq!(settled["currentVersion"], "1.9.0");
    assert_eq!(settled["lastUpdate"], Value::Null);
    assert_eq!(settled["autoUpdate"]["retryCount"], 0);
    assert_eq!(settled["autoUpdate"]["autoPausedReason"], Value::Null);
    assert_eq!(claude.update_count(), 0);
    assert_eq!(claude.turn_count(), 0);
}

#[tokio::test]
async fn real_official_lookup_pipeline_drives_24h_soak_auto_update_and_mobile_summary() {
    let pub_secs = BASE_EPOCH;
    let pub_iso = format_epoch_rfc3339(pub_secs).expect("pub iso");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock registry");
    let mock_addr = listener.local_addr().expect("mock addr");
    let base_url = format!("http://{mock_addr}");
    let gh_payload = json!({
        "tag_name": "v1.10.0",
        "draft": false,
        "prerelease": false,
        "published_at": pub_iso,
        "html_url": "https://github.com/anthropics/claude-code/releases/tag/v1.10.0"
    })
    .to_string();
    let mock_task = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let body = gh_payload.clone();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });

    let fx = AutoUpdateFx::start_real_lookup(&[], pub_secs + 120).await;
    let claude = fx.install_fake_cli("claude", "1.9.0", "1.10.0");
    set_test_provider_update_registry(
        fx.server(),
        Some(TestRegistryOverride {
            base_url,
            enable_unmapped_provider_endpoint: false,
        }),
    );

    let (st_on, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st_on, StatusCode::OK);

    let (st_closed, status_closed) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st_closed, StatusCode::OK, "{status_closed}");
    assert_eq!(status_closed["autoUpdate"]["effectiveEnabled"], false);
    assert_eq!(status_closed["autoUpdate"]["eligible"], false);
    let closed_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            closed_tick,
            AutoUpdateTickOutcome::Skipped { ref reason } if reason == "skip_auto_disabled"
        ),
        "{closed_tick:?}"
    );
    assert_eq!(claude.update_count(), 0);

    fx.server()
        .provider_update_manager()
        .set_opt_in_auto_update_override_for_test(SupportedProvider::Codex, Some(true));

    let (snap_other_st, snap_other) = fx.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_other_st, StatusCode::OK, "{snap_other}");
    assert_eq!(
        snap_other["capabilities"]["items"]["providers.cli_auto_update"]["state"],
        "available"
    );

    let (st_other, status_other) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st_other, StatusCode::OK, "{status_other}");
    assert_eq!(status_other["currentVersion"], "1.9.0");
    assert_eq!(status_other["latestVersion"], "1.10.0");
    assert_eq!(status_other["newVersionAvailable"], true);
    assert_eq!(status_other["checkStatus"], "update_available");
    assert_eq!(status_other["autoUpdate"]["enabled"], true);
    assert_eq!(status_other["autoUpdate"]["effectiveEnabled"], false);
    assert_eq!(status_other["autoUpdate"]["eligible"], false);

    let other_provider_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            other_provider_tick,
            AutoUpdateTickOutcome::Skipped { ref reason } if reason == "skip_auto_disabled"
        ),
        "{other_provider_tick:?}"
    );
    assert_eq!(claude.update_count(), 0);

    fx.server()
        .provider_update_manager()
        .set_opt_in_auto_update_override_for_test(SupportedProvider::Codex, None);

    fx.server()
        .provider_update_manager()
        .set_opt_in_auto_update_override_for_test(SupportedProvider::Claude, Some(true));

    let (st_get, status_before) = fx
        .req(Method::GET, "/api/providers/claude/update", None)
        .await;
    assert_eq!(st_get, StatusCode::OK, "{status_before}");
    assert_eq!(status_before["currentVersion"], "1.9.0");
    assert_eq!(status_before["latestVersion"], "1.10.0");
    assert_eq!(status_before["newVersionAvailable"], true);
    assert_eq!(status_before["checkStatus"], "update_available");
    assert_eq!(
        status_before["autoUpdate"]["deferReason"],
        "release_soak_pending"
    );

    let before_soak = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            before_soak,
            AutoUpdateTickOutcome::Deferred { ref reason, .. } if reason == "release_soak_pending"
        ),
        "{before_soak:?}"
    );
    assert_eq!(claude.update_count(), 0);

    fx.clock.advance_secs(AUTO_UPDATE_SOAK_WINDOW_SECS);
    let after_soak = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            after_soak,
            AutoUpdateTickOutcome::Started { ref target_version } if target_version == "1.10.0"
        ),
        "{after_soak:?}"
    );
    let settled = fx.wait_idle("claude").await;
    assert_eq!(settled["currentVersion"], "1.10.0");
    assert_eq!(settled["lastUpdate"]["outcome"], "updated");
    assert_eq!(settled["lastUpdate"]["outcomeDetail"], "upgraded");
    assert_eq!(settled["lastUpdate"]["trigger"], "auto");
    assert_eq!(settled["postUpdateCheck"]["status"], "passed");
    assert_eq!(claude.update_count(), 1);
    assert_eq!(claude.turn_count(), 0);

    let (upd_st, upd_body) = fx.req(Method::GET, "/api/updates", None).await;
    assert_eq!(upd_st, StatusCode::OK, "{upd_body}");
    let summary = upd_body["cliUpdateSummary"]
        .as_array()
        .expect("cliUpdateSummary array");
    assert!(
        summary
            .iter()
            .any(|item| item["provider"] == "claude" && item["currentVersion"] == "1.10.0"),
        "{summary:?}"
    );

    mock_task.abort();
}

#[tokio::test]
async fn auto_unchanged_pauses_without_loop_isolated_claude_dir_verified_and_per_account_auth_leases()
 {
    let fx = AutoUpdateFx::start(&[SupportedProvider::Claude]).await;
    let claude = fx.install_fake_cli("claude", "1.9.0", "1.9.0");
    let pub_secs = BASE_EPOCH - AUTO_UPDATE_SOAK_WINDOW_SECS - 60;
    fx.candidates.set(
        SupportedProvider::Claude,
        stable_candidate("1.10.0", pub_secs),
    );

    let (st, _) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "claude": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let first_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(matches!(first_tick, AutoUpdateTickOutcome::Started { .. }));
    let after_unchanged = fx.wait_idle("claude").await;
    assert_eq!(after_unchanged["lastUpdate"]["outcome"], "unchanged");
    assert_eq!(
        after_unchanged["autoUpdate"]["autoPausedReason"],
        "update_unchanged"
    );
    assert_eq!(claude.update_count(), 1);

    let second_tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Claude)
        .await;
    assert!(
        matches!(
            second_tick,
            AutoUpdateTickOutcome::Skipped { ref reason }
                if reason == "skip_auto_paused_or_retry_exhausted"
        ),
        "{second_tick:?}"
    );
    assert_eq!(claude.update_count(), 1);

    let db = DeskDb::open(&fx.data_dir.join("agentflow.db"), None).expect("open db");
    let acc_a = db
        .create_provider_account(&json!({
            "providerKind": "claude",
            "label": "Iso A",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/iso-a"
        }))
        .expect("create iso a");
    let acc_b = db
        .create_provider_account(&json!({
            "providerKind": "claude",
            "label": "Iso B",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/iso-b"
        }))
        .expect("create iso b");
    let acc_a_id = acc_a["id"].as_str().expect("id a").to_string();
    let acc_b_id = acc_b["id"].as_str().expect("id b").to_string();
    let dir_a = fx.data_dir.join("profiles").join("iso-a");
    let dir_b = fx.data_dir.join("profiles").join("iso-b");
    fs::create_dir_all(&dir_a).expect("mkdir a");
    fs::create_dir_all(&dir_b).expect("mkdir b");
    let marker_a = dir_a.join("authed.flag");
    let marker_b = dir_b.join("authed.flag");
    fs::write(&marker_a, "acct-a").expect("flag a");
    fs::write(&marker_b, "acct-b").expect("flag b");

    let claude_bin = fx.bin_dir.join("claude");
    let iso_script = format!(
        r#"#!/bin/sh
set -eu
if [ "${{1:-}}" = "--version" ]; then
  /bin/cat "{ver}"
  exit 0
fi
if [ "${{1:-}}" = "auth" ] && [ "${{2:-}}" = "status" ]; then
  if [ -n "${{CLAUDE_CONFIG_DIR:-}}" ] && [ -f "${{CLAUDE_CONFIG_DIR}}/authed.flag" ]; then
    id="$(/bin/cat "${{CLAUDE_CONFIG_DIR}}/authed.flag")"
    printf '{{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","configDirectory":"%s","accountUuid":"%s","email":"%s@example.com"}}\n' "$CLAUDE_CONFIG_DIR" "$id" "$id"
  else
    printf '{{"loggedIn":false,"authMethod":"none","configDirectory":"%s"}}\n' "${{CLAUDE_CONFIG_DIR:-}}"
  fi
  exit 0
fi
if [ "${{1:-}}" = "update" ]; then
  /bin/cp "{next}" "{ver}"
  /bin/rm -f "{marker_b}"
  exit 0
fi
exit 0
"#,
        ver = claude.ver_file.display(),
        next = claude.next_ver_file.display(),
        marker_b = marker_b.display(),
    );
    fs::write(&claude_bin, iso_script).expect("write iso claude");
    fs::set_permissions(&claude_bin, fs::Permissions::from_mode(0o755)).expect("chmod iso");
    fs::write(&claude.next_ver_file, "1.10.0\n").expect("next 1.10");

    let (la_st, _) = fx
        .req(
            Method::POST,
            &format!("/api/provider-accounts/{acc_a_id}/login-command"),
            None,
        )
        .await;
    assert_eq!(la_st, StatusCode::OK);
    let (lb_st, _) = fx
        .req(
            Method::POST,
            &format!("/api/provider-accounts/{acc_b_id}/login-command"),
            None,
        )
        .await;
    assert_eq!(lb_st, StatusCode::OK);

    let (pa_st, _) = fx
        .req(
            Method::POST,
            &format!("/api/provider-accounts/{acc_a_id}/probe?refresh=1"),
            Some(json!({})),
        )
        .await;
    assert_eq!(pa_st, StatusCode::OK);

    let (still_blocked_st, still_blocked_body) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(
        still_blocked_st,
        StatusCode::CONFLICT,
        "{still_blocked_body}"
    );
    assert_eq!(
        still_blocked_body["error"]["deferReason"],
        "auth_in_progress"
    );

    let (pb_st, _) = fx
        .req(
            Method::POST,
            &format!("/api/provider-accounts/{acc_b_id}/probe?refresh=1"),
            Some(json!({})),
        )
        .await;
    assert_eq!(pb_st, StatusCode::OK);

    let (man_st, _) = fx
        .req(Method::POST, "/api/providers/claude/update", None)
        .await;
    assert_eq!(man_st, StatusCode::ACCEPTED);
    let after_iso = fx.wait_idle("claude").await;
    assert_eq!(after_iso["currentVersion"], "1.10.0");
    assert_eq!(after_iso["postUpdateCheck"]["status"], "degraded");
    let issues = after_iso["postUpdateCheck"]["issues"]
        .as_array()
        .expect("issues");
    assert!(
        issues
            .iter()
            .any(|v| v == &format!("account_unauthenticated:{acc_b_id}")),
        "{issues:?}"
    );
    assert!(
        !issues
            .iter()
            .any(|v| v == &format!("account_unauthenticated:{acc_a_id}")),
        "{issues:?}"
    );
}

#[tokio::test]
async fn unsupported_provider_stays_disabled_when_global_auto_capability_is_claude_only() {
    let fx = AutoUpdateFx::start(&[SupportedProvider::Claude]).await;
    let codex = fx.install_fake_cli("codex", "0.179.0", "0.180.0");

    let pub_secs = BASE_EPOCH - AUTO_UPDATE_SOAK_WINDOW_SECS - 120;
    fx.candidates.set(
        SupportedProvider::Codex,
        stable_candidate("0.180.0", pub_secs),
    );

    let (snap_st, snap) = fx.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["providers.cli_auto_update"]["state"],
        "available"
    );

    let (patch_st, patched) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "cliAutoUpdate": { "codex": { "enabled": true } } } })),
        )
        .await;
    assert_eq!(patch_st, StatusCode::OK, "{patched}");

    let (status_st, status) = fx
        .req(Method::GET, "/api/providers/codex/update", None)
        .await;
    assert_eq!(status_st, StatusCode::OK, "{status}");
    assert_eq!(status["autoUpdate"]["enabled"], true);
    assert_eq!(status["autoUpdate"]["effectiveEnabled"], false);
    assert_eq!(status["autoUpdate"]["eligible"], false);

    let tick = fx
        .server()
        .trigger_provider_auto_update_tick(SupportedProvider::Codex)
        .await;
    assert!(
        matches!(
            tick,
            AutoUpdateTickOutcome::Skipped { ref reason } if reason == "skip_auto_disabled"
        ),
        "{tick:?}"
    );
    assert_eq!(codex.update_count(), 0);
}
