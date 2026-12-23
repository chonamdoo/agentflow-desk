use desk_protocol::UsageSettingsResponse;
use desk_protocol::usage_edit::{UsageEditOutcome, UsageSettingsEdit};

use crate::backend::{BackendController, BackendMsg};

fn answer(saved: bool, result: Result<UsageSettingsResponse, String>) -> BackendMsg {
    BackendMsg::UsageSettingsLoaded { saved, result }
}

impl BackendController {
    pub(crate) fn save_usage_settings(&self, edits: Vec<UsageSettingsEdit>) {
        let tx = self.ui_tx.clone();
        let Some(client) = self.current_desk_client() else {
            let reason = "Desk 서버에 연결되지 않았습니다.".to_string();
            let _ = tx.try_send(answer(true, Err(reason)));
            return;
        };
        self.runtime.spawn(async move {
            let (latest, reason) = match client.edit_usage_settings(&edits).await {
                Ok(UsageEditOutcome::Saved(settings)) => {
                    let _ = tx.send(answer(true, Ok(settings))).await;
                    return;
                }
                Ok(UsageEditOutcome::RateLimitWarnChanged(latest)) => (
                    Some(latest),
                    "편집하는 동안 다른 곳에서 호출 한도 경고 임계치 값을 바꿨습니다. 아직 저장하지 않았습니다. 내용을 확인하고 다시 저장하면 이 화면의 값으로 바뀝니다.".to_string(),
                ),
                Ok(UsageEditOutcome::BudgetGone(latest)) => {
                    (Some(latest), "다른 곳에서 지운 예산입니다.".to_string())
                }
                Err(err) => (None, err.to_string()),
            };
            if let Some(latest) = latest {
                let _ = tx.send(answer(false, Ok(latest))).await;
            }
            let _ = tx.send(answer(true, Err(reason))).await;
        });
    }
}
