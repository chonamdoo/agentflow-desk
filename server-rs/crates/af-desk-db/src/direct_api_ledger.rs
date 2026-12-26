pub use af_desk_db_usage::direct_api_ledger::*;

use af_desk_db_core::{DbError, DbHandle};

use crate::migrate::DeskDb;

impl DirectApiCallLedger for DeskDb {
    fn compute_direct_api_charge_micro_usd(
        usage: &DirectApiTokenUsage,
        rates: &DirectApiTokenRates,
    ) -> Result<i64, DbError> {
        <DbHandle as DirectApiCallLedger>::compute_direct_api_charge_micro_usd(usage, rates)
    }

    fn reserve_direct_api_call(
        &self,
        request: &DirectApiReservation,
    ) -> Result<DirectApiReserveOutcome, DbError> {
        self.handle.reserve_direct_api_call(request)
    }

    fn settle_direct_api_call(
        &self,
        id: &DirectApiCallId,
        settlement: &DirectApiSettlement,
    ) -> Result<DirectApiSettleOutcome, DbError> {
        self.handle.settle_direct_api_call(id, settlement)
    }

    fn release_direct_api_call(
        &self,
        id: &DirectApiCallId,
        reason: DirectApiReleaseReason,
    ) -> Result<DirectApiCallRecord, DbError> {
        self.handle.release_direct_api_call(id, reason)
    }

    fn mark_direct_api_call_unknown(
        &self,
        id: &DirectApiCallId,
    ) -> Result<DirectApiCallRecord, DbError> {
        self.handle.mark_direct_api_call_unknown(id)
    }

    fn reconcile_direct_api_calls_on_boot(&self) -> Result<usize, DbError> {
        self.handle.reconcile_direct_api_calls_on_boot()
    }

    fn direct_api_call(
        &self,
        id: &DirectApiCallId,
    ) -> Result<Option<DirectApiCallRecord>, DbError> {
        self.handle.direct_api_call(id)
    }

    fn direct_api_budget(&self, bot_id: &str) -> Result<DirectApiBudgetSnapshot, DbError> {
        self.handle.direct_api_budget(bot_id)
    }

    fn set_direct_api_budget(
        &self,
        bot_id: &str,
        cap_micro_usd: i64,
        active: bool,
        expected_revision: i64,
    ) -> Result<DirectApiBudgetSnapshot, DbError> {
        self.handle
            .set_direct_api_budget(bot_id, cap_micro_usd, active, expected_revision)
    }
}
