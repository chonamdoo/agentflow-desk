#[cfg(unix)]
use desk_gpui::scenarios::work_panel_journey::run as main;

#[cfg(not(unix))]
fn main() {}
