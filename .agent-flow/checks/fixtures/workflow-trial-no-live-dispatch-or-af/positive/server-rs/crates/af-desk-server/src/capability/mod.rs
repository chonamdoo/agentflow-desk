use crate::phone_send::is_phone_send_path;

pub fn is_enabled() -> bool {
    is_phone_send_path()
}
