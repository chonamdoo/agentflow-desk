use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const PROVIDER_LOGIN_CONTRACT_SCHEMA: u32 = 1;
pub const PROVIDER_LOGIN_DEFAULT_TTL_SECS: u64 = 300;
pub const PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS: u64 = 1_000;
pub const PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS: u64 = 2_000;
pub const PROVIDER_LOGIN_MAX_ID_LEN: usize = 128;

pub const PROVIDER_ACCOUNT_ERROR_AUTO_SWITCH_FORBIDDEN: &str = "account_auto_switch_forbidden";
pub const PROVIDER_ACCOUNT_ERROR_RETRY_TRANSFER_FORBIDDEN: &str =
    "account_switch_retry_transfer_forbidden";
pub const PROVIDER_ACCOUNT_ERROR_NEW_SESSION_REQUIRED: &str = "account_switch_new_session_required";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountCapabilities {
    #[serde(default)]
    pub official_login: bool,
    #[serde(default)]
    pub identity_verification: bool,
    #[serde(default)]
    pub isolated_multi_profile: bool,
    #[serde(default)]
    pub individual_logout: bool,
    #[serde(default)]
    pub concurrent_multi_account: bool,
    #[serde(default)]
    pub per_account_usage_source: bool,
    #[serde(default)]
    pub latest_version_check: bool,
    #[serde(default)]
    pub opt_in_auto_update: bool,
}

impl ProviderAccountCapabilities {
    pub const DEFAULT_DISABLED: Self = Self {
        official_login: false,
        identity_verification: false,
        isolated_multi_profile: false,
        individual_logout: false,
        concurrent_multi_account: false,
        per_account_usage_source: false,
        latest_version_check: false,
        opt_in_auto_update: false,
    };

    pub const fn supports_multi_account(self) -> bool {
        self.official_login && self.identity_verification && self.isolated_multi_profile
    }

    pub const fn supports_concurrent_multi_account(self) -> bool {
        self.supports_multi_account() && self.concurrent_multi_account
    }

    pub const fn supports_individual_logout(self) -> bool {
        self.isolated_multi_profile && self.individual_logout
    }
}

impl Default for ProviderAccountCapabilities {
    fn default() -> Self {
        Self::DEFAULT_DISABLED
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderAccountIsolationStatus {
    IsolatedVerified,
    HostShared,
    Unsupported,
    Unverified,
    #[serde(other)]
    Unknown,
}

impl ProviderAccountIsolationStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IsolatedVerified => "isolated_verified",
            Self::HostShared => "host_shared",
            Self::Unsupported => "unsupported",
            Self::Unverified => "unverified",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderLoginVerificationState {
    Unsupported,
    Unverified,
    NeedsLogin,
    Verified,
    #[serde(other)]
    Unknown,
}

impl ProviderLoginVerificationState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::Unverified => "unverified",
            Self::NeedsLogin => "needs_login",
            Self::Verified => "verified",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderLoginAttemptState {
    Starting,
    AwaitingUser,
    Verifying,
    Succeeded,
    Failed,
    Cancelled,
    Expired,
    #[serde(other)]
    Unknown,
}

impl ProviderLoginAttemptState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::AwaitingUser => "awaiting_user",
            Self::Verifying => "verifying",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
            Self::Unknown => "unknown",
        }
    }

    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Expired
        )
    }

    pub const fn can_transition_to(self, next: Self) -> bool {
        match self {
            Self::Starting => matches!(
                next,
                Self::AwaitingUser
                    | Self::Verifying
                    | Self::Failed
                    | Self::Cancelled
                    | Self::Expired
            ),
            Self::AwaitingUser => matches!(
                next,
                Self::Verifying | Self::Failed | Self::Cancelled | Self::Expired
            ),
            Self::Verifying => matches!(
                next,
                Self::Succeeded | Self::Failed | Self::Cancelled | Self::Expired
            ),
            Self::Succeeded | Self::Failed | Self::Cancelled | Self::Expired | Self::Unknown => {
                false
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderLoginInteraction {
    HostBrowser,
    HostTerminal,
    DeviceCode,
    CopyCommand,
    #[serde(other)]
    Unknown,
}

impl ProviderLoginInteraction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HostBrowser => "host_browser",
            Self::HostTerminal => "host_terminal",
            Self::DeviceCode => "device_code",
            Self::CopyCommand => "copy_command",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderLoginCommandRequest {
    CopyCommand {
        rebind: Option<bool>,
    },
    Start {
        request_id: String,
        rebind: Option<bool>,
    },
    Status {
        attempt_id: String,
    },
    Cancel {
        attempt_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawProviderLoginCommandRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attempt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rebind: Option<bool>,
}

fn validate_opaque_login_id(raw: Option<String>, field: &str) -> Result<String, String> {
    let value = raw
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{field} is required"))?;
    if value.len() > PROVIDER_LOGIN_MAX_ID_LEN {
        return Err(format!(
            "{field} exceeds maximum length of {PROVIDER_LOGIN_MAX_ID_LEN}"
        ));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(format!("{field} contains invalid characters"));
    }
    Ok(value)
}

impl Serialize for ProviderLoginCommandRequest {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let raw = match self {
            Self::CopyCommand { rebind } => RawProviderLoginCommandRequest {
                action: None,
                request_id: None,
                attempt_id: None,
                rebind: *rebind,
            },
            Self::Start { request_id, rebind } => RawProviderLoginCommandRequest {
                action: Some("start".to_owned()),
                request_id: Some(request_id.clone()),
                attempt_id: None,
                rebind: *rebind,
            },
            Self::Status { attempt_id } => RawProviderLoginCommandRequest {
                action: Some("status".to_owned()),
                request_id: None,
                attempt_id: Some(attempt_id.clone()),
                rebind: None,
            },
            Self::Cancel { attempt_id } => RawProviderLoginCommandRequest {
                action: Some("cancel".to_owned()),
                request_id: None,
                attempt_id: Some(attempt_id.clone()),
                rebind: None,
            },
        };
        raw.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ProviderLoginCommandRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = RawProviderLoginCommandRequest::deserialize(deserializer)?;
        match raw.action.as_deref() {
            None => {
                if raw.request_id.is_some() || raw.attempt_id.is_some() {
                    return Err(serde::de::Error::custom(
                        "action is required when requestId or attemptId is provided",
                    ));
                }
                Ok(Self::CopyCommand { rebind: raw.rebind })
            }
            Some("start") => {
                if raw.attempt_id.is_some() {
                    return Err(serde::de::Error::custom(
                        "attemptId is not allowed for start action",
                    ));
                }
                let request_id = validate_opaque_login_id(raw.request_id, "requestId")
                    .map_err(serde::de::Error::custom)?;
                Ok(Self::Start {
                    request_id,
                    rebind: raw.rebind,
                })
            }
            Some("status") => {
                if raw.request_id.is_some() || raw.rebind.is_some() {
                    return Err(serde::de::Error::custom(
                        "requestId and rebind are not allowed for status action",
                    ));
                }
                let attempt_id = validate_opaque_login_id(raw.attempt_id, "attemptId")
                    .map_err(serde::de::Error::custom)?;
                Ok(Self::Status { attempt_id })
            }
            Some("cancel") => {
                if raw.request_id.is_some() || raw.rebind.is_some() {
                    return Err(serde::de::Error::custom(
                        "requestId and rebind are not allowed for cancel action",
                    ));
                }
                let attempt_id = validate_opaque_login_id(raw.attempt_id, "attemptId")
                    .map_err(serde::de::Error::custom)?;
                Ok(Self::Cancel { attempt_id })
            }
            Some(other) => Err(serde::de::Error::custom(format!(
                "unsupported login-command action: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLoginSessionResponse {
    pub attempt_id: String,
    pub account_id: String,
    pub state: ProviderLoginAttemptState,
    pub interaction: ProviderLoginInteraction,
    pub expires_at: String,
    pub verification_state: ProviderLoginVerificationState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_user_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_verification_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deduplicated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recheck_required: Option<bool>,
}

impl ProviderLoginSessionResponse {
    pub const fn matches_auth_generation(&self, current_generation: u64) -> bool {
        match self.auth_generation {
            Some(attempt_generation) => attempt_generation == current_generation,
            None => false,
        }
    }

    pub const fn has_valid_verification_pair(&self) -> bool {
        !matches!(self.state, ProviderLoginAttemptState::Succeeded)
            || matches!(
                self.verification_state,
                ProviderLoginVerificationState::Verified
            )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLoginCopyCommandResponse {
    pub account_id: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_command: Option<String>,
    pub argv: Vec<String>,
    pub env_keys: Vec<String>,
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_remove: Option<Vec<String>>,
    pub cwd: String,
    pub profile_dir: String,
}

impl fmt::Display for ProviderLoginAttemptState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const LEGACY_COPY_FIXTURE: &str =
        include_str!("../../../../design/fixtures/provider-login/v1/01-legacy-copy-command.json");
    const REQUESTS_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/provider-login/v1/02-login-session-requests.json"
    );
    const STATES_FIXTURE: &str =
        include_str!("../../../../design/fixtures/provider-login/v1/03-login-session-states.json");
    const ACCESS_CONTROL_FIXTURE: &str =
        include_str!("../../../../design/fixtures/provider-login/v1/04-access-control-errors.json");
    const CAPABILITIES_FIXTURE: &str = include_str!(
        "../../../../design/fixtures/provider-login/v1/05-capabilities-n-account.json"
    );

    #[test]
    fn legacy_copy_fixture_roundtrips_with_and_without_optional_fields() {
        let doc: Value = serde_json::from_str(LEGACY_COPY_FIXTURE).expect("fixture json");
        let cases = doc["cases"].as_array().expect("cases array");
        assert!(cases.len() >= 2);
        for case in cases {
            let req: ProviderLoginCommandRequest =
                serde_json::from_value(case["request"].clone()).expect("request parse");
            assert!(matches!(
                req,
                ProviderLoginCommandRequest::CopyCommand { .. }
            ));
            let serialized_req = serde_json::to_value(&req).expect("request serialize");
            assert_eq!(serialized_req, case["request"]);

            let resp: ProviderLoginCopyCommandResponse =
                serde_json::from_value(case["response"].clone()).expect("response parse");
            let serialized_resp = serde_json::to_value(&resp).expect("response serialize");
            assert_eq!(serialized_resp, case["response"]);
        }
    }

    #[test]
    fn request_fixture_accepts_valid_actions_and_rejects_invalid_payloads() {
        let doc: Value = serde_json::from_str(REQUESTS_FIXTURE).expect("fixture json");
        for valid in doc["valid"].as_array().expect("valid array") {
            let req: ProviderLoginCommandRequest =
                serde_json::from_value(valid["request"].clone()).expect("valid request parse");
            let roundtrip = serde_json::to_value(&req).expect("valid request serialize");
            assert_eq!(roundtrip, valid["request"]);
        }
        for invalid in doc["invalid"].as_array().expect("invalid array") {
            let parsed =
                serde_json::from_value::<ProviderLoginCommandRequest>(invalid["request"].clone());
            assert!(
                parsed.is_err(),
                "expected rejection for {}",
                invalid["name"].as_str().unwrap_or("unnamed")
            );
        }
    }

    #[test]
    fn session_state_fixture_roundtrips_and_enforces_state_machine() {
        let doc: Value = serde_json::from_str(STATES_FIXTURE).expect("fixture json");
        for case in doc["states"].as_array().expect("states array") {
            let resp: ProviderLoginSessionResponse =
                serde_json::from_value(case["response"].clone()).expect("response parse");
            assert!(resp.has_valid_verification_pair());
            let roundtrip = serde_json::to_value(&resp).expect("response serialize");
            assert_eq!(roundtrip, case["response"]);
        }

        for edge in doc["transitions"]["allowed"].as_array().expect("allowed") {
            let from: ProviderLoginAttemptState =
                serde_json::from_value(edge["from"].clone()).expect("from");
            let to: ProviderLoginAttemptState =
                serde_json::from_value(edge["to"].clone()).expect("to");
            assert!(from.can_transition_to(to), "{from:?} -> {to:?}");
        }
        for edge in doc["transitions"]["rejected"].as_array().expect("rejected") {
            let from: ProviderLoginAttemptState =
                serde_json::from_value(edge["from"].clone()).expect("from");
            let to: ProviderLoginAttemptState =
                serde_json::from_value(edge["to"].clone()).expect("to");
            assert!(!from.can_transition_to(to), "{from:?} -> {to:?}");
        }

        let fencing = &doc["authGenerationFencing"];
        let resp: ProviderLoginSessionResponse =
            serde_json::from_value(fencing["attemptResponse"].clone()).expect("fencing response");
        let stale_gen = fencing["currentGeneration"].as_u64().expect("current gen");
        let matching_gen = fencing["attemptResponse"]["authGeneration"]
            .as_u64()
            .expect("attempt gen");
        assert!(resp.matches_auth_generation(matching_gen));
        assert!(!resp.matches_auth_generation(stale_gen));

        let mut missing_gen = resp.clone();
        missing_gen.auth_generation = None;
        assert!(!missing_gen.matches_auth_generation(0));
        assert!(!missing_gen.matches_auth_generation(1));
    }

    #[test]
    fn access_control_fixture_and_shared_constants_match_contract() {
        for (name, raw) in [
            ("01-legacy-copy-command.json", LEGACY_COPY_FIXTURE),
            ("02-login-session-requests.json", REQUESTS_FIXTURE),
            ("03-login-session-states.json", STATES_FIXTURE),
            ("04-access-control-errors.json", ACCESS_CONTROL_FIXTURE),
            ("05-capabilities-n-account.json", CAPABILITIES_FIXTURE),
        ] {
            let doc: Value = serde_json::from_str(raw).expect("fixture json");
            assert_eq!(
                doc["schema"].as_u64(),
                Some(u64::from(PROVIDER_LOGIN_CONTRACT_SCHEMA)),
                "schema mismatch in {name}"
            );
        }

        let states: Value = serde_json::from_str(STATES_FIXTURE).expect("states json");
        assert_eq!(
            states["defaultTtlSecs"].as_u64(),
            Some(PROVIDER_LOGIN_DEFAULT_TTL_SECS)
        );
        assert_eq!(
            states["pollIntervalMs"]["min"].as_u64(),
            Some(PROVIDER_LOGIN_POLL_INTERVAL_MIN_MS)
        );
        assert_eq!(
            states["pollIntervalMs"]["max"].as_u64(),
            Some(PROVIDER_LOGIN_POLL_INTERVAL_MAX_MS)
        );

        let doc: Value = serde_json::from_str(ACCESS_CONTROL_FIXTURE).expect("access json");
        assert_eq!(
            doc["mobileLoginForbiddenResponse"]["status"].as_u64(),
            Some(403)
        );
        assert_eq!(
            doc["mobileLoginForbiddenResponse"]["body"]["error"]["code"].as_str(),
            Some("forbidden")
        );

        let callers = doc["callerMatrix"].as_array().expect("callerMatrix array");
        assert_eq!(callers.len(), 5);
        for row in callers {
            let caller = row["caller"].as_str().expect("caller name");
            assert_eq!(
                row["mirrorAuthUrlOrCode"].as_bool(),
                Some(false),
                "mirrorAuthUrlOrCode for {caller}"
            );
            let expected_copy = match caller {
                "local_owner" | "ssh_attach" => "allow",
                "mobile_standard" | "mobile_readonly" | "remote_browser" => "403 forbidden",
                other => panic!("unexpected caller {other}"),
            };
            assert_eq!(
                row["loginCopyCommand"].as_str(),
                Some(expected_copy),
                "loginCopyCommand for {caller}"
            );
            if caller == "ssh_attach" {
                assert_eq!(
                    row["loginStart"].as_str(),
                    Some("allow_provider_remote_mode")
                );
                assert_eq!(
                    row["ownSessionAuthArtifacts"].as_str(),
                    Some("owner_awaiting_user_only")
                );
                assert_eq!(
                    row["callbackRelay"].as_str(),
                    Some("owner_awaiting_user_with_state_binding")
                );
            }
        }

        let errors = doc["accountErrorCodes"]
            .as_array()
            .expect("accountErrorCodes array");
        for code in [
            PROVIDER_ACCOUNT_ERROR_AUTO_SWITCH_FORBIDDEN,
            PROVIDER_ACCOUNT_ERROR_RETRY_TRANSFER_FORBIDDEN,
            PROVIDER_ACCOUNT_ERROR_NEW_SESSION_REQUIRED,
        ] {
            let entry = errors
                .iter()
                .find(|item| item["code"].as_str() == Some(code))
                .unwrap_or_else(|| panic!("missing error code {code}"));
            assert_eq!(entry["status"].as_u64(), Some(409));
            assert_eq!(
                entry["appliesTo"].as_str(),
                Some("all_current_and_future_providers")
            );
        }
    }

    #[test]
    fn succeeded_without_verified_fails_verification_pair_check() {
        let bad = ProviderLoginSessionResponse {
            attempt_id: "att-1".to_owned(),
            account_id: "acc-1".to_owned(),
            state: ProviderLoginAttemptState::Succeeded,
            interaction: ProviderLoginInteraction::HostBrowser,
            expires_at: "2026-12-26T10:05:00Z".to_owned(),
            verification_state: ProviderLoginVerificationState::Unverified,
            request_id: None,
            auth_generation: Some(1),
            device_user_code: None,
            device_verification_url: None,
            authorization_url: None,
            reason_code: None,
            message: None,
            deduplicated: None,
            recheck_required: None,
        };
        assert!(!bad.has_valid_verification_pair());
    }

    #[test]
    fn capabilities_fixture_unlocks_n_accounts_strictly_from_descriptor() {
        let doc: Value = serde_json::from_str(CAPABILITIES_FIXTURE).expect("fixture json");
        assert_eq!(
            ProviderAccountCapabilities::default(),
            ProviderAccountCapabilities::DEFAULT_DISABLED
        );
        assert!(!ProviderAccountCapabilities::DEFAULT_DISABLED.supports_multi_account());

        for profile in doc["profiles"].as_array().expect("profiles array") {
            let caps: ProviderAccountCapabilities =
                serde_json::from_value(profile["capabilities"].clone()).expect("caps parse");
            let expected_multi = profile["expectedMultiAccountUnlocked"]
                .as_bool()
                .expect("expected bool");
            assert_eq!(
                caps.supports_multi_account(),
                expected_multi,
                "profile {}",
                profile["name"].as_str().unwrap_or("unnamed")
            );
            assert_eq!(
                caps.supports_concurrent_multi_account(),
                expected_multi && caps.concurrent_multi_account
            );
            assert_eq!(
                caps.supports_individual_logout(),
                caps.isolated_multi_profile && caps.individual_logout
            );
            let accounts = profile["sampleAccounts"].as_array().expect("accounts");
            for account in accounts {
                let isolation: ProviderAccountIsolationStatus =
                    serde_json::from_value(account["isolationStatus"].clone())
                        .expect("isolationStatus parse");
                assert_ne!(isolation, ProviderAccountIsolationStatus::Unknown);
                let verification: ProviderLoginVerificationState =
                    serde_json::from_value(account["verificationState"].clone())
                        .expect("verificationState parse");
                assert_ne!(verification, ProviderLoginVerificationState::Unknown);
            }
            if expected_multi {
                assert!(accounts.len() >= 3);
            } else {
                assert!(accounts.len() <= 1);
            }
            let roundtrip = serde_json::to_value(caps).expect("caps serialize");
            assert_eq!(roundtrip, profile["capabilities"]);
        }
    }

    #[test]
    fn unknown_wire_enums_decode_to_unknown_fallback() {
        let state: ProviderLoginAttemptState =
            serde_json::from_value(serde_json::json!("future_state")).expect("state");
        assert_eq!(state, ProviderLoginAttemptState::Unknown);
        assert!(!state.is_terminal());

        let interaction: ProviderLoginInteraction =
            serde_json::from_value(serde_json::json!("future_interaction")).expect("interaction");
        assert_eq!(interaction, ProviderLoginInteraction::Unknown);

        let verification: ProviderLoginVerificationState =
            serde_json::from_value(serde_json::json!("future_verification")).expect("verification");
        assert_eq!(verification, ProviderLoginVerificationState::Unknown);

        let isolation: ProviderAccountIsolationStatus =
            serde_json::from_value(serde_json::json!("future_isolation")).expect("isolation");
        assert_eq!(isolation, ProviderAccountIsolationStatus::Unknown);
    }

    #[test]
    fn device_verification_url_serializes_when_present_and_omits_when_none() {
        let mut resp = ProviderLoginSessionResponse {
            attempt_id: "att-dev".to_owned(),
            account_id: "acc-dev".to_owned(),
            state: ProviderLoginAttemptState::AwaitingUser,
            interaction: ProviderLoginInteraction::DeviceCode,
            expires_at: "2026-12-26T10:05:00Z".to_owned(),
            verification_state: ProviderLoginVerificationState::NeedsLogin,
            request_id: Some("req-dev".to_owned()),
            auth_generation: Some(1),
            device_user_code: Some("ABCD-12345".to_owned()),
            device_verification_url: None,
            authorization_url: None,
            reason_code: None,
            message: None,
            deduplicated: None,
            recheck_required: None,
        };
        let without = serde_json::to_value(&resp).expect("serialize without");
        assert!(without.get("deviceVerificationUrl").is_none());

        resp.device_verification_url = Some("https://auth.example.com/device".to_owned());
        let with = serde_json::to_value(&resp).expect("serialize with");
        assert_eq!(
            with["deviceVerificationUrl"].as_str(),
            Some("https://auth.example.com/device")
        );
        let roundtrip: ProviderLoginSessionResponse =
            serde_json::from_value(with).expect("deserialize");
        assert_eq!(
            roundtrip.device_verification_url,
            resp.device_verification_url
        );
    }
}
