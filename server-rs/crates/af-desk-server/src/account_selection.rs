use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use af_desk_db::normalize_provider_id;
use af_desk_db::write::new_uuid;
use af_protocol::provider_login::ProviderAccountCapabilities;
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

pub fn update_probe_quota_status_if_ready(
    data_dir: &Path,
    account_id: &str,
    expected_generation: i64,
    quota_status: &str,
) -> bool {
    let _guard = PROBE_CACHE_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut map = read_probes_map(data_dir);
    let Some(entry) = map.get_mut(account_id) else {
        return false;
    };
    if entry.auth_generation != Some(expected_generation)
        || entry.auth_state != "ready"
        || entry.effective_verification_state() != "verified"
    {
        return false;
    }
    entry.quota_status = Some(quota_status.to_string());
    serde_json::to_vec_pretty(&map).ok().is_some_and(|encoded| {
        write_private_json_file(data_dir, PROBE_CACHE_FILE_NAME, &encoded).is_ok()
    })
}

pub fn mark_probe_billing_inactive_if_not_stale(
    data_dir: &Path,
    account_id: &str,
    started_gen: i64,
    message: &str,
) {
    let probes = read_probes_map(data_dir);
    let existing = probes.get(account_id);
    let stale_probe = existing
        .and_then(|snap| snap.auth_generation)
        .is_some_and(|pg| started_gen < pg);
    if !stale_probe {
        let mut snap = existing.cloned().unwrap_or_default();
        snap.auth_state = "error".to_string();
        snap.verification_state = Some("unverified".to_string());
        snap.failure_class = Some("billing_inactive".to_string());
        snap.last_checked_at = af_desk_db::write::now_iso();
        snap.error_message = Some(af_redact::redact_sensitive_text(message));
        snap.auth_generation = Some(
            existing
                .and_then(|s| s.auth_generation)
                .unwrap_or(started_gen)
                .max(started_gen),
        );
        persist_probe_entry(data_dir, account_id, &snap);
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

fn account_is_fallback_eligible_subscription(account: &Value, norm_provider: &str) -> bool {
    if !account_matches_enabled_provider(account, norm_provider)
        || account_is_billing_inactive(account)
    {
        return false;
    }
    if af_protocol::providers::account_source_is_host(account.get("source").and_then(Value::as_str))
    {
        return false;
    }
    let is_subscription = account
        .get("authMode")
        .or_else(|| account.get("auth_mode"))
        .and_then(Value::as_str)
        .is_some_and(|mode| mode.trim().eq_ignore_ascii_case("subscription_cli"));
    if !is_subscription {
        return false;
    }
    let verified = account
        .get("verificationState")
        .or_else(|| account.get("verification_state"))
        .and_then(Value::as_str)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("verified"));
    if !verified {
        return false;
    }
    let isolated_verified = account
        .get("isolationStatus")
        .or_else(|| account.get("isolation_status"))
        .and_then(Value::as_str)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("isolated_verified"));
    if !isolated_verified {
        return false;
    }
    if account
        .get("profileIsolation")
        .or_else(|| account.get("profile_isolation"))
        .and_then(Value::as_str)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("host_default"))
    {
        return false;
    }
    true
}

pub fn select_active_account_for_provider_with_fallback(
    accounts: &[Value],
    provider: &str,
    requested_account_id: Option<&str>,
    allow_unavailable_fallback: bool,
    provider_capabilities: ProviderAccountCapabilities,
) -> Option<Value> {
    let norm_provider = normalize_account_provider_kind(provider);
    if let Some(req_id) = requested_account_id {
        match lookup_requested_account_for_provider(accounts, provider, Some(req_id)) {
            AccountLookup::Registered(exact) => return Some(exact),
            AccountLookup::RegisteredUnavailable(_) => {
                if !allow_unavailable_fallback
                    || !(provider_capabilities.official_login
                        && provider_capabilities.identity_verification
                        && provider_capabilities.isolated_multi_profile)
                {
                    return None;
                }
                return accounts
                    .iter()
                    .find(|a| account_is_fallback_eligible_subscription(a, norm_provider))
                    .cloned();
            }
            AccountLookup::HostOrDefault => {
                if SupportedProvider::from_id(norm_provider)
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
        crate::providers::account_capabilities_for_provider_id(provider),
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
            "authMode": "subscription_cli",
            "enabled": false,
        });
        let billing_inactive = json!({
            "id": "acc-2",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "authMode": "subscription_cli",
            "enabled": true,
            "failureClass": "billing_inactive",
        });
        let api_key_account = json!({
            "id": "acc-api",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "authMode": "api_key",
            "enabled": true,
        });
        let unverified_sub = json!({
            "id": "acc-unverified",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "authMode": "subscription_cli",
            "verificationState": "unverified",
            "isolationStatus": "isolated_verified",
            "enabled": true,
        });
        let host_shared_sub = json!({
            "id": "acc-host",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "authMode": "subscription_cli",
            "verificationState": "verified",
            "isolationStatus": "host_shared",
            "enabled": true,
        });
        let healthy = json!({
            "id": "acc-3",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "authMode": "subscription_cli",
            "verificationState": "verified",
            "isolationStatus": "isolated_verified",
            "enabled": true,
        });
        let isolated_caps = crate::providers::account_capabilities_for_provider_id("codex");
        let agy_caps = crate::providers::account_capabilities_for_provider_id("agy");
        let missing_verification = json!({
            "id": "acc-missing-vs",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "authMode": "subscription_cli",
            "isolationStatus": "isolated_verified",
            "enabled": true,
        });
        let missing_isolation = json!({
            "id": "acc-missing-iso",
            "providerKind": "codex",
            "source": af_protocol::providers::AccountSource::Registered.as_str(),
            "authMode": "subscription_cli",
            "verificationState": "verified",
            "enabled": true,
        });
        let accounts = vec![
            disabled.clone(),
            billing_inactive.clone(),
            api_key_account.clone(),
            unverified_sub,
            host_shared_sub,
            missing_verification.clone(),
            missing_isolation.clone(),
            healthy,
        ];

        assert!(select_active_account_for_provider(&accounts, "codex", Some("acc-1")).is_none());
        assert!(select_active_account_for_provider(&accounts, "codex", Some("acc-2")).is_none());

        let fallback_disabled = select_active_account_for_provider_with_fallback(
            &accounts,
            "codex",
            Some("acc-1"),
            true,
            isolated_caps,
        )
        .expect("2->1 fallback for disabled account");
        assert_eq!(fallback_disabled["id"], "acc-3");

        let fallback_billing = select_active_account_for_provider_with_fallback(
            &accounts,
            "codex",
            Some("acc-2"),
            true,
            isolated_caps,
        )
        .expect("2->1 fallback for billing_inactive account");
        assert_eq!(fallback_billing["id"], "acc-3");

        let sub_disabled_and_api_key = vec![disabled.clone(), api_key_account];
        assert!(
            select_active_account_for_provider_with_fallback(
                &sub_disabled_and_api_key,
                "codex",
                Some("acc-1"),
                true,
                isolated_caps,
            )
            .is_none()
        );

        let missing_fields_only = vec![disabled.clone(), missing_verification, missing_isolation];
        assert!(
            select_active_account_for_provider_with_fallback(
                &missing_fields_only,
                "codex",
                Some("acc-1"),
                true,
                isolated_caps,
            )
            .is_none()
        );

        let agy_accounts = vec![
            json!({
                "id": "acc-agy-disabled",
                "providerKind": "agy",
                "source": af_protocol::providers::AccountSource::Registered.as_str(),
                "authMode": "subscription_cli",
                "enabled": false,
            }),
            json!({
                "id": "acc-agy-1",
                "providerKind": "agy",
                "source": af_protocol::providers::AccountSource::Registered.as_str(),
                "authMode": "subscription_cli",
                "verificationState": "verified",
                "isolationStatus": "isolated_verified",
                "enabled": true,
            }),
        ];
        assert!(
            select_active_account_for_provider_with_fallback(
                &agy_accounts,
                "agy",
                Some("acc-agy-disabled"),
                true,
                agy_caps,
            )
            .is_none()
        );
        assert!(
            select_active_account_for_provider_with_fallback(
                &agy_accounts,
                "agy",
                Some("legacy:agy"),
                true,
                agy_caps,
            )
            .is_none()
        );

        let none_healthy = vec![disabled, billing_inactive];
        assert!(
            select_active_account_for_provider_with_fallback(
                &none_healthy,
                "codex",
                Some("acc-1"),
                true,
                isolated_caps,
            )
            .is_none()
        );
    }

    #[test]
    fn mark_probe_billing_inactive_redacts_secrets_before_persisting() {
        let dir = std::env::temp_dir().join(format!("af-probe-redact-{}", super::new_uuid()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let secret = "sk-ant-test-secret-value-9876543210";
        let raw = format!("billing_inactive Authorization: Bearer {secret}");
        super::mark_probe_billing_inactive_if_not_stale(&dir, "acc-redact", 1, &raw);
        let probes = super::read_probes_map(&dir);
        let stored = probes
            .get("acc-redact")
            .and_then(|snap| snap.error_message.as_deref())
            .expect("stored error message");
        assert!(
            !stored.contains(secret),
            "secret leaked into probe cache: {stored}"
        );
        assert!(stored.contains("billing_inactive"), "{stored}");
        let disk =
            std::fs::read_to_string(dir.join(super::PROBE_CACHE_FILE_NAME)).expect("read json");
        assert!(!disk.contains(secret), "secret leaked on disk: {disk}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_probe_quota_status_if_ready_skips_needs_login_and_stale_generation() {
        let dir = std::env::temp_dir().join(format!("af-probe-quota-{}", super::new_uuid()));
        std::fs::create_dir_all(&dir).expect("mkdir");

        let mut ready = super::AccountProbeSnapshot::ready(None);
        ready.auth_generation = Some(2);
        super::persist_probe_entry(&dir, "acc-q", &ready);
        assert!(super::update_probe_quota_status_if_ready(
            &dir, "acc-q", 2, "ok"
        ));
        assert_eq!(
            super::read_probes_map(&dir)["acc-q"]
                .quota_status
                .as_deref(),
            Some("ok")
        );
        assert!(!super::update_probe_quota_status_if_ready(
            &dir, "acc-q", 1, "stale"
        ));
        assert_eq!(
            super::read_probes_map(&dir)["acc-q"]
                .quota_status
                .as_deref(),
            Some("ok")
        );

        let mut needs_login =
            super::AccountProbeSnapshot::needs_login(None, None, "login required".to_string());
        needs_login.auth_generation = Some(2);
        super::persist_probe_entry(&dir, "acc-q", &needs_login);
        assert!(!super::update_probe_quota_status_if_ready(
            &dir, "acc-q", 2, "ok"
        ));
        let after = super::read_probes_map(&dir)["acc-q"].clone();
        assert_eq!(after.auth_state, "needs_login");
        assert_eq!(after.verification_state.as_deref(), Some("needs_login"));
        assert_eq!(after.quota_status, None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
