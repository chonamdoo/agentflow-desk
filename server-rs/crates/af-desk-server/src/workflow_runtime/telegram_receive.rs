use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::write::now_millis;
use af_desk_db::{ConnectorRuntimeRecord, DeskDb};

use crate::auth::IngressMode;
use crate::config::HostMode;
use crate::event_hub::sync_db_events_and_notify;
use crate::routes_batch1::run_db;
use crate::routes_batch3::connectors_runtime::{
    load_connector_secrets, require_connector_gate_open, resolve_vault, sync_connector,
};
use crate::routes_batch3::{Batch3Context, Batch3State};
use crate::server::ServerState;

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

async fn connections_to_receive(ctx: &Batch3Context<'_>) -> Vec<ConnectorRuntimeRecord> {
    let mut list = run_db(ctx.db, |db| db.list_connectors_rich())
        .await
        .unwrap_or_default();
    list.retain(ConnectorRuntimeRecord::receives_on_its_own);
    if list.is_empty() || require_connector_gate_open(ctx).await.is_err() {
        return Vec::new();
    }
    let vault = resolve_vault(ctx);
    list.retain(|rec| load_connector_secrets(&vault, &rec.id).is_some());
    list
}

async fn receive_once(ctx: &Batch3Context<'_>, retry_at: &mut HashMap<String, i64>) {
    let list = connections_to_receive(ctx).await;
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
}

fn receive_context<'a>(
    state: &'a ServerState,
    db: &'a Arc<DeskDb>,
    data_dir: &'a std::path::Path,
) -> Batch3Context<'a> {
    Batch3Context {
        model_discovery: &state.model_discovery,
        db,
        b2: &state.batch2_state,
        state: &state.batch3_state,
        realtime: &state.batch4_state,
        data_dir,
        host_state: &state.host_state,
        ingress_mode: &LOCAL_INGRESS,
        actor: "telegram_receive",
        install_token: &state.auth.token,
        version: &state.config.version,
        port: state.auth.port,
        csp_host: None,
        skip_csp: true,
        bearer_token: None,
        raw_query: None,
        body: &[],
    }
}

pub(crate) fn spawn_telegram_receive(state: &Arc<ServerState>) {
    if state.config.host_mode != HostMode::Normal || state.config.legacy_upstream.is_some() {
        return;
    }
    let (Some(db), Some(data_dir)) = (state.db.clone(), state.data_dir.clone()) else {
        return;
    };
    let state = Arc::clone(state);
    let mut shutdown_rx = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut retry_at = HashMap::new();
        while !*shutdown_rx.borrow() {
            let interval = poll_interval(&state.batch3_state);
            tokio::select! {
                () = tokio::time::sleep(interval.unwrap_or(IDLE_INTERVAL)) => {}
                () = state.batch3_state.telegram_receive_notify.notified() => {}
                changed = shutdown_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    continue;
                }
            }
            if interval.is_none() {
                continue;
            }
            let ctx = receive_context(&state, &db, &data_dir);
            tokio::select! {
                () = receive_once(&ctx, &mut retry_at) => {}
                _ = shutdown_rx.changed() => {}
            }
        }
    });
}
