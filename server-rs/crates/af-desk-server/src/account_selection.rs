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

pub fn account_is_billing_inactive(account: &Value) -> bool {
    account
        .get("failureClass")
        .or_else(|| account.get("failure_class"))
        .and_then(Value::as_str)
        .is_some_and(|fc| fc.eq_ignore_ascii_case("billing_inactive"))
        || account
            .get("billingStatus")
            .or_else(|| account.get("billing_status"))
            .and_then(Value::as_str)
            .is_some_and(|st| {
                st.eq_ignore_ascii_case("inactive") || st.eq_ignore_ascii_case("billing_inactive")
            })
        || account
            .get("billingInactive")
            .or_else(|| account.get("billing_inactive"))
            .and_then(Value::as_bool)
            == Some(true)
}

pub fn account_matches_enabled_provider(account: &Value, norm_provider: &str) -> bool {
    account.get("enabled").and_then(Value::as_bool) == Some(true)
        && account
            .get("providerKind")
            .and_then(Value::as_str)
            .is_some_and(|kind| normalize_account_provider_kind(kind) == norm_provider)
}

pub enum AccountLookup {
    Registered(Value),
    RegisteredUnavailable(String),
    HostOrDefault,
}

pub fn lookup_requested_account_for_provider(
    accounts: &[Value],
    provider: &str,
    requested_account_id: Option<&str>,
) -> AccountLookup {
    let norm_provider = normalize_account_provider_kind(provider);
    let Some(req_id) = requested_account_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return AccountLookup::HostOrDefault;
    };
    if let Some(exact) = accounts.iter().find(|a| {
        a.get("id").and_then(Value::as_str) == Some(req_id)
            && !af_protocol::providers::account_source_is_host(
                a.get("source").and_then(Value::as_str),
            )
    }) {
        if account_matches_enabled_provider(exact, norm_provider)
            && !account_is_billing_inactive(exact)
        {
            return AccountLookup::Registered(exact.clone());
        }
        return AccountLookup::RegisteredUnavailable(req_id.to_string());
    }
    AccountLookup::HostOrDefault
}

pub fn select_active_account_for_provider_with_fallback(
    accounts: &[Value],
    provider: &str,
    requested_account_id: Option<&str>,
    allow_unavailable_fallback: bool,
) -> Option<Value> {
    let norm_provider = normalize_account_provider_kind(provider);
    if let Some(req_id) = requested_account_id {
        match lookup_requested_account_for_provider(accounts, provider, Some(req_id)) {
            AccountLookup::Registered(exact) => return Some(exact),
            AccountLookup::RegisteredUnavailable(_) => {
                if !allow_unavailable_fallback {
                    return None;
                }
            }
            AccountLookup::HostOrDefault => {
                if !allow_unavailable_fallback
                    && SupportedProvider::from_id(norm_provider)
                        .is_ok_and(|p| p.descriptor().setup.matches_legacy_account_alias(req_id))
                {
                    return None;
                }
            }
        }
    }
    accounts
        .iter()
        .find(|a| {
            account_matches_enabled_provider(a, norm_provider) && !account_is_billing_inactive(a)
        })
        .cloned()
}

pub fn select_active_account_for_provider(
    accounts: &[Value],
    provider: &str,
    requested_account_id: Option<&str>,
) -> Option<Value> {
    select_active_account_for_provider_with_fallback(
        accounts,
        provider,
        requested_account_id,
        false,
    )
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

#[cfg(test)]
mod tests {
    use super::{
        AccountLookup, lookup_requested_account_for_provider, select_active_account_for_provider,
        select_active_account_for_provider_with_fallback,
    };
    use serde_json::json;

    #[test]
    fn disabled_registered_colliding_account_is_not_treated_as_host_or_other_account() {
        let disabled_colliding = json!({
            "id": "default:agy",
            "providerKind": "agy",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "enabled": false,
        });
        let other_enabled = json!({
            "id": "acc-other",
            "providerKind": "agy",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "enabled": true,
        });
        let accounts = vec![disabled_colliding, other_enabled];
        assert!(matches!(
            lookup_requested_account_for_provider(&accounts, "agy", Some("default:agy")),
            AccountLookup::RegisteredUnavailable(id) if id == "default:agy"
        ));
        assert!(
            select_active_account_for_provider(&accounts, "agy", Some("default:agy")).is_none()
        );
        assert!(matches!(
            lookup_requested_account_for_provider(&accounts, "agy", Some("legacy:agy")),
            AccountLookup::HostOrDefault
        ));
    }

    #[test]
    fn graceful_two_to_one_fallback_works_only_when_allowed_and_skips_billing_inactive() {
        let disabled = json!({
            "id": "acc-1",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "enabled": false,
        });
        let billing_inactive = json!({
            "id": "acc-2",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "enabled": true,
            "failureClass": "billing_inactive",
        });
        let healthy = json!({
            "id": "acc-3",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "enabled": true,
        });
        let accounts = vec![disabled.clone(), billing_inactive.clone(), healthy];

        assert!(select_active_account_for_provider(&accounts, "codex", Some("acc-1")).is_none());
        assert!(select_active_account_for_provider(&accounts, "codex", Some("acc-2")).is_none());

        let fallback_disabled = select_active_account_for_provider_with_fallback(
            &accounts,
            "codex",
            Some("acc-1"),
            true,
        )
        .expect("2->1 fallback for disabled account");
        assert_eq!(fallback_disabled["id"], "acc-3");

        let fallback_billing = select_active_account_for_provider_with_fallback(
            &accounts,
            "codex",
            Some("acc-2"),
            true,
        )
        .expect("2->1 fallback for billing_inactive account");
        assert_eq!(fallback_billing["id"], "acc-3");

        let none_healthy = vec![disabled, billing_inactive];
        assert!(
            select_active_account_for_provider_with_fallback(
                &none_healthy,
                "codex",
                Some("acc-1"),
                true
            )
            .is_none()
        );
    }
}
