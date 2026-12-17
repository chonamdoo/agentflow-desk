#[cfg(unix)]
use desk_gpui::scenarios::c22_subagent_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
