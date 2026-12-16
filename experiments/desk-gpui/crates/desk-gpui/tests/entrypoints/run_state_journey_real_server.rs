#[cfg(unix)]
use desk_gpui::scenarios::state_journey_real_server::run as main;

#[cfg(not(unix))]
fn main() {}
