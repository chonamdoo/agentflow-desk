#![forbid(unsafe_code)]

pub mod error;
pub mod handle;
pub mod models;
pub mod qa;
pub mod search_index;
pub mod send_payload;
pub mod settings_rules;
pub mod team_budget;
pub mod types;
pub mod validation;
pub mod work_item_record;

pub use error::DbError;
pub use handle::{
    BOT_TURN_LOGIN_PREFIX, BotProviderPreference, DEFAULT_READ_POOL_SIZE, DbHandle,
    MAINTENANCE_BATCH_ROWS, OwnerOnlyReason, PROJECT_SELECT, ProtectedLoginDirs, QaArtifactInput,
    ReadConnGuard, SKILL_SCRIPT_ACTION_PREFIX, StoredProviderPreference, add_column_if_missing,
    allowed_projects_param, append_event_on_conn, append_serialized_event_on_conn,
    bot_flag_on_conn, bot_in_allowed_projects, check_secret_verdict, ct_eq_hex_64,
    ensure_bot_exec_host_local_ready_on_conn, estop_epoch_on_conn, get_project_on_conn, has_table,
    in_allowed_projects, inbox_in_allowed_projects, inspect_text_clean,
    is_bot_conversation_unavailable_on_conn, is_estop_on_conn, is_known_provider_id,
    is_skill_script_action, listed_in_param, millis_to_iso_utc, new_uuid, normalize_provider_id,
    normalize_started_by_value, now_iso, now_millis, parse_json_opt,
    resolve_default_bot_conversation_id_on_conn, row_or_session_in_allowed_projects,
    row_or_session_project, row_to_project, session_in_allowed_projects, set_policy_flag_on_tx,
    sha256_lower_hex, stored_provider_preference_on_conn, table_columns, table_exists_on_conn,
    with_write_tx,
};
pub use models::*;
pub use qa::{
    QA_ATTEMPT_COLS, ScopedQaQueryStats, get_qa_attempt_on_conn, is_valid_qa_commit_sha,
    is_valid_sha256_hex, load_qa_artifacts_grouped, normalize_qa_verdict, row_to_qa_attempt_json,
    validate_qa_attempt_number, validate_qa_platform,
};
pub use rusqlite;
pub use search_index::{
    ITEM_SEARCH_BACKFILL_BATCH_ROWS, ITEM_SEARCH_BACKFILL_MAX_CHARS,
    ITEM_SEARCH_SCOPED_FTS_PROBE_LIMIT, ItemSearchBackfillOutcome, ItemSearchBackfillState,
    MAX_QUERY_BIGRAMS, MAX_QUERY_TRIGRAMS, MAX_SEARCH_ROWID, SearchIndexKind,
    build_bigram_match_expr, build_trigram_match_expr, delete_bigram_row_on_conn,
    encode_bigram_doc, encode_bigram_key, encode_trigram_doc, has_bigram_index_on_conn,
    has_trigram_index_on_conn, read_bigram_backfill_state_on_conn, replace_bigram_row_on_conn,
    to_inverted_search_rowid,
};
pub use settings_rules::{
    IDLE_COMPACTION_DEFAULT_MIN_USED_PERCENT, IDLE_COMPACTION_MIN_USED_PERCENT_CEILING,
    IDLE_COMPACTION_MIN_USED_PERCENT_FLOOR, direct_api_fixed_host,
    effective_idle_compaction_fields, is_map_delete_container, is_unattended_started_by,
    normalize_autonomy_level, normalize_idle_compaction_fields, settle_idle_compaction_fields,
    validate_completion_checks_setting, validate_idle_compaction_patch,
};
pub use types::{
    BotConversationResumeLease, BotMessagePhase, BotResumeRotation, BotRuntimeSelection,
    DirectApiSelection, LimitNotificationReason, LimitPolicyAccess, LimitReservationTargetMode,
    LimitResumeMode, LimitResumeReason, MATERIAL_REF_KEY, MaterialRef, UsageInitiatorKind,
};
pub use validation::{
    MAX_CONCURRENT_JOBS_CAP, MAX_PAGE_LIMIT, build_utf8_safe_snippet, clamp_page_limit,
    truncate_preview_ellipsis, truncate_utf8_bytes, truncate_utf8_chars, validate_calendar_date,
    validate_clock_time, validate_schedule_payload_dates, validate_strict_datetime,
};
pub use work_item_record::{
    SessionWorkItemDoneReport, SessionWorkItemRecord, WORK_ITEM_STATUS_BLOCKED,
    WORK_ITEM_STATUS_DROPPED_BY_USER, WORK_ITEM_STATUS_IN_PROGRESS, WORK_ITEM_STATUS_OPEN,
    WORK_ITEM_STATUS_VERIFIED_DONE, is_terminal_work_item_status,
};
