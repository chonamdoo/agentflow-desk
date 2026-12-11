#[cfg(unix)]
use desk_gpui::scenarios::mobile_pairing_layout::run as main;

#[cfg(not(unix))]
fn main() {}
