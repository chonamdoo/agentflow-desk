#[cfg(unix)]
use desk_gpui::scenarios::previous_problem_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
