#[cfg(unix)]
use desk_gpui::scenarios::connection_status_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
