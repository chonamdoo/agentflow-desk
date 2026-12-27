use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use af_desk_db::normalize_provider_id;
use af_desk_db::write::new_uuid;
use serde_json::Value;

pub use crate::provider_secrets_store::{
    AccountProbeSnapshot, PROBE_CACHE_FILE_NAME, read_probes_map,
};
use crate::providers::SupportedProvider;

pub static PROBE_CACHE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub fn persist_probe_entry(data_dir: &Path, account_id: &str, snapshot: &AccountProbeSnapshot) {
    let _guard = PROBE_CACHE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_probes_map(data_dir);
    if let Some(existing) = map.get(account_id)
        && let (Some(existing_gen), Some(incoming_gen)) =
            (existing.auth_generation, snapshot.auth_generation)
        && incoming_gen < existing_gen
    {
        return;
    }
    map.insert(account_id.to_string(), snapshot.clone());
    if let Ok(encoded) = serde_json::to_vec_pretty(&map) {
        let _ = write_private_json_file(data_dir, PROBE_CACHE_FILE_NAME, &encoded);
    }
}

pub fn normalize_account_provider_kind(raw: &str) -> &str {
    match SupportedProvider::from_id(raw) {
        Ok(provider) => provider.id(),
        Err(_) => normalize_provider_id(raw),
    }
}

pub fn account_matches_enabled_provider(account: &Value, norm_provider: &str) -> bool {
    account.get("enabled").and_then(Value::as_bool) == Some(true)
        && account
            .get("providerKind")
            .and_then(Value::as_str)
            .is_some_and(|kind| normalize_account_provider_kind(kind) == norm_provider)
}

pub fn select_active_account_for_provider(
    accounts: &[Value],
    provider: &str,
    requested_account_id: Option<&str>,
) -> Option<Value> {
    let norm_provider = normalize_account_provider_kind(provider);
    if let Some(req_id) = requested_account_id {
        if let Some(exact) = accounts.iter().find(|a| {
            a.get("id").and_then(Value::as_str) == Some(req_id)
                && !af_protocol::providers::account_source_is_host(
                    a.get("source").and_then(Value::as_str),
                )
                && account_matches_enabled_provider(a, norm_provider)
        }) {
            return Some(exact.clone());
        }
        if SupportedProvider::from_id(norm_provider)
            .is_ok_and(|p| p.descriptor().setup.matches_legacy_account_alias(req_id))
        {
            return None;
        }
    }
    accounts
        .iter()
        .find(|a| account_matches_enabled_provider(a, norm_provider))
        .cloned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrivateJsonWriteError;

pub fn write_private_json_file(
    data_dir: &Path,
    file_name: &str,
    encoded: &[u8],
) -> Result<(), PrivateJsonWriteError> {
    fs::create_dir_all(data_dir).map_err(|_| PrivateJsonWriteError)?;
    let file = data_dir.join(file_name);
    let tmp = file.with_extension(format!("{}.tmp", new_uuid()));
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_result = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut f = opts.open(&tmp)?;
        f.write_all(encoded)?;
        f.flush()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        drop(f);
        fs::rename(&tmp, &file)?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&tmp);
        return Err(PrivateJsonWriteError);
    }
    Ok(())
}
