#[cfg(unix)]
use desk_gpui::scenarios::room_name_edit_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
