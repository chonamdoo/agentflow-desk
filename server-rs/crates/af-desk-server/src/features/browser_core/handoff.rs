use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::policy::reject_credential_tool;

const FORBIDDEN_HANDOFF_INPUTS: [&str; 15] = [
    "credential_fill",
    "vault_fill",
    "autofill",
    "password_fill",
    "secret_fill",
    "extract_cookies",
    "get_cookies",
    "read_cookies",
    "dump_cookies",
    "extract_tokens",
    "read_tokens",
    "read_storage",
    "export_session",
    "import_session",
    "import_mobile_session",
];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionPersistenceMode {
    #[default]
    Ephemeral,
    Retain,
}

impl SessionPersistenceMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ephemeral => "ephemeral",
            Self::Retain => "retain",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffState {
    BotStopped,
    HandoffPending,
    OwnerExclusiveControl,
    AuthScreenClosedVerified,
    OriginAndAccountReverified,
    ReadResumed,
    Cancelled,
    TimedOut,
    Disconnected,
    Failed,
}

impl HandoffState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BotStopped => "bot_stopped",
            Self::HandoffPending => "handoff_pending",
            Self::OwnerExclusiveControl => "owner_exclusive_control",
            Self::AuthScreenClosedVerified => "auth_screen_closed_verified",
            Self::OriginAndAccountReverified => "origin_and_account_reverified",
            Self::ReadResumed => "read_resumed",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timed_out",
            Self::Disconnected => "disconnected",
            Self::Failed => "failed",
        }
    }

    pub const fn is_active_lock(self) -> bool {
        matches!(
            self,
            Self::BotStopped
                | Self::HandoffPending
                | Self::OwnerExclusiveControl
                | Self::AuthScreenClosedVerified
                | Self::OriginAndAccountReverified
        )
    }

    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::ReadResumed
                | Self::Cancelled
                | Self::TimedOut
                | Self::Disconnected
                | Self::Failed
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum HandoffTransitionError {
    #[error("concurrent_control_forbidden: handoff is already claimed")]
    ConcurrentControlForbidden,
    #[error("handoff_invalid_state: cannot transition from {from} to {to}")]
    InvalidTransition {
        from: &'static str,
        to: &'static str,
    },
    #[error("credential_fill_forbidden: {action}")]
    CredentialFillForbidden { action: String },
    #[error("auth_extraction_forbidden: {action}")]
    AuthExtractionForbidden { action: String },
}

impl HandoffTransitionError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ConcurrentControlForbidden => "concurrent_control_forbidden",
            Self::InvalidTransition { .. } => "handoff_invalid_state",
            Self::CredentialFillForbidden { .. } => "credential_fill_forbidden",
            Self::AuthExtractionForbidden { .. } => "auth_extraction_forbidden",
        }
    }
}

#[derive(Debug, Clone)]
pub struct HandoffStateMachine {
    state: HandoffState,
    trace: Vec<HandoffState>,
}

impl HandoffStateMachine {
    pub fn start_pending() -> Self {
        Self {
            state: HandoffState::HandoffPending,
            trace: vec![HandoffState::BotStopped, HandoffState::HandoffPending],
        }
    }

    pub const fn state(&self) -> HandoffState {
        self.state
    }

    pub fn trace_strings(&self) -> Vec<&'static str> {
        self.trace.iter().map(|s| s.as_str()).collect()
    }

    pub fn claim_owner_exclusive_control(&mut self) -> Result<(), HandoffTransitionError> {
        match self.state {
            HandoffState::HandoffPending => {
                self.state = HandoffState::OwnerExclusiveControl;
                self.trace.push(self.state);
                Ok(())
            }
            HandoffState::OwnerExclusiveControl => {
                Err(HandoffTransitionError::ConcurrentControlForbidden)
            }
            other => Err(HandoffTransitionError::InvalidTransition {
                from: other.as_str(),
                to: HandoffState::OwnerExclusiveControl.as_str(),
            }),
        }
    }

    pub fn verify_auth_screen_closed(&mut self) -> Result<(), HandoffTransitionError> {
        if self.state != HandoffState::OwnerExclusiveControl {
            return Err(HandoffTransitionError::InvalidTransition {
                from: self.state.as_str(),
                to: HandoffState::AuthScreenClosedVerified.as_str(),
            });
        }
        self.state = HandoffState::AuthScreenClosedVerified;
        self.trace.push(self.state);
        Ok(())
    }

    pub fn reverify_origin_and_account(&mut self) -> Result<(), HandoffTransitionError> {
        if self.state != HandoffState::AuthScreenClosedVerified {
            return Err(HandoffTransitionError::InvalidTransition {
                from: self.state.as_str(),
                to: HandoffState::OriginAndAccountReverified.as_str(),
            });
        }
        self.state = HandoffState::OriginAndAccountReverified;
        self.trace.push(self.state);
        Ok(())
    }

    pub fn resume_read(&mut self) -> Result<(), HandoffTransitionError> {
        if self.state != HandoffState::OriginAndAccountReverified {
            return Err(HandoffTransitionError::InvalidTransition {
                from: self.state.as_str(),
                to: HandoffState::ReadResumed.as_str(),
            });
        }
        self.state = HandoffState::ReadResumed;
        self.trace.push(self.state);
        Ok(())
    }

    pub fn cancel(&mut self) {
        if !self.state.is_terminal() {
            self.state = HandoffState::Cancelled;
            self.trace.push(self.state);
        }
    }

    pub fn disconnect(&mut self) {
        if !self.state.is_terminal() {
            self.state = HandoffState::Disconnected;
            self.trace.push(self.state);
        }
    }

    pub fn timeout(&mut self) {
        if !self.state.is_terminal() {
            self.state = HandoffState::TimedOut;
            self.trace.push(self.state);
        }
    }

    pub fn fail(&mut self) {
        if !self.state.is_terminal() {
            self.state = HandoffState::Failed;
            self.trace.push(self.state);
        }
    }
}

pub fn reject_forbidden_handoff_input(raw_type: &str) -> Result<(), HandoffTransitionError> {
    if reject_credential_tool(raw_type).is_err() {
        return Err(HandoffTransitionError::CredentialFillForbidden {
            action: raw_type.trim().to_string(),
        });
    }
    let normalized = raw_type.trim().to_ascii_lowercase();
    if FORBIDDEN_HANDOFF_INPUTS.contains(&normalized.as_str()) {
        if normalized.contains("fill") {
            return Err(HandoffTransitionError::CredentialFillForbidden { action: normalized });
        }
        return Err(HandoffTransitionError::AuthExtractionForbidden { action: normalized });
    }
    Ok(())
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_strict_ordered_handoff_state_machine() {
        let mut sm = HandoffStateMachine::start_pending();
        assert_eq!(sm.state(), HandoffState::HandoffPending);
        assert!(sm.state().is_active_lock());
        assert!(sm.verify_auth_screen_closed().is_err());
        assert!(sm.reverify_origin_and_account().is_err());
        assert!(sm.resume_read().is_err());

        sm.claim_owner_exclusive_control().expect("claim");
        assert_eq!(sm.state(), HandoffState::OwnerExclusiveControl);
        assert_eq!(
            sm.claim_owner_exclusive_control().unwrap_err(),
            HandoffTransitionError::ConcurrentControlForbidden
        );
        assert!(sm.resume_read().is_err());
        assert!(sm.reverify_origin_and_account().is_err());

        sm.verify_auth_screen_closed().expect("auth closed");
        assert!(sm.resume_read().is_err());

        sm.reverify_origin_and_account().expect("reverified");
        sm.resume_read().expect("resumed");
        assert_eq!(
            sm.trace_strings(),
            vec![
                "bot_stopped",
                "handoff_pending",
                "owner_exclusive_control",
                "auth_screen_closed_verified",
                "origin_and_account_reverified",
                "read_resumed",
            ]
        );
        assert!(!sm.state().is_active_lock());
        assert!(sm.state().is_terminal());
    }

    #[test]
    fn terminal_failure_states_never_auto_resume() {
        for finisher in [
            HandoffStateMachine::cancel,
            HandoffStateMachine::disconnect,
            HandoffStateMachine::timeout,
            HandoffStateMachine::fail,
        ] {
            let mut sm = HandoffStateMachine::start_pending();
            sm.claim_owner_exclusive_control().expect("claim");
            finisher(&mut sm);
            assert!(sm.state().is_terminal());
            assert!(sm.verify_auth_screen_closed().is_err());
            assert!(sm.reverify_origin_and_account().is_err());
            assert!(sm.resume_read().is_err());
            assert!(sm.claim_owner_exclusive_control().is_err());
        }
    }

    #[test]
    fn rejects_credential_autofill_and_cookie_extraction() {
        for forbidden in [
            "credential_fill",
            "vault_fill",
            "autofill",
            "extract_cookies",
            "get_cookies",
            "import_mobile_session",
        ] {
            assert!(reject_forbidden_handoff_input(forbidden).is_err());
        }
        assert!(reject_forbidden_handoff_input("key.char").is_ok());
        assert!(reject_forbidden_handoff_input("mouse.down").is_ok());
    }
}
