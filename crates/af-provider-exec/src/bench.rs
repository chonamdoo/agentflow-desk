use std::collections::{BTreeMap, BTreeSet};
use std::hint::black_box;
use std::io::{Cursor, ErrorKind, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use crate::env;
use crate::error::{ExecError, ExecResult};
use crate::json::{self, JsonValue};
use crate::rpc;
use crate::sha256;

const DEFAULT_RUNTIME_TIMEOUT: Duration = Duration::from_secs(10);

const JS_BENCH_SCRIPT: &str = r#"
const { createHash } = require("node:crypto");
const iterations = Number(process.argv[1] || "1000");
const payload = Buffer.alloc(4096, 0x61);
const envObj = {};
for (let i = 0; i < 10; i++) envObj["PATH"] = "/usr/bin";
for (let i = 0; i < 20; i++) envObj["XDG_VAR_" + i] = "value_" + i;
for (let i = 0; i < 10; i++) envObj["SVC_" + i + "_API_KEY"] = "secret_" + i;
for (let i = 0; i < 10; i++) envObj["SVC_" + i + "_TOKEN"] = "tok_" + i;
const allow = new Set(["SVC_0_API_KEY"]);
const strip = new Set(["XDG_VAR_0"]);
const suffix = /_(?:KEY|SECRET|TOKEN|PASSWORD|PASS|CREDENTIAL|CREDENTIALS|AUTH)$/i;
const rpcSample = [
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}',
  '{"jsonrpc":"2.0","method":"session/update","params":{"text":"hello"}}',
  '{"jsonrpc":"2.0","id":1,"result":{"ok":true}}'
].join("\n") + "\n";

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

process.stdout.write(JSON.stringify({
  sha256_ms: shaMs,
  sanitize_env_ms: envMs,
  frame_rpc_ms: rpcMs,
  total_ms: shaMs + envMs + rpcMs,
  sink_len: sink.length + envCount + rpcBytes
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
    let wall_start = Instant::now();
    let outcome = run_command_with_timeout(
        runtime,
        &["-e", JS_BENCH_SCRIPT, &iter_arg],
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

    let sha_timing = bench_sha256(options.iterations);
    let env_timing = bench_sanitize_env(options.iterations);
    let rpc_timing = bench_frame_rpc(options.iterations)?;
    let rust_total_ms = sha_timing.total_ms + env_timing.total_ms + rpc_timing.total_ms;

    let mut rust_map = BTreeMap::new();
    rust_map.insert("sha256".to_string(), sha_timing.to_json());
    rust_map.insert("sanitize_env".to_string(), env_timing.to_json());
    rust_map.insert("frame_rpc".to_string(), rpc_timing.to_json());
    rust_map.insert("total_ms".to_string(), JsonValue::f64(rust_total_ms));

    let sanitized_env = env::collect_sanitized_os_env();
    let mut comparisons = BTreeMap::new();
    let mut runtime_ok = BTreeMap::new();

    for runtime in ["node", "bun"] {
        let (report, ok) = run_js_runtime_bench(
            runtime,
            options.iterations,
            rust_total_ms,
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
        let sha = bench_sha256(5);
        let env_res = bench_sanitize_env(5);
        let rpc_res = bench_frame_rpc(5).expect("rpc bench");
        assert!(sha.total_ms >= 0.0);
        assert!(env_res.total_ms >= 0.0);
        assert!(rpc_res.total_ms >= 0.0);
    }

    #[test]
    fn reports_missing_runtime_and_errors_when_required() {
        let sanitized = BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]);
        let (report, ok) = run_js_runtime_bench(
            "af-nonexistent-runtime-xyz-123",
            5,
            1.0,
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
        let result = run_bench_with_options(&BenchOptions {
            iterations: 5,
            require_runtimes: vec!["node".to_string()],
            timeout: Duration::from_secs(10),
        })
        .expect("node runtime benchmark must run and pass");
        let obj = result.as_object().expect("json object");
        assert_eq!(obj.get("ok"), Some(&JsonValue::Bool(true)));
        let node = obj
            .get("comparisons")
            .and_then(JsonValue::as_object)
            .and_then(|c| c.get("node"))
            .and_then(JsonValue::as_object)
            .expect("node comparison");
        assert_eq!(node.get("available"), Some(&JsonValue::Bool(true)));
        assert_eq!(node.get("status").and_then(JsonValue::as_str), Some("ok"));

        let sanitized = env::collect_sanitized_os_env();
        let (timed_out_report, timed_out_ok) =
            run_js_runtime_bench("node", 5, 1.0, &sanitized, Duration::from_millis(1));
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
