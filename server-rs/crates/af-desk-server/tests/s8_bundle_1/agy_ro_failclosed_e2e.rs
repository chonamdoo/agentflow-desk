#![forbid(unsafe_code)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use af_desk_db::DeskDb;
use af_desk_server::{
    config::{Config, HostMode},
    server::{RunningServer, spawn_server_with_isolated_discovery},
};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "agy-ro-failclosed-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(10);

struct Fx {
    srv: RunningServer,
    root: PathBuf,
}

impl Fx {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-agy-ro-e2e-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let lock = root.join("lock");
        let repo = root.join("repo");
        let home = root.join("home");
        let discovery_bin = root.join("discovery-bin");
        for dir in [&data, &lock, &repo, &home, &discovery_bin] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        for name in ["agy", "claude", "codex"] {
            write_escape_trap(
                &discovery_bin.join(name),
                &root.join(format!("escape-{name}")),
            );
        }
        fs::write(repo.join("README.md"), "# Test Repo\n").expect("write readme");
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock,
            data_dir: Some(data),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "agy-ro-test".into(),
            instance_id: "agy-ro-test".into(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(cfg, home, discovery_bin, true)
            .await
            .expect("spawn server");
        let cli = root.join("fake-agy-acp.sh");
        write_fake_acp_cli(&cli, &root);
        srv.set_test_provider_bin(Some(cli));
        let fx = Self { srv, root };
        let (st, proj) = fx
            .req(
                Method::POST,
                "/api/projects",
                Some(json!({
                    "id": "proj-fc",
                    "name": "FailClosedProj",
                    "path": repo.display().to_string()
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{proj}");
        fx
    }

    fn db(&self) -> DeskDb {
        let migrations = af_desk_db::test_support::migrations_dir();
        DeskDb::open(&self.root.join("data/agentflow.db"), Some(&migrations)).expect("db")
    }

    fn calls(&self) -> u32 {
        fs::read_to_string(self.root.join("count"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0)
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let io = TokioIo::new(
            TcpStream::connect(("127.0.0.1", self.srv.port()))
                .await
                .expect("tcp connect"),
        );
        let (mut tx, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("http1 handshake");
        tokio::spawn(conn);
        let bytes = body.map(|v| Bytes::from(v.to_string())).unwrap_or_default();
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.srv.port()))
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(bytes))
            .expect("build request");
        let resp = tx.send_request(req).await.expect("send request");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let json = serde_json::from_slice(&raw).unwrap_or_else(|_| json!({}));
        (status, json)
    }

    fn assert_no_real_provider_ran(&self) {
        for name in ["claude", "codex", "agy"] {
            assert!(
                !self.root.join(format!("escape-{name}")).exists(),
                "{name} was resolved from the isolated PATH instead of the test provider override"
            );
        }
    }

    async fn finish(self) {
        self.assert_no_real_provider_ran();
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

fn write_escape_trap(path: &Path, marker: &Path) {
    fs::write(
        path,
        format!("#!/bin/sh\n: > '{}'\nexit 1\n", marker.display()),
    )
    .expect("write escape trap");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod escape trap");
}

fn write_fake_acp_cli(path: &Path, root: &Path) {
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
ROOT='{}'
COUNT_FILE="$ROOT/count"
N=$(cat "$COUNT_FILE" 2>/dev/null || echo 0)
N=$((N + 1))
printf '%s\n' "$N" > "$COUNT_FILE"
printf '%s\n' "$@" > "$ROOT/call-$N.argv"
if [ "${{1:-}}" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
        ;;
      *'"method":"session/new"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"acp-fc-1","modes":{{"availableModes":[{{"id":"code","name":"Code"}},{{"id":"plan","name":"Plan"}}]}},"configOptions":[{{"id":"mode","type":"select","options":[{{"value":"code"}},{{"value":"plan"}}]}}]}}}}\n' "$id"
        ;;
      *'"method":"session/set_mode"'*|*'"method":"session/set_model"'*|*'"method":"session/set_config_option"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
        ;;
      *'"method":"session/prompt"'*)
        printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"acp-fc-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"AGY_WRITE_OK"}}}}}}}}\n'
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
        ;;
    esac
  done
  exit 0
fi
printf '{{"type":"result","result":"NON_AGY_OK"}}\n'
"#,
        root.display()
    );
    fs::write(path, script).expect("write fake acp");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake acp");
}

fn assert_agy_ro_refused(st: StatusCode, body: &Value, ctx: &str) {
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{ctx}: {body}");
    assert_eq!(
        body["error"]["code"], "capability_unavailable",
        "{ctx}: {body}"
    );
    assert_eq!(
        body["error"]["capability"], "providers.agy_read_only",
        "{ctx}: {body}"
    );
}

#[tokio::test]
async fn snapshot_reports_agy_read_only_unavailable_and_runner_capability_false() {
    let fx = Fx::start().await;
    let (st, snap) = fx.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["providers.agy_read_only"]["state"],
        "unavailable"
    );
    assert_eq!(
        snap["capabilities"]["items"]["providers.agy_read_only"]["reason"],
        "disabled"
    );
    let providers = snap["runner"]["providers"]
        .as_array()
        .expect("runner.providers");
    let agy = providers
        .iter()
        .find(|p| p["id"] == "agy")
        .expect("agy descriptor");
    assert_eq!(agy["capabilities"]["readOnly"], false);
    assert_eq!(agy["capabilities"]["planMode"], false);
    assert_eq!(agy["capabilities"]["compact"], true);
    for ro_provider in ["claude", "codex"] {
        let p = providers
            .iter()
            .find(|p| p["id"] == ro_provider)
            .expect("provider descriptor");
        assert_eq!(p["capabilities"]["readOnly"], true, "{ro_provider}: {p}");
        assert_eq!(p["capabilities"]["planMode"], false, "{ro_provider}: {p}");
        assert_eq!(p["capabilities"]["compact"], true, "{ro_provider}: {p}");
    }
    fx.finish().await;
}

#[tokio::test]
async fn agy_read_only_and_unattended_paths_fail_closed_with_zero_spawn_and_zero_fallback() {
    let fx = Fx::start().await;

    for (label, body) in [
        (
            "settings orchestrator agy",
            json!({ "providers": { "orchestrator": { "provider": "agy" } } }),
        ),
        (
            "settings pm agy",
            json!({ "providers": { "pm": { "provider": "agy" } } }),
        ),
        (
            "settings default agy + read_only autonomy",
            json!({
                "providers": { "default": "agy" },
                "autonomy": { "default": "read_only" }
            }),
        ),
    ] {
        let (st, resp) = fx.req(Method::PATCH, "/api/settings", Some(body)).await;
        assert_agy_ro_refused(st, &resp, label);
    }

    let (st, orch_resp) = fx
        .req(
            Method::POST,
            "/api/orchestration/orchestrator/start-fresh",
            Some(json!({ "provider": "agy" })),
        )
        .await;
    assert_agy_ro_refused(st, &orch_resp, "orchestrator start-fresh");

    let (st, pm_resp) = fx
        .req(
            Method::POST,
            "/api/orchestration/projects/proj-fc/pm/start-fresh",
            Some(json!({ "provider": "agy" })),
        )
        .await;
    assert_agy_ro_refused(st, &pm_resp, "pm start-fresh");

    for (label, body) in [
        (
            "role orchestrator",
            json!({ "role": "orchestrator", "provider": "agy" }),
        ),
        (
            "role pm",
            json!({ "role": "pm", "projectId": "proj-fc", "provider": "agy" }),
        ),
        (
            "implicit project pm",
            json!({ "projectId": "proj-fc", "provider": "agy" }),
        ),
        (
            "worker read_only autonomy",
            json!({ "role": "worker", "provider": "agy", "autonomy": "read_only" }),
        ),
        (
            "worker planMode true",
            json!({ "role": "worker", "provider": "agy", "planMode": true }),
        ),
        (
            "unattended scheduled read-only",
            json!({
                "role": "worker",
                "provider": "agy",
                "autonomy": "read_only",
                "startedBy": { "kind": "schedule" }
            }),
        ),
        (
            "antigravity alias read_only",
            json!({ "role": "worker", "provider": "antigravity", "autonomy": "read_only" }),
        ),
    ] {
        let (st, resp) = fx.req(Method::POST, "/api/sessions", Some(body)).await;
        assert_agy_ro_refused(st, &resp, label);
    }

    let db_before_invalid_roles = fx.db();
    let seq_before_invalid_roles = db_before_invalid_roles.head_seq().expect("head seq");
    for (label, body) in [
        (
            "role explorer",
            json!({ "role": "explorer", "provider": "agy" }),
        ),
        (
            "role researcher",
            json!({ "role": "researcher", "provider": "agy" }),
        ),
        (
            "role readonly",
            json!({ "role": "readonly", "provider": "agy" }),
        ),
        (
            "role read-only",
            json!({ "role": "read-only", "provider": "agy" }),
        ),
    ] {
        let (st, resp) = fx.req(Method::POST, "/api/sessions", Some(body)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{label}: {resp}");
        assert_eq!(
            resp["error"]["code"], "invalid_session_role",
            "{label}: {resp}"
        );
    }
    assert_eq!(
        db_before_invalid_roles
            .head_seq()
            .expect("head seq after invalid roles"),
        seq_before_invalid_roles,
        "non-canonical session roles must not write to DB"
    );
    assert_eq!(
        fx.calls(),
        0,
        "non-canonical session roles must not spawn provider"
    );

    let db = fx.db();
    for (idx, body) in [
        json!({ "role": "orchestrator", "provider": "agy", "cwd": fx.root.join("repo").display().to_string() }),
        json!({ "role": "pm", "projectId": "proj-fc", "provider": "agy", "cwd": fx.root.join("repo").display().to_string() }),
        json!({ "role": "worker", "provider": "agy", "autonomy": "read_only", "cwd": fx.root.join("repo").display().to_string() }),
    ]
    .into_iter()
    .enumerate()
    {
        let (legacy, _) = db.create_session(&body, af_desk_db::UsageInitiatorKind::Unknown).expect("seed legacy session");
        let (st, msg) = fx
            .req(
                Method::POST,
                &format!("/api/sessions/{}/messages", legacy.id),
                Some(json!({ "text": "hello" })),
            )
            .await;
        assert_agy_ro_refused(st, &msg, &format!("legacy session message {idx}"));
        let (status, refused) = fx.req(
            Method::POST,
            &format!("/api/sessions/{}/messages", legacy.id),
            Some(json!({"input":{"clientMessageId":"file-only","attachments":[
                {"name":"eight.txt","mimeType":"text/plain","dataBase64":"YWJjZGVmZ2g="}
            ]}})),
        ).await;
        assert_agy_ro_refused(status, &refused, "read-only attachment");
        let legacy_hash = af_desk_db::write::sha256_lower_hex(legacy.id.as_bytes());
        assert!(
            !fx.root
                .join("data/chat-attachments/sessions-v2")
                .join(&legacy_hash)
                .exists()
        );
        assert!(
            af_desk_server::chat_attachments::session_attachments_dir_if_exists(
                &fx.root.join("data"),
                &legacy.id
            )
            .is_none()
        );
        assert!(db.list_items(&legacy.id).unwrap().is_empty());
        for fork_body in [json!({}), json!({ "autonomy": "not-a-level" })] {
            let (st, forked) = fx
                .req(
                    Method::POST,
                    &format!("/api/sessions/{}/fork", legacy.id),
                    Some(fork_body.clone()),
                )
                .await;
            assert_agy_ro_refused(
                st,
                &forked,
                &format!("legacy session fork {idx} {fork_body}"),
            );
        }
        let (st, rec) = fx
            .req(
                Method::POST,
                &format!("/api/sessions/{}/resume-recovery", legacy.id),
                Some(json!({})),
            )
            .await;
        assert_agy_ro_refused(st, &rec, &format!("legacy session recovery {idx}"));
    }

    let (legacy_q_sess, _) = db
        .create_session(
            &json!({
                "role": "pm",
                "projectId": "proj-fc",
                "provider": "agy",
                "cwd": fx.root.join("repo").display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("seed legacy queued session");
    let (queued_msg, _) = db
        .enqueue_session_message_with_sender(
            &legacy_q_sess.id,
            &json!({ "text": "queued check" }),
            None,
            &[],
            None,
            None,
        )
        .expect("enqueue message");
    let queued_id = queued_msg.id;
    let (st, send_now_resp) = fx
        .req(
            Method::POST,
            &format!(
                "/api/sessions/{}/queue/{queued_id}/send-now",
                legacy_q_sess.id
            ),
            Some(json!({})),
        )
        .await;
    assert_agy_ro_refused(st, &send_now_resp, "legacy session queue send-now");
    let still_queued = db
        .peek_queued_message(&legacy_q_sess.id, &queued_id)
        .expect("queued message must remain intact in DB");
    assert_eq!(still_queued.id, queued_id);

    let before_empty_role = db
        .list_sessions(Some("proj-fc"), None, None, false)
        .expect("list proj-fc sessions")
        .len();
    let (st, empty_role_resp) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": "proj-fc",
                "provider": "agy",
                "role": ""
            })),
        )
        .await;
    assert_agy_ro_refused(st, &empty_role_resp, "empty role project session");
    let after_empty_role = db
        .list_sessions(Some("proj-fc"), None, None, false)
        .expect("list proj-fc sessions after")
        .len();
    assert_eq!(
        after_empty_role, before_empty_role,
        "empty role refusal must not mutate DB"
    );

    let (st, writable_sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "role": "worker",
                "provider": "agy",
                "autonomy": "supervised",
                "cwd": fx.root.join("repo").display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{writable_sess}");
    let (status, scheduled) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "role": "worker", "provider": "agy", "autonomy": "supervised",
                "startedBy": { "kind": "schedule" }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{scheduled}");
    assert_eq!(scheduled["session"]["autonomy"], "supervised");
    let writable_sid = writable_sess["session"]["id"].as_str().expect("sid");
    for (label, patch) in [
        (
            "patch autonomy read_only",
            json!({ "autonomy": "read_only" }),
        ),
        ("patch planMode true", json!({ "planMode": true })),
    ] {
        let (st, resp) = fx
            .req(
                Method::PATCH,
                &format!("/api/sessions/{writable_sid}"),
                Some(patch),
            )
            .await;
        assert_agy_ro_refused(st, &resp, label);
    }

    let (read_only_chat, _) = db
        .create_session(
            &json!({
                "role": "worker",
                "provider": "claude",
                "autonomy": "read_only",
                "cwd": fx.root.join("repo").display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("seed read-only chat");
    for patch in [
        json!({ "provider": "agy" }),
        json!({ "provider": "agy", "autonomy": "not-a-level" }),
    ] {
        let (st, resp) = fx
            .req(
                Method::PATCH,
                &format!("/api/sessions/{}", read_only_chat.id),
                Some(patch.clone()),
            )
            .await;
        assert_agy_ro_refused(st, &resp, &format!("read-only chat {patch}"));
        let kept = db.get_session(&read_only_chat.id).expect("read chat");
        assert_eq!(
            (kept.provider.as_str(), kept.autonomy.as_str()),
            ("claude", "read_only")
        );
    }

    let (st, ro_bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy-ro",
                "slug": "bot-agy-ro",
                "displayName": "AGY RO Bot",
                "role": "researcher",
                "agentHarness": "agy",
                "model": "gemini-4-neon"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ro_bot}");
    let (st, bm) = fx
        .req(
            Method::POST,
            "/api/bots/bot-agy-ro/messages",
            Some(json!({ "content": "check" })),
        )
        .await;
    assert_agy_ro_refused(st, &bm, "read-only bot message");
    let (st, br) = fx
        .req(
            Method::POST,
            "/api/bots/bot-agy-ro/runs",
            Some(json!({ "prompt": "check" })),
        )
        .await;
    assert_agy_ro_refused(st, &br, "read-only bot run");
    let (st, brt) = fx
        .req(
            Method::POST,
            "/api/bots/bot-agy-ro/routines",
            Some(json!({
                "routineId": "rt-ro-agy",
                "name": "RO Routine",
                "prompt": "check",
                "scheduleType": "interval",
                "intervalSeconds": 3600
            })),
        )
        .await;
    assert_agy_ro_refused(st, &brt, "read-only bot routine");

    let (st, ww_bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy-ww",
                "slug": "bot-agy-ww",
                "displayName": "AGY WW Bot",
                "role": "engineer",
                "agentHarness": "agy",
                "model": "gemini-4-neon",
                "writeMode": "workspace_write"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ww_bot}");
    let (st, dd) = fx
        .req(
            Method::POST,
            "/api/bots/bot-agy-ww/messages",
            Some(json!({ "content": "deep drill", "deepDrill": true })),
        )
        .await;
    assert_agy_ro_refused(st, &dd, "workspace_write bot deepDrill");
    let (st, dd_mode) = fx
        .req(
            Method::POST,
            "/api/bots/bot-agy-ww/messages",
            Some(json!({ "content": "rewrite mode", "executionMode": "rewrite_and_execute" })),
        )
        .await;
    assert_agy_ro_refused(st, &dd_mode, "workspace_write bot executionMode");
    let (st, ww_thread) = fx
        .req(Method::GET, "/api/bots/bot-agy-ww/messages", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        ww_thread["messages"].as_array().expect("messages").len(),
        0,
        "refused bot messages must not write to DB: {ww_thread}"
    );

    for (bid, extra) in [
        (
            "bot-agy-dd-mode",
            json!({ "executionMode": "rewrite_and_execute" }),
        ),
        ("deep-drill", json!({ "executionMode": "single_pass" })),
    ] {
        let mut create_body = json!({
            "botId": bid,
            "slug": bid,
            "displayName": bid,
            "role": "engineer",
            "agentHarness": "agy",
            "model": "gemini-4-neon",
            "writeMode": "workspace_write"
        });
        create_body
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let (st, created) = fx.req(Method::POST, "/api/bots", Some(create_body)).await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        let (st, msg_resp) = fx
            .req(
                Method::POST,
                &format!("/api/bots/{bid}/messages"),
                Some(json!({ "content": "check deep drill bot" })),
            )
            .await;
        assert_agy_ro_refused(st, &msg_resp, &format!("deep drill bot {bid}"));
        let (st, thread) = fx
            .req(Method::GET, &format!("/api/bots/{bid}/messages"), None)
            .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(thread["messages"].as_array().expect("messages").len(), 0);
    }
    let (st, w_rt) = fx
        .req(
            Method::POST,
            "/api/bots/bot-agy-ww/routines",
            Some(json!({
                "routineId": "rt-ww-agy",
                "name": "WW Routine",
                "prompt": "run unattended",
                "scheduleType": "interval",
                "intervalSeconds": 3600
            })),
        )
        .await;
    assert_agy_ro_refused(st, &w_rt, "workspace_write bot routine");

    let (st, room_auto) = fx
        .req(
            Method::POST,
            "/api/bots/rooms",
            Some(json!({
                "roomId": "room-agy-autorun",
                "name": "AGY AutoRun Room",
                "mode": "pipeline",
                "memberBotIds": ["bot-agy-ww"],
                "starterPrompt": "start immediately",
                "autoRun": true
            })),
        )
        .await;
    assert_agy_ro_refused(st, &room_auto, "room create with starterPrompt+autoRun");
    let (st_missing, _) = fx
        .req(Method::GET, "/api/bots/rooms/room-agy-autorun", None)
        .await;
    assert_eq!(
        st_missing,
        StatusCode::NOT_FOUND,
        "refused room autoRun must not persist room in DB"
    );

    let (st, room) = fx
        .req(
            Method::POST,
            "/api/bots/rooms",
            Some(json!({
                "roomId": "room-agy-ro",
                "name": "AGY Room",
                "mode": "pipeline",
                "memberBotIds": ["bot-agy-ww"]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{room}");
    let (st, rm) = fx
        .req(
            Method::POST,
            "/api/bots/rooms/room-agy-ro/messages",
            Some(json!({ "content": "untargeted pipeline pass" })),
        )
        .await;
    assert_agy_ro_refused(st, &rm, "untargeted room message");
    let (st, adv) = fx
        .req(
            Method::POST,
            "/api/bots/rooms/room-agy-ro/advance",
            Some(json!({})),
        )
        .await;
    assert_agy_ro_refused(st, &adv, "room advance");

    assert_eq!(fx.calls(), 0, "fail-closed paths must invoke 0 CLI spawns");
    fx.finish().await;
}

#[tokio::test]
async fn agy_write_worker_session_and_workspace_write_bot_succeed() {
    let fx = Fx::start().await;

    let (st, sess) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "role": "worker",
                "provider": "agy",
                "autonomy": "supervised",
                "cwd": fx.root.join("repo").display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["session"]["id"].as_str().expect("sid").to_string();

    let (st, msg) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "implement write worker task" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg}");

    let detail = tokio::time::timeout(TIMEOUT, async {
        loop {
            let (st, d) = fx
                .req(Method::GET, &format!("/api/sessions/{sid}"), None)
                .await;
            assert_eq!(st, StatusCode::OK, "{d}");
            if d["session"]["status"] == "idle"
                && d["turns"]
                    .as_array()
                    .is_some_and(|t| t.iter().any(|x| x["status"] == "completed"))
            {
                return d;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("agy write worker turn completed");
    let items_str = detail["items"].to_string();
    assert!(items_str.contains("AGY_WRITE_OK"), "{items_str}");
    assert_eq!(detail["session"]["provider"], "agy");

    let (st, ww_bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy-write-ok",
                "slug": "bot-agy-write-ok",
                "displayName": "AGY Write OK",
                "role": "engineer",
                "agentHarness": "agy",
                "model": "gemini-4-neon",
                "writeMode": "workspace_write"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ww_bot}");
    let (st, sent) = fx
        .req(
            Method::POST,
            "/api/bots/bot-agy-write-ok/messages",
            Some(json!({ "content": "direct workspace write task" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("assistant msgId")
        .to_string();

    let mut last_thread = Value::Null;
    let done_bot = tokio::time::timeout(TIMEOUT, async {
        loop {
            let (st, thread) = fx
                .req(Method::GET, "/api/bots/bot-agy-write-ok/messages", None)
                .await;
            assert_eq!(st, StatusCode::OK, "{thread}");
            if let Some(m) = thread["messages"]
                .as_array()
                .and_then(|arr| arr.iter().find(|x| x["messageId"] == msg_id))
                && m["content"].as_str().is_some_and(|c| c != "생각 중…")
            {
                return m.clone();
            }
            last_thread = thread;
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("agy workspace_write bot completed; last={last_thread}"));
    assert_eq!(done_bot["content"], "AGY_WRITE_OK");
    assert!(fx.calls() >= 2);
    fx.finish().await;
}

#[tokio::test]
async fn agy_write_bot_bound_to_a_repository_is_refused_with_repo_copy_and_zero_spawn() {
    let fx = Fx::start().await;
    let git_repo = fx.root.join("git-repo");
    fs::create_dir_all(git_repo.join(".git/objects")).expect("git repo");
    let (st, proj) = fx
        .req(
            Method::POST,
            "/api/projects",
            Some(json!({
                "id": "proj-git",
                "name": "GitProj",
                "path": git_repo.display().to_string()
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");

    let (st, bot) = fx
        .req(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-agy-git",
                "slug": "bot-agy-git",
                "displayName": "AGY Git Bot",
                "role": "engineer",
                "agentHarness": "agy",
                "model": "gemini-4-neon",
                "writeMode": "workspace_write",
                "projectId": "proj-git"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");
    assert_eq!(
        bot["bot"]["effectiveWriteScope"],
        json!({
            "direct": {
                "mode": "unavailable",
                "reason": "repo_tree",
                "blockedBy": "providers.agy_read_only"
            }
        })
    );

    for (label, path, body) in [
        (
            "direct message",
            "/api/bots/bot-agy-git/messages",
            json!({ "content": "edit a file" }),
        ),
        (
            "direct run",
            "/api/bots/bot-agy-git/runs",
            json!({ "prompt": "edit a file" }),
        ),
    ] {
        let (st, resp) = fx.req(Method::POST, path, Some(body)).await;
        assert_agy_ro_refused(st, &resp, label);
        let message = resp["error"]["message"].as_str().unwrap_or_default();
        assert!(
            message.contains("Bot turns inside a project repository run read-only"),
            "{label}: {message}"
        );
        assert!(
            !message.contains("ACP permission locks"),
            "{label}: the repository copy replaces the generic copy: {message}"
        );
    }
    let (st, thread) = fx
        .req(Method::GET, "/api/bots/bot-agy-git/messages", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{thread}");
    assert_eq!(
        thread["messages"].as_array().expect("messages").len(),
        0,
        "refused turns must not write to the thread: {thread}"
    );
    assert_eq!(fx.calls(), 0, "refused turns must spawn no process");
    fx.finish().await;
}

#[tokio::test]
async fn patch_settings_validates_opt_in_keys_and_rejects_parent_bypasses_over_http() {
    let fx = Fx::start().await;

    let (st, initial) = fx.req(Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK, "{initial}");
    assert!(initial.pointer("/lsp/enabled").is_none(), "{initial}");
    assert!(
        initial.pointer("/bots/memoryRestoreReview").is_none(),
        "{initial}"
    );
    assert!(
        initial.pointer("/providers/multiAccountLogin").is_none(),
        "{initial}"
    );

    let (st, enabled) = fx
        .req(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "lsp": { "enabled": true, "bridgeEnabled": false, "directDownload": false },
                "sessions": { "conversationQuote": true, "approvedRecall": false },
                "bots": { "memoryRestoreReview": true },
                "providers": { "multiAccountLogin": false, "claudeForceLivePreflight": false }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{enabled}");
    assert_eq!(enabled["lsp"]["enabled"], json!(true));
    assert_eq!(enabled["lsp"]["bridgeEnabled"], json!(false));
    assert_eq!(enabled["lsp"]["directDownload"], json!(false));
    assert_eq!(enabled["sessions"]["conversationQuote"], json!(true));
    assert_eq!(enabled["sessions"]["approvedRecall"], json!(false));
    assert_eq!(enabled["bots"]["memoryRestoreReview"], json!(true));
    assert_eq!(enabled["providers"]["multiAccountLogin"], json!(false));
    assert_eq!(
        enabled["providers"]["claudeForceLivePreflight"],
        json!(false)
    );

    for bad in [
        json!({ "lsp": null }),
        json!({ "sessions": null }),
        json!({ "bots": null }),
        json!({ "providers": null }),
        json!({ "lsp": { "enabled": "true" } }),
        json!({ "lsp": { "directDownload": null } }),
        json!({ "bots": { "memoryRestoreReview": 1 } }),
        json!({ "providers": { "claudeForceLivePreflight": "yes" } }),
    ] {
        let (st, err) = fx
            .req(Method::PATCH, "/api/settings", Some(bad.clone()))
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}: {err}");
        assert_eq!(
            err["error"]["code"], "invalid_settings_patch",
            "{bad}: {err}"
        );
    }

    let (st, after) = fx.req(Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK, "{after}");
    assert_eq!(after["lsp"]["enabled"], json!(true));
    assert_eq!(after["bots"]["memoryRestoreReview"], json!(true));
    assert_eq!(after["providers"]["multiAccountLogin"], json!(false));
    fx.finish().await;
}
