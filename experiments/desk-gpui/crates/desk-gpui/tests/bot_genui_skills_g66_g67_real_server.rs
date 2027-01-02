use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{BotSkillItem, CreateBotRequest, DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Context, Entity, EntityInputHandler,
    IntoElement, Keystroke, Modifiers, ParentElement, Render, Styled, Window, WindowBounds,
    WindowOptions, div, point, px, size,
};
use serde_json::{Value, json};

use crate::bots_pane::{BotListItemView, BotsPane, BotsPaneCallbacks};
use crate::theme::ThemeMode;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct JourneyRoot {
    pane: Entity<BotsPane>,
}

impl Render for JourneyRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(960.0))
            .h(px(760.0))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(self.pane.clone())
    }
}

fn keystroke(key: &str) -> Keystroke {
    Keystroke {
        modifiers: Modifiers::default(),
        key: key.to_string(),
        key_char: None,
    }
}

const DC4_CARD_REPLY: &str = "선택지를 비교했습니다.\n\n```a2ui\n{\"kind\":\"choice_list\",\"title\":\"배포 방식 선택\",\"options\":[{\"id\":\"opt-1\",\"title\":\"안 A\"},{\"id\":\"opt-2\",\"title\":\"안 B\"}]}\n```\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dc4Expect {
    NoCard,
    Card,
    EvidenceCard,
}

const DC4_EVIDENCE_REPLY: &str = "근거가 있는 선택지입니다.\n\n```a2ui\n{\"kind\":\"choice_list\",\"title\":\"구현 방식 선택\",\"options\":[{\"id\":\"a\",\"title\":\"안 A\",\"pros\":[{\"text\":\"빠름\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/m.rs\",\"line\":10}]}]},{\"id\":\"b\",\"title\":\"안 B\"}]}\n```\n";

const DC4_COMPOSED_REPLY: &str = "메모를 남겨 주세요.\n\n<a2ui>\n$/memo = \"좋아요\"\nroot = Card(Column([Text(\"메모 남기기\", \"h2\"), TextField(\"메모\", $/memo), Divider(), Button(Text(\"보내기\"), action=Event(\"card.reply\"))]))\n</a2ui>\n";

const DC4_REFUSED_REPLY: &str =
    "탭으로 정리했어요.\n\n<a2ui>\nroot = Card(Tabs([Text(\"첫 탭\")]))\n</a2ui>\n";

const DC4_HOST_BLOCK_ID: &str = "dc4-host-blk";

const DC4_CASES: &[(&str, &str, Dc4Expect)] = &[
    (
        "R1_PLAIN",
        "설명 요청에 답합니다.\n\n두 번째 문단도 일반 산문입니다.",
        Dc4Expect::NoCard,
    ),
    (
        "R1_NUMBERED",
        "절차는 다음과 같습니다.\n\n1. 설정을 연다\n2. 값을 바꾼다\n3. 저장한다\n\nA 또는 B를 쓰면 됩니다.",
        Dc4Expect::NoCard,
    ),
    (
        "R1_THANKS",
        "천만에요. 필요하면 다시 불러 주세요.",
        Dc4Expect::NoCard,
    ),
    ("R1_CLOSING", "수고하셨습니다.", Dc4Expect::NoCard),
    ("R1_REAL_CARD", DC4_CARD_REPLY, Dc4Expect::Card),
    ("R2_COMPOSED_CARD", DC4_COMPOSED_REPLY, Dc4Expect::Card),
    ("R2_REFUSED_CARD", DC4_REFUSED_REPLY, Dc4Expect::Card),
    (
        "R1_EVIDENCE_CARD",
        DC4_EVIDENCE_REPLY,
        Dc4Expect::EvidenceCard,
    ),
];

fn write_fake_codex_and_af(bin_dir: &Path, data_dir: &Path, prompt_log: &Path) -> PathBuf {
    std::fs::create_dir_all(bin_dir).expect("bin_dir");
    let af_bin = bin_dir.join("af");
    let codex_bin = bin_dir.join("codex");
    let data_dir_str = data_dir.display().to_string();
    std::fs::write(
        &af_bin,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"state-root\" ]; then printf '{{\"resolved\":\"{data_dir_str}\"}}\\n'; exit 0; fi\nif [ \"$1\" = \"host\" ] && [ \"$2\" = \"id\" ]; then printf '0190a1b2-c3d4-7e5f-8a9b-0000000000aa\\n'; exit 0; fi\nexit 0\n"
        ),
    )
    .expect("write af");
    std::fs::set_permissions(&af_bin, std::fs::Permissions::from_mode(0o755)).expect("chmod af");
    let mut reply_cases = String::from("case \"$last\" in\n");
    for (marker, reply, _) in DC4_CASES {
        let reply_file = bin_dir.join(format!("reply-{marker}.jsonl"));
        let event = json!({
            "type": "item.completed",
            "item": { "id": "m1", "type": "agent_message", "text": reply }
        });
        std::fs::write(&reply_file, format!("{event}\n")).expect("write reply");
        reply_cases.push_str(&format!(
            "*{marker}*) cat \"{}\"; exit 0;;\n",
            reply_file.display()
        ));
    }
    reply_cases.push_str("esac\n");
    std::fs::write(
        &codex_bin,
        format!(
            "#!/bin/sh\nset -eu\nlast=$(cat)\nprintf '%s\\n---TURN---\\n' \"$last\" >> \"{}\"\nprintf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"gpui-real-thread\"}}'\n{reply_cases}printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"GPUI 실서버 턴 완료\"}}}}'\n",
            prompt_log.display()
        ),
    )
    .expect("write codex");
    std::fs::set_permissions(&codex_bin, std::fs::Permissions::from_mode(0o755))
        .expect("chmod codex");
    std::fs::write(
        data_dir.join("tools.lock.json"),
        json!({
            "schema": 1,
            "af": { "path": af_bin.display().to_string() },
            "providers": {
                "codex": { "path": codex_bin.display().to_string() }
            }
        })
        .to_string(),
    )
    .expect("write tools.lock.json");
    af_bin
}

struct Dc4Conversation {
    marker: &'static str,
    expect: Dc4Expect,
    bot_id: String,
    conversation_id: Option<String>,
    messages: Vec<desk_protocol::BotChatMessage>,
    genui_blocks: Vec<desk_protocol::GenUiBlock>,
}

async fn dc4_bot_conversation(
    client: &DeskClient,
    marker: &'static str,
    expected: &str,
    expect: Dc4Expect,
) -> Dc4Conversation {
    let created = client
        .create_bot(&CreateBotRequest {
            slug: format!("gpui-dc4-{}", marker.to_ascii_lowercase().replace('_', "-")),
            display_name: format!("GPUI DC4 {marker}"),
            kind: "specialist".to_string(),
            role: "ops".to_string(),
            autonomy_level: 2,
            write_mode: Some("workspace_write".to_string()),
            ..Default::default()
        })
        .await
        .expect("create dc4 bot");
    client
        .send_bot_message(&created.bot_id, &format!("{marker} 요청입니다"), None)
        .await
        .expect("send_bot_message");
    let page = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let page = client
                .list_bot_messages_page(&created.bot_id, None, None, 40)
                .await
                .expect("list_bot_messages_page");
            if page
                .messages
                .iter()
                .any(|m| m.role == "assistant" && m.content.trim() == expected.trim())
            {
                return page;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("wait assistant reply for {marker}"));
    let genui_blocks = client
        .list_bot_genui(&created.bot_id)
        .await
        .expect("list_bot_genui");
    Dc4Conversation {
        marker,
        expect,
        bot_id: created.bot_id,
        conversation_id: page.conversation_id,
        messages: page.messages,
        genui_blocks,
    }
}

type Dc4Probes = (
    crate::bots_pane::LayoutProbe,
    crate::genui_view::GenUiLayoutProbe,
);

fn dc4_snapshot(probes: &Dc4Probes) -> Vec<(String, gpui::Bounds<gpui::Pixels>)> {
    let layout = probes.0.lock().expect("layout probe");
    let genui = probes.1.lock().expect("genui probe");
    layout
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .chain(genui.iter().map(|(k, v)| (k.clone(), *v)))
        .collect()
}

struct ConversationPage<'a> {
    bot_id: &'a str,
    conversation_id: Option<String>,
    messages: Vec<crate::bots_pane::BotChatMessageView>,
    blocks: Vec<desk_protocol::GenUiBlock>,
}

fn dc4_render_conversation(
    any_win: AnyWindowHandle,
    cx: &mut App,
    pane: &Entity<BotsPane>,
    probes: &Dc4Probes,
    bots: &[BotListItemView],
    ConversationPage {
        bot_id,
        conversation_id,
        messages,
        blocks,
    }: ConversationPage<'_>,
) -> Vec<(String, gpui::Bounds<gpui::Pixels>)> {
    probes.0.lock().expect("layout probe").clear();
    probes.1.lock().expect("genui probe").clear();
    let bots = bots.to_vec();
    let selected = bot_id.to_string();
    any_win
        .update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                p.set_bots(bots, Some(selected.clone()), cx);
                p.apply_bot_messages_page(
                    &selected,
                    crate::bots_pane::BotMessagesPageUpdate {
                        requested_at: Instant::now(),
                        request_generation: None,
                        requested_conversation_id: None,
                        response_conversation_id: conversation_id,
                        before_seq: None,
                        messages,
                        has_more: false,
                        next_before_seq: None,
                    },
                    cx,
                );
                p.set_genui_blocks(&selected, blocks, cx);
            });
            for _ in 0..4 {
                window.draw(cx).clear();
            }
        })
        .expect("render conversation");
    dc4_snapshot(probes)
}

fn start_isolated_server(
    root: &Path,
    data_dir: &Path,
    home_dir: &Path,
    bin_dir: &Path,
    af_bin: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = crate::test_server_bin::af_desk_server_bin();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("lock_dir");
    let migrations_dir = crate::test_server_bin::migrations_dir();
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_dir.to_str().expect("lock_dir"),
            "--data-dir",
            data_dir.to_str().expect("data_dir"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations_dir"),
        ])
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", data_dir)
        .env("AF_DESK_HOME", data_dir)
        .env("AF_BIN", af_bin)
        .env("HOME", home_dir)
        .env("PATH", path_env)
        .env_remove("AGY_HOME")
        .env_remove("AFDESK_TEST_PROVIDER_BIN")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("ready line");
    assert!(n > 0, "server exited before ready");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
    let port = ready["port"].as_u64().expect("ready port");
    std::thread::spawn(move || {
        let mut sink = Vec::new();
        let _ = std::io::Read::read_to_end(&mut reader, &mut sink);
    });
    (format!("http://127.0.0.1:{port}"), ChildGuard(Some(child)))
}

fn http_raw_json(
    base_url: &str,
    method: &str,
    token: &str,
    path: &str,
    body: Option<&Value>,
) -> (u16, Value) {
    let addr = base_url.strip_prefix("http://").expect("http url");
    let mut stream = TcpStream::connect(addr).expect("connect");
    let payload = body
        .map(|v| serde_json::to_vec(v).expect("serialize"))
        .unwrap_or_default();
    let req = if body.is_some() {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        )
    } else {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
        )
    };
    stream.write_all(req.as_bytes()).expect("write header");
    if !payload.is_empty() {
        stream.write_all(&payload).expect("write body");
    }
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("read response");
    let text = String::from_utf8_lossy(&raw);
    let (head, body_str) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let parsed = serde_json::from_str(body_str.trim()).unwrap_or(Value::Null);
    (status, parsed)
}

async fn http_post_json(base_url: &str, token: &str, path: &str, body: Value) -> (u16, Value) {
    http_raw_json(base_url, "POST", token, path, Some(&body))
}

async fn http_get_json(base_url: &str, token: &str, path: &str) -> (u16, Value) {
    http_raw_json(base_url, "GET", token, path, None)
}

fn test_callbacks(dispatched: Arc<Mutex<Vec<(String, String)>>>) -> BotsPaneCallbacks {
    BotsPaneCallbacks {
        on_run_prompt: Arc::new(move |bot_id, prompt| {
            dispatched.lock().expect("lock").push((bot_id, prompt));
        }),
        on_toggle_state: Arc::new(|_, _| {}),
        on_set_approval_mode: Arc::new(|_, _, _| {}),
        on_toggle_estop: Arc::new(|_| {}),
        on_refresh: Arc::new(|| {}),
        on_resync_bot: Arc::new(|_| {}),
        on_open_web_bots: Arc::new(|| {}),
        on_open_confirm: Arc::new(|| {}),
        on_open_new_session: Arc::new(|| {}),
        on_submit_genui: Arc::new(|_, _, _| {}),
        on_set_browser_capabilities: Arc::new(|_, _, _| {}),
        on_resolve_browser_wall: Arc::new(|_, _, _| {}),
        on_open_routine_modal: Arc::new(|_, _| {}),
        on_delete_routine: Arc::new(|_, _| {}),
        on_dry_run_routine: Arc::new(|_, _| {}),
        on_open_workflow_modal: Arc::new(|_, _| {}),
        on_dry_run_workflow: Arc::new(|_, _| {}),
        on_run_workflow: Arc::new(|_, _| {}),
        on_delete_workflow: Arc::new(|_, _| {}),
        on_inspect_workflow_run: Arc::new(|_| {}),
        on_cancel_workflow_run: Arc::new(|_, _| {}),
        on_complete_workflow_handoff: Arc::new(|_, _, _, _| {}),
        on_load_workflow_trial_tools: Arc::new(|_| {}),
        on_create_workflow_trial: Arc::new(|_, _, _| {}),
        on_confirm_workflow_trial: Arc::new(|_, _, _, _| {}),
        on_cancel_workflow_trial: Arc::new(|_, _, _| {}),
        on_adopt_workflow_trial: Arc::new(|_, _, _, _| {}),
        on_delete_workflow_trial: Arc::new(|_, _, _| {}),
        on_upsert_binding: Arc::new(|_, _, _, _| {}),
        on_delete_binding: Arc::new(|_, _| {}),
        on_approve_send_preview: Arc::new(|_| {}),
        on_decide_bot_approval: Arc::new(|_, _| {}),
        on_deny_bot_approval: Arc::new(|_| {}),
        on_update_execution_mode: Arc::new(|_, _| {}),
        on_edit_bot_instructions: Arc::new(|_, _| {}),
        on_update_bot_avatar: Arc::new(|_, _| {}),
        on_update_bot_model: Arc::new(|_, _, _| {}),
        on_delete_bot: Arc::new(|_| {}),
        on_open_connections: Arc::new(|| {}),
        on_approve_qa_request: Arc::new(|_, _| {}),
        on_discard_qa_request: Arc::new(|_| {}),
        on_rerun_qa_job: Arc::new(|_, _| {}),
        on_open_task_qa: Arc::new(|_| {}),
        on_send_room_message: Arc::new(|_, _, _| {}),
        on_advance_room: Arc::new(|_, _| {}),
        on_halt_room: Arc::new(|_| {}),
        on_update_room: Arc::new(|_, _, _| {}),
        on_archive_room: Arc::new(|_| {}),
        on_open_image_preview: Arc::new(|_, _| {}),
        on_open_loopback_url: Arc::new(|_| {}),
    }
}

pub fn run() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-gpui-g66-g67-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let home_dir = root.join("home");
    let bin_dir = root.join("bin");
    let prompt_log = root.join("codex-gpui-prompts.log");
    std::fs::create_dir_all(&data_dir).expect("data_dir");
    std::fs::create_dir_all(&home_dir).expect("home_dir");
    let tmp_guard = std::cell::RefCell::new(Some(TempDirGuard(root.clone())));
    let af_bin = write_fake_codex_and_af(&bin_dir, &data_dir, &prompt_log);
    let token = "gpui-g66-g67-token-0123456789abcdef";
    let (base_url, server_guard) =
        start_isolated_server(&root, &data_dir, &home_dir, &bin_dir, &af_bin, token);
    let server_guard_slot = std::cell::RefCell::new(Some(server_guard));

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio rt");

    let (bot, skills, dc4_convs, dc4_bots, host_block) = rt.block_on(async {
        let client = DeskClient::new(DeskConfig::new(base_url.clone(), token).expect("cfg"))
            .expect("client");
        let (st, acc) = http_post_json(
            &base_url,
            token,
            "/api/provider-accounts",
            json!({
                "id": "acc-gpui-codex",
                "providerKind": "codex",
                "label": "GPUI Codex",
                "authMode": "subscription_cli",
                "defaultModel": "gpt-5.4"
            }),
        )
        .await;
        assert_eq!(st, 201, "{acc}");

        let created = client
            .create_bot(&CreateBotRequest {
                slug: "gpui-g66-g67-bot".to_string(),
                display_name: "GPUI Skill Bot".to_string(),
                kind: "specialist".to_string(),
                role: "ops".to_string(),
                autonomy_level: 2,
                write_mode: Some("workspace_write".to_string()),
                ..Default::default()
            })
            .await
            .expect("create_bot");

        let (st, pinned) = http_post_json(
            &base_url,
            token,
            &format!("/api/bots/{}/skills", created.bot_id),
            json!({
                "skillId": "write-for-work",
                "name": "Write for Work",
                "description": "업무 문서 다듬기",
                "version": "1.0.0",
                "triggers": ["write"],
                "gitCommit": "1111111111111111111111111111111111111111",
                "treeSha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            }),
        )
        .await;
        assert_eq!(st, 201, "{pinned}");

        let skills: Vec<BotSkillItem> = client
            .list_bot_skills(&created.bot_id)
            .await
            .expect("list_bot_skills");
        assert!(
            skills.iter().any(|s| s.skill_id == "write-for-work"),
            "{skills:?}"
        );

        let (st, genui) = http_post_json(
            &base_url,
            token,
            &format!("/api/bots/{}/genui", created.bot_id),
            json!({
                "blockId": "gpui-blk-1",
                "kind": "form",
                "title": "GPUI 배포 승인"
            }),
        )
        .await;
        assert_eq!(st, 201, "{genui}");

        let sub = client
            .submit_bot_genui(&created.bot_id, "gpui-blk-1", json!({ "target": "canary" }))
            .await
            .expect("submit_bot_genui");
        assert_eq!(sub.block_id, "gpui-blk-1");
        let exec = client
            .execute_bot_approval(
                &created.bot_id,
                &sub.approval_id,
                sub.payload_sha256.as_deref(),
                None,
            )
            .await
            .expect("execute_bot_approval");
        assert_eq!(exec["ok"], true, "{exec}");

        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let (st, chat) = http_get_json(
                    &base_url,
                    token,
                    &format!("/api/bots/{}/messages", created.bot_id),
                )
                .await;
                assert_eq!(st, 200);
                if chat["messages"]
                    .as_array()
                    .is_some_and(|msgs| msgs.iter().any(|m| m["content"] == "GPUI 실서버 턴 완료"))
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("wait genui turn");

        let mut dc4_convs = Vec::new();
        for (marker, reply, expect) in DC4_CASES {
            dc4_convs.push(dc4_bot_conversation(&client, marker, reply, *expect).await);
        }

        let refused = dc4_convs
            .iter()
            .find(|conv| conv.marker == "R2_REFUSED_CARD")
            .expect("refused conversation");
        assert!(
            refused.genui_blocks[0].is_refused(),
            "{:?}",
            refused.genui_blocks
        );
        let composed = dc4_convs
            .iter()
            .find(|conv| conv.marker == "R2_COMPOSED_CARD")
            .expect("composed conversation");
        let Some(desk_protocol::A2UiCardView::Composed(card)) = &composed.genui_blocks[0].card
        else {
            panic!("the stored card must open: {:?}", composed.genui_blocks);
        };
        let drafts = std::collections::HashMap::new();
        let state = card.state(&drafts);
        let button = card
            .reachable()
            .into_iter()
            .find(|node| node.component == "Button")
            .expect("button");
        let reply = state.reply(button).expect("reply");
        client
            .submit_bot_genui(
                &composed.bot_id,
                &composed.genui_blocks[0].block_id,
                json!(reply.values),
            )
            .await
            .expect("submit the composed card");
        let submitted = client
            .list_bot_genui(&composed.bot_id)
            .await
            .expect("list submitted card");
        assert_eq!(submitted[0].status, "submitted");
        let sent = submitted[0].submitted_values.as_ref().expect("values");
        assert_eq!(
            state.submitted_drafts(sent).values().collect::<Vec<_>>(),
            ["좋아요"]
        );

        let host_bot = client
            .create_bot(&CreateBotRequest {
                slug: "gpui-dc4-host-genui".to_string(),
                display_name: "GPUI DC4 Host GenUI".to_string(),
                kind: "specialist".to_string(),
                role: "ops".to_string(),
                autonomy_level: 2,
                write_mode: Some("workspace_write".to_string()),
                ..Default::default()
            })
            .await
            .expect("create host genui bot");
        let (st, host_post) = http_post_json(
            &base_url,
            token,
            &format!("/api/bots/{}/genui", host_bot.bot_id),
            json!({
                "blockId": DC4_HOST_BLOCK_ID,
                "kind": "choice_list",
                "title": "서버 저장 선택",
                "content": {
                    "options": [
                        {
                            "id": "a",
                            "title": "안 A",
                            "pros": [{
                                "text": "빠름",
                                "evidence": [{ "kind": "file_line", "path": "src/m.rs", "line": 10 }]
                            }]
                        },
                        { "id": "b", "title": "안 B" }
                    ]
                }
            }),
        )
        .await;
        assert_eq!(st, 201, "{host_post}");
        let host_blocks = client
            .list_bot_genui(&host_bot.bot_id)
            .await
            .expect("list_bot_genui");
        let host_block = (host_bot.bot_id.clone(), host_blocks);

        let summaries = client.list_bots().await.expect("list_bots");
        let bot = summaries
            .iter()
            .find(|b| b.bot_id == created.bot_id)
            .cloned()
            .expect("bot summary");
        let dc4_bots: Vec<_> = summaries
            .into_iter()
            .filter(|b| {
                b.bot_id == host_bot.bot_id || dc4_convs.iter().any(|c| c.bot_id == b.bot_id)
            })
            .collect();
        (bot, skills, dc4_convs, dc4_bots, host_block)
    });

    let dispatched: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let dispatched_ref = Arc::clone(&dispatched);
    let bot_slot = std::cell::RefCell::new(Some((bot, skills, dc4_convs, dc4_bots, host_block)));

    Application::new().run(move |cx: &mut App| {
        let (bot, skills, dc4_convs, dc4_bots, host_block) =
            bot_slot.borrow_mut().take().expect("bot slot");
        let bot_id = bot.bot_id.clone();
        let bot_view = BotListItemView::from_summary(bot.clone());
        let cb = test_callbacks(Arc::clone(&dispatched_ref));
        let probes: Dc4Probes = (
            Arc::new(Mutex::new(Default::default())),
            Arc::new(Mutex::new(Default::default())),
        );
        let pane = cx.new(|cx| {
            let mut p = BotsPane::new(cx, cb);
            p.set_theme(ThemeMode::Dark, cx);
            p.set_cloud_context(None, HostMode::Normal, true, cx);
            p.layout_probe = Some(Arc::clone(&probes.0));
            p.genui_layout_probe = Some(Arc::clone(&probes.1));
            p.set_bots(vec![bot_view], Some(bot_id.clone()), cx);
            p.set_bot_skills(&bot_id, skills, cx);
            p
        });

        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(960.0), px(760.0)));
        let pane_win = pane.clone();
        let root_handle = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |_, cx| cx.new(|_| JourneyRoot { pane: pane_win }),
            )
            .expect("open window");
        let any_win: AnyWindowHandle = root_handle.into();

        let _ = any_win.update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                p.focus_handle.focus(window);
                p.replace_text_in_range(None, "/wri", window, cx);
            });
            window.draw(cx).clear();
            window.dispatch_keystroke(keystroke("enter"), cx);
            window.draw(cx).clear();
        });

        let picked_text = pane.read(cx).composer.text().to_string();
        assert_eq!(picked_text, "/skill:write-for-work ");

        let _ = any_win.update(cx, |_, window, cx| {
            pane.update(cx, |p, cx| {
                p.replace_text_in_range(None, "테스트 요청", window, cx);
            });
            window.dispatch_keystroke(keystroke("enter"), cx);
        });

        let calls = dispatched_ref.lock().expect("lock").clone();
        assert_eq!(
            calls,
            vec![(bot_id, "/skill:write-for-work 테스트 요청".to_string())]
        );

        let prompt_captured = std::fs::read_to_string(&prompt_log).expect("prompt_log");
        assert!(prompt_captured.contains("gpui-blk-1"), "{prompt_captured}");
        assert!(
            prompt_captured.contains("- target: canary"),
            "{prompt_captured}"
        );

        let all_bot_views: Vec<BotListItemView> = std::iter::once(bot.clone())
            .chain(dc4_bots.iter().cloned())
            .map(BotListItemView::from_summary)
            .collect();
        let client_notice = crate::evidence_decision_card::evidence_provenance_notice_ko(
            crate::evidence_decision_card::BlockProvenance::ClientParsed,
        );
        let has_size =
            |b: &gpui::Bounds<gpui::Pixels>| b.size.width > px(0.0) && b.size.height > px(0.0);

        for conv in &dc4_convs {
            let views: Vec<_> = conv
                .messages
                .iter()
                .cloned()
                .map(crate::bot_chat_msg_to_view)
                .collect();
            let stored_id = conv.genui_blocks.first().map(|b| b.block_id.clone());
            assert!(views.iter().any(|v| v.role == "user"), "{}", conv.marker);
            let keys = dc4_render_conversation(
                any_win,
                cx,
                &pane,
                &probes,
                &all_bot_views,
                ConversationPage {
                    bot_id: &conv.bot_id,
                    conversation_id: conv.conversation_id.clone(),
                    messages: views,
                    blocks: conv.genui_blocks.clone(),
                },
            );
            let key_names: Vec<&str> = keys.iter().map(|(k, _)| k.as_str()).collect();
            assert!(
                keys.iter()
                    .any(|(k, b)| k == "bots-stream-msg-body" && has_size(b)),
                "{}: message body not laid out: {key_names:?}",
                conv.marker
            );
            let cards: Vec<_> = keys
                .iter()
                .filter(|(k, _)| k.starts_with("genui-block:"))
                .collect();
            let notices: Vec<_> = keys
                .iter()
                .filter(|(k, _)| k.starts_with("genui-evidence-notice:"))
                .collect();
            match conv.expect {
                Dc4Expect::NoCard => {
                    assert!(cards.is_empty(), "{}: {key_names:?}", conv.marker);
                    assert!(notices.is_empty(), "{}: {key_names:?}", conv.marker);
                }
                Dc4Expect::Card | Dc4Expect::EvidenceCard => {
                    assert_eq!(cards.len(), 1, "{}: {key_names:?}", conv.marker);
                    let stored_id = stored_id.expect("the server stores the card");
                    assert!(
                        cards[0].0 == format!("genui-block:{stored_id}") && has_size(&cards[0].1),
                        "{}: {key_names:?}",
                        conv.marker
                    );
                    if conv.expect == Dc4Expect::EvidenceCard {
                        assert_eq!(notices.len(), 1, "{}: {key_names:?}", conv.marker);
                        assert!(
                            notices[0].0
                                == crate::evidence_decision_card::evidence_notice_probe_key(
                                    &stored_id,
                                    crate::evidence_decision_card::BlockProvenance::HostStored,
                                )
                                && has_size(&notices[0].1),
                            "{}: {key_names:?}",
                            conv.marker
                        );
                    } else {
                        assert!(notices.is_empty(), "{}: {key_names:?}", conv.marker);
                    }
                }
            }
        }

        let (host_bot_id, host_blocks) = host_block;
        let host_keys = dc4_render_conversation(
            any_win,
            cx,
            &pane,
            &probes,
            &all_bot_views,
            ConversationPage {
                bot_id: &host_bot_id,
                conversation_id: None,
                messages: Vec::new(),
                blocks: host_blocks,
            },
        );
        let host_names: Vec<&str> = host_keys.iter().map(|(k, _)| k.as_str()).collect();
        let host_notice_key = crate::evidence_decision_card::evidence_notice_probe_key(
            DC4_HOST_BLOCK_ID,
            crate::evidence_decision_card::BlockProvenance::HostStored,
        );
        assert!(
            host_keys
                .iter()
                .any(|(k, b)| *k == format!("genui-block:{DC4_HOST_BLOCK_ID}") && has_size(b)),
            "{host_names:?}"
        );
        assert!(
            host_keys
                .iter()
                .any(|(k, b)| *k == host_notice_key && has_size(b)),
            "{host_names:?}"
        );
        assert!(
            !host_keys.iter().any(|(k, _)| k.ends_with(client_notice)),
            "{host_names:?}"
        );

        let r1_card = dc4_convs
            .iter()
            .find(|conv| conv.marker == "R1_REAL_CARD")
            .expect("R1_REAL_CARD conversation");
        let r1_views: Vec<_> = r1_card
            .messages
            .iter()
            .cloned()
            .map(crate::bot_chat_msg_to_view)
            .collect();
        let r1_assistant = r1_views
            .iter()
            .find(|msg| msg.role == "assistant")
            .cloned()
            .expect("R1_REAL_CARD assistant message");
        let r1_stored_id = r1_card.genui_blocks[0].block_id.clone();
        let repeat_keys = dc4_render_conversation(
            any_win,
            cx,
            &pane,
            &probes,
            &all_bot_views,
            ConversationPage {
                bot_id: &r1_card.bot_id,
                conversation_id: r1_card.conversation_id.clone(),
                messages: r1_views.clone(),
                blocks: r1_card.genui_blocks.clone(),
            },
        );
        assert!(
            repeat_keys
                .iter()
                .any(|(k, b)| k == "bots-stream-msg-body" && has_size(b)),
            "cached repeat render lost body layout: {repeat_keys:?}"
        );
        assert!(
            repeat_keys
                .iter()
                .any(|(k, b)| k == &format!("genui-block:{r1_stored_id}") && has_size(b)),
            "cached repeat render lost stored card: {repeat_keys:?}"
        );

        let mut dismissed_blocks = r1_card.genui_blocks.clone();
        dismissed_blocks[0].status = " Dismissed ".to_string();
        let dismissed_keys = dc4_render_conversation(
            any_win,
            cx,
            &pane,
            &probes,
            &all_bot_views,
            ConversationPage {
                bot_id: &r1_card.bot_id,
                conversation_id: r1_card.conversation_id.clone(),
                messages: r1_views,
                blocks: dismissed_blocks,
            },
        );
        assert!(
            dismissed_keys
                .iter()
                .any(|(k, b)| k == "bots-stream-msg-body" && has_size(b)),
            "dismissed genui filter hid reply body: {dismissed_keys:?}"
        );
        assert!(
            !dismissed_keys
                .iter()
                .any(|(k, _)| k.starts_with("genui-block:")),
            "dismissed genui block remained visible: {dismissed_keys:?}"
        );

        let md_cache = pane.read(cx).streaming_md_cache.clone();
        let cached_before = md_cache
            .lock()
            .expect("cache lock")
            .parse_cached_blocks(&r1_assistant.message_id, &r1_assistant.content);
        let cached_hit = md_cache
            .lock()
            .expect("cache lock")
            .parse_cached_blocks(&r1_assistant.message_id, &r1_assistant.content);
        assert!(Arc::ptr_eq(&cached_before, &cached_hit));
        let initial_bind_reset = pane.update(cx, |p, _| {
            p.on_connection_scope_changed(
                crate::project_home_starters::DraftConnectionScope::Bound("theo2-scope-a".into()),
            )
        });
        assert!(!initial_bind_reset);
        let reset = pane.update(cx, |p, _| {
            p.on_connection_scope_changed(
                crate::project_home_starters::DraftConnectionScope::Bound("theo2-scope-b".into()),
            )
        });
        assert!(reset);
        let cached_after_reset = md_cache
            .lock()
            .expect("cache lock")
            .parse_cached_blocks(&r1_assistant.message_id, &r1_assistant.content);
        assert!(!Arc::ptr_eq(&cached_before, &cached_after_reset));
        assert_eq!(cached_after_reset.as_slice(), cached_before.as_slice());

        println!("BOT_GENUI_SKILLS_GPUI_REAL_SERVER_PASS");
        if let Some(mut sg) = server_guard_slot.borrow_mut().take() {
            sg.shutdown();
        }
        drop(tmp_guard.borrow_mut().take());
        cx.quit();
    });
}
