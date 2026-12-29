use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_server::policy_shadow::{
    TurnProvenance, park_queued_turn_provenance_db, record_last_turn_provenance_db,
};
use af_desk_server::providers::SupportedProvider;
use futures_util::future::join_all;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::send_waiting_message_now::{
    call_as, install_recording, open_db, phone, recorded_runs, waiting_path,
};
use crate::common::sandbox_env::{SANDBOX_TOKEN, SandboxHarness};
use crate::common::waiting_messages::{answer, answers_when_idle};

const LIMITED_ACCESS: [&str; 4] = [
    "--permission-mode",
    "--permission-prompt-tool",
    "--sandbox",
    "sandbox_mode=",
];

struct Chat {
    provider: SupportedProvider,
    harness: SandboxHarness,
    db: DeskDb,
    recorded: PathBuf,
    sid: String,
    phone: String,
}

impl Chat {
    async fn open(label: &str, provider: SupportedProvider, first: Option<&str>) -> Self {
        let harness = SandboxHarness::start(&format!("{label}-{}", provider.id())).await;
        let db = open_db(&harness);
        let recorded = install_recording(&harness, provider);
        let phone = phone(&harness, "mobile:standard", &[]).await;
        let mut chat = Self {
            provider,
            harness,
            db,
            recorded,
            sid: String::new(),
            phone,
        };
        let mut body = json!({
            "provider": provider.id(),
            "autonomy": "full",
            "cwd": chat.harness.repo_dir.display().to_string(),
        });
        if let Some(text) = first {
            body["text"] = json!(text);
            chat.hold(1);
        }
        let created = chat
            .call(SANDBOX_TOKEN, Method::POST, "/api/sessions", body)
            .await;
        chat.sid = created["sessionId"].as_str().expect("sid").to_string();
        if first.is_some() {
            chat.until_held(1).await;
        }
        chat
    }

    async fn call(&self, token: &str, method: Method, path: &str, body: Value) -> Value {
        let (status, answered) = call_as(&self.harness, token, method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {answered}");
        answered
    }

    async fn say(&self, token: &str, body: Value) -> Value {
        let path = format!("/api/sessions/{}/messages", self.sid);
        self.call(token, Method::POST, &path, body).await
    }

    async fn queue(&self, token: &str, text: &str) {
        let sent = self.say(token, json!({ "text": text })).await;
        assert_eq!(sent["status"], "queued", "{sent}");
    }

    fn append(&self, text: &str, origin: TurnOrigin) -> Value {
        self.db
            .append_session_turn_message(&self.sid, "messages", &json!({ "text": text }), origin)
            .expect("append")
    }

    fn queue_from_bot(&self, text: &str) {
        let bot = TurnProvenance::for_actor("bot:helper");
        let queued = self.append(text, TurnOrigin::Host);
        assert_eq!(queued["status"], "queued", "{queued}");
        record_last_turn_provenance_db(&self.db, &self.sid, bot).expect("last sender");
        let turn = queued["turnId"].as_str().expect("turn");
        park_queued_turn_provenance_db(&self.db, &self.sid, turn, bot).expect("park");
    }

    async fn delete(&self, token: &str, text: &str) {
        let path = waiting_path(&self.harness, &self.sid, text).await;
        self.call(token, Method::DELETE, &path, json!({})).await;
    }

    fn senders(&self, phone_first: bool) -> (&str, &str) {
        if phone_first {
            (self.phone.as_str(), SANDBOX_TOKEN)
        } else {
            (SANDBOX_TOKEN, self.phone.as_str())
        }
    }

    fn hold(&self, call: usize) {
        std::fs::write(self.harness.root.join(format!("hold-{call}")), "1").expect("hold");
    }

    fn release(&self, call: usize) {
        std::fs::remove_file(self.harness.root.join(format!("hold-{call}"))).expect("release");
    }

    async fn until_held(&self, call: usize) {
        let held = self.harness.root.join(format!("held-{call}"));
        tokio::time::timeout(Duration::from_secs(20), async {
            while !held.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the answer starts");
    }

    async fn answers(&self) -> Vec<(String, String, String)> {
        answers_when_idle(&self.harness, &self.sid).await
    }

    async fn full_access_after_retry(&self) -> Vec<bool> {
        let path = format!("/api/sessions/{}/resume-recovery", self.sid);
        let retried = self
            .call(SANDBOX_TOKEN, Method::POST, &path, json!({}))
            .await;
        assert_eq!(retried["alreadyQueued"], false, "{retried}");
        let answers = self.answers().await;
        let runs = recorded_runs(&self.recorded);
        assert_eq!(
            answers.last(),
            Some(&answer("", "completed", &format!("reply-{}", runs.len()))),
            "{runs:#?}"
        );
        self.full_access()
    }

    fn full_access(&self) -> Vec<bool> {
        recorded_runs(&self.recorded)
            .iter()
            .map(|run| {
                if self.provider == SupportedProvider::Grok {
                    let args: Vec<&str> = run.split_whitespace().collect();
                    args.windows(2)
                        .any(|w| w == ["--permission-mode", "bypassPermissions"])
                        && !args.contains(&"--tools")
                        && !args.contains(&"--disallowed-tools")
                        && !args.windows(2).any(|w| w == ["--deny", "MCPTool"])
                } else {
                    !LIMITED_ACCESS.iter().any(|limit| run.contains(limit))
                }
            })
            .collect()
    }

    async fn press(&self, token: &str, path: &str) -> bool {
        let path = format!("{path}/send-now");
        let (status, answered) =
            call_as(&self.harness, token, Method::POST, &path, json!({})).await;
        if status == StatusCode::OK {
            assert_eq!(answered["status"], "steered", "{answered}");
            return true;
        }
        assert_eq!(status, StatusCode::CONFLICT, "{answered}");
        assert_eq!(answered["error"]["code"], "already_sent", "{answered}");
        false
    }

    async fn send_now(&self, path: &str) -> Value {
        let path = format!("{path}/send-now");
        self.call(SANDBOX_TOKEN, Method::POST, &path, json!({}))
            .await
    }
}

#[tokio::test]
async fn two_messages_sent_now_in_line_both_keep_their_senders_rights() {
    let cases: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| [true, false].into_iter().map(move |pf| (provider, pf)))
        .collect();
    join_all(cases.into_iter().map(|(provider, phone_first)| async move {
        let case = format!("{} phone first: {phone_first}", provider.id());
        let chat = Chat::open("now-twice", provider, Some("one")).await;
        let (first, second) = chat.senders(phone_first);
        chat.queue(first, "two").await;
        chat.queue(second, "three").await;
        let two = waiting_path(&chat.harness, &chat.sid, "two").await;
        let three = waiting_path(&chat.harness, &chat.sid, "three").await;

        let state = chat.harness.server().state();
        let lock = state.batch3_state.session_lock(&chat.sid);
        let held = Arc::clone(&lock).lock_owned().await;
        let others = Arc::strong_count(&lock);
        let (first, second, ()) = tokio::join!(
            chat.send_now(&two),
            async {
                until_waiting(&lock, others).await;
                chat.send_now(&three).await
            },
            async {
                until_waiting(&lock, others + 1).await;
                drop(held);
            },
        );
        for sent in [first, second] {
            assert_eq!(sent["status"], "steered", "{case}: {sent}");
        }
        assert_eq!(
            chat.answers().await,
            [
                answer("one", "interrupted", ""),
                answer("two", "completed", "reply-3"),
                answer("three", "completed", "reply-2"),
            ],
            "{case}"
        );
        assert_eq!(
            chat.full_access(),
            [true, phone_first, !phone_first],
            "{case}"
        );
        chat.harness.shutdown().await;
    }))
    .await;
}

async fn until_waiting(lock: &Arc<tokio::sync::Mutex<()>>, others: usize) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while Arc::strong_count(lock) <= others {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a request waits for the session");
}

#[tokio::test]
async fn a_retry_after_the_newest_message_is_deleted_uses_the_rights_of_the_one_left() {
    let cases: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| [true, false].into_iter().map(move |pl| (provider, pl)))
        .collect();
    join_all(cases.into_iter().map(|(provider, phone_left)| async move {
        let case = format!("{} phone left: {phone_left}", provider.id());
        let chat = Chat::open("drop-newest", provider, Some("one")).await;
        let (left, other) = chat.senders(phone_left);
        chat.queue(left, "two").await;
        chat.queue(other, "three").await;
        let two = waiting_path(&chat.harness, &chat.sid, "two").await;
        chat.call(
            SANDBOX_TOKEN,
            Method::PATCH,
            &two,
            json!({ "text": "two edited" }),
        )
        .await;
        chat.hold(2);
        chat.release(1);
        chat.until_held(2).await;
        chat.delete(other, "three").await;
        chat.release(2);
        assert_eq!(
            chat.answers().await,
            [
                answer("one", "completed", "reply-1"),
                answer("two edited", "completed", "reply-2"),
                answer("", "interrupted", ""),
            ],
            "{case}"
        );
        assert_eq!(
            chat.full_access_after_retry().await,
            [true, !phone_left, !phone_left],
            "{case}"
        );
        chat.harness.shutdown().await;
    }))
    .await;
}

#[tokio::test]
async fn a_retry_after_a_delete_and_a_stop_uses_the_rights_of_the_dropped_message() {
    let cases: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| {
            [("estop", true), ("interrupt", false)]
                .into_iter()
                .map(move |(stop, phone_left)| (provider, stop, phone_left))
        })
        .collect();
    join_all(
        cases
            .into_iter()
            .map(|(provider, stop, phone_left)| async move {
                let case = format!("{} {stop}", provider.id());
                let chat = Chat::open(stop, provider, Some("one")).await;
                let (left, other) = chat.senders(phone_left);
                chat.queue(left, "two").await;
                chat.queue(other, "three").await;
                chat.delete(other, "three").await;
                let interrupt = format!("/api/sessions/{}/interrupt", chat.sid);
                let calls = if stop == "interrupt" {
                    vec![(interrupt.as_str(), json!({}))]
                } else {
                    vec![
                        ("/api/bots/estop", json!({ "active": true })),
                        ("/api/bots/estop", json!({ "active": false })),
                    ]
                };
                for (path, body) in calls {
                    chat.call(SANDBOX_TOKEN, Method::POST, path, body).await;
                }
                assert_eq!(
                    chat.answers().await,
                    [
                        answer("one", "interrupted", ""),
                        answer("two", "interrupted", ""),
                        answer("", "interrupted", ""),
                    ],
                    "{case}"
                );
                assert_eq!(
                    chat.full_access_after_retry().await,
                    [true, !phone_left],
                    "{case}"
                );
                chat.harness.shutdown().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn a_retry_after_steering_uses_the_rights_of_the_message_that_waited() {
    let cases: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| [true, false].into_iter().map(move |pw| (provider, pw)))
        .collect();
    join_all(cases.into_iter().map(|(provider, phone_waits)| async move {
        let case = format!("{} phone waits: {phone_waits}", provider.id());
        let chat = Chat::open("steer-past", provider, Some("one")).await;
        let (waiting, steering) = chat.senders(phone_waits);
        chat.queue(waiting, "two").await;
        let steered = chat
            .say(steering, json!({ "text": "now", "whenBusy": "steer" }))
            .await;
        assert_eq!(steered["status"], "running", "{case}: {steered}");
        assert_eq!(
            chat.answers().await,
            [
                answer("one", "interrupted", ""),
                answer("two", "completed", "reply-3"),
                answer("now", "completed", "reply-2"),
            ],
            "{case}"
        );
        assert_eq!(
            chat.full_access_after_retry().await,
            [true, phone_waits, !phone_waits, !phone_waits],
            "{case}"
        );
        chat.harness.shutdown().await;
    }))
    .await;
}

#[tokio::test]
async fn a_retry_after_send_now_uses_the_rights_of_the_bot_whose_message_waited() {
    let cases: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| [false, true].into_iter().map(move |ol| (provider, ol)))
        .collect();
    join_all(cases.into_iter().map(|(provider, owner_last)| async move {
        let case = format!("{} owner last: {owner_last}", provider.id());
        let chat = Chat::open("bot-waits", provider, Some("one")).await;
        chat.queue(SANDBOX_TOKEN, "two").await;
        chat.queue_from_bot("from a bot");
        let mut answers = vec![
            answer("one", "interrupted", ""),
            answer("two", "completed", "reply-2"),
            answer("from a bot", "completed", "reply-3"),
        ];
        let mut full_access = vec![true, true, false];
        if owner_last {
            chat.queue(SANDBOX_TOKEN, "three").await;
            answers.push(answer("three", "completed", "reply-4"));
            full_access.push(true);
        }
        full_access.push(owner_last);
        let two = waiting_path(&chat.harness, &chat.sid, "two").await;
        let sent = chat
            .call(
                SANDBOX_TOKEN,
                Method::POST,
                &format!("{two}/send-now"),
                json!({}),
            )
            .await;
        assert_eq!(sent["status"], "steered", "{case}: {sent}");
        assert_eq!(chat.answers().await, answers, "{case}");
        assert_eq!(chat.full_access_after_retry().await, full_access, "{case}");
        chat.harness.shutdown().await;
    }))
    .await;
}

#[tokio::test]
async fn a_message_left_after_unarchiving_still_belongs_to_its_sender() {
    let cases: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| [true, false].into_iter().map(move |fp| (provider, fp)))
        .collect();
    join_all(cases.into_iter().map(|(provider, from_phone)| async move {
        let case = format!("{} from phone: {from_phone}", provider.id());
        let chat = Chat::open("unarchived", provider, Some("one")).await;
        let (sender, _) = chat.senders(from_phone);
        for text in ["two", "three"] {
            chat.queue(sender, text).await;
        }
        for action in ["archive", "unarchive"] {
            let path = format!("/api/sessions/{}/{action}", chat.sid);
            chat.call(SANDBOX_TOKEN, Method::POST, &path, json!({}))
                .await;
        }
        let three = waiting_path(&chat.harness, &chat.sid, "three").await;
        chat.call(&chat.phone, Method::DELETE, &three, json!({}))
            .await;
        let two = waiting_path(&chat.harness, &chat.sid, "two").await;
        let sent = chat.send_now(&two).await;
        assert_eq!(sent["status"], "steered", "{case}: {sent}");
        assert_eq!(
            chat.answers().await.get(1),
            Some(&answer("two", "completed", "reply-2")),
            "{case}"
        );
        assert_eq!(chat.full_access(), [true, !from_phone], "{case}");
        chat.harness.shutdown().await;
    }))
    .await;
}

#[tokio::test]
async fn a_retry_of_a_message_that_waited_in_a_resting_session_keeps_its_sender() {
    for (sender, full_access) in [("desktop_owner:local", true), ("mobile:standard", false)] {
        let chat = Chat::open("left-over", SupportedProvider::ALL[0], None).await;
        let one = chat.append("one", TurnOrigin::Owner);
        let two = chat.append("two", TurnOrigin::Owner);
        chat.db
            .complete_session_turn(
                &chat.sid,
                one["threadId"].as_str().expect("thread"),
                one["turnId"].as_str().expect("turn"),
                "done",
                None,
                None,
            )
            .expect("complete");
        park_queued_turn_provenance_db(
            &chat.db,
            &chat.sid,
            two["turnId"].as_str().expect("turn"),
            TurnProvenance::for_actor(sender),
        )
        .expect("park");
        let (_, newer) = chat.senders(!full_access);
        chat.hold(1);
        chat.say(newer, json!({ "text": "three" })).await;
        chat.until_held(1).await;
        chat.delete(newer, "three").await;
        chat.release(1);
        assert_eq!(
            chat.answers().await,
            [
                answer("one", "completed", "done"),
                answer("two", "completed", "reply-1"),
                answer("", "interrupted", ""),
            ],
            "{sender}"
        );
        assert_eq!(
            chat.full_access_after_retry().await,
            [full_access, full_access],
            "{sender}"
        );
        chat.harness.shutdown().await;
    }
}

#[tokio::test]
async fn a_retry_of_a_message_with_no_kept_sender_takes_the_last_sender_only_if_it_came_last() {
    for newer_deleted in [true, false] {
        let chat = Chat::open("no-sender", SupportedProvider::ALL[0], None).await;
        let one = chat.append("one", TurnOrigin::Owner);
        if newer_deleted {
            chat.append("two", TurnOrigin::Owner);
        }
        chat.db
            .complete_session_turn(
                &chat.sid,
                one["threadId"].as_str().expect("thread"),
                one["turnId"].as_str().expect("turn"),
                "done",
                None,
                None,
            )
            .expect("complete");
        let owner = TurnProvenance::for_actor("desktop_owner:local");
        record_last_turn_provenance_db(&chat.db, &chat.sid, owner).expect("last sender");
        if newer_deleted {
            chat.delete(SANDBOX_TOKEN, "two").await;
        }
        assert_eq!(
            chat.full_access_after_retry().await,
            [!newer_deleted],
            "newer deleted: {newer_deleted}"
        );
        chat.harness.shutdown().await;
    }
}

#[tokio::test]
async fn a_message_left_after_unarchiving_goes_out_once_when_pressed_twice() {
    let limit = tokio::sync::Semaphore::new(6);
    let cases: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .flat_map(|provider| {
            [(true, false), (false, true), (false, false)]
                .into_iter()
                .map(move |(from_phone, on_phone)| (provider, from_phone, on_phone))
        })
        .collect();
    join_all(cases.into_iter().map(|(provider, from_phone, on_phone)| {
        let limit = &limit;
        async move {
            let _permit = limit.acquire().await.expect("concurrency permit");
            let case = format!("{} from phone: {from_phone} on {on_phone}", provider.id());
            let chat = Chat::open("pressed-twice", provider, Some("one")).await;
            chat.queue(chat.senders(from_phone).0, "two").await;
            for action in ["archive", "unarchive"] {
                let path = format!("/api/sessions/{}/{action}", chat.sid);
                chat.call(SANDBOX_TOKEN, Method::POST, &path, json!({}))
                    .await;
            }
            let two = waiting_path(&chat.harness, &chat.sid, "two").await;
            let token = chat.senders(on_phone).0;
            let (first, second) = tokio::join!(chat.press(token, &two), chat.press(token, &two));
            assert_ne!(first, second, "{case}");
            assert_eq!(
                chat.answers().await.get(1),
                Some(&answer("two", "completed", "reply-2")),
                "{case}"
            );
            assert!(!chat.press(token, &two).await, "{case}");
            assert_eq!(
                chat.full_access(),
                [true, !from_phone && !on_phone],
                "{case}"
            );
            chat.harness.shutdown().await;
        }
    }))
    .await;
}

#[tokio::test]
async fn a_message_added_to_the_queue_runs_with_the_narrower_rights() {
    for provider in SupportedProvider::ALL {
        for (from, on_phone) in [
            (Some(true), false),
            (Some(true), true),
            (Some(false), true),
            (Some(false), false),
            (None, false),
        ] {
            let case = format!("{} from phone: {from:?} on {on_phone}", provider.id());
            let chat = Chat::open("added-to-queue", provider, Some("one")).await;
            let body = json!({ "text": "two" });
            match from {
                Some(from_phone) => {
                    let path = format!("/api/sessions/{}/queue", chat.sid);
                    let token = chat.senders(from_phone).0;
                    chat.call(token, Method::POST, &path, body).await;
                }
                None => {
                    chat.db
                        .enqueue_session_message_with_sender(
                            &chat.sid,
                            &body,
                            None,
                            &[],
                            None,
                            None,
                        )
                        .expect("a message with no kept sender");
                }
            }
            let two = waiting_path(&chat.harness, &chat.sid, "two").await;
            let path = format!("{two}/send-now");
            let token = chat.senders(on_phone).0;
            let sent = chat.call(token, Method::POST, &path, json!({})).await;
            assert_eq!(sent["status"], "steered", "{case}: {sent}");
            assert_eq!(
                chat.answers().await,
                [
                    answer("one", "interrupted", ""),
                    answer("two", "completed", "reply-2"),
                ],
                "{case}"
            );
            assert_eq!(
                chat.full_access(),
                [true, from == Some(false) && !on_phone],
                "{case}"
            );
            chat.harness.shutdown().await;
        }
    }
}

#[tokio::test]
async fn a_message_pressed_on_several_devices_at_once_goes_out_once_with_the_winners_rights() {
    join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let chat = Chat::open("pressed-together", provider, Some("one")).await;
                chat.queue(SANDBOX_TOKEN, "two").await;
                chat.queue(SANDBOX_TOKEN, "three").await;
                let two = waiting_path(&chat.harness, &chat.sid, "two").await;
                let phone = chat.phone.as_str();
                let (desk, handheld, desk_again, handheld_again) = tokio::join!(
                    chat.press(SANDBOX_TOKEN, &two),
                    chat.press(phone, &two),
                    chat.press(SANDBOX_TOKEN, &two),
                    chat.press(phone, &two),
                );
                let pressed = [desk, handheld, desk_again, handheld_again];
                assert_eq!(
                    pressed.iter().filter(|sent| **sent).count(),
                    1,
                    "{}: {pressed:?}",
                    provider.id()
                );
                assert_eq!(
                    chat.answers().await,
                    [
                        answer("one", "interrupted", ""),
                        answer("two", "completed", "reply-2"),
                        answer("three", "completed", "reply-3"),
                    ],
                    "{}",
                    provider.id()
                );
                assert_eq!(
                    chat.full_access(),
                    [true, desk || desk_again, true],
                    "{}: {pressed:?}",
                    provider.id()
                );
                chat.harness.shutdown().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn a_phone_handles_waiting_messages_only_in_conversations_and_only_from_people() {
    let provider = SupportedProvider::ALL[0];
    let chat = Chat::open("phone-kinds", provider, Some("one")).await;
    chat.queue(SANDBOX_TOKEN, "two").await;
    let person = waiting_path(&chat.harness, &chat.sid, "two").await;
    let bot = chat.append("from a bot", TurnOrigin::Owner);
    let bot_turn = bot["turnId"].as_str().expect("turn");
    park_queued_turn_provenance_db(
        &chat.db,
        &chat.sid,
        bot_turn,
        TurnProvenance::for_actor("bot:helper"),
    )
    .expect("park");
    let unsigned = chat.append("nobody signed", TurnOrigin::Owner);
    let unsigned_turn = unsigned["turnId"].as_str().expect("turn");
    let queue = format!("/api/sessions/{}/queue", chat.sid);
    let bot = format!("{queue}/turn-{bot_turn}");
    let unsigned = format!("{queue}/turn-{unsigned_turn}");
    let become_kind = |role: &str, af_run: Option<&str>| {
        chat.db
            .with_conn(|conn| {
                let changed = conn.execute(
                    "UPDATE sessions SET role = ?2, af_run = ?3 WHERE id = ?1",
                    (&chat.sid, role, af_run),
                )?;
                assert_eq!(changed, 1);
                Ok(())
            })
            .expect("session kind");
    };
    let waiting = || async {
        chat.call(SANDBOX_TOKEN, Method::GET, &queue, json!({}))
            .await["messages"]
            .clone()
    };
    let before = waiting().await;
    assert_eq!(before.as_array().map(Vec::len), Some(3), "{before}");
    for (role, af_run, path) in [
        ("orchestrator", None, &person),
        ("worker", Some("run-1"), &person),
        ("worker", None, &bot),
        ("worker", None, &unsigned),
        ("pm", None, &bot),
    ] {
        become_kind(role, af_run);
        for (method, path) in [
            (Method::DELETE, path.clone()),
            (Method::POST, format!("{path}/send-now")),
        ] {
            let case = format!("{role} {af_run:?} {method} {path}");
            let (status, refused) =
                call_as(&chat.harness, &chat.phone, method, &path, json!({})).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{case}: {refused}");
            assert_eq!(refused["error"]["code"], "owner_required", "{case}");
        }
        assert_eq!(waiting().await, before, "{role}");
    }
    for role in ["pm", "agent", "worker"] {
        become_kind("worker", None);
        chat.queue(SANDBOX_TOKEN, role).await;
        let path = waiting_path(&chat.harness, &chat.sid, role).await;
        become_kind(role, None);
        chat.call(&chat.phone, Method::DELETE, &path, json!({}))
            .await;
        assert_eq!(waiting().await, before, "{role}");
    }
    chat.harness.shutdown().await;
}

#[tokio::test]
async fn a_phone_waits_until_the_sender_of_a_new_message_is_recorded() {
    let chat = Chat::open("phone-early", SupportedProvider::ALL[0], Some("one")).await;
    let state = chat.harness.server().state();
    let lock = state.batch3_state.session_lock(&chat.sid);
    let held = Arc::clone(&lock).lock_owned().await;
    let others = Arc::strong_count(&lock);
    let queued = chat.append("two", TurnOrigin::Owner);
    let turn = queued["turnId"].as_str().expect("turn");
    let path = format!("/api/sessions/{}/queue/turn-{turn}", chat.sid);
    tokio::join!(
        chat.call(&chat.phone, Method::DELETE, &path, json!({})),
        async {
            until_waiting(&lock, others).await;
            park_queued_turn_provenance_db(
                &chat.db,
                &chat.sid,
                turn,
                TurnProvenance::for_actor("desktop_owner:local"),
            )
            .expect("park");
            drop(held);
        },
    );
    chat.harness.shutdown().await;
}

#[tokio::test]
async fn a_phone_handles_waiting_messages_of_an_unseen_provider_the_same_way() {
    let chat = Chat::open("phone-unseen", SupportedProvider::ALL[0], Some("one")).await;
    chat.queue(SANDBOX_TOKEN, "two").await;
    let two = waiting_path(&chat.harness, &chat.sid, "two").await;
    chat.db
        .with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE sessions SET provider = 'unseen-local-llm' WHERE id = ?1",
                [&chat.sid],
            )?;
            assert_eq!(changed, 1);
            Ok(())
        })
        .expect("unseen provider");
    let edit = json!({ "text": "edited" });
    let (status, refused) = call_as(&chat.harness, &chat.phone, Method::PATCH, &two, edit).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(refused["error"]["code"], "owner_required", "{refused}");
    let deleted = chat
        .call(&chat.phone, Method::DELETE, &two, json!({}))
        .await;
    assert_eq!(deleted["messages"], json!([]), "{deleted}");
    chat.harness.shutdown().await;
}

#[tokio::test]
async fn a_phone_sends_what_the_computer_queued_in_a_pm_conversation() {
    let mut sent = 0;
    for provider in SupportedProvider::ALL {
        let mut chat = Chat::open("phone-pm", provider, None).await;
        chat.hold(1);
        let body = json!({
            "provider": provider.id(),
            "role": "pm",
            "text": "one",
            "cwd": chat.harness.repo_dir.display().to_string(),
        });
        let (status, pm) = call_as(
            &chat.harness,
            SANDBOX_TOKEN,
            Method::POST,
            "/api/sessions",
            body,
        )
        .await;
        if status == StatusCode::SERVICE_UNAVAILABLE {
            assert_eq!(pm["error"]["code"], "capability_unavailable", "{pm}");
            chat.harness.shutdown().await;
            continue;
        }
        assert_eq!(status, StatusCode::CREATED, "{pm}");
        assert_eq!(pm["session"]["role"], "pm", "{pm}");
        chat.sid = pm["sessionId"].as_str().expect("sid").to_string();
        chat.until_held(1).await;
        chat.queue(SANDBOX_TOKEN, "two").await;
        let two = waiting_path(&chat.harness, &chat.sid, "two").await;
        assert!(chat.press(&chat.phone, &two).await, "{}", provider.id());
        assert_eq!(
            chat.answers().await,
            [
                answer("one", "interrupted", ""),
                answer("two", "completed", "reply-2"),
            ],
            "{}",
            provider.id()
        );
        sent += 1;
        chat.harness.shutdown().await;
    }
    assert!(sent > 0);
}

#[tokio::test]
async fn unarchived_leftover_queue_never_autodrains_while_new_messages_still_drain() {
    let chat = Chat::open("no-autodrain-2817", SupportedProvider::ALL[0], Some("one")).await;
    chat.queue(SANDBOX_TOKEN, "old-turn-a").await;
    chat.queue(SANDBOX_TOKEN, "old-turn-b").await;
    let (_, qm_created) = call_as(
        &chat.harness,
        SANDBOX_TOKEN,
        Method::POST,
        &format!("/api/sessions/{}/queue", chat.sid),
        json!({ "text": "old-qm-c" }),
    )
    .await;
    let old_qm_id = qm_created["message"]["id"]
        .as_str()
        .expect("old qm id")
        .to_string();

    for action in ["archive", "unarchive"] {
        let path = format!("/api/sessions/{}/{action}", chat.sid);
        chat.call(SANDBOX_TOKEN, Method::POST, &path, json!({}))
            .await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    let (_, queue_after_unarchive) = call_as(
        &chat.harness,
        SANDBOX_TOKEN,
        Method::GET,
        &format!("/api/sessions/{}/queue", chat.sid),
        json!({}),
    )
    .await;
    assert_eq!(
        queue_after_unarchive["messages"].as_array().map(Vec::len),
        Some(3),
        "{queue_after_unarchive}"
    );
    assert!(
        queue_after_unarchive["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .all(|m| m.get("state").is_none()),
        "{queue_after_unarchive}"
    );

    chat.hold(2);
    chat.say(SANDBOX_TOKEN, json!({ "text": "new-1" })).await;
    chat.until_held(2).await;
    chat.queue(SANDBOX_TOKEN, "new-2").await;
    chat.release(2);
    assert_eq!(
        chat.answers().await,
        [
            answer("one", "interrupted", ""),
            answer("old-turn-a", "queued", ""),
            answer("old-turn-b", "queued", ""),
            answer("new-1", "completed", "reply-2"),
            answer("new-2", "completed", "reply-3"),
        ]
    );
    assert!(
        chat.db
            .session_snapshot(&chat.sid, None)
            .expect("snapshot")
            .turns
            .iter()
            .all(|t| t.status != "running")
    );
    let (_, queue_after_new) = call_as(
        &chat.harness,
        SANDBOX_TOKEN,
        Method::GET,
        &format!("/api/sessions/{}/queue", chat.sid),
        json!({}),
    )
    .await;
    assert_eq!(
        queue_after_new["messages"].as_array().map(Vec::len),
        Some(3),
        "{queue_after_new}"
    );

    let old_a = waiting_path(&chat.harness, &chat.sid, "old-turn-a").await;
    let (patch_st, patch_err) = call_as(
        &chat.harness,
        &chat.phone,
        Method::PATCH,
        &old_a,
        json!({ "text": "blocked" }),
    )
    .await;
    assert_eq!(patch_st, StatusCode::FORBIDDEN, "{patch_err}");
    assert_eq!(patch_err["error"]["code"], "owner_required", "{patch_err}");

    let sent_a = chat
        .call(
            &chat.phone,
            Method::POST,
            &format!("{old_a}/send-now"),
            json!({}),
        )
        .await;
    assert_eq!(sent_a["status"], "steered", "{sent_a}");
    let answers_after_a = chat.answers().await;
    assert!(
        answers_after_a.contains(&answer("old-turn-a", "completed", "reply-4")),
        "{answers_after_a:?}"
    );
    assert!(
        answers_after_a.contains(&answer("old-turn-b", "queued", "")),
        "{answers_after_a:?}"
    );
    let (_, queue_after_send_now) = call_as(
        &chat.harness,
        SANDBOX_TOKEN,
        Method::GET,
        &format!("/api/sessions/{}/queue", chat.sid),
        json!({}),
    )
    .await;
    assert_eq!(
        queue_after_send_now["messages"].as_array().map(Vec::len),
        Some(2),
        "{queue_after_send_now}"
    );

    let old_b = waiting_path(&chat.harness, &chat.sid, "old-turn-b").await;
    let deleted_b = chat
        .call(&chat.phone, Method::DELETE, &old_b, json!({}))
        .await;
    assert_eq!(
        deleted_b["messages"].as_array().map(Vec::len),
        Some(1),
        "{deleted_b}"
    );

    let old_c = format!("/api/sessions/{}/queue/{old_qm_id}", chat.sid);
    let sent_c = chat
        .call(
            SANDBOX_TOKEN,
            Method::POST,
            &format!("{old_c}/send-now"),
            json!({}),
        )
        .await;
    assert_eq!(sent_c["status"], "steered", "{sent_c}");
    assert_eq!(
        chat.answers().await.last(),
        Some(&answer("old-qm-c", "completed", "reply-5"))
    );
    let (_, queue_final) = call_as(
        &chat.harness,
        SANDBOX_TOKEN,
        Method::GET,
        &format!("/api/sessions/{}/queue", chat.sid),
        json!({}),
    )
    .await;
    assert_eq!(queue_final["messages"], json!([]), "{queue_final}");

    chat.harness.shutdown().await;
}

#[tokio::test]
async fn leftover_excluded_from_resume_recovery_stopped_mobile_send_now_and_restart() {
    let chat = Chat::open("leftover-r2-2817", SupportedProvider::ALL[0], Some("one")).await;
    chat.queue(SANDBOX_TOKEN, "old-leftover").await;
    let (_, qm_created) = call_as(
        &chat.harness,
        SANDBOX_TOKEN,
        Method::POST,
        &format!("/api/sessions/{}/queue", chat.sid),
        json!({ "text": "old-qm" }),
    )
    .await;
    let old_qm_id = qm_created["message"]["id"]
        .as_str()
        .expect("old qm id")
        .to_string();

    for action in ["archive", "unarchive"] {
        let path = format!("/api/sessions/{}/{action}", chat.sid);
        chat.call(SANDBOX_TOKEN, Method::POST, &path, json!({}))
            .await;
    }

    let (_, recovered) = call_as(
        &chat.harness,
        SANDBOX_TOKEN,
        Method::POST,
        &format!("/api/sessions/{}/resume-recovery", chat.sid),
        json!({}),
    )
    .await;
    assert_eq!(recovered["alreadyQueued"], false, "{recovered}");
    let after_recovery = chat.answers().await;
    assert!(
        after_recovery.contains(&answer("old-leftover", "queued", "")),
        "{after_recovery:?}"
    );
    let recovery_runs = recorded_runs(&chat.recorded);
    assert!(
        recovery_runs.len() >= 2
            && !recovery_runs[1].contains("old-leftover")
            && recovery_runs[1].contains("one"),
        "{recovery_runs:#?}"
    );
    assert!(
        after_recovery
            .iter()
            .all(|(q, st, _)| q != "old-leftover" || st == "queued"),
        "{after_recovery:?}"
    );
    assert!(
        chat.db
            .list_queued_messages(&chat.sid)
            .expect("list after recovery")
            .iter()
            .any(|m| m.id == old_qm_id),
        "old-qm must remain parked after recovery"
    );

    chat.call(
        SANDBOX_TOKEN,
        Method::POST,
        &format!("/api/sessions/{}/stop", chat.sid),
        json!({}),
    )
    .await;
    let leftover_path = waiting_path(&chat.harness, &chat.sid, "old-leftover").await;
    let sent_stopped = chat
        .call(
            &chat.phone,
            Method::POST,
            &format!("{leftover_path}/send-now"),
            json!({}),
        )
        .await;
    assert_eq!(sent_stopped["status"], "steered", "{sent_stopped}");
    let after_stopped_send = chat.answers().await;
    assert!(
        after_stopped_send
            .iter()
            .any(|(q, st, _)| q == "old-leftover" && st == "completed"),
        "{after_stopped_send:?}"
    );

    let db_path = chat.db.db_path().expect("db path").to_path_buf();
    let sid = chat.sid.clone();
    let reopened = std::sync::Arc::new(
        af_desk_db::DeskDb::open(&db_path, None).expect("reopen db after restart"),
    );
    reopened
        .with_conn(af_desk_db::write_sessions::repair_orphaned_running_turns_on_conn)
        .expect("repair on restart");
    assert_eq!(reopened.get_session(&sid).expect("session").status, "idle");
    assert!(
        reopened
            .next_queued_session_turn_with_attachments(&sid)
            .expect("next turn after restart")
            .is_none()
    );
    assert!(matches!(
        reopened
            .peek_next_queued_message_for_drain(&sid)
            .expect("peek qm after restart"),
        af_desk_db::write_sessions::PeekQueuedMessageOutcome::Empty
    ));
    let still_parked = reopened
        .list_queued_messages(&sid)
        .expect("list after restart");
    assert_eq!(still_parked.len(), 1);
    assert_eq!(still_parked[0].id, old_qm_id);
    drop(reopened);
    chat.harness.shutdown().await;
}
