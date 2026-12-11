#[cfg(unix)]
use desk_gpui::scenarios::search_reports_layout::run as main;

#[cfg(not(unix))]
fn main() {}
