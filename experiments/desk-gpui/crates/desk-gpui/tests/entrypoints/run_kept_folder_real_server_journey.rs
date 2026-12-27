#[cfg(unix)]
use desk_gpui::scenarios::kept_folder_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
