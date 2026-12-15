#[cfg(unix)]
use desk_gpui::scenarios::c58_context_compaction_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
