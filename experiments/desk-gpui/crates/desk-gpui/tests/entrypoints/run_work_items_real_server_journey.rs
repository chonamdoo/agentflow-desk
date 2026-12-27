#[cfg(all(unix, feature = "gallery-observe"))]
use desk_gpui::scenarios::work_items_real_server_journey::run as main;

#[cfg(not(all(unix, feature = "gallery-observe")))]
fn main() {}
