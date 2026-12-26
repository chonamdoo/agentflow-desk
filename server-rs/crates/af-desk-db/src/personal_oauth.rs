pub use af_desk_db_access::personal_oauth::*;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn oauth_owner(&self, provision: bool) -> Result<Owner, crate::DbError> {
        AccessDb(&self.handle).oauth_owner(provision)
    }

    pub fn google_source(
        &self,
        owner: &Owner,
        connector: &str,
        kind: &str,
    ) -> Result<Option<String>, crate::DbError> {
        AccessDb(&self.handle).google_source(owner, connector, kind)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn link_personal_google(
        &self,
        owner: &Owner,
        connector: &str,
        subject: &str,
        instance: Option<&str>,
        save: impl FnOnce(&str) -> Result<(), crate::DbError>,
    ) -> Result<String, crate::DbError> {
        AccessDb(&self.handle).link_personal_google(owner, connector, subject, instance, save)
    }

    pub fn link_google_service(
        &self,
        owner: &Owner,
        connector: &str,
        kind: &str,
        subject: &str,
        instance: Option<&str>,
        save: impl FnOnce(&str) -> Result<(), crate::DbError>,
    ) -> Result<String, crate::DbError> {
        AccessDb(&self.handle).link_google_service(owner, connector, kind, subject, instance, save)
    }

    pub fn oauth_link(
        &self,
        owner: &Owner,
        connector: &str,
        id: &str,
    ) -> Result<Link, crate::DbError> {
        AccessDb(&self.handle).oauth_link(owner, connector, id)
    }

    pub fn with_current_oauth<T>(
        &self,
        link: &Link,
        action: impl FnOnce() -> T,
    ) -> Result<T, crate::DbError> {
        AccessDb(&self.handle).with_current_oauth(link, action)
    }

    pub fn upgrade_google_oauth_connection(
        &self,
        link: &Link,
        subject: &str,
        save: impl FnOnce() -> Result<(), crate::DbError>,
    ) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).upgrade_google_oauth_connection(link, subject, save)
    }

    pub fn suspend_personal_oauth(&self, link: &Link) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).suspend_personal_oauth(link)
    }

    pub fn oauth_impact(
        &self,
        owner: &Owner,
        connector: &str,
        id: &str,
    ) -> Result<Impact, crate::DbError> {
        AccessDb(&self.handle).oauth_impact(owner, connector, id)
    }

    pub fn confirm_oauth_revoke(&self, expected: &Impact) -> Result<(), crate::DbError> {
        AccessDb(&self.handle).confirm_oauth_revoke(expected)
    }
}
