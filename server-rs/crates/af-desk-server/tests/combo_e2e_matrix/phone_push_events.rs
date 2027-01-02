use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::bot_approvals::CreateLiveSessionQuestionInput;
use af_desk_db::factory::FactoryInboxNoticeInput;
use af_desk_db::session_tool_approvals::{
    CreateSessionToolApprovalInput, ToolApprovalRiskLevel, compute_tool_action_hash,
};
use af_desk_server::providers::SupportedProvider;
use af_factory_core::plan::InboxKind;
use af_factory_core::state::HeldReason;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::fake_provider::{FakeCliMode, FakeCliSpec};
use crate::common::sandbox_env::SandboxHarness;
use crate::fake_push::{Pushes, start_fake_push};

const PROJECT: &str = "알림 프로젝트";
const PROMPT: &str = "말한 내용은 비밀";
const COMMAND: &str = "echo 실행할 명령은 비밀";
const QUESTION: &str = "질문한 내용은 비밀";
const NOTICE: &str = "확인함 제목은 비밀";
const PRIVATE: [&str; 6] = [
    PROMPT,
    COMMAND,
    QUESTION,
    NOTICE,
    "conformance ok",
    "simulated failure",
];

struct Rig {
    harness: SandboxHarness,
    db: DeskDb,
    pushes: Pushes,
    release_held: Arc<AtomicBool>,
    project: String,
    repo: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Heard {
    phone: String,
    text: String,
    opens: String,
}

fn heard(phone: &str, text: &str, opens: &str) -> Heard {
    Heard {
        phone: phone.to_string(),
        text: text.to_string(),
        opens: opens.to_string(),
    }
}

impl Rig {
    async fn start(label: &str) -> Self {
        let harness = SandboxHarness::start(label).await;
        let db = DeskDb::open(
            &harness.data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        let release_held = Arc::new(AtomicBool::new(false));
        let (config, pushes) = start_fake_push(&harness.root, Arc::clone(&release_held)).await;
        harness
            .server()
            .set_mobile_push_config_override(Some(config));
        let (project, repo) =
            crate::setup_git_project_with_autonomy(&harness, PROJECT, "repo-push", "auto").await;
        Self {
            harness,
            db,
            pushes,
            release_held,
            project,
            repo,
        }
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> Value {
        let (status, answer) = self.harness.request(method, path, Some(body)).await;
        assert!(status.is_success(), "{path}: {status} {answer}");
        answer
    }

    async fn add_phone(&self, platform: &str, token: &str, projects: &[&str]) {
        self.link("mobile:standard", platform, token, projects)
            .await;
    }

    async fn add_phone_with_quiet_hours(
        &self,
        platform: &str,
        token: &str,
        projects: &[&str],
        quiet_hours: Option<Value>,
    ) {
        self.link_with_quiet_hours("mobile:standard", platform, token, projects, quiet_hours)
            .await;
    }

    async fn link(&self, scope: &str, platform: &str, token: &str, projects: &[&str]) {
        self.link_with_quiet_hours(scope, platform, token, projects, None)
            .await;
    }

    async fn link_with_quiet_hours(
        &self,
        scope: &str,
        platform: &str,
        token: &str,
        projects: &[&str],
        quiet_hours: Option<Value>,
    ) {
        let pair = self
            .call(
                Method::POST,
                "/api/network/mobile-pair",
                json!({
                    "allowLoopback": true,
                    "scope": scope,
                    "projectIds": projects
                }),
            )
            .await;
        let phone = self
            .call(
                Method::POST,
                "/api/auth/pair/exchange",
                json!({
                    "code": pair["code"],
                    "env": pair["environmentId"],
                    "scope": scope,
                    "deviceId": token,
                    "deviceName": token,
                    "platform": "ios"
                }),
            )
            .await;
        let mut body = json!({
            "deviceId": phone["sessionId"],
            "platform": platform,
            "token": token
        });
        if let Some(quiet_hours) = quiet_hours {
            body["quietHours"] = quiet_hours;
        }
        self.call(Method::POST, "/api/mobile/push-token", body)
            .await;
    }

    async fn set_categories(&self, categories: Value) {
        self.call(
            Method::PATCH,
            "/api/settings",
            json!({ "notifications": { "categories": categories } }),
        )
        .await;
    }

    async fn say(&self, provider: SupportedProvider, mode: FakeCliMode) -> String {
        self.say_in(provider, mode, Some(&self.project), &self.repo)
            .await
    }

    async fn say_in(
        &self,
        provider: SupportedProvider,
        mode: FakeCliMode,
        project: Option<&str>,
        cwd: &Path,
    ) -> String {
        let pid_file = self.harness.root.join("held.pid");
        let grandchild_pid_file = self.harness.root.join("held-grandchild.pid");
        let _ = std::fs::remove_file(&pid_file);
        let slow = mode == FakeCliMode::Slow;
        self.harness.install_fake_provider(
            provider,
            &FakeCliSpec {
                mode,
                pid_file: slow.then_some(&pid_file),
                grandchild_pid_file: slow.then_some(&grandchild_pid_file),
                ..FakeCliSpec::default()
            },
        );
        let mut body = json!({
            "provider": provider.id(),
            "role": "worker",
            "autonomy": "auto",
            "cwd": cwd.display().to_string(),
            "text": PROMPT
        });
        if let Some(project) = project {
            body["projectId"] = json!(project);
        }
        let created = self.call(Method::POST, "/api/sessions", body).await;
        let sid = created["sessionId"].as_str().expect("sid").to_string();
        if slow {
            crate::wait_for_pid_file(&pid_file, provider.id()).await;
        } else {
            self.harness.wait_for_session_terminal(&sid).await;
        }
        sid
    }

    async fn running_turn(&self, sid: &str) -> String {
        let (status, snapshot) = self
            .harness
            .request(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        snapshot["turns"][0]["id"]
            .as_str()
            .expect("turn")
            .to_string()
    }

    async fn ask_approval(&self, provider: SupportedProvider, sid: &str) {
        let turn = self.running_turn(sid).await;
        let input = json!({ "command": COMMAND });
        let now = chrono::Utc::now();
        self.db
            .create_session_tool_approval_unless_estopped(&CreateSessionToolApprovalInput {
                approval_id: &format!("approval-{sid}"),
                session_id: sid,
                turn_id: &turn,
                provider: provider.id(),
                request_id: "request-approval",
                tool_name: "Bash",
                tool_input: &input,
                risk_level: ToolApprovalRiskLevel::Medium,
                security_warning: None,
                action_hash: &compute_tool_action_hash(
                    sid,
                    &turn,
                    provider.id(),
                    "request-approval",
                    "Bash",
                    &input,
                ),
                created_at: &now.to_rfc3339(),
                expires_at: &(now + chrono::Duration::hours(1)).to_rfc3339(),
            })
            .expect("approval");
        self.publish().await;
    }

    async fn ask_question(&self, sid: &str) {
        let turn = self.running_turn(sid).await;
        self.db
            .create_live_session_user_question_unless_estopped(&CreateLiveSessionQuestionInput {
                session_id: sid,
                turn_id: &turn,
                request_id: "request-question",
                title: QUESTION,
                body: QUESTION,
                questions: &[json!({ "id": "q1", "question": QUESTION, "options": ["a", "b"] })],
                provider_asks_questions: |raw| {
                    SupportedProvider::from_id(raw)
                        .is_ok_and(|p| p.descriptor().capabilities.interactive_question)
                },
            })
            .expect("question");
        self.publish().await;
    }

    async fn hold_over_budget(&self, item: &str) {
        self.db
            .raise_factory_inbox_notice(&FactoryInboxNoticeInput {
                project_id: &self.project,
                item_id: item,
                core_kind: &InboxKind::Held {
                    reason: HeldReason::ItemBudget,
                },
                wire_kind: "conflict",
                priority: "high",
                title: NOTICE,
                body: Some(NOTICE),
                pr: None,
            })
            .expect("budget hold");
        self.publish().await;
    }

    async fn tell(&self, sid: &str, event: &str, payload: Value) {
        self.db
            .append_event(Some(sid), event, &payload)
            .expect("event");
        self.publish().await;
    }

    async fn publish(&self) {
        self.call(
            Method::PATCH,
            "/api/settings",
            json!({ "notifications": { "sound": true } }),
        )
        .await;
    }

    async fn stop(&self, sid: &str) {
        self.call(
            Method::POST,
            &format!("/api/sessions/{sid}/interrupt"),
            json!({}),
        )
        .await;
        self.harness.wait_for_session_terminal(sid).await;
    }

    async fn wait_for(&self, count: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while self.pushes.lock().expect("pushes").len() < count {
            assert!(
                tokio::time::Instant::now() < deadline,
                "waited for {count} pushes: {:?}",
                self.pushes.lock().expect("pushes")
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn everything_heard(&self, count: usize) -> Vec<Heard> {
        self.wait_for(count).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let pushes = std::mem::take(&mut *self.pushes.lock().expect("pushes"));
        let mut deliveries = HashSet::new();
        let mut all: Vec<Heard> = pushes
            .into_iter()
            .map(|(path, push)| {
                let raw = push.to_string();
                for private in PRIVATE {
                    assert!(!raw.contains(private), "{private} is in {raw}");
                }
                let (phone, text, data) = match path.strip_prefix("/3/device/") {
                    Some(token) => (json!(token), &push["aps"]["alert"]["body"], &push),
                    None => (
                        push["message"]["token"].clone(),
                        &push["message"]["notification"]["body"],
                        &push["message"]["data"],
                    ),
                };
                let phone = phone.as_str().expect("token").to_string();
                let delivery = data["deliveryId"].as_str().expect("deliveryId");
                assert!(!delivery.contains(['/', '\\', '.']), "{delivery}");
                assert!(
                    deliveries.insert((phone.clone(), delivery.to_string())),
                    "{phone} heard {delivery} twice"
                );
                Heard {
                    phone,
                    text: text.as_str().expect("text").to_string(),
                    opens: data["sessionId"]
                        .as_str()
                        .or_else(|| data["targetKind"].as_str())
                        .expect("target")
                        .to_string(),
                }
            })
            .collect();
        all.sort();
        all
    }
}

#[tokio::test]
async fn every_provider_tells_each_phone_once_in_the_same_words() {
    let both = |text: &str, sid: &str| {
        let text = format!("{PROJECT}: {text}");
        vec![
            heard("apns-phone", &text, sid),
            heard("fcm-phone", &text, sid),
        ]
    };
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let rig = Rig::start(&format!("push-providers-{}", provider.id())).await;
                rig.set_categories(json!({ "turn_completed": true })).await;
                rig.add_phone("apns", "apns-phone", &[]).await;
                rig.add_phone("fcm", "fcm-phone", &[]).await;
                let sid = rig.say(provider, FakeCliMode::Ok).await;
                assert_eq!(
                    rig.everything_heard(2).await,
                    both("대화가 끝났어요", &sid),
                    "{}",
                    provider.id()
                );
                let sid = rig.say(provider, FakeCliMode::Fail).await;
                assert_eq!(
                    rig.everything_heard(2).await,
                    both("대화가 실패했어요", &sid),
                    "{}",
                    provider.id()
                );
                let sid = rig.say(provider, FakeCliMode::Slow).await;
                rig.ask_approval(provider, &sid).await;
                assert_eq!(
                    rig.everything_heard(2).await,
                    both("승인을 기다려요", &sid),
                    "{}",
                    provider.id()
                );
                rig.stop(&sid).await;
                assert_eq!(
                    rig.everything_heard(0).await,
                    Vec::<Heard>::new(),
                    "{}: a person stopped it",
                    provider.id()
                );
                rig.harness.shutdown().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn only_phones_allowed_in_the_project_hear_about_it() {
    let rig = Rig::start("push-projects").await;
    rig.set_categories(json!({ "turn_completed": true })).await;
    let (other, _) =
        crate::setup_git_project_with_autonomy(&rig.harness, "다른 프로젝트", "repo-other", "auto")
            .await;
    rig.add_phone("apns", "apns-every-project", &[]).await;
    rig.add_phone("apns", "apns-this-project", &[&rig.project])
        .await;
    rig.add_phone("apns", "apns-other-project", &[&other]).await;
    rig.link("qa:node", "apns", "apns-test-machine", &[&rig.project])
        .await;
    let phones = |heard: Vec<Heard>| -> BTreeSet<String> {
        heard.into_iter().map(|heard| heard.phone).collect()
    };

    rig.say(SupportedProvider::ALL[0], FakeCliMode::Ok).await;
    assert_eq!(
        phones(rig.everything_heard(2).await),
        BTreeSet::from([
            "apns-every-project".to_string(),
            "apns-this-project".to_string()
        ])
    );
    rig.say_in(
        SupportedProvider::ALL[0],
        FakeCliMode::Ok,
        None,
        &rig.harness.repo_dir,
    )
    .await;
    assert_eq!(
        phones(rig.everything_heard(1).await),
        BTreeSet::from(["apns-every-project".to_string()])
    );
    rig.harness.shutdown().await;
}

#[tokio::test]
async fn the_newest_link_of_a_phone_decides_what_it_hears() {
    let rig = Rig::start("push-linked-again").await;
    rig.set_categories(json!({ "turn_completed": true })).await;
    let (other, _) =
        crate::setup_git_project_with_autonomy(&rig.harness, "다른 프로젝트", "repo-other", "auto")
            .await;
    for (token, links) in [
        ("apns-now-limited", [None, Some(&other)]),
        ("apns-now-free", [Some(&other), None]),
    ] {
        for limit in links {
            let projects: Vec<&str> = limit.into_iter().map(String::as_str).collect();
            rig.add_phone("apns", token, &projects).await;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    let sid = rig.say(SupportedProvider::ALL[0], FakeCliMode::Ok).await;
    assert_eq!(
        rig.everything_heard(1).await,
        vec![heard(
            "apns-now-free",
            &format!("{PROJECT}: 대화가 끝났어요"),
            &sid
        )]
    );
    rig.harness.shutdown().await;
}

#[tokio::test]
async fn a_relinked_phone_keeps_silent_wins_only_when_newest_link_allows() {
    let now = chrono::Utc::now();
    let quiet = json!({
        "enabled": true,
        "start": (now - chrono::Duration::hours(2)).format("%H:%M").to_string(),
        "end": (now + chrono::Duration::hours(2)).format("%H:%M").to_string(),
        "timezone": "UTC",
    });
    let rig = Rig::start("push-relink-quiet").await;
    rig.set_categories(json!({ "turn_completed": true })).await;
    let (other, _) =
        crate::setup_git_project_with_autonomy(&rig.harness, "다른 프로젝트", "repo-other", "auto")
            .await;

    rig.add_phone_with_quiet_hours("apns", "apns-relink-blocked", &[], Some(quiet.clone()))
        .await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    rig.add_phone("apns", "apns-relink-blocked", &[&other])
        .await;

    rig.add_phone_with_quiet_hours("apns", "apns-relink-silent", &[], Some(quiet))
        .await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    rig.add_phone("apns", "apns-relink-silent", &[&other]).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    rig.add_phone("apns", "apns-relink-silent", &[]).await;

    let sid = rig.say(SupportedProvider::ALL[0], FakeCliMode::Ok).await;
    rig.wait_for(1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let pushes = std::mem::take(&mut *rig.pushes.lock().expect("pushes"));
    assert_eq!(pushes.len(), 1, "{pushes:?}");
    let (path, push) = &pushes[0];
    assert_eq!(path, "/3/device/apns-relink-silent");
    assert_eq!(push["sessionId"].as_str(), Some(sid.as_str()));
    assert!(push["aps"].get("sound").is_none(), "{push}");
    rig.harness.shutdown().await;
}

#[tokio::test]
async fn an_unknown_provider_sounds_the_same_and_a_server_error_is_a_failure() {
    let rig = Rig::start("push-unknown-provider").await;
    rig.set_categories(json!({ "turn_completed": true })).await;
    let sid = rig.say(SupportedProvider::ALL[0], FakeCliMode::Ok).await;
    let renamed = rig
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET provider = 'unseen-provider' WHERE id = ?1",
                [&sid],
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("rename the provider");
    assert_eq!(renamed, 1);
    rig.add_phone("apns", "apns-phone", &[]).await;
    for (event, payload, text) in [
        (
            "agent.turn.completed",
            json!({ "turnId": "turn-done" }),
            Some("대화가 끝났어요"),
        ),
        (
            "agent.turn.failed",
            json!({ "turnId": "turn-failed" }),
            Some("대화가 실패했어요"),
        ),
        (
            "session.tool_approval.requested",
            json!({ "approvalId": "approval-unseen" }),
            Some("승인을 기다려요"),
        ),
        (
            "agent.turn.completed",
            json!({ "turnId": "turn-stopped", "interrupted": true }),
            None,
        ),
        (
            "agent.turn.completed",
            json!({ "turnId": "turn-paused", "interrupted": true, "reason": "estop_active" }),
            None,
        ),
        (
            "agent.turn.completed",
            json!({ "turnId": "turn-broken", "interrupted": true, "reason": "internal_error" }),
            Some("대화가 실패했어요"),
        ),
    ] {
        rig.tell(&sid, event, payload.clone()).await;
        let expected: Vec<Heard> = text
            .map(|text| heard("apns-phone", &format!("{PROJECT}: {text}"), &sid))
            .into_iter()
            .collect();
        assert_eq!(
            rig.everything_heard(expected.len()).await,
            expected,
            "{event} {payload}"
        );
    }
    rig.harness.shutdown().await;
}

#[tokio::test]
async fn a_switched_off_kind_stays_silent_while_questions_and_approvals_still_come() {
    let rig = Rig::start("push-settings").await;
    rig.add_phone("apns", "apns-phone", &[]).await;
    let one =
        |text: &str, opens: &str| vec![heard("apns-phone", &format!("{PROJECT}: {text}"), opens)];
    let asking = SupportedProvider::Claude;

    rig.set_categories(json!({ "needs_you": false, "failure": false }))
        .await;
    rig.say(asking, FakeCliMode::Ok).await;
    rig.say(asking, FakeCliMode::Fail).await;
    rig.hold_over_budget("item-1").await;
    assert_eq!(rig.everything_heard(0).await, Vec::<Heard>::new());

    let sid = rig.say(asking, FakeCliMode::Slow).await;
    rig.ask_question(&sid).await;
    assert_eq!(
        rig.everything_heard(1).await,
        one("답을 기다리는 질문이 있어요", &sid)
    );
    rig.ask_approval(asking, &sid).await;
    assert_eq!(rig.everything_heard(1).await, one("승인을 기다려요", &sid));
    rig.stop(&sid).await;

    rig.set_categories(json!({ "needs_you": true, "failure": true }))
        .await;
    rig.hold_over_budget("item-2").await;
    assert_eq!(
        rig.everything_heard(1).await,
        one("예산을 넘어 멈춘 일이 있어요", "notifications")
    );
    rig.harness.shutdown().await;
}

#[tokio::test]
async fn a_push_server_that_never_answers_holds_up_nothing_else() {
    let rig = Rig::start("push-slow").await;
    rig.set_categories(json!({ "turn_completed": true })).await;
    rig.add_phone("apns", "apns-held", &[]).await;
    let first = rig.say(SupportedProvider::ALL[0], FakeCliMode::Ok).await;
    rig.wait_for(1).await;
    let second = rig.say(SupportedProvider::ALL[0], FakeCliMode::Ok).await;
    let mut expected = vec![
        heard("apns-held", &format!("{PROJECT}: 대화가 끝났어요"), &first),
        heard("apns-held", &format!("{PROJECT}: 대화가 끝났어요"), &second),
    ];
    expected.sort();
    assert_eq!(rig.everything_heard(2).await, expected);
    assert!(!rig.release_held.swap(true, Ordering::AcqRel));
    rig.harness.shutdown().await;
}

#[tokio::test]
async fn computed_af_inbox_items_push_once_and_respect_project_scope_and_redaction() {
    let rig = Rig::start("push-computed-af").await;
    let (other, _) =
        crate::setup_git_project_with_autonomy(&rig.harness, "다른 프로젝트", "repo-other", "auto")
            .await;
    rig.add_phone("apns", "apns-every-project", &[]).await;
    rig.add_phone("apns", "apns-this-project", &[&rig.project])
        .await;
    rig.add_phone("apns", "apns-other-project", &[&other]).await;

    let mk_item = |id: &str,
                   kind: &str,
                   notify: &str,
                   project_id: &str,
                   run: &str,
                   attempts: i64,
                   stderr: &str| {
        af_desk_db::InboxItemRecord {
            id: id.to_string(),
            kind: kind.to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            notify: notify.to_string(),
            title: NOTICE.to_string(),
            body: Some(stderr.to_string()),
            project_id: Some(project_id.to_string()),
            session_id: None,
            thread_id: None,
            item_id: None,
            request_id: None,
            issue: None,
            pr: None,
            automation_run_id: None,
            attempts,
            created_at: "2026-12-27T00:00:00Z".to_string(),
            updated_at: format!("2026-12-27T00:0{attempts}:00Z"),
            resolved_at: None,
            resolution: Some(json!({
                "af": {
                    "project": project_id,
                    "cardKey": "card-secret",
                    "run": run,
                    "stderrTail": stderr,
                }
            })),
            questions: None,
        }
    };

    let fail_tick_1 = mk_item(
        &format!("af:{}:card-1:attach_failed", rig.project),
        "attach_failed",
        "failure",
        &rig.project,
        "run-1",
        1,
        "simulated failure",
    );
    let fail_tick_2 = mk_item(
        &format!("af:{}:card-1:attach_failed", rig.project),
        "attach_failed",
        "failure",
        &rig.project,
        "run-1",
        2,
        "simulated failure",
    );
    let other_needs_interactive = mk_item(
        &format!("af:{other}:card-2:attach_needs_interactive"),
        "attach_needs_interactive",
        "needs_you",
        &other,
        "run-other-1",
        1,
        "conformance ok",
    );

    rig.harness
        .server()
        .publish_computed_af_inbox(vec![fail_tick_1, other_needs_interactive.clone()]);
    rig.harness
        .server()
        .publish_computed_af_inbox(vec![fail_tick_2, other_needs_interactive]);

    let mut expected = vec![
        heard(
            "apns-every-project",
            &format!("{PROJECT}: 실패한 일이 있어요"),
            "notifications",
        ),
        heard(
            "apns-this-project",
            &format!("{PROJECT}: 실패한 일이 있어요"),
            "notifications",
        ),
        heard(
            "apns-every-project",
            "다른 프로젝트: 대화형으로 이어갈 일이 있어요",
            "notifications",
        ),
        heard(
            "apns-other-project",
            "다른 프로젝트: 대화형으로 이어갈 일이 있어요",
            "notifications",
        ),
    ];
    expected.sort();
    assert_eq!(rig.everything_heard(4).await, expected);

    let fail_new_run = mk_item(
        &format!("af:{}:card-1:attach_failed", rig.project),
        "attach_failed",
        "failure",
        &rig.project,
        "run-2",
        1,
        "simulated failure",
    );
    rig.harness
        .server()
        .publish_computed_af_inbox(vec![fail_new_run]);
    let mut expected_new_run = vec![
        heard(
            "apns-every-project",
            &format!("{PROJECT}: 실패한 일이 있어요"),
            "notifications",
        ),
        heard(
            "apns-this-project",
            &format!("{PROJECT}: 실패한 일이 있어요"),
            "notifications",
        ),
    ];
    expected_new_run.sort();
    assert_eq!(rig.everything_heard(2).await, expected_new_run);

    rig.harness.shutdown().await;
}
