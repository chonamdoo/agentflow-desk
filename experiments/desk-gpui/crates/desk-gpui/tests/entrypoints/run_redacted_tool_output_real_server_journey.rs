#[cfg(unix)]
use desk_gpui::scenarios::redacted_tool_output_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
