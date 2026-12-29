#![forbid(unsafe_code)]

use std::{
    collections::VecDeque,
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use af_desk_db::{DeskDb, RecordRateLimitWindowInput, rooms::RoomActionProposalInsert};
use af_desk_server::{
    auth::IngressMode,
    config::{Config, HostMode},
    model_discovery::ModelDiscoveryCache,
    routes_batch3::Batch3Context,
    routes_wave0::HostRuntimeState,
    server::{RunningServer, spawn_server_with_isolated_discovery},
    triangulation::{handle_bot_genui_triangulate, handle_room_card_triangulate},
};
use bytes::Bytes;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode as S};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::client::IntoClientRequest};

const TOKEN: &str = "dc2-triangulation-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(10);
type WsConn = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn pj(raw: &str) -> Value {
    serde_json::from_str(raw).expect("json")
}
fn ok_json((st, v): (S, Value)) -> Value {
    assert_eq!(st, S::OK, "{v}");
    v
}
fn assert_err((st, v): (S, Value), exp: S, code: &str) {
    assert_eq!((st, v["error"]["code"].as_str()), (exp, Some(code)), "{v}");
}
async fn resp_parts<B: hyper::body::Body>(r: hyper::Response<B>) -> (S, Value)
where
    B::Error: std::fmt::Debug,
{
    let st = r.status();
    let b = r.into_body().collect().await.expect("body").to_bytes();
    (st, serde_json::from_slice(&b).unwrap_or_else(|_| json!({})))
}
fn no_leak(p: &str) {
    assert!(!p.contains("SECRET_PROPOSER_ANCHOR_XYZ") && !p.contains("PROPOSER_UNV_LEAK_XYZ"));
}
fn vlen(tri: &Value) -> Option<usize> {
    tri["votes"].as_array().map(Vec::len)
}
fn card_ev(r: &Value) -> Value {
    pj(r["ownerCards"][0]["evidenceJson"].as_str().expect("ev"))
}

struct Fx {
    srv: RunningServer,
    root: PathBuf,
}

impl Fx {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-dc2-e2e-{}", uuid::Uuid::new_v4()));
        let (data, lock, repo) = (root.join("data"), root.join("lock"), root.join("repo"));
        for d in [&data, &lock, &repo.join("src")] {
            fs::create_dir_all(d).expect("mkdir");
        }
        fs::write(repo.join("src/target.rs"), "fn a() {}\nfn b() {}\n").expect("src");
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock,
            data_dir: Some(data),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "dc2".into(),
            instance_id: "dc2".into(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv =
            spawn_server_with_isolated_discovery(cfg, root.join("home"), root.join("bin"), true)
                .await
                .expect("spawn");
        let cli = root.join("fake-tri-cli.sh");
        write_fake_cli(&cli);
        srv.set_test_provider_bin(Some(cli));
        let fx = Self { srv, root };
        let p = json!({ "id": "proj-dc2", "name": "DC2", "path": repo.display().to_string() });
        fx.db().create_project(&p).expect("project");
        fx
    }

    fn db(&self) -> DeskDb {
        let m = af_desk_db::test_support::migrations_dir();
        DeskDb::open(&self.root.join("data/agentflow.db"), Some(&m)).expect("db")
    }
    async fn seed_sub(&self, p: &str) -> String {
        let k = "subscription_cli";
        let b = json!({"providerKind": p, "label": p, "authMode": k, "enabled": true});
        let (status, a) = self.post("/api/provider-accounts", b).await;
        assert_eq!(status, S::CREATED, "{a}");
        a["id"].as_str().expect("id").into()
    }
    fn seed_quota(&self, acc: &str, provider: &str, used_percent: Option<f64>) {
        let r = RecordRateLimitWindowInput {
            account_id: acc.into(),
            provider: provider.into(),
            window_id: "5h".into(),
            status: "active".into(),
            used_percent,
            resets_at: Some("2099-01-01T00:00:00Z".into()),
            window_minutes: None,
            observed_at: None,
            session_id: None,
        };
        self.db().upsert_rate_limit_window(r).expect("quota");
    }
    fn set_mode(&self, m: &str) {
        fs::write(self.root.join("vote_mode"), format!("{m}\n")).expect("m");
    }
    fn calls(&self) -> u32 {
        let s = fs::read_to_string(self.root.join("count")).unwrap_or_default();
        s.trim().parse().unwrap_or(0)
    }
    fn log(&self, n: u32, ext: &str) -> String {
        fs::read_to_string(self.root.join(format!("call-{n}.{ext}"))).unwrap_or_default()
    }
    async fn post(&self, p: &str, b: Value) -> (S, Value) {
        http_call(self.srv.port(), Method::POST, p, Some(b)).await
    }
    async fn get(&self, p: &str) -> (S, Value) {
        http_call(self.srv.port(), Method::GET, p, None).await
    }
    async fn setup_room(&self, bot: &str, harness: &str, rooms: &[&str]) {
        let b = json!({"botId": bot, "slug": bot, "displayName": bot, "role": "architect", "agentHarness": harness});
        assert_eq!(self.post("/api/bots", b).await.0, S::CREATED);
        for &rid in rooms {
            let r = json!({"roomId": rid, "name": rid, "mode": "coordinator", "coordinatorBotId": bot, "memberBotIds": [bot]});
            assert_eq!(self.post("/api/bots/rooms", r).await.0, S::CREATED);
        }
    }
    async fn send_and_wait(&self, rid: &str, msg: &str) -> Value {
        let u = format!("/api/rooms/{rid}/messages");
        let _ = ok_json(self.post(&u, json!({ "content": msg })).await);
        let r = tokio::time::timeout(TIMEOUT, async {
            loop {
                let (_, r) = self.get(&format!("/api/rooms/{rid}")).await;
                if r["state"] == "COMPLETED" {
                    return r;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("room completed");
        tokio::time::sleep(Duration::from_millis(120)).await;
        r
    }
    fn card(&self, rid: &str, bot: Option<&str>, p: &str, rec: Option<&str>, ttl: i64) -> String {
        let opts = r#"[{"optionId":"opt-1","actionKind":"dismiss","label":"Opt 1","params":{"projectId":"proj-dc2"}},{"optionId":"opt-2","actionKind":"dismiss","label":"Opt 2","params":{"projectId":"proj-dc2"}}]"#;
        let ev = rec.map(|o| format!(r#"{{"recommendation":{{"optionId":"{o}","reason":"SECRET_PROPOSER_ANCHOR_XYZ","evidence":[{{"kind":"file_line","path":"src/target.rs","line":2}}]}},"unverified":[{{"text":"PROPOSER_UNV_LEAK_XYZ","field":"recommendation","origin":"host"}}]}}"#));
        let ins = RoomActionProposalInsert {
            reason: p.into(),
            prompt: Some(p.into()),
            options_json: opts.into(),
            evidence_json: ev,
            expires_at: Some(af_desk_db::write::now_millis() + ttl),
        };
        let c = self
            .db()
            .create_p4_room_action_proposal_card(rid, None, bot, &ins);
        c.expect("c")["cardId"].as_str().expect("id").into()
    }
    async fn tri_card(&self, r: &str, c: &str) -> (S, Value) {
        let p = format!("/api/bots/rooms/{r}/cards/{c}/triangulate");
        self.post(&p, json!({})).await
    }
    async fn tri_genui(&self, bot: &str, bid: &str) -> (S, Value) {
        let p = format!("/api/bots/{bot}/genui/{bid}/triangulate");
        self.post(&p, json!({})).await
    }
    async fn ws(&self) -> WsConn {
        let u = format!("{}/ws", self.srv.url().replacen("http", "ws", 1));
        let mut req = u.into_client_request().expect("ws");
        let h = format!("Bearer {TOKEN}").parse().expect("h");
        req.headers_mut().insert("authorization", h);
        let (mut ws, _) = tokio_tungstenite::connect_async(req).await.expect("ws");
        let _ = ws.next().await.expect("hello").expect("frame");
        ws
    }
    async fn finish(self) {
        self.srv.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

async fn http_call(port: u16, method: Method, path: &str, body: Option<Value>) -> (S, Value) {
    let io = TokioIo::new(TcpStream::connect(("127.0.0.1", port)).await.expect("tcp"));
    let (mut tx, conn) = hyper::client::conn::http1::handshake(io).await.expect("h1");
    tokio::spawn(conn);
    let p = body.map(|v| Bytes::from(v.to_string())).unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(p))
        .expect("req");
    resp_parts(tx.send_request(req).await.expect("resp")).await
}

async fn next_ws(ws: &mut WsConn, pending: &mut VecDeque<Value>, wanted: &str) -> Value {
    tokio::time::timeout(TIMEOUT, async {
        loop {
            if let Some(ev) = pending.pop_front() {
                if ev["type"] == wanted {
                    return ev;
                }
                continue;
            }
            let Some(Ok(msg)) = ws.next().await else {
                panic!("ws closed before {wanted}");
            };
            if let Ok(txt) = msg.into_text()
                && let Ok(v) = serde_json::from_str::<Value>(&txt)
            {
                if let Some(ev) = v.get("event") {
                    pending.push_back(ev.clone());
                } else if let Some(evs) = v["events"].as_array() {
                    pending.extend(evs.iter().cloned());
                }
            }
        }
    })
    .await
    .expect("ws timeout")
}

fn check_genui_ws(
    ev: &Value,
    bot_id: &str,
    block_id: &str,
    kind: &str,
    title: Option<&str>,
    subtitle: Option<&str>,
    outcome: Option<(&str, &str)>,
) {
    let p = &ev["payload"];
    assert_eq!(p["botId"].as_str(), Some(bot_id), "{ev}");
    assert_eq!(p["blockId"].as_str(), Some(block_id), "{ev}");
    let c = &p["content"];
    assert_eq!(c["kind"].as_str(), Some(kind), "{ev}");
    assert_eq!(c.get("title").and_then(Value::as_str), title, "{ev}");
    assert_eq!(c.get("subtitle").and_then(Value::as_str), subtitle, "{ev}");
    match outcome {
        None => {
            assert!(c.get("triangulation").is_none(), "{ev}");
            assert!(c.pointer("/payload/triangulation").is_none(), "{ev}");
        }
        Some((wp, exp)) => {
            assert_eq!(c.pointer(wp).and_then(Value::as_str), Some(exp), "{ev}");
        }
    }
}

async fn wait_ws(ws: &mut WsConn, wanted: &str) -> Value {
    tokio::time::timeout(TIMEOUT, async {
        while let Some(Ok(msg)) = ws.next().await {
            if let Ok(txt) = msg.into_text()
                && let Ok(v) = serde_json::from_str::<Value>(&txt)
                && let Some(ev) = v
                    .get("event")
                    .filter(|e| e["type"] == wanted)
                    .or_else(|| v["events"].as_array()?.iter().find(|e| e["type"] == wanted))
            {
                return ev.clone();
            }
        }
        panic!("ws closed before {wanted}");
    })
    .await
    .expect("ws timeout")
}

fn write_fake_cli(path: &Path) {
    fs::write(
        path,
        concat!(r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
"#, include_str!("fixtures/room_native_tool.sh"), r#"
root=${0%/*} ; count=0 ; mode="split"
[ -f "$root/count" ] && read -r count < "$root/count"
count=$((count + 1)) ; printf '%s\n' "$count" > "$root/count"
[ -f "$root/vote_mode" ] && read -r mode < "$root/vote_mode"
provider="unknown" ; prompt="" ; prev=""
for arg in "$@"; do
  [ "$arg" = "exec" ] && [ "$provider" = "unknown" ] && provider="codex"
  [ "$prev" = "-p" ] && prompt="$arg"
  prev="$arg"
done
if [ "$provider" = "unknown" ]; then
  case "$*" in
    *"acp --stdio --process-per-session"*) provider="agy" ;;
    *"--tools"*) provider="claude" ;;
    *) provider="codex" ;;
  esac
fi
[ "$provider" = "codex" ] && for arg do prompt="$arg"; done
printf '%s' "$provider" > "$root/call-$count.provider"
printf '%s' "$prompt" > "$root/call-$count.prompt"
pwd -P > "$root/call-$count.cwd"
emit_vote() {
  case "$mode" in
    fail) exit 1 ;;
    agree) printf '<triangulation_vote>{"optionId":"opt-1","reason":"Confirms opt-1","evidenceRefs":["file:src/target.rs:2"]}</triangulation_vote>' ;;
    *) printf '<triangulation_vote>{"optionId":"opt-2","reason":"Prefers opt-2","evidenceRefs":["file:src/target.rs:2"]}</triangulation_vote>' ;;
  esac
}
propose() {
  native_tool propose_next_actions "$1"
  printf '%s\n' '{"session_id":"c-prop","result":"Proposing."}'
}
if [ "$provider" = "claude" ]; then
  case "$prompt" in
    *"PROPOSE_HIGH_STAKES_AUTO"*) propose '{"reason":"Ship","prompt":"Select rollout","options":[{"optionId":"opt-1","actionKind":"start_coding_new_branch","label":"Branch","params":{"projectId":"proj-dc2"},"pros":[{"text":"Scoped","evidence":[{"kind":"file_line","path":"src/target.rs","line":2}]}]},{"optionId":"opt-2","actionKind":"dismiss","label":"Hold","params":{"projectId":"proj-dc2"}}],"recommendation":{"optionId":"opt-1","reason":"SECRET_PROPOSER_ANCHOR_XYZ","evidence":[{"kind":"file_line","path":"src/target.rs","line":2}]},"unverified":[{"text":"PROPOSER_UNV_LEAK_XYZ","field":"recommendation"}]}' ;;
    *"PROPOSE_LOW_STAKES_AUTO"*) propose '{"reason":"Save","prompt":"Save notes","options":[{"optionId":"opt-1","actionKind":"save_research_artifact","label":"Save","params":{"projectId":"proj-dc2"}},{"optionId":"opt-2","actionKind":"dismiss","label":"Hold"}],"recommendation":{"optionId":"opt-1","reason":"SECRET_PROPOSER_ANCHOR_XYZ","evidence":[{"kind":"file_line","path":"src/target.rs","line":2}]}}' ;;
    *"PROPOSE_NO_REC_AUTO"*) propose '{"reason":"No rec","prompt":"Pick","options":[{"optionId":"opt-1","actionKind":"start_coding_new_branch","label":"Start","params":{"projectId":"proj-dc2"}},{"optionId":"opt-2","actionKind":"dismiss","label":"Hold"}]}' ;;
    *) txt=$(emit_vote) ; esc=$(printf '%s' "$txt" | sed 's/\\/\\\\/g; s/"/\\"/g')
      printf '{"session_id":"c-v-%s","result":"%s"}\n' "$count" "$esc" ;;
  esac
elif [ "$provider" = "codex" ]; then
  case "$prompt" in
    *"CODEX_TAG_ONLY_BAD"*) printf '{"thread_id":"x-v-%s","last_agent_message":"no structured vote"}\n' "$count" ;;
    *) txt=$(emit_vote) ; esc=$(printf '%s' "$txt" | sed 's/\\/\\\\/g; s/"/\\"/g')
      printf '{"thread_id":"x-v-%s","last_agent_message":"%s"}\n' "$count" "$esc" ;;
  esac
else
  url='' ; auth=''
  mcp() { printf 'Authorization: %s\n' "$auth" | curl -q --noproxy '*' -sS -X POST "$url" -H @- -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' -H 'MCP-Protocol-Version: 2025-06-18' --data-binary "$1"; }
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{\"mcpCapabilities\":{\"http\":true}}}}" ;;
      *'"method":"session/new"'*)
        url=$(printf '%s' "$line" | sed -n 's/.*"url":"\([^"]*\)".*/\1/p') ; auth=$(printf '%s' "$line" | sed -n 's/.*"value":"\(Bearer [^"]*\)".*/\1/p')
        printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"agy-$count\",\"modes\":{\"availableModes\":[{\"id\":\"default\"},{\"id\":\"plan\"}]}}}" ;;
      *'"method":"session/set_mode"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"modeId\":\"plan\"}}" ;;
      *'"method":"session/set_config_option"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"configOptions\":[{\"id\":\"mode\",\"currentValue\":\"plan\"}]}}" ;;
      *'"method":"session/set_model"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}" ;;
      *'"method":"session/prompt"'*)
        printf '%s' "$line" > "$root/call-$count.prompt" ; reply="AGY_DONE"
        case "$line" in
          *'AGY_TAG_ONLY_BAD'*) reply='<triangulation_vote>{\"optionId\":\"opt-1\",\"reason\":\"Forbidden raw tag\",\"evidenceRefs\":[]}</triangulation_vote>' ;;
          *)
            printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":7200,\"method\":\"session/request_permission\",\"params\":{\"sessionId\":\"agy-$count\",\"toolCall\":{\"toolCallId\":\"f-1\",\"kind\":\"fetch\"},\"options\":[{\"optionId\":\"allow-once\",\"kind\":\"allow_once\"},{\"optionId\":\"reject-once\",\"kind\":\"reject_once\"}]}}"
            IFS= read -r _fdec ; printf '%s\n' "$_fdec" > "$root/call-$count.fetch"
            printf '%s\n' "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"agy-$count\",\"update\":{\"sessionUpdate\":\"tool_call\",\"toolCallId\":\"tv-1\",\"title\":\"Vote\",\"kind\":\"other\",\"_meta\":{\"is_mcp_tool_call\":true,\"mcp\":{\"server\":\"afdesk\",\"tool\":\"submit_triangulation_vote\"}}}}}"
            printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":7201,\"method\":\"session/request_permission\",\"params\":{\"sessionId\":\"agy-$count\",\"toolCall\":{\"toolCallId\":\"tv-1\",\"_meta\":{\"is_mcp_tool_call\":true,\"mcp\":{\"server\":\"afdesk\",\"tool\":\"submit_triangulation_vote\"}}},\"options\":[{\"optionId\":\"allow-once\",\"kind\":\"allow_once\"},{\"optionId\":\"reject-once\",\"kind\":\"reject_once\"}]}}"
            IFS= read -r _dec
            mcp '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"submit_triangulation_vote","arguments":{"optionId":"opt-2","reason":"Agy MCP vote","evidenceRefs":["file:src/target.rs:2"]}}}' > "$root/call-$count.tool" ;;
        esac
        printf '%s\n' "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"agy-$count\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"$reply\"}}}}"
        printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\",\"usage\":{\"inputTokens\":10,\"outputTokens\":4}}}" ;;
      *'"method":"session/close"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}" ; exit 0 ;;
    esac
  done
fi"#),
    )
    .expect("cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

#[tokio::test]
async fn room_auto_triangulation_split_quota_fail_closed_and_proposer_non_voting_e2e() {
    let fx = Fx::start().await;
    let (_c, x) = (fx.seed_sub("claude").await, fx.seed_sub("codex").await);
    fx.seed_quota(&x, "codex", Some(30.0));
    let mut ws = fx.ws().await;
    let rooms = ["r-auto", "r-low", "r-norec", "r-quota"];
    fx.setup_room("bot-c", "claude", &rooms).await;

    let u = "/api/rooms/r-auto/messages";
    let _ = ok_json(
        fx.post(u, json!({ "content": "PROPOSE_HIGH_STAKES_AUTO" }))
            .await,
    );
    let ev = wait_ws(&mut ws, "room.card_updated").await;
    assert_eq!(ev["payload"]["card"]["status"], "pending");
    let ev_raw = ev["payload"]["card"]["evidenceJson"].as_str().expect("ev");
    let t = &pj(ev_raw)["triangulation"];
    assert!(t["mode"] == "auto" && t["independence"] == "cross_provider");
    assert!(t["outcome"] == "split" && vlen(t) == Some(2));
    assert!(t["votes"][0]["source"] == "proposer" && t["votes"][1]["source"] == "provider:codex");
    assert!(t["evidenceCheck"]["verified"] == json!(["file:src/target.rs:2"]));
    assert!(fx.calls() == 2 && fx.log(2, "provider") == "codex");
    let cwd2 = fs::canonicalize(fx.log(2, "cwd").trim()).expect("cwd2");
    let canon_data = fs::canonicalize(fx.root.join("data")).expect("data");
    assert!(cwd2.is_dir() && !cwd2.starts_with(&canon_data));
    assert!(cwd2.ends_with("data-workspaces/scratch/triangulation"));
    no_leak(&fx.log(2, "prompt"));

    let r_low = fx.send_and_wait("r-low", "PROPOSE_LOW_STAKES_AUTO").await;
    assert!(card_ev(&r_low).get("triangulation").is_none() && fx.calls() == 3);

    let (nr, sc, ac) = (
        "no_proposer_recommendation",
        "card_already_settled",
        "room_archived",
    );
    let r_nr = fx.send_and_wait("r-norec", "PROPOSE_NO_REC_AUTO").await;
    let nr_cid = r_nr["ownerCards"][0]["cardId"].as_str().expect("cid");
    assert_err(fx.tri_card("r-norec", nr_cid).await, S::BAD_REQUEST, nr);
    assert_eq!(fx.calls(), 4);

    fx.seed_quota(&x, "codex", Some(90.0));
    let r_q = fx
        .send_and_wait("r-quota", "PROPOSE_HIGH_STAKES_AUTO")
        .await;
    let q_cid = r_q["ownerCards"][0]["cardId"].as_str().expect("cid");
    assert!(card_ev(&r_q).get("triangulation").is_none() && fx.calls() == 5);

    fx.set_mode("agree");
    let mt = &ok_json(fx.tri_card("r-quota", q_cid).await)["triangulation"];
    assert!(mt["mode"] == "manual" && mt["outcome"] == "agree" && fx.calls() == 6);

    let cmt = format!("/api/bots/rooms/r-quota/cards/{q_cid}/commit");
    let body = json!({ "actionKind": "dismiss", "optionId": "opt-2" });
    let _ = ok_json(fx.post(&cmt, body).await);
    assert_err(fx.tri_card("r-quota", q_cid).await, S::CONFLICT, sc);
    let exp = fx.card("r-quota", Some("bot-c"), "Exp", Some("opt-1"), -5_000);
    assert_err(fx.tri_card("r-quota", &exp).await, S::GONE, "card_expired");
    let arch = fx.card("r-norec", Some("bot-c"), "Arch", Some("opt-1"), 60_000);
    let _ = ok_json(fx.post("/api/rooms/r-norec/archive", json!({})).await);
    assert_err(fx.tri_card("r-norec", &arch).await, S::CONFLICT, ac);
    assert_eq!(fx.calls(), 6);
    fx.finish().await;
}

#[tokio::test]
async fn manual_genui_single_sub_unknown_proposer_abstain_and_owner_guards_e2e() {
    let fx = Fx::start().await;
    let c_id = fx.seed_sub("claude").await;
    fx.seed_quota(&c_id, "claude", Some(10.0));
    let mut ws = fx.ws().await;
    fx.setup_room("bot-g", "claude", &["r-single", "r-off"])
        .await;

    let r_off = fx.send_and_wait("r-off", "PROPOSE_HIGH_STAKES_AUTO").await;
    assert!(card_ev(&r_off).get("triangulation").is_none() && fx.calls() == 1);

    let mc = |p| fx.card("r-single", Some("bot-g"), p, Some("opt-1"), 60_000);
    let cid1 = mc("Single");
    let t1 = &ok_json(fx.tri_card("r-single", &cid1).await)["triangulation"];
    assert!(t1["independence"] == "same_provider" && t1["votes"][1]["source"] == "paraphrase");
    let p_single = fx.log(fx.calls(), "prompt");
    assert!(p_single.contains("skeptical refuter stance"));
    no_leak(&p_single);

    let x_id = fx.seed_sub("codex").await;
    let cid_anon = fx.card("r-single", None, "Anon", Some("opt-1"), 60_000);
    let r_anon = ok_json(fx.tri_card("r-single", &cid_anon).await);
    assert_eq!(r_anon["triangulation"]["independence"], "same_provider");

    let cid_bad = fx.card("r-single", Some("bot-g"), "BadRec", Some("opt-999"), 60_000);
    let nr = "no_proposer_recommendation";
    assert_err(fx.tri_card("r-single", &cid_bad).await, S::BAD_REQUEST, nr);

    let (bf, bnr) = (
        r#"{"blockId":"blk-f","kind":"form","content":{"fields":[{"name":"f"}]}}"#,
        r#"{"blockId":"blk-nr","kind":"choice_list","content":{"options":[{"id":"opt-1","title":"A"}]}}"#,
    );
    let mut ws_buf = VecDeque::new();
    for (bid, kind, raw, code) in [
        ("blk-f", "form", bf, "invalid_genui_block"),
        ("blk-nr", "choice_list", bnr, nr),
    ] {
        assert_eq!(
            fx.post("/api/bots/bot-g/genui", pj(raw)).await.0,
            S::CREATED
        );
        let cw = next_ws(&mut ws, &mut ws_buf, "bot.genui_block").await;
        check_genui_ws(&cw, "bot-g", bid, kind, None, None, None);
        assert_err(fx.tri_genui("bot-g", bid).await, S::BAD_REQUEST, code);
    }

    let rec = r#"{"options":[{"id":"opt-1","title":"A"},{"id":"opt-2","title":"B"}],"recommendation":{"optionId":"opt-1","reason":"SECRET_PROPOSER_ANCHOR_XYZ","evidence":[{"kind":"file_line","path":"src/target.rs","line":2}]}}"#;
    let b1 = format!(
        r#"{{"blockId":"blk-n","kind":"choice_list","title":"Nested","projectId":"proj-dc2","content":{{"payload":{rec}}}}}"#
    );
    let b2 = format!(
        r#"{{"blockId":"blk-null","kind":"choice_list","title":"NullT","subtitle":"NullS","content":null,"projectId":"proj-dc2","payload":{rec}}}"#
    );
    let b3 = format!(
        r#"{{"blockId":"blk-meta","kind":"choice_list","subtitle":"MetaS","content":{{"title":"MetaT"}},"projectId":"proj-dc2","payload":{rec}}}"#
    );
    let p_n = "/content/payload/triangulation/outcome";
    for (bid, body, exp_t, exp_s, ptr) in [
        ("blk-n", b1, "Nested", None, p_n),
        (
            "blk-null",
            b2,
            "NullT",
            Some("NullS"),
            "/triangulation/outcome",
        ),
        (
            "blk-meta",
            b3,
            "MetaT",
            Some("MetaS"),
            "/payload/triangulation/outcome",
        ),
    ] {
        let st = fx.post("/api/bots/bot-g/genui", pj(&body)).await.0;
        assert_eq!(st, S::CREATED);
        let cw = next_ws(&mut ws, &mut ws_buf, "bot.genui_block").await;
        check_genui_ws(&cw, "bot-g", bid, "choice_list", Some(exp_t), exp_s, None);
        let g_ok = ok_json(fx.tri_genui("bot-g", bid).await);
        let gt = &g_ok["triangulation"];
        assert!(gt["independence"] == "cross_provider" && gt["outcome"] == "split");
        assert!(gt["votes"][1]["source"] == "provider:codex");
        no_leak(&fx.log(fx.calls(), "prompt"));
        if bid == "blk-n" {
            assert!(g_ok["block"].pointer(ptr).and_then(Value::as_str) == Some("split"));
            let g_get = ok_json(fx.get("/api/bots/bot-g/genui/blk-n").await);
            assert!(g_get.pointer(ptr).and_then(Value::as_str) == Some("split"));
        }
        let w = next_ws(&mut ws, &mut ws_buf, "bot.genui_block").await;
        let wp = ptr.strip_prefix("/content").unwrap_or(ptr);
        check_genui_ws(
            &w,
            "bot-g",
            bid,
            "choice_list",
            Some(exp_t),
            exp_s,
            Some((wp, "split")),
        );
    }

    fx.set_mode("fail");
    let at = &ok_json(fx.tri_genui("bot-g", "blk-n").await)["triangulation"];
    assert!(at["outcome"] == "abstain" && vlen(at) == Some(1));

    let sub = json!({ "values": { "choice": "opt-1" } });
    assert_eq!(
        fx.post("/api/bots/bot-g/genui/blk-n/submit", sub).await.0,
        S::CREATED
    );
    let bs = "block_already_submitted";
    assert_err(fx.tri_genui("bot-g", "blk-n").await, S::CONFLICT, bs);

    let (db, b2, b3, b4) = (
        Arc::new(fx.db()),
        Arc::default(),
        Arc::default(),
        Arc::default(),
    );
    let (md, hs) = (
        ModelDiscoveryCache::new(None),
        HostRuntimeState::new(HostMode::Normal),
    );
    let (ing, dir) = (IngressMode::Local, fx.root.join("data"));
    let ctx = Batch3Context {
        model_discovery: &md,
        db: &db,
        b2: &b2,
        state: &b3,
        realtime: &b4,
        data_dir: &dir,
        host_state: &hs,
        ingress_mode: &ing,
        actor: "channel:external",
        install_token: "t",
        version: "0.1.0",
        port: 0,
        csp_host: None,
        skip_csp: true,
        bearer_token: None,
        raw_query: None,
        body: b"{}",
    };
    let r_f = handle_room_card_triangulate("r-single", &cid1, &ctx.as_triangulation()).await;
    let g_f = handle_bot_genui_triangulate("bot-g", "blk-n", &ctx.as_triangulation()).await;
    let oc = "subscription_owner_only_required";
    assert_err(resp_parts(r_f).await, S::FORBIDDEN, oc);
    assert_err(resp_parts(g_f).await, S::FORBIDDEN, oc);

    fx.set_mode("split");
    let dis = json!({ "enabled": false });
    fx.db().update_provider_account(&x_id, &dis).expect("dis");
    let _g = fx.seed_sub("agy").await;
    let cid_mcp = mc("Evaluate https://example.com/spec");
    let agy_blocked = &ok_json(fx.tri_card("r-single", &cid_mcp).await)["triangulation"];
    assert!(
        !fx.log(fx.calls(), "argv").contains("acp"),
        "agy ACP binary must never be spawned when agy read-only is blocked"
    );
    assert_eq!(agy_blocked["independence"], "same_provider");
    assert!(
        !agy_blocked["votes"]
            .as_array()
            .expect("votes")
            .iter()
            .any(|v| v["source"] == "provider:agy"),
        "agy must never run read-only triangulation second vote: {agy_blocked}"
    );
    let enable = json!({ "enabled": true });
    fx.db()
        .update_provider_account(&x_id, &enable)
        .expect("re-enable codex");
    let cid_mcp_codex = mc("Evaluate https://example.com/spec");
    let mt = &ok_json(fx.tri_card("r-single", &cid_mcp_codex).await)["triangulation"];
    assert!(mt["independence"] == "cross_provider" && mt["outcome"] == "split");
    assert!(mt["votes"][1]["source"] == "provider:codex" && mt["votes"][1]["optionId"] == "opt-2");
    assert!(mt["evidenceCheck"]["verified"] == json!(["file:src/target.rs:2"]));
    no_leak(&fx.log(fx.calls(), "prompt"));

    let cid_tag = mc("CODEX_TAG_ONLY_BAD");
    let tt = &ok_json(fx.tri_card("r-single", &cid_tag).await)["triangulation"];
    assert!(tt["outcome"] == "abstain" && vlen(tt) == Some(1));
    fx.finish().await;

    let off = std::env::temp_dir().join(format!("af-dc2-boff-{}", uuid::Uuid::new_v4()));
    let (data, lock, tok) = (off.join("data"), off.join("lock"), off.join("token.txt"));
    let _ = (fs::create_dir_all(&data), fs::create_dir_all(&lock));
    fs::write(&tok, format!("{TOKEN}\n")).expect("tok");
    fs::set_permissions(&tok, fs::Permissions::from_mode(0o600)).expect("chmod");
    fn ps(p: &Path) -> &str {
        p.to_str().expect("p")
    }
    let mig = af_desk_db::test_support::migrations_dir();
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("AFDESK_MIGRATIONS_DIR", mig)
        .env("AFDESK_B_OFF", "1");
    cmd.args(["--host", "127.0.0.1", "--port", "0", "--token-file"]);
    cmd.args([ps(&tok), "--lock-home", ps(&lock), "--data-dir", ps(&data)]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().expect("sp");
    let mut line = String::new();
    let out = child.stdout.take().expect("o");
    BufReader::new(out).read_line(&mut line).expect("ready");
    let port = pj(line.trim())["port"].as_u64().expect("port") as u16;
    for p in ["/api/bots/rooms/r1/cards/c1", "/api/bots/b1/genui/g1"] {
        let u = format!("{p}/triangulate");
        let r = http_call(port, Method::POST, &u, Some(json!({}))).await;
        assert_err(r, S::SERVICE_UNAVAILABLE, "triangulation_disabled");
    }
    let _ = (child.kill(), child.wait(), fs::remove_dir_all(off));
}
