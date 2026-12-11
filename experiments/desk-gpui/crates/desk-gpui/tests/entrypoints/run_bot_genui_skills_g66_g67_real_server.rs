#[cfg(unix)]
use desk_gpui::scenarios::bot_genui_skills_g66_g67_real_server::run as main;

#[cfg(not(unix))]
fn main() {}
