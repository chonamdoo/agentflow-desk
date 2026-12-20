use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use af_desk_db::write::now_iso;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const PROBE_CACHE_FILE_NAME: &str = "provider-account-probes.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AccountProbeSnapshot {
    pub(crate) auth_state: String,
    #[serde(default)]
    pub(crate) account_email: Option<String>,
    #[serde(default)]
    pub(crate) login_expires_at: Option<String>,
    pub(crate) last_checked_at: String,
    #[serde(default)]
    pub(crate) error_message: Option<String>,
    #[serde(default)]
    pub(crate) quota_status: Option<String>,
    #[serde(default)]
    pub(crate) verification_state: Option<String>,
    #[serde(default)]
    pub(crate) isolation_status: Option<String>,
    #[serde(default)]
    pub(crate) identity_source: Option<String>,
    #[serde(default)]
    pub(crate) identity_subject: Option<String>,
    #[serde(default)]
    pub(crate) identity_org: Option<String>,
    #[serde(default)]
    pub(crate) bound_subject: Option<String>,
    #[serde(default)]
    pub(crate) bound_org: Option<String>,
    #[serde(default)]
    pub(crate) auth_generation: Option<i64>,
    #[serde(default)]
    pub(crate) failure_class: Option<String>,
    #[serde(default)]
    pub(crate) recheck_attempt: Option<u32>,
    #[serde(default)]
    pub(crate) next_retry_at: Option<String>,
}

impl AccountProbeSnapshot {
    pub(crate) fn ready(quota_status: Option<&str>) -> Self {
        Self {
            auth_state: "ready".to_string(),
            account_email: None,
            login_expires_at: None,
            last_checked_at: now_iso(),
            error_message: None,
            quota_status: quota_status.map(ToString::to_string),
            verification_state: Some("verified".to_string()),
            isolation_status: None,
            identity_source: None,
            identity_subject: None,
            identity_org: None,
            bound_subject: None,
            bound_org: None,
            auth_generation: None,
            failure_class: None,
            recheck_attempt: None,
            next_retry_at: None,
        }
    }

    pub(crate) fn not_connected(error_message: Option<String>) -> Self {
        Self {
            auth_state: "not_connected".to_string(),
            account_email: None,
            login_expires_at: None,
            last_checked_at: now_iso(),
            error_message,
            quota_status: None,
            verification_state: Some("needs_login".to_string()),
            isolation_status: None,
            identity_source: None,
            identity_subject: None,
            identity_org: None,
            bound_subject: None,
            bound_org: None,
            auth_generation: None,
            failure_class: None,
            recheck_attempt: None,
            next_retry_at: None,
        }
    }

    pub(crate) fn needs_login(
        account_email: Option<String>,
        login_expires_at: Option<String>,
        error_message: String,
    ) -> Self {
        Self {
            auth_state: "needs_login".to_string(),
            account_email,
            login_expires_at,
            last_checked_at: now_iso(),
            error_message: Some(error_message),
            quota_status: None,
            verification_state: Some("needs_login".to_string()),
            isolation_status: None,
            identity_source: None,
            identity_subject: None,
            identity_org: None,
            bound_subject: None,
            bound_org: None,
            auth_generation: None,
            failure_class: Some("cli_auth_expired".to_string()),
            recheck_attempt: None,
            next_retry_at: None,
        }
    }

    pub(crate) fn error(error_message: String) -> Self {
        Self {
            auth_state: "error".to_string(),
            account_email: None,
            login_expires_at: None,
            last_checked_at: now_iso(),
            error_message: Some(error_message),
            quota_status: None,
            verification_state: Some("unverified".to_string()),
            isolation_status: None,
            identity_source: None,
            identity_subject: None,
            identity_org: None,
            bound_subject: None,
            bound_org: None,
            auth_generation: None,
            failure_class: None,
            recheck_attempt: None,
            next_retry_at: None,
        }
    }

    pub(crate) fn effective_verification_state(&self) -> &str {
        self.verification_state
            .as_deref()
            .filter(|s| {
                matches!(
                    *s,
                    "verified" | "unverified" | "needs_login" | "unsupported"
                )
            })
            .unwrap_or_else(|| {
                crate::account_auth_runtime::AccountVerificationState::from_legacy_auth_state(
                    &self.auth_state,
                )
                .as_str()
            })
    }

    pub(crate) fn probe_ok(&self) -> bool {
        matches!(self.auth_state.as_str(), "ready" | "expiring" | "unknown")
    }
}

pub(crate) fn read_probes_map(data_dir: &Path) -> BTreeMap<String, AccountProbeSnapshot> {
    let file = data_dir.join(PROBE_CACHE_FILE_NAME);
    match fs::read_to_string(&file) {
        Ok(raw) => {
            serde_json::from_str::<BTreeMap<String, AccountProbeSnapshot>>(&raw).unwrap_or_default()
        }
        Err(_) => BTreeMap::new(),
    }
}

pub(crate) fn account_probe_status(
    data_dir: &Path,
    account_id: &str,
) -> Option<(String, Option<String>)> {
    let map = read_probes_map(data_dir);
    map.get(account_id)
        .map(|snap| (snap.auth_state.clone(), snap.error_message.clone()))
}

pub(crate) fn read_secrets_map_strict(data_dir: &Path) -> Result<BTreeMap<String, String>, ()> {
    let file = data_dir.join("secrets.json");
    match fs::read_to_string(&file) {
        Ok(raw) => serde_json::from_str::<BTreeMap<String, String>>(&raw).map_err(|_| ()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(_) => Err(()),
    }
}

pub(crate) fn read_secrets_map(data_dir: &Path) -> BTreeMap<String, String> {
    read_secrets_map_strict(data_dir).unwrap_or_default()
}

pub(crate) fn has_configured_secret(data_dir: &Path, keys: &[&str]) -> bool {
    let map = read_secrets_map(data_dir);
    keys.iter()
        .any(|key| map.get(*key).is_some_and(|val| !val.trim().is_empty()))
}

pub(crate) fn account_vault_secret_key(account: &Value) -> Option<&str> {
    account
        .get("vaultSecretRef")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(|s| s.strip_prefix("vault:").unwrap_or(s))
        .filter(|s| !s.is_empty())
}

pub(crate) fn account_secret_configured(data_dir: &Path, account: &Value) -> bool {
    let Some(secret_key) = account_vault_secret_key(account) else {
        return false;
    };
    has_configured_secret(data_dir, &[secret_key])
}
