pub mod hotpath_bench;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::hint::black_box;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::journey::{JOURNEY_RUNNER_BIN_ENV, RunnerInvocation, resolve_runner_invocation};

const NO_TS_HTTP_SERVER_LINE: &str = "No TS HTTP server exists in the repository (app/apps/server was removed), so af-desk-server latency is gated against its own budget rather than against Bun.";
const MCP_RPC_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const JS_BENCH_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_SHA256_ITERATIONS: usize = 1000;
const EVIDENCE_SHA256_REL_PATH: &str = "app/packages/contracts/src/evidence-sha256.ts";
const JS_SHA256_SCRIPT: &str = concat!(
    "const { pathToFileURL } = await import(\"node:url\");",
    "const { sha256HexUtf8 } = await import(pathToFileURL(process.env.AF_BENCH_TS_PATH).href);",
    "const iters = Number(process.env.AF_BENCH_ITERS);",
    "const payload = \"a\".repeat(4096);",
    "let last = \"\";",
    "for (let w = 0; w < 5; w++) last = sha256HexUtf8(payload);",
    "const t0 = performance.now();",
    "for (let i = 0; i < iters; i++) last = sha256HexUtf8(payload);",
    "const ms = performance.now() - t0;",
    "console.log(JSON.stringify({ total_ms: ms, digest: last }));",
);

#[derive(Debug, Clone, Deserialize)]
pub struct PerfBudgets {
    pub schema_version: u32,
    pub binaries: BinaryBudgets,
    pub server: ServerBudgets,
    pub leader_mcp: LeaderMcpBudgets,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BinaryBudgets {
    pub af_desk_server: BinarySizeBudget,
    pub af_leader_mcp: BinarySizeBudget,
    pub desk_gpui: BinarySizeBudget,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct BinarySizeBudget {
    pub limit_bytes: u64,
    pub strict_lt: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerBudgets {
    pub cold_runs: usize,
    pub warm_requests: usize,
    pub cold_start_p50_ms: f64,
    pub cold_start_p95_ms: f64,
    pub idle_rss_kib: u64,
    pub health_p95_ms: f64,
    pub snapshot_p95_ms: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LeaderMcpBudgets {
    pub cold_runs: usize,
    pub warm_requests: usize,
    pub init_p50_ms: f64,
    pub init_p95_ms: f64,
    pub tools_list_p95_ms: f64,
    pub rss_kib: u64,
    pub require_faster_than_bun_startup: bool,
}

#[derive(Debug, Clone, Default)]
pub struct GateArgs {
    pub repo_root: Option<PathBuf>,
    pub budget_file: Option<PathBuf>,
    pub server_target_dir: Option<PathBuf>,
    pub gpui_target_dir: Option<PathBuf>,
    pub include_gpui: bool,
    pub size_only: bool,
    pub bench_only: bool,
    pub strict: bool,
    pub allow_missing_bun: bool,
    pub allow_missing_node: bool,
    pub sha256_iterations: Option<usize>,
    pub hotpath_iterations: Option<usize>,
    pub max_bytes_overrides: Vec<(&'static str, u64)>,
}

fn next_arg_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn parse_u64_arg(raw: &str, flag: &str) -> Result<u64, String> {
    raw.parse::<u64>()
        .map_err(|_| format!("invalid integer for {flag}: {raw}"))
}

fn parse_positive_usize_arg(raw: &str, flag: &str) -> Result<usize, String> {
    let val = raw
        .parse::<usize>()
        .map_err(|_| format!("invalid integer for {flag}: {raw}"))?;
    if val == 0 {
        return Err(format!("{flag} must be at least 1"));
    }
    Ok(val)
}

pub fn parse_gate_args(args: &[String]) -> Result<GateArgs, String> {
    let mut p = GateArgs::default();
    let mut i = 0usize;
    while i < args.len() {
        let f = args[i].as_str();
        let next_path = |idx: &mut usize| next_arg_value(args, idx, f).map(PathBuf::from);
        match f {
            "--repo-root" => p.repo_root = Some(next_path(&mut i)?),
            "--budget-file" => p.budget_file = Some(next_path(&mut i)?),
            "--server-target-dir" => p.server_target_dir = Some(next_path(&mut i)?),
            "--gpui-target-dir" => p.gpui_target_dir = Some(next_path(&mut i)?),
            "--include-gpui" => p.include_gpui = true,
            "--size-only" => p.size_only = true,
            "--bench-only" => p.bench_only = true,
            "--strict" => p.strict = true,
            "--allow-missing-bun" => p.allow_missing_bun = true,
            "--allow-missing-node" => p.allow_missing_node = true,
            "--sha256-iterations" => {
                let raw = next_arg_value(args, &mut i, f)?;
                p.sha256_iterations = Some(parse_positive_usize_arg(&raw, f)?);
            }
            "--hotpath-iterations" => {
                let raw = next_arg_value(args, &mut i, f)?;
                p.hotpath_iterations = Some(parse_positive_usize_arg(&raw, f)?);
            }
            "--max-af-desk-server-bytes"
            | "--max-af-leader-mcp-bytes"
            | "--max-desk-gpui-bytes" => {
                let bin = match f {
                    "--max-af-desk-server-bytes" => "af-desk-server",
                    "--max-af-leader-mcp-bytes" => "af-leader-mcp",
                    _ => "desk-gpui",
                };
                p.max_bytes_overrides
                    .push((bin, parse_u64_arg(&next_arg_value(args, &mut i, f)?, f)?));
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }
    if p.size_only && p.bench_only {
        return Err("--size-only and --bench-only are mutually exclusive".to_string());
    }
    Ok(p)
}

pub fn load_budgets(path: &Path) -> Result<PerfBudgets, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let b: PerfBudgets =
        serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", path.display()))?;
    if b.schema_version != 1 {
        return Err(format!("unsupported schema_version: {}", b.schema_version));
    }
    let (s, l) = (&b.server, &b.leader_mcp);
    if [s.cold_runs, s.warm_requests, l.cold_runs, l.warm_requests].contains(&0) {
        return Err("cold_runs and warm_requests must be >= 1".to_string());
    }
    Ok(b)
}

pub fn apply_cli_overrides(budgets: &mut PerfBudgets, args: &GateArgs) {
    for &(name, limit) in &args.max_bytes_overrides {
        match name {
            "af-desk-server" => budgets.binaries.af_desk_server.limit_bytes = limit,
            "af-leader-mcp" => budgets.binaries.af_leader_mcp.limit_bytes = limit,
            "desk-gpui" => budgets.binaries.desk_gpui.limit_bytes = limit,
            _ => {}
        }
    }
}

pub fn check_binary_size_limit(
    name: &str,
    actual: u64,
    budget: BinarySizeBudget,
) -> Result<String, String> {
    let (op, ok) = if budget.strict_lt {
        ("<", actual < budget.limit_bytes)
    } else {
        ("<=", actual <= budget.limit_bytes)
    };
    if ok {
        Ok(format!(
            "size-gate PASS: {name} = {actual} B ({op} {} B)",
            budget.limit_bytes
        ))
    } else {
        Err(format!(
            "size-gate FAIL: {name} = {actual} B violates ceiling {op} {} B",
            budget.limit_bytes
        ))
    }
}

pub fn percentile_ms(samples: &[f64], pct: f64) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut s = samples.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let idx = ((s.len() as f64 * pct.clamp(0.0, 1.0)).ceil() as usize)
        .saturating_sub(1)
        .min(s.len() - 1);
    s.get(idx).copied()
}

pub fn median_u64(samples: &[u64]) -> Option<u64> {
    if samples.is_empty() {
        return None;
    }
    let mut s = samples.to_vec();
    s.sort_unstable();
    Some(s[s.len() / 2])
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerMeasurements {
    pub amfi_warmup_ms: f64,
    pub cold_p50_ms: f64,
    pub cold_p95_ms: f64,
    pub cold_min_ms: f64,
    pub cold_samples_ms: Vec<f64>,
    pub idle_rss_kib: u64,
    pub health_p50_ms: f64,
    pub health_p95_ms: f64,
    pub snapshot_p50_ms: f64,
    pub snapshot_p95_ms: f64,
}

#[derive(Debug, Clone)]
pub struct LeaderMcpMeasurements {
    pub amfi_warmup_ms: f64,
    pub init_p50_ms: f64,
    pub init_p95_ms: f64,
    pub tools_list_p50_ms: f64,
    pub tools_list_p95_ms: f64,
    pub rss_kib: u64,
}

fn check_le_f64(scope: &str, metric: &str, actual: f64, budget: f64) -> Result<(), String> {
    if !actual.is_finite() || !budget.is_finite() || actual < 0.0 || budget < 0.0 {
        return Err(format!(
            "{scope} FAIL: {metric} invalid timing ({actual} ms vs budget {budget} ms)"
        ));
    }
    if actual > budget {
        return Err(format!(
            "{scope} FAIL: {metric} {actual:.4} ms > budget {budget:.4} ms"
        ));
    }
    Ok(())
}

fn check_le_u64(scope: &str, metric: &str, actual: u64, budget: u64) -> Result<(), String> {
    if actual > budget {
        return Err(format!(
            "{scope} FAIL: {metric} {actual} KiB > budget {budget} KiB"
        ));
    }
    Ok(())
}

pub fn validate_server_measurements(
    m: &ServerMeasurements,
    b: &ServerBudgets,
) -> Result<(), String> {
    for (label, actual, limit) in [
        ("cold start p50", m.cold_p50_ms, b.cold_start_p50_ms),
        ("cold start p95", m.cold_p95_ms, b.cold_start_p95_ms),
        ("GET /api/health p95", m.health_p95_ms, b.health_p95_ms),
        (
            "GET /api/snapshot p95",
            m.snapshot_p95_ms,
            b.snapshot_p95_ms,
        ),
    ] {
        check_le_f64("server-gate", label, actual, limit)?;
    }
    check_le_u64("server-gate", "idle RSS", m.idle_rss_kib, b.idle_rss_kib)
}

pub fn validate_leader_mcp_measurements(
    m: &LeaderMcpMeasurements,
    b: &LeaderMcpBudgets,
    bun_startup_p50_ms: Option<f64>,
) -> Result<(), String> {
    for (label, actual, limit) in [
        ("initialize p50", m.init_p50_ms, b.init_p50_ms),
        ("initialize p95", m.init_p95_ms, b.init_p95_ms),
        ("tools/list p95", m.tools_list_p95_ms, b.tools_list_p95_ms),
    ] {
        check_le_f64("mcp-gate", label, actual, limit)?;
    }
    if m.init_p50_ms <= 0.0 {
        return Err(format!(
            "mcp-gate FAIL: invalid initialize p50 ({} ms)",
            m.init_p50_ms
        ));
    }
    check_le_u64("mcp-gate", "RSS", m.rss_kib, b.rss_kib)?;
    if b.require_faster_than_bun_startup
        && let Some(bun_ms) = bun_startup_p50_ms
    {
        if !bun_ms.is_finite() || bun_ms <= 0.0 {
            return Err(format!(
                "mcp-gate FAIL: invalid bun --version p50 ({bun_ms} ms)"
            ));
        }
        if m.init_p50_ms >= bun_ms {
            return Err(format!(
                "mcp-gate FAIL: initialize p50 {:.4} ms >= bun --version p50 {:.4} ms",
                m.init_p50_ms, bun_ms
            ));
        }
    }
    Ok(())
}

fn find_repo_root(explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(root) = explicit {
        return root
            .join("server-rs/Cargo.toml")
            .is_file()
            .then(|| root.to_path_buf())
            .ok_or_else(|| format!("invalid --repo-root {}", root.display()));
    }
    let mut cur = env::current_dir().ok();
    while let Some(mut dir) = cur {
        if dir.join("server-rs/Cargo.toml").is_file() {
            return Ok(dir);
        }
        cur = dir.pop().then_some(dir);
    }
    Err("could not locate repo root; pass --repo-root".to_string())
}

fn resolve_target_dir(explicit: Option<&Path>, fallback: PathBuf) -> PathBuf {
    explicit.map(Path::to_path_buf).unwrap_or_else(|| {
        env::var("CARGO_TARGET_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map_or(fallback, PathBuf::from)
    })
}

fn release_bin_path(target_dir: &Path, name: &str) -> PathBuf {
    target_dir
        .join("release")
        .join(format!("{name}{}", env::consts::EXE_SUFFIX))
}

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn read_rss_kib(pid: u32) -> Result<u64, String> {
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .map_err(|e| format!("ps error: {e}"))?;
    if !out.status.success() {
        return Err(format!("ps failed for pid {pid}"));
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    raw.trim()
        .parse::<u64>()
        .map_err(|_| format!("invalid RSS: '{}'", raw.trim()))
}

fn measure_server_via_runner(
    repo_root: &Path,
    server_target_dir: &Path,
    server_bin: &Path,
    migrations_dir: &Path,
    budgets: &ServerBudgets,
) -> Result<ServerMeasurements, String> {
    let release_runner = release_bin_path(server_target_dir, "af-journey-runner");
    let mut cmd = if release_runner.is_file() {
        Command::new(release_runner)
    } else {
        let env_bin = env::var(JOURNEY_RUNNER_BIN_ENV).ok();
        let exe = env::current_exe().ok();
        match resolve_runner_invocation(env_bin.as_deref(), exe.as_deref(), Some(repo_root))? {
            RunnerInvocation::Binary(bin) => Command::new(bin),
            RunnerInvocation::CargoManifest(manifest) => {
                let mut c = Command::new(env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
                c.args("run --locked --quiet --release --manifest-path".split_ascii_whitespace())
                    .arg(manifest)
                    .args(
                        "-p af-journey-runner --bin af-journey-runner --".split_ascii_whitespace(),
                    );
                c
            }
        }
    };
    let cold_s = budgets.cold_runs.to_string();
    let warm_s = budgets.warm_requests.to_string();
    let output = cmd
        .arg("bench-server")
        .args(["--server-bin", &server_bin.display().to_string()])
        .args(["--migrations-dir", &migrations_dir.display().to_string()])
        .args(["--cold-runs", &cold_s, "--warm-requests", &warm_s])
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("failed to run af-journey-runner bench-server: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "af-journey-runner bench-server failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let out_text = String::from_utf8_lossy(&output.stdout);
    let last_line = out_text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| "af-journey-runner bench-server produced empty output".to_string())?;
    serde_json::from_str::<ServerMeasurements>(last_line.trim())
        .map_err(|err| format!("failed to parse bench-server JSON: {err}"))
}

fn format_server_metrics(m: &ServerMeasurements, b: &ServerBudgets) -> String {
    let samples = m
        .cold_samples_ms
        .iter()
        .map(|v| format!("{v:.2}"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "server-gate METRICS: amfi_warmup={:.2}ms cold_p50={:.2}ms (<= {:.2}ms) cold_p95={:.2}ms (<= {:.2}ms) cold_min={:.2}ms cold_samples=[{}] idle_rss={}KiB (<= {}KiB) health_p50={:.4}ms health_p95={:.4}ms (<= {:.4}ms) snapshot_p50={:.4}ms snapshot_p95={:.4}ms (<= {:.4}ms)",
        m.amfi_warmup_ms,
        m.cold_p50_ms,
        b.cold_start_p50_ms,
        m.cold_p95_ms,
        b.cold_start_p95_ms,
        m.cold_min_ms,
        samples,
        m.idle_rss_kib,
        b.idle_rss_kib,
        m.health_p50_ms,
        m.health_p95_ms,
        b.health_p95_ms,
        m.snapshot_p50_ms,
        m.snapshot_p95_ms,
        b.snapshot_p95_ms,
    )
}

fn parse_cpuinfo_model(raw: &str) -> Option<String> {
    let field = |key: &str| {
        raw.lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    if let Some(name) = field("model name") {
        return Some(name);
    }
    let implementer = field("CPU implementer")?;
    let part = field("CPU part")?;
    Some(format!("arm64 implementer={implementer} part={part}"))
}

fn host_cpu_model() -> String {
    let model = if cfg!(target_os = "macos") {
        Command::new("sysctl")
            .args(["-n", "machdep.cpu.brand_string"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|m| !m.is_empty())
    } else {
        fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|raw| parse_cpuinfo_model(&raw))
    };
    model.unwrap_or_else(|| "unknown".to_string())
}

fn format_host_line(cpu_model: &str, logical_cpus: Option<usize>) -> String {
    let cpus = logical_cpus.map_or_else(|| "unknown".to_string(), |n| n.to_string());
    format!("server-gate HOST: cpu_model={cpu_model} logical_cpus={cpus}")
}

fn spawn_line_reader(
    stdout: ChildStdout,
) -> (
    mpsc::Receiver<Result<Option<String>, String>>,
    std::thread::JoinHandle<()>,
) {
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            let msg = match reader.read_line(&mut line) {
                Ok(0) => Ok(None),
                Ok(_) => Ok(Some(std::mem::take(&mut line))),
                Err(err) => Err(err.to_string()),
            };
            let done = !matches!(msg, Ok(Some(_)));
            if tx.send(msg).is_err() || done {
                break;
            }
        }
    });
    (rx, handle)
}

fn send_mcp_rpc(
    stdin: &mut impl Write,
    rx: &mpsc::Receiver<Result<Option<String>, String>>,
    id: u64,
    method: &str,
    params: &str,
    read_timeout: Duration,
) -> Result<f64, String> {
    let req = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"{method}\",\"params\":{params}}}\n"
    );
    let t0 = Instant::now();
    stdin
        .write_all(req.as_bytes())
        .and_then(|()| stdin.flush())
        .map_err(|e| format!("write mcp {method}: {e}"))?;
    let line = match rx.recv_timeout(read_timeout) {
        Ok(Ok(Some(line))) => line,
        Ok(Ok(None)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
            return Err(format!("af-leader-mcp EOF during {method}"));
        }
        Ok(Err(e)) => return Err(format!("read mcp {method}: {e}")),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            return Err(format!("af-leader-mcp timeout during {method}"));
        }
    };
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let val: serde_json::Value =
        serde_json::from_str(line.trim()).map_err(|e| format!("invalid mcp JSON: {e}"))?;
    if val.get("id").and_then(serde_json::Value::as_u64) != Some(id) {
        return Err(format!("af-leader-mcp id mismatch: {line}"));
    }
    if val.get("result").is_none() {
        return Err(format!("af-leader-mcp missing result: {line}"));
    }
    Ok(elapsed_ms)
}

fn run_single_mcp_probe(
    mcp_bin: &Path,
    measure_warm: usize,
    read_timeout: Duration,
) -> Result<(f64, u64, Vec<f64>), String> {
    let t0 = Instant::now();
    let mut child = Command::new(mcp_bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", mcp_bin.display()))?;
    let mut stdin = child.stdin.take().ok_or("af-leader-mcp missing stdin")?;
    let stdout = child.stdout.take().ok_or("af-leader-mcp missing stdout")?;
    let mut guard = ChildGuard(Some(child));
    let (rx, reader_handle) = spawn_line_reader(stdout);

    send_mcp_rpc(
        &mut stdin,
        &rx,
        1,
        "initialize",
        "{\"protocolVersion\":\"2025-11-25\"}",
        read_timeout,
    )?;
    let init_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let pid = guard.0.as_ref().map(Child::id).ok_or("missing pid")?;
    let rss_kib = read_rss_kib(pid)?;

    let mut list_samples = Vec::new();
    if measure_warm > 0 {
        for idx in 0..(5 + measure_warm) {
            let dt = send_mcp_rpc(
                &mut stdin,
                &rx,
                (idx + 10) as u64,
                "tools/list",
                "{}",
                read_timeout,
            )?;
            if idx >= 5 {
                list_samples.push(dt);
            }
        }
    }
    drop(stdin);
    if let Some(mut ch) = guard.0.take() {
        let _ = ch.wait();
    }
    let _ = reader_handle.join();
    Ok((init_ms, rss_kib, list_samples))
}

fn measure_leader_mcp_suite(
    mcp_bin: &Path,
    budgets: &LeaderMcpBudgets,
) -> Result<LeaderMcpMeasurements, String> {
    if budgets.cold_runs < 1 || budgets.warm_requests < 1 {
        return Err("leader_mcp.cold_runs and leader_mcp.warm_requests must be >= 1".to_string());
    }
    let (amfi_warmup_ms, _, _) = run_single_mcp_probe(mcp_bin, 0, MCP_RPC_TIMEOUT)?;
    let runs = budgets.cold_runs;
    let (mut init_samples, mut rss_samples, mut list_samples) = (
        Vec::with_capacity(runs),
        Vec::with_capacity(runs),
        Vec::new(),
    );
    for idx in 0..runs {
        let warm = if idx == 0 { budgets.warm_requests } else { 0 };
        let (init_ms, rss_kib, lists) = run_single_mcp_probe(mcp_bin, warm, MCP_RPC_TIMEOUT)?;
        init_samples.push(init_ms);
        rss_samples.push(rss_kib);
        if idx == 0 {
            list_samples = lists;
        }
    }
    Ok(LeaderMcpMeasurements {
        amfi_warmup_ms,
        init_p50_ms: percentile_ms(&init_samples, 0.50).ok_or("no init samples")?,
        init_p95_ms: percentile_ms(&init_samples, 0.95).ok_or("no init samples")?,
        tools_list_p50_ms: percentile_ms(&list_samples, 0.50).ok_or("no tools/list samples")?,
        tools_list_p95_ms: percentile_ms(&list_samples, 0.95).ok_or("no tools/list samples")?,
        rss_kib: median_u64(&rss_samples).ok_or("no mcp rss samples")?,
    })
}

fn read_all_pipe<R: Read>(mut reader: R) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = reader.read_to_end(&mut out);
    out
}

pub(crate) enum TimedCommandOutcome {
    Missing,
    TimedOut,
    SpawnFailed(String),
    Completed { status: ExitStatus, stdout: Vec<u8> },
}

pub(crate) fn sanitized_js_env() -> BTreeMap<String, String> {
    const SAFE_VARS: [&str; 13] = [
        "PATH",
        "HOME",
        "TMPDIR",
        "TEMP",
        "TMP",
        "USER",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "SYSTEMROOT",
        "WINDIR",
    ];
    let mut out = BTreeMap::new();
    for key in SAFE_VARS {
        if let Some(val) = env::var_os(key)
            && let Ok(s) = val.into_string()
        {
            out.insert(key.to_string(), s);
        }
    }
    out
}

pub(crate) fn run_command_with_timeout(
    program: &str,
    args: &[&str],
    env_map: &BTreeMap<String, String>,
    timeout: Duration,
) -> TimedCommandOutcome {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env_clear()
        .envs(env_map)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return TimedCommandOutcome::Missing,
        Err(err) => return TimedCommandOutcome::SpawnFailed(err.to_string()),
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
        Some(status) => TimedCommandOutcome::Completed {
            status,
            stdout: out_bytes,
        },
        None => TimedCommandOutcome::TimedOut,
    }
}

fn encode_sha256_hex(digest: &[u8], out: &mut [u8; 64]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (idx, &byte) in digest.iter().take(32).enumerate() {
        out[idx * 2] = HEX[(byte >> 4) as usize];
        out[idx * 2 + 1] = HEX[(byte & 0x0f) as usize];
    }
}

pub fn measure_rust_sha256_ms(iterations: usize) -> Result<(f64, String), String> {
    if iterations == 0 {
        return Err("sha256 iterations must be >= 1".to_string());
    }
    let payload = vec![b'a'; 4096];
    let mut hex_buf = [0u8; 64];
    let expected = Sha256::digest(&payload);
    encode_sha256_hex(&expected, &mut hex_buf);
    let expected_hex = std::str::from_utf8(&hex_buf)
        .map_err(|e| format!("invalid hex digest: {e}"))?
        .to_string();

    let mut samples = [0.0f64; 3];
    for slot in &mut samples {
        let start = Instant::now();
        for _ in 0..iterations {
            let digest = Sha256::digest(black_box(&payload));
            encode_sha256_hex(&digest, &mut hex_buf);
            black_box(hex_buf[0]);
        }
        *slot = start.elapsed().as_secs_f64() * 1000.0;
    }
    let median =
        percentile_ms(&samples, 0.50).ok_or_else(|| "no rust sha256 samples".to_string())?;
    Ok((median, expected_hex))
}

pub fn parse_js_sha256_output(
    stdout: &[u8],
    expected_digest: &str,
    runtime: &str,
) -> Result<f64, String> {
    let text = String::from_utf8_lossy(stdout);
    let last_line = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| format!("{runtime} sha256 bench produced empty output"))?;
    let val: serde_json::Value = serde_json::from_str(last_line.trim())
        .map_err(|e| format!("{runtime} sha256 invalid JSON: {e}"))?;
    let digest = val
        .get("digest")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("{runtime} sha256 output missing digest"))?;
    if digest != expected_digest {
        return Err(format!(
            "{runtime} sha256 digest mismatch: expected {expected_digest}, got {digest}"
        ));
    }
    val.get("total_ms")
        .and_then(serde_json::Value::as_f64)
        .filter(|v| *v > 0.0 && v.is_finite())
        .ok_or_else(|| format!("{runtime} sha256 output missing valid total_ms"))
}

pub fn validate_rust_faster_than_js(
    runtime: &str,
    rust_sha256_ms: f64,
    js_sha256_ms: f64,
    rust_startup_ms: f64,
    js_startup_ms: f64,
) -> Result<(), String> {
    for (label, value) in [
        ("rust sha256", rust_sha256_ms),
        ("js sha256", js_sha256_ms),
        ("af-leader-mcp initialize p50", rust_startup_ms),
        ("js --version p50", js_startup_ms),
    ] {
        if !value.is_finite() || value <= 0.0 {
            return Err(format!(
                "js-gate FAIL: {runtime} comparison received invalid {label} timing ({value} ms)"
            ));
        }
    }
    if rust_sha256_ms >= js_sha256_ms {
        return Err(format!(
            "js-gate FAIL: rust sha256 ({rust_sha256_ms:.4} ms) is not strictly faster than {runtime} ({js_sha256_ms:.4} ms)"
        ));
    }
    if rust_startup_ms >= js_startup_ms {
        return Err(format!(
            "js-gate FAIL: af-leader-mcp initialize p50 ({rust_startup_ms:.4} ms) is not strictly faster than {runtime} --version p50 ({js_startup_ms:.4} ms)"
        ));
    }
    Ok(())
}

fn measure_js_version_p50_ms(
    program: &str,
    env_map: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<Option<f64>, String> {
    let mut samples = Vec::with_capacity(3);
    for idx in 0..4 {
        let t0 = Instant::now();
        match run_command_with_timeout(program, &["--version"], env_map, timeout) {
            TimedCommandOutcome::Missing if idx == 0 => return Ok(None),
            TimedCommandOutcome::Missing => {
                return Err(format!("{program} disappeared during probe"));
            }
            TimedCommandOutcome::TimedOut => {
                return Err(format!("{program} --version timed out"));
            }
            TimedCommandOutcome::SpawnFailed(err) => {
                return Err(format!("{program} --version failed: {err}"));
            }
            TimedCommandOutcome::Completed { status, stdout } => {
                if !status.success() || stdout.is_empty() {
                    return Err(format!("{program} --version failed"));
                }
            }
        }
        if idx > 0 {
            samples.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
    }
    Ok(percentile_ms(&samples, 0.50))
}

fn measure_js_sha256_ms(
    program: &str,
    args: &[&str],
    evidence_ts: &Path,
    iterations: usize,
    expected_digest: &str,
    base_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<f64, String> {
    let mut child_env = base_env.clone();
    child_env.insert(
        "AF_BENCH_TS_PATH".to_string(),
        evidence_ts.display().to_string(),
    );
    child_env.insert("AF_BENCH_ITERS".to_string(), iterations.to_string());
    let mut samples = [0.0f64; 3];
    for slot in &mut samples {
        match run_command_with_timeout(program, args, &child_env, timeout) {
            TimedCommandOutcome::Completed { status, stdout } if status.success() => {
                *slot = parse_js_sha256_output(&stdout, expected_digest, program)?;
            }
            TimedCommandOutcome::TimedOut => {
                return Err(format!("{program} evidence-sha256 bench timed out"));
            }
            _ => {
                return Err(format!("{program} evidence-sha256 bench failed"));
            }
        }
    }
    percentile_ms(&samples, 0.50).ok_or_else(|| format!("no {program} sha256 samples"))
}

struct JsRuntimeMetrics {
    startup_ms: f64,
    sha256_ms: f64,
}

fn check_js_sha256_and_startup_gate_with<F>(
    parsed: &GateArgs,
    iterations: usize,
    rust_sha256_ms: f64,
    rust_startup_p50_ms: f64,
    bun_startup_p50_ms: Option<f64>,
    stdout: &mut dyn Write,
    mut measure_runtime: F,
) -> Result<(), String>
where
    F: FnMut(&str, &[&str], Option<f64>) -> Result<Option<JsRuntimeMetrics>, String>,
{
    let bun_args = ["-e", JS_SHA256_SCRIPT];
    let node_args = ["--input-type=module", "-e", JS_SHA256_SCRIPT];

    let runtimes: [(&str, &[&str], bool, Option<f64>); 2] = [
        (
            "bun",
            &bun_args,
            parsed.allow_missing_bun,
            bun_startup_p50_ms,
        ),
        ("node", &node_args, parsed.allow_missing_node, None),
    ];

    let mut compared_any = false;
    for (prog, args, allow_missing, cached_startup_ms) in runtimes {
        let Some(metrics) = measure_runtime(prog, args, cached_startup_ms)? else {
            if parsed.strict || !allow_missing {
                return Err(format!(
                    "js-gate FAIL: {prog} unavailable to verify strict Rust < {prog} sha256 and startup"
                ));
            }
            let _ = writeln!(
                stdout,
                "js-gate NOTE: {prog} unavailable locally; skipped {prog} sha256/startup comparison"
            );
            continue;
        };

        compared_any = true;
        validate_rust_faster_than_js(
            prog,
            rust_sha256_ms,
            metrics.sha256_ms,
            rust_startup_p50_ms,
            metrics.startup_ms,
        )?;
        let sha_speedup = metrics.sha256_ms / rust_sha256_ms.max(1e-9);
        let start_speedup = metrics.startup_ms / rust_startup_p50_ms.max(1e-9);
        let _ = writeln!(
            stdout,
            "js-gate PASS: rust vs {prog}: sha256 {rust_sha256_ms:.4}ms < {:.4}ms ({sha_speedup:.2}x), startup {rust_startup_p50_ms:.4}ms < {:.4}ms ({start_speedup:.2}x) [iterations={iterations}]",
            metrics.sha256_ms, metrics.startup_ms
        );
    }

    if !compared_any {
        return Err(
            "js-gate FAIL: no JS runtime (bun or node) available to verify strict Rust < JS comparison"
                .to_string(),
        );
    }
    Ok(())
}

fn check_js_sha256_and_startup_gate(
    repo_root: &Path,
    parsed: &GateArgs,
    rust_startup_p50_ms: f64,
    bun_startup_p50_ms: Option<f64>,
    stdout: &mut dyn Write,
) -> Result<(), String> {
    let evidence_ts = repo_root.join(EVIDENCE_SHA256_REL_PATH);
    if !evidence_ts.is_file() {
        return Err(format!("js-gate FAIL: missing {}", evidence_ts.display()));
    }
    let iterations = parsed
        .sha256_iterations
        .unwrap_or(DEFAULT_SHA256_ITERATIONS);
    let (rust_sha256_ms, expected_digest) = measure_rust_sha256_ms(iterations)?;
    let js_env = sanitized_js_env();

    check_js_sha256_and_startup_gate_with(
        parsed,
        iterations,
        rust_sha256_ms,
        rust_startup_p50_ms,
        bun_startup_p50_ms,
        stdout,
        |prog, args, cached_startup_ms| {
            let startup_ms = match cached_startup_ms {
                Some(ms) => Some(ms),
                None => measure_js_version_p50_ms(prog, &js_env, JS_BENCH_TIMEOUT)?,
            };
            let Some(startup_ms) = startup_ms else {
                return Ok(None);
            };
            let sha256_ms = measure_js_sha256_ms(
                prog,
                args,
                &evidence_ts,
                iterations,
                &expected_digest,
                &js_env,
                JS_BENCH_TIMEOUT,
            )?;
            Ok(Some(JsRuntimeMetrics {
                startup_ms,
                sha256_ms,
            }))
        },
    )
}

fn measure_bun_version_p50_ms() -> Result<Option<f64>, String> {
    let js_env = sanitized_js_env();
    measure_js_version_p50_ms("bun", &js_env, JS_BENCH_TIMEOUT)
}

fn check_sizes(
    repo_root: &Path,
    args: &GateArgs,
    budgets: &BinaryBudgets,
    stdout: &mut dyn Write,
) -> Result<(), String> {
    let srv_dir = resolve_target_dir(
        args.server_target_dir.as_deref(),
        repo_root.join("server-rs/target"),
    );
    let gpui_dir = resolve_target_dir(
        args.gpui_target_dir.as_deref(),
        repo_root.join("experiments/desk-gpui/target"),
    );
    for (name, dir, budget) in [
        ("af-desk-server", &srv_dir, budgets.af_desk_server),
        ("af-leader-mcp", &srv_dir, budgets.af_leader_mcp),
    ] {
        let path = release_bin_path(dir, name);
        let len = fs::metadata(&path)
            .map_err(|e| format!("size-gate FAIL: missing {} ({e})", path.display()))?
            .len();
        let _ = writeln!(stdout, "{}", check_binary_size_limit(name, len, budget)?);
    }
    let gpui_path = release_bin_path(&gpui_dir, "desk-gpui");
    if gpui_path.is_file() {
        let len = fs::metadata(&gpui_path)
            .map_err(|e| format!("size-gate FAIL: {e}"))?
            .len();
        let _ = writeln!(
            stdout,
            "{}",
            check_binary_size_limit("desk-gpui", len, budgets.desk_gpui)?
        );
    } else if args.include_gpui {
        return Err(format!(
            "size-gate FAIL: --include-gpui set but missing {}",
            gpui_path.display()
        ));
    } else {
        let _ = writeln!(
            stdout,
            "size-gate SKIPPED (optional): desk-gpui not built at {}",
            gpui_path.display()
        );
    }
    Ok(())
}

fn run_cli_inner(args: &[String], stdout: &mut dyn Write) -> Result<(), (i32, String)> {
    let parsed = parse_gate_args(args).map_err(|e| (2, format!("ERROR: {e}")))?;
    let repo_root =
        find_repo_root(parsed.repo_root.as_deref()).map_err(|e| (2, format!("ERROR: {e}")))?;
    let budget_path = parsed
        .budget_file
        .clone()
        .unwrap_or_else(|| repo_root.join(".agent-flow/perf-budgets.json"));
    let mut budgets = load_budgets(&budget_path).map_err(|e| (1, format!("ERROR: {e}")))?;
    apply_cli_overrides(&mut budgets, &parsed);

    if !parsed.bench_only {
        check_sizes(&repo_root, &parsed, &budgets.binaries, stdout).map_err(|e| (1, e))?;
    }
    if !parsed.size_only {
        let server_target = resolve_target_dir(
            parsed.server_target_dir.as_deref(),
            repo_root.join("server-rs/target"),
        );
        let server_bin = release_bin_path(&server_target, "af-desk-server");
        let mcp_bin = release_bin_path(&server_target, "af-leader-mcp");
        let migrations_dir = repo_root.join("server-rs/crates/af-desk-db/migrations");

        let (sb, lb) = (&budgets.server, &budgets.leader_mcp);
        let _ = writeln!(stdout, "{NO_TS_HTTP_SERVER_LINE}");
        let srv_m =
            measure_server_via_runner(&repo_root, &server_target, &server_bin, &migrations_dir, sb)
                .map_err(|e| (1, format!("ERROR: {e}")))?;
        let logical_cpus = std::thread::available_parallelism().ok().map(|n| n.get());
        let _ = writeln!(
            stdout,
            "{}",
            format_host_line(&host_cpu_model(), logical_cpus)
        );
        let _ = writeln!(stdout, "{}", format_server_metrics(&srv_m, sb));
        validate_server_measurements(&srv_m, sb).map_err(|e| (1, e))?;

        let mcp_m =
            measure_leader_mcp_suite(&mcp_bin, lb).map_err(|e| (1, format!("ERROR: {e}")))?;
        let bun_ms = if lb.require_faster_than_bun_startup {
            match measure_bun_version_p50_ms().map_err(|e| (1, format!("ERROR: {e}")))? {
                Some(ms) => Some(ms),
                None if parsed.strict || !parsed.allow_missing_bun => {
                    return Err((1, "mcp-gate FAIL: bun unavailable to verify af-leader-mcp initialize < bun --version".into()));
                }
                None => {
                    let _ = writeln!(
                        stdout,
                        "mcp-gate NOTE: bun unavailable locally; skipped bun --version comparison"
                    );
                    None
                }
            }
        } else {
            None
        };
        let bun_note = bun_ms
            .map(|ms| format!(" vs bun_version_p50={ms:.4}ms"))
            .unwrap_or_default();
        let _ = writeln!(
            stdout,
            "mcp-gate METRICS: amfi_warmup={:.2}ms init_p50={:.4}ms (<= {:.4}ms{bun_note}) init_p95={:.4}ms (<= {:.4}ms) tools_list_p50={:.4}ms tools_list_p95={:.4}ms (<= {:.4}ms) rss={}KiB (<= {}KiB)",
            mcp_m.amfi_warmup_ms,
            mcp_m.init_p50_ms,
            lb.init_p50_ms,
            mcp_m.init_p95_ms,
            lb.init_p95_ms,
            mcp_m.tools_list_p50_ms,
            mcp_m.tools_list_p95_ms,
            lb.tools_list_p95_ms,
            mcp_m.rss_kib,
            lb.rss_kib,
        );
        validate_leader_mcp_measurements(&mcp_m, lb, bun_ms).map_err(|e| (1, e))?;
        check_js_sha256_and_startup_gate(&repo_root, &parsed, mcp_m.init_p50_ms, bun_ms, stdout)
            .map_err(|e| (1, e))?;
        hotpath_bench::check_js_hotpaths_gate(&parsed, stdout).map_err(|e| (1, e))?;
    }
    let _ = writeln!(stdout, "size-speed-gate PASS");
    Ok(())
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    if matches!(args.first().map(String::as_str), Some("-h" | "--help")) {
        let _ = writeln!(
            stdout,
            "Usage: af-desk-tools size-speed-gate [--repo-root <dir>] [--budget-file <path>] [--server-target-dir <dir>] [--gpui-target-dir <dir>] [--include-gpui] [--size-only] [--bench-only] [--strict] [--allow-missing-bun] [--allow-missing-node] [--sha256-iterations <N>] [--hotpath-iterations <N>] [--max-af-desk-server-bytes <N>] [--max-af-leader-mcp-bytes <N>] [--max-desk-gpui-bytes <N>]"
        );
        return 0;
    }
    match run_cli_inner(args, stdout) {
        Ok(()) => 0,
        Err((code, msg)) => {
            let _ = writeln!(stderr, "{msg}");
            code
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    fn sample_budgets() -> PerfBudgets {
        PerfBudgets {
            schema_version: 1,
            binaries: BinaryBudgets {
                af_desk_server: BinarySizeBudget {
                    limit_bytes: 33_554_432,
                    strict_lt: false,
                },
                af_leader_mcp: BinarySizeBudget {
                    limit_bytes: 802_816,
                    strict_lt: false,
                },
                desk_gpui: BinarySizeBudget {
                    limit_bytes: 41_943_040,
                    strict_lt: false,
                },
            },
            server: ServerBudgets {
                cold_runs: 5,
                warm_requests: 50,
                cold_start_p50_ms: 200.0,
                cold_start_p95_ms: 300.0,
                idle_rss_kib: 24_576,
                health_p95_ms: 1.0,
                snapshot_p95_ms: 3.0,
            },
            leader_mcp: LeaderMcpBudgets {
                cold_runs: 5,
                warm_requests: 50,
                init_p50_ms: 15.0,
                init_p95_ms: 30.0,
                tools_list_p95_ms: 1.0,
                rss_kib: 8_192,
                require_faster_than_bun_startup: true,
            },
        }
    }

    struct TempTestDir(PathBuf);

    impl TempTestDir {
        fn create(label: &str) -> Result<Self, String> {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = env::temp_dir().join(format!(
                "af-desk-gate-{label}-{}-{seq}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&dir)
                .map_err(|err| format!("failed to create temp dir {}: {err}", dir.display()))?;
            Ok(Self(dir))
        }
    }

    impl Drop for TempTestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn binary_size_ceiling_enforces_strict_lt_and_le_boundaries() {
        let strict = BinarySizeBudget {
            limit_bytes: 524_288,
            strict_lt: true,
        };
        assert!(check_binary_size_limit("af-desk-server", 524_287, strict).is_ok());
        assert!(check_binary_size_limit("af-desk-server", 524_288, strict).is_err());

        let inclusive = BinarySizeBudget {
            limit_bytes: 802_816,
            strict_lt: false,
        };
        assert!(check_binary_size_limit("af-leader-mcp", 802_816, inclusive).is_ok());
        assert!(check_binary_size_limit("af-leader-mcp", 802_817, inclusive).is_err());
    }

    #[test]
    fn cli_overrides_lower_ceilings_and_fail_size_gate() {
        let mut budgets = sample_budgets();
        let parsed = parse_gate_args(&[
            "--size-only".to_string(),
            "--max-af-leader-mcp-bytes".to_string(),
            "500000".to_string(),
        ])
        .expect("parse args");
        apply_cli_overrides(&mut budgets, &parsed);
        assert_eq!(budgets.binaries.af_leader_mcp.limit_bytes, 500_000);
        assert!(
            check_binary_size_limit("af-leader-mcp", 735_472, budgets.binaries.af_leader_mcp)
                .is_err()
        );
    }

    #[test]
    fn size_only_gate_checks_real_temp_files_and_fails_when_ceiling_lowered() {
        let dir = TempTestDir::create("unit-size").expect("temp dir");
        let root = &dir.0;
        for sub in ["server-rs", ".agent-flow", "server-rs/target/release"] {
            fs::create_dir_all(root.join(sub)).expect("mkdir");
        }
        fs::write(root.join("server-rs/Cargo.toml"), "[workspace]\n").expect("write cargo");

        let budget_json = serde_json::json!({
            "schema_version": 1,
            "binaries": {
                "af_desk_server": { "limit_bytes": 200, "strict_lt": false },
                "af_leader_mcp": { "limit_bytes": 50, "strict_lt": false },
                "desk_gpui": { "limit_bytes": 300, "strict_lt": false }
            },
            "server": {
                "cold_runs": 5, "warm_requests": 50,
                "cold_start_p50_ms": 200.0, "cold_start_p95_ms": 300.0,
                "idle_rss_kib": 24576, "health_p95_ms": 1.0, "snapshot_p95_ms": 3.0
            },
            "leader_mcp": {
                "cold_runs": 5, "warm_requests": 50,
                "init_p50_ms": 15.0, "init_p95_ms": 30.0,
                "tools_list_p95_ms": 1.0, "rss_kib": 8192,
                "require_faster_than_bun_startup": true
            }
        });
        let budget_file = root.join(".agent-flow/perf-budgets.json");
        fs::write(&budget_file, budget_json.to_string()).expect("write budgets");

        let suffix = env::consts::EXE_SUFFIX;
        for (rel, len) in [
            ("server-rs/target/release/af-desk-server", 128),
            ("server-rs/target/release/af-leader-mcp", 40),
        ] {
            fs::write(root.join(format!("{rel}{suffix}")), vec![0u8; len]).expect("write bin");
        }

        let pass_args = vec![
            "--repo-root".to_string(),
            root.display().to_string(),
            "--budget-file".to_string(),
            budget_file.display().to_string(),
            "--server-target-dir".to_string(),
            root.join("server-rs/target").display().to_string(),
            "--gpui-target-dir".to_string(),
            root.join("gpui-target").display().to_string(),
            "--size-only".to_string(),
        ];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(run_cli(&pass_args, &mut out, &mut err), 0);

        let mut fail_args = pass_args;
        fail_args.push("--max-af-leader-mcp-bytes".to_string());
        fail_args.push("39".to_string());
        let (mut out2, mut err2) = (Vec::new(), Vec::new());
        assert_eq!(run_cli(&fail_args, &mut out2, &mut err2), 1);
        assert!(String::from_utf8_lossy(&err2).contains("violates ceiling <= 39 B"));
    }

    #[test]
    fn validates_server_and_mcp_latency_and_rss_budgets() {
        let budgets = sample_budgets();
        let srv_ok = ServerMeasurements {
            amfi_warmup_ms: 200.0,
            cold_p50_ms: 120.0,
            cold_p95_ms: 150.0,
            cold_min_ms: 110.0,
            cold_samples_ms: vec![110.0, 120.0, 125.5, 140.0, 150.0],
            idle_rss_kib: 16_128,
            health_p50_ms: 0.15,
            health_p95_ms: 0.40,
            snapshot_p50_ms: 0.60,
            snapshot_p95_ms: 1.20,
        };
        assert!(validate_server_measurements(&srv_ok, &budgets.server).is_ok());

        let mut srv_bad = srv_ok.clone();
        srv_bad.idle_rss_kib = 24_577;
        assert!(validate_server_measurements(&srv_bad, &budgets.server).is_err());

        let mcp_ok = LeaderMcpMeasurements {
            amfi_warmup_ms: 50.0,
            init_p50_ms: 3.1,
            init_p95_ms: 4.5,
            tools_list_p50_ms: 0.08,
            tools_list_p95_ms: 0.15,
            rss_kib: 2_176,
        };
        assert!(validate_leader_mcp_measurements(&mcp_ok, &budgets.leader_mcp, Some(4.0)).is_ok());
        assert!(validate_leader_mcp_measurements(&mcp_ok, &budgets.leader_mcp, Some(3.1)).is_err());

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            let err_actual = check_le_f64("server-gate", "cold start p50", bad, 200.0)
                .expect_err("actual invalid timing must fail");
            assert!(err_actual.contains("invalid timing"), "err={err_actual}");
            let err_budget = check_le_f64("server-gate", "cold start p50", 10.0, bad)
                .expect_err("budget invalid timing must fail");
            assert!(err_budget.contains("invalid timing"), "err={err_budget}");

            let mut bad_mcp = mcp_ok.clone();
            bad_mcp.init_p50_ms = bad;
            let err_mcp =
                validate_leader_mcp_measurements(&bad_mcp, &budgets.leader_mcp, Some(4.0))
                    .expect_err("init_p50_ms invalid timing must fail");
            assert!(err_mcp.contains("invalid timing"), "err={err_mcp}");

            let err_bun = validate_leader_mcp_measurements(&mcp_ok, &budgets.leader_mcp, Some(bad))
                .expect_err("bun_startup_p50_ms invalid timing must fail");
            assert!(
                err_bun.contains("invalid bun --version p50"),
                "err={err_bun}"
            );
        }
        let err_bun_zero =
            validate_leader_mcp_measurements(&mcp_ok, &budgets.leader_mcp, Some(0.0))
                .expect_err("bun_startup_p50_ms=0.0 must fail closed");
        assert!(
            err_bun_zero.contains("invalid bun --version p50"),
            "err={err_bun_zero}"
        );

        let mut zero_mcp = mcp_ok;
        zero_mcp.init_p50_ms = 0.0;
        let err_init_zero_some =
            validate_leader_mcp_measurements(&zero_mcp, &budgets.leader_mcp, Some(4.0))
                .expect_err("init_p50_ms=0.0 with Some(bun) must fail closed");
        assert!(
            err_init_zero_some.contains("invalid initialize p50"),
            "err={err_init_zero_some}"
        );
        let err_init_zero_none =
            validate_leader_mcp_measurements(&zero_mcp, &budgets.leader_mcp, None)
                .expect_err("init_p50_ms=0.0 with None must fail closed");
        assert!(
            err_init_zero_none.contains("invalid initialize p50"),
            "err={err_init_zero_none}"
        );

        let mut nan_srv = srv_ok;
        nan_srv.cold_p50_ms = f64::NAN;
        let err_srv = validate_server_measurements(&nan_srv, &budgets.server)
            .expect_err("NaN server cold_p50_ms must fail");
        assert!(err_srv.contains("invalid timing"), "err={err_srv}");
    }

    #[test]
    fn parses_committed_perf_budgets_file() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let repo_root = manifest_dir
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .expect("repo root");
        let path = repo_root.join(".agent-flow/perf-budgets.json");
        let loaded = load_budgets(&path).expect("load committed perf-budgets.json");
        assert_eq!(loaded.binaries.af_desk_server.limit_bytes, 28_177_157);
        assert_eq!(loaded.binaries.af_leader_mcp.limit_bytes, 898_349);
        assert_eq!(loaded.binaries.desk_gpui.limit_bytes, 41_943_040);
        assert_eq!(loaded.server.cold_runs, 5);
        assert_eq!(loaded.server.cold_start_p50_ms, 200.0);
        assert_eq!(loaded.server.cold_start_p95_ms, 300.0);
    }

    #[test]
    fn host_line_carries_cpu_model_and_logical_cpus() {
        assert_eq!(
            format_host_line("Apple M5 Pro", Some(18)),
            "server-gate HOST: cpu_model=Apple M5 Pro logical_cpus=18"
        );
        assert_eq!(
            format_host_line("unknown", None),
            "server-gate HOST: cpu_model=unknown logical_cpus=unknown"
        );
    }

    #[test]
    fn cpuinfo_model_handles_x86_arm64_and_unknown() {
        let x86 = "processor\t: 0\nvendor_id\t: GenuineIntel\nmodel name\t: Intel(R) Xeon(R) CPU @ 2.20GHz\n";
        assert_eq!(
            parse_cpuinfo_model(x86).as_deref(),
            Some("Intel(R) Xeon(R) CPU @ 2.20GHz")
        );
        let arm = "processor\t: 0\nBogoMIPS\t: 50.00\nCPU implementer\t: 0x41\nCPU architecture: 8\nCPU variant\t: 0x3\nCPU part\t: 0xd0c\n";
        assert_eq!(
            parse_cpuinfo_model(arm).as_deref(),
            Some("arm64 implementer=0x41 part=0xd0c")
        );
        assert_eq!(parse_cpuinfo_model("processor\t: 0\n"), None);
    }

    #[test]
    fn runner_report_json_parses_as_gate_measurements() {
        let cold = af_journey_runner::bench_server::summarize_cold_samples(&[
            140.0, 110.0, 150.0, 120.0, 125.5,
        ])
        .expect("summary");
        let report = af_journey_runner::bench_server::ServerBenchReport {
            amfi_warmup_ms: 1.0,
            cold_p50_ms: cold.p50_ms,
            cold_p95_ms: cold.p95_ms,
            cold_min_ms: cold.min_ms,
            cold_samples_ms: cold.sorted_ms.clone(),
            idle_rss_kib: 4,
            health_p50_ms: 0.1,
            health_p95_ms: 0.2,
            snapshot_p50_ms: 0.3,
            snapshot_p95_ms: 0.4,
        };
        let json = serde_json::to_string(&report).expect("serialize");
        let parsed: ServerMeasurements = serde_json::from_str(&json).expect("gate parses runner");
        assert_eq!(parsed.cold_samples_ms, cold.sorted_ms);
        assert_eq!(parsed.cold_min_ms, 110.0);
        assert_eq!(parsed.cold_p95_ms, 150.0);
    }

    #[test]
    fn server_metrics_line_includes_min_and_samples_and_runner_json_requires_them() {
        let budgets = sample_budgets();
        let m = ServerMeasurements {
            amfi_warmup_ms: 200.0,
            cold_p50_ms: 120.0,
            cold_p95_ms: 150.0,
            cold_min_ms: 110.0,
            cold_samples_ms: vec![110.0, 120.0, 125.5, 140.0, 150.0],
            idle_rss_kib: 16_128,
            health_p50_ms: 0.15,
            health_p95_ms: 0.40,
            snapshot_p50_ms: 0.60,
            snapshot_p95_ms: 1.20,
        };
        let line = format_server_metrics(&m, &budgets.server);
        assert!(line.contains("cold_min=110.00ms"), "{line}");
        assert!(
            line.contains("cold_samples=[110.00,120.00,125.50,140.00,150.00]"),
            "{line}"
        );

        let full = r#"{"amfi_warmup_ms":1.0,"cold_p50_ms":2.0,"cold_p95_ms":3.0,"cold_min_ms":1.5,"cold_samples_ms":[1.5,2.0,3.0],"idle_rss_kib":4,"health_p50_ms":0.1,"health_p95_ms":0.2,"snapshot_p50_ms":0.3,"snapshot_p95_ms":0.4}"#;
        let parsed: ServerMeasurements = serde_json::from_str(full).expect("parse");
        assert_eq!(parsed.cold_samples_ms, vec![1.5, 2.0, 3.0]);
        assert_eq!(parsed.cold_min_ms, 1.5);
        let without = full.replace(r#""cold_samples_ms":[1.5,2.0,3.0],"#, "");
        assert!(serde_json::from_str::<ServerMeasurements>(&without).is_err());
    }

    #[test]
    fn percentile_ms_uses_nearest_rank_for_n5_and_n50() {
        let n5 = [5.0, 1.0, 3.0, 2.0, 4.0];
        assert_eq!(percentile_ms(&n5, 0.50), Some(3.0));
        assert_eq!(percentile_ms(&n5, 0.95), Some(5.0));

        let n50: Vec<f64> = (1..=50).rev().map(f64::from).collect();
        assert_eq!(percentile_ms(&n50, 0.50), Some(25.0));
        assert_eq!(percentile_ms(&n50, 0.95), Some(48.0));
    }

    #[test]
    fn validates_nonzero_run_counts_and_times_out_hung_mcp_stdio() {
        let dir = TempTestDir::create("unit-timeout").expect("temp dir");
        let bad_budget = dir.0.join("bad-budgets.json");
        let mut bad_json = serde_json::json!({
            "schema_version": 1,
            "binaries": {
                "af_desk_server": { "limit_bytes": 200, "strict_lt": false },
                "af_leader_mcp": { "limit_bytes": 50, "strict_lt": false },
                "desk_gpui": { "limit_bytes": 300, "strict_lt": false }
            },
            "server": {
                "cold_runs": 0, "warm_requests": 50,
                "cold_start_p50_ms": 200.0, "cold_start_p95_ms": 300.0,
                "idle_rss_kib": 24576, "health_p95_ms": 1.0, "snapshot_p95_ms": 3.0
            },
            "leader_mcp": {
                "cold_runs": 5, "warm_requests": 50,
                "init_p50_ms": 15.0, "init_p95_ms": 30.0,
                "tools_list_p95_ms": 1.0, "rss_kib": 8192,
                "require_faster_than_bun_startup": true
            }
        });
        fs::write(&bad_budget, bad_json.to_string()).expect("write bad budgets");
        assert!(load_budgets(&bad_budget).is_err());

        bad_json["server"]["cold_runs"] = serde_json::json!(1);
        bad_json["leader_mcp"]["warm_requests"] = serde_json::json!(0);
        fs::write(&bad_budget, bad_json.to_string()).expect("write bad mcp budgets");
        assert!(load_budgets(&bad_budget).is_err());

        let mut b = sample_budgets();
        b.leader_mcp.warm_requests = 0;
        assert!(measure_leader_mcp_suite(Path::new("/bin/sh"), &b.leader_mcp).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = dir.0.join("hang-mcp.sh");
            fs::write(&script, "#!/bin/sh\nsleep 2\n").expect("write hang script");
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
            let err = run_single_mcp_probe(&script, 0, Duration::from_millis(50))
                .expect_err("must timeout on hung stdio");
            assert!(err.contains("timeout"), "unexpected err: {err}");
        }
    }

    #[test]
    fn strict_js_comparison_rejects_equal_or_slower_rust() {
        assert!(validate_rust_faster_than_js("bun", 10.0, 20.0, 2.0, 4.0).is_ok());
        assert!(validate_rust_faster_than_js("bun", 20.0, 20.0, 2.0, 4.0).is_err());
        assert!(validate_rust_faster_than_js("bun", 25.0, 20.0, 2.0, 4.0).is_err());
        assert!(validate_rust_faster_than_js("node", 10.0, 20.0, 4.0, 4.0).is_err());
        assert!(validate_rust_faster_than_js("node", 10.0, 20.0, 5.0, 4.0).is_err());
    }

    #[test]
    fn parses_js_sha256_output_and_verifies_digest_and_rust_sha256() {
        let (rust_ms, expected) = measure_rust_sha256_ms(5).expect("rust sha256");
        assert!(rust_ms >= 0.0);
        assert_eq!(expected.len(), 64);

        let ok_line = format!(r#"{{"total_ms":42.5,"digest":"{expected}"}}"#);
        let parsed_ms = parse_js_sha256_output(ok_line.as_bytes(), &expected, "node").expect("ok");
        assert!((parsed_ms - 42.5).abs() < 1e-6);

        assert!(
            parse_js_sha256_output(
                r#"{"total_ms":42.5,"digest":"0000"}"#.as_bytes(),
                &expected,
                "node"
            )
            .is_err()
        );
        assert!(parse_js_sha256_output(b"", &expected, "node").is_err());

        let parsed = parse_gate_args(&[
            "--allow-missing-node".to_string(),
            "--sha256-iterations".to_string(),
            "25".to_string(),
        ])
        .expect("args");
        assert!(parsed.allow_missing_node);
        assert_eq!(parsed.sha256_iterations, Some(25));
        assert!(parse_gate_args(&["--sha256-iterations".to_string(), "0".to_string()]).is_err());
    }

    #[test]
    fn rejects_non_finite_and_non_positive_timings_in_js_validators() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            assert!(
                validate_rust_faster_than_js("bun", bad, 20.0, 2.0, 4.0).is_err(),
                "rust_sha256_ms={bad} must fail"
            );
            assert!(
                validate_rust_faster_than_js("bun", 10.0, bad, 2.0, 4.0).is_err(),
                "js_sha256_ms={bad} must fail"
            );
            assert!(
                validate_rust_faster_than_js("bun", 10.0, 20.0, bad, 4.0).is_err(),
                "rust_startup_ms={bad} must fail"
            );
            assert!(
                validate_rust_faster_than_js("bun", 10.0, 20.0, 2.0, bad).is_err(),
                "js_startup_ms={bad} must fail"
            );
        }

        let (_, expected) = measure_rust_sha256_ms(1).expect("rust sha256");
        for bad_total in ["0.0", "-0.0", "-1.5", "1e309", "\"NaN\"", "\"Infinity\""] {
            let line = format!(r#"{{"total_ms":{bad_total},"digest":"{expected}"}}"#);
            assert!(
                parse_js_sha256_output(line.as_bytes(), &expected, "node").is_err(),
                "total_ms={bad_total} must fail"
            );
        }
    }

    #[test]
    fn js_comparison_gate_fails_closed_when_runtimes_missing_or_strict() {
        let strict_args = GateArgs {
            strict: true,
            allow_missing_bun: true,
            allow_missing_node: true,
            ..GateArgs::default()
        };
        let mut out = Vec::new();
        let err = check_js_sha256_and_startup_gate_with(
            &strict_args,
            1000,
            10.0,
            2.0,
            None,
            &mut out,
            |_, _, _| Ok(None),
        )
        .expect_err("--strict must fail closed even with allow-missing flags");
        assert!(err.contains("bun unavailable"), "unexpected err: {err}");

        let missing_node_args = GateArgs {
            allow_missing_bun: true,
            allow_missing_node: false,
            ..GateArgs::default()
        };
        let mut out2 = Vec::new();
        let err2 = check_js_sha256_and_startup_gate_with(
            &missing_node_args,
            1000,
            10.0,
            2.0,
            Some(5.0),
            &mut out2,
            |prog, _, _| match prog {
                "bun" => Ok(Some(JsRuntimeMetrics {
                    startup_ms: 5.0,
                    sha256_ms: 100.0,
                })),
                _ => Ok(None),
            },
        )
        .expect_err("missing node without --allow-missing-node must fail closed");
        assert!(err2.contains("node unavailable"), "unexpected err: {err2}");

        let both_allowed_args = GateArgs {
            allow_missing_bun: true,
            allow_missing_node: true,
            ..GateArgs::default()
        };
        let mut out3 = Vec::new();
        let err3 = check_js_sha256_and_startup_gate_with(
            &both_allowed_args,
            1000,
            10.0,
            2.0,
            None,
            &mut out3,
            |_, _, _| Ok(None),
        )
        .expect_err("both runtimes missing with allow flags must fail closed (!compared_any)");
        assert!(
            err3.contains("no JS runtime (bun or node) available"),
            "unexpected err: {err3}"
        );

        let mut out4 = Vec::new();
        check_js_sha256_and_startup_gate_with(
            &both_allowed_args,
            1000,
            10.0,
            2.0,
            None,
            &mut out4,
            |prog, _, _| match prog {
                "bun" => Ok(Some(JsRuntimeMetrics {
                    startup_ms: 5.0,
                    sha256_ms: 100.0,
                })),
                _ => Ok(None),
            },
        )
        .expect("single runtime passing with other allowed missing should pass");
        let stdout4 = String::from_utf8_lossy(&out4);
        assert!(stdout4.contains("js-gate PASS: rust vs bun"));
        assert!(stdout4.contains("js-gate NOTE: node unavailable locally"));
    }
}
