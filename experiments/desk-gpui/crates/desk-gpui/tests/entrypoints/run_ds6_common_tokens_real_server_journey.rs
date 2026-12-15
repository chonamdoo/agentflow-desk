#[cfg(unix)]
use desk_gpui::scenarios::ds6_common_tokens_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
