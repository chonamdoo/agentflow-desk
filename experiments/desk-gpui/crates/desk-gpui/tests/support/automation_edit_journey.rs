use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use desk_protocol::{
    AutomationRecord, CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState,
    CreateAutomationRequest, DeskClient, DeskConfig, UpdateAutomationRequest,
};
use gpui::{AnyWindowHandle, AsyncApp, Context, Entity, Keystroke, Modifiers, Window, px};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::automations_pane::{ActionKind, AutoField, AutomationsPane, TriggerKindFilter};
use crate::ui_components::ChildLayoutProbe;
use crate::{CenterMode, DeskApp};

type Held = Arc<Mutex<Vec<(String, mpsc::Receiver<()>)>>>;

struct Gate {
    client: DeskClient,
    held: Held,
}

impl Gate {
    fn before(server: &DeskClient) -> Self {
        let target = server
            .config()
            .base_url()
            .socket_addrs(|| None)
            .expect("server address");
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind gate");
        let url = format!("http://{}", listener.local_addr().expect("gate address"));
        let held = Held::default();
        let gates = Arc::clone(&held);
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let server = TcpStream::connect(&*target).expect("reach the real server");
                let mut answers = server.try_clone().expect("clone server stream");
                let mut back = client.try_clone().expect("clone client stream");
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut answers, &mut back);
                    let _ = back.shutdown(Shutdown::Both);
                });
                let gates = Arc::clone(&gates);
                std::thread::spawn(move || forward(client, server, &gates));
            }
        });
        let config = DeskConfig::new(url, server.config().token()).expect("gate config");
        Self {
            client: DeskClient::new(config).expect("gate client"),
            held,
        }
    }

    fn hold(&self, request: String) -> mpsc::Sender<()> {
        let (release, waiting) = mpsc::channel();
        let mut held = self.held.lock().expect("gate");
        held.retain(|(other, _)| *other != request);
        held.push((request, waiting));
        release
    }
}

fn forward(mut from: TcpStream, mut to: TcpStream, gates: &Held) {
    let mut chunk = [0; 16 * 1024];
    while let Ok(size @ 1..) = from.read(&mut chunk) {
        let waiting = {
            let mut held = gates.lock().expect("gate");
            held.iter()
                .position(|(request, _)| chunk[..size].starts_with(request.as_bytes()))
                .map(|at| held.remove(at).1)
        };
        if let Some(waiting) = waiting {
            let _ = waiting.recv();
        }
        if to.write_all(&chunk[..size]).is_err() {
            break;
        }
    }
    let _ = to.shutdown(Shutdown::Both);
}

fn notice(pane: &AutomationsPane) -> Option<&str> {
    pane.editor_notice.as_deref()
}

fn saving(pane: &AutomationsPane) -> bool {
    pane.saving
}

fn closed_failure(pane: &AutomationsPane) -> Option<&str> {
    pane.closed_failures.last().map(String::as_str)
}

struct Screen<'a> {
    app: &'a Entity<DeskApp>,
    pane: Entity<AutomationsPane>,
    probe: ChildLayoutProbe,
    win: AnyWindowHandle,
    client: &'a DeskClient,
    runtime: &'a Runtime,
}

impl Screen<'_> {
    fn draw(&self, cx: &mut AsyncApp) {
        self.probe.borrow_mut().clear();
        self.win
            .update(cx, |_, window, cx| window.draw(cx).clear())
            .expect("draw automations");
    }

    fn act(
        &self,
        cx: &mut AsyncApp,
        act: impl FnOnce(&mut AutomationsPane, &mut Window, &mut Context<AutomationsPane>),
    ) {
        self.win
            .update(cx, |_, window, cx| {
                self.pane.update(cx, |pane, cx| act(pane, window, cx))
            })
            .expect("act on the automations screen");
        self.draw(cx);
    }

    fn shows(&self, text: &str) -> bool {
        self.probe
            .borrow()
            .iter()
            .any(|(shown, bounds)| shown.contains(text) && bounds.size.height > px(0.0))
    }

    fn key(&self, cx: &mut AsyncApp, key: &str, key_char: Option<String>) {
        self.win
            .update(cx, |_, window, cx| {
                window.dispatch_keystroke(
                    Keystroke {
                        modifiers: Modifiers::default(),
                        key: key.to_string(),
                        key_char,
                    },
                    cx,
                );
            })
            .expect("dispatch keystroke");
        self.draw(cx);
    }

    fn retype(&self, cx: &mut AsyncApp, field: AutoField, old: &str, new: &str) {
        self.act(cx, |pane, window, cx| pane.focus_field(field, window, cx));
        self.key(cx, "end", None);
        for _ in old.chars() {
            self.key(cx, "backspace", None);
        }
        for letter in new.chars() {
            let letter = letter.to_string();
            self.key(cx, &letter, Some(letter.clone()));
        }
    }

    async fn wait(&self, cx: &mut AsyncApp, what: &str, ready: impl Fn(&AutomationsPane) -> bool) {
        let started = Instant::now();
        while !self
            .pane
            .read_with(cx, |pane, _| ready(pane))
            .expect("read automations pane")
        {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "timed out waiting for {what}: {:?}",
                self.pane.read_with(cx, |pane, _| (
                    notice(pane).map(str::to_string),
                    pane.error_message.clone(),
                    pane.status_message.clone()
                ))
            );
            cx.background_executor()
                .timer(Duration::from_millis(15))
                .await;
        }
    }

    async fn list(&self, cx: &mut AsyncApp, id: &str) {
        self.pane
            .update(cx, |pane, cx| pane.reload(cx))
            .expect("reload automations");
        self.wait(cx, "the seeded automation alone in the list", |pane| {
            pane.automations.len() == 1 && pane.automations[0].id == id
        })
        .await;
    }

    async fn open(&self, cx: &mut AsyncApp, id: &str) {
        self.list(cx, id).await;
        self.act(cx, |pane, _, cx| {
            let listed = pane.automations[0].clone();
            pane.open_edit_editor(&listed, cx);
        });
        self.draw(cx);
        self.wait(cx, "the editor to load the saved automation", |pane| {
            pane.editor_open && !pane.edit_loading
        })
        .await;
    }

    async fn save(&self, cx: &mut AsyncApp) {
        self.act(cx, |pane, _, cx| pane.save_editor(cx));
        self.wait(cx, "save to finish", |pane| {
            !saving(pane) && !pane.editor_open
        })
        .await;
    }

    fn seed(&self, trigger: Value, action: Value) -> AutomationRecord {
        let created = self
            .runtime
            .block_on(self.client.create_automation(&CreateAutomationRequest {
                name: "before".to_string(),
                description: Some("kept description".to_string()),
                enabled: true,
                trigger,
                action,
                target: json!({
                    "type": "project",
                    "projectId": "another-project",
                    "futureTarget": { "branch": "release" }
                }),
                guards: json!({
                    "overlapPolicy": "skip-if-running",
                    "maxConcurrent": 2,
                    "maxPerDay": 3,
                    "catchUpMissed": true,
                    "futureGuard": ["a", "b"]
                }),
                work_key: Some("automation:kept".to_string()),
            }))
            .expect("seed automation");
        self.read(&created.id)
    }

    fn read(&self, id: &str) -> AutomationRecord {
        self.runtime
            .block_on(self.client.get_automation(id))
            .expect("read automation back")
    }

    fn expect_saved(&self, mut expected: AutomationRecord) {
        let saved = self.read(&expected.id);
        expected.updated_at = saved.updated_at.clone();
        assert_eq!(saved, expected);
    }

    fn expect_uncut(&self, expected: &AutomationRecord) {
        let saved = self.read(&expected.id);
        let prompt = |auto: &AutomationRecord| {
            let text = auto.action["prompt"].as_str().unwrap_or_default();
            let end: Vec<char> = text.chars().rev().take(8).collect();
            (text.len(), end.into_iter().rev().collect::<String>())
        };
        assert_eq!(
            prompt(&saved),
            prompt(expected),
            "a request nobody edited was cut"
        );
        self.expect_saved(expected.clone());
    }

    fn still_tells_the_failed_save(&self, cx: &mut AsyncApp, after: &str) {
        self.draw(cx);
        assert!(
            self.shows("닫은 자동화 'before'"),
            "the failed save was forgotten after {after}"
        );
    }

    fn check(&self, cx: &mut AsyncApp, what: &str, holds: impl Fn(&AutomationsPane) -> bool) {
        self.pane
            .read_with(cx, |pane, _| {
                assert!(
                    holds(pane),
                    "{what}: open={} saving={} notice={:?} error={:?} status={:?}",
                    pane.editor_open,
                    saving(pane),
                    notice(pane),
                    pane.error_message,
                    pane.status_message
                );
            })
            .expect("read automations pane");
    }

    fn show(&self, cx: &mut AsyncApp, mode: CenterMode) {
        self.win
            .update(cx, |_, window, cx| {
                self.app
                    .update(cx, |app, cx| app.switch_session_submode(mode, window, cx));
            })
            .expect("switch the screen");
        self.draw(cx);
    }

    fn change_elsewhere(&self, id: &str, patch: UpdateAutomationRequest) -> AutomationRecord {
        self.runtime
            .block_on(self.client.update_automation(id, &patch))
            .expect("change the automation elsewhere");
        self.read(id)
    }

    async fn outlive_a_change_elsewhere(
        &self,
        cx: &mut AsyncApp,
        still: impl Fn(&AutomationsPane) -> bool,
    ) {
        let other = self.seed(json!({ "type": "manual" }), session_action());
        self.wait(cx, "the server event to refresh the list", |pane| {
            !pane.loading && pane.automations.iter().any(|auto| auto.id == other.id)
        })
        .await;
        self.remove(&other.id);
        self.wait(cx, "the server event to refresh the list again", |pane| {
            !pane.loading && pane.automations.iter().all(|auto| auto.id != other.id)
        })
        .await;
        self.check(
            cx,
            "a change elsewhere erased what the screen was telling the user",
            still,
        );
    }

    fn remove(&self, id: &str) {
        self.runtime
            .block_on(self.client.delete_automation(id))
            .expect("remove seeded automation");
    }
}

fn cron_trigger() -> Value {
    json!({
        "type": "cron",
        "expression": "0 9 * * 1",
        "timezone": "Asia/Seoul",
        "futureTrigger": { "jitter": 5 }
    })
}

fn session_action() -> Value {
    json!({
        "type": "start_session",
        "prompt": "ask",
        "title": "kept title",
        "provider": "provider-not-known-yet",
        "model": "model-not-known-yet",
        "effort": "high",
        "autonomy": "read_only",
        "futureAction": true
    })
}

async fn rename_keeps_everything(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let registered: Vec<String> = screen
        .runtime
        .block_on(screen.client.get_snapshot())
        .expect("read registered providers")
        .providers
        .into_iter()
        .map(|provider| provider.id)
        .collect();
    assert!(!registered.is_empty(), "the server listed no providers");
    println!("automation_edit_journey: registered providers {registered:?}");
    let sessions = registered.into_iter().map(|provider| {
        let mut action = session_action();
        action["provider"] = json!(provider);
        (cron_trigger(), action)
    });
    for (trigger, action) in [
        (
            json!({
                "type": "event",
                "event": "pr.merged",
                "filter": { "branches": ["main"] },
                "futureTrigger": 1
            }),
            json!({
                "type": "triage",
                "policy": { "comment": false, "autoStart": true },
                "instructions": "kept instructions",
                "model": "opus",
                "effort": "high",
                "autonomy": "read_only"
            }),
        ),
        (
            json!({ "type": "event", "event": "session.failed" }),
            json!({ "type": "message_pm", "message": "kept message" }),
        ),
        (cron_trigger(), session_action()),
        (
            json!({ "type": "trigger-not-known-yet", "path": "/hook" }),
            json!({ "type": "action-not-known-yet", "steps": [1, 2] }),
        ),
    ]
    .into_iter()
    .chain(sessions)
    {
        let seeded = screen.seed(trigger, action);
        screen.open(cx, &seeded.id).await;
        screen.retype(cx, AutoField::Name, "before", "after");
        screen.save(cx).await;
        let mut expected = seeded.clone();
        expected.name = "after".to_string();
        screen.expect_saved(expected);
        screen.remove(&seeded.id);
    }
}

async fn edits_change_only_what_was_touched(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let seeded = screen.seed(cron_trigger(), session_action());
    let mut expected = seeded.clone();

    screen.open(cx, &seeded.id).await;
    screen.retype(cx, AutoField::Description, "kept description", "new words");
    screen.save(cx).await;
    expected.description = Some("new words".to_string());
    screen.expect_saved(expected.clone());

    screen.open(cx, &seeded.id).await;
    screen.retype(cx, AutoField::Description, "new words", "");
    screen.save(cx).await;
    expected.description = Some(String::new());
    screen.expect_saved(expected.clone());

    screen.open(cx, &seeded.id).await;
    screen.retype(cx, AutoField::Cron, "0 9 * * 1", "5 8 * * 2");
    screen.save(cx).await;
    expected.trigger["expression"] = json!("5 8 * * 2");
    screen.expect_saved(expected.clone());

    screen.open(cx, &seeded.id).await;
    screen.retype(cx, AutoField::Prompt, "ask", "ask more");
    screen.save(cx).await;
    expected.action["prompt"] = json!("ask more");
    screen.expect_saved(expected.clone());

    screen.open(cx, &seeded.id).await;
    screen.act(cx, |pane, _, cx| pane.flip_enabled(cx));
    screen.save(cx).await;
    expected.enabled = false;
    screen.expect_saved(expected.clone());

    screen.open(cx, &seeded.id).await;
    screen.save(cx).await;
    let untouched = screen.read(&seeded.id);
    screen.open(cx, &seeded.id).await;
    screen.save(cx).await;
    assert_eq!(screen.read(&seeded.id), untouched);

    screen.remove(&seeded.id);
}

async fn trigger_changes_only_when_its_kind_is_picked(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let seeded = screen.seed(
        json!({ "type": "event", "event": "pr.merged", "filter": { "authors": ["me"] } }),
        json!({ "type": "triage", "instructions": "kept instructions" }),
    );
    screen.open(cx, &seeded.id).await;
    assert!(
        screen.shows("프로젝트: another-project") && screen.shows("이 화면에서 고칠 수 없습니다"),
        "{:?}",
        screen.probe.borrow()
    );
    screen.check(cx, "instructions were not loaded", |pane| {
        pane.composer_for(AutoField::Instructions).text() == "kept instructions"
    });
    assert!(
        !screen.shows("auto-field:Prompt"),
        "an action that takes no prompt must not offer a prompt field"
    );
    screen.act(cx, |pane, _, cx| {
        pane.pick_trigger(TriggerKindFilter::Manual, cx)
    });
    assert!(screen.shows("저장하면 지금 조건"));
    screen.act(cx, |pane, _, cx| {
        pane.pick_trigger(TriggerKindFilter::Event, cx)
    });
    assert!(!screen.shows("저장하면 지금 조건"));
    screen.save(cx).await;
    screen.expect_saved(seeded.clone());

    screen.open(cx, &seeded.id).await;
    screen.act(cx, |pane, _, cx| {
        pane.pick_trigger(TriggerKindFilter::Manual, cx)
    });
    screen.act(cx, |pane, _, cx| pane.save_editor(cx));
    screen.check(cx, "triage with manual trigger must be refused", |pane| {
        pane.editor_open && notice(pane).is_some_and(|text| text.contains("이벤트 조건에서만"))
    });
    screen.expect_saved(seeded.clone());
    screen.act(cx, |pane, _, _| pane.close_editor());
    screen.remove(&seeded.id);

    let msg_seeded = screen.seed(
        json!({ "type": "event", "event": "pr.merged", "filter": { "authors": ["me"] } }),
        json!({ "type": "message_pm", "message": "notify pm" }),
    );
    screen.open(cx, &msg_seeded.id).await;
    screen.act(cx, |pane, _, cx| {
        pane.pick_trigger(TriggerKindFilter::Manual, cx)
    });
    screen.save(cx).await;
    let mut expected = msg_seeded.clone();
    expected.trigger = json!({ "type": "manual" });
    screen.expect_saved(expected);
    screen.remove(&msg_seeded.id);
}

async fn edits_from_elsewhere_survive(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let seeded = screen.seed(cron_trigger(), session_action());
    screen.open(cx, &seeded.id).await;
    let mut elsewhere = seeded.clone();
    elsewhere.name = "renamed elsewhere".to_string();
    elsewhere.trigger["timezone"] = json!("UTC");
    elsewhere.action["model"] = json!("picked-elsewhere");
    elsewhere.target["projectId"] = json!("moved-elsewhere");
    elsewhere.guards["maxPerDay"] = json!(9);
    screen
        .runtime
        .block_on(screen.client.update_automation(
            &seeded.id,
            &UpdateAutomationRequest {
                name: Some(elsewhere.name.clone()),
                trigger: Some(elsewhere.trigger.clone()),
                action: Some(elsewhere.action.clone()),
                target: Some(elsewhere.target.clone()),
                guards: Some(elsewhere.guards.clone()),
                ..Default::default()
            },
        ))
        .expect("edit the same automation elsewhere");
    screen.retype(cx, AutoField::Prompt, "ask", "mine");
    screen.retype(cx, AutoField::Cron, "0 9 * * 1", "1 1 * * 1");
    screen.save(cx).await;
    elsewhere.action["prompt"] = json!("mine");
    elsewhere.trigger["expression"] = json!("1 1 * * 1");
    screen.expect_saved(elsewhere.clone());

    screen.open(cx, &seeded.id).await;
    let mut theirs = elsewhere.clone();
    theirs.action["prompt"] = json!("theirs");
    screen
        .runtime
        .block_on(screen.client.update_automation(
            &seeded.id,
            &UpdateAutomationRequest {
                action: Some(theirs.action.clone()),
                ..Default::default()
            },
        ))
        .expect("change the same prompt elsewhere");
    screen.retype(cx, AutoField::Prompt, "mine", "newer");
    screen.act(cx, |pane, _, cx| pane.save_editor(cx));
    let reported = |pane: &AutomationsPane| {
        !saving(pane) && pane.editor_open && notice(pane).is_some_and(|text| text.contains("요청"))
    };
    screen.wait(cx, "the clash to be reported", reported).await;
    screen.outlive_a_change_elsewhere(cx, reported).await;
    screen.expect_saved(theirs.clone());
    screen.save(cx).await;
    theirs.action["prompt"] = json!("newer");
    screen.expect_saved(theirs);
    screen.remove(&seeded.id);
}

async fn deleted_elsewhere_is_explained(screen: &Screen<'_>, cx: &mut AsyncApp) {
    for step in ["open", "save", "wait"] {
        let seeded = screen.seed(cron_trigger(), session_action());
        if step == "open" {
            screen.remove(&seeded.id);
            screen.act(cx, |pane, _, cx| pane.open_edit_editor(&seeded, cx));
        } else {
            screen.open(cx, &seeded.id).await;
            screen.remove(&seeded.id);
        }
        if step == "save" {
            screen.retype(cx, AutoField::Name, "before", "after");
            screen.act(cx, |pane, _, cx| pane.save_editor(cx));
        }
        let explained = |pane: &AutomationsPane| {
            !saving(pane)
                && !pane.editor_open
                && pane
                    .error_message
                    .as_deref()
                    .is_some_and(|text| text.contains("삭제되어"))
        };
        screen
            .wait(cx, "the deletion to be explained", explained)
            .await;
        screen.outlive_a_change_elsewhere(cx, explained).await;
    }
}

async fn typing_after_save_is_kept(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let kept = |pane: &AutomationsPane| {
        pane.editor_open
            && notice(pane).is_some_and(|text| text.contains("아직 저장하지 않았습니다"))
    };
    let seeded = screen.seed(cron_trigger(), session_action());
    screen.open(cx, &seeded.id).await;
    screen.retype(cx, AutoField::Name, "before", "first");
    screen.act(cx, |pane, _, cx| pane.save_editor(cx));
    screen.retype(cx, AutoField::Prompt, "ask", "ask more");
    screen.act(cx, |pane, _, cx| pane.save_editor(cx));
    screen
        .wait(cx, "the first save to finish", |pane| !saving(pane))
        .await;
    screen.check(cx, "text typed after save was dropped", kept);
    let mut expected = seeded.clone();
    expected.name = "first".to_string();
    screen.expect_saved(expected.clone());
    screen.save(cx).await;
    expected.action["prompt"] = json!("ask more");
    screen.expect_saved(expected);
    screen.remove(&seeded.id);

    screen.act(cx, |pane, _, cx| pane.open_create_editor(cx));
    screen.retype(cx, AutoField::Name, "", "made");
    screen.retype(cx, AutoField::Prompt, "", "do it");
    screen.act(cx, |pane, _, cx| pane.save_editor(cx));
    screen.retype(cx, AutoField::Name, "made", "made once");
    screen.act(cx, |pane, _, cx| pane.save_editor(cx));
    screen
        .wait(cx, "the creation to finish", |pane| !saving(pane))
        .await;
    screen.check(cx, "text typed while creating was dropped", kept);
    screen.save(cx).await;
    let made = screen
        .runtime
        .block_on(screen.client.list_all_automations(None))
        .expect("list created automations");
    assert_eq!(
        made.iter()
            .map(|auto| (auto.name.as_str(), &auto.action["prompt"]))
            .collect::<Vec<_>>(),
        [("made once", &json!("do it"))]
    );
    screen.remove(&made[0].id);
}

async fn late_answers_leave_the_open_editor_alone(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let gate = Gate::before(screen.client);
    for (deleted, typed) in [(false, true), (false, false), (true, true), (true, false)] {
        let seeded = screen.seed(cron_trigger(), session_action());
        screen.open(cx, &seeded.id).await;
        screen.act(cx, |pane, _, cx| {
            pane.set_context(
                Some(gate.client.clone()),
                Some("proj-nav-1".to_string()),
                None,
                cx,
            )
        });
        screen
            .wait(cx, "the gated list", |pane| !pane.loading)
            .await;
        let closed = gate.hold(format!("GET /api/automations/{} ", seeded.id));
        let opened = gate.hold("POST /api/automations ".to_string());
        screen.retype(cx, AutoField::Name, "before", "late");
        screen.act(cx, |pane, _, cx| pane.save_editor(cx));
        screen.act(cx, |pane, _, cx| {
            pane.close_editor();
            pane.open_create_editor(cx);
            pane.status_message = None;
        });
        if typed {
            screen.retype(cx, AutoField::Name, "", "mine");
        }
        screen.act(cx, |pane, _, cx| pane.save_editor(cx));
        screen.show(cx, CenterMode::Reports);
        if deleted {
            screen.remove(&seeded.id);
        }
        drop(closed);
        screen
            .wait(cx, "the late answer to refresh the list", |pane| {
                if deleted {
                    !pane.loading && pane.automations.is_empty()
                } else {
                    pane.automations.iter().any(|auto| auto.name == "late")
                }
            })
            .await;
        screen.check(cx, "a late answer touched the open editor", |pane| {
            pane.editor_open
                && saving(pane) == typed
                && notice(pane).is_some() != typed
                && notice(pane).is_none_or(|text| text.contains("이름을 입력"))
                && pane.status_message.is_none()
                && closed_failure(pane).is_some_and(|text| text.contains("before")) == deleted
        });
        drop(opened);
        if typed {
            screen
                .wait(cx, "the open editor to finish saving", |pane| {
                    !saving(pane) && !pane.editor_open
                })
                .await;
        }
        screen.act(cx, |pane, _, cx| {
            pane.close_editor();
            pane.press_refresh(cx);
        });
        let left = screen
            .runtime
            .block_on(screen.client.list_all_automations(None))
            .expect("list automations");
        assert_eq!(left.len(), usize::from(!deleted) + usize::from(typed));
        for auto in left {
            screen.remove(&auto.id);
        }
        screen.show(cx, CenterMode::Automations);
    }
}

async fn a_failed_save_is_told_until_it_is_seen(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let gate = Gate::before(screen.client);
    let seeded = screen.seed(cron_trigger(), session_action());
    screen.open(cx, &seeded.id).await;
    screen.act(cx, |pane, _, cx| {
        pane.set_context(
            Some(gate.client.clone()),
            Some("proj-nav-1".to_string()),
            None,
            cx,
        )
    });
    screen
        .wait(cx, "the gated list", |pane| !pane.loading)
        .await;
    let closed = gate.hold(format!("GET /api/automations/{} ", seeded.id));
    screen.retype(cx, AutoField::Name, "before", "lost");
    screen.act(cx, |pane, _, cx| pane.save_editor(cx));
    screen.act(cx, |pane, _, _| pane.close_editor());
    screen.show(cx, CenterMode::Reports);
    screen.remove(&seeded.id);
    drop(closed);
    screen
        .wait(cx, "the closed save to fail", |pane| {
            !pane.loading && pane.automations.is_empty() && closed_failure(pane).is_some()
        })
        .await;

    screen.show(cx, CenterMode::Automations);
    screen
        .wait(cx, "the list to come back", |pane| !pane.loading)
        .await;
    screen.still_tells_the_failed_save(cx, "coming back to the screen");

    let other = screen.seed(cron_trigger(), session_action());
    screen.open(cx, &other.id).await;
    screen.still_tells_the_failed_save(cx, "opening another automation");
    screen.retype(cx, AutoField::Name, "before", "after");
    screen.save(cx).await;
    screen
        .wait(cx, "the saved name in the list", |pane| {
            !pane.loading && pane.automations.iter().any(|auto| auto.name == "after")
        })
        .await;
    screen.still_tells_the_failed_save(cx, "saving another automation");
    screen.check(cx, "the other save was not confirmed", |pane| {
        pane.status_message.as_deref() == Some("자동화를 수정했습니다.")
    });
    screen.remove(&other.id);

    screen.act(cx, |pane, _, cx| pane.press_refresh(cx));
    assert!(
        !screen.shows("닫은 자동화 'before'"),
        "a failure that was seen must go away"
    );
    screen
        .wait(cx, "the refreshed list", |pane| {
            !pane.loading && pane.automations.is_empty()
        })
        .await;
}

async fn every_failed_save_is_told(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let gate = Gate::before(screen.client);
    screen.act(cx, |pane, _, cx| {
        pane.set_context(
            Some(gate.client.clone()),
            Some("proj-nav-1".to_string()),
            None,
            cx,
        )
    });
    let saved = screen.seed(cron_trigger(), session_action());
    screen.open(cx, &saved.id).await;
    screen.retype(cx, AutoField::Name, "before", "after");
    screen.save(cx).await;
    screen.remove(&saved.id);
    let same_name = [(); 2].map(|()| screen.seed(cron_trigger(), session_action()));
    screen.act(cx, |pane, _, cx| pane.reload(cx));
    screen
        .wait(cx, "both automations in the list", |pane| {
            !pane.loading
                && same_name
                    .iter()
                    .all(|auto| pane.automations.iter().any(|item| item.id == auto.id))
        })
        .await;
    let mut closed = Vec::new();
    for auto in &same_name {
        screen.act(cx, |pane, _, cx| pane.open_edit_editor(auto, cx));
        screen
            .wait(cx, "the editor to load", |pane| !pane.edit_loading)
            .await;
        closed.push(gate.hold(format!("GET /api/automations/{} ", auto.id)));
        screen.retype(cx, AutoField::Name, "before", "lost");
        screen.act(cx, |pane, _, cx| pane.save_editor(cx));
        screen.act(cx, |pane, _, _| pane.close_editor());
    }
    screen.check(cx, "the earlier save was not confirmed", |pane| {
        pane.status_message.as_deref() == Some("자동화를 수정했습니다.")
    });
    screen.show(cx, CenterMode::Reports);
    for auto in &same_name {
        screen.remove(&auto.id);
    }
    for release in closed {
        screen.act(cx, |pane, _, _| pane.automations = same_name.to_vec());
        drop(release);
        screen
            .wait(cx, "a closed save to fail", |pane| {
                !pane.loading && pane.automations.is_empty() && closed_failure(pane).is_some()
            })
            .await;
    }
    let told = screen
        .pane
        .read_with(cx, |pane, _| {
            (pane.closed_failures.len(), pane.status_message.clone())
        })
        .expect("read automations pane");
    assert_eq!(
        told,
        (2, None),
        "failed saves were not all told on their own"
    );
    screen.show(cx, CenterMode::Automations);
    screen
        .wait(cx, "the list to come back", |pane| !pane.loading)
        .await;
    screen.draw(cx);
    let shown = screen
        .probe
        .borrow()
        .iter()
        .filter(|(text, _)| text.contains("닫은 자동화 'before'"))
        .count();
    assert_eq!(shown, 2, "both failed saves must be on the screen");
    screen.act(cx, |pane, _, cx| pane.press_refresh(cx));
}

async fn text_longer_than_the_field_is_not_cut(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let long = |end: &str| format!("{}{end}", "가".repeat(100_000));
    let mut action = session_action();
    action["prompt"] = json!(long("mine"));
    let seeded = screen.seed(cron_trigger(), action.clone());
    screen.open(cx, &seeded.id).await;
    screen.check(
        cx,
        "the field was expected to hold less than this",
        |pane| pane.composer_for(AutoField::Prompt).text().len() < long("mine").len(),
    );
    screen.retype(cx, AutoField::Name, "before", "after");
    screen.save(cx).await;
    let mut expected = seeded.clone();
    expected.name = "after".to_string();
    screen.expect_uncut(&expected);

    screen.open(cx, &seeded.id).await;
    action["prompt"] = json!(long("theirs"));
    let mut theirs = screen.change_elsewhere(
        &seeded.id,
        UpdateAutomationRequest {
            action: Some(action.clone()),
            ..Default::default()
        },
    );
    screen.retype(cx, AutoField::Name, "after", "again");
    screen.save(cx).await;
    theirs.name = "again".to_string();
    screen.expect_uncut(&theirs);

    screen.open(cx, &seeded.id).await;
    action["prompt"] = json!(long("newest"));
    let newest = screen.change_elsewhere(
        &seeded.id,
        UpdateAutomationRequest {
            action: Some(action),
            ..Default::default()
        },
    );
    screen.retype(cx, AutoField::Prompt, "가", "");
    screen.act(cx, |pane, _, cx| pane.save_editor(cx));
    screen
        .wait(cx, "the save to be refused", |pane| !saving(pane))
        .await;
    screen.check(
        cx,
        "a change past the end of the field was hidden",
        |pane| pane.editor_open && notice(pane).is_some_and(|text| text.contains("요청")),
    );
    screen.expect_uncut(&newest);
    screen.act(cx, |pane, _, _| pane.close_editor());
    screen.remove(&seeded.id);
}

async fn an_action_without_a_request_takes_no_text(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let asked = screen.seed(cron_trigger(), session_action());
    screen.open(cx, &asked.id).await;
    screen.act(cx, |pane, window, cx| {
        pane.focus_field(AutoField::Prompt, window, cx)
    });
    screen.act(cx, |pane, _, _| pane.close_editor());
    screen.remove(&asked.id);
    let triage = screen.seed(
        cron_trigger(),
        json!({ "type": "triage", "instructions": "kept instructions" }),
    );
    screen.open(cx, &triage.id).await;
    screen.act(cx, |pane, _, cx| pane.paste("pasted", cx));
    screen.key(cx, "x", Some("x".to_string()));
    assert!(
        !screen.shows("auto-field:Prompt"),
        "pasting brought back a request field that cannot be saved"
    );
    screen.check(cx, "hidden text was taken", |pane| {
        pane.composer_for(AutoField::Prompt).text().is_empty()
    });
    screen.retype(cx, AutoField::Name, "before", "after");
    screen.save(cx).await;
    let mut expected = triage.clone();
    expected.name = "after".to_string();
    screen.expect_saved(expected);
    screen.remove(&triage.id);
}

async fn clash_while_loading_is_reported(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let seeded = screen.seed(cron_trigger(), session_action());
    screen.list(cx, &seeded.id).await;
    let mut action = session_action();
    action["prompt"] = json!("theirs");
    let mut theirs = screen.change_elsewhere(
        &seeded.id,
        UpdateAutomationRequest {
            action: Some(action),
            ..Default::default()
        },
    );
    screen.act(cx, |pane, _, cx| pane.open_edit_editor(&seeded, cx));
    screen.retype(cx, AutoField::Prompt, "ask", "mine");
    screen
        .wait(cx, "the latest automation", |pane| !pane.edit_loading)
        .await;
    screen.check(cx, "a clash found while loading was hidden", |pane| {
        pane.editor_open && notice(pane).is_some_and(|text| text.contains("요청"))
    });
    screen.expect_saved(theirs.clone());
    screen.save(cx).await;
    theirs.action["prompt"] = json!("mine");
    screen.expect_saved(theirs);
    screen.remove(&seeded.id);
}

async fn a_request_that_lost_its_action_is_not_dropped(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let seeded = screen.seed(cron_trigger(), session_action());
    screen.open(cx, &seeded.id).await;
    let mut theirs = screen.change_elsewhere(
        &seeded.id,
        UpdateAutomationRequest {
            action: Some(json!({ "type": "triage", "instructions": "theirs" })),
            ..Default::default()
        },
    );
    screen.retype(cx, AutoField::Name, "before", "after");
    screen.retype(cx, AutoField::Prompt, "ask", "mine");
    screen.act(cx, |pane, _, cx| pane.save_editor(cx));
    screen
        .wait(cx, "the save to be refused", |pane| !saving(pane))
        .await;
    screen.check(cx, "the lost request was not explained", |pane| {
        pane.editor_open
            && pane.composer_for(AutoField::Prompt).text() == "mine"
            && notice(pane).is_some_and(|text| {
                text.contains("요청은 저장할 수 없") && !text.contains("이 화면의 값으로")
            })
    });
    screen.draw(cx);
    assert!(screen.shows("auto-field:Prompt"));
    screen.expect_saved(theirs.clone());
    screen.save(cx).await;
    theirs.name = "after".to_string();
    screen.expect_saved(theirs);
    screen.remove(&seeded.id);
}

async fn a_warning_lives_as_long_as_its_editor(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let seeded = screen.seed(cron_trigger(), session_action());
    screen.open(cx, &seeded.id).await;
    let theirs = screen.change_elsewhere(
        &seeded.id,
        UpdateAutomationRequest {
            description: Some("theirs".to_string()),
            ..Default::default()
        },
    );
    screen.retype(cx, AutoField::Description, "kept description", "mine");
    screen.act(cx, |pane, _, cx| pane.save_editor(cx));
    let warned = |pane: &AutomationsPane| {
        pane.editor_open && notice(pane).is_some_and(|text| text.contains("설명"))
    };
    screen
        .wait(cx, "the save to be refused", |pane| !saving(pane))
        .await;
    screen.check(cx, "the clash was not reported", warned);
    let upcoming = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: [(
            CapabilityId::AutomationsUpcoming.id().to_string(),
            CapabilityState::Available,
        )]
        .into(),
        ..Default::default()
    };
    for step in ["project", "context", "capabilities"] {
        screen.act(cx, |pane, _, cx| match step {
            "project" => pane.sync_project_context(Some("another-project".to_string()), None, cx),
            "context" => pane.set_context(
                Some(screen.client.clone()),
                Some("proj-nav-1".to_string()),
                None,
                cx,
            ),
            _ => {
                pane.set_capabilities(None, cx);
                pane.set_capabilities(Some(upcoming.clone()), cx);
            }
        });
        screen.wait(cx, step, |pane| !pane.loading).await;
        screen.check(cx, step, warned);
    }
    screen.act(cx, |pane, _, _| pane.close_editor());
    screen.check(cx, "the warning outlived its editor", |pane| {
        !pane.editor_open && notice(pane).is_none() && pane.error_message.is_none()
    });
    screen.expect_saved(theirs);
    screen.remove(&seeded.id);
}

async fn nothing_to_keep_shows_no_box(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let plain = screen
        .runtime
        .block_on(screen.client.create_automation(&CreateAutomationRequest {
            name: "plain".to_string(),
            description: None,
            enabled: true,
            trigger: json!({ "type": "manual" }),
            action: json!({ "type": "prompt", "prompt": "ask" }),
            target: json!({}),
            guards: json!({}),
            work_key: None,
        }))
        .expect("create a plain automation");
    screen.open(cx, &plain.id).await;
    screen.draw(cx);
    assert!(screen.shows("auto-field:Prompt"));
    assert!(
        !screen.shows("이 화면에서 고칠 수 없습니다"),
        "an empty box is shown for {plain:?}"
    );
    screen.act(cx, |pane, _, _| pane.close_editor());
    screen.remove(&plain.id);
}

async fn create_toggle_and_delete_still_work(screen: &Screen<'_>, cx: &mut AsyncApp) {
    screen.act(cx, |pane, _, cx| pane.open_create_editor(cx));
    screen.retype(cx, AutoField::Name, "", "made here");
    screen.retype(cx, AutoField::Prompt, "", "do it");
    screen.act(cx, |pane, _, cx| {
        pane.pick_trigger(TriggerKindFilter::Event, cx)
    });
    screen.save(cx).await;
    screen
        .wait(cx, "the new automation in the list", |pane| {
            pane.automations.len() == 1 && pane.automations[0].name == "made here"
        })
        .await;
    let id = screen
        .pane
        .read_with(cx, |pane, _| pane.automations[0].id.clone())
        .expect("read new automation");
    let created = screen.read(&id);
    assert_eq!(created.trigger["type"], "event");
    assert!(created.trigger["event"].is_string());
    assert_eq!(
        (&created.action, &created.target, &created.guards),
        (
            &json!({ "type": "prompt", "prompt": "do it" }),
            &json!({ "projectId": "proj-nav-1" }),
            &json!({})
        )
    );
    assert!(created.enabled && created.description.is_none());

    screen.act(cx, |pane, _, cx| pane.toggle_enabled(id.clone(), false, cx));
    screen
        .wait(cx, "the row to turn off", |pane| {
            !pane.busy && pane.automations.iter().all(|auto| !auto.enabled)
        })
        .await;
    let mut expected = created;
    expected.enabled = false;
    screen.expect_saved(expected);

    screen.act(cx, |pane, _, cx| pane.delete_item(id.clone(), cx));
    screen
        .wait(cx, "the row to disappear", |pane| {
            !pane.busy && !pane.loading && pane.automations.is_empty()
        })
        .await;
    assert!(
        screen
            .runtime
            .block_on(screen.client.list_all_automations(None))
            .expect("list after delete")
            .is_empty()
    );
}

async fn event_triggers_filters_actions_and_guards_journey(screen: &Screen<'_>, cx: &mut AsyncApp) {
    let ext_caps = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: [(
            CapabilityId::AutomationsExtendedGuards.id().to_string(),
            CapabilityState::Available,
        )]
        .into(),
        ..Default::default()
    };
    screen.act(cx, |pane, _, cx| {
        pane.set_capabilities(Some(ext_caps.clone()), cx);
        pane.open_create_editor(cx);
        pane.pick_trigger(TriggerKindFilter::Event, cx);
        pane.pick_event("pr.checks_failed", cx);
        pane.pick_action(ActionKind::MessagePm, cx);
        pane.pick_overlap_policy("queue", cx);
        pane.flip_quiet_hours(cx);
        pane.flip_catch_up(cx);
    });
    screen.retype(cx, AutoField::Name, "", "r2 journey");
    screen.retype(cx, AutoField::FilterBranches, "", "main, release");
    screen.retype(cx, AutoField::FilterLabels, "", "ci");
    screen.retype(cx, AutoField::FilterAuthors, "", "alice");
    screen.retype(cx, AutoField::Message, "", "checks failed");
    screen.retype(cx, AutoField::GuardMaxConcurrent, "", "2");
    screen.retype(cx, AutoField::GuardMaxPerDay, "", "5");
    screen.save(cx).await;
    screen
        .wait(cx, "the r2 automation in the list", |pane| {
            pane.automations
                .iter()
                .any(|auto| auto.name == "r2 journey")
        })
        .await;
    let id = screen
        .pane
        .read_with(cx, |pane, _| {
            pane.automations
                .iter()
                .find(|auto| auto.name == "r2 journey")
                .expect("created r2 automation")
                .id
                .clone()
        })
        .expect("read r2 automation id");
    let created = screen.read(&id);
    assert_eq!(created.trigger["event"], "pr.checks_failed");
    assert_eq!(
        created.trigger["filter"]["branches"],
        json!(["main", "release"])
    );
    assert_eq!(created.trigger["filter"]["labels"], json!(["ci"]));
    assert_eq!(created.trigger["filter"]["authors"], json!(["alice"]));
    assert_eq!(
        created.action,
        json!({ "type": "message_pm", "message": "checks failed" })
    );
    assert_eq!(created.guards["overlapPolicy"], "queue");
    assert_eq!(created.guards["maxConcurrent"], 2);
    assert_eq!(created.guards["maxPerDay"], 5);
    assert_eq!(
        created.guards["quietHours"],
        json!({ "start": "22:00", "end": "07:00" })
    );
    assert_eq!(created.guards["catchUpMissed"], true);

    screen.open(cx, &id).await;
    screen.act(cx, |pane, _, cx| {
        pane.pick_event("issue.opened", cx);
        pane.pick_action(ActionKind::Triage, cx);
        pane.flip_triage_flag("comment", cx);
        pane.flip_triage_flag("closeRejected", cx);
        pane.flip_triage_flag("autoStart", cx);
    });
    screen.retype(cx, AutoField::Instructions, "checks failed", "triage now");
    screen.retype(cx, AutoField::GuardMaxConcurrent, "2", "");
    screen.save(cx).await;
    let updated = screen.read(&id);
    assert_eq!(updated.trigger["event"], "issue.opened");
    assert!(updated.trigger["filter"].get("branches").is_none());
    assert_eq!(updated.trigger["filter"]["labels"], json!(["ci"]));
    assert_eq!(updated.trigger["filter"]["authors"], json!(["alice"]));
    assert_eq!(updated.action["type"], "triage");
    assert_eq!(updated.action["instructions"], "triage now");
    assert_eq!(
        updated.action["policy"],
        json!({ "comment": false, "closeRejected": true, "autoStart": true })
    );
    assert!(updated.guards.get("maxConcurrent").is_none());
    assert_eq!(updated.guards["maxPerDay"], 5);

    screen.act(cx, |pane, _, cx| pane.set_capabilities(None, cx));
    screen.open(cx, &id).await;
    screen.act(cx, |pane, window, cx| {
        pane.focus_field(AutoField::GuardMaxConcurrent, window, cx);
        pane.paste("99", cx);
        pane.pick_overlap_policy("run-anyway", cx);
    });
    screen.save(cx).await;
    let after_cap_off = screen.read(&id);
    assert_eq!(after_cap_off.guards["overlapPolicy"], "run-anyway");
    assert!(after_cap_off.guards.get("maxConcurrent").is_none());
    assert_eq!(after_cap_off.guards["maxPerDay"], 5);
    assert_eq!(after_cap_off.guards["catchUpMissed"], true);
    assert_eq!(
        after_cap_off.guards["quietHours"],
        json!({ "start": "22:00", "end": "07:00" })
    );

    screen.remove(&id);
    screen.act(cx, |pane, _, cx| {
        pane.set_capabilities(Some(ext_caps), cx);
        pane.press_refresh(cx);
    });
    screen
        .wait(cx, "the r2 automation removal", |pane| {
            !pane.loading && pane.automations.iter().all(|auto| auto.id != id)
        })
        .await;
}

pub(super) async fn verify(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    win: AnyWindowHandle,
    client: &DeskClient,
    runtime: &Runtime,
) {
    for item in runtime
        .block_on(client.list_all_automations(None))
        .expect("list automations")
    {
        runtime
            .block_on(client.delete_automation(&item.id))
            .expect("clear automation");
    }
    let probe = ChildLayoutProbe::default();
    let pane = win
        .update(cx, |_, window, cx| {
            app.update(cx, |app, cx| {
                app.switch_session_submode(CenterMode::Automations, window, cx);
                app.automations_pane.update(cx, |pane, _| {
                    pane.layout_probe = Some(probe.clone());
                });
                app.automations_pane.clone()
            })
        })
        .expect("open automations from the app");
    let screen = Screen {
        app,
        pane,
        probe,
        win,
        client,
        runtime,
    };
    rename_keeps_everything(&screen, cx).await;
    edits_change_only_what_was_touched(&screen, cx).await;
    trigger_changes_only_when_its_kind_is_picked(&screen, cx).await;
    edits_from_elsewhere_survive(&screen, cx).await;
    deleted_elsewhere_is_explained(&screen, cx).await;
    typing_after_save_is_kept(&screen, cx).await;
    late_answers_leave_the_open_editor_alone(&screen, cx).await;
    a_failed_save_is_told_until_it_is_seen(&screen, cx).await;
    every_failed_save_is_told(&screen, cx).await;
    text_longer_than_the_field_is_not_cut(&screen, cx).await;
    an_action_without_a_request_takes_no_text(&screen, cx).await;
    clash_while_loading_is_reported(&screen, cx).await;
    a_request_that_lost_its_action_is_not_dropped(&screen, cx).await;
    a_warning_lives_as_long_as_its_editor(&screen, cx).await;
    nothing_to_keep_shows_no_box(&screen, cx).await;
    create_toggle_and_delete_still_work(&screen, cx).await;
    event_triggers_filters_actions_and_guards_journey(&screen, cx).await;
    println!("automation_edit_journey: PASSED");
}
