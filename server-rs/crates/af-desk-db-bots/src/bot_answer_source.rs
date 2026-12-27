use std::collections::BTreeMap;

use af_protocol::providers::{ProviderId, canonical_provider_id};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use crate::bot_turn_context::is_direct_api_harness;
use crate::read_bots::{
    BotProviderPreference, StoredProviderPreference, bot_provider_preference_on_conn,
    stored_provider_preference_on_conn,
};
use crate::write_bots::{
    ensure_bot_channel_bindings_allow_auth_on_conn, switch_bot_binding_on_tx,
    validate_binding_switch_input,
};
use crate::{BotRuntimeSelectionFn, BotsDb};
use af_desk_db_core::table_exists_on_conn;
use af_desk_db_core::{BotRuntimeSelection, DbError, DirectApiSelection};
use af_desk_db_core::{now_millis, set_policy_flag_on_tx, with_write_tx};

pub const BINDING_HAS_NO_CHAT: &str = "binding_has_no_chat";
pub const BINDING_KEY_NEEDS_ACCOUNT: &str = "binding_key_needs_account";
pub const BINDING_ACCOUNT_MISMATCH: &str = "binding_account_mismatch";

pub fn is_binding_refusal(code: &str) -> bool {
    [
        BINDING_HAS_NO_CHAT,
        BINDING_KEY_NEEDS_ACCOUNT,
        BINDING_ACCOUNT_MISMATCH,
    ]
    .contains(&code)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BotAnswerSource {
    BotModel,
    Binding,
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotAnswerSelection {
    pub source: BotAnswerSource,
    pub runtime: BotProviderPreference,
    pub direct_api: bool,
    pub runtime_selection: BotRuntimeSelection,
}

impl BotAnswerSelection {
    fn from_bot_model(preference: BotProviderPreference) -> Option<Self> {
        has_bot_model(&preference).then_some(Self {
            source: BotAnswerSource::BotModel,
            runtime: preference,
            direct_api: false,
            runtime_selection: BotRuntimeSelection::Unchanged,
        })
    }

    pub fn bot_default() -> Self {
        Self {
            source: BotAnswerSource::Default,
            runtime: BotProviderPreference::default(),
            direct_api: false,
            runtime_selection: BotRuntimeSelection::Unchanged,
        }
    }

    pub fn conflicts_with_its_binding(&self) -> bool {
        matches!(
            self.runtime_selection,
            BotRuntimeSelection::InstalledConflict
                | BotRuntimeSelection::DirectApi(DirectApiSelection { conflict: true, .. })
        )
    }

    pub fn into_installed_preference(self) -> BotProviderPreference {
        if self.direct_api {
            BotProviderPreference::default()
        } else {
            self.runtime
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotAnswerChange {
    pub bot_id: String,
    pub before: Option<BotAnswerSelection>,
    pub after: BotAnswerSelection,
}

#[derive(Debug, Clone, Copy)]
pub struct BotBindingSwitch<'a> {
    pub bot_id: &'a str,
    pub binding_id: &'a str,
    pub expected_binding_generation: i64,
    pub clear_bot_model: bool,
    pub write_mode_actor: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingWriteMode {
    Save,
    Preview,
}

impl BindingWriteMode {
    pub(crate) fn run<T>(
        self,
        conn: &Connection,
        write: impl FnOnce(&Connection) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        match self {
            Self::Save => with_write_tx(conn, write),
            Self::Preview => {
                conn.execute_batch("BEGIN IMMEDIATE;")?;
                let result = write(conn);
                conn.execute_batch("ROLLBACK;")?;
                result
            }
        }
    }
}

struct AttachedBinding {
    binding_id: String,
    harness: String,
    model: String,
    auth_mode: String,
    account_id: Option<String>,
    account_provider: Option<String>,
}

fn filled(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string)
}

fn has_bot_model(preference: &BotProviderPreference) -> bool {
    [
        &preference.harness,
        &preference.model,
        &preference.account_id,
    ]
    .into_iter()
    .any(|value| filled(value.as_deref()).is_some())
}

fn attached_binding_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<Option<AttachedBinding>, DbError> {
    Ok(conn
        .query_row(
            "SELECT pb.binding_id, pb.harness, pb.model, pb.auth_mode, pb.account_id, pa.provider_kind \
             FROM bots b INNER JOIN provider_bindings pb ON pb.binding_id = b.binding_id \
             LEFT JOIN provider_accounts pa ON pa.id = pb.account_id \
             WHERE b.bot_id = ?1 LIMIT 1",
            [bot_id],
            |r| {
                Ok(AttachedBinding {
                    binding_id: r.get(0)?,
                    harness: r.get(1)?,
                    model: r.get(2)?,
                    auth_mode: r.get(3)?,
                    account_id: r.get(4)?,
                    account_provider: r.get(5)?,
                })
            },
        )
        .optional()?)
}

fn selection_from_binding(binding: &AttachedBinding) -> Result<BotAnswerSelection, DbError> {
    let AttachedBinding {
        binding_id,
        harness,
        model,
        auth_mode,
        account_id,
        account_provider,
    } = binding;
    let account_id = filled(account_id.as_deref());
    if is_direct_api_harness(harness) {
        return Ok(BotAnswerSelection {
            source: BotAnswerSource::Binding,
            runtime: BotProviderPreference {
                harness: Some(harness.clone()),
                model: filled(Some(model)),
                account_id,
            },
            direct_api: true,
            runtime_selection: BotRuntimeSelection::Unchanged,
        });
    }
    let Some(provider) = ProviderId::ALL
        .iter()
        .map(|provider| provider.registration())
        .find(|registration| registration.bot_binding_harness == harness)
    else {
        return Err(DbError::Conflict {
            code: BINDING_HAS_NO_CHAT,
            message: format!(
                "바인딩 '{binding_id}'의 '{harness}'에는 대화에 답하는 기능이 없습니다. \
                 하네스를 바꿔 저장하거나 다른 바인딩을 쓰세요."
            ),
        });
    };
    if auth_mode == "vault_ref" && account_id.is_none() {
        return Err(DbError::Conflict {
            code: BINDING_KEY_NEEDS_ACCOUNT,
            message: format!(
                "바인딩 '{binding_id}'의 보관함 키로는 {}의 대화에 답할 수 없습니다. \
                 인증 방식을 바꿔 저장하세요.",
                provider.display_name
            ),
        });
    }
    if let Some(owner) = filled(account_provider.as_deref())
        && canonical_provider_id(&owner.to_ascii_lowercase()) != provider.id
    {
        return Err(DbError::Conflict {
            code: BINDING_ACCOUNT_MISMATCH,
            message: format!(
                "바인딩 '{binding_id}'에 다른 프로바이더({owner})의 계정이 붙어 있어 {}의 대화에 답할 수 없습니다. \
                 새 바인딩 ID로 저장하거나 다른 바인딩을 쓰세요.",
                provider.display_name
            ),
        });
    }
    Ok(BotAnswerSelection {
        source: BotAnswerSource::Binding,
        runtime: BotProviderPreference {
            harness: Some(provider.id.to_string()),
            model: filled(Some(model)).filter(|model| !model.eq_ignore_ascii_case("default")),
            account_id,
        },
        direct_api: false,
        runtime_selection: BotRuntimeSelection::Unchanged,
    })
}

fn route_step_binding_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_key: &str,
    slot: &str,
) -> Result<Option<AttachedBinding>, DbError> {
    if !table_exists_on_conn(conn, "bot_route_steps")? {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            "SELECT pb.binding_id, pb.harness, pb.model, pb.auth_mode, pb.account_id, pa.provider_kind \
             FROM bot_route_steps brs \
             INNER JOIN provider_bindings pb ON pb.binding_id = brs.binding_id \
             LEFT JOIN provider_accounts pa ON pa.id = pb.account_id \
             WHERE brs.bot_id = ?1 AND brs.routine_key = ?2 AND brs.slot = ?3 \
             ORDER BY brs.seq ASC LIMIT 1",
            rusqlite::params![bot_id, routine_key, slot],
            |r| {
                Ok(AttachedBinding {
                    binding_id: r.get(0)?,
                    harness: r.get(1)?,
                    model: r.get(2)?,
                    auth_mode: r.get(3)?,
                    account_id: r.get(4)?,
                    account_provider: r.get(5)?,
                })
            },
        )
        .optional()?)
}

pub fn bot_route_step_selection_on_conn(
    conn: &Connection,
    bot_id: &str,
    routine_key: &str,
    slot: &str,
) -> Result<Option<BotAnswerSelection>, DbError> {
    let stored_id: Option<String> = conn
        .query_row(
            "SELECT bot_id FROM bots WHERE bot_id = ?1 OR slug = ?1 \
             ORDER BY bot_id = ?1 DESC LIMIT 1",
            [bot_id],
            |r| r.get(0),
        )
        .optional()?;
    let canonical_id = stored_id.as_deref().unwrap_or(bot_id);
    let binding = match route_step_binding_on_conn(conn, canonical_id, routine_key, slot)? {
        Some(binding) => Some(binding),
        None if !routine_key.is_empty() => {
            route_step_binding_on_conn(conn, canonical_id, "", slot)?
        }
        None => None,
    };
    binding
        .map(|binding| selection_from_binding(&binding))
        .transpose()
}

pub fn bot_answer_selection_on_conn(
    conn: &Connection,
    bot_id: &str,
    runtime_selection_fn: BotRuntimeSelectionFn,
) -> Result<BotAnswerSelection, DbError> {
    let stored_id: Option<String> = conn
        .query_row(
            "SELECT bot_id FROM bots WHERE bot_id = ?1 OR slug = ?1 \
             ORDER BY bot_id = ?1 DESC LIMIT 1",
            [bot_id],
            |r| r.get(0),
        )
        .optional()?;
    let canonical_id = stored_id.as_deref().unwrap_or(bot_id);
    let preference = bot_provider_preference_on_conn(conn, canonical_id)?.unwrap_or_default();
    let selection = match BotAnswerSelection::from_bot_model(preference) {
        Some(selection) => selection,
        None => match attached_binding_on_conn(conn, canonical_id)? {
            Some(binding) => selection_from_binding(&binding)?,
            None => return Ok(BotAnswerSelection::bot_default()),
        },
    };
    Ok(BotAnswerSelection {
        runtime_selection: runtime_selection_fn(conn, canonical_id)?,
        ..selection
    })
}

pub(crate) fn ensure_attached_binding_can_answer_on_conn(
    conn: &Connection,
    bot_id: &str,
) -> Result<(), DbError> {
    let binding_decides = match stored_provider_preference_on_conn(conn, bot_id)? {
        StoredProviderPreference::Valid(preference) => !has_bot_model(&preference),
        StoredProviderPreference::Missing => true,
        StoredProviderPreference::Corrupt => false,
    };
    if binding_decides && let Some(binding) = attached_binding_on_conn(conn, bot_id)? {
        selection_from_binding(&binding)?;
    }
    Ok(())
}

fn readable_answer_on_conn(
    conn: &Connection,
    bot_id: &str,
    runtime_selection_fn: BotRuntimeSelectionFn,
) -> Result<Option<BotAnswerSelection>, DbError> {
    match bot_answer_selection_on_conn(conn, bot_id, runtime_selection_fn) {
        Ok(selection) => Ok(Some(selection)),
        Err(DbError::Json(_)) => Ok(None),
        Err(DbError::Conflict { code, .. }) if is_binding_refusal(code) => Ok(None),
        Err(err) => Err(err),
    }
}

pub fn configured_runtime_on_conn(
    conn: &Connection,
    bot_id: &str,
    runtime_selection_fn: BotRuntimeSelectionFn,
) -> Result<Option<BotProviderPreference>, DbError> {
    let preference = bot_provider_preference_on_conn(conn, bot_id)?;
    if preference.as_ref().is_some_and(has_bot_model)
        || !table_exists_on_conn(conn, "provider_bindings")?
    {
        return Ok(preference);
    }
    Ok(readable_answer_on_conn(conn, bot_id, runtime_selection_fn)?
        .map(BotAnswerSelection::into_installed_preference))
}

pub struct AnswersBeforeWrite(BTreeMap<String, Option<BotAnswerSelection>>);

impl AnswersBeforeWrite {
    pub fn of_bots_on_binding(
        conn: &Connection,
        binding_id: &str,
        runtime_selection_fn: BotRuntimeSelectionFn,
    ) -> Result<Self, DbError> {
        let mut stmt =
            conn.prepare("SELECT bot_id FROM bots WHERE binding_id = ?1 AND state != 'archived'")?;
        let bot_ids = stmt
            .query_map([binding_id], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut answers = BTreeMap::new();
        for bot_id in bot_ids {
            let answer = readable_answer_on_conn(conn, &bot_id, runtime_selection_fn)?;
            answers.insert(bot_id, answer);
        }
        Ok(Self(answers))
    }

    fn of_bot(
        conn: &Connection,
        bot_id: &str,
        runtime_selection_fn: BotRuntimeSelectionFn,
    ) -> Result<Self, DbError> {
        let answer = readable_answer_on_conn(conn, bot_id, runtime_selection_fn)?;
        Ok(Self(BTreeMap::from([(bot_id.to_string(), answer)])))
    }

    pub fn changes(
        self,
        conn: &Connection,
        runtime_selection_fn: BotRuntimeSelectionFn,
    ) -> Result<Vec<BotAnswerChange>, DbError> {
        let mut changes = Vec::new();
        for (bot_id, before) in self.0 {
            if let Some(after) = readable_answer_on_conn(conn, &bot_id, runtime_selection_fn)?
                && before.as_ref() != Some(&after)
            {
                changes.push(BotAnswerChange {
                    bot_id,
                    before,
                    after,
                });
            }
        }
        Ok(changes)
    }
}

impl BotsDb<'_> {
    pub fn bot_route_step_selection(
        &self,
        bot_id: &str,
        routine_key: &str,
        slot: &str,
    ) -> Result<Option<BotAnswerSelection>, DbError> {
        self.with_conn(|conn| bot_route_step_selection_on_conn(conn, bot_id, routine_key, slot))
    }

    pub fn bot_answer_selection(&self, bot_id: &str) -> Result<BotAnswerSelection, DbError> {
        let f = self.deps.bot_runtime_selection;
        self.with_conn(|conn| bot_answer_selection_on_conn(conn, bot_id, f))
    }

    pub fn write_bot_binding_switch(
        &self,
        input: &BotBindingSwitch<'_>,
        mode: BindingWriteMode,
    ) -> Result<Vec<BotAnswerChange>, DbError> {
        let target_binding =
            validate_binding_switch_input(input.binding_id, input.expected_binding_generation)?;
        let bot = self.get_bot(input.bot_id)?;
        let bot_id = bot["botId"].as_str().unwrap_or(input.bot_id);
        let now = now_millis();
        let f = self.deps.bot_runtime_selection;
        let is_disabled = self.deps.is_provider_disabled;
        let read_disabled = self.deps.read_disabled_providers;
        self.with_conn(|conn| {
            mode.run(conn, |tx| {
                let answers = AnswersBeforeWrite::of_bot(tx, bot_id, f)?;
                switch_bot_binding_on_tx(
                    tx,
                    bot_id,
                    target_binding,
                    input.expected_binding_generation,
                    now,
                )?;
                if input.clear_bot_model {
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key IN ('bot_provider_pref:' || ?1, 'bot_pref:' || ?1)",
                        [bot_id],
                    )?;
                }
                ensure_attached_binding_can_answer_on_conn(tx, bot_id)?;
                ensure_bot_channel_bindings_allow_auth_on_conn(
                    tx,
                    self.data_dir(),
                    bot_id,
                    is_disabled,
                    read_disabled,
                )?;
                if let Some(actor) = input.write_mode_actor {
                    set_policy_flag_on_tx(
                        tx,
                        &format!("bot_write_mode_actor:{bot_id}"),
                        actor,
                        now,
                    )?;
                }
                answers.changes(tx, f)
            })
        })
    }
}
