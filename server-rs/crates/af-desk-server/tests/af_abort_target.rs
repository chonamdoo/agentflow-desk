#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{ServerState, ShutdownSignals, serve_with_signals};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const RUN_ID: &str = "019a1b2c-3d4e-7f80-9123-456789abcdef";
const REQUEST_ID: &str = "5b3c1d2e-8f9a-4b0c-9d1e-2f3a4b5c6d7e";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct Harness {
    root: PathBuf,
    repo: String,
    args_log: PathBuf,
    port: u16,
    state: Arc<ServerState>,
    task: JoinHandle<()>,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-desk-abort-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let data_dir = root.join("home");
        let state_root = root.join("state-root");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("home");
        fs::create_dir_all(&state_root).expect("state-root");
        fs::create_dir_all(repo_dir.join(".git")).expect("repo .git");

        let args_log = root.join("af-argv.log");
        let fake_af = root.join("af-stub");
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = \"state-root\" ]; then\n\
               echo '{{\"resolved\":\"{}\"}}'\n\
               exit 0\n\
             fi\n\
             case \"$1\" in --version|capabilities) exit 0 ;; esac\n\
             printf '[%s]' \"$@\" >> \"{}\"\n\
             printf '{{human=%s}}\\n' \"${{AF_HUMAN_SURFACE:-}}\" >> \"{}\"\n\
             echo '{{\"ok\":true}}'\n",
            state_root.display(),
            args_log.display(),
            args_log.display(),
        );
        fs::write(&fake_af, script).expect("write af-stub");
        fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod af-stub");
        fs::write(
            data_dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": fake_af.display().to_string() } }).to_string(),
        )
        .expect("write tools.lock.json");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port,
            token: TEST_TOKEN.to_string(),
            version: "0.7.10-abort".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: format!("inst-abort-{label}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: root.join("lock"),
            data_dir: Some(data_dir),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let state = Arc::new(
            ServerState::from_config(cfg, port, None)
                .await
                .expect("from_config"),
        );
        let signals = ShutdownSignals::register().expect("signals");
        let srv_state = Arc::clone(&state);
        let task = tokio::spawn(async move {
            let _ = serve_with_signals(listener, srv_state, signals).await;
        });
        Self {
            root,
            repo: repo_dir.display().to_string(),
            args_log,
            port,
            state,
            task,
        }
    }

    async fn post(&self, op: &str, body: Value) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let req = Request::builder()
            .method("POST")
            .uri(format!("/api/af/{op}"))
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {TEST_TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(bytes::Bytes::from(
                serde_json::to_vec(&body).expect("encode"),
            )))
            .expect("req");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    fn recorded(&self) -> Vec<String> {
        fs::read_to_string(&self.args_log)
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect()
    }

    fn finish(self) {
        self.task.abort();
        self.state.release_lock();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn t11_abort_run_sends_abort_with_run() {
    let h = Harness::start("t11").await;
    let (st, body) = h
        .post("abort-run", json!({ "project": h.repo, "run": RUN_ID }))
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["code"], 0);
    assert_eq!(
        h.recorded(),
        vec![format!("[abort][--run][{RUN_ID}]{{human=1}}")]
    );
    h.finish();
}

#[tokio::test]
async fn t12_abort_sends_request_target_and_card_origin() {
    let h = Harness::start("t12").await;
    let (st, body) = h
        .post(
            "abort",
            json!({ "project": h.repo, "request_id": REQUEST_ID }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["code"], 0);
    let (st, body) = h
        .post("abort", json!({ "project": h.repo, "card": "c-77" }))
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(
        h.recorded(),
        vec![
            format!("[abort][--request][{REQUEST_ID}]{{human=1}}"),
            "[abort][--origin][card:c-77]{human=1}".to_string(),
        ]
    );
    h.finish();
}

#[tokio::test]
async fn t13_untargeted_abort_is_rejected_without_calling_af() {
    let h = Harness::start("t13").await;
    let other_request = "6b3c1d2e-8f9a-4b0c-9d1e-2f3a4b5c6d7e";
    for (op, body, code) in [
        (
            "abort",
            json!({ "project": h.repo }),
            "abort_target_required",
        ),
        (
            "abort",
            json!({ "project": h.repo, "request_id": "  " }),
            "abort_target_required",
        ),
        (
            "abort",
            json!({ "project": h.repo, "run": RUN_ID }),
            "abort_target_required",
        ),
        (
            "abort-run",
            json!({ "project": h.repo }),
            "abort_target_required",
        ),
        (
            "abort",
            json!({ "project": h.repo, "request_id": REQUEST_ID, "card": "c-77" }),
            "abort_target_ambiguous",
        ),
        (
            "abort",
            json!({ "project": h.repo, "request_id": REQUEST_ID, "requestId": other_request }),
            "abort_target_ambiguous",
        ),
        (
            "abort",
            json!({ "project": h.repo, "card": "c-77", "run": RUN_ID }),
            "abort_target_ambiguous",
        ),
        (
            "abort",
            json!({ "project": h.repo, "request_id": "not-a-uuid" }),
            "invalid_request",
        ),
        (
            "abort",
            json!({ "project": h.repo, "card": "c-77\u{0}x" }),
            "invalid_request",
        ),
        (
            "abort",
            json!({ "project": h.repo, "card": "card:c-77" }),
            "invalid_request",
        ),
        (
            "abort-run",
            json!({ "project": h.repo, "run": "-x" }),
            "invalid_request",
        ),
        (
            "abort-run",
            json!({ "project": h.repo, "run": format!("{RUN_ID}\u{0}") }),
            "invalid_request",
        ),
        ("abort-run", json!({ "run": RUN_ID }), "invalid_request"),
        (
            "claim",
            json!({ "project": " ", "card": "c-77" }),
            "invalid_request",
        ),
        (
            "close",
            json!({ "project": h.repo, "run": "--end-workers" }),
            "invalid_request",
        ),
    ] {
        let (st, resp) = h.post(op, body.clone()).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{op} {body} -> {resp}");
        assert_eq!(resp["error"]["code"], code, "{op} {body} -> {resp}");
    }
    assert!(
        !h.args_log.exists(),
        "af must not be called: {:?}",
        h.recorded()
    );
    h.finish();
}

#[tokio::test]
async fn t14_claim_close_follow_m1_and_gc_is_unavailable() {
    let h = Harness::start("t14").await;
    let (st, resp) = h
        .post("gc", json!({ "project": h.repo, "run": RUN_ID }))
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["code"], "capability_unavailable");
    assert_eq!(resp["error"]["capability"], "af.gc_run");
    assert_eq!(resp["error"]["reason"], "missing_dependency");
    assert!(
        !h.args_log.exists(),
        "gc must not call af: {:?}",
        h.recorded()
    );
    for (op, body) in [
        ("claim", json!({ "project": h.repo, "card": "c-77" })),
        ("close", json!({ "project": h.repo, "run": RUN_ID })),
    ] {
        let (st, resp) = h.post(op, body).await;
        assert_eq!(st, StatusCode::OK, "{op} -> {resp}");
        assert_eq!(resp["code"], 0, "{op} -> {resp}");
    }
    assert_eq!(
        h.recorded(),
        vec![
            "[host][claim][--origin][card:c-77]{human=1}".to_string(),
            format!("[reconcile][--run][{RUN_ID}][--end-workers]{{human=1}}"),
        ]
    );
    h.finish();
}
