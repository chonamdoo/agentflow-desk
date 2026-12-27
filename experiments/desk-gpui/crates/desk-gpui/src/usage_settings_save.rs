use desk_protocol::UsageSettingsResponse;
use desk_protocol::error::DeskError;
use desk_protocol::usage_edit::{UsageEditOutcome, UsageSettingsEdit};

use crate::backend::{BackendController, BackendMsg};
use crate::ui_components::nara::NaraDisplayLang;

const RATE_LIMIT_WARN_CHANGED: &str = "편집하는 동안 다른 곳에서 호출 한도 경고 임계치 값을 바꿨습니다. 아직 저장하지 않았습니다. 내용을 확인하고 다시 저장하면 이 화면의 값으로 바뀝니다.";

fn answer(
    connection: u64,
    request_gen: u64,
    saved: bool,
    result: Result<UsageSettingsResponse, String>,
) -> BackendMsg {
    BackendMsg::UsageSettingsLoaded {
        connection,
        request_gen,
        saved,
        result,
    }
}

fn format_usage_save_error(err: &DeskError) -> String {
    if let Some(reason) = err.refusal_message() {
        return reason;
    }
    if err.is_read_only_device() {
        return "보기 전용으로 연결돼 있어서 설정을 저장할 수 없습니다.".to_string();
    }
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, .. } => {
            format!("사용량 설정을 저장하지 못했습니다 (HTTP {status}).")
        }
        _ => "사용량 설정을 저장하지 못했습니다.".to_string(),
    }
}

pub(crate) fn usage_save_reason_copy(reason: &str, lang: NaraDisplayLang) -> String {
    if lang == NaraDisplayLang::Ko {
        return reason.to_string();
    }
    if let Some(status) = reason
        .strip_prefix("사용량 설정을 저장하지 못했습니다 (HTTP ")
        .and_then(|rest| rest.strip_suffix(")."))
    {
        return format!("Couldn't save usage settings (HTTP {status}).");
    }
    match reason {
        "보기 전용으로 연결돼 있어서 설정을 저장할 수 없습니다." => {
            "This is a view-only connection, so settings can't be saved."
        }
        "세션이 만료되었습니다. 다시 연결해 주세요." => {
            "Your session expired. Connect again."
        }
        "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요." => {
            "Couldn't reach the server. Check the connection and try again."
        }
        "사용량 설정을 저장하지 못했습니다." => "Couldn't save usage settings.",
        "Nara 서버에 연결되지 않았습니다." => "Not connected to the Nara server.",
        RATE_LIMIT_WARN_CHANGED => {
            "The call limit warning threshold was changed somewhere else while you were editing. Nothing is saved yet. Check it and save again to use the values on this screen."
        }
        "다른 곳에서 지운 예산입니다." => "This budget was deleted somewhere else.",
        other => other,
    }
    .to_string()
}

impl BackendController {
    pub(crate) fn save_usage_settings(&self, request_gen: u64, edits: Vec<UsageSettingsEdit>) {
        let connection = self.connection_generation();
        let Some(client) = self.client_for_view(connection) else {
            let reason = "Nara 서버에 연결되지 않았습니다.".to_string();
            let _ = self
                .ui_tx
                .try_send(answer(connection, request_gen, true, Err(reason)));
            return;
        };
        let tx = self.ui_tx.clone();
        self.runtime.spawn(async move {
            let (latest, reason) = match client.edit_usage_settings(&edits).await {
                Ok(UsageEditOutcome::Saved(settings)) => {
                    let _ = tx
                        .send(answer(connection, request_gen, true, Ok(settings)))
                        .await;
                    return;
                }
                Ok(UsageEditOutcome::RateLimitWarnChanged(latest)) => {
                    (Some(latest), RATE_LIMIT_WARN_CHANGED.to_string())
                }
                Ok(UsageEditOutcome::BudgetGone(latest)) => {
                    (Some(latest), "다른 곳에서 지운 예산입니다.".to_string())
                }
                Err(err) => (None, format_usage_save_error(&err)),
            };
            if let Some(latest) = latest {
                let _ = tx
                    .send(answer(connection, request_gen, false, Ok(latest)))
                    .await;
            }
            let _ = tx
                .send(answer(connection, request_gen, true, Err(reason)))
                .await;
        });
    }
}
