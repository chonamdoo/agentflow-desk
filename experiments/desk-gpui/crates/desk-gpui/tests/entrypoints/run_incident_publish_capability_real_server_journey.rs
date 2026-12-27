#[cfg(unix)]
use desk_gpui::scenarios::incident_publish_capability_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
