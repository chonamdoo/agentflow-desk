#[cfg(unix)]
use desk_gpui::scenarios::tool_approval_redaction_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
