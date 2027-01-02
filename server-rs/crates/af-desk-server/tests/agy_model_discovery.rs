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
    http_req_with_token(port, method, path, Some(TEST_TOKEN), body).await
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

async fn http_req_with_token(
    port: u16,
    method: Method,
    path: &str,
    token: Option<&str>,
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
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json");
    if let Some(tok) = token {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let req = builder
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

#[tokio::test]
async fn model_discovery_omitted_reasons_contract_across_all_four_providers_and_secret_redaction() {
    let root = unique_temp_dir("omitted-reasons-4p");
    let bin_dir = root.join("bin");
    let home_dir = root.join("home");
    let data_dir = root.join("data");
    let lock_home = root.join("lock-home");
    let mode_file = root.join("mode.txt");
    fs::create_dir_all(&bin_dir).expect("bin dir");
    fs::create_dir_all(&home_dir).expect("home dir");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::write(&mode_file, "clean").expect("write clean mode");

    let secret = "sk-ant-api03-secretTokenValue0123456789abcdefghijklmnopqrstuvwxyz";
    let email = "owner@example.com";
    let host_path = "/Users/alice/.ssh/id_rsa";
    let rel_host_path = "Users/alice/.ssh/id_rsa";
    let pct_encoded = "%2fetc%2fpasswd";
    let oversized_id = "m".repeat(70);
    let too_long_model_id = "x".repeat(130);
    let claude_cap_models = (0..68)
        .map(|i| json!({ "value": format!("claude-cap-{i}"), "displayName": format!("Cap {i}") }))
        .collect::<Vec<_>>();
    let claude_cap_json = json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "req_1",
            "response": { "models": claude_cap_models }
        }
    })
    .to_string();
    let codex_cap_models = (0..68)
        .map(|i| json!({ "model": format!("gpt-cap-{i}"), "displayName": format!("GPT Cap {i}") }))
        .collect::<Vec<_>>();
    let codex_cap_json = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "result": { "data": codex_cap_models, "nextCursor": null }
    })
    .to_string();
    let claude_cap_file = root.join("claude_cap.json");
    let codex_cap_file = root.join("codex_cap.json");
    fs::write(&claude_cap_file, claude_cap_json).expect("write claude cap");
    fs::write(&codex_cap_file, codex_cap_json).expect("write codex cap");

    let agy_rpc_log = root.join("agy-acp-rpc.log");
    let agy_cap_options = (0..68)
        .map(|i| json!({ "value": format!("gemini-cap-{i}"), "name": format!("Gemini Cap {i}") }))
        .collect::<Vec<_>>();
    let agy_cap_resp = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "result": {
            "sessionId": "agy-cap-s1",
            "configOptions": [
                {
                    "id": "model",
                    "currentValue": "gemini-cap-0",
                    "options": agy_cap_options
                }
            ]
        }
    })
    .to_string();
    let agy_cap_file = root.join("agy_cap.json");
    fs::write(&agy_cap_file, agy_cap_resp).expect("write agy cap");

    let truncated_file = root.join("over-limit");
    let prefix = "\nAvailable models:\n* grok-4";
    fs::write(
        &truncated_file,
        format!(
            "{}{prefix}-long\n",
            "x".repeat(2 * 1024 * 1024 - prefix.len())
        ),
    )
    .unwrap();
    let write_bin = |name: &str, script: String| {
        let p = bin_dir.join(name);
        let modes = format!(
            r#"read -r mode < '{}'
case "$mode" in
  rpc_description)
    if [ "$1" = "models" ]; then exit 1; fi
    read -r _line
    echo '{{"result":{{"description":"Please sign in"}}}}'
    exit 1 ;;
  stdout_auth)
    printf 'unrelated failure\n' >&2
    printf 'starting\nsecond line\nPlease sign in\n'
    exit 1 ;;
  stderr_auth)
    printf 'starting\nsecond line\nlogin_required\n' >&2
    printf 'unrelated failure\n'
    exit 1 ;;
  unsafe)
    printf 'a@corp.com|b@corp.com /data/alice/config.json /srv/Acme Project Alpha/config.json worker failed: panic index out of bounds\n' >&2
    exit 1 ;;
  long_stderr)
    printf 'Please login\n' >&2
    /usr/bin/head -c 262144 /dev/zero >&2
    exit 1 ;;
esac
"#,
            mode_file.display()
        );
        fs::write(
            &p,
            script.replacen("#!/bin/sh\n", &format!("#!/bin/sh\n{modes}"), 1),
        )
        .expect("write bin");
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod bin");
    };

    write_bin(
        "claude",
        format!(
            r##"#!/bin/sh
read -r mode < '{}'
if [ "$mode" = "auth" ]; then printf 'starting...\nNot logged in\n' >&2; exit 1; fi
if [ "$mode" = "unavailable" ]; then printf 'account alice@corp.com,bob@corp.com rejected from=alice@example.com;to=bob@example.com open:/srv/acme/keys.json {{"path":"/srv/acme/keys.json"}} binary:/Applications/Codex.app/x BIN="/usr/local/bin/claude" HOME="~/secret" exec:/usr/local/bin/claude: denied /Users/alice/Library/Application Support/Codex/auth.json: denied {secret} {email} {host_path} {rel_host_path}\n' >&2; exit 1; fi
if [ "$mode" = "unavailable_trace" ]; then printf 'Unexpected EOF before discovery response: Traceback (most recent call last):\n  File "/Users/alice/app.py", line 10\n' >&2; exit 1; fi
if [ "$mode" = "unavailable_panic" ]; then printf "thread 'main' panicked at src/main.rs:42:10:\nindex out of bounds\n" >&2; exit 1; fi
read -r _line
if [ "$mode" = "empty" ]; then echo '{{"type":"control_response","response":{{"models":[]}}}}'; exit 0; fi
if [ "$mode" = "cap" ]; then cat '{}'; printf '\n'; exit 0; fi
if [ "$mode" = "clean" ]; then
  printf '%s\n' '{{"type":"control_response","response":{{"subtype":"success","request_id":"req_1","response":{{"models":[{{"value":"claude-ok-1","displayName":"Claude OK"}}]}}}}}}'
  exit 0
fi
if [ "$mode" = "mixed" ]; then
  printf '%s\n' '{{"type":"control_response","response":{{"subtype":"success","request_id":"req_1","response":{{"models":[{{"value":"claude-ok-1","displayName":"Claude OK"}},{{"value":"claude-ok-1","displayName":"Claude Dup"}},"not-an-object",{{"value":""}},{{"value":"{secret}"}},{{"value":"{email}"}},{{"value":"{host_path}"}},{{"value":"{rel_host_path}"}},{{"value":"{too_long_model_id}"}},{{"value":"bad model"}}]}}}}}}'
  exit 0
fi
printf '%s\n' '{{"type":"control_response","response":{{"subtype":"success","request_id":"req_1","response":{{"models":["bad",{{"value":""}},{{"value":"{secret}"}},{{"value":"{host_path}"}}]}}}}}}'
"##,
            mode_file.display(),
            claude_cap_file.display()
        ),
    );

    write_bin(
        "codex",
        format!(
            r##"#!/bin/sh
read -r mode < '{}'
if [ "$mode" = "auth" ]; then printf 'app-server starting...\nPlease login\n' >&2; exit 1; fi
if [ "$mode" = "unavailable" ]; then printf 'boom Bearer {secret} {email} {host_path} {rel_host_path} /Users/alice/Library/Application Support/Codex/auth.json: denied\n  at worker()\n' >&2; exit 1; fi
while IFS= read -r line; do
  case "$line" in
    *'"initialize"'*) echo '{{"jsonrpc":"2.0","id":1,"result":{{"userAgent":"fake"}}}}' ;;
    *'"id":2'*)
      if [ "$mode" = "cap" ]; then
        cat '{}'; printf '\n'
      elif [ "$mode" = "clean" ]; then
        echo '{{"jsonrpc":"2.0","id":2,"result":{{"data":[{{"model":"gpt-ok-1","displayName":"GPT OK","isDefault":true}}],"nextCursor":null}}}}'
      elif [ "$mode" = "mixed" ]; then
        echo '{{"jsonrpc":"2.0","id":2,"result":{{"data":[{{"model":"gpt-ok-1","displayName":"GPT OK","isDefault":true}},{{"model":"gpt-ok-1","displayName":"GPT Dup"}},{{"model":"gpt-hidden","hidden":true}},"bad-entry",{{"model":""}},{{"model":"{secret}"}},{{"model":"{email}"}},{{"model":"{host_path}"}},{{"model":"{rel_host_path}"}}],"nextCursor":null}}}}'
      else
        echo '{{"jsonrpc":"2.0","id":2,"result":{{"data":[{{"model":"gpt-hidden","hidden":true}},{{"model":""}},{{"model":"{secret}"}}],"nextCursor":null}}}}'
      fi
      break
      ;;
  esac
done
"##,
            mode_file.display(),
            codex_cap_file.display()
        ),
    );

    write_bin(
        "agy",
        format!(
            r##"#!/bin/sh
read -r mode < '{}'
if [ "$1" = "acp" ]; then
  if [ "$mode" = "acp_cap" ]; then
    while IFS= read -r line; do
      printf '%s\n' "$line" >> '{}'
      req_id=$(printf '%s' "$line" | /usr/bin/sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      case "$line" in
        *'"method":"initialize"'*) echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}' ;;
        *'"method":"session/new"'*) cat '{}'; printf '\n' ;;
        *'"method":"session/set_config_option"'*)
          val=$(printf '%s' "$line" | /usr/bin/sed -n 's/.*"value":"\([^"]*\)".*/\1/p')
          echo '{{"jsonrpc":"2.0","id":'"$req_id"',"result":{{"configOptions":[{{"id":"model","currentValue":"'"$val"'"}}]}}}}'
          ;;
      esac
    done
    exit 0
  fi
  if [ "$mode" = "acp_rpc_path" ]; then
    while IFS= read -r line; do
      case "$line" in
        *'"method":"initialize"'*) echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}' ;;
        *'"method":"session/new"'*) echo rpc-error >> '{rpc_marker}'; echo '{{"jsonrpc":"2.0","id":2,"error":{{"code":-32000,"message":"a@corp.com|b@corp.com /data/alice/config.json /srv/Acme Project Alpha/config.json worker failed: panic index out of bounds Traceback"}}}}'; break ;;
      esac
    done
    exit 0
  fi
  exit 1
fi
if [ "$mode" = "auth" ]; then printf 'Fetching available models...\nPlease sign in\n'; exit 0; fi
if [ "$mode" = "unavailable" ] || [ "$mode" = "acp_rpc_path" ]; then printf 'fatal /usr/local/bin/agy Bearer {secret} {email} {host_path} {rel_host_path}\nstack backtrace:\n' >&2; exit 1; fi
if [ "$mode" = "clean" ] || [ "$mode" = "cap" ]; then
  printf 'Fetching available models...\nNote: model list refreshed\ngemini-ok-1\t   \n'
  exit 0
fi
if [ "$mode" = "mixed" ]; then
  printf 'Fetching available models...\ngemini-ok-1\tGemini OK\ngemini-ok-1\tGemini Dup\nMODEL_PLACEHOLDER_1\tPlaceholder\n\tEmpty ID\n{secret}\tSecret\n{email}\tEmail\n{host_path}\tPath\n{rel_host_path}\tRelPath\nmalformed-line\n'
  exit 0
fi
printf 'Fetching available models...\nMODEL_PLACEHOLDER_1\tPlaceholder\n\tEmpty ID\n{secret}\tSecret\n'
"##,
            mode_file.display(),
            agy_rpc_log.display(),
            agy_cap_file.display(),
            rpc_marker = root.join("rpc-marker").display()
        ),
    );

    write_bin(
        "grok",
        format!(
            r##"#!/bin/sh
read -r mode < '{}'
if [ "$1" != "models" ]; then
  if [ "$mode" = "acp_auth" ] || [ "$mode" = "acp_auth_empty" ] || [ "$mode" = "acp_auth_omitted" ] || [ "$mode" = "acp_auth_timeout" ]; then
    while IFS= read -r line; do
      case "$line" in
        *'"id":1'*) echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}' ;;
        *'"id":2'*) echo '{{"jsonrpc":"2.0","id":2,"error":{{"code":-32000,"message":"not authenticated"}}}}'; break ;;
      esac
    done
    exit 0
  fi
  if [ "$mode" = "acp_all_omitted" ]; then
    while IFS= read -r line; do
      case "$line" in
        *'"id":1'*) echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}' ;;
        *'"id":2'*) echo '{{"jsonrpc":"2.0","id":2,"result":{{"models":{{"availableModels":[{{"modelId":"default"}},{{"modelId":""}}]}}}}}}'; break ;;
      esac
    done
    exit 0
  fi
  exit 1
fi
if [ -n "$GROK_HOME" ] && [ "$mode" = "acp_auth" ]; then printf 'Available models:\n* should-not-run\n'; exit 0; fi
if [ "$mode" = "acp_auth_omitted" ]; then printf 'Available models:\n- default\n'; exit 0; fi
if [ "$mode" = "acp_auth_empty" ]; then echo 'Available models:'; exit 0; fi
if [ "$mode" = "truncated" ]; then cat '{}'; exit 0; fi
if [ "$mode" = "acp_auth" ]; then echo 'generic failure' >&2; exit 1; fi
if [ "$mode" = "acp_auth_timeout" ]; then sleep 20; exit 1; fi
if [ "$mode" = "acp_all_omitted" ]; then echo 'fallback crashed' >&2; exit 1; fi
if [ "$mode" = "auth" ]; then printf -- '- notice\n\nNot logged in\n'; exit 0; fi
if [ "$mode" = "unavailable" ]; then printf 'grok down Bearer {secret} {email} {host_path} {rel_host_path}\nCaused by: io\n' >&2; exit 1; fi
if [ "$mode" = "clean" ] || [ "$mode" = "cap" ]; then
  printf 'Available models:\n* grok-ok-1 (default)\n'
  exit 0
fi
if [ "$mode" = "mixed" ]; then
  printf 'Available models:\n* grok-ok-1 (default)\n- grok-ok-1\n- default\n- \n- {secret}\n- {email}\n- {host_path}\n- {rel_host_path}\nbad-line\n'
  exit 0
fi
printf 'Available models:\n- default\n- \n- {secret}\nbad-line\n'
"##,
            mode_file.display(),
            truncated_file.display()
        ),
    );

    let fp_for = |name: &str| {
        let p = bin_dir.join(name);
        let meta = fs::metadata(&p).expect("meta");
        json!({
            "binaryPath": p.display().to_string(),
            "fileSizeBytes": meta.len(),
            "mtimeUnixSecs": meta.modified().expect("mtime").duration_since(UNIX_EPOCH).expect("epoch").as_secs(),
        })
    };
    let mut agy_fp = fp_for("agy");
    agy_fp.as_object_mut().expect("agy fp obj").insert(
        "activeAgyHome".to_string(),
        json!(
            home_dir
                .join(".gemini")
                .join("antigravity-cli")
                .display()
                .to_string()
        ),
    );
    let seeded_cache = json!({
        "version": 2,
        "providers": {
            "claude": {
                "provider": "claude",
                "fingerprint": fp_for("claude"),
                "status": "live",
                "fetchedAt": chrono::Utc::now().to_rfc3339(),
                "models": [{ "id": "claude-legacy-1", "label": "Legacy" }]
            },
            "codex": {
                "provider": "codex",
                "fingerprint": fp_for("codex"),
                "status": "live",
                "fetchedAt": chrono::Utc::now().to_rfc3339(),
                "models": [{ "id": "gpt-cached-1", "label": "Cached" }],
                "omittedModelCount": 999,
                "omittedModelReasons": [
                    { "reason": "duplicate_id", "count": 2, "samples": [secret, email, host_path, rel_host_path, pct_encoded, "api-key-leak", "oauth-leak", "jwt-leak", oversized_id, "gpt-cached-1"] },
                    { "reason": "invalid_entry", "count": 1, "samples": ["bad"] },
                    { "reason": "empty_id", "count": 0 }
                ]
            },
            "agy": {
                "provider": "agy",
                "fingerprint": agy_fp,
                "status": "failed",
                "failureKind": "all_omitted",
                "omittedModelCount": 0,
                "omittedModelReasons": [],
                "error": format!("timeout {email} {host_path} {rel_host_path} Bearer {secret} account alice@corp.com,bob@corp.com from=alice@example.com;to=bob@example.com open:/srv/acme/keys.json binary:/Applications/Codex.app/x BIN=\"/usr/local/bin/claude\" HOME=\"~/secret\" exec:/usr/local/bin/claude: denied /Users/alice/Library/Application Support/Codex/auth.json: denied"),
                "fetchedAt": chrono::Utc::now().to_rfc3339(),
                "models": []
            },
            "grok": {
                "provider": "grok",
                "fingerprint": fp_for("grok"),
                "status": "failed",
                "error": "worker failed: panic index out of bounds\n/data/alice/config.json\nNo active account subscription login",
                "omittedModelCount": 2,
                "omittedModelReasons": [{ "reason": "invalid_entry", "count": 2 }],
                "fetchedAt": chrono::Utc::now().to_rfc3339(),
                "models": []
            }
        }
    });
    fs::write(
        data_dir.join("provider-models-cache.json"),
        serde_json::to_string(&seeded_cache).expect("serialize seeded cache"),
    )
    .expect("write seeded cache");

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
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env_remove("AGY_HOME")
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
    assert!(
        reader.read_line(&mut ready_line).expect("ready line") > 0,
        "server exited before ready line"
    );
    let ready: Value = serde_json::from_str(ready_line.trim()).expect("parse ready");
    let port = ready["port"].as_u64().expect("ready port") as u16;

    let assert_no_leaks = |label: &str, payload: &Value| {
        let raw = payload.to_string();
        for needle in [
            secret,
            email,
            host_path,
            rel_host_path,
            pct_encoded,
            "api-key-leak",
            "oauth-leak",
            "jwt-leak",
            &oversized_id,
            &too_long_model_id,
            "Traceback",
            "a@corp.com",
            "b@corp.com",
            "/data/alice/config.json",
            "/srv/Acme Project Alpha/config.json",
            "alice@corp.com",
            "bob@corp.com",
            "alice@example.com",
            "bob@example.com",
            "/srv/acme/keys.json",
            "/Applications/Codex.app/x",
            "/usr/local/bin/claude",
            "/usr/local/bin/agy",
            "~/secret",
            "Application Support/Codex/auth.json",
            "/Users/alice/app.py",
            "panicked at",
            "src/main.rs:42:10",
            "index out of bounds",
        ] {
            assert!(!raw.contains(needle), "{label} leaked {needle}: {raw}");
        }
    };
    let assert_reasons_sum_and_order = |label: &str, count: u64, reasons: &[Value]| {
        let sum: u64 = reasons
            .iter()
            .map(|r| r["count"].as_u64().expect("reason count"))
            .sum();
        assert_eq!(sum, count, "{label} reasons sum mismatch: {reasons:?}");
        let rank = |name: &str| match name {
            "invalid_entry" => 0,
            "empty_id" => 1,
            "invalid_id" => 2,
            "duplicate_id" => 3,
            "unsupported_model" => 4,
            "policy_blocked" => 5,
            other => panic!("unexpected reason code {other}"),
        };
        let ranks: Vec<u8> = reasons
            .iter()
            .map(|r| rank(r["reason"].as_str().expect("reason str")))
            .collect();
        let mut sorted = ranks.clone();
        sorted.sort_unstable();
        assert_eq!(
            ranks, sorted,
            "{label} reasons out of declaration order: {reasons:?}"
        );
    };

    let (leg_st, leg_snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(leg_st, StatusCode::OK);
    assert_no_leaks("seeded reload snapshot", &leg_snap);
    let leg_providers = leg_snap["runner"]["providers"]
        .as_array()
        .expect("runner.providers");
    let leg_claude = leg_providers
        .iter()
        .find(|p| p["id"] == "claude")
        .expect("legacy claude");
    assert_eq!(leg_claude["capabilities"]["discoveryStatus"], "live");
    assert!(
        leg_claude["capabilities"]
            .get("omittedModelCount")
            .is_none(),
        "legacy cache without omission data must leave omittedModelCount absent: {leg_claude}"
    );
    let leg_codex = leg_providers
        .iter()
        .find(|p| p["id"] == "codex")
        .expect("seeded codex");
    assert_eq!(leg_codex["capabilities"]["omittedModelCount"], 3);
    let leg_codex_reasons = leg_codex["capabilities"]["omittedModelReasons"]
        .as_array()
        .expect("normalized reasons");
    assert_reasons_sum_and_order("seeded codex", 3, leg_codex_reasons);
    assert_eq!(leg_codex_reasons[0]["reason"], "invalid_entry");
    assert_eq!(leg_codex_reasons[1]["reason"], "duplicate_id");
    assert!(leg_codex_reasons[0].get("samples").is_none());
    assert_eq!(leg_codex_reasons[1]["samples"], json!(["gpt-cached-1"]));
    let leg_agy = leg_providers
        .iter()
        .find(|p| p["id"] == "agy")
        .expect("seeded agy");
    assert_eq!(
        leg_agy["capabilities"]["discoveryFailureKind"],
        "unavailable"
    );
    assert!(
        leg_agy["capabilities"].get("omittedModelCount").is_none(),
        "corrupted all_omitted with 0 reasons must normalize to unavailable without count: {leg_agy}"
    );
    let leg_grok = leg_providers
        .iter()
        .find(|p| p["id"] == "grok")
        .expect("seeded grok");
    assert_eq!(
        leg_grok["capabilities"]["discoveryFailureKind"],
        "auth_required"
    );
    assert!(
        leg_grok["capabilities"].get("omittedModelCount").is_none(),
        "auth_required cache must drop stale omittedModelCount: {leg_grok}"
    );
    assert!(
        leg_grok["capabilities"]
            .get("omittedModelReasons")
            .is_none(),
        "auth_required cache must drop stale omittedModelReasons: {leg_grok}"
    );

    assert_eq!(
        leg_grok["capabilities"]["discoveryError"],
        "Authentication required"
    );
    assert_eq!(
        leg_agy["capabilities"]["discoveryError"],
        "Model discovery failed"
    );
    let pair_mobile = |scope: &'static str, name: &'static str| async move {
        let (st, issued) = http_req(
            port,
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "scope": scope, "allowLoopback": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "issue {scope}: {issued}");
        let code = issued["code"].as_str().expect("pair code");
        let (st, exchanged) = http_req_with_token(
            port,
            Method::POST,
            "/api/auth/pair/exchange",
            None,
            Some(json!({ "code": code, "deviceName": name, "scope": scope })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "exchange {scope}: {exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
    };
    let std_mobile_tok = pair_mobile("mobile:standard", "StdModelPhone").await;
    let ro_mobile_tok = pair_mobile("mobile:readonly", "RoModelPhone").await;

    let providers_expected = [
        ("claude", "claude-ok-1"),
        ("codex", "gpt-ok-1"),
        ("agy", "gemini-ok-1"),
        ("grok", "grok-ok-1"),
    ];

    let check_mobile = async |kind: &str, error: &str| {
        for token in [&std_mobile_tok, &ro_mobile_tok] {
            let (st, body) = http_req_with_token(
                port,
                Method::GET,
                "/api/providers/models",
                Some(token),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            assert_no_leaks(kind, &body);
            for (prov, _) in providers_expected {
                let row = body["providers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|p| p["id"] == prov)
                    .unwrap();
                let caps = &row["capabilities"];
                assert_eq!(caps["discoveryStatus"], "failed");
                assert_eq!(caps["discoveryFailureKind"], kind);
                assert_eq!(caps["discoveryError"], error);
                assert_eq!(row["models"], json!([]));
                if kind == "all_omitted" {
                    let count = caps["omittedModelCount"].as_u64().unwrap();
                    assert!(count > 0);
                    assert_reasons_sum_and_order(
                        prov,
                        count,
                        caps["omittedModelReasons"].as_array().unwrap(),
                    );
                } else {
                    assert!(caps.get("omittedModelCount").is_none());
                    assert!(caps.get("omittedModelReasons").is_none());
                }
            }
        }
    };

    fs::write(&mode_file, "clean").expect("clean mode");
    for (prov, expected_id) in providers_expected {
        let (st, body) = http_req(
            port,
            Method::POST,
            &format!("/api/providers/{prov}/refresh-models"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{prov} clean={body}");
        assert_eq!(body["status"], "live", "{prov} clean={body}");
        assert_eq!(body["models"][0]["id"], expected_id, "{prov} clean={body}");
        if prov == "agy" {
            assert_eq!(body["models"][0]["label"], "gemini-ok-1");
        }
        assert_eq!(body["omittedModelCount"], 0, "{prov} clean={body}");
        assert!(
            body.get("omittedModelReasons").is_none(),
            "{prov} clean={body}"
        );
        assert!(
            body.get("discoveryFailureKind").is_none(),
            "{prov} clean={body}"
        );
    }

    fs::write(&mode_file, "cap").expect("cap mode");
    for prov in ["claude", "codex"] {
        let (st, body) = http_req(
            port,
            Method::POST,
            &format!("/api/providers/{prov}/refresh-models"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{prov} cap={body}");
        assert_eq!(body["status"], "live", "{prov} cap={body}");
        assert_eq!(body["models"].as_array().expect("models").len(), 64);
        assert_eq!(body["omittedModelCount"], 4, "{prov} cap={body}");
        assert_eq!(
            body["omittedModelReasons"],
            json!([{ "reason": "policy_blocked", "count": 4 }]),
            "{prov} cap={body}"
        );
    }

    fs::write(&mode_file, "mixed").expect("mixed mode");
    for (prov, expected_id) in providers_expected {
        let (st, body) = http_req(
            port,
            Method::POST,
            &format!("/api/providers/{prov}/refresh-models"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{prov} mixed={body}");
        assert_eq!(body["status"], "live", "{prov} mixed={body}");
        assert_eq!(body["models"].as_array().expect("models").len(), 1);
        assert_eq!(body["models"][0]["id"], expected_id, "{prov} mixed={body}");
        let omitted_count = body["omittedModelCount"]
            .as_u64()
            .unwrap_or_else(|| panic!("{prov} missing omittedModelCount: {body}"));
        let reasons = body["omittedModelReasons"]
            .as_array()
            .unwrap_or_else(|| panic!("{prov} missing omittedModelReasons: {body}"));
        assert_reasons_sum_and_order(prov, omitted_count, reasons);
        assert!(
            reasons.iter().any(|r| r["reason"] == "empty_id"),
            "{prov} missing empty_id: {reasons:?}"
        );
        assert!(
            reasons.iter().any(|r| r["reason"] == "invalid_id"),
            "{prov} missing invalid_id: {reasons:?}"
        );
        if matches!(prov, "codex" | "agy" | "grok") {
            assert!(
                reasons.iter().any(|r| r["reason"] == "unsupported_model"),
                "{prov} missing unsupported_model: {reasons:?}"
            );
        }
        let dup = reasons
            .iter()
            .find(|r| r["reason"] == "duplicate_id")
            .unwrap_or_else(|| panic!("{prov} missing duplicate_id: {reasons:?}"));
        assert_eq!(dup["count"], 1, "{prov} dup={dup}");
        assert_eq!(dup["samples"], json!([expected_id]), "{prov} dup={dup}");
        assert!(
            body.get("discoveryFailureKind").is_none(),
            "{prov} mixed must not set discoveryFailureKind: {body}"
        );
        assert_no_leaks(&format!("{prov} mixed refresh"), &body);
    }

    for (label, tok) in [
        ("mobile:standard mixed", std_mobile_tok.as_str()),
        ("mobile:readonly mixed", ro_mobile_tok.as_str()),
    ] {
        let (st, models_resp) =
            http_req_with_token(port, Method::GET, "/api/providers/models", Some(tok), None).await;
        assert_eq!(st, StatusCode::OK, "{label}: {models_resp}");
        assert_no_leaks(label, &models_resp);
        for (prov, expected_id) in providers_expected {
            let entry = models_resp["providers"]
                .as_array()
                .expect("providers")
                .iter()
                .find(|p| p["id"] == prov)
                .expect("provider in mobile models");
            assert_eq!(entry["capabilities"]["discoveryStatus"], "live");
            assert_eq!(entry["models"][0]["id"], expected_id);
            let count = entry["capabilities"]["omittedModelCount"]
                .as_u64()
                .expect("mobile omittedModelCount");
            let reasons = entry["capabilities"]["omittedModelReasons"]
                .as_array()
                .expect("mobile omittedModelReasons");
            assert_reasons_sum_and_order(&format!("{label} {prov}"), count, reasons);
        }
    }

    fs::write(&mode_file, "all_omitted").expect("all_omitted mode");
    for (prov, _) in providers_expected {
        let (st, body) = http_req(
            port,
            Method::POST,
            &format!("/api/providers/{prov}/refresh-models"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{prov} all_omitted={body}");
        assert_eq!(body["status"], "failed", "{prov} all_omitted={body}");
        assert_eq!(body["models"], json!([]), "{prov} all_omitted={body}");
        assert_eq!(
            body["discoveryFailureKind"], "all_omitted",
            "{prov} all_omitted={body}"
        );
        let count = body["omittedModelCount"]
            .as_u64()
            .unwrap_or_else(|| panic!("{prov} all_omitted missing count: {body}"));
        assert!(count >= 3, "{prov} all_omitted count={count}");
        let reasons = body["omittedModelReasons"]
            .as_array()
            .expect("all_omitted reasons");
        assert_reasons_sum_and_order(&format!("{prov} all_omitted"), count, reasons);
        assert_no_leaks(&format!("{prov} all_omitted"), &body);
    }

    check_mobile("all_omitted", "All discovered models were filtered").await;
    fs::write(&mode_file, "auth").expect("auth mode");
    for (prov, _) in providers_expected {
        let (st, body) = http_req(
            port,
            Method::POST,
            &format!("/api/providers/{prov}/refresh-models"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{prov} auth={body}");
        assert_eq!(body["status"], "failed", "{prov} auth={body}");
        assert_eq!(body["models"], json!([]), "{prov} auth={body}");
        assert_eq!(
            body["discoveryFailureKind"], "auth_required",
            "{prov} auth={body}"
        );
        assert!(
            body.get("omittedModelCount").is_none(),
            "{prov} auth={body}"
        );
        assert!(
            body.get("omittedModelReasons").is_none(),
            "{prov} auth={body}"
        );
    }

    check_mobile("auth_required", "Authentication required").await;
    fs::write(&mode_file, "unavailable").expect("unavailable mode");
    for (prov, _) in providers_expected {
        let (st, body) = http_req(
            port,
            Method::POST,
            &format!("/api/providers/{prov}/refresh-models"),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{prov} unavailable={body}");
        assert_eq!(body["status"], "failed", "{prov} unavailable={body}");
        assert_eq!(body["models"], json!([]), "{prov} unavailable={body}");
        assert_eq!(
            body["discoveryFailureKind"], "unavailable",
            "{prov} unavailable={body}"
        );
        assert!(
            body.get("omittedModelCount").is_none(),
            "{prov} unavailable={body}"
        );
        assert!(
            body.get("omittedModelReasons").is_none(),
            "{prov} unavailable={body}"
        );
        assert_no_leaks(&format!("{prov} unavailable"), &body);
    }

    check_mobile("unavailable", "Model discovery failed").await;
    let (st, unavail_snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_no_leaks("unavailable snapshot", &unavail_snap);
    for (prov, _) in providers_expected {
        let entry = unavail_snap["runner"]["providers"]
            .as_array()
            .expect("runner.providers")
            .iter()
            .find(|p| p["id"] == prov)
            .expect("provider in unavailable snapshot");
        assert_eq!(entry["capabilities"]["discoveryStatus"], "failed");
        assert_eq!(entry["capabilities"]["discoveryFailureKind"], "unavailable");
        assert!(entry["capabilities"].get("omittedModelCount").is_none());
        assert!(entry["capabilities"].get("omittedModelReasons").is_none());
    }

    for mode in [
        "stdout_auth",
        "stderr_auth",
        "long_stderr",
        "unsafe",
        "rpc_description",
    ] {
        fs::write(&mode_file, mode).unwrap();
        for (provider, _) in providers_expected {
            let (status, body) = http_req(
                port,
                Method::POST,
                &format!("/api/providers/{provider}/refresh-models"),
                Some(json!({})),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let (kind, message) = if matches!(mode, "unsafe" | "rpc_description") {
                ("unavailable", "Model discovery failed")
            } else {
                ("auth_required", "Authentication required")
            };
            assert_eq!(body["error"], message, "{provider} {mode}");
            assert_eq!(body["discoveryFailureKind"], kind);
            assert!(body.get("omittedModelCount").is_none());
            let cached = ModelDiscoveryCache::new(Some(&data_dir))
                .get_cached(provider)
                .unwrap();
            assert_eq!(cached.error.as_deref(), Some(message));
            assert_eq!(cached.omitted_model_count, None);
            assert!(cached.omitted_model_reasons.is_empty());
            let disk: Value = serde_json::from_slice(
                &fs::read(data_dir.join("provider-models-cache.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(disk["providers"][provider]["error"], message);
            assert_eq!(disk["providers"][provider]["failureKind"], kind);
        }
    }

    fs::write(&mode_file, "truncated").unwrap();
    let (st, body) = http_req(
        port,
        Method::POST,
        "/api/providers/grok/refresh-models",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["models"], json!([]), "must reject truncated model ID");
    assert_eq!(body["discoveryFailureKind"], "unavailable");
    assert_eq!(body["error"], "Model discovery failed");
    fs::write(&mode_file, "empty").unwrap();
    let (st, empty) = http_req(
        port,
        Method::POST,
        "/api/providers/claude/refresh-models",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(empty["discoveryFailureKind"], "unavailable");
    assert!(empty.get("omittedModelCount").is_none());
    assert!(empty.get("omittedModelReasons").is_none());
    let cached = ModelDiscoveryCache::new(Some(&data_dir))
        .get_cached("claude")
        .unwrap();
    assert_eq!(cached.omitted_model_count, None);
    assert!(cached.omitted_model_reasons.is_empty());

    for mode in ["unavailable_trace", "unavailable_panic"] {
        fs::write(&mode_file, mode).expect("write exception mode");
        let (st, body) = http_req(
            port,
            Method::POST,
            "/api/providers/claude/refresh-models",
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{mode}={body}");
        assert_eq!(body["status"], "failed", "{mode}={body}");
        assert_eq!(body["discoveryFailureKind"], "unavailable", "{mode}={body}");
        assert_no_leaks(mode, &body);
        let (st, ro_body) = http_req_with_token(
            port,
            Method::GET,
            "/api/providers/models",
            Some(ro_mobile_tok.as_str()),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{mode} ro={ro_body}");
        assert_no_leaks(&format!("{mode} mobile:readonly"), &ro_body);
    }

    drop(_guard);

    let acp_data_dir = root.join("acp-data");
    let acp_lock_home = root.join("acp-lock-home");
    fs::create_dir_all(&acp_data_dir).expect("acp data dir");
    fs::create_dir_all(&acp_lock_home).expect("acp lock home");
    let mut acp_child =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"))
            .env_remove("AFDESK_B_OFF")
            .env_remove("AF_B_OFF")
            .env(
                "AFDESK_MIGRATIONS_DIR",
                af_desk_db::test_support::migrations_dir(),
            )
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env_remove("AGY_HOME")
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
                acp_lock_home.to_str().expect("acp lock path"),
                "--data-dir",
                acp_data_dir.to_str().expect("acp data path"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn acp af-desk-server");
    let acp_stdout = acp_child.stdout.take().expect("acp stdout pipe");
    let _acp_guard = ChildServerGuard { child: acp_child };
    let mut acp_reader = BufReader::new(acp_stdout);
    let mut acp_ready_line = String::new();
    assert!(
        acp_reader
            .read_line(&mut acp_ready_line)
            .expect("acp ready")
            > 0,
        "acp server exited before ready line"
    );
    let acp_ready: Value = serde_json::from_str(acp_ready_line.trim()).expect("parse acp ready");
    let acp_port = acp_ready["port"].as_u64().expect("acp ready port") as u16;

    fs::write(&mode_file, "acp_all_omitted").expect("acp_all_omitted mode");
    let (st, grok_acp_om) = http_req(
        acp_port,
        Method::POST,
        "/api/providers/grok/refresh-models",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "grok acp_all_omitted={grok_acp_om}");
    assert_eq!(grok_acp_om["status"], "failed");
    assert_eq!(grok_acp_om["discoveryFailureKind"], "all_omitted");
    assert_eq!(grok_acp_om["omittedModelCount"], 2);

    fs::write(&mode_file, "acp_auth").expect("acp_auth mode");
    let (st, grok_acp_auth) = http_req(
        acp_port,
        Method::POST,
        "/api/providers/grok/refresh-models",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "grok acp_auth={grok_acp_auth}");
    assert_eq!(grok_acp_auth["status"], "failed");
    assert_eq!(grok_acp_auth["discoveryFailureKind"], "auth_required");
    assert!(grok_acp_auth.get("omittedModelCount").is_none());

    let isolated =
        af_desk_server::model_discovery::isolated_child_discovery_env(&home_dir, &bin_dir);
    let missing = root.join("missing".repeat(24));
    let extra_env = BTreeMap::from([("GROK_HOME".to_string(), missing.display().to_string())]);
    let ctx = af_desk_server::providers::DiscoveryContext {
        bin_path: &bin_dir.join("grok"),
        child_env: &isolated,
        extra_env: Some(&extra_env),
    };
    let socket_failure = SupportedProvider::Grok
        .discover_models(&ctx)
        .await
        .unwrap_err();
    assert_eq!(socket_failure.message(), "Authentication required");
    for mode in ["acp_auth_empty", "acp_auth_omitted"] {
        fs::write(&mode_file, mode).unwrap();
        let (st, empty) = http_req(
            acp_port,
            Method::POST,
            "/api/providers/grok/refresh-models",
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(empty["discoveryFailureKind"], "auth_required");
        assert_eq!(empty["error"], "Authentication required");
        assert!(empty.get("omittedModelCount").is_none());
    }

    fs::write(&mode_file, "acp_auth_timeout").expect("acp_auth_timeout mode");
    let (st, grok_acp_auth_timeout) = http_req(
        acp_port,
        Method::POST,
        "/api/providers/grok/refresh-models",
        Some(json!({})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "grok acp_auth_timeout={grok_acp_auth_timeout}"
    );
    assert_eq!(grok_acp_auth_timeout["status"], "failed");
    assert_eq!(
        grok_acp_auth_timeout["discoveryFailureKind"],
        "auth_required"
    );
    assert!(grok_acp_auth_timeout.get("omittedModelCount").is_none());

    fs::write(&mode_file, "acp_cap").expect("acp_cap mode");
    let (st, agy_acp_cap) = http_req(
        acp_port,
        Method::POST,
        "/api/providers/agy/refresh-models",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "agy acp_cap={agy_acp_cap}");
    assert_eq!(agy_acp_cap["status"], "live");
    assert_eq!(
        agy_acp_cap["models"].as_array().expect("agy models").len(),
        64
    );
    assert_eq!(agy_acp_cap["omittedModelCount"], 4);
    assert_eq!(
        agy_acp_cap["omittedModelReasons"],
        json!([{ "reason": "policy_blocked", "count": 4 }])
    );
    let agy_rpc_text = fs::read_to_string(&agy_rpc_log).expect("read agy rpc log");
    let set_config_count = agy_rpc_text
        .lines()
        .filter(|line| line.contains("\"method\":\"session/set_config_option\""))
        .count();
    assert_eq!(
        set_config_count, 63,
        "agy ACP must skip set_config_option RPC for models >= 64, got {set_config_count}"
    );

    fs::write(&mode_file, "acp_rpc_path").expect("acp_rpc_path mode");
    let direct = af_desk_server::providers::agy::discover_agy_models_via_promptless_acp(
        &bin_dir.join("agy"),
        &isolated,
        None,
        Duration::from_secs(3),
    )
    .await
    .unwrap_err();
    assert_eq!(
        fs::read_to_string(root.join("rpc-marker")).unwrap().trim(),
        "rpc-error"
    );
    assert_eq!(direct.message(), "Model discovery failed");
    let (st, agy_acp_rpc_path) = http_req(
        acp_port,
        Method::POST,
        "/api/providers/agy/refresh-models",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "agy acp_rpc_path={agy_acp_rpc_path}");
    assert_eq!(agy_acp_rpc_path["status"], "failed");
    assert_eq!(agy_acp_rpc_path["discoveryFailureKind"], "unavailable");
    assert_eq!(agy_acp_rpc_path["error"], "Model discovery failed");
    assert_no_leaks("agy acp_rpc_path", &agy_acp_rpc_path);

    drop(_acp_guard);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn subscription_logout_with_nonzero_exit_requires_authentication() {
    let root = unique_temp_dir("subscription-logout");
    let bin = root.join("claude");
    fs::write(
        &bin,
        r#"#!/bin/sh
[ "$*" = "auth status" ] || exit 2
echo '{"loggedIn":false,"authMethod":"none"}'
exit 1
"#,
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let env = af_desk_server::model_discovery::isolated_subscription_child_env(
        &root, &root, &root, "claude", None,
    )
    .unwrap();
    let failure = SupportedProvider::Claude
        .discover_models(&af_desk_server::providers::DiscoveryContext {
            bin_path: &bin,
            child_env: &env,
            extra_env: None,
        })
        .await
        .unwrap_err();
    fs::remove_dir_all(root).unwrap();
    assert_eq!(
        failure,
        af_desk_server::model_discovery::DiscoveryFailure::AuthRequired
    );
}

#[tokio::test]
async fn codex_discovery_limits_do_not_apply_to_shared_initialization() {
    use tokio::io::AsyncBufReadExt;
    let root = unique_temp_dir("metadata-size");
    let bin = root.join("codex");
    let long_file = root.join("response");
    fs::write(
        &bin,
        format!(
            r#"#!/bin/sh
read -r init
/bin/cat '{}'
read -r initialized
read -r request
printf '%s\n' '{{"id":2,"result":{{"data":[{{"model":"usable"}}]}}}}'
"#,
            long_file.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let env = af_desk_server::model_discovery::isolated_child_discovery_env(&root, &root);
    for prefix in ["\n".repeat(4096), " ".repeat(1024 * 1024)] {
        fs::write(
            &long_file,
            format!("{prefix}{}\n", json!({"id":1,"result":{}})),
        )
        .unwrap();
        let mut child = tokio::process::Command::new(&bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut lines = tokio::io::BufReader::new(child.stdout.take().unwrap()).lines();
        af_desk_server::providers::codex::initialize_codex_metadata(&mut stdin, &mut lines, false)
            .await
            .unwrap();
        drop(stdin);
        child.wait().await.unwrap();
        let failure = SupportedProvider::Codex
            .discover_models(&af_desk_server::providers::DiscoveryContext {
                bin_path: &bin,
                child_env: &env,
                extra_env: None,
            })
            .await
            .unwrap_err();
        assert_eq!(failure.message(), "Model discovery failed");
    }
    fs::remove_dir_all(root).unwrap();
}
