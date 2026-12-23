#[cfg(unix)]
use desk_gpui::scenarios::add_project_keyboard_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
