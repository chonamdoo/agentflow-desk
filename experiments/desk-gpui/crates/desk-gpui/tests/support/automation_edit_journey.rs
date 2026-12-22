use std::time::{Duration, Instant};

use desk_protocol::{AutomationRecord, CreateAutomationRequest, DeskClient};
use gpui::{AnyWindowHandle, AsyncApp, Context, Entity, Keystroke, Modifiers, Window};
use serde_json::{Value, json};

use crate::automations_pane::{AutoField, AutomationsPane};
use crate::ui_components::ChildLayoutProbe;
use crate::{CenterMode, DeskApp};

struct Screen<'a> {
    pane: Entity<AutomationsPane>,
    probe: ChildLayoutProbe,
    win: AnyWindowHandle,
    client: &'a DeskClient,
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

    async fn seed(&self, trigger: Value, action: Value) -> AutomationRecord {
        let created = self
            .client
            .create_automation(&CreateAutomationRequest {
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
            })
            .await
            .expect("seed automation");
        self.read(&created.id).await
    }

    async fn read(&self, id: &str) -> AutomationRecord {
        self.client
            .get_automation(id)
            .await
            .expect("read automation back")
    }

    async fn expect_saved(&self, mut expected: AutomationRecord) {
        let saved = self.read(&expected.id).await;
        expected.updated_at = saved.updated_at.clone();
        assert_eq!(saved, expected);
    }

    async fn remove(&self, id: &str) {
        self.client
            .delete_automation(id)
            .await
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
        let seeded = screen.seed(trigger, action).await;
        screen.open(cx, &seeded.id).await;
        screen.retype(cx, AutoField::Name, "before", "after");
        screen.save(cx).await;
        let mut expected = seeded.clone();
        expected.name = "after".to_string();
        screen.expect_saved(expected).await;
        screen.remove(&seeded.id).await;
    }
}

pub(super) async fn verify(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    win: AnyWindowHandle,
    client: &DeskClient,
) {
    for item in client
        .list_all_automations(None)
        .await
        .expect("list automations")
    {
        client
            .delete_automation(&item.id)
            .await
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
    };
    rename_keeps_everything(&screen, cx).await;
    println!("automation_edit_journey: PASSED");
}
