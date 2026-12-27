#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST, ORIGIN};
use http::{Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TS_HOST: &str = "desk-mac.tailnet.ts.net";
const TIMEOUT: Duration = Duration::from_secs(12);
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

type TestSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-mobile-botchat-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, script: &str) {
    fs::write(path, script).expect("write script");
    let mut perms = fs::metadata(path).expect("stat").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

fn write_stateful_stub_tailscale(dir: &Path, state_file: &Path) -> PathBuf {
    let script_path = dir.join("tailscale-stub");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '{{\"BackendState\":\"Running\",\"CertDomains\":[\"{host}\"],\"Self\":{{\"DNSName\":\"{host}.\",\"TailscaleIPs\":[\"100.64.0.9\"]}}}}\\n'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             printf '{{\"Web\":{{\"{host}:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
           else\n\
             printf '{{}}\\n'\n\
           fi\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
           sp=\"${{4#--https=}}\"\n\
           printf '%s|%s\\n' \"$sp\" \"$5\" > \"{state}\"\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ]; then\n\
           for a in \"$@\"; do\n\
             if [ \"$a\" = \"off\" ]; then\n\
               rm -f \"{state}\"\n\
               exit 0\n\
             fi\n\
           done\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        host = TS_HOST,
        state = state_file.display(),
    );
    write_executable(&script_path, &script);
    script_path
}

fn write_overlapping_turn_provider(dir: &Path, gate_file: &Path) -> PathBuf {
    let script_path = dir.join("fake-claude-provider.sh");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         prompt=\"\"\n\
         for arg in \"$@\"; do\n\
           prompt=\"$arg\"\n\
         done\n\
         case \"$prompt\" in\n\
           *\"스케줄\"*)\n\
             printf '%s\\n' '{{\"result\":\"두 번째 스케줄 확인 완료\"}}'\n\
             ;;\n\
           *\"조사해\"*)\n\
             i=0\n\
             while [ ! -f \"{gate}\" ] && [ \"$i\" -lt 80 ]; do\n\
               sleep 0.05\n\
               i=$((i + 1))\n\
             done\n\
             printf '%s\\n' '{{\"result\":\"첫 번째 경쟁 레포 일일 브리핑 완료\"}}'\n\
             ;;\n\
           *)\n\
             printf '%s\\n' '{{\"result\":\"기본 응답\"}}'\n\
             ;;\n\
         esac\n",
        gate = gate_file.display(),
    );
    write_executable(&script_path, &script);
    script_path
}

async fn send_json(
    port: u16,
    method: &str,
    path: &str,
    host_header: Option<&str>,
    bearer: Option<&str>,
    body: Option<&Value>,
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
    let payload = match body {
        Some(v) => Bytes::from(serde_json::to_vec(v).expect("encode json")),
        None => Bytes::new(),
    };
    let host_val = host_header
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("127.0.0.1:{port}"));
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, host_val);
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    if body.is_some() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let req = builder.body(Full::new(payload)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn connect_tailscale_ws(ingress_port: u16, host_header: &str, cds_token: &str) -> TestSocket {
    let url = format!("ws://127.0.0.1:{ingress_port}/ws");
    let mut req = url.into_client_request().expect("ws client request");
    req.headers_mut()
        .insert(HOST, host_header.parse().expect("host header"));
    req.headers_mut().insert(
        AUTHORIZATION,
        format!("Bearer {cds_token}").parse().expect("auth header"),
    );
    req.headers_mut().insert(
        ORIGIN,
        format!("https://{TS_HOST}").parse().expect("origin header"),
    );
    let (ws, resp) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect ws over tailscale ingress");
    assert_eq!(resp.status(), StatusCode::SWITCHING_PROTOCOLS);
    ws
}

struct ParsedSseFrame {
    id: Option<String>,
    event: Option<String>,
    data: Value,
}

fn drain_sse_frames(buf: &mut String) -> Vec<ParsedSseFrame> {
    let mut frames = Vec::new();
    while let Some(idx) = buf.find("\n\n") {
        let block = buf[..idx].to_string();
        buf.drain(..idx + 2);
        let mut id = None;
        let mut event = None;
        let mut data_lines = Vec::new();
        for line in block.lines() {
            if line.starts_with(':') {
                continue;
            }
            if let Some(v) = line.strip_prefix("id:") {
                id = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("event:") {
                event = Some(v.trim().to_string());
            } else if let Some(v) = line.strip_prefix("data:") {
                data_lines.push(v.trim());
            }
        }
        if !data_lines.is_empty() {
            let joined = data_lines.join("\n");
            let data = serde_json::from_str::<Value>(&joined).unwrap_or(Value::Null);
            frames.push(ParsedSseFrame { id, event, data });
        }
    }
    frames
}

struct TailscaleFixture {
    server: RunningServer,
    root: PathBuf,
    main_port: u16,
    ingress_port: u16,
    cds_token: String,
    gate_file: PathBuf,
}

impl TailscaleFixture {
    async fn start(label: &str) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let bin_dir = root.join("bin");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");

        let server = spawn_server(
            Config {
                host: "127.0.0.1".to_string(),
                port: 0,
                attach_port: None,
                token: TEST_TOKEN.to_string(),
                version: "0.7.10-mobile-repro".to_string(),
                host_mode: HostMode::Normal,
                headless_host: true,
                enable_ssh_attach: false,
                instance_id: "inst-mobile-repro".to_string(),
                legacy_upstream: None,
                shadow_log: None,
                allowed_origins: Vec::new(),
                resume_cmd: None,
                lock_home: lock_dir,
                data_dir: Some(data_dir),
                web_dir: None,
                migrations_dir: Some(migrations_dir()),
            },
            None,
        )
        .await
        .expect("spawn server");
        let main_port = server.port();

        let serve_state = root.join("serve-state.txt");
        let ts_bin = write_stateful_stub_tailscale(&bin_dir, &serve_state);
        server.set_test_tailscale_bin(Some(ts_bin));

        let gate_file = root.join("turn1.release");
        let provider_bin = write_overlapping_turn_provider(&bin_dir, &gate_file);
        server.set_test_provider_bin(Some(provider_bin));

        let (st, enabled) = send_json(
            main_port,
            "POST",
            "/api/network/tailscale/enable",
            None,
            Some(TEST_TOKEN),
            Some(&json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "enable tailscale: {enabled}");
        let ingress_port = u16::try_from(
            enabled["tsIngressPort"]
                .as_u64()
                .expect("tsIngressPort present"),
        )
        .expect("valid ingress port");

        let (st, pair) = send_json(
            main_port,
            "POST",
            "/api/network/tailscale/pair",
            None,
            Some(TEST_TOKEN),
            Some(&json!({ "scope": "mobile:standard" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "issue pair: {pair}");
        let code = pair["code"].as_str().expect("pair code");
        let env_id = pair["environmentId"].as_str().expect("environmentId");

        let (st, exchanged) = send_json(
            ingress_port,
            "POST",
            "/api/auth/pair/exchange",
            Some(TS_HOST),
            None,
            Some(&json!({
                "code": code,
                "deviceName": "s24-ultra",
                "platform": "android",
                "env": env_id
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "exchange pair: {exchanged}");
        let cds_token = exchanged["sessionToken"]
            .as_str()
            .expect("cds sessionToken")
            .to_string();
        assert!(cds_token.starts_with("cds_"));

        Self {
            server,
            root,
            main_port,
            ingress_port,
            cds_token,
            gate_file,
        }
    }

    async fn create_bot(&self, bot_id: &str, slug: &str) {
        let (st, created) = send_json(
            self.main_port,
            "POST",
            "/api/bots",
            None,
            Some(TEST_TOKEN),
            Some(&json!({
                "botId": bot_id,
                "slug": slug,
                "displayName": "경쟁 레포 일일 감시",
                "kind": "specialist",
                "role": "upstream_radar",
                "provider": "claude"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "create bot: {created}");
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn only_the_main_entry_counts_as_local_for_a_new_project_path() {
    let fx = TailscaleFixture::start("entry-mode").await;
    let body = json!({ "target": "project", "path": fx.root.join("new-repo").to_string_lossy() });
    let route = "/api/sessions/no-such-session/promote";

    let (status, served) = send_json(
        fx.ingress_port,
        "POST",
        route,
        Some(TS_HOST),
        Some(&fx.cds_token),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{served}");
    assert_eq!(served["error"]["code"], "mobile_scope_denied", "{served}");

    let (status, local) = send_json(
        fx.main_port,
        "POST",
        route,
        None,
        Some(TEST_TOKEN),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{local}");
    fx.finish().await;
}

#[tokio::test]
async fn tailscale_mobile_bot_chat_contract_sse_and_ws_e2e() {
    let fx = TailscaleFixture::start("full").await;
    let bot_id = "b01a7f01-0003-4000-8000-af0000000003";
    let bot_slug = "af-upstream-radar";
    fx.create_bot(bot_id, bot_slug).await;

    let mut ws = connect_tailscale_ws(fx.ingress_port, TS_HOST, &fx.cds_token).await;
    let hello_raw = tokio::time::timeout(TIMEOUT, ws.next())
        .await
        .expect("hello timeout")
        .expect("hello item")
        .expect("hello ok");
    let hello: Value =
        serde_json::from_str(hello_raw.to_text().expect("hello text")).expect("parse hello");
    assert_eq!(hello["type"], "hello");
    let hello_seq = hello["seq"].as_i64().expect("hello seq");
    ws.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": hello_seq })
            .to_string()
            .into(),
    ))
    .await
    .expect("send subscribe");

    let mut ws_443 =
        connect_tailscale_ws(fx.ingress_port, &format!("{TS_HOST}:443"), &fx.cds_token).await;
    let hello_443 = tokio::time::timeout(TIMEOUT, ws_443.next())
        .await
        .expect("hello 443 timeout")
        .expect("hello 443 item")
        .expect("hello 443 ok");
    let hello_443_json: Value =
        serde_json::from_str(hello_443.to_text().expect("hello 443 text")).expect("parse 443");
    assert_eq!(hello_443_json["type"], "hello");
    let _ = ws_443.close(None).await;

    let sse_stream = TcpStream::connect(("127.0.0.1", fx.ingress_port))
        .await
        .expect("connect sse");
    let (mut sse_sender, sse_conn) =
        hyper::client::conn::http1::handshake(TokioIo::new(sse_stream))
            .await
            .expect("sse handshake");
    tokio::spawn(async move {
        let _ = sse_conn.await;
    });
    let sse_req = Request::builder()
        .method("GET")
        .uri(format!("/api/ag-ui/bots/{bot_id}/stream"))
        .header(HOST, TS_HOST)
        .header(AUTHORIZATION, format!("Bearer {}", fx.cds_token))
        .body(Full::new(Bytes::new()))
        .expect("sse req");
    let sse_resp = sse_sender.send_request(sse_req).await.expect("send sse");
    assert_eq!(sse_resp.status(), StatusCode::OK);
    assert_eq!(
        sse_resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/event-stream; charset=utf-8")
    );
    assert_eq!(
        sse_resp
            .headers()
            .get("x-accel-buffering")
            .and_then(|v| v.to_str().ok()),
        Some("no")
    );
    let mut sse_body = sse_resp.into_body();
    let mut sse_buf = String::new();
    let first_chunk = tokio::time::timeout(TIMEOUT, sse_body.frame())
        .await
        .expect("sse snapshot timeout")
        .expect("sse snapshot stream")
        .expect("sse snapshot ok");
    sse_buf.push_str(
        std::str::from_utf8(first_chunk.data_ref().expect("snapshot bytes")).expect("utf8"),
    );
    let initial_frames = drain_sse_frames(&mut sse_buf);
    assert!(
        initial_frames
            .iter()
            .any(|f| f.event.as_deref() == Some("STATE_SNAPSHOT")),
        "expected STATE_SNAPSHOT on SSE open"
    );

    let (st1, sent1) = send_json(
        fx.ingress_port,
        "POST",
        &format!("/api/bots/{bot_id}/messages"),
        Some(TS_HOST),
        Some(&fx.cds_token),
        Some(&json!({
            "content": "조사해",
            "clientMessageId": "mob-turn-1"
        })),
    )
    .await;
    assert_eq!(st1, StatusCode::CREATED, "send turn 1: {sent1}");
    let conv_id = sent1["conversationId"]
        .as_str()
        .expect("top-level conversationId")
        .to_string();
    assert_eq!(conv_id, format!("conv-{bot_id}"));
    assert_eq!(sent1["userMessage"]["conversationId"], conv_id);
    assert_eq!(sent1["userMessage"]["botId"], bot_id);
    assert_eq!(sent1["userMessage"]["clientMessageId"], "mob-turn-1");
    assert!(sent1["userMessage"]["createdAt"].as_i64().unwrap_or(0) > 0);
    assert_eq!(sent1["userMessage"]["contentRevision"], 0);
    assert_eq!(sent1["userMessage"]["phase"], "done");
    assert_eq!(sent1["userMessage"]["isFinal"], true);

    assert_eq!(sent1["assistantMessage"]["conversationId"], conv_id);
    assert_eq!(sent1["assistantMessage"]["botId"], bot_id);
    assert!(sent1["assistantMessage"]["createdAt"].as_i64().unwrap_or(0) > 0);
    assert_eq!(sent1["assistantMessage"]["contentRevision"], 0);
    assert_eq!(sent1["assistantMessage"]["phase"], "pending");
    assert_eq!(sent1["assistantMessage"]["isFinal"], false);
    assert!(sent1["assistantMessage"]["toolEvents"].is_array());
    let msg1_id = sent1["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg1 id")
        .to_string();

    let (st_dup, dup1) = send_json(
        fx.ingress_port,
        "POST",
        &format!("/api/bots/{bot_id}/messages"),
        Some(TS_HOST),
        Some(&fx.cds_token),
        Some(&json!({
            "content": "조사해",
            "clientMessageId": "mob-turn-1"
        })),
    )
    .await;
    assert_eq!(st_dup, StatusCode::OK, "dup turn 1: {dup1}");
    assert_eq!(dup1["duplicate"], true);
    assert_eq!(dup1["userMessage"]["conversationId"], conv_id);
    assert_eq!(dup1["userMessage"]["botId"], bot_id);
    assert_eq!(dup1["assistantMessage"]["conversationId"], conv_id);
    assert_eq!(dup1["assistantMessage"]["botId"], bot_id);
    assert!(dup1["assistantMessage"]["createdAt"].as_i64().unwrap_or(0) > 0);
    assert!(dup1["assistantMessage"]["contentRevision"].is_i64());

    let (st2, sent2) = send_json(
        fx.ingress_port,
        "POST",
        &format!("/api/bots/{bot_id}/messages"),
        Some(TS_HOST),
        Some(&fx.cds_token),
        Some(&json!({
            "content": "너 스케줄 돌고 있어?",
            "conversationId": conv_id,
            "clientMessageId": "mob-turn-2"
        })),
    )
    .await;
    assert_eq!(st2, StatusCode::CREATED, "send turn 2: {sent2}");
    assert_eq!(sent2["userMessage"]["conversationId"], conv_id);
    assert_eq!(sent2["assistantMessage"]["conversationId"], conv_id);
    assert_eq!(sent2["userMessage"]["seq"], 3);
    assert_eq!(sent2["assistantMessage"]["seq"], 4);
    let msg2_id = sent2["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg2 id")
        .to_string();

    fs::write(&fx.gate_file, "go").expect("release turn 1");

    let mut ws_saw_progress = false;
    let mut ws_done_ids = Vec::new();
    let ws_deadline = tokio::time::Instant::now() + TIMEOUT;
    while tokio::time::Instant::now() < ws_deadline && (!ws_saw_progress || ws_done_ids.len() < 2) {
        let remain = ws_deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(Ok(frame))) = tokio::time::timeout(remain, ws.next()).await else {
            break;
        };
        let Ok(txt) = frame.to_text() else {
            continue;
        };
        let parsed: Value = serde_json::from_str(txt).unwrap_or(Value::Null);
        if let Some(events) = parsed["events"].as_array() {
            for ev in events {
                if ev["type"] == "bot.chat.progress" && ev["payload"]["botId"] == bot_id {
                    ws_saw_progress = true;
                }
                if ev["type"] == "bot.chat.message"
                    && ev["payload"]["phase"] == "done"
                    && ev["payload"]["isFinal"] == true
                    && let Some(mid) = ev["payload"]["messageId"].as_str()
                    && (mid == msg1_id || mid == msg2_id)
                    && !ws_done_ids.iter().any(|seen| seen == mid)
                {
                    assert_eq!(ev["payload"]["contentRevision"], 1);
                    ws_done_ids.push(mid.to_string());
                }
            }
        }
    }
    assert!(
        ws_saw_progress,
        "expected bot.chat.progress on Tailscale /ws"
    );
    assert_eq!(
        ws_done_ids,
        vec![msg1_id.clone(), msg2_id.clone()],
        "expected both overlapping turns to complete in order on Tailscale /ws"
    );

    let mut sse_saw_progress = false;
    let mut sse_done_ids = Vec::new();
    let sse_deadline = tokio::time::Instant::now() + TIMEOUT;
    while tokio::time::Instant::now() < sse_deadline
        && (!sse_saw_progress || sse_done_ids.len() < 2)
    {
        let remain = sse_deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(Ok(frame))) = tokio::time::timeout(remain, sse_body.frame()).await else {
            break;
        };
        let Some(bytes) = frame.data_ref() else {
            continue;
        };
        sse_buf.push_str(std::str::from_utf8(bytes).unwrap_or(""));
        for ev in drain_sse_frames(&mut sse_buf) {
            if ev.event.as_deref() == Some("CUSTOM") {
                if ev.data["name"] == "bot.chat.progress" && ev.data["value"]["botId"] == bot_id {
                    assert!(
                        ev.id.is_none(),
                        "ephemeral bot.chat.progress SSE frame must not emit id:"
                    );
                    sse_saw_progress = true;
                }
                if ev.data["name"] == "bot.chat.message"
                    && ev.data["value"]["phase"] == "done"
                    && ev.data["value"]["isFinal"] == true
                    && let Some(mid) = ev.data["value"]["messageId"].as_str()
                    && (mid == msg1_id || mid == msg2_id)
                    && !sse_done_ids.iter().any(|seen| seen == mid)
                {
                    assert!(ev.id.is_some());
                    assert_eq!(ev.data["value"]["contentRevision"], 1);
                    sse_done_ids.push(mid.to_string());
                }
            }
        }
    }
    assert!(
        sse_saw_progress,
        "expected ephemeral bot.chat.progress on Tailscale AG-UI SSE stream"
    );
    assert_eq!(
        sse_done_ids,
        vec![msg1_id.clone(), msg2_id.clone()],
        "expected both completed bot.chat.message events on Tailscale AG-UI SSE stream"
    );

    let (st_page, paged) = send_json(
        fx.ingress_port,
        "GET",
        &format!("/api/bots/{bot_id}/messages?limit=100"),
        Some(TS_HOST),
        Some(&fx.cds_token),
        None,
    )
    .await;
    assert_eq!(st_page, StatusCode::OK, "paged messages: {paged}");
    assert_eq!(paged["ok"], true);
    assert_eq!(paged["botId"], bot_id);
    assert_eq!(paged["conversationId"], conv_id);
    let page_msgs = paged["messages"].as_array().expect("paged messages array");
    assert_eq!(page_msgs.len(), 4);
    assert_eq!(page_msgs[0]["content"], "조사해");
    assert_eq!(
        page_msgs[1]["content"],
        "첫 번째 경쟁 레포 일일 브리핑 완료"
    );
    assert_eq!(page_msgs[1]["phase"], "done");
    assert_eq!(page_msgs[1]["isFinal"], true);
    assert_eq!(page_msgs[1]["contentRevision"], 1);
    assert!(page_msgs[1]["pageSeq"].as_str().is_some());
    assert!(page_msgs[1]["toolEvents"].is_array());
    assert_eq!(page_msgs[2]["content"], "너 스케줄 돌고 있어?");
    assert_eq!(page_msgs[3]["content"], "두 번째 스케줄 확인 완료");
    assert_eq!(page_msgs[3]["phase"], "done");
    assert_eq!(page_msgs[3]["isFinal"], true);

    let (st_legacy, legacy) = send_json(
        fx.ingress_port,
        "GET",
        &format!("/api/bots/{bot_slug}/messages"),
        Some(TS_HOST),
        Some(&fx.cds_token),
        None,
    )
    .await;
    assert_eq!(st_legacy, StatusCode::OK, "legacy messages: {legacy}");
    assert_eq!(legacy["ok"], true);
    assert_eq!(legacy["botId"], bot_id);
    assert_eq!(legacy["conversationId"], conv_id);
    assert_eq!(legacy["messages"].as_array().map(Vec::len), Some(4));

    let (st_dup_done, dup_done) = send_json(
        fx.ingress_port,
        "POST",
        &format!("/api/bots/{bot_id}/messages"),
        Some(TS_HOST),
        Some(&fx.cds_token),
        Some(&json!({
            "content": "조사해",
            "clientMessageId": "mob-turn-1"
        })),
    )
    .await;
    assert_eq!(st_dup_done, StatusCode::OK);
    assert_eq!(dup_done["duplicate"], true);
    assert_eq!(dup_done["assistantMessage"]["conversationId"], conv_id);
    assert_eq!(dup_done["assistantMessage"]["botId"], bot_id);
    assert_eq!(dup_done["assistantMessage"]["phase"], "done");
    assert_eq!(dup_done["assistantMessage"]["isFinal"], true);
    assert_eq!(dup_done["assistantMessage"]["contentRevision"], 1);

    let (st_newer, newer_sent) = send_json(
        fx.ingress_port,
        "POST",
        &format!("/api/bots/{bot_id}/messages"),
        Some(TS_HOST),
        Some(&fx.cds_token),
        Some(&json!({
            "content": "새 대화 메시지",
            "conversationId": "conv-newer-mobile",
            "clientMessageId": "mob-newer-1"
        })),
    )
    .await;
    assert_eq!(st_newer, StatusCode::CREATED, "newer conv: {newer_sent}");
    assert_eq!(newer_sent["conversationId"], "conv-newer-mobile");
    assert_eq!(
        newer_sent["userMessage"]["conversationId"],
        "conv-newer-mobile"
    );
    assert_eq!(
        newer_sent["assistantMessage"]["conversationId"],
        "conv-newer-mobile"
    );

    let (st_legacy_latest, legacy_latest) = send_json(
        fx.ingress_port,
        "GET",
        &format!("/api/bots/{bot_slug}/messages"),
        Some(TS_HOST),
        Some(&fx.cds_token),
        None,
    )
    .await;
    assert_eq!(
        st_legacy_latest,
        StatusCode::OK,
        "legacy latest: {legacy_latest}"
    );
    assert_eq!(legacy_latest["botId"], bot_id);
    assert_eq!(legacy_latest["conversationId"], "conv-newer-mobile");
    let latest_msgs = legacy_latest["messages"]
        .as_array()
        .expect("latest legacy messages");
    assert_eq!(latest_msgs.len(), 2);
    assert!(
        latest_msgs
            .iter()
            .all(|m| m["conversationId"] == "conv-newer-mobile"),
        "legacy GET /messages must scope exclusively to the resolved conversation"
    );

    let (status, revoked) = send_json(
        fx.ingress_port,
        "DELETE",
        "/api/mobile/devices/current",
        Some(TS_HOST),
        Some(&fx.cds_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revoked["revoked"], true);
    tokio::time::timeout(TIMEOUT, async {
        while let Some(frame) = sse_body.frame().await {
            frame.expect("SSE closed with a transport error");
        }
    })
    .await
    .expect("revoked SSE stream still open");
    tokio::time::timeout(TIMEOUT, async {
        while let Some(Ok(frame)) = ws.next().await {
            if frame.is_close() {
                break;
            }
        }
    })
    .await
    .expect("revoked WS still open");
    fx.finish().await;
}
