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
use crate::json::{self, JsonValue};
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

const MANDATORY_PARITY_HOTPATHS: [&str; 11] = [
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

const JS_BENCH_MJS: &str = concat!(
    r#"import{createHash}from"node:crypto";import{readFileSync}from"node:fs";import{join}from"node:path";import{pathToFileURL}from"node:url";"#,
    r#"const[,,distPath,iterRaw,lockRoot,skillRoot]=process.argv;const iterations=Number(iterRaw||"1000");"#,
    r#"const ls=performance.now();const twins=await import(pathToFileURL(distPath).href);const moduleLoadMs=performance.now()-ls;"#,
    r#"const payload=Buffer.alloc(4096,0x61);const envObj={PATH:"/usr/bin"};"#,
    r#"for(let i=0;i<20;i++)envObj["XDG_VAR_"+i]="value_"+i;"#,
    r#"for(let i=0;i<10;i++){envObj["SVC_"+i+"_API_KEY"]="secret_"+i;envObj["SVC_"+i+"_TOKEN"]="tok_"+i;}"#,
    r#"const envOpts={allowKeys:["SVC_0_API_KEY"],stripKeys:["XDG_VAR_0"]};"#,
    r#"const rpcSample='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}\n{"jsonrpc":"2.0","method":"session/update","params":{"text":"hello"}}\n{"jsonrpc":"2.0","id":1,"result":{"ok":true}}\n';"#,
    r#"const sampleScope={run:"r-bench",attempt:0,statusFile:"/tmp/bench-status.json",afPath:"/usr/local/bin/af"};"#,
    r#"const noNativeOpts={nativeExecPath:"__bench_ts_only__"};"#,
    r#"const skillManifestRaw=readFileSync(join(skillRoot,"manifest.json"),"utf8");"#,
    r#"const redactSample='{"capability":"io.modelcontextprotocol/files","event":"upload","bytes":2048,"status_class":"2xx","code":"ok","url":"https://storage.example.com/upload?sig=secret","headers":{"Authorization":"Bearer tok"},"requestState":"state"}';"#,
    r#"const shimReportSample='{"today":"2026-11-25","zeroDays":2,"minEvaluations":10,"registry":[{"shimId":"s1","capability":"io.modelcontextprotocol/tasks","category":"polyfill"}],"rows":[{"shimId":"s1","bucketDay":"2026-11-23","capability":"io.modelcontextprotocol/tasks","category":"polyfill","evaluations":15,"bypassed":15,"firings":0,"bucketComplete":true,"lastFiredAt":null},{"shimId":"s1","bucketDay":"2026-11-24","capability":"io.modelcontextprotocol/tasks","category":"polyfill","evaluations":18,"bypassed":18,"firings":0,"bucketComplete":true,"lastFiredAt":null}]}';"#,
    r#"const envelopeSample='{"source":"watch","trust":"trusted","taint":0,"authority_ceiling":3}';"#,
    r#"const stepSample='{"state":"open","event":"abort"}';"#,
    r#"let sink="";const t0=performance.now();for(let i=0;i<iterations;i++)sink=createHash("sha256").update(payload).digest("hex");const shaMs=performance.now()-t0;"#,
    r#"let envCount=0;const t1=performance.now();for(let i=0;i<iterations;i++)envCount+=JSON.stringify(twins.agentEnv({},envObj,envOpts)).length;const envMs=performance.now()-t1;"#,
    r#"let rpcBytes=0;const t2=performance.now();for(let i=0;i<iterations;i++)rpcBytes+=twins.frameRpcLines(rpcSample).join("\n").length;const rpcMs=performance.now()-t2;"#,
    r#"let scopeAcc=0;const t3=performance.now();for(let i=0;i<iterations;i++){const tier=twins.scopeTierForProvider("claude");twins.assertScopeSupported("claude",tier,sampleScope,noNativeOpts);scopeAcc+=tier.length;}const scopeMs=performance.now()-t3;"#,
    r#"let harnessAcc=0;const t4=performance.now();for(let i=0;i<iterations;i++){const e=twins.getHarnessEntry("claude-code");harnessAcc+=e&&e.providerId?e.providerId.length:0;}const harnessMs=performance.now()-t4;"#,
    r#"let lockAcc=0;const t5=performance.now();for(let i=0;i<iterations;i++)lockAcc+=(await twins.verifyToolsLock(lockRoot,"claude")).afPath.length;const lockMs=performance.now()-t5;"#,
    r#"let skillAcc=0;const t6=performance.now();for(let i=0;i<iterations;i++)skillAcc+=twins.verifySkillManifest(skillRoot,skillManifestRaw).verified.length;const skillMs=performance.now()-t6;"#,
    r#"let redactAcc=0;const t7=performance.now();for(let i=0;i<iterations;i++)redactAcc+=JSON.stringify(twins.redactMcpTarget(redactSample)).length;const redactMs=performance.now()-t7;"#,
    r#"let reportAcc=0;const t8=performance.now();for(let i=0;i<iterations;i++)reportAcc+=JSON.stringify(twins.computeShimReport(JSON.parse(shimReportSample))).length;const reportMs=performance.now()-t8;"#,
    r#"let envlAcc=0;const t9=performance.now();for(let i=0;i<iterations;i++)envlAcc+=JSON.stringify(twins.validateEnvelope("subscription",JSON.parse(envelopeSample))).length;const envlMs=performance.now()-t9;"#,
    r#"let fsmAcc=0;const t10=performance.now();for(let i=0;i<iterations;i++)fsmAcc+=JSON.stringify(twins.subscriptionStep(JSON.parse(stepSample))).length;const fsmMs=performance.now()-t10;"#,
    r#"const egressSamples=["93.184.216.34","2606:4700:4700::1111","::ffff:127.0.0.1","100.64.0.1"];let egressAcc=0;const t11=performance.now();for(let i=0;i<iterations;i++){const s=egressSamples[i&3];try{egressAcc+=JSON.stringify(twins.checkEgressIp(s,false)).length;}catch(e){egressAcc+=String(e.code||"").length;}}const egressMs=performance.now()-t11;"#,
    r#"process.stdout.write(JSON.stringify({module_load_ms:moduleLoadMs,sha256_ms:shaMs,sanitize_env_ms:envMs,frame_rpc_ms:rpcMs,check_scope_ms:scopeMs,resolve_harness_ms:harnessMs,verify_lock_ms:lockMs,verify_skill_manifest_ms:skillMs,redact_mcp_target_ms:redactMs,shim_report_ms:reportMs,validate_envelope_ms:envlMs,subscription_step_ms:fsmMs,check_egress_ip_ms:egressMs,total_ms:shaMs+envMs+rpcMs+scopeMs+harnessMs+lockMs+skillMs+redactMs+reportMs+envlMs+fsmMs+egressMs,sink_len:sink.length+envCount+rpcBytes+scopeAcc+harnessAcc+lockAcc+skillAcc+redactAcc+reportAcc+envlAcc+fsmAcc+egressAcc}));"#
);

#[derive(Debug, Clone)]
pub struct BenchOptions {
    pub iterations: usize,
    pub require_runtimes: Vec<String>,
    pub timeout: Duration,
    pub enforce_speed_gate: bool,
    pub providers_dist_path: Option<PathBuf>,
}

impl BenchOptions {
    pub fn new(iterations: usize) -> Self {
        Self {
            iterations,
            require_runtimes: vec!["node".to_string(), "bun".to_string()],
            timeout: DEFAULT_RUNTIME_TIMEOUT,
            enforce_speed_gate: false,
            providers_dist_path: None,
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
    js_script_path: PathBuf,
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
        let js_script_path = root.join("run-twins-bench.mjs");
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
        fs::write(skill_root.join("manifest.json"), &skill_manifest_json)
            .and_then(|()| fs::write(&js_script_path, JS_BENCH_MJS))
            .map_err(io_err)?;

        Ok(Self {
            root,
            lock_root,
            skill_root,
            js_script_path,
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

fn find_providers_dist_from_base(base: &Path) -> Option<PathBuf> {
    let mut cur = Some(base);
    while let Some(dir) = cur {
        for rel in [
            "app/packages/providers/dist/index.js",
            "packages/providers/dist/index.js",
        ] {
            let candidate = dir.join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        cur = dir.parent();
    }
    None
}

pub fn resolve_providers_dist(override_path: Option<&Path>) -> ExecResult<PathBuf> {
    if let Some(path) = override_path {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        return Err(ExecError::new(
            "providers_dist_missing",
            format!("compiled TS twins not found at {}", path.display()),
            2,
        ));
    }
    if let Some(env_path) = std::env::var_os("AF_PROVIDERS_DIST") {
        let p = PathBuf::from(env_path);
        if p.is_file() {
            return Ok(p);
        }
        return Err(ExecError::new(
            "providers_dist_missing",
            format!(
                "compiled TS twins not found at AF_PROVIDERS_DIST={}",
                p.display()
            ),
            2,
        ));
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(found) = find_providers_dist_from_base(&cwd)
    {
        return Ok(found);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(found) = find_providers_dist_from_base(&exe)
    {
        return Ok(found);
    }
    let manifest_candidate =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/packages/providers/dist/index.js");
    if manifest_candidate.is_file() {
        return Ok(manifest_candidate);
    }
    Err(ExecError::new(
        "providers_dist_missing",
        "compiled TS twins not found at app/packages/providers/dist/index.js; run 'pnpm --dir app --filter @codeden/providers build'",
        2,
    ))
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
    let err_bytes = err_handle.join().unwrap_or_default();

    match status {
        Some(status) => CommandOutcome::Completed {
            status,
            stdout: out_bytes,
            stderr: err_bytes,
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
            CommandOutcome::Completed { status, .. } if status.success() => {
                *slot = start.elapsed().as_secs_f64() * 1000.0;
            }
            _ => return None,
        }
    }
    Some(median3_f64(samples[0], samples[1], samples[2]))
}

fn resolve_cli_exe(current_exe: &Path) -> Option<PathBuf> {
    let name = current_exe.file_name()?.to_str()?;
    if name.contains('-') && current_exe.parent()?.ends_with("deps") {
        return None;
    }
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

fn json_number_as_f64(val: &JsonValue) -> Option<f64> {
    match val {
        JsonValue::Number(raw) => raw.parse::<f64>().ok(),
        _ => None,
    }
}

struct RuntimeBenchOutcome {
    report: JsonValue,
    available: bool,
    total_ms: Option<f64>,
    startup_ms: Option<f64>,
    sha256_cli_wall_ms: Option<f64>,
    in_process_ms: BTreeMap<String, f64>,
}

struct JsBenchContext<'a> {
    dist_path: &'a Path,
    iterations: usize,
    rust_timings: &'a BTreeMap<&'static str, Timing>,
    rust_total_ms: f64,
    rust_sha256_cli_ms: Option<f64>,
    bench_dir: &'a TempBenchDir,
    sanitized_env: &'a BTreeMap<String, String>,
    timeout: Duration,
}

fn unavailable_outcome(
    status: &str,
    detail: Option<String>,
    timed_out: bool,
) -> RuntimeBenchOutcome {
    RuntimeBenchOutcome {
        report: unavailable_runtime(status, detail, timed_out),
        available: false,
        total_ms: None,
        startup_ms: None,
        sha256_cli_wall_ms: None,
        in_process_ms: BTreeMap::new(),
    }
}

fn run_js_checked(
    runtime: &str,
    args: &[&str],
    sanitized_env: &BTreeMap<String, String>,
    timeout: Duration,
    timeout_msg: &str,
) -> Result<String, RuntimeBenchOutcome> {
    match run_command_with_timeout(runtime, args, sanitized_env, timeout) {
        CommandOutcome::Missing => Err(unavailable_outcome("skipped_missing", None, false)),
        CommandOutcome::TimedOut => Err(unavailable_outcome(
            "timed_out",
            Some(timeout_msg.to_string()),
            true,
        )),
        CommandOutcome::SpawnFailed(err) => Err(unavailable_outcome("failed", Some(err), false)),
        CommandOutcome::Completed {
            status,
            stdout,
            stderr,
        } => {
            if !status.success() {
                let err = String::from_utf8_lossy(&stderr).trim().to_string();
                return Err(unavailable_outcome("failed", Some(err), false));
            }
            Ok(String::from_utf8_lossy(&stdout).into_owned())
        }
    }
}

fn run_js_runtime_bench(runtime: &str, ctx: &JsBenchContext<'_>) -> RuntimeBenchOutcome {
    let dist_path = ctx.dist_path;
    let iterations = ctx.iterations;
    let rust_timings = ctx.rust_timings;
    let rust_total_ms = ctx.rust_total_ms;
    let bench_dir = ctx.bench_dir;
    let sanitized_env = ctx.sanitized_env;
    let timeout = ctx.timeout;
    let version_str = match run_js_checked(
        runtime,
        &["--version"],
        sanitized_env,
        timeout,
        "version probe timed out",
    ) {
        Ok(out) => out.trim().to_string(),
        Err(fail) => return fail,
    };

    let startup_ms =
        measure_program_startup_ms(runtime, &["-e", "process.exit(0)"], sanitized_env, timeout);
    let sha256_cli_wall_ms = bench_dir.sha_sample_path.to_str().and_then(|sample| {
        measure_program_startup_ms(
            runtime,
            &[
                "-e",
                "const{createHash}=require('node:crypto');const{readFileSync}=require('node:fs');process.stdout.write(createHash('sha256').update(readFileSync(process.argv[1])).digest('hex'))",
                sample,
            ],
            sanitized_env,
            timeout,
        )
    });

    let script_arg = bench_dir.js_script_path.to_string_lossy().into_owned();
    let dist_arg = dist_path.to_string_lossy().into_owned();
    let iter_arg = iterations.to_string();
    let lock_arg = bench_dir.lock_root.to_string_lossy().into_owned();
    let skill_arg = bench_dir.skill_root.to_string_lossy().into_owned();
    let wall_start = Instant::now();
    let stdout_text = match run_js_checked(
        runtime,
        &[&script_arg, &dist_arg, &iter_arg, &lock_arg, &skill_arg],
        sanitized_env,
        timeout,
        "benchmark timed out",
    ) {
        Ok(out) => out,
        Err(fail) => return fail,
    };
    let wall_ms = wall_start.elapsed().as_secs_f64() * 1000.0;

    let Ok(parsed) = json::parse(stdout_text.trim()) else {
        return unavailable_outcome(
            "failed",
            Some("invalid benchmark json output".to_string()),
            false,
        );
    };

    let mut map = BTreeMap::new();
    map.insert("available".to_string(), JsonValue::Bool(true));
    map.insert("status".to_string(), JsonValue::string("ok"));
    map.insert("version".to_string(), JsonValue::string(version_str));
    if let Some(s) = startup_ms {
        map.insert("startup_ms".to_string(), JsonValue::f64(s));
    }
    if let Some(s) = sha256_cli_wall_ms {
        map.insert("sha256_cli_wall_ms".to_string(), JsonValue::f64(s));
    }
    map.insert("process_wall_ms".to_string(), JsonValue::f64(wall_ms));

    let mut total_ms = None;
    let mut in_process_ms = BTreeMap::new();

    if let Some(obj) = parsed.as_object() {
        if let Some(load_ms) = obj.get("module_load_ms").and_then(json_number_as_f64) {
            map.insert("module_load_ms".to_string(), JsonValue::f64(load_ms));
        }
        if let Some(total) = obj.get("total_ms").and_then(json_number_as_f64) {
            total_ms = Some(total);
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
        let mut per_path_speedup = BTreeMap::new();
        for key in HOTPATH_KEYS {
            let ms_key = format!("{key}_ms");
            if let Some(js_ms) = obj.get(&ms_key).and_then(json_number_as_f64) {
                in_process_ms.insert(key.to_string(), js_ms);
                if let Some(rust_t) = rust_timings.get(key) {
                    let ratio = if rust_t.total_ms > 0.0 {
                        js_ms / rust_t.total_ms
                    } else {
                        0.0
                    };
                    per_path_speedup.insert(key.to_string(), JsonValue::f64(ratio));
                }
            }
        }
        if let (Some(rust_cli), Some(js_cli)) = (ctx.rust_sha256_cli_ms, sha256_cli_wall_ms) {
            let ratio = if rust_cli > 0.0 {
                js_cli / rust_cli
            } else {
                0.0
            };
            per_path_speedup.insert("sha256_cli".to_string(), JsonValue::f64(ratio));
        }
        map.insert(
            "per_path_speedup".to_string(),
            JsonValue::Object(per_path_speedup),
        );
        map.insert("in_process".to_string(), parsed);
    }

    RuntimeBenchOutcome {
        report: JsonValue::Object(map),
        available: true,
        total_ms,
        startup_ms,
        sha256_cli_wall_ms,
        in_process_ms,
    }
}

pub fn run_bench(iterations: usize) -> ExecResult<JsonValue> {
    run_bench_with_options(&BenchOptions::new(iterations))
}

fn push_metric_regression(
    out: &mut Vec<String>,
    runtime: &str,
    metric: &str,
    rust_ms: f64,
    js_ms: Option<f64>,
) {
    match js_ms {
        Some(js) if rust_ms >= js => out.push(format!(
            "{runtime}.{metric}: rust {}ms >= {runtime} {}ms",
            json::format_fixed_4(rust_ms),
            json::format_fixed_4(js)
        )),
        None => out.push(format!("{runtime}.{metric}: missing")),
        _ => {}
    }
}

fn collect_bench_regressions(
    rust_timings: &BTreeMap<&str, Timing>,
    rust_total_ms: f64,
    rust_startup_ms: Option<f64>,
    rust_sha256_cli_ms: Option<f64>,
    outcomes: &BTreeMap<String, RuntimeBenchOutcome>,
) -> Vec<String> {
    let mut regressions = Vec::new();
    for (runtime, outcome) in outcomes {
        if !outcome.available {
            continue;
        }
        push_metric_regression(
            &mut regressions,
            runtime,
            "total_ms",
            rust_total_ms,
            outcome.total_ms,
        );
        match rust_sha256_cli_ms {
            Some(rust_cli) => push_metric_regression(
                &mut regressions,
                runtime,
                "sha256_cli_wall_ms",
                rust_cli,
                outcome.sha256_cli_wall_ms,
            ),
            None => regressions.push(format!("{runtime}.sha256_cli_wall_ms: missing")),
        }
        match (rust_startup_ms, outcome.startup_ms) {
            (Some(rust_start), Some(js_start)) => push_metric_regression(
                &mut regressions,
                runtime,
                "startup_ms",
                rust_start,
                Some(js_start),
            ),
            _ => regressions.push(format!("{runtime}.startup_ms: missing")),
        }
        for key in MANDATORY_PARITY_HOTPATHS {
            if let Some(rust_t) = rust_timings.get(key) {
                push_metric_regression(
                    &mut regressions,
                    runtime,
                    key,
                    rust_t.total_ms,
                    outcome.in_process_ms.get(key).copied(),
                );
            }
        }
    }
    regressions
}

fn check_speed_gate(
    rust_timings: &BTreeMap<&str, Timing>,
    rust_total_ms: f64,
    rust_startup_ms: Option<f64>,
    rust_sha256_cli_ms: Option<f64>,
    outcomes: &BTreeMap<String, RuntimeBenchOutcome>,
    enforce_speed_gate: bool,
) -> ExecResult<Vec<String>> {
    let regressions = collect_bench_regressions(
        rust_timings,
        rust_total_ms,
        rust_startup_ms,
        rust_sha256_cli_ms,
        outcomes,
    );
    if enforce_speed_gate && !regressions.is_empty() {
        return Err(ExecError::new(
            "bench_regression",
            format!("rust slower than js runtime: {}", regressions.join("; ")),
            2,
        ));
    }
    Ok(regressions)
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

    let dist_path = resolve_providers_dist(options.providers_dist_path.as_deref())?;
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

    let mut comparisons = BTreeMap::new();
    let mut outcomes = BTreeMap::new();
    let js_ctx = JsBenchContext {
        dist_path: &dist_path,
        iterations: options.iterations,
        rust_timings: &rust_timings,
        rust_total_ms,
        rust_sha256_cli_ms,
        bench_dir: &bench_dir,
        sanitized_env: &sanitized_env,
        timeout: options.timeout,
    };

    for runtime in ["node", "bun"] {
        let outcome = run_js_runtime_bench(runtime, &js_ctx);
        comparisons.insert(runtime.to_string(), outcome.report.clone());
        outcomes.insert(runtime.to_string(), outcome);
    }

    for required in &options.require_runtimes {
        let available = if let Some(known) = outcomes.get(required.as_str()) {
            known.available
        } else {
            let outcome = run_js_runtime_bench(required, &js_ctx);
            let ok = outcome.available;
            comparisons.insert(required.clone(), outcome.report.clone());
            outcomes.insert(required.clone(), outcome);
            ok
        };
        if !available {
            return Err(ExecError::new(
                "runtime_unavailable",
                format!("required runtime '{required}' is unavailable or failed benchmark"),
                2,
            )
            .with_detail("runtime", JsonValue::string(required)));
        }
    }

    let regressions = check_speed_gate(
        &rust_timings,
        rust_total_ms,
        rust_startup_ms,
        rust_sha256_cli_ms,
        &outcomes,
        options.enforce_speed_gate,
    )?;

    let mut result = BTreeMap::new();
    result.insert("ok".to_string(), JsonValue::Bool(regressions.is_empty()));
    result.insert(
        "iterations".to_string(),
        JsonValue::usize(options.iterations),
    );
    result.insert(
        "providers_dist".to_string(),
        JsonValue::string(dist_path.to_string_lossy().into_owned()),
    );
    result.insert("rust".to_string(), JsonValue::Object(rust_map));
    result.insert("comparisons".to_string(), JsonValue::Object(comparisons));
    if !regressions.is_empty() {
        result.insert(
            "regressions".to_string(),
            JsonValue::Array(regressions.into_iter().map(JsonValue::string).collect()),
        );
    }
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
    fn reports_missing_runtime_and_errors_when_required() {
        let bench_dir = TempBenchDir::create().expect("bench dir");
        let dist_path = resolve_providers_dist(None).expect("compiled twins");
        let rust_timings = BTreeMap::from([("sha256", bench_sha256(5))]);
        let sanitized = BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]);
        let outcome = run_js_runtime_bench(
            "af-nonexistent-runtime-xyz-123",
            &JsBenchContext {
                dist_path: &dist_path,
                iterations: 5,
                rust_timings: &rust_timings,
                rust_total_ms: 1.0,
                rust_sha256_cli_ms: None,
                bench_dir: &bench_dir,
                sanitized_env: &sanitized,
                timeout: Duration::from_secs(2),
            },
        );
        assert!(!outcome.available);
        let obj = outcome.report.as_object().expect("object");
        assert_eq!(obj.get("available"), Some(&JsonValue::Bool(false)));
        assert_eq!(
            obj.get("status").and_then(JsonValue::as_str),
            Some("skipped_missing")
        );

        let err = run_bench_with_options(&BenchOptions {
            iterations: 5,
            require_runtimes: vec!["af-nonexistent-runtime-xyz-123".to_string()],
            timeout: Duration::from_secs(2),
            enforce_speed_gate: false,
            providers_dist_path: Some(dist_path),
        })
        .expect_err("required missing runtime must fail");
        assert_eq!(err.code, "runtime_unavailable");
    }

    #[test]
    fn requires_node_benchmark_to_succeed_and_enforces_timeout() {
        let bench_dir = TempBenchDir::create().expect("bench dir");
        let dist_path = resolve_providers_dist(None).expect("compiled twins");
        let result = run_bench_with_options(&BenchOptions {
            iterations: 5,
            require_runtimes: vec!["node".to_string()],
            timeout: Duration::from_secs(10),
            enforce_speed_gate: false,
            providers_dist_path: Some(dist_path.clone()),
        })
        .expect("node runtime benchmark must run and pass");
        let obj = result.as_object().expect("json object");
        let rust_obj = obj
            .get("rust")
            .and_then(JsonValue::as_object)
            .expect("rust");
        for key in HOTPATH_KEYS {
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
        assert!(node.contains_key("startup_ms"));
        assert!(node.contains_key("module_load_ms"));
        assert!(node.contains_key("per_path_speedup"));

        let sanitized = env::collect_sanitized_os_env();
        let rust_timings = BTreeMap::from([("sha256", bench_sha256(5))]);
        let timed_out = run_js_runtime_bench(
            "node",
            &JsBenchContext {
                dist_path: &dist_path,
                iterations: 5,
                rust_timings: &rust_timings,
                rust_total_ms: 1.0,
                rust_sha256_cli_ms: None,
                bench_dir: &bench_dir,
                sanitized_env: &sanitized,
                timeout: Duration::from_millis(1),
            },
        );
        assert!(!timed_out.available);
        let to_obj = timed_out.report.as_object().expect("object");
        assert_eq!(
            to_obj.get("status").and_then(JsonValue::as_str),
            Some("timed_out")
        );
        assert_eq!(to_obj.get("timed_out"), Some(&JsonValue::Bool(true)));
    }

    #[test]
    fn fails_when_providers_dist_is_missing() {
        let missing = std::env::temp_dir().join("nonexistent-providers-dist-index.js");
        let err = run_bench_with_options(&BenchOptions {
            iterations: 5,
            require_runtimes: Vec::new(),
            timeout: Duration::from_secs(2),
            enforce_speed_gate: false,
            providers_dist_path: Some(missing),
        })
        .expect_err("missing dist must fail");
        assert_eq!(err.code, "providers_dist_missing");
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

    #[test]
    fn enforces_non_zero_gate_on_regression() {
        let defaults = BenchOptions::new(100);
        assert_eq!(
            defaults.require_runtimes,
            vec!["node".to_string(), "bun".to_string()]
        );

        let rust_timings = BTreeMap::from([(
            "sanitize_env",
            Timing {
                total_ms: 5.0,
                ops_per_sec: 1000.0,
                ns_per_op: 5000.0,
            },
        )]);
        let outcomes = BTreeMap::from([(
            "node".to_string(),
            RuntimeBenchOutcome {
                report: JsonValue::Null,
                available: true,
                total_ms: Some(10.0),
                startup_ms: Some(20.0),
                sha256_cli_wall_ms: Some(2.0),
                in_process_ms: BTreeMap::from([("sanitize_env".to_string(), 2.0)]),
            },
        )]);
        let err = check_speed_gate(&rust_timings, 5.0, Some(2.0), Some(3.0), &outcomes, true)
            .expect_err("speed gate must fail when rust hotpath or sha256 cli is slower");
        assert_eq!(err.code, "bench_regression");
        let list = check_speed_gate(&rust_timings, 5.0, Some(2.0), Some(3.0), &outcomes, false)
            .expect("report mode ok");
        assert_eq!(list.len(), 2);
        assert!(
            list.iter()
                .any(|s| s.starts_with("node.sha256_cli_wall_ms:"))
        );
        assert!(list.iter().any(|s| s.starts_with("node.sanitize_env:")));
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
