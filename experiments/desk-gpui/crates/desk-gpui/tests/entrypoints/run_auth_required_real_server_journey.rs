#[cfg(unix)]
use desk_gpui::scenarios::auth_required_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
