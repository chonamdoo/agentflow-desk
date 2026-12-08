use std::collections::BTreeMap;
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
const SERVER_IO_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize)]
pub struct ServerBenchReport {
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
        fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        Ok(Self(dir))
    }
}

impl Drop for TempHomeGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildProcessGuard(Option<Child>);

impl ChildProcessGuard {
    async fn shutdown(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        #[cfg(unix)]
        if let Some(pid) = child.id() {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .output();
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
    let idx = ((s.len() as f64 * pct.clamp(0.0, 1.0)).ceil() as usize)
        .saturating_sub(1)
        .min(s.len() - 1);
    s.get(idx).copied()
}

pub fn sorted_samples_ms(samples: &[f64]) -> Vec<f64> {
    let mut s = samples.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    s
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
    timeout(SERVER_IO_TIMEOUT, async {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let sock = TcpStream::connect(addr)
            .await
            .map_err(|err| format!("connect {addr} failed: {err}"))?;
        let _ = sock.set_nodelay(true);
        let (tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(sock))
            .await
            .map_err(|e| format!("http1 handshake: {e}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        Ok(tx)
    })
    .await
    .map_err(|_| format!("connect 127.0.0.1:{port} timed out"))?
}

async fn send_get_with_timeout(
    tx: &mut SendRequest<Empty<Bytes>>,
    port: u16,
    path: &str,
    token: &str,
    req_timeout: Duration,
) -> Result<StatusCode, String> {
    timeout(req_timeout, async {
        tx.ready()
            .await
            .map_err(|e| format!("not ready {path}: {e}"))?;
        let req = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {token}"))
            .body(Empty::new())
            .map_err(|e| format!("build {path}: {e}"))?;
        let res = tx
            .send_request(req)
            .await
            .map_err(|e| format!("GET {path}: {e}"))?;
        let status = res.status();
        let _ = res
            .into_body()
            .collect()
            .await
            .map_err(|e| format!("body {path}: {e}"))?;
        Ok(status)
    })
    .await
    .map_err(|_| format!("GET {path} timed out after {}ms", req_timeout.as_millis()))?
}

async fn send_and_time_get(
    tx: &mut SendRequest<Empty<Bytes>>,
    port: u16,
    path: &str,
    tok: &str,
    guard: &mut ChildProcessGuard,
) -> Result<f64, String> {
    let t0 = Instant::now();
    let st = match send_get_with_timeout(tx, port, path, tok, SERVER_IO_TIMEOUT).await {
        Ok(st) => st,
        Err(err) => {
            guard.shutdown().await;
            return Err(err);
        }
    };
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    if st != StatusCode::OK {
        guard.shutdown().await;
        return Err(format!("GET {path} returned {st}"));
    }
    Ok(ms)
}

pub(crate) fn build_bench_server_env(
    parent_env: impl IntoIterator<Item = (String, String)>,
    home: &Path,
) -> BTreeMap<String, String> {
    let mut env = crate::sandbox::build_sanitized_server_env(parent_env, &[], home);
    let h = home.display().to_string();
    for k in ["HOME", "AFDESK_HOME", "AFDESK_DATA_DIR", "AFDESK_LOCK_HOME"] {
        env.insert(k.into(), h.clone());
    }
    env
}

fn build_server_command(
    cfg: &ServerBenchConfig,
    home: &Path,
    stderr_file: File,
    parent_env: impl IntoIterator<Item = (String, String)>,
) -> Command {
    let env = build_bench_server_env(parent_env, home);
    let mut cmd = Command::new(&cfg.server_bin);
    cmd.env_clear()
        .envs(&env)
        .args("--host 127.0.0.1 --port 0 --host-mode normal --home".split_ascii_whitespace())
        .arg(home);
    if let Some(mig) = cfg.migrations_dir.as_deref().filter(|p| p.is_dir()) {
        cmd.arg("--migrations-dir").arg(mig);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr_file));
    cmd
}

async fn run_single_probe(
    cfg: &ServerBenchConfig,
    measure_warm: usize,
) -> Result<(f64, u64, Vec<f64>, Vec<f64>), String> {
    let temp_home = TempHomeGuard::create()?;
    let home = &temp_home.0;
    let stderr_path = home.join("server.stderr");
    let stderr_file = File::create(&stderr_path)
        .map_err(|err| format!("create {}: {err}", stderr_path.display()))?;
    let mut cmd = build_server_command(cfg, home, stderr_file, std::env::vars());

    let t0 = Instant::now();
    let mut child = cmd
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| format!("spawn {} failed: {err}", cfg.server_bin.display()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or("af-desk-server missing piped stdout")?;
    let mut guard = ChildProcessGuard(Some(child));
    let mut rdr = BufReader::new(stdout);

    let ready = timeout(Duration::from_secs(15), async {
        let mut line = String::new();
        while rdr.read_line(&mut line).await.map_err(|e| e.to_string())? > 0 {
            if let Some(port) = parse_ready_port(&line) {
                return Ok(port);
            }
            line.clear();
        }
        Err("af-desk-server exited before ready line".to_string())
    })
    .await;

    let port = match ready {
        Ok(Ok(p)) => p,
        other => {
            guard.shutdown().await;
            let err_log = fs::read_to_string(&stderr_path).unwrap_or_default();
            return Err(format!(
                "af-desk-server ready failed ({other:?}): {err_log}"
            ));
        }
    };
    tokio::spawn(async move {
        let mut line = String::new();
        while rdr.read_line(&mut line).await.unwrap_or(0) > 0 {
            line.clear();
        }
    });
    let token = fs::read_to_string(home.join("install-token"))
        .map_err(|e| format!("install-token: {e}"))?;
    let tok = token.trim();
    let mut tx = connect_keepalive(port).await?;
    let _ = send_and_time_get(&mut tx, port, "/api/health", tok, &mut guard).await?;
    let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let pid = guard
        .0
        .as_ref()
        .and_then(Child::id)
        .ok_or("missing af-desk-server child pid")?;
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
    if cfg.cold_runs < 1 || cfg.warm_requests < 1 {
        return Err("cold_runs and warm_requests must be >= 1".to_string());
    }
    if !cfg.server_bin.is_file() {
        return Err(format!(
            "missing af-desk-server binary at {}",
            cfg.server_bin.display()
        ));
    }
    let (amfi_warmup_ms, _, _, _) = run_single_probe(cfg, 0).await?;
    let runs = cfg.cold_runs;
    let (mut cold_samples, mut rss_samples) = (Vec::with_capacity(runs), Vec::with_capacity(runs));
    let (mut health_samples, mut snapshot_samples) = (Vec::new(), Vec::new());
    for idx in 0..runs {
        let warm = if idx == 0 { cfg.warm_requests } else { 0 };
        let (cold_ms, rss_kib, h, s) = run_single_probe(cfg, warm).await?;
        cold_samples.push(cold_ms);
        rss_samples.push(rss_kib);
        if idx == 0 {
            (health_samples, snapshot_samples) = (h, s);
        }
    }
    let cold_samples_ms = sorted_samples_ms(&cold_samples);
    Ok(ServerBenchReport {
        amfi_warmup_ms,
        cold_min_ms: *cold_samples_ms.first().ok_or("no cold samples")?,
        cold_p50_ms: percentile_ms(&cold_samples, 0.50).ok_or("no cold samples")?,
        cold_p95_ms: percentile_ms(&cold_samples, 0.95).ok_or("no cold samples")?,
        cold_samples_ms,
        idle_rss_kib: median_u64(&rss_samples).ok_or("no rss samples")?,
        health_p50_ms: percentile_ms(&health_samples, 0.50).ok_or("no health samples")?,
        health_p95_ms: percentile_ms(&health_samples, 0.95).ok_or("no health samples")?,
        snapshot_p50_ms: percentile_ms(&snapshot_samples, 0.50).ok_or("no snapshot samples")?,
        snapshot_p95_ms: percentile_ms(&snapshot_samples, 0.95).ok_or("no snapshot samples")?,
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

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
        assert_eq!(percentile_ms(&vals, 0.95), Some(5.0));
        let fifty: Vec<f64> = (1..=50).rev().map(f64::from).collect();
        assert_eq!(percentile_ms(&fifty, 0.95), Some(48.0));
        assert_eq!(median_u64(&[300, 100, 200]), Some(200));
    }

    #[test]
    fn report_json_carries_sorted_cold_samples_and_min() {
        let samples = sorted_samples_ms(&[190.0, 120.5, 300.25, 130.0, 125.0]);
        assert_eq!(samples, vec![120.5, 125.0, 130.0, 190.0, 300.25]);
        let report = ServerBenchReport {
            amfi_warmup_ms: 1.0,
            cold_p50_ms: 130.0,
            cold_p95_ms: 300.25,
            cold_min_ms: samples[0],
            cold_samples_ms: samples,
            idle_rss_kib: 1,
            health_p50_ms: 0.1,
            health_p95_ms: 0.2,
            snapshot_p50_ms: 0.3,
            snapshot_p95_ms: 0.4,
        };
        let json: Value = serde_json::to_value(&report).expect("serialize");
        assert_eq!(json["cold_min_ms"], 120.5);
        assert_eq!(
            json["cold_samples_ms"],
            serde_json::json!([120.5, 125.0, 130.0, 190.0, 300.25])
        );
    }

    #[tokio::test]
    async fn bench_server_env_strips_ambient_token_and_headless_host() {
        let dir = TempHomeGuard::create().expect("temp dir");
        let home = &dir.0;
        let ambient = vec![
            ("AFDESK_TOKEN".to_string(), "bad-ambient-token".to_string()),
            ("AFDESK_HEADLESS_HOST".to_string(), "1".to_string()),
            ("ANTHROPIC_API_KEY".to_string(), "sk-secret".to_string()),
            ("TMPDIR".to_string(), "/tmp".to_string()),
        ];
        let env = build_bench_server_env(ambient.clone(), home);
        assert!(!env.contains_key("AFDESK_TOKEN"));
        assert!(!env.contains_key("AFDESK_HEADLESS_HOST"));
        assert!(!env.contains_key("ANTHROPIC_API_KEY"));
        assert_eq!(env.get("TMPDIR").map(String::as_str), Some("/tmp"));
        assert_eq!(
            env.get("NO_PROXY").map(String::as_str),
            Some("127.0.0.1,localhost,::1")
        );
        assert_eq!(
            env.get("AFDESK_HOME").map(String::as_str),
            Some(home.to_str().unwrap())
        );

        let script = home.join("check-env.sh");
        fs::write(
            &script,
            "#!/bin/sh\nif [ -n \"${AFDESK_TOKEN:-}\" ] || [ -n \"${AFDESK_HEADLESS_HOST:-}\" ]; then exit 42; fi\n",
        )
        .expect("write script");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");
        let stderr_file = File::create(home.join("stderr.log")).expect("stderr");
        let cfg = ServerBenchConfig {
            server_bin: script,
            migrations_dir: None,
            cold_runs: 1,
            warm_requests: 1,
        };
        let mut cmd = build_server_command(&cfg, home, stderr_file, ambient);
        let status = cmd.status().await.expect("run child");
        assert!(status.success(), "ambient env leaked into child: {status}");
    }

    #[tokio::test]
    async fn send_get_enforces_request_timeout_and_run_bench_validates_counts() {
        let zero_cold = ServerBenchConfig {
            server_bin: PathBuf::from("/bin/sh"),
            migrations_dir: None,
            cold_runs: 0,
            warm_requests: 1,
        };
        assert!(run_server_bench(&zero_cold).await.is_err());
        let zero_warm = ServerBenchConfig {
            cold_runs: 1,
            warm_requests: 0,
            ..zero_cold
        };
        assert!(run_server_bench(&zero_warm).await.is_err());

        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = [0u8; 256];
            let _ = sock.read(&mut buf).await;
            sleep(Duration::from_millis(300)).await;
        });
        let mut tx = connect_keepalive(port).await.expect("connect");
        let err = send_get_with_timeout(
            &mut tx,
            port,
            "/api/health",
            "tok",
            Duration::from_millis(50),
        )
        .await
        .expect_err("must time out");
        assert!(err.contains("timed out"), "unexpected err: {err}");
        srv.abort();
    }
}
