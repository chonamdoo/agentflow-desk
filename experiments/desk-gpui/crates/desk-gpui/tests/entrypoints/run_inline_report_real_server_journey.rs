#[cfg(unix)]
use desk_gpui::scenarios::inline_report_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
