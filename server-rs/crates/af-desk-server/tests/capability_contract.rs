#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::capability::{Capability, Verb, rows};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::features::af_cli::attach::AfAttachConfig;
use af_desk_server::server::{RunningServer, spawn_isolated_server_with_attach_config};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const TOKEN: &str = "capability-contract-token-0123456789abcdef";
const NO_TIMER_CALL_DURING_A_TEST: Duration = Duration::from_secs(60 * 60);
static SEQ: AtomicU64 = AtomicU64::new(1);

const EXPECTED_IDS: &[&str] = &[
    "sessions.side_chat",
    "sessions.review",
    "sessions.handoff",
    "sessions.promote",
    "sessions.checkpoints",
    "sessions.delete",
    "workbench.browser",
    "voice.speech",
    "voice.local_stt",
    "voice.stt_explicit_engine",
    "studios.backup_verify",
    "studios.bot_command",
    "bots.browser",
    "bots.computer_control",
    "bots.workflow_definitions",
    "bots.templates",
    "bots.action_tickets",
    "bots.backup_restore",
    "bots.library_index",
    "bots.onboarding",
    "mobile.biometric",
    "mobile.push",
    "channels.delivery",
    "connectors.runtime",
    "github.sync",
    "github.pr_merge",
    "factory.set_type",
    "factory.follow_ups",
    "factory.regression_watch",
    "images.remote_fetch",
    "images.connection_test",
    "app.self_update",
    "updates.server_deployment",
    "qa.summary_model",
    "automations.import",
    "automations.starter",
    "automations.templates",
    "automations.upcoming",
    "automations.power_gate",
    "agent_config.diff",
    "agent_config.hooks_skills_write",
    "mcp_marketplace.preview",
    "setup.claude_sdk",
    "providers.history",
    "mcp_marketplace.install_test",
    "qa.headless_browser",
    "qa.mobile_tooling",
    "qa.ios_simulator_input",
    "qa.ios_simulator_advanced",
    "oncall.repro",
    "oncall.repro_mobile_lease",
    "af.gc_run",
    "af.incident_publish",
    "providers.agy_read_only",
    "bots.workflow_handoff_steps",
    "bots.workflow_triggers_skills",
    "bots.routine_run_once_on_wake",
    "automations.extended_guards",
    "af.stage_models",
    "af.parallel_review",
    "af.effort_max",
    "sessions.pr_feedback",
    "settings.utility_model",
    "channels.webhook_bot_wake",
    "af.unverified_start_models",
    "providers.cli_update",
    "providers.cli_auto_update",
    "sessions.conversation_quote",
    "sessions.approved_recall",
    "sessions.starter_issues",
    "projects.materials",
    "projects.modes",
    "sessions.material_ref_guard",
    "sessions.completion_checks",
    "sessions.human_checks",
    "bots.result_checklists",
    "lsp.manager",
    "lsp.bridge",
    "providers.anthropic_messages",
    "providers.openai_responses",
    "providers.google_generate_content",
    "bots.memory_restore_review",
    "bots.project_improvement",
    "bots.project_improvement_handoff",
    "personal_assist.connector_read",
    "personal_assist.web_read",
    "personal_assist.web_handoff",
    "personal_assist.device_query",
    "personal_assist.action",
    "personal_assist.reply_style",
    "providers.multi_account_login",
    "skills.sync",
    "sessions.pm_work_tasks",
    "sessions.limit_resume_policy",
    "sessions.limit_reset_notify",
    "sessions.schedules",
    "sessions.agents",
    "sessions.inline_reports",
    "sessions.results",
    "host.managed_coding_worker",
    "host.mobile_qa",
    "live.surface",
    "live.android",
    "live.ios",
    "live.chrome",
    "live.remote_control",
    "remote.encrypted",
    "notifications.turn_completed_category",
    "bots.workflow_trials",
    "bots.workflow_trial_repair",
    "bots.workflow_bounded_repair",
];

const BUILD_FEATURE_IDS: &[&str] = &["skills.sync"];

const ROUTE_LESS_AVAILABLE_IDS: &[&str] = &[
    "sessions.limit_resume_policy",
    "voice.stt_explicit_engine",
    "automations.extended_guards",
    "sessions.pr_feedback",
    "settings.utility_model",
    "projects.modes",
    "notifications.turn_completed_category",
];

const RUNTIME_PROBED_IDS: &[&str] = &[
    "workbench.browser",
    "bots.browser",
    "qa.headless_browser",
    "qa.mobile_tooling",
    "qa.ios_simulator_input",
    "oncall.repro",
    "oncall.repro_mobile_lease",
    "automations.power_gate",
    "lsp.manager",
    "lsp.bridge",
    "providers.anthropic_messages",
    "providers.openai_responses",
    "providers.google_generate_content",
    "host.managed_coding_worker",
    "host.mobile_qa",
    "live.surface",
    "live.android",
    "live.ios",
    "live.chrome",
    "live.remote_control",
];

const BUILT_PROBES: &[(&str, &str, &str)] = &[
    ("DELETE", "/api/sessions/s-1", "sessions.delete"),
    ("GET", "/api/remote-image/cap-probe", "images.remote_fetch"),
    ("POST", "/api/remote-image", "images.remote_fetch"),
    ("POST", "/api/connectors/c-1/sync", "connectors.runtime"),
    ("POST", "/api/connectors/c-1/test", "connectors.runtime"),
    ("POST", "/api/bots/tickets/issue", "bots.action_tickets"),
    ("POST", "/api/bots/tickets/dispatch", "bots.action_tickets"),
    ("GET", "/api/channels/tickets", "bots.action_tickets"),
    ("POST", "/api/channels/tickets", "bots.action_tickets"),
    ("POST", "/api/webhooks/slack", "channels.delivery"),
    ("POST", "/api/channels/inbound", "channels.delivery"),
    ("GET", "/api/channels/ingress", "channels.delivery"),
    ("GET", "/api/channels/status", "channels.delivery"),
    ("GET", "/api/agent-config/diff", "agent_config.diff"),
    (
        "POST",
        "/api/mcp-marketplace/preview",
        "mcp_marketplace.preview",
    ),
    (
        "POST",
        "/api/mcp-marketplace/preview-test",
        "mcp_marketplace.preview",
    ),
    (
        "POST",
        "/api/mcp-marketplace/installs/inst-1/test",
        "mcp_marketplace.install_test",
    ),
    ("POST", "/api/stt", "voice.speech"),
    ("POST", "/api/tts", "voice.speech"),
    ("GET", "/api/voice/voices", "voice.speech"),
    ("POST", "/api/utility/speech-summary", "voice.speech"),
    ("GET", "/api/voice/local", "voice.local_stt"),
    (
        "GET",
        "/api/sessions/s-1/checkpoints",
        "sessions.checkpoints",
    ),
    ("POST", "/api/sessions/s-1/restore", "sessions.checkpoints"),
    ("POST", "/api/sessions/s-1/review", "sessions.review"),
    ("POST", "/api/sessions/s-1/handoff", "sessions.handoff"),
    (
        "POST",
        "/api/sessions/s-1/context-handoff",
        "sessions.handoff",
    ),
    ("POST", "/api/sessions/s-1/promote", "sessions.promote"),
    ("POST", "/api/sessions/s-1/side-chat", "sessions.side_chat"),
    (
        "POST",
        "/api/sessions/s-1/limit-resume/cancel",
        "sessions.limit_reset_notify",
    ),
    (
        "POST",
        "/api/sessions/s-1/limit-resume/change",
        "sessions.limit_reset_notify",
    ),
    ("GET", "/api/sessions/s-1/schedules", "sessions.schedules"),
    (
        "POST",
        "/api/sessions/s-1/schedules/ss-1/run",
        "sessions.schedules",
    ),
    (
        "POST",
        "/api/sessions/s-1/schedule-drafts",
        "sessions.schedules",
    ),
    (
        "POST",
        "/api/sessions/s-1/schedule-drafts/sd-1/confirm",
        "sessions.schedules",
    ),
    ("GET", "/api/session-schedules", "sessions.schedules"),
    ("GET", "/api/sessions/s-1/agents", "sessions.agents"),
    (
        "GET",
        "/api/sessions/s-1/work-tasks",
        "sessions.pm_work_tasks",
    ),
    (
        "GET",
        "/api/sessions/s-1/work-tasks/cap-probe",
        "sessions.pm_work_tasks",
    ),
    (
        "POST",
        "/api/sessions/s-1/work-tasks/cap-probe/pause",
        "sessions.pm_work_tasks",
    ),
    (
        "POST",
        "/api/sessions/s-1/work-tasks/cap-probe/resume",
        "sessions.pm_work_tasks",
    ),
    (
        "GET",
        "/api/projects/p-1/starter-issues",
        "sessions.starter_issues",
    ),
    (
        "GET",
        "/api/projects/p-1/starter-issues/1",
        "sessions.starter_issues",
    ),
    ("GET", "/api/projects/p-1/materials", "projects.materials"),
    (
        "GET",
        "/api/projects/p-1/materials/m1_ZG9jcy9kcmFmdC5tZA",
        "projects.materials",
    ),
    (
        "POST",
        "/api/orchestration/home/project-request",
        "sessions.material_ref_guard",
    ),
    (
        "GET",
        "/api/bots/b-1/result-checklists/blk-1",
        "bots.result_checklists",
    ),
    (
        "PATCH",
        "/api/bots/b-1/result-checklists/blk-1/items/item-1",
        "bots.result_checklists",
    ),
    (
        "POST",
        "/api/bots/estop/release-challenge",
        "mobile.biometric",
    ),
    (
        "POST",
        "/api/bots/tickets/biometric-challenge",
        "mobile.biometric",
    ),
    ("POST", "/api/mobile/push-token", "mobile.push"),
    ("GET", "/api/bots/library", "bots.library_index"),
    ("POST", "/api/automations/import", "automations.import"),
    (
        "POST",
        "/api/automations/import/preview",
        "automations.import",
    ),
    ("POST", "/api/automations/import/link", "automations.import"),
    ("POST", "/api/automations/reload", "automations.import"),
    (
        "POST",
        "/api/projects/p-1/automations/starter",
        "automations.starter",
    ),
    ("GET", "/api/automations/templates", "automations.templates"),
    ("GET", "/api/automations/upcoming", "automations.upcoming"),
    ("GET", "/api/github/connection", "github.sync"),
    ("POST", "/api/projects/p-1/github/sync", "github.sync"),
    ("GET", "/api/sessions/s-1/github", "github.sync"),
    ("GET", "/api/prs/pr-1", "github.sync"),
    ("POST", "/api/prs/pr-1/merge", "github.pr_merge"),
    ("POST", "/api/bots/cap-probe/messages", "qa.summary_model"),
    ("GET", "/api/bots/templates", "bots.templates"),
    ("GET", "/api/bots/role-packs", "bots.templates"),
    ("POST", "/api/bots/packs/preview", "bots.templates"),
    (
        "POST",
        "/api/bots/packs/install-approvals",
        "bots.templates",
    ),
    ("POST", "/api/bots/packs/commit", "bots.templates"),
    ("POST", "/api/bots/draft", "bots.templates"),
    ("POST", "/api/images/test", "images.connection_test"),
    ("GET", "/api/setup/claude-sdk", "setup.claude_sdk"),
    ("POST", "/api/setup/claude-sdk/install", "setup.claude_sdk"),
    (
        "GET",
        "/api/bots/b-1/workflows/w-1",
        "bots.workflow_definitions",
    ),
    (
        "PATCH",
        "/api/bots/b-1/workflows/w-1",
        "bots.workflow_definitions",
    ),
    (
        "DELETE",
        "/api/bots/b-1/workflows/w-1",
        "bots.workflow_definitions",
    ),
    (
        "POST",
        "/api/bots/b-1/workflows/w-1/run",
        "bots.workflow_definitions",
    ),
    (
        "GET",
        "/api/bots/b-1/workflow-trials/tools",
        "bots.workflow_trials",
    ),
    (
        "POST",
        "/api/bots/b-1/workflow-trials",
        "bots.workflow_trials",
    ),
    ("GET", "/api/bots/workflows", "bots.workflow_handoff_steps"),
    (
        "GET",
        "/api/bots/workflows",
        "bots.workflow_triggers_skills",
    ),
    (
        "GET",
        "/api/bots/workflows",
        "bots.routine_run_once_on_wake",
    ),
    ("GET", "/api/webhooks/status", "channels.webhook_bot_wake"),
    ("GET", "/api/providers/codex/history", "providers.history"),
    (
        "POST",
        "/api/providers/codex/history/hide",
        "providers.history",
    ),
    (
        "GET",
        "/api/providers/unknown-cap-probe/update",
        "providers.cli_update",
    ),
    (
        "POST",
        "/api/providers/unknown-cap-probe/update",
        "providers.cli_update",
    ),
    (
        "POST",
        "/api/studios/backup/verify",
        "studios.backup_verify",
    ),
    ("POST", "/api/studios/bot/command", "studios.bot_command"),
    (
        "POST",
        "/api/projects/p-1/factory/set-type",
        "factory.set_type",
    ),
    (
        "POST",
        "/api/projects/p-1/factory/items/i-1/follow-ups/file",
        "factory.follow_ups",
    ),
    (
        "POST",
        "/api/projects/p-1/factory/items/i-1/follow-ups/dismiss",
        "factory.follow_ups",
    ),
    (
        "POST",
        "/api/projects/p-1/factory/items/i-1/spot-check/file-issue",
        "factory.follow_ups",
    ),
    ("POST", "/api/bots/backups/restore", "bots.backup_restore"),
    (
        "POST",
        "/api/bots/b-1/onboarding/first-chat/accept",
        "bots.onboarding",
    ),
    ("POST", "/api/bots/b-1/mcp-connectors", "bots.onboarding"),
];

const FAKE_SUCCESS_PROBES: &[(&str, &str, &str, &str)] = &[
    (
        "POST",
        "/api/updates/install",
        "app.self_update",
        "disabled",
    ),
    (
        "POST",
        "/api/updates/rollback",
        "app.self_update",
        "disabled",
    ),
    ("POST", "/api/af/gc", "af.gc_run", "missing_dependency"),
];

struct Harness {
    server: RunningServer,
    data_dir: PathBuf,
    root: PathBuf,
}

impl Harness {
    async fn start(label: &str) -> Self {
        Self::start_with_upstream(label, None).await
    }

    async fn start_with_upstream(label: &str, legacy_upstream: Option<String>) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-capability-{label}-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("lock home");
        fs::create_dir_all(&data_dir).expect("data dir");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        fs::create_dir_all(&discovery_home).expect("discovery home");
        fs::create_dir_all(&discovery_bin).expect("discovery bin");
        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle"),
            ),
            version: "0.0.0-capability".to_string(),
            instance_id: "capability-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let attach = AfAttachConfig {
            poll_interval: NO_TIMER_CALL_DURING_A_TEST,
            ..AfAttachConfig::default()
        };
        let server =
            spawn_isolated_server_with_attach_config(config, discovery_home, discovery_bin, attach)
                .await
                .expect("spawn server");
        server.computer_use().set_dry_run_os_commands(true);
        Self {
            server,
            data_dir,
            root,
        }
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    fn force_computer_helper(&self, installed: bool) {
        let path = self.root.join("computer-use-helper");
        if installed {
            fs::write(&path, b"#!/bin/sh\nexit 1\n").expect("write helper stub");
        } else {
            let _ = fs::remove_file(&path);
        }
        self.server.computer_use().set_test_helper(Some(path));
    }

    async fn snapshot_items(&self) -> serde_json::Map<String, Value> {
        let (status, body) = request(self.port(), Some(TOKEN), "GET", "/api/snapshot").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["capabilities"]["schema"], json!(1), "{body}");
        body["capabilities"]["items"]
            .as_object()
            .cloned()
            .expect("capabilities.items object")
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn request(port: u16, token: Option<&str>, method: &str, path: &str) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let method = Method::from_bytes(method.as_bytes()).expect("method");
    let payload = if method == Method::GET {
        Vec::new()
    } else {
        b"{}".to_vec()
    };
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
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn websocket_upgrade(port: u16, path: &str, token: Option<&str>) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let auth = token
        .map(|tok| format!("Authorization: Bearer {tok}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write");
    let mut raw = Vec::new();
    let mut buf = vec![0u8; 4096];
    loop {
        let read = tokio::time::timeout(std::time::Duration::from_secs(5), stream.read(&mut buf))
            .await
            .expect("websocket response before timeout")
            .expect("read");
        if read == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..read]);
        if raw.starts_with(b"HTTP/1.1 101") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&raw).to_string();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status line in {text:?}"));
    let body = text
        .split_once("\r\n\r\n")
        .and_then(|(_, body)| serde_json::from_str(body).ok())
        .unwrap_or(Value::Null);
    (status, body)
}

fn expected_status(reason: &str) -> StatusCode {
    match reason {
        "not_built" | "unsupported_platform" => StatusCode::NOT_IMPLEMENTED,
        "missing_dependency" | "disabled" => StatusCode::SERVICE_UNAVAILABLE,
        other => panic!("reason outside the closed set: {other}"),
    }
}

fn expected_computer_reason() -> &'static str {
    if cfg!(target_os = "macos") {
        "missing_dependency"
    } else {
        "unsupported_platform"
    }
}

fn assert_rejected(status: StatusCode, body: &Value, capability: &str, reason: &str, what: &str) {
    assert_eq!(status, expected_status(reason), "{what}: {body}");
    assert_eq!(
        body["error"]["code"], "capability_unavailable",
        "{what}: {body}"
    );
    assert_eq!(body["error"]["capability"], capability, "{what}: {body}");
    assert_eq!(body["error"]["reason"], reason, "{what}: {body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty()),
        "{what}: {body}"
    );
}

fn build_feature_snapshot(id: &str) -> Value {
    match id {
        "skills.sync" if cfg!(feature = "skills-sync") => json!({ "state": "available" }),
        "skills.sync" => json!({ "state": "unavailable", "reason": "disabled" }),
        other => panic!("no build feature snapshot for {other}"),
    }
}

fn concrete_path(pattern: &str) -> String {
    pattern
        .split('/')
        .map(|seg| match seg {
            "*" | "**" => "cap-probe",
            other => other.trim_end_matches('*'),
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn methods_for(verb: Verb) -> &'static [&'static str] {
    match verb {
        Verb::Get => &["GET", "HEAD"],
        Verb::Post => &["POST"],
        Verb::GetPost => &["GET", "HEAD", "POST"],
        Verb::GetPatch => &["GET", "HEAD", "PATCH"],
        Verb::GetPut => &["GET", "HEAD", "PUT"],
        Verb::Delete => &["DELETE"],
        Verb::Any => &["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"],
    }
}

fn assert_rejected_for(
    method: &str,
    status: StatusCode,
    body: &Value,
    capability: &str,
    reason: &str,
    what: &str,
) {
    if method == "HEAD" {
        assert_eq!(status, expected_status(reason), "{what}");
        assert_eq!(body, &Value::Null, "{what}");
    } else {
        assert_rejected(status, body, capability, reason, what);
    }
}

fn db_row_total(data_dir: &Path) -> i64 {
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open server db");
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?;
        let tables: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<_, _>>()?;
        let mut total = 0i64;
        for table in tables {
            let count: i64 =
                conn.query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
                    row.get(0)
                })?;
            total += count;
        }
        Ok(total)
    })
    .expect("count rows")
}

fn af_call_lines(data_dir: &Path) -> usize {
    fs::read_to_string(data_dir.join("af-calls.jsonl"))
        .map(|s| s.lines().filter(|l| !l.is_empty()).count())
        .unwrap_or(0)
}

#[tokio::test]
async fn t1_snapshot_capabilities_list_every_capability_id() {
    let h = Harness::start("t1").await;
    let items = h.snapshot_items().await;

    assert_eq!(
        items["agent_config.hooks_skills_write"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    assert_eq!(
        items["sessions.inline_reports"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    assert_eq!(
        items["remote.encrypted"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    assert_eq!(items["agent_config.diff"], json!({ "state": "available" }));

    let snapshot_ids: BTreeSet<&str> = items.keys().map(String::as_str).collect();
    let enum_ids: BTreeSet<&str> = Capability::ALL.iter().map(|c| c.id()).collect();
    let expected: BTreeSet<&str> = EXPECTED_IDS.iter().copied().collect();
    assert_eq!(expected.len(), EXPECTED_IDS.len());
    assert_eq!(snapshot_ids, expected);
    assert_eq!(enum_ids, expected);
    let disabled = af_desk_server::capability::snapshot_value(
        &af_desk_server::capability::ProbeCtx::default(),
    );
    for id in [
        "sessions.limit_resume_policy",
        "sessions.limit_reset_notify",
        "sessions.schedules",
        "sessions.agents",
    ] {
        assert_eq!(items[id], json!({ "state": "available" }), "{id}");
        assert_eq!(
            disabled["items"][id],
            json!({ "state": "unavailable", "reason": "disabled" }),
            "{id}"
        );
    }

    for (id, item) in &items {
        match item["state"].as_str() {
            Some("available") => assert_eq!(item.as_object().map(|o| o.len()), Some(1), "{id}"),
            Some("unavailable") => {
                let reason = item["reason"].as_str().unwrap_or_default();
                let _ = expected_status(reason);
            }
            other => panic!("{id}: unexpected state {other:?}"),
        }
    }

    assert_eq!(
        items["qa.ios_simulator_advanced"],
        json!({ "state": "unavailable", "reason": "unsupported_platform" })
    );

    let (_, body) = request(h.port(), Some(TOKEN), "GET", "/api/snapshot").await;
    assert!(body["features"]["automations"].is_boolean(), "{body}");
    assert_eq!(items["oncall.repro_mobile_lease"], items["oncall.repro"]);
    h.shutdown().await;
}

#[tokio::test]
async fn t2_unavailable_routes_reject_without_doing_the_work() {
    let h = Harness::start("t2").await;
    h.force_computer_helper(false);
    let items = h.snapshot_items().await;
    let rows_before = db_row_total(&h.data_dir);
    let af_before = af_call_lines(&h.data_dir);

    for (method, path, capability, reason) in FAKE_SUCCESS_PROBES {
        let (status, body) = request(h.port(), Some(TOKEN), method, path).await;
        assert_rejected(
            status,
            &body,
            capability,
            reason,
            &format!("{method} {path}"),
        );
    }

    for path in [
        "/api/bots/b-1/computer/action",
        "/api/computer/permissions/open",
        "/api/computer/permissions/reset",
    ] {
        let (status, body) = request(h.port(), Some(TOKEN), "POST", path).await;
        assert_rejected(
            status,
            &body,
            "bots.computer_control",
            expected_computer_reason(),
            &format!("POST {path} without helper"),
        );
    }

    for (method, path) in [("HEAD", "/api/oncall/repro-runs")] {
        let row = rows()
            .find(|row| {
                row.routes.iter().any(|r| {
                    let concrete = concrete_path(r.pattern);
                    concrete == path
                        || (r.pattern.ends_with("/**")
                            && path.starts_with(r.pattern.trim_end_matches("/**")))
                })
            })
            .unwrap_or_else(|| panic!("no row for {path}"));
        let id = row.capability.id();
        if let Some(reason) = items[id]["reason"].as_str() {
            let (status, body) = request(h.port(), Some(TOKEN), method, path).await;
            assert_rejected_for(
                method,
                status,
                &body,
                id,
                reason,
                &format!("{method} {path}"),
            );
        }
    }

    let mut checked = 0usize;
    for row in rows() {
        let id = row.capability.id();
        let item = &items[id];
        if BUILD_FEATURE_IDS.contains(&id) {
            assert_eq!(*item, build_feature_snapshot(id), "{id}");
            assert!(row.routes.is_empty(), "{id}");
            continue;
        }
        if RUNTIME_PROBED_IDS.contains(&id) && item["state"] == "available" {
            continue;
        }
        if BUILT_PROBES.iter().any(|(_, _, built)| *built == id) {
            assert_eq!(*item, json!({ "state": "available" }), "{id}");
            continue;
        }
        if ROUTE_LESS_AVAILABLE_IDS.contains(&id) {
            assert_eq!(*item, json!({ "state": "available" }), "{id}");
            assert!(row.routes.is_empty(), "{id}");
            continue;
        }
        assert_eq!(
            item["state"], "unavailable",
            "{id} is expected to start unavailable"
        );
        let reason = item["reason"].as_str().expect("reason");
        for route in row.routes.iter().filter(|r| !r.pattern.starts_with("/ws/")) {
            let path = concrete_path(route.pattern);
            for method in methods_for(route.verb) {
                let (status, body) = request(h.port(), Some(TOKEN), method, &path).await;
                assert_rejected_for(
                    method,
                    status,
                    &body,
                    id,
                    reason,
                    &format!("{method} {path}"),
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= FAKE_SUCCESS_PROBES.len(), "{checked}");

    for (method, path, capability) in BUILT_PROBES {
        assert!(rows().any(|row| row.capability.id() == *capability));
        let (_, body) = request(h.port(), Some(TOKEN), method, path).await;
        assert_ne!(
            body["error"]["code"], "capability_unavailable",
            "{method} {path}: {body}"
        );
        assert!(body["error"].get("capability").is_none(), "{body}");
    }

    let (status, body) = websocket_upgrade(h.port(), "/ws/browser", None).await;
    assert_eq!(status, 401, "unauthenticated WS /ws/browser: {body}");
    assert!(body["error"].get("capability").is_none(), "{body}");
    assert_ne!(body["error"]["code"], "capability_unavailable", "{body}");
    if items["workbench.browser"]["state"] == "unavailable" {
        let browser_reason = items["workbench.browser"]["reason"]
            .as_str()
            .expect("reason");
        let (status, body) = websocket_upgrade(h.port(), "/ws/browser", Some(TOKEN)).await;
        assert_eq!(
            u16::from(expected_status(browser_reason)),
            status,
            "/ws/browser: {body}"
        );
        assert_rejected(
            expected_status(browser_reason),
            &body,
            "workbench.browser",
            browser_reason,
            "WS /ws/browser",
        );
    }

    assert_eq!(db_row_total(&h.data_dir), rows_before);
    assert_eq!(af_call_lines(&h.data_dir), af_before);
    h.shutdown().await;
}

#[tokio::test]
async fn t3_rejection_reason_matches_snapshot_reason() {
    let h = Harness::start("t3").await;
    h.force_computer_helper(false);
    let items = h.snapshot_items().await;
    for row in rows() {
        let Some(route) = row.routes.first() else {
            continue;
        };
        let id = row.capability.id();
        if items[id]["state"] == "available" {
            continue;
        }
        let path = concrete_path(route.pattern);
        let method = methods_for(route.verb)[0];
        let (_, body) = request(h.port(), Some(TOKEN), method, &path).await;
        assert_eq!(body["error"]["reason"], items[id]["reason"], "{id}: {body}");
    }
    assert_eq!(
        items["bots.computer_control"],
        json!({ "state": "unavailable", "reason": expected_computer_reason() })
    );

    h.force_computer_helper(true);
    let items = h.snapshot_items().await;
    let (status, body) = request(
        h.port(),
        Some(TOKEN),
        "POST",
        "/api/bots/b-1/computer/action",
    )
    .await;
    if cfg!(target_os = "macos") {
        assert_eq!(
            items["bots.computer_control"],
            json!({ "state": "available" })
        );
        assert_ne!(body["error"]["code"], "capability_unavailable", "{body}");
        assert!(body["error"].get("capability").is_none(), "{body}");
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    } else {
        assert_eq!(
            items["bots.computer_control"]["reason"], body["error"]["reason"],
            "{body}"
        );
    }
    h.shutdown().await;
}

#[tokio::test]
async fn t4_gate_runs_after_authentication() {
    let h = Harness::start("t4").await;
    for (method, path) in [
        ("POST", "/api/prs/pr-1/merge"),
        ("POST", "/api/bots/tickets/issue"),
        ("POST", "/api/updates/install"),
        ("GET", "/api/bots/library"),
        ("POST", "/api/agent-config/hooks"),
        ("POST", "/api/agent-config/hooks/diff"),
        ("POST", "/api/agent-config/skills"),
        ("POST", "/api/agent-config/skills/diff"),
    ] {
        for token in [None, Some("wrong-token-0123456789abcdef0123456789")] {
            let (status, body) = request(h.port(), token, method, path).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}: {body}");
            assert!(body["error"].get("capability").is_none(), "{body}");
            assert!(body["error"].get("reason").is_none(), "{body}");
            assert_ne!(body["error"]["code"], "capability_unavailable", "{body}");
            assert_ne!(body["error"]["code"], "read_only_config", "{body}");
        }
    }
    h.shutdown().await;
}

#[tokio::test]
async fn t5_other_error_envelopes_keep_their_shape() {
    let h = Harness::start("t5").await;
    let (status, body) = request(h.port(), Some(TOKEN), "GET", "/api/no-such-route").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        body,
        json!({ "error": { "code": "not_found", "message": "Not found" } })
    );
    let (status, body) = request(h.port(), Some(TOKEN), "GET", "/api/updates").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("error") == Some(&Value::Null), "{body}");
    h.shutdown().await;
}

#[tokio::test]
async fn browser_host_ws_rejects_unauthenticated_and_authorized_requests() {
    let h = Harness::start("browser-host").await;
    for token in [None, Some("wrong-token-0123456789abcdef0123456789")] {
        let (status, body) = websocket_upgrade(h.port(), "/ws/browser-host", token).await;
        assert_eq!(status, 401, "unauthenticated WS /ws/browser-host: {body}");
        assert!(body["error"].get("capability").is_none(), "{body}");
        assert!(body["error"].get("reason").is_none(), "{body}");
        assert_ne!(body["error"]["code"], "capability_unavailable", "{body}");
    }
    let (host_status, host_body) =
        websocket_upgrade(h.port(), "/ws/browser-host", Some(TOKEN)).await;
    assert_eq!(host_status, 501, "/ws/browser-host: {host_body}");
    assert_rejected(
        StatusCode::NOT_IMPLEMENTED,
        &host_body,
        "workbench.browser",
        "not_built",
        "WS /ws/browser-host",
    );
    h.shutdown().await;
}

#[tokio::test]
async fn t6_gate_holds_when_a_legacy_upstream_is_configured() {
    let h = Harness::start_with_upstream("t6", Some("http://127.0.0.1:9".to_string())).await;
    let rows_before = db_row_total(&h.data_dir);
    for (method, path, capability, reason) in [
        (
            "POST",
            "/api/updates/install",
            "app.self_update",
            "disabled",
        ),
        ("POST", "/api/af/gc", "af.gc_run", "missing_dependency"),
    ] {
        let (status, body) = request(h.port(), Some(TOKEN), method, path).await;
        assert_rejected(
            status,
            &body,
            capability,
            reason,
            &format!("upstream {method} {path}"),
        );
    }
    assert_eq!(db_row_total(&h.data_dir), rows_before);
    h.shutdown().await;
}

#[tokio::test]
async fn t7_automations_power_gate_endpoint_reports_platform_probe_and_fake_states() {
    use af_desk_server::power_gate::{FakePowerStateProvider, PowerStateProvider};
    use std::sync::Arc;

    let h = Harness::start("t7").await;
    let items = h.snapshot_items().await;

    if cfg!(target_os = "macos") {
        assert_eq!(
            items["automations.power_gate"],
            json!({ "state": "available" })
        );

        let (live_status, live_body) =
            request(h.port(), Some(TOKEN), "GET", "/api/automations/power-gate").await;
        assert_eq!(live_status, StatusCode::OK, "{live_body}");
        assert!(live_body["settled"].is_boolean(), "{live_body}");
        assert!(live_body["fullWake"].is_boolean(), "{live_body}");
        assert!(live_body["epoch"].is_u64(), "{live_body}");
        assert!(live_body["awakeNow"].is_u64(), "{live_body}");
        assert!(live_body["wallNow"].is_u64(), "{live_body}");

        let fake = FakePowerStateProvider::new(true, true, 5);
        h.server
            .set_test_power_provider(Some(Arc::clone(&fake) as Arc<dyn PowerStateProvider>));

        let (status, body) =
            request(h.port(), Some(TOKEN), "GET", "/api/automations/power-gate").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body,
            json!({
                "settled": true,
                "fullWake": false,
                "epoch": 5,
                "awakeNow": 10_000,
                "wallNow": 1_700_000_000_000u64,
            })
        );

        fake.set_dark_wake(false);
        fake.set_settled(false);
        fake.bump_epoch();
        fake.advance_clock(500, 1_500);
        let (status, body) =
            request(h.port(), Some(TOKEN), "GET", "/api/automations/power-gate").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body,
            json!({
                "settled": false,
                "fullWake": false,
                "epoch": 6,
                "awakeNow": 10_500,
                "wallNow": 1_700_000_001_500u64,
            })
        );

        fake.set_settled(true);
        let (status, body) =
            request(h.port(), Some(TOKEN), "GET", "/api/automations/power-gate").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body,
            json!({
                "settled": true,
                "fullWake": true,
                "epoch": 6,
                "awakeNow": 10_500,
                "wallNow": 1_700_000_001_500u64,
            })
        );
    } else {
        assert_eq!(
            items["automations.power_gate"],
            json!({ "state": "unavailable", "reason": "unsupported_platform" })
        );
        let (status, body) =
            request(h.port(), Some(TOKEN), "GET", "/api/automations/power-gate").await;
        assert_rejected(
            status,
            &body,
            "automations.power_gate",
            "unsupported_platform",
            "non-macos power gate",
        );
    }

    let (status, unauth) = request(h.port(), None, "GET", "/api/automations/power-gate").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{unauth}");

    h.shutdown().await;
}

#[tokio::test]
async fn af_incident_publish_is_announced_without_intercepting_routes() {
    let h = Harness::start("incident-publish").await;
    let items = h.snapshot_items().await;
    assert_eq!(
        items["af.incident_publish"],
        json!({ "state": "unavailable", "reason": "disabled" }),
        "af.incident_publish"
    );
    let row = rows()
        .find(|row| row.capability == Capability::AfIncidentPublish)
        .expect("af.incident_publish row");
    assert!(row.routes.is_empty());
    h.shutdown().await;
}

#[tokio::test]
async fn t8_direct_api_runtime_capabilities_track_dependencies_and_vault() {
    let h = Harness::start("t8").await;
    let items = h.snapshot_items().await;
    for id in [
        "providers.anthropic_messages",
        "providers.openai_responses",
        "providers.google_generate_content",
    ] {
        assert_eq!(items[id], json!({ "state": "available" }), "{id}");
    }
    h.server.set_test_direct_api_boot_reconciled(false);
    let items = h.snapshot_items().await;
    for id in [
        "providers.anthropic_messages",
        "providers.openai_responses",
        "providers.google_generate_content",
    ] {
        assert_eq!(
            items[id],
            json!({ "state": "unavailable", "reason": "missing_dependency" }),
            "{id}"
        );
    }
    h.server.set_test_direct_api_boot_reconciled(true);
    for runtime in [
        af_desk_server::direct_api::DirectApiRuntime::AnthropicMessages,
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        af_desk_server::direct_api::DirectApiRuntime::GoogleGenerateContent,
    ] {
        h.server.set_test_direct_api_runtime_enabled(runtime, false);
    }
    let items = h.snapshot_items().await;
    for id in [
        "providers.anthropic_messages",
        "providers.openai_responses",
        "providers.google_generate_content",
    ] {
        assert_eq!(
            items[id],
            json!({ "state": "unavailable", "reason": "disabled" }),
            "{id}"
        );
    }
    for runtime in [
        af_desk_server::direct_api::DirectApiRuntime::AnthropicMessages,
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        af_desk_server::direct_api::DirectApiRuntime::GoogleGenerateContent,
    ] {
        h.server.set_test_direct_api_runtime_enabled(runtime, true);
    }
    let items = h.snapshot_items().await;
    for id in [
        "providers.anthropic_messages",
        "providers.openai_responses",
        "providers.google_generate_content",
    ] {
        assert_eq!(items[id], json!({ "state": "available" }), "{id}");
    }
    h.server.set_test_direct_api_pricing(std::sync::Arc::new(
        af_desk_server::direct_api::StaticDirectApiPricingCatalog::default(),
    ));
    let items = h.snapshot_items().await;
    for id in [
        "providers.anthropic_messages",
        "providers.openai_responses",
        "providers.google_generate_content",
    ] {
        assert_eq!(
            items[id],
            json!({ "state": "unavailable", "reason": "disabled" }),
            "{id}"
        );
    }
    let test_rates = af_desk_db::DirectApiTokenRates {
        rate_revision: 1,
        input_micro_usd_per_m: 1_000_000,
        cache_read_micro_usd_per_m: 100_000,
        cache_write_micro_usd_per_m: 1_000_000,
        cache_write_micro_usd_per_m_by_ttl: None,
        output_micro_usd_per_m: 2_000_000,
        reasoning_micro_usd_per_m: 2_000_000,
    };
    let catalog: af_desk_server::direct_api::StaticDirectApiPricingCatalog = [
        (
            af_desk_server::direct_api::DirectApiRuntime::AnthropicMessages,
            "claude-cap-test".to_string(),
            test_rates,
        ),
        (
            af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
            "gpt-5".to_string(),
            test_rates,
        ),
        (
            af_desk_server::direct_api::DirectApiRuntime::GoogleGenerateContent,
            "gemini-2.5-flash".to_string(),
            test_rates,
        ),
    ]
    .into_iter()
    .collect();
    h.server
        .set_test_direct_api_pricing(std::sync::Arc::new(catalog));
    let items = h.snapshot_items().await;
    for id in [
        "providers.anthropic_messages",
        "providers.openai_responses",
        "providers.google_generate_content",
    ] {
        assert_eq!(items[id], json!({ "state": "available" }), "{id}");
    }
    h.server.set_test_direct_api_vault_accessible(Some(false));
    let items = h.snapshot_items().await;
    for id in [
        "providers.anthropic_messages",
        "providers.openai_responses",
        "providers.google_generate_content",
    ] {
        assert_eq!(
            items[id],
            json!({ "state": "unavailable", "reason": "missing_dependency" }),
            "{id}"
        );
    }
    h.server.set_test_direct_api_vault_accessible(None);
    h.server.set_test_direct_api_schema_ready(Some(false));
    let items = h.snapshot_items().await;
    for id in [
        "providers.anthropic_messages",
        "providers.openai_responses",
        "providers.google_generate_content",
    ] {
        assert_eq!(
            items[id],
            json!({ "state": "unavailable", "reason": "missing_dependency" }),
            "{id}"
        );
    }
    h.server.set_test_direct_api_schema_ready(None);
    h.server.set_test_direct_api_runtime_enabled(
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        false,
    );
    let items = h.snapshot_items().await;
    assert_eq!(
        items["providers.openai_responses"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    assert_eq!(
        items["providers.anthropic_messages"],
        json!({ "state": "available" })
    );
    assert_eq!(
        items["providers.google_generate_content"],
        json!({ "state": "available" })
    );
    assert!(
        rows()
            .filter(
                |row| row.capability.id().starts_with("providers.anthropic_")
                    || row.capability.id().starts_with("providers.openai_")
                    || row.capability.id().starts_with("providers.google_")
            )
            .all(|row| row.routes.is_empty())
    );
    h.shutdown().await;
}

#[tokio::test]
async fn t9_skills_sync_is_snapshot_only_and_follows_the_build_feature() {
    assert_eq!(Capability::SkillsSync.id(), "skills.sync");
    let row = rows()
        .find(|row| row.capability.id() == "skills.sync")
        .expect("skills.sync row");
    assert!(row.routes.is_empty());

    let h = Harness::start("t9").await;
    let items = h.snapshot_items().await;
    assert_eq!(items["skills.sync"], build_feature_snapshot("skills.sync"));
    let af_before = af_call_lines(&h.data_dir);
    let (status, body) = request(h.port(), Some(TOKEN), "GET", "/api/skills/sync/status").await;
    if cfg!(feature = "skills-sync") {
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["enabled"], false, "{body}");
        assert_eq!(body["state"], "disabled", "{body}");
    } else {
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"]["code"], "feature_disabled", "{body}");
        assert!(
            body["error"]["message"]
                .as_str()
                .is_some_and(|m| !m.is_empty()),
            "{body}"
        );
    }
    assert!(body["error"].get("capability").is_none(), "{body}");
    assert!(body["error"].get("reason").is_none(), "{body}");
    assert_ne!(body["error"]["code"], "capability_unavailable", "{body}");
    assert_eq!(af_call_lines(&h.data_dir), af_before);
    assert!(!h.data_dir.join("skills-cache").exists());

    for token in [None, Some("wrong-token-0123456789abcdef0123456789")] {
        let (status, body) = request(h.port(), token, "GET", "/api/skills/sync/status").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert!(body["error"].get("capability").is_none(), "{body}");
        assert!(body["error"].get("reason").is_none(), "{body}");
        assert_ne!(body["error"]["code"], "capability_unavailable", "{body}");
    }
    h.shutdown().await;
}

#[tokio::test]
async fn t10_pm_work_tasks_defaults_on_and_fails_closed_on_invalid_settings() {
    let h = Harness::start("t10-pm-work-tasks").await;
    let settings_path = h.data_dir.join("settings.json");
    if settings_path.exists() {
        let initial: Value =
            serde_json::from_slice(&fs::read(&settings_path).expect("read initial settings"))
                .expect("initial settings json");
        assert!(
            initial.pointer("/sessions/pmWorkTasks").is_none(),
            "startup must not force-write sessions.pmWorkTasks: {initial}"
        );
    }

    for raw in [
        r#"{"sessions":{"pmWorkTasks":false}}"#,
        r#"{"sessions":{"pmWorkTasks":"true"}}"#,
    ] {
        fs::write(&settings_path, raw).expect("write settings");
        let items = h.snapshot_items().await;
        assert_eq!(
            items["sessions.pm_work_tasks"],
            json!({ "state": "unavailable", "reason": "disabled" }),
            "{raw}"
        );
        let (status, body) =
            request(h.port(), Some(TOKEN), "GET", "/api/sessions/s-1/work-tasks").await;
        assert_rejected(status, &body, "sessions.pm_work_tasks", "disabled", raw);
    }

    fs::write(&settings_path, r#"{invalid json"#).expect("write invalid json");
    let (status, body) =
        request(h.port(), Some(TOKEN), "GET", "/api/sessions/s-1/work-tasks").await;
    assert_rejected(
        status,
        &body,
        "sessions.pm_work_tasks",
        "disabled",
        "{invalid json",
    );

    fs::remove_file(&settings_path).expect("remove settings");
    let items = h.snapshot_items().await;
    assert_eq!(
        items["sessions.pm_work_tasks"],
        json!({ "state": "available" })
    );
    let (_, body) = request(h.port(), Some(TOKEN), "GET", "/api/sessions/s-1/work-tasks").await;
    assert_ne!(body["error"]["code"], "capability_unavailable", "{body}");
    h.shutdown().await;
}
