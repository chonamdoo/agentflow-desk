use super::*;

use chrono::{DateTime, SecondsFormat, TimeDelta, Timelike, Utc};

const RESUME_TEXT: &str = "continue where you left off";
const QUIET: Duration = Duration::from_millis(600);
const SHORT_GAP: Duration = Duration::from_millis(40);
const LIMIT_CLI: &str = r#"#!/bin/sh
set -eu
dir='@DIR@'
limit=''
if [ -f "$dir/limited" ]; then limit=$(cat "$dir/limited"); fi
case "${1:-}" in
  --version|-v) echo '9.9.9'; exit 0 ;;
  auth|login) printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai"}'; exit 0 ;;
esac
if [ "${1:-}" = "acp" ] || [ "${1:-}" = "--no-memory" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":true}}}}\n' "$id" ;;
      *'"method":"_x.ai/hooks/list"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"result":{"hooks":[{"name":"plugin/desk-ask-first/","matcher":"^Bash$","disabled":false},{"name":"plugin/desk-ask-first/","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}]}}}\n' "$id" ;;
      *'"method":"session/new"'*|*'"method":"session/resume"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"limit-s-1"}}\n' "$id" ;;
      *'"method":"session/prompt"'*)
        printf '%s\n' "$(env | grep -o 'profiles/acc-[A-Za-z0-9_-]*' | head -n 1)" >> "$dir/logins"
        echo turn >> "$dir/turns"
        while [ -f "$dir/hold" ]; do sleep 0.02; done
        if [ -n "$limit" ]; then
          printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32000,"message":"%s"}}\n' "$id" "$limit"
          exit 17
        fi
        printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"limit-s-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"resumed"}}}}\n'
        printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
      *'"method":"session/close"'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
        exit 0 ;;
      *)
        if [ -n "$id" ]; then
          printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"Method not found"}}\n' "$id"
        fi ;;
    esac
  done
  exit 0
fi
printf '%s\n' "$(env | grep -o 'profiles/acc-[A-Za-z0-9_-]*' | head -n 1)" >> "$dir/logins"
echo turn >> "$dir/turns"
while [ -f "$dir/hold" ]; do sleep 0.02; done
if [ -n "$limit" ]; then
  printf '%s\n' "$limit" >&2
  exit 1
fi
if [ "${1:-}" = "exec" ] || [ "${2:-}" = "exec" ]; then
  printf '%s\n' '{"type":"thread.started","thread_id":"limit-th-1"}'
  printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"resumed"}}'
  exit 0
fi
printf '%s\n' '{"type":"result","result":"resumed","session_id":"limit-c-1"}'
"#;

struct Desk {
    root: PathBuf,
    srv: RunningServer,
}

impl Desk {
    async fn start(label: &str) -> Self {
        let root = unique_temp_dir(label);
        fs::create_dir_all(root.join("repo")).expect("repo dir");
        fake_provider::write_executable(
            &root.join("limit-cli"),
            &LIMIT_CLI.replace("@DIR@", &root.display().to_string()),
        );
        let desk = Self {
            srv: spawn_test_server(&root, None).await,
            root,
        };
        desk.install_cli();
        desk.set_limit_resume_mode("auto_resume").await;
        desk
    }

    async fn start_default(label: &str) -> Self {
        let root = unique_temp_dir(label);
        fs::create_dir_all(root.join("repo")).expect("repo dir");
        fake_provider::write_executable(
            &root.join("limit-cli"),
            &LIMIT_CLI.replace("@DIR@", &root.display().to_string()),
        );
        let desk = Self {
            srv: spawn_test_server(&root, None).await,
            root,
        };
        desk.install_cli();
        desk
    }

    async fn restart(self, host_mode: HostMode) -> Self {
        let root = self.shut_down().await;
        Self {
            srv: spawn_test_server_in(&root, None, host_mode).await,
            root,
        }
    }

    async fn shut_down(self) -> PathBuf {
        self.srv.shutdown().await;
        self.root
    }

    async fn stop(self) {
        let root = self.shut_down().await;
        let _ = fs::remove_dir_all(root);
    }

    fn install_cli(&self) {
        self.srv
            .set_test_provider_bin(Some(self.root.join("limit-cli")));
    }

    fn set_gap(&self, gap: Duration) {
        self.srv.set_test_session_auto_retry_delays(Some(vec![gap]));
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Value {
        let (status, response) = http_req(self.srv.port(), method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {response}");
        response
    }

    async fn set_auto_retry(&self, enabled: bool) {
        self.call(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "sessions": { "autoRetry": enabled },
                "providers": { "autoSwitchOnLimit": false }
            })),
        )
        .await;
    }

    async fn set_limit_resume_mode(&self, mode: &str) {
        self.call(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "sessions": { "autoRetry": true, "limitResumeMode": mode },
                "providers": { "autoSwitchOnLimit": false }
            })),
        )
        .await;
    }

    fn make_notification_due(&self, sid: &str, late: TimeDelta) {
        let at = (Utc::now() - late).to_rfc3339_opts(SecondsFormat::Millis, true);
        let updated = self
            .db()
            .with_conn(|conn| {
                Ok(conn.execute(
                    "UPDATE session_limit_notifications SET notify_at = ?2 \
                     WHERE session_id = ?1 AND notify_at IS NOT NULL",
                    [sid, at.as_str()],
                )?)
            })
            .expect("make notification due");
        assert_eq!(updated, 1, "{sid}");
        self.srv.notify_limit_resume_loop();
    }

    fn limit_until(&self, reset: Option<DateTime<Utc>>) {
        self.limit_with("HTTP 429 quota exceeded", reset);
    }

    fn limit_with(&self, message: &str, reset: Option<DateTime<Utc>>) {
        self.srv.set_test_session_auto_retry_delays(None);
        let hint = reset
            .map(|at| {
                format!(
                    " · resets {}",
                    at.to_rfc3339_opts(SecondsFormat::Secs, true)
                )
            })
            .unwrap_or_default();
        fs::write(self.root.join("limited"), format!("{message}{hint}"))
            .expect("limit the provider");
    }

    fn lift_limit(&self) {
        fs::remove_file(self.root.join("limited")).expect("lift the limit");
        self.set_gap(SHORT_GAP);
    }

    fn turns_run(&self) -> usize {
        fs::read_to_string(self.root.join("turns"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn logins(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("logins"))
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect()
    }

    async fn detail(&self, sid: &str) -> Value {
        self.call(Method::GET, &format!("/api/sessions/{sid}"), None)
            .await
    }

    async fn settled(&self, sid: &str, turns: usize) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let detail = self.detail(sid).await;
            let statuses = turn_statuses(&detail);
            let is_open = statuses
                .iter()
                .any(|status| matches!(*status, "running" | "starting" | "queued"));
            if statuses.len() == turns && !is_open && self.srv.active_turn_count() == 0 {
                return detail;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{sid} never settled on {turns} turns: {statuses:?}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn new_chat(&self, provider: &str) -> String {
        let created = self
            .call(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": provider,
                    "text": "long task",
                    "cwd": self.root.join("repo").display().to_string()
                })),
            )
            .await;
        created["sessionId"].as_str().expect("sid").to_string()
    }

    async fn limited(&self, sid: &str) -> Value {
        let detail = self.settled(sid, 1).await;
        assert_eq!(
            detail["turns"][0]["error"]["code"], "usage_limit_reached",
            "{sid}: {detail}"
        );
        detail
    }

    async fn limited_chat(&self, provider: &str) -> (String, Value) {
        let sid = self.new_chat(provider).await;
        let detail = self.limited(&sid).await;
        (sid, detail)
    }

    async fn held_chat(&self, provider: &str) -> String {
        let ran = self.turns_run();
        fs::write(self.root.join("hold"), "").expect("hold the provider");
        let sid = self.new_chat(provider).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while self.turns_run() == ran {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{provider} never started"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        sid
    }

    async fn release(&self, sid: &str) {
        fs::remove_file(self.root.join("hold")).expect("release the provider");
        self.limited(sid).await;
    }

    async fn scheduled_chat(&self, provider: &str) -> String {
        let (sid, detail) = self.limited_chat(provider).await;
        assert_eq!(
            detail["session"]["limitResume"]["state"], "scheduled",
            "{provider}: {detail}"
        );
        sid
    }

    async fn act(&self, sid: &str, action: &str, body: Value) {
        self.call(
            Method::POST,
            &format!("/api/sessions/{sid}/{action}"),
            Some(body),
        )
        .await;
    }

    fn db(&self) -> std::sync::Arc<DeskDb> {
        self.srv.state().db.clone().expect("db")
    }

    fn register_account(&self, provider: &str) -> String {
        self.register_account_named(provider, &format!("acc-{provider}"))
    }

    fn register_account_named(&self, provider: &str, id: &str) -> String {
        let db = self.db();
        db.create_provider_account(&json!({
            "id": id,
            "providerKind": provider,
            "label": id,
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": format!("profiles/{id}"),
            "enabled": true
        }))
        .expect("register account");
        let data_dir = db.data_dir().expect("data dir");
        fs::create_dir_all(data_dir.join("profiles").join(id)).expect("account folder");
        db.append_account_to_provider_allowlist(data_dir, provider, id, None)
            .expect("allow the account");
        id.to_string()
    }

    async fn limit_resume(&self, sid: &str) -> Value {
        self.detail(sid).await["session"]["limitResume"].clone()
    }

    fn update_reservations(&self, change: &str, chat: &str) -> usize {
        self.db()
            .with_conn(|conn| {
                Ok(conn.execute(
                    &format!(
                        "UPDATE session_limit_resumes SET {change} \
                         WHERE session_id LIKE ?1 AND resume_at IS NOT NULL"
                    ),
                    [chat],
                )?)
            })
            .expect("update reservations")
    }

    fn edit_reservation(&self, sid: &str, change: &str) {
        assert_eq!(self.update_reservations(change, sid), 1, "{sid}");
    }

    fn make_due(&self, sid: &str, late: TimeDelta) {
        self.edit_reservation(sid, &resume_at(late));
    }

    fn make_due_if_pending(&self, sid: &str, late: TimeDelta) {
        let _ = self.update_reservations(&resume_at(late), sid);
        self.srv.notify_limit_resume_loop();
    }

    fn make_all_due(&self) {
        self.update_reservations(&resume_at(TimeDelta::minutes(1)), "%");
    }

    async fn assert_resumes(&self, sid: &str, label: &str) -> Value {
        self.srv.notify_limit_resume_loop();
        let detail = self.settled(sid, 2).await;
        assert_eq!(turn_statuses(&detail), ["failed", "completed"], "{label}");
        assert_eq!(detail["session"]["limitResume"], Value::Null, "{label}");
        let is_continued = detail["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|record| {
                record["item"]["kind"] == "user_message"
                    && record["item"]["input"]["text"]
                        .as_str()
                        .is_some_and(|text| text.contains(RESUME_TEXT))
            });
        assert!(is_continued, "{label}: {detail}");
        detail
    }

    async fn assert_none_resume(&self, checks: &[(&str, &str, &str)]) {
        self.srv.notify_limit_resume_loop();
        tokio::time::sleep(QUIET).await;
        for (sid, reason, label) in checks {
            let detail = self.detail(sid).await;
            assert_eq!(turn_statuses(&detail), ["failed"], "{label}");
            let resume = &detail["session"]["limitResume"];
            assert_eq!(resume["state"], "not_scheduled", "{label}: {resume}");
            assert_eq!(resume["reason"], *reason, "{label}: {resume}");
            assert_eq!(resume["resumeAt"], Value::Null, "{label}");
            assert_eq!(resume["failedTurnId"], detail["turns"][0]["id"], "{label}");
        }
    }

    async fn assert_never_resumes(&self, sid: &str, reason: &str, label: &str) {
        self.assert_none_resume(&[(sid, reason, label)]).await;
    }
}

fn resume_at(late: TimeDelta) -> String {
    let at = (Utc::now() - late).to_rfc3339_opts(SecondsFormat::Millis, true);
    format!("resume_at = '{at}'")
}

fn turn_statuses(detail: &Value) -> Vec<&str> {
    detail["turns"]
        .as_array()
        .expect("turns")
        .iter()
        .filter_map(|turn| turn["status"].as_str())
        .collect()
}

fn time(value: &Value) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value.as_str().expect("time"))
        .expect("RFC 3339 time")
        .with_timezone(&Utc)
}

fn in_one_hour() -> DateTime<Utc> {
    (Utc::now() + TimeDelta::hours(1))
        .with_nanosecond(0)
        .expect("whole seconds")
}

#[tokio::test]
async fn a_limited_chat_resumes_once_after_restarts_for_every_provider() {
    let desk = Desk::start("limit-restart").await;
    let reset = in_one_hour();
    desk.limit_until(Some(reset));
    let mut chats = Vec::new();
    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let (sid, detail) = desk.limited_chat(id).await;
        let turn = &detail["turns"][0];
        assert_eq!(time(&turn["error"]["resetsAt"]), reset, "{id}");
        let resume = detail["session"]["limitResume"].clone();
        assert_eq!(resume["state"], "scheduled", "{id}: {resume}");
        assert_eq!(resume["failedTurnId"], turn["id"], "{id}");
        assert_eq!(resume["reason"], Value::Null, "{id}");
        assert_eq!(
            time(&resume["resumeAt"]),
            reset + TimeDelta::minutes(1),
            "{id}"
        );
        chats.push((sid, resume));
    }
    let ran = desk.turns_run();

    let desk = desk.restart(HostMode::Normal).await;
    for (sid, resume) in &chats {
        let snapshot = desk
            .call(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
            .await;
        assert_eq!(&snapshot["session"]["limitResume"], resume, "{sid}");
        let detail = desk.detail(sid).await;
        assert_eq!(&detail["session"]["limitResume"], resume, "{sid}");
        assert_eq!(time(&detail["turns"][0]["error"]["resetsAt"]), reset);
    }
    desk.install_cli();
    desk.lift_limit();
    for (sid, _) in &chats {
        desk.make_due(sid, TimeDelta::minutes(1));
    }
    for (sid, _) in &chats {
        desk.assert_resumes(sid, sid).await;
    }
    assert_eq!(desk.turns_run(), ran + chats.len());

    let desk = desk.restart(HostMode::Normal).await;
    desk.install_cli();
    desk.set_gap(SHORT_GAP);
    desk.srv.notify_limit_resume_loop();
    tokio::time::sleep(QUIET).await;
    for (sid, _) in &chats {
        let detail = desk.detail(sid).await;
        assert_eq!(turn_statuses(&detail), ["failed", "completed"], "{sid}");
    }
    assert_eq!(desk.turns_run(), ran + chats.len());
    desk.stop().await;
}

#[tokio::test]
async fn a_resume_accepted_right_before_a_crash_is_not_sent_again() {
    let desk = Desk::start("limit-crash").await;
    desk.limit_until(Some(in_one_hour()));
    let mut chats = Vec::new();
    for provider in SupportedProvider::ALL {
        let (sid, detail) = desk.limited_chat(provider.id()).await;
        let failed_turn_id = detail["turns"][0]["id"].as_str().expect("turn").to_string();
        chats.push((sid, failed_turn_id));
    }
    desk.lift_limit();
    let ran = desk.turns_run();
    for (sid, _) in &chats {
        desk.edit_reservation(sid, &resume_at(TimeDelta::minutes(-1)));
    }
    desk.call(
        Method::PATCH,
        "/api/settings",
        Some(json!({ "sessions": { "continueAfterRestart": false } })),
    )
    .await;

    let root = desk.shut_down().await;
    let db = DeskDb::open(
        &root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    for (sid, failed_turn_id) in &chats {
        db.append_limit_resume_turn(sid, failed_turn_id, RESUME_TEXT)
            .expect("accept the resume");
    }
    db.close().expect("close db");
    drop(db);

    let desk = Desk {
        srv: spawn_test_server(&root, None).await,
        root,
    };
    desk.install_cli();
    desk.set_gap(SHORT_GAP);
    desk.make_all_due();
    desk.srv.notify_limit_resume_loop();
    tokio::time::sleep(QUIET).await;
    for (sid, _) in &chats {
        let detail = desk.detail(sid).await;
        assert_eq!(turn_statuses(&detail), ["failed", "interrupted"], "{sid}");
        assert_eq!(detail["session"]["limitResume"], Value::Null, "{sid}");
    }
    assert_eq!(desk.turns_run(), ran);
    desk.stop().await;
}

#[tokio::test]
async fn a_held_server_keeps_overdue_resumes_until_it_runs_normally() {
    let desk = Desk::start("limit-hold").await;
    desk.limit_until(Some(in_one_hour()));
    let mut chats = Vec::new();
    for provider in SupportedProvider::ALL {
        chats.push(desk.scheduled_chat(provider.id()).await);
    }
    desk.lift_limit();
    let ran = desk.turns_run();

    let desk = desk.restart(HostMode::BootHold).await;
    desk.install_cli();
    for sid in &chats {
        desk.make_due(sid, TimeDelta::minutes(1));
    }
    desk.srv.notify_limit_resume_loop();
    tokio::time::sleep(QUIET).await;
    for sid in &chats {
        let detail = desk.detail(sid).await;
        assert_eq!(turn_statuses(&detail), ["failed"], "{sid}");
        assert_eq!(detail["session"]["limitResume"]["state"], "scheduled");
        desk.make_due(sid, TimeDelta::hours(25));
        let too_late = desk.limit_resume(sid).await;
        assert_eq!(too_late["reason"], "expired", "{sid}: {too_late}");
        desk.make_due(sid, TimeDelta::hours(-1));
    }
    assert_eq!(desk.turns_run(), ran);

    let desk = desk.restart(HostMode::Normal).await;
    desk.install_cli();
    desk.set_gap(SHORT_GAP);
    for sid in &chats {
        desk.make_due(sid, TimeDelta::minutes(1));
        desk.assert_resumes(sid, sid).await;
    }
    desk.stop().await;
}

#[tokio::test]
async fn overdue_chats_resume_one_at_a_time_from_the_earliest() {
    let gap = Duration::from_millis(800);
    let desk = Desk::start("limit-order").await;
    desk.limit_until(Some(in_one_hour()));
    let mut chats = Vec::new();
    for (provider, minutes_late) in SupportedProvider::ALL.into_iter().cycle().zip([1, 3, 2]) {
        let sid = desk.scheduled_chat(provider.id()).await;
        chats.push((minutes_late, sid));
    }
    desk.lift_limit();
    desk.set_gap(gap);
    for (minutes_late, sid) in &chats {
        desk.make_due(sid, TimeDelta::minutes(*minutes_late));
    }
    chats.sort_by_key(|(minutes_late, _)| std::cmp::Reverse(*minutes_late));

    let mut starts = Vec::new();
    for (_, sid) in &chats {
        let detail = desk.assert_resumes(sid, sid).await;
        starts.push(time(&detail["turns"][1]["startedAt"]));
    }
    for pair in starts.windows(2) {
        assert!(
            pair[1] - pair[0] >= TimeDelta::milliseconds(700),
            "resumed together: {starts:?}"
        );
    }
    desk.stop().await;
}

#[tokio::test]
async fn interrupting_or_archiving_cancels_the_resume_for_every_provider() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let id = provider.id();
                let desk = Desk::start(&format!("limit-stop-{id}")).await;
                desk.limit_until(Some(in_one_hour()));
                let untouched = desk.scheduled_chat(id).await;
                let interrupted = desk.scheduled_chat(id).await;
                let archived = desk.scheduled_chat(id).await;
                let restored = desk.scheduled_chat(id).await;
                for (sid, action) in [
                    (&interrupted, "interrupt"),
                    (&archived, "archive"),
                    (&restored, "archive"),
                    (&restored, "unarchive"),
                ] {
                    desk.act(sid, action, json!({})).await;
                }
                desk.lift_limit();
                desk.make_all_due();
                desk.assert_resumes(&untouched, id).await;
                desk.assert_none_resume(&[
                    (interrupted.as_str(), "stopped", id),
                    (archived.as_str(), "stopped", id),
                    (restored.as_str(), "stopped", id),
                ])
                .await;
                desk.stop().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn archiving_a_project_cancels_its_chat_resumes_across_restart() {
    let desk = Desk::start("limit-proj-archive").await;
    let project_path = desk.root.join("repo").display().to_string();
    let created = desk
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "id": "proj-limit", "name": "proj-limit", "path": project_path })),
        )
        .await;
    let project_id = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();
    let reset = in_one_hour();
    desk.limit_until(Some(reset));
    let mut chats = Vec::new();
    for provider in SupportedProvider::ALL {
        let id = provider.id();
        let created = desk
            .call(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project_id,
                    "role": "worker",
                    "provider": id,
                    "text": "long task",
                    "cwd": project_path
                })),
            )
            .await;
        let sid = created["sessionId"].as_str().expect("sid").to_string();
        let detail = desk.limited(&sid).await;
        assert_eq!(
            time(&detail["turns"][0]["error"]["resetsAt"]),
            reset,
            "{id}"
        );
        assert_eq!(
            detail["session"]["limitResume"]["state"], "scheduled",
            "{id}"
        );
        chats.push((id, sid));
    }

    desk.call(Method::DELETE, &format!("/api/projects/{project_id}"), None)
        .await;

    let desk = desk.restart(HostMode::Normal).await;
    desk.db()
        .restore_registered_project(&project_id)
        .expect("restore project");
    assert!(
        desk.db()
            .get_project(&project_id)
            .expect("project")
            .archived_at
            .is_none()
    );
    desk.install_cli();
    desk.lift_limit();
    desk.make_all_due();
    let checks: Vec<(&str, &str, &str)> = chats
        .iter()
        .map(|(id, sid)| (sid.as_str(), "stopped", *id))
        .collect();
    desk.assert_none_resume(&checks).await;
    desk.stop().await;
}

#[tokio::test]
async fn a_message_from_a_person_replaces_the_resume_for_every_provider() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let id = provider.id();
                let desk = Desk::start(&format!("limit-message-{id}")).await;
                desk.limit_until(Some(in_one_hour()));
                let sid = desk.scheduled_chat(id).await;
                desk.lift_limit();
                desk.act(&sid, "messages", json!({ "text": "do this instead" }))
                    .await;
                desk.settled(&sid, 2).await;
                desk.make_all_due();
                desk.srv.notify_limit_resume_loop();
                tokio::time::sleep(QUIET).await;
                let detail = desk.detail(&sid).await;
                assert_eq!(turn_statuses(&detail), ["failed", "completed"], "{id}");
                assert_eq!(detail["session"]["limitResume"], Value::Null, "{id}");
                desk.stop().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn the_emergency_stop_cancels_the_resume_for_every_provider() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let id = provider.id();
                let desk = Desk::start(&format!("limit-estop-{id}")).await;
                desk.limit_until(Some(in_one_hour()));
                let sid = desk.scheduled_chat(id).await;
                desk.lift_limit();
                for is_active in [true, false] {
                    desk.call(
                        Method::POST,
                        "/api/bots/estop",
                        Some(json!({ "active": is_active })),
                    )
                    .await;
                    desk.make_all_due();
                    desk.assert_never_resumes(&sid, "stopped", &format!("{id} estop {is_active}"))
                        .await;
                }
                desk.stop().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn a_resume_more_than_a_day_late_expires_for_every_provider() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let id = provider.id();
                let desk = Desk::start(&format!("limit-expired-{id}")).await;
                desk.limit_until(Some(in_one_hour()));
                let late = desk.scheduled_chat(id).await;
                let too_late = desk.scheduled_chat(id).await;
                desk.lift_limit();
                desk.make_due(&late, TimeDelta::hours(23));
                desk.assert_resumes(&late, id).await;
                desk.make_due(&too_late, TimeDelta::hours(25));
                desk.assert_never_resumes(&too_late, "expired", id).await;
                desk.stop().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn a_resume_is_only_for_the_sign_in_that_hit_the_limit() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let id = provider.id();
                let desk = Desk::start(&format!("limit-account-{id}")).await;
                desk.limit_until(Some(in_one_hour()));
                let sid = desk.scheduled_chat(id).await;
                desk.lift_limit();
                desk.edit_reservation(&sid, "auth_generation = 9999");
                desk.make_due(&sid, TimeDelta::minutes(1));
                desk.assert_never_resumes(&sid, "account_changed", id).await;
                desk.stop().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn a_provider_or_sign_in_changed_during_the_turn_is_never_used_to_resume() {
    let pairs: Vec<_> = SupportedProvider::ALL
        .into_iter()
        .zip(SupportedProvider::ALL.into_iter().cycle().skip(1))
        .collect();
    futures_util::future::join_all(pairs.into_iter().map(|(provider, other)| async move {
        let id = provider.id();
        let desk = Desk::start(&format!("limit-midturn-{id}")).await;
        desk.limit_until(Some(in_one_hour()));

        let switched = desk.held_chat(id).await;
        desk.call(
            Method::PATCH,
            &format!("/api/sessions/{switched}"),
            Some(json!({ "provider": other.id() })),
        )
        .await;
        desk.release(&switched).await;

        let added_to = desk.held_chat(id).await;
        let account = desk.register_account(id);
        desk.release(&added_to).await;

        let signed_in = desk.held_chat(id).await;
        desk.db()
            .bump_provider_account_auth_generation(&account)
            .expect("sign in again");
        desk.release(&signed_in).await;

        desk.lift_limit();
        let ran = desk.logins().len();
        desk.make_due(&switched, TimeDelta::minutes(1));
        desk.make_due(&signed_in, TimeDelta::minutes(1));
        desk.assert_none_resume(&[
            (switched.as_str(), "account_changed", id),
            (signed_in.as_str(), "account_changed", id),
        ])
        .await;
        assert_eq!(desk.logins().len(), ran, "{id}: {:?}", desk.logins());

        desk.make_due(&added_to, TimeDelta::minutes(1));
        desk.assert_resumes(&added_to, id).await;
        assert_eq!(desk.logins()[ran..], [""], "{id}");
        desk.stop().await;
    }))
    .await;
}

#[tokio::test]
async fn a_new_sign_in_is_shown_before_the_resume_is_due() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let id = provider.id();
                let desk = Desk::start(&format!("limit-new-sign-in-{id}")).await;
                desk.limit_until(Some(in_one_hour()));
                let on_default = desk.scheduled_chat(id).await;
                let account = desk.register_account(id);
                let resume = desk.limit_resume(&on_default).await;
                assert_eq!(resume["state"], "scheduled", "{id}: {resume}");

                desk.lift_limit();
                let ran = desk.logins().len();
                desk.make_due(&on_default, TimeDelta::minutes(1));
                desk.assert_resumes(&on_default, id).await;
                assert_eq!(desk.logins()[ran..], [""], "{id}");

                desk.limit_until(Some(in_one_hour()));
                let on_account = desk.scheduled_chat(id).await;
                let expected_login = match provider {
                    #[cfg(feature = "synthetic-provider")]
                    SupportedProvider::SyntheticLocal => String::new(),
                    _ => format!("profiles/{account}"),
                };
                assert_eq!(desk.logins().last(), Some(&expected_login), "{id}");
                desk.register_account_named(id, &format!("acc-{id}-other"));
                desk.db()
                    .bump_provider_account_auth_generation(&account)
                    .expect("sign in again");
                let resume = desk.limit_resume(&on_account).await;
                assert_eq!(resume["reason"], "account_changed", "{id}: {resume}");

                desk.lift_limit();
                let ran = desk.logins().len();
                desk.make_due(&on_account, TimeDelta::minutes(1));
                desk.assert_never_resumes(&on_account, "account_changed", id)
                    .await;
                assert_eq!(desk.logins().len(), ran, "{id}: {:?}", desk.logins());
                desk.stop().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn a_chat_on_the_stored_default_sign_in_resumes_under_a_default_only_allowlist() {
    let desk = Desk::start("limit-default-id").await;
    for provider in SupportedProvider::ALL {
        let id = provider.id();
        desk.call(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": {
                "autoSwitchOnLimit": false,
                "allowlist": [{ "provider": id, "model": "default", "account": "default" }]
            } })),
        )
        .await;
        desk.limit_until(Some(in_one_hour()));
        let created = desk
            .call(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "provider": id,
                    "cwd": desk.root.join("repo").display().to_string()
                })),
            )
            .await;
        let sid = created["sessionId"].as_str().expect("sid").to_string();
        desk.call(
            Method::PATCH,
            &format!("/api/sessions/{sid}"),
            Some(json!({ "accountId": format!("default:{id}") })),
        )
        .await;
        desk.act(&sid, "messages", json!({ "text": "long task" }))
            .await;
        let detail = desk.limited(&sid).await;
        assert_eq!(
            detail["session"]["limitResume"]["state"], "scheduled",
            "{id}: {detail}"
        );

        desk.lift_limit();
        desk.make_due(&sid, TimeDelta::minutes(1));
        desk.assert_resumes(&sid, id).await;
    }
    desk.stop().await;
}

#[tokio::test]
async fn a_chat_whose_sign_in_is_gone_resumes_on_no_other_sign_in() {
    let mut cases = Vec::new();
    for change in ["off", "removed"] {
        for provider in SupportedProvider::ALL {
            cases.push((change, provider));
        }
    }
    futures_util::future::join_all(cases.into_iter().map(|(change, provider)| async move {
        let id = provider.id();
        let desk = Desk::start(&format!("limit-gone-{change}-{id}")).await;
        let used = desk.register_account(id);
        desk.limit_until(Some(in_one_hour()));
        let sid = desk.scheduled_chat(id).await;
        desk.register_account_named(id, &format!("acc-{id}-other"));
        if change == "off" {
            desk.db()
                .update_provider_account(&used, &json!({ "enabled": false }))
                .expect("switch the account off");
        } else {
            desk.db()
                .delete_provider_account(&used)
                .expect("remove the account");
        }
        let label = format!("{id} {change}");
        let resume = desk.limit_resume(&sid).await;
        assert_eq!(resume["reason"], "account_changed", "{label}: {resume}");

        desk.lift_limit();
        let ran = desk.logins().len();
        desk.make_due(&sid, TimeDelta::minutes(1));
        desk.assert_never_resumes(&sid, "account_changed", &label)
            .await;
        assert_eq!(desk.logins().len(), ran, "{label}: {:?}", desk.logins());
        desk.stop().await;
    }))
    .await;
}

#[tokio::test]
async fn a_limit_reported_as_a_sign_in_error_still_resumes() {
    let desk = Desk::start("limit-reclassified").await;
    let reset = in_one_hour();
    let mut limited = Vec::new();
    for provider in SupportedProvider::ALL {
        let id = provider.id();
        desk.limit_with("Not logged in: 429 too many calls", Some(reset));
        let sid = desk.new_chat(id).await;
        let detail = desk.settled(&sid, 1).await;
        let error = &detail["turns"][0]["error"];
        let resume = &detail["session"]["limitResume"];
        if error["code"] == "usage_limit_reached" {
            assert_eq!(time(&error["resetsAt"]), reset, "{id}");
            assert_eq!(resume["state"], "scheduled", "{id}: {resume}");
            limited.push(sid);
        } else {
            assert_eq!(resume, &Value::Null, "{id}: {error}");
        }
    }
    assert!(!limited.is_empty(), "no provider reported a limit");
    desk.lift_limit();
    desk.make_all_due();
    for sid in &limited {
        desk.assert_resumes(sid, sid).await;
    }
    desk.stop().await;
}

#[tokio::test]
async fn turning_the_setting_off_cancels_a_due_resume_for_every_provider() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let id = provider.id();
                let desk = Desk::start(&format!("limit-setting-{id}")).await;
                desk.limit_until(Some(in_one_hour()));
                let back_on = desk.scheduled_chat(id).await;
                let off = desk.scheduled_chat(id).await;
                desk.lift_limit();

                desk.set_auto_retry(false).await;
                let shown = desk.limit_resume(&back_on).await;
                assert_eq!(shown["reason"], "setting_off", "{id}: {shown}");
                desk.make_due_if_pending(&off, TimeDelta::minutes(1));
                desk.assert_never_resumes(&off, "setting_off", id).await;

                desk.set_auto_retry(true).await;
                desk.assert_never_resumes(&off, "setting_off", id).await;
                desk.assert_never_resumes(&back_on, "setting_off", id).await;

                desk.set_limit_resume_mode("auto_resume").await;
                desk.assert_never_resumes(&back_on, "setting_off", id).await;
                desk.limit_until(Some(in_one_hour()));
                let fresh = desk.scheduled_chat(id).await;
                desk.lift_limit();
                desk.make_due(&fresh, TimeDelta::minutes(1));
                desk.assert_resumes(&fresh, id).await;
                desk.stop().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn a_disabled_provider_does_not_resume() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let id = provider.id();
                let desk = Desk::start(&format!("limit-policy-{id}")).await;
                desk.limit_until(Some(in_one_hour()));
                let sid = desk.scheduled_chat(id).await;
                desk.lift_limit();
                for is_enabled in [false, true] {
                    assert_toggle_ok(id, gpui_path_toggle(desk.srv.port(), id, is_enabled).await);
                    desk.make_all_due();
                    desk.assert_never_resumes(&sid, "policy_denied", id).await;
                }
                desk.stop().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn a_limit_that_cannot_resume_says_why_for_every_provider() {
    let far_reset = in_one_hour() + TimeDelta::days(9);
    let id = SupportedProvider::ALL[0].id();
    let desk = Desk::start(&format!("limit-reasons-{id}")).await;
    let mut checks: Vec<(String, &str)> = Vec::new();
    for reset in [None, Some(far_reset)] {
        desk.limit_until(reset);
        let (sid, detail) = desk.limited_chat(id).await;
        let stored = &detail["turns"][0]["error"]["resetsAt"];
        assert_eq!(stored.as_str().map(|_| time(stored)), reset, "{id}");
        checks.push((sid, "reset_unknown"));
    }

    desk.limit_until(Some(in_one_hour()));
    desk.set_auto_retry(false).await;
    let (sid, _) = desk.limited_chat(id).await;
    desk.set_auto_retry(true).await;
    checks.push((sid, "setting_off"));
    let refs: Vec<(&str, &str, &str)> = checks
        .iter()
        .map(|(sid, reason)| (sid.as_str(), *reason, id))
        .collect();
    desk.assert_none_resume(&refs).await;
    desk.stop().await;
}

#[tokio::test]
async fn a_chat_that_keeps_hitting_the_limit_stops_after_three_resumes() {
    futures_util::future::join_all(
        SupportedProvider::ALL
            .into_iter()
            .map(|provider| async move {
                let id = provider.id();
                let desk = Desk::start(&format!("limit-repeat-{id}")).await;
                desk.limit_until(Some(in_one_hour()));
                let sid = desk.scheduled_chat(id).await;
                desk.set_gap(SHORT_GAP);
                desk.make_due(&sid, TimeDelta::minutes(1));
                desk.srv.notify_limit_resume_loop();
                let detail = desk.settled(&sid, 4).await;
                let resume = &detail["session"]["limitResume"];
                assert_eq!(resume["reason"], "attempts_exhausted", "{id}: {resume}");
                assert_eq!(resume["failedTurnId"], detail["turns"][3]["id"], "{id}");
                tokio::time::sleep(QUIET).await;
                assert_eq!(turn_statuses(&desk.detail(&sid).await).len(), 4, "{id}");
                desk.stop().await;
            }),
    )
    .await;
}

#[tokio::test]
async fn settings_read_error_holds_limit_resume_and_recovers_with_rechecks() {
    let id = SupportedProvider::ALL[0].id();
    let id2 = SupportedProvider::ALL[1].id();
    let id3 = SupportedProvider::ALL[2].id();
    let desk = Desk::start("limit-settings-err").await;
    let settings_path = desk.root.join("data").join("settings.json");
    let used_account = desk.register_account(id3);

    desk.limit_until(Some(in_one_hour()));
    let sid_ok = desk.scheduled_chat(id).await;
    let sid_off = desk.scheduled_chat(id).await;
    let sid_interrupted = desk.scheduled_chat(id).await;
    let sid_expired = desk.scheduled_chat(id).await;
    let sid_policy = desk.scheduled_chat(id2).await;
    let sid_account = desk.scheduled_chat(id3).await;

    let mut recovered: Value =
        serde_json::from_str(&fs::read_to_string(&settings_path).expect("read original settings"))
            .expect("parse original settings");

    let sid_new_while_broken = desk.held_chat(id).await;
    fs::write(&settings_path, "{").expect("break settings during provider call");
    desk.release(&sid_new_while_broken).await;
    let detail = desk.detail(&sid_new_while_broken).await;
    assert_eq!(
        detail["session"]["limitResume"]["state"], "not_scheduled",
        "{detail}"
    );
    assert_eq!(
        detail["session"]["limitResume"]["reason"], "policy_denied",
        "{detail}"
    );
    assert_eq!(
        fs::read_to_string(&settings_path).expect("read broken settings"),
        "{"
    );

    desk.lift_limit();
    let ran = desk.turns_run();
    desk.make_due(&sid_ok, TimeDelta::minutes(1));
    desk.make_due(&sid_off, TimeDelta::minutes(1));
    desk.srv.notify_limit_resume_loop();
    tokio::time::sleep(QUIET).await;
    for sid in [&sid_ok, &sid_off] {
        assert_eq!(turn_statuses(&desk.detail(sid).await), ["failed"], "{sid}");
        let view = desk.limit_resume(sid).await;
        assert_eq!(view["state"], "not_scheduled", "{sid}: {view}");
        assert_eq!(view["reason"], "policy_denied", "{sid}: {view}");
    }
    assert_eq!(desk.turns_run(), ran);
    assert_eq!(
        fs::read_to_string(&settings_path).expect("still broken settings"),
        "{"
    );

    desk.act(&sid_interrupted, "interrupt", json!({})).await;
    desk.make_due(&sid_expired, TimeDelta::hours(25));
    desk.db()
        .update_provider_account(&used_account, &json!({ "enabled": false }))
        .expect("disable account while held");

    desk.edit_reservation(&sid_ok, &resume_at(TimeDelta::hours(-1)));
    let mut off_settings = recovered.clone();
    off_settings["sessions"]["limitResumeMode"] = json!("manual");
    fs::write(&settings_path, off_settings.to_string()).expect("restore off settings");
    desk.assert_never_resumes(&sid_off, "setting_off", "recover-off")
        .await;
    assert_eq!(desk.turns_run(), ran);

    recovered["sessions"] = json!({ "autoRetry": true, "limitResumeMode": "auto_resume" });
    recovered["providers"]["disabled"] = json!([id2]);
    recovered["providers"]["autoSwitchOnLimit"] = json!(false);
    fs::write(&settings_path, recovered.to_string()).expect("restore recovered settings");
    desk.make_due(&sid_ok, TimeDelta::minutes(1));
    desk.make_due(&sid_policy, TimeDelta::minutes(1));
    desk.make_due(&sid_account, TimeDelta::minutes(1));

    desk.assert_resumes(&sid_ok, "recover-on").await;
    assert_eq!(desk.turns_run(), ran + 1);
    desk.assert_none_resume(&[
        (
            sid_new_while_broken.as_str(),
            "policy_denied",
            "intake-broken",
        ),
        (sid_off.as_str(), "setting_off", "recover-off-stays-off"),
        (sid_policy.as_str(), "policy_denied", "recover-policy"),
        (sid_interrupted.as_str(), "stopped", "recover-interrupted"),
        (sid_expired.as_str(), "expired", "recover-expired"),
        (sid_account.as_str(), "account_changed", "recover-account"),
    ])
    .await;
    assert_eq!(
        turn_statuses(&desk.detail(&sid_ok).await),
        ["failed", "completed"]
    );
    assert_eq!(desk.turns_run(), ran + 1);

    if settings_path.exists() {
        fs::remove_file(&settings_path).expect("remove settings for fresh install");
    }
    desk.limit_until(Some(in_one_hour()));
    let (sid_fresh, fresh_detail) = desk.limited_chat(id).await;
    assert_eq!(
        fresh_detail["session"]["limitNotification"]["state"], "scheduled",
        "{fresh_detail}"
    );
    assert_eq!(
        fresh_detail["session"]["limitResume"]["reason"], "notify_only",
        "{fresh_detail}"
    );
    let ran_before_fresh = desk.turns_run();
    desk.lift_limit();
    desk.make_notification_due(&sid_fresh, TimeDelta::minutes(1));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let d = desk.detail(&sid_fresh).await;
        if d["session"]["limitNotification"]["state"] == "notified" {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "{d}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(desk.turns_run(), ran_before_fresh);

    desk.stop().await;
}

#[tokio::test]
async fn leaving_automatic_resume_clears_preexisting_notifications_across_reenable() {
    let desk = Desk::start_default("limit-disable-notify").await;
    desk.limit_until(Some(in_one_hour()));
    for mode in ["notify", "manual", "legacy"] {
        desk.set_limit_resume_mode("notify").await;
        let (sid, detail) = desk.limited_chat(SupportedProvider::ALL[0].id()).await;
        assert_eq!(
            detail["session"]["limitNotification"]["state"], "scheduled",
            "{mode}"
        );
        desk.set_limit_resume_mode("auto_resume").await;
        if mode == "legacy" {
            desk.set_auto_retry(false).await;
        } else {
            desk.set_limit_resume_mode(mode).await;
        }
        desk.set_limit_resume_mode("notify").await;
        assert_eq!(
            desk.detail(&sid).await["session"]["limitNotification"]["reason"],
            "setting_off",
            "{mode}"
        );
    }
    desk.stop().await;
}

#[tokio::test]
async fn new_install_notify_mode_cancel_change_and_late_conflicts_work_end_to_end() {
    let id = SupportedProvider::ALL[0].id();
    let desk = Desk::start_default("limit-notify-e2e").await;

    let settings = desk.call(Method::GET, "/api/settings", None).await;
    assert_eq!(settings["sessions"]["autoRetry"], true);
    assert_eq!(settings["sessions"]["limitResumeMode"], "notify");

    desk.set_auto_retry(true).await;
    let after_legacy = desk.call(Method::GET, "/api/settings", None).await;
    assert_eq!(after_legacy["sessions"]["limitResumeMode"], "notify");

    desk.limit_until(Some(in_one_hour()));
    let (sid_notify, detail_notify) = desk.limited_chat(id).await;
    let notify_turn = detail_notify["turns"][0]["id"]
        .as_str()
        .expect("notify turn")
        .to_string();
    assert_eq!(
        detail_notify["session"]["limitNotification"]["state"],
        "scheduled"
    );
    assert_eq!(
        detail_notify["session"]["limitResume"]["reason"],
        "notify_only"
    );

    let (sid_upgrade, detail_upgrade) = desk.limited_chat(id).await;
    let upgrade_turn = detail_upgrade["turns"][0]["id"]
        .as_str()
        .expect("upgrade turn")
        .to_string();
    let upgrade_rev = detail_upgrade["session"]["limitNotification"]["revision"]
        .as_str()
        .expect("upgrade rev")
        .to_string();

    let (sid_cancel, detail_cancel) = desk.limited_chat(id).await;
    let cancel_turn = detail_cancel["turns"][0]["id"]
        .as_str()
        .expect("cancel turn")
        .to_string();

    let (st_stale, body_stale) = http_req(
        desk.srv.port(),
        Method::POST,
        &format!("/api/sessions/{sid_upgrade}/limit-resume/change"),
        Some(json!({
            "failedTurnId": upgrade_turn,
            "mode": "auto_resume",
            "expectedRevision": "wrong-revision"
        })),
    )
    .await;
    assert_eq!(st_stale, StatusCode::CONFLICT, "{body_stale}");
    assert_eq!(body_stale["error"]["code"], "limit_resume_not_pending");

    let upgraded = desk
        .call(
            Method::POST,
            &format!("/api/sessions/{sid_upgrade}/limit-resume/change"),
            Some(json!({
                "failedTurnId": upgrade_turn,
                "mode": "auto_resume",
                "expectedRevision": upgrade_rev
            })),
        )
        .await;
    assert_eq!(upgraded["limitResume"]["state"], "scheduled", "{upgraded}");

    let cancelled1 = desk
        .call(
            Method::POST,
            &format!("/api/sessions/{sid_cancel}/limit-resume/cancel"),
            Some(json!({ "failedTurnId": cancel_turn })),
        )
        .await;
    assert_eq!(cancelled1["limitNotification"]["reason"], "cancelled");
    let cancelled2 = desk
        .call(
            Method::POST,
            &format!("/api/sessions/{sid_cancel}/limit-resume/cancel"),
            Some(json!({ "failedTurnId": cancel_turn })),
        )
        .await;
    assert_eq!(cancelled2["limitNotification"]["reason"], "cancelled");

    let desk = desk.restart(HostMode::Normal).await;
    desk.install_cli();
    desk.lift_limit();

    let ran_before = desk.turns_run();
    desk.make_notification_due(&sid_notify, TimeDelta::minutes(1));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let d = desk.detail(&sid_notify).await;
        if d["session"]["limitNotification"]["state"] == "notified" {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "{d}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(desk.turns_run(), ran_before);
    let inbox = desk.call(Method::GET, "/api/inbox", None).await;
    let expected_inbox_id = format!("limit-reset:{sid_notify}:{notify_turn}");
    let matched: Vec<&Value> = inbox
        .as_array()
        .expect("inbox items")
        .iter()
        .filter(|it| it["id"] == expected_inbox_id)
        .collect();
    assert_eq!(matched.len(), 1, "{inbox}");
    assert!(matched[0]["body"].is_null());

    let (st_late_notif, body_late_notif) = http_req(
        desk.srv.port(),
        Method::POST,
        &format!("/api/sessions/{sid_notify}/limit-resume/cancel"),
        Some(json!({ "failedTurnId": notify_turn })),
    )
    .await;
    assert_eq!(st_late_notif, StatusCode::CONFLICT, "{body_late_notif}");
    assert_eq!(
        body_late_notif["error"]["code"],
        "limit_resume_already_notified"
    );

    desk.make_due(&sid_upgrade, TimeDelta::minutes(1));
    desk.assert_resumes(&sid_upgrade, "single-exec-grant-under-notify")
        .await;
    assert_eq!(desk.turns_run(), ran_before + 1);

    let (st_late_started, body_late_started) = http_req(
        desk.srv.port(),
        Method::POST,
        &format!("/api/sessions/{sid_upgrade}/limit-resume/cancel"),
        Some(json!({ "failedTurnId": upgrade_turn })),
    )
    .await;
    assert_eq!(st_late_started, StatusCode::CONFLICT, "{body_late_started}");
    assert_eq!(
        body_late_started["error"]["code"],
        "limit_resume_already_started"
    );

    let cancel_after_restart = desk.detail(&sid_cancel).await;
    assert_eq!(
        cancel_after_restart["session"]["limitNotification"]["reason"],
        "cancelled"
    );
    assert_eq!(turn_statuses(&cancel_after_restart), ["failed"]);

    desk.stop().await;
}

#[tokio::test]
async fn legacy_rollback_and_reupgrade_preserve_consent_without_expanding_auto_resume() {
    let desk = Desk::start_default("limit-rollback-e2e").await;
    let data_dir = desk.root.join("data");
    let report = desk
        .db()
        .execute_legacy_server_rollback(&data_dir)
        .expect("rollback");
    assert!(!report.record.combined_legacy_auto_retry);
    let legacy_disk: Value =
        serde_json::from_str(&fs::read_to_string(data_dir.join("settings.json")).expect("disk"))
            .expect("json");
    assert_eq!(legacy_disk["sessions"]["autoRetry"], false);
    assert!(legacy_disk["sessions"].get("limitResumeMode").is_none());

    let desk = desk.restart(HostMode::Normal).await;
    let settings = desk.call(Method::GET, "/api/settings", None).await;
    assert_eq!(settings["sessions"]["autoRetry"], true);
    assert_eq!(settings["sessions"]["limitResumeMode"], "notify");
    desk.stop().await;
}
