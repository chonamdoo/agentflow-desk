#![forbid(unsafe_code)]

#[path = "common/provider_models.rs"]
mod provider_models;

use std::collections::BTreeMap;
use std::fs;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_server::bot_chat_runner::turn_order::TurnOrderRegistry;
use af_desk_server::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, prepare_bot_chat_turn_with_registry,
    run_bot_turn_with_semaphore, shared_bot_turn_semaphore,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::providers::{
    AccountRuntimeEnv, IsolationScope, ReadOnlyMcpAttachment, ResolvedPermission,
    SupportedProvider, TurnExecutionEvidence, TurnExecutionEvidenceSink, TurnInstructions,
    TurnRequest, TurnTransport,
};
use af_desk_server::readonly_brief_mcp::{
    AF_RUNS_SCHEMA_VERSION, AfBoardReadOutcome, BoxBackendFuture, DeskProjectBriefBackend,
    INCOMPLETE_ITEMS_SCHEMA_VERSION, OpenInboxItem, PROJECT_BRIEF_SCHEMA_VERSION,
    ProjectBriefBackend, ProjectQaReadResult, ProjectReadTarget, QA_STATUS_SCHEMA_VERSION,
    READONLY_BRIEF_AUDIT_LOG_FILE, READONLY_BRIEF_SERVER_NAME, READONLY_BRIEF_TOKEN_ENV_VAR,
    READONLY_BRIEF_TOOLS, ReadOnlyBriefMcpConfig, ReadOnlyBriefMcpServer, SealedAfRunReceipt,
    SourceError, SourceStatus, TOOL_GET_AF_RUNS, TOOL_GET_BOT_DASHBOARD, TOOL_GET_PROJECT_BRIEF,
    TOOL_GET_QA_STATUS, TOOL_LIST_INCOMPLETE_ITEMS, TempMcpConfigFile, TurnReadOnlyCallBudget,
    maybe_start_readonly_brief_mcp_for_bot, maybe_start_readonly_brief_mcp_for_bot_with_budget,
    persist_readonly_brief_turn_audit, readonly_brief_tool_definitions,
};
use af_desk_server::routes_batch3::Batch3State;
use af_desk_server::server::spawn_server_with_isolated_discovery;
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use chrono::{Duration as ChronoDuration, Utc};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const ANDROID_RESULT_SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PAYLOAD_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SEALED_SHA: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const ARTIFACT_SHA: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const COMMIT_SHA: &str = "1234567890abcdef1234567890abcdef12345678";

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-ro-brief-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).expect("write executable");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
    }
}

fn write_fake_af_script(
    script_path: &Path,
    counter_path: &Path,
    exit_code: i32,
    stdout_body: &str,
) {
    let escaped_stdout = stdout_body.replace('\'', "'\\''");
    let script = format!(
        "#!/bin/sh\nset -eu\nprintf '1\\n' >> \"{}\"\nif [ \"${{1:-}}\" = \"state-root\" ]; then\n  printf '%s\\n' \"{}\"\n  exit 0\nfi\nprintf '%s' '{}'\nexit {exit_code}\n",
        counter_path.display(),
        script_path.parent().expect("parent").display(),
        escaped_stdout,
    );
    write_executable(script_path, &script);
}

fn write_tools_lock(data_dir: &Path, af_bin: &Path) {
    let lock = json!({
        "schema": 1,
        "af": {
            "path": af_bin.display().to_string(),
        }
    });
    fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::to_vec_pretty(&lock).expect("serialize tools.lock"),
    )
    .expect("write tools.lock");
}

fn read_counter(path: &Path) -> usize {
    match fs::read_to_string(path) {
        Ok(raw) => raw.lines().filter(|line| !line.trim().is_empty()).count(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
        Err(err) => panic!("failed to read counter {}: {err}", path.display()),
    }
}

struct FixtureEnv {
    root: PathBuf,
    data_dir: PathBuf,
    state_root: PathBuf,
    db: Arc<DeskDb>,
    p1_id: String,
    p2_id: String,
    archived_id: String,
    bot_id: String,
    af_counter: PathBuf,
}

impl Drop for FixtureEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl FixtureEnv {
    fn setup(label: &str, af_exit_code: i32, af_stdout: Option<&str>) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let state_root = root.join("af-state");
        let p1_repo = root.join("repo-p1");
        let p2_repo = root.join("repo-p2");
        let archived_repo = root.join("repo-archived");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&state_root).expect("mkdir state root");
        fs::create_dir_all(p1_repo.join(".git")).expect("mkdir p1 repo");
        fs::create_dir_all(p2_repo.join(".git")).expect("mkdir p2 repo");
        fs::create_dir_all(archived_repo.join(".git")).expect("mkdir archived repo");

        let db = Arc::new(
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
        );

        let p1_id = "proj-p1".to_string();
        let p2_id = "proj-p2".to_string();
        let archived_id = "proj-archived".to_string();
        let bot_id = "bot-pm-brief".to_string();
        let now = Utc::now().to_rfc3339();

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at, archived_at) \
                 VALUES (?1, 'repo', 'Project One', 'project-one', ?2, 1, ?3, ?3, NULL)",
                params![p1_id, p1_repo.display().to_string(), now],
            )?;
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at, archived_at) \
                 VALUES (?1, 'repo', 'Project Two', 'project-two', ?2, 1, ?3, ?3, NULL)",
                params![p2_id, p2_repo.display().to_string(), now],
            )?;
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at, archived_at) \
                 VALUES (?1, 'repo', 'Archived Project', 'archived-project', ?2, 1, ?3, ?3, ?3)",
                params![archived_id, archived_repo.display().to_string(), now],
            )?;

            conn.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, autonomy_level, exec_tier, policy_epoch, created_at, updated_at) \
                 VALUES (?1, 'pm-brief', 'PM Brief Bot', 'specialist', 'pm', ?2, 'active', 0, 1, 1, 1700000000000, 1700000000000)",
                params![bot_id, PAYLOAD_SHA],
            )?;
            conn.execute(
                "INSERT INTO bot_capabilities (bot_id, capability, scope_json) \
                 VALUES (?1, 'project.read', ?2)",
                params![bot_id, json!({ "projectIds": [p1_id, archived_id] }).to_string()],
            )?;
            conn.execute(
                "INSERT INTO bot_capabilities (bot_id, capability, scope_json) \
                 VALUES (?1, 'qa.read', ?2)",
                params![bot_id, json!({ "projectId": p1_id }).to_string()],
            )?;

            conn.execute(
                "INSERT INTO qa_requests (request_id, project_id, af_run, card_key, commit_sha, suite_id, suite_version, required_platforms_json, payload_sha256, state, approved_at, created_at, updated_at) \
                 VALUES ('qa-req-p1', ?1, 'run-p1-unverified', 'card:p1', ?2, 'mobile-smoke', '1.0', '[\"android\",\"ios\"]', ?3, 'approved', ?4, ?4, ?4)",
                params![p1_id, COMMIT_SHA, PAYLOAD_SHA, now],
            )?;
            conn.execute(
                "INSERT INTO qa_attempts (request_id, platform, attempt, state, verdict, built_commit_sha, required_test_ids_json, tests_json, result_sha256, created_at, updated_at) \
                 VALUES ('qa-req-p1', 'android', 1, 'reported', 'PASS', ?1, '[\"t-login\"]', '[{\"id\":\"t-login\",\"status\":\"pass\"}]', ?2, ?3, ?3)",
                params![COMMIT_SHA, ANDROID_RESULT_SHA, now],
            )?;
            conn.execute(
                "INSERT INTO qa_attempts (request_id, platform, attempt, state, verdict, created_at, updated_at) \
                 VALUES ('qa-req-p1', 'ios', 1, 'cancelled', NULL, ?1, ?1)",
                params![now],
            )?;

            conn.execute(
                "INSERT INTO qa_requests (request_id, project_id, af_run, card_key, commit_sha, suite_id, suite_version, required_platforms_json, payload_sha256, state, approved_at, created_at, updated_at) \
                 VALUES ('qa-req-p2', ?1, 'run-p2', 'card:p2', ?2, 'mobile-smoke', '1.0', '[\"android\"]', ?3, 'approved', ?4, ?4, ?4)",
                params![p2_id, COMMIT_SHA, PAYLOAD_SHA, now],
            )?;

            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, created_at, updated_at) \
                 VALUES ('inbox-p1-open', 'qa_review', 'open', 'high', 'needs_you', 'Verify iOS cancellation before merge', ?1, ?2, ?2)",
                params![p1_id, now],
            )?;
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, created_at, updated_at, resolved_at) \
                 VALUES ('inbox-p1-done', 'qa_review', 'resolved', 'normal', 'inbox', 'Already resolved item', ?1, ?2, ?2, ?2)",
                params![p1_id, now],
            )?;
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, created_at, updated_at) \
                 VALUES ('inbox-p2-open', 'qa_review', 'open', 'high', 'needs_you', 'Secret P2 item', ?1, ?2, ?2)",
                params![p2_id, now],
            )?;
            Ok(())
        })
        .expect("seed fixture");

        let default_board = json!({
            "schema": "af-board/1",
            "runs": [
                {
                    "run": "run-p1-unverified",
                    "desired": "done",
                    "card_state": "READY_TO_MERGE",
                    "origin": "card:p1",
                    "waiting_on": "none",
                }
            ],
            "requests": []
        })
        .to_string();
        let af_bin = root.join("fake-af");
        let af_counter = root.join("af-count.log");
        write_fake_af_script(
            &af_bin,
            &af_counter,
            af_exit_code,
            af_stdout.unwrap_or(&default_board),
        );
        write_tools_lock(&data_dir, &af_bin);

        Self {
            root,
            data_dir,
            state_root,
            db,
            p1_id,
            p2_id,
            archived_id,
            bot_id,
            af_counter,
        }
    }

    fn backend(&self) -> Arc<DeskProjectBriefBackend> {
        Arc::new(
            DeskProjectBriefBackend::new(Arc::clone(&self.db), self.data_dir.clone())
                .with_af_state_root(self.state_root.clone()),
        )
    }

    fn row_count(&self, table: &str) -> i64 {
        let sql = format!("SELECT COUNT(*) FROM {table}");
        self.db
            .with_conn(|conn| conn.query_row(&sql, [], |r| r.get(0)).map_err(Into::into))
            .expect("row count")
    }
}

async fn send_mcp_http(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, String)],
    body: Vec<u8>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder().method(method).uri(path);
    for (k, v) in headers {
        builder = builder.header(*k, v.as_str());
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(body)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn rpc_call(server: &ReadOnlyBriefMcpServer, id: u64, method: &str, params: Value) -> Value {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let headers = [
        ("host", format!("127.0.0.1:{}", server.port())),
        ("authorization", format!("Bearer {}", server.token())),
        ("content-type", "application/json".to_string()),
        ("mcp-protocol-version", "2025-11-25".to_string()),
    ];
    let (status, body) = send_mcp_http(
        server.port(),
        "POST",
        "/mcp",
        &headers,
        serde_json::to_vec(&payload).expect("encode rpc"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "unexpected HTTP status: {body}");
    body
}

struct CountingBackend {
    inner: Arc<dyn ProjectBriefBackend>,
    qa_calls: AtomicUsize,
    inbox_calls: AtomicUsize,
    af_calls: AtomicUsize,
}

impl CountingBackend {
    fn wrap(inner: Arc<dyn ProjectBriefBackend>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            qa_calls: AtomicUsize::new(0),
            inbox_calls: AtomicUsize::new(0),
            af_calls: AtomicUsize::new(0),
        })
    }
}

fn validate_json_schema(schema: &Value, instance: &Value, path: &str) -> Result<(), String> {
    let Some(schema_obj) = schema.as_object() else {
        return Err(format!("{path}: schema must be an object"));
    };

    if let Some(expected_const) = schema_obj.get("const")
        && instance != expected_const
    {
        return Err(format!(
            "{path}: expected const {expected_const}, got {instance}"
        ));
    }

    if let Some(enum_vals) = schema_obj.get("enum").and_then(Value::as_array)
        && !enum_vals.iter().any(|candidate| candidate == instance)
    {
        return Err(format!(
            "{path}: value {instance} not in enum {enum_vals:?}"
        ));
    }

    if let Some(type_decl) = schema_obj.get("type") {
        let allowed_types: Vec<&str> = match type_decl {
            Value::String(s) => vec![s.as_str()],
            Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        let matches_type = allowed_types.iter().any(|ty| match *ty {
            "object" => instance.is_object(),
            "array" => instance.is_array(),
            "string" => instance.is_string(),
            "boolean" => instance.is_boolean(),
            "null" => instance.is_null(),
            "integer" => instance.is_i64() || instance.is_u64(),
            "number" => instance.is_number(),
            _ => false,
        });
        if !matches_type {
            return Err(format!(
                "{path}: expected type {allowed_types:?}, got {instance}"
            ));
        }
    }

    if let Some(s) = instance.as_str() {
        if let Some(min_len) = schema_obj.get("minLength").and_then(Value::as_u64)
            && (s.len() as u64) < min_len
        {
            return Err(format!("{path}: string shorter than minLength {min_len}"));
        }
        if let Some(max_len) = schema_obj.get("maxLength").and_then(Value::as_u64)
            && (s.len() as u64) > max_len
        {
            return Err(format!("{path}: string longer than maxLength {max_len}"));
        }
    }

    if let Some(n) = instance.as_i64() {
        if let Some(min_val) = schema_obj.get("minimum").and_then(Value::as_i64)
            && n < min_val
        {
            return Err(format!("{path}: integer {n} < minimum {min_val}"));
        }
        if let Some(max_val) = schema_obj.get("maximum").and_then(Value::as_i64)
            && n > max_val
        {
            return Err(format!("{path}: integer {n} > maximum {max_val}"));
        }
    }

    if let Some(arr) = instance.as_array()
        && let Some(item_schema) = schema_obj.get("items")
    {
        for (idx, item) in arr.iter().enumerate() {
            validate_json_schema(item_schema, item, &format!("{path}[{idx}]"))?;
        }
    }

    if let Some(obj) = instance.as_object() {
        if let Some(required) = schema_obj.get("required").and_then(Value::as_array) {
            for req in required.iter().filter_map(Value::as_str) {
                if !obj.contains_key(req) {
                    return Err(format!("{path}: missing required key '{req}'"));
                }
            }
        }
        let props = schema_obj.get("properties").and_then(Value::as_object);
        let disallow_additional = schema_obj
            .get("additionalProperties")
            .and_then(Value::as_bool)
            == Some(false);
        for (key, val) in obj {
            if let Some(prop_schema) = props.and_then(|p| p.get(key)) {
                validate_json_schema(prop_schema, val, &format!("{path}.{key}"))?;
            } else if disallow_additional {
                return Err(format!("{path}: unexpected additional property '{key}'"));
            }
        }
    }

    Ok(())
}

fn parse_error_payload(result: &Value) -> Value {
    assert_eq!(
        result["isError"],
        json!(true),
        "expected isError=true: {result}"
    );
    assert!(
        result.get("structuredContent").is_none(),
        "error responses must omit structuredContent to satisfy outputSchema: {result}"
    );
    let text = result["content"][0]["text"]
        .as_str()
        .expect("error content text");
    serde_json::from_str(text).expect("error text must be JSON")
}

fn count_readonly_mcp_temp_files(tmp_dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(tmp_dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            s.starts_with("afdesk-ro-mcp-") && s.ends_with(".json")
        })
        .count()
}

impl ProjectBriefBackend for CountingBackend {
    fn check_project_readable<'a>(
        &'a self,
        bot_id: &'a str,
        project_id: &'a str,
    ) -> BoxBackendFuture<'a, Result<Option<ProjectReadTarget>, SourceError>> {
        self.inner.check_project_readable(bot_id, project_id)
    }

    fn read_latest_qa<'a>(
        &'a self,
        bot_id: &'a str,
        project_id: &'a str,
    ) -> BoxBackendFuture<'a, Result<ProjectQaReadResult, SourceError>> {
        self.qa_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.read_latest_qa(bot_id, project_id)
    }

    fn list_open_inbox_items<'a>(
        &'a self,
        bot_id: &'a str,
        project_id: &'a str,
        limit: usize,
    ) -> BoxBackendFuture<'a, Result<Option<Vec<OpenInboxItem>>, SourceError>> {
        self.inbox_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.list_open_inbox_items(bot_id, project_id, limit)
    }

    fn list_sealed_af_run_receipts<'a>(
        &'a self,
        project_id: &'a str,
        af_run_ids: &'a [String],
    ) -> BoxBackendFuture<'a, Result<BTreeMap<String, SealedAfRunReceipt>, SourceError>> {
        self.inner
            .list_sealed_af_run_receipts(project_id, af_run_ids)
    }

    fn read_af_board<'a>(
        &'a self,
        project: &'a ProjectReadTarget,
    ) -> BoxBackendFuture<'a, AfBoardReadOutcome> {
        self.af_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.read_af_board(project)
    }
}

#[tokio::test]
async fn fixed_fixture_brief_and_individual_tools_match_schema_and_semantics() {
    let fixture = FixtureEnv::setup("fixed-fixture", 0, None);
    let server = ReadOnlyBriefMcpServer::start(fixture.bot_id.clone(), fixture.backend())
        .await
        .expect("start server");
    server.open();

    let init = rpc_call(
        &server,
        1,
        "initialize",
        json!({ "protocolVersion": "2025-11-25" }),
    )
    .await;
    assert_eq!(
        init["result"]["serverInfo"]["name"],
        READONLY_BRIEF_SERVER_NAME
    );

    let listed = rpc_call(&server, 2, "tools/list", json!({})).await;
    let tools = listed["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 5);
    let mut output_schemas: BTreeMap<String, Value> = BTreeMap::new();
    for tool_name in READONLY_BRIEF_TOOLS {
        let def = tools
            .iter()
            .find(|t| t["name"].as_str() == Some(tool_name))
            .unwrap_or_else(|| panic!("missing tool {tool_name}"));
        assert_eq!(def["inputSchema"]["additionalProperties"], json!(false));
        assert_eq!(
            def["annotations"],
            json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false,
            }),
            "{tool_name} must expose standard read-only MCP annotations"
        );
        let out_schema = def
            .get("outputSchema")
            .filter(|v| v.is_object())
            .unwrap_or_else(|| panic!("{tool_name} must expose outputSchema"));
        output_schemas.insert(tool_name.to_string(), out_schema.clone());
    }

    let brief_resp = rpc_call(
        &server,
        3,
        "tools/call",
        json!({
            "name": TOOL_GET_PROJECT_BRIEF,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    let brief_result = &brief_resp["result"];
    assert_eq!(brief_result["isError"], json!(false));
    let brief_structured = &brief_result["structuredContent"];
    validate_json_schema(
        &output_schemas[TOOL_GET_PROJECT_BRIEF],
        brief_structured,
        "brief",
    )
    .expect("get_project_brief outputSchema conformance");
    let brief_text_parsed: Value = serde_json::from_str(
        brief_result["content"][0]["text"]
            .as_str()
            .expect("text content"),
    )
    .expect("json text");
    assert_eq!(brief_structured, &brief_text_parsed);
    assert_eq!(brief_structured["schema"], PROJECT_BRIEF_SCHEMA_VERSION);
    assert_eq!(brief_structured["projectId"], fixture.p1_id);
    assert_eq!(brief_structured["sources"]["qa"]["status"], "ok");
    assert_eq!(brief_structured["sources"]["work"]["status"], "ok");
    assert_eq!(brief_structured["sources"]["afCore"]["status"], "ok");

    let platforms = brief_structured["sources"]["qa"]["data"]["latest"]["platforms"]
        .as_array()
        .expect("qa platforms");
    let android = platforms
        .iter()
        .find(|p| p["platform"] == "android")
        .expect("android");
    assert_eq!(android["state"], "reported");
    assert_eq!(android["verdict"], "PASS");
    assert_eq!(android["evidence"]["resultSha256"], ANDROID_RESULT_SHA);
    let ios = platforms
        .iter()
        .find(|p| p["platform"] == "ios")
        .expect("ios");
    assert_eq!(ios["state"], "cancelled");
    assert_eq!(ios["verdict"], Value::Null);
    assert_eq!(
        brief_structured["sources"]["qa"]["data"]["latest"]["isAfRunDone"],
        json!(false)
    );
    assert_eq!(
        brief_structured["derived"]["qaAllRequiredPass"],
        json!(false)
    );
    assert_eq!(brief_structured["derived"]["incompleteCount"], json!(1));
    assert_eq!(brief_structured["derived"]["verifiedDoneRuns"], json!(0));
    assert_eq!(brief_structured["derived"]["unverifiedRuns"], json!(1));
    assert_eq!(brief_structured["derived"]["inProgressRuns"], json!(0));

    let af_runs = brief_structured["sources"]["afCore"]["data"]["runs"]
        .as_array()
        .expect("af runs");
    assert_eq!(af_runs.len(), 1);
    assert_eq!(af_runs[0]["cardState"], "READY_TO_MERGE");
    assert_eq!(af_runs[0]["verified"], json!(false));
    assert_eq!(af_runs[0]["evidence"], "board_only_unverified");

    let qa_resp = rpc_call(
        &server,
        4,
        "tools/call",
        json!({
            "name": TOOL_GET_QA_STATUS,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    assert_eq!(qa_resp["result"]["isError"], json!(false));
    validate_json_schema(
        &output_schemas[TOOL_GET_QA_STATUS],
        &qa_resp["result"]["structuredContent"],
        "qa_status",
    )
    .expect("get_qa_status outputSchema conformance");
    assert_eq!(
        qa_resp["result"]["structuredContent"]["schema"],
        QA_STATUS_SCHEMA_VERSION
    );
    assert_eq!(
        qa_resp["result"]["structuredContent"]["qaAllRequiredPass"],
        json!(false)
    );
    let qa_text: Value = serde_json::from_str(
        qa_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("qa text"),
    )
    .expect("parse qa text");
    assert_eq!(qa_resp["result"]["structuredContent"], qa_text);

    let work_resp = rpc_call(
        &server,
        5,
        "tools/call",
        json!({
            "name": TOOL_LIST_INCOMPLETE_ITEMS,
            "arguments": { "projectId": fixture.p1_id, "limit": 5 }
        }),
    )
    .await;
    assert_eq!(work_resp["result"]["isError"], json!(false));
    validate_json_schema(
        &output_schemas[TOOL_LIST_INCOMPLETE_ITEMS],
        &work_resp["result"]["structuredContent"],
        "incomplete_items",
    )
    .expect("list_incomplete_items outputSchema conformance");
    assert_eq!(
        work_resp["result"]["structuredContent"]["schema"],
        INCOMPLETE_ITEMS_SCHEMA_VERSION
    );
    assert_eq!(
        work_resp["result"]["structuredContent"]["incompleteCount"],
        json!(1)
    );
    let work_text: Value = serde_json::from_str(
        work_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("work text"),
    )
    .expect("parse work text");
    assert_eq!(work_resp["result"]["structuredContent"], work_text);

    let runs_resp = rpc_call(
        &server,
        6,
        "tools/call",
        json!({
            "name": TOOL_GET_AF_RUNS,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    assert_eq!(runs_resp["result"]["isError"], json!(false));
    validate_json_schema(
        &output_schemas[TOOL_GET_AF_RUNS],
        &runs_resp["result"]["structuredContent"],
        "af_runs",
    )
    .expect("get_af_runs outputSchema conformance");
    assert_eq!(
        runs_resp["result"]["structuredContent"]["schema"],
        AF_RUNS_SCHEMA_VERSION
    );
    assert_eq!(
        runs_resp["result"]["structuredContent"]["verifiedDoneRuns"],
        json!(0)
    );
    assert_eq!(
        runs_resp["result"]["structuredContent"]["unverifiedRuns"],
        json!(1)
    );
    assert_eq!(
        runs_resp["result"]["structuredContent"]["inProgressRuns"],
        json!(0)
    );
    let runs_text: Value = serde_json::from_str(
        runs_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("runs text"),
    )
    .expect("parse runs text");
    assert_eq!(runs_resp["result"]["structuredContent"], runs_text);

    let audit = server.audit_snapshot();
    assert_eq!(audit.len(), 4);
    assert_eq!(audit[0].tool_name, TOOL_GET_PROJECT_BRIEF);
    assert_eq!(audit[0].outcome, "ok");
    assert_eq!(audit[0].source_statuses.get("qa"), Some(&SourceStatus::Ok));
    assert_eq!(
        audit[0].source_statuses.get("work"),
        Some(&SourceStatus::Ok)
    );
    assert_eq!(
        audit[0].source_statuses.get("afCore"),
        Some(&SourceStatus::Ok)
    );

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, state, taint, authority_ceiling, policy_epoch, token_budget, created_at, updated_at) \
                 VALUES ('bot-run-1', ?1, 'custom', 'chain-1', 'owner', 'DONE', 0, 1, 1, 100000, 1700000000000, 1700000000000)",
                params![fixture.bot_id],
            )?;
            conn.execute(
                "INSERT INTO bot_deliverables (deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, vault_ref, receipt_state, required, signoff_required, external_effect_ref, sealed_sha256, sealed_at) \
                 VALUES ('deliv-af-1', 'bot-run-1', ?1, NULL, 'desk', 'af_run', ?2, 128, 'vault:af-1', 'SEALED', 1, 0, 'run-p1-unverified', ?3, 1700000500000)",
                params![fixture.bot_id, ARTIFACT_SHA, SEALED_SHA],
            )?;
            Ok(())
        })
        .expect("insert sealed deliverable");

    let sealed_runs_resp = rpc_call(
        &server,
        7,
        "tools/call",
        json!({
            "name": TOOL_GET_AF_RUNS,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    assert_eq!(
        sealed_runs_resp["result"]["structuredContent"]["verifiedDoneRuns"],
        json!(1)
    );
    assert_eq!(
        sealed_runs_resp["result"]["structuredContent"]["unverifiedRuns"],
        json!(0)
    );
    assert_eq!(
        sealed_runs_resp["result"]["structuredContent"]["afCore"]["data"]["runs"][0]["evidence"],
        "sealed_receipt"
    );
}

#[tokio::test]
async fn stale_sources_never_report_pass_or_verified_done() {
    let fixture = FixtureEnv::setup("stale", 0, None);
    let old_ts = (Utc::now() - ChronoDuration::hours(48)).to_rfc3339();
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE qa_requests SET updated_at = ?1 WHERE request_id = 'qa-req-p1'",
                params![old_ts],
            )?;
            conn.execute(
                "UPDATE qa_attempts SET state = 'reported', verdict = 'PASS', built_commit_sha = ?1, \
                 required_test_ids_json = '[\"t-ios\"]', tests_json = '[{\"id\":\"t-ios\",\"status\":\"pass\"}]', \
                 result_sha256 = ?2 WHERE request_id = 'qa-req-p1' AND platform = 'ios'",
                params![COMMIT_SHA, ANDROID_RESULT_SHA],
            )?;
            conn.execute(
                "UPDATE inbox_items SET updated_at = ?1 WHERE id = 'inbox-p1-open'",
                params![old_ts],
            )?;
            Ok(())
        })
        .expect("backdate timestamps");

    let server = ReadOnlyBriefMcpServer::start_with_config(
        fixture.bot_id.clone(),
        fixture.backend(),
        ReadOnlyBriefMcpConfig {
            stale_after_secs: 3600,
            max_calls_per_turn: 6,
        },
    )
    .await
    .expect("start server");
    server.open();

    let resp = rpc_call(
        &server,
        1,
        "tools/call",
        json!({
            "name": TOOL_GET_PROJECT_BRIEF,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    let body = &resp["result"]["structuredContent"];
    assert_eq!(body["sources"]["qa"]["status"], "stale");
    assert_eq!(body["sources"]["work"]["status"], "stale");
    assert_eq!(body["derived"]["qaAllRequiredPass"], json!(false));
}

#[tokio::test]
async fn cross_project_rejection_and_qa_read_partial_degradation() {
    let fixture = FixtureEnv::setup("cross-project", 0, None);
    let counted = CountingBackend::wrap(fixture.backend());
    let server = ReadOnlyBriefMcpServer::start(fixture.bot_id.clone(), Arc::clone(&counted) as _)
        .await
        .expect("start server");
    server.open();

    for (idx, pid) in [&fixture.p2_id, &fixture.archived_id].iter().enumerate() {
        let resp = rpc_call(
            &server,
            (idx + 1) as u64,
            "tools/call",
            json!({
                "name": TOOL_GET_PROJECT_BRIEF,
                "arguments": { "projectId": pid }
            }),
        )
        .await;
        let err_payload = parse_error_payload(&resp["result"]);
        assert_eq!(err_payload["code"], "project_not_readable");
    }

    let spoofed_bot = rpc_call(
        &server,
        3,
        "tools/call",
        json!({
            "name": TOOL_GET_PROJECT_BRIEF,
            "arguments": { "projectId": fixture.p1_id, "botId": "other-bot" }
        }),
    )
    .await;
    let spoofed_err = parse_error_payload(&spoofed_bot["result"]);
    assert_eq!(spoofed_err["code"], "invalid_arguments");

    assert_eq!(counted.qa_calls.load(Ordering::SeqCst), 0);
    assert_eq!(counted.inbox_calls.load(Ordering::SeqCst), 0);
    assert_eq!(counted.af_calls.load(Ordering::SeqCst), 0);
    assert_eq!(read_counter(&fixture.af_counter), 0);

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "DELETE FROM bot_capabilities WHERE bot_id = ?1 AND capability = 'qa.read'",
                params![fixture.bot_id],
            )?;
            Ok(())
        })
        .expect("drop qa.read");

    let partial = rpc_call(
        &server,
        4,
        "tools/call",
        json!({
            "name": TOOL_GET_PROJECT_BRIEF,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    assert_eq!(partial["result"]["isError"], json!(false));
    let sc = &partial["result"]["structuredContent"];
    assert_eq!(sc["sources"]["qa"]["status"], "error");
    assert_eq!(sc["sources"]["qa"]["error"]["code"], "qa_read_forbidden");
    assert_eq!(
        sc["sources"]["qa"]["data"]["stats"]["attemptsQueries"],
        json!(0)
    );
    assert_eq!(sc["sources"]["work"]["status"], "ok");
    assert_eq!(sc["sources"]["afCore"]["status"], "ok");
    assert_eq!(sc["derived"]["qaAllRequiredPass"], json!(false));
    assert_eq!(sc["derived"]["incompleteCount"], json!(1));
}

#[tokio::test]
async fn partial_failure_preserves_healthy_sources_and_marks_only_af_core() {
    let err_fixture = FixtureEnv::setup("af-exit-1", 1, Some(""));
    let err_server =
        ReadOnlyBriefMcpServer::start(err_fixture.bot_id.clone(), err_fixture.backend())
            .await
            .expect("start server");
    err_server.open();

    let err_resp = rpc_call(
        &err_server,
        1,
        "tools/call",
        json!({
            "name": TOOL_GET_PROJECT_BRIEF,
            "arguments": { "projectId": err_fixture.p1_id }
        }),
    )
    .await;
    assert_eq!(err_resp["result"]["isError"], json!(false));
    let err_sc = &err_resp["result"]["structuredContent"];
    assert_eq!(err_sc["sources"]["afCore"]["status"], "error");
    assert_eq!(
        err_sc["sources"]["afCore"]["error"]["code"],
        "af_exit_nonzero"
    );
    assert_eq!(err_sc["sources"]["qa"]["status"], "ok");
    assert_eq!(err_sc["sources"]["work"]["status"], "ok");
    assert_eq!(err_sc["derived"]["incompleteCount"], json!(1));

    let bad_json_fixture = FixtureEnv::setup("af-bad-json", 0, Some("not-valid-json{{{"));
    let bad_json_server =
        ReadOnlyBriefMcpServer::start(bad_json_fixture.bot_id.clone(), bad_json_fixture.backend())
            .await
            .expect("start server");
    bad_json_server.open();

    let bad_resp = rpc_call(
        &bad_json_server,
        2,
        "tools/call",
        json!({
            "name": TOOL_GET_PROJECT_BRIEF,
            "arguments": { "projectId": bad_json_fixture.p1_id }
        }),
    )
    .await;
    let bad_sc = &bad_resp["result"]["structuredContent"];
    assert_eq!(bad_sc["sources"]["afCore"]["status"], "unknown");
    assert_eq!(bad_sc["sources"]["qa"]["status"], "ok");
    assert_eq!(bad_sc["sources"]["work"]["status"], "ok");
}

#[tokio::test]
async fn zero_side_effects_on_db_tables_and_af_calls_log_and_redaction() {
    let fixture = FixtureEnv::setup("zero-side-effects", 0, None);
    let fake_secret = "ghp_1234567890abcdef1234567890abcdef1234";
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE inbox_items SET title = ?1 WHERE id = 'inbox-p1-open'",
                params![format!("Check token leak {fake_secret} before merge")],
            )?;
            Ok(())
        })
        .expect("inject secret into inbox title");

    let approvals_before = fixture.row_count("bot_approvals");
    let qa_attempts_before = fixture.row_count("qa_attempts");
    let inbox_before = fixture.row_count("inbox_items");

    let server = ReadOnlyBriefMcpServer::start(fixture.bot_id.clone(), fixture.backend())
        .await
        .expect("start server");
    server.open();

    for (idx, tool) in READONLY_BRIEF_TOOLS.iter().enumerate() {
        let arguments = if *tool == TOOL_GET_BOT_DASHBOARD {
            json!({})
        } else {
            json!({ "projectId": fixture.p1_id })
        };
        let resp = rpc_call(
            &server,
            (idx + 1) as u64,
            "tools/call",
            json!({
                "name": tool,
                "arguments": arguments
            }),
        )
        .await;
        assert_eq!(resp["result"]["isError"], json!(false));
        let serialized = resp.to_string();
        assert!(
            !serialized.contains(fake_secret),
            "MCP output must redact secrets: {serialized}"
        );
    }

    assert_eq!(fixture.row_count("bot_approvals"), approvals_before);
    assert_eq!(fixture.row_count("qa_attempts"), qa_attempts_before);
    assert_eq!(fixture.row_count("inbox_items"), inbox_before);

    let af_calls_raw =
        fs::read_to_string(fixture.data_dir.join("af-calls.jsonl")).expect("read af-calls.jsonl");
    let lines: Vec<Value> = af_calls_raw
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("parse af-calls line"))
        .collect();
    assert!(!lines.is_empty());
    let write_verbs = [
        "start",
        "abort",
        "merge",
        "publish",
        "pause",
        "resume",
        "hold",
        "approve",
        "decide",
        "reconcile",
    ];
    for entry in &lines {
        assert_eq!(entry["kind"], "read");
        let argv = entry["argv"].as_array().expect("argv array");
        let verb = argv.first().and_then(Value::as_str).unwrap_or_default();
        assert_eq!(verb, "status");
        assert!(!write_verbs.contains(&verb));
    }
}

#[tokio::test]
async fn brief_rejects_direct_and_nested_mutations_before_any_source_read() {
    let fixture = FixtureEnv::setup("brief-composition", 0, None);
    let backend = CountingBackend::wrap(fixture.backend());
    let server = ReadOnlyBriefMcpServer::start(fixture.bot_id.clone(), backend.clone())
        .await
        .expect("start server");
    server.open();

    let listed = rpc_call(&server, 9, "tools/list", json!({})).await;
    let tools = listed["result"]["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), 5);
    for name in READONLY_BRIEF_TOOLS {
        let descriptor = tools
            .iter()
            .find(|tool| tool["name"] == name)
            .expect("read-only tool");
        assert_eq!(descriptor["annotations"]["readOnlyHint"], true);
        assert_eq!(descriptor["annotations"]["destructiveHint"], false);
        assert_eq!(descriptor["inputSchema"]["additionalProperties"], false);
    }
    let write = json!({"name":"approve","arguments":{"projectId":fixture.p1_id}});
    let read = json!({"name":TOOL_GET_PROJECT_BRIEF,"arguments":{"projectId":fixture.p1_id}});
    for (id, request) in [
        write.clone(),
        json!({"name":"execute_code","arguments":{"calls":[read,write]}}),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = rpc_call(&server, id as u64, "tools/call", request).await;
        assert_eq!(reply["error"]["code"], -32602);
    }

    for (index, name) in READONLY_BRIEF_TOOLS.into_iter().enumerate() {
        let request =
            json!({"name":name,"arguments":{"projectId":fixture.p1_id,"calls":[read,write]}});
        let reply = rpc_call(&server, 10 + index as u64, "tools/call", request).await;
        assert_eq!(
            parse_error_payload(&reply["result"])["code"],
            "invalid_arguments"
        );
    }
    assert_eq!(backend.qa_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.inbox_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.af_calls.load(Ordering::SeqCst), 0);
    assert_eq!(read_counter(&fixture.af_counter), 0);
    assert!(!fixture.data_dir.join("af-calls.jsonl").exists());

    let reply = rpc_call(&server, 20, "tools/call", read.clone()).await;
    let sources = &reply["result"]["structuredContent"]["sources"];
    for name in ["qa", "work", "afCore"] {
        assert_eq!(sources[name]["status"], "ok");
    }
    assert_eq!(
        reply["result"]["structuredContent"]["projectId"],
        fixture.p1_id
    );
    assert_eq!(
        reply["result"]["structuredContent"]["derived"]["incompleteCount"],
        1
    );
    assert_eq!(
        sources["afCore"]["data"]["runs"][0]["cardState"],
        "READY_TO_MERGE"
    );
    assert_eq!(sources["afCore"]["data"]["runs"][0]["verified"], false);
    assert!(
        sources["qa"]["data"]["latest"]["platforms"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["platform"] == "android"
                && p["evidence"]["resultSha256"] == ANDROID_RESULT_SHA)
    );
    let calls = read_counter(&fixture.af_counter);
    assert!(calls > 0);
    server.close();
    let closed = rpc_call(&server, 22, "tools/list", json!({})).await;
    assert_eq!(closed["result"]["tools"], json!([]));
    let denied = rpc_call(&server, 21, "tools/call", read).await;
    assert_eq!(parse_error_payload(&denied["result"])["code"], "turn_ended");
    assert_eq!(read_counter(&fixture.af_counter), calls);
    assert_eq!(backend.qa_calls.load(Ordering::SeqCst), 1);
    assert_eq!(backend.inbox_calls.load(Ordering::SeqCst), 1);
    assert_eq!(backend.af_calls.load(Ordering::SeqCst), 1);
}

fn running(pid: u32) -> bool {
    let output = std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid="])
        .output()
        .expect("inspect test process");
    assert!(output.stderr.is_empty(), "ps failed: {:?}", output.stderr);
    match output.status.code() {
        Some(0) => {
            assert_eq!(
                String::from_utf8_lossy(&output.stdout).trim(),
                pid.to_string()
            );
            true
        }
        Some(1) if output.stdout.is_empty() => false,
        other => panic!("unexpected ps status {other:?}"),
    }
}

async fn slow_status(cancel: bool) {
    let fixture = FixtureEnv::setup("brief-slow", 0, None);
    let af_bin = fixture.root.join("fake-af");
    let started = fixture.root.join("status-started");
    write_executable(
        &af_bin,
        &format!(
            "#!/bin/sh\nset -eu\nprintf '%s %s\\n' \"$$\" \"$1\" >> '{}'\n[ \"$1\" = status ] || exit 9\nexec sleep 20\n",
            started.display()
        ),
    );
    write_tools_lock(&fixture.data_dir, &af_bin);
    let backend = DeskProjectBriefBackend::new(Arc::clone(&fixture.db), fixture.data_dir.clone())
        .with_af_state_root(fixture.state_root.clone())
        .with_af_timeout(Duration::from_secs(if cancel { 15 } else { 1 }));
    let server = ReadOnlyBriefMcpServer::start(fixture.bot_id.clone(), Arc::new(backend))
        .await
        .expect("start server");
    server.open();
    let read = json!({"name":TOOL_GET_PROJECT_BRIEF,"arguments":{"projectId":fixture.p1_id}});
    let observe = async {
        let line = loop {
            if let Ok(line) = fs::read_to_string(&started)
                && line.ends_with('\n')
            {
                break line;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let pid = line
            .strip_suffix(" status\n")
            .expect("only status")
            .parse::<u32>()
            .expect("pid");
        assert!(running(pid));
        if cancel {
            server.turn_gate().close();
            let audit = server.pass_audit_snapshot();
            assert_eq!(audit.len(), 1);
            assert_eq!(audit[0].outcome, "turn_ended");
        }
        pid
    };
    let (reply, pid) = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(rpc_call(&server, 1, "tools/call", read.clone()), observe)
    })
    .await
    .expect("must end before either the 15s cancellation control or the 20s process");
    if cancel {
        assert_eq!(parse_error_payload(&reply["result"])["code"], "turn_ended");
        assert!(reply["result"].get("structuredContent").is_none());
        assert_eq!(server.pass_audit_snapshot().len(), 1);
    } else {
        let sources = &reply["result"]["structuredContent"]["sources"];
        assert_eq!(sources["afCore"]["status"], "error");
        assert_eq!(sources["afCore"]["error"]["code"], "af_timeout");
        assert_eq!(sources["qa"]["status"], "ok");
        assert_eq!(sources["work"]["status"], "ok");
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while running(pid) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("af child must be reaped");
    server.close();
    let denied = rpc_call(&server, 2, "tools/call", read).await;
    assert_eq!(parse_error_payload(&denied["result"])["code"], "turn_ended");
    assert_eq!(read_counter(&started), 1);
}

#[tokio::test]
async fn slow_af_status_times_out_and_reaps_without_retry() {
    slow_status(false).await;
}

#[tokio::test]
async fn closing_turn_cancels_an_inflight_brief_and_reaps_the_status_child() {
    slow_status(true).await;
}

#[tokio::test]
async fn auth_hardening_turn_lifecycle_and_six_call_cap() {
    let fixture = FixtureEnv::setup("hardening", 0, None);
    let server = ReadOnlyBriefMcpServer::start(fixture.bot_id.clone(), fixture.backend())
        .await
        .expect("start server");

    let valid_host = format!("127.0.0.1:{}", server.port());
    let valid_auth = format!("Bearer {}", server.token());
    let ping_body = serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "ping",
    }))
    .expect("encode ping");

    let (status_404, _) = send_mcp_http(
        server.port(),
        "POST",
        "/wrong",
        &[
            ("host", valid_host.clone()),
            ("authorization", valid_auth.clone()),
        ],
        ping_body.clone(),
    )
    .await;
    assert_eq!(status_404, StatusCode::NOT_FOUND);

    let (status_bad_host, _) = send_mcp_http(
        server.port(),
        "POST",
        "/mcp",
        &[
            ("host", "evil.example:80".to_string()),
            ("authorization", valid_auth.clone()),
        ],
        ping_body.clone(),
    )
    .await;
    assert_eq!(status_bad_host, StatusCode::FORBIDDEN);

    let (status_origin, _) = send_mcp_http(
        server.port(),
        "POST",
        "/mcp",
        &[
            ("host", valid_host.clone()),
            ("origin", "https://evil.example".to_string()),
            ("authorization", valid_auth.clone()),
        ],
        ping_body.clone(),
    )
    .await;
    assert_eq!(status_origin, StatusCode::FORBIDDEN);

    let (status_401, _) = send_mcp_http(
        server.port(),
        "POST",
        "/mcp",
        &[
            ("host", valid_host.clone()),
            ("authorization", "Bearer wrong-token".to_string()),
        ],
        ping_body.clone(),
    )
    .await;
    assert_eq!(status_401, StatusCode::UNAUTHORIZED);

    let (status_405, _) = send_mcp_http(
        server.port(),
        "GET",
        "/mcp",
        &[
            ("host", valid_host.clone()),
            ("authorization", valid_auth.clone()),
        ],
        Vec::new(),
    )
    .await;
    assert_eq!(status_405, StatusCode::METHOD_NOT_ALLOWED);

    let (status_bad_ver, _) = send_mcp_http(
        server.port(),
        "POST",
        "/mcp",
        &[
            ("host", valid_host.clone()),
            ("authorization", valid_auth.clone()),
            ("mcp-protocol-version", "1999-01-01".to_string()),
        ],
        ping_body.clone(),
    )
    .await;
    assert_eq!(status_bad_ver, StatusCode::BAD_REQUEST);

    let (status_bad_json, _) = send_mcp_http(
        server.port(),
        "POST",
        "/mcp",
        &[
            ("host", valid_host.clone()),
            ("authorization", valid_auth.clone()),
        ],
        b"{not-json".to_vec(),
    )
    .await;
    assert_eq!(status_bad_json, StatusCode::BAD_REQUEST);

    let oversized = vec![b'a'; 70 * 1024];
    let (status_413, _) = send_mcp_http(
        server.port(),
        "POST",
        "/mcp",
        &[
            ("host", valid_host.clone()),
            ("authorization", valid_auth.clone()),
        ],
        oversized,
    )
    .await;
    assert_eq!(status_413, StatusCode::PAYLOAD_TOO_LARGE);

    let mut slow_stream = TcpStream::connect((Ipv4Addr::LOCALHOST, server.port()))
        .await
        .expect("connect slow");
    let incomplete_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: {valid_host}\r\nAuthorization: {valid_auth}\r\nContent-Length: 32\r\n\r\n{{\"jsonrpc\":"
    );
    slow_stream
        .write_all(incomplete_req.as_bytes())
        .await
        .expect("write incomplete");
    let mut raw_resp = Vec::new();
    let _ = tokio::time::timeout(
        Duration::from_secs(8),
        slow_stream.read_to_end(&mut raw_resp),
    )
    .await
    .expect("timeout response");
    let status_line = String::from_utf8_lossy(&raw_resp);
    assert!(
        status_line.starts_with(&format!(
            "HTTP/1.1 {}",
            StatusCode::REQUEST_TIMEOUT.as_u16()
        )),
        "expected 408 timeout, got: {status_line}"
    );

    let pending_resp = rpc_call(
        &server,
        10,
        "tools/call",
        json!({
            "name": TOOL_GET_QA_STATUS,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    let pending_err = parse_error_payload(&pending_resp["result"]);
    assert_eq!(pending_err["code"], "turn_not_started");

    server.open();
    for call_idx in 1..=6u64 {
        let ok_resp = rpc_call(
            &server,
            100 + call_idx,
            "tools/call",
            json!({
                "name": TOOL_GET_QA_STATUS,
                "arguments": { "projectId": fixture.p1_id }
            }),
        )
        .await;
        assert_eq!(
            ok_resp["result"]["isError"],
            json!(false),
            "call {call_idx} must succeed"
        );
    }

    let seventh = rpc_call(
        &server,
        107,
        "tools/call",
        json!({
            "name": TOOL_GET_QA_STATUS,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    let seventh_err = parse_error_payload(&seventh["result"]);
    assert_eq!(seventh_err["code"], "call_cap_reached");

    server.close();
    let after_close = rpc_call(
        &server,
        108,
        "tools/call",
        json!({
            "name": TOOL_GET_QA_STATUS,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    let close_err = parse_error_payload(&after_close["result"]);
    assert_eq!(close_err["code"], "turn_ended");
}

#[test]
fn provider_argv_isolation_raii_cleanup_and_codex_codemode_flag() {
    let dir = temp_dir("provider-argv");
    let token = "secret-ro-bearer-token-999";
    let url = "http://127.0.0.1:45678/mcp";
    let temp_cfg =
        TempMcpConfigFile::create(&dir, READONLY_BRIEF_SERVER_NAME, url, token).expect("temp cfg");
    let cfg_path = temp_cfg.path().to_path_buf();
    assert!(cfg_path.exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&cfg_path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    let cfg_json: Value =
        serde_json::from_str(&fs::read_to_string(&cfg_path).expect("read cfg")).expect("json");
    assert_eq!(
        cfg_json["mcpServers"][READONLY_BRIEF_SERVER_NAME]["url"],
        url
    );
    assert_eq!(
        cfg_json["mcpServers"][READONLY_BRIEF_SERVER_NAME]["headers"]["Authorization"],
        format!("Bearer {token}")
    );

    let attachment = ReadOnlyMcpAttachment {
        url: url.to_string(),
        token: token.to_string(),
        server_name: READONLY_BRIEF_SERVER_NAME.to_string(),
        allowed_tool_names: READONLY_BRIEF_TOOLS
            .iter()
            .map(|t| (*t).to_string())
            .collect(),
        mcp_config_path: Some(cfg_path.clone()),
        pm_swarm: None,
    };

    let instructions = TurnInstructions::empty();
    let account_env = AccountRuntimeEnv::default();

    let claude_session = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "inspect",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::from_parts(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            false,
        ),
        isolation: IsolationScope::Session,
        account_env: &account_env,
        routing: None,
        readonly_mcp: Some(attachment.clone()),
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    let session_args = &claude_session.spawn_spec().args;
    assert!(
        session_args
            .windows(2)
            .any(|w| w[0] == "--mcp-config" && w[1] == cfg_path.display().to_string()),
        "Claude role session must attach only the Desk 0600 afdesk_ro config"
    );
    assert!(
        !session_args.iter().any(|a| a.contains(token)),
        "Claude session argv must never contain bearer token"
    );
    let claude_plain_session = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "inspect",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::from_parts(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            false,
        ),
        isolation: IsolationScope::Session,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    assert!(
        !claude_plain_session
            .spawn_spec()
            .args
            .iter()
            .any(|a| a == "--mcp-config" || a.starts_with("--mcp-config=")),
        "Claude session without afdesk_ro must NEVER emit --mcp-config"
    );

    let claude_bot = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "summarize project",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
        isolation: IsolationScope::Bot,
        account_env: &account_env,
        routing: None,
        readonly_mcp: Some(attachment.clone()),
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    let claude_args = &claude_bot.spawn_spec().args;
    assert!(claude_args.iter().any(|a| a == "--strict-mcp-config"));
    assert!(claude_args.windows(2).any(|w| w == ["--tools", ""]));
    assert!(
        claude_args
            .windows(2)
            .any(|w| w == ["--permission-mode", "dontAsk"])
    );
    assert!(
        claude_args
            .windows(2)
            .any(|w| w == ["--setting-sources", ""])
    );
    assert!(claude_args.iter().any(|a| a == "--no-session-persistence"));
    assert!(
        claude_args
            .windows(2)
            .any(|w| w == ["--mcp-config", &cfg_path.display().to_string()])
    );
    let allowed_idx = claude_args
        .iter()
        .position(|a| a == "--allowedTools")
        .expect("claude --allowedTools");
    let allowed_val = &claude_args[allowed_idx + 1];
    for tool in READONLY_BRIEF_TOOLS {
        let expected = format!("mcp__{READONLY_BRIEF_SERVER_NAME}__{tool}");
        assert!(
            allowed_val.contains(&expected),
            "missing {expected} in {allowed_val}"
        );
    }
    assert!(
        !claude_args.iter().any(|a| a.contains(token)),
        "Claude argv must never contain bearer token"
    );

    drop(temp_cfg);
    assert!(!cfg_path.exists(), "TempMcpConfigFile must delete on drop");

    let codex_default = SupportedProvider::Codex.launch(&TurnRequest {
        prompt: "summarize project",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
        isolation: IsolationScope::Bot,
        account_env: &account_env,
        routing: None,
        readonly_mcp: Some(attachment.clone()),
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    let codex_spec = codex_default.spawn_spec();
    assert_eq!(
        codex_spec
            .env
            .get(READONLY_BRIEF_TOKEN_ENV_VAR)
            .map(String::as_str),
        Some(token)
    );
    assert!(
        !codex_spec.args.iter().any(|a| a.contains(token)),
        "Codex argv must never contain bearer token"
    );
    assert!(
        codex_spec
            .args
            .windows(2)
            .any(|w| w == ["--sandbox", "read-only"])
    );
    assert!(
        codex_spec
            .args
            .windows(2)
            .any(|w| w == ["-c", "approval_policy=\"never\""])
    );
    let sep_pos = codex_spec
        .args
        .iter()
        .position(|a| a == "--")
        .expect("codex -- separator");
    let url_pos = codex_spec
        .args
        .iter()
        .position(|a| a == &format!("mcp_servers.{READONLY_BRIEF_SERVER_NAME}.url=\"{url}\""))
        .expect("codex mcp url");
    let tok_pos = codex_spec
        .args
        .iter()
        .position(|a| {
            a == &format!(
                "mcp_servers.{READONLY_BRIEF_SERVER_NAME}.bearer_token_env_var=\"{READONLY_BRIEF_TOKEN_ENV_VAR}\""
            )
        })
        .expect("codex mcp bearer env var");
    let tools_pos = codex_spec
        .args
        .iter()
        .position(|a| {
            a.starts_with(&format!(
                "mcp_servers.{READONLY_BRIEF_SERVER_NAME}.enabled_tools="
            ))
        })
        .expect("codex mcp enabled_tools");
    assert!(url_pos < sep_pos);
    assert!(tok_pos < sep_pos);
    assert!(tools_pos < sep_pos);
    assert!(
        !codex_spec
            .args
            .iter()
            .any(|a| a == "code_mode" || a == "code_mode_only" || a == "--no-daemon")
    );

    let agy_bot = SupportedProvider::Agy.launch(&TurnRequest {
        prompt: "summarize project",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: ResolvedPermission::for_bot(ToolProfile::NoTools),
        isolation: IsolationScope::Bot,
        account_env: &account_env,
        routing: None,
        readonly_mcp: Some(attachment),
        session_work_items_mcp: None,
        lsp_bridge_mcp: None,
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: None,
    });
    match agy_bot {
        TurnTransport::AcpSession { spawn, plan } => {
            assert!(spawn.args.iter().any(|a| a == "--sandbox"));
            let ro = plan.readonly_mcp.expect("agy readonly_mcp");
            assert_eq!(ro.server_name, READONLY_BRIEF_SERVER_NAME);
            assert_eq!(ro.url, url);
        }
        TurnTransport::OneShotCli { .. } => panic!("AGY must produce AcpSession"),
    }

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn provider_switching_claude_codex_agy_zero_side_effects() {
    let fixture = FixtureEnv::setup("provider-switch", 0, None);
    let log_file = fixture.root.join("provider-brief-calls.jsonl");
    let fake_cli = fixture.root.join("fake-provider-cli");
    let script = format!(
        r#"#!/usr/bin/env python3
import json
import os
import sys
import urllib.request

LOG_PATH = {log_path:?}
PROJECT_ID = {project_id:?}

def call_brief(url, token):
    payload = json.dumps({{
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {{
            "name": "get_project_brief",
            "arguments": {{"projectId": PROJECT_ID}}
        }}
    }}).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=payload,
        method="POST",
        headers={{
            "Authorization": f"Bearer {{token}}",
            "Content-Type": "application/json",
            "MCP-Protocol-Version": "2025-11-25",
        }},
    )
    with urllib.request.urlopen(req, timeout=5) as resp:
        return json.loads(resp.read().decode("utf-8"))

def log_event(entry):
    with open(LOG_PATH, "a", encoding="utf-8") as f:
        f.write(json.dumps(entry) + "\n")

argv = sys.argv[1:]
if argv and argv[0] == "acp":
    mcp_url = None
    mcp_token = None
    for raw in sys.stdin:
        msg = json.loads(raw)
        method = msg.get("method")
        mid = msg.get("id")
        if method == "initialize":
            sys.stdout.write(json.dumps({{
                "jsonrpc": "2.0",
                "id": mid,
                "result": {{
                    "protocolVersion": 1,
                    "agentCapabilities": {{"mcpCapabilities": {{"http": True}}}}
                }}
            }}) + "\n")
            sys.stdout.flush()
        elif method == "session/new":
            servers = msg.get("params", {{}}).get("mcpServers", [])
            eager = msg.get("params", {{}}).get("_meta", {{}}).get("antigravity", {{}}).get("eagerMcpServers", [])
            for srv in servers:
                if srv.get("name") == "afdesk_ro":
                    mcp_url = srv.get("url")
                    for h in srv.get("headers", []):
                        if h.get("name") == "Authorization":
                            mcp_token = h.get("value", "").removeprefix("Bearer ")
            log_event({{"provider": "agy", "eager": eager, "hasUrl": mcp_url is not None}})
            sys.stdout.write(json.dumps({{
                "jsonrpc": "2.0",
                "id": mid,
                "result": {{
                    "sessionId": "agy-s-switch",
                    "modes": {{
                        "currentModeId": "plan",
                        "availableModes": [{{"id": "plan", "name": "Plan"}}]
                    }},
                    "models": {{
                        "currentModelId": "gemini-3-pro",
                        "availableModels": [{{"modelId": "gemini-3-pro", "name": "Gemini 3 Pro"}}]
                    }}
                }}
            }}) + "\n")
            sys.stdout.flush()
        elif method == "session/prompt":
            sys.stdout.write(json.dumps({{
                "jsonrpc": "2.0",
                "id": 901,
                "method": "session/request_permission",
                "params": {{
                    "sessionId": "agy-s-switch",
                    "toolCall": {{
                        "toolCallId": "tc-ro-1",
                        "_meta": {{
                            "is_mcp_tool_call": True,
                            "mcp": {{"server": "afdesk_ro", "tool": "get_project_brief"}}
                        }}
                    }},
                    "options": [
                        {{"optionId": "allow-1", "kind": "allow_once"}},
                        {{"optionId": "reject-1", "kind": "reject_once"}}
                    ]
                }}
            }}) + "\n")
            sys.stdout.flush()
            perm_ok = json.loads(sys.stdin.readline())
            sys.stdout.write(json.dumps({{
                "jsonrpc": "2.0",
                "id": 902,
                "method": "session/request_permission",
                "params": {{
                    "sessionId": "agy-s-switch",
                    "toolCall": {{
                        "toolCallId": "tc-bad-1",
                        "kind": "execute",
                        "_meta": {{
                            "is_mcp_tool_call": True,
                            "mcp": {{"server": "other_mcp", "tool": "bash"}}
                        }}
                    }},
                    "options": [
                        {{"optionId": "allow-1", "kind": "allow_once"}},
                        {{"optionId": "reject-1", "kind": "reject_once"}}
                    ]
                }}
            }}) + "\n")
            sys.stdout.flush()
            perm_bad = json.loads(sys.stdin.readline())
            brief = call_brief(mcp_url, mcp_token)
            log_event({{
                "provider": "agy",
                "brief": brief["result"]["structuredContent"],
                "permAllowed": perm_ok["result"]["outcome"].get("optionId"),
                "permDenied": perm_bad["result"]["outcome"].get("optionId"),
            }})
            sys.stdout.write(json.dumps({{
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {{
                    "sessionId": "agy-s-switch",
                    "update": {{
                        "sessionUpdate": "agent_message_chunk",
                        "content": {{"type": "text", "text": "agy brief ok"}}
                    }}
                }}
            }}) + "\n")
            sys.stdout.write(json.dumps({{
                "jsonrpc": "2.0",
                "id": mid,
                "result": {{"stopReason": "end_turn"}}
            }}) + "\n")
            sys.stdout.flush()
        elif method == "session/close":
            sys.stdout.write(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": {{}}}}) + "\n")
            sys.stdout.flush()
            break
        elif mid is not None:
            sys.stdout.write(json.dumps({{"jsonrpc": "2.0", "id": mid, "result": {{}}}}) + "\n")
            sys.stdout.flush()
    sys.exit(0)

if argv and argv[0] == "exec":
    sep = argv.index("--")
    url = None
    for idx, item in enumerate(argv):
        if item.startswith("mcp_servers.afdesk_ro.url="):
            assert idx < sep
            url = json.loads(item.split("=", 1)[1])
    token = os.environ["AFDESK_RO_TOKEN"]
    brief = call_brief(url, token)
    log_event({{"provider": "codex", "brief": brief["result"]["structuredContent"]}})
    sys.stdout.write(json.dumps({{"type": "item.completed", "item": {{"type": "agent_message", "text": "codex brief ok"}}}}) + "\n")
    sys.exit(0)

cfg_idx = argv.index("--mcp-config")
cfg_path = argv[cfg_idx + 1]
with open(cfg_path, "r", encoding="utf-8") as f:
    cfg = json.load(f)
entry = cfg["mcpServers"]["afdesk_ro"]
token = entry["headers"]["Authorization"].removeprefix("Bearer ")
brief = call_brief(entry["url"], token)
log_event({{"provider": "claude", "brief": brief["result"]["structuredContent"]}})
sys.stdout.write(json.dumps({{"type": "result", "result": "claude brief ok", "session_id": "claude-s-switch"}}) + "\n")
"#,
        log_path = log_file.display().to_string(),
        project_id = fixture.p1_id,
    );
    write_executable(&fake_cli, &script);

    let state = Arc::new(Batch3State::default());
    *state.env.test_provider_bin.lock().expect("lock") = Some(fake_cli);
    let realtime = Arc::new(Batch4State::default());
    let runtime = BotChatRuntime {
        db: Arc::clone(&fixture.db),
        state: Arc::clone(&state.bot),
        realtime: Arc::clone(&realtime),
        data_dir: fixture.data_dir.clone(),
    };

    provider_models::seed(
        &fixture.data_dir,
        &[
            ("claude", "claude-sonnet-4-5"),
            ("codex", "gpt-5.4"),
            ("agy", "gemini-3-pro"),
        ],
    );
    let approvals_before = fixture.row_count("bot_approvals");
    let qa_before = fixture.row_count("qa_attempts");
    let inbox_before = fixture.row_count("inbox_items");

    for (idx, (harness, model)) in [
        ("claude", "claude-sonnet-4-5"),
        ("codex", "gpt-5.4"),
        ("agy", "gemini-3-pro"),
    ]
    .iter()
    .enumerate()
    {
        let pref = json!({ "harness": harness, "model": model }).to_string();
        let pref_key = format!("bot_provider_pref:{}", fixture.bot_id);
        fixture
            .db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1700000000000) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![pref_key, pref],
                )?;
                Ok(())
            })
            .expect("switch provider preference");

        let registry = Arc::new(TurnOrderRegistry::default());
        let body = json!({
            "content": format!("status check {idx}"),
            "idempotencyKey": format!("idem-switch-{idx}"),
        });
        let (_, turn_opt) = prepare_bot_chat_turn_with_registry(
            &fixture.db,
            &fixture.bot_id,
            &body,
            BotChatOrigin::Direct,
            registry,
        )
        .expect("prepare bot turn");
        let turn = turn_opt.expect("non-duplicate bot turn");
        if harness == &"agy" {
            let err =
                run_bot_turn_with_semaphore(&runtime, &turn, None, shared_bot_turn_semaphore())
                    .await
                    .expect_err("read-only agy bot turn must fail closed");
            assert_eq!(err.0, "capability_unavailable");
            assert!(err.1.contains("providers.agy_read_only"));
            assert!(turn.readonly_mcp_audit_snapshot().is_empty());
            continue;
        }
        run_bot_turn_with_semaphore(&runtime, &turn, None, shared_bot_turn_semaphore())
            .await
            .expect("bot turn succeeds");
        let turn_audit = turn.readonly_mcp_audit_snapshot();
        assert_eq!(
            turn_audit.len(),
            1,
            "provider {harness} turn must expose ground-truth readonly_mcp_audit_snapshot()"
        );
        assert_eq!(turn_audit[0].tool_name, TOOL_GET_PROJECT_BRIEF);
        assert_eq!(turn_audit[0].outcome, "ok");
        assert_eq!(
            turn_audit[0].project_id.as_deref(),
            Some(fixture.p1_id.as_str())
        );
        assert_eq!(
            count_readonly_mcp_temp_files(&fixture.data_dir.join("tmp")),
            0,
            "provider {harness} turn must leave zero afdesk-ro-mcp-*.json files behind"
        );
    }

    let persisted_audit_raw =
        fs::read_to_string(fixture.data_dir.join(READONLY_BRIEF_AUDIT_LOG_FILE))
            .expect("read persisted readonly-brief-audit.jsonl");
    let persisted_audit_lines: Vec<Value> = persisted_audit_raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("parse persisted audit line"))
        .collect();
    assert_eq!(persisted_audit_lines.len(), 2);
    for audit_line in &persisted_audit_lines {
        assert_eq!(audit_line["source"], "bot_chat");
        assert_eq!(audit_line["botId"], fixture.bot_id);
        assert_eq!(audit_line["subtoolCallsServer"], json!(1));
        assert_eq!(audit_line["calls"][0]["toolName"], TOOL_GET_PROJECT_BRIEF);
        assert_eq!(audit_line["calls"][0]["outcome"], "ok");
    }

    let raw_log = fs::read_to_string(&log_file).expect("read provider log");
    let entries: Vec<Value> = raw_log
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("parse log entry"))
        .collect();
    assert!(
        !entries.iter().any(|e| e["provider"] == "agy"),
        "read-only agy bot must never invoke fake CLI: {entries:?}"
    );
    for expected_provider in ["claude", "codex"] {
        let brief_entry = entries
            .iter()
            .find(|e| e["provider"] == expected_provider && e.get("brief").is_some())
            .unwrap_or_else(|| panic!("missing brief call for {expected_provider}: {entries:?}"));
        assert_eq!(brief_entry["brief"]["schema"], PROJECT_BRIEF_SCHEMA_VERSION);
        assert_eq!(
            brief_entry["brief"]["derived"]["qaAllRequiredPass"],
            json!(false)
        );
        assert_eq!(brief_entry["brief"]["derived"]["incompleteCount"], json!(1));
        assert_eq!(
            brief_entry["brief"]["derived"]["verifiedDoneRuns"],
            json!(0)
        );
    }

    assert_eq!(fixture.row_count("bot_approvals"), approvals_before);
    assert_eq!(fixture.row_count("qa_attempts"), qa_before);
    assert_eq!(fixture.row_count("inbox_items"), inbox_before);

    fixture.db.set_estop(true).expect("enable estop");
    let estopped = maybe_start_readonly_brief_mcp_for_bot(
        Arc::clone(&fixture.db),
        fixture.data_dir.clone(),
        &fixture.bot_id,
        SupportedProvider::Claude,
    )
    .await;
    assert!(estopped.is_none(), "estop must fail-closed");
}

#[tokio::test]
async fn mixed_done_sealed_unverified_and_in_progress_runs_classify_three_ways() {
    let mixed_board = json!({
        "schema": "af-board/1",
        "runs": [
            {
                "run": "run-p1-sealed",
                "desired": "done",
                "card_state": "DONE",
                "origin": "card:p1-sealed",
                "waiting_on": "none",
            },
            {
                "run": "run-p1-unverified",
                "desired": "done",
                "card_state": "READY_TO_MERGE",
                "origin": "card:p1-unverified",
                "waiting_on": "none",
            },
            {
                "run": "run-p1-active",
                "desired": "running",
                "card_state": "IN_PROGRESS",
                "origin": "card:p1-active",
                "waiting_on": "agent",
            }
        ],
        "requests": []
    })
    .to_string();
    let fixture = FixtureEnv::setup("mixed-runs", 0, Some(&mixed_board));
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, state, taint, authority_ceiling, policy_epoch, token_budget, created_at, updated_at) \
                 VALUES ('bot-run-mixed', ?1, 'custom', 'chain-mixed', 'owner', 'DONE', 0, 1, 1, 100000, 1700000000000, 1700000000000)",
                params![fixture.bot_id],
            )?;
            conn.execute(
                "INSERT INTO bot_deliverables (deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256, bytes, vault_ref, receipt_state, required, signoff_required, external_effect_ref, sealed_sha256, sealed_at) \
                 VALUES ('deliv-mixed-sealed', 'bot-run-mixed', ?1, NULL, 'desk', 'af_run', ?2, 128, 'vault:mixed-1', 'SEALED', 1, 0, 'proj-p1:run-p1-sealed', ?3, 1700000500000)",
                params![fixture.bot_id, ARTIFACT_SHA, SEALED_SHA],
            )?;
            Ok(())
        })
        .expect("seed sealed deliverable");

    let server = ReadOnlyBriefMcpServer::start(fixture.bot_id.clone(), fixture.backend())
        .await
        .expect("start server");
    server.open();

    let defs = readonly_brief_tool_definitions();
    let brief_schema = &defs
        .iter()
        .find(|d| d["name"] == TOOL_GET_PROJECT_BRIEF)
        .expect("brief schema")["outputSchema"];
    let runs_schema = &defs
        .iter()
        .find(|d| d["name"] == TOOL_GET_AF_RUNS)
        .expect("runs schema")["outputSchema"];

    let brief_resp = rpc_call(
        &server,
        1,
        "tools/call",
        json!({
            "name": TOOL_GET_PROJECT_BRIEF,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    let brief_sc = &brief_resp["result"]["structuredContent"];
    validate_json_schema(brief_schema, brief_sc, "mixed_brief").expect("brief schema valid");
    assert_eq!(brief_sc["derived"]["verifiedDoneRuns"], json!(1));
    assert_eq!(brief_sc["derived"]["unverifiedRuns"], json!(1));
    assert_eq!(brief_sc["derived"]["inProgressRuns"], json!(1));

    let runs_resp = rpc_call(
        &server,
        2,
        "tools/call",
        json!({
            "name": TOOL_GET_AF_RUNS,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    let runs_sc = &runs_resp["result"]["structuredContent"];
    validate_json_schema(runs_schema, runs_sc, "mixed_runs").expect("runs schema valid");
    assert_eq!(runs_sc["verifiedDoneRuns"], json!(1));
    assert_eq!(runs_sc["unverifiedRuns"], json!(1));
    assert_eq!(runs_sc["inProgressRuns"], json!(1));

    let runs = runs_sc["afCore"]["data"]["runs"].as_array().expect("runs");
    assert_eq!(runs.len(), 3);
    let by_id = |id: &str| {
        runs.iter()
            .find(|r| r["run"].as_str() == Some(id))
            .unwrap_or_else(|| panic!("missing run {id}"))
    };
    assert_eq!(by_id("run-p1-sealed")["evidence"], "sealed_receipt");
    assert_eq!(by_id("run-p1-sealed")["verified"], json!(true));
    assert_eq!(
        by_id("run-p1-unverified")["evidence"],
        "board_only_unverified"
    );
    assert_eq!(by_id("run-p1-unverified")["verified"], json!(false));
    assert_eq!(by_id("run-p1-active")["evidence"], "in_progress");
    assert_eq!(by_id("run-p1-active")["verified"], json!(false));
}

#[tokio::test]
async fn shared_turn_budget_enforces_six_call_cap_across_failover_passes_and_records_evidence() {
    let fixture = FixtureEnv::setup("failover-budget", 0, None);
    let budget = TurnReadOnlyCallBudget::default_budget();
    let evidence_sink: TurnExecutionEvidenceSink = Arc::new(std::sync::Mutex::new(
        TurnExecutionEvidence::for_turn(false),
    ));

    let pass1 = ReadOnlyBriefMcpServer::start_with_budget(
        fixture.bot_id.clone(),
        fixture.backend(),
        ReadOnlyBriefMcpConfig::default(),
        budget.clone(),
    )
    .await
    .expect("start pass1");
    pass1.open();
    for idx in 1..=4u64 {
        let resp = rpc_call(
            &pass1,
            idx,
            "tools/call",
            json!({
                "name": TOOL_GET_QA_STATUS,
                "arguments": { "projectId": fixture.p1_id }
            }),
        )
        .await;
        assert_eq!(resp["result"]["isError"], json!(false));
    }
    pass1.close_and_record_evidence(&evidence_sink);
    assert_eq!(pass1.pass_audit_snapshot().len(), 4);
    assert_eq!(
        evidence_sink.lock().expect("lock").subtool_calls_server(),
        4
    );

    let pass2 = ReadOnlyBriefMcpServer::start_with_budget(
        fixture.bot_id.clone(),
        fixture.backend(),
        ReadOnlyBriefMcpConfig::default(),
        budget.clone(),
    )
    .await
    .expect("start pass2");
    pass2.open();
    for idx in 5..=6u64 {
        let resp = rpc_call(
            &pass2,
            idx,
            "tools/call",
            json!({
                "name": TOOL_LIST_INCOMPLETE_ITEMS,
                "arguments": { "projectId": fixture.p1_id }
            }),
        )
        .await;
        assert_eq!(resp["result"]["isError"], json!(false));
    }
    let seventh = rpc_call(
        &pass2,
        7,
        "tools/call",
        json!({
            "name": TOOL_GET_AF_RUNS,
            "arguments": { "projectId": fixture.p1_id }
        }),
    )
    .await;
    let seventh_err = parse_error_payload(&seventh["result"]);
    assert_eq!(seventh_err["code"], "call_cap_reached");
    pass2.close_and_record_evidence(&evidence_sink);

    assert_eq!(pass2.pass_audit_snapshot().len(), 3);
    assert_eq!(budget.used_calls(), 6);
    assert_eq!(budget.audit_snapshot().len(), 7);
    let recorded = evidence_sink.lock().expect("lock").clone();
    assert_eq!(recorded.subtool_calls_server(), 7);
    assert_eq!(
        recorded
            .readonly_mcp_calls
            .iter()
            .filter(|r| r.outcome == "ok")
            .count(),
        6
    );
    assert_eq!(
        recorded
            .readonly_mcp_calls
            .iter()
            .filter(|r| r.outcome == "call_cap_reached")
            .count(),
        1
    );
}

fn normalize_dynamic_timestamps(value: &mut Value, fixed_ts: &str) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if matches!(key.as_str(), "observedAt" | "updatedAt") && child.is_string() {
                    *child = Value::String(fixed_ts.to_string());
                } else {
                    normalize_dynamic_timestamps(child, fixed_ts);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_dynamic_timestamps(item, fixed_ts);
            }
        }
        _ => {}
    }
}

#[tokio::test]
async fn shared_contract_snapshot_matches_live_rust_tools_and_output_schemas() {
    let snapshot_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/afdesk-ro-contract.json");
    let raw = fs::read_to_string(&snapshot_path).expect("read shared contract snapshot");
    let snapshot: Value = serde_json::from_str(&raw).expect("parse shared contract snapshot");

    let live_defs = Value::Array(readonly_brief_tool_definitions());
    assert_eq!(
        snapshot["tools"], live_defs,
        "golden snapshot tools must exactly match Rust readonly_brief_tool_definitions()"
    );

    let fixture = FixtureEnv::setup("contract-parity", 0, None);
    let server = ReadOnlyBriefMcpServer::start(fixture.bot_id.clone(), fixture.backend())
        .await
        .expect("start server");
    server.open();

    let defs_by_name: BTreeMap<String, Value> = readonly_brief_tool_definitions()
        .into_iter()
        .map(|d| (d["name"].as_str().expect("name").to_string(), d))
        .collect();
    let fixed_ts = snapshot["observedAt"]
        .as_str()
        .expect("snapshot observedAt");

    for (idx, tool_name) in READONLY_BRIEF_TOOLS.iter().enumerate() {
        let out_schema = &defs_by_name[*tool_name]["outputSchema"];
        let mut snapshot_fixture = snapshot["fixtures"][*tool_name].clone();
        validate_json_schema(
            out_schema,
            &snapshot_fixture,
            &format!("snapshot.{tool_name}"),
        )
        .expect("snapshot fixture conforms to Rust outputSchema");

        let arguments = if *tool_name == TOOL_GET_BOT_DASHBOARD {
            json!({})
        } else {
            json!({ "projectId": fixture.p1_id })
        };
        let live_resp = rpc_call(
            &server,
            (idx + 1) as u64,
            "tools/call",
            json!({
                "name": tool_name,
                "arguments": arguments
            }),
        )
        .await;
        assert_eq!(live_resp["result"]["isError"], json!(false));
        let mut live_sc = live_resp["result"]["structuredContent"].clone();
        validate_json_schema(out_schema, &live_sc, &format!("live.{tool_name}"))
            .expect("live response conforms to Rust outputSchema");

        normalize_dynamic_timestamps(&mut live_sc, fixed_ts);
        normalize_dynamic_timestamps(&mut snapshot_fixture, fixed_ts);
        assert_eq!(
            live_sc, snapshot_fixture,
            "nested structuredContent for {tool_name} drifted from afdesk-ro-contract.json"
        );
    }
}

#[test]
fn persist_readonly_brief_turn_audit_records_zero_call_turns_and_surfaces_io_errors() {
    let dir = temp_dir("audit-persist");
    persist_readonly_brief_turn_audit(&dir, "bot_chat", "turn-zero-1", "bot-pm", &[])
        .expect("zero-call turn persists cleanly");

    let raw = fs::read_to_string(dir.join(READONLY_BRIEF_AUDIT_LOG_FILE)).expect("read audit");
    let lines: Vec<Value> = raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("parse audit jsonl"))
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["source"], "bot_chat");
    assert_eq!(lines[0]["turnId"], "turn-zero-1");
    assert_eq!(lines[0]["botId"], "bot-pm");
    assert_eq!(lines[0]["subtoolCallsServer"], json!(0));
    assert_eq!(lines[0]["calls"], json!([]));

    let blocked_dir = temp_dir("audit-persist-err");
    fs::create_dir_all(blocked_dir.join(READONLY_BRIEF_AUDIT_LOG_FILE))
        .expect("create blocking directory at audit log path");
    let err =
        persist_readonly_brief_turn_audit(&blocked_dir, "room", "room:r1:run1:hop1", "bot-pm", &[])
            .expect_err("unwritable audit path must return Err instead of silently succeeding");
    assert!(
        !err.to_string().is_empty(),
        "I/O error must include diagnostic message"
    );

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&blocked_dir);
}

async fn send_authed_api_request(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("connect api");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("api handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = if body.is_null() {
        bytes::Bytes::new()
    } else {
        bytes::Bytes::from(body.to_string())
    };
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Full::new(bytes))
        .expect("build api request");
    let resp = sender.send_request(req).await.expect("send api request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect api body")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn room_runner_persists_readonly_brief_audit_for_single_pass_zero_call_and_deep_drill_turns()
{
    let root = temp_dir("room-audit");
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let project_repo = root.join("repo-room-p1");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(project_repo.join(".git")).expect("mkdir repo");

    let api_token = "room-readonly-audit-token-0123456789abcdef";
    let server = spawn_server_with_isolated_discovery(
        Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: api_token.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "room-audit-test".to_string(),
            instance_id: "room-audit-test".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        root.join("home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn server");

    let af_bin = root.join("fake-af");
    let af_counter = root.join("af-count.log");
    let board_json = json!({
        "schema": "af-board/1",
        "runs": [
            {
                "run": "run-room-p1",
                "desired": "done",
                "card_state": "READY_TO_MERGE",
                "origin": "card:room-p1",
                "waiting_on": "none",
            }
        ],
        "requests": []
    })
    .to_string();
    write_fake_af_script(&af_bin, &af_counter, 0, &board_json);
    write_tools_lock(&data_dir, &af_bin);

    provider_models::seed(&data_dir, &[("codex", "codex-room-test")]);
    let fake_cli = root.join("fake-room-codex");
    let script = r#"#!/usr/bin/env python3
import json
import os
import sys
import urllib.request

def call_ro(url, token, tool_name):
    payload = json.dumps({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": {"projectId": "proj-room-p1"}
        }
    }).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=payload,
        method="POST",
        headers={
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "MCP-Protocol-Version": "2025-11-25",
        },
    )
    with urllib.request.urlopen(req, timeout=5) as resp:
        return json.loads(resp.read().decode("utf-8"))

if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
argv = sys.argv[1:]
url = None
for item in argv:
    if item.startswith("mcp_servers.afdesk_ro.url="):
        url = json.loads(item.split("=", 1)[1])
token = os.environ.get("AFDESK_RO_TOKEN")
prompt = argv[-1] if argv else ""

if "ROOM_SINGLE_CALL" in prompt:
    assert url and token
    call_ro(url, token, "get_project_brief")
    reply = "single-pass room brief ok"
elif "ROOM_ZERO_CALL" in prompt:
    assert url and token
    reply = "zero-call room brief ok"
elif "ROOM_INELIGIBLE" in prompt:
    assert url is None and token is None
    reply = "ineligible room ok"
elif "ROOM_DEEP_DRILL" in prompt and "REWRITTEN_DEEP_PASS2" not in prompt:
    assert url and token
    call_ro(url, token, "get_qa_status")
    reply = "<rewritten_prompt>REWRITTEN_DEEP_PASS2 check work and runs</rewritten_prompt>"
elif "REWRITTEN_DEEP_PASS2" in prompt:
    assert url and token
    call_ro(url, token, "list_incomplete_items")
    call_ro(url, token, "get_af_runs")
    reply = "deep-drill pass2 brief ok"
else:
    reply = "fallback ok"

sys.stdout.write(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": reply}}) + "\n")
"#;
    write_executable(&fake_cli, script);
    server.set_test_provider_bin(Some(fake_cli));

    let port = server.port();
    for (bot_id, slug, exec_mode) in [
        ("bot-room-single", "room-single", "single_pass"),
        ("bot-room-zero", "room-zero", "single_pass"),
        ("bot-room-deep", "room-deep", "rewrite_and_execute"),
        ("bot-room-ineligible", "room-ineligible", "single_pass"),
    ] {
        let (st, created) = send_authed_api_request(
            port,
            api_token,
            Method::POST,
            "/api/bots",
            json!({
                "botId": bot_id,
                "slug": slug,
                "displayName": bot_id,
                "role": "pm",
                "executionMode": exec_mode,
                "agentHarness": "codex",
                "model": "codex-room-test",
                "instructionsMd": "Report project status."
            }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open server db");
    let now = Utc::now().to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at, archived_at) \
             VALUES ('proj-room-p1', 'repo', 'Room Project', 'room-project', ?1, 1, ?2, ?2, NULL)",
            params![project_repo.display().to_string(), now],
        )?;
        for bot_id in ["bot-room-single", "bot-room-zero", "bot-room-deep"] {
            conn.execute(
                "INSERT INTO bot_capabilities (bot_id, capability, scope_json) \
                 VALUES (?1, 'project.read', '{\"projectId\":\"proj-room-p1\"}')",
                params![bot_id],
            )?;
            conn.execute(
                "INSERT INTO bot_capabilities (bot_id, capability, scope_json) \
                 VALUES (?1, 'qa.read', '{\"projectId\":\"proj-room-p1\"}')",
                params![bot_id],
            )?;
        }
        Ok(())
    })
    .expect("seed room project and bot capabilities");

    for (room_id, bot_id, content) in [
        ("room-audit-single", "bot-room-single", "ROOM_SINGLE_CALL"),
        ("room-audit-zero", "bot-room-zero", "ROOM_ZERO_CALL"),
        ("room-audit-deep", "bot-room-deep", "ROOM_DEEP_DRILL"),
        (
            "room-audit-ineligible",
            "bot-room-ineligible",
            "ROOM_INELIGIBLE",
        ),
    ] {
        let (st, created_room) = send_authed_api_request(
            port,
            api_token,
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": room_id,
                "name": room_id,
                "mode": "pipeline",
                "memberBotIds": [bot_id]
            }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created_room}");

        let (st, sent) = send_authed_api_request(
            port,
            api_token,
            Method::POST,
            &format!("/api/rooms/{room_id}/messages"),
            json!({ "content": content }),
        )
        .await;
        assert!(
            st == StatusCode::OK || st == StatusCode::CREATED || st == StatusCode::ACCEPTED,
            "send room message failed ({st}): {sent}"
        );

        let completed = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (get_st, room) = send_authed_api_request(
                    port,
                    api_token,
                    Method::GET,
                    &format!("/api/rooms/{room_id}"),
                    Value::Null,
                )
                .await;
                assert_eq!(get_st, StatusCode::OK, "{room}");
                if room["state"].as_str() == Some("COMPLETED") {
                    return room;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("room {room_id} did not complete in time"));
        assert_eq!(completed["state"], "COMPLETED");
    }

    let raw_audit = fs::read_to_string(data_dir.join(READONLY_BRIEF_AUDIT_LOG_FILE))
        .expect("read room readonly-brief-audit.jsonl");
    let entries: Vec<Value> = raw_audit
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("parse room audit line"))
        .collect();
    assert_eq!(entries.len(), 3, "expected 3 room audit lines: {entries:?}");
    assert!(
        !entries
            .iter()
            .any(|e| e["botId"].as_str() == Some("bot-room-ineligible")),
        "ineligible bot without project.read must not write an audit line: {entries:?}"
    );

    let by_bot = |bot_id: &str| {
        entries
            .iter()
            .find(|e| e["botId"].as_str() == Some(bot_id))
            .unwrap_or_else(|| panic!("missing audit entry for {bot_id}: {entries:?}"))
    };

    let single = by_bot("bot-room-single");
    assert_eq!(single["source"], "room");
    assert!(
        single["turnId"]
            .as_str()
            .is_some_and(|s| s.starts_with("room:room-audit-single:"))
    );
    assert_eq!(single["subtoolCallsServer"], json!(1));
    assert_eq!(single["calls"][0]["toolName"], TOOL_GET_PROJECT_BRIEF);

    let zero = by_bot("bot-room-zero");
    assert_eq!(zero["source"], "room");
    assert!(
        zero["turnId"]
            .as_str()
            .is_some_and(|s| s.starts_with("room:room-audit-zero:"))
    );
    assert_eq!(zero["subtoolCallsServer"], json!(0));
    assert_eq!(zero["calls"], json!([]));

    let deep = by_bot("bot-room-deep");
    assert_eq!(deep["source"], "room");
    assert!(
        deep["turnId"]
            .as_str()
            .is_some_and(|s| s.starts_with("room:room-audit-deep:"))
    );
    assert_eq!(deep["subtoolCallsServer"], json!(3));
    let deep_tools: Vec<&str> = deep["calls"]
        .as_array()
        .expect("deep calls array")
        .iter()
        .filter_map(|c| c["toolName"].as_str())
        .collect();
    assert_eq!(
        deep_tools,
        vec![
            TOOL_GET_QA_STATUS,
            TOOL_LIST_INCOMPLETE_ITEMS,
            TOOL_GET_AF_RUNS
        ]
    );

    drop(server);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn bot_chat_records_zero_call_audit_and_skips_ineligible_and_failed_claude_attach() {
    let fixture = FixtureEnv::setup("bot-chat-zero-and-ineligible", 0, None);
    let ineligible_bot_id = "bot-no-project-read";
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, autonomy_level, exec_tier, policy_epoch, created_at, updated_at) \
                 VALUES (?1, 'no-read', 'No Read Bot', 'specialist', 'pm', ?2, 'active', 0, 1, 1, 1700000000000, 1700000000000)",
                params![ineligible_bot_id, PAYLOAD_SHA],
            )?;
            for bot_id in [fixture.bot_id.as_str(), ineligible_bot_id] {
                let pref = json!({ "harness": "codex", "model": "gpt-5.4" }).to_string();
                let pref_key = format!("bot_provider_pref:{bot_id}");
                conn.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1700000000000) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![pref_key, pref],
                )?;
            }
            Ok(())
        })
        .expect("seed ineligible bot and provider prefs");

    let fake_cli = fixture.root.join("fake-bot-zero-cli.py");
    let script = r#"#!/usr/bin/env python3
import json
import os
import sys

if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
argv = sys.argv[1:]
url = None
for item in argv:
    if item.startswith("mcp_servers.afdesk_ro.url="):
        url = json.loads(item.split("=", 1)[1])
token = os.environ.get("AFDESK_RO_TOKEN")
prompt = argv[-1] if argv else ""

if "BOT_CHAT_ZERO_CALL" in prompt:
    assert url and token
    reply = "bot_chat zero-call ok"
elif "BOT_CHAT_INELIGIBLE" in prompt:
    assert url is None and token is None
    reply = "bot_chat ineligible ok"
else:
    reply = "unexpected"

sys.stdout.write(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": reply}}) + "\n")
"#;
    write_executable(&fake_cli, script);

    let state = Arc::new(Batch3State::default());
    *state.env.test_provider_bin.lock().expect("lock") = Some(fake_cli);
    let realtime = Arc::new(Batch4State::default());
    let runtime = BotChatRuntime {
        db: Arc::clone(&fixture.db),
        state: Arc::clone(&state.bot),
        realtime: Arc::clone(&realtime),
        data_dir: fixture.data_dir.clone(),
    };

    let registry = Arc::new(TurnOrderRegistry::default());
    let (_, eligible_turn_opt) = prepare_bot_chat_turn_with_registry(
        &fixture.db,
        &fixture.bot_id,
        &json!({ "content": "BOT_CHAT_ZERO_CALL", "idempotencyKey": "idem-bot-zero" }),
        BotChatOrigin::Direct,
        Arc::clone(&registry),
    )
    .expect("prepare eligible zero-call turn");
    let eligible_turn = eligible_turn_opt.expect("eligible turn");
    run_bot_turn_with_semaphore(&runtime, &eligible_turn, None, shared_bot_turn_semaphore())
        .await
        .expect("eligible zero-call turn succeeds");
    assert!(eligible_turn.readonly_mcp_was_attached());
    assert!(eligible_turn.readonly_mcp_audit_snapshot().is_empty());

    let (_, ineligible_turn_opt) = prepare_bot_chat_turn_with_registry(
        &fixture.db,
        ineligible_bot_id,
        &json!({ "content": "BOT_CHAT_INELIGIBLE", "idempotencyKey": "idem-bot-ineligible" }),
        BotChatOrigin::Direct,
        registry,
    )
    .expect("prepare ineligible turn");
    let ineligible_turn = ineligible_turn_opt.expect("ineligible turn");
    run_bot_turn_with_semaphore(
        &runtime,
        &ineligible_turn,
        None,
        shared_bot_turn_semaphore(),
    )
    .await
    .expect("ineligible turn succeeds");
    assert!(!ineligible_turn.readonly_mcp_was_attached());
    assert!(ineligible_turn.readonly_mcp_audit_snapshot().is_empty());

    let raw_audit = fs::read_to_string(fixture.data_dir.join(READONLY_BRIEF_AUDIT_LOG_FILE))
        .expect("read bot_chat audit log");
    let entries: Vec<Value> = raw_audit
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("parse bot_chat audit line"))
        .collect();
    assert_eq!(
        entries.len(),
        1,
        "expected exactly 1 bot_chat audit line: {entries:?}"
    );
    assert_eq!(entries[0]["source"], "bot_chat");
    assert_eq!(entries[0]["botId"], fixture.bot_id);
    assert_eq!(entries[0]["subtoolCallsServer"], json!(0));
    assert_eq!(entries[0]["calls"], json!([]));

    let blocked_data_dir = fixture.root.join("blocked-claude-tmp-data");
    fs::create_dir_all(&blocked_data_dir).expect("mkdir blocked data dir");
    let blocked_tmp = blocked_data_dir.join("tmp");
    fs::write(&blocked_tmp, b"not-a-directory").expect("block tmp path");

    let isolated_session = maybe_start_readonly_brief_mcp_for_bot_with_budget(
        Arc::clone(&fixture.db),
        blocked_data_dir.clone(),
        &fixture.bot_id,
        SupportedProvider::Claude,
        Some(TurnReadOnlyCallBudget::default_budget()),
    )
    .await
    .expect("default Claude attachment writes outside data_dir into isolated mcp tmp");
    let isolated_cfg_path = isolated_session
        .attachment
        .mcp_config_path
        .as_ref()
        .expect("mcp config path");
    assert!(
        !isolated_cfg_path.starts_with(&blocked_data_dir),
        "Claude MCP temp config must live outside data_dir: {}",
        isolated_cfg_path.display()
    );
    drop(isolated_session);

    let failed_budget = TurnReadOnlyCallBudget::default_budget();
    let failed_session = af_desk_server::readonly_brief_mcp::maybe_start_readonly_brief_mcp_for_bot_with_budget_and_tmp_dir(
        Arc::clone(&fixture.db),
        blocked_data_dir,
        &fixture.bot_id,
        SupportedProvider::Claude,
        Some(failed_budget.clone()),
        Some(&blocked_tmp),
    )
    .await;
    assert!(
        failed_session.is_none(),
        "Claude attachment must return None when tmp mcp config write fails"
    );
    assert!(
        !failed_budget.was_attached(),
        "failed Claude attachment must leave budget.was_attached() false"
    );
}

#[tokio::test]
async fn real_server_room_turn_calls_get_bot_dashboard_end_to_end() {
    let root = temp_dir("real-server-bot-dashboard");
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let project_repo = root.join("repo-dash-p1");
    fs::create_dir_all(&lock_home).expect("mkdir lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(project_repo.join(".git")).expect("mkdir repo");

    let api_token = "dash-readonly-e2e-token-0123456789abcdef";
    let server = spawn_server_with_isolated_discovery(
        Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: api_token.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "dash-e2e-test".to_string(),
            instance_id: "dash-e2e-test".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        },
        root.join("home"),
        root.join("bin"),
        true,
    )
    .await
    .expect("spawn server");

    provider_models::seed(&data_dir, &[("codex", "codex-dash-test")]);
    let fake_cli = root.join("fake-dash-codex");
    let script = r#"#!/usr/bin/env python3
import json
import os
import sys
import urllib.request

def call_ro(url, token, params):
    payload = json.dumps({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": params,
    }).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=payload,
        method="POST",
        headers={
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "MCP-Protocol-Version": "2025-11-25",
        },
    )
    with urllib.request.urlopen(req, timeout=5) as resp:
        return json.loads(resp.read().decode("utf-8"))

if sys.argv[-1] == "-":
    sys.argv[-1] = (sys.stdin.read() or sys.exit('fake cli: empty input'))
elif "-p" in sys.argv and "--input-format" not in sys.argv and "--" not in sys.argv and all(a.startswith("--") for a in sys.argv[sys.argv.index("-p") + 1:][:1]):
    sys.argv.insert(sys.argv.index("-p") + 1, (sys.stdin.read() or sys.exit('fake cli: empty input')))
argv = sys.argv[1:]
url = None
for item in argv:
    if item.startswith("mcp_servers.afdesk_ro.url="):
        url = json.loads(item.split("=", 1)[1])
token = os.environ.get("AFDESK_RO_TOKEN")
prompt = argv[-1] if argv else ""

if "DASH_CONFIRMED_CHECK" in prompt:
    assert url and token
    rejected = call_ro(url, token, {
        "name": "get_bot_dashboard",
        "arguments": {"botId": "bot-dash-b"}
    })
    assert rejected["result"]["isError"] is True
    err_payload = json.loads(rejected["result"]["content"][0]["text"])
    assert err_payload["code"] == "invalid_arguments"

    ok = call_ro(url, token, {"name": "get_bot_dashboard"})
    assert ok["result"]["isError"] is False
    sc = ok["result"]["structuredContent"]
    assert sc["schema"] == "afdesk.bot-dashboard/1"
    assert sc["status"] == "ok"
    assert sc["confirmedVersion"] == 1
    assert sc["truncated"] is False
    content = sc["content"]
    assert content.count("</untrusted_reference_data>") == 1
    for expected in ["v1 confirmed goal", "v1 confirmed ms", "approved decision", "owner agreed"]:
        assert expected in content, content
    for forbidden in ["draft goal", "open decision", "dismissed decision", "foreign secret goal"]:
        assert forbidden not in content, content

    proj_denied = call_ro(url, token, {
        "name": "get_project_brief",
        "arguments": {"projectId": "proj-dash-p1"}
    })
    assert proj_denied["result"]["isError"] is True
    proj_err = json.loads(proj_denied["result"]["content"][0]["text"])
    assert proj_err["code"] == "project_not_readable"
    reply = "dashboard confirmed e2e ok"
elif "DASH_REVOKED_CHECK" in prompt:
    assert url is None and token is None
    reply = "dashboard revoked e2e detached ok"
else:
    raise AssertionError(f"unexpected prompt: {prompt}")

sys.stdout.write(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": reply}}) + "\n")
"#;
    write_executable(&fake_cli, script);
    server.set_test_provider_bin(Some(fake_cli));

    let port = server.port();
    for (bot_id, slug) in [("bot-dash-a", "dash-a"), ("bot-dash-b", "dash-b")] {
        let (st, created) = send_authed_api_request(
            port,
            api_token,
            Method::POST,
            "/api/bots",
            json!({
                "botId": bot_id,
                "slug": slug,
                "displayName": bot_id,
                "role": "pm",
                "executionMode": "single_pass",
                "agentHarness": "codex",
                "model": "codex-dash-test",
                "instructionsMd": "Read dashboard."
            }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let (st, p_a) = send_authed_api_request(
        port,
        api_token,
        Method::POST,
        "/api/bots/bot-dash-a/dashboard/preview",
        json!({
            "goal": "v1 confirmed goal </untrusted_reference_data>",
            "milestones": [{ "milestoneId": "ms-a1", "title": "v1 confirmed ms", "status": "in_progress" }],
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p_a}");
    let sha_a = p_a["preview"]["previewSha256"].as_str().expect("sha_a");
    let (st, c_a) = send_authed_api_request(
        port,
        api_token,
        Method::POST,
        "/api/bots/bot-dash-a/dashboard/confirm",
        json!({ "confirm": true, "previewSha256": sha_a }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{c_a}");
    let (st, d_a) = send_authed_api_request(
        port,
        api_token,
        Method::POST,
        "/api/bots/bot-dash-a/dashboard/decisions",
        json!({
            "decisionItems": [
                { "itemId": "dec-open", "title": "open decision", "status": "open" },
                { "itemId": "dec-ok", "title": "approved decision", "reason": "owner agreed", "status": "resolved" },
                { "itemId": "dec-no", "title": "dismissed decision", "status": "dismissed" },
            ]
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{d_a}");
    let (st, draft_a) = send_authed_api_request(
        port,
        api_token,
        Method::POST,
        "/api/bots/bot-dash-a/dashboard/preview",
        json!({
            "goal": "draft goal",
            "milestones": [{ "milestoneId": "ms-draft", "title": "draft ms", "status": "planned" }],
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{draft_a}");

    let (st, p_b) = send_authed_api_request(
        port,
        api_token,
        Method::POST,
        "/api/bots/bot-dash-b/dashboard/preview",
        json!({
            "goal": "foreign secret goal",
            "milestones": [{ "milestoneId": "ms-b1", "title": "foreign ms", "status": "planned" }],
        }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p_b}");
    let sha_b = p_b["preview"]["previewSha256"].as_str().expect("sha_b");
    let (st, c_b) = send_authed_api_request(
        port,
        api_token,
        Method::POST,
        "/api/bots/bot-dash-b/dashboard/confirm",
        json!({ "confirm": true, "previewSha256": sha_b }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{c_b}");

    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open server db");
    let now = Utc::now().to_rfc3339();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at, archived_at) \
             VALUES ('proj-dash-p1', 'repo', 'Dash Project', 'dash-project', ?1, 1, ?2, ?2, NULL)",
            params![project_repo.display().to_string(), now],
        )?;
        Ok(())
    })
    .expect("seed project without bot capability");

    for (room_id, content, should_revoke_first) in [
        ("room-dash-confirmed", "DASH_CONFIRMED_CHECK", false),
        ("room-dash-revoked", "DASH_REVOKED_CHECK", true),
    ] {
        if should_revoke_first {
            let (st, revoked) = send_authed_api_request(
                port,
                api_token,
                Method::POST,
                "/api/bots/bot-dash-a/dashboard/revoke",
                json!({}),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{revoked}");
        }
        let (st, created_room) = send_authed_api_request(
            port,
            api_token,
            Method::POST,
            "/api/rooms",
            json!({
                "roomId": room_id,
                "name": room_id,
                "mode": "pipeline",
                "memberBotIds": ["bot-dash-a"]
            }),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{created_room}");

        let (st, sent) = send_authed_api_request(
            port,
            api_token,
            Method::POST,
            &format!("/api/rooms/{room_id}/messages"),
            json!({ "content": content }),
        )
        .await;
        assert!(
            st == StatusCode::OK || st == StatusCode::CREATED || st == StatusCode::ACCEPTED,
            "send room message failed ({st}): {sent}"
        );

        let completed = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (get_st, room) = send_authed_api_request(
                    port,
                    api_token,
                    Method::GET,
                    &format!("/api/rooms/{room_id}"),
                    Value::Null,
                )
                .await;
                assert_eq!(get_st, StatusCode::OK, "{room}");
                if room["state"].as_str() == Some("COMPLETED") {
                    return room;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("room {room_id} did not complete in time"));
        assert_eq!(completed["state"], "COMPLETED");
    }

    let raw_audit = fs::read_to_string(data_dir.join(READONLY_BRIEF_AUDIT_LOG_FILE))
        .expect("read readonly-brief-audit.jsonl");
    let entries: Vec<Value> = raw_audit
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("parse audit line"))
        .collect();
    assert_eq!(entries.len(), 1, "{entries:?}");

    let first_calls = entries[0]["calls"].as_array().expect("first calls");
    assert_eq!(first_calls.len(), 3, "{entries:?}");
    assert_eq!(first_calls[0]["toolName"], TOOL_GET_BOT_DASHBOARD);
    assert_eq!(first_calls[0]["outcome"], "invalid_arguments");
    assert_eq!(first_calls[0]["projectId"], Value::Null);
    assert_eq!(first_calls[1]["toolName"], TOOL_GET_BOT_DASHBOARD);
    assert_eq!(first_calls[1]["outcome"], "ok");
    assert_eq!(first_calls[1]["projectId"], Value::Null);
    assert_eq!(first_calls[1]["sourceStatuses"]["dashboard"], "ok");
    assert_eq!(first_calls[2]["toolName"], TOOL_GET_PROJECT_BRIEF);
    assert_eq!(first_calls[2]["outcome"], "project_not_readable");
    assert_eq!(first_calls[2]["projectId"], "proj-dash-p1");

    drop(server);
    let _ = fs::remove_dir_all(&root);
}
