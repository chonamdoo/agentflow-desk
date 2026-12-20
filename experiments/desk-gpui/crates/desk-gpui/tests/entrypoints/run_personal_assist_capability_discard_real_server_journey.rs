#[cfg(unix)]
use desk_gpui::scenarios::personal_assist_capability_discard_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
