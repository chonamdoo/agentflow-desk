use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use desk_protocol::{AuthCredential, DeskClient};

use super::chat_transport::server_identity;
use super::{BackendController, BackendMsg, ConnectionMode, refresh_connection_snapshot};
use crate::inbox_pane::inbox_connection::InboxRecheck;
use crate::thread_pane::session_tool_approvals::ToolApprovalFailure;

const ATTEMPTS: u32 = 5;
const PAUSE: Duration = Duration::from_millis(400);

fn inbox_server_of(client: &DeskClient, mode: &ConnectionMode) -> Arc<str> {
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    match (mode, client.config().credential()) {
        (ConnectionMode::Local { .. }, AuthCredential::InstallToken(token)) => {
            Arc::from(format!("local:{:016x}", KEY.hash_one(token)))
        }
        _ => server_identity(client, mode),
    }
}

impl BackendController {
    pub(crate) fn inbox_server(&self) -> Option<Arc<str>> {
        let client = self.client_slot.lock().ok()?;
        let mode = self.connection_mode_slot.lock().ok()?;
        Some(inbox_server_of(client.as_ref()?, mode.as_ref()?))
    }

    pub(crate) fn recheck_inbox(&self, round: u64, tool_request: u64) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::InboxRechecked {
                round,
                tool_request,
                result: InboxRecheck::Failed,
            });
            return;
        };
        let ui_tx = self.ui_tx.clone();
        let rt_slot = self.realtime_slot.clone();
        let active_connection = self.realtime_gen.clone();
        let connection = tx.connection();
        self.runtime.spawn(async move {
            let mut result = InboxRecheck::Failed;
            for attempt in 0..ATTEMPTS {
                if attempt > 0 {
                    tokio::time::sleep(PAUSE).await;
                }
                let scope = Some((active_connection.as_ref(), connection));
                let (snapshot, records, cards, tool_list) = tokio::join!(
                    refresh_connection_snapshot(&client, &rt_slot, &ui_tx, scope),
                    client.list_inbox(),
                    client.read_bot_approvals(),
                    client.list_tool_approvals(None, Some("pending")),
                );
                let (true, Ok(records)) = (snapshot, records) else {
                    continue;
                };
                let bots = match cards {
                    Ok(read) => {
                        let _ = tx
                            .send(BackendMsg::BotApprovalCardsLoaded(read.cards))
                            .await;
                        Some(read.states)
                    }
                    Err(_) => None,
                };
                let tools = match tool_list {
                    Ok(items) => Some(items),
                    Err(err)
                        if ToolApprovalFailure::from(&err) == ToolApprovalFailure::Unsupported =>
                    {
                        Some(Vec::new())
                    }
                    Err(_) => None,
                };
                result = InboxRecheck::Read {
                    records,
                    bots,
                    tools,
                };
                break;
            }
            let _ = tx
                .send(BackendMsg::InboxRechecked {
                    round,
                    tool_request,
                    result,
                })
                .await;
        });
    }
}

#[cfg(test)]
#[path = "inbox_recheck_tests.rs"]
mod tests;
