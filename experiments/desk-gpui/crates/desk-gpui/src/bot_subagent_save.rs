use desk_protocol::bot_subagent_edit::{BotSubagentEdit, BotSubagentSave};
use desk_protocol::bots::{BotPatchRequest, BotSubagentConfig};
use desk_protocol::client::DeskClient;
use desk_protocol::error::DeskError;

use crate::backend::BotChatSettings;

fn format_bot_patch_error(err: &DeskError) -> String {
    if let Some(reason) = err.refusal_message() {
        return reason;
    }
    if err.is_read_only_device() {
        return "보기 전용으로 연결돼 있어서 봇 설정을 바꿀 수 없습니다.".to_string();
    }
    match err {
        DeskError::SessionRevoked => "세션이 만료되었습니다. 다시 연결해 주세요.".to_string(),
        DeskError::Transport(_) => {
            "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요.".to_string()
        }
        DeskError::HttpStatus { status, .. } => {
            format!("봇 설정을 저장하지 못했습니다 (HTTP {status}).")
        }
        _ => "봇 설정을 저장하지 못했습니다.".to_string(),
    }
}

pub enum BotPatch {
    Settings(Box<BotPatchRequest>),
    Subagents(Box<BotSubagentEdit>),
}

impl From<BotPatchRequest> for BotPatch {
    fn from(patch: BotPatchRequest) -> Self {
        Self::Settings(Box::new(patch))
    }
}

impl From<BotSubagentEdit> for BotPatch {
    fn from(edit: BotSubagentEdit) -> Self {
        Self::Subagents(Box::new(edit))
    }
}

pub(crate) struct PatchedBot {
    pub(crate) result: Result<BotChatSettings, String>,
    pub(crate) subagents: Option<BotSubagentConfig>,
}

impl BotPatch {
    pub(crate) fn seen_subagents(&self) -> Option<BotSubagentConfig> {
        match self {
            Self::Settings(_) => None,
            Self::Subagents(edit) => Some(edit.seen.clone()),
        }
    }

    pub(crate) async fn send(self, client: &DeskClient, bot_id: &str) -> PatchedBot {
        match self {
            Self::Settings(patch) => match client.patch_bot(bot_id, &patch).await {
                Ok(bot) => PatchedBot {
                    subagents: bot.subagent_config.or(patch.subagent_config),
                    result: Ok(BotChatSettings {
                        execution_mode: bot.execution_mode,
                        instructions_md: patch.instructions_md,
                    }),
                },
                Err(err) => PatchedBot {
                    result: Err(format_bot_patch_error(&err)),
                    subagents: None,
                },
            },
            Self::Subagents(edit) => match client.edit_bot_subagents(bot_id, &edit).await {
                Ok(BotSubagentSave::Saved(bot)) => PatchedBot {
                    subagents: bot.subagent_config,
                    result: Ok(BotChatSettings {
                        execution_mode: bot.execution_mode,
                        instructions_md: None,
                    }),
                },
                Ok(BotSubagentSave::ChangedElsewhere { what, latest }) => PatchedBot {
                    result: Err(format!(
                        "다른 곳에서 {what} 값을 바꿨습니다. 저장하지 않고 바뀐 값을 화면에 보여 드렸습니다. 바꾸려면 다시 골라 주세요."
                    )),
                    subagents: Some(latest),
                },
                Err(err) => PatchedBot {
                    result: Err(format_bot_patch_error(&err)),
                    subagents: Some(edit.seen),
                },
            },
        }
    }
}
