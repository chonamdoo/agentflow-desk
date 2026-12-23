#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_db::write::sha256_lower_hex;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_trust_anchors};
use af_skill_bundle::store::keys::VerifyingKey;
use af_skills_sync::TrustAnchors;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "skills-sync-e2e-token-0123456789abcdef";
const CHANNEL: &str = "stable";
static SEQ: AtomicU64 = AtomicU64::new(0);

fn desk_skills() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
        let output = Command::new(cargo)
            .args([
                "build",
                "-p",
                "af-skills-mcp",
                "--bin",
                "desk-skills",
                "--message-format=json",
            ])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("cargo build desk-skills");
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == "desk-skills")
            .find_map(|m| m["executable"].as_str().map(PathBuf::from))
            .expect("desk-skills executable")
    })
}

fn cli(args: &[&str]) {
    let output = Command::new(desk_skills())
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .expect("run desk-skills");
    assert!(
        output.status.success(),
        "desk-skills {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn s(path: &Path) -> &str {
    path.to_str().expect("utf-8")
}

const FAKE_AF: &str = r#"#!/bin/sh
dir=$(dirname "$0")
if [ "$1" = "state-root" ]; then
  printf '{"resolved":"%s/state-root"}\n' "$dir"
  exit 0
fi
{
  printf 'ARGV %s\n' "$*"
  printf 'HUMAN=%s\n' "${AF_HUMAN_SURFACE:-unset}"
  printf 'ROOT=%s\n' "$AGENT_FLOW_STATE_ROOT"
} >> "$dir/calls.log"
case "$3" in
  put)
    if [ -f "$dir/fail-put" ]; then
      printf '{"status":"refused","errors":[{"code":"refused","message":"hand-placed - never overwritten"}]}\n'
      exit 2
    fi
    mkdir -p "$dir/applied"
    rm -rf "$dir/applied/$4"
    cp -R "$6" "$dir/applied/$4"
    cp "$8" "$dir/applied/$4.signature.json"
    printf '{"change":"skill_user","verb":"put","name":"%s","status":"put"}\n' "$4"
    ;;
  remove)
    rm -rf "$dir/applied/$4"
    printf '{"change":"skill_user","verb":"remove","name":"%s","status":"removed"}\n' "$4"
    ;;
  trust-key)
    cp "$5" "$dir/trusted.pub"
    printf '{"change":"skill_user","verb":"trust-key add","status":"added"}\n'
    ;;
esac
"#;

struct Env {
    root: PathBuf,
    home: PathBuf,
    store: PathBuf,
    fake: PathBuf,
    private_key: PathBuf,
    public: VerifyingKey,
}

impl Env {
    fn new(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "af-desk-skills-sync-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        let fake_dir = root.join("fake");
        fs::create_dir_all(&home).expect("home");
        fs::create_dir_all(&fake_dir).expect("fake dir");
        let fake = fake_dir.join("af");
        fs::write(&fake, FAKE_AF).expect("fake af");
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::write(
            home.join("tools.lock.json"),
            json!({"schema": 1, "af": {"path": s(&fake)}}).to_string(),
        )
        .expect("tools.lock.json");
        let private_key = root.join("dev.key");
        let public_file = root.join("dev.pub");
        cli(&[
            "key",
            "generate",
            "--out-private",
            s(&private_key),
            "--out-public",
            s(&public_file),
        ]);
        Self {
            store: root.join("store"),
            public: VerifyingKey::read(&public_file).expect("public key"),
            root,
            home,
            fake,
            private_key,
        }
    }

    fn fake_dir(&self) -> &Path {
        self.fake.parent().expect("fake dir")
    }

    fn calls_log(&self) -> String {
        fs::read_to_string(self.fake_dir().join("calls.log")).unwrap_or_default()
    }

    fn publish(&self, name: &str, version: &str, body: &str) {
        let dir = self.root.join(format!("src-{name}-{version}")).join(name);
        fs::create_dir_all(&dir).expect("skill dir");
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Skill {name} for e2e\n---\n# {name} {version}\n{body}\n"),
        )
        .expect("SKILL.md");
        cli(&[
            "release",
            "add",
            "--store",
            s(&self.store),
            "--from",
            s(&dir),
            "--version",
            version,
        ]);
        cli(&[
            "release",
            "sign",
            "--store",
            s(&self.store),
            "--skill",
            name,
            "--version",
            version,
            "--key",
            s(&self.private_key),
        ]);
    }

    fn activate(&self, spec: &str, expect: u64) {
        cli(&[
            "channel",
            "set",
            "--store",
            s(&self.store),
            "--channel",
            CHANNEL,
            "--set",
            spec,
            "--expect-revision",
            &expect.to_string(),
            "--key",
            s(&self.private_key),
        ]);
    }

    fn write_config(&self) {
        let config = json!({
            "transport": "stdio",
            "command": s(desk_skills()),
            "args": ["--store", s(&self.store), "--channel", CHANNEL],
            "channel": CHANNEL,
        });
        fs::write(self.home.join("skills-sync.json"), config.to_string()).expect("config");
    }

    async fn start(&self) -> RunningServer {
        let lock_home = self.root.join("lock");
        fs::create_dir_all(&lock_home).expect("lock home");
        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(self.home.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.0.0-test".to_string(),
            instance_id: "skills-sync-e2e".to_string(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        spawn_server_with_trust_anchors(
            config,
            None,
            TrustAnchors::from_keys(vec![self.public.clone()]),
        )
        .await
        .expect("spawn server")
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn http(port: u16, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    http_as(port, TOKEN, method, path, body).await
}

async fn http_as(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|value| serde_json::to_vec(&value).expect("body"))
        .unwrap_or_default();
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("request");
    let response = sender.send_request(request).await.expect("send");
    let status = response.status();
    let raw = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn wait_for_status(port: u16, mut done: impl FnMut(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let (status, body) = http(port, Method::GET, "/api/skills/sync/status", None).await;
        assert_eq!(status, StatusCode::OK);
        if done(&body) {
            return body;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for status: {body}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn the_startup_sync_puts_each_release_through_the_invoker_as_a_non_human_call() {
    let env = Env::new("startup");
    env.publish("alpha", "1.0.0", "a");
    env.activate("alpha@1.0.0", 0);
    env.write_config();
    let server = env.start().await;
    let port = server.port();

    let status = wait_for_status(port, |body| {
        body["applied"].as_array().is_some_and(|a| !a.is_empty())
    })
    .await;

    assert_eq!(status["enabled"], true);
    assert_eq!(status["state"], "ok");
    assert_eq!(status["channel"], CHANNEL);
    assert_eq!(status["lastAcceptedRevision"], 1);
    assert_eq!(status["applied"][0]["name"], "alpha");
    assert_eq!(status["applied"][0]["release"], "alpha@1.0.0");
    assert_eq!(status["rejected"], json!([]));
    let log = env.calls_log();
    let release_dir = env.home.join("skills-cache/releases/alpha/1.0.0");
    let release_envelope = env.home.join("skills-cache/releases/alpha/1.0.0.json");
    assert!(
        log.contains(&format!(
            "ARGV skill user put alpha --from {} --signature {}",
            release_dir.display(),
            release_envelope.display()
        )),
        "{log}"
    );
    assert!(
        log.contains("HUMAN=unset"),
        "a background sync is not a human surface: {log}"
    );
    assert!(log.contains(&format!("ROOT={}/state-root", env.fake_dir().display())));
    assert!(env.fake_dir().join("applied/alpha/SKILL.md").is_file());
    let audit = fs::read_to_string(env.home.join("af-calls.jsonl")).expect("af-calls.jsonl");
    let entry: Value = audit
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|entry| {
            entry["argv"][0] == "skill" && entry["argv"][1] == "user" && entry["argv"][2] == "put"
        })
        .expect("audited put");
    assert_eq!(entry["human"], false);
    assert_eq!(entry["kind"], "write");
    server.shutdown().await;
}

#[tokio::test]
async fn without_a_config_the_server_starts_normally_and_the_sync_is_off() {
    let env = Env::new("off");
    let server = env.start().await;
    let port = server.port();

    let (health, _) = http(port, Method::GET, "/api/health", None).await;
    let (status_code, status) = http(port, Method::GET, "/api/skills/sync/status", None).await;
    let (run_code, run) = http(port, Method::POST, "/api/skills/sync/run", None).await;

    assert_eq!(health, StatusCode::OK);
    assert_eq!(status_code, StatusCode::OK);
    assert_eq!(status["enabled"], false);
    assert_eq!(status["state"], "disabled");
    assert_eq!(run_code, StatusCode::CONFLICT);
    assert_eq!(run["error"]["code"], "sync_disabled");
    assert_eq!(env.calls_log(), "");
    assert!(!env.home.join("skills-cache").exists());
    server.shutdown().await;
}

#[tokio::test]
async fn a_failed_af_put_leaves_the_previous_release_visible_and_the_run_endpoint_retries() {
    let env = Env::new("put-fails");
    env.publish("alpha", "1.0.0", "a");
    env.publish("alpha", "1.1.0", "a2");
    env.activate("alpha@1.0.0", 0);
    env.write_config();
    let server = env.start().await;
    let port = server.port();
    wait_for_status(port, |body| body["state"] == "ok").await;

    env.activate("alpha@1.1.0", 1);
    fs::write(env.fake_dir().join("fail-put"), "").expect("marker");
    let (code, run) = http(port, Method::POST, "/api/skills/sync/run", None).await;

    assert_eq!(code, StatusCode::OK);
    assert_eq!(run["ran"], true);
    let status = &run["status"];
    assert_eq!(status["state"], "error");
    assert_eq!(status["applied"][0]["release"], "alpha@1.0.0");
    assert_eq!(status["rejected"][0]["release"], "alpha@1.1.0");
    assert!(
        status["rejected"][0]["reason"]
            .as_str()
            .expect("reason")
            .contains("hand-placed")
    );
    assert_eq!(status["lastAcceptedRevision"], 2);

    fs::remove_file(env.fake_dir().join("fail-put")).expect("remove marker");
    let (code, run) = http(port, Method::POST, "/api/skills/sync/run", None).await;

    assert_eq!(code, StatusCode::OK);
    assert_eq!(run["status"]["state"], "ok");
    assert_eq!(run["status"]["applied"][0]["release"], "alpha@1.1.0");
    assert_eq!(run["report"]["applied"], json!(["alpha@1.1.0"]));
    server.shutdown().await;
}

#[tokio::test]
async fn trust_key_registration_is_a_human_surface_call_limited_to_compiled_in_keys() {
    let env = Env::new("trust-key");
    let server = env.start().await;
    let port = server.port();
    let key_id = env.public.id();

    let (code, missing_human) = http(
        port,
        Method::POST,
        "/api/skills/sync/trust-key",
        Some(json!({"keyId": key_id})),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert_eq!(missing_human["error"]["code"], "human_required");
    let (code, unknown) = http(
        port,
        Method::POST,
        "/api/skills/sync/trust-key",
        Some(json!({"keyId": "0000000000000000", "human": true})),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert_eq!(unknown["error"]["code"], "unknown_key");
    assert_eq!(env.calls_log(), "", "refused requests never reach af");

    let (code, added) = http(
        port,
        Method::POST,
        "/api/skills/sync/trust-key",
        Some(json!({"keyId": key_id, "human": true})),
    )
    .await;

    assert_eq!(code, StatusCode::OK);
    assert_eq!(added["status"], "added");
    let log = env.calls_log();
    assert!(log.contains("ARGV skill user trust-key add "), "{log}");
    assert!(log.contains("HUMAN=1"), "{log}");
    assert_eq!(
        fs::read_to_string(env.fake_dir().join("trusted.pub")).expect("key file"),
        env.public.file_contents()
    );
    let audit = fs::read_to_string(env.home.join("af-calls.jsonl")).expect("audit");
    assert!(
        audit
            .lines()
            .any(|line| line.contains("trust-key") && line.contains("\"human\":true"))
    );
    server.shutdown().await;
}

fn pin_snapshot(db: &DeskDb) -> Vec<String> {
    db.with_conn(|conn| {
        let mut rows = Vec::new();
        for table in ["bot_skills", "bot_skill_catalog"] {
            let mut stmt =
                conn.prepare(&format!("SELECT * FROM {table} ORDER BY bot_id, skill_id"))?;
            let columns = stmt.column_count();
            let mapped = stmt.query_map([], |row| {
                let mut cells = Vec::new();
                for index in 0..columns {
                    cells.push(format!("{:?}", row.get_ref(index)?));
                }
                Ok(cells.join("|"))
            })?;
            for row in mapped {
                rows.push(format!("{table}:{}", row?));
            }
        }
        Ok(rows)
    })
    .expect("snapshot")
}

#[tokio::test]
async fn proposals_name_bots_with_an_older_owner_pin_and_never_touch_the_pins() {
    let env = Env::new("proposals");
    env.publish("alpha", "1.0.0", "a");
    env.publish("alpha", "1.1.0", "a2");
    env.activate("alpha@1.1.0", 0);
    env.write_config();
    let server = env.start().await;
    let port = server.port();
    wait_for_status(port, |body| body["state"] == "ok").await;

    let (code, bot) = http(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({"slug": "pin-bot", "displayName": "Pin Bot", "kind": "specialist", "role": "ops"})),
    )
    .await;
    assert_eq!(code, StatusCode::CREATED);
    let bot_id = bot["bot"]["botId"].as_str().expect("botId").to_string();
    let db_path = env.home.join("agentflow.db");
    let migrations = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&db_path, Some(&migrations)).expect("open db");
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let tree = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
             VALUES (?1, 'alpha', ?2, ?3, 'owner', 1)",
            params![bot_id, commit, tree],
        )?;
        conn.execute(
            "INSERT INTO bot_skill_catalog \
             (bot_id, skill_id, git_commit, tree_sha256, name, description, manifest_json, instructions_bytes, version, origin, pinned_by, pinned_at) \
             VALUES (?1, 'alpha', ?2, ?3, 'alpha', 'd', '{}', 10, '1.0.0', 'owner', 'owner', 1)",
            params![bot_id, commit, tree],
        )?;
        Ok(())
    })
    .expect("seed pins");
    let before = pin_snapshot(&db);

    let (code, body) = http(port, Method::GET, "/api/skills/sync/proposals", None).await;

    assert_eq!(code, StatusCode::OK);
    assert_eq!(body["channel"], CHANNEL);
    let proposals = body["proposals"].as_array().expect("proposals");
    assert_eq!(proposals.len(), 1, "{body}");
    assert_eq!(proposals[0]["botId"], bot_id.as_str());
    assert_eq!(proposals[0]["skill"], "alpha");
    assert_eq!(proposals[0]["pinnedVersion"], "1.0.0");
    assert_eq!(proposals[0]["availableVersion"], "1.1.0");
    assert_eq!(
        pin_snapshot(&db),
        before,
        "proposals never change a bot pin"
    );
    assert!(!env.calls_log().contains("pin"));
    server.shutdown().await;
}

#[tokio::test]
async fn scoped_phone_proposals_drop_only_the_bots_of_other_projects() {
    let env = Env::new("proposals-scope");
    env.publish("alpha", "1.0.0", "a");
    env.publish("alpha", "1.1.0", "a2");
    env.activate("alpha@1.1.0", 0);
    env.write_config();
    let server = env.start().await;
    let port = server.port();
    wait_for_status(port, |body| body["state"] == "ok").await;
    let devices: Vec<Value> = [
        ("cds_skills_open", json!([])),
        ("cds_skills_a", json!(["proj-a"])),
    ]
    .into_iter()
    .map(|(token, projects)| {
        json!({
            "id": format!("dev-{token}"),
            "tokenHash": sha256_lower_hex(token.as_bytes()),
            "label": token,
            "scope": "mobile:standard",
            "boundHost": format!("127.0.0.1:{port}"),
            "expiresAt": "2099-01-01T00:00:00Z",
            "projectIds": projects,
        })
    })
    .collect();
    fs::write(
        env.home.join("remote-access.json"),
        json!({ "devices": devices }).to_string(),
    )
    .expect("remote-access.json");

    let migrations = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&env.home.join("agentflow.db"), Some(&migrations)).expect("open db");
    let mut ids = Vec::new();
    for (slug, project) in [
        ("bot-of-a", Some("proj-a")),
        ("bot-of-b", Some("proj-b")),
        ("bot-of-none", None),
    ] {
        let (code, bot) = http(
            port,
            Method::POST,
            "/api/bots",
            Some(json!({"slug": slug, "displayName": slug, "kind": "specialist", "role": "ops"})),
        )
        .await;
        assert_eq!(code, StatusCode::CREATED);
        let bot_id = bot["bot"]["botId"].as_str().expect("botId").to_string();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET current_project_id = ?2 WHERE bot_id = ?1",
                params![bot_id, project],
            )?;
            conn.execute(
                "INSERT INTO bot_skill_catalog \
                 (bot_id, skill_id, git_commit, tree_sha256, name, description, manifest_json, instructions_bytes, version, origin, pinned_by, pinned_at) \
                 VALUES (?1, 'alpha', ?2, ?3, 'alpha', 'd', '{}', 10, '1.0.0', 'owner', 'owner', 1)",
                params![bot_id, "0".repeat(40), "0".repeat(64)],
            )?;
            conn.execute(
                "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
                 VALUES (?1, 'alpha', ?2, ?3, 'owner', 1)",
                params![bot_id, "0".repeat(40), "0".repeat(64)],
            )?;
            Ok(())
        })
        .expect("seed bot");
        ids.push(bot_id);
    }

    for (token, expected) in [
        (TOKEN, vec![&ids[0], &ids[1], &ids[2]]),
        ("cds_skills_open", vec![&ids[0], &ids[1], &ids[2]]),
        ("cds_skills_a", vec![&ids[0], &ids[2]]),
    ] {
        let (code, body) =
            http_as(port, token, Method::GET, "/api/skills/sync/proposals", None).await;
        assert_eq!(code, StatusCode::OK, "{token}: {body}");
        let mut seen: Vec<&str> = body["proposals"]
            .as_array()
            .expect("proposals")
            .iter()
            .filter_map(|row| row["botId"].as_str())
            .collect();
        seen.sort_unstable();
        let mut expected: Vec<&str> = expected.into_iter().map(String::as_str).collect();
        expected.sort_unstable();
        assert_eq!(seen, expected, "{token}");
        let (code, _) = http_as(port, token, Method::GET, "/api/skills/sync/status", None).await;
        assert_eq!(code, StatusCode::OK, "{token}");
    }
    server.shutdown().await;
}
