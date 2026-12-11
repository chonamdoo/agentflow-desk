#[cfg(unix)]
use desk_gpui::scenarios::bot_write_scope_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
