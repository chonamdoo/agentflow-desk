#[cfg(unix)]
use desk_gpui::scenarios::af_start_nav_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
