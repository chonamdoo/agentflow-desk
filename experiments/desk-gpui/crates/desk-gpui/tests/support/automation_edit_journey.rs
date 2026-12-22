use std::time::{Duration, Instant};

use desk_protocol::{
    AutomationRecord, CreateAutomationRequest, DeskClient, UpdateAutomationRequest,
};
use gpui::{AnyWindowHandle, AsyncApp, Context, Entity, Keystroke, Modifiers, Window, px};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::automations_pane::{AutoField, AutomationsPane, TriggerKindFilter};
use crate::ui_components::ChildLayoutProbe;
use crate::{CenterMode, DeskApp};

struct Screen<'a> {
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
                    pane.error_message.clone(),
                    pane.status_message.clone()
                ))
            );
            cx.background_executor()
                .timer(Duration::from_millis(15))
                .await;
        }
    }

    async fn open(&self, cx: &mut AsyncApp, id: &str) {
        self.pane
            .update(cx, |pane, cx| pane.reload(cx))
            .expect("reload automations");
        self.wait(cx, "the seeded automation alone in the list", |pane| {
            pane.automations.len() == 1 && pane.automations[0].id == id
        })
        .await;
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
        self.wait(cx, "save to finish", |pane| !pane.busy && !pane.editor_open)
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
        self.pane
            .read_with(cx, |pane, _| {
                assert!(
                    still(pane),
                    "a change elsewhere erased what the screen was telling the user: {:?}",
                    pane.error_message
                );
            })
            .expect("read automations pane");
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
    ] {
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
        screen.shows("이벤트: pr.merged")
            && screen.shows("종류: triage")
            && screen.shows("kept instructions")
            && screen.shows("프로젝트: another-project")
            && screen.shows("이 화면에서 고칠 수 없습니다"),
        "{:?}",
        screen.probe.borrow()
    );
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
    screen.save(cx).await;
    let mut expected = seeded.clone();
    expected.trigger = json!({ "type": "manual" });
    screen.expect_saved(expected);
    screen.remove(&seeded.id);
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
        !pane.busy
            && pane.editor_open
            && pane
                .error_message
                .as_deref()
                .is_some_and(|text| text.contains("요청"))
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
            !pane.busy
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
    create_toggle_and_delete_still_work(&screen, cx).await;
    println!("automation_edit_journey: PASSED");
}
