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
            enable_ssh_attach: false,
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

async fn pair_phone(port: u16, projects: Value) -> String {
    let scope = "mobile:standard";
    let request = json!({"scope": scope, "allowLoopback": true, "projectIds": projects});
    let (code, issued) = http(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(request),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{issued}");
    let exchange = json!({"code": issued["code"], "deviceName": "phone", "scope": scope});
    let path = "/api/auth/pair/exchange";
    let (code, exchanged) = http_as(port, "", Method::POST, path, Some(exchange)).await;
    assert_eq!(code, StatusCode::OK, "{exchanged}");
    exchanged["sessionToken"]
        .as_str()
        .expect("session token")
        .to_string()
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
    let migrations = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&env.home.join("agentflow.db"), Some(&migrations)).expect("open db");
    for id in ["proj-a", "proj-b"] {
        let dir = env.root.join(id);
        fs::create_dir_all(&dir).expect("project dir");
        db.create_project(&json!({"id": id, "name": id, "path": s(&dir)}))
            .expect("create project");
    }
    let ids = ["bot-of-a", "bot-of-b", "bot-of-none"];
    for (bot_id, project) in ids.into_iter().zip([Some("proj-a"), Some("proj-b"), None]) {
        db.create_bot_with_actor(
            &json!({"botId": bot_id, "slug": bot_id, "displayName": bot_id, "projectId": project}),
            "desktop_owner:local-human",
        )
        .expect("create bot");
        db.with_conn(|conn| {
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
    }

    let open = pair_phone(port, json!([])).await;
    let limited = pair_phone(port, json!(["proj-a"])).await;
    for (token, expected) in [
        (TOKEN, vec![ids[0], ids[1], ids[2]]),
        (open.as_str(), vec![ids[0], ids[1], ids[2]]),
        (limited.as_str(), vec![ids[0], ids[2]]),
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
        assert_eq!(seen, expected, "{token}");
        let (code, _) = http_as(port, token, Method::GET, "/api/skills/sync/status", None).await;
        assert_eq!(code, StatusCode::OK, "{token}");
    }
    server.shutdown().await;
}

fn rpc_batch(store: &Path, args: &[&str], requests: &[Value]) -> Vec<Value> {
    use std::io::Write;
    let mut child = Command::new(desk_skills())
        .args(["--store", s(store), "--channel", CHANNEL])
        .args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn desk-skills");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        for req in requests {
            writeln!(stdin, "{req}").expect("write rpc");
        }
    }
    let output = child.wait_with_output().expect("wait desk-skills");
    assert!(output.status.success(), "desk-skills exited unsuccessfully");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("json rpc reply"))
        .collect()
}

#[tokio::test]
async fn version_replacement_revocation_tamper_and_offline_preserve_cache_and_history() {
    let env = Env::new("lifecycle-4182");
    env.publish("alpha", "1.0.0", "alpha-body-v1");
    env.publish("alpha", "1.1.0", "alpha-body-v2");
    env.publish("beta", "1.0.0", "beta-body-v1");
    env.activate("alpha@1.0.0", 0);
    env.write_config();
    let server = env.start().await;
    let port = server.port();

    wait_for_status(port, |body| {
        body["applied"]
            .as_array()
            .is_some_and(|rows| rows.iter().any(|r| r["release"] == "alpha@1.0.0"))
    })
    .await;

    let v1_md_path = env.home.join("skills-cache/releases/alpha/1.0.0/SKILL.md");
    let v1_env_path = env.home.join("skills-cache/releases/alpha/1.0.0.json");
    let v1_md_bytes = fs::read(&v1_md_path).expect("v1 md");
    let v1_env_bytes = fs::read(&v1_env_path).expect("v1 env");

    cli(&[
        "channel",
        "set",
        "--store",
        s(&env.store),
        "--channel",
        CHANNEL,
        "--set",
        "alpha@1.1.0",
        "--set",
        "beta@1.0.0",
        "--expect-revision",
        "1",
        "--key",
        s(&env.private_key),
    ]);
    let (code, run) = http(port, Method::POST, "/api/skills/sync/run", None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(run["status"]["state"], "ok");
    assert_eq!(run["status"]["lastAcceptedRevision"], 2);
    assert_eq!(run["status"]["applied"][0]["release"], "alpha@1.1.0");
    assert_eq!(run["status"]["applied"][1]["release"], "beta@1.0.0");
    assert_eq!(fs::read(&v1_md_path).expect("retained v1 md"), v1_md_bytes);
    assert_eq!(
        fs::read(&v1_env_path).expect("retained v1 env"),
        v1_env_bytes
    );

    let v1_uri = "skill://desk/releases/1.0.0/alpha/SKILL.md";
    let pre_revoke = rpc_batch(
        &env.store,
        &[],
        &[json!({"jsonrpc":"2.0","id":1,"method":"resources/read","params":{"uri":v1_uri}})],
    );
    assert!(
        pre_revoke[0]["result"]["contents"][0]["text"]
            .as_str()
            .expect("v1 text")
            .contains("alpha-body-v1")
    );

    cli(&[
        "channel",
        "revoke",
        "--store",
        s(&env.store),
        "--channel",
        CHANNEL,
        "--release",
        "alpha@1.0.0",
        "--reason",
        "security-rotation",
        "--expect-revision",
        "2",
        "--key",
        s(&env.private_key),
    ]);
    cli(&[
        "channel",
        "revoke",
        "--store",
        s(&env.store),
        "--channel",
        CHANNEL,
        "--release",
        "beta@1.0.0",
        "--reason",
        "active-revoke",
        "--expect-revision",
        "3",
        "--key",
        s(&env.private_key),
    ]);
    let (code, rev_run) = http(port, Method::POST, "/api/skills/sync/run", None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(rev_run["status"]["state"], "ok");
    assert_eq!(rev_run["status"]["lastAcceptedRevision"], 4);
    assert!(!v1_md_path.exists());
    assert!(
        !env.home
            .join("skills-cache/releases/beta/1.0.0/SKILL.md")
            .exists()
    );
    assert_eq!(rev_run["status"]["applied"][0]["release"], "alpha@1.1.0");
    assert!(
        rev_run["status"]["removed"]
            .as_array()
            .expect("removed")
            .iter()
            .any(|row| row["release"] == "beta@1.0.0" && row["reason"] == "revoked"),
        "{rev_run}"
    );

    let post_revoke = rpc_batch(
        &env.store,
        &[],
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"skills/get","params":{"uri":v1_uri}}),
            json!({"jsonrpc":"2.0","id":2,"method":"resources/read","params":{"uri":v1_uri}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":"alpha","version":"1.0.0"}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":"beta"}}}),
        ],
    );
    assert_eq!(post_revoke.len(), 4, "{post_revoke:?}");
    let reply_ids: Vec<i64> = post_revoke
        .iter()
        .map(|reply| reply["id"].as_i64().expect("reply id"))
        .collect();
    assert_eq!(reply_ids, vec![1, 2, 3, 4], "{post_revoke:?}");
    for reply in &post_revoke {
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
    }

    let v2_md_path = env.home.join("skills-cache/releases/alpha/1.1.0/SKILL.md");
    let v2_env_path = env.home.join("skills-cache/releases/alpha/1.1.0.json");
    let v2_md_before = fs::read(&v2_md_path).expect("v2 md");
    let v2_env_before = fs::read(&v2_env_path).expect("v2 env");

    env.publish("alpha", "1.2.0", "alpha-body-v3");
    env.activate("alpha@1.2.0", 4);
    let tamper_target = env.store.join("releases/alpha/1.2.0/files/SKILL.md");
    let mut tampered = fs::read(&tamper_target).expect("v3 bytes");
    tampered[0] ^= 0x01;
    fs::set_permissions(&tamper_target, fs::Permissions::from_mode(0o644)).expect("chmod");
    fs::write(&tamper_target, &tampered).expect("write 1-byte tamper");

    let (code, tamper_run) = http(port, Method::POST, "/api/skills/sync/run", None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(tamper_run["status"]["state"], "error");
    assert_eq!(tamper_run["status"]["applied"][0]["release"], "alpha@1.1.0");
    assert_eq!(fs::read(&v2_md_path).expect("v2 md intact"), v2_md_before);
    assert_eq!(
        fs::read(&v2_env_path).expect("v2 env intact"),
        v2_env_before
    );
    assert!(!env.home.join("skills-cache/releases/alpha/1.2.0").exists());

    let moved_store = env.root.join("store-offline");
    fs::rename(&env.store, &moved_store).expect("simulate offline store");
    let (code, offline_run) = http(port, Method::POST, "/api/skills/sync/run", None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(offline_run["status"]["state"], "error");
    assert_eq!(
        offline_run["status"]["applied"][0]["release"],
        "alpha@1.1.0"
    );
    assert_eq!(fs::read(&v2_md_path).expect("v2 md offline"), v2_md_before);
    assert_eq!(
        fs::read(&v2_env_path).expect("v2 env offline"),
        v2_env_before
    );
    fs::rename(&moved_store, &env.store).expect("restore store");

    let native_only = rpc_batch(
        &env.store,
        &["--mode", "sep2640-only"],
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":"alpha"}}}),
        ],
    );
    assert!(
        native_only[0]["result"]["capabilities"]["extensions"]["io.modelcontextprotocol/skills"]
            .is_object()
    );
    assert!(
        native_only[0]["result"]["capabilities"]
            .get("tools")
            .is_none()
    );
    assert_eq!(native_only[1]["error"]["code"], -32601);
    assert_eq!(native_only[2]["error"]["code"], -32601);

    let standard_only = rpc_batch(
        &env.store,
        &["--no-beta"],
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
            json!({"jsonrpc":"2.0","id":3,"method":"skills/list","params":{}}),
            json!({"jsonrpc":"2.0","id":4,"method":"skills/get","params":{"uri":v1_uri}}),
        ],
    );
    assert!(
        standard_only[0]["result"]["capabilities"]
            .get("extensions")
            .is_none()
    );
    assert!(
        standard_only[1]["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .any(|t| t["name"] == "skills_get")
    );
    assert_eq!(standard_only[2]["error"]["code"], -32601);
    assert_eq!(standard_only[3]["error"]["code"], -32601);

    server.shutdown().await;
}
