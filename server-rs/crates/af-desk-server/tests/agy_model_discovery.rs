#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::model_discovery::ModelDiscoveryCache;
use af_desk_server::providers::agy::discover_agy_models_for_isolated_path;
use af_desk_server::providers::agy_model_discovery::{
    AGY_ACP_MODEL_DISCOVERY_ENABLED, AGY_DISCOVERY_CLIENT_NAME, AGY_MODEL_DISCOVERY_ACP_ARGS,
    AGY_MODELS_SUBCOMMAND_ARGS, AgyDiscoveredBaseModel, AgyModelDiscoveryOptions,
    AgyThoughtLevelSpec, UNSHIP_TRIGGER, build_acp_discovered_model_value, extract_acp_base_models,
    extract_acp_thought_levels, has_effort_suffix_matching, is_agy_reviewer_allowed_model,
    is_class_b_off, is_class_b_off_value, is_valid_agy_model_effort_pair,
    validate_agy_model_effort_pair, verify_acp_discovery_protocol_version,
};
use af_desk_server::providers::{ModelRefreshPolicy, SupportedProvider};
use af_desk_server::server::spawn_server_with_isolated_discovery;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

struct ChildServerGuard {
    child: Child,
}

impl Drop for ChildServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const TEST_TOKEN: &str = "agy-model-discovery-test-token-0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-agy-model-discovery-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_fake_agy(bin_dir: &Path, script: &str) -> PathBuf {
    fs::create_dir_all(bin_dir).expect("mkdir bin");
    let path = bin_dir.join("agy");
    fs::write(&path, script).expect("write fake agy");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake agy");
    path
}

fn isolated_path_str(bin_dir: &Path) -> String {
    format!("{}:/bin:/usr/bin", bin_dir.display())
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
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
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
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
    let parsed = serde_json::from_slice(&raw).unwrap_or_else(|_| {
        json!({
            "raw": String::from_utf8_lossy(&raw).to_string()
        })
    });
    (status, parsed)
}

async fn wait_for_turn_completed(port: u16, session_id: &str, expected_assistant_msgs: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (st, detail) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{session_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "detail={detail}");
        let items = detail["items"].as_array().expect("items array");
        let assistant_count = items
            .iter()
            .filter(|rec| rec["item"]["kind"].as_str() == Some("assistant_message"))
            .count();
        let status = detail["session"]["status"].as_str();
        if assistant_count >= expected_assistant_msgs && status == Some("idle") {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for turn completion on {session_id}; status={status:?}, assistant_count={assistant_count}, items={items:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn has_set_config_option_rpc(log: &str, config_id: &str, expected_value: &str) -> bool {
    log.lines().any(|line| {
        let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else {
            return false;
        };
        msg.get("method").and_then(Value::as_str) == Some("session/set_config_option")
            && msg.pointer("/params/configId").and_then(Value::as_str) == Some(config_id)
            && msg.pointer("/params/value").and_then(Value::as_str) == Some(expected_value)
    })
}

#[tokio::test]
async fn model_discovery_default_switch_is_on_uses_promptless_acp_and_respects_class_b_off() {
    const {
        assert!(AGY_ACP_MODEL_DISCOVERY_ENABLED);
        assert!(!UNSHIP_TRIGGER.is_empty());
    }
    let prod_opts = AgyModelDiscoveryOptions::production();
    assert!(prod_opts.acp_discovery_enabled);
    assert_eq!(prod_opts.is_acp_active(), !is_class_b_off());
    assert!(prod_opts.with_class_b_off(false).is_acp_active());
    assert!(!prod_opts.with_class_b_off(true).is_acp_active());
    assert_eq!(AGY_MODELS_SUBCOMMAND_ARGS, ["models"]);
    assert_eq!(
        AGY_MODEL_DISCOVERY_ACP_ARGS,
        ["acp", "--stdio", "--process-per-session"]
    );
    let desc = SupportedProvider::Agy.descriptor();
    assert!(desc.models.reasoning_effort);
    assert_eq!(desc.models.refresh, ModelRefreshPolicy::ManualOnly);

    let root = unique_temp_dir("default-on");
    let data_dir = root.join("data");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&home_dir).expect("home");
    let argv_log = root.join("argv.log");
    let rpc_log = root.join("rpc.log");
    let env_log = root.join("env.log");
    let mode_file = root.join("mode.txt");
    fs::write(&mode_file, "ok").expect("mode");

    let agy_bin =
        write_fake_acp_8_models_script(&bin_dir, &argv_log, &rpc_log, &env_log, &mode_file);
    let path = isolated_path_str(&bin_dir);
    let prod_no_boff = AgyModelDiscoveryOptions::production().with_class_b_off(false);
    let direct_models = discover_agy_models_for_isolated_path(
        &agy_bin,
        &path,
        home_dir.clone(),
        None,
        &prod_no_boff,
    )
    .await
    .expect("8 base models via production options");
    assert_eq!(direct_models.len(), 8);
    assert_eq!(direct_models[0]["id"], "gemini-4-neon");
    assert_eq!(
        direct_models[0]["efforts"],
        json!(["low", "medium", "high", "xhigh"])
    );
    assert_eq!(direct_models[0]["reasoningEffort"], true);

    let _ = fs::remove_file(&argv_log);
    let _ = fs::remove_file(&rpc_log);
    let cache = ModelDiscoveryCache::new_with_env(
        Some(&data_dir),
        Some(home_dir.clone()),
        Some(bin_dir.display().to_string()),
    );
    let refreshed = cache.refresh_provider(&data_dir, "agy", &[]).await;
    assert_eq!(refreshed.status, "live");
    let calls: Vec<String> = fs::read_to_string(&argv_log)
        .expect("argv log")
        .lines()
        .map(ToString::to_string)
        .collect();
    if is_class_b_off() {
        assert_eq!(refreshed.models.len(), 2);
        assert_eq!(refreshed.models[0]["id"], "gemini-4-neon-high");
        assert_eq!(refreshed.models[0]["efforts"], json!([]));
        assert_eq!(refreshed.models[0]["reasoningEffort"], false);
        assert_eq!(calls, vec!["models"]);
    } else {
        assert_eq!(refreshed.models.len(), 8);
        assert_eq!(refreshed.models[0]["id"], "gemini-4-neon");
        assert_eq!(
            refreshed.models[0]["efforts"],
            json!(["low", "medium", "high", "xhigh"])
        );
        assert_eq!(refreshed.models[0]["reasoningEffort"], true);
        assert_eq!(calls, vec!["acp --stdio --process-per-session"]);
        let rpc_text = fs::read_to_string(&rpc_log).expect("rpc log");
        assert!(!rpc_text.contains("session/prompt"));
    }

    let _ = fs::remove_file(&argv_log);
    fs::write(&mode_file, "fail").expect("mode fail");
    let fallback_cache = ModelDiscoveryCache::new_with_env(
        Some(&data_dir),
        Some(home_dir),
        Some(bin_dir.display().to_string()),
    );
    let fallback_refreshed = fallback_cache.refresh_provider(&data_dir, "agy", &[]).await;
    assert_eq!(fallback_refreshed.status, "live");
    assert_eq!(fallback_refreshed.models.len(), 2);
    assert_eq!(fallback_refreshed.models[0]["id"], "gemini-4-neon-high");
    assert_eq!(fallback_refreshed.models[0]["efforts"], json!([]));
    assert_eq!(fallback_refreshed.models[0]["reasoningEffort"], false);
    let fallback_calls: Vec<String> = fs::read_to_string(&argv_log)
        .expect("fallback argv log")
        .lines()
        .map(ToString::to_string)
        .collect();
    if is_class_b_off() {
        assert_eq!(fallback_calls, vec!["models"]);
    } else {
        assert_eq!(
            fallback_calls,
            vec!["acp --stdio --process-per-session", "models"]
        );
    }

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn model_discovery_class_b_off_disables_acp_even_when_opted_in() {
    assert!(is_class_b_off_value(Some("1")));
    assert!(!is_class_b_off_value(Some("0")));
    assert!(!is_class_b_off_value(None));
    let env_backed_opts = AgyModelDiscoveryOptions {
        acp_discovery_enabled: true,
        class_b_off: None,
        timeout: Duration::from_secs(3),
    };
    assert_eq!(env_backed_opts.is_acp_active(), !is_class_b_off());

    let root = unique_temp_dir("class-b-off");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    fs::create_dir_all(&home_dir).expect("home");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&lock_home).expect("lock");
    let argv_log = root.join("argv.log");

    let agy_bin = write_fake_agy(
        &bin_dir,
        &format!(
            "#!/bin/sh\n\
printf '%s\\n' \"$*\" >> '{}'\n\
if [ \"$1\" = \"acp\" ]; then\n\
  exit 99\n\
fi\n\
printf 'gemini-4-neon-high\\tGemini 4 Neon (High)\\n'\n",
            argv_log.display()
        ),
    );

    let path = isolated_path_str(&bin_dir);
    let prod_suppressed = AgyModelDiscoveryOptions::production().with_class_b_off(true);
    let prod_models = discover_agy_models_for_isolated_path(
        &agy_bin,
        &path,
        home_dir.clone(),
        None,
        &prod_suppressed,
    )
    .await
    .expect("prod suppressed fallback models");
    assert_eq!(prod_models.len(), 1);
    assert_eq!(prod_models[0]["id"], "gemini-4-neon-high");
    assert_eq!(prod_models[0]["reasoningEffort"], false);

    let opts =
        AgyModelDiscoveryOptions::for_test(true, Duration::from_secs(3)).with_class_b_off(true);
    let models =
        discover_agy_models_for_isolated_path(&agy_bin, &path, home_dir.clone(), None, &opts)
            .await
            .expect("fallback models");
    assert_eq!(models.len(), 1);
    assert_eq!(models[0]["id"], "gemini-4-neon-high");
    assert_eq!(models[0]["reasoningEffort"], false);

    let calls: Vec<String> = fs::read_to_string(&argv_log)
        .expect("argv log")
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(calls, vec!["models", "models"]);

    let _ = fs::remove_file(&argv_log);
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let mut child =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"))
            .env("AFDESK_B_OFF", "1")
            .env(
                "AFDESK_MIGRATIONS_DIR",
                af_desk_db::test_support::migrations_dir(),
            )
            .env("HOME", &home_dir)
            .env("PATH", format!("{}:/usr/bin:/bin", bin_dir.display()))
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--token-file",
                token_path.to_str().expect("token path"),
                "--lock-home",
                lock_home.to_str().expect("lock path"),
                "--data-dir",
                data_dir.to_str().expect("data path"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout pipe");
    let _guard = ChildServerGuard { child };
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    let n = reader.read_line(&mut ready_line).expect("ready line");
    assert!(n > 0, "server exited before ready line");
    let ready: Value = serde_json::from_str(ready_line.trim()).expect("parse ready");
    let port = ready["port"].as_u64().expect("ready port") as u16;

    let (st, refreshed) = http_req(
        port,
        Method::POST,
        "/api/providers/agy/refresh-models",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "body={refreshed}");
    assert_eq!(refreshed["status"], "live");
    assert_eq!(refreshed["models"].as_array().expect("models").len(), 1);
    assert_eq!(refreshed["models"][0]["id"], "gemini-4-neon-high");
    assert_eq!(refreshed["models"][0]["efforts"], json!([]));
    assert_eq!(refreshed["models"][0]["reasoningEffort"], false);
    let http_calls: Vec<String> = fs::read_to_string(&argv_log)
        .expect("http argv log")
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(http_calls, vec!["models"]);

    drop(_guard);
    let _ = fs::remove_dir_all(&root);
}

fn write_fake_acp_8_models_script(
    bin_dir: &Path,
    argv_log: &Path,
    rpc_log: &Path,
    env_log: &Path,
    mode_file: &Path,
) -> PathBuf {
    write_fake_agy(
        bin_dir,
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
if [ \"$AGY_CLI_FORCE_FILE_TOKEN_STORAGE\" = \"1\" ]; then\n\
  [ \"$HOME\" = \"$AGY_HOME\" ] || exit 1\n\
fi\n\
printf '%s\\n' \"$*\" >> '{}'\n\
if [ \"$1\" = \"models\" ]; then\n\
  printf 'gemini-4-neon-high\\tGemini 4 Neon (High)\\n'\n\
  printf 'gemini-pro-orchestrator\\tGemini Pro Orchestrator\\n'\n\
  exit 0\n\
fi\n\
printf 'AUTO_UPDATE=%s\\nCLAUDECODE=%s\\nANTIGRAVITY_CONV=%s\\nPWD=%s\\n' \"$AGY_CLI_DISABLE_AUTO_UPDATE\" \"$CLAUDECODE\" \"$ANTIGRAVITY_CONVERSATION_ID\" \"$(pwd)\" > '{}'\n\
mode=\"ok\"\n\
if [ -f '{}' ]; then\n\
  read -r mode < '{}'\n\
fi\n\
if [ \"$mode\" = \"fail\" ]; then\n\
  exit 1\n\
fi\n\
if [ \"$mode\" = \"hang\" ]; then\n\
  /bin/sleep 30 &\n\
  gc_pid=$!\n\
  printf '%s\\n' \"$gc_pid\" > '{}.gc.pid.tmp' && /bin/mv '{}.gc.pid.tmp' '{}.gc.pid'\n\
  wait \"$gc_pid\"\n\
fi\n\
if [ \"$mode\" = \"malformed\" ]; then\n\
  printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"truncated\\n'\n\
  printf 'not-json-at-all\\n'\n\
  exit 0\n\
fi\n\
while IFS= read -r line; do\n\
  printf '%s\\n' \"$line\" >> '{}'\n\
  case \"$line\" in\n\
    *'\"method\":\"session/prompt\"'*)\n\
      echo 'FORBIDDEN session/prompt' >&2\n\
      exit 99\n\
      ;;\n\
    *'\"method\":\"initialize\"'*)\n\
      if [ \"$mode\" = \"auth\" ]; then\n\
        echo '{{\"jsonrpc\":\"2.0\",\"id\":700,\"method\":\"authenticate\",\"params\":{{}}}}'\n\
        continue\n\
      fi\n\
      if [ \"$mode\" = \"bad_proto\" ]; then\n\
        echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":2}}}}'\n\
        continue\n\
      fi\n\
      if [ \"$mode\" = \"missing_proto\" ]; then\n\
        echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"agentInfo\":{{\"name\":\"Antigravity ACP Server\"}}}}}}'\n\
        continue\n\
      fi\n\
      if [ \"$mode\" = \"null_id_and_cross_sid\" ]; then\n\
        echo '{{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"session/request_permission\",\"params\":{{}}}}'\n\
      fi\n\
      echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1,\"agentInfo\":{{\"name\":\"Antigravity ACP Server\",\"version\":\"1.5.25\"}}}}}}'\n\
      ;;\n\
    *'\"method\":\"session/new\"'*)\n\
      if [ \"$mode\" = \"perm\" ]; then\n\
        echo '{{\"jsonrpc\":\"2.0\",\"id\":701,\"method\":\"session/request_permission\",\"params\":{{\"sessionId\":\"s-1\",\"toolCall\":{{\"toolCallId\":\"tc-1\",\"kind\":\"execute\"}},\"options\":[{{\"optionId\":\"allow-1\",\"kind\":\"allow_once\"}}]}}}}'\n\
        IFS= read -r refusal\n\
        printf '%s\\n' \"$refusal\" >> '{}'\n\
      fi\n\
      echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"sessionId\":\"acp-disc-1\",\"models\":{{\"currentModelId\":\"gemini-4-neon-high\",\"availableModels\":[{{\"modelId\":\"gemini-4-neon-high\"}},{{\"modelId\":\"gemini-4-neon-low\"}}]}},\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-4-neon\",\"options\":[{{\"value\":\"MODEL_PLACEHOLDER_M1\",\"name\":\"Placeholder\"}},{{\"value\":\"model_placeholder_lower\",\"name\":\"Placeholder Lower\"}},{{\"value\":\"gemini-4-neon\",\"name\":\"Gemini 4 Neon\"}},{{\"value\":\"gemini-4-carbon\",\"name\":\"Gemini 4 Carbon\"}},{{\"value\":\"gemini-4-hydrogen\",\"name\":\"Gemini 4 Hydrogen\"}},{{\"value\":\"gemini-pro-orchestrator-neon\",\"name\":\"Gemini Pro Orchestrator Neon\"}},{{\"value\":\"gemini-pro-orchestrator\",\"name\":\"Gemini Pro Orchestrator\"}},{{\"value\":\"gemini-pro-orchestrator-argon\",\"name\":\"Gemini Pro Orchestrator Argon\"}},{{\"value\":\"claude-opus-5-5\",\"name\":\"Claude Opus 5.5\"}},{{\"value\":\"claude-sonnet-5-5\",\"name\":\"Claude Sonnet 5.5\"}}]}},{{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"medium\"}},{{\"value\":\"high\"}},{{\"value\":\"xhigh\"}}]}}]}}}}'\n\
      ;;\n\
    *'\"method\":\"session/set_config_option\"'*)\n\
      req_id=$(printf '%s' \"$line\" | /usr/bin/sed -n 's/.*\"id\":\\([0-9][0-9]*\\).*/\\1/p')\n\
      case \"$line\" in\n\
        *'\"value\":\"gemini-4-carbon\"'*)\n\
          if [ \"$mode\" = \"eof_mid_loop\" ]; then\n\
            exit 0\n\
          elif [ \"$mode\" = \"partial_err\" ]; then\n\
            echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"error\":{{\"code\":-32000,\"message\":\"unsupported\"}}}}'\n\
          else\n\
            echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-4-carbon\"}},{{\"id\":\"thought_level\",\"currentValue\":\"medium\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"medium\"}},{{\"value\":\"high\"}}]}}]}}}}'\n\
          fi\n\
          ;;\n\
        *'\"value\":\"gemini-4-hydrogen\"'*)\n\
          if [ \"$mode\" = \"partial_err\" ]; then\n\
            echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"high\"}}]}}]}}}}'\n\
          else\n\
            echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-4-hydrogen\"}},{{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"medium\"}},{{\"value\":\"high\"}},{{\"value\":\"xhigh\"}}]}}]}}}}'\n\
          fi\n\
          ;;\n\
        *'\"value\":\"gemini-pro-orchestrator-neon\"'*)\n\
          echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-pro-orchestrator-neon\"}}]}}}}'\n\
          ;;\n\
        *'\"value\":\"gemini-pro-orchestrator\"'*)\n\
          if [ \"$mode\" = \"null_id_and_cross_sid\" ]; then\n\
            echo '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"other-session\",\"update\":{{\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-pro-orchestrator\"}},{{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"high\"}}]}}]}}}}}}'\n\
          fi\n\
          echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-pro-orchestrator\"}}]}}}}'\n\
          ;;\n\
        *'\"value\":\"gemini-pro-orchestrator-argon\"'*)\n\
          echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-pro-orchestrator-argon\"}}]}}}}'\n\
          ;;\n\
        *'\"value\":\"claude-opus-5-5\"'*)\n\
          if [ \"$mode\" = \"partial_err\" ]; then\n\
            echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-4-neon\"}},{{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"high\"}}]}}]}}}}'\n\
          else\n\
            echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"claude-opus-5-5\"}},{{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"medium\"}},{{\"value\":\"high\"}}]}}]}}}}'\n\
          fi\n\
          ;;\n\
        *'\"value\":\"claude-sonnet-5-5\"'*)\n\
          echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"claude-sonnet-5-5\"}},{{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"medium\"}},{{\"value\":\"high\"}}]}}]}}}}'\n\
          ;;\n\
        *)\n\
          echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[]}}}}'\n\
          ;;\n\
      esac\n\
      ;;\n\
  esac\n\
done\n",
            argv_log.display(),
            env_log.display(),
            mode_file.display(),
            mode_file.display(),
            mode_file.display(),
            mode_file.display(),
            mode_file.display(),
            rpc_log.display(),
            rpc_log.display(),
        ),
    )
}

#[tokio::test]
async fn model_discovery_acp_emits_8_base_models_with_per_model_thought_levels_and_zero_prompts() {
    let root = unique_temp_dir("acp-8-base");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&home_dir).expect("home");
    let argv_log = root.join("argv.log");
    let rpc_log = root.join("rpc.log");
    let env_log = root.join("env.log");
    let mode_file = root.join("mode.txt");
    fs::write(&mode_file, "ok").expect("mode");

    let agy_bin =
        write_fake_acp_8_models_script(&bin_dir, &argv_log, &rpc_log, &env_log, &mode_file);
    let path = isolated_path_str(&bin_dir);
    let opts = AgyModelDiscoveryOptions::for_test(true, Duration::from_secs(5));

    let models =
        discover_agy_models_for_isolated_path(&agy_bin, &path, home_dir.clone(), None, &opts)
            .await
            .expect("8 base models");
    assert_eq!(models.len(), 8);

    let ids: Vec<&str> = models
        .iter()
        .map(|m| m["id"].as_str().expect("id"))
        .collect();
    assert_eq!(
        ids,
        vec![
            "gemini-4-neon",
            "gemini-4-carbon",
            "gemini-4-hydrogen",
            "gemini-pro-orchestrator-neon",
            "gemini-pro-orchestrator",
            "gemini-pro-orchestrator-argon",
            "claude-opus-5-5",
            "claude-sonnet-5-5",
        ]
    );

    assert_eq!(models[0]["isDefault"], true);
    assert_eq!(
        models[0]["efforts"],
        json!(["low", "medium", "high", "xhigh"])
    );
    assert_eq!(models[0]["defaultEffort"], "high");
    assert_eq!(models[0]["reasoningEffort"], true);

    assert_eq!(models[1]["efforts"], json!(["low", "medium", "high"]));
    assert_eq!(models[1]["defaultEffort"], "medium");
    assert_eq!(models[1]["reasoningEffort"], true);

    assert_eq!(
        models[2]["efforts"],
        json!(["low", "medium", "high", "xhigh"])
    );
    assert_eq!(models[2]["reasoningEffort"], true);

    for idx in [3, 4, 5] {
        assert_eq!(models[idx]["efforts"], json!([]));
        assert!(models[idx]["defaultEffort"].is_null());
        assert_eq!(models[idx]["reasoningEffort"], false);
    }

    for idx in [6, 7] {
        assert_eq!(models[idx]["efforts"], json!(["low", "medium", "high"]));
        assert_eq!(models[idx]["defaultEffort"], "high");
        assert_eq!(models[idx]["reasoningEffort"], true);
    }

    for model in &models {
        let id = model["id"].as_str().expect("id");
        let efforts: Vec<String> = model["efforts"]
            .as_array()
            .expect("efforts")
            .iter()
            .filter_map(|v| v.as_str().map(ToString::to_string))
            .collect();
        if model["reasoningEffort"].as_bool() == Some(true) {
            assert!(!efforts.is_empty());
            assert!(!has_effort_suffix_matching(id, &efforts));
        } else {
            assert!(efforts.is_empty());
        }
    }

    let reviewer_allowed: Vec<&str> = ids
        .iter()
        .copied()
        .filter(|id| is_agy_reviewer_allowed_model(id))
        .collect();
    assert_eq!(
        reviewer_allowed,
        vec![
            "gemini-4-neon",
            "gemini-4-carbon",
            "gemini-4-hydrogen",
            "gemini-pro-orchestrator-neon",
            "gemini-pro-orchestrator",
            "gemini-pro-orchestrator-argon",
        ]
    );
    assert!(!is_agy_reviewer_allowed_model("claude-opus-5-5"));
    assert!(!is_agy_reviewer_allowed_model("claude-sonnet-5-5"));
    assert!(!is_agy_reviewer_allowed_model("gemini-"));
    assert!(!is_agy_reviewer_allowed_model("MODEL_PLACEHOLDER_M1"));
    assert!(!is_agy_reviewer_allowed_model(" gemini-4-neon"));
    assert!(!is_agy_reviewer_allowed_model("gemini-4 neon"));
    assert!(!is_agy_reviewer_allowed_model("gemini-4-neon\n"));
    assert!(!is_agy_reviewer_allowed_model("gemini-4\x07-neon"));
    assert!(!is_agy_reviewer_allowed_model("gemini-4\u{202E}neon"));
    assert!(!is_agy_reviewer_allowed_model(""));

    let argv_lines: Vec<String> = fs::read_to_string(&argv_log)
        .expect("argv")
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(argv_lines, vec!["acp --stdio --process-per-session"]);

    let env_text = fs::read_to_string(&env_log).expect("env");
    assert!(env_text.contains("AUTO_UPDATE=true"));
    assert!(env_text.contains("CLAUDECODE=\n"));
    assert!(env_text.contains("ANTIGRAVITY_CONV=\n"));
    let home_canon = fs::canonicalize(&home_dir).unwrap_or_else(|_| home_dir.clone());
    assert!(!env_text.contains(&format!("PWD={}\n", home_canon.display())));

    let rpc_text = fs::read_to_string(&rpc_log).expect("rpc");
    assert!(!rpc_text.contains("session/prompt"));
    assert!(rpc_text.contains(AGY_DISCOVERY_CLIENT_NAME));
    assert!(rpc_text.contains("\"method\":\"initialize\""));
    assert!(rpc_text.contains("\"method\":\"session/new\""));
    assert!(rpc_text.contains("\"method\":\"session/set_config_option\""));
    assert!(!rpc_text.contains("gemini-4-neon-high"));

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn model_discovery_base_id_preserves_effort_end_to_end_and_bans_suffixed_id_with_separate_effort()
 {
    let root = unique_temp_dir("effort-not-dropped");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let work_dir = root.join("work");
    fs::create_dir_all(&home_dir).expect("home");
    fs::create_dir_all(&lock_home).expect("lock");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(work_dir.join(".git")).expect("work git");
    let argv_log = root.join("argv.log");
    let rpc_log = root.join("rpc.log");
    let env_log = root.join("env.log");
    let mode_file = root.join("mode.txt");
    fs::write(&mode_file, "ok").expect("mode");

    let agy_bin =
        write_fake_acp_8_models_script(&bin_dir, &argv_log, &rpc_log, &env_log, &mode_file);
    let path = isolated_path_str(&bin_dir);
    let opts = AgyModelDiscoveryOptions::for_test(true, Duration::from_secs(5));

    let discovered =
        discover_agy_models_for_isolated_path(&agy_bin, &path, home_dir.clone(), None, &opts)
            .await
            .expect("discovered");
    let base_ids: Vec<String> = discovered
        .iter()
        .filter_map(|m| m["id"].as_str().map(ToString::to_string))
        .collect();
    let neon = discovered
        .iter()
        .find(|m| m["id"] == "gemini-4-neon")
        .expect("gemini-4-neon base model");
    let neon_id = neon["id"].as_str().expect("id");
    let neon_efforts: Vec<String> = neon["efforts"]
        .as_array()
        .expect("efforts")
        .iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect();

    assert!(is_valid_agy_model_effort_pair(
        neon_id,
        Some("low"),
        &base_ids,
        &neon_efforts
    ));
    assert!(is_valid_agy_model_effort_pair(
        "gemini-4-neon-high",
        None,
        &base_ids,
        &neon_efforts
    ));
    assert!(
        validate_agy_model_effort_pair("gemini-4-neon-high", Some("low"), &base_ids, &neon_efforts)
            .is_err()
    );
    assert!(
        validate_agy_model_effort_pair(
            "gemini-4-neon-xhigh",
            Some("low"),
            &base_ids,
            &["low".to_string(), "medium".to_string(), "high".to_string()]
        )
        .is_err()
    );
    assert!(
        validate_agy_model_effort_pair("gemini-pro-orchestrator", Some("low"), &base_ids, &[])
            .is_err()
    );

    let suffixed_rejected = build_acp_discovered_model_value(
        &AgyDiscoveredBaseModel {
            id: "gemini-4-neon-high".to_string(),
            label: "Gemini 4 Neon (High)".to_string(),
        },
        &AgyThoughtLevelSpec {
            efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
            default_effort: Some("high".to_string()),
        },
        false,
    );
    assert_eq!(suffixed_rejected["efforts"], json!([]));
    assert!(suffixed_rejected["defaultEffort"].is_null());
    assert_eq!(suffixed_rejected["reasoningEffort"], false);

    let turn_log = root.join("turn-rpc.log");
    let start_model_file = root.join("start-model.txt");
    fs::write(&start_model_file, "carbon").expect("start model");
    let turn_bin = write_fake_agy(
        &root.join("turn-bin"),
        &format!(
            "#!/bin/sh\n\
start_mode=\"carbon\"\n\
if [ -f '{}' ]; then\n\
  read -r start_mode < '{}'\n\
fi\n\
while IFS= read -r line; do\n\
  printf '%s\\n' \"$line\" >> '{}'\n\
  req_id=$(printf '%s' \"$line\" | /usr/bin/sed -n 's/.*\"id\":\\([0-9][0-9]*\\).*/\\1/p')\n\
  case \"$line\" in\n\
    *'\"method\":\"initialize\"'*)\n\
      echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"loadSession\":true}}}}}}'\n\
      ;;\n\
    *'\"method\":\"session/new\"'*)\n\
      if [ \"$start_mode\" = \"orchestrator\" ]; then\n\
        echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"sessionId\":\"turn-s-orch\",\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-pro-orchestrator\",\"options\":[{{\"value\":\"gemini-pro-orchestrator\"}},{{\"value\":\"gemini-4-neon\"}}]}},{{\"id\":\"mode\",\"currentValue\":\"default\",\"options\":[{{\"value\":\"default\"}},{{\"value\":\"plan\"}}]}}]}}}}'\n\
      else\n\
        echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"sessionId\":\"turn-s-1\",\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-4-carbon\",\"options\":[{{\"value\":\"gemini-4-neon\"}},{{\"value\":\"gemini-4-carbon\"}}]}},{{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"medium\"}},{{\"value\":\"high\"}}]}},{{\"id\":\"mode\",\"currentValue\":\"default\",\"options\":[{{\"value\":\"default\"}},{{\"value\":\"plan\"}}]}}]}}}}'\n\
      fi\n\
      ;;\n\
    *'\"method\":\"session/set_config_option\"'*)\n\
      case \"$line\" in\n\
        *'\"configId\":\"mode\"'*)\n\
          echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"mode\",\"currentValue\":\"plan\"}}]}}}}'\n\
          ;;\n\
        *'\"configId\":\"model\"'*)\n\
          echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-4-neon\"}},{{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"medium\"}},{{\"value\":\"high\"}},{{\"value\":\"xhigh\"}}]}}]}}}}'\n\
          ;;\n\
        *'\"configId\":\"thought_level\"'*)\n\
          lvl=$(printf '%s' \"$line\" | /usr/bin/sed -n 's/.*\"value\":\"\\([^\"]*\\)\".*/\\1/p')\n\
          echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"configOptions\":[{{\"id\":\"thought_level\",\"currentValue\":\"'\"$lvl\"'\"}}]}}}}'\n\
          ;;\n\
      esac\n\
      ;;\n\
    *'\"method\":\"session/prompt\"'*)\n\
      sid=$(printf '%s' \"$line\" | /usr/bin/sed -n 's/.*\"sessionId\":\"\\([^\"]*\\)\".*/\\1/p')\n\
      echo '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"'\"$sid\"'\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"ok\"}}}}}}}}'\n\
      echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{\"stopReason\":\"end_turn\"}}}}'\n\
      ;;\n\
    *'\"method\":\"session/close\"'*)\n\
      echo '{{\"jsonrpc\":\"2.0\",\"id\":'\"$req_id\"',\"result\":{{}}}}'\n\
      exit 0\n\
      ;;\n\
  esac\n\
done\n",
            start_model_file.display(),
            start_model_file.display(),
            turn_log.display(),
        ),
    );

    let bin_meta = fs::metadata(&turn_bin).expect("turn bin meta");
    let mtime_unix_secs = bin_meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let cache_payload = json!({
        "version": 2,
        "providers": {
            "agy": {
                "provider": "agy",
                "fingerprint": {
                    "binaryPath": turn_bin.display().to_string(),
                    "fileSizeBytes": bin_meta.len(),
                    "mtimeUnixSecs": mtime_unix_secs,
                },
                "status": "live",
                "fetchedAt": "2026-12-06T00:00:00Z",
                "models": discovered,
            }
        }
    });
    fs::write(
        data_dir.join("provider-models-cache.json"),
        serde_json::to_string_pretty(&cache_payload).expect("serialize cache"),
    )
    .expect("write cache");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-do3".to_string(),
        instance_id: "do3-effort-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(cfg, home_dir, root.join("turn-bin"), true)
        .await
        .expect("spawn server");
    srv.set_test_provider_bin(Some(turn_bin));
    let port = srv.port();
    let cwd = work_dir.display().to_string();

    let (st_suf, err_suf) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "model": "gemini-4-neon-high",
            "effort": "low",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_suf, StatusCode::BAD_REQUEST, "body={err_suf}");
    assert_eq!(err_suf["error"]["code"], "invalid_effort");
    assert!(
        err_suf["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("Effort-suffixed")),
        "expected suffixed-ID ban message, got {err_suf}"
    );

    let (st_orch, err_orch) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "model": "gemini-pro-orchestrator",
            "effort": "low",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_orch, StatusCode::BAD_REQUEST, "body={err_orch}");
    assert_eq!(err_orch["error"]["code"], "invalid_effort");

    let (st_unsupported_lvl, err_unsupported_lvl) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "model": "gemini-4-neon",
            "effort": "max",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(
        st_unsupported_lvl,
        StatusCode::BAD_REQUEST,
        "body={err_unsupported_lvl}"
    );
    assert_eq!(err_unsupported_lvl["error"]["code"], "invalid_effort");

    let (st_unlisted, err_unlisted) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "model": "gemini-unlisted-custom",
            "effort": "low",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_unlisted, StatusCode::BAD_REQUEST, "body={err_unlisted}");
    assert_eq!(err_unlisted["error"]["code"], "invalid_effort");

    let (st_legacy_ok, legacy_created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "model": "gemini-4-neon-high",
            "effort": Value::Null,
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_legacy_ok, StatusCode::CREATED, "body={legacy_created}");
    let legacy_sid = legacy_created["sessionId"].as_str().expect("legacy sid");

    let (st_patch_suf, err_patch_suf) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{legacy_sid}"),
        Some(json!({ "effort": "low" })),
    )
    .await;
    assert_eq!(
        st_patch_suf,
        StatusCode::BAD_REQUEST,
        "body={err_patch_suf}"
    );
    assert_eq!(err_patch_suf["error"]["code"], "invalid_effort");
    assert!(
        err_patch_suf["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("Effort-suffixed")),
        "expected suffixed-ID ban message, got {err_patch_suf}"
    );

    let (st_msg_suf, err_msg_suf) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{legacy_sid}/messages"),
        Some(json!({
            "text": "reject suffixed selection",
            "modelSelection": {
                "provider": "agy",
                "model": "gemini-4-neon-high",
                "effort": "low"
            }
        })),
    )
    .await;
    assert_eq!(st_msg_suf, StatusCode::BAD_REQUEST, "body={err_msg_suf}");
    assert_eq!(err_msg_suf["error"]["code"], "invalid_effort");
    assert!(
        err_msg_suf["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("Effort-suffixed")),
        "expected suffixed-ID ban message, got {err_msg_suf}"
    );

    let (st_msg_orch, err_msg_orch) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{legacy_sid}/messages"),
        Some(json!({
            "text": "reject orchestrator effort",
            "modelSelection": {
                "provider": "agy",
                "model": "gemini-pro-orchestrator",
                "effort": "low"
            }
        })),
    )
    .await;
    assert_eq!(st_msg_orch, StatusCode::BAD_REQUEST, "body={err_msg_orch}");
    assert_eq!(err_msg_orch["error"]["code"], "invalid_effort");

    let (st_base_low, created_low) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "model": neon_id,
            "effort": "low",
            "cwd": cwd
        })),
    )
    .await;
    if is_class_b_off() {
        assert_eq!(st_base_low, StatusCode::BAD_REQUEST, "body={created_low}");
        assert_eq!(created_low["error"]["code"], "invalid_effort");
        srv.shutdown().await;
        let _ = fs::remove_dir_all(&root);
        return;
    }
    assert_eq!(st_base_low, StatusCode::CREATED, "body={created_low}");
    let low_sid = created_low["sessionId"].as_str().expect("low sid");
    let (st_send_low, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{low_sid}/messages"),
        Some(json!({ "text": "ping low" })),
    )
    .await;
    assert_eq!(st_send_low, StatusCode::OK);
    wait_for_turn_completed(port, low_sid, 1).await;

    let recorded_low = fs::read_to_string(&turn_log).expect("turn rpc log");
    assert!(
        has_set_config_option_rpc(&recorded_low, "model", "gemini-4-neon"),
        "expected base model config set in: {recorded_low}"
    );
    assert!(
        has_set_config_option_rpc(&recorded_low, "thought_level", "low"),
        "expected separate effort \"low\" NOT to be dropped in: {recorded_low}"
    );

    let _ = fs::remove_file(&turn_log);
    fs::write(&start_model_file, "orchestrator").expect("switch start model");
    let (st_base_xhigh, created_xhigh) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "model": neon_id,
            "effort": "xhigh",
            "cwd": cwd
        })),
    )
    .await;
    assert_eq!(st_base_xhigh, StatusCode::CREATED, "body={created_xhigh}");
    let xhigh_sid = created_xhigh["sessionId"].as_str().expect("xhigh sid");
    let (st_send_xhigh, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{xhigh_sid}/messages"),
        Some(json!({ "text": "ping xhigh from orchestrator" })),
    )
    .await;
    assert_eq!(st_send_xhigh, StatusCode::OK);
    wait_for_turn_completed(port, xhigh_sid, 1).await;

    let recorded_xhigh = fs::read_to_string(&turn_log).expect("turn rpc log xhigh");
    assert!(
        has_set_config_option_rpc(&recorded_xhigh, "model", "gemini-4-neon"),
        "expected base model switch in: {recorded_xhigh}"
    );
    assert!(
        has_set_config_option_rpc(&recorded_xhigh, "thought_level", "xhigh"),
        "expected post-switch effort \"xhigh\" NOT to be dropped when initial model lacked thought_level: {recorded_xhigh}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn model_discovery_acp_failure_timeout_auth_eof_mismatch_and_partial_errors_degrade_safely() {
    let root = unique_temp_dir("fallback-modes");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&home_dir).expect("home");
    let argv_log = root.join("argv.log");
    let rpc_log = root.join("rpc.log");
    let env_log = root.join("env.log");
    let mode_file = root.join("mode.txt");

    let agy_bin =
        write_fake_acp_8_models_script(&bin_dir, &argv_log, &rpc_log, &env_log, &mode_file);
    let path = isolated_path_str(&bin_dir);

    for mode in [
        "fail",
        "hang",
        "auth",
        "eof_mid_loop",
        "bad_proto",
        "missing_proto",
        "malformed",
    ] {
        fs::write(&mode_file, mode).expect("write mode");
        let budget = if mode == "hang" {
            Duration::from_millis(1200)
        } else {
            Duration::from_secs(5)
        };
        let opts = AgyModelDiscoveryOptions::for_test(true, budget);
        let started = Instant::now();
        let fallback =
            discover_agy_models_for_isolated_path(&agy_bin, &path, home_dir.clone(), None, &opts)
                .await
                .unwrap_or_else(|err| panic!("fallback to agy models for {mode}: {err}"));
        let elapsed = started.elapsed();
        assert_eq!(fallback.len(), 2, "mode={mode}");
        assert_eq!(fallback[0]["id"], "gemini-4-neon-high");
        assert_eq!(fallback[0]["efforts"], json!([]));
        assert_eq!(fallback[0]["reasoningEffort"], false);
        if mode == "hang" {
            assert!(
                elapsed < Duration::from_millis(2500),
                "hang fallback must stay within shared budget; elapsed={elapsed:?}"
            );
            let gc_pid_file = PathBuf::from(format!("{}.gc.pid", mode_file.display()));
            let gc_pid = fs::read_to_string(&gc_pid_file)
                .expect("grandchild pid recorded")
                .trim()
                .to_string();
            assert!(!gc_pid.is_empty());
            let alive = std::process::Command::new("/bin/kill")
                .args(["-0", &gc_pid])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            assert!(
                !alive,
                "ACP discovery timeout must reap spawned grandchild pid {gc_pid}"
            );
        }
    }

    fs::write(&mode_file, "partial_err").expect("partial_err");
    let opts = AgyModelDiscoveryOptions::for_test(true, Duration::from_secs(5));
    let partial =
        discover_agy_models_for_isolated_path(&agy_bin, &path, home_dir.clone(), None, &opts)
            .await
            .expect("partial discovery");
    assert_eq!(partial.len(), 8);

    let carbon = partial
        .iter()
        .find(|m| m["id"] == "gemini-4-carbon")
        .expect("carbon");
    assert_eq!(carbon["efforts"], json!([]));
    assert_eq!(carbon["reasoningEffort"], false);

    let hydrogen = partial
        .iter()
        .find(|m| m["id"] == "gemini-4-hydrogen")
        .expect("hydrogen");
    assert_eq!(hydrogen["efforts"], json!([]));
    assert_eq!(hydrogen["reasoningEffort"], false);

    let opus = partial
        .iter()
        .find(|m| m["id"] == "claude-opus-5-5")
        .expect("opus");
    assert_eq!(opus["efforts"], json!([]));
    assert_eq!(opus["reasoningEffort"], false);

    let sonnet = partial
        .iter()
        .find(|m| m["id"] == "claude-sonnet-5-5")
        .expect("sonnet");
    assert_eq!(sonnet["efforts"], json!(["low", "medium", "high"]));
    assert_eq!(sonnet["reasoningEffort"], true);

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn model_discovery_refuses_unexpected_permissions_and_reads_no_credential_files() {
    let root = unique_temp_dir("t1-perm-refuse");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    let agy_dir = home_dir.join(".gemini").join("antigravity-cli");
    fs::create_dir_all(&agy_dir).expect("agy dir");
    fs::write(agy_dir.join("settings.json"), "{}").expect("settings");
    let oauth_cred = agy_dir.join("oauth_creds.json");
    fs::write(&oauth_cred, "{\"access_token\":\"do-not-read\"}").expect("cred");
    fs::set_permissions(&oauth_cred, fs::Permissions::from_mode(0o000)).expect("chmod 000");

    let argv_log = root.join("argv.log");
    let rpc_log = root.join("rpc.log");
    let env_log = root.join("env.log");
    let mode_file = root.join("mode.txt");
    fs::write(&mode_file, "perm").expect("perm");

    let agy_bin =
        write_fake_acp_8_models_script(&bin_dir, &argv_log, &rpc_log, &env_log, &mode_file);
    let path = isolated_path_str(&bin_dir);
    let mut extra_env = BTreeMap::new();
    let profile = root.join("data/profiles/test-models");
    fs::create_dir_all(&profile).unwrap();
    let managed = af_desk_server::agy_account::isolated_acp_home(&profile).unwrap();
    assert!(managed.starts_with(root.join("data/agy-gated")));
    extra_env.insert("AGY_HOME".to_string(), profile.display().to_string());
    extra_env.insert(
        "AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(),
        "1".to_string(),
    );
    let opts = AgyModelDiscoveryOptions::for_test(true, Duration::from_secs(5));

    let models = discover_agy_models_for_isolated_path(
        &agy_bin,
        &path,
        home_dir.clone(),
        Some(&extra_env),
        &opts,
    )
    .await
    .expect("models with refused permission");
    assert_eq!(models.len(), 8);

    assert!(fs::read_to_string(&argv_log).unwrap().contains(&format!(
        "--gemini-dir {} --app-data-dir review",
        managed.display()
    )));
    let rpc_text = fs::read_to_string(&rpc_log).expect("rpc log");
    assert!(rpc_text.contains("\"id\":701"));
    assert!(rpc_text.contains("-32601"));
    assert!(!rpc_text.contains("allow_once"));
    assert!(!rpc_text.contains("session/prompt"));

    let cli_options = AgyModelDiscoveryOptions::for_test(false, Duration::from_secs(5));
    let cli = discover_agy_models_for_isolated_path(
        &agy_bin,
        &path,
        home_dir.clone(),
        Some(&extra_env),
        &cli_options,
    )
    .await
    .expect("fallback must use the same HOME");
    assert_eq!(cli.len(), 2);
    let before = fs::read_to_string(&argv_log).unwrap();
    extra_env.remove("AGY_HOME");
    assert!(
        discover_agy_models_for_isolated_path(
            &agy_bin,
            &path,
            home_dir.clone(),
            Some(&extra_env),
            &cli_options,
        )
        .await
        .is_err()
    );
    assert_eq!(fs::read_to_string(&argv_log).unwrap(), before);

    let _ = fs::set_permissions(&oauth_cred, fs::Permissions::from_mode(0o600));
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn model_discovery_acp_grouped_options_sanitization_stderr_redaction_and_null_id() {
    assert!(verify_acp_discovery_protocol_version(&json!({"protocolVersion": 1})).is_ok());
    assert!(verify_acp_discovery_protocol_version(&json!({"protocolVersion": 2})).is_err());
    assert!(verify_acp_discovery_protocol_version(&json!({})).is_err());

    let fake_secret = "sk-ant-api03-secretTokenValue0123456789abcdefghijklmnopqrstuvwxyz";
    let huge_id = "g".repeat(140);
    let grouped_setup = json!({
        "configOptions": [
            {
                "id": "model",
                "currentValue": "gemini-4-neon",
                "options": [
                    {
                        "id": "group-fast",
                        "name": "Fast Group",
                        "options": [
                            {
                                "value": "gemini-4-neon",
                                "name": format!("Gemini \u{202E}4\x07 Authorization: Bearer {fake_secret}")
                            },
                            { "value": "gemini bad space", "name": "Bad Space" },
                            { "value": "gemini-ctrl\x07", "name": "Bad Control" },
                            { "value": "gemini-\u{202E}bidi", "name": "Bad Bidi" },
                            { "value": fake_secret, "name": "Secret ID" },
                            { "value": huge_id, "name": "Oversized ID" }
                        ]
                    },
                    {
                        "id": "group-empty",
                        "options": []
                    }
                ]
            },
            {
                "id": "thought_level",
                "currentValue": "HIGH",
                "options": [
                    {
                        "id": "group-levels",
                        "options": [
                            { "value": "LOW" },
                            { "value": "High" },
                            { "value": "low" },
                            { "value": "bad;level" },
                            { "value": "lvl\x07" }
                        ]
                    }
                ]
            }
        ]
    });
    let parsed_models = extract_acp_base_models(&grouped_setup);
    assert_eq!(parsed_models.len(), 1, "parsed_models={parsed_models:?}");
    assert_eq!(parsed_models[0].id, "gemini-4-neon");
    assert!(!parsed_models[0].label.contains(fake_secret));
    assert!(!parsed_models[0].label.contains('\u{202E}'));
    assert!(!parsed_models[0].label.contains('\x07'));

    let parsed_levels = extract_acp_thought_levels(&grouped_setup);
    assert_eq!(parsed_levels.efforts, vec!["low", "high"]);
    assert_eq!(parsed_levels.default_effort.as_deref(), Some("high"));

    let many_levels: Vec<Value> = (0..25)
        .map(|i| json!({ "value": format!("lvl{i}") }))
        .collect();
    let capped_levels = extract_acp_thought_levels(&json!({
        "configOptions": [{ "id": "thought_level", "options": many_levels }]
    }));
    assert_eq!(capped_levels.efforts.len(), 16);

    let root = unique_temp_dir("null-id-and-stderr");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    fs::create_dir_all(&home_dir).expect("home");
    let argv_log = root.join("argv.log");
    let rpc_log = root.join("rpc.log");
    let env_log = root.join("env.log");
    let mode_file = root.join("mode.txt");
    fs::write(&mode_file, "null_id_and_cross_sid").expect("mode");

    let agy_bin =
        write_fake_acp_8_models_script(&bin_dir, &argv_log, &rpc_log, &env_log, &mode_file);
    let path = isolated_path_str(&bin_dir);
    let opts = AgyModelDiscoveryOptions::for_test(true, Duration::from_secs(5));
    let models =
        discover_agy_models_for_isolated_path(&agy_bin, &path, home_dir.clone(), None, &opts)
            .await
            .expect("discovery ignores null-id notification and cross-session update");
    assert_eq!(models.len(), 8);
    let orch = models
        .iter()
        .find(|m| m["id"] == "gemini-pro-orchestrator")
        .expect("orchestrator");
    assert_eq!(orch["efforts"], json!([]));
    assert_eq!(orch["reasoningEffort"], false);
    let rpc_text = fs::read_to_string(&rpc_log).expect("rpc log");
    assert!(
        !rpc_text.contains("-32601"),
        "null-id notification must not trigger -32601 refusal: {rpc_text}"
    );

    let err_bin_dir = root.join("err-bin");
    let err_bin = write_fake_agy(
        &err_bin_dir,
        &format!(
            "#!/bin/sh\n\
printf 'cli auth failed Authorization: Bearer {fake_secret} %s\\n' '{}' >&2\n\
exit 1\n",
            "z".repeat(2500)
        ),
    );
    let err_path = isolated_path_str(&err_bin_dir);
    let cli_opts = AgyModelDiscoveryOptions::for_test(false, Duration::from_secs(3));
    let cli_err =
        discover_agy_models_for_isolated_path(&err_bin, &err_path, home_dir, None, &cli_opts)
            .await
            .expect_err("failing agy models must return Err");
    assert!(
        !cli_err.contains(fake_secret),
        "CLI discovery stderr leaked secret: {cli_err}"
    );
    assert!(
        cli_err.chars().count() <= 2000,
        "CLI discovery error must be truncated; len={}",
        cli_err.chars().count()
    );

    let _ = fs::remove_dir_all(&root);
}
