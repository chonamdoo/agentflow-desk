use super::*;
use crate::routine_modal::{BotWorkflowsLoadState, RoutineField};
use crate::settings_pane::settings_auto_context::AutoContext;

const WAIT: Duration = Duration::from_secs(15);
const WORDS: &str = "평일 아침 9시에 검토할 PR 알려 줘";

pub(super) struct Screen<'a> {
    pub(super) app: &'a Entity<DeskApp>,
    pub(super) window: AnyWindowHandle,
    pub(super) open: &'a async_channel::Sender<BackendMsg>,
    pub(super) bot_id: &'a str,
    pub(super) token: &'a str,
}

type Switches = (bool, bool, bool);

impl Screen<'_> {
    fn shown(&self, cx: &mut AsyncApp) -> Switches {
        self.app
            .read_with(cx, |app, cx| {
                let settings = &app.settings_pane.read(cx).settings;
                (
                    settings.sessions.conversation_quote,
                    settings.sessions.approved_recall,
                    settings.skills.auto_load,
                )
            })
            .expect("read the switches")
    }

    fn saved(&self, base_url: &str) -> Switches {
        let (status, body) = http_json(base_url, "GET", "/api/settings", Some(self.token), None);
        assert_eq!(status, 200, "{body}");
        let settings = body.get("settings").unwrap_or(&body);
        let on = |group: &str, key: &str, unset: bool| {
            settings
                .get(group)
                .and_then(|group| group.get(key))
                .map_or(unset, |value| value.as_bool().expect("a switch value"))
        };
        (
            on("sessions", "conversationQuote", false),
            on("sessions", "approvedRecall", false),
            on("skills", "autoLoad", true),
        )
    }

    fn press(&self, cx: &mut AsyncApp, choice: AutoContext) {
        self.app
            .update(cx, |app, cx| {
                app.settings_pane
                    .update(cx, |pane, cx| pane.toggle_auto_context(choice, cx));
            })
            .expect("press the switch");
    }

    async fn press_refused(&self, cx: &mut AsyncApp, choice: AutoContext) {
        let kept = self.shown(cx);
        self.app
            .update(cx, |app, cx| {
                app.settings_pane.update(cx, |pane, _| pane.notice = None);
            })
            .expect("clear the notice");
        self.press(cx, choice);
        wait_for(cx, "switch refused with a reason", WAIT, |cx| {
            let refused = self
                .app
                .read_with(cx, |app, cx| {
                    let notice = &app.settings_pane.read(cx).notice;
                    notice.as_ref().is_some_and(|(_, failed)| *failed)
                })
                .unwrap_or(false);
            refused && self.shown(cx) == kept
        })
        .await;
    }

    fn routines_for(&self, base_url: &str, bot_id: &str) -> Vec<Value> {
        let path = format!("/api/bots/{bot_id}/routines");
        let (status, body) = http_json(base_url, "GET", &path, Some(self.token), None);
        assert_eq!(status, 200, "{body}");
        body["routines"].as_array().expect("routines").clone()
    }

    fn routines(&self, base_url: &str) -> Vec<Value> {
        self.routines_for(base_url, self.bot_id)
    }

    async fn open_schedule_detail(&self, cx: &mut AsyncApp, bot_id: &str, routine_id: &str) {
        self.app
            .read_with(cx, |app, _| {
                app.backend
                    .open_schedule_routine_for_edit(bot_id.to_string(), routine_id.to_string());
            })
            .expect("request routine detail");
        wait_for(cx, "schedule detail form", WAIT, |cx| {
            self.app
                .read_with(cx, |app, cx| {
                    app.show_routine_modal
                        && app
                            .routine_modal
                            .read(cx)
                            .state
                            .editing_routine_id
                            .as_deref()
                            == Some(routine_id)
                })
                .unwrap_or(false)
        })
        .await;
    }

    pub(super) async fn verify_schedule_controls(
        &self,
        cx: &mut AsyncApp,
        base_url: &str,
        second_bot_id: &str,
    ) {
        let initial = self.routines(base_url);
        assert_eq!(initial.len(), 1, "{initial:?}");
        let routine_id = initial[0]["routineId"]
            .as_str()
            .expect("routineId")
            .to_string();
        assert_eq!(initial[0]["paused"], true, "{initial:?}");

        self.open_new_schedule(cx).await;
        wait_for(cx, "initial bot workflows fetched", WAIT, |cx| {
            self.app
                .read_with(cx, |app, cx| {
                    matches!(
                        app.routine_modal
                            .read(cx)
                            .state
                            .workflows_state_for(self.bot_id),
                        Some(BotWorkflowsLoadState::Loaded(_))
                    )
                })
                .unwrap_or(false)
        })
        .await;
        self.app
            .update(cx, |app, cx| {
                app.routine_modal.update(cx, |modal, cx| {
                    modal.state.select_bot(second_bot_id.to_string());
                    modal
                        .state
                        .title_composer
                        .replace_text_in_range(None, "보조 봇 점검");
                    cx.notify();
                });
            })
            .expect("switch target bot");
        self.enter(cx, RoutineField::Title, None);
        wait_for(cx, "second bot schedule saved", WAIT, |cx| {
            self.app
                .read_with(cx, |app, _| !app.show_routine_modal)
                .unwrap_or(false)
        })
        .await;
        let second = self.routines_for(base_url, second_bot_id);
        assert_eq!(second.len(), 1, "{second:?}");
        assert_eq!(second[0]["title"], "보조 봇 점검", "{second:?}");
        assert_eq!(second[0]["paused"], true, "{second:?}");
        assert_eq!(self.routines(base_url).len(), 1);

        self.open_schedule_detail(cx, self.bot_id, &routine_id)
            .await;
        self.app
            .update(cx, |app, cx| {
                app.routine_modal.update(cx, |modal, cx| {
                    modal.state.paused = false;
                    cx.notify();
                });
            })
            .expect("toggle detail resume");
        self.enter(cx, RoutineField::Title, None);
        wait_for(cx, "detail resume saved", WAIT, |cx| {
            self.app
                .read_with(cx, |app, _| !app.show_routine_modal)
                .unwrap_or(false)
        })
        .await;
        let resumed = self.routines(base_url);
        assert_eq!(resumed[0]["paused"], false, "{resumed:?}");

        self.open_schedule_detail(cx, self.bot_id, &routine_id)
            .await;
        self.app
            .update(cx, |app, cx| {
                app.routine_modal.update(cx, |modal, cx| {
                    modal.state.paused = true;
                    cx.notify();
                });
            })
            .expect("toggle detail pause");
        self.enter(cx, RoutineField::Title, None);
        wait_for(cx, "detail pause saved", WAIT, |cx| {
            self.app
                .read_with(cx, |app, _| !app.show_routine_modal)
                .unwrap_or(false)
        })
        .await;
        let repaused = self.routines(base_url);
        assert_eq!(repaused[0]["paused"], true, "{repaused:?}");
        assert_eq!(
            self.routines_for(base_url, second_bot_id)[0]["paused"],
            true
        );

        let (m_status, m_body) = http_json(
            base_url,
            "POST",
            &format!("/api/bots/{second_bot_id}/routines"),
            Some(self.token),
            Some(&json!({
                "title": "월간 정산",
                "promptMd": "월간 정산을 확인해 줘",
                "scheduleMode": "monthly",
                "dayOfMonth": 15,
                "timeOfDay": "08:30",
                "timezone": "Asia/Seoul",
                "paused": true,
            })),
        );
        assert!(
            matches!(m_status, 200 | 201),
            "create monthly routine: {m_status} {m_body}"
        );
        let monthly_id = m_body["routine"]["routineId"]
            .as_str()
            .or_else(|| m_body["routineId"].as_str())
            .expect("monthly routineId")
            .to_string();
        self.open_schedule_detail(cx, second_bot_id, &monthly_id)
            .await;
        let (arg, tz) = self
            .app
            .read_with(cx, |app, cx| {
                let s = &app.routine_modal.read(cx).state;
                (
                    s.schedule_arg_composer.text().to_string(),
                    s.timezone().to_string(),
                )
            })
            .expect("read monthly detail");
        assert_eq!(arg, "15:08:30");
        assert_eq!(tz, "Asia/Seoul");
        self.enter(cx, RoutineField::Title, Some("월간 정산 제목 수정"));
        wait_for(cx, "monthly title edit saved", WAIT, |cx| {
            self.app
                .read_with(cx, |app, _| !app.show_routine_modal)
                .unwrap_or(false)
        })
        .await;
        let after_monthly = self
            .routines_for(base_url, second_bot_id)
            .into_iter()
            .find(|r| r["routineId"].as_str() == Some(monthly_id.as_str()))
            .expect("monthly routine after title edit");
        assert_eq!(after_monthly["title"], "월간 정산 제목 수정");
        assert_eq!(after_monthly["scheduleMode"], "monthly");
        assert_eq!(after_monthly["dayOfMonth"], 15);
        assert_eq!(after_monthly["timeOfDay"], "08:30");
        assert_eq!(after_monthly["timezone"], "Asia/Seoul");
        assert_eq!(after_monthly["botId"], second_bot_id);
        assert_eq!(after_monthly["paused"], true);
        eprintln!("SCHEDULE_CONTROLS_VERIFIED_ON_REAL_SERVER");
    }

    async fn open_new_schedule(&self, cx: &mut AsyncApp) {
        self.open
            .try_send(BackendMsg::OpenRoutineModal {
                bot_id: self.bot_id.to_string(),
                routine: None,
                workflows: None,
            })
            .expect("open a new schedule");
        wait_for(cx, "new schedule form", WAIT, |cx| {
            self.app
                .read_with(cx, |app, cx| {
                    app.show_routine_modal
                        && app.routine_modal.read(cx).state.words.note.is_none()
                        && app
                            .routine_modal
                            .read(cx)
                            .state
                            .title_composer
                            .text()
                            .is_empty()
                })
                .unwrap_or(false)
        })
        .await;
    }

    fn enter(&self, cx: &mut AsyncApp, field: RoutineField, text: Option<&str>) {
        self.window
            .update(cx, |_, window, cx| {
                self.app.update(cx, |app, cx| {
                    app.routine_modal.update(cx, |modal, cx| {
                        modal.focus_handle.focus(window);
                        modal.state.active_field = field;
                        if let Some(text) = text {
                            modal.state.active_composer_mut().clear();
                            modal.replace_text_in_range(None, text, window, cx);
                        }
                    });
                });
                window.draw(cx).clear();
                window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
            })
            .expect("press enter in the schedule form");
    }

    async fn read_words(&self, cx: &mut AsyncApp, text: &str) -> Result<String, String> {
        self.enter(cx, RoutineField::Words, Some(text));
        let note = |cx: &mut AsyncApp| {
            self.app
                .read_with(cx, |app, cx| {
                    app.routine_modal.read(cx).state.words.note.clone()
                })
                .expect("read the note")
        };
        wait_for(cx, "words answered", WAIT, |cx| note(cx).is_some()).await;
        note(cx).expect("note")
    }

    fn form(&self, cx: &mut AsyncApp) -> (String, String, String) {
        self.app
            .read_with(cx, |app, cx| {
                let state = &app.routine_modal.read(cx).state;
                (
                    state.title_composer.text().to_string(),
                    state.prompt_composer.text().to_string(),
                    state.preview_cron().unwrap_or_default(),
                )
            })
            .expect("read the form")
    }

    pub(super) async fn save(&self, cx: &mut AsyncApp, base_url: &str) {
        assert_eq!(self.saved(base_url), (false, false, true));
        assert_eq!(self.shown(cx), (false, false, true));
        for (choice, expected) in [
            (AutoContext::Quote, (true, false, true)),
            (AutoContext::Recall, (true, true, true)),
            (AutoContext::Skills, (true, true, false)),
        ] {
            self.press(cx, choice);
            wait_for(cx, "switch saved on the server", WAIT, |_| {
                self.saved(base_url) == expected
            })
            .await;
            assert_eq!(self.shown(cx), expected);
        }

        self.open_new_schedule(cx).await;
        let empty = self.form(cx);
        let once = self.read_words(cx, "30분 뒤에 알려 줘").await;
        assert!(
            once.is_err(),
            "a one-time request must be refused: {once:?}"
        );
        assert_eq!(self.form(cx), empty);

        self.open_new_schedule(cx).await;
        let note = self.read_words(cx, WORDS).await.expect("words read");
        assert!(note.contains("09:00"), "{note}");
        let (title, prompt, cron) = self.form(cx);
        assert!(title.contains("PR"), "{title}");
        assert!(prompt.contains("PR"), "{prompt}");
        assert_eq!(cron.replace("1,2,3,4,5", "1-5"), "0 9 * * 1-5");
        assert!(self.routines(base_url).is_empty(), "reading must not save");
        let deep = self
            .read_words(cx, "평일 아침 9시에 딥드릴로 검토할 PR 알려 줘")
            .await;
        assert!(deep.is_ok(), "{deep:?}");
        let (title, _, _) = self.form(cx);

        self.enter(cx, RoutineField::Title, None);
        wait_for(cx, "schedule saved", WAIT, |cx| {
            self.app
                .read_with(cx, |app, _| !app.show_routine_modal)
                .unwrap_or(false)
        })
        .await;
        self.assert_one_schedule(base_url, &title);
        eprintln!("AUTO_CONTEXT_SAVED_FROM_THE_SCREEN");
    }

    pub(super) async fn refuse_while_cut_off(&self, cx: &mut AsyncApp) {
        for choice in [AutoContext::Quote, AutoContext::Recall, AutoContext::Skills] {
            self.press_refused(cx, choice).await;
        }
        self.open_new_schedule(cx).await;
        let empty = self.form(cx);
        let cut = self.read_words(cx, WORDS).await;
        assert!(cut.is_err(), "no server, no reading: {cut:?}");
        assert_eq!(self.form(cx), empty);
        self.open
            .try_send(BackendMsg::CloseRoutineModal)
            .expect("close the form");
        eprintln!("AUTO_CONTEXT_REFUSED_WHILE_CUT_OFF");
    }

    pub(super) async fn survives_restart(&self, cx: &mut AsyncApp, base_url: &str) {
        assert_eq!(self.saved(base_url), (true, true, false));
        self.app
            .update(cx, |app, cx| {
                app.settings_pane.update(cx, |pane, _| {
                    pane.settings.sessions.conversation_quote = false;
                    pane.settings.sessions.approved_recall = false;
                    pane.settings.skills.auto_load = true;
                });
                app.backend.refresh_settings_document();
            })
            .expect("read the settings again");
        wait_for(cx, "switches after restart", WAIT, |cx| {
            self.shown(cx) == (true, true, false)
        })
        .await;
        let title = self.routines(base_url)[0]["title"]
            .as_str()
            .expect("title")
            .to_string();
        self.assert_one_schedule(base_url, &title);
        eprintln!("AUTO_CONTEXT_SURVIVES_RESTART");
    }

    pub(super) async fn refuse_view_only(&self, cx: &mut AsyncApp, base_url: &str) {
        let (_, token, bound) = pair_device(base_url, self.token, "mobile:readonly", "view only");
        let client = DeskClient::new(DeskConfig::new(&bound, &token).expect("view only config"))
            .expect("view only client");
        let backend = self
            .app
            .read_with(cx, |app, _| Arc::clone(&app.backend))
            .expect("backend");
        let before = backend.connection_generation();
        backend.connect_client(client);
        wait_for(cx, "settings on the view only connection", WAIT, |cx| {
            let now = backend.connection_generation();
            now > before
                && self
                    .app
                    .read_with(cx, |app, _| {
                        app.settings_document_connection.load(Ordering::Acquire) == now
                    })
                    .unwrap_or(false)
                && self.shown(cx) == (true, true, false)
        })
        .await;

        for choice in [AutoContext::Quote, AutoContext::Recall, AutoContext::Skills] {
            self.press_refused(cx, choice).await;
            assert_eq!(self.saved(base_url), (true, true, false), "{choice:?}");
        }

        self.open_new_schedule(cx).await;
        let empty = self.form(cx);
        let words = self.read_words(cx, WORDS).await;
        assert!(words.is_err(), "view only must not read words: {words:?}");
        assert_eq!(self.form(cx), empty);
        self.enter(cx, RoutineField::Title, Some("view only PR"));
        wait_for(cx, "view only schedule refused", WAIT, |cx| {
            self.app
                .read_with(cx, |app, cx| {
                    app.show_routine_modal
                        && app.routine_modal.read(cx).state.error_message.is_some()
                })
                .unwrap_or(false)
        })
        .await;
        let routines = self.routines(base_url);
        assert_eq!(routines.len(), 1, "{routines:?}");
        assert_ne!(routines[0]["title"], "view only PR");

        let routine_id = routines[0]["routineId"]
            .as_str()
            .expect("routineId")
            .to_string();
        assert_eq!(routines[0]["paused"], true, "{routines:?}");
        self.open_schedule_detail(cx, self.bot_id, &routine_id)
            .await;
        self.app
            .update(cx, |app, cx| {
                app.routine_modal.update(cx, |modal, cx| {
                    modal.state.paused = false;
                    cx.notify();
                });
            })
            .expect("attempt view only resume");
        self.enter(cx, RoutineField::Title, None);
        wait_for(cx, "view only resume refused", WAIT, |cx| {
            self.app
                .read_with(cx, |app, cx| {
                    app.show_routine_modal
                        && app.routine_modal.read(cx).state.error_message.is_some()
                })
                .unwrap_or(false)
        })
        .await;
        assert_eq!(
            self.app
                .read_with(cx, |app, cx| app.routine_modal.read(cx).state.paused)
                .unwrap_or(true),
            false
        );
        assert_eq!(self.routines(base_url)[0]["paused"], true);
        self.open
            .try_send(BackendMsg::CloseRoutineModal)
            .expect("close detail modal");
        eprintln!("AUTO_CONTEXT_REFUSED_ON_VIEW_ONLY");
    }

    fn assert_one_schedule(&self, base_url: &str, title: &str) {
        let routines = self.routines(base_url);
        assert_eq!(routines.len(), 1, "{routines:?}");
        assert_eq!(routines[0]["title"], title, "{routines:?}");
        assert_eq!(routines[0]["deepDrill"], true, "{routines:?}");
        assert_eq!(routines[0]["paused"], true, "{routines:?}");
        assert!(title.contains("PR"), "{title}");
    }
}
