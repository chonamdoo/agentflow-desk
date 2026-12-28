#[cfg(unix)]
use desk_gpui::scenarios::usage_overlay_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
