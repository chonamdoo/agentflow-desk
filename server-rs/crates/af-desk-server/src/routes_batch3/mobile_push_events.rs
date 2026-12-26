use std::collections::HashMap;
use std::sync::Arc;

use af_desk_db::mobile_push::MobilePushTokenRecord;
use af_desk_db::{DbError, DeskDb, SessionRecord, read_settings_json};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{Semaphore, watch};

use super::mobile_parity::{MobileParityState, PushMessage, clean_push_name};
use crate::approved_recall::RecallProjectScope;
use crate::batch2_state::Batch2State;
use crate::event_hub::{Batch4State, RealtimeEvent};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{is_valid_mobile_scope, run_db};

const MAX_PARALLEL_NOTICES: usize = 4;
const DELIVERY_ID_MAX_CHARS: usize = 200;

struct Notice {
    category: Option<String>,
    text: &'static str,
    project_id: Option<String>,
    session_id: Option<String>,
    subject_id: String,
}

pub(super) fn spawn(
    db: Arc<DeskDb>,
    b2: Arc<Batch2State>,
    realtime: &Batch4State,
    parity: Arc<MobileParityState>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut events = realtime.subscribe();
    let seen_before_start = db.head_seq().unwrap_or_default();
    let slots = Arc::new(Semaphore::new(MAX_PARALLEL_NOTICES));
    tokio::spawn(async move {
        loop {
            let received = tokio::select! {
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                    continue;
                }
                received = events.recv() => received,
            };
            let event = match received {
                Ok(event) => event,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            if event.seq <= seen_before_start
                || !may_notify(&event.event_type)
                || !parity.push_config().is_any_configured()
            {
                continue;
            }
            let (db, b2, parity, slots) = (
                Arc::clone(&db),
                Arc::clone(&b2),
                Arc::clone(&parity),
                Arc::clone(&slots),
            );
            tokio::spawn(async move {
                if let Ok(_slot) = slots.acquire_owned().await {
                    notify(&db, &b2, &parity, event).await;
                }
            });
        }
    });
}

fn may_notify(event_type: &str) -> bool {
    matches!(
        event_type,
        "agent.turn.completed"
            | "agent.turn.failed"
            | "session.tool_approval.requested"
            | "inbox.created"
    )
}

async fn notify(
    db: &Arc<DeskDb>,
    b2: &Batch2State,
    parity: &MobileParityState,
    event: RealtimeEvent,
) {
    let phones: HashMap<String, RecallProjectScope> = b2
        .live_mobile_device_ids()
        .into_iter()
        .filter_map(|id| b2.verified_mobile_session_by_id(&id))
        .filter(|phone| is_valid_mobile_scope(&phone.scope))
        .map(|phone| {
            let scope = RecallProjectScope::from_allowed(Some(phone.allowed_project_ids));
            (phone.session_id, scope)
        })
        .collect();
    if phones.is_empty() {
        return;
    }
    match run_db(db, move |conn_db| plan(conn_db, &event, &phones)).await {
        Ok(Some((targets, message))) => {
            parity
                .dispatcher
                .deliver(db, &parity.push_config(), targets, &message)
                .await;
        }
        Ok(None) => {}
        Err(err) => eprintln!("Phone notice skipped: {err}"),
    }
}

fn plan(
    db: &DeskDb,
    event: &RealtimeEvent,
    phones: &HashMap<String, RecallProjectScope>,
) -> Result<Option<(Vec<MobilePushTokenRecord>, PushMessage)>, DbError> {
    let Some(notice) = notice_for(db, event)? else {
        return Ok(None);
    };
    if let Some(category) = notice.category.as_deref()
        && !category_is_on(db, category)
    {
        return Ok(None);
    }
    let aliases = Registry::aliases(db).unwrap_or_default();
    let mut newest_allowed = HashMap::new();
    let targets: Vec<_> = db
        .list_mobile_push_tokens()?
        .into_iter()
        .filter_map(|entry| {
            let scope = phones.get(&entry.device_id)?;
            let allowed = scope.allows(notice.project_id.as_deref(), &aliases);
            let token_allowed = *newest_allowed
                .entry((entry.platform.clone(), entry.token.clone()))
                .or_insert(allowed);
            (token_allowed && allowed).then_some(entry)
        })
        .collect();
    if targets.is_empty() {
        return Ok(None);
    }
    Ok(Some((targets, message(db, event.seq, notice))))
}

fn notice_for(db: &DeskDb, event: &RealtimeEvent) -> Result<Option<Notice>, DbError> {
    if event.event_type == "inbox.created" {
        let Some(notice) = inbox_notice(&event.payload["item"]) else {
            return Ok(None);
        };
        if let Some(session_id) = notice.session_id.as_deref() {
            match db.get_session(session_id) {
                Ok(session) if session.archived_at.is_some() || session.status == "archived" => {
                    return Ok(None);
                }
                Ok(_) => {}
                Err(DbError::NotFound { .. }) => return Ok(None),
                Err(err) => return Err(err),
            }
        }
        return Ok(Some(notice));
    }
    let Some(session_id) = event.session_id.as_deref() else {
        return Ok(None);
    };
    let session = db.get_session(session_id)?;
    if session.archived_at.is_some() || session.status == "archived" {
        return Ok(None);
    }
    if event.event_type == "session.tool_approval.requested" {
        return Ok(
            text_field(&event.payload, "approvalId").map(|approval_id| Notice {
                category: None,
                text: "승인을 기다려요",
                project_id: session.project_id,
                session_id: Some(session.id),
                subject_id: approval_id,
            }),
        );
    }
    turn_notice(db, event, session)
}

fn turn_notice(
    db: &DeskDb,
    event: &RealtimeEvent,
    session: SessionRecord,
) -> Result<Option<Notice>, DbError> {
    let server_error = event.payload["reason"] == "internal_error";
    let failed = server_error || event.event_type == "agent.turn.failed";
    let stopped = !server_error && event.payload["interrupted"] == true;
    let started_by = session.started_by["kind"].as_str().unwrap_or_default();
    let has_more_work = matches!(session.status.as_str(), "running" | "starting" | "queued");
    if stopped
        || session.archived_at.is_some()
        || session.is_af_bound()
        || matches!(started_by, "pm" | "orchestrator")
        || (!failed && has_more_work)
    {
        return Ok(None);
    }
    let (category, text) = if failed {
        ("failure", "대화가 실패했어요")
    } else if started_by == "automation" || db.is_automation_run_session(&session.id)? {
        ("automation", "대화가 끝났어요")
    } else {
        ("needs_you", "대화가 끝났어요")
    };
    Ok(text_field(&event.payload, "turnId").map(|turn_id| Notice {
        category: Some(category.to_string()),
        text,
        project_id: session.project_id,
        session_id: Some(session.id),
        subject_id: turn_id,
    }))
}

fn inbox_notice(item: &Value) -> Option<Notice> {
    let category = text_field(item, "notify")?;
    let over_budget = item["resolution"]["factoryInboxKind"]["reason"] == "item_budget";
    let (always, text) = match item["kind"].as_str()? {
        "question" => (true, "답을 기다리는 질문이 있어요"),
        "approval" => (true, "승인을 기다려요"),
        _ if over_budget => (false, "예산을 넘어 멈춘 일이 있어요"),
        _ => (
            false,
            match category.as_str() {
                "failure" => "실패한 일이 있어요",
                "factory" => "공장 소식이 있어요",
                "automation" => "자동화 소식이 있어요",
                _ => "확인할 일이 있어요",
            },
        ),
    };
    Some(Notice {
        category: (!always).then_some(category),
        text,
        project_id: text_field(item, "projectId"),
        session_id: text_field(item, "sessionId"),
        subject_id: text_field(item, "id")?,
    })
}

fn text_field(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .filter(|text| !text.is_empty())
        .map(ToString::to_string)
}

fn category_is_on(db: &DeskDb, category: &str) -> bool {
    db.data_dir()
        .map(read_settings_json)
        .and_then(|settings| settings["notifications"]["categories"][category].as_bool())
        .unwrap_or(category != "factory")
}

fn message(db: &DeskDb, seq: i64, notice: Notice) -> PushMessage {
    let project_name = notice
        .project_id
        .and_then(|id| db.get_project(&id).ok())
        .map(|project| clean_push_name(&project.name))
        .filter(|name| !name.is_empty());
    let delivery_id: String = format!("{seq}:{}", notice.subject_id)
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, ':' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .take(DELIVERY_ID_MAX_CHARS)
        .collect();
    let target = match notice.session_id {
        Some(session_id) => ("sessionId", session_id),
        None => ("targetKind", "notifications".to_string()),
    };
    PushMessage {
        body: match project_name {
            Some(name) => format!("{name}: {}", notice.text),
            None => notice.text.to_string(),
        },
        data: vec![("deliveryId", delivery_id), target],
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use af_desk_db::write::new_uuid;
    use serde_json::json;
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

    use super::*;
    use crate::batch2_state::PairExchangeInput;
    use crate::event_hub::sync_db_events_and_notify;
    use crate::routes_batch3::mobile_parity::{
        ApnsConfig, PushConfig, PushDispatcher, PushHttpClient, PushHttpFuture,
    };

    struct NeverAnswers(UnboundedSender<Value>);

    impl PushHttpClient for NeverAnswers {
        fn post<'a>(
            &'a self,
            _url: &'a str,
            _headers: &'a [(&'a str, String)],
            body: &'a [u8],
            _use_http2: bool,
        ) -> PushHttpFuture<'a> {
            let _ = self
                .0
                .send(serde_json::from_slice(body).unwrap_or_default());
            Box::pin(std::future::pending())
        }
    }

    struct Rig {
        db: Arc<DeskDb>,
        b2: Arc<Batch2State>,
        realtime: Arc<Batch4State>,
        parity: Arc<MobileParityState>,
        pushes: UnboundedReceiver<Value>,
        key: PathBuf,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.key);
        }
    }

    impl Rig {
        fn new() -> Self {
            let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db");
            let b2 = Batch2State::default();
            let pair = b2.issue_pair_code(
                "127.0.0.1".to_string(),
                "env-push".to_string(),
                "mobile:standard".to_string(),
            );
            let phone = b2
                .exchange_pair_code(PairExchangeInput {
                    code: pair.code,
                    device_name: "phone".to_string(),
                    platform: Some("ios".to_string()),
                    requested_scope: None,
                    env: Some(pair.environment_id),
                    host: Some(pair.bound_host),
                    biometric_public_key: None,
                    node_id: None,
                    requested_project_ids: None,
                    requested_platforms: None,
                })
                .expect("pair")
                .session_id;
            db.upsert_mobile_push_token(&phone, "apns", "phone-token")
                .expect("push token");
            let key = std::env::temp_dir().join(format!("af-push-events-{}.pem", new_uuid()));
            let made = std::process::Command::new("openssl")
                .args([
                    "ecparam",
                    "-name",
                    "prime256v1",
                    "-genkey",
                    "-noout",
                    "-out",
                ])
                .arg(&key)
                .output()
                .expect("openssl");
            assert!(made.status.success());
            let (sender, pushes) = unbounded_channel();
            let mut parity = MobileParityState::default();
            parity.dispatcher = Arc::new(PushDispatcher::new(Arc::new(NeverAnswers(sender))));
            parity.set_push_config_override(Some(PushConfig {
                apns: Some(ApnsConfig {
                    key_path: key.display().to_string(),
                    key_id: "KEY".to_string(),
                    team_id: "TEAM".to_string(),
                    topic: "ai.agentflow.ios".to_string(),
                    sandbox: false,
                    base_url_override: None,
                }),
                fcm: None,
            }));
            Self {
                db: Arc::new(db),
                b2: Arc::new(b2),
                realtime: Arc::default(),
                parity: Arc::new(parity),
                pushes,
                key,
            }
        }

        fn start(&self) -> watch::Sender<bool> {
            let (stop, stopped) = watch::channel(false);
            spawn(
                Arc::clone(&self.db),
                Arc::clone(&self.b2),
                &self.realtime,
                Arc::clone(&self.parity),
                stopped,
            );
            stop
        }

        fn add_inbox_item(&self, id: &str) {
            let payload = json!({ "item": { "id": id, "kind": "message", "notify": "needs_you" } });
            self.db
                .append_event(None, "inbox.created", &payload)
                .expect("append event");
        }

        async fn next_push(&mut self) -> String {
            sync_db_events_and_notify(&self.db, &self.realtime).await;
            let push = tokio::time::timeout(Duration::from_secs(30), self.pushes.recv())
                .await
                .expect("a push goes out")
                .expect("push");
            let delivery = push["deliveryId"].as_str().expect("deliveryId");
            delivery.split_once(':').expect("seq:id").1.to_string()
        }
    }

    #[tokio::test]
    async fn things_from_before_the_start_are_not_sent_again() {
        let mut rig = Rig::new();
        for n in 0..MAX_PARALLEL_NOTICES {
            rig.add_inbox_item(&format!("old-{n}"));
        }
        let _running = rig.start();
        rig.add_inbox_item("new");
        assert_eq!(rig.next_push().await, "new");
    }

    #[tokio::test]
    async fn a_push_that_is_never_answered_does_not_hold_the_next_one() {
        let mut rig = Rig::new();
        let _running = rig.start();
        for id in ["first", "second"] {
            rig.add_inbox_item(id);
            assert_eq!(rig.next_push().await, id);
        }
    }

    #[test]
    fn shared_token_uses_newest_link_for_project_scope() {
        let event = RealtimeEvent {
            seq: 1,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "apr-1",
                    "kind": "approval",
                    "notify": "needs_you",
                    "projectId": "proj-allowed",
                }
            }),
        };
        let phones = HashMap::from([
            (
                "conn-allowed".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-allowed".to_string()])),
            ),
            (
                "conn-restricted".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-other".to_string()])),
            ),
        ]);

        let blocked_db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        for (device_id, updated_at) in [("conn-allowed", 1_i64), ("conn-restricted", 2_i64)] {
            blocked_db
                .upsert_mobile_push_token(device_id, "apns", "shared-token")
                .expect("push token");
            blocked_db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE mobile_push_tokens SET updated_at = ?1 WHERE device_id = ?2",
                        af_desk_db::rusqlite::params![updated_at, device_id],
                    )?;
                    Ok(())
                })
                .expect("set updated_at");
        }
        assert!(plan(&blocked_db, &event, &phones).expect("plan").is_none());

        let allowed_db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        for (device_id, updated_at) in [("conn-restricted", 1_i64), ("conn-allowed", 2_i64)] {
            allowed_db
                .upsert_mobile_push_token(device_id, "apns", "shared-token")
                .expect("push token");
            allowed_db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE mobile_push_tokens SET updated_at = ?1 WHERE device_id = ?2",
                        af_desk_db::rusqlite::params![updated_at, device_id],
                    )?;
                    Ok(())
                })
                .expect("set updated_at");
        }
        let (targets, _) = plan(&allowed_db, &event, &phones)
            .expect("plan")
            .expect("visible target");
        let device_ids: Vec<&str> = targets
            .iter()
            .map(|entry| entry.device_id.as_str())
            .collect();
        assert_eq!(device_ids, ["conn-allowed"]);

        let both_allowed = HashMap::from([
            (
                "conn-allowed".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-allowed".to_string()])),
            ),
            (
                "conn-allowed-2".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-allowed".to_string()])),
            ),
        ]);
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        for (device_id, updated_at) in [("conn-allowed", 1_i64), ("conn-allowed-2", 2_i64)] {
            db.upsert_mobile_push_token(device_id, "apns", "shared-token")
                .expect("push token");
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE mobile_push_tokens SET updated_at = ?1 WHERE device_id = ?2",
                    af_desk_db::rusqlite::params![updated_at, device_id],
                )?;
                Ok(())
            })
            .expect("set updated_at");
        }
        let (targets, _) = plan(&db, &event, &both_allowed)
            .expect("plan")
            .expect("visible target");
        let allowed_ids: Vec<&str> = targets
            .iter()
            .map(|entry| entry.device_id.as_str())
            .collect();
        assert_eq!(allowed_ids.len(), 2);
        assert!(allowed_ids.contains(&"conn-allowed"));
        assert!(allowed_ids.contains(&"conn-allowed-2"));
        assert!(
            targets
                .iter()
                .all(|entry| entry.platform == "apns" && entry.token == "shared-token")
        );
    }

    #[tokio::test]
    async fn shared_token_newest_link_scope_and_quiet_hours_silent_wins() {
        let quiet = af_desk_db::mobile_push::MobilePushQuietHours {
            enabled: true,
            start: "22:00".to_string(),
            end: "07:00".to_string(),
            timezone: "Asia/Seoul".to_string(),
        };
        let now_ms = chrono::DateTime::parse_from_rfc3339("2026-01-15T23:00:00+09:00")
            .expect("rfc3339")
            .timestamp_millis();
        let make_event = |db: &DeskDb, id: &str| {
            let payload = json!({
                "item": {
                    "id": id,
                    "kind": "message",
                    "notify": "needs_you",
                    "projectId": "proj-allowed",
                }
            });
            let seq = db
                .append_event(None, "inbox.created", &payload)
                .expect("append event");
            RealtimeEvent {
                seq,
                event_type: "inbox.created".to_string(),
                bot_id: None,
                session_id: None,
                payload,
            }
        };
        let set_updated_at = |db: &DeskDb, device_id: &str, updated_at: i64| {
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE mobile_push_tokens SET updated_at = ?1 WHERE device_id = ?2",
                    af_desk_db::rusqlite::params![updated_at, device_id],
                )?;
                Ok(())
            })
            .expect("set updated_at");
        };

        let blocked_rig = Rig::new();
        blocked_rig
            .db
            .upsert_mobile_push_token_with_quiet_hours(
                "dev-allowed-old",
                "apns",
                "shared-scoped-tok",
                Some(quiet.clone()),
            )
            .expect("register old allowed");
        blocked_rig
            .db
            .upsert_mobile_push_token("dev-restricted-new", "apns", "shared-scoped-tok")
            .expect("register new restricted");
        set_updated_at(&blocked_rig.db, "dev-allowed-old", 1000);
        set_updated_at(&blocked_rig.db, "dev-restricted-new", 2000);
        let blocked_phones = HashMap::from([
            (
                "dev-allowed-old".to_string(),
                RecallProjectScope::from_allowed(None),
            ),
            (
                "dev-restricted-new".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-other".to_string()])),
            ),
        ]);
        let blocked_event = make_event(&blocked_rig.db, "scoped-blocked");
        assert!(
            plan(&blocked_rig.db, &blocked_event, &blocked_phones)
                .expect("plan")
                .is_none()
        );

        for (label, rows) in [
            (
                "quiet_oldest_loud_newest_with_middle_denied",
                [
                    ("dev-quiet", Some(quiet.clone()), 1000_i64),
                    ("dev-denied", None, 2000_i64),
                    ("dev-loud", None, 3000_i64),
                ],
            ),
            (
                "denied_oldest_loud_middle_quiet_newest",
                [
                    ("dev-denied", None, 1000_i64),
                    ("dev-loud", None, 2000_i64),
                    ("dev-quiet", Some(quiet.clone()), 3000_i64),
                ],
            ),
        ] {
            let rig = Rig::new();
            let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
            let dispatcher = PushDispatcher::new(Arc::new(CapturePush(Arc::clone(&captured))));
            let cfg = rig.parity.push_config();
            for (device_id, qh, updated_at) in rows {
                rig.db
                    .upsert_mobile_push_token_with_quiet_hours(
                        device_id,
                        "apns",
                        "shared-scoped-tok",
                        qh,
                    )
                    .expect("register token");
                set_updated_at(&rig.db, device_id, updated_at);
            }
            let phones = HashMap::from([
                (
                    "dev-quiet".to_string(),
                    RecallProjectScope::from_allowed(None),
                ),
                (
                    "dev-loud".to_string(),
                    RecallProjectScope::from_allowed(None),
                ),
                (
                    "dev-denied".to_string(),
                    RecallProjectScope::from_allowed(Some(vec!["proj-other".to_string()])),
                ),
            ]);
            let event = make_event(&rig.db, label);
            let (targets, message) = plan(&rig.db, &event, &phones)
                .expect("plan")
                .expect("planned notice");
            let ids: Vec<&str> = targets
                .iter()
                .map(|entry| entry.device_id.as_str())
                .collect();
            assert_eq!(ids.len(), 2, "{label}: {ids:?}");
            assert!(ids.contains(&"dev-quiet"), "{label}: {ids:?}");
            assert!(ids.contains(&"dev-loud"), "{label}: {ids:?}");
            assert!(!ids.contains(&"dev-denied"), "{label}: {ids:?}");
            assert_eq!(
                dispatcher
                    .deliver_with_clock(&rig.db, &cfg, targets, &message, || now_ms)
                    .await,
                1,
                "{label}"
            );
            let sent = captured
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            assert_eq!(sent.len(), 1, "{label}: {sent:?}");
            assert!(
                sent[0].0.ends_with("/3/device/shared-scoped-tok"),
                "{label}: {sent:?}"
            );
            assert!(sent[0].1["aps"].get("sound").is_none(), "{label}: {sent:?}");
        }
    }

    struct CapturePush(Arc<std::sync::Mutex<Vec<(String, Value)>>>);

    impl PushHttpClient for CapturePush {
        fn post<'a>(
            &'a self,
            url: &'a str,
            _headers: &'a [(&'a str, String)],
            body: &'a [u8],
            _use_http2: bool,
        ) -> PushHttpFuture<'a> {
            let url = url.to_string();
            let parsed = serde_json::from_slice(body).unwrap_or_default();
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((url, parsed));
            Box::pin(async { Ok((200, "{}".to_string())) })
        }
    }

    #[tokio::test]
    async fn shared_token_general_notice_is_silent_wins_in_both_registration_orders() {
        let quiet = af_desk_db::mobile_push::MobilePushQuietHours {
            enabled: true,
            start: "22:00".to_string(),
            end: "07:00".to_string(),
            timezone: "Asia/Seoul".to_string(),
        };
        let now_ms = chrono::DateTime::parse_from_rfc3339("2026-01-15T23:00:00+09:00")
            .expect("rfc3339")
            .timestamp_millis();
        for (label, first_is_quiet) in [("quiet_first", true), ("loud_first", false)] {
            let rig = Rig::new();
            let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
            let dispatcher = PushDispatcher::new(Arc::new(CapturePush(Arc::clone(&captured))));
            let cfg = rig.parity.push_config();
            let (first_qh, second_qh) = if first_is_quiet {
                (Some(quiet.clone()), None)
            } else {
                (None, Some(quiet.clone()))
            };
            rig.db
                .upsert_mobile_push_token_with_quiet_hours(
                    "dev-first",
                    "apns",
                    "shared-general-tok",
                    first_qh,
                )
                .expect("register first");
            rig.db
                .upsert_mobile_push_token_with_quiet_hours(
                    "dev-second",
                    "apns",
                    "shared-general-tok",
                    second_qh,
                )
                .expect("register second");
            rig.db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE mobile_push_tokens SET updated_at = 1000 WHERE device_id = 'dev-first'",
                        [],
                    )?;
                    conn.execute(
                        "UPDATE mobile_push_tokens SET updated_at = 2000 WHERE device_id = 'dev-second'",
                        [],
                    )?;
                    Ok(())
                })
                .expect("order updated_at");
            let payload = json!({
                "item": {
                    "id": format!("shared-{label}"),
                    "kind": "message",
                    "notify": "needs_you",
                }
            });
            let seq = rig
                .db
                .append_event(None, "inbox.created", &payload)
                .expect("append event");
            let event = RealtimeEvent {
                seq,
                event_type: "inbox.created".to_string(),
                bot_id: None,
                session_id: None,
                payload,
            };
            let mut phones = HashMap::new();
            phones.insert(
                "dev-first".to_string(),
                RecallProjectScope::from_allowed(None),
            );
            phones.insert(
                "dev-second".to_string(),
                RecallProjectScope::from_allowed(None),
            );
            let (targets, message) = plan(&rig.db, &event, &phones)
                .expect("plan")
                .expect("planned notice");
            assert_eq!(targets.len(), 2, "{label}");
            assert_eq!(
                dispatcher
                    .deliver_with_clock(&rig.db, &cfg, targets, &message, || now_ms)
                    .await,
                1,
                "{label}"
            );
            let sent = captured
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            assert_eq!(sent.len(), 1, "{label}: {sent:?}");
            assert!(
                sent[0].0.ends_with("/3/device/shared-general-tok"),
                "{label}: {sent:?}"
            );
            assert!(sent[0].1["aps"].get("sound").is_none(), "{label}: {sent:?}");
        }
    }

    #[test]
    fn archived_session_blocks_tool_approval_creation_and_suppresses_push_notices() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let provider_id = crate::providers::SupportedProvider::ALL[0].id();
        let (active, _) = db
            .create_session(
                &json!({ "provider": provider_id, "cwd": "/tmp" }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create active session");
        let (archived, _) = db
            .create_session(
                &json!({ "provider": provider_id, "cwd": "/tmp" }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create archived session");
        db.set_session_archived(&archived.id, true)
            .expect("archive session");

        let input = json!({ "command": "echo test" });
        let hash = af_desk_db::session_tool_approvals::compute_tool_action_hash(
            &archived.id,
            "turn-1",
            provider_id,
            "req-archived-1",
            "Bash",
            &input,
        );
        let blocked = db.create_session_tool_approval_unless_estopped(
            &af_desk_db::session_tool_approvals::CreateSessionToolApprovalInput {
                approval_id: "appr-archived-1",
                session_id: &archived.id,
                turn_id: "turn-1",
                provider: provider_id,
                request_id: "req-archived-1",
                tool_name: "Bash",
                tool_input: &input,
                risk_level: af_desk_db::session_tool_approvals::ToolApprovalRiskLevel::Medium,
                action_hash: &hash,
                created_at: "2026-12-25T00:00:00Z",
                expires_at: "2026-12-25T01:00:00Z",
            },
        );
        assert!(matches!(
            blocked,
            Err(DbError::Conflict {
                code: "session_archived",
                ..
            })
        ));
        assert!(
            db.list_session_tool_approvals(
                Some(&archived.id),
                Some("pending"),
                "2026-12-25T00:00:01Z",
            )
            .expect("list archived approvals")
            .is_empty()
        );

        let archived_approval_event = RealtimeEvent {
            seq: 1,
            event_type: "session.tool_approval.requested".to_string(),
            bot_id: None,
            session_id: Some(archived.id.clone()),
            payload: json!({ "approvalId": "appr-race-1" }),
        };
        assert!(
            notice_for(&db, &archived_approval_event)
                .expect("notice_for archived approval")
                .is_none()
        );

        let archived_inbox_event = RealtimeEvent {
            seq: 2,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "inbox-archived-1",
                    "kind": "question",
                    "notify": "needs_you",
                    "sessionId": archived.id
                }
            }),
        };
        assert!(
            notice_for(&db, &archived_inbox_event)
                .expect("notice_for archived inbox")
                .is_none()
        );

        let active_approval_event = RealtimeEvent {
            seq: 3,
            event_type: "session.tool_approval.requested".to_string(),
            bot_id: None,
            session_id: Some(active.id.clone()),
            payload: json!({ "approvalId": "appr-active-1" }),
        };
        assert!(
            notice_for(&db, &active_approval_event)
                .expect("notice_for active approval")
                .is_some()
        );

        let active_inbox_event = RealtimeEvent {
            seq: 4,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "inbox-active-1",
                    "kind": "question",
                    "notify": "needs_you",
                    "sessionId": active.id
                }
            }),
        };
        assert!(
            notice_for(&db, &active_inbox_event)
                .expect("notice_for active inbox")
                .is_some()
        );

        let missing_session_approval = db.create_session_tool_approval_unless_estopped(
            &af_desk_db::session_tool_approvals::CreateSessionToolApprovalInput {
                approval_id: "appr-missing-1",
                session_id: "no-such-session",
                turn_id: "turn-1",
                provider: provider_id,
                request_id: "req-missing-1",
                tool_name: "Bash",
                tool_input: &input,
                risk_level: af_desk_db::session_tool_approvals::ToolApprovalRiskLevel::Medium,
                action_hash: &hash,
                created_at: "2026-12-25T00:00:00Z",
                expires_at: "2026-12-25T01:00:00Z",
            },
        );
        assert!(matches!(
            missing_session_approval,
            Err(DbError::NotFound {
                code: "session_not_found",
                ..
            })
        ));
        assert!(
            db.list_session_tool_approvals(
                Some("no-such-session"),
                Some("pending"),
                "2026-12-25T00:00:01Z",
            )
            .expect("list missing session approvals")
            .is_empty()
        );

        let missing_inbox_event = RealtimeEvent {
            seq: 5,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "inbox-missing-1",
                    "kind": "question",
                    "notify": "needs_you",
                    "sessionId": "no-such-session"
                }
            }),
        };
        assert!(
            notice_for(&db, &missing_inbox_event)
                .expect("notice_for missing session inbox")
                .is_none()
        );

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET deleted_at = '2026-12-25T00:00:00Z' WHERE id = ?1",
                [active.id.as_str()],
            )?;
            Ok(())
        })
        .expect("soft delete session");

        let deleted_session_approval = db.create_session_tool_approval_unless_estopped(
            &af_desk_db::session_tool_approvals::CreateSessionToolApprovalInput {
                approval_id: "appr-deleted-1",
                session_id: &active.id,
                turn_id: "turn-1",
                provider: provider_id,
                request_id: "req-deleted-1",
                tool_name: "Bash",
                tool_input: &input,
                risk_level: af_desk_db::session_tool_approvals::ToolApprovalRiskLevel::Medium,
                action_hash: &hash,
                created_at: "2026-12-25T00:00:00Z",
                expires_at: "2026-12-25T01:00:00Z",
            },
        );
        assert!(matches!(
            deleted_session_approval,
            Err(DbError::NotFound {
                code: "session_not_found",
                ..
            })
        ));

        let deleted_inbox_event = RealtimeEvent {
            seq: 6,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "inbox-deleted-1",
                    "kind": "question",
                    "notify": "needs_you",
                    "sessionId": active.id
                }
            }),
        };
        assert!(
            notice_for(&db, &deleted_inbox_event)
                .expect("notice_for soft-deleted session inbox")
                .is_none()
        );

        let broken_db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open broken db");
        broken_db
            .with_conn(|conn| {
                conn.execute_batch("DROP TABLE sessions;")?;
                Ok(())
            })
            .expect("drop sessions table");
        let broken_inbox_event = RealtimeEvent {
            seq: 7,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "inbox-broken-1",
                    "kind": "question",
                    "notify": "needs_you",
                    "sessionId": active.id
                }
            }),
        };
        assert!(
            notice_for(&broken_db, &broken_inbox_event).is_err(),
            "DB error must fail closed instead of sending push notice"
        );
    }
}
