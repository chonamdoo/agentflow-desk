#[cfg(all(unix, feature = "gallery-observe"))]
use desk_gpui::scenarios::file_read_boundary_real_server_journey::run as main;

#[cfg(not(all(unix, feature = "gallery-observe")))]
fn main() {
    panic!("file_read_boundary_real_server_journey requires unix and gallery-observe")
}
