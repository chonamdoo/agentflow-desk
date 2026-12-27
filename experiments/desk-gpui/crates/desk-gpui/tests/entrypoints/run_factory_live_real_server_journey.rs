#[cfg(unix)]
use desk_gpui::scenarios::factory_live_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
