#[cfg(unix)]
use desk_gpui::scenarios::session_question_answer_real_server_journey::run as main;

#[cfg(not(unix))]
fn main() {}
