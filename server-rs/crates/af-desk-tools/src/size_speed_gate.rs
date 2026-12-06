use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::journey::{JOURNEY_RUNNER_BIN_ENV, RunnerInvocation, resolve_runner_invocation};

const NO_TS_HTTP_SERVER_LINE: &str = "No TS HTTP server exists in the repository (app/apps/server was removed), so af-desk-server latency is gated against its own budget rather than against Bun.";
const MCP_RPC_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Deserialize)]
pub struct PerfBudgets {
    pub schema_version: u32,
    pub binaries: BinaryBudgets,
    pub server: ServerBudgets,
    pub leader_mcp: LeaderMcpBudgets,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BinaryBudgets {
    pub af_provider_exec: BinarySizeBudget,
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
    pub root_target_dir: Option<PathBuf>,
    pub server_target_dir: Option<PathBuf>,
    pub gpui_target_dir: Option<PathBuf>,
    pub include_gpui: bool,
    pub size_only: bool,
    pub bench_only: bool,
    pub strict: bool,
    pub allow_missing_bun: bool,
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

pub fn parse_gate_args(args: &[String]) -> Result<GateArgs, String> {
    let mut p = GateArgs::default();
    let mut i = 0usize;
    while i < args.len() {
        let f = args[i].as_str();
        let next_path = |idx: &mut usize| next_arg_value(args, idx, f).map(PathBuf::from);
        match f {
            "--repo-root" => p.repo_root = Some(next_path(&mut i)?),
            "--budget-file" => p.budget_file = Some(next_path(&mut i)?),
            "--root-target-dir" => p.root_target_dir = Some(next_path(&mut i)?),
            "--server-target-dir" => p.server_target_dir = Some(next_path(&mut i)?),
            "--gpui-target-dir" => p.gpui_target_dir = Some(next_path(&mut i)?),
            "--include-gpui" => p.include_gpui = true,
            "--size-only" => p.size_only = true,
            "--bench-only" => p.bench_only = true,
            "--strict" => p.strict = true,
            "--allow-missing-bun" => p.allow_missing_bun = true,
            "--max-af-provider-exec-bytes"
            | "--max-af-desk-server-bytes"
            | "--max-af-leader-mcp-bytes"
            | "--max-desk-gpui-bytes" => {
                let bin = match f {
                    "--max-af-provider-exec-bytes" => "af-provider-exec",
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
            "af-provider-exec" => budgets.binaries.af_provider_exec.limit_bytes = limit,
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
    check_le_u64("mcp-gate", "RSS", m.rss_kib, b.rss_kib)?;
    if b.require_faster_than_bun_startup
        && let Some(bun_ms) = bun_startup_p50_ms
        && m.init_p50_ms >= bun_ms
    {
        return Err(format!(
            "mcp-gate FAIL: initialize p50 {:.4} ms >= bun --version p50 {:.4} ms",
            m.init_p50_ms, bun_ms
        ));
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

fn measure_bun_version_p50_ms() -> Result<Option<f64>, String> {
    let mut samples = Vec::with_capacity(3);
    for idx in 0..4 {
        let t0 = Instant::now();
        match Command::new("bun")
            .arg("--version")
            .stdin(Stdio::null())
            .output()
        {
            Ok(out) if out.status.success() => {}
            Ok(_) => return Err("bun --version failed".to_string()),
            Err(e) if e.kind() == io::ErrorKind::NotFound && idx == 0 => return Ok(None),
            Err(e) => return Err(format!("bun --version failed: {e}")),
        }
        if idx > 0 {
            samples.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
    }
    Ok(percentile_ms(&samples, 0.50))
}

fn check_sizes(
    repo_root: &Path,
    args: &GateArgs,
    budgets: &BinaryBudgets,
    stdout: &mut dyn Write,
) -> Result<(), String> {
    let root_dir = resolve_target_dir(args.root_target_dir.as_deref(), repo_root.join("target"));
    let srv_dir = resolve_target_dir(
        args.server_target_dir.as_deref(),
        repo_root.join("server-rs/target"),
    );
    let gpui_dir = resolve_target_dir(
        args.gpui_target_dir.as_deref(),
        repo_root.join("experiments/desk-gpui/target"),
    );
    for (name, dir, budget) in [
        ("af-provider-exec", &root_dir, budgets.af_provider_exec),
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
        let _ = writeln!(
            stdout,
            "server-gate METRICS: amfi_warmup={:.2}ms cold_p50={:.2}ms (<= {:.2}ms) cold_p95={:.2}ms (<= {:.2}ms) idle_rss={}KiB (<= {}KiB) health_p50={:.4}ms health_p95={:.4}ms (<= {:.4}ms) snapshot_p50={:.4}ms snapshot_p95={:.4}ms (<= {:.4}ms)",
            srv_m.amfi_warmup_ms,
            srv_m.cold_p50_ms,
            sb.cold_start_p50_ms,
            srv_m.cold_p95_ms,
            sb.cold_start_p95_ms,
            srv_m.idle_rss_kib,
            sb.idle_rss_kib,
            srv_m.health_p50_ms,
            srv_m.health_p95_ms,
            sb.health_p95_ms,
            srv_m.snapshot_p50_ms,
            srv_m.snapshot_p95_ms,
            sb.snapshot_p95_ms,
        );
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
    }
    let _ = writeln!(stdout, "size-speed-gate PASS");
    Ok(())
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    if matches!(args.first().map(String::as_str), Some("-h" | "--help")) {
        let _ = writeln!(
            stdout,
            "Usage: af-desk-tools size-speed-gate [--repo-root <dir>] [--budget-file <path>] [--root-target-dir <dir>] [--server-target-dir <dir>] [--gpui-target-dir <dir>] [--include-gpui] [--size-only] [--bench-only] [--strict] [--allow-missing-bun] [--max-af-provider-exec-bytes <N>] [--max-af-desk-server-bytes <N>] [--max-af-leader-mcp-bytes <N>] [--max-desk-gpui-bytes <N>]"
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
                af_provider_exec: BinarySizeBudget {
                    limit_bytes: 524_288,
                    strict_lt: true,
                },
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
        assert!(check_binary_size_limit("af-provider-exec", 524_287, strict).is_ok());
        assert!(check_binary_size_limit("af-provider-exec", 524_288, strict).is_err());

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
        for sub in [
            "server-rs",
            ".agent-flow",
            "target/release",
            "server-rs/target/release",
        ] {
            fs::create_dir_all(root.join(sub)).expect("mkdir");
        }
        fs::write(root.join("server-rs/Cargo.toml"), "[workspace]\n").expect("write cargo");

        let budget_json = serde_json::json!({
            "schema_version": 1,
            "binaries": {
                "af_provider_exec": { "limit_bytes": 100, "strict_lt": true },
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
            ("target/release/af-provider-exec", 64),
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
            "--root-target-dir".to_string(),
            root.join("target").display().to_string(),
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
            idle_rss_kib: 16_128,
            health_p50_ms: 0.15,
            health_p95_ms: 0.40,
            snapshot_p50_ms: 0.60,
            snapshot_p95_ms: 1.20,
        };
        assert!(validate_server_measurements(&srv_ok, &budgets.server).is_ok());

        let mut srv_bad = srv_ok;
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
        assert_eq!(loaded.binaries.af_provider_exec.limit_bytes, 524_288);
        assert!(loaded.binaries.af_provider_exec.strict_lt);
        assert_eq!(loaded.binaries.af_desk_server.limit_bytes, 33_554_432);
        assert_eq!(loaded.binaries.af_leader_mcp.limit_bytes, 802_816);
        assert_eq!(loaded.binaries.desk_gpui.limit_bytes, 41_943_040);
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
                "af_provider_exec": { "limit_bytes": 100, "strict_lt": true },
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
}
