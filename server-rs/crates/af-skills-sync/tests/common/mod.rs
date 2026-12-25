#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use af_skill_bundle::store::keys::VerifyingKey;
use af_skills_sync::applier::{AfApplier, AfOutcome};
use af_skills_sync::error::SyncError;
use af_skills_sync::transport::{McpTransport, StdioTransport};
use af_skills_sync::{SkillsSync, TrustAnchors};
use serde_json::{Value, json};

pub const CHANNEL: &str = "stable";
pub const HTTP_TOKEN: &str = "sync-test-token-Z9q";

static SEQ: AtomicU64 = AtomicU64::new(0);

pub fn desk_skills() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Some(prebuilt) = prebuilt_desk_skills() {
            return prebuilt;
        }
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
            .expect("run cargo build for desk-skills");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|message| message["reason"] == "compiler-artifact")
            .filter(|message| message["target"]["name"] == "desk-skills")
            .find_map(|message| message["executable"].as_str().map(PathBuf::from))
            .expect("desk-skills executable in cargo output")
    })
}

fn prebuilt_desk_skills() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = PathBuf::from(std::env::var_os("AFDESK_DESK_SKILLS_BIN")?);
    assert!(
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0),
        "AFDESK_DESK_SKILLS_BIN is not an executable file: {}",
        path.display()
    );
    Some(path)
}

pub fn run_cli(args: &[&str]) -> Output {
    Command::new(desk_skills())
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .expect("run desk-skills")
}

pub fn ok_cli(args: &[&str]) -> Output {
    let output = run_cli(args);
    assert!(
        output.status.success(),
        "desk-skills {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn path_str(path: &Path) -> &str {
    path.to_str().expect("utf-8 path")
}

pub struct Fixture {
    pub root: PathBuf,
    pub data_dir: PathBuf,
    pub store: PathBuf,
    pub private_key: PathBuf,
    pub public_key: PathBuf,
    second: Mutex<Option<(PathBuf, PathBuf)>>,
    using_second: std::sync::atomic::AtomicBool,
}

impl Fixture {
    pub fn new(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("skills-sync-{label}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let fixture = Self {
            data_dir: root.join("data"),
            store: root.join("store"),
            private_key: root.join("dev.key"),
            public_key: root.join("dev.pub"),
            second: Mutex::new(None),
            using_second: std::sync::atomic::AtomicBool::new(false),
            root,
        };
        fs::create_dir_all(&fixture.data_dir).expect("data dir");
        fs::create_dir_all(fixture.sources()).expect("sources dir");
        fixture.generate_key();
        fixture
    }

    pub fn sources(&self) -> PathBuf {
        self.root.join("src")
    }

    pub fn generate_key(&self) {
        ok_cli(&[
            "key",
            "generate",
            "--out-private",
            path_str(&self.private_key),
            "--out-public",
            path_str(&self.public_key),
        ]);
    }

    pub fn current_key(&self) -> PathBuf {
        if self.using_second.load(Ordering::SeqCst) {
            return self
                .second
                .lock()
                .expect("lock")
                .clone()
                .expect("second key")
                .0;
        }
        self.private_key.clone()
    }

    pub fn second_public(&self) -> VerifyingKey {
        let mut second = self.second.lock().expect("lock");
        if second.is_none() {
            let private = self.root.join("second.key");
            let public = self.root.join("second.pub");
            ok_cli(&[
                "key",
                "generate",
                "--out-private",
                path_str(&private),
                "--out-public",
                path_str(&public),
            ]);
            *second = Some((private, public));
        }
        VerifyingKey::read(&second.as_ref().expect("second").1).expect("second public key")
    }

    pub fn sign_with_second_key(&self, enabled: bool) {
        if enabled {
            self.second_public();
        }
        self.using_second.store(enabled, Ordering::SeqCst);
    }

    pub fn both_anchors(&self) -> TrustAnchors {
        TrustAnchors::from_keys(vec![self.public(), self.second_public()])
    }

    pub fn public(&self) -> VerifyingKey {
        VerifyingKey::read(&self.public_key).expect("public key")
    }

    pub fn anchors(&self) -> TrustAnchors {
        TrustAnchors::from_keys(vec![self.public()])
    }

    pub fn publish(&self, name: &str, version: &str, body: &str, extra: &[(&str, &[u8])]) {
        let dir = self.sources().join(format!("{name}-{version}")).join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("skill dir");
        fs::write(
            dir.join("SKILL.md"),
            format!(
                "---\nname: {name}\ndescription: Skill {name} for sync tests\n---\n# {name} {version}\n{body}\n"
            ),
        )
        .expect("SKILL.md");
        for (rel, bytes) in extra {
            let path = dir.join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            fs::write(path, bytes).expect("extra");
        }
        ok_cli(&[
            "release",
            "add",
            "--store",
            path_str(&self.store),
            "--from",
            path_str(&dir),
            "--version",
            version,
        ]);
    }

    pub fn sign_release(&self, name: &str, version: &str) {
        ok_cli(&[
            "release",
            "sign",
            "--store",
            path_str(&self.store),
            "--skill",
            name,
            "--version",
            version,
            "--key",
            path_str(&self.current_key()),
        ]);
    }

    pub fn publish_signed(&self, name: &str, version: &str, body: &str, extra: &[(&str, &[u8])]) {
        self.publish(name, version, body, extra);
        self.sign_release(name, version);
    }

    pub fn activate(&self, specs: &[&str], expect_revision: u64, signed: bool) {
        let expect = expect_revision.to_string();
        let key = self.current_key();
        let mut args = vec![
            "channel",
            "set",
            "--store",
            path_str(&self.store),
            "--channel",
            CHANNEL,
            "--expect-revision",
            &expect,
        ];
        if signed {
            args.extend(["--key", path_str(&key)]);
        }
        for spec in specs {
            args.extend(["--set", spec]);
        }
        ok_cli(&args);
    }

    pub fn revoke(&self, release: &str, replace_with: Option<&str>, expect_revision: u64) {
        let expect = expect_revision.to_string();
        let key = self.current_key();
        let mut args = vec![
            "channel",
            "revoke",
            "--store",
            path_str(&self.store),
            "--channel",
            CHANNEL,
            "--release",
            release,
            "--reason",
            "leaked",
            "--expect-revision",
            &expect,
            "--key",
            path_str(&key),
        ];
        if let Some(replacement) = replace_with {
            args.extend(["--replace-with", replacement]);
        }
        ok_cli(&args);
    }

    pub fn prune(&self, keep_latest: u32, expect_revision: u64) {
        ok_cli(&[
            "channel",
            "prune",
            "--store",
            path_str(&self.store),
            "--channel",
            CHANNEL,
            "--keep-latest",
            &keep_latest.to_string(),
            "--expect-revision",
            &expect_revision.to_string(),
            "--key",
            path_str(&self.current_key()),
        ]);
    }

    pub fn signing_key(&self) -> af_skill_bundle::store::keys::SigningKey {
        af_skill_bundle::store::keys::SigningKey::read(&self.current_key()).expect("signing key")
    }

    pub fn write_stdio_config_for_store(&self, store_spelling: &str) {
        let config = json!({
            "transport": "stdio",
            "command": path_str(desk_skills()),
            "args": ["--store", store_spelling, "--channel", CHANNEL],
            "channel": CHANNEL,
        });
        fs::write(
            self.data_dir.join("skills-sync.json"),
            serde_json::to_vec(&config).expect("config"),
        )
        .expect("write config");
    }

    pub fn wipe_store(&self) {
        fs::remove_dir_all(&self.store).expect("wipe store");
    }

    pub fn stdio_args(&self) -> Vec<String> {
        vec![
            "--store".to_string(),
            path_str(&self.store).to_string(),
            "--channel".to_string(),
            CHANNEL.to_string(),
        ]
    }

    pub fn write_stdio_config(&self) {
        let config = json!({
            "transport": "stdio",
            "command": path_str(desk_skills()),
            "args": self.stdio_args(),
            "channel": CHANNEL,
        });
        fs::write(
            self.data_dir.join("skills-sync.json"),
            serde_json::to_vec(&config).expect("config"),
        )
        .expect("write config");
    }

    pub fn write_http_config(&self, port: u16, token_env: &str) {
        let config = json!({
            "transport": "http",
            "url": format!("http://127.0.0.1:{port}/mcp"),
            "tokenEnv": token_env,
            "channel": CHANNEL,
        });
        fs::write(
            self.data_dir.join("skills-sync.json"),
            serde_json::to_vec(&config).expect("config"),
        )
        .expect("write config");
    }

    pub fn stdio_transport(&self) -> StdioTransport {
        StdioTransport::spawn(path_str(desk_skills()), &self.stdio_args())
            .expect("spawn desk-skills")
    }

    pub fn service(&self, applier: Arc<RecordingAf>) -> SkillsSync {
        SkillsSync::new(&self.data_dir, self.anchors(), applier, false)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub struct HttpServer {
    child: Child,
    pub port: u16,
}

impl HttpServer {
    pub fn start(fixture: &Fixture) -> Self {
        let mut child = Command::new(desk_skills())
            .args(fixture.stdio_args())
            .args(["--listen-local", "127.0.0.1:0"])
            .env_clear()
            .env("DESK_SKILLS_TOKEN", HTTP_TOKEN)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn desk-skills http");
        let mut stderr = BufReader::new(child.stderr.take().expect("stderr"));
        let mut banner = String::new();
        stderr.read_line(&mut banner).expect("banner");
        let port = banner
            .trim()
            .strip_prefix("desk-skills listening on http://127.0.0.1:")
            .and_then(|rest| rest.strip_suffix("/mcp"))
            .and_then(|port| port.parse().ok())
            .unwrap_or_else(|| panic!("unexpected banner: {banner}"));
        Self { child, port }
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PutCall {
    pub name: String,
    pub files: BTreeMap<String, Vec<u8>>,
    pub signature: Vec<u8>,
}

#[derive(Default)]
struct Recorded {
    puts: Vec<PutCall>,
    calls: Vec<String>,
    key_files: Vec<String>,
}

#[derive(Default)]
pub struct RecordingAf {
    recorded: Mutex<Recorded>,
    fail_put: Mutex<Option<String>>,
    fail_remove: Mutex<Option<String>>,
}

fn read_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path.strip_prefix(root).expect("prefix");
                out.insert(
                    rel.to_string_lossy().replace('\\', "/"),
                    fs::read(&path).expect("read"),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn outcome(code: i32, stdout: &str, stderr: &str) -> AfOutcome {
    AfOutcome {
        code: Some(code),
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
        timed_out: false,
    }
}

impl RecordingAf {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn fail_puts_with(&self, message: Option<&str>) {
        *self.fail_put.lock().expect("lock") = message.map(str::to_string);
    }

    pub fn fail_removes_with(&self, message: Option<&str>) {
        *self.fail_remove.lock().expect("lock") = message.map(str::to_string);
    }

    pub fn puts(&self) -> Vec<PutCall> {
        self.recorded.lock().expect("lock").puts.clone()
    }

    pub fn calls(&self) -> Vec<String> {
        self.recorded.lock().expect("lock").calls.clone()
    }

    pub fn key_files(&self) -> Vec<String> {
        self.recorded.lock().expect("lock").key_files.clone()
    }

    pub fn clear(&self) {
        *self.recorded.lock().expect("lock") = Recorded::default();
    }
}

impl AfApplier for RecordingAf {
    fn put(&self, name: &str, from: &Path, signature: &Path) -> Result<AfOutcome, String> {
        let mut recorded = self.recorded.lock().expect("lock");
        recorded.calls.push(format!("put {name}"));
        if let Some(message) = self.fail_put.lock().expect("lock").clone() {
            return Ok(outcome(
                2,
                &json!({"status":"refused","errors":[{"code":"refused","message":message}]})
                    .to_string(),
                "",
            ));
        }
        recorded.puts.push(PutCall {
            name: name.to_string(),
            files: read_tree(from),
            signature: fs::read(signature).expect("signature file"),
        });
        Ok(outcome(
            0,
            &json!({"status":"put","name":name}).to_string(),
            "",
        ))
    }

    fn remove(&self, name: &str) -> Result<AfOutcome, String> {
        let mut recorded = self.recorded.lock().expect("lock");
        recorded.calls.push(format!("remove {name}"));
        if let Some(message) = self.fail_remove.lock().expect("lock").clone() {
            return Ok(outcome(2, "", &message));
        }
        Ok(outcome(
            0,
            &json!({"status":"removed","name":name}).to_string(),
            "",
        ))
    }

    fn trust_key_add(&self, key_file: &Path) -> Result<AfOutcome, String> {
        let mut recorded = self.recorded.lock().expect("lock");
        recorded.calls.push("trust-key add".to_string());
        recorded
            .key_files
            .push(fs::read_to_string(key_file).expect("key file"));
        Ok(outcome(0, &json!({"status":"added"}).to_string(), ""))
    }
}

type Rewrite = Box<dyn FnMut(&str, &mut Value) + Send>;

pub struct Probe<T: McpTransport> {
    inner: T,
    pub methods: Vec<String>,
    rewrite: Option<Rewrite>,
}

impl<T: McpTransport> Probe<T> {
    pub fn new(inner: T) -> Self {
        Self {
            inner,
            methods: Vec::new(),
            rewrite: None,
        }
    }

    pub fn rewriting(inner: T, rewrite: impl FnMut(&str, &mut Value) + Send + 'static) -> Self {
        Self {
            inner,
            methods: Vec::new(),
            rewrite: Some(Box::new(rewrite)),
        }
    }

    pub fn count(&self, method: &str) -> usize {
        self.methods.iter().filter(|seen| *seen == method).count()
    }
}

impl<T: McpTransport> McpTransport for Probe<T> {
    fn call(
        &mut self,
        method: &str,
        params: Value,
        resource_name: Option<&str>,
    ) -> Result<Value, SyncError> {
        self.methods.push(method.to_string());
        let mut result = self.inner.call(method, params, resource_name)?;
        if let Some(rewrite) = self.rewrite.as_mut() {
            rewrite(method, &mut result);
        }
        Ok(result)
    }
}

pub fn status_json(service: &SkillsSync) -> Value {
    serde_json::to_value(service.status()).expect("status json")
}

pub fn skill_md(name: &str, version: &str, body: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: Skill {name} for sync tests\n---\n# {name} {version}\n{body}\n"
    )
}

pub fn forged_channel_reply(
    fixture: &Fixture,
    revision: u64,
    active: &[&str],
    retained: &[&str],
    revoked: &[&str],
) -> Value {
    use af_skill_bundle::store::signing::ChannelEnvelope;
    use af_skill_bundle::store::{CHANNEL_SCHEMA, ChannelState, RetainedRelease, RevokedRelease};
    let split = |spec: &&str| {
        let (name, version) = spec.split_once('@').expect("name@version");
        (name.to_string(), version.to_string())
    };
    let state = ChannelState {
        schema: CHANNEL_SCHEMA,
        revision,
        active: active.iter().map(split).collect(),
        retained: retained
            .iter()
            .map(|release| RetainedRelease {
                release: (*release).to_string(),
                manifest_sha256: "0".repeat(64),
            })
            .collect(),
        revoked: revoked
            .iter()
            .map(|release| RevokedRelease {
                release: (*release).to_string(),
                reason: "leaked".to_string(),
            })
            .collect(),
    };
    let envelope = ChannelEnvelope::sign(&fixture.signing_key(), CHANNEL, &state).expect("sign");
    serde_json::to_value(envelope).expect("envelope json")
}

pub fn replace_channel(result: &mut Value, revision: u64, envelope: &Value) {
    result["_meta"]["com.agentflow.skills/revision"] = json!(revision);
    result["_meta"]["com.agentflow.skills/channelSignature"] = json!("signed");
    result["_meta"]["com.agentflow.skills/channel"] = envelope.clone();
}
