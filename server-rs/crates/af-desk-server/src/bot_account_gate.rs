use std::path::Path;

use af_desk_db::bot_policy::{BotState, ExternalBotAvailability};
use af_desk_db::{DbError, DeskDb, normalize_provider_id};
use serde_json::{Value, json};

use crate::account_selection::account_is_billing_inactive;
use crate::provider_secrets_store::{AccountProbeSnapshot, read_probes_map_strict};
use crate::session_runner::CliTurnError;

pub enum AccountGateError {
    Db(DbError),
    Blocked(CliTurnError),
}

pub fn default_account_probe_id(provider: &str) -> String {
    format!(
        "default:{}",
        normalize_provider_id(&provider.trim().to_ascii_lowercase())
    )
}

pub fn overlay_probe_into_account(account: &mut Value, probe: Option<&AccountProbeSnapshot>) {
    let Some(snap) = probe else {
        return;
    };
    let acc_gen = account.get("authGeneration").and_then(Value::as_i64);
    let probe_gen = snap.auth_generation;
    if !matches!((acc_gen, probe_gen), (Some(a), Some(p)) if a == p) {
        return;
    }
    let Some(obj) = account.as_object_mut() else {
        return;
    };
    if let Some(ref vs) = snap.verification_state {
        obj.insert("verificationState".to_string(), Value::String(vs.clone()));
    }
    if let Some(ref iso) = snap.isolation_status {
        obj.insert("isolationStatus".to_string(), Value::String(iso.clone()));
    }
    if let Some(ref fc) = snap.failure_class {
        obj.insert("failureClass".to_string(), Value::String(fc.clone()));
    }
}

fn read_probe_for_account(
    data_dir: &Path,
    account_id: &str,
) -> Result<Option<AccountProbeSnapshot>, CliTurnError> {
    let probes = read_probes_map_strict(data_dir).map_err(|_| {
        CliTurnError::new(
            "account_probe_unreadable",
            "계정 상태 파일을 읽을 수 없어 실행을 보류했습니다.",
        )
    })?;
    Ok(probes.get(account_id).cloned())
}

pub fn load_account_with_probe(
    db: &DeskDb,
    data_dir: Option<&Path>,
    account_id: &str,
) -> Result<Option<Value>, AccountGateError> {
    let mut account = match db.get_provider_account(account_id) {
        Ok(account) => account,
        Err(DbError::NotFound { .. }) => return Ok(None),
        Err(err) => return Err(AccountGateError::Db(err)),
    };
    if let Some(dir) = data_dir {
        let probe = read_probe_for_account(dir, account_id).map_err(AccountGateError::Blocked)?;
        overlay_probe_into_account(&mut account, probe.as_ref());
    }
    Ok(Some(account))
}

pub fn load_default_account_with_probe(
    data_dir: &Path,
    provider: &str,
) -> Result<Value, CliTurnError> {
    let probe_id = default_account_probe_id(provider);
    let lowered = provider.trim().to_ascii_lowercase();
    let norm_provider = normalize_provider_id(&lowered);
    let probe = read_probe_for_account(data_dir, &probe_id)?;
    let mut account = json!({
        "id": probe_id,
        "providerKind": norm_provider,
        "enabled": true,
        "authGeneration": 0,
    });
    overlay_probe_into_account(&mut account, probe.as_ref());
    Ok(account)
}

pub fn ensure_default_account_usable(data_dir: &Path, provider: &str) -> Result<(), CliTurnError> {
    let probe_id = default_account_probe_id(provider);
    let lowered = provider.trim().to_ascii_lowercase();
    let norm_provider = normalize_provider_id(&lowered);
    let account = load_default_account_with_probe(data_dir, norm_provider)?;
    usable_account(Some(&account), &probe_id, norm_provider)?;
    Ok(())
}

pub fn load_usable_account_on_db(
    db: &DeskDb,
    data_dir: Option<&Path>,
    account_id: &str,
    provider: &str,
) -> Result<Value, AccountGateError> {
    let account = load_account_with_probe(db, data_dir, account_id)?;
    usable_account(account.as_ref(), account_id, provider)
        .cloned()
        .map_err(AccountGateError::Blocked)
}

pub fn check_bot_availability(
    account: Option<&Value>,
    account_id: &str,
    provider: &str,
) -> Result<ExternalBotAvailability, CliTurnError> {
    let Some(account) = account else {
        return Err(CliTurnError::new(
            "account_unavailable",
            format!("선택한 계정({account_id})을 찾을 수 없습니다."),
        ));
    };
    if account.get("enabled").and_then(Value::as_bool) != Some(true)
        || account.get("archivedAt").is_some_and(|v| !v.is_null())
    {
        return Err(CliTurnError::new(
            "account_unavailable",
            format!("선택한 계정({account_id})이 비활성화되었거나 보관되었습니다."),
        ));
    }
    let lowered = provider.trim().to_ascii_lowercase();
    let normalized_provider = normalize_provider_id(&lowered);
    let owner = account
        .get("providerKind")
        .and_then(Value::as_str)
        .map(|k| normalize_provider_id(&k.trim().to_ascii_lowercase()).to_string())
        .unwrap_or_default();
    if owner != normalized_provider {
        return Err(CliTurnError::new(
            "account_unavailable",
            format!(
                "선택한 계정({account_id})의 프로바이더가 '{normalized_provider}'와 일치하지 않습니다."
            ),
        ));
    }
    if account_is_billing_inactive(account) {
        return Ok(ExternalBotAvailability::SubscriptionSuspended {
            reason_code: "billing_inactive".to_string(),
        });
    }
    let failure_class = account
        .get("failureClass")
        .or_else(|| account.get("failure_class"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase());
    match failure_class.as_deref() {
        Some("cli_auth_expired" | "auth_required" | "account_org_mismatch") => {
            Ok(ExternalBotAvailability::AuthExpired)
        }
        Some("usage_limit_reached" | "subscription_limit_exhausted") => {
            Ok(ExternalBotAvailability::QuotaCooldown {
                resets_at: account
                    .get("resetsAt")
                    .or_else(|| account.get("resets_at"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                window_id: account
                    .get("windowId")
                    .or_else(|| account.get("window_id"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
            })
        }
        Some("pairing_revoked") => Ok(ExternalBotAvailability::PairingRevoked),
        Some("cli_missing") => Ok(ExternalBotAvailability::CliMissing),
        _ => Ok(ExternalBotAvailability::Ready),
    }
}

pub fn usable_account<'a>(
    account: Option<&'a Value>,
    account_id: &str,
    provider: &str,
) -> Result<&'a Value, CliTurnError> {
    let availability = check_bot_availability(account, account_id, provider)?;
    if !ExternalBotAvailability::can_execute(BotState::Active, &availability) {
        let code = availability.error_code().unwrap_or("account_unavailable");
        let message = match &availability {
            ExternalBotAvailability::SubscriptionSuspended { .. } => {
                format!("선택한 계정({account_id})의 구독이 비활성화되었거나 이용권이 없습니다.")
            }
            ExternalBotAvailability::AuthExpired => {
                format!("선택한 계정({account_id})의 인증이 만료되었습니다. 다시 로그인해 주세요.")
            }
            ExternalBotAvailability::QuotaCooldown { .. } => {
                format!("선택한 계정({account_id})의 사용량 한도에 도달했습니다.")
            }
            ExternalBotAvailability::PairingRevoked => {
                format!("선택한 계정({account_id})의 페어링이 해제되었습니다.")
            }
            ExternalBotAvailability::CliMissing => {
                format!("선택한 계정({account_id})의 실행 CLI를 찾을 수 없습니다.")
            }
            ExternalBotAvailability::Ready => return Ok(account.expect("checked account")),
        };
        let mut err = CliTurnError::new(code, message);
        if let ExternalBotAvailability::QuotaCooldown { resets_at, .. } = availability {
            err.resets_at = resets_at;
        }
        return Err(err);
    }
    Ok(account.expect("checked account"))
}

#[cfg(test)]
mod tests {
    use af_desk_db::bot_policy::{BotState, ExternalBotAvailability};
    use serde_json::json;

    use super::{
        check_bot_availability, ensure_default_account_usable, overlay_probe_into_account,
        usable_account,
    };
    use crate::provider_secrets_store::AccountProbeSnapshot;

    #[test]
    fn usable_account_pre_blocks_billing_inactive_and_respects_probe_generation() {
        let mut account = json!({
            "id": "acc-bill",
            "providerKind": "claude",
            "enabled": true,
            "authGeneration": 2,
        });
        let stale_probe = AccountProbeSnapshot {
            auth_state: "error".to_string(),
            auth_generation: Some(1),
            failure_class: Some("billing_inactive".to_string()),
            ..AccountProbeSnapshot::default()
        };
        overlay_probe_into_account(&mut account, Some(&stale_probe));
        assert_eq!(
            check_bot_availability(Some(&account), "acc-bill", "claude").expect("ready"),
            ExternalBotAvailability::Ready
        );
        assert_eq!(
            check_bot_availability(Some(&account), "acc-bill", " CLAUDE ").expect("ready"),
            ExternalBotAvailability::Ready
        );
        assert!(usable_account(Some(&account), "acc-bill", "claude").is_ok());

        let current_probe = AccountProbeSnapshot {
            auth_state: "error".to_string(),
            auth_generation: Some(2),
            failure_class: Some("billing_inactive".to_string()),
            ..AccountProbeSnapshot::default()
        };
        overlay_probe_into_account(&mut account, Some(&current_probe));
        let availability =
            check_bot_availability(Some(&account), "acc-bill", "claude").expect("suspended");
        assert_eq!(
            availability,
            ExternalBotAvailability::SubscriptionSuspended {
                reason_code: "billing_inactive".to_string(),
            }
        );
        assert!(!ExternalBotAvailability::can_execute(
            BotState::Active,
            &availability
        ));
        assert!(!ExternalBotAvailability::can_execute(
            BotState::Paused,
            &ExternalBotAvailability::Ready
        ));
        assert!(ExternalBotAvailability::can_execute(
            BotState::Active,
            &ExternalBotAvailability::Ready
        ));
        let err = usable_account(Some(&account), "acc-bill", "claude").expect_err("blocked");
        assert_eq!(err.code, "billing_inactive");
    }

    #[test]
    fn usable_account_blocks_all_non_ready_states_and_corrupt_default_probe() {
        for (fc, expected_code) in [
            ("billing_inactive", "billing_inactive"),
            ("cli_auth_expired", "auth_required"),
            ("account_org_mismatch", "auth_required"),
            ("pairing_revoked", "pairing_revoked"),
            ("cli_missing", "cli_missing"),
            ("usage_limit_reached", "usage_limit_reached"),
        ] {
            let acc = json!({
                "id": "acc-x",
                "providerKind": "claude",
                "enabled": true,
                "failureClass": fc,
            });
            let err = usable_account(Some(&acc), "acc-x", "claude").expect_err(fc);
            assert_eq!(err.code, expected_code);
        }

        let dir = std::env::temp_dir().join(format!(
            "af-bot-gate-corrupt-{}",
            af_desk_db::write::new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("provider-account-probes.json"), "{bad json").expect("write");
        let err = ensure_default_account_usable(&dir, "claude").expect_err("fail closed");
        assert_eq!(err.code, "account_probe_unreadable");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
