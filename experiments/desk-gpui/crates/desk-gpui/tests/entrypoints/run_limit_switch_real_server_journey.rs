#[cfg(unix)]
use desk_gpui::scenarios::limit_switch_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
