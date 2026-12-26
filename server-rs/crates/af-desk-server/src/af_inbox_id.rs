use crate::http_primitives::AF_INBOX_ID_PREFIX;

pub const AF_INBOX_FRAME_DB_LIMIT: usize = 500;

pub fn is_af_inbox_id(id: &str) -> bool {
    id.starts_with(AF_INBOX_ID_PREFIX)
}
