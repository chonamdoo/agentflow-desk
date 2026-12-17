use rusqlite::OptionalExtension;

use crate::{DbError, DeskDb};

impl DeskDb {
    pub fn personal_install_owner(
        &self,
        provision: bool,
    ) -> Result<Option<(String, String)>, DbError> {
        self.with_conn(|conn| {
            let read = || {
                conn.query_row(
                    "SELECT account_id, binding_id FROM personal_assist_install_owner WHERE singleton = 1",
                    [],
                    |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?)),
                )
                .optional()
            };
            let owner = match read()? {
                None if provision => {
                    conn.execute(
                        "INSERT INTO personal_assist_install_owner(singleton, account_id)
                         VALUES (1, ?1) ON CONFLICT(singleton) DO NOTHING",
                        [format!("owner-{}", uuid::Uuid::new_v4())],
                    )?;
                    read()?
                }
                current => current,
            };
            owner
                .map(|(id, binding)| {
                    crate::personal_assist::validate_opaque_id(&id, "invalid_account_id")
                        .map(|id| (id, binding))
                })
                .transpose()
        })
    }
}
