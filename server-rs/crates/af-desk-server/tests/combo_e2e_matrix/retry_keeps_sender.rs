use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_server::policy_shadow::{
    TurnProvenance, park_queued_turn_provenance_db, record_last_turn_provenance_db,
};
use af_desk_server::providers::SupportedProvider;
use http::Method;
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
                tokio::time::sleep(Duration::from_millis(30)).await;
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
            .map(|run| !LIMITED_ACCESS.iter().any(|limit| run.contains(limit)))
            .collect()
    }

    async fn send_now(&self, path: &str) -> Value {
        let path = format!("{path}/send-now");
        self.call(SANDBOX_TOKEN, Method::POST, &path, json!({}))
            .await
    }
}

#[tokio::test]
async fn two_messages_sent_now_in_line_both_keep_their_senders_rights() {
    for provider in SupportedProvider::ALL {
        for phone_first in [true, false] {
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
        }
    }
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
    for provider in SupportedProvider::ALL {
        for phone_left in [true, false] {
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
        }
    }
}

#[tokio::test]
async fn a_retry_after_a_delete_and_a_stop_uses_the_rights_of_the_dropped_message() {
    for provider in SupportedProvider::ALL {
        for (stop, phone_left) in [("estop", true), ("interrupt", false)] {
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
        }
    }
}

#[tokio::test]
async fn a_retry_after_steering_uses_the_rights_of_the_message_that_waited() {
    for provider in SupportedProvider::ALL {
        for phone_waits in [true, false] {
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
        }
    }
}

#[tokio::test]
async fn a_retry_after_send_now_uses_the_rights_of_the_bot_whose_message_waited() {
    for provider in SupportedProvider::ALL {
        for owner_last in [false, true] {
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
        }
    }
}

#[tokio::test]
async fn a_message_left_after_unarchiving_still_belongs_to_its_sender() {
    for provider in SupportedProvider::ALL {
        for from_phone in [true, false] {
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
            let (status, answered) = call_as(
                &chat.harness,
                &chat.phone,
                Method::DELETE,
                &three,
                json!({}),
            )
            .await;
            assert_eq!(status.is_success(), from_phone, "{case}: {answered}");
            if !from_phone {
                assert_eq!(answered["error"]["code"], "owner_required", "{case}");
                chat.delete(SANDBOX_TOKEN, "three").await;
            }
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
        }
    }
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
