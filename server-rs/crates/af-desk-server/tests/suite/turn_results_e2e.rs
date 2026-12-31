#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::turn_results::TurnResultArtifactInput;
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::write_sessions::RegisterArtifactParams;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::drivers::TestProviderExecEnv;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::setup_status::SetupProbeEnv;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "turn-results-e2e-token-0123456789abcdef";
const ALPHA_STD_TOKEN: &str = "cds_tr_phone_alpha_std_token_0123456789";
const ALPHA_RO_TOKEN: &str = "cds_tr_phone_alpha_ro_token_0123456789";

static SEQ: AtomicU64 = AtomicU64::new(1);

struct Harness {
    root: PathBuf,
    data_dir: PathBuf,
    bin_dir: PathBuf,
    outside_dir: PathBuf,
    marker_dir: PathBuf,
    mode_file: PathBuf,
    repo_alpha: PathBuf,
    repo_bravo: PathBuf,
    server: Option<RunningServer>,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-turn-results-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        let outside_dir = root.join("outside");
        let marker_dir = root.join("markers");
        let repo_alpha = root.join("repo-alpha");
        let repo_bravo = root.join("repo-bravo");
        for dir in [
            &bin_dir,
            &home_dir,
            &lock_home,
            &data_dir,
            &outside_dir,
            &marker_dir,
            &repo_alpha,
            &repo_bravo,
        ] {
            fs::create_dir_all(dir).expect("create dir");
        }
        fs::write(outside_dir.join("secret.md"), "outside secret\n").expect("outside file");
        let mode_file = root.join("mode.txt");
        fs::write(&mode_file, "docs").expect("write mode");

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve port");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        write_mobile_devices(&data_dir, port);

        let config = Config {
            port,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.0.0-turn-results".to_string(),
            instance_id: "turn-results".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, home_dir.clone(), bin_dir.clone(), true)
                .await
                .expect("spawn server");

        let mut child_env = BTreeMap::new();
        child_env.insert("PATH".to_string(), bin_dir.display().to_string());
        child_env.insert("HOME".to_string(), home_dir.display().to_string());
        child_env.insert(
            "AFDESK_DATA_DIR".to_string(),
            data_dir.display().to_string(),
        );
        server.set_test_setup_probe_env(
            Some(SetupProbeEnv::for_isolated_path(
                bin_dir.clone(),
                home_dir.clone(),
                Duration::from_millis(800),
            )),
            Some(Duration::from_secs(60)),
        );
        server.set_test_provider_exec_env(Some(TestProviderExecEnv {
            bin_dir: bin_dir.clone(),
            home_dir,
            child_env,
            stripped_env_prefixes: vec![
                "ANTHROPIC_".to_string(),
                "OPENAI_".to_string(),
                "GEMINI_".to_string(),
                "GOOGLE_".to_string(),
                "CLAUDE_".to_string(),
                "CODEX_".to_string(),
                "AGY_".to_string(),
            ],
        }));

        let harness = Self {
            root,
            data_dir,
            bin_dir,
            outside_dir,
            marker_dir,
            mode_file,
            repo_alpha,
            repo_bravo,
            server: Some(server),
        };
        harness.install_provider(SupportedProvider::Codex);
        harness.install_provider(SupportedProvider::Claude);
        harness
    }

    fn install_provider(&self, provider: SupportedProvider) {
        let bin_path = self.bin_dir.join(provider.descriptor().binary_name);
        write_fake_provider_script(
            &bin_path,
            &self.mode_file,
            &self.marker_dir,
            &self.outside_dir,
        );
    }

    fn set_mode(&self, mode: &str) {
        fs::write(&self.mode_file, mode).expect("set mode");
    }

    fn port(&self) -> u16 {
        self.server.as_ref().expect("server active").port()
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(&self.data_dir.join("agentflow.db"), None).expect("open db")
    }

    async fn call_as(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        http_json(self.port(), token, method, path, body).await
    }

    async fn call_bytes_as(
        &self,
        token: &str,
        method: Method,
        path: &str,
    ) -> (StatusCode, Vec<u8>) {
        http_bytes(self.port(), token, method, path).await
    }

    async fn create_project(&self, id: &str, name: &str, path: &Path) -> String {
        init_git_repo(path);
        let (status, body) = self
            .call_as(
                TEST_TOKEN,
                Method::POST,
                "/api/projects",
                Some(json!({ "id": id, "name": name, "path": path })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string()
    }

    async fn create_session(
        &self,
        project_id: &str,
        provider: &str,
        cwd: &Path,
        text: &str,
    ) -> String {
        let (status, body) = self
            .call_as(
                TEST_TOKEN,
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project_id,
                    "role": "agent",
                    "provider": provider,
                    "purpose": "turn results e2e",
                    "cwd": cwd,
                    "input": { "text": text },
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["sessionId"].as_str().expect("session id").to_string()
    }

    async fn wait_settled(&self, session_id: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let (st, snap) = self
                .call_as(TEST_TOKEN, Method::GET, "/api/snapshot", None)
                .await;
            assert_eq!(st, StatusCode::OK, "{snap}");
            if let Some(sess) = snap["sessions"]
                .as_array()
                .and_then(|arr| arr.iter().find(|s| s["id"] == session_id))
                && matches!(
                    sess["status"].as_str().unwrap_or(""),
                    "idle" | "completed" | "failed" | "interrupted"
                )
            {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {session_id}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn wait_turn_artifacts(&self, session_id: &str, expected_min: usize) -> Vec<Value> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let (st, body) = self
                .call_as(
                    TEST_TOKEN,
                    Method::GET,
                    &format!("/api/artifacts?sessionId={session_id}&origin=turn"),
                    None,
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{body}");
            let list = body.as_array().cloned().unwrap_or_default();
            if list.len() >= expected_min {
                return list;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "expected >= {expected_min} artifacts for {session_id}, got {list:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn shutdown(mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown().await;
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_dir_all(self.root.join("data-workspaces"));
    }
}

fn write_mobile_devices(data_dir: &Path, port: u16) {
    let devices = json!({
        "devices": [
            {
                "id": "dev-alpha-std",
                "tokenHash": sha256_lower_hex(ALPHA_STD_TOKEN.as_bytes()),
                "label": "Alpha Standard",
                "scope": "mobile:standard",
                "boundHost": format!("127.0.0.1:{port}"),
                "expiresAt": "2099-01-01T00:00:00Z",
                "projectIds": ["proj-alpha"]
            },
            {
                "id": "dev-alpha-ro",
                "tokenHash": sha256_lower_hex(ALPHA_RO_TOKEN.as_bytes()),
                "label": "Alpha Readonly",
                "scope": "mobile:readonly",
                "boundHost": format!("127.0.0.1:{port}"),
                "expiresAt": "2099-01-01T00:00:00Z",
                "projectIds": ["proj-alpha"]
            }
        ]
    });
    fs::write(data_dir.join("remote-access.json"), devices.to_string())
        .expect("write remote-access.json");
}

fn write_fake_provider_script(
    bin_path: &Path,
    mode_file: &Path,
    marker_dir: &Path,
    outside_dir: &Path,
) {
    let script = format!(
        r##"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
mode=$(/bin/cat "{}" 2>/dev/null || printf 'docs')
markers="{}"
outside="{}"
/bin/mkdir -p "$markers"
emit_ok() {{
  if [ "${{1:-}}" = "exec" ] || [ "${{2:-}}" = "exec" ]; then
    printf '%s\n' '{{"type":"thread.started","thread_id":"codex-th-tr"}}'
    printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"turn results ok"}}}}'
  else
    printf '%s\n' '{{"type":"result","result":"turn results ok","session_id":"claude-s-tr"}}'
  fi
}}
case "$mode" in
  docs)
    printf '# Report\nhello\n' > report.md
    printf 'a,b\n1,2\n' > table.csv
    printf '\211PNG\r\n\032\n\000\000\000\rIHDR\000\000\000\001' > chart.png
    printf 'ignored\n' > ignored.md
    printf 'SECRET=1\n' > .env
    /bin/ln -sf "$outside/secret.md" escape.md
    printf 'fn ignored_code() {{}}\n' > code.rs
    emit_ok "$@"
    ;;
  bravo)
    printf 'bravo content\n' > bravo.md
    emit_ok "$@"
    ;;
  html)
    printf '<!doctype html><html><body><h2>결과 요약</h2><p>안전 본문</p><script>alert(1)</script><iframe src="https://evil.example"></iframe><img src="https://evil.example/a.png"></body></html>' > summary.html
    printf '# Note\nplain\n' > note.md
    emit_ok "$@"
    ;;
  html_bravo)
    printf '<h2>브라보</h2><p>비공개</p>' > bravo.html
    emit_ok "$@"
    ;;
  structured)
    printf '%s\n' '{{"schema":"nara.report.v1","title":"2026 봄 동네 서점 포스터전 신청 집계","asOf":"2026-05-11 14:10 KST","kpis":[{{"label":"총 신청","value":184,"unit":"건","delta":"+42건"}},{{"label":"예약 부수","value":218,"unit":"부","baseline":"목표 300부"}}],"channels":[{{"name":"동네 서점 QR","applications":78,"copies":94,"sharePct":42.4}},{{"name":"뉴스레터 링크","applications":52,"copies":61,"sharePct":28.3}}],"posterMix":[{{"name":"A2 리소그래프","copies":112,"sharePct":51.4}},{{"name":"A3 타이포그래피","copies":68,"sharePct":31.2}}]}}' > poster-channel-chart.json
    printf '%s\n' '{{"nbformat":4,"nbformat_minor":5,"metadata":{{"language_info":{{"name":"python"}}}},"cells":[{{"cell_type":"markdown","source":["# 포스터 신청 집계 검증\n","<script>window.__xss_nb_md=1</script>\n"]}},{{"cell_type":"code","execution_count":1,"source":["print(218)\n"],"outputs":[{{"output_type":"stream","name":"stdout","text":["OK: 218\n"]}},{{"output_type":"display_data","data":{{"text/html":["<script>window.__xss_nb_out=1</script>"],"text/plain":["요약"]}},"metadata":{{}}}}]}}]}}' > poster-analysis.ipynb
    printf '%s\n' '{{"theme":"dark","port":8080}}' > settings.json
    printf '%s\n' '{{"schema":"nara.report.v1","title":""}}' > invalid-chart.json
    printf '%s\n' '{{"nbformat":3,"cells":[]}}' > invalid.ipynb
    printf '# Existing\nok\n' > keep-note.md
    emit_ok "$@"
    ;;
  stop)
    printf 'stopped output\n' > stopped-note.md
    printf 'ready\n' > "$markers/stop-ready"
    /bin/sleep 30
    ;;
  *)
    emit_ok "$@"
    ;;
esac
"##,
        mode_file.display(),
        marker_dir.display(),
        outside_dir.display()
    );
    fs::write(bin_path, script).expect("write fake cli");
    fs::set_permissions(bin_path, fs::Permissions::from_mode(0o755)).expect("chmod cli");
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = af_desk_server::git_env::git_std_command()
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Tester")
        .env("GIT_AUTHOR_EMAIL", "tester@localhost")
        .env("GIT_COMMITTER_NAME", "Tester")
        .env("GIT_COMMITTER_EMAIL", "tester@localhost")
        .args(args)
        .output()
        .expect("git command");
    assert!(out.status.success(), "git {args:?} failed");
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir.join("src")).expect("create src");
    fs::write(dir.join("src/lib.rs"), "pub fn v() -> i32 { 1 }\n").expect("write lib.rs");
    fs::write(dir.join(".gitignore"), "ignored.md\n").expect("write gitignore");
    run_git(dir, &["init", "-b", "main"]);
    run_git(dir, &["add", "-A"]);
    run_git(dir, &["commit", "-m", "initial"]);
}

async fn http_bytes_with_headers(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
) -> (StatusCode, http::HeaderMap, Vec<u8>) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .body(Full::new(bytes::Bytes::new()))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.expect("bytes").to_bytes();
    (status, headers, bytes.to_vec())
}

async fn http_bytes(port: u16, token: &str, method: Method, path: &str) -> (StatusCode, Vec<u8>) {
    let (status, _, bytes) = http_bytes_with_headers(port, token, method, path).await;
    (status, bytes)
}

async fn http_json(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("bytes").to_bytes();
    let val = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (status, val)
}

async fn connect_ws(
    port: u16,
    token: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
    let mut req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "Authorization",
        format!("Bearer {token}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("ws connect");
    let hello = ws.next().await.expect("hello frame").expect("hello ok");
    let parsed: Value = serde_json::from_str(hello.to_text().expect("hello txt")).expect("json");
    assert_eq!(parsed["type"], "hello");
    ws
}

async fn collect_artifact_events(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    window: Duration,
) -> Vec<Value> {
    let mut artifacts = Vec::new();
    let deadline = tokio::time::Instant::now() + window;
    loop {
        let remain = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remain.is_zero() {
            break;
        }
        let next = tokio::time::timeout(remain, ws.next()).await;
        let Ok(Some(Ok(Message::Text(text)))) = next else {
            break;
        };
        let Ok(frame) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if frame["type"] != "events" {
            continue;
        }
        if let Some(events) = frame["events"].as_array() {
            for ev in events {
                if ev["type"] == "artifact.created" {
                    artifacts.push(ev["payload"]["artifact"].clone());
                }
            }
        }
    }
    artifacts
}

async fn wait_for_file(path: &Path) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !path.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for marker {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn turn_results_end_to_end() {
    let harness = Harness::start("core").await;
    let alpha_id = harness
        .create_project("proj-alpha", "Alpha", &harness.repo_alpha)
        .await;
    let bravo_id = harness
        .create_project("proj-bravo", "Bravo", &harness.repo_bravo)
        .await;

    let mut ws_owner = connect_ws(harness.port(), TEST_TOKEN).await;
    let mut ws_std = connect_ws(harness.port(), ALPHA_STD_TOKEN).await;
    let mut ws_ro = connect_ws(harness.port(), ALPHA_RO_TOKEN).await;

    harness.set_mode("docs");
    let alpha_sid = harness
        .create_session(&alpha_id, "codex", &harness.repo_alpha, "make alpha files")
        .await;
    harness.wait_settled(&alpha_sid).await;
    let alpha_list = harness.wait_turn_artifacts(&alpha_sid, 3).await;
    assert_eq!(alpha_list.len(), 3, "{alpha_list:?}");

    let mut names: Vec<&str> = alpha_list
        .iter()
        .map(|a| a["name"].as_str().expect("name"))
        .collect();
    names.sort_unstable();
    assert_eq!(names, vec!["chart.png", "report.md", "table.csv"]);

    let (st_snap, sess_snap) = harness
        .call_as(
            TEST_TOKEN,
            Method::GET,
            &format!("/api/sessions/{alpha_sid}/snapshot"),
            None,
        )
        .await;
    assert_eq!(st_snap, StatusCode::OK, "{sess_snap}");
    let items = sess_snap["items"].as_array().expect("session items");

    for art in &alpha_list {
        assert_eq!(art["sessionId"], alpha_sid);
        assert_eq!(art["projectId"], alpha_id);
        let thread_id = art["threadId"].as_str().expect("threadId");
        assert!(!thread_id.is_empty());
        let expected_item_id = items
            .iter()
            .rev()
            .find(|entry| {
                entry["item"]["kind"] == "assistant_message" && entry["threadId"] == thread_id
            })
            .and_then(|entry| entry["item"]["id"].as_str())
            .unwrap_or_else(|| panic!("assistant_message item for thread {thread_id}: {items:?}"));
        assert_eq!(art["itemId"], expected_item_id, "{art:?}");
        let expected_kind = if art["name"] == "chart.png" {
            "image"
        } else {
            "file"
        };
        assert_eq!(art["kind"], expected_kind);
        assert!(
            art["path"]
                .as_str()
                .is_some_and(|p| p.starts_with(&format!("artifacts/{alpha_sid}/results/")))
        );
    }

    let (st_again, headers_again, raw_again) = http_bytes_with_headers(
        harness.port(),
        TEST_TOKEN,
        Method::GET,
        &format!("/api/artifacts?sessionId={alpha_sid}&origin=turn"),
    )
    .await;
    assert_eq!(st_again, StatusCode::OK);
    assert_eq!(
        headers_again
            .get(http::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let alpha_again: Value = serde_json::from_slice(&raw_again).expect("list json");
    assert_eq!(alpha_again, Value::Array(alpha_list.clone()));

    for bad_query in ["origin=bogus", "origin=", "origin=%20"] {
        let (st_bad_origin, bad_origin_body) = harness
            .call_as(
                TEST_TOKEN,
                Method::GET,
                &format!("/api/artifacts?sessionId={alpha_sid}&{bad_query}"),
                None,
            )
            .await;
        assert_eq!(
            st_bad_origin,
            StatusCode::BAD_REQUEST,
            "{bad_query}: {bad_origin_body}"
        );
        assert_eq!(bad_origin_body["error"]["code"], "invalid_request");
    }

    let db = harness.db();
    let alpha_turn_id = db
        .list_items(&alpha_sid)
        .expect("alpha items")
        .into_iter()
        .next()
        .expect("first item")
        .turn_id;
    let sample = &alpha_list[0];
    let sample_entry = TurnResultArtifactInput {
        kind: sample["kind"].as_str().expect("kind"),
        name: sample["name"].as_str().expect("name"),
        media_type: sample["mediaType"].as_str().expect("mediaType"),
        rel_path: sample["path"].as_str().expect("path"),
        size_bytes: sample["sizeBytes"].as_i64().expect("sizeBytes"),
        sha256: sample["sha256"].as_str(),
    };
    let retry_reg = db
        .register_turn_results(&alpha_sid, &alpha_turn_id, &[sample_entry])
        .expect("retry register");
    assert!(retry_reg.inserted.is_empty(), "{retry_reg:?}");
    assert_eq!(
        db.list_turn_artifacts(Some(&alpha_sid), None)
            .expect("list after retry")
            .len(),
        3
    );

    harness.set_mode("bravo");
    let bravo_sid = harness
        .create_session(&bravo_id, "claude", &harness.repo_bravo, "make bravo file")
        .await;
    harness.wait_settled(&bravo_sid).await;
    let bravo_list = harness.wait_turn_artifacts(&bravo_sid, 1).await;
    assert_eq!(bravo_list.len(), 1, "{bravo_list:?}");
    let bravo_art_id = bravo_list[0]["id"].as_str().expect("bravo art id");
    let alpha_art_id = alpha_list[0]["id"].as_str().expect("alpha art id");

    for phone_tok in [ALPHA_STD_TOKEN, ALPHA_RO_TOKEN] {
        let (st_ok, seen_alpha) = harness
            .call_as(
                phone_tok,
                Method::GET,
                &format!("/api/artifacts?sessionId={alpha_sid}&origin=turn"),
                None,
            )
            .await;
        assert_eq!(st_ok, StatusCode::OK, "{seen_alpha}");
        assert_eq!(seen_alpha.as_array().map(Vec::len), Some(3));

        let (st_bytes, bytes) = harness
            .call_bytes_as(
                phone_tok,
                Method::GET,
                &format!("/api/artifacts/{alpha_art_id}"),
            )
            .await;
        assert_eq!(st_bytes, StatusCode::OK);
        assert!(!bytes.is_empty());

        let (st_bravo_list, seen_bravo) = harness
            .call_as(
                phone_tok,
                Method::GET,
                &format!("/api/artifacts?sessionId={bravo_sid}&origin=turn"),
                None,
            )
            .await;
        assert_eq!(st_bravo_list, StatusCode::OK, "{seen_bravo}");
        assert_eq!(seen_bravo, json!([]));

        let (st_get, body_get) = harness
            .call_as(
                phone_tok,
                Method::GET,
                &format!("/api/artifacts/{bravo_art_id}"),
                None,
            )
            .await;
        assert_eq!(st_get, StatusCode::NOT_FOUND, "{body_get}");
        assert_eq!(body_get["error"]["code"], "artifact_not_found");

        let (st_meta, body_meta) = harness
            .call_as(
                phone_tok,
                Method::GET,
                &format!("/api/artifacts/{bravo_art_id}/meta"),
                None,
            )
            .await;
        assert_eq!(st_meta, StatusCode::NOT_FOUND, "{body_meta}");
        assert_eq!(body_meta["error"]["code"], "artifact_not_found");
    }

    let (owner_events, std_events, ro_events) = tokio::join!(
        collect_artifact_events(&mut ws_owner, Duration::from_millis(900)),
        collect_artifact_events(&mut ws_std, Duration::from_millis(900)),
        collect_artifact_events(&mut ws_ro, Duration::from_millis(900)),
    );
    assert!(
        owner_events.iter().any(|a| a["sessionId"] == alpha_sid)
            && owner_events.iter().any(|a| a["sessionId"] == bravo_sid),
        "owner events missing alpha or bravo: {owner_events:?}"
    );
    for (label, events) in [("std", &std_events), ("ro", &ro_events)] {
        assert_eq!(
            events.len(),
            3,
            "{label} phone should receive only alpha's 3 artifact.created events: {events:?}"
        );
        assert!(
            events
                .iter()
                .all(|a| a["projectId"] == alpha_id && a["sessionId"] == alpha_sid),
            "{label} phone received disallowed artifact.created: {events:?}"
        );
    }

    let stop_ready = harness.marker_dir.join("stop-ready");
    harness.set_mode("stop");
    let stop_sid = harness
        .create_session(&alpha_id, "claude", &harness.repo_alpha, "stop after write")
        .await;
    wait_for_file(&stop_ready).await;
    let (st_int, int_body) = harness
        .call_as(
            TEST_TOKEN,
            Method::POST,
            &format!("/api/sessions/{stop_sid}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert!(st_int.is_success(), "{int_body}");
    harness.wait_settled(&stop_sid).await;
    let stop_list = harness.wait_turn_artifacts(&stop_sid, 1).await;
    assert_eq!(stop_list.len(), 1, "{stop_list:?}");
    assert_eq!(stop_list[0]["name"], "stopped-note.md");
    assert!(
        stop_list[0]["threadId"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(
        stop_list[0]["itemId"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );

    harness.set_mode("structured");
    let structured_sid = harness
        .create_session(
            &alpha_id,
            "claude",
            &harness.repo_alpha,
            "make chart and notebook",
        )
        .await;
    harness.wait_settled(&structured_sid).await;
    let structured_list = harness.wait_turn_artifacts(&structured_sid, 3).await;
    let mut structured_names: Vec<&str> = structured_list
        .iter()
        .map(|a| a["name"].as_str().expect("name"))
        .collect();
    structured_names.sort_unstable();
    assert_eq!(
        structured_names,
        vec![
            "keep-note.md",
            "poster-analysis.ipynb",
            "poster-channel-chart.json",
        ]
    );
    let chart_art = structured_list
        .iter()
        .find(|a| a["name"] == "poster-channel-chart.json")
        .expect("chart artifact");
    assert_eq!(chart_art["mediaType"], "application/json");
    assert_eq!(chart_art["kind"], "file");
    let nb_art = structured_list
        .iter()
        .find(|a| a["name"] == "poster-analysis.ipynb")
        .expect("notebook artifact");
    assert_eq!(nb_art["mediaType"], "application/x-ipynb+json");
    assert_eq!(nb_art["kind"], "file");

    harness.shutdown().await;
}

fn assert_html_preview_security_headers(headers: &http::HeaderMap) {
    assert_eq!(
        headers
            .get(http::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        headers
            .get(http::header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(af_desk_server::artifact_security::SANDBOXED_ARTIFACT_CSP)
    );
    assert_eq!(
        headers
            .get(http::header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(af_desk_server::artifact_security::NOSNIFF_HEADER_VALUE)
    );
}

#[tokio::test]
async fn turn_result_html_preview_contract_and_guards() {
    let harness = Harness::start("html-preview").await;
    let alpha_id = harness
        .create_project("proj-alpha", "Alpha", &harness.repo_alpha)
        .await;
    let bravo_id = harness
        .create_project("proj-bravo", "Bravo", &harness.repo_bravo)
        .await;

    harness.set_mode("html");
    let alpha_sid = harness
        .create_session(&alpha_id, "codex", &harness.repo_alpha, "make html")
        .await;
    harness.wait_settled(&alpha_sid).await;
    let alpha_list = harness.wait_turn_artifacts(&alpha_sid, 2).await;
    let html_art = alpha_list
        .iter()
        .find(|a| a["name"] == "summary.html")
        .expect("summary.html artifact");
    let md_art = alpha_list
        .iter()
        .find(|a| a["name"] == "note.md")
        .expect("note.md artifact");
    let html_id = html_art["id"].as_str().expect("html id");
    let md_id = md_art["id"].as_str().expect("md id");
    let item_id = html_art["itemId"].as_str().expect("item id");
    let thread_id = html_art["threadId"].as_str().expect("thread id");
    let rel_path = html_art["path"].as_str().expect("rel path");
    assert_eq!(html_art["mediaType"], "text/html");
    assert!(html_id.starts_with("tres-"));

    let preview_uri = format!(
        "/api/artifacts/{html_id}?view=html-preview&sessionId={alpha_sid}&itemId={item_id}"
    );
    let (st_ok, headers_ok, raw_ok) =
        http_bytes_with_headers(harness.port(), TEST_TOKEN, Method::GET, &preview_uri).await;
    assert_eq!(st_ok, StatusCode::OK);
    assert_html_preview_security_headers(&headers_ok);
    let body_ok: Value = serde_json::from_slice(&raw_ok).expect("preview json");
    let mut keys: Vec<&str> = body_ok
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "artifactId",
            "htmlPreview",
            "itemId",
            "rawSource",
            "sessionId",
            "title",
        ]
    );
    assert_eq!(body_ok["artifactId"], html_id);
    assert_eq!(body_ok["sessionId"], alpha_sid);
    assert_eq!(body_ok["itemId"], item_id);
    assert_eq!(body_ok["title"], "summary.html");
    assert!(
        body_ok["rawSource"]
            .as_str()
            .is_some_and(|s| s.contains("<script>alert(1)</script>"))
    );
    assert_eq!(body_ok["htmlPreview"]["schema"], "afdesk.html-preview/1");
    assert_eq!(body_ok["htmlPreview"]["supported"], true);
    assert_eq!(body_ok["htmlPreview"]["strippedCount"], 3);
    assert_eq!(body_ok["htmlPreview"]["nodes"][0]["kind"], "heading");
    assert_eq!(body_ok["htmlPreview"]["nodes"][0]["text"], "결과 요약");
    assert_eq!(body_ok["htmlPreview"]["nodes"][1]["kind"], "paragraph");
    assert_eq!(body_ok["htmlPreview"]["nodes"][1]["text"], "안전 본문");

    let (st_dl, headers_dl, bytes_dl) = http_bytes_with_headers(
        harness.port(),
        TEST_TOKEN,
        Method::GET,
        &format!("/api/artifacts/{html_id}"),
    )
    .await;
    assert_eq!(st_dl, StatusCode::OK);
    assert_eq!(
        headers_dl
            .get(http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/octet-stream")
    );
    assert_eq!(
        headers_dl
            .get(http::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("private, max-age=31536000, immutable")
    );
    assert!(
        headers_dl
            .get(http::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("attachment;"))
    );
    assert_eq!(
        String::from_utf8_lossy(&bytes_dl),
        body_ok["rawSource"].as_str().expect("rawSource")
    );

    harness.set_mode("html_bravo");
    let bravo_sid = harness
        .create_session(&bravo_id, "claude", &harness.repo_bravo, "make bravo html")
        .await;
    harness.wait_settled(&bravo_sid).await;
    let bravo_list = harness.wait_turn_artifacts(&bravo_sid, 1).await;
    let bravo_html = &bravo_list[0];
    let bravo_id_art = bravo_html["id"].as_str().expect("bravo id");
    let bravo_item_id = bravo_html["itemId"].as_str().expect("bravo item");
    let bravo_preview_uri = format!(
        "/api/artifacts/{bravo_id_art}?view=html-preview&sessionId={bravo_sid}&itemId={bravo_item_id}"
    );

    for phone_tok in [ALPHA_STD_TOKEN, ALPHA_RO_TOKEN] {
        let (st_a, h_a, _) =
            http_bytes_with_headers(harness.port(), phone_tok, Method::GET, &preview_uri).await;
        assert_eq!(st_a, StatusCode::OK);
        assert_html_preview_security_headers(&h_a);

        let (st_b, h_b, raw_b) =
            http_bytes_with_headers(harness.port(), phone_tok, Method::GET, &bravo_preview_uri)
                .await;
        assert_eq!(st_b, StatusCode::NOT_FOUND);
        assert_html_preview_security_headers(&h_b);
        let err_b: Value = serde_json::from_slice(&raw_b).expect("err json");
        assert!(err_b.get("rawSource").is_none());
    }

    for bad_uri in [
        format!("/api/artifacts/{html_id}?view=bogus&sessionId={alpha_sid}&itemId={item_id}"),
        format!("/api/artifacts/{html_id}?view=html-preview&sessionId={alpha_sid}"),
        format!("/api/artifacts/{html_id}?view=html-preview&itemId={item_id}"),
        format!(
            "/api/artifacts/{html_id}?view=html-preview&view=html-preview&sessionId={alpha_sid}&itemId={item_id}"
        ),
        format!(
            "/api/artifacts/{html_id}?view=html-preview&sessionId={alpha_sid}&sessionId={bravo_sid}&itemId={item_id}"
        ),
        format!(
            "/api/artifacts/{html_id}?view=html-preview&sessionId=%20{alpha_sid}&itemId={item_id}"
        ),
        format!(
            "/api/artifacts/{html_id}?view=html-preview&sessionId={alpha_sid}&itemId={item_id}&itemId=other"
        ),
    ] {
        let (st, hdrs, raw) =
            http_bytes_with_headers(harness.port(), TEST_TOKEN, Method::GET, &bad_uri).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_uri}");
        assert_html_preview_security_headers(&hdrs);
        let v: Value = serde_json::from_slice(&raw).expect("err json");
        assert_eq!(v["error"]["code"], "invalid_request");
        assert!(v.get("rawSource").is_none());
    }

    for nf_uri in [
        format!(
            "/api/artifacts/{html_id}?view=html-preview&sessionId={bravo_sid}&itemId={item_id}"
        ),
        format!(
            "/api/artifacts/{html_id}?view=html-preview&sessionId={alpha_sid}&itemId={bravo_item_id}"
        ),
        format!("/api/artifacts/{md_id}?view=html-preview&sessionId={alpha_sid}&itemId={item_id}"),
    ] {
        let (st, hdrs, raw) =
            http_bytes_with_headers(harness.port(), TEST_TOKEN, Method::GET, &nf_uri).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{nf_uri}");
        assert_html_preview_security_headers(&hdrs);
        let v: Value = serde_json::from_slice(&raw).expect("err json");
        assert!(v.get("rawSource").is_none());
    }

    let db = harness.db();
    let fake_rel = format!("artifacts/{alpha_sid}/results/forged.html");
    let fake_bytes = b"<p>forged</p>";
    let fake_sha = sha256_lower_hex(fake_bytes);
    fs::write(harness.data_dir.join(&fake_rel), fake_bytes).expect("write forged html");
    db.register_artifact(&RegisterArtifactParams {
        id: "att-forged-html",
        kind: "file",
        name: "forged.html",
        media_type: "text/html",
        rel_path: &fake_rel,
        size_bytes: fake_bytes.len() as i64,
        sha256: Some(&fake_sha),
        project_id: Some(&alpha_id),
        session_id: Some(&alpha_sid),
        thread_id: Some(thread_id),
        item_id: Some(item_id),
    })
    .expect("register forged html");
    let (st_forged, h_forged, raw_forged) = http_bytes_with_headers(
        harness.port(),
        TEST_TOKEN,
        Method::GET,
        &format!("/api/artifacts/att-forged-html?view=html-preview&sessionId={alpha_sid}&itemId={item_id}"),
    )
    .await;
    assert_eq!(st_forged, StatusCode::NOT_FOUND);
    assert_html_preview_security_headers(&h_forged);
    assert!(
        serde_json::from_slice::<Value>(&raw_forged)
            .expect("json")
            .get("rawSource")
            .is_none()
    );

    let full_html_path = harness.data_dir.join(rel_path);
    let orig_bytes = fs::read(&full_html_path).expect("read original html");
    let mut tampered_same_len = orig_bytes.clone();
    tampered_same_len[0] = b'X';
    fs::write(&full_html_path, &tampered_same_len).expect("tamper hash");
    let (st_hash, h_hash, raw_hash) =
        http_bytes_with_headers(harness.port(), TEST_TOKEN, Method::GET, &preview_uri).await;
    assert_eq!(st_hash, StatusCode::CONFLICT);
    assert_html_preview_security_headers(&h_hash);
    let v_hash: Value = serde_json::from_slice(&raw_hash).expect("err json");
    assert_eq!(v_hash["error"]["code"], "artifact_integrity_mismatch");
    assert!(v_hash.get("rawSource").is_none());

    fs::write(&full_html_path, b"<p>short</p>").expect("tamper size");
    let (st_size, h_size, raw_size) =
        http_bytes_with_headers(harness.port(), TEST_TOKEN, Method::GET, &preview_uri).await;
    assert_eq!(st_size, StatusCode::CONFLICT);
    assert_html_preview_security_headers(&h_size);
    let v_size: Value = serde_json::from_slice(&raw_size).expect("err json");
    assert_eq!(v_size["error"]["code"], "artifact_integrity_mismatch");
    assert!(v_size.get("rawSource").is_none());

    fs::write(&full_html_path, &orig_bytes).expect("restore html");
    fs::set_permissions(&full_html_path, fs::Permissions::from_mode(0o755)).expect("chmod exec");
    let (st_exec, h_exec, raw_exec) =
        http_bytes_with_headers(harness.port(), TEST_TOKEN, Method::GET, &preview_uri).await;
    assert_eq!(st_exec, StatusCode::FORBIDDEN);
    assert_html_preview_security_headers(&h_exec);
    assert!(
        serde_json::from_slice::<Value>(&raw_exec)
            .expect("json")
            .get("rawSource")
            .is_none()
    );

    fs::remove_file(&full_html_path).expect("remove html");
    std::os::unix::fs::symlink(harness.outside_dir.join("secret.md"), &full_html_path)
        .expect("symlink escape");
    let (st_sym, h_sym, raw_sym) =
        http_bytes_with_headers(harness.port(), TEST_TOKEN, Method::GET, &preview_uri).await;
    assert!(matches!(
        st_sym,
        StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    ));
    assert_html_preview_security_headers(&h_sym);
    assert!(
        serde_json::from_slice::<Value>(&raw_sym)
            .expect("json")
            .get("rawSource")
            .is_none()
    );

    let alpha_turn_id = db
        .list_items(&alpha_sid)
        .expect("items")
        .into_iter()
        .next()
        .expect("first item")
        .turn_id;

    let bad_utf8_rel = format!("artifacts/{alpha_sid}/results/bad-utf8.html");
    let bad_utf8_bytes: &[u8] = &[0xff, 0xfe, b'<', b'p', b'>'];
    let bad_utf8_sha = sha256_lower_hex(bad_utf8_bytes);
    fs::write(harness.data_dir.join(&bad_utf8_rel), bad_utf8_bytes).expect("write bad utf8");
    let bad_utf8_reg = db
        .register_turn_results(
            &alpha_sid,
            &alpha_turn_id,
            &[TurnResultArtifactInput {
                kind: "file",
                name: "bad-utf8.html",
                media_type: "text/html",
                rel_path: &bad_utf8_rel,
                size_bytes: bad_utf8_bytes.len() as i64,
                sha256: Some(&bad_utf8_sha),
            }],
        )
        .expect("register bad utf8");
    let bad_utf8_id = &bad_utf8_reg.inserted[0].id;
    let (st_utf8, h_utf8, raw_utf8) = http_bytes_with_headers(
        harness.port(),
        TEST_TOKEN,
        Method::GET,
        &format!(
            "/api/artifacts/{bad_utf8_id}?view=html-preview&sessionId={alpha_sid}&itemId={item_id}"
        ),
    )
    .await;
    assert_eq!(st_utf8, StatusCode::UNPROCESSABLE_ENTITY);
    assert_html_preview_security_headers(&h_utf8);
    let v_utf8: Value = serde_json::from_slice(&raw_utf8).expect("err json");
    assert_eq!(v_utf8["error"]["code"], "invalid_utf8");
    assert!(v_utf8.get("rawSource").is_none());

    let big_rel = format!("artifacts/{alpha_sid}/results/too-big.html");
    let big_bytes = vec![b'a'; af_desk_server::html_preview::MAX_HTML_PREVIEW_BYTES + 1];
    let big_sha = sha256_lower_hex(&big_bytes);
    fs::write(harness.data_dir.join(&big_rel), &big_bytes).expect("write big html");
    let big_reg = db
        .register_turn_results(
            &alpha_sid,
            &alpha_turn_id,
            &[TurnResultArtifactInput {
                kind: "file",
                name: "too-big.html",
                media_type: "text/html",
                rel_path: &big_rel,
                size_bytes: big_bytes.len() as i64,
                sha256: Some(&big_sha),
            }],
        )
        .expect("register big html");
    let big_id = &big_reg.inserted[0].id;
    let (st_big, h_big, raw_big) = http_bytes_with_headers(
        harness.port(),
        TEST_TOKEN,
        Method::GET,
        &format!(
            "/api/artifacts/{big_id}?view=html-preview&sessionId={alpha_sid}&itemId={item_id}"
        ),
    )
    .await;
    assert_eq!(st_big, StatusCode::PAYLOAD_TOO_LARGE);
    assert_html_preview_security_headers(&h_big);
    let v_big: Value = serde_json::from_slice(&raw_big).expect("err json");
    assert_eq!(v_big["error"]["code"], "preview_too_large");
    assert!(v_big.get("rawSource").is_none());

    let user_item_id = db
        .list_items(&alpha_sid)
        .expect("items")
        .into_iter()
        .find(|i| i.item.get("kind").and_then(Value::as_str) == Some("user_message"))
        .and_then(|i| i.item.get("id").and_then(Value::as_str).map(String::from))
        .expect("user item id");
    let user_art_rel = format!("artifacts/{alpha_sid}/results/user-turn.html");
    let user_art_bytes = b"<p>not reply</p>";
    let user_art_sha = sha256_lower_hex(user_art_bytes);
    fs::write(harness.data_dir.join(&user_art_rel), user_art_bytes).expect("write user html");
    db.register_artifact(&RegisterArtifactParams {
        id: &format!("tres-{}", "c".repeat(64)),
        kind: "file",
        name: "user-turn.html",
        media_type: "text/html",
        rel_path: &user_art_rel,
        size_bytes: user_art_bytes.len() as i64,
        sha256: Some(&user_art_sha),
        project_id: Some(&alpha_id),
        session_id: Some(&alpha_sid),
        thread_id: Some(thread_id),
        item_id: Some(&user_item_id),
    })
    .expect("register user-attributed tres html");
    let (st_user_item, h_user_item, raw_user_item) = http_bytes_with_headers(
        harness.port(),
        TEST_TOKEN,
        Method::GET,
        &format!(
            "/api/artifacts/tres-{}?view=html-preview&sessionId={alpha_sid}&itemId={user_item_id}",
            "c".repeat(64)
        ),
    )
    .await;
    assert_eq!(st_user_item, StatusCode::NOT_FOUND);
    assert_html_preview_security_headers(&h_user_item);
    assert!(
        serde_json::from_slice::<Value>(&raw_user_item)
            .expect("json")
            .get("rawSource")
            .is_none()
    );

    harness.shutdown().await;
}
