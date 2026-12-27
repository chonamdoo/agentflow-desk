use af_desk_db_core::DbError;

pub use af_desk_db_bots::workflow_routine_webhook::*;

use crate::channel_tickets::{
    RecordSignedWebhookDeliveryInput, record_signed_webhook_delivery_for_scope_on_tx,
};
use crate::migrate::DeskDb;

#[derive(Debug, Clone)]
pub struct WebhookDeliveryWakeInput<'a> {
    pub delivery: RecordSignedWebhookDeliveryInput<'a>,
    pub bot_id: &'a str,
    pub payload_json: &'a str,
    pub taint_level: i64,
    pub authority_ceiling: i64,
    pub now_ms: i64,
}

pub trait WebhookBotWakeStore {
    fn record_signed_webhook_delivery_and_enqueue_wake(
        &self,
        input: WebhookDeliveryWakeInput<'_>,
    ) -> Result<WebhookBotWakeEnqueueOutcome, DbError>;

    fn claim_pending_webhook_bot_wakes(
        &self,
        input: &ClaimPendingWebhookBotWakesInput,
    ) -> Result<Vec<WebhookBotWakeJobRecord>, DbError>;

    fn complete_webhook_bot_wake(
        &self,
        input: &CompleteWebhookBotWakeInput,
    ) -> Result<WebhookBotWakeJobRecord, DbError>;

    fn fail_webhook_bot_wake(
        &self,
        input: &FailWebhookBotWakeInput,
    ) -> Result<WebhookBotWakeJobRecord, DbError>;

    fn list_recoverable_webhook_bot_wakes(
        &self,
        stale_before_ms: i64,
        limit: usize,
    ) -> Result<Vec<WebhookBotWakeJobRecord>, DbError>;
}

impl BotWorkflowModelHandoffStore for DeskDb {
    fn claim_workflow_model_handoff(
        &self,
        input: &ClaimWorkflowModelHandoffInput,
    ) -> Result<ClaimedWorkflowModelHandoff, DbError> {
        self.bots().claim_workflow_model_handoff(input)
    }

    fn finish_workflow_model_handoff(
        &self,
        input: &FinishWorkflowModelHandoffInput,
    ) -> Result<FinishWorkflowModelHandoffOutcome, DbError> {
        self.bots().finish_workflow_model_handoff(input)
    }

    fn fail_workflow_model_handoff(
        &self,
        input: &FailWorkflowModelHandoffInput,
    ) -> Result<WorkflowModelHandoffClaimRecord, DbError> {
        self.bots().fail_workflow_model_handoff(input)
    }

    fn list_recoverable_workflow_model_handoffs(
        &self,
        stale_before_ms: Option<i64>,
        limit: usize,
    ) -> Result<Vec<WorkflowModelHandoffClaimRecord>, DbError> {
        self.bots()
            .list_recoverable_workflow_model_handoffs(stale_before_ms, limit)
    }
}

impl BotWorkflowTriggerDedupStore for DeskDb {
    fn try_claim_workflow_trigger_firing(
        &self,
        input: &ClaimWorkflowTriggerInput,
    ) -> Result<WorkflowTriggerClaimOutcome, DbError> {
        self.bots().try_claim_workflow_trigger_firing(input)
    }
}

impl RoutineWakeCursorStore for DeskDb {
    fn load_or_init_routine_wake_cursor(
        &self,
        bot_id: &str,
        routine_id: &str,
        schedule_version: i64,
        enabled: bool,
        now_ms: i64,
    ) -> Result<RoutineWakeCursorRecord, DbError> {
        self.bots().load_or_init_routine_wake_cursor(
            bot_id,
            routine_id,
            schedule_version,
            enabled,
            now_ms,
        )
    }

    fn load_or_resume_active_routine_cursor(
        &self,
        bot_id: &str,
        routine_id: &str,
        schedule_version: i64,
        initial_since_ms: i64,
        now_ms: i64,
    ) -> Result<RoutineWakeCursorRecord, DbError> {
        self.bots().load_or_resume_active_routine_cursor(
            bot_id,
            routine_id,
            schedule_version,
            initial_since_ms,
            now_ms,
        )
    }

    fn claim_routine_wake_slot(
        &self,
        input: &ClaimRoutineWakeSlotInput,
    ) -> Result<RoutineWakeClaimOutcome, DbError> {
        self.bots().claim_routine_wake_slot(input)
    }

    fn advance_routine_cursor_evaluated_through(
        &self,
        bot_id: &str,
        routine_id: &str,
        schedule_version: i64,
        evaluated_through_ms: i64,
    ) -> Result<bool, DbError> {
        self.bots().advance_routine_cursor_evaluated_through(
            bot_id,
            routine_id,
            schedule_version,
            evaluated_through_ms,
        )
    }
}

impl WebhookBotWakeStore for DeskDb {
    fn record_signed_webhook_delivery_and_enqueue_wake(
        &self,
        input: WebhookDeliveryWakeInput<'_>,
    ) -> Result<WebhookBotWakeEnqueueOutcome, DbError> {
        let reported_delivery_id = input
            .delivery
            .explicit_delivery_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(input.delivery.envelope_digest);
        let delivery = input.delivery;
        let req = WebhookWakeRequest {
            provider: delivery.provider,
            connector_id: delivery.connector_id,
            reported_delivery_id,
            bot_id: input.bot_id,
            payload_json: input.payload_json,
            taint_level: input.taint_level,
            authority_ceiling: input.authority_ceiling,
            now_ms: input.now_ms,
        };
        self.bots()
            .record_signed_webhook_delivery_and_enqueue_wake_with(req, |tx, dedup_scope, now_ms| {
                record_signed_webhook_delivery_for_scope_on_tx(tx, delivery, dedup_scope, now_ms)
            })
    }

    fn claim_pending_webhook_bot_wakes(
        &self,
        input: &ClaimPendingWebhookBotWakesInput,
    ) -> Result<Vec<WebhookBotWakeJobRecord>, DbError> {
        self.bots().claim_pending_webhook_bot_wakes(input)
    }

    fn complete_webhook_bot_wake(
        &self,
        input: &CompleteWebhookBotWakeInput,
    ) -> Result<WebhookBotWakeJobRecord, DbError> {
        self.bots().complete_webhook_bot_wake(input)
    }

    fn fail_webhook_bot_wake(
        &self,
        input: &FailWebhookBotWakeInput,
    ) -> Result<WebhookBotWakeJobRecord, DbError> {
        self.bots().fail_webhook_bot_wake(input)
    }

    fn list_recoverable_webhook_bot_wakes(
        &self,
        stale_before_ms: i64,
        limit: usize,
    ) -> Result<Vec<WebhookBotWakeJobRecord>, DbError> {
        self.bots()
            .list_recoverable_webhook_bot_wakes(stale_before_ms, limit)
    }
}
