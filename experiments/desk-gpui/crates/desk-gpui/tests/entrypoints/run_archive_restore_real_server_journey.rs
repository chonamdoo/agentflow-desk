#[cfg(unix)]
use desk_gpui::scenarios::archive_restore_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
