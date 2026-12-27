#[cfg(unix)]
use desk_gpui::scenarios::state_journey_real_server::run_skill_script_only as main;

#[cfg(not(unix))]
fn main() {}
