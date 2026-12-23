use af_desk_db::DeskDb;

pub fn read_estop_fail_closed(db: &DeskDb) -> bool {
    match db.get_estop_state() {
        Ok((active, _, _)) => active,
        Err(_) => true,
    }
}
