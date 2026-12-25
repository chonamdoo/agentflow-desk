use super::*;
use crate::routine_modal::RoutineField;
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

    fn routines(&self, base_url: &str) -> Vec<Value> {
        let path = format!("/api/bots/{}/routines", self.bot_id);
        let (status, body) = http_json(base_url, "GET", &path, Some(self.token), None);
        assert_eq!(status, 200, "{body}");
        body["routines"].as_array().expect("routines").clone()
    }

    async fn open_new_schedule(&self, cx: &mut AsyncApp) {
        self.open
            .try_send(BackendMsg::OpenRoutineModal {
                bot_id: self.bot_id.to_string(),
                routine: None,
                workflows: Some(Vec::new()),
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
        eprintln!("AUTO_CONTEXT_REFUSED_ON_VIEW_ONLY");
    }

    fn assert_one_schedule(&self, base_url: &str, title: &str) {
        let routines = self.routines(base_url);
        assert_eq!(routines.len(), 1, "{routines:?}");
        assert_eq!(routines[0]["title"], title, "{routines:?}");
        assert_eq!(routines[0]["deepDrill"], true, "{routines:?}");
        assert!(title.contains("PR"), "{title}");
    }
}
