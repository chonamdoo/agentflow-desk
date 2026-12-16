#[cfg(unix)]
use desk_gpui::scenarios::starter_issues_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
