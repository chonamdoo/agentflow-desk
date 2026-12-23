use std::time::Duration;

use super::{BackendController, BackendMsg, refresh_connection_snapshot};
use crate::inbox_pane::inbox_connection::InboxRecheck;

const ATTEMPTS: u32 = 5;
const PAUSE: Duration = Duration::from_millis(400);

impl BackendController {
    pub(crate) fn recheck_inbox(&self, round: u64) {
        let (client, tx) = self.scoped_client();
        let Some(client) = client else {
            let _ = tx.try_send(BackendMsg::InboxRechecked {
                round,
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
                let (snapshot, records, cards) = tokio::join!(
                    refresh_connection_snapshot(&client, &rt_slot, &ui_tx, scope),
                    client.list_inbox(),
                    client.list_bot_approvals(),
                );
                if let (true, Ok(records), Ok(cards)) = (snapshot, records, cards) {
                    let _ = tx.send(BackendMsg::BotApprovalCardsLoaded(cards)).await;
                    result = InboxRecheck::Read(records);
                    break;
                }
            }
            let _ = tx.send(BackendMsg::InboxRechecked { round, result }).await;
        });
    }
}
