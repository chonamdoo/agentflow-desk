use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::write::now_millis;
use af_desk_db::{ConnectorRuntimeRecord, DeskDb};

use super::webhook_wake::read_db_change_token;
use crate::auth::IngressMode;
use crate::batch2_state::Batch2State;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::model_discovery::ModelDiscoveryCache;
use crate::routes_batch3::connectors_runtime::{
    load_connector_secrets, require_connector_gate_open, resolve_vault, sync_connector,
};
use crate::routes_batch3::{Batch3Context, Batch3State};
use crate::routes_wave0::HostRuntimeState;

pub struct TelegramReceiveRuntime {
    pub model_discovery: Arc<ModelDiscoveryCache>,
    pub db: Arc<DeskDb>,
    pub b2: Arc<Batch2State>,
    pub state: Arc<Batch3State>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
    pub host_state: HostRuntimeState,
    pub install_token: String,
    pub version: String,
    pub port: u16,
    pub shutdown_rx: tokio::sync::watch::Receiver<bool>,
}

static LOCAL_INGRESS: IngressMode = IngressMode::Local;
#[cfg(not(any(test, feature = "test-support")))]
const OFF_SWITCH: &str = "AFDESK_DISABLE_TELEGRAM_RECEIVE";
#[cfg(not(any(test, feature = "test-support")))]
const POLL_INTERVAL: Duration = Duration::from_secs(5);
#[cfg(any(test, feature = "test-support"))]
const TEST_IDLE_INTERVAL: Duration = Duration::from_millis(50);
const RETRY_AFTER_FAILURE_MS: i64 = 60_000;

#[cfg(not(any(test, feature = "test-support")))]
fn poll_interval(_state: &Batch3State) -> Option<Duration> {
    (std::env::var(OFF_SWITCH).as_deref() != Ok("1")).then_some(POLL_INTERVAL)
}

#[cfg(any(test, feature = "test-support"))]
fn poll_interval(state: &Batch3State) -> Option<Duration> {
    *state
        .test_telegram_receive_interval
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

#[cfg(not(any(test, feature = "test-support")))]
const IDLE_INTERVAL: Duration = POLL_INTERVAL;
#[cfg(any(test, feature = "test-support"))]
const IDLE_INTERVAL: Duration = TEST_IDLE_INTERVAL;

pub(crate) fn is_on(state: &Batch3State) -> bool {
    poll_interval(state).is_some()
}

async fn connections_to_receive(
    ctx: &Batch3Context<'_>,
) -> Result<(Vec<ConnectorRuntimeRecord>, bool), af_desk_db::migrate::DbError> {
    let mut list = run_db(ctx.db, |db| db.list_connectors_rich()).await?;
    list.retain(ConnectorRuntimeRecord::receives_on_its_own);
    let has_candidate = !list.is_empty();
    if list.is_empty() || require_connector_gate_open(ctx).await.is_err() {
        return Ok((Vec::new(), has_candidate));
    }
    let vault = resolve_vault(ctx);
    list.retain(|rec| load_connector_secrets(&vault, &rec.id).is_some());
    Ok((list, has_candidate))
}

async fn receive_once(
    ctx: &Batch3Context<'_>,
    retry_at: &mut HashMap<String, i64>,
) -> Option<(u64, i64)> {
    let token_before = run_db(ctx.db, |db| Ok(read_db_change_token(db)))
        .await
        .ok()
        .flatten();
    let Ok((list, has_candidate)) = connections_to_receive(ctx).await else {
        return None;
    };
    retry_at.retain(|id, _| list.iter().any(|rec| rec.id == *id));
    let mut received = false;
    for rec in list {
        if retry_at.get(&rec.id).is_some_and(|at| now_millis() < *at) {
            continue;
        }
        received = true;
        if sync_connector(&rec.id, ctx, true)
            .await
            .status()
            .is_success()
        {
            retry_at.remove(&rec.id);
        } else {
            retry_at.insert(rec.id, now_millis() + RETRY_AFTER_FAILURE_MS);
        }
    }
    if received {
        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
    }
    (!has_candidate).then_some(token_before).flatten()
}

fn receive_context<'a>(runtime: &'a TelegramReceiveRuntime) -> Batch3Context<'a> {
    Batch3Context {
        model_discovery: &runtime.model_discovery,
        db: &runtime.db,
        b2: &runtime.b2,
        state: &runtime.state,
        realtime: &runtime.realtime,
        data_dir: &runtime.data_dir,
        host_state: &runtime.host_state,
        ingress_mode: &LOCAL_INGRESS,
        actor: "telegram_receive",
        install_token: &runtime.install_token,
        version: &runtime.version,
        port: runtime.port,
        csp_host: None,
        skip_csp: true,
        bearer_token: None,
        raw_query: None,
        body: &[],
    }
}

pub fn spawn_telegram_receive(mut runtime: TelegramReceiveRuntime) {
    tokio::spawn(async move {
        let mut retry_at = HashMap::new();
        let mut last_idle_token: Option<(u64, i64)> = None;
        let mut boot_checked = false;
        while !*runtime.shutdown_rx.borrow() {
            let interval = poll_interval(&runtime.state);
            let Some(active_interval) = interval else {
                last_idle_token = None;
                tokio::select! {
                    () = tokio::time::sleep(IDLE_INTERVAL) => {}
                    () = runtime.state.telegram_receive_notify.notified() => {}
                    changed = runtime.shutdown_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                }
                continue;
            };
            if !boot_checked {
                boot_checked = true;
                let ctx = receive_context(&runtime);
                let mut shutdown_rx = runtime.shutdown_rx.clone();
                tokio::select! {
                    token = receive_once(&ctx, &mut retry_at) => {
                        last_idle_token = token;
                    }
                    _ = shutdown_rx.changed() => {
                        continue;
                    }
                }
                if *runtime.shutdown_rx.borrow() {
                    break;
                }
            }
            let woke_by_notify = tokio::select! {
                () = tokio::time::sleep(active_interval) => false,
                () = runtime.state.telegram_receive_notify.notified() => true,
                changed = runtime.shutdown_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    continue;
                }
            };
            if woke_by_notify {
                last_idle_token = None;
            } else if let Some(idle_token) = last_idle_token {
                let current = run_db(&runtime.db, |db| Ok(read_db_change_token(db)))
                    .await
                    .ok()
                    .flatten();
                if current == Some(idle_token) {
                    continue;
                }
                last_idle_token = None;
            }
            let ctx = receive_context(&runtime);
            let mut shutdown_rx = runtime.shutdown_rx.clone();
            tokio::select! {
                token = receive_once(&ctx, &mut retry_at) => {
                    last_idle_token = token;
                }
                _ = shutdown_rx.changed() => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    use super::*;
    use crate::config::HostMode;
    use crate::runtime_state::{BotRuntimeState, ExecEnvState};
    use crate::session_state::SessionRuntimeState;

    fn test_state() -> Arc<Batch3State> {
        let state = Arc::new(Batch3State::assemble(Arc::new(SessionRuntimeState::new(
            Arc::new(BotRuntimeState::new(Arc::new(ExecEnvState::default()))),
        ))));
        *state
            .test_telegram_receive_interval
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(Duration::from_secs(5));
        state
    }

    fn test_runtime(
        db: Arc<DeskDb>,
        state: Arc<Batch3State>,
        shutdown_rx: tokio::sync::watch::Receiver<bool>,
    ) -> TelegramReceiveRuntime {
        TelegramReceiveRuntime {
            model_discovery: Arc::new(ModelDiscoveryCache::new(None)),
            db,
            b2: Arc::new(Batch2State::default()),
            state,
            realtime: Arc::new(Batch4State::default()),
            data_dir: PathBuf::from("/tmp/af-tg-idle"),
            host_state: HostRuntimeState::new(HostMode::Normal),
            install_token: "tok".to_string(),
            version: "0.0.0-test".to_string(),
            port: 0,
            shutdown_rx,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn telegram_receive_idle_loop_skips_connector_queries() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let state = test_state();
        let selects = Arc::new(AtomicU64::new(0));
        db.set_test_select_counter(Some(Arc::clone(&selects)))
            .expect("select counter");
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

        spawn_telegram_receive(test_runtime(
            Arc::clone(&db),
            Arc::clone(&state),
            shutdown_rx,
        ));

        let wait_deadline = Instant::now() + Duration::from_secs(2);
        while selects.load(Ordering::Relaxed) == 0 {
            assert!(Instant::now() < wait_deadline, "initial check did not run");
            std::thread::sleep(Duration::from_millis(5));
            tokio::task::yield_now().await;
        }
        std::thread::sleep(Duration::from_millis(25));
        tokio::task::yield_now().await;
        let after_initial = selects.load(Ordering::Relaxed);
        assert!(after_initial >= 1);
        let idle_before = db.idle_millis();

        for _ in 0..25 {
            tokio::time::advance(Duration::from_secs(5)).await;
            for _ in 0..5 {
                tokio::task::yield_now().await;
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(selects.load(Ordering::Relaxed), after_initial);
        assert!(db.idle_millis() >= idle_before);

        let _ = shutdown_tx.send(true);
    }

    #[tokio::test(start_paused = true)]
    async fn telegram_receive_rechecks_on_db_change_without_notify() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let state = test_state();
        let selects = Arc::new(AtomicU64::new(0));
        db.set_test_select_counter(Some(Arc::clone(&selects)))
            .expect("select counter");
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

        spawn_telegram_receive(test_runtime(
            Arc::clone(&db),
            Arc::clone(&state),
            shutdown_rx,
        ));

        let wait_deadline = Instant::now() + Duration::from_secs(2);
        while selects.load(Ordering::Relaxed) == 0 {
            assert!(Instant::now() < wait_deadline, "initial check did not run");
            std::thread::sleep(Duration::from_millis(5));
            tokio::task::yield_now().await;
        }
        std::thread::sleep(Duration::from_millis(25));
        tokio::task::yield_now().await;
        let after_initial = selects.load(Ordering::Relaxed);
        assert!(after_initial >= 1);

        tokio::time::advance(Duration::from_secs(5)).await;
        for _ in 0..10 {
            tokio::task::yield_now().await;
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(selects.load(Ordering::Relaxed), after_initial);

        let now = now_millis();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO external_connectors \
                 (id, kind, label, transport_mode, state, vault_ref, config_json_nonsecret, cursor_json, allowlist_json, created_at, updated_at) \
                 VALUES ('tg-direct', 'telegram', 'TG Direct', 'polling', 'paused', 'vault:connector.tg.direct', '{}', '{}', '{}', ?1, ?1)",
                [now],
            )?;
            Ok(())
        })
        .expect("direct db insert");

        tokio::time::advance(Duration::from_secs(5)).await;
        let recheck_deadline = Instant::now() + Duration::from_secs(2);
        while selects.load(Ordering::Relaxed) == after_initial {
            assert!(
                Instant::now() < recheck_deadline,
                "telegram receive did not recheck after direct DB change"
            );
            tokio::task::yield_now().await;
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(selects.load(Ordering::Relaxed) > after_initial);

        let _ = shutdown_tx.send(true);
    }

    #[tokio::test]
    async fn telegram_receive_wakes_immediately_on_notify() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let state = test_state();
        let selects = Arc::new(AtomicU64::new(0));
        db.set_test_select_counter(Some(Arc::clone(&selects)))
            .expect("select counter");
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

        spawn_telegram_receive(test_runtime(
            Arc::clone(&db),
            Arc::clone(&state),
            shutdown_rx,
        ));
        tokio::time::sleep(Duration::from_millis(50)).await;
        let after_initial = selects.load(Ordering::Relaxed);
        assert!(after_initial >= 1);

        let started = Instant::now();
        state.telegram_receive_notify.notify_one();
        let deadline = started + Duration::from_millis(200);
        while selects.load(Ordering::Relaxed) == after_initial {
            assert!(
                Instant::now() < deadline,
                "telegram receive did not wake within 200ms"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(started.elapsed() < Duration::from_millis(200));

        let _ = shutdown_tx.send(true);
    }
}
