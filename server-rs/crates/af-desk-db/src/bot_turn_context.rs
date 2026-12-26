use af_desk_db_core::DbError;
use serde_json::Value;

pub use af_desk_db_bots::bot_turn_context::*;

use crate::memory_scope::{
    MemoryNoteCandidate, PreparedMemoryNote, PriorInstructionUnit, StructuredMemoryDeduper,
};
use crate::migrate::DeskDb;

pub(crate) struct MemoryDeduperAdapter {
    inner: StructuredMemoryDeduper,
    pending: Option<PreparedMemoryNote>,
}

impl MemoryDeduperAdapter {
    pub(crate) fn new(prior_units: &[PriorInstructionUnit]) -> Self {
        Self {
            inner: StructuredMemoryDeduper::new(prior_units),
            pending: None,
        }
    }
}

impl af_desk_db_bots::BotMemoryDeduper for MemoryDeduperAdapter {
    fn prepare_note(
        &mut self,
        c: &af_desk_db_bots::BotMemoryNoteRef<'_>,
    ) -> Option<af_desk_db_bots::PreparedBotMemoryNote> {
        let prepared = self.inner.prepare_note(&MemoryNoteCandidate {
            bot_id: c.bot_id,
            note_id: c.note_id,
            rev: c.rev,
            title: c.title,
            body: c.body,
            body_sha256: c.body_sha256,
            provenance: c.provenance,
            source_ref: c.source_ref,
            scope_ref: c.scope_ref,
        })?;
        let out = af_desk_db_bots::PreparedBotMemoryNote {
            title: prepared.title.clone(),
            body: prepared.body.clone(),
        };
        self.pending = Some(prepared);
        Some(out)
    }

    fn accept_note(&mut self, _note: &af_desk_db_bots::PreparedBotMemoryNote) {
        if let Some(prepared) = self.pending.take() {
            self.inner.accept_note(&prepared);
        }
    }
}

impl DeskDb {
    pub fn direct_bot_memory(
        &self,
        bot_id: &str,
        project: Option<(&str, &std::path::Path)>,
        prior_units: &[PriorInstructionUnit],
    ) -> Result<Option<DirectBotMemoryPack>, DbError> {
        let mut deduper = MemoryDeduperAdapter::new(prior_units);
        self.bots().direct_bot_memory(bot_id, project, &mut deduper)
    }

    pub fn prepare_bot_turn_context(&self, bot_id: &str, input: &Value) -> Result<Value, DbError> {
        let mut deduper = MemoryDeduperAdapter::new(&[]);
        self.bots()
            .prepare_bot_turn_context(bot_id, input, &mut deduper)
    }

    pub fn list_bot_turn_contexts(
        &self,
        bot_id: &str,
        turn_key: Option<&str>,
    ) -> Result<Vec<Value>, DbError> {
        self.bots().list_bot_turn_contexts(bot_id, turn_key)
    }

    pub fn validate_turn_observation_generation(
        &self,
        bot_id: &str,
        binding_generation: i64,
        policy_epoch: i64,
        in_flight_call_id: Option<&str>,
    ) -> Result<Value, DbError> {
        self.bots().validate_turn_observation_generation(
            bot_id,
            binding_generation,
            policy_epoch,
            in_flight_call_id,
        )
    }
}
