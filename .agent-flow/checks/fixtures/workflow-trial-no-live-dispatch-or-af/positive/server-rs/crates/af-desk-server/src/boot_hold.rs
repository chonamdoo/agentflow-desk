use crate::phone_send::is_phone_send_path;

pub fn is_boot_hold_blocked() -> bool {
    is_phone_send_path()
}
