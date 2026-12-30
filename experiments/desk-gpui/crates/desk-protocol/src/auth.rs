use std::fmt;

use http::header::{HOST, ORIGIN, SET_COOKIE};
use serde::{Deserialize, Serialize};

use crate::client::{DeskClient, build_loopback_http_client, decode_json_response};
use crate::config::{
    DeskConfig, expected_origin_for_url, host_header_for_url, parse_strict_ipv4_loopback_port_url,
};
use crate::error::DeskError;
use crate::types::SessionScope;

/// Parsed stdout payload of the forced SSH command `codeden session issue --scope desktop:attach --json`.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshSessionIssueOutput {
    pub code: String,
    pub instance_id: String,
    pub version: String,
}

impl fmt::Debug for SshSessionIssueOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SshSessionIssueOutput")
            .field("code", &"[REDACTED]")
            .field("instance_id", &self.instance_id)
            .field("version", &self.version)
            .finish()
    }
}

impl SshSessionIssueOutput {
    /// Parses the JSON stdout of `codeden session issue --scope desktop:attach --json`.
    pub fn parse_from_stdout(stdout: &str) -> Result<Self, DeskError> {
        let trimmed = stdout.trim();
        let parsed: Self = match serde_json::from_str(trimmed) {
            Ok(val) => val,
            Err(first_err) => {
                let Some(last_line) = trimmed.lines().rev().find(|l| !l.trim().is_empty()) else {
                    return Err(DeskError::Decode(first_err));
                };
                serde_json::from_str(last_line.trim())?
            }
        };
        if parsed.code.trim().is_empty() {
            return Err(DeskError::Protocol(
                "session issue output contained an empty code".to_string(),
            ));
        }
        if parsed.instance_id.trim().is_empty() {
            return Err(DeskError::Protocol(
                "session issue output contained an empty instanceId".to_string(),
            ));
        }
        if parsed.version.trim().is_empty() {
            return Err(DeskError::Protocol(
                "session issue output contained an empty version".to_string(),
            ));
        }
        Ok(parsed)
    }
}

/// Request body sent to `POST /api/auth/device/exchange` over the SSH-attach listener.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceExchangeRequest {
    pub code: String,
    pub device_label: String,
    pub instance_id: String,
}

impl fmt::Debug for DeviceExchangeRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceExchangeRequest")
            .field("code", &"[REDACTED]")
            .field("device_label", &self.device_label)
            .field("instance_id", &self.instance_id)
            .finish()
    }
}

/// Response body returned by `POST /api/auth/device/exchange`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceExchangeResponse {
    pub session_id: String,
    pub scope: SessionScope,
    pub bound_origin: String,
    pub expires_at: String,
    pub instance_id: String,
    pub server_version: String,
}

impl DeskClient {
    /// Exchanges a single-use `desktop:attach` code over the SSH forward for a memory-only cookie config.
    pub async fn exchange_device_code(
        base_url: &str,
        origin: &str,
        req: &DeviceExchangeRequest,
    ) -> Result<(DeskConfig, DeviceExchangeResponse), DeskError> {
        let base = parse_strict_ipv4_loopback_port_url(base_url)?;
        let expected_origin = expected_origin_for_url(&base)?;
        if origin.trim() != expected_origin {
            return Err(DeskError::InvalidConfig(format!(
                "exchange origin '{}' must match '{}'",
                origin.trim(),
                expected_origin
            )));
        }
        if req.code.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "device exchange code must not be empty".to_string(),
            ));
        }
        let url = base
            .join("api/auth/device/exchange")
            .map_err(|err| DeskError::InvalidConfig(format!("invalid exchange path: {err}")))?;
        let host = host_header_for_url(&base)?;
        let http = build_loopback_http_client(false)?;

        let response = http
            .post(url)
            .header(HOST, host)
            .header(ORIGIN, &expected_origin)
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let cookie_pair = extract_session_cookie_pair(&response);
        let exchange: DeviceExchangeResponse = decode_json_response(response).await?;

        if exchange.scope != SessionScope::DesktopAttach {
            return Err(DeskError::Protocol(format!(
                "expected desktop:attach scope from exchange, got {:?}",
                exchange.scope
            )));
        }
        if exchange.instance_id != req.instance_id {
            return Err(DeskError::InstanceMismatch {
                expected: req.instance_id.clone(),
                actual: exchange.instance_id,
            });
        }

        let cookie_header = cookie_pair.ok_or_else(|| {
            DeskError::Protocol(
                "device exchange response did not include a valid Set-Cookie header".to_string(),
            )
        })?;
        let config = DeskConfig::new_remote_attach(base_url, cookie_header, expected_origin)?;
        Ok((config, exchange))
    }
}

fn extract_session_cookie_pair(response: &reqwest::Response) -> Option<String> {
    for value in response.headers().get_all(SET_COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        let pair = raw.split(';').next().map(str::trim).unwrap_or_default();
        if let Some((name, val)) = pair.split_once('=')
            && !name.trim().is_empty()
            && !val.trim().is_empty()
        {
            return Some(format!("{}={}", name.trim(), val.trim()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_session_issue_redacts_code_in_debug_and_parses_json() {
        let raw = r#"{"code":"SECRET_CODE_999","instanceId":"inst-abc","version":"0.9.1"}"#;
        let parsed = SshSessionIssueOutput::parse_from_stdout(raw).expect("parse issue output");
        assert_eq!(parsed.instance_id, "inst-abc");
        assert_eq!(parsed.version, "0.9.1");
        let debug_str = format!("{parsed:?}");
        assert!(!debug_str.contains("SECRET_CODE_999"));
        assert!(debug_str.contains("[REDACTED]"));

        let req = DeviceExchangeRequest {
            code: "SECRET_CODE_999".to_string(),
            device_label: "mac-gpui".to_string(),
            instance_id: "inst-abc".to_string(),
        };
        let req_dbg = format!("{req:?}");
        assert!(!req_dbg.contains("SECRET_CODE_999"));
        assert!(req_dbg.contains("[REDACTED]"));
    }

    #[test]
    fn remote_attach_config_redacts_cookie_and_enforces_origin() {
        let cfg = DeskConfig::new_remote_attach(
            "http://127.0.0.1:52310",
            "codeden_attach_4327=SENSITIVE_COOKIE_42".to_string(),
            "http://127.0.0.1:52310".to_string(),
        )
        .expect("valid remote attach config");
        assert!(cfg.is_remote_attach());
        assert_eq!(cfg.origin(), Some("http://127.0.0.1:52310"));
        assert_eq!(cfg.token(), "");
        assert!(cfg.bearer_header_value().is_empty());
        assert!(cfg.pty_bindings_path().is_none());

        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("SENSITIVE_COOKIE_42"));
        assert!(dbg.contains("[REDACTED]"));

        let bad_origin = DeskConfig::new_remote_attach(
            "http://127.0.0.1:52310",
            "codeden_attach_4327=abc".to_string(),
            "http://127.0.0.1:52311".to_string(),
        );
        assert!(bad_origin.is_err());

        let bad_host = DeskConfig::new_remote_attach(
            "http://localhost:52310",
            "codeden_attach_4327=abc".to_string(),
            "http://localhost:52310".to_string(),
        );
        assert!(bad_host.is_err());
    }
}
