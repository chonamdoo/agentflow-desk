pub use af_desk_db_access::channel_pairings::*;

use crate::migrate::DeskDb;
use af_desk_db_access::AccessDb;

impl DeskDb {
    pub fn list_channel_pairings(&self) -> Result<ChannelPairingsList, crate::DbError> {
        AccessDb(&self.handle).list_channel_pairings()
    }

    pub fn create_channel_pairing_request(
        &self,
        input: &CreateChannelPairingRequestInput,
    ) -> Result<PendingChannelPairingRecord, crate::DbError> {
        AccessDb(&self.handle).create_channel_pairing_request(input)
    }

    pub fn confirm_channel_pairing(
        &self,
        input: &ConfirmChannelPairingInput,
    ) -> Result<PairedChannelRecord, crate::DbError> {
        AccessDb(&self.handle).confirm_channel_pairing(input)
    }

    pub fn resolve_channel_pairing_lock_id(&self, id: &str) -> Result<String, crate::DbError> {
        AccessDb(&self.handle).resolve_channel_pairing_lock_id(id)
    }

    pub fn revoke_channel_pairing(&self, id: &str) -> Result<bool, crate::DbError> {
        AccessDb(&self.handle).revoke_channel_pairing(id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn verify_channel_pairing_token_hash(
        &self,
        token_hash: &str,
    ) -> Result<Option<PairedChannelRecord>, crate::DbError> {
        AccessDb(&self.handle).verify_channel_pairing_token_hash(token_hash)
    }
}
