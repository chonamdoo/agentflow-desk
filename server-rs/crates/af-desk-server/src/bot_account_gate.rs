use af_desk_db::normalize_provider_id;
use serde_json::Value;

use crate::session_runner::CliTurnError;

pub(crate) fn usable_account<'a>(
    account: Option<&'a Value>,
    account_id: &str,
    provider: &str,
) -> Result<&'a Value, CliTurnError> {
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
    let owner = account
        .get("providerKind")
        .and_then(Value::as_str)
        .map(|k| normalize_provider_id(&k.trim().to_ascii_lowercase()).to_string())
        .unwrap_or_default();
    if owner != provider {
        return Err(CliTurnError::new(
            "account_unavailable",
            format!("선택한 계정({account_id})의 프로바이더가 '{provider}'와 일치하지 않습니다."),
        ));
    }
    Ok(account)
}
