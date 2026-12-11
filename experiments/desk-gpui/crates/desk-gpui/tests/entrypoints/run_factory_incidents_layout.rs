#[cfg(unix)]
use desk_gpui::scenarios::factory_incidents_layout::run as main;

#[cfg(not(unix))]
fn main() {}
