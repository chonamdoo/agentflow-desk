#![forbid(unsafe_code)]

use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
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
    server::{RunningServer, spawn_server},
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

async fn resp_parts<B>(resp: hyper::Response<B>) -> (S, Value)
where
    B: hyper::body::Body,
    B::Error: std::fmt::Debug,
{
    let st = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    let v = serde_json::from_slice(&raw).unwrap_or_else(|_| json!({}));
    (st, v)
}

fn no_leak(prompt: &str) {
    assert!(!prompt.contains("SECRET_PROPOSER_ANCHOR_XYZ"), "{prompt}");
    assert!(!prompt.contains("PROPOSER_UNV_LEAK_XYZ"), "{prompt}");
}

fn vlen(tri: &Value) -> Option<usize> {
    tri["votes"].as_array().map(Vec::len)
}

fn card_ev(room: &Value) -> Value {
    pj(room["ownerCards"][0]["evidenceJson"].as_str().expect("ev"))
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
        let target = repo.join("src/target.rs");
        fs::write(target, "fn a() {}\nfn b() {}\nfn c() {}\n").expect("src");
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
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server(cfg, None).await.expect("spawn");
        let cli = root.join("fake-tri-cli.sh");
        write_fake_cli(&cli);
        srv.set_test_provider_bin(Some(cli));
        let fx = Self { srv, root };
        let p = json!({ "id": "proj-dc2", "name": "DC2", "path": repo.display().to_string() });
        fx.db().create_project(&p).expect("project");
        fx
    }

    fn db(&self) -> DeskDb {
        let p = self.root.join("data/agentflow.db");
        DeskDb::open(&p, Some(&af_desk_db::test_support::migrations_dir())).expect("db")
    }

    fn seed_sub(&self, provider: &str) -> String {
        let b = json!({ "providerKind": provider, "label": provider, "authMode": "subscription_cli", "enabled": true });
        let acc = self.db().create_provider_account(&b).expect("acc");
        acc["id"].as_str().expect("id").into()
    }

    fn seed_quota(&self, acc: &str, provider: &str, used_percent: Option<f64>) {
        let now = chrono::Utc::now();
        let row = RecordRateLimitWindowInput {
            account_id: acc.into(),
            provider: provider.into(),
            window_id: "5h".into(),
            status: "active".into(),
            used_percent,
            resets_at: Some((now + chrono::Duration::hours(2)).to_rfc3339()),
            observed_at: Some(now.to_rfc3339()),
            session_id: None,
        };
        self.db().upsert_rate_limit_window(row).expect("quota");
    }

    fn set_mode(&self, mode: &str) {
        fs::write(self.root.join("vote_mode"), format!("{mode}\n")).expect("mode");
    }

    fn calls(&self) -> u32 {
        let raw = fs::read_to_string(self.root.join("count")).unwrap_or_default();
        raw.trim().parse().unwrap_or(0)
    }

    fn log(&self, n: u32, ext: &str) -> String {
        fs::read_to_string(self.root.join(format!("call-{n}.{ext}"))).unwrap_or_default()
    }

    async fn post(&self, path: &str, body: Value) -> (S, Value) {
        http_call(self.srv.port(), Method::POST, path, Some(body)).await
    }

    async fn get(&self, path: &str) -> (S, Value) {
        http_call(self.srv.port(), Method::GET, path, None).await
    }

    async fn setup_room(&self, bot: &str, harness: &str, rooms: &[&str]) {
        let b = json!({ "botId": bot, "slug": bot, "displayName": bot, "role": "architect", "agentHarness": harness });
        assert_eq!(self.post("/api/bots", b).await.0, S::CREATED);
        for &rid in rooms {
            let r = json!({ "roomId": rid, "name": rid, "mode": "coordinator", "coordinatorBotId": bot, "memberBotIds": [bot] });
            assert_eq!(self.post("/api/bots/rooms", r).await.0, S::CREATED);
        }
    }

    async fn send_and_wait(&self, rid: &str, msg: &str) -> Value {
        let p = format!("/api/rooms/{rid}/messages");
        let _ = ok_json(self.post(&p, json!({ "content": msg })).await);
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

    fn card(
        &self,
        rid: &str,
        bot: Option<&str>,
        prompt: &str,
        rec: Option<&str>,
        ttl: i64,
    ) -> String {
        let opts = r#"[{"optionId":"opt-1","actionKind":"dismiss","label":"Opt 1","params":{"projectId":"proj-dc2"}},{"optionId":"opt-2","actionKind":"dismiss","label":"Opt 2","params":{"projectId":"proj-dc2"}}]"#;
        let ev = rec.map(|o| {
            format!(
                r#"{{"recommendation":{{"optionId":"{o}","reason":"SECRET_PROPOSER_ANCHOR_XYZ","evidence":[{{"kind":"file_line","path":"src/target.rs","line":2}}]}},"unverified":[{{"text":"PROPOSER_UNV_LEAK_XYZ","field":"recommendation","origin":"host"}}]}}"#
            )
        });
        let ins = RoomActionProposalInsert {
            reason: prompt.into(),
            prompt: Some(prompt.into()),
            options_json: opts.into(),
            evidence_json: ev,
            expires_at: Some(af_desk_db::write::now_millis() + ttl),
        };
        let c = self
            .db()
            .create_p4_room_action_proposal_card(rid, None, bot, &ins)
            .expect("card");
        c["cardId"].as_str().expect("cid").into()
    }

    fn open_card(&self, rid: &str, bot: Option<&str>, prompt: &str, rec: &str) -> String {
        self.card(rid, bot, prompt, Some(rec), 60_000)
    }

    async fn tri_card(&self, rid: &str, cid: &str) -> (S, Value) {
        let p = format!("/api/bots/rooms/{rid}/cards/{cid}/triangulate");
        self.post(&p, json!({})).await
    }

    async fn tri_genui(&self, bot: &str, bid: &str) -> (S, Value) {
        let p = format!("/api/bots/{bot}/genui/{bid}/triangulate");
        self.post(&p, json!({})).await
    }

    async fn ws(&self) -> WsConn {
        let url = format!("{}/ws", self.srv.url().replacen("http", "ws", 1));
        let mut req = url.into_client_request().expect("ws req");
        let hdr = format!("Bearer {TOKEN}").parse().expect("hdr");
        req.headers_mut().insert("authorization", hdr);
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
    let stream = TcpStream::connect(("127.0.0.1", port)).await.expect("tcp");
    let io = TokioIo::new(stream);
    let (mut tx, conn) = hyper::client::conn::http1::handshake(io).await.expect("h1");
    tokio::spawn(conn);
    let payload = body.map(|v| Bytes::from(v.to_string())).unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(payload))
        .expect("req");
    resp_parts(tx.send_request(req).await.expect("resp")).await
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
        r#"#!/bin/sh
set -eu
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
emit_vote() {
  case "$mode" in
    fail) exit 1 ;;
    agree) printf '<triangulation_vote>{"optionId":"opt-1","reason":"Confirms opt-1","evidenceRefs":["file:src/target.rs:2"]}</triangulation_vote>' ;;
    *) printf '<triangulation_vote>{"optionId":"opt-2","reason":"Prefers opt-2","evidenceRefs":["file:src/target.rs:2"]}</triangulation_vote>' ;;
  esac
}
if [ "$provider" = "claude" ]; then
  case "$prompt" in
    *"PROPOSE_HIGH_STAKES_AUTO"*)
      printf '%s\n' '{"session_id":"c-prop","result":"Proposing.\n<action_proposal>{\"reason\":\"Ship\",\"prompt\":\"Select rollout\",\"options\":[{\"optionId\":\"opt-1\",\"actionKind\":\"start_coding_new_branch\",\"label\":\"Branch\",\"params\":{\"projectId\":\"proj-dc2\"},\"pros\":[{\"text\":\"Scoped\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/target.rs\",\"line\":2}]}]},{\"optionId\":\"opt-2\",\"actionKind\":\"dismiss\",\"label\":\"Hold\",\"params\":{\"projectId\":\"proj-dc2\"}}],\"recommendation\":{\"optionId\":\"opt-1\",\"reason\":\"SECRET_PROPOSER_ANCHOR_XYZ\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/target.rs\",\"line\":2}]},\"unverified\":[{\"text\":\"PROPOSER_UNV_LEAK_XYZ\",\"field\":\"recommendation\"}]}</action_proposal>\n<room_control action=\"complete\"/>"}' ;;
    *"PROPOSE_LOW_STAKES_AUTO"*)
      printf '%s\n' '{"session_id":"c-low","result":"Low.\n<action_proposal>{\"reason\":\"Save\",\"prompt\":\"Save notes\",\"options\":[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"Save\",\"params\":{\"projectId\":\"proj-dc2\"}},{\"optionId\":\"opt-2\",\"actionKind\":\"dismiss\",\"label\":\"Hold\"}],\"recommendation\":{\"optionId\":\"opt-1\",\"reason\":\"SECRET_PROPOSER_ANCHOR_XYZ\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/target.rs\",\"line\":2}]}}</action_proposal>\n<room_control action=\"complete\"/>"}' ;;
    *"PROPOSE_NO_REC_AUTO"*)
      printf '%s\n' '{"session_id":"c-nr","result":"No rec.\n<action_proposal>{\"reason\":\"No rec\",\"prompt\":\"Pick\",\"options\":[{\"optionId\":\"opt-1\",\"actionKind\":\"start_coding_new_branch\",\"label\":\"Start\",\"params\":{\"projectId\":\"proj-dc2\"}},{\"optionId\":\"opt-2\",\"actionKind\":\"dismiss\",\"label\":\"Hold\"}]}</action_proposal>\n<room_control action=\"complete\"/>"}' ;;
    *)
      txt=$(emit_vote) ; esc=$(printf '%s' "$txt" | sed 's/\\/\\\\/g; s/"/\\"/g')
      printf '{"session_id":"c-v-%s","result":"%s"}\n' "$count" "$esc" ;;
  esac
elif [ "$provider" = "codex" ]; then
  txt=$(emit_vote) ; esc=$(printf '%s' "$txt" | sed 's/\\/\\\\/g; s/"/\\"/g')
  printf '{"thread_id":"x-v-%s","last_agent_message":"%s"}\n' "$count" "$esc"
else
  url='' ; auth=''
  mcp() {
    printf 'Authorization: %s\n' "$auth" | curl -q --noproxy '*' -sS -X POST "$url" -H @- -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' -H 'MCP-Protocol-Version: 2025-06-18' --data-binary "$1"
  }
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{\"mcpCapabilities\":{\"http\":true}}}}" ;;
      *'"method":"session/new"'*)
        url=$(printf '%s' "$line" | sed -n 's/.*"url":"\([^"]*\)".*/\1/p')
        auth=$(printf '%s' "$line" | sed -n 's/.*"value":"\(Bearer [^"]*\)".*/\1/p')
        printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"agy-$count\",\"modes\":{\"availableModes\":[{\"id\":\"default\"},{\"id\":\"plan\"}]}}}" ;;
      *'"method":"session/set_mode"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"modeId\":\"plan\"}}" ;;
      *'"method":"session/set_config_option"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"configOptions\":[{\"id\":\"mode\",\"currentValue\":\"plan\"}]}}" ;;
      *'"method":"session/set_model"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}" ;;
      *'"method":"session/prompt"'*)
        printf '%s' "$line" > "$root/call-$count.prompt" ; reply="AGY_DONE"
        case "$line" in
          *'AGY_TAG_ONLY_BAD'*) reply='<triangulation_vote>{\"optionId\":\"opt-1\",\"reason\":\"Forbidden raw tag\",\"evidenceRefs\":[]}</triangulation_vote>' ;;
          *)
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
fi
"#,
    )
    .expect("write fake cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

#[tokio::test]
async fn room_auto_triangulation_split_quota_fail_closed_and_proposer_non_voting_e2e() {
    let fx = Fx::start().await;
    let (_c, x) = (fx.seed_sub("claude"), fx.seed_sub("codex"));
    fx.seed_quota(&x, "codex", Some(30.0));
    let mut ws = fx.ws().await;
    let rooms = ["r-auto", "r-low", "r-norec", "r-quota"];
    fx.setup_room("bot-c", "claude", &rooms).await;

    let hi = json!({ "content": "PROPOSE_HIGH_STAKES_AUTO" });
    let _ = ok_json(fx.post("/api/rooms/r-auto/messages", hi).await);
    let ev = wait_ws(&mut ws, "room.card_updated").await;
    assert_eq!(ev["payload"]["card"]["status"], "pending");
    let t = &pj(ev["payload"]["card"]["evidenceJson"].as_str().expect("ev"))["triangulation"];
    assert_eq!(t["mode"], "auto");
    assert_eq!(t["independence"], "cross_provider");
    assert_eq!(t["outcome"], "split");
    assert_eq!(vlen(t), Some(2));
    assert_eq!(t["votes"][0]["source"], "proposer");
    assert_eq!(t["votes"][1]["source"], "provider:codex");
    let verified = json!(["file:src/target.rs:2"]);
    assert_eq!(t["evidenceCheck"]["verified"], verified);
    assert_eq!((fx.calls(), fx.log(2, "provider").as_str()), (2, "codex"));
    no_leak(&fx.log(2, "prompt"));

    let r_low = fx.send_and_wait("r-low", "PROPOSE_LOW_STAKES_AUTO").await;
    assert!(card_ev(&r_low).get("triangulation").is_none());
    assert_eq!(fx.calls(), 3);

    let r_nr = fx.send_and_wait("r-norec", "PROPOSE_NO_REC_AUTO").await;
    let nr_cid = r_nr["ownerCards"][0]["cardId"].as_str().expect("cid");
    let r = fx.tri_card("r-norec", nr_cid).await;
    assert_err(r, S::BAD_REQUEST, "no_proposer_recommendation");
    assert_eq!(fx.calls(), 4);

    fx.seed_quota(&x, "codex", Some(90.0));
    let r_q = fx
        .send_and_wait("r-quota", "PROPOSE_HIGH_STAKES_AUTO")
        .await;
    let q_cid = r_q["ownerCards"][0]["cardId"].as_str().expect("cid");
    assert!(card_ev(&r_q).get("triangulation").is_none());
    assert_eq!(fx.calls(), 5);

    fx.set_mode("agree");
    let mt = &ok_json(fx.tri_card("r-quota", q_cid).await)["triangulation"];
    assert_eq!(
        (&mt["mode"], &mt["outcome"], fx.calls()),
        (&json!("manual"), &json!("agree"), 6)
    );

    let cmt = format!("/api/bots/rooms/r-quota/cards/{q_cid}/commit");
    let _ = ok_json(
        fx.post(
            &cmt,
            json!({ "actionKind": "dismiss", "optionId": "opt-2" }),
        )
        .await,
    );
    let r_set = fx.tri_card("r-quota", q_cid).await;
    assert_err(r_set, S::CONFLICT, "card_already_settled");
    let exp = fx.card("r-quota", Some("bot-c"), "Exp", Some("opt-1"), -5_000);
    assert_err(fx.tri_card("r-quota", &exp).await, S::GONE, "card_expired");
    let arch = fx.open_card("r-norec", Some("bot-c"), "Arch", "opt-1");
    let _ = ok_json(fx.post("/api/rooms/r-norec/archive", json!({})).await);
    let ar = fx.tri_card("r-norec", &arch).await;
    assert_err(ar, S::CONFLICT, "room_archived");
    assert_eq!(fx.calls(), 6);
    fx.finish().await;
}

#[tokio::test]
async fn manual_genui_single_sub_unknown_proposer_abstain_and_owner_guards_e2e() {
    let fx = Fx::start().await;
    let c_id = fx.seed_sub("claude");
    fx.seed_quota(&c_id, "claude", Some(10.0));
    let mut ws = fx.ws().await;
    let rooms = ["r-single", "r-off"];
    fx.setup_room("bot-g", "claude", &rooms).await;

    let r_off = fx.send_and_wait("r-off", "PROPOSE_HIGH_STAKES_AUTO").await;
    assert!(card_ev(&r_off).get("triangulation").is_none());
    assert_eq!(fx.calls(), 1);

    let cid1 = fx.open_card("r-single", Some("bot-g"), "Single", "opt-1");
    let t1 = &ok_json(fx.tri_card("r-single", &cid1).await)["triangulation"];
    assert_eq!(t1["independence"], "same_provider");
    assert_eq!(t1["votes"][1]["source"], "paraphrase");
    let p_single = fx.log(fx.calls(), "prompt");
    assert!(p_single.contains("skeptical refuter stance"));
    no_leak(&p_single);

    let x_id = fx.seed_sub("codex");
    let cid_anon = fx.open_card("r-single", None, "Anon", "opt-1");
    let r_anon = ok_json(fx.tri_card("r-single", &cid_anon).await);
    assert_eq!(r_anon["triangulation"]["independence"], "same_provider");

    let cid_bad = fx.open_card("r-single", Some("bot-g"), "BadRec", "opt-999");
    let br = fx.tri_card("r-single", &cid_bad).await;
    assert_err(br, S::BAD_REQUEST, "no_proposer_recommendation");

    let bf = r#"{"blockId":"blk-f","kind":"form","content":{"fields":[{"name":"f"}]}}"#;
    let bnr = r#"{"blockId":"blk-nr","kind":"choice_list","content":{"options":[{"id":"opt-1","title":"A"}]}}"#;
    for (bid, raw, code) in [
        ("blk-f", bf, "invalid_genui_block"),
        ("blk-nr", bnr, "no_proposer_recommendation"),
    ] {
        assert_eq!(
            fx.post("/api/bots/bot-g/genui", pj(raw)).await.0,
            S::CREATED
        );
        assert_err(fx.tri_genui("bot-g", bid).await, S::BAD_REQUEST, code);
    }

    let nested = pj(
        r#"{"blockId":"blk-n","kind":"choice_list","title":"Nested","projectId":"proj-dc2","content":{"payload":{"options":[{"id":"opt-1","title":"A"},{"id":"opt-2","title":"B"}],"recommendation":{"optionId":"opt-1","reason":"SECRET_PROPOSER_ANCHOR_XYZ","evidence":[{"kind":"file_line","path":"src/target.rs","line":2}]}}}}"#,
    );
    assert_eq!(fx.post("/api/bots/bot-g/genui", nested).await.0, S::CREATED);
    let g_ok = ok_json(fx.tri_genui("bot-g", "blk-n").await);
    let gt = &g_ok["triangulation"];
    assert_eq!(gt["independence"], "cross_provider");
    assert_eq!(gt["votes"][1]["source"], "provider:codex");
    assert_eq!(
        g_ok["block"]["content"]["payload"]["triangulation"]["outcome"],
        "split"
    );
    no_leak(&fx.log(fx.calls(), "prompt"));
    let g_get = ok_json(fx.get("/api/bots/bot-g/genui/blk-n").await);
    assert_eq!(
        g_get["content"]["payload"]["triangulation"]["outcome"],
        "split"
    );
    let g_ws = wait_ws(&mut ws, "bot.genui_block").await;
    let wc = &g_ws["payload"]["content"];
    assert_eq!(wc["kind"], "choice_list");
    assert_eq!(wc["title"], "Nested");
    assert_eq!(wc["payload"]["triangulation"]["outcome"], "split");

    fx.set_mode("fail");
    let at = &ok_json(fx.tri_genui("bot-g", "blk-n").await)["triangulation"];
    assert_eq!((&at["outcome"], vlen(at)), (&json!("abstain"), Some(1)));

    let sub = json!({ "values": { "choice": "opt-1" } });
    let sc = fx.post("/api/bots/bot-g/genui/blk-n/submit", sub).await;
    assert_eq!(sc.0, S::CREATED);
    assert_err(
        fx.tri_genui("bot-g", "blk-n").await,
        S::CONFLICT,
        "block_already_submitted",
    );

    let (db, b2, b3, b4) = (
        Arc::new(fx.db()),
        Arc::default(),
        Arc::default(),
        Arc::default(),
    );
    let (md, host) = (
        ModelDiscoveryCache::new(None),
        HostRuntimeState::new(HostMode::Normal),
    );
    let (ingress, dir) = (IngressMode::Local, fx.root.join("data"));
    let ctx = Batch3Context {
        model_discovery: &md,
        db: &db,
        b2: &b2,
        state: &b3,
        realtime: &b4,
        data_dir: &dir,
        host_state: &host,
        ingress_mode: &ingress,
        actor: "channel:external",
        install_token: "t",
        version: "0.1.0",
        port: 0,
        csp_host: None,
        skip_csp: true,
        raw_query: None,
        body: b"{}",
    };
    let rf = resp_parts(handle_room_card_triangulate("r-single", &cid1, &ctx).await).await;
    let gf = resp_parts(handle_bot_genui_triangulate("bot-g", "blk-n", &ctx).await).await;
    assert_err(rf, S::FORBIDDEN, "subscription_owner_only_required");
    assert_err(gf, S::FORBIDDEN, "subscription_owner_only_required");

    fx.set_mode("split");
    let dis = json!({ "enabled": false });
    fx.db()
        .update_provider_account(&x_id, &dis)
        .expect("disable");
    let _g = fx.seed_sub("agy");
    let cid_mcp = fx.open_card("r-single", Some("bot-g"), "Evaluate MCP vote", "opt-1");
    let mt = &ok_json(fx.tri_card("r-single", &cid_mcp).await)["triangulation"];
    assert_eq!(mt["independence"], "cross_provider");
    assert_eq!(mt["outcome"], "split");
    assert_eq!(mt["votes"][1]["source"], "provider:agy");
    assert_eq!(mt["votes"][1]["optionId"], "opt-2");
    assert_eq!(
        mt["evidenceCheck"]["verified"],
        json!(["file:src/target.rs:2"])
    );
    no_leak(&fx.log(fx.calls(), "prompt"));

    let cid_tag = fx.open_card("r-single", Some("bot-g"), "AGY_TAG_ONLY_BAD", "opt-1");
    let tt = &ok_json(fx.tri_card("r-single", &cid_tag).await)["triangulation"];
    assert_eq!((&tt["outcome"], vlen(tt)), (&json!("abstain"), Some(1)));
    fx.finish().await;

    let off = std::env::temp_dir().join(format!("af-dc2-boff-{}", uuid::Uuid::new_v4()));
    let (data, lock, tok) = (off.join("data"), off.join("lock"), off.join("token.txt"));
    for d in [&data, &lock] {
        fs::create_dir_all(d).expect("mkdir");
    }
    fs::write(&tok, format!("{TOKEN}\n")).expect("tok");
    fs::set_permissions(&tok, fs::Permissions::from_mode(0o600)).expect("chmod");
    let mig = af_desk_db::test_support::migrations_dir();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("AFDESK_MIGRATIONS_DIR", mig)
        .env("AFDESK_B_OFF", "1");
    cmd.args(["--host", "127.0.0.1", "--port", "0"])
        .args(["--token-file", tok.to_str().expect("t")])
        .args(["--lock-home", lock.to_str().expect("l")])
        .args(["--data-dir", data.to_str().expect("d")]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().expect("spawn");
    let mut line = String::new();
    let mut rdr = BufReader::new(child.stdout.take().expect("stdout"));
    assert!(rdr.read_line(&mut line).expect("ready") > 0);
    let port = pj(line.trim())["port"].as_u64().expect("port") as u16;
    let paths = [
        "/api/bots/rooms/r1/cards/c1/triangulate",
        "/api/bots/b1/genui/g1/triangulate",
    ];
    for p in paths {
        let r = http_call(port, Method::POST, p, Some(json!({}))).await;
        assert_err(r, S::SERVICE_UNAVAILABLE, "triangulation_disabled");
    }
    let _ = (child.kill(), child.wait(), fs::remove_dir_all(off));
}
