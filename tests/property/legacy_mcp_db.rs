use std::fs;
use std::path::Path;

use af_desk_db::DeskDb;

pub fn open(path: &Path) -> DeskDb {
    let old_migrations = path.parent().unwrap().join("old-migrations");
    fs::create_dir_all(&old_migrations).unwrap();
    for entry in fs::read_dir(af_desk_db::test_support::migrations_dir()).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().as_encoded_bytes() < b"20261212000000".as_slice() {
            std::os::unix::fs::symlink(entry.path(), old_migrations.join(entry.file_name()))
                .unwrap();
        }
    }
    DeskDb::open(path, Some(&old_migrations)).unwrap()
}
