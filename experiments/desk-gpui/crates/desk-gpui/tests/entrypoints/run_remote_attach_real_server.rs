#[cfg(unix)]
use desk_gpui::scenarios::remote_attach_real_server::run as main;

#[cfg(not(unix))]
fn main() {}
