#[cfg(unix)]
use desk_gpui::scenarios::nara_wave3_real_server_journey::run as main;
#[cfg(not(unix))]
fn main() {}
