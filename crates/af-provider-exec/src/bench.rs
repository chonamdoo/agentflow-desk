use std::collections::{BTreeMap, BTreeSet};
use std::hint::black_box;
use std::io::Cursor;
use std::process::Command;
use std::time::Instant;

use crate::env;
use crate::error::{ExecError, ExecResult};
use crate::json::{self, JsonValue};
use crate::rpc;
use crate::sha256;

const JS_BENCH_SCRIPT: &str = r#"
const { createHash } = require("node:crypto");
const iterations = Number(process.argv[1] || "1000");
const payload = Buffer.alloc(4096, 0x61);
const envObj = {};
for (let i = 0; i < 20; i++) envObj["SAFE_VAR_" + i] = "value_" + i;
for (let i = 0; i < 10; i++) envObj["SVC_" + i + "_API_KEY"] = "secret_" + i;
for (let i = 0; i < 10; i++) envObj["SVC_" + i + "_TOKEN"] = "tok_" + i;
const allow = new Set(["SVC_0_API_KEY"]);
const strip = new Set(["SAFE_VAR_0"]);
const suffix = /_(?:KEY|TOKEN|SECRET|PASSWORD|CREDENTIAL|CREDENTIALS)$/i;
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
    if (strip.has(k)) continue;
    if (suffix.test(k) && !allow.has(k)) continue;
    out[k] = envObj[k];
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
    for idx in 0..20 {
        env_map.insert(format!("SAFE_VAR_{idx}"), format!("value_{idx}"));
    }
    for idx in 0..10 {
        env_map.insert(format!("SVC_{idx}_API_KEY"), format!("secret_{idx}"));
        env_map.insert(format!("SVC_{idx}_TOKEN"), format!("tok_{idx}"));
    }
    let allow = BTreeSet::from(["SVC_0_API_KEY".to_string()]);
    let strip = BTreeSet::from(["SAFE_VAR_0".to_string()]);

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

fn run_js_runtime_bench(runtime: &str, iterations: usize, rust_total_ms: f64) -> JsonValue {
    let mut map = BTreeMap::new();
    let version = Command::new(runtime).arg("--version").output();
    let Ok(version_out) = version else {
        map.insert("available".to_string(), JsonValue::Bool(false));
        return JsonValue::Object(map);
    };
    if !version_out.status.success() {
        map.insert("available".to_string(), JsonValue::Bool(false));
        return JsonValue::Object(map);
    }
    let version_str = String::from_utf8_lossy(&version_out.stdout)
        .trim()
        .to_string();

    let wall_start = Instant::now();
    let output = Command::new(runtime)
        .arg("-e")
        .arg(JS_BENCH_SCRIPT)
        .arg(iterations.to_string())
        .output();
    let wall_ms = wall_start.elapsed().as_secs_f64() * 1000.0;

    let Ok(out) = output else {
        map.insert("available".to_string(), JsonValue::Bool(false));
        return JsonValue::Object(map);
    };
    if !out.status.success() {
        map.insert("available".to_string(), JsonValue::Bool(false));
        return JsonValue::Object(map);
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let Ok(parsed) = json::parse(stdout.trim()) else {
        map.insert("available".to_string(), JsonValue::Bool(false));
        return JsonValue::Object(map);
    };

    map.insert("available".to_string(), JsonValue::Bool(true));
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
    JsonValue::Object(map)
}

pub fn run_bench(iterations: usize) -> ExecResult<JsonValue> {
    if iterations == 0 {
        return Err(ExecError::invalid_args("--iterations must be at least 1"));
    }

    let sha_timing = bench_sha256(iterations);
    let env_timing = bench_sanitize_env(iterations);
    let rpc_timing = bench_frame_rpc(iterations)?;
    let rust_total_ms = sha_timing.total_ms + env_timing.total_ms + rpc_timing.total_ms;

    let mut rust_map = BTreeMap::new();
    rust_map.insert("sha256".to_string(), sha_timing.to_json());
    rust_map.insert("sanitize_env".to_string(), env_timing.to_json());
    rust_map.insert("frame_rpc".to_string(), rpc_timing.to_json());
    rust_map.insert("total_ms".to_string(), JsonValue::f64(rust_total_ms));

    let mut comparisons = BTreeMap::new();
    comparisons.insert(
        "node".to_string(),
        run_js_runtime_bench("node", iterations, rust_total_ms),
    );
    comparisons.insert(
        "bun".to_string(),
        run_js_runtime_bench("bun", iterations, rust_total_ms),
    );

    let mut result = BTreeMap::new();
    result.insert("ok".to_string(), JsonValue::Bool(true));
    result.insert("iterations".to_string(), JsonValue::usize(iterations));
    result.insert("rust".to_string(), JsonValue::Object(rust_map));
    result.insert("comparisons".to_string(), JsonValue::Object(comparisons));
    Ok(JsonValue::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_small_benchmark_successfully() {
        let result = run_bench(5).expect("bench must succeed");
        let obj = result.as_object().expect("json object");
        assert_eq!(obj.get("ok"), Some(&JsonValue::Bool(true)));
        assert_eq!(obj.get("iterations").and_then(JsonValue::as_u64), Some(5));
        assert!(obj.contains_key("rust"));
        assert!(obj.contains_key("comparisons"));
    }

    #[test]
    fn rejects_zero_iterations() {
        let err = run_bench(0).expect_err("zero iterations must fail");
        assert_eq!(err.code, "invalid_args");
    }
}
