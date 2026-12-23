#[cfg(unix)]
use desk_gpui::scenarios::bot_page_revoke_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
