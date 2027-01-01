pub use af_desk_db_bots::bot_restart_continue::{
    BOOT_RECONCILE_FAILURE_CONTENT, BotRestartContinue, BotRestartContinueCheck,
    BotRestartContinueReason, BotRestartKind, ClaimedBotMessage, ClaimedRoutineRun,
    EXTERNAL_EFFECT_REASON, EXTERNAL_MCP_ATTACHED_EVENT_TYPE, MAX_BOT_RESTART_STARTS,
    ORPHANED_ON_BOOT_REASON, RoutineBootResolution, TURN_CANCELLED_REASON,
    USER_STOP_FAILURE_CONTENT, close_all_pending_on_conn, close_pending_for_bot_on_conn,
    close_pending_for_conversation_on_conn, close_pending_for_project_on_conn,
    close_pending_for_routine_on_conn, external_mcp_attached_event, has_external_effect_on_conn,
    is_external_mcp_attached_event, preserve_external_mcp_markers,
    tool_events_have_mutating_external_mcp,
};
use af_desk_db_core::{DbError, now_millis, with_write_tx};
use af_desk_db_sessions::session_cli_processes::{
    PREVIOUS_CLI_UNVERIFIED_CODE, ensure_no_unverified_cli_process_for_prefix_on_conn,
};

use crate::migrate::DeskDb;

fn check_prefix_clear(
    conn: &rusqlite::Connection,
    session_id: &str,
    prefix: &str,
) -> Result<bool, DbError> {
    match ensure_no_unverified_cli_process_for_prefix_on_conn(conn, session_id, prefix) {
        Ok(()) => Ok(true),
        Err(DbError::Conflict { code, .. }) if code == PREVIOUS_CLI_UNVERIFIED_CODE => Ok(false),
        Err(err) => Err(err),
    }
}

impl DeskDb {
    pub fn next_bot_restart_continue_except(
        &self,
        skipped: &[(String, String)],
    ) -> Result<Option<BotRestartContinue>, DbError> {
        self.with_conn(|conn| {
            af_desk_db_bots::bot_restart_continue::next_bot_restart_continue_except_on_conn(
                conn, skipped,
            )
        })
    }

    pub fn check_bot_restart_continue(
        &self,
        kind: BotRestartKind,
        cut_id: &str,
    ) -> Result<BotRestartContinueCheck, DbError> {
        self.with_conn(|conn| {
            af_desk_db_bots::bot_restart_continue::check_bot_restart_continue_on_conn(
                conn,
                kind,
                cut_id,
                check_prefix_clear,
            )
        })
    }

    pub fn close_bot_restart_continue(
        &self,
        kind: BotRestartKind,
        cut_id: &str,
        reason: BotRestartContinueReason,
    ) -> Result<bool, DbError> {
        let get_inbox = self.bots().deps.get_inbox_item;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                af_desk_db_bots::bot_restart_continue::close_pending_item_with_notice_on_conn(
                    tx,
                    kind,
                    cut_id,
                    reason,
                    Some(get_inbox),
                )
            })
        })
    }

    pub fn close_all_bot_restart_continues(
        &self,
        reason: BotRestartContinueReason,
    ) -> Result<usize, DbError> {
        let get_inbox = self.bots().deps.get_inbox_item;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                af_desk_db_bots::bot_restart_continue::close_all_pending_with_notice_on_conn(
                    tx,
                    reason,
                    Some(get_inbox),
                )
            })
        })
    }

    pub fn claim_bot_message_continue(
        &self,
        cut_id: &str,
        placeholder: &str,
    ) -> Result<ClaimedBotMessage, DbError> {
        self.with_conn(|conn| {
            af_desk_db_bots::bot_restart_continue::claim_bot_message_continue_on_conn(
                conn,
                cut_id,
                placeholder,
                check_prefix_clear,
            )
        })
    }

    pub fn claim_routine_run_continue(&self, cut_id: &str) -> Result<ClaimedRoutineRun, DbError> {
        self.with_conn(|conn| {
            af_desk_db_bots::bot_restart_continue::claim_routine_run_continue_on_conn(
                conn,
                cut_id,
                check_prefix_clear,
            )
        })
    }

    pub fn save_bot_turn_resume_meta(
        &self,
        message_id: &str,
        meta: &serde_json::Value,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                af_desk_db_bots::bot_restart_continue::save_bot_turn_resume_meta_on_conn(
                    tx, message_id, meta,
                )
            })
        })
    }

    pub fn load_bot_turn_resume_meta(
        &self,
        message_id: &str,
    ) -> Result<Option<serde_json::Value>, DbError> {
        self.with_conn(|conn| {
            af_desk_db_bots::bot_restart_continue::load_bot_turn_resume_meta_on_conn(
                conn, message_id,
            )
        })
    }

    pub fn delete_bot_turn_resume_meta(&self, message_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                af_desk_db_bots::bot_restart_continue::delete_bot_turn_resume_meta_on_conn(
                    tx, message_id,
                )
            })
        })
    }

    pub fn merge_tool_events_into_cancelled_bot_message(
        &self,
        message_id: &str,
        tool_events: &[serde_json::Value],
    ) -> Result<bool, DbError> {
        let spill = self.bots().deps.spill_oversized_tool_events;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                af_desk_db_bots::bot_restart_continue::merge_tool_events_into_cancelled_bot_message_on_conn(
                    tx,
                    message_id,
                    tool_events,
                    spill,
                )
            })
        })
    }

    pub fn stop_open_bot_conversation_turns(
        &self,
        bot_id: &str,
        conversation_id: &str,
    ) -> Result<usize, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                af_desk_db_bots::bot_restart_continue::stop_open_bot_conversation_turns_on_conn(
                    tx,
                    bot_id,
                    conversation_id,
                    now_millis(),
                )
            })
        })
    }

    pub fn record_bot_message_external_mcp_attached(
        &self,
        message_id: &str,
        server_names: &[String],
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                af_desk_db_bots::bot_restart_continue::record_bot_message_external_mcp_attached_on_conn(
                    tx,
                    message_id,
                    server_names,
                )
            })
        })
    }

    pub fn reconcile_orphaned_bot_messages_on_boot_with_restart_policy(
        &self,
        restart_enabled: bool,
    ) -> Result<usize, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                af_desk_db_bots::bot_restart_continue::reconcile_open_bot_messages_with_restart_on_conn(
                    tx,
                    restart_enabled,
                )
            })
        })
    }

    pub fn linked_routine_assistant_message_target(
        &self,
        bot_id: &str,
        routine_id: &str,
        run_id: &str,
    ) -> Result<Option<(String, String)>, DbError> {
        self.with_conn(|conn| {
            Ok(
                af_desk_db_bots::bot_restart_continue::linked_routine_message_on_conn(
                    conn, bot_id, routine_id, run_id,
                )?
                .map(|msg| (msg.conversation_id, msg.message_id)),
            )
        })
    }
}
