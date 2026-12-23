#[cfg(unix)]
use desk_gpui::scenarios::keep_work_on_close_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
