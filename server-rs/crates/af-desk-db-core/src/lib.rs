#![forbid(unsafe_code)]

pub mod error;
pub mod handle;
pub mod models;
pub mod types;
pub mod validation;
pub mod work_item_record;

pub use error::DbError;
pub use handle::{
    BOT_TURN_LOGIN_PREFIX, BotProviderPreference, DbHandle, OwnerOnlyReason,
    StoredProviderPreference, add_column_if_missing, append_event_on_conn,
    append_serialized_event_on_conn, bot_flag_on_conn, check_secret_verdict, estop_epoch_on_conn,
    has_table, inspect_text_clean, is_known_provider_id, new_uuid, normalize_provider_id,
    normalize_started_by_value, now_iso, now_millis, sha256_lower_hex,
    stored_provider_preference_on_conn, table_columns, table_exists_on_conn, with_write_tx,
};
pub use models::*;
pub use rusqlite;
pub use types::{BotConversationResumeLease, BotMessagePhase, BotResumeRotation};
pub use validation::{
    MAX_CONCURRENT_JOBS_CAP, MAX_PAGE_LIMIT, build_utf8_safe_snippet, clamp_page_limit,
    truncate_preview_ellipsis, truncate_utf8_bytes, truncate_utf8_chars, validate_calendar_date,
    validate_clock_time, validate_schedule_payload_dates, validate_strict_datetime,
};
pub use work_item_record::{
    SessionWorkItemRecord, WORK_ITEM_STATUS_BLOCKED, WORK_ITEM_STATUS_DROPPED_BY_USER,
    WORK_ITEM_STATUS_IN_PROGRESS, WORK_ITEM_STATUS_OPEN, WORK_ITEM_STATUS_VERIFIED_DONE,
    default_work_item_revision, is_terminal_work_item_status,
};
