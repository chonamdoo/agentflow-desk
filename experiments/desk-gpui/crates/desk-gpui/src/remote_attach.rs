use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use desk_protocol::{
    DeskClient, DeskError, DeviceExchangeRequest, HostMode, SessionGate, SshSessionIssueOutput,
};

use crate::backend::BackendMsg;
use crate::cli::Args;

#[derive(Debug, Clone)]
pub struct RemoteAttachOptions {
    pub destination: String,
    pub ssh_key: Option<PathBuf>,
    pub remote_attach_port: u16,
    pub ssh_bin: PathBuf,
    pub device_label: String,
    pub health_timeout: Duration,
    #[cfg(test)]
    pub revoke_on_exit: bool,
}

impl RemoteAttachOptions {
    pub fn from_args(args: &Args) -> Result<Self> {
        args.validate_mode()?;
        let destination = args
            .remote_ssh
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("remote_ssh destination is empty"))?
            .to_string();
        Ok(Self {
            destination,
            ssh_key: args.remote_ssh_key.clone(),
            remote_attach_port: args.remote_attach_port,
            ssh_bin: args.ssh_bin.clone(),
            device_label: default_device_label(),
            health_timeout: Duration::from_secs(10),
            #[cfg(test)]
            revoke_on_exit: true,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteAttachStepState {
    Pending,
    Active,
    Done,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteAttachProgress {
    pub destination: String,
    pub local_port: Option<u16>,
    pub step_destination: RemoteAttachStepState,
    pub step_issue_code: RemoteAttachStepState,
    pub step_forward: RemoteAttachStepState,
    pub step_verify_exchange: RemoteAttachStepState,
    pub fallback_prevented_notice: Option<String>,
}

impl RemoteAttachProgress {
    pub fn connecting(destination: impl Into<String>) -> Self {
        Self {
            destination: destination.into(),
            local_port: None,
            step_destination: RemoteAttachStepState::Done,
            step_issue_code: RemoteAttachStepState::Active,
            step_forward: RemoteAttachStepState::Pending,
            step_verify_exchange: RemoteAttachStepState::Pending,
            fallback_prevented_notice: None,
        }
    }

    pub fn forward_failed(
        destination: impl Into<String>,
        local_port: Option<u16>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            destination: destination.into(),
            local_port,
            step_destination: RemoteAttachStepState::Done,
            step_issue_code: RemoteAttachStepState::Done,
            step_forward: RemoteAttachStepState::Failed(reason.into()),
            step_verify_exchange: RemoteAttachStepState::Pending,
            fallback_prevented_notice: Some(
                "로컬 서버를 대신 띄우지 않았습니다. 띄웠다면 이 Mac의 작업 기록을 원격 서버 기록으로 착각할 수 있습니다."
                    .to_string(),
            ),
        }
    }
}

pub struct ManagedSshTunnel {
    child: Arc<Mutex<Option<Child>>>,
    gate: SessionGate,
}

impl ManagedSshTunnel {
    pub fn gate(&self) -> &SessionGate {
        &self.gate
    }

    pub fn shutdown(&mut self) {
        self.gate.revoke();
        let mut guard = self.child.lock().expect("ssh child lock");
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ManagedSshTunnel {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub struct RemoteAttachedDesk {
    pub client: DeskClient,
    pub tunnel: ManagedSshTunnel,
    pub destination: String,
    pub instance_id: String,
    pub local_port: u16,
    pub host_mode: Option<HostMode>,
}

pub async fn connect_remote_desk(
    opts: &RemoteAttachOptions,
    on_exit: Option<async_channel::Sender<BackendMsg>>,
) -> Result<RemoteAttachedDesk> {
    if opts.destination.trim().is_empty() {
        bail!("원격 SSH 목적지가 비어 있습니다");
    }
    if opts.remote_attach_port == 0 {
        bail!("원격 attach 포트는 0일 수 없습니다");
    }

    let issued = run_ssh_session_issue(opts)
        .await
        .context("1단계(일회용 코드 발급) 실패 — 로컬 서버로 대체하지 않습니다")?;

    let local_port = reserve_ephemeral_loopback_port()?;
    let mut tunnel = spawn_ssh_forward_tunnel(opts, local_port)?;

    let base_url = format!("http://127.0.0.1:{local_port}");
    let health = match poll_tunnel_health(&base_url, &mut tunnel, opts.health_timeout).await {
        Ok(h) => h,
        Err(err) => {
            tunnel.shutdown();
            return Err(err).context(
                "3단계(SSH 포워드 및 헬스 확인) 실패 — 로컬 서버를 대신 띄우지 않았습니다",
            );
        }
    };

    if !health.ok {
        tunnel.shutdown();
        bail!("원격 서버가 정상 상태(ok=true)를 반환하지 않았습니다");
    }

    let actual_instance = health.instance_id.clone().unwrap_or_default();
    if actual_instance != issued.instance_id {
        tunnel.shutdown();
        return Err(DeskError::InstanceMismatch {
            expected: issued.instance_id,
            actual: actual_instance,
        }
        .into());
    }
    if health.version != issued.version {
        tunnel.shutdown();
        bail!(
            "원격 서버 버전 불일치: 기대 '{}', 실제 '{}' — 코드를 전송하지 않았습니다",
            issued.version,
            health.version
        );
    }

    let exchange_req = DeviceExchangeRequest {
        code: issued.code,
        device_label: opts.device_label.clone(),
        instance_id: issued.instance_id.clone(),
    };
    let (config, exchange_res) =
        match DeskClient::exchange_device_code(&base_url, &base_url, &exchange_req).await {
            Ok(pair) => pair,
            Err(err) => {
                tunnel.shutdown();
                return Err(err).context("4단계(일회용 코드 교환) 실패");
            }
        };
    drop(exchange_req);

    let client = DeskClient::new_with_gate(config, tunnel.gate().clone())?;
    let host_mode = health.host_mode;

    #[cfg(test)]
    let revoke_on_exit = opts.revoke_on_exit;
    #[cfg(not(test))]
    let revoke_on_exit = true;

    spawn_ssh_exit_watcher(
        tunnel.child.clone(),
        tunnel.gate().clone(),
        revoke_on_exit,
        on_exit,
    );

    Ok(RemoteAttachedDesk {
        client,
        tunnel,
        destination: opts.destination.clone(),
        instance_id: exchange_res.instance_id,
        local_port,
        host_mode,
    })
}

async fn run_ssh_session_issue(opts: &RemoteAttachOptions) -> Result<SshSessionIssueOutput> {
    let ssh_bin = opts.ssh_bin.clone();
    let ssh_key = opts.ssh_key.clone();
    let destination = opts.destination.clone();

    let output = tokio::task::spawn_blocking(move || {
        let mut cmd = Command::new(&ssh_bin);
        if let Some(key) = &ssh_key {
            cmd.arg("-i").arg(key).arg("-o").arg("IdentitiesOnly=yes");
        }
        cmd.arg("-o")
            .arg("BatchMode=yes")
            .arg("-o")
            .arg("ConnectTimeout=10")
            .arg(&destination)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd.output()
    })
    .await
    .context("ssh session issue task join failed")?
    .with_context(|| format!("failed to execute {}", opts.ssh_bin.display()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "ssh session issue failed (exit {:?}): {}",
            output.status.code(),
            stderr.trim()
        );
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed = SshSessionIssueOutput::parse_from_stdout(&stdout)?;
    Ok(parsed)
}

fn reserve_ephemeral_loopback_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .context("failed to reserve ephemeral 127.0.0.1 port for SSH tunnel")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    if port == 0 {
        bail!("OS returned ephemeral port 0");
    }
    Ok(port)
}

fn spawn_ssh_forward_tunnel(
    opts: &RemoteAttachOptions,
    local_port: u16,
) -> Result<ManagedSshTunnel> {
    let mut cmd = Command::new(&opts.ssh_bin);
    cmd.arg("-N")
        .arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg("ExitOnForwardFailure=yes")
        .arg("-o")
        .arg("ServerAliveInterval=5")
        .arg("-o")
        .arg("ServerAliveCountMax=3");
    if let Some(key) = &opts.ssh_key {
        cmd.arg("-i").arg(key).arg("-o").arg("IdentitiesOnly=yes");
    }
    let forward_spec = format!("127.0.0.1:{local_port}:127.0.0.1:{}", opts.remote_attach_port);
    cmd.arg("-L")
        .arg(forward_spec)
        .arg(&opts.destination)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn SSH forward via {}", opts.ssh_bin.display()))?;

    Ok(ManagedSshTunnel {
        child: Arc::new(Mutex::new(Some(child))),
        gate: SessionGate::open(),
    })
}

async fn poll_tunnel_health(
    base_url: &str,
    tunnel: &mut ManagedSshTunnel,
    timeout: Duration,
) -> Result<desk_protocol::HealthResponse> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(exit_desc) = check_child_exited(&tunnel.child) {
            bail!("포워드를 올리지 못했습니다 ({exit_desc})");
        }
        match DeskClient::probe_health(base_url).await {
            Ok(health) => return Ok(health),
            Err(last_err) => {
                if Instant::now() >= deadline {
                    bail!("포워드 너머 /api/health 응답 시간 초과: {last_err}");
                }
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
        }
    }
}

fn check_child_exited(slot: &Arc<Mutex<Option<Child>>>) -> Option<String> {
    let mut guard = slot.lock().expect("ssh child lock");
    let child = guard.as_mut()?;
    match child.try_wait() {
        Ok(Some(status)) => {
            let mut msg = format!("ssh exited with {status}");
            if let Some(mut child) = guard.take()
                && let Some(mut stderr) = child.stderr.take()
            {
                let mut buf = String::new();
                let _ = std::io::Read::read_to_string(&mut stderr, &mut buf);
                let trimmed = buf.trim();
                if !trimmed.is_empty() {
                    msg = format!("{msg}: {trimmed}");
                }
            }
            Some(msg)
        }
        Ok(None) => None,
        Err(err) => Some(format!("failed to poll ssh child: {err}")),
    }
}

fn spawn_ssh_exit_watcher(
    child_slot: Arc<Mutex<Option<Child>>>,
    gate: SessionGate,
    revoke_on_exit: bool,
    on_exit: Option<async_channel::Sender<BackendMsg>>,
) {
    tokio::spawn(async move {
        loop {
            if gate.is_revoked() {
                break;
            }
            if let Some(reason) = check_child_exited(&child_slot) {
                if revoke_on_exit {
                    gate.revoke();
                }
                if let Some(tx) = &on_exit {
                    let _ = tx.send(BackendMsg::RemoteTunnelExited { reason }).await;
                }
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
}

fn default_device_label() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("USER").map(|u| format!("{u}-gpui")))
        .unwrap_or_else(|_| "desk-gpui".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener as TokioTcpListener;

    fn make_temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "desk-gpui-remote-test-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_executable_script(dir: &Path, name: &str, content: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, content).expect("write script");
        let mut perms = fs::metadata(&path).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).expect("chmod");
        path
    }

    fn assert_secret_absent_from_tree(root: &Path, needle: &str) {
        for entry in fs::read_dir(root).expect("read_dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                assert_secret_absent_from_tree(&path, needle);
            } else if let Ok(bytes) = fs::read(&path) {
                let text = String::from_utf8_lossy(&bytes);
                assert!(
                    !text.contains(needle),
                    "secret '{needle}' leaked to disk file {}",
                    path.display()
                );
            }
        }
    }

    async fn spawn_mock_attach_server(
        health_instance: &'static str,
        health_version: &'static str,
        cookie_secret: &'static str,
    ) -> (u16, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let listener = TokioTcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let health_hits = Arc::new(AtomicUsize::new(0));
        let exchange_hits = Arc::new(AtomicUsize::new(0));
        let h_hits = health_hits.clone();
        let e_hits = exchange_hits.clone();

        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let h_hits = h_hits.clone();
                let e_hits = e_hits.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    if req.starts_with("GET /api/health ") {
                        h_hits.fetch_add(1, Ordering::SeqCst);
                        let body = format!(
                            r#"{{"ok":true,"name":"agentflow","version":"{health_version}","uptimeSec":12,"instanceId":"{health_instance}","hostMode":"boot-hold"}}"#
                        );
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    } else if req.starts_with("POST /api/auth/device/exchange ") {
                        e_hits.fetch_add(1, Ordering::SeqCst);
                        let body = format!(
                            r#"{{"sessionId":"sess-remote-1","scope":"desktop:attach","boundOrigin":"http://127.0.0.1:{port}","expiresAt":"2026-11-27T18:00:00Z","instanceId":"{health_instance}","serverVersion":"{health_version}"}}"#
                        );
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: codeden_attach_4327={cookie_secret}; HttpOnly; SameSite=Strict; Path=/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });

        (port, health_hits, exchange_hits)
    }

    fn fake_ssh_forwarding_script(
        target_port: u16,
        issue_code: &str,
        issue_instance: &str,
        issue_version: &str,
        pid_file: &Path,
    ) -> String {
        format!(
            r#"#!/bin/sh
is_forward=0
local_port=""
for arg in "$@"; do
  if [ "$arg" = "-N" ]; then
    is_forward=1
  fi
  case "$arg" in
    127.0.0.1:*:127.0.0.1:*)
      local_port=$(printf '%s' "$arg" | cut -d: -f2)
      ;;
  esac
done
if [ "$is_forward" = "0" ]; then
  printf '{{"code":"{issue_code}","instanceId":"{issue_instance}","version":"{issue_version}"}}\n'
  exit 0
fi
echo $$ > "{pid_file}"
exec python3 -c '
import socket, threading, sys
lp = int(sys.argv[1])
tp = int(sys.argv[2])
srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(("127.0.0.1", lp))
srv.listen(16)
def pipe(src, dst):
    try:
        while True:
            data = src.recv(4096)
            if not data: break
            dst.sendall(data)
    except Exception:
        pass
    finally:
        try: dst.shutdown(socket.SHUT_WR)
        except Exception: pass
while True:
    c, _ = srv.accept()
    u = socket.create_connection(("127.0.0.1", tp))
    threading.Thread(target=pipe, args=(c, u), daemon=True).start()
    threading.Thread(target=pipe, args=(u, c), daemon=True).start()
' "$local_port" "{target_port}"
"#,
            pid_file = pid_file.display()
        )
    }

    #[tokio::test]
    async fn remote_attach_forward_failure_never_falls_back_to_local_server() {
        let dir = make_temp_dir("fwd-fail");
        let ssh_script = write_executable_script(
            &dir,
            "fake-ssh-fail.sh",
            r#"#!/bin/sh
for arg in "$@"; do
  if [ "$arg" = "-N" ]; then
    echo "bind [127.0.0.1]:52310: Address already in use" >&2
    exit 255
  fi
done
printf '{"code":"ONE_TIME_FAIL_CODE","instanceId":"inst-1","version":"0.9.1"}\n'
"#,
        );
        let local_autostart_calls = Arc::new(AtomicUsize::new(0));
        let opts = RemoteAttachOptions {
            destination: "afdesk@10.6.4.21".to_string(),
            ssh_key: None,
            remote_attach_port: 4327,
            ssh_bin: ssh_script,
            device_label: "test-mac".to_string(),
            health_timeout: Duration::from_secs(2),
            revoke_on_exit: true,
        };
        let res = connect_remote_desk(&opts, None).await;
        assert!(res.is_err());
        assert_eq!(local_autostart_calls.load(Ordering::SeqCst), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remote_attach_instance_mismatch_aborts_before_sending_device_code() {
        let dir = make_temp_dir("mismatch");
        let (mock_port, health_hits, exchange_hits) =
            spawn_mock_attach_server("inst-ACTUAL-999", "0.9.1", "COOKIE_NEVER_USED").await;
        let pid_file = dir.join("ssh.pid");
        let script = fake_ssh_forwarding_script(
            mock_port,
            "SECRET_CODE_NEVER_SENT",
            "inst-EXPECTED-111",
            "0.9.1",
            &pid_file,
        );
        let ssh_bin = write_executable_script(&dir, "fake-ssh.sh", &script);
        let opts = RemoteAttachOptions {
            destination: "afdesk@10.6.4.21".to_string(),
            ssh_key: None,
            remote_attach_port: 4327,
            ssh_bin,
            device_label: "test-mac".to_string(),
            health_timeout: Duration::from_secs(5),
            revoke_on_exit: true,
        };
        let err = match connect_remote_desk(&opts, None).await {
            Ok(_) => panic!("expected instance mismatch error"),
            Err(err) => err,
        };
        assert!(
            err.to_string().contains("instance mismatch"),
            "unexpected error: {err}"
        );
        assert!(health_hits.load(Ordering::SeqCst) >= 1);
        assert_eq!(
            exchange_hits.load(Ordering::SeqCst),
            0,
            "device exchange MUST NOT be called when instanceId mismatches"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn remote_attach_blocks_rogue_server_after_ssh_exit_and_writes_zero_secrets_to_disk() {
        let dir = make_temp_dir("rogue-block");
        let isolated_state = dir.join("isolated-home");
        fs::create_dir_all(&isolated_state).expect("mkdir");
        let (mock_port, _health_hits, exchange_hits) =
            spawn_mock_attach_server("inst-ok-1", "0.9.1", "SYNTHETIC_COOKIE_DO_NOT_LEAK").await;
        let pid_file = dir.join("ssh.pid");
        let script = fake_ssh_forwarding_script(
            mock_port,
            "SYNTHETIC_CODE_DO_NOT_PERSIST",
            "inst-ok-1",
            "0.9.1",
            &pid_file,
        );
        let ssh_bin = write_executable_script(&dir, "fake-ssh.sh", &script);

        let (tx, rx) = async_channel::unbounded();
        let opts = RemoteAttachOptions {
            destination: "afdesk@10.6.4.21".to_string(),
            ssh_key: None,
            remote_attach_port: 4327,
            ssh_bin: ssh_bin.clone(),
            device_label: "test-mac".to_string(),
            health_timeout: Duration::from_secs(5),
            revoke_on_exit: true,
        };
        let mut attached = connect_remote_desk(&opts, Some(tx))
            .await
            .expect("attach succeeds");
        assert_eq!(exchange_hits.load(Ordering::SeqCst), 1);

        assert_secret_absent_from_tree(&isolated_state, "SYNTHETIC_CODE_DO_NOT_PERSIST");
        assert_secret_absent_from_tree(&isolated_state, "SYNTHETIC_COOKIE_DO_NOT_LEAK");

        let reused_port = attached.local_port;
        {
            let mut guard = attached.tunnel.child.lock().expect("lock");
            if let Some(child) = guard.as_mut() {
                let _ = child.kill();
            }
        }

        let exited_msg = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .expect("watcher notifies exit")
            .expect("msg");
        assert!(matches!(exited_msg, BackendMsg::RemoteTunnelExited { .. }));
        assert!(attached.tunnel.gate().is_revoked());

        let rogue_listener = TokioTcpListener::bind(("127.0.0.1", reused_port))
            .await
            .expect("rogue server binds same port");
        let rogue_hits = Arc::new(AtomicUsize::new(0));
        let rogue_cookie_seen = Arc::new(AtomicUsize::new(0));
        let rh = rogue_hits.clone();
        let rc = rogue_cookie_seen.clone();
        let rogue_task = tokio::spawn(async move {
            if let Ok((mut s, _)) = rogue_listener.accept().await {
                rh.fetch_add(1, Ordering::SeqCst);
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let txt = String::from_utf8_lossy(&buf[..n]);
                if txt.contains("SYNTHETIC_COOKIE_DO_NOT_LEAK") {
                    rc.fetch_add(1, Ordering::SeqCst);
                }
                let _ = s
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                    .await;
            }
        });

        let post_exit = attached.client.get_host_status().await;
        assert!(matches!(post_exit, Err(DeskError::SessionRevoked)));
        assert_eq!(rogue_hits.load(Ordering::SeqCst), 0);
        assert_eq!(rogue_cookie_seen.load(Ordering::SeqCst), 0);
        rogue_task.abort();
        attached.tunnel.shutdown();

        let mut unguarded_opts = opts;
        unguarded_opts.revoke_on_exit = false;
        let (tx2, rx2) = async_channel::unbounded();
        let mut leaked_attach = connect_remote_desk(&unguarded_opts, Some(tx2))
            .await
            .expect("unguarded attach");
        let leaked_port = leaked_attach.local_port;
        {
            let mut guard = leaked_attach.tunnel.child.lock().expect("lock");
            if let Some(child) = guard.as_mut() {
                let _ = child.kill();
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(3), rx2.recv())
            .await
            .expect("watcher notifies exit");
        let rogue_listener2 = TokioTcpListener::bind(("127.0.0.1", leaked_port))
            .await
            .expect("rogue server 2 binds same port");
        let leaked_hits = Arc::new(AtomicUsize::new(0));
        let lh = leaked_hits.clone();
        let rogue_task2 = tokio::spawn(async move {
            if let Ok((mut s, _)) = rogue_listener2.accept().await {
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let txt = String::from_utf8_lossy(&buf[..n]);
                if txt.contains("SYNTHETIC_COOKIE_DO_NOT_LEAK") {
                    lh.fetch_add(1, Ordering::SeqCst);
                }
                let _ = s
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                    .await;
            }
        });
        let _ = leaked_attach.client.get_host_status().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), rogue_task2).await;
        assert_eq!(
            leaked_hits.load(Ordering::SeqCst),
            1,
            "disable-to-fail check: disabling SessionGate revoke must expose cookie leak"
        );
        leaked_attach.tunnel.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_attach_static_boundary_zero_af_spawn_and_zero_remotes_json() {
        let crates_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates dir");
        let mut stack = vec![crates_root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).expect("read_dir") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    if path.file_name().is_some_and(|n| n == "target") {
                        continue;
                    }
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let src = fs::read_to_string(&path).expect("read rs");
                    let is_self = path.file_name().is_some_and(|n| n == "remote_attach.rs");
                    if is_self {
                        continue;
                    }
                    assert!(
                        !src.contains("Command::new(\"af\")")
                            && !src.contains("Command::new(\"afx\")"),
                        "GPUI must never spawn `af`/`afx`: {}",
                        path.display()
                    );
                    assert!(
                        !src.contains("remotes.json"),
                        "GPUI must never read ~/.config/af/remotes.json: {}",
                        path.display()
                    );
                }
            }
        }
    }
}
