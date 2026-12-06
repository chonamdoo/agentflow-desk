use std::fs::{self, File};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Empty};
use hyper::client::conn::http1::SendRequest;
use hyper_util::rt::TokioIo;
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::time::{Instant, sleep, timeout};

static BENCH_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize)]
pub struct ServerBenchReport {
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
pub struct ServerBenchConfig {
    pub server_bin: PathBuf,
    pub migrations_dir: Option<PathBuf>,
    pub cold_runs: usize,
    pub warm_requests: usize,
}

struct TempHomeGuard(PathBuf);

impl TempHomeGuard {
    fn create() -> Result<Self, String> {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let seq = BENCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("af-bench-srv-{}-{seq}-{ns}", std::process::id()));
        fs::create_dir_all(&dir)
            .map_err(|err| format!("failed to create temp home {}: {err}", dir.display()))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempHomeGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildProcessGuard(Option<Child>);

impl ChildProcessGuard {
    fn id(&self) -> Option<u32> {
        self.0.as_ref().and_then(Child::id)
    }

    async fn shutdown(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                sleep(Duration::from_millis(10)).await;
            }
        }
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
}

impl Drop for ChildProcessGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.start_kill();
        }
    }
}

pub fn percentile_ms(samples: &[f64], pct: f64) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut s = samples.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    s.get(((s.len() - 1) as f64 * pct.clamp(0.0, 1.0)).floor() as usize)
        .copied()
}

pub fn median_u64(samples: &[u64]) -> Option<u64> {
    if samples.is_empty() {
        return None;
    }
    let mut s = samples.to_vec();
    s.sort_unstable();
    Some(s[s.len() / 2])
}

fn read_rss_kib(pid: u32) -> Result<u64, String> {
    let out = std::process::Command::new("ps")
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

fn parse_ready_port(line: &str) -> Option<u16> {
    let val: Value = serde_json::from_str(line.trim()).ok()?;
    if val.get("ready") != Some(&Value::Bool(true)) {
        return None;
    }
    val.get("port")?
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p > 0)
}

async fn connect_keepalive(port: u16) -> Result<SendRequest<Empty<Bytes>>, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let sock = TcpStream::connect(addr)
        .await
        .map_err(|err| format!("connect {addr} failed: {err}"))?;
    let _ = sock.set_nodelay(true);
    let (tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(sock))
        .await
        .map_err(|err| format!("http1 handshake failed: {err}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    Ok(tx)
}

async fn send_get(
    tx: &mut SendRequest<Empty<Bytes>>,
    port: u16,
    path: &str,
    token: &str,
) -> Result<StatusCode, String> {
    tx.ready()
        .await
        .map_err(|err| format!("http client not ready for {path}: {err}"))?;
    let req = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Empty::new())
        .map_err(|err| format!("build request {path} failed: {err}"))?;
    let res = tx
        .send_request(req)
        .await
        .map_err(|err| format!("GET {path} failed: {err}"))?;
    let status = res.status();
    let _ = res
        .into_body()
        .collect()
        .await
        .map_err(|err| format!("read body {path} failed: {err}"))?;
    Ok(status)
}

async fn send_and_time_get(
    tx: &mut SendRequest<Empty<Bytes>>,
    port: u16,
    path: &str,
    tok: &str,
    guard: &mut ChildProcessGuard,
) -> Result<f64, String> {
    let t0 = Instant::now();
    let st = send_get(tx, port, path, tok).await?;
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    if st != StatusCode::OK {
        guard.shutdown().await;
        return Err(format!("GET {path} returned {st}"));
    }
    Ok(ms)
}

async fn run_single_probe(
    cfg: &ServerBenchConfig,
    measure_warm: usize,
) -> Result<(f64, u64, Vec<f64>, Vec<f64>), String> {
    let temp_home = TempHomeGuard::create()?;
    let home = temp_home.path();
    let stderr_path = home.join("server.stderr");
    let stderr_file = File::create(&stderr_path)
        .map_err(|err| format!("create {}: {err}", stderr_path.display()))?;

    let mut cmd = Command::new(&cfg.server_bin);
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        "0",
        "--host-mode",
        "normal",
        "--home",
    ])
    .arg(home);
    if let Some(mig) = cfg.migrations_dir.as_deref().filter(|p| p.is_dir()) {
        cmd.arg("--migrations-dir").arg(mig);
    }
    for (k, v) in [
        ("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1"),
        ("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1"),
        ("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1"),
    ] {
        cmd.env(k, v);
    }
    for k in ["HOME", "AFDESK_HOME", "AFDESK_DATA_DIR", "AFDESK_LOCK_HOME"] {
        cmd.env(k, home);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr_file));

    let t0 = Instant::now();
    let mut child = cmd
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| format!("spawn {} failed: {err}", cfg.server_bin.display()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "af-desk-server missing piped stdout".to_string())?;
    let mut guard = ChildProcessGuard(Some(child));
    let mut rdr = BufReader::new(stdout);

    let ready = timeout(Duration::from_secs(15), async {
        let mut line = String::new();
        loop {
            line.clear();
            if rdr.read_line(&mut line).await.map_err(|e| e.to_string())? == 0 {
                return Err("af-desk-server exited before ready line".to_string());
            }
            if let Some(port) = parse_ready_port(&line) {
                return Ok(port);
            }
        }
    })
    .await;

    let port = match ready {
        Ok(Ok(p)) => p,
        Ok(Err(msg)) => {
            guard.shutdown().await;
            let err_log = fs::read_to_string(&stderr_path).unwrap_or_default();
            return Err(format!("{msg}: {err_log}"));
        }
        Err(_) => {
            guard.shutdown().await;
            let err_log = fs::read_to_string(&stderr_path).unwrap_or_default();
            return Err(format!("af-desk-server ready timeout: {err_log}"));
        }
    };

    tokio::spawn(async move {
        let mut line = String::new();
        while rdr.read_line(&mut line).await.unwrap_or(0) > 0 {
            line.clear();
        }
    });

    let token = fs::read_to_string(home.join("install-token"))
        .map_err(|err| format!("read install-token failed: {err}"))?;
    let tok = token.trim();
    let mut tx = connect_keepalive(port).await?;
    let _ = send_and_time_get(&mut tx, port, "/api/health", tok, &mut guard).await?;
    let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let pid = guard
        .id()
        .ok_or_else(|| "missing af-desk-server child pid".to_string())?;
    let rss_kib = read_rss_kib(pid)?;

    let (mut health_samples, mut snapshot_samples) = (Vec::new(), Vec::new());
    if measure_warm > 0 {
        health_samples.reserve(measure_warm);
        snapshot_samples.reserve(measure_warm);
        for idx in 0..(5 + measure_warm) {
            let dh = send_and_time_get(&mut tx, port, "/api/health", tok, &mut guard).await?;
            let ds = send_and_time_get(&mut tx, port, "/api/snapshot", tok, &mut guard).await?;
            if idx >= 5 {
                health_samples.push(dh);
                snapshot_samples.push(ds);
            }
        }
    }

    drop(tx);
    guard.shutdown().await;
    Ok((cold_ms, rss_kib, health_samples, snapshot_samples))
}

pub async fn run_server_bench(cfg: &ServerBenchConfig) -> Result<ServerBenchReport, String> {
    if !cfg.server_bin.is_file() {
        return Err(format!(
            "missing af-desk-server binary at {}",
            cfg.server_bin.display()
        ));
    }
    let (amfi_warmup_ms, _, _, _) = run_single_probe(cfg, 0).await?;
    let runs = cfg.cold_runs.max(1);
    let mut cold_samples = Vec::with_capacity(runs);
    let mut rss_samples = Vec::with_capacity(runs);
    let mut health_samples = Vec::new();
    let mut snapshot_samples = Vec::new();

    for idx in 0..runs {
        let warm = if idx == 0 { cfg.warm_requests } else { 0 };
        let (cold_ms, rss_kib, h, s) = run_single_probe(cfg, warm).await?;
        cold_samples.push(cold_ms);
        rss_samples.push(rss_kib);
        if idx == 0 {
            health_samples = h;
            snapshot_samples = s;
        }
    }

    Ok(ServerBenchReport {
        amfi_warmup_ms,
        cold_p50_ms: percentile_ms(&cold_samples, 0.50).ok_or("no cold samples")?,
        cold_p95_ms: percentile_ms(&cold_samples, 0.95).ok_or("no cold samples")?,
        idle_rss_kib: median_u64(&rss_samples).ok_or("no rss samples")?,
        health_p50_ms: percentile_ms(&health_samples, 0.50).ok_or("no health samples")?,
        health_p95_ms: percentile_ms(&health_samples, 0.95).ok_or("no health samples")?,
        snapshot_p50_ms: percentile_ms(&snapshot_samples, 0.50).ok_or("no snapshot samples")?,
        snapshot_p95_ms: percentile_ms(&snapshot_samples, 0.95).ok_or("no snapshot samples")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ready_port_and_computes_percentiles() {
        assert_eq!(
            parse_ready_port(r#"{"ready":true,"url":"http://127.0.0.1:45123","port":45123}"#),
            Some(45123)
        );
        assert_eq!(parse_ready_port(r#"{"ready":false,"port":45123}"#), None);
        assert_eq!(parse_ready_port("not-json"), None);
        let vals = [5.0, 1.0, 3.0, 2.0, 4.0];
        assert_eq!(percentile_ms(&vals, 0.50), Some(3.0));
        assert_eq!(percentile_ms(&vals, 0.95), Some(4.0));
        assert_eq!(median_u64(&[300, 100, 200]), Some(200));
    }
}
