#[cfg(unix)]
use desk_gpui::scenarios::diff_review_restore_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
