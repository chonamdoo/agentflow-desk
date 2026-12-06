use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hint::black_box;
use std::io::{Cursor, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use crate::egress_ip;
use crate::env;
use crate::envelope;
use crate::error::{ExecError, ExecResult};
use crate::harness;
use crate::json::JsonValue;
use crate::lock::{self, VerifyLockRequest};
use crate::mcp_redact;
use crate::rpc;
use crate::scope;
use crate::sha256;
use crate::shim_report;
use crate::skill_manifest;

const DEFAULT_RUNTIME_TIMEOUT: Duration = Duration::from_secs(15);

const HOTPATH_KEYS: [&str; 12] = [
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
    "check_egress_ip",
];

#[derive(Debug, Clone)]
pub struct BenchOptions {
    pub iterations: usize,
    pub timeout: Duration,
}

impl BenchOptions {
    pub fn new(iterations: usize) -> Self {
        Self {
            iterations,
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
    sha_sample_path: PathBuf,
    skill_manifest_json: String,
}

fn io_err(err: impl std::fmt::Display) -> ExecError {
    ExecError::io(err.to_string())
}

impl TempBenchDir {
    fn create() -> ExecResult<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io_err)?
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-provider-exec-bench-{}-{nanos}",
            std::process::id()
        ));
        let lock_root = root.join("lock");
        let skill_root = root.join("skill");
        let sha_sample_path = root.join("sha256-sample.bin");
        fs::create_dir_all(&lock_root)
            .and_then(|()| fs::create_dir_all(skill_root.join("references")))
            .map_err(io_err)?;

        let af_bin = lock_root.join("af");
        let provider_bin = lock_root.join("claude");
        let payload = b"#!/bin/sh\nexit 0\n";
        fs::write(&af_bin, payload)
            .and_then(|()| fs::write(&provider_bin, payload))
            .and_then(|()| fs::write(&sha_sample_path, [b'a'; 4096]))
            .map_err(io_err)?;
        #[cfg(unix)]
        for path in [&af_bin, &provider_bin] {
            let mut perms = fs::metadata(path).map_err(io_err)?.permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).map_err(io_err)?;
        }
        let provider_sha = sha256::digest_hex(payload);
        let lock_json = format!(
            r#"{{"schema":1,"af":{{"path":"{}"}},"providers":{{"claude":{{"path":"{}","sha256":"{}"}}}}}}"#,
            af_bin.display(),
            provider_bin.display(),
            provider_sha
        );
        fs::write(lock_root.join("tools.lock.json"), lock_json).map_err(io_err)?;

        let skill_bytes = b"# Benchmark Skill\nRuns deterministic checks.\n";
        let ref_bytes = b"Reference checklist contents for benchmark.\n";
        fs::write(skill_root.join("SKILL.md"), skill_bytes)
            .and_then(|()| fs::write(skill_root.join("references/guide.md"), ref_bytes))
            .map_err(io_err)?;
        let skill_manifest_json = format!(
            r#"{{"resources":[{{"uri":"SKILL.md","digest":"sha256:{}","size":{}}},{{"uri":"references/guide.md","digest":"sha256:{}","size":{}}}]}}"#,
            sha256::digest_hex(skill_bytes),
            skill_bytes.len(),
            sha256::digest_hex(ref_bytes),
            ref_bytes.len()
        );
        fs::write(skill_root.join("manifest.json"), &skill_manifest_json).map_err(io_err)?;

        Ok(Self {
            root,
            lock_root,
            skill_root,
            sha_sample_path,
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
    SpawnFailed,
    Completed { status: ExitStatus, stdout: Vec<u8> },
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
        Err(_) => return CommandOutcome::SpawnFailed,
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let out_handle = std::thread::spawn(move || stdout.map(read_all_pipe).unwrap_or_default());
    let err_handle = std::thread::spawn(move || stderr.map(read_all_pipe).unwrap_or_default());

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
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let out_bytes = out_handle.join().unwrap_or_default();
    let _ = err_handle.join();

    match status {
        Some(status) => CommandOutcome::Completed {
            status,
            stdout: out_bytes,
        },
        None => CommandOutcome::TimedOut,
    }
}

fn median3_f64(mut a: f64, mut b: f64, mut c: f64) -> f64 {
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    if b > c {
        std::mem::swap(&mut b, &mut c);
    }
    if a > b {
        b = a;
    }
    b
}

fn measure_program_startup_ms(
    program: &str,
    args: &[&str],
    sanitized_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Option<f64> {
    let mut samples = [0.0f64; 3];
    for slot in &mut samples {
        let start = Instant::now();
        match run_command_with_timeout(program, args, sanitized_env, timeout) {
            CommandOutcome::Completed { status, stdout }
                if status.success() && !stdout.is_empty() =>
            {
                *slot = start.elapsed().as_secs_f64() * 1000.0;
            }
            _ => return None,
        }
    }
    Some(median3_f64(samples[0], samples[1], samples[2]))
}

fn resolve_cli_exe(current_exe: &Path) -> Option<PathBuf> {
    let name = current_exe.file_name()?.to_str()?;
    let (bin_name, bench_bin_name) = if cfg!(windows) {
        ("af-provider-exec.exe", "af-provider-exec-bench.exe")
    } else {
        ("af-provider-exec", "af-provider-exec-bench")
    };
    if name == bin_name {
        return Some(current_exe.to_path_buf());
    }
    if name == bench_bin_name {
        let sibling = current_exe.with_file_name(bin_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    None
}

fn measure_rust_cli(
    args: &[&str],
    sanitized_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Option<f64> {
    let current_exe = std::env::current_exe().ok()?;
    let cli_exe = resolve_cli_exe(&current_exe)?;
    measure_program_startup_ms(cli_exe.to_str()?, args, sanitized_env, timeout)
}

fn bench_sha256(iterations: usize) -> Timing {
    let payload = vec![b'a'; 4096];
    let mut hex_buf = [0u8; 64];
    let start = Instant::now();
    for _ in 0..iterations {
        sha256::digest_hex_into(black_box(&payload), &mut hex_buf);
        black_box(hex_buf[0]);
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
    let mut out = String::with_capacity(1024);

    let start = Instant::now();
    for _ in 0..iterations {
        out.clear();
        env::sanitize_to_json_into(black_box(&env_map), &allow, &strip, &mut out);
        black_box(out.len());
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

fn bench_write_json(
    iterations: usize,
    sample: &str,
    write_fn: fn(&str, &mut String) -> ExecResult<()>,
) -> ExecResult<Timing> {
    let mut out = String::with_capacity(256);
    let start = Instant::now();
    for _ in 0..iterations {
        out.clear();
        write_fn(black_box(sample), &mut out)?;
        black_box(out.len());
    }
    Ok(Timing::from_elapsed(
        start.elapsed().as_secs_f64(),
        iterations,
    ))
}

fn bench_redact_mcp_target(iterations: usize) -> ExecResult<Timing> {
    bench_write_json(
        iterations,
        r#"{"capability":"io.modelcontextprotocol/files","event":"upload","bytes":2048,"status_class":"2xx","code":"ok","url":"https://storage.example.com/upload?sig=secret","headers":{"Authorization":"Bearer tok"},"requestState":"state"}"#,
        mcp_redact::redact_mcp_target_write_json,
    )
}

fn bench_shim_report(iterations: usize) -> ExecResult<Timing> {
    bench_write_json(
        iterations,
        r#"{"today":"2026-11-25","min_evaluations":10,"registry":[{"shim_id":"s1","capability":"io.modelcontextprotocol/tasks","category":"polyfill"}],"rows":[{"shim_id":"s1","bucket_day":"2026-11-23","capability":"io.modelcontextprotocol/tasks","category":"polyfill","evaluations":15,"bypassed":15,"firings":0,"bucket_complete":1},{"shim_id":"s1","bucket_day":"2026-11-24","capability":"io.modelcontextprotocol/tasks","category":"polyfill","evaluations":18,"bypassed":18,"firings":0,"bucket_complete":1}]}"#,
        |s, out| shim_report::compute_shim_report_write_json(2, s, out),
    )
}

fn bench_validate_envelope(iterations: usize) -> ExecResult<Timing> {
    bench_write_json(
        iterations,
        r#"{"source":"watch","trust":"trusted","taint":0,"authority_ceiling":3}"#,
        envelope::validate_subscription_write_json,
    )
}

fn bench_subscription_step(iterations: usize) -> ExecResult<Timing> {
    bench_write_json(
        iterations,
        r#"{"state":"open","event":"abort"}"#,
        envelope::subscription_step_write_json,
    )
}

fn bench_check_egress_ip(iterations: usize) -> Timing {
    let samples = [
        "93.184.216.34",
        "2606:4700:4700::1111",
        "::ffff:127.0.0.1",
        "100.64.0.1",
    ];
    let mut out = String::with_capacity(96);
    let mut acc = 0usize;
    let start = Instant::now();
    for i in 0..iterations {
        out.clear();
        match egress_ip::check_egress_ip_write_json(black_box(samples[i & 3]), false, &mut out) {
            Ok(()) => acc += out.len(),
            Err(err) => acc += err.code.len(),
        }
    }
    black_box(acc);
    Timing::from_elapsed(start.elapsed().as_secs_f64(), iterations)
}

pub fn run_bench(iterations: usize) -> ExecResult<JsonValue> {
    run_bench_with_options(&BenchOptions::new(iterations))
}

fn run_rust_stage(key: &str, iterations: usize, bench_dir: &TempBenchDir) -> ExecResult<Timing> {
    match key {
        "sha256" => Ok(bench_sha256(iterations)),
        "sanitize_env" => Ok(bench_sanitize_env(iterations)),
        "frame_rpc" => bench_frame_rpc(iterations),
        "check_scope" => bench_check_scope(iterations),
        "resolve_harness" => bench_resolve_harness(iterations),
        "verify_lock" => bench_verify_lock(iterations, &bench_dir.lock_root),
        "verify_skill_manifest" => bench_verify_skill_manifest(
            iterations,
            &bench_dir.skill_root,
            &bench_dir.skill_manifest_json,
        ),
        "redact_mcp_target" => bench_redact_mcp_target(iterations),
        "shim_report" => bench_shim_report(iterations),
        "validate_envelope" => bench_validate_envelope(iterations),
        "subscription_step" => bench_subscription_step(iterations),
        "check_egress_ip" => Ok(bench_check_egress_ip(iterations)),
        _ => Err(ExecError::invalid_args(key)),
    }
}

pub fn run_bench_with_options(options: &BenchOptions) -> ExecResult<JsonValue> {
    if options.iterations == 0 {
        return Err(ExecError::invalid_args("--iterations must be at least 1"));
    }

    let bench_dir = TempBenchDir::create()?;

    let mut rust_timings = BTreeMap::new();
    for key in HOTPATH_KEYS {
        let mut a = run_rust_stage(key, options.iterations, &bench_dir)?;
        let mut b = run_rust_stage(key, options.iterations, &bench_dir)?;
        let mut c = run_rust_stage(key, options.iterations, &bench_dir)?;
        if a.total_ms > b.total_ms {
            std::mem::swap(&mut a, &mut b);
        }
        if b.total_ms > c.total_ms {
            std::mem::swap(&mut b, &mut c);
        }
        if a.total_ms > b.total_ms {
            b = a;
        }
        rust_timings.insert(key, b);
    }

    let rust_total_ms: f64 = rust_timings.values().map(|t| t.total_ms).sum();

    let sanitized_env = env::collect_sanitized_os_env();
    let rust_startup_ms = measure_rust_cli(&["--version"], &sanitized_env, options.timeout);
    let rust_sha256_cli_ms = bench_dir
        .sha_sample_path
        .to_str()
        .and_then(|s| measure_rust_cli(&["sha256", "--file", s], &sanitized_env, options.timeout));

    let mut rust_map = BTreeMap::new();
    for (&key, &timing) in &rust_timings {
        rust_map.insert(key.to_string(), timing.to_json());
    }
    if let Some(startup) = rust_startup_ms {
        rust_map.insert("startup_ms".to_string(), JsonValue::f64(startup));
    }
    if let Some(sha_cli) = rust_sha256_cli_ms {
        rust_map.insert("sha256_cli_wall_ms".to_string(), JsonValue::f64(sha_cli));
    }
    rust_map.insert("total_ms".to_string(), JsonValue::f64(rust_total_ms));

    let mut result = BTreeMap::new();
    result.insert("ok".to_string(), JsonValue::Bool(true));
    result.insert(
        "iterations".to_string(),
        JsonValue::usize(options.iterations),
    );
    result.insert("rust".to_string(), JsonValue::Object(rust_map));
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
        assert!(bench_check_egress_ip(5).total_ms >= 0.0);
    }

    #[test]
    fn runs_full_rust_benchmark_report() {
        let result = run_bench_with_options(&BenchOptions::new(5))
            .expect("pure-rust benchmark must succeed");
        let obj = result.as_object().expect("json object");
        assert_eq!(obj.get("ok"), Some(&JsonValue::Bool(true)));
        assert_eq!(obj.get("iterations"), Some(&JsonValue::usize(5)));
        let rust_obj = obj
            .get("rust")
            .and_then(JsonValue::as_object)
            .expect("rust");
        for key in HOTPATH_KEYS {
            let entry = rust_obj
                .get(key)
                .and_then(JsonValue::as_object)
                .unwrap_or_else(|| panic!("missing rust bench key {key}"));
            assert!(entry.contains_key("total_ms"), "missing total_ms for {key}");
            assert!(
                entry.contains_key("ops_per_sec"),
                "missing ops_per_sec for {key}"
            );
            assert!(
                entry.contains_key("ns_per_op"),
                "missing ns_per_op for {key}"
            );
        }
        assert!(rust_obj.contains_key("total_ms"));
    }

    #[test]
    fn reports_missing_subprocess_command() {
        let sanitized = BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]);
        let outcome = run_command_with_timeout(
            "af-nonexistent-runtime-xyz-123",
            &["--version"],
            &sanitized,
            Duration::from_secs(2),
        );
        assert!(matches!(outcome, CommandOutcome::Missing));
    }

    #[cfg(unix)]
    #[test]
    fn enforces_subprocess_timeout() {
        let sanitized = env::collect_sanitized_os_env();
        let outcome = run_command_with_timeout(
            "sh",
            &["-c", "sleep 2"],
            &sanitized,
            Duration::from_millis(20),
        );
        assert!(matches!(outcome, CommandOutcome::TimedOut));
    }

    #[cfg(unix)]
    #[test]
    fn sanitizes_child_env_passed_to_subprocess() {
        let mut raw_env = env::collect_os_env();
        raw_env.insert("OPENAI_API_KEY".to_string(), "sk-leak".to_string());
        raw_env.insert("CODEDEN_HOME".to_string(), "/tmp/cd".to_string());
        raw_env.insert("LD_PRELOAD".to_string(), "/tmp/evil.so".to_string());
        let sanitized = env::sanitize_map(&raw_env, &BTreeSet::new(), &BTreeSet::new());

        let outcome = run_command_with_timeout(
            "sh",
            &[
                "-c",
                r#"printf '%s|%s|%s|%s' "${OPENAI_API_KEY:-}" "${CODEDEN_HOME:-}" "${LD_PRELOAD:-}" "${PATH:+1}""#,
            ],
            &sanitized,
            Duration::from_secs(5),
        );
        match outcome {
            CommandOutcome::Completed { status, stdout } => {
                assert!(status.success());
                assert_eq!(String::from_utf8_lossy(&stdout), "|||1");
            }
            _ => panic!("expected subprocess to complete cleanly"),
        }
    }

    #[test]
    fn rejects_zero_iterations() {
        let err = run_bench(0).expect_err("zero iterations must fail");
        assert_eq!(err.code, "invalid_args");
    }

    #[test]
    fn resolves_sibling_cli_binary_for_bench_executable() {
        let bench_dir = TempBenchDir::create().expect("bench dir");
        let bin_name = if cfg!(windows) {
            "af-provider-exec.exe"
        } else {
            "af-provider-exec"
        };
        let bench_name = if cfg!(windows) {
            "af-provider-exec-bench.exe"
        } else {
            "af-provider-exec-bench"
        };
        let deps_bin = bench_dir.root.join("deps/af-provider-exec-deadbeef");
        assert!(resolve_cli_exe(&deps_bin).is_none());

        let bench_path = bench_dir.root.join(bench_name);
        assert!(resolve_cli_exe(&bench_path).is_none());

        let sibling_path = bench_dir.root.join(bin_name);
        fs::write(&sibling_path, b"bin").expect("write sibling");
        assert_eq!(resolve_cli_exe(&bench_path), Some(sibling_path.clone()));
        assert_eq!(resolve_cli_exe(&sibling_path), Some(sibling_path));
    }
}
