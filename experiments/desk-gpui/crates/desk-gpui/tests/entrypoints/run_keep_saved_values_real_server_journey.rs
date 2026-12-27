#[cfg(unix)]
use desk_gpui::scenarios::keep_saved_values_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
