use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::write::now_millis;
use af_desk_db::{ConnectorRuntimeRecord, DeskDb};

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
        while !*runtime.shutdown_rx.borrow() {
            let interval = poll_interval(&runtime.state);
            tokio::select! {
                () = tokio::time::sleep(interval.unwrap_or(IDLE_INTERVAL)) => {}
                () = runtime.state.telegram_receive_notify.notified() => {}
                changed = runtime.shutdown_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    continue;
                }
            }
            if interval.is_none() {
                continue;
            }
            let ctx = receive_context(&runtime);
            let mut shutdown_rx = runtime.shutdown_rx.clone();
            tokio::select! {
                () = receive_once(&ctx, &mut retry_at) => {}
                _ = shutdown_rx.changed() => {}
            }
        }
    });
}
