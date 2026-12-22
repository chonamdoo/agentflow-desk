#[cfg(unix)]
use desk_gpui::scenarios::changed_files_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {
    panic!("the changed files journey requires Unix")
}
