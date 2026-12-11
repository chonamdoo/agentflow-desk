#[cfg(unix)]
use desk_gpui::scenarios::genui_thread_g57_real_server::run as main;

#[cfg(not(unix))]
fn main() {}
