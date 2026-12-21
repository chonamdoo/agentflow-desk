#[cfg(unix)]
use desk_gpui::scenarios::model_defaults_source_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
