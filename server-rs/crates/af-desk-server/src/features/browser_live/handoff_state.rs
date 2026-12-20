use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Instant;

use crate::features::browser_core::handoff::{HandoffStateMachine, SessionPersistenceMode};
use crate::features::browser_core::public_read::{PublicSitePolicy, WebHandoffSitePolicy};

use super::cdp::LiveCdpClient;
use super::egress::LiveChromeProcess;

pub(super) struct IsolatedChromeSession {
    pub(super) process: LiveChromeProcess,
    pub(super) cdp: Arc<LiveCdpClient>,
}

impl IsolatedChromeSession {
    pub(crate) async fn close_and_wipe(self) {
        self.cdp.close().await;
        self.process.stop().await;
    }
}

pub(crate) struct ActiveHandoff {
    pub(crate) handoff_id: String,
    pub(crate) owner: String,
    pub(crate) owner_binding: String,
    pub(crate) bot_id: String,
    pub(crate) site: PublicSitePolicy,
    pub(crate) handoff_policy: WebHandoffSitePolicy,
    pub(crate) canonical_origin: String,
    pub(crate) target_url: String,
    pub(crate) account_id: String,
    pub(crate) persistence_mode: SessionPersistenceMode,
    pub(crate) retention_ttl_secs: Option<u64>,
    pub(crate) bot_policy_epoch: i64,
    pub(crate) bot_binding_generation: i64,
    pub(crate) estop_epoch: i64,
    pub(crate) state_machine: HandoffStateMachine,
    pub(crate) control_lease_token: Option<String>,
    pub(crate) deadline: Instant,
    pub(crate) watchdog: Option<tokio::task::JoinHandle<()>>,
    pub(super) browser: Option<IsolatedChromeSession>,
    pub(crate) owner_inputs_dispatched: u64,
    pub(crate) non_owner_inputs_blocked: Arc<AtomicU64>,
    pub(crate) screenshots_recorded: AtomicU64,
    pub(crate) model_transmissions: AtomicU64,
}

impl ActiveHandoff {
    pub(crate) fn is_expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    pub(crate) async fn close_browser(&mut self) {
        if let Some(browser) = self.browser.take() {
            browser.close_and_wipe().await;
        }
    }
}

pub(crate) fn handoff_lock_account_key(owner: &str, origin: &str, account_id: &str) -> String {
    format!("{owner}\0{origin}\0{account_id}")
}

pub(crate) fn collect_handoff_map_ids(
    map: &BTreeMap<String, String>,
    target_id: &str,
) -> Vec<String> {
    map.iter()
        .filter(|(_, v)| v.as_str() == target_id)
        .map(|(k, _)| k.clone())
        .collect()
}
