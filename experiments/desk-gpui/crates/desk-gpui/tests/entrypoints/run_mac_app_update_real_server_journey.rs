#[cfg(unix)]
use desk_gpui::scenarios::mac_app_update_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
