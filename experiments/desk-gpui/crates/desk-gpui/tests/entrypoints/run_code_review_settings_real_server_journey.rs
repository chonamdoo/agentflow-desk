#[cfg(unix)]
use desk_gpui::scenarios::code_review_settings_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
