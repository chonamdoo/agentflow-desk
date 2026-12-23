use desk_protocol::bot_subagent_edit::{BotSubagentEdit, BotSubagentSave};
use desk_protocol::bots::{BotPatchRequest, BotSubagentConfig};
use desk_protocol::client::DeskClient;

use crate::backend::BotChatSettings;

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
                    result: Err(err.to_string()),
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
                    result: Err(err.to_string()),
                    subagents: Some(edit.seen),
                },
            },
        }
    }
}
