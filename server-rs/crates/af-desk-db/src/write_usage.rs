use rusqlite::Connection;

pub use af_desk_db_usage::write_usage::*;

use crate::migrate::{DbError, DeskDb};

const ACCOUNT_OBSERVATION_SOURCE: &str = "synthetic";

pub fn record_turn_usage_and_limits_on_conn(
    tx: &Connection,
    usage: Option<RecordTurnUsageInput>,
    codex_cumulative: Option<CodexCumulativeContext>,
    limits: &[RecordRateLimitWindowInput],
) -> Result<(), DbError> {
    record_turn_usage_and_limits_with_source_on_conn(
        tx,
        usage,
        codex_cumulative,
        limits,
        ACCOUNT_OBSERVATION_SOURCE,
    )
}

pub fn record_turn_usage_and_limits_scoped_on_conn(
    tx: &Connection,
    scope: &RateLimitWriteScope,
    usage: Option<RecordTurnUsageInput>,
    codex_cumulative: Option<CodexCumulativeContext>,
    limits: &[RecordRateLimitWindowInput],
) -> Result<(), DbError> {
    record_turn_usage_and_limits_scoped_with_source_on_conn(
        tx,
        scope,
        usage,
        codex_cumulative,
        limits,
        ACCOUNT_OBSERVATION_SOURCE,
    )
}

impl DeskDb {
    pub fn session_usage_attribution(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionUsageAttribution>, DbError> {
        self.handle.session_usage_attribution(session_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn record_turn_usage(&self, input: RecordTurnUsageInput) -> Result<(), DbError> {
        self.handle.record_turn_usage(input)
    }

    pub fn upsert_rate_limit_window(
        &self,
        input: RecordRateLimitWindowInput,
    ) -> Result<(), DbError> {
        self.handle
            .upsert_rate_limit_window_with_source(input, ACCOUNT_OBSERVATION_SOURCE)
    }

    pub fn upsert_rate_limit_window_scoped(
        &self,
        scope: &RateLimitWriteScope,
        input: RecordRateLimitWindowInput,
    ) -> Result<bool, DbError> {
        self.handle.upsert_rate_limit_window_scoped_with_source(
            scope,
            input,
            ACCOUNT_OBSERVATION_SOURCE,
        )
    }

    pub fn discard_account_quota(&self, account: &str, generation: i64) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            crate::multi_account::retire_rate_limit_windows_on_tx(
                tx,
                account,
                Some(generation.saturating_add(1)),
                "identity_changed",
            )?;
            Ok(())
        })
    }

    pub fn begin_quota_probe(&self, provider: &str, account: &str) -> Result<i64, DbError> {
        self.handle.begin_quota_probe(provider, account)
    }

    pub fn apply_quota_probe(
        &self,
        provider: &str,
        account: &str,
        generation: i64,
        started: &str,
        limits: Vec<RecordRateLimitWindowInput>,
    ) -> Result<bool, DbError> {
        self.handle.apply_quota_probe_with_source(
            provider,
            account,
            generation,
            started,
            limits,
            ACCOUNT_OBSERVATION_SOURCE,
        )
    }

    pub fn apply_quota_probe_scoped(
        &self,
        provider: &str,
        scope: &RateLimitWriteScope,
        probe_generation: i64,
        started: &str,
        limits: Vec<RecordRateLimitWindowInput>,
    ) -> Result<bool, DbError> {
        self.handle.apply_quota_probe_scoped_with_source(
            provider,
            scope,
            probe_generation,
            started,
            limits,
            ACCOUNT_OBSERVATION_SOURCE,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn record_turn_usage_and_limits(
        &self,
        usage: Option<RecordTurnUsageInput>,
        codex_cumulative: Option<CodexCumulativeContext>,
        limits: Vec<RecordRateLimitWindowInput>,
    ) -> Result<(), DbError> {
        self.handle.record_turn_usage_and_limits_with_source(
            usage,
            codex_cumulative,
            limits,
            ACCOUNT_OBSERVATION_SOURCE,
        )
    }
}
