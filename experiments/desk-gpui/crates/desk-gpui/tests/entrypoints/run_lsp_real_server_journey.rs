#[cfg(unix)]
use desk_gpui::scenarios::lsp_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {
    panic!("the GPUI language server journey requires Unix")
}
