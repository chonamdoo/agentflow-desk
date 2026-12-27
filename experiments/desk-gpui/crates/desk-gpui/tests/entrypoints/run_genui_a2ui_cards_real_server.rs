#[cfg(unix)]
use desk_gpui::scenarios::genui_a2ui_cards_real_server::run as main;

#[cfg(not(unix))]
fn main() {}
