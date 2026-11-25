use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hint::black_box;
use std::io::{Cursor, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use crate::env;
use crate::envelope;
use crate::error::{ExecError, ExecResult};
use crate::harness;
use crate::json::{self, JsonValue};
use crate::lock::{self, VerifyLockRequest};
use crate::mcp_redact;
use crate::rpc;
use crate::scope;
use crate::sha256;
use crate::shim_report;
use crate::skill_manifest;

const DEFAULT_RUNTIME_TIMEOUT: Duration = Duration::from_secs(15);

const JS_BENCH_SCRIPT: &str = r#"
const { createHash } = require("node:crypto");
const { accessSync, constants, readFileSync, realpathSync, statSync } = require("node:fs");
const { join } = require("node:path");
const iterations = Number(process.argv[1] || "1000");
const lockRoot = process.argv[2];
const skillRoot = process.argv[3];
const payload = Buffer.alloc(4096, 0x61);
const envObj = {};
for (let i = 0; i < 10; i++) envObj["PATH"] = "/usr/bin";
for (let i = 0; i < 20; i++) envObj["XDG_VAR_" + i] = "value_" + i;
for (let i = 0; i < 10; i++) envObj["SVC_" + i + "_API_KEY"] = "secret_" + i;
for (let i = 0; i < 10; i++) envObj["SVC_" + i + "_TOKEN"] = "tok_" + i;
const allow = new Set(["SVC_0_API_KEY"]);
const strip = new Set(["XDG_VAR_0"]);
const suffix = /_(?:KEY|SECRET|TOKEN|PASSWORD|PASS|CREDENTIAL|CREDENTIALS|AUTH)$/i;
const secretPathRe = /(?:^|\/)(?:\.env(?:\.[^/]+)?|\.claude|\.codex|\.gemini|\.cursor|\.grok|\.ssh|auth\.json|credentials\.json)$/i;
const shaHexRe = /^[0-9a-f]{64}$/;
const skillDigestRe = /^sha256:[0-9a-f]{64}$/;
const rpcSample = [
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}',
  '{"jsonrpc":"2.0","method":"session/update","params":{"text":"hello"}}',
  '{"jsonrpc":"2.0","id":1,"result":{"ok":true}}'
].join("\n") + "\n";
const scopeTiers = { claude: "scoped", codex: "scoped", gemini: "unscoped", cursor: "unscoped", grok: "unscoped", opencode: "unscoped", "generic-acp": "unscoped", agy: "external" };
const scopeInputs = ["claude", "codex", "gemini", "cursor", "grok", "opencode", "generic-acp", "agy"];
const harnessMap = { "claude-code": "claude", codex: "codex", gemini: "gemini", grok: "grok", cursor: "cursor", opencode: "opencode", agy: "agy", acp: "generic-acp", ollama: null, lmstudio: null };
const harnessInputs = ["claude-code", "codex", "gemini", "grok", "cursor", "opencode", "agy", "acp"];
const skillManifestRaw = readFileSync(join(skillRoot, "manifest.json"), "utf8");
const redactSample = '{"capability":"io.modelcontextprotocol/files","event":"upload","bytes":2048,"status_class":"2xx","code":"ok","url":"https://storage.example.com/upload?sig=secret","headers":{"Authorization":"Bearer tok"},"requestState":"state"}';
const shimReportSample = '{"today":"2026-11-25","min_evaluations":10,"registry":[{"shim_id":"s1","capability":"io.modelcontextprotocol/tasks","category":"polyfill"}],"rows":[{"shim_id":"s1","bucket_day":"2026-11-23","capability":"io.modelcontextprotocol/tasks","category":"polyfill","evaluations":15,"bypassed":15,"firings":0,"bucket_complete":1},{"shim_id":"s1","bucket_day":"2026-11-24","capability":"io.modelcontextprotocol/tasks","category":"polyfill","evaluations":18,"bypassed":18,"firings":0,"bucket_complete":1}]}';
const envelopeSample = '{"source":"watch","trust":"trusted","taint":0,"authority_ceiling":3}';
const stepSample = '{"state":"open","event":"abort"}';

const t0 = performance.now();
let sink = "";
for (let i = 0; i < iterations; i++) {
  sink = createHash("sha256").update(payload).digest("hex");
}
const shaMs = performance.now() - t0;

const t1 = performance.now();
let envCount = 0;
for (let i = 0; i < iterations; i++) {
  const out = {};
  for (const k of Object.keys(envObj).sort()) {
    const upper = k.toUpperCase();
    if (strip.has(upper)) continue;
    if (allow.has(upper)) { out[k] = envObj[k]; continue; }
    if (suffix.test(k)) continue;
    if (upper === "PATH" || /^XDG_[A-Z0-9_]+$/i.test(k)) out[k] = envObj[k];
  }
  envCount += JSON.stringify(out).length;
}
const envMs = performance.now() - t1;

const t2 = performance.now();
let rpcBytes = 0;
for (let i = 0; i < iterations; i++) {
  for (const line of rpcSample.split("\n")) {
    if (!line) continue;
    const obj = JSON.parse(line);
    if (obj.jsonrpc !== "2.0") throw new Error("bad");
    rpcBytes += JSON.stringify(obj).length;
  }
}
const rpcMs = performance.now() - t2;

const t3 = performance.now();
let scopeAcc = 0;
for (let i = 0; i < iterations; i++) {
  const p = scopeInputs[i & 7].trim().toLowerCase();
  const tier = scopeTiers[p];
  scopeAcc += JSON.stringify({ ok: tier === "scoped", provider: p, tier }).length;
}
const scopeMs = performance.now() - t3;

const t4 = performance.now();
let harnessAcc = 0;
for (let i = 0; i < iterations; i++) {
  const h = harnessInputs[i & 7].trim().toLowerCase();
  const p = harnessMap[h];
  harnessAcc += (p ? p.length : 0);
}
const harnessMs = performance.now() - t4;

const t5 = performance.now();
let lockAcc = 0;
for (let i = 0; i < iterations; i++) {
  const rootReal = realpathSync(lockRoot);
  if (secretPathRe.test(rootReal)) throw new Error("forbidden");
  const lockPath = realpathSync(join(rootReal, "tools.lock.json"));
  const lock = JSON.parse(readFileSync(lockPath, "utf8"));
  if (lock.schema !== 1 || !shaHexRe.test(lock.providers.claude.sha256)) throw new Error("invalid");
  const afCanon = realpathSync(lock.af.path);
  const afStat = statSync(afCanon);
  accessSync(afCanon, constants.X_OK);
  const canon = realpathSync(lock.providers.claude.path);
  const st = statSync(canon);
  accessSync(canon, constants.X_OK);
  if (secretPathRe.test(afCanon) || secretPathRe.test(canon)) throw new Error("forbidden");
  const digest = createHash("sha256").update(readFileSync(canon)).digest("hex");
  const afAfter = statSync(lock.af.path);
  const provAfter = statSync(lock.providers.claude.path);
  if (afStat.isFile() && st.isFile() && afStat.ino === afAfter.ino && st.ino === provAfter.ino && digest === lock.providers.claude.sha256) lockAcc += 1;
}
const lockMs = performance.now() - t5;

const t6 = performance.now();
let skillAcc = 0;
for (let i = 0; i < iterations; i++) {
  const m = JSON.parse(skillManifestRaw);
  const canonRoot = realpathSync(skillRoot);
  if (secretPathRe.test(canonRoot)) throw new Error("forbidden");
  for (const r of m.resources) {
    if (!skillDigestRe.test(r.digest)) throw new Error("bad digest");
    const joined = join(canonRoot, r.uri);
    const p = realpathSync(joined);
    if (secretPathRe.test(p)) throw new Error("forbidden");
    const st = statSync(p);
    const buf = readFileSync(p);
    const stAfter = statSync(joined);
    if (p.startsWith(canonRoot) && st.ino === stAfter.ino && buf.length === r.size && ("sha256:" + createHash("sha256").update(buf).digest("hex")) === r.digest) skillAcc += 1;
  }
}
const skillMs = performance.now() - t6;

const t7 = performance.now();
let redactAcc = 0;
for (let i = 0; i < iterations; i++) {
  const rec = JSON.parse(redactSample);
  const out = {
    capability: rec.capability,
    event: rec.event,
    bytes: rec.bytes,
    status_class: rec.status_class,
    code: rec.code,
    target_ref: createHash("sha256").update(rec.url).digest("hex").slice(0, 16)
  };
  redactAcc += JSON.stringify(out).length;
}
const redactMs = performance.now() - t7;

const t8 = performance.now();
let reportAcc = 0;
for (let i = 0; i < iterations; i++) {
  const rep = JSON.parse(shimReportSample);
  const candidates = [];
  for (const reg of rep.registry) {
    const ok = rep.rows.filter((r) => /^\d{4}-\d{2}-\d{2}$/.test(r.bucket_day) && r.shim_id === reg.shim_id && r.bucket_complete === 1 && r.firings === 0 && r.evaluations >= rep.min_evaluations);
    if (ok.length >= 2) candidates.push(reg.shim_id);
  }
  reportAcc += JSON.stringify({ ok: true, window_days: 2, candidates }).length;
}
const reportMs = performance.now() - t8;

const t9 = performance.now();
let envlAcc = 0;
for (let i = 0; i < iterations; i++) {
  const envl = JSON.parse(envelopeSample);
  const taint = envl.taint === 1 || envl.trust === "untrusted" || envl.source === "watch" ? 1 : 0;
  const ceil = taint === 1 ? Math.min(envl.authority_ceiling, 1) : envl.authority_ceiling;
  envlAcc += JSON.stringify({ ok: true, kind: "subscription", source: envl.source, trust: envl.trust, taint, authority_ceiling: ceil }).length;
}
const envlMs = performance.now() - t9;

const t10 = performance.now();
let fsmAcc = 0;
for (let i = 0; i < iterations; i++) {
  const st = JSON.parse(stepSample);
  const res = st.state === "open" && st.event === "abort" ? { next_state: "closing", action: "close_now", reason: "aborted" } : { next_state: "closed", action: "noop", reason: "other" };
  fsmAcc += JSON.stringify(res).length;
}
const fsmMs = performance.now() - t10;

const totalMs = shaMs + envMs + rpcMs + scopeMs + harnessMs + lockMs + skillMs + redactMs + reportMs + envlMs + fsmMs;
process.stdout.write(JSON.stringify({
  sha256_ms: shaMs,
  sanitize_env_ms: envMs,
  frame_rpc_ms: rpcMs,
  check_scope_ms: scopeMs,
  resolve_harness_ms: harnessMs,
  verify_lock_ms: lockMs,
  verify_skill_manifest_ms: skillMs,
  redact_mcp_target_ms: redactMs,
  shim_report_ms: reportMs,
  validate_envelope_ms: envlMs,
  subscription_step_ms: fsmMs,
  total_ms: totalMs,
  sink_len: sink.length + envCount + rpcBytes + scopeAcc + harnessAcc + lockAcc + skillAcc + redactAcc + reportAcc + envlAcc + fsmAcc
}));
"#;

#[derive(Debug, Clone)]
pub struct BenchOptions {
    pub iterations: usize,
    pub require_runtimes: Vec<String>,
    pub timeout: Duration,
}

impl BenchOptions {
    pub fn new(iterations: usize) -> Self {
        Self {
            iterations,
            require_runtimes: Vec::new(),
            timeout: DEFAULT_RUNTIME_TIMEOUT,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Timing {
    total_ms: f64,
    ops_per_sec: f64,
    ns_per_op: f64,
}

impl Timing {
    fn from_elapsed(elapsed_secs: f64, iterations: usize) -> Self {
        let count = iterations.max(1) as f64;
        let safe_secs = elapsed_secs.max(1e-9);
        Self {
            total_ms: elapsed_secs * 1000.0,
            ops_per_sec: count / safe_secs,
            ns_per_op: (elapsed_secs * 1_000_000_000.0) / count,
        }
    }

    fn to_json(self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("total_ms".to_string(), JsonValue::f64(self.total_ms));
        map.insert("ops_per_sec".to_string(), JsonValue::f64(self.ops_per_sec));
        map.insert("ns_per_op".to_string(), JsonValue::f64(self.ns_per_op));
        JsonValue::Object(map)
    }
}

struct TempBenchDir {
    root: PathBuf,
    lock_root: PathBuf,
    skill_root: PathBuf,
    skill_manifest_json: String,
}

impl TempBenchDir {
    fn create() -> ExecResult<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|err| ExecError::io(err.to_string()))?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-provider-exec-bench-{}-{nanos}",
            std::process::id()
        ));
        let lock_root = root.join("lock");
        let skill_root = root.join("skill");
        fs::create_dir_all(&lock_root)
            .and_then(|()| fs::create_dir_all(skill_root.join("references")))
            .map_err(|err| ExecError::io(format!("failed creating bench dir: {err}")))?;

        let af_bin = lock_root.join("af");
        let provider_bin = lock_root.join("claude");
        let payload = b"#!/bin/sh\nexit 0\n";
        fs::write(&af_bin, payload)
            .and_then(|()| fs::write(&provider_bin, payload))
            .map_err(|err| ExecError::io(format!("failed writing bench bins: {err}")))?;
        #[cfg(unix)]
        for path in [&af_bin, &provider_bin] {
            let mut perms = fs::metadata(path)
                .map_err(|err| ExecError::io(err.to_string()))?
                .permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).map_err(|err| ExecError::io(err.to_string()))?;
        }
        let provider_sha = sha256::digest_hex(payload);
        let lock_json = format!(
            r#"{{"schema":1,"af":{{"path":"{}"}},"providers":{{"claude":{{"path":"{}","sha256":"{}"}}}}}}"#,
            af_bin.display(),
            provider_bin.display(),
            provider_sha
        );
        fs::write(lock_root.join("tools.lock.json"), lock_json)
            .map_err(|err| ExecError::io(format!("failed writing bench lock: {err}")))?;

        let skill_bytes = b"# Benchmark Skill\nRuns deterministic checks.\n";
        let ref_bytes = b"Reference checklist contents for benchmark.\n";
        fs::write(skill_root.join("SKILL.md"), skill_bytes)
            .and_then(|()| fs::write(skill_root.join("references/guide.md"), ref_bytes))
            .map_err(|err| ExecError::io(format!("failed writing bench skill: {err}")))?;
        let skill_manifest_json = format!(
            r#"{{"resources":[{{"uri":"SKILL.md","digest":"sha256:{}","size":{}}},{{"uri":"references/guide.md","digest":"sha256:{}","size":{}}}]}}"#,
            sha256::digest_hex(skill_bytes),
            skill_bytes.len(),
            sha256::digest_hex(ref_bytes),
            ref_bytes.len()
        );
        fs::write(skill_root.join("manifest.json"), &skill_manifest_json)
            .map_err(|err| ExecError::io(format!("failed writing bench manifest: {err}")))?;

        Ok(Self {
            root,
            lock_root,
            skill_root,
            skill_manifest_json,
        })
    }
}

impl Drop for TempBenchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

enum CommandOutcome {
    Missing,
    TimedOut,
    SpawnFailed(String),
    Completed {
        status: ExitStatus,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
}

fn read_all_pipe<R: Read>(mut reader: R) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = reader.read_to_end(&mut out);
    out
}

fn run_command_with_timeout(
    program: &str,
    args: &[&str],
    sanitized_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> CommandOutcome {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env_clear()
        .envs(sanitized_env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == ErrorKind::NotFound => return CommandOutcome::Missing,
        Err(err) => return CommandOutcome::SpawnFailed(err.to_string()),
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    std::thread::scope(|scope| {
        let out_handle = scope.spawn(move || stdout.map(read_all_pipe).unwrap_or_default());
        let err_handle = scope.spawn(move || stderr.map(read_all_pipe).unwrap_or_default());

        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };

        let out_bytes = out_handle.join().unwrap_or_default();
        let err_bytes = err_handle.join().unwrap_or_default();

        match status {
            Some(status) => CommandOutcome::Completed {
                status,
                stdout: out_bytes,
                stderr: err_bytes,
            },
            None => CommandOutcome::TimedOut,
        }
    })
}

fn bench_sha256(iterations: usize) -> Timing {
    let payload = vec![b'a'; 4096];
    let start = Instant::now();
    for _ in 0..iterations {
        let digest = sha256::digest_hex(black_box(&payload));
        black_box(digest);
    }
    Timing::from_elapsed(start.elapsed().as_secs_f64(), iterations)
}

fn bench_sanitize_env(iterations: usize) -> Timing {
    let mut env_map = BTreeMap::new();
    env_map.insert("PATH".to_string(), "/usr/bin".to_string());
    for idx in 0..20 {
        env_map.insert(format!("XDG_VAR_{idx}"), format!("value_{idx}"));
    }
    for idx in 0..10 {
        env_map.insert(format!("SVC_{idx}_API_KEY"), format!("secret_{idx}"));
        env_map.insert(format!("SVC_{idx}_TOKEN"), format!("tok_{idx}"));
    }
    let allow = BTreeSet::from(["SVC_0_API_KEY".to_string()]);
    let strip = BTreeSet::from(["XDG_VAR_0".to_string()]);

    let start = Instant::now();
    for _ in 0..iterations {
        let serialized = env::sanitize_to_json_string(black_box(&env_map), &allow, &strip);
        black_box(serialized);
    }
    Timing::from_elapsed(start.elapsed().as_secs_f64(), iterations)
}

fn bench_frame_rpc(iterations: usize) -> ExecResult<Timing> {
    let sample = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"text":"hello"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#,
        "\n"
    )
    .as_bytes();

    let mut output = Vec::with_capacity(512);
    let start = Instant::now();
    for _ in 0..iterations {
        output.clear();
        let mut cursor = Cursor::new(black_box(sample));
        let count = rpc::frame_stream(&mut cursor, &mut output, rpc::DEFAULT_MAX_LINE_BYTES)?;
        black_box(count);
        black_box(output.len());
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_check_scope(iterations: usize) -> ExecResult<Timing> {
    let start = Instant::now();
    for _ in 0..iterations {
        let res = scope::check_scope(black_box("claude"), black_box(true))?;
        black_box(res);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_resolve_harness(iterations: usize) -> ExecResult<Timing> {
    let start = Instant::now();
    for _ in 0..iterations {
        let entry = harness::resolve_harness(black_box("claude-code"))?;
        black_box(entry);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_verify_lock(iterations: usize, lock_root: &Path) -> ExecResult<Timing> {
    let req = VerifyLockRequest {
        state_root: lock_root.to_path_buf(),
        provider: "claude".to_string(),
    };
    let start = Instant::now();
    for _ in 0..iterations {
        let res = lock::verify_lock(black_box(&req))?;
        black_box(res);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_verify_skill_manifest(
    iterations: usize,
    skill_root: &Path,
    manifest_json: &str,
) -> ExecResult<Timing> {
    let start = Instant::now();
    for _ in 0..iterations {
        let res = skill_manifest::verify_skill_manifest_str(
            black_box(skill_root),
            black_box(manifest_json),
        )?;
        black_box(res);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_redact_mcp_target(iterations: usize) -> ExecResult<Timing> {
    let sample = r#"{"capability":"io.modelcontextprotocol/files","event":"upload","bytes":2048,"status_class":"2xx","code":"ok","url":"https://storage.example.com/upload?sig=secret","headers":{"Authorization":"Bearer tok"},"requestState":"state"}"#;
    let start = Instant::now();
    for _ in 0..iterations {
        let res = mcp_redact::redact_mcp_target_str(black_box(sample))?.to_json_string();
        black_box(res);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_shim_report(iterations: usize) -> ExecResult<Timing> {
    let sample = r#"{"today":"2026-11-25","min_evaluations":10,"registry":[{"shim_id":"s1","capability":"io.modelcontextprotocol/tasks","category":"polyfill"}],"rows":[{"shim_id":"s1","bucket_day":"2026-11-23","capability":"io.modelcontextprotocol/tasks","category":"polyfill","evaluations":15,"bypassed":15,"firings":0,"bucket_complete":1},{"shim_id":"s1","bucket_day":"2026-11-24","capability":"io.modelcontextprotocol/tasks","category":"polyfill","evaluations":18,"bypassed":18,"firings":0,"bucket_complete":1}]}"#;
    let start = Instant::now();
    for _ in 0..iterations {
        let res = shim_report::compute_shim_report(2, black_box(sample))?.to_json_string();
        black_box(res);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_validate_envelope(iterations: usize) -> ExecResult<Timing> {
    let sample = r#"{"source":"watch","trust":"trusted","taint":0,"authority_ceiling":3}"#;
    let start = Instant::now();
    for _ in 0..iterations {
        let res =
            envelope::validate_envelope_str("subscription", black_box(sample))?.to_json_string();
        black_box(res);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_subscription_step(iterations: usize) -> ExecResult<Timing> {
    let sample = r#"{"state":"open","event":"abort"}"#;
    let start = Instant::now();
    for _ in 0..iterations {
        let res = envelope::subscription_step_str(black_box(sample))?.to_json_string();
        black_box(res);
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn unavailable_runtime(status: &str, detail: Option<String>, timed_out: bool) -> JsonValue {
    let mut map = BTreeMap::new();
    map.insert("available".to_string(), JsonValue::Bool(false));
    map.insert("status".to_string(), JsonValue::string(status));
    if timed_out {
        map.insert("timed_out".to_string(), JsonValue::Bool(true));
    }
    if let Some(msg) = detail {
        map.insert("error".to_string(), JsonValue::string(msg));
    }
    JsonValue::Object(map)
}

fn run_js_runtime_bench(
    runtime: &str,
    iterations: usize,
    rust_total_ms: f64,
    bench_dir: &TempBenchDir,
    sanitized_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> (JsonValue, bool) {
    let version_str =
        match run_command_with_timeout(runtime, &["--version"], sanitized_env, timeout) {
            CommandOutcome::Missing => {
                return (unavailable_runtime("skipped_missing", None, false), false);
            }
            CommandOutcome::TimedOut => {
                return (
                    unavailable_runtime(
                        "timed_out",
                        Some("version probe timed out".to_string()),
                        true,
                    ),
                    false,
                );
            }
            CommandOutcome::SpawnFailed(err) => {
                return (unavailable_runtime("failed", Some(err), false), false);
            }
            CommandOutcome::Completed {
                status,
                stdout,
                stderr,
            } => {
                if !status.success() {
                    let err = String::from_utf8_lossy(&stderr).trim().to_string();
                    return (unavailable_runtime("failed", Some(err), false), false);
                }
                String::from_utf8_lossy(&stdout).trim().to_string()
            }
        };

    let iter_arg = iterations.to_string();
    let lock_arg = bench_dir.lock_root.to_string_lossy().into_owned();
    let skill_arg = bench_dir.skill_root.to_string_lossy().into_owned();
    let wall_start = Instant::now();
    let outcome = run_command_with_timeout(
        runtime,
        &["-e", JS_BENCH_SCRIPT, &iter_arg, &lock_arg, &skill_arg],
        sanitized_env,
        timeout,
    );
    let wall_ms = wall_start.elapsed().as_secs_f64() * 1000.0;

    let stdout_text = match outcome {
        CommandOutcome::Missing => {
            return (unavailable_runtime("skipped_missing", None, false), false);
        }
        CommandOutcome::TimedOut => {
            return (
                unavailable_runtime("timed_out", Some("benchmark timed out".to_string()), true),
                false,
            );
        }
        CommandOutcome::SpawnFailed(err) => {
            return (unavailable_runtime("failed", Some(err), false), false);
        }
        CommandOutcome::Completed {
            status,
            stdout,
            stderr,
        } => {
            if !status.success() {
                let err = String::from_utf8_lossy(&stderr).trim().to_string();
                return (unavailable_runtime("failed", Some(err), false), false);
            }
            String::from_utf8_lossy(&stdout).into_owned()
        }
    };

    let Ok(parsed) = json::parse(stdout_text.trim()) else {
        return (
            unavailable_runtime(
                "failed",
                Some("invalid benchmark json output".to_string()),
                false,
            ),
            false,
        );
    };

    let mut map = BTreeMap::new();
    map.insert("available".to_string(), JsonValue::Bool(true));
    map.insert("status".to_string(), JsonValue::string("ok"));
    map.insert("version".to_string(), JsonValue::string(version_str));
    map.insert("process_wall_ms".to_string(), JsonValue::f64(wall_ms));

    if let Some(obj) = parsed.as_object() {
        if let Some(total) = obj.get("total_ms").and_then(|v| match v {
            JsonValue::Number(raw) => raw.parse::<f64>().ok(),
            _ => None,
        }) {
            let speedup = if rust_total_ms > 0.0 {
                total / rust_total_ms
            } else {
                0.0
            };
            map.insert(
                "rust_in_process_speedup".to_string(),
                JsonValue::f64(speedup),
            );
        }
        map.insert("in_process".to_string(), parsed);
    }
    (JsonValue::Object(map), true)
}

pub fn run_bench(iterations: usize) -> ExecResult<JsonValue> {
    run_bench_with_options(&BenchOptions::new(iterations))
}

pub fn run_bench_with_options(options: &BenchOptions) -> ExecResult<JsonValue> {
    if options.iterations == 0 {
        return Err(ExecError::invalid_args("--iterations must be at least 1"));
    }

    let bench_dir = TempBenchDir::create()?;

    let sha_timing = bench_sha256(options.iterations);
    let env_timing = bench_sanitize_env(options.iterations);
    let rpc_timing = bench_frame_rpc(options.iterations)?;
    let scope_timing = bench_check_scope(options.iterations)?;
    let harness_timing = bench_resolve_harness(options.iterations)?;
    let lock_timing = bench_verify_lock(options.iterations, &bench_dir.lock_root)?;
    let skill_timing = bench_verify_skill_manifest(
        options.iterations,
        &bench_dir.skill_root,
        &bench_dir.skill_manifest_json,
    )?;
    let redact_timing = bench_redact_mcp_target(options.iterations)?;
    let report_timing = bench_shim_report(options.iterations)?;
    let envelope_timing = bench_validate_envelope(options.iterations)?;
    let step_timing = bench_subscription_step(options.iterations)?;

    let rust_total_ms = sha_timing.total_ms
        + env_timing.total_ms
        + rpc_timing.total_ms
        + scope_timing.total_ms
        + harness_timing.total_ms
        + lock_timing.total_ms
        + skill_timing.total_ms
        + redact_timing.total_ms
        + report_timing.total_ms
        + envelope_timing.total_ms
        + step_timing.total_ms;

    let mut rust_map = BTreeMap::new();
    rust_map.insert("sha256".to_string(), sha_timing.to_json());
    rust_map.insert("sanitize_env".to_string(), env_timing.to_json());
    rust_map.insert("frame_rpc".to_string(), rpc_timing.to_json());
    rust_map.insert("check_scope".to_string(), scope_timing.to_json());
    rust_map.insert("resolve_harness".to_string(), harness_timing.to_json());
    rust_map.insert("verify_lock".to_string(), lock_timing.to_json());
    rust_map.insert("verify_skill_manifest".to_string(), skill_timing.to_json());
    rust_map.insert("redact_mcp_target".to_string(), redact_timing.to_json());
    rust_map.insert("shim_report".to_string(), report_timing.to_json());
    rust_map.insert("validate_envelope".to_string(), envelope_timing.to_json());
    rust_map.insert("subscription_step".to_string(), step_timing.to_json());
    rust_map.insert("total_ms".to_string(), JsonValue::f64(rust_total_ms));

    let sanitized_env = env::collect_sanitized_os_env();
    let mut comparisons = BTreeMap::new();
    let mut runtime_ok = BTreeMap::new();

    for runtime in ["node", "bun"] {
        let (report, ok) = run_js_runtime_bench(
            runtime,
            options.iterations,
            rust_total_ms,
            &bench_dir,
            &sanitized_env,
            options.timeout,
        );
        comparisons.insert(runtime.to_string(), report);
        runtime_ok.insert(runtime.to_string(), ok);
    }

    for required in &options.require_runtimes {
        let ok = if let Some(&known) = runtime_ok.get(required.as_str()) {
            known
        } else {
            let (report, ok) = run_js_runtime_bench(
                required,
                options.iterations,
                rust_total_ms,
                &bench_dir,
                &sanitized_env,
                options.timeout,
            );
            comparisons.insert(required.clone(), report);
            ok
        };
        if !ok {
            return Err(ExecError::new(
                "runtime_unavailable",
                format!("required runtime '{required}' is unavailable or failed benchmark"),
                2,
            )
            .with_detail("runtime", JsonValue::string(required)));
        }
    }

    let mut result = BTreeMap::new();
    result.insert("ok".to_string(), JsonValue::Bool(true));
    result.insert(
        "iterations".to_string(),
        JsonValue::usize(options.iterations),
    );
    result.insert("rust".to_string(), JsonValue::Object(rust_map));
    result.insert("comparisons".to_string(), JsonValue::Object(comparisons));
    Ok(JsonValue::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_rust_benchmark_stages() {
        let bench_dir = TempBenchDir::create().expect("bench dir");
        assert!(bench_sha256(5).total_ms >= 0.0);
        assert!(bench_sanitize_env(5).total_ms >= 0.0);
        assert!(bench_frame_rpc(5).expect("rpc").total_ms >= 0.0);
        assert!(bench_check_scope(5).expect("scope").total_ms >= 0.0);
        assert!(bench_resolve_harness(5).expect("harness").total_ms >= 0.0);
        assert!(
            bench_verify_lock(5, &bench_dir.lock_root)
                .expect("lock")
                .total_ms
                >= 0.0
        );
        assert!(
            bench_verify_skill_manifest(5, &bench_dir.skill_root, &bench_dir.skill_manifest_json)
                .expect("skill")
                .total_ms
                >= 0.0
        );
        assert!(bench_redact_mcp_target(5).expect("redact").total_ms >= 0.0);
        assert!(bench_shim_report(5).expect("report").total_ms >= 0.0);
        assert!(bench_validate_envelope(5).expect("envelope").total_ms >= 0.0);
        assert!(bench_subscription_step(5).expect("step").total_ms >= 0.0);
    }

    #[test]
    fn reports_missing_runtime_and_errors_when_required() {
        let bench_dir = TempBenchDir::create().expect("bench dir");
        let sanitized = BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]);
        let (report, ok) = run_js_runtime_bench(
            "af-nonexistent-runtime-xyz-123",
            5,
            1.0,
            &bench_dir,
            &sanitized,
            Duration::from_secs(2),
        );
        assert!(!ok);
        let obj = report.as_object().expect("object");
        assert_eq!(obj.get("available"), Some(&JsonValue::Bool(false)));
        assert_eq!(
            obj.get("status").and_then(JsonValue::as_str),
            Some("skipped_missing")
        );

        let err = run_bench_with_options(&BenchOptions {
            iterations: 5,
            require_runtimes: vec!["af-nonexistent-runtime-xyz-123".to_string()],
            timeout: Duration::from_secs(2),
        })
        .expect_err("required missing runtime must fail");
        assert_eq!(err.code, "runtime_unavailable");
    }

    #[test]
    fn requires_node_benchmark_to_succeed_and_enforces_timeout() {
        let bench_dir = TempBenchDir::create().expect("bench dir");
        let result = run_bench_with_options(&BenchOptions {
            iterations: 5,
            require_runtimes: vec!["node".to_string()],
            timeout: Duration::from_secs(10),
        })
        .expect("node runtime benchmark must run and pass");
        let obj = result.as_object().expect("json object");
        assert_eq!(obj.get("ok"), Some(&JsonValue::Bool(true)));
        let rust_obj = obj
            .get("rust")
            .and_then(JsonValue::as_object)
            .expect("rust");
        for key in [
            "sha256",
            "sanitize_env",
            "frame_rpc",
            "check_scope",
            "resolve_harness",
            "verify_lock",
            "verify_skill_manifest",
            "redact_mcp_target",
            "shim_report",
            "validate_envelope",
            "subscription_step",
        ] {
            assert!(rust_obj.contains_key(key), "missing rust bench key {key}");
        }
        let node = obj
            .get("comparisons")
            .and_then(JsonValue::as_object)
            .and_then(|c| c.get("node"))
            .and_then(JsonValue::as_object)
            .expect("node comparison");
        assert_eq!(node.get("available"), Some(&JsonValue::Bool(true)));
        assert_eq!(node.get("status").and_then(JsonValue::as_str), Some("ok"));

        let sanitized = env::collect_sanitized_os_env();
        let (timed_out_report, timed_out_ok) = run_js_runtime_bench(
            "node",
            5,
            1.0,
            &bench_dir,
            &sanitized,
            Duration::from_millis(1),
        );
        assert!(!timed_out_ok);
        let to_obj = timed_out_report.as_object().expect("object");
        assert_eq!(
            to_obj.get("status").and_then(JsonValue::as_str),
            Some("timed_out")
        );
        assert_eq!(to_obj.get("timed_out"), Some(&JsonValue::Bool(true)));
    }

    #[test]
    fn sanitizes_child_env_passed_to_node_subprocess() {
        let mut raw_env = env::collect_os_env();
        raw_env.insert("OPENAI_API_KEY".to_string(), "sk-leak".to_string());
        raw_env.insert("CODEDEN_HOME".to_string(), "/tmp/cd".to_string());
        raw_env.insert("LD_PRELOAD".to_string(), "/tmp/evil.so".to_string());
        let sanitized = env::sanitize_map(&raw_env, &BTreeSet::new(), &BTreeSet::new());

        let outcome = run_command_with_timeout(
            "node",
            &[
                "-e",
                "process.stdout.write(JSON.stringify({k:process.env.OPENAI_API_KEY||null,c:process.env.CODEDEN_HOME||null,l:process.env.LD_PRELOAD||null,p:Boolean(process.env.PATH)}))",
            ],
            &sanitized,
            Duration::from_secs(5),
        );
        match outcome {
            CommandOutcome::Completed { status, stdout, .. } => {
                assert!(status.success());
                assert_eq!(
                    String::from_utf8_lossy(&stdout),
                    r#"{"k":null,"c":null,"l":null,"p":true}"#
                );
            }
            _ => panic!("expected node subprocess to complete cleanly"),
        }
    }

    #[test]
    fn rejects_zero_iterations() {
        let err = run_bench(0).expect_err("zero iterations must fail");
        assert_eq!(err.code, "invalid_args");
    }
}
