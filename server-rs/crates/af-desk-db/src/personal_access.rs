pub use af_desk_db_access::personal_access::*;

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn personal_install_owner(
        &self,
        provision: bool,
    ) -> Result<Option<(String, String)>, crate::DbError> {
        personal_install_owner_on_handle(&self.handle, provision)
    }
}
