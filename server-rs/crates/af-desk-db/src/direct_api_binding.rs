use std::path::Path;

use serde_json::Value;

pub use af_desk_db_usage::direct_api_binding::*;

use crate::migrate::{DbError, DeskDb};
use crate::settings::{read_http_endpoint_hosts, try_read_settings_json};
use crate::write_bots::{ProviderBindingWrite, persist_provider_binding_on_tx};

pub fn direct_api_host_allowed(data_dir: Option<&Path>, harness: &str) -> bool {
    let Some(host) = direct_api_fixed_host(harness) else {
        return false;
    };
    let Some(dir) = data_dir else {
        return false;
    };
    let Ok(settings) = try_read_settings_json(dir) else {
        return false;
    };
    read_http_endpoint_hosts(&settings)
        .iter()
        .any(|allowed| allowed == host)
}

impl DirectApiBindingStore for DeskDb {
    fn owner_authorization(actor: &str) -> Result<DirectApiBindingAuthorization, DbError> {
        owner_authorization(actor)
    }

    fn upsert_verified_direct_api_binding(
        &self,
        binding_id: &str,
        body: &Value,
        authorization: &DirectApiBindingAuthorization,
    ) -> Result<Value, DbError> {
        let dir = self.data_dir();
        upsert_verified_direct_api_binding_on_handle(
            &self.handle,
            binding_id,
            body,
            authorization,
            |harness| direct_api_host_allowed(dir, harness),
            |tx, bid, harness, model, vault_ref, account_id, now| {
                persist_provider_binding_on_tx(
                    tx,
                    dir,
                    &ProviderBindingWrite {
                        binding_id: bid,
                        harness,
                        model,
                        auth_mode: "vault_ref",
                        vault_ref: Some(vault_ref),
                        endpoint: None,
                        adapter: None,
                        account_id: Some(account_id),
                        account_key_present: true,
                        write_mode_actor: None,
                    },
                    now,
                )
            },
        )
    }

    fn load_verified_direct_api_binding(
        &self,
        bot_id: &str,
    ) -> Result<DirectApiBindingSnapshot, DbError> {
        let dir = self.data_dir();
        load_verified_direct_api_binding_on_handle(&self.handle, bot_id, |harness| {
            direct_api_host_allowed(dir, harness)
        })
    }
}

impl DeskDb {
    pub fn check_direct_api_binding(
        &self,
        binding_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        let dir = self.data_dir();
        check_direct_api_binding_on_handle(&self.handle, binding_id, body, |harness| {
            direct_api_host_allowed(dir, harness)
        })
    }

    pub fn bot_runtime_selection(&self, bot_id: &str) -> Result<BotRuntimeSelection, DbError> {
        self.with_conn(|conn| bot_runtime_selection_on_conn(conn, bot_id))
    }
}
