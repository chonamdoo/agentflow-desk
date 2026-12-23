#[cfg(unix)]
use desk_gpui::scenarios::incident_actions_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
