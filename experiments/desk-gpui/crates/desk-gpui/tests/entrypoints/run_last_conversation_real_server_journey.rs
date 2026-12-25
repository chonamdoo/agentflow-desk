#[cfg(unix)]
use desk_gpui::scenarios::last_conversation_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
