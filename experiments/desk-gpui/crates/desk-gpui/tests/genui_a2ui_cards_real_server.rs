use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    A2UiCardView, DeskClient, DeskConfig, Item, StartSessionOutcome, StartSessionRequest, WhenBusy,
};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, Bounds, Entity, WindowBounds, WindowOptions,
    point, px, size,
};
use serde_json::{Value, json};

use super::genui_thread_g57_real_server::{
    AsyncExitCleanup, TEST_TOKEN, ThreadRoot, click_probe_key, draw_window, prepare_isolated_root,
    pump_draw, read_call_log, send_text, snapshot_to_thread_items, spawn_isolated_server,
    wait_for_completed_turn,
};
use crate::genui_view::{GenUiClickProbe, GenUiLayoutProbe, get_form_draft_values};
use crate::theme::ThemeMode;
use crate::thread_pane::chat_send::{SendFailure, SendIntent};
use crate::thread_pane::{ThreadItemView, ThreadPane, ThreadRoleKind};

const GOLDEN: &str = include_str!("../../../../../design/fixtures/a2ui_v1_composable_golden.json");
const VIEWPORT_W: f32 = 1024.0;
const VIEWPORT_H: f32 = 1400.0;

fn golden_source(list: &str, id: &str) -> String {
    let golden: Value = serde_json::from_str(GOLDEN).expect("golden fixture");
    golden[list]
        .as_array()
        .expect(list)
        .iter()
        .find(|case| case["id"] == id)
        .and_then(|case| case["express"].as_str())
        .expect(id)
        .to_string()
}

fn write_fake_claude(root: &Path) {
    let message = [
        "카드 네 장을 보내요.".to_string(),
        golden_source("composableCards", "comp-30-full-kitchen-sink-17-core"),
        golden_source("refusedCards", "ref-01-tabs"),
        golden_source("unknownComponentCards", "unk-01-leaf-with-action"),
        golden_source("malformedCards", "mal-02-missing-root"),
    ]
    .join("\n\n");
    let line = |text: &str| {
        json!({
            "type": "result",
            "subtype": "success",
            "session_id": "cl-a2ui-cards-1",
            "result": text,
        })
        .to_string()
    };
    let cards = line(&message);
    let done = line("CARD_RECEIVED");
    assert!(!cards.contains('\''));
    let dir = root.display();
    let script = format!(
        "#!/bin/sh\n\
         set -eu\n\
         N=0\n\
         if [ -f \"{dir}/logs/count.txt\" ]; then N=$(cat \"{dir}/logs/count.txt\"); fi\n\
         N=$((N + 1))\n\
         printf '%s' \"$N\" > \"{dir}/logs/count.txt\"\n\
         {{ printf '%s\\n' \"$@\"; cat; }} > \"{dir}/logs/call-$N.log\"\n\
         if [ \"$N\" = \"1\" ]; then printf '%s\\n' '{cards}'; else printf '%s\\n' '{done}'; fi\n"
    );
    fs::write(root.join("bin/claude"), script).expect("write fake claude");
}

fn probe_keys<T>(probe: &Mutex<BTreeMap<String, T>>) -> Vec<String> {
    probe.lock().expect("probe").keys().cloned().collect()
}

fn answer_keys(clicks: &GenUiClickProbe) -> Vec<String> {
    probe_keys(clicks)
        .into_iter()
        .filter(|key| {
            !key.starts_with("genui-card-page:")
                && !key.starts_with("genui-card-fold:")
                && !key.starts_with("genui-card-media:")
        })
        .collect()
}

struct Probes {
    layout: GenUiLayoutProbe,
    clicks: GenUiClickProbe,
}

impl Probes {
    fn new() -> Self {
        Self {
            layout: Arc::new(Mutex::new(BTreeMap::new())),
            clicks: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    fn attach(&self, pane: &mut ThreadPane) {
        pane.a2ui_layout_probe = Some(Arc::clone(&self.layout));
        pane.a2ui_click_probe = Some(Arc::clone(&self.clicks));
    }

    async fn redraw(&self, window: AnyWindowHandle, cx: &mut gpui::AsyncApp) {
        self.layout.lock().expect("layout").clear();
        self.clicks.lock().expect("clicks").clear();
        pump_draw(window, cx).await;
    }

    async fn click(&self, window: AnyWindowHandle, key: &str, cx: &mut gpui::AsyncApp) {
        click_probe_key(window, &self.layout, &self.clicks, key, cx);
        self.redraw(window, cx).await;
    }
}

fn load_items(pane: &mut ThreadPane, session_id: &str, items: Vec<ThreadItemView>, archived: bool) {
    pane.begin_session_load(session_id);
    pane.session_status = "idle".to_string();
    pane.session_archived = archived;
    pane.set_items(session_id.to_string(), items);
}

pub fn run() {
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let (root, tmp_guard) = prepare_isolated_root();
    write_fake_claude(&root);

    let (base_url, server_guard, client, session_id, snap) = rt.block_on(async {
        let (url, guard) = spawn_isolated_server(&root, "cards1").await;
        let client =
            DeskClient::new(DeskConfig::new(&url, TEST_TOKEN).expect("config")).expect("client");
        let outcome = client
            .start_session_with_input(
                &StartSessionRequest {
                    provider: Some("claude".to_string()),
                    purpose: Some("a2ui-cards-e2e".to_string()),
                    create_worktree: Some(false),
                    ..Default::default()
                },
                Some("카드를 보내 주세요"),
                &[],
            )
            .await
            .expect("start session");
        let session_id = match outcome {
            StartSessionOutcome::Started { session_id, .. }
            | StartSessionOutcome::Queued { session_id, .. }
            | StartSessionOutcome::Joined { session_id } => session_id,
            other => panic!("unexpected outcome: {other:?}"),
        };
        let snap = wait_for_completed_turn(&client, &session_id, 1).await;
        (url, guard, client, session_id, snap)
    });

    let (item_id, stored) = snap
        .items
        .iter()
        .find_map(|rec| match &rec.item {
            Item::AssistantMessage(msg) => {
                Some((rec.item.id()?.to_string(), msg.genui_blocks.clone()))
            }
            _ => None,
        })
        .expect("assistant message");
    let views: Vec<Option<A2UiCardView>> = stored
        .iter()
        .map(|entry| {
            entry
                .to_genui_block(&format!("{item_id}:a2ui:{}", entry.fence_index))
                .and_then(|block| block.card)
        })
        .collect();
    assert!(
        matches!(
            views.as_slice(),
            [
                Some(A2UiCardView::Composed(_)),
                Some(A2UiCardView::Refused),
                Some(A2UiCardView::TextOnly(unknown)),
                Some(A2UiCardView::TextOnly(malformed)),
            ] if unknown.contains("응답 시간 42ms") && malformed.contains("루트 없음 안내")
        ),
        "server stored {stored:?}, desktop resolved {views:?}"
    );
    let Some(A2UiCardView::Composed(card)) = &views[0] else {
        unreachable!();
    };
    let node_id = |component: &str| {
        card.surface()
            .components
            .iter()
            .find(|node| node.component == component)
            .expect(component)
            .id
            .clone()
    };
    let block_id = format!("{item_id}:a2ui:{}", stored[0].fence_index);
    let note_key = format!("genui-form-field:{block_id}:/note");
    let date_key = format!("genui-form-field:{block_id}:/at");
    let check_key = format!("genui-card-check:{block_id}:{}", node_id("CheckBox"));
    let slide_key = format!("genui-card-slide:{block_id}:{}:-1", node_id("Slider"));
    let pick_key = format!("genui-card-pick:{block_id}:{}:app", node_id("ChoicePicker"));
    let submit_key = format!("genui-card-submit:{block_id}:{}", node_id("Button"));
    let video_key = format!("genui-card-media:{block_id}:{}", node_id("Video"));
    let fold_key = format!("genui-card-fold:{block_id}:toggle");
    let next_key = format!("genui-card-page:{block_id}:next");
    let back_key = format!("genui-card-page:{block_id}:back");

    let server_slot = Arc::new(Mutex::new(Some(server_guard)));
    let tmp_slot = Arc::new(Mutex::new(Some(tmp_guard)));

    Application::new().run(move |cx: &mut App| {
        let probes = Probes::new();
        let sent: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let (done_tx, done_rx) = async_channel::unbounded::<(u64, Result<(), SendFailure>)>();
        let send = {
            let sent = Arc::clone(&sent);
            let client = client.clone();
            let session_id = session_id.clone();
            let rt = Arc::clone(&rt);
            Arc::new(move |intent: Arc<SendIntent>| {
                let text = intent.content.text.to_string();
                sent.lock().expect("sent").push(text.clone());
                let client = client.clone();
                let session_id = session_id.clone();
                let rt = Arc::clone(&rt);
                let done_tx = done_tx.clone();
                std::thread::spawn(move || {
                    let result = rt
                        .block_on(client.send_session_message(&session_id, &text, WhenBusy::Queue))
                        .map(|_| ())
                        .map_err(|err| SendFailure::Rejected(err.to_string()));
                    let _ = done_tx.try_send((intent.id, result));
                });
            })
        };
        let first_items = snapshot_to_thread_items(&snap);
        let pane: Entity<ThreadPane> = cx.new(|cx| {
            let mut pane = ThreadPane::new(cx, send, Arc::new(|| {}), Arc::new(|| {}));
            pane.theme_mode = ThemeMode::Dark;
            pane.set_send_connection(1, Arc::from(base_url.as_str()));
            probes.attach(&mut pane);
            load_items(&mut pane, "sess-archived", first_items.clone(), true);
            pane
        });
        let finishing = pane.clone();
        cx.spawn(async move |cx| {
            while let Ok((id, status)) = done_rx.recv().await {
                let _ = finishing.update(cx, |pane, cx| pane.finish_send(id, status, cx));
            }
        })
        .detach();

        let shown = pane.clone();
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(VIEWPORT_W), px(VIEWPORT_H)),
                    ))),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |_, cx| {
                    cx.new(|_| ThreadRoot {
                        pane: shown,
                        width: VIEWPORT_W,
                        height: VIEWPORT_H,
                        render_seq: Arc::new(AtomicU64::new(0)),
                    })
                },
            )
            .expect("open window");
        let any_win: AnyWindowHandle = window.into();
        draw_window(any_win, cx);

        cx.spawn(async move |cx| {
            let mut cleanup = AsyncExitCleanup {
                server_guard: Arc::clone(&server_slot),
                tmp_guard: tmp_slot,
                passed: false,
            };

            probes.redraw(any_win, cx).await;
            assert_eq!(answer_keys(&probes.clicks), Vec::<String>::new());
            assert!(
                probe_keys(&probes.layout)
                    .iter()
                    .all(|key| *key != note_key)
            );
            probes.click(any_win, &next_key, cx).await;
            assert_eq!(answer_keys(&probes.clicks), Vec::<String>::new());
            assert!(probe_keys(&probes.clicks).contains(&back_key));

            let _ = pane.update(cx, |pane, cx| {
                load_items(pane, &session_id, first_items, false);
                cx.notify();
            });
            probes.redraw(any_win, cx).await;
            let first_page = probe_keys(&probes.clicks);
            assert!(!first_page.contains(&submit_key) && !first_page.contains(&video_key));
            assert!(first_page.iter().all(|key| key.contains(&block_id)));
            probes.click(any_win, &fold_key, cx).await;
            assert!(probe_keys(&probes.clicks).contains(&video_key));

            probes.click(any_win, &note_key, cx).await;
            send_text(any_win, "급함", cx);
            probes.redraw(any_win, cx).await;
            for key in [&check_key, &slide_key, &slide_key, &pick_key, &next_key] {
                probes.click(any_win, key, cx).await;
            }
            let last_page = probe_keys(&probes.clicks);
            assert!(last_page.contains(&submit_key) && last_page.contains(&date_key));
            assert!(!last_page.contains(&note_key));

            probes.click(any_win, &back_key, cx).await;
            assert!(!probe_keys(&probes.clicks).contains(&submit_key));
            let drafts = get_form_draft_values(&session_id, &block_id);
            for (key, value) in [
                ("/note", "급함"),
                ("/ok", "false"),
                ("/rate", "60"),
                ("/target", "app"),
            ] {
                assert_eq!(drafts.get(key).map(String::as_str), Some(value), "{key}");
            }
            probes.click(any_win, &next_key, cx).await;
            assert!(sent.lock().expect("sent").is_empty());
            probes.click(any_win, &submit_key, cx).await;
            probes.redraw(any_win, cx).await;
            assert_eq!(answer_keys(&probes.clicks), Vec::<String>::new());
            let replies = sent.lock().expect("sent").clone();
            assert_eq!(replies.len(), 1, "{replies:?}");
            for line in [
                "메모: 급함",
                "포함: 아니요",
                "비중: 60",
                "앱",
                "일자: 2026-12-30",
            ] {
                assert!(
                    replies[0].lines().any(|text| text.ends_with(line)),
                    "{line}: {}",
                    replies[0]
                );
            }

            rt.block_on(wait_for_completed_turn(&client, &session_id, 2));
            assert!(read_call_log(&root, 2).contains(&replies[0]));
            if let Some(mut child) = server_slot.lock().expect("server").take() {
                child.shutdown();
            }
            let (url, guard) = rt.block_on(spawn_isolated_server(&root, "cards2"));
            *server_slot.lock().expect("server") = Some(guard);
            let client = DeskClient::new(DeskConfig::new(&url, TEST_TOKEN).expect("config"))
                .expect("client");
            let snap = rt.block_on(wait_for_completed_turn(&client, &session_id, 2));
            let items = snapshot_to_thread_items(&snap);
            assert_eq!(
                items
                    .iter()
                    .filter(|item| item.role_kind == ThreadRoleKind::User
                        && item.body == replies[0])
                    .count(),
                1
            );
            let reloaded = cx
                .new(|cx| {
                    let mut pane =
                        ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {}));
                    pane.theme_mode = ThemeMode::Dark;
                    pane.set_send_connection(2, Arc::from(url.as_str()));
                    probes.attach(&mut pane);
                    load_items(&mut pane, &session_id, items, false);
                    pane
                })
                .expect("reloaded pane");
            let _ = window.update(cx, |root, _, cx| {
                root.pane = reloaded;
                cx.notify();
            });
            probes.redraw(any_win, cx).await;
            assert_eq!(answer_keys(&probes.clicks), Vec::<String>::new());

            cleanup.passed = true;
            drop(cleanup);
            println!("genui_a2ui_cards_real_server: PASSED");
            std::process::exit(0);
        })
        .detach();
    });
}
